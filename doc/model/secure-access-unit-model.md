# wist-atlas SecureAccessUnit 访问授权模型

## 1. 文档目的

本文档定义 `wist-atlas` 中的 `SecureAccessUnit`（安全访问单元）及其成员关系，目标是把“安全访问授权”的地址集合固定成一套**可判定、可落库、可查询、可导出、可审计**的模型，并明确它与 `BusinessUnit`（业务单元）、`NetworkSegment`（网段）、云安全组之间的边界。

本文档回答：

- 安全访问单元是什么，不是什么
- 它和业务单元、网段、云安全组的边界在哪里
- 成员以什么为锚（主机还是 IP），生效 IP 集合如何解析
- 从业务单元导入的语义（快照 / 跟踪、如何“更细”）
- 空集合、漂移、退役与审计的口径
- 接口与分阶段落地

本文档不定义：防火墙 / 网关 / 安全组的具体规则语言，也不定义端口、协议、方向、动作。这些属于下游策略消费者。

相关文档：

- [`../glossary.md`](../glossary.md)
- [`business-unit-model.md`](./business-unit-model.md)
- [`host-pod-network-topology-model.md`](./host-pod-network-topology-model.md)
- [`host-inventory-and-runtime-state.md`](./host-inventory-and-runtime-state.md)
- [`../architecture/security-and-access-control-architecture.md`](../architecture/security-and-access-control-architecture.md)
- [`../architecture/network-modeling-analysis.md`](../architecture/network-modeling-analysis.md)

---

## 2. 核心结论

一句话：

- `BusinessUnit` 回答“这笔资源算谁的账”。
- `SecureAccessUnit` 回答“这一组地址作为一个策略整体被授权”。
- `NetworkSegment` 是网络事实边界，不表达授权。
- 云安全组是绑在单实例上的云侧对象，不等于本模型。

三条硬规则：

1. **授权要显式、可审计、fail-closed**；不允许授权集合在无人确认的情况下静默变化。
2. **成员锚在“产生 IP 的东西”上**（纳管主机或字面地址），授权消费的是解析后的地址集合，但集合必须显式刷新与留痕。
3. **安全访问单元只表达地址集合**；端口、协议、方向、动作归下游策略，不塞进单元。

---

## 3. 为什么必须和业务单元分开

### 3.1 回答的问题不同

- 业务单元是**归属维度**：一个资产算哪条业务线，用于成本与责任。
- 安全访问单元是**授权维度**：一组地址一起被允许或拒绝，用于访问控制。

一个业务单元可能对应多个安全访问单元（更细）；一个安全访问单元也可能横跨多个业务单元（共享网关、共享出口）。两者是多对多，不建模成父子。

### 3.2 变更语义不同

业务单元调整是组织 / 预算行为，可以频繁变化；安全授权变化是安全事件，必须有人负责、可追溯。

如果让授权“实时跟随业务单元”，就会出现“财务改了归属，防火墙放行集合跟着变”。这是隐式耦合，属于安全红线。

### 3.3 权威源不同

业务单元的权威源是归属声明（当前为手工，未来可能接 CMDB）；安全访问单元的权威源是**授权意图**，由安全 / 运维显式维护，业务单元只能作为**导入种子**。

### 3.4 与网段、安全组的边界

| 对象 | 回答 | 与本模型的关系 |
|---|---|---|
| `SecureAccessUnit` | 哪些地址被一起授权 | 本模型 |
| `BusinessUnit` | 这笔资源算谁的账 | 仅作为导入种子，不联动 |
| `NetworkSegment` / `NetworkDomain` | 网络事实边界（CIDR / VPC） | IP 解析的上下文，不表达授权 |
| 云安全组（`HostCloudAttributes.security_group_ids`） | 单实例在云侧绑定的防火墙对象 | 下游消费者之一，不复制进本模型 |

---

## 4. 定义

### 4.1 SecureAccessUnit（安全访问单元）

表示一组**命名的地址集合**，作为一个整体被授权。统一含义：

