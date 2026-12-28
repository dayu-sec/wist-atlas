# wist-atlas 资源命名规范

> 状态：Draft  
> 适用范围：`wist-atlas` 外部查询/拓扑 API、外部输入 payload、内部 domain/存储命名，以及 `wist-harvest` 到 `wist-atlas` 的术语映射。  
> 关联设计：[`cloud-network-first-tier-design.md`](./cloud-network-first-tier-design.md)

---

## 1. 基本原则

### 1.1 新字段统一用 resource，存量 asset 字段仅兼容

| 侧 | 术语 | 位置 | 典型字段 |
|---|---|---|---|
| **存量兼容（管理侧旧字段）** | `asset` | 既有 `wist-harvest` 老类型、Luban 兼容台账 | `Assets`、`AssetType`、`asset_name`、`asset_type`、旧 `source_asset_id` |
| **新对象 / atlas 建模 / 消费侧** | `resource` | 新 harvest 对象字段、atlas 外部输入、模型、查询、拓扑及所有消费者 | `resource_type`、`resource_name`、`resource_id`、`src_resource_id` |

规则：

- **atlas 的消费者不按角色切换术语**：管理者、维护者、第三方看到和引用的建模对象统一叫 `resource`。
- **新增字段统一用 `resource_*`**：资源 ID 用 `src_resource_id`、名称用 `resource_name`、类型用 `resource_type`；不再新增任何 `asset_*` 字段。
- **存量兼容**：既有 harvest 四类行 / 需求 #7 中的 `asset_name`、`asset_type`、旧 `source_asset_id` 仅作为兼容别名，由 adapter 统一映射到 `resource_name` / `resource_type` / `src_resource_id`；新接口不再使用 `asset_*`。
- 两个视角的字段只在 adapter 边界做一次映射，不向两边扩散。
- `src_resource_id` 的语义固定为“**原始来源系统（云厂商/CMDB 等）里的资源 ID**”，即云侧原始资源 ID；`src` 是已登记限定语缩写（= `source`），指来源系统，不是数据源配置 ID；核心词 `resource` 全拼；不使用 `asset` 字样。
- 对应关系：harvest 行 `src_resource_id` = atlas 内部 `external_ref` = 对外 DTO `src_resource_id`；atlas 内部主键 UUID 另称 `resource_id`，三者不混。

### 1.2 分层命名，不做全局改名

| 层 | 风格 | 主要字段 |
|---|---|---|
| `wist-harvest` 快照（资产/资源采集） | `snake_case` 字段；`Assets` 键为 `SCREAMING_SNAKE_CASE` | `src_resource_id`、`resource_name`、`rules_state`（存量 `asset_name` 兼容） |
| `atlas-wist-ingest` payload（建模输入） | `snake_case`；数组名用复数 | `network_interfaces[]`、`external_ref`、`name` |
| `atlas-domain` / PostgreSQL（建模对象主事实） | `snake_case`；主键 `<object>_id`；云侧 ID 存 `external_ref` | `network_interface_id`、`external_ref`、`name` |
| `atlas-app` HTTP API（atlas 消费侧） | JSON 字段 `snake_case`；枚举值 `lower_snake_case`；禁止 camelCase | `resource_type`、`resource_name`、`resource_id`、`src_resource_id` |

> 内部 domain / DB 继续使用类型化主键 `<object>_id`，不把主键列统一改成泛型 `resource_id`，避免丢失类型约束。

---

## 2. 资源类型 `resource_type`

### 2.1 格式规则

- 取值使用 **`lower_snake_case`、单数形式**；
- 由 atlas 统一定义，不由采集器或云厂商命名；
- 新资源类型必须在本表登记，并补充与 `harvest AssetType` / atlas 拓扑对象类型的映射；
- `resource_type` 是稳定契约值，改名视为 breaking change，需新版本或兼容别名。

### 2.2 已登记资源类型

