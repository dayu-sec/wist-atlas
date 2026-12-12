# wist-atlas 业务单元（BusinessUnit）落地方案

## 1. 文档目的

本文档把 `BusinessUnit`（业务单元）的模型、契约、接口、UI 与实施计划收敛成一份可执行的落地方案。

它回答：

- 为什么需要业务单元，以及它与 `BusinessDomain` 的边界
- 数据怎么存、契约怎么定、归属怎么判
- P0 做哪些、P1 做哪些、不做什么
- 三个仓（`wist-atlas` / `wist-field-api` / `wist-field-web`）各自改什么
- 验收标准、风险与未决项

细节以以下文档为准：

- 模型与不变量：[`../model/business-unit-model.md`](../model/business-unit-model.md)
- 术语：[`../glossary.md`](../glossary.md)
- 外部输入契约：[`../external-integration/external-input-spec.md`](../external-integration/external-input-spec.md)
- 输入分类与样式：[`../external-integration/input-taxonomy-and-style.md`](../external-integration/input-taxonomy-and-style.md)
- 数据格式总表：[`../../../doc/data-format/atlas-input-format.md`](../../../doc/data-format/atlas-input-format.md)

---

## 2. 背景与现状

### 2.1 现状

- `BusinessDomain` / `SystemBoundary` / `Subsystem` 在领域模型和 `0001` migration 里已经存在。
- 但 `upsert_business` 是 no-op，`list_businesses` 是空实现；`ServiceEntity.business_id` 物化时恒为 `None`。
- 历史契约里有 `biz_units` / `systems` / `services` / `assets`，但**当前没有 CMDB 生产方**，ingest 也只解析旧的 `business_catalog`，从未消费 `biz_units`。
- `wist-field-api` 有一套 `business.units`（主机 → 业务单元），只用于成本归属，明确不数据面下沉。
- 读接口里没有“按业务看资产”的维度；前端也没有业务单元管理页。

### 2.2 问题

现场需要回答两类问题：

1. **架构问题**：这套系统 / 服务属于哪条业务架构？
2. **归属问题**：这台主机、这个集群的成本和责任算谁的？

现有 `BusinessDomain` 只能回答第 1 类，且是单父包含；用它做第 2 类会导致共享资产无法分摊。需要引入一个与架构正交的归属维度。

---

## 3. 目标与非目标

### 3.1 目标

- 把 `BusinessUnit` 做成可落库、可查询、可手工维护的一等对象。
- 支持主机直接归属业务单元，并提供可操作的管理页。
- 契约拆分为 `business_domains` / `business_units` / `business_unit_memberships`，旧字段保留兼容。
- 明确来源优先级：`manual > declared > inferred`。
- 提供未归属视图，推动补录。
- 为 P1 的推断归属与更多目标类型留好模型与契约位。

### 3.2 非目标

- 不在 Atlas 内计算成本；Atlas 只提供归属关系。
- P0 不做 `software_instance` / `service_instance` 目标。
- P0 不做推断引擎；只接受 producer 显式提供的推断行。
- 不重写 `BusinessDomain`，不把业务单元塞进架构树。
- 不把归属关系下沉数据面；agentd / wparse 的 label 契约不变。

---

## 4. 核心概念与边界

| | `BusinessDomain`（业务域） | `BusinessUnit`（业务单元） |
|---|---|---|
| 回答 | 它是什么、属于哪条业务架构 | 它算谁的账 |
| 本质 | 树 / 包含关系 | 维度 / 成员关系 |
| 基数 | 单父，1:N | 多对多，`primary` + `weight` |
| 作用对象 | system / subsystem / service | host / service / cluster / network_segment |
| 继承 | 沿树继承 | 显式声明或标记推断 |
| 权威源 | 架构声明 | declared / manual / inferred |
| 存储 | `business_domain` + `service.business_id` | `business_unit` + `business_membership` |

判定规则（任一条成立即可）：

1. 换掉它，系统 / 服务的设计定义变不变？变 → domain；只是归属 / 成本变 → unit。
2. 一个对象能否同时属于两个？不能 → domain；能（共享资产）→ unit。
3. 是否通过父子包含自动继承？是 → domain；必须显式或标记推断 → unit。

