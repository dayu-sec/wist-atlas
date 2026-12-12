# wist-atlas BusinessUnit 归属模型

## 1. 文档目的

本文档定义 `wist-atlas` 中的 `BusinessUnit`（业务单元）及其归属关系，目标是把“业务单元”固定成一套**可判定、可落库、可查询、可操作**的模型，并明确它与 `BusinessDomain`（业务域）的边界。

本文档重点回答：

- `BusinessDomain` 与 `BusinessUnit` 各自回答什么问题
- 什么场景该用哪一个，判定规则是什么
- 业务单元如何与资产建立归属关系
- 显式归属与推断归属如何区分、如何抑制错误推断
- 输入契约、存储 schema、读接口与写接口的 P0 形状

相关文档：

- 落地方案：[`../roadmap/business-unit-solution.md`](../roadmap/business-unit-solution.md)
- [`../glossary.md`](../glossary.md)
- [`business-system-service-topology-model.md`](./business-system-service-topology-model.md)
- [`unified-topology-schema.md`](./unified-topology-schema.md)
- [`host-responsibility-and-maintainer-model.md`](./host-responsibility-and-maintainer-model.md)
- [`../external-integration/input-taxonomy-and-style.md`](../external-integration/input-taxonomy-and-style.md)

---

## 2. 核心结论

> **当前状态（2026-12）**：现场没有 CMDB 生产方。`atlas.in.cmdb.v1` 里的
> `business_domains[]` / `business_units[]` / `business_unit_memberships[]` 是**预留契约**，
> P0 不实现 ingest。业务单元与归属的唯一写入面是 Atlas 手工 API / `wist-field-web` 页面；
> `declared` / `inferred` 保留为未来外部同步与推断的枚举值。

- `BusinessDomain` 与 `BusinessUnit` 是**两个不同对象**，不互相建外键。
- `BusinessDomain` 表达**架构包含**：Business → System → Subsystem → Service，单父、沿树继承。
- `BusinessUnit` 表达**归属与记账**：通过 `BusinessMembership` 显式关联资产，多对多。
- 归属使用**独立契约段** `business_unit_memberships[]`，不挂在 `assets[]` 下面。
- 契约里的目标是**带 `kind` 的对象**，不是 `target_kind` + 字符串；复合键（如软件实例）才能表达。
- v1 目标类型：`host` / `service` / `cluster` / `network_segment`。
- `software_instance` / `service_instance` 放到 P1；模型先留位，不在 P0 解析。
- 归属来源：`declared` / `manual` / `inferred`，优先级 `manual > declared > inferred`。
- 推断归属必须带 `derived_from` + `rule`；错误推断用独立的抑制表拦住，不再重复生成。
- 成本分摊只读 `target_kind = host` 的归属；其他类型只用于视图与责任归属。
- 未归属是合法状态，必须有独立的 `unassigned` 视图。

一句话说：

- `BusinessDomain` 回答“它是什么、属于哪条业务架构”。
- `BusinessUnit` 回答“它算谁的账”。

---

## 3. 为什么必须分开

### 3.1 把 BusinessDomain 当成本分摊桶

- 业务域是**单父包含**：一个 system 只能属于一个 domain。
- 共享集群、共享数据库、共享网关无法被两个业务同时分摊。
- 强行把共享资产塞进一个 domain，会让另一个业务的成本凭空消失。

### 3.2 把 BusinessUnit 当服务目录的根

- 业务单元是**多对多归属**，不表达系统组成。
- 用它替代 domain，会导致“这套服务到底由哪些系统组成”无法回答。
- 共享服务会被迫复制成多份，服务身份不再唯一。

### 3.3 两者的变更语义不同

- 改 `BusinessDomain` = 架构重组，需要治理评审。
- 改 `BusinessUnit` = 组织 / 预算调整，可以按季度变化，不影响系统设计。

### 3.4 两者的权威源不同

- `BusinessDomain` 来自架构声明（设计文档 / 未来外部系统）。
- `BusinessUnit` 当前来自 Atlas 手工归属；`declared` / `inferred` 是预留来源。

因此：**模型上分开，命名上分开，接口上分开，UI 文案上分开。**

---

## 4. 定义

### 4.1 BusinessDomain（业务域）