- 有 `name` 和 `purpose`（给人看的用途），不承载端口 / 协议 / 方向。
- 成员可以是纳管主机（host 锚），也可以是字面 IP / CIDR。
- 可以从某个业务单元**导入**成员作为种子，导入后可以进一步细化。
- 产出给下游（防火墙、网关白名单、云安全组等）；Atlas 只存储与推导，不执行。

### 4.2 SecureAccessMember（安全访问成员）

表示单元里的一条**授权意图**：

- `target_kind = host`：锚在纳管主机上，可带网卡 / 网段 / 地址类别过滤，生效时解析成 IP。
- `target_kind = ip`：字面单个地址，用于非纳管主机或外部地址。
- `target_kind = cidr`：字面地址段。

成员有 `state`：

- `active`：参与生效集合。
- `excluded`：被显式剔除（“导入后更细”的落点）。保留行以抑制重复导入，不参与生效集合。

### 4.3 生效 IP 集合（Effective IP Set）

由成员**解析**得到、真正交给下游的地址列表。它是投影，不是成员本身：

- host 成员 → 该主机当前地址（按地址类别与网卡 / 网段过滤）；
- 字面成员 → 直接写入；
- 扣除 `excluded`，规范化并去重。

### 4.4 判定规则

1. **问“这是不是一起被授权的”？** 是 → `SecureAccessUnit`；问“算谁的账” → `BusinessUnit`。
2. **是否需要携带端口 / 协议 / 动作？** 是 → 那是下游策略，不是本模型。
3. **主机关联来源是否是网络事实？** 是（VPC / 子网边界）→ `NetworkSegment`；是（允许谁访问）→ `SecureAccessUnit`。

---

## 5. 对象模型

```mermaid
flowchart TD
  BU["BusinessUnit<br/>归属维度"] -->|"导入种子（snapshot）"| SAU["SecureAccessUnit<br/>访问授权单元"]
  SAU --> M["SecureAccessMember<br/>授权意图"]
  M -->|host 锚| H["HostInventory<br/>纳管主机"]
  M -->|字面| A["ip / cidr"]
  H --> NA["HostNetAssoc<br/>物理层地址"]
  H --> CA["HostCloudAttributes<br/>云侧 private/public"]
  H --> EIP["ElasticIp<br/>弹性公网"]
  NA --> NS["NetworkSegment<br/>网段边界"]
  SAU -->|解析| ES["生效 IP 集合"]
  ES -->|pinned| P["下游：防火墙 / 网关 / 安全组"]
  ES -->|tracking| P
```

### 5.1 `SecureAccessUnit`

```text
SecureAccessUnit {
  unit_id                   uuid
  tenant_id                 uuid
  name                      string
  purpose                   string?      // 授权用途，给人看，不参与计算
  source_system             string?      // 可对齐外部声明源
  code                      string?      // 单元编码（业务键，人类可读）；创建后不可改
  origin                    string       // manual | imported
  source_business_unit_id   uuid?        // 仅 imported 时；只做溯源，不建强外键
  eval_mode                 string       // pinned | tracking
  state                     string       // active | retired
  created_at                datetime
  updated_at                datetime
}
```

字段语义：

- `origin`：
  - `manual`：Atlas 手工创建 / 维护。
  - `imported`：由某个业务单元导入创建；`source_business_unit_id` 记录种子来源，但**不随业务单元自动变化**。
- `source_business_unit_id`：导入溯源。**弱引用**，业务单元退役不级联删除本单元。
- `eval_mode`：
  - `pinned`（默认）：下游消费的是**已确认的生效快照**；重新解析只产生差异建议，需显式确认才替换快照。
  - `tracking`：下游每次读取都实时解析（P2 才开放）。
- `code` 是单元编码（人类可读的业务键），不是外部系统给的 id：Atlas 是权威源，
  它只负责给导出/对账提供一个稳定且可读的引用。作用域 `(tenant_id, COALESCE(source_system, ''), code)`；
  创建后不可改，所以改名不影响已经绑定它的下游。没有设置时导出退回内部 UUID。