关键不变量（完整清单见模型文档）：

- 两者不互相建外键，允许 N:N。
- 资产清单只来自 membership，不能从 domain 推导。
- `parent_id` 只用于汇总，不产生隐式归属。
- 未归属是合法状态。
- 成本只读 host 归属。

---

## 5. 总体方案

### 5.1 数据流

```mermaid
flowchart LR
  UI[field-web 业务单元页] -->|BFF 写接口| BFF[wist-field-api]
  BFF -->|X-Actor + tenant| AtlasAPI[atlas-api 读写接口]
  AtlasAPI --> Store[(business_unit / business_membership)]
  Store --> Read[读模型: 列表 / 详情 / unassigned]
  Read --> UI
  Reserve[预留：外部声明（当前无）] -. 未启用 .-> AtlasAPI
  Store -. P1 .-> Infer[推断引擎 + 抑制表]
```

### 5.2 权威与优先级

- **Atlas 是归属的唯一权威存储**；当前唯一写入面是手工接口 / 页面。
- 当前没有外部声明源；`declared` 是预留来源，接入后也不能覆盖 `manual`。
- `wist-field-api` 只读或导入，不反向写 Atlas。
- 优先级：

```text
manual > declared > inferred
```

- `origin = manual` 的单元：声明同步只补空字段，不覆盖已有值，也不能替它退役。
- 手工编辑 `origin = declared` 的单元时，第一次编辑即翻转为 `manual`；这是“人工修正优先”的代价。

### 5.3 推断（P1）

- 推断行写同一张 `business_membership`，`source = inferred`。
- 必须带 `derived_from` + `rule`；否则不允许写入。
- Atlas 是主要推断方；也接受 producer 显式提供的推断行。
- 共享主机（多个 active 单元）不向下级推断。
- 错误推断用独立抑制表拦截，避免每次同步又回来。
- 成本只读 host 归属；推断到服务 / 软件实例的归属只用于视图与责任。

---

## 6. 数据模型

### 6.1 `business_unit`

| 字段 | 说明 |
|---|---|
| `business_unit_id` | 内部主键 |
| `tenant_id` | 租户 |
| `source_system` | 声明来源；手工可为空 |
| `external_id` | 来源内稳定键；创建后不可改 |
| `origin` | `manual` / `declared` |
| `parent_id` | 可选层级，仅汇总 |
| `name` | 展示名 |
| `state` | `active` / `retired` |
| `created_at` / `updated_at` | 时间 |

唯一约束：`(tenant_id, source_system, external_id) WHERE external_id IS NOT NULL`。

### 6.2 `business_membership`

| 字段 | 说明 |
|---|---|
| `membership_id` | 内部主键 |
| `tenant_id` | 租户 |
| `business_unit_id` | 所属业务单元 |
| `target_kind` | `host` / `service` / `cluster` / `network_segment` |
| `target_id` | 解析后的内部 UUID |
| `source` | `declared` / `manual` / `inferred` |
| `source_system` | 声明 / 推断来源 |
| `confidence` | `high` / `medium` / `low` |
| `is_primary` | 主归属 |
| `allocation_weight` | 分摊权重，仅 host 参与成本 |
| `derived_from_kind` / `derived_from_id` / `rule` | 推断依据，`inferred` 必填 |
| `valid_from` / `valid_to` | 有效期；关闭写 `valid_to` |

约束：

- 同一 `(tenant, unit, target_kind, target_id)` 只有一个 active 行。
- 同一 `target` 最多一个 active primary；host 有归属时必须恰好一个。
- 权重全有全无，合计为 1；仅 host 参与成本。
- `inferred` 必须带 `derived_from` + `rule`。

### 6.3 目标引用键