| `resource_type` | 中文 | harvest `AssetType` | atlas 主键 | atlas 拓扑对象类型（既有/新增） |
|---|---|---|---|---|
| `host` | 主机 | `CLOUD_HOST` | `host_id` | `HostInventory` |
| `network_domain` | 网络域 / VPC | `VPC` | `network_domain_id` | `NetworkDomain` |
| `network_segment` | 网段 / 子网 | `SUB_NET` | `network_segment_id` | `NetworkSegment` |
| `public_address` | 统一公网地址（EIP/WanIP/NAT/ENI/LB VIP） | `EIP`（及 NAT/ENI/LB/host 行派生） | `public_address_id` | `PublicAddress` |
| `elastic_ip` | 公网 IP / EIP（**V1 legacy，冻结保留**） | `EIP` | `elastic_ip_id` | `ElasticIp` |
| `network_interface` | 弹性网卡 ENI | `NETWORK_INTERFACE` | `network_interface_id` | `NetworkInterface` |
| `vpc_peering` | 对等连接 | `VPC_PEERING` | `vpc_peering_id` | `VpcPeering` |
| `cloud_network` | 云联网 CCN / CEN | `CLOUD_NETWORK` | `cloud_network_id` | `CloudNetwork` |
| `security_group` | 安全组 | `SECURITY_GROUP` | `security_group_id` | `SecurityGroup` |
| `nat_gateway` | NAT 网关 | `NAT_GATEWAY` | `nat_gateway_id` | `NatGateway` |
| `network_acl` | 网络 ACL | `NETWORK_ACL` | `network_acl_id` | `NetworkAcl` |
| `load_balancer` | 负载均衡 CLB / SLB | `LOAD_BALANCER` | `load_balancer_id` | `LoadBalancer` |

### 2.3 子对象与关系对象

- `CloudNetworkAttachment`、`SecurityGroupBinding`、`PublicAddressBinding`、`HostNetAssoc` 属于 **Relation / Edge**，**不登记 `resource_type`**；其两端用 `ResourceRef { resource_type, resource_id }` 表达，原始未解析值保留 `*_external_ref`。V1 `ElasticIpBinding` 冻结保留。
- `load_balancer` 已按需求 #7 更新登记（P1，仅基础信息与 VIP）；监听器/转发规则/后端/健康检查为 owned child / 规则明细，后置，不登记独立 `resource_type`。

---

## 3. ID 与引用命名

### 3.1 三类标识

| 概念 | atlas 资源字段 | 内部存储 | 规则 |
|---|---|---|---|
| atlas 资源内部 ID | `resource_id` | `<object>_id` 主键 UUID | 只能由 atlas 生成；外部输入不得提供；需求 #7 中的 `source_id` 在 atlas 对外字段中规范为 `resource_id`（对接方坚持原字段名时可在 DTO 做 `source_id` 兼容别名） |
| 云侧原始资源 ID | `src_resource_id` | `external_ref` | 保留云原始值；跨接口匹配、回到云上定位用 |
| 关系/外键 | 具体字段名 `<object>_id` 或 `*_external_ref` | 同名字段 | 内部关系用 UUID 外键；尚未解析或跨租户时保留 `*_external_ref` |

禁止：

- 用裸 `id` 表示“来源不明的标识”（沿用 `input-taxonomy-and-style.md` §5.1）；
- 同一个字段有时填内部 UUID、有时填云侧字符串；
- 把 `resource_id` 退回填写云侧 ID；
- 把 `src_resource_id` 改名为其它同义词；也不新增带 `asset` 的资源 ID 字段。

### 3.2 字段命名规则

- 内部主键（atlas domain / DB）：`<object>_id`（如 `network_interface_id`）
- 内部外键（atlas domain / DB）：`<ref_object>_id`（如 `network_domain_id`、`attached_host_id`）
- 云侧引用（atlas payload / 内部）：`external_ref` 或 `<scope>_external_ref`（如 `vpc_external_ref`、`peer_vpc_external_ref`）
- 云侧引用（采集侧 harvest 行）：**短名** `<role>_id` / `<role>_ids`（如 `vpc_id`、`subnet_id`、`instance_id`、`security_group_ids`、`route_table_id`、`listener_id`）；在 harvest 层这些字段固定表示云侧 ID，**不是 atlas 内部 UUID**
- 云账号/项目等非资源外部标识（harvest 行）：短名 `<role>_id`（如 `account_id`、`peer_account_id`、`resource_group_id`）；本地账号由 harvest 运行上下文必填；
- 组合稳定身份：harvest 行用 `identity_key`，atlas 映射为 `external_ref`；`src_resource_id` 只放云侧原始 ID（无单一云侧 ID 时可空）；
- 账户（资源自身归属）：沿用 `cloud_account`（`vendor:AccountId` 全键）；**不新增 `cloud_account_id` / `cloud_vendor` 存储列**，需要时在 DTO 层由 `cloud_account` 拆分/派生
- 显示名：新字段统一 `resource_name`（存量 harvest `asset_name` 仅作兼容别名）；atlas 内部存 `name`，DTO 输出 `resource_name`
- 边界映射：adapter 将 harvest 短名映射为 atlas 内部的 `*_external_ref(s)` / `*_external_id`（如 `vpc_id` → `vpc_external_ref`、`resource_group_id` → `resource_group_external_ref`、`peer_account_id` → `peer_account_external_id`；既有 host / network domain 的 `project_external_ref` 兼容保留）；`identity_key` → `external_ref`；**云侧 ID 不填入 atlas 内部 UUID 字段 `*_id`**
- 既有 harvest 遗留字段（`vpcid` / `subvpcid` / `security_group_ids` / `route_table_id` / `network_acl_id` 等）保持兼容，不作为新字段命名依据