表示架构中的业务包含边界。

统一含义：

- 是 Business → System → Subsystem → Service 这棵树的根
- 单父包含：一个 system 只能属于一个 domain
- service 经 system / subsystem 间接得到 domain
- 不承载成本、责任或资产归属
- 运行资产（host / cluster / network segment）不直接挂到 domain 树；需要按域看资产时，走 `host → service → system → domain`

### 4.2 BusinessUnit（业务单元）

表示资产归属与记账维度。

统一含义：

- 通过 `BusinessMembership` 关联 `host`、`service`、`cluster`、`network_segment` 等资产
- 多对多：一个资产可以归属多个业务单元，用 `is_primary` 与 `allocation_weight` 表达主归属与分摊
- 不承载架构层级，不能作为 system 的父节点
- 资产清单只来自 membership，不能从 domain 推导
- 可以有层级（`parent_id`），但层级只用于汇总展示，不产生隐式归属

### 4.3 判定规则

任一规则成立即可定性，不需要同时满足：

1. **换掉它，系统 / 服务的设计定义变不变？**
   - 变 → `BusinessDomain`（架构重组）
   - 只是归属、成本、责任变 → `BusinessUnit`
2. **一个对象能不能同时属于两个？**
   - 不能（除非重新划分架构）→ `BusinessDomain`
   - 能（共享集群、共享数据库、共享网关）→ `BusinessUnit`
3. **是否通过父子包含自动继承？**
   - 是（service 经 system 自动得到 domain）→ `BusinessDomain`
   - 必须显式声明（或标记为推断）→ `BusinessUnit`

### 4.4 对照表

| 维度 | `BusinessDomain` | `BusinessUnit` |
|---|---|---|
| 本质 | 树 / 包含关系 | 维度 / 成员关系 |
| 回答 | 属于哪条业务架构 | 算谁的账 |
| 基数 | 单父，1:N | 多对多，`is_primary` + `allocation_weight` |
| 作用对象 | `system` / `subsystem` / `service` | `host` / `service` / `cluster` / `network_segment` |
| 继承 | 沿树继承 | 不继承，必须显式声明或标记推断 |
| 变更含义 | 架构重组 | 组织 / 预算调整 |
| 权威源 | 架构声明 | `declared` / `manual` / `inferred` |
| 生命周期 | 与系统架构同寿命 | 可随组织 / 预算调整 |
| 存储 | `business_domain` + `service.business_id` | `business_unit` + `business_membership` |

<!-- GLOSSARY_SYNC:START terms=BusinessDomain,BusinessUnit,BusinessMembership -->
| 术语 | 中文名 | English | 中文说明 |
| `BusinessDomain` | 业务域对象 | Business domain object | 表示架构中的业务包含边界，下挂 system、subsystem、service；不承载资产归属与成本。 |
| `BusinessUnit` | 业务单元对象 | Business unit object | 表示资产归属与记账维度，通过 membership 关联 host、service、cluster、network segment；与业务域正交。 |
| `BusinessMembership` | 业务单元归属关系 | Business unit membership relation | 表示某个资产在某个时间段归属于哪个业务单元，可带 primary 与分摊权重。 |
<!-- GLOSSARY_SYNC:END -->

---

## 5. 对象模型

### 5.1 `BusinessUnit`

```text
BusinessUnit {
  business_unit_id   uuid
  tenant_id          uuid
  source_system      string?      // 声明来源；手工单元可为空
  external_id        string?      // 来源内的稳定键；创建后不可改
  origin             string       // manual | declared
  parent_id          uuid?        // 可选层级，仅用于汇总展示
  name               string
  state              string       // active | retired
  created_at         datetime
  updated_at         datetime
}
```

字段语义：

- `source_system`：声明来源（通常取信封的 `source.system`）。手工单元如果要在将来与某个声明源对齐，必须显式填写。
- `external_id`：**来源内稳定键**，作用域是 `(tenant_id, source_system, external_id)`。创建后不可改；改名可以，改身份键不行。
- 手工单元如果只填 `external_id`、不填 `source_system`，它只是一个人工标识，不参与声明对齐；唯一性仍按 `(tenant, '', external_id)` 生效（`source_system` 的 NULL 在索引里归一成空串）。
- `origin`：
  - `manual`：Atlas 手工创建 / 修改；声明同步不能覆盖已有字段，也不能替它退役。
  - `declared`：由外部声明创建；声明同步可以更新。