- `state = retired`：不再接受新成员，导出返回空集合（见 fail-closed）。

### 5.2 `SecureAccessMember`

```text
SecureAccessMember {
  member_id                uuid
  tenant_id                uuid
  unit_id                  uuid
  target_kind              string       // host | ip | cidr
  host_id                  uuid?        // target_kind = host
  addr                     string?      // target_kind = ip | cidr；host 成员为 NULL
  address_family           string?      // ipv4 | ipv6；host 成员为 NULL（解析时再定）
  address_classes          string[]     // host 成员的地址类别过滤，默认 {private}
  iface_name               string?      // host 成员：只取某网卡
  segment_id               uuid?        // host 成员：只取某网段
  source                   string       // manual | imported
  source_business_unit_id  uuid?        // imported 溯源
  state                    string       // active | excluded
  valid_from               datetime
  valid_to                 datetime?    // 为空表示当前有效
  created_at               datetime
  updated_at               datetime
}
```

字段语义：

- `target_kind`：
  - `host`：`host_id` 必填，`addr` 为空；生效时解析主机地址。
  - `ip` / `cidr`：`addr` 必填，`host_id` 为空；`address_family` 必填。
- `address_classes`（仅 host 成员）：默认 `{private}`。可加 `public` / `elastic`；**默认不授权公网 / EIP**，避免顺手放大授权面。
- `iface_name` / `segment_id`（仅 host 成员）：把 host 成员的粒度收细到“某张网卡 / 某个网段”。
- `source`：
  - `manual`：手工维护（含手工追加的字面地址、手工改的过滤条件）。
  - `imported`：由业务单元导入生成，带 `source_business_unit_id` 溯源。
- `state = excluded`：从生效集合中剔除，但保留行；重新导入时命中同一身份键不会“复活”。
- `valid_from` / `valid_to`：与 `ValidityWindow` 同语义；关闭写 `valid_to`，不物理删除。

### 5.3 枚举

```text
UnitOrigin       = manual | imported
EvalMode         = pinned | tracking
UnitState        = active | retired
MemberTargetKind = host | ip | cidr
AddressClass     = private | public | elastic | unknown
MemberSource     = manual | imported
MemberState      = active | excluded
```

### 5.4 约束与索引

```sql
CREATE TABLE secure_access_unit (
    unit_id UUID PRIMARY KEY,
    tenant_id UUID NOT NULL,
    name TEXT NOT NULL,
    purpose TEXT,
    source_system TEXT,
    code TEXT,
    origin TEXT NOT NULL,
    source_business_unit_id UUID,
    eval_mode TEXT NOT NULL DEFAULT 'pinned',
    state TEXT NOT NULL,
    pinned_snapshot JSONB,
    pinned_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL
);

-- 与业务单元一致的 code 归一规则：手工单元的 source_system 为 NULL。
CREATE UNIQUE INDEX idx_secure_access_unit_code_norm
    ON secure_access_unit (tenant_id, (COALESCE(source_system, '')), code)
    WHERE code IS NOT NULL;

CREATE TABLE secure_access_member (
    member_id UUID PRIMARY KEY,
    tenant_id UUID NOT NULL,
    unit_id UUID NOT NULL REFERENCES secure_access_unit(unit_id),
    target_kind TEXT NOT NULL,
    host_id UUID,
    addr TEXT,
    address_family TEXT,
    address_classes TEXT[],
    iface_name TEXT,
    segment_id UUID,
    source TEXT NOT NULL,
    source_business_unit_id UUID,
    state TEXT NOT NULL,
    valid_from TIMESTAMPTZ NOT NULL,
    valid_to TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL
);

-- 同一身份在一个单元里只有一行（active 与 excluded 共用一行，靠 state 切换）。
CREATE UNIQUE INDEX idx_secure_access_member_identity
    ON secure_access_member (
        tenant_id,
        unit_id,
        target_kind,
        (COALESCE(host_id, '00000000-0000-0000-0000-000000000000'::uuid)),
        (COALESCE(addr, '')),
        (COALESCE(iface_name, '')),
        (COALESCE(segment_id, '00000000-0000-0000-0000-000000000000'::uuid))
    )
    WHERE valid_to IS NULL;

CREATE INDEX idx_secure_access_member_unit
    ON secure_access_member (tenant_id, unit_id) WHERE valid_to IS NULL;

CREATE INDEX idx_secure_access_member_host
    ON secure_access_member (tenant_id, host_id) WHERE host_id IS NOT NULL;

CREATE INDEX idx_secure_access_member_source_bu
    ON secure_access_member (tenant_id, source_business_unit_id)
    WHERE source_business_unit_id IS NOT NULL;
```