### 3.3 组合外部键

没有单一云侧 ID 的子对象，`identity_key`（atlas 侧落 `external_ref`）使用 deterministic 组合键，组成键的枚举值必须先归一：

| 对象 | 组合键 |
|---|---|
| 云联网关联实例 | `{cloud_network_id}:{instance_type}:{instance_id}`（`instance_type` 归一） |

组合键只用于内部稳定识别，不替代 `src_resource_id` 保留的原始子标识；原始云侧子 ID（如 `listener_id`）单独字段保留。

### 3.4 内部主键与跨类型引用

- **具体对象表 / domain 保留类型化主键**：`host_id`、`network_domain_id`、`network_interface_id` 等，不统一改名为 `resource_id`。
  - 原因：Rust 里各对象主键都是 `Uuid`，类型化字段名是主要的语义提示；全改 `resource_id` 会让跨表引用更容易填错。
  - 现有迁移、存储 trait、API、测试规模大，纯改名没有功能收益。
- **跨类型 / 多态引用统一用 `(resource_type, resource_id)`**：
  - domain 层定义 `ResourceRef { resource_type: ResourceType, resource_id: Uuid }`（或等价 trait）；
  - 多态关系表列名用 `*_resource_type` / `*_resource_id`，例如 `target_resource_type` / `target_resource_id`；
  - 不使用裸 `kind` / `type` / `id`。
- **对外 DTO** 统一输出 `resource_id` + `resource_type`；具体对象内部主键通过 DTO 映射/别名导出。
- 仅当未来改为单一泛型资源表或泛型图存储时，才考虑把内部主键统一改为 `resource_id`。

### 3.5 公共内部引用类型 `ResourceRef`

定义位置：`atlas-domain/src/resource.rs`（由 `atlas_domain` re-export）。

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceType {
    Host,
    NetworkDomain,
    NetworkSegment,
    PublicAddress,
    ElasticIp, // V1 legacy，冻结保留
    NetworkInterface,
    VpcPeering,
    CloudNetwork,
    CloudNetworkAttachment,
    SecurityGroup,
    NatGateway,
    NetworkAcl,
    LoadBalancer,
}