| `target.kind` | 契约必填字段 | 解析为 |
|---|---|---|
| `host` | `machine_id`（回退 `cloud_instance_id`） | `host_inventory.host_id` |
| `service` | `external_ref` | `service_entity.service_id` |
| `cluster` | `external_id` | `cluster_inventory.cluster_id` |
| `network_segment` | `external_id` | `network_segment.segment_id` |
| `software_instance`（P1） | `host_ref` + `anchor_kind` + `anchor_value` | `software_instance` 稳定锚点 |
| `service_instance`（P1） | `service_ref` + `host_ref` + 实例稳定键 | `service_instance.instance_id` |

内部 API / UI 用 `{ "kind": "host", "id": "<uuid>" }`；外部 producer 只给稳定键。

### 6.4 推断抑制（P1）

```text
business_membership_suppression (
  tenant_id,
  business_unit_id,
  target_kind,
  target_id,
  rule,
  suppressed_by,
  suppressed_at,
  PRIMARY KEY (tenant_id, business_unit_id, target_kind, target_id, rule)
)
```

推断写入前先查抑制表；命中跳过。抑制只影响 `inferred`。

---

## 7. 契约（预留）

> 当前没有 CMDB 生产方，P0 **不实现**本节对应的 ingest。
> 以下字段只为未来外部声明接入预留；现阶段业务单元只通过 Atlas 手工接口创建。

### 7.1 字段命名

| 契约字段 | 目标对象 | 说明 |
|---|---|---|
| `business_domains[]` | `BusinessDomain` | 架构树根 |
| `business_units[]` | `BusinessUnit` | 归属维度 |
| `business_unit_memberships[]` | `BusinessMembership` | 独立归属段 |
| `biz_units[]` | `BusinessDomain` | 旧别名，移除时间待定 |
| `systems[].business_domain_ref` | `BusinessDomain` | 替代旧 `biz_unit_ref` |
| `biz_unit_ref` | `BusinessDomain` | 旧别名，兼容读取 |