应用层还需要做数据库索引表达不了的校验：

- `target_kind = host` 时 `host_id` 必填、`addr` 为空；`target_kind = ip | cidr` 时 `addr` 必填、`host_id` 为空。
- `target_kind = ip | cidr` 时 `address_family` 必填；`cidr` 必须归一化成网络地址。
- `source = imported` 时必须带 `source_business_unit_id`；`source = manual` 时该字段为空。
- `state = excluded` 只对导入成员有意义；手工成员可直接关闭（`valid_to`）。
- 单元 `state = retired` 时拒绝新增 / 激活成员。

---

## 6. 不变量

以下规则必须写进校验与 review checklist：

1. `SecureAccessUnit` 与 `BusinessUnit` / `BusinessDomain` / `NetworkSegment` 正交；不得互相建强外键。
2. 生效 IP 集合只能来自成员解析（host 解析 + 字面成员），不得从业务单元或业务域直接推导。
3. **空生效集合 = 拒绝全部（fail-closed）**；禁止把空集合解释成“不限制”。
4. host 成员的默认 `address_classes = {private}`；`public` / `elastic` 必须显式打开。
5. 默认只取物理层地址；容器桥、overlay、veth 等噪声层不进入授权集合。
6. 生效集合必须规范化：IPv4 / IPv6 分开，CIDR 归一到网络地址，按地址去重。
7. `excluded` 成员保留行，不物理删除；重新导入不得让被剔除的成员复活。
8. 已退役单元不产生新成员，导出返回空集合。
9. 导入成员必须带 `source_business_unit_id`；手工成员不得被导入逻辑覆盖。
10. `code` 创建后不可修改；改名可以，改身份键不行。
11. 跨租户不可见；所有查询与解析都带 `tenant_id`。
12. `pinned` 单元的生效快照只能通过显式确认操作更新；重新解析本身不改快照。
13. 授权集合变化必须留审计（actor / 时间 / 前后集合）。

---

## 7. 地址解析（host 成员 → IP）

host 成员的解析顺序与口径：

1. **观测地址（首选）**：`HostNetAssoc` 中 `validity.valid_to IS NULL` 且 `layer = physical` 的 `ip_addr`，按 `iface_name` / `segment_id` 过滤，归类 `private`。
2. **云侧内网地址（兜底 / 并集）**：`HostCloudAttributes.private_ips`，归类 `private`；与观测地址去重。
3. **云侧公网地址（opt-in）**：`HostCloudAttributes.public_ips`，归类 `public`；仅在 `address_classes` 含 `public` 时纳入。
4. **弹性 IP（opt-in）**：绑定到该主机且 `status = Bound` 的 `ElasticIp`，归类 `elastic`；仅在 `address_classes` 含 `elastic` 时纳入。
5. 最后按 `address_classes` 过滤、按地址去重、按 family 归类。

取舍：

- 观测地址是“机器实际在用”；云侧声明地址作为兜底，避免纯 IDC 主机没有观测时漏授权。
- 但两者冲突时以**观测**为准；被观测推翻的云侧地址不进入生效集合，并计入诊断。
- 每条生效地址都要记录来源（`observed | cloud | elastic | manual`）与观测时间，进入快照。

主机退役 / 地址消失：