- `parent_id`：允许事业部 → 业务线的层级。**父单元不自动包含子单元资产**；需要汇总时按 `parent_id` 递归聚合。
- `state`：`retired` 只表示不再接受新归属；已有 membership 按有效期收口，不删除资产。

### 5.2 `BusinessMembership`

```text
BusinessMembership {
  membership_id       uuid
  tenant_id           uuid
  business_unit_id    uuid
  target_kind         string       // host | service | cluster | network_segment
  target_id           uuid         // 解析后的内部 UUID
  source              string       // declared | manual | inferred
  source_system       string?      // declared / inferred 的来源
  confidence          string       // high | medium | low
  is_primary          bool
  allocation_weight   decimal?     // 0 < w <= 1；为空表示不参与分摊
  derived_from_kind   string?      // inferred 必填：host | service | membership
  derived_from_id     uuid?        // inferred 必填
  rule                string?      // inferred 必填：host_primary_unit | service_binding ...
  valid_from          datetime
  valid_to            datetime?    // 为空表示当前生效
  created_at          datetime
  updated_at          datetime
}
```

字段语义：

- `target_kind` / `target_id`：**解析后**的目标。契约里给的是外部引用，Atlas 负责解析成内部 UUID。
- `source`：归属来源。优先级 `manual > declared > inferred`。
- `source_system`：声明 / 推断来源，用于审计和冲突判断。
- `confidence`：沿用领域里的 `Confidence`（`high` / `medium` / `low`）。推断默认 `medium`。
- `is_primary`：主归属。所有目标最多一个 active primary。
  - `target_kind = host`：有 active membership 时必须恰好有一个 primary（成本归属不能有空洞）。
  - 其他类型：primary 可选，最多一个；没有 primary 不报错。
- `allocation_weight`：
  - 全部为空 → 成本只记 primary（100%），其他归属仅用于视图与责任。
  - 任一有值 → 同一资产的所有 active membership 必须都有值，且合计为 1。
  - **只有 `target_kind = host` 参与成本分摊**；其他类型即使带权重也不进成本汇总。
- `derived_from_*` / `rule`：推断归属的可解释性字段。`source = inferred` 时三者必须齐全。
- `valid_from` / `valid_to`：与 `ValidityWindow` 同语义，关闭用 `valid_to`，不删行。

### 5.3 枚举

```text
BusinessTargetKind =
    host
  | service
  | cluster
  | network_segment
  // P1：software_instance | service_instance
  // 预留：container | elastic_ip | workload | namespace

MembershipSource = declared | manual | inferred
```

注意：`BusinessUnit` 本身在 v1 **不加入** `ObjectKind`。当前 `ObjectKind::Business` 指的是 `BusinessDomain`，两者混用会让“业务”这个序列化枚举同时表达两种对象。等通用对象引用确实需要业务单元时，再单独提案（届时优先把 `Business` 改名为 `BusinessDomain`，并加 `BusinessUnit`）。

### 5.4 约束与索引