### 7.2 请求示例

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
      { "external_id": "asset-001", "machine_id": "machine-002", "service_ref": "svc-checkout-api" }
    ]
  }
}
```

推断示例（P1）：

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

### 7.3 快照 / 增量 / 错误

| 场景 | 行为 |
|---|---|
| `business_units` 缺失 | 不触发退役推断 |
| `business_units` 空数组 + `snapshot` | 只退役 `origin = declared` 的单元 |
| `business_unit_memberships` 缺失 | 不触发清扫 |
| `business_unit_memberships` 空数组 + `snapshot` | 收口 `declared` 行；`manual` / `inferred` 不受影响 |
| `delta` 模式 | 永远不推断退役 |
| 结构错误 / 重复 `external_id` | 整批拒绝 |
| 单行目标解析失败 | 跳过并计入 `unresolved_*` 诊断 |

---

## 8. 接口设计

### 8.1 读接口

| 接口 | 用途 |
|---|---|
| `GET /api/business-units` | 列表 + 资产计数 + `unassigned_count` |
| `GET /api/business-units/{id}` | 详情 + 按类型分组 |
| `GET /api/business-units/{id}/memberships` | 归属明细分页 |
| `GET /api/hosts?business_unit={uuid}` | 按单元筛主机 |
| `GET /api/services?business_unit={uuid}` | 按单元筛服务 |
| `GET /api/hosts?unassigned=true` | 未归属主机 |
| `GET /api/services?unassigned=true` | 未归属服务 |

### 8.2 写接口（P0）

```text
POST   /api/business-units
PATCH  /api/business-units/{id}
POST   /api/business-units/{id}/retire
PUT    /api/business-memberships
POST   /api/business-memberships:batch
DELETE /api/business-memberships/{id}
```

规则：

- 写请求必须带 actor。
- 手工写入的 membership 固定 `source = manual`。
- `PUT` 是 upsert；`DELETE` 是关闭（写 `valid_to`）。
- 退役仍有 active membership 的单元返回冲突。
- `external_id` 创建后不可改。

### 8.3 鉴权与租户

- BFF 从已认证的 `principal.subject` 注入 `X-Actor`；浏览器不填 actor。
- 写权限建议要求 `write` 角色（BFF 配置 `atlas.write_roles`，默认 `["write"]`）。
- 所有读写都按 tenant 隔离；跨租户返回 404 或 403，不泄露存在性。

### 8.4 错误码

| 场景 | 状态 |
|---|---|
| 目标引用无法解析 | 422 / 诊断计数 |
| `external_id` 重复 | 409 |
| 退役仍有归属 | 409 |
| 缺 actor / 角色不足 | 401 / 403 |
| 租户不匹配 | 403 / 404 |
| 权重不合法 / primary 冲突 | 400 |

---

## 9. UI 设计

### 9.1 位置

`wist-field-web` 新增导航“业务单元”。不放在 `wist-atlas-web`：后者是画布外壳，不适合管理表格。

### 9.2 P0 页面（组视角）

结构对齐 Azure AD 组成员 / 腾讯云 CAM 用户组：**左栏单元、右栏当前单元的成员与未归属池**。
归属关系按「组 = 业务单元、成员 = 主机」呈现，不做通用批量操作工具条。

**左栏：业务单元**

- 每行：名称、主机数；已退役带红色徽标
- 新建：名称 + 可选 `external_id`（创建后不可改）
- 选中行后卡头出现「改名 / 退役」；改名按需展开一行输入，不常驻表单

**右栏：当前单元**

- 两个视图（tab，带数量）：`成员` / `未归属`
- 成员表：hostname / machine_id / 来源 / 移出
- 未归属：搜索 + 全选当前结果 + 逐台勾选，底部「已选 N 台 → 加入「X」」
- 加入成功后自动切回成员视图；移出后主机回到未归属池
- 已退役单元只有成员视图（不能加主机）

### 9.3 交互规则

- P0 只做单主归属：一次给主机设一个 primary，不暴露 weight。
- 给已有 primary 的主机换单元：先确认，再关闭旧 primary、创建新 primary。
- 退役有主机挂着的单元：阻断，提示先迁移。
- 写失败：保留用户选择，显示错误，不静默丢弃。
- 页面一次最多加载 500 台主机 / 500 条归属；达到上限时提示用搜索缩小范围（服务端过滤待补）。
- 推断（P1）：显示“推断”徽标，提供“忽略此推断 / 恢复”。

### 9.4 结构视图（网络 / 主机 / 服务）

- 数据来自 atlas 的 `GET /api/business-units/{id}/topology`（BFF 的 `/api/atlas/*` GET 通配代理，无需新增写路由）。
- 按业务单元的 host 归属展开，只读：
  - 节点：`network_domain` / `network_segment` / `host` / `service`；
  - 边：`network_domain_assoc` / `host_network_assoc` / `host_service_assoc`。
- 网络只取物理层（`host_network_assoc.layer = physical`）；容器桥 / overlay 不进结构图。
- 单次最多处理 200 台主机；超出时 `metadata.truncated = true`，页面给出提示。
- 主机 → 服务实例的回查覆盖 `Process` / `Container` / `Pod` 三类绑定；k8s 容器里的监听端口按「命名空间 + 工作负载」识别为 `Application` 服务（见 `external-input-spec`）。
- 独立页面呈现（`#/business/structure?unit=<id>`），从单元页的「结构视图」进入；切换单元与刷新都会重新拉取。
- 竖向分层：自下而上为 网域（VPC）→ 网段 → 主机 → 服务；每层按可用宽度分列，放不下换行。卡片里放不下，不要在单元页右栏内嵌。
- 节点自身的基础组件（k8s / 容器运行时 / 监控 agent / sshd / chronyd / systemd* 等）默认被「只看业务服务」开关隐藏（默认勾选）；取消勾选后显示，并用灰色卡片与业务服务（琥珀色）区分，图例给出系统服务数量。

### 9.5 BFF 写代理

- `/api/atlas/*` 继续只放行 GET。
- 写操作逐条显式加路由，不能放宽通配。
- 每个写路由：`require_principal` + tenant 解析 + 注入 `X-Actor`。

---

## 10. 实施计划

### 10.1 P0

| # | 工作包 | 仓 / 路径 | 产出 | 验收 |
|---|---|---|---|---|
| 1 | migration | `wist-atlas/crates/atlas-storage/migrations` | `0022_business_unit` | 全量重放通过；已有库可升级 |
| 2 | domain | `atlas-domain` | `BusinessUnit` / `BusinessMembership` / 枚举 | 编译 + 单测 |
| 3 | storage | `atlas-storage` | trait + postgres/memory 实现 | 读写 / 唯一约束测试 |
| 4 | read API | `atlas-app` | 列表 / 详情 / memberships / 全部 active 归属 | API 测试 + OpenAPI |
| 5 | write API | `atlas-app` | 单元 CRUD / 退役 / membership upsert / 关闭 | 鉴权 / 冲突 / 测试 |
| 6 | BFF | `wist-field-api` | 显式写路由 + `X-Actor` + `write` 角色 | 代理 / 403 / 租户测试 |
| 7 | UI | `wist-field-web` | 业务单元页（主机、单 primary、未归属） | build + 手工回归 |
| 8 | 文档 / fixture | `wist-atlas/doc` | 契约、模型、方案同步 | glossary sync 幂等 |

> `atlas.in.cmdb.v1` ingest **不在 P0**：当前没有 CMDB 生产方。未来接入时再加解析与快照语义。

### 10.2 存量导入（field-api `business.units`）

一次性脚本：`scripts/import_field_api_business_units.py`。

- 输入：`field-api.toml` 的 `[[business.units]]`。
- 匹配：`agents` 是 VM 的 `agent` label；Atlas `/api/hosts` 输出 `agentId`
  来自 `host_agent_identity`（只由 edge 帧写，云侧不覆盖；历史数据从 edge
  `ingest_scope` 回填）。
- 只做 best-effort：纯云主机没有 agent（`agentId` 为空）或对不上时列 unmatched，
  不按名字硬套。
- 业务单元按 `externalId = unit.id` 复用；归属写 `manual` + `primary=true`。
- 主机已有 active 归属默认跳过；`--overwrite` 才改归。
- `--dry-run` 先看计划。

```bash
WIST_ATLAS_TOKEN=... python3 scripts/import_field_api_business_units.py \
  --base-url http://127.0.0.1:18080 \
  --tenant <cust_id> \
  --config /path/to/field-api.toml \
  --dry-run
```

### 10.3 P1

- 推断引擎 `host_primary_unit` + 抑制表 + UI 忽略 / 恢复。
- `software_instance` / `service_instance` 目标解析。
- 多归属 / 权重 UI。
- 服务 / 集群 / 网段归属 UI。

### 10.4 P2

- `parent_id` 汇总与层级 UI。
- 云标签 / 命名空间约定等推断规则。
- field-api 历史 `business.units` 导入。
- 成本引擎对接（Atlas 只提供归属，不算钱）。

---

## 11. 测试与验收

### 11.1 契约与解析

- `cargo test -p atlas-domain --test atlas_input_fixtures`
- 新 fixture：`business_domains` / `business_units` / `business_unit_memberships` 全字段。
- 目标解析：host / service / cluster / network_segment 各一条。
- 旧字段兼容（未来接入时）：`biz_units` / `biz_unit_ref` 落 `BusinessDomain`，不落 `BusinessUnit`。

### 11.2 归属规则

- `manual > declared > inferred`。
- `origin = manual` 不被 declared 覆盖。
- 快照空数组只退役 `declared`，不动 `manual`。
- 重复 `external_id` 整批拒绝。
- host 有归属时恰好一个 primary；权重全有全无且合计 1。

### 11.3 接口与 UI

- 读接口：列表 / 详情 / 过滤 / unassigned。
- 写接口：创建 / 编辑 / 退役 / 归入 / 移出；401 / 403 / 409。
- BFF：写路由只对显式路径开放；`X-Actor` 正确注入。
- UI：新建单元 → 归入主机 → 未归属队列减少 → 详情可见；退役有主机单元被阻断。

### 11.4 回归

- 现有 `/api/hosts` / `/api/services` / 拓扑接口行为不变。
- 迁移全量重放（Atlas 每次启动重放）在已有库上通过。
- 旧 `biz_units` producer 不报错、不丢业务域（未来接入时）。

---

## 12. 风险与对策

| 风险 | 对策 |
|---|---|
| 旧 producer 仍发 `biz_units` | 兼容读取；只映射 `BusinessDomain`；打 warning |
| 手工归属被同步覆盖 | `origin` + 优先级 + 测试 |
| 共享主机推断错误 | 多 active 单元不推断；抑制表 |
| 主机 + 软件实例重复计账 | 成本只读 host 归属 |
| BFF 写面过大 | 显式路由，不放宽通配 |
| 迁移全量重放失败 | `IF NOT EXISTS`；已有库回归 |
| UI 范围膨胀 | P0 只做主机、单 primary |
| `external_id` 跨源撞车 | `(tenant, source_system, external_id)` |
| 推断结果过期 | 主机归属变化时重算；关闭旧 inferred |

---

## 13. 未决 / 后续

- 外部声明接入（当前没有 CMDB 生产方，暂缓）。
- 旧字段 `biz_units` / `biz_unit_ref` 的移除时间（当前挂起）。
- `service_instance` 的稳定键定义（P1）。
- 多归属 / 权重 UI 的具体交互（P1）。
- field-api 历史 `business.units` 的导入方式（P2）。
- 成本引擎如何消费 host 归属（P2）。
- `BusinessUnit` 是否加入 `ObjectKind`（后续，需先处理 `ObjectKind::Business` 命名）。

---

## 14. 决策记录

| # | 决策 | 结论 |
|---|---|---|
| 1 | BusinessUnit 与 BusinessDomain | 正交，不互相建外键 |
| 2 | 契约形状 | 独立 `business_unit_memberships[]` |
| 3 | 目标引用 | 带 `kind` 的 `target` 对象 |
| 4 | v1 目标类型 | `host` / `service` / `cluster` / `network_segment` |
| 5 | P1 目标类型 | `software_instance` / `service_instance` |
| 6 | 归属基数 | N:N + 单 primary + `allocation_weight` |
| 7 | 来源优先级 | `manual > declared > inferred` |
| 8 | 单元属性冲突 | `origin`；manual 不被声明覆盖 |
| 9 | `external_id` 作用域 | `(tenant, source_system, external_id)`；创建后不可改 |
| 10 | 权威源 | Atlas 权威存储；当前唯一写入面是手工；`declared` 预留 |
| 11 | 推断方 | P1 由 Atlas 生成；当前没有外部 `inferred` 生产方 |
| 12 | 共享主机推断 | 多 active 单元不推断 |
| 13 | 推断抑制 | 独立 suppression 表 |
| 14 | 成本口径 | 只读 host 归属 |
| 15 | 快照 / 退役 | 缺失不推断；空数组 + snapshot 才退役；delta 不推断 |
| 16 | 错误处理 | 结构错误整批拒；单行失败跳过并计诊断；重复 ID 整批拒 |
| 17 | 层级 | `parent_ref` / `parent_id`，不隐式继承 |
| 18 | UI 位置 | `wist-field-web` 新增“业务单元”页 |
| 19 | P0 UI 粒度 | 主机、单 primary；其余 P1 |
| 20 | 写权限 | BFF `write` 角色；actor = `principal.subject` |
| 21 | 旧字段兼容 | 暂按旧语义读取，移除时间待定 |

---

## 15. 参考文档

- [`../model/business-unit-model.md`](../model/business-unit-model.md)
- [`../glossary.md`](../glossary.md)
- [`../external-integration/external-input-spec.md`](../external-integration/external-input-spec.md)
- [`../external-integration/input-taxonomy-and-style.md`](../external-integration/input-taxonomy-and-style.md)
- [`../../../doc/data-format/atlas-input-format.md`](../../../doc/data-format/atlas-input-format.md)
- [`./development-plan.md`](./development-plan.md)
- [`./execution-plan.md`](./execution-plan.md)
- [`./todo-backlog.md`](./todo-backlog.md)