- `HostInventory.stale_at` 非空时，其 host 成员不进入生效集合，并在差异中标记为 `host_stale`。
- 主机地址变化时，`pinned` 模式只在差异里体现，不自动替换快照。

---

## 8. 从业务单元导入（种子 + 细化）

### 8.1 导入语义

导入 = 以业务单元的 **active host membership**（`target_kind = host`）为选择器生成 host 成员：

- 默认 `mode = snapshot`：导入时固化成员；之后业务单元变化不自动改本单元。
- 重新导入是**显式操作**：先算差异（新增 / 移除 / 主机漂移），确认后才落库。
- 不做默认的实时跟随；`tracking` 是 P2 的可选能力，且必须标注为“跟踪型单元”。

### 8.2 如何“更细”

导入之后，在同一单元内继续收细：

| 需求 | 手段 |
|---|---|
| 只要某张网卡 | host 成员设 `iface_name` |
| 只要某个网段 | host 成员设 `segment_id` |
| 只授权私网，不授权公网 / EIP | host 成员 `address_classes = {private}`（默认即如此） |
| 剔除个别主机 | 该 host 成员 `state = excluded` |
| 追加业务单元覆盖不到的外部地址 | 新增 `source = manual` 的 `ip` / `cidr` 成员 |

`excluded` 的关键作用：它是“更细”的减法，同时抑制重新导入时把被剔除的成员又加回来。

### 8.3 幂等与去重

- 导入身份键：`(unit_id, target_kind=host, host_id, iface_name, segment_id)`。
- 同一主机被多个业务单元导入到同一单元时，按身份键去重；`source_business_unit_id` 记录首个人源，其余记入审计诊断。
- 手工成员与导入成员身份键冲突时，手工优先，导入跳过并计诊断。

### 8.4 快照 / 差异

- 重新导入生成 diff：`added` / `removed` / `drifted`（主机仍归属但地址变了）。
- `removed` 默认不自动收口，需确认；确认后写 `valid_to` 或 `state = excluded`。
- diff 结果进入审计，便于回答“为什么这次授权变多了”。

---

## 9. 生命周期、漂移与 fail-closed

### 9.1 fail-closed

- `active` 单元解析出 0 个地址 = 授权集合为空 = **拒绝全部**。
- 下游契约必须携带 `empty_means: deny`，禁止把空列表当“不限制”。
- 单元 `retired` 导出空集合，同样是拒绝全部。

### 9.2 漂移

| 事件 | pinned 模式 | tracking 模式（P2） |
|---|---|---|
| 主机新增网卡 / IP | 差异告警，不自动改快照 | 生效集合随之变化 |
| 主机退役 / stale | 从差异中剔除，标记 | 实时剔除 |
| 业务单元归属变化 | 不影响已有成员 | 若为跟踪型则实时变化 |
| 被授权主机离线 | 仍按快照授权，但告警 | 实时剔除（风险更高） |

### 9.3 退役

- 单元退役：拒绝新成员，已有成员按有效期收口，导出空集合。
- 成员退役 / 主机退役：写 `valid_to` 或标记 stale，不物理删除。

### 9.4 审计

每次以下动作都要落审计快照（actor / 时间 / 前集合 / 后集合 / 触发原因）：

- 创建 / 退役单元
- 导入 / 重新导入
- 手工增删成员、切换 `excluded`
- 确认新的 pinned 快照
- 导出（记录消费方拿到的是哪个版本的集合）

---

## 10. 读模型与接口

### 10.1 读接口

| 接口 | 用途 |
|---|---|
| `GET /api/secure-access-units` | 单元列表，带成员数与生效地址数 |
| `GET /api/secure-access-units/{id}` | 单元详情 + 成员分组（host / ip / cidr） |
| `GET /api/secure-access-units/{id}/members` | 成员明细分页 |
| `GET /api/secure-access-units/{id}/effective-ips` | 生效 IP 集合（`?mode=pinned|live`） |
| `GET /api/secure-access-units/{id}/diff` | 重新解析与当前快照的差异（不落库） |

`effective-ips` 返回形状：