```sql
CREATE TABLE business_unit (
    business_unit_id UUID PRIMARY KEY,
    tenant_id UUID NOT NULL,
    source_system TEXT,
    external_id TEXT,
    origin TEXT NOT NULL,
    parent_id UUID REFERENCES business_unit(business_unit_id),
    name TEXT NOT NULL,
    state TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL
);

-- 0024 修正：手工单元的 source_system 是 NULL，唯一索引里的 NULL 互不相等，
-- 所以唯一键要把 NULL 归一成空串，否则同一个 external_id 可以建多行。
CREATE UNIQUE INDEX idx_business_unit_external_id_norm
    ON business_unit (tenant_id, (COALESCE(source_system, '')), external_id)
    WHERE external_id IS NOT NULL;

CREATE TABLE business_membership (
    membership_id UUID PRIMARY KEY,
    tenant_id UUID NOT NULL,
    business_unit_id UUID NOT NULL REFERENCES business_unit(business_unit_id),
    target_kind TEXT NOT NULL,
    target_id UUID NOT NULL,
    source TEXT NOT NULL,
    source_system TEXT,
    confidence TEXT NOT NULL,
    is_primary BOOLEAN NOT NULL DEFAULT FALSE,
    allocation_weight NUMERIC(6, 3),
    derived_from_kind TEXT,
    derived_from_id UUID,
    rule TEXT,
    valid_from TIMESTAMPTZ NOT NULL,
    valid_to TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL
);

-- 同一个资产对同一个业务单元只有一个 active 归属
CREATE UNIQUE INDEX idx_business_membership_open
    ON business_membership (tenant_id, business_unit_id, target_kind, target_id)
    WHERE valid_to IS NULL;

-- 一个资产最多一个 active primary
CREATE UNIQUE INDEX idx_business_membership_primary
    ON business_membership (tenant_id, target_kind, target_id)
    WHERE valid_to IS NULL AND is_primary;

CREATE INDEX idx_business_membership_target
    ON business_membership (tenant_id, target_kind, target_id);

CREATE INDEX idx_business_membership_source
    ON business_membership (tenant_id, source, business_unit_id);
```

推断抑制表（P1 启用，P0 可先不建）：

```sql
CREATE TABLE business_membership_suppression (
    tenant_id UUID NOT NULL,
    business_unit_id UUID NOT NULL REFERENCES business_unit(business_unit_id),
    target_kind TEXT NOT NULL,
    target_id UUID NOT NULL,
    rule TEXT NOT NULL,
    suppressed_by TEXT NOT NULL,
    suppressed_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (tenant_id, business_unit_id, target_kind, target_id, rule)
);
```

应用层还需要做以下数据库唯一索引表达不了的校验：

- `target_kind = host` 且存在 active membership 时，必须恰好有一个 `is_primary = true`；其他类型最多一个，可为 0。
- 任一 membership 带 `allocation_weight` 时，同一 `target` 的所有 active membership 权重之和必须为 1；权重只对 host 目标参与成本。
- `source = inferred` 时，`derived_from_kind` / `derived_from_id` / `rule` 必须齐全。
- 推断写入前必须查抑制表；命中则跳过。

---

## 6. 不变量

以下规则必须写进校验与 review checklist：

1. 一个 `service` 最多一个 active `business_id`（domain）；一个资产最多一个 active primary `business_unit`；host 有归属时必须恰好一个 primary。
2. `BusinessUnit` 永远不能成为 `System` 的父节点；`BusinessDomain` 永远不能当成本分摊桶。
3. 资产的业务单元清单只能来自 `business_membership`，不能从 domain 推导。
4. 改业务单元归属不得影响业务域；改业务域不得影响业务单元归属。
5. 未归属是合法状态，必须有 `unassigned` 视图，不能当作错误丢弃。
6. `parent_id` 层级只用于汇总展示，不产生隐式 membership；父单元不自动包含子单元资产。
7. 退役业务单元不删资产，只关闭 active membership（写 `valid_to`）。
8. 外部 ID 按类型隔离：`business_domain` 与 `business_unit` 的 `external_id` 允许重名，任何地方都不得用 `name` 或裸 `external_id` 跨类型 join。
9. `parent_id` 不得成环；写入前必须做祖先链检查。
10. `external_id` 创建后不可修改；改名可以，改身份键不行。
11. `origin = manual` 的单元，声明同步只能补空字段，不能覆盖已有值，也不能替它退役。
12. 显式归属永远优先于推断归属；同一 `(unit, target)` 有 active `manual` / `declared` 时不再生成 `inferred`。
13. 推断归属必须带 `derived_from` + `rule`；没有依据的推断不允许写入。
14. 主机有多个 active 业务单元时，不向它的下级资产推断归属；下级资产保持未归属。
15. 推断被抑制后，同一 `(unit, target, rule)` 不再重新生成，直到抑制被解除。
16. 成本分摊只读 `target_kind = host` 的 active membership；其他类型不参与成本，避免主机 + 软件实例重复计账。

---

## 7. 来源与冲突

### 7.1 优先级

```text
manual > declared > inferred
```