impl ResourceType {
    pub fn as_str(self) -> &'static str { /* 与第 2.2 节登记值一致 */ }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ResourceRef {
    pub resource_type: ResourceType,
    pub resource_id: Uuid,
}
```

规则：

1. `ResourceRef` 只在 **domain / 内存模型 / 存储层与内部 API** 使用；不接受外部输入直接提交。
2. `resource_id` **必须是 atlas 内部 UUID**，不允许填云侧 ID（`external_ref`）；外部输入侧只能给 `external_ref` / `*_external_ref`。
3. 未能解析到内部对象的引用保持为外部引用形式：`Option<ResourceRef>` + 原始 `*_external_ref` / `instance_id` 并存，**不要用 `ResourceRef` 硬塞外部字符串**。
4. 具体对象结构体可提供访问器（或实现 `HasResourceRef` / `Resource_identity` trait）：
   ```rust
   impl HostInventory { pub fn resource_ref(&self) -> ResourceRef { ... } }
   ```
   用于拓扑、通用关系、审计等跨类型场景；具体表依旧保留 `host_id` 等类型化列。
5. 序列化：所有层（payload / DB / HTTP DTO）统一 `snake_case`（`resource_type` / `resource_id`），不使用 camelCase。
6. 多态关系表的列：统一 `target_resource_type` + `target_resource_id`（安全组绑定、云联网关联实例解析结果等）；`target_resource_id` 可为空表示尚未解析；不再并列多个可空类型化外键。

---

## 4. 字段命名规则

### 4.1 通用

- 所有层（wire / payload / DB / domain / HTTP JSON）字段名统一 `snake_case`；
- **禁止新增 camelCase 字段**；既有历史接口中的 camelCase 字段仅保持兼容，不作为新设计/新接口的依据；
- 枚举值：`lower_snake_case`（如 `not_collected`、`network_interface`、`public`）；
- 布尔字段：`is_*` 或明确的谓词（如 `is_primary`、`is_main`、`deleted`）；
- 数值带单位后缀（沿用 `input-taxonomy-and-style.md` §5.3）：`bandwidth_mbps`、`memory_mib`、`*_count`；
- atlas 生命周期时间使用 `*_at`：`observed_at`、`created_at`（首次发现）、`updated_at`、`last_inventory_at`、`stale_at`、`attached_at`；
- 云侧原始时间字段统一解析为 RFC3339 UTC 的 `created_time`（云 API `CreatedTime` / `CreationTime`，区别于 atlas 行首次发现时间 `created_at`）；解析失败置 `Presence::Absent` 并用 `redact::warn` 记录日志，不用占位值；
- 可选字段保持三态：缺席 = 未观测 / `null` = 明确为空 / 空数组 = 确认无元素；不编默认值掩盖缺席。

### 4.2 状态字段

- `status` 保留云侧原始状态字符串（如 `RUNNING`、`BIND`、`Available`），不硬套统一枚举；
- 需要归一化状态时另开字段（如既有 `ElasticIpStatus`），不要覆盖原始值；
- 规则采集状态单独使用 `rules_state`（见下），不复用 `status`；
- `deleted` 仅表示云上已确认不存在/退役（软删除，行保留）；数据新鲜度（`last_seen_at` 太旧、`observation_state=quiet/silent`）不得叫 `deleted`，也不得在 V2 复用旧 `include_stale` 参数；内部 `stale_at` 仅作为存量列名保留，V2 DTO 映射为 `deleted`。

### 4.3 `rules_state`

```json
{ "state": "not_collected", "parts": { "ingress": "not_collected", "egress": "not_collected" } }
```

- `state` 取值：`not_applicable` / `not_collected` / `collected_empty` / `collected` / `partial` / `failed` / `permission_denied` / `unknown`
- `parts` 的键使用 `lower_snake_case`，由对象类型定义（如 `snat` / `dnat`、`ingress` / `egress`）
- **规则后置时必须是 `not_collected`，不能用 `collected_empty` 或省略字段**

### 4.4 外部输入 payload 数组名

- 使用复数 `lower_snake_case`：`hosts`、`network_domains`、`network_segments`、`public_addresses`、`network_interfaces`、`vpc_peerings`、`cloud_networks`、`cloud_network_attachments`、`security_groups`、`nat_gateways`、`network_acls`、`load_balancers`（V1 legacy `elastic_ips` 保留；`route_tables` 等后置资源暂不采）
- 键是否存在具有语义：**键不存在 = 本次未观测（不清理）**；**键存在但空数组 = 本次确认无对象（可参与退役）**

### 4.5 命名长度限制

| 类别 | 上限 | 规则 |
|---|---|---|
| 字段名（JSON / DB / domain） | **32 字符**（推荐 ≤ 24） | ASCII `snake_case`；超限必须拆分字段或改名，禁止靠无意义缩写硬塞；遗留字段不追溯改名 |
| 表名 | **40 字符** | 为索引/约束名留出 PostgreSQL 63 字节标识符余量 |
| `resource_type` / 枚举值 | **32 字符** | `lower_snake_case`，如 `cloud_network_attachment`（24） |
| UUID 值 | 36 字符 | 标准 UUID 字符串（canonical UUID） |
| `src_resource_id` / `external_ref` / `*_external_id` 值 | **128 字符** | 云侧通常远小于此；超限按合约错误处理，不静默截断 |
| 组合 `external_ref`（关联实例等） | **256 字符** | 同样不静默截断 |
| `name` / `resource_name` 值 | 255 字符 | 云侧超长时保留原值并记录运行警告，由展示层截断 |

补充规则：

- 字段名超 32 字符优先拆分对象（引用改为内部 `ResourceRef` + 存储层少冗余）或使用规范已登记的缩写；
- **缩写规则**：独立词 / 核心名词不缩写（如 `resource`、`interface`、`group`、`table`、`gateway`、`balancer`、`attachment`、`network` 必须全拼）；**组合词中的限定语**可以使用登记缩写；
- 常见允许的限定语缩写：`src`（source）、`dst`（destination）、`id`、`ref`、`ip`、`ipv6`、`vpc`、`vpn`、`nat`、`acl`、`lb`、`eni`、`eip`、`ccn`、`cen`、`cidr`、`mac`；其余用完整单词，不自造缩写；
- 同一概念在不同字段中保持缩写一致（不能一处分 `source_*`、一处分 `src_*`）；
- 新增字段在 code review 时检查长度；索引/约束名由表名 + 限定后缀生成，也需落在 PostgreSQL 63 字节内。

---

## 5. HTTP API 公共资源身份块

- 新增能力统一使用 **`/api/v2/...`**，字段与查询参数一律 `snake_case`；
- 既有 V1 `/api/...` 保持原样（camelCase 历史兼容），不新增字段与能力，不作为新接口命名依据。

atlas 资源接口在对象 DTO 中包含统一公共字段块（不论调用方是管理者、维护者还是第三方）：

```json
{
  "resource_id": "<uuid>",
  "src_resource_id": "eni-xxxx",
  "resource_type": "network_interface",
  "resource_name": "order-api-eni",
  "cloud_account": "tencent:1300000000",
  "region": "ap-guangzhou",
  "zone": "ap-guangzhou-6",
  "status": "available",
  "first_seen_at": "2026-12-18T02:00:00Z",
  "last_seen_at": "2026-12-18T02:10:00Z",
  "updated_at": "2026-12-18T02:10:00Z",
  "deleted": false,
  "rules_state": { "state": "not_applicable" },
  "source_id": "<uuid>",
  "source_asset_id": "eni-xxxx",
  "asset_code": "eni-xxxx",
  "asset_name": "order-api-eni",
  "asset_type": "ENI",
  "cloud_vendor": "TENCENT_CLOUD",
  "cloud_account_id": "1300000000",
  "asset_status": "available",
  "cloud_create_time": "2026-12-17T02:00:00Z",
  "cloud_update_time": "2026-12-18T02:10:00Z"
}
```

- 需求 #7 兼容字段（`source_id` / `source_asset_id` / `asset_code` / `asset_name` / `asset_type` / `cloud_vendor` / `cloud_account_id` / `asset_status` / `cloud_create_time` / `cloud_update_time`）仅作为 DTO 层别名/派生与规范字段同时输出，不落库、不替代规范字段；`asset_type` 的编码映射见 [`issue-7-p0-p1-field-mapping.md`](./issue-7-p0-p1-field-mapping.md)。

规则：

- `resource_id` 与对象内部主键 UUID 相等；如果接口已有 `id` 字段，保持 `id` 为兼容别名，不创建第二份存储；
- `src_resource_id` = `external_ref`；
- `resource_type` 取第 2 节登记值；
- `resource_name` = 内部 `name`；
- `cloud_account` 沿用 `cloud_account`；如外部契约强制要求 `cloud_account_id` / `cloud_vendor`，仅在 DTO 层拆分/派生；
- 既有按类型接口 / 拓扑图沿用现有字段，不做重命名（历史 camelCase 字段仅保持兼容）；新增字段与通用引用一律 `snake_case`，统一使用 `(resource_type, resource_id)`。

---

## 6. 禁止事项

- 不在 atlas 消费侧 API 使用 `asset_type` / `asset_name` / `asset_id`；
- 不在新增 harvest 对象中新增 `asset_*` 字段（存量四类的 `asset_name` / `asset_type` 仅保持兼容）；
- 不用裸 `type` / `kind` 表示资源类型（既有专有枚举 `NetworkDomainKind` 等保留）；
- 新增字段不使用 camelCase（历史接口已有字段仅保持兼容）；
- 不用裸 `id` 承载云侧 ID；
- 不新增 `cloud_account_id` / `cloud_vendor` 存储列；
- 不为“看起来统一”把内部 `<object>_id` 改成泛型 `resource_id`；
- 不在 atlas 消费侧用 `source_id` 表达资源 ID（`source` 在 atlas 中保留给输入来源；外部强约束时仅在 DTO 做兼容别名）；
- 不让未采集规则表现为空规则（必须 `rules_state = not_collected`）。