```json
{
  "unitId": "…",
  "mode": "pinned",
  "resolvedAt": "2026-05-02T00:00:00Z",
  "emptyMeans": "deny",
  "entries": [
    { "addr": "10.0.0.12", "family": "ipv4", "addressClass": "private", "hostId": "…", "origin": "observed" },
    { "addr": "203.0.113.7", "family": "ipv4", "addressClass": "elastic", "hostId": "…", "origin": "elastic" }
  ]
}
```

### 10.2 写接口（P0）

```text
POST   /api/secure-access-units
PATCH  /api/secure-access-units/{id}
POST   /api/secure-access-units/{id}/retire
POST   /api/secure-access-units:import-from-business-unit
POST   /api/secure-access-units/{id}/re-resolve      # 算差异；dry_run 默认 true
POST   /api/secure-access-units/{id}/pin             # 确认并固化 pinned 快照
PUT    /api/secure-access-members
POST   /api/secure-access-members:batch
POST   /api/secure-access-members/{id}/exclude       # 切换 excluded
DELETE /api/secure-access-members/{id}               # 关闭：写 valid_to
```

写接口约束：

- 必须带 actor；由 BFF 从已认证的 `principal.subject` 注入 `X-Actor`。
- 写权限要求 `write` 角色（与业务单元一致）。
- 手工写入统一 `source = manual`、`source_system = null`。
- `PUT` 是 upsert：同一身份键已有 active 行时更新过滤条件 / 地址类别，不新增行。
- `DELETE` 是关闭（写 `valid_to`），不物理删除。
- `pin` 必须带当前 diff 的摘要，防止“确认的不是看到的”。

### 10.3 下游消费契约

下游（防火墙 / 网关白名单 / 云安全组）通过 `effective-ips` 拉取：

- 只认 `entries` 与 `emptyMeans`，不认成员语义；
- 记录自己消费的 `resolvedAt` / 快照版本，便于回溯；
- Atlas 不回调、不推送、不执行策略。

### 10.4 ZTNA 资产模型导出

单元可以挂到一个可选的上一层分组——**安全访问系统**（`secure_access_system`），
与 ZTNA 资产模型的「业务系统 → 环境 → 主机」对齐：

| atlas | ZTNA 资产模型 |
|---|---|
| 安全访问系统 | `application`（业务系统） |
| 安全访问单元 | `application`（环境） |
| 单元的主机成员 | `infrastructure / node`（`ips` 取观测私网 + 云内网） |
| 单元的 IP / CIDR 成员 | `infrastructure / technology_service`（`ips` 取字面地址） |

- `GET /api/export/ztna/asset-model` 返回**全量快照**（`schema_version: 2`），
  `snapshot_etag` 由规范化的 `nodes`/`edges` 计算；请求头 `etag`（或 `If-None-Match`）
  命中时返回 `304`。
- 退役单元 / 系统、stale 主机不导出；未归系统的单元按顶层资产导出。
- **节点 id 的稳定性**：系统 `sys:<uuid>`、主机 `host:<uuid>`、单元 `sau:<code>`。
  单元的节点 id 优先取 `code`（创建后不可改，换库 / 重建后仍能对上 ZTNA 已开通的访问）；
  没设 `code` 才退回内部 UUID（`sau:<uuid>`，只适合临时环境）。
  长期对接 ZTNA 的单元应当设置 `code`。
- 这是**目标（客体）视角**：单元在这里表示「用户可访问的环境」。同一份地址集合若用作
  防火墙 / 网关的**源**白名单，仍走 `effective-ips` / `/export`，两个消费者各自取自己的视图。

---

## 11. 与现有对象名的映射

| 本模型概念 | 现有对象 / 字段 |
|---|---|
| 纳管主机 | `HostInventory.host_id` |
| 主机观测地址 | `HostNetAssoc.ip_addr`（`layer = physical`） |
| 云侧内网 / 公网地址 | `HostCloudAttributes.private_ips` / `public_ips` |
| 弹性公网 IP | `ElasticIp`（`status = Bound`，绑定到 host） |
| 网段过滤 | `NetworkSegment.network_segment_id` |
| 导入种子 | `BusinessUnit` + `BusinessMembership(target_kind = host)` |
| 有效期语义 | `ValidityWindow`（`valid_from` / `valid_to`） |