- `manual`：在 Atlas 手工维护，**永不被外部同步覆盖**。
- `declared`：**预留**。未来由外部声明源写入；同一来源再次同步时替换自己的 active 行。当前没有 CMDB 生产方。
- `inferred`：Atlas 或外部 producer 按规则推断；只在没有更高优先级归属时生效。

### 7.2 写入规则

- CMDB 同步只处理 `source = declared` 的行；遇到同 `(unit, target)` 的 active `manual` 行时跳过，不报错。
- `origin = manual` 的单元：声明同步只补空字段，不覆盖 `name` / `parent_id` / `state`。
- 在 UI 上手工编辑一个 `origin = declared` 的单元，第一次编辑即把 `origin` 翻转为 `manual`；之后声明同步不再覆盖该行。这是“人工修正优先”的代价，必须让用户看到。
- 更高优先级来源到达时，低优先级 active 行收口（`valid_to = now`），再插入新行。
- 删除 `manual` 行后，下一次 `declared` 同步可以重新声明；这是预期行为，不做“永久压制”。
- 业务单元退役时，批量收口其 active membership，不级联删除资产。

### 7.3 推断与抑制（P1 引擎）

推断的定位：

- Atlas 是主要推断方；同时接受 producer 发来的 `source = inferred`（必须带 `derived_from` + `rule`）。
- 推断结果写进同一张 `business_membership` 表，不另开表。

v1 推断规则：

- `host_primary_unit`：当一台主机**恰好只有一个 active 业务单元**时，可把该单元推断给符合条件的下级目标。
- 主机有多个 active 单元时**不推断**；下级目标保持未归属，进 `unassigned` 队列。
- 显式归属（`manual` / `declared`）优先；同一 `(unit, target)` 已有显式归属时不生成推断。
- 主机归属变化时，关闭旧的 `inferred` 行并按新归属重算。
- 推断幂等键：`(tenant, business_unit_id, target_kind, target_id, rule)`。

抑制：

- 用户在 UI 上点“忽略此推断” → 写 `business_membership_suppression`。
- 推断任务写入前先查抑制表；命中则跳过。
- 解除抑制 = 删除抑制行；下次推断可以重新生成。
- 抑制只影响 `inferred`，不影响 `manual` / `declared`。

成本口径：

- 成本汇总只读 `target_kind = host` 的 active membership。
- 服务 / 集群 / 网段的推断归属只用于视图与责任，不参与成本。

### 7.4 目标资产生命周期

- 目标资产退役 / 删除时，由同一套生命周期作业收口其 active membership。
- 不允许出现指向不存在资产的 active membership；读取时遇到残行应跳过并计入诊断，而不是返回幽灵资产。
- 推断目标消失时，对应的 `inferred` 行直接收口；不要留下无法解释的归属。

---

### 8. 输入契约（预留）

> 当前没有 CMDB 生产方，P0 **不实现**本节对应的 ingest。
> 以下字段与兼容规则只为未来外部声明接入预留；现阶段业务单元只通过 Atlas 手工接口创建。

### 8.1 命名

历史 CMDB 契约里的 `biz_units` 指的是**架构树根**，即 `BusinessDomain`。若未来接入外部声明，必须拆开：

| 契约字段 | 目标对象 | 说明 |
|---|---|---|
| `business_domains[]` | `BusinessDomain` | 架构树根 |
| `business_units[]` | `BusinessUnit` | 归属维度 |
| `business_unit_memberships[]` | `BusinessMembership` | 资产归属关系，**独立一段** |
| `biz_units[]` | `BusinessDomain` | **仅兼容别名**，移除时间待定 |

读取规则：只给 `biz_units[]` 时按旧语义落到 `BusinessDomain`，**不猜**成业务单元。

### 8.2 目标引用

契约里的 `target` 是**带 `kind` 的对象**。不同 kind 使用不同的稳定键：

| `target.kind` | 必填字段 | 解析为 |
|---|---|---|
| `host` | `machine_id`（回退 `cloud_instance_id`） | `host_inventory.host_id` |
| `service` | `external_ref` | `service_entity.service_id` |
| `cluster` | `external_id` | `cluster_inventory.cluster_id` |
| `network_segment` | `external_id` | `network_segment.segment_id` |
| `software_instance`（P1） | `host_ref` + `anchor_kind` + `anchor_value` | `software_instance` 的稳定锚点 |
| `service_instance`（P1） | `service_ref` + `host_ref` + 实例稳定键（P1 细化） | `service_instance.instance_id` |

内部 API / UI 可以用内部 UUID：

```json
{ "kind": "host", "id": "<host_uuid>" }
```

外部契约一律用上面的稳定键；**不接受外部 producer 直接给内部 UUID**。

### 8.3 示例

```json
{
  "schema": "atlas.in.cmdb.v1",
  "source": { "system": "example-cmdb", "producer": "cmdb-sync-job", "tenant": "demo" },
  "collect": { "mode": "snapshot", "snap_id": "cmdb_export_20260426", "observed_at": "2026-04-26T00:00:00Z" },
  "payload": {
    "business_domains": [
      { "external_id": "dom-payment", "name": "支付平台" }
    ],
    "business_units": [
      { "external_id": "bu-commerce", "name": "电商事业部" },
      { "external_id": "bu-retail", "name": "线下零售事业部", "parent_ref": null }
    ],
    "business_unit_memberships": [
      {
        "business_unit_ref": "bu-commerce",
        "target": { "kind": "host", "machine_id": "machine-002" },
        "primary": true,
        "source": "declared"
      },
      {
        "business_unit_ref": "bu-commerce",
        "target": { "kind": "service", "external_ref": "svc-checkout-api" },
        "primary": false,
        "source": "declared"
      }
    ],
    "systems": [
      { "external_id": "sys-checkout", "name": "结算系统", "business_domain_ref": "dom-payment" }
    ],
    "services": [
      { "external_id": "svc-checkout-api", "name": "结算 API", "system_ref": "sys-checkout" }
    ],
    "assets": [
      {
        "external_id": "asset-001",
        "machine_id": "machine-002",
        "service_ref": "svc-checkout-api"
      }
    ]
  }
}
```

### 8.4 推断示例（P1）

```json
{
  "business_unit_ref": "bu-commerce",
  "target": {
    "kind": "software_instance",
    "host_ref": "machine-002",
    "anchor_kind": "systemd_unit",
    "anchor_value": "nginx.service"
  },
  "primary": false,
  "source": "inferred",
  "confidence": "medium",
  "derived_from": { "kind": "host", "machine_id": "machine-002" },
  "rule": "host_primary_unit"
}
```

约束：

- `source = inferred` 必须带 `derived_from` 和 `rule`。
- 推断目标类型 `software_instance` / `service_instance` 在 P1 才解析。
- 推断行不能覆盖同 `(unit, target)` 的 `manual` / `declared` 行。

### 8.5 快照 / 增量语义

- `business_units[]` **缺失** = 本帧未声明业务单元，不触发退役推断。
- `business_units[]` **空数组** + `mode = snapshot` = 确认没有业务单元，`origin = declared` 的单元按 `state = retired` 收口；`origin = manual` 的单元不受影响。
- `business_unit_memberships[]` **缺失** = 本帧未声明归属，不触发清扫。
- `business_unit_memberships[]` **空数组** + `mode = snapshot` = 确认没有归属，已有 `declared` 行收口；`manual` / `inferred` 不受影响。
- 增量模式（`mode = delta`）永远不做退役推断，只接受新增 / 更新。

### 8.6 与 `business_catalog` 的关系

`business_catalog` 是旧形态（`business_name` / `system_name` / `service_name`），当前只物化 `ServiceEntity`，且 `business_id` 恒为 `None`。

处理方式：

- 保留兼容解析，移除时间待定。
- 新接入一律使用 `business_domains[]` / `business_units[]` / `business_unit_memberships[]`。
- 不再新增第三种业务目录输入形状。

---

## 9. 读模型与接口

### 9.1 读接口

| 接口 | 用途 |
|---|---|
| `GET /api/business-units` | 业务单元列表，带资产计数与 `unassigned_count` |
| `GET /api/business-units/{id}` | 业务单元详情 + 按资产类型分组 |
| `GET /api/business-units/{id}/memberships` | 该单元的归属明细分页 |
| `GET /api/hosts?business_unit={uuid}` | 按业务单元筛主机 |
| `GET /api/services?business_unit={uuid}` | 按业务单元筛服务 |
| `GET /api/hosts?unassigned=true` | 未归属主机 |
| `GET /api/services?unassigned=true` | 未归属服务 |