---

## 12. 常见错误

1. 把安全访问单元当资产或成本维度 → 与业务单元、拓扑纠缠。
2. 从业务域或业务单元直接推导授权地址 → 授权随记账维度静默变化。
3. 把空生效集合当成“不限制” → 应该 fail-closed。
4. 默认授权公网 / EIP → 授权面被顺手放大。
5. 把端口 / 协议 / 方向塞进单元 → 单元无法复用，改规则改单元。
6. 用 `name` 关联单元与业务单元 → 同名不同对象被并成一个。
7. 物理删除 `excluded` 成员 → 重新导入又回来。
8. CIDR 不归一化 / 不去重 → 同一网段重复授权、匹配不一致。
9. 把云安全组复制成单元 → 两套权威源，彼此漂移。
10. `pinned` 单元被重新解析偷偷替换 → 审计黑洞。
11. 把容器桥 / overlay 地址当成授权地址 → 授权到不可路由的中间层。
12. 拿内部 UUID 当外部契约身份 → 换库 / 重建即失效。

---

## 13. 分阶段落地

### P0：模型 + 导入 + 快照导出

- migration：`secure_access_unit` + `secure_access_member`
- domain：`SecureAccessUnit` / `SecureAccessMember` / 枚举
- 导入：从业务单元 active host membership 生成 host 成员（`snapshot`）
- 细化：`address_classes`（默认 private）、`iface_name` / `segment_id`、`excluded`、手工 `ip` / `cidr`
- 解析：`private` 地址解析（观测 + 云侧兜底），规范化和去重
- 导出：`pinned` 快照 + 显式 `pin`；`effective-ips` 契约含 `emptyMeans = deny`
- 写面：显式路由 + `X-Actor` + `write` 角色 + 审计
- **不实施**：`tracking` 模式、外部声明 ingest、下游策略推送

### P1：更细的授权面与差异治理

- 打开 `public` / `elastic` 地址类别
- 快照历史表 + 差异审批 UI
- 漂移告警（主机换 IP、主机退役、业务单元变化）
- 导入冲突诊断与批量修复
- 多单元策略组合视图

### P2：跟踪与外部接入

- `tracking` 模式（实时解析，明确告警）
- 外部声明源 ingest（`atlas.in.secure_access.v1` 占位）
- 与下游消费者建立版本化对账
- 授权建议（基于归属 / 网段的推荐，不自动生效）

---

## 14. 决策记录

| # | 决策 | 结论 |
|---|---|---|
| 1 | 与业务单元的关系 | 正交；业务单元只做导入种子，不联动 |
| 2 | 成员锚 | host 锚 + 字面 ip/cidr；不存“纯物化 IP”作为唯一形态 |
| 3 | 生效集合 | 解析后的投影；`pinned` 默认，显式确认才更新 |
| 4 | 导入同步 | P0 只做 snapshot；`tracking` P2 可选 |
| 5 | 授权粒度 | 只表达地址集合；端口 / 协议 / 方向 / 动作归下游 |
| 6 | 地址类别 | 默认 `{private}`；`public` / `elastic` 显式打开 |
| 7 | 空集合语义 | fail-closed（拒绝全部） |
| 8 | 剔除语义 | `state = excluded`，保留行抑制重复导入 |
| 9 | 网卡 / 网段过滤 | host 成员级 `iface_name` / `segment_id` |
| 10 | 退役 | 单元退役导出空集合；成员写 `valid_to`，不删行 |
| 11 | `ObjectKind` | 暂不纳入，保持独立策略对象 |
| 12 | 与云安全组 | 不复制；下游消费者各自绑定 |
| 13 | 审计 | 授权集合变化必须留前后快照 |
| 14 | 外部契约身份 | 用稳定键，不接受外部直接给内部 UUID |