### 9.2 写接口（P0）

```text
POST   /api/business-units
PATCH  /api/business-units/{id}
POST   /api/business-units/{id}/retire
PUT    /api/business-memberships
POST   /api/business-memberships:batch
DELETE /api/business-memberships/{id}
```

写接口约束：

- 必须带 actor；由 BFF 从已认证的 `principal.subject` 注入 `X-Actor`。
- 写权限建议要求 `write` 角色（BFF 配置 `atlas.write_roles`，默认 `["write"]`）。
- 手工写入的 membership 固定 `source = manual`，`source_system = null`。
- `PUT` 是 upsert：同一 `(unit, target)` 已有 active 行时更新 primary / weight，不新增行。
- `DELETE` 是关闭：写 `valid_to`，不物理删除。
- 退役仍有 active membership 的单元时返回冲突，要求先迁移。

### 9.3 查询语义

- `business_unit` 参数只接受 UUID；`external_id` 走独立参数 `?external_id=`，两者不混用。
- 未归属用独立布尔参数 `?unassigned=true`，不复用 `business_unit` 参数，避免和 UUID 校验打架。
- 详情返回的资产必须按 `target_kind` 分组，并标注 `is_primary`、`source`、`confidence`。
- 列表计数只统计 active membership（`valid_to IS NULL`）；`unassigned_count` 统计没有任何 active membership 的资产。
- 共享资产只要有一个 active 归属就不算未归属。

### 9.4 UI（P0）

页面放在 `wist-field-web`，新增导航“业务单元”。理由：

- 现有管理页（软件 / 网络 / 退役）都在这里，表格与组件可复用；
- 已有登录态与 `Principal.subject`，写操作有 actor；
- `wist-atlas-web` 是画布外壳，不适合塞管理表格。

P0 页面范围：

- 业务单元列表：名称 / `external_id` / 来源 / 父单元 / 主机数 / 服务数 / 状态；新建、编辑、退役。
- 业务单元详情：主机表（hostname / machine_id / 来源 / primary / 移出）；未归属主机选择器 + 批量归入。
- 未归属主机队列：全局视图，多选 → 归入某个单元。
- 来源标识：手工 / CMDB；手工覆盖可“恢复 CMDB 归属”。
- P0 UI 只做**单主归属**：一次给主机设一个 primary，`weight` 不暴露。
- P0 UI 只操作**主机**；服务 / 集群 / 网段 P1 再补。

BFF 写代理：

- 对 `/api/atlas/*` 继续只放行 GET；写操作逐条显式加路由。
- 每个写路由 `require_principal` + tenant 解析，并注入 `X-Actor`。
- 不放宽通配写；否则整个会写面都对浏览器开门。

### 9.5 UI 文案

- 一律显示 **业务域（架构）** 与 **业务单元（归属）**。
- 禁止两个都简写成“业务”。
- 过滤器与详情页各带一句 hint，例如：
  - 业务域：这个系统属于哪条业务架构
  - 业务单元：这笔资源算谁的账

---

## 10. 与 wist-field-api 的关系

`wist-field-api` 现有的 `business.units`（主机 → 业务单元）是**成本归属配置**，与本文档的 `BusinessUnit` 是同一语义，但当前是第二份权威源。

定稿：

- **Atlas 是归属的唯一权威存储**；当前唯一写入面是手工接口 / `wist-field-web`。
- 当前没有外部声明源；`declared` 预留。将来接入时，外部声明只能作为 `declared` 输入，不能覆盖 `manual`。
- `wist-field-api` 只做**只读或导入**，不反向写 Atlas。
- 两边使用同一个 `external_id`；Atlas 侧作用域是 `(tenant, source_system, external_id)`。
- 归属关系**不下沉数据面**：agentd / wparse 的 label 契约不变，不新增 `tenant_id` / `biz` label。

---

## 11. 常见错误

1. 用 `BusinessUnit` 当服务目录的根 → 共享服务无法归属。
2. 用 `BusinessDomain` 做成本分摊 → 共享资产无处安放，且 domain 是单父。
3. 用 `name` 关联两个维度 → 同名不同对象被并成一个。
4. 把 `host` 直接塞进 domain 树 → 主机是运行资产，不是架构对象。
5. 外部声明同步（未来接入）覆盖 `manual` 归属 → 人工修正丢失。
6. 默认把主机归属继承给服务 → 共享主机上的多个业务被错误归并。
7. 允许“有 membership 但没有 primary” → 成本归属出现空洞。
8. 只给部分 membership 设权重 → 分摊合计不等于 1。
9. 推断不带 `derived_from` / `rule` → 无法解释、无法抑制。
10. 共享主机也向软件实例推断 → 多个业务被错误归并。
11. 忽略抑制表 → 用户否定的推断每次同步又回来。
12. 把 `software_instance` / `service_instance` 放进 P0 → 契约与解析面提前膨胀，P0 失焦。

---

## 12. 分阶段落地

### P0：模型 + 显式归属 + 管理页

- migration：`business_unit` + `business_membership`
- domain：`BusinessUnit` / `BusinessMembership` / `BusinessTargetKind` / `MembershipSource`
- 归属来源：P0 只写 `manual`；`declared` / `inferred` 字段保留，暂不 ingest
- read API：列表、详情、memberships、全部 active 归属
- write API：单元 CRUD / 退役、membership upsert / 关闭
- BFF：显式写路由 + `X-Actor` + `write` 角色
- UI：`wist-field-web` 业务单元页（主机、单 primary、未归属队列）
- **不实施**：`atlas.in.cmdb.v1` ingest、`biz_units` 兼容解析（当前无 CMDB 生产方）

### P1：推断与更多目标

- `source = inferred` 引擎：`host_primary_unit`
- 抑制表 + UI“忽略此推断 / 恢复”
- `software_instance` / `service_instance` 目标解析
- 多归属 / `allocation_weight` UI
- 服务 / 集群 / 网段归属 UI

### P2：治理增强

- `parent_id` 汇总与层级 UI
- 云标签 / 命名空间约定等推断规则
- field-api 历史 `business.units` 导入
- 成本引擎对接（Atlas 只提供归属，不算钱）

---

## 13. 决策记录

| # | 决策 | 结论 |
|---|---|---|
| 1 | BusinessUnit 与 BusinessDomain | 正交，不互相建外键 |
| 2 | 契约形状 | 独立 `business_unit_memberships[]` |
| 3 | 目标引用 | 带 `kind` 的 `target` 对象；复合键用多字段 |
| 4 | v1 目标类型 | `host` / `service` / `cluster` / `network_segment` |
| 5 | P1 目标类型 | `software_instance` / `service_instance` |
| 6 | 归属基数 | N:N + 单 primary + `allocation_weight` |
| 7 | 来源优先级 | `manual > declared > inferred` |
| 8 | 单元属性冲突 | `origin` 列；manual 不被声明覆盖 |
| 9 | `external_id` 作用域 | `(tenant, source_system, external_id)`；创建后不可改 |
| 10 | 权威源 | Atlas 权威存储；当前唯一写入面是手工；`declared` 预留 |
| 11 | 推断方 | P1 由 Atlas 生成；当前没有外部 `inferred` 生产方 |
| 12 | 共享主机推断 | 多 active 单元不推断 |
| 13 | 推断抑制 | 独立 `business_membership_suppression` 表 |
| 14 | 成本口径 | 只读 host 归属；其他类型不参与成本 |
| 15 | 快照 / 退役 | 缺失不推断；空数组 + snapshot 才退役；delta 不推断 |
| 16 | 错误处理 | 结构错误整批拒；单行引用失败跳过并计诊断；重复 `external_id` 整批拒 |
| 17 | 层级 | 契约 `parent_ref`；库内 `parent_id`；不隐式继承 |
| 18 | UI 位置 | `wist-field-web` 新增“业务单元”页 |
| 19 | P0 UI 粒度 | 主机、单 primary；服务 / 集群 / 网段 P1 |
| 20 | 写权限 | BFF `write` 角色；actor = `principal.subject` |
| 21 | 旧字段兼容 | `biz_units` / `biz_unit_ref` 暂按旧语义读取，移除时间待定（A6 挂起） |
