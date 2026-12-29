# 云资产拓扑第一梯队设计：网络对象与关联关系（腾讯云 + 阿里云，规则后置）

> 状态：Draft  
> 对应 issue：[dayu-sec/wist-atlas#8](https://github.com/dayu-sec/wist-atlas/issues/8)（父需求 #7）  
> 范围：`wist-harvest` + `wist-atlas`；腾讯云与阿里云同批实现；先对象与关联关系，规则/策略明细全部后置。  
> 命名口径见 [`resource-naming-convention.md`](./resource-naming-convention.md)。

---

## 1. 结论摘要

1. **继续沿用现有 `inventory` 快照与 `atlas.in.inventory.v1` 信封**，不新增 schema / 帧标记 / 采集组。第一梯队对象作为 `Assets` 的新数组随同一份账号快照发送。
   - 原因 1：现有账号级退役权（`retirement_owner`）按 `cloud_account` 只认一个生产者；另起采集组会与 `inventory` 争退役权，且 `source.producer` 当前并未带上 `:group`。
   - 原因 2：同一帧内 ENI / ACL / 安全组 / NAT 与主机、VPC、子网来自同一采集轮次，关系解析不需要跨帧等待。
   - 原因 3：warp-parse 无需改动。
2. **harvest 资产类型（`AssetType`）使用厂商中立的规范名**，在 harvest 行里保留云原始字段值；atlas 消费侧映射为 `resource_type`（`lower_snake_case`，见命名规范第 2.2 节）：
   - `NETWORK_INTERFACE` → `network_interface`（腾讯 ENI / 阿里云 ENI）
   - `VPC_PEERING` → `vpc_peering`（腾讯对等连接 / 阿里云 VPC 对等连接）
   - `CLOUD_NETWORK` → `cloud_network`（腾讯 CCN / 阿里云 CEN）
   - `SECURITY_GROUP` → `security_group`
   - `NAT_GATEWAY` → `nat_gateway`
   - `NETWORK_ACL` → `network_acl`
   - `LOAD_BALANCER` → `load_balancer`（CLB/SLB，仅基础信息与 VIP；监听器/转发规则/后端/健康检查后置）
   - （`ROUTE_TABLE` 不采集，路由表随路由规则后置；子网既有 `route_table_id` 仅保留为悬挂引用）
3. **规则后置但状态先占位**：所有带规则语义的对象从第一梯队起就带 `rules_state`，第一梯队统一输出 `not_collected`（分项也标 `not_collected`），确保下游不会把「未采集」理解为「没有规则」。
4. **子资源嵌套在父对象行内采集**（CCN 关联实例），避免同一地域重复分页 List 接口；进入 atlas 适配层后拍平为独立 payload 数组。
5. **`cloud_network`（云联网）是账号级/全局资源**，每轮只采一次，不按地域重复采集；其余 6 类按地域采集。
6. **统一身份字段**：atlas 对外规范使用 `resource_id`（复用现有对象主键 UUID；需求 #7 的 `source_id` 在 DTO 中映射为 `resource_id`，必要时兼容别名 `source_id`），`src_resource_id` = `external_ref`；atlas 不新增 `cloud_account_id` / `cloud_vendor` 列，沿用既有 `cloud_account`（`vendor:AccountId` 全键），需要时在 DTO 层派生。
7. **类型级 partial 成功**：`coverage.type_states` 逐类型声明 `complete / partial / failed / skipped`；单类型失败不再拖垮整份快照，成功类型仍可发布和退役，失败/部分类型只 upsert、不推进退役；全部类型失败仍 `Aborted` 零帧。

---

## 2. 数据流与改动面

```
wist-harvest
  Source(tencent/aliyun)
    └─ 新增 7 类 WorkItem / reader
    └─ 组装 NativeSnapshot { assets: 新旧共 11 类数组, coverage }
    └─ wire: {schema:"atlas.in.inventory.v1", agent:source_code, ts, seq} DSNAP: <snapshot>
        │
        ▼
warp-parse（不变）
        │
        ▼
wist-atlas
  atlas-wist-ingest::inventory
    └─ 新数组 → payload 新字段（注入 cloud_account；拍平嵌套子资源）
    └─ 旧快照不含新键 → payload 不含新键（reported=false）
        │
        ▼
  atlas-api::ingest
    └─ 新 extract_* → 新 *Candidate
        │
        ▼
  atlas-api::service
    └─ 物化新对象 → 关系解析 → 退役清扫
        │
        ▼
  atlas-storage（Memory + Postgres 同步/异步双实现）
        │
        ▼
  atlas-app HTTP：列表/详情 API + 拓扑图扩展
```

| 模块 | 主要改动 |
|---|---|
| `wist-harvest/crates/harvest-core` | `model.rs` 新结构；`config.rs` 新 `AssetToggles`；`assemble.rs` 组装；`run.rs` per-type 统计；`source.rs` 可能的全局资源工作项约定 |
| `wist-harvest/crates/harvest-tencent` | `readers/` 新增各资源 reader；`source.rs` plan/fetch |
| `wist-harvest/crates/harvest-aliyun` | 同上 |
| `wist-atlas/crates/atlas-domain` | catalog 新对象、ingest candidate、枚举与 `rules_state` |
| `wist-atlas/crates/atlas-wist-ingest/src/inventory.rs` | 快照 → payload 映射；旧快照兼容 |
| `wist-atlas/crates/atlas-api` | `ingest.rs` 提取、`service/materialize/cloud_network.rs`、`service.rs` 编排与清扫 |
| `wist-atlas/crates/atlas-storage` | 迁移 `0031_cloud_network_first_tier.sql`；`CloudNetworkStore` memory/postgres + async |
| `wist-atlas/crates/atlas-app` | 新 HTTP 列表/详情；拓扑图节点与边扩展 |

---

## 3. 统一身份与字段契约

### 3.1 身份字段映射

> 本表只做**需求字段 → atlas 资源字段**的映射。atlas 对外统一以 `resource_*` 为规范名（见 [`resource-naming-convention.md`](./resource-naming-convention.md)）；`source_id` / `cloud_account_id` 等仅是需求原字段名或 DTO 兼容别名，不是 atlas 内部存储列。

| 需求字段 | harvest 行 | atlas 存储 | atlas API 输出 |
|---|---|---|---|
| `tenant_id` | 由部署租户决定，不在源数据里 | `tenant_id`（内部注册 UUID） | `tenant_id`（对外客户号，与 `?tenant=` 同空间）/ `atlas_tenant_id`（内部 UUID） |
| `source_id`（需求字段名） | 不生成（采集器不造 ID） | **不新增存储**：复用现有对象主键 UUID（`host_id` / `network_domain_id` / `public_address_id` 等；V1 legacy `elastic_ip_id` 保留）；atlas 对外规范字段名为 `resource_id` | `resource_id`（如对接方坚持需求原字段名，DTO 兼容别名 `source_id`） |
| `src_resource_id`（需求旧字段名 `source_asset_id`） | `src_resource_id`（云原始 ID） | `external_ref` | `src_resource_id`（对接方坚持旧字段名时 DTO 兼容别名 `source_asset_id`） |
| `cloud_vendor` | 快照 `vendor`（`TENCENT_CLOUD` / `ALIYUN`） | 不单独落库；需要时由 `cloud_account` 前缀派生 | `cloud_vendor`（派生，可选） |
| `cloud_account_id` | 由适配层从 `coverage.account` 注入 | **不新增**：沿用现有 `cloud_account` 全键 `vendor:AccountId`（退役作用域已经依赖它） | 不输出独立字段；沿用现有 `cloud_account` 口径 |
| `region` / `zone` | `region` / `zone` | `region` / `zone` | 同名字段 |
| `resource_type` | harvest 资产类型（`NETWORK_INTERFACE` 等） | 由表/对象类型决定 | `resource_type`（规范值，如 `network_interface`；见 [`resource-naming-convention.md`](./resource-naming-convention.md)） |
| `resource_name` | `resource_name`（存量 harvest 旧字段 `asset_name` 兼容） | `name` | `resource_name` |
| `status` | `status`（云侧原值） | `status` | `status` |
| `first_seen_at` | — | `created_at` | `first_seen_at` |
| `last_seen_at` | 快照 `collected_at` | `last_inventory_at` | `last_seen_at` |
| `updated_at` | — | `updated_at` | `updated_at` |
| `deleted` | — | `stale_at.is_some()` | `deleted`（行不硬删，历史保留） |
| 规则状态 | `rules_state` | `rules_state JSONB` | `rules_state` |

### 3.2 稳定 UUID 键

新对象统一使用：

```
stable_uuid("<object_kind>", "{tenant_id}:{external_ref}")
```

与现有对象（如 V1 `ElasticIp`）的 UUID 规则一致；云侧资源 ID 自带前缀（`eni-` / `vpc-` / `sg-` / `lb-` / `nat-` / `rtb-` / `acl-` / `eip-` …）。既有对象（Host/ElasticIp/NetworkDomain/NetworkSegment）的 UUID 规则不变；`PublicAddress` 在无云侧地址 ID 时以 `identity_key` 代替 `external_ref` 参与稳定 UUID 派生。

嵌套子对象的 `identity_key`（adapter 映射为 atlas `external_ref`）采用确定性组合键；云侧原始子 ID 仍单独保留：

| 子对象 | `identity_key` 组合 |
|---|---|
| 云联网关联实例 | `{cloud_network_id}:{instance_type}:{instance_id}`（`instance_type` 用归一值） |

### 3.3 规则采集状态

`rules_state` 为 JSON 对象：

```json
{
  "state": "not_collected",
  "parts": { "snat": "not_collected", "dnat": "not_collected" }
}
```

状态枚举：

| 值 | 含义 |
|---|---|
| `not_applicable` | 该对象没有规则语义（ENI、对等连接） |
| `not_collected` | 已知道有规则，但本批/本次未采集（**不是空规则**） |
| `collected_empty` | 已采集且确认无规则 |
| `collected` | 已采集且有规则 |
| `partial` | 部分规则采集成功 |
| `failed` | 采集失败 |
| `permission_denied` | 权限不足 |
| `unknown` | 无法判断（旧数据/上游未声明） |

第一梯队各对象默认：

| 对象 | `state` | `parts` |
|---|---|---|
| `NETWORK_INTERFACE` / `VPC_PEERING` | `not_applicable` | 无 |
| `SECURITY_GROUP` | `not_collected` | `ingress` / `egress` |
| `NAT_GATEWAY` | `not_collected` | `snat` / `dnat` |
| `NETWORK_ACL` | `not_collected` | `ingress` / `egress` |
| `CLOUD_NETWORK` | `not_collected` | `route_tables` / `routes` |
| `LOAD_BALANCER` | `not_collected` | `listeners` / `rules` |

> `parts` 的键集合由对象类型固定，adapter 按表校验；后续真正落地规则数据时，规则实体与采集状态分开建模，不把规则内容塞进 `rules_state`。

### 3.4 对象分类与正交边界

第一梯队严格区分四类对象，避免同一事实有多个权威来源：

| 类别 | 对象 | 身份 / 生命周期 |
|---|---|---|
| **Resource（独立资源）** | `HostInventory`、`NetworkDomain`、`NetworkSegment`、`PublicAddress`（V1 legacy `ElasticIp` 冻结保留）、`NetworkInterface`、`VpcPeering`、`CloudNetwork`、`SecurityGroup`、`NatGateway`、`NetworkAcl`、`LoadBalancer` | 有云侧稳定 ID（无独立云地址 ID 的 `PublicAddress` 用 `identity_key`）；独立生命周期；可独立退役（无地址 ID 的 `PublicAddress` 随所属资源） |
| **Owned child / 配置实体** | `NetworkInterfacePrivateIp` | 依附父对象；组合键或云子 ID；随父对象生命周期 |
| **Relation / Edge** | `HostNetAssoc`、`PodNetAssoc`、`SecurityGroupBinding`、`CloudNetworkAttachment`、子网 ↔ ACL 关联、`PublicAddressBinding`（V1 legacy `ElasticIpBinding` 冻结保留） | 连接两个对象；可有属性（权重、状态、时间）；不进入 `resource_type` 注册表 |
| **Projection / 兼容快照** | `HostCloudAttributes.private_ips/public_ips/security_group_ids`、`NAT.public_ip_addresses`、ENI 私网 IP 上的 `public_ip_address`、子网既有 `route_table_id` / `network_acl_id`（`route_table_id` 仅遗留悬挂引用，路由表对象后置）、以及迁移期 V1 `elastic_ip` 投影 | 展示/兼容投影，不作为拓扑关系的权威来源 |

正交性硬规则：

1. **ENI 与主机接入关系**：`HostNetAssoc` 是 `host ↔ network_segment` 接入关系的唯一权威；`NetworkInterface` 是云侧独立资源，通过 `host_net_assoc.network_interface_id` / `network_interface_external_ref` 与之关联。云侧 ENI 可作为 `HostNetAssoc` 的生成/补全来源；agent OS 网卡按 MAC/IP 对齐到同一条关联，避免主机接入关系双写。
2. **公网地址归属**：所有公网地址（EIP / WanIP / NAT 公网地址 / ENI、主机关联公网地址）统一以 `PublicAddress` + `public_address_binding` 为权威（见 §3.7）；`HostCloudAttributes.public_ips`、ENI 私网 IP 的 `public_ip_address`、`NAT.public_ip_addresses` 仅为投影。暴露面查询按 `PublicAddress` 去重，不能重复计数。绑定目标统一用 `ResourceRef` 表达；V1 `ElasticIp` / `elastic_ip_binding` 冻结保留。
3. **安全组绑定**：`SecurityGroupBinding` 是绑定关系的唯一查询来源；主机 / ENI / NAT / LB 行上的 `security_group_ids` 仅作为输入/兼容投影，不直接作为拓扑查询依据。
4. **ACL 关联；路由表后置**：`network_acl_association` 是子网 ↔ ACL 关联的时序权威（`valid_from` / `valid_to`）；`NetworkSegment` 既有 `network_acl_id` 作为输入/当前态投影（兼容 V1）；`network_acl` 上的 `reported_subnet_external_refs` 仅存云原始返回值用于补全校验，不作为权威。第一梯队**不采 `RouteTable` 对象、不建 `route_table` / `route_table_association`**；子网既有 `route_table_id` 仅保留为遗留悬挂引用（只存云 ID，不解析对象），等路由规则阶段再采路由表与路由条目。
5. **多态引用**：内部统一用 `ResourceRef { resource_type, resource_id }`，落库为 `*_resource_type` / `*_resource_id`；未解析时保留 `*_external_ref`，不再新增多个并列的可空类型化外键（如同时放 `host_id` 和 `network_interface_id`）。
6. **子对象生命周期**：owned child / relation 不单独行使账号级退役权；父对象消失时级联退役；组合键只做内部稳定键，不能当作云侧原始 ID。
7. **连通性资源不混入地址空间**：`VpcPeering`、`CloudNetwork` 属于连通性资源，不并入 `NetworkDomain` / `NetworkDomainKind`。
8. **与既有架构文档的关系**：`doc/architecture/network-modeling-analysis.md` §6 曾把路由表 / 安全组 / ACL / NAT / LB 列为第一版不做；本梯队新增的是**云控制面网络资源层**，与该文档中的主机/Pod 网络接入层、服务暴露层分开，文档需同步更新。
9. **跨账号对等连接**：一个 peering 连接对应一个对象，以连接 `src_resource_id` 为键；两端信息按确定性顺序归一，两账号重复上报同一连接时合并，不生成两个方向相反的对象。
10. **规则状态与规则数据分离**：`rules_state` 只表达采集能力/状态；后续规则作为独立子实体或关系落地，不写入对象 JSON 混用。

### 3.5 类型级 partial 成功与覆盖语义

#### 快照契约

`NativeSnapshot.coverage` 增加可选的 `type_states`，逐类型声明采集结果（旧快照没有该键时回退旧语义）：

```json
{
  "scope": "account",
  "complete": false,
  "account": "tencent:1300000000",
  "type_states": {
    "CLOUD_HOST": { "state": "complete" },
    "EIP": { "state": "complete" },
    "VPC_PEERING": { "state": "failed", "error_class": "permission_denied" },
    "SECURITY_GROUP": { "state": "skipped" },
    "NETWORK_INTERFACE": { "state": "partial", "completed_items": 2, "failed_items": 1 }
  }
}
```

状态枚举（`state`）：

| 值 | 含义 |
|---|---|
| `complete` | 本类型所有计划工作项成功，完整性校验通过 |
| `partial` | 本类型部分工作项成功，只发布成功工作项的数据 |
| `failed` | 本类型没有可用数据（全部工作项失败或完整性失败） |
| `skipped` | 本类型未计划（`assets.<type> = false` 或该云不提供） |

失败信息字段（仅非 `complete` 时出现）：

- `error_class`：沿用 harvest `ErrorClass` 取值；`auth` 对外语义映射为 `permission_denied`（也可同时以 `error_class = "auth"` 保留原值）；
- `error`：脱敏后的错误摘要，不得包含凭据；
- `completed_items` / `failed_items`：可选，供运维判断 partial 规模。

语义约定：

- 快照内 `type_states` 键使用 harvest `AssetType`（`CLOUD_HOST` / `NETWORK_INTERFACE` …）；atlas 适配层映射为规范 `resource_type`（`host` / `network_interface` …）。
- `public_address` 不是 harvest `AssetType`：harvest 仍只产出 `EIP` 等源行，`PublicAddress` 由 atlas 从 `EIP` / `NAT_GATEWAY` / `NETWORK_INTERFACE`（及主机摘要）派生；其清扫门控按派生来源类型的 `type_states` 组合判断（见 §5.6）。
- `coverage.scope`：`regions = "auto"` 且拿到账号键时为 `account`，否则 `partial`；**不再因为某个类型失败/关闭而降为 `partial`**（否则成功的类型也无法清理）。
- `coverage.complete`：所有类型均为 `complete` 时才为 `true`；任一类 `partial` / `failed` / `skipped` 即为 `false`。
- 旧消费方（旧版 atlas）只看 `scope + complete + account`：只要有类型非 `complete`，`complete=false` → 全停退役，安全降级。

#### harvest 行为

1. 每个工作项失败不再立即中止整轮：记录该工作项的失败信息到 manifest，继续抓其余工作项。
2. 按类型聚合工作项：全部成功且完整性通过 → `complete`；有成功且有失败 → `partial`；全部失败或类型完整性校验失败 → `failed`；未计划/关闭 → `skipped`。
3. 组装快照时：
   - `complete` / `partial`：只包含**已完成工作项**的行；失败工作项的 spool 行不发布；
   - `failed` / `skipped`：对应 `Assets` 数组为空，由 `type_states` 声明状态。
4. `allow_empty` 校验失败归为该类型 `failed`（`error_class = integrity`），不拖垮其他类型。
5. 若本轮没有任何类型处于 `complete` 或 `partial`（全部失败/跳过）→ `Aborted`，零帧（保留原有“完全没采到就不发帧”的底线）。
6. 报告/exit code 体现 `partial` 与失败类型；同一 `snap_id` 重放字节仍一致（失败信息写入快照后固定）。

#### atlas 行为

1. `AtlasInputCoverage` 增加可选 `type_states`（键为规范 `resource_type`）；旧快照缺该字段时回退到原逻辑：
   - 旧逻辑：`scope == account && complete && account` → 全局允许退役；
   - 新逻辑：**逐类型**判断，`scope == account && account 存在 && type_states[resource_type].state == complete` 才允许该类型清扫退役。
2. `partial` / `failed` / `skipped` 的类型：仍 upsert 已有行，但**不推进 `miss_count`、不标 stale**；已存在的行保持原状态，不因本次缺席被误删。
3. 清扫门控改为 `reported_for_sweep = reported && type_state == complete && account scope 有效`；直接使用该布尔值代替现有各处 `reported`，避免在多个 sweep 函数重复判断。
4. Owned child / relation 的清扫受父类型状态约束；旁系类型失败不影响已成功类型的清扫。
5. `retirement_owner` 机制不变：账号级退役权仍只认一个生产者；`type_states` 只控制“哪些类型可行使退役”。
6. `rules_state`（规则采集状态）与 `coverage.type_states`（资产采集状态）是两个维度，不合并。

### 3.6 来源分层与 CMDB 低置信度约束

沿用 [`资产拓扑双来源入口设计.md`](../../../资产拓扑双来源入口设计.md) §4.3 的来源优先级，不在本梯队重造置信度体系：

| 层级 | 来源 | 定位 |
|---|---|---|
| T0 权威 | 云 API（`wist-harvest` 云快照） | 资源身份、云控制面属性与关系权威 |
| T1 受控采集 | agent / 端侧探针 | 主机运行、OS 网卡/进程/端点事实 |
| T2 人工/外部目录 | CMDB、第三方资产平台、Excel 导入 | **低置信声明/线索**，不是拓扑权威 |
| T3 推导 | atlas 规则推导 | 候选建议，不自动合并/不冒充权威 |

规则：

1. **置信度由 atlas 内部按来源计算，不采信 payload 自报的 `confidence`**；来源层级按 `source.system` / `source_kind` / 接入配置判定，不只看 schema family（`inventory` 既可能来自云 API 也可能来自 CMDB）。
2. **CMDB 不直接写权威 `HostNetAssoc` / ENI 关系**：
   - 低置信声明写入独立 claim / candidate（如 `host_net_assoc_claim`、`resource_claim`），或暂存为带 `source_tier = t2` 的未解析线索；
   - 只有 T0/T1 证据（或后续经确定性证据升级）才进入权威 `HostNetAssoc` / 关系表；
   - CMDB 不得覆盖 T0/T1 属性或端点，不得封口/退役 T0/T1 关系；
   - 仅凭 hostname / IP 不得归并到云主机或 ENI；身份合一只认 `cloud_instance_id`、MAC 等确定性证据（参考 §3.4 ENI↔HostNetAssoc 规则）。
3. **CMDB 声称 ENI / attachment 时**：仅当 ENI ID / MAC 与 T0 云 ENI 确定性对齐时才可补 `network_interface_id`；否则保留为 unresolved claim / `*_external_ref`，不新建云 ENI 资源、不补 `host_id` / `resource_id`。
4. **退役与作用域**：CMDB 不参与 `coverage.account` 的账号级退役，也不得声明云快照的 `type_states`；云快照的缺席不能清理 CMDB-only claim，CMDB 的缺席也不能给 T0/T1 对象推进 `miss_count`；各来源在自己的 scope 内维护。
5. **展示与查询**：CMDB-only 对象/关系可以存在，但必须带 `source_tier = t2` / `provenance`，默认拓扑/统计与权威关系分开；查询接口预留 `source_tier` / `confidence` / `include_low_confidence` 能力（具体字段可在后续梯队落地）。
6. **第一梯队实现边界**：`wist-harvest` 云快照（T0）与 agentd（T1）继续作为第一梯队权威来源；外部 CMDB 若复用 `atlas.in.inventory.v1`，adapter 必须按 `source.system` / 配置区分来源层级并拒绝/隔离其对权威关系的直接写入；完整 CMDB claim 模型及置信度评分在后续梯队建设，但本梯队表结构与 API 需预留来源标识（`source_system` / `source_tier` 或等价字段）。
7. **可重建性原则**：云汇集数据（T0/T1）允许空库重建，升级不做历史数据回填，由下一轮完整快照自然重建；**外部人工录入数据（T2/人工来源）不属于可重建数据**，必须独立标识、持久保留，不得被云快照的清扫或覆盖逻辑删除。
8. **来源标识预留**：新表预留 `source_system` / `source_tier`（云快照默认 `source_tier = "t0"`）；第一梯队不展开 CMDB claim / 置信度模型。

### 3.7 公网地址统一模型（`PublicAddress`）

采用方案 B：新增统一资源类型 **`PublicAddress`**（`resource_type = public_address`），覆盖所有公网地址：EIP、WanIP、NAT 公网地址、ENI 关联公网地址、公网 LB VIP（`address_kind = load_balancer_vip`）。

#### 对象定义

| 字段 | 说明 |
|---|---|
| `public_address_id` | atlas 内部 UUID 主键 |
| `identity_key` | 内部确定性身份键（唯一，如 `eip:{AddressId}` / `wan_ip:{AddressId}` / `nat:{nat_ext}:{addr}` / `eni:{eni_ext}:{private_addr}:{public_addr}`） |
| `external_ref` | 云侧地址 ID（EIP `AddressId` / `AllocationId` 等）；**无独立云地址 ID 时可为空** |
| `address` | 地址字符串（IPv4/IPv6） |
| `address_family` | `ipv4` / `ipv6` |
| `address_kind` | `eip` / `wan_ip` / `nat_public_ip` / `eni_public_ip` / `load_balancer_vip` / `unknown` |
| `status` | 归一状态：`bound` / `unbound` / `unknown`（保留 `reported_status` 云原值） |
| `provider` / `charge_type` / `bandwidth_mbps` / `region` / `zone` / `tags` | 云侧属性（有则存） |
| 公共生命周期字段 | `cloud_account`、`created_time`、`created_at`、`updated_at`、`last_inventory_at`、`stale_at`、`miss_count`、`ingest_scope` |

身份规则：

- 有云侧地址 ID 时，`external_ref` 为主身份（同一地址 ID 无论作为 EIP 还是 NAT 公网 IP 只保留一个 `PublicAddress` 对象）；
- 无云侧地址 ID 时，用 `identity_key`（由 `address_kind + 所属资源 external_ref + 地址` 派生）唯一识别，生命周期随所属资源；
- 同一账号内匹配顺序：云地址 ID（`external_ref`）优先，其次按地址字符串；命中多个或冲突时不自动合并，记录日志并保留现有绑定；
- **不能用 IP 地址当主键**（地址会回收/重绑）；`address` 只作属性。

#### 绑定关系

新增时序关系表 **`public_address_binding`**（规则见 §5.4.2）：

- `binding_id`、`public_address_id` FK、`target_resource_type`、`target_resource_id`、`target_external_ref`、`target_private_address`（可选，ENI 多私网 IP 时区分）、`valid_from`、`valid_to`、`observed_at`；
- 目标类型：`host` / `network_interface` / `nat_gateway` / `load_balancer` / `unknown`；
- 每个 `PublicAddress` 当前最多一条未封口绑定（局部唯一 open `public_address_id` WHERE `valid_to IS NULL`）；一个目标可被多个公网地址绑定（多个 EIP 绑定同一 NAT）；
- 解绑/重绑 = 旧绑定 `valid_to=now` + 新绑定 `valid_from=now`（历史保留）；
- EIP 未绑定（`unbound`）时无打开 binding。

#### 来源与派生规则

1. **EIP / WanIP**：harvest `EIP` 行直接生成 `PublicAddress`（`address_kind=eip|wan_ip`，`external_ref=AddressId`）；
2. **NAT 公网地址**：先按地址匹配已有 `PublicAddress`（同云账号/地址 ID），命中则直接绑定到 NAT；未命中再生成 `address_kind=nat_public_ip`（identity_key 带 NAT external_ref）；
3. **ENI 公网地址**：ENI 私网 IP 上的 `public_ip_address` 先按地址匹配已有 PublicAddress；未命中生成 `address_kind=eni_public_ip`；绑定记录 `target_private_address` 指向对应私网 IP；私有 IP 上若带云侧 `AddressId`（`public_address_external_ref`）作为 `external_ref` 优先匹配；
4. **主机公网地址**：`HostCloudAttributes.public_ips` 优先匹配 EIP/WanIP 台账；未命中时按 `wan_ip` 生成（identity_key 带 host external_ref），绑定 host；原字段保留为投影。
5. **LB 公网 VIP**：`LOAD_BALANCER.load_balancer_vips` 中公网类型（OPEN/INTERNET/PUBLIC 或非 RFC1918 地址）的 VIP 生成 `PublicAddress`（`address_kind=load_balancer_vip`），绑定目标 `load_balancer`；内网 LB VIP 不生成公网地址；

#### 投影与去重

- `HostCloudAttributes.public_ips`、ENI 私网 IP 的 `public_ip_address`、`NatGateway.public_ip_addresses` 降级为**投影字段**，不作为暴露面权威；权威 = `PublicAddress` + `public_address_binding`；
- 暴露面/公网入口查询按 `PublicAddress` 去重：同一地址/同一云地址 ID 只计一次，不按对象投影重复计数；
- 拓扑图：PublicAddress 节点通过 `public_address_binding` 连接目标（Host / ENI / NAT / LB），不再用对象字段硬连边。

#### V1 / 存量兼容

- 现有 `ElasticIp` 表与 `/api/public-ips` 属于 V1 冻结能力：保留现有读写路径与响应字段，不再新增能力；
- V2 统一使用 `PublicAddress` 与 `/api/v2/public-addresses`；`elastic_ip` 作为 V1 legacy 类型，不再用于新模型/新关系；
- 迁移期可由同一份 EIP 输入同时维护 V1 `elastic_ip` 投影与 V2 `public_address` 权威表；待 V1 下线后移除投影；
- **不做 `elastic_ip` → `public_address` 历史回填**：atlas 云汇集数据可由空库重建，升级后由下一轮 harvest 完整快照自然生成 `public_address` / `public_address_binding`；人工录入数据不在可重建范围内，必须保留且不被云快照清扫/覆盖。
- `PublicAddress` 的关闭/重绑沿用关系时序规则；有独立地址 ID 的对象生命周期独立于目标，无地址 ID 的对象随所属资源退役。

#### V2 API

- `GET /api/v2/public-addresses`、`GET /api/v2/public-addresses/{resource_id}`；
- 支持过滤 `address_kind`、`cloud_account`、`region`、`status`；响应含公共资源身份块 + `address` / `address_kind` / `address_family` / `binding` 摘要；
- V1 `/api/public-ips` 保持原样，不新增字段。

---

## 4. harvest 侧设计

### 4.1 AssetType 与配置开关

`AssetType` 新增 7 个变体，`AssetType::ALL` 扩为 11 项。`Assets` / `Stats` 新增同名键：

`NETWORK_INTERFACE`、`VPC_PEERING`、`CLOUD_NETWORK`、`SECURITY_GROUP`、`NAT_GATEWAY`、`NETWORK_ACL`、`LOAD_BALANCER`。

> `LOAD_BALANCER`（CLB/SLB）按需求 #7 更新纳入 P1：只采基础信息、VIP 与关联安全组；监听器、转发规则、后端服务器与健康检查仍随后续负载均衡阶段。

> `PublicAddress`（§3.7）不是新的 harvest `AssetType`：harvest 不新增 `PUBLIC_ADDRESS` 采集项，公网地址对象由 atlas 从 `EIP` / `NAT_GATEWAY` / `NETWORK_INTERFACE` 等源行派生。

`AssetToggles` 新增字段（默认 `true`，与现有 4 类一致）：

```toml
[assets]
cloud_host = true
eip = true
vpc = true
subnet = true
network_interface = true
vpc_peering = true
cloud_network = true
security_group = true
nat_gateway = true
network_acl = true
load_balancer = true
```

> 兼容性：`Assets` 新增字段必须带 `#[serde(default)]`，使旧快照仍可被新版本反序列化；`Stats` 同理。
> 开关语义更新为类型级：关闭某类 → 该类型 `type_states.state = skipped`，不影响其他 `complete` 类型的退役；旧版 atlas 因 `coverage.complete=false` 自动停止退役。上线前仍需补齐云账号只读权限，但新策略下单个类型权限失败不再拖垮整份快照（见 §3.5、§4.5）。

### 4.2 工作项与全局资源

- 地域级资源：每地域每类 1 条 `LANE_DEFAULT` 工作项。
  - `NETWORK_INTERFACE`、`VPC_PEERING`、`SECURITY_GROUP`、`NAT_GATEWAY`、`NETWORK_ACL`、`LOAD_BALANCER`
- 账号级/全局资源：
  - `CLOUD_NETWORK` 每轮只生成 **1 条**工作项，不按地域循环。约定：`WorkItem.region = "global"`，reader 忽略地域参数；快照 `regions` 仍记录账号地域范围。

### 4.3 归一字段规范（harvest 行）

通用约定：

- 新对象字段使用 `snake_case`；可选字段使用 `Presence<T>` 保持「缺席 / null / 空数组」三态；云 API 不返回的字段保持 `Absent`，不填 `""` / `0` / `false`；
- 有单一云侧 ID 的资源用 `src_resource_id`（资源级必填）；无单一云侧 ID 的子对象/关联用 `identity_key` 表示确定性组合身份（见 §4.6），`src_resource_id` 只放云侧原始 ID（无则空）；`resource_name` 为空时回退 `src_resource_id`（若 `src_resource_id` 为空则回退 `identity_key`）；
- `created_time` 统一解析为 RFC3339 UTC；无法解析时置 `Presence::Absent` 并用 `redact::warn` 记录日志（不用 1970 等占位值，不新增 RunReport 字段）；
- 枚举归一字段：`instance_type`（`vpc` / `vbr` / `dcgw` / `vpn` / `unknown`）；组合键使用归一后的值，原始值保留在 `reported_instance_type`；
- `resource_group_id` 作为项目/资源组归属的统一字段名（腾讯 `ProjectId` / 阿里云 `ResourceGroupId`），atlas 侧映射为 `resource_group_external_ref`；既有 host / network domain 的 `project_external_ref` 作为遗留字段兼容保留；
- 关联云资源 ID 用短名 `<role>_id` / `<role>_ids`（如 `vpc_id`、`subnet_id`、`instance_id`、`security_group_ids`、`route_table_id`、`listener_id`）；在 harvest 行内这些字段明确表示云侧 ID，不是 atlas 内部 UUID；
- 云账号/项目等非资源外部标识用短名 `<role>_id`（如 `account_id`、`vpc_account_id`、`peer_account_id`、`resource_group_id`）；其中本地账号（对等连接的 `vpc_account_id`、云联网的 `account_id`）由 harvest 根据运行上下文必填；
- atlas 生命周期时间用 `*_at`（如 `attached_at`）；云侧原始创建时间用 `created_time`（对应云 API `CreatedTime` / `CreationTime`，区别于 atlas 首次发现时间 `created_at`）；
- `region` / `region_name` 由 `MapContext` 填充；`cloud_account` 由 atlas 适配层统一注入，行内不重复；
- 适配层负责把上述短名映射为 atlas payload/内部字段（`vpc_id` → `vpc_external_ref` 等，见 §5.1），云侧 ID 不填入 atlas 内部 UUID 字段。

#### 4.3.1 `NETWORK_INTERFACE`（ENI）

| 字段 | 说明 |
|---|---|
| `src_resource_id` | NetworkInterfaceId |
| `resource_name` | NetworkInterfaceName（空回退 ID） |
| `vpc_id` | VPC ID |
| `subnet_id` | 子网 ID |
| `instance_id` | Attachment.InstanceId（未绑定时空） |
| `mac_address` | MAC |
| `is_primary` | 是否主网卡（`Presence<bool>`） |
| `status` | 云侧状态原值（asset_status） |
| `network_state` | 网络状态（来源支持时） |
| `zone` | 可用区 |
| `attachment_business` | 绑定资源业务类型（`Attachment.BusinessType`，来源支持时） |
| `device_index` | 网卡设备索引（`Attachment.DeviceIndex`） |
| `attached_at` | 绑定时间（`Attachment.AttachTime`，RFC3339 UTC） |
| `private_ips` | `[{ address, is_primary, public_ip_address, address_id }]`（`address_id` 对应需求 `AddressId`） |
| `ipv6_addresses` | `string[]` |
| `security_group_ids` | `string[]` |
| `description` | 描述 |
| `created_time` | 创建时间 |
| `tags` | 云标签 |
| `rules_state` | `not_applicable` |

#### 4.3.2 `VPC_PEERING`（对等连接）

| 字段 | 说明 |
|---|---|
| `src_resource_id` | 对等连接 ID（腾讯 `PeeringConnectionId` / 阿里云 `InstanceId`） |
| `resource_name` | 名称 |
| `vpc_id` / `vpc_account_id` / `vpc_region` | 本端 VPC、账号、地域（`vpc_account_id` 由 harvest 运行上下文必填） |
| `peer_vpc_id` / `peer_account_id` / `peer_region` | 对端 VPC、账号、地域（必须保留原始 ID） |
| `status` | 连接状态原值 |
| `bandwidth_mbps` | 带宽（可选） |
| `charge_type` | 计费类型（来源支持时） |
| `qos_level` | 服务质量等级（来源支持时） |
| `description` | 描述 |
| `created_time` | 创建时间 |
| `tags` | 云标签 |
| `rules_state` | `not_applicable` |

> 跨账号对等连接可能在两个账号各返回一行同一连接 ID：assemble 阶段按 `src_resource_id` 去重前，先按「本端/对端规范化排序」合并；若字段不一致保留双方值中的非空并记录运行报告。第一梯队实现可先按 `src_resource_id` 唯一校验并在重复时报完整性错误，避免静默覆盖。

#### 4.3.3 `CLOUD_NETWORK`（CCN / CEN）

| 字段 | 说明 |
|---|---|
| `src_resource_id` | CcnId / CenId |
| `resource_name` | 名称 |
| `status` | 状态原值 |
| `account_id` | 所属账号（由 harvest 运行上下文必填） |
| `bandwidth_mode` / `route_mode` | 带宽模式 / 路由模式 |
| `instance_count` | 关联网络实例数量 |
| `qos_level` / `charge_type` / `metering_type` / `bandwidth_limit_type` | 服务质量 / 计费 / 计量 / 带宽限制类型 |
| `route_table_count` | 路由表数量 |
| `description` | 描述 |
| `created_time` | 创建时间 |
| `tags` | 标签 |
| `attachments` | 嵌套数组，见下 |
| `rules_state` | `{ state: not_collected, parts: { route_tables: not_collected, routes: not_collected } }` |

`attachments[]`：

| 字段 | 说明 |
|---|---|
| `identity_key` | `{cloud_network_id}:{instance_type}:{instance_id}`（`instance_type` 用归一值） |
| `instance_type` | 关联实例类型，归一为 `vpc` / `vbr` / `dcgw` / `vpn` / `unknown`（原始值保留 `reported_instance_type`） |
| `instance_id` | 实例 ID |
| `instance_name` | 实例名称 |
| `instance_region` | 实例地域 |
| `instance_account_id` | 实例所属账号 |
| `status` | 关联状态 |
| `attached_at` | 关联时间 |
| `route_table_id` | 关联路由表 ID |
| `cidrs` | 关联实例网段（需求 `cidrs`） |
| `cloud_network_account_id` | 云联网所属云账号（需求 `ccn_uin`） |

#### 4.3.4 `SECURITY_GROUP`

| 字段 | 说明 |
|---|---|
| `src_resource_id` | SecurityGroupId |
| `resource_name` | 名称 |
| `description` | 描述 |
| `region` / `region_name` | 地域（地域级） |
| `resource_group_id` | 腾讯 ProjectId / 阿里云 ResourceGroupId（统一语义：项目/资源组归属 ID） |
| `created_time` | 创建时间 |
| `tags` | 标签 |
| `rules_state` | `not_collected`，parts: `ingress` / `egress` |

> **绑定关系不单独向云查接口**：由主机 / ENI / NAT / LB 行 `security_group_ids` 在 atlas 侧归并为 `security_group_binding`。避免 `DescribeNetworkInterfaces`/`DescribeInstances` 的 N+1 重复调用。

#### 4.3.5 `NAT_GATEWAY`

| 字段 | 说明 |
|---|---|
| `src_resource_id` | NatGatewayId |
| `resource_name` | 名称 |
| `vpc_id` | 所属 VPC |
| `subnet_id` | 所属子网（需求 `subvpcid`，来源支持时） |
| `region` / `region_name` / `zone` | 地域 / 可用区 |
| `nat_type` | NAT 类型（来源支持时） |
| `status` / `network_state` | 网关状态 / 网络状态 |
| `spec` | 规格（来源支持时） |
| `bandwidth_mbps` | 带宽（来源支持时） |
| `internet_max_bandwidth_out` / `max_concurrent_connection` | 最大公网出带宽 / 最大并发连接数 |
| `public_ip_addresses` | 绑定公网地址字符串数组（兼容投影） |
| `public_ip_address_set` | `[{ address, address_id }]`（需求 `public_ip_address_set` 的公网 IP + AddressId） |
| `security_group_ids` | 绑定安全组（来源支持时） |
| `description` / `created_time` / `tags` | 描述 / 创建时间 / 标签 |
| `rules_state` | `not_collected`，parts: `snat` / `dnat` |

#### 4.3.6 `NETWORK_ACL`

| 字段 | 说明 |
|---|---|
| `src_resource_id` | NetworkAclId |
| `resource_name` | 名称 |
| `vpc_id` | 所属 VPC |
| `region` / `region_name` | 地域 |
| `subnet_ids` | 关联子网集合 |
| `description` / `created_time` / `tags` | 描述 / 创建时间 / 标签 |
| `rules_state` | `not_collected`，parts: `ingress` / `egress` |

#### 4.3.7 对既有类型的小幅补齐

- `Eip` 增加可选字段：`eip_network_interface_id`、`eip_private_address`（对应需求 1.4 的 `NetworkInterfaceId` / `PrivateAddressIp`；云 API 不返回则空，不影响现有字段）。
- `Subnet` 已有的 `network_acl_id` 继续作为「子网 → ACL」关联的输入来源（既有 harvest 遗留字段，保持兼容不改名）；`route_table_id` 仅保留为遗留悬挂引用（第一梯队不采路由表对象），阿里云与腾讯云 reader 已映射，补 mock 用例覆盖。

#### 4.3.8 `LOAD_BALANCER`（CLB / SLB）

| 字段 | 说明 |
|---|---|
| `src_resource_id` | LoadBalancerId |
| `resource_name` | LoadBalancerName（空回退 ID） |
| `vpc_id` / `subnet_id` | 所属 VPC / 子网（需求 `vpcid` / `subvpcid`） |
| `zone` | 可用区 |
| `load_balancer_type` | 公网/内网类型（腾讯 `LoadBalancerType`，阿里云 `AddressType`/`NetworkType`） |
| `forward` | 负载均衡实例类型标识（来源支持时） |
| `domain` | 域名（来源支持时） |
| `status` / `status_time` | 实例状态 / 状态更新时间 |
| `resource_group_id` | 所属项目/资源组（需求 `project_id`） |
| `security_group_ids` | 关联安全组 ID 集合 |
| `load_balancer_vips` | VIP 地址集合 |
| `vip_isp` | VIP 运营商（来源支持时） |
| `charge_type` | 计费类型 |
| `created_time` / `tags` | 创建时间 / 标签 |
| `rules_state` | `not_collected`，parts: `listeners` / `rules` |

### 4.6 云字段标准化矩阵（腾讯云 vs 阿里云）

约定：

- **语义字段统一 + 原始值保留**：归一字段用厂商中立名，折叠掉的信息放 `reported_*`（如 `reported_status`、`reported_instance_type`）；
- **`status` 保留云原始字符串**；第一梯队不做跨云统一状态枚举（`PublicAddress` 例外：归一 `status` + `reported_status`）；
- **`created_time` 统一 RFC3339 UTC**，解析失败 → `Presence::Absent` + `redact::warn` 日志（不新增 RunReport 字段）；
- **缺失即 `Absent`**：某云 API 不提供的字段不填默认值；空数组必须是 API 明确的空数组；
- **本地账号由 harvest 必带**：对等连接 `vpc_account_id`、云联网 `account_id` 从采集运行上下文填入；
- **`resource_group_id`**：腾讯 `ProjectId` / 阿里云 `ResourceGroupId`，语义固定为项目/资源组归属 ID；
- **组合身份键用 `identity_key`**，不使用 `src_resource_id`。

#### 4.6.1 公共字段

| 规范字段 | 腾讯云 | 阿里云 | 归一规则 |
|---|---|---|---|
| `resource_name` | `*Name` | `*Name` | 空回退 `src_resource_id` / `identity_key` |
| `region` / `region_name` | `MapContext` | `MapContext` | 本地映射 |
| `zone` | `Zone` / `ZoneId` | `ZoneId` | 主可用区 |
| `status` | `State` / `Status` / `*Status` | `Status` | 原值；`PublicAddress` 另有归一 `status` |
| `created_time` | `CreatedTime` / `CreateTime` | `CreationTime` / `GmtCreate` | 统一 RFC3339 UTC；失败置 `Absent` |
| `description` | `*Desc` / `Description` | `Description` | 统一 |
| `tags` | `TagSet` | `Tags.Tag` | 统一 `[{key, value}]` |
| `resource_group_id` | `ProjectId` | `ResourceGroupId` | 统一语义；atlas 映射 `resource_group_external_ref` |
| `security_group_ids` | `GroupSet` / `SecurityGroupSet` | `SecurityGroupIds.SecurityGroupId[]` | 不返回保持 `Absent` |

#### 4.6.2 对象差异速查

| 对象 | 腾讯云 → 规范字段 | 阿里云 → 规范字段 | 差异处理 |
|---|---|---|---|
| `NETWORK_INTERFACE` | `VpcId`→`vpc_id`；`SubnetId`→`subnet_id`；`Zone`→`zone`；`Primary`→`is_primary`；`Attachment.InstanceId`→`instance_id`；`NetworkState`→`network_state`；`Attachment.BusinessType`→`attachment_business`；`Attachment.DeviceIndex`→`device_index`；`Attachment.AttachTime`→`attached_at`；`PrivateIpAddressSet`（含 `AddressId`→`address_id`）→`private_ips`；`Ipv6AddressSet`→`ipv6_addresses`；`GroupSet`→`security_group_ids`；`NetworkInterfaceDescription`→`description` | `VpcId`；`VSwitchId`→`subnet_id`；`ZoneId`；`Type == Primary`→`is_primary`；`InstanceId`；`NetworkState`；`DeviceIndex`；`AttachTime`；`PrivateIpSets.PrivateIpSet`（顶层 `PrivateIpAddress` 可兜底，公网地址兼容 `AssociatedPublicIp.PublicIpAddress`、`AllocationId`）；`Ipv6Sets.Ipv6Set`；`SecurityGroupIds.SecurityGroupId`；`Description` | 阿里云 ENI 属于 ECS 产品；`NetworkInterfaceSets.NetworkInterfaceSet`；`is_primary` 来源不同；VSwitch → `subnet_id` |
| `VPC_PEERING` | `PeeringConnectionId`、`PeeringConnectionName`、`SourceVpcId`/`DestinationVpcId`、`SourceUin`/`DestinationUin`、`SourceRegion`/`DestinationRegion`、`State`→`status`、`Bandwidth`、`ChargeType`、`QosLevel`、`CreateTime`、`TagSet` | `InstanceId`、`Name`、`Vpc.VpcId`、`AcceptingVpc.VpcId`→`peer_vpc_id`、`RegionId`→`vpc_region`、`AcceptingRegionId`→`peer_region`、`OwnerId`→`vpc_account_id`、`AcceptingOwnerUid`→`peer_account_id`、`Status`、`Bandwidth`、`ChargeType`、`QosLevel`、`GmtCreate`、`Tags.Tag` | 本端账号 `vpc_account_id` 缺失时由 harvest 用当前账号兜底；列表数组键为 `VpcPeerConnects`；方向由 atlas 归一合并 |
| `CLOUD_NETWORK` | `CcnId`、`CcnName`、`State`、owner 字段、`InstanceCount`、`QosLevel`、`ChargeType`、`MeteringType`、`BandwidthLimitType`、`RouteTableCount`、`Description`、`CreateTime`、`TagSet`、`DescribeCcnAttachedInstances`（含 `CcnUin`/`CidrBlock`） | `CenId`、`CenName`、`Status`、`OwnerId`/`AliUid`、`Description`、`CreationTime`、`Tags.Tag`、`DescribeCenAttachedChildInstances`（含 `CenOwnerId`/`CidrBlock`） | `account_id` 由 harvest 必填；`route_mode` / `bandwidth_mode` 若无明确对应字段则删除；attachment `instance_type` 归一 + `reported_instance_type` |
| `SECURITY_GROUP` | `SecurityGroupId`、`SecurityGroupName`、`SecurityGroupDesc`、`ProjectId`→`resource_group_id`、`CreatedTime`、`TagSet`；忽略 `SecurityGroupPolicySet` | `SecurityGroupId`、`SecurityGroupName`、`Description`、`ResourceGroupId`→`resource_group_id`、`CreationTime`、`Tags.Tag` | `is_default` / `vpc_id` 按 fixture 决定是否返回；规则明细不解析 |
| `NAT_GATEWAY` | `NatGatewayId`、`NatGatewayName`、`Description`、`VpcId`、`SubnetId`、`Zone`、`NatType`、`State`、`NetworkState`、`Spec`、`Bandwidth`、`InternetMaxBandwidthOut`、`MaxConcurrentConnection`、`PublicIpAddressSet`（公网 IP + `AddressId`）、`CreatedTime`、`TagSet` | `NatGatewayId`、`Name`、`Description`、`VpcId`、`VSwitchId`、`ZoneId`、`NatType`、`Status`、`NetworkState`、`Spec`、带宽可能无、公网地址由 EIP 绑定、`SecurityGroupId`（fixture）、`CreationTime`、`Tags.Tag` | `nat_type` 保留原值不跨云归一；阿里云公网地址 `Absent`，atlas 从 EIP 行派生；无带宽保持 `Absent` |
| `NETWORK_ACL` | `NetworkAclId`、`NetworkAclName`、`VpcId`、`SubnetSet[].SubnetId`→`subnet_ids`、`Description`、`CreatedTime`、`TagSet` | `NetworkAclId`、`NetworkAclName`、`VpcId`、`Resources`（`ResourceType=VSwitch`→`ResourceId`）或 `VSwitchIds`→`subnet_ids`、`Description`、`CreationTime`、`Tags.Tag` | 缺失时 atlas 由子网 `network_acl_id` 反推；规则不解析 |
| `LOAD_BALANCER` | `LoadBalancerId`、`LoadBalancerName`、`VpcId`、`SubnetId`、`Zone`、`LoadBalancerType`、`Forward`、`Domain`、`Status`、`StatusTime`、`ProjectId`→`resource_group_id`、`SecurityGroupIds`、`LoadBalancerVips`、`VipIsp`、`ChargeType`、`CreateTime`、`TagSet` | `LoadBalancerId`、`LoadBalancerName`、`VpcId`、`VSwitchId`→`subnet_id`、`MasterZoneId`、`AddressType`/`NetworkType`→`load_balancer_type`、`Address`→`load_balancer_vips`、`LoadBalancerStatus`、`ResourceGroupId`、`SecurityGroupIds`、`PayType`、`CreateTime`、`Tags.Tag` | 阿里云 SLB 无 `Forward`/`Domain` 时保持 `Absent`；VIP 由 `LoadBalancerVips` 或单 `Address` 映射 |

#### 4.6.3 待 fixture 锁定

- 阿里云 CEN 关联实例、NAT 规格与公网地址字段（对等连接已按官方文档与真实账号锁定）；
- 腾讯云网络接口 `GroupSet` vs `SecurityGroupSet`、`Primary` 归属；
- `route_mode` / `bandwidth_mode` 等无明确两云对应字段的项，确认后从字段表删除。

### 4.7 规模护栏：单账号主机数上限 1000

第一梯队只支持 **单账号主机数（`CLOUD_HOST` 去重后）≤ 1000**；超过按不支持报错，不发帧。

- **配置**：`service.max_hosts`，默认 `1000`；第一梯队没有“不设上限”模式（`0` 视为配置错误）；提高上限需完成大账号容量实测后另行放开。
- **检查点**：
  1. 抓取期早停：`run` 在每个 `CLOUD_HOST` 工作项完成后累计 manifest 中该类型行数，超过 `max_hosts` 立即中止，不再抓其余类型；
  2. 组装期兜底：`assemble` / 完整性校验在去重后再次校验 `hosts.len() <= max_hosts`，防止漏拦。
- **错误语义**：作为账号级不支持错误（`error_class = unsupported`）进入运行报告，消息包含实际主机数、上限值和账号；整轮 `Aborted`、零帧（不是类型级 `failed`，因为该账号超出支持范围）。
- **对下游影响**：零帧 → atlas 按既有“没收到快照”处理，不清理/不退役任何旧数据。
- **范围**：只限制 harvest 的云快照（`CLOUD_HOST`）；agent / 端侧帧不受此限；其他新增类型的数量第一梯队只统计上报，不拦截。
- **验收/用例**：999、1000 台主机正常发布；1001 台主机返回 `unsupported`、零帧、报告含实际数量；默认配置为 1000；续跑 spool 超限时同样拦截。

### 4.4 厂商 API 映射

腾讯云 API 按 issue 所列；阿里云动作名/版本以官方 OpenAPI 为准，需在实现前用 mock fixture 锁定响应形状。

| 规范对象 | 腾讯云 | 阿里云（已按官方 OpenAPI 核对） | 备注 |
|---|---|---|---|
| `NETWORK_INTERFACE` | `vpc.DescribeNetworkInterfaces`（2017-03-12） | `ecs.DescribeNetworkInterfaces`（2014-05-26） | 腾讯云 `PrivateIpAddressSet`/`GroupSet`；阿里云 `NetworkInterfaceSets.NetworkInterfaceSet`、`PrivateIpSets`/`SecurityGroupIds` |
| `VPC_PEERING` | `vpc.DescribeVpcPeeringConnections`（2017-03-12） | `vpcpeer.ListVpcPeerConnections`（2022-01-01） | 两端账号/地域/VPC ID 原始值保留；阿里云返回 `VpcPeerConnects` 数组 |
| `CLOUD_NETWORK` | `vpc.DescribeCcns` + `vpc.DescribeCcnAttachedInstances`（2017-03-12） | `cbn.DescribeCens` + `cbn.DescribeCenAttachedChildInstances`（2017-09-12） | 账号级资源，每轮一次 |
| `SECURITY_GROUP` | `vpc.DescribeSecurityGroups`（2017-03-12） | `ecs.DescribeSecurityGroups`（2014-05-26） | 只取基本信息，不取策略 |
| `NAT_GATEWAY` | `vpc.DescribeNatGateways`（2017-03-12） | `vpc.DescribeNatGateways`（2016-04-28） | 只取网关与公网地址，不取 SNAT/DNAT 规则 |
| `NETWORK_ACL` | `vpc.DescribeNetworkAcls`（2017-03-12） | `vpc.DescribeNetworkAcls`（2016-04-28） | 只取表与子网关联，不取规则；腾讯云现有 reader 已调该接口补子网 ACL，可复用响应 |
| `LOAD_BALANCER` | `clb.DescribeLoadBalancers`（2018-03-17） | `slb.DescribeLoadBalancers`（2014-05-15） | 只取实例基础信息、VIP 与安全组，不取监听器/转发规则/后端/健康检查 |

阿里云分页按接口声明：多数接口用 `PageNumber` / `PageSize`（1 起）+ `TotalCount`；`ecs.DescribeNetworkInterfaces`（`MaxResults` 10~500）与 `vpcpeer.ListVpcPeerConnections`（`MaxResults` 1~100）使用 `NextToken` / `MaxResults`，以 `NextToken` 为空作为完整性证据（不依赖 `TotalCount`）。每页条数在请求前夹紧到接口允许范围。全局 API（CBN）若不需要 `RegionId`，reader 单独处理请求参数，不复用地域分页默认的 `RegionId` 注入。

### 4.5 失败与完整性

采用**类型级 partial 成功**（契约与语义见 §3.5）：

- 单个工作项（分页/API）失败：记录失败信息后继续其余工作项；按类型聚合为 `complete` / `partial` / `failed` / `skipped`。
- 类型内完整性失败（页数/总数不一致、重复 ID、`allow_empty` 校验不通过）：该类型直接 `failed`，不发布其数据；其他类型不受影响。
- 类型 `partial`：只发布成功工作项的行，不参与退役；`failed` / `skipped`：数组为空，由 `type_states` 声明。
- 全部类型都失败/跳过 → 仍进入 `Aborted` 零帧（底线保留）；只要有至少一种类型 `complete` 或 `partial`，就发布快照。
- `ErrClass::Auth` 权限不足体现在该类型 `type_states`（对外语义 `permission_denied`）和运行报告；运维可用 `assets.<type> = false` 将它设为 `skipped`，不影响其他类型退役。

---

## 5. atlas 侧设计

### 5.1 输入适配（`atlas-wist-ingest::inventory`）

`Snapshot.assets` 新字段全部反序列化为 `Option<Vec<...>>`：
- `None`（旧版 harvest 快照没有该键）→ **payload 不输出该键** → atlas `reported=false`，不参与清扫；
- `Some(vec)`（新版 harvest，含空数组）→ payload 输出该键（空数组也输出）→ atlas `reported=true`。

payload 新增键：

| payload 键 | 来源 |
|---|---|
| `network_interfaces` | `NETWORK_INTERFACE`（`private_ips` 保留数组） |
| `vpc_peerings` | `VPC_PEERING` |
| `cloud_networks` | `CLOUD_NETWORK`（去掉 attachments） |
| `cloud_network_attachments` | 从 `CLOUD_NETWORK[].attachments[]` 拍平，补 `cloud_network_external_ref` |
| `security_groups` | `SECURITY_GROUP` |
| `nat_gateways` | `NAT_GATEWAY` |
| `network_acls` | `NETWORK_ACL` |
| `load_balancers` | `LOAD_BALANCER` |

每行注入 `cloud_account`（沿用帧级 `coverage.account`，与现有 host/network/EIP 口径一致）；不注入 `cloud_account_id` / `cloud_vendor` 独立字段；`rules_state` 原样透传。

`PublicAddress` 不新增 harvest payload 键：由 `elastic_ips` / `nat_gateways` / `network_interfaces` / `load_balancers` / `hosts` 行在 atlas 侧派生（见 §3.7）。

字段映射约定：适配层统一把 harvest 侧短名云侧 ID 映射为 atlas payload/内部的 `*_external_ref` / `*_external_refs`（如 `vpc_id` → `vpc_external_ref`、`subnet_id` → `subnet_external_ref`、`security_group_ids` → `security_group_external_refs`、`subnet_ids` → `reported_subnet_external_refs`）；账号/项目等短名映射为 `*_external_id` / `*_external_ref`（如 `peer_account_id` → `peer_account_external_id`、`resource_group_id` → `resource_group_external_ref`；既有 host / network domain 的 `project_external_ref` 兼容保留）；无单一云侧 ID 的子对象/关联的 `identity_key` 映射为 atlas `external_ref`；云侧 ID 不填入内部 UUID 字段 `*_id`。

同时候选层透传 `coverage.type_states`：适配层将 harvest `AssetType` 键映射为规范 `resource_type` 键（`CLOUD_HOST` → `host`、`NETWORK_INTERFACE` → `network_interface` 等），写入 `envelope.collect.coverage.type_states`；payload 数组存在与否表达“是否观测”，能不能清扫退役由 `scope + account + type_states[resource_type].state == complete` 共同决定（见 §3.5）。

既有 `elastic_ips` 行补 `network_interface_external_ref` / `private_address`（有值时）。

> 适配层末尾的空快照保护改为：`hosts` / `network_domains` / `network_segments` / `elastic_ips` / 新数组全为空才报错。

### 5.2 提取与候选（`atlas-api::ingest`）

新增 `extract_*` 函数，每个返回 `{ candidates, reported }`（模式同 `extract_elastic_ip_candidates`）：

| 函数 | 候选类型 |
|---|---|
| `extract_network_interface_candidates` | `NetworkInterfaceCandidate`（含 `private_ips`、`security_group_external_refs`、`attached_instance_external_ref`） |
| `extract_vpc_peering_candidates` | `VpcPeeringCandidate` |
| `extract_cloud_network_candidates` | `CloudNetworkCandidate` |
| `extract_cloud_network_attachment_candidates` | `CloudNetworkAttachmentCandidate` |
| `extract_security_group_candidates` | `SecurityGroupCandidate` |
| `extract_nat_gateway_candidates` | `NatGatewayCandidate` |
| `extract_network_acl_candidates` | `NetworkAclCandidate` |
| `extract_public_address_candidates` | `PublicAddressCandidate`（从 EIP/NAT/ENI/LB/host 行派生，含 `identity_key`、`address`、`address_kind`、绑定目标 `ResourceRef` / `target_external_ref`） |

各 candidate 携带 `tenant_id`、`environment_id`、`source_kind`、`external_ref`、`name`、`cloud_account`、`region`、`region_name`、`zone`、`status`、`rules_state` 等公共字段。

### 5.3 领域对象

在 `atlas-domain` 增加（可放 `catalog.rs` 或独立 `cloud_network.rs` 并由 `lib.rs` re-export）：

- Resource：`NetworkInterface`、`VpcPeering`、`CloudNetwork`、`SecurityGroup`、`NatGateway`、`NetworkAcl`、`PublicAddress`
- Owned child：`NetworkInterfacePrivateIp`
- Relation：`SecurityGroupBinding`、`CloudNetworkAttachment`、`PublicAddressBinding`（以及既有 `HostNetAssoc`）
- `RulesState` + `RuleCollectionState`（序列化为 JSON 字符串/结构）
- `PublicAddress` 定义 `identity_key`（唯一身份键）、`external_ref`（可为空）、`address`、`address_family`、`address_kind`、`status` + `reported_status`；`PublicAddressBinding` 含 `public_address_id`、`target_resource_type` + `target_resource_id`（组成 `ResourceRef`）、`target_external_ref`、`target_private_address`、`valid_from` / `valid_to`、`observed_at`。
- V1 的 `ElasticIp` / `ElasticIpBinding` / `ElasticIpTarget` 冻结保留（不改结构、不新增能力）；迁移期由同一份 EIP 输入同步维护 V1 投影与 V2 `PublicAddress` 权威表。

公共生命周期字段沿用既有模式：`created_at`、`updated_at`、`last_inventory_at`、`stale_at`、`miss_count`、`ingest_scope`、`cloud_account`。

跨类型内部引用统一使用 `ResourceRef { resource_type, resource_id }`（定义见 [`resource-naming-convention.md`](./resource-naming-convention.md) §3.5）；具体对象仍保留 `<object>_id` 主键。

### 5.4 物化编排与关系解析

在 `atlas-api/src/service.rs` 的 `submit_and_materialize`（sync + async 双路径）中，顺序调整为：

1. 现有：business catalog → retirement gate → network domains → hosts/segments。
2. **新增**：materialize 新对象（ENI、peering、cloud network + attachments、security group、NAT、network ACL、load balancer）；路由表不采。
3. **新增**：`PublicAddress` 派生 + `public_address_binding` 解析（在 EIP/NAT/ENI/LB/host 行物化之后）；同时保留 V1 `ElasticIp` 物化与投影同步（V1 冻结）。
4. **新增**：关系解析 pass（使用本帧物化后的索引 + 库内既有对象）。
5. 现有：各类型清扫（新增类型沿用 `miss_count` 3 轮阈值与 `reported`/`retirement_gate` 闸门）。
6. 其余现有 runtime 物化流程不变。

关系解析对照：

| 关系 | 解析方式 |
|---|---|
| ENI → VPC / 子网 | `vpc_external_ref` → `network_domain.external_ref`；`subnet_external_ref` → `network_segment.external_ref` |
| ENI → 主机 | `attached_instance_external_ref` 匹配 `host_inventory.cloud_instance_id`（T1 确定性证据）；匹配不到保留原文 ref |
| ENI ↔ `HostNetAssoc` | `HostNetAssoc` 是 host ↔ segment 接入关系唯一权威；ENI 解析到 host 后作为其云侧来源/补全：host + segment + ip + `network_interface_id` / `network_interface_external_ref`；agent OS 网卡按 MAC/IP 对齐到同一条；不在 ENI 上另建一套主机接入关系 |
| ENI → 安全组 | `security_group_external_refs` → `security_group_binding`（`target_resource_type = network_interface`） |
| 主机 → 安全组 | `host.cloud.security_group_ids`（既有字段） → `security_group_binding`（`target_resource_type = host`） |
| NAT → 安全组 | 若云返回 `security_group_external_refs`，同样写绑定；资源行上的数组仅作输入/投影，不直接作为查询依据 |
| 公网地址 → 目标（`public_address_binding`） | EIP/WanIP 行、NAT 公网地址、ENI 私网 IP 公网地址、host 公网地址按 §3.7 派生/匹配 `PublicAddress`；目标用 `ResourceRef`（`host` / `network_interface` / `nat_gateway`）；未解析保留 `target_external_ref`；每个 `PublicAddress` 当前最多一条未封口绑定；ENI 多私网 IP 场景记录 `target_private_address`；V1 `elastic_ip_binding` 与 `elastic_ip.bound_*` 仅作冻结兼容/投影同步 |
| NAT → 公网地址 | `public_ip_addresses` 仅作快照投影；权威 = `PublicAddress`（优先按地址匹配已有 EIP/WanIP 对象并绑定 NAT，未命中生成 `address_kind=nat_public_ip`）；暴露面查询按 `PublicAddress` 去重 |
| 子网 ↔ ACL | 写入时序表 `network_acl_association`（`network_acl_id` + `network_segment_id`）；`network_segment.network_acl_id` 作为当前态兼容投影同步更新；`network_acl.reported_subnet_external_refs` 仅作快照 |
| 子网 → 路由表（后置） | 第一梯队不采路由表对象，不建关联表；`network_segment.route_table_id` 仅保留为既有遗留悬挂引用 |
| 对等连接 → VPC 域 | 本端/对端 `vpc_external_ref` + 账号/地域匹配 `network_domain`；对端可能不在本租户 → 保持 `peer_domain_id = None`，原始 ID 必需；跨账号重复上报按连接 `external_ref` 归一合并 |
| 云联网关联实例 → 资源 | `instance_type` + `instance_external_ref`：VPC 类型解析到 `network_domain`；其他类型保留原始引用，写入 `target_resource_type` / `target_resource_id`（未解析为空） |

关系解析结果写入规则：

- 解析成功后写入内部 UUID；跨类型目标统一用 `ResourceRef { resource_type, resource_id }` 表达；
- 未解析（跨租户、对象未采集、只有外部 ID）时保留原始 `*_external_ref` / `instance_external_ref`，`resource_id` 为空，**不得用外部 ID 填 `resource_id`**。

所有关系均统一时序化（`valid_from` / `valid_to`），规则见 §5.4.2；查询默认只取当前态（`valid_to IS NULL`），历史窗口保留不物理删除。

跨账号对等连接归一：同一 `external_ref` 只保留一个对象，两端按 `(account_id, region, vpc_external_ref)` 确定性排序写入 `vpc_*` / `peer_*`；两账号重复上报同一连接时合并为一条，不生成方向相反的两条对象。

`HostNetAssoc` 仍是 host ↔ segment 接入关系的唯一权威；云侧 ENI 只是其来源之一，不再在 ENI 侧生成第二套独立的主机接入关系。

#### 5.4.1 ENI ↔ `HostNetAssoc` 生成与对账规则

**生成来源与优先级**

1. **云 ENI（首选）**：`NETWORK_INTERFACE` 本帧可用时，对每张已绑定主机且有私网 IP 的 ENI，按每个私网 IP 生成/更新 `HostNetAssoc`：
   - `host_id`：`attached_instance_external_ref` + 本帧/库内 `host_inventory.cloud_instance_id`（按 `tenant_id + cloud_account + cloud_instance_id` 匹配，避免跨账号同 ID 误合）；解析不到主机则不建关联，仅保留 ENI 资源；
   - `network_segment_id`：优先用 ENI `subnet_external_ref` → `network_segment.external_ref`；缺失时按 IP 长前缀 CIDR 匹配兜底；仍解析不到则不建关联；
   - `ip_addr`：该 ENI 的全部私网 IP（含辅 IP、IPv6；IPv6 需通过 subnet_id 解析段），每条 IP 一条 `HostNetAssoc`；
   - `network_interface_id` = ENI 内部 UUID，`network_interface_external_ref` = ENI 云 ID；`layer = physical`；
   - `iface_name` 保留 agent 观测值（若有），无则空；后续可用 MAC 对齐 OS 网卡。
2. **云主机摘要（兜底）**：`NETWORK_INTERFACE` 未采集 / `skipped` / `failed` / `partial` 未覆盖该主机时，继续用 `HostCandidate.ip_addr + subnet_external_ref / CIDR` 生成一条兜底关联（`network_interface_id = NULL`）。
3. **agent OS 网卡（端侧证据）**：现有 `interfaces` / 端侧网络候选仍按原路径生成 `HostNetAssoc`；若与 ENI 或主机摘要命中同一 `(host, segment, ip)`，合并到同一条关联，不新建重复行；后续可加 MAC 精确对齐到 `network_interface_id`。

**合并/冲突规则**

- `HostNetAssoc` 身份仍为 `(host_id, network_segment_id, ip_addr)`（`assoc_id` = `stable_uuid("host_net_assoc", "{host_id}:{segment_id}:{ip_addr}")`）；同一宿主同一 IP 只保留一条未封口关联。
- 兜底关联与 ENI 关联同键时：复用已有行，补写 `network_interface_id` / `network_interface_external_ref`，保留最早 `valid_from` 与已有 `iface_name`。
- ENI 明确 `subnet_external_ref` 与兜底 CIDR 匹配出的段不一致时，以 ENI 显式 subnet 为准：封口旧段关联，创建指向 ENI 段的新关联。
- 同一主机同一 IP 出现多个 ENI 指向不同段：记冲突日志，不自动合；优先保留已有未封口关联。
- ENI 未解析到主机或段时不写关联，下一帧 ENI 仍在上报时会重新尝试解析。

**封口/解绑规则**

- `materialize_candidates` 不再在主机/段循环末尾无条件封口所有未见关联；封口移到 ENI 关系解析之后统一执行。
- 每帧按主机收集 `keep` 集合 = 主机摘要生成 + 本帧 ENI 生成 + 本帧 agent 观测生成的全部 `assoc_id`。
- 源类型状态门控：
  - ENI 关联（`network_interface_id IS NOT NULL`）仅在 `NETWORK_INTERFACE` 本帧 `complete` 时才允许封口未见项；
  - 主机摘要关联（`network_interface_id IS NULL`）仅在 `CLOUD_HOST` 本帧 `complete` 时才允许封口；
  - 端侧帧维持现有封口逻辑（观测到主机的帧可封口旧关联）；
  - `partial` / `failed` / `skipped` 的类型只 upsert/link，不封口。
- ENI 解绑 / 换机 / 删除：ENI 本帧 `complete` 且已无绑定主机或 IP 变化时，封口旧关联（`valid_to = now`）；ENI 退役随现有 stale 流程，关联随之封口。
- `host_net_assoc` ALTER 增加 `network_interface_id UUID NULL`、`network_interface_external_ref TEXT NULL` 及 `network_interface_id` 索引（见 §5.5）。

**物化顺序调整**

原 `materialize_candidates`（domains → hosts/segments → host fallback assoc → 立即封口）拆为：

1. hosts/segments 物化 + 主机摘要兜底 assoc（**不封口**）；
2. 新对象物化（ENI、peering、CCN、SG、NAT、ACL）；
3. `PublicAddress` 派生 + `public_address_binding` 解析；同时保留 V1 `ElasticIp` 物化（V1 冻结，迁移期维护投影）；
4. 关系解析 pass：ENI→HostNetAssoc 生成/合并、安全组绑定、子网↔ACL、`public_address_binding`、CCN attachment 等；
5. 按 `type_states` 门控执行关系封口与各类型退役清扫。

**无云数据 / 纯端侧场景**

- 无云 API 数据（IDC / 本机房主机，或该云账号未接入 harvest）：不依赖 ENI / 云主机摘要；继续走现有 agent 端侧路径：
  - `interfaces[]` 生成 `NetworkSegmentCandidate`（`external_ref` 为空）与 `HostNetAssoc`（`iface_name` = OS 网卡名、`layer` 按 `classify_interface` 分类）；
  - 段：若同 CIDR 恰好对应一个云子网则认领该段，否则落 default 域；没有任何云子网时直接建端侧观测段；
  - `HostNetAssoc.network_interface_id` / `network_interface_external_ref` 保持为空；主机 `cloud_instance_id` / `cloud_account` 为空；
  - 主机与关联的退役仍按端侧规则（`EDGE_SEGMENT_IDLE_RETIRE_AFTER` / 主机观测）；`coverage.type_states` 不参与。
- 有云 API 但 `NETWORK_INTERFACE` 未覆盖该主机（`skipped` / `failed` / `partial`）：
  - 云主机摘要（`ip + subnet_external_ref / CIDR`）继续生成兜底关联（`network_interface_id` 为空）；
  - agent 观测的网卡关联照常写入；
  - 已存在的 ENI 关联（`network_interface_id` 非空）因 ENI 类型非 `complete` 不被封口；
  - 不回填 `network_interface_id`，直到 ENI 数据在后续帧可达且命中同一 `(host, segment, ip)` 时自动合并补全。
- 只有 ENI 云侧数据、主机无 agent 且无非云主机记录：ENI 可解析到同名云主机（`host_inventory.cloud_instance_id`）时正常建关联；解析不到主机时 ENI 落库但不建 `HostNetAssoc`（`attached_host_id = NULL`），不阻塞其他类型。
- 后续云数据恢复时：同一 `(host, segment, ip)` 的端侧 / 主机摘要关联复用旧行并补写 `network_interface_id`，不产生第二条关联；云数据永久不可用时，拓扑仅依靠端侧网络事实，拓扑完整度不等于云网侧完整度，但不阻塞主线。

#### 5.4.2 关系时序语义（统一 `valid_from` / `valid_to`）

采用方案 A：**所有关系时序化**。关系表统一列：`valid_from TIMESTAMPTZ NOT NULL`、`valid_to TIMESTAMPTZ NULL`、`CHECK (valid_to IS NULL OR valid_to > valid_from)`；未封口唯一索引 `WHERE valid_to IS NULL`。

适用关系表：

- `host_net_assoc`（现有，已有时序）
- `security_group_binding`
- `cloud_network_attachment`
- `public_address_binding`（新增独立时序表；每个 `PublicAddress` 最多一条未封口绑定；V1 `elastic_ip_binding` / `elastic_ip.bound_*` 冻结保留并作迁移期投影同步）
- `network_acl_association`（新增独立时序表；`network_segment.network_acl_id` 作为当前态兼容投影）

规则：

1. **关系身份变化才开新窗口**：任一关系端点变化（host / segment / ip、source / target、`PublicAddress` / target、子网 / ACL）→ 旧行 `valid_to = now`，新建 `valid_from = now` 的行；关系重现则建新窗口。
2. **关系属性变化原地更新**：`weight`、`status`、`scheduler`、`iface_name`、`is_primary` 等属性只更新当前行，不新开 interval（避免每次轮询都膨胀）。
3. **解绑/删除不物理删行**：`valid_to = now` 封口；行保留，满足需求 §4.3 的“关系解绑生命周期语义”。
4. **默认查询只看当前态**：`valid_to IS NULL`；V2 列表/详情/拓扑默认只返回当前关系；历史查询（`as_of` / `include_closed`）后续再开，不在第一梯队强制提供。
5. **关闭历史保留与清理**：第一梯队不自动清理已封口历史行；后续定保留期/归档策略。
6. **类型状态门控**：父/端点类型 `partial/failed/skipped` 时，不因本帧未见而封口旧关系（与 §3.5 一致）；只有对应类型 `complete` 可见部分缺席时才关闭。
7. **唯一性**：每张关系表用 `valid_to IS NULL` 局部唯一索引保证“当前态唯一”，已封口旧行允许与当前行共享业务键；`assoc_id/binding_id` 等行主键仍全局唯一。
8. **关闭后的重开**：同一业务键在关闭后再次出现 → 新建 interval（新行/新 ID），不复用旧行的 `valid_from`。

**验收/用例**

- ENI 绑定主机且有 2 个私网 IP → 生成 2 条 `host_net_assoc`，均带同一 `network_interface_id`；
- 主机摘要 + ENI 同 `(host, segment, ip)` → 1 条关联，链接字段被补全，不重复；
- ENI 显式 subnet 与兜底段不同 → 旧段关联封口、新段关联建立；
- ENI 解绑 → 关联封口（`valid_to` 非空）；
- `NETWORK_INTERFACE` = `partial/failed/skipped` 时 ENI 关联不被封口；
- ENI 主机未解析 → 不建关联，ENI 仍落库，下一帧重试成功；
- sync/async 结果一致（内存与 Postgres parity）。

### 5.5 存储

新增迁移 `wist-atlas/crates/atlas-storage/migrations/0031_cloud_network_first_tier.sql`（当前最新为 0030），末尾写入 `schema_migrations`。

> 具体对象表主键保持类型化 `<object>_id`（如 `network_interface_id`）；关系/多态引用列使用 `*_resource_type` / `*_resource_id`（如 `security_group_binding.target_resource_type`、`cloud_network_attachment.target_resource_type`）；不新增全局 `resource_id` 主键列。owned child / relation 的 `external_ref` 存 harvest `identity_key`（组合身份键），云侧原始子 ID 另列存在时保留。
>
> `cloud_network_attachment`、`security_group_binding`、`public_address_binding`、`network_acl_association` 是关系表，不进入 `resource_type` 注册表；均带 `valid_from` / `valid_to`（规则见 §5.4.2）；退役随父对象/端点生命周期，不行使独立账号级退役权。V1 `elastic_ip_binding` 冻结保留。

表（公共列省略：`tenant_id`、`environment_id`、`cloud_account`、`created_at`、`updated_at`、`last_inventory_at`、`stale_at`、`miss_count`、`ingest_scope`）：

| 表 | 关键列 / 唯一键 |
|---|---|
| `network_interface` | PK `network_interface_id`；`external_ref`、`name`、`vpc_external_ref`、`network_domain_id`、`network_segment_id`、`attached_instance_external_ref`、`attached_host_id`、`mac_address`、`is_primary`、`status`、`zone`、`description`、`created_time`、`tags JSONB`、`rules_state JSONB`；UNIQUE(`tenant_id`,`external_ref`) |
| `network_interface_ip` | PK `(network_interface_id, address)`；`family`、`is_primary`、`public_ip_address`；索引 `address` |
| `vpc_peering` | PK `vpc_peering_id`；`external_ref`、`name`、`status`、`vpc_external_ref`、`vpc_account_external_id`、`vpc_region`、`peer_vpc_external_ref`、`peer_account_external_id`、`peer_region`、`local_domain_id`、`peer_domain_id`、`bandwidth_mbps`、`description`、`created_time`；UNIQUE(`tenant_id`,`external_ref`) |
| `cloud_network` | PK `cloud_network_id`；`external_ref`、`name`、`status`、`owner_account_external_id`、`bandwidth_mode`、`route_mode`、`description`、`created_time`、`tags`、`rules_state`；UNIQUE(`tenant_id`,`external_ref`) |
| `cloud_network_attachment` | PK `attachment_id`；`cloud_network_id` FK、`external_ref`、`instance_type`、`instance_external_ref`、`instance_name`、`instance_region`、`instance_account_external_id`、`status`、`attached_at`、`route_table_external_ref`、`target_resource_type`、`target_resource_id`、`valid_from`、`valid_to`；局部唯一 open(`tenant_id`,`external_ref`) WHERE `valid_to IS NULL` |
| `security_group` | PK `security_group_id`；`external_ref`、`name`、`description`、`region`、`region_name`、`resource_group_external_ref`、`created_time`、`tags`、`rules_state`；UNIQUE(`tenant_id`,`external_ref`) |
| `security_group_binding` | PK `binding_id`；`security_group_id` FK、`target_resource_type`、`target_resource_id`、`target_external_ref`、`observed_at`、`valid_from`、`valid_to`；局部唯一 open(`tenant_id`,`security_group_id`,`target_resource_type`,`target_external_ref`) WHERE `valid_to IS NULL` |
| `nat_gateway` | PK `nat_gateway_id`；`external_ref`、`name`、`vpc_external_ref`、`network_domain_id`、`subnet_external_ref`、`region`、`zone`、`nat_type`、`status`、`network_state`、`spec`、`bandwidth_mbps`、`internet_max_bandwidth_out`、`max_concurrent_connection`、`public_ip_addresses JSONB`（内部投影）、`public_ip_address_set JSONB`（对外规范字段）、`security_group_external_refs JSONB`、`description`、`created_time`、`tags`、`rules_state`；UNIQUE(`tenant_id`,`external_ref`) |
| `load_balancer` | PK `load_balancer_id`；`external_ref`、`name`、`vpc_external_ref`、`network_domain_id`、`subnet_external_ref`、`region`、`zone`、`load_balancer_type`、`forward`、`domain`、`status`、`status_time`、`resource_group_external_ref`、`security_group_external_refs JSONB`、`load_balancer_vips JSONB`、`vip_isp`、`charge_type`、`created_time`、`tags`、`rules_state`；UNIQUE(`tenant_id`,`external_ref`) |
| `public_address` | PK `public_address_id`；`identity_key`、`external_ref`（可空）、`address`、`address_family`、`address_kind`、`status`、`reported_status`、`provider`、`charge_type`、`bandwidth_mbps`、`region`、`zone`、`tags`、`created_time`；UNIQUE(`tenant_id`,`identity_key`)；`external_ref` 非空时局部唯一 `(tenant_id, cloud_account, external_ref)` |
| `network_acl` | PK `network_acl_id`；`external_ref`、`name`、`vpc_external_ref`、`network_domain_id`、`region`、`reported_subnet_external_refs JSONB`（仅云原始值快照，非权威关系）、`description`、`created_time`、`tags`、`rules_state`；UNIQUE(`tenant_id`,`external_ref`) |
| `host_net_assoc`（ALTER） | 增加 `network_interface_id UUID NULL`、`network_interface_external_ref TEXT NULL`（ENI ↔ 主机接入关联；`HostNetAssoc` 仍为接入关系权威） |
| `public_address_binding`（新增） | PK `binding_id`；`public_address_id` FK、`target_resource_type`、`target_resource_id`、`target_external_ref`、`target_private_address`、`observed_at`、`valid_from`、`valid_to`；局部唯一 open(`public_address_id`) WHERE `valid_to IS NULL`；索引 `(tenant_id, target_resource_type, target_resource_id)`；`external_ref` 为空的对象随所属资源退役 |
| `network_acl_association`（新增） | PK `association_id`；`network_acl_id` FK、`network_segment_id` FK、`valid_from`、`valid_to`；局部唯一 open(`tenant_id`,`network_acl_id`,`network_segment_id`) WHERE `valid_to IS NULL`；`network_segment.network_acl_id` 作为当前态兼容投影同步更新 |

索引：各类 `(tenant_id, cloud_account)`、`(tenant_id, region)`（按需）、父 ID 外键索引、`stale_at IS NULL` 局部索引，模式对齐 `0010_elastic_ip.sql` / `0020_network_cloud_attributes.sql`。

存储 trait：新增 `CloudNetworkStore` / `AsyncCloudNetworkStore`（或等价命名），在 memory 与 postgres 两个实现中同时落地，并补 `async_parity` / live SQL 测试。

### 5.6 退役语义

沿用现有对象退役模式，但改为**类型级门控**（见 §3.5）：

- 仅当该资源类型 `reported_for_sweep = reported && scope 有效 && account 存在 && type_states[resource_type].state == complete` 且 `retirement_gate.account=Some(...)` 才做缺席计数；
  - `partial` / `failed` / `skipped`：仍 upsert 已有行，但不推 `miss_count`、不标 stale；
  - 旧快照无 `type_states` 时回退 `scope == account && complete && account`；
- 连续 `NETWORK_RETIRE_AFTER_COMPLETE_SNAPSHOTS`（3）份类型级 `complete` 快照未见 → `stale_at` 置位、`miss_count` 记录；
- 重新出现 → 清 `stale_at`、`miss_count=0`；
- Owned child（`network_interface_ip` 等）随父对象级联清扫，且受父类型 `type_state` 约束：父对象本帧出现但子集合缺失时，对子对象按同一规则独立计数；父对象退役时子对象同步退役。
- `PublicAddress`（非 harvest 直接类型）的清扫门控按其派生来源组合：有独立地址 ID 的 EIP/WanIP 随 `EIP`、NAT 派生地址随 `NAT_GATEWAY`、ENI 公网地址随 `NETWORK_INTERFACE`、主机公网地址随 `CLOUD_HOST`（仅在对应来源 `complete` 且未见时推进 `miss_count`；来源 `partial/failed/skipped` 只 upsert、不推进）；无独立地址 ID 的对象随所属资源退役；V1 `elastic_ip` 继续按现有 `EIP` 门控。
- Relation（`cloud_network_attachment`、`security_group_binding`、`public_address_binding`、`network_acl_association`）不做账号级独立退役：随父对象/端点缺失或不再上报时封口（`valid_to = now`），不物理删行，不单独行使退役权。

`rules_state` 不参与退役判断。

### 5.7 HTTP / 查询 / 拓扑 API（V2）

第一梯队新增能力全部放在 **`/api/v2/...`**，字段统一 `snake_case`；**既有 V1 `/api/...` 接口不变、不新增字段/能力**（camelCase 仅作为 V1 历史兼容）。

新增列表 + 详情接口：

- `GET /api/v2/network-interfaces`、`GET /api/v2/network-interfaces/{resource_id}`
- `GET /api/v2/vpc-peerings`、`GET /api/v2/vpc-peerings/{resource_id}`
- `GET /api/v2/cloud-networks`、`GET /api/v2/cloud-networks/{resource_id}`（含 attachments 摘要）
- `GET /api/v2/security-groups`、`GET /api/v2/security-groups/{resource_id}`（含 bindings 摘要）
- `GET /api/v2/nat-gateways`、`GET /api/v2/nat-gateways/{resource_id}`
- `GET /api/v2/network-acls`、`GET /api/v2/network-acls/{resource_id}`（含关联子网摘要）
- `GET /api/v2/public-addresses`、`GET /api/v2/public-addresses/{resource_id}`（含 binding 摘要；详情返回 `address` / `address_kind` / `address_family`）

查询参数统一：`tenant`（**必填**，多客户部署传 `cust_id`，单库部署传租户 UUID）、`cloud_account`、`region`、`zone`、`status`、`src_resource_id`、`limit`、`cursor`、`include_deleted`；详情接口额外支持 `include_history`（列表摘要不含关系，列表传 `include_history` 返回 400）；`/api/v2/public-addresses` 额外支持 `address_kind`、`address` 过滤；`/api/v2/network-interfaces` 额外支持 `network_domain_id`、`network_segment_id`、`attached_host_id`、`private_ip`、`subnet_external_ref`、`vpc_external_ref` 精确过滤（多条件之间为 AND；UUID / IP 参数格式不合法、空项或空串返回 400，IP 保留原始文本等值比较、不做规范化）。`private_ip` 与 `address` 都接受单个 IP 或逗号分隔的 IP 集合（集合内 OR，跨参数 AND；单次最多 200 个地址，超过返回 400），供归因侧按批查询而不必每个地址发一次请求。

查询参数严格校验（平台内第三方契约）：

- 未知参数一律 400（JSON 错误体 `{status:"error", code:"400", message}`），不静默忽略；
- 每个 endpoint 只接受自身支持的条件：例如 `address_kind` / `address` 仅 `/api/v2/public-addresses`，`network_domain_id` / `network_segment_id` / `attached_host_id` / `private_ip` / `subnet_external_ref` / `vpc_external_ref` 仅 `/api/v2/network-interfaces`，`zone` 不适用于云联网/安全组/ACL/对等连接，`region` 不适用于全局的 `cloud_network`；`include_history` 仅 `cloud-networks` / `security-groups` / `network-acls` / `public-addresses` 的**详情**接口支持；
- `limit` 必须在 `1..=500`，`cursor` 必须是上一页返回的 UUID 游标；详情接口拒绝列表专用参数；
- `include_deleted` 默认 `false`，为 `true` 时列表包含已退役（`stale_at` 非空）资源且 `deleted=true`；详情按 `resource_id` 始终可返回已退役对象；
- 详情接口 `include_history` 默认 `false`，为 `true` 时关系摘要包含已封口（`valid_to` 非空）的历史关系，并在摘要中输出 `valid_to`（公网地址单一 `binding` 取最新一期：优先开放关系，否则最近封口关系）；
- 单库多租户部署下缺失/非 UUID `tenant` 直接 400，不再回退“第一台主机的租户”；多客户部署由 `cells` 按 `cust_id` 或单客户兜底选择独立库，租户隔离边界是客户库；
- 每次 V2 查询向 stderr 输出审计行（action / endpoint / tenant_id / resource_id，不含凭据）。读接口统一要求 `Authorization: Bearer <WIST_ATLAS_TOKEN>`；令牌是部署级凭据，对外开放给多个第三方时应由部署方按信任边界拆分实例/前置网关并做调用方审计，不能把单令牌当成租户隔离。

关系数组三态：可采集但可能不存在的关联数组统一保留三态——`[]` 表示已采集且无关联；`null` 表示未采集或来源不支持；非空数组为已采集关联。覆盖 ENI 的 `private_ips` / `ipv6_addresses` / `security_group_external_refs`、云联网关联的 `cidrs`、NAT 的 `public_ip_address_set` / `security_group_external_refs`、LB 的 `load_balancer_vips` / `security_group_external_refs`、ACL 的 `reported_subnet_external_refs`。NAT 对外只返回规范字段 `public_ip_address_set`（含 `address_external_ref`）；内部 `public_ip_addresses` 仅作派生投影，不再在 V2 响应中重复输出。

分页采用社区惯用的 cursor 分页：

- 请求：`limit`（默认 50，最大 500）+ 不透明 `cursor`（首次不传）；
- 响应：`{ "status": "ok", "data": { "items": [...], "next_cursor": "...|null" } }`；`next_cursor` 为空表示结束，满足“总数或后续分页标识”要求；
- 不走 offset（避免分页期间插入/删除导致漂移），默认不返回全量 `total`；如后续确有需要可作为可选字段补充。
- PostgreSQL 存储将租户/退役/过滤谓词/`resource_id` keyset 游标/`limit+1` 下推到 SQL（`ORDER BY <id> LIMIT limit+1`），不再把租户全部文档读入内存；内存/替身 store 使用与 SQL 一致的谓词语义。

列表返回**摘要 DTO**（公共身份块 + 关键属性，不加载/返回关系与长数组）；详情返回**完整对象并内嵌关系摘要**（如 ENI 的 `network_segment_name` / `attached_host_name` / `security_group_ids` 与可读名、云联网 `attachments`、安全组 `bindings`、ACL `associations`、公网地址 `binding`），不要求调用方逐个再请求。

`/api/v2/...` 已纳入 `/api/openapi.json` 与 `/api/docs`（与 V1 读接口共用 `documented_routes()` 和 Bearer 鉴权）；查询参数以 OpenAPI `IntoParams` 声明，响应引用摘要/详情各自 schema。

每个对象响应包含公共字段块（`tenant_id`、`atlas_tenant_id`、`resource_id`、`src_resource_id`、`cloud_account`、`region`、`zone`、`resource_type`、`resource_name`、`status`、`first_seen_at`、`last_seen_at`、`updated_at`、`deleted`、`rules_state`）和对象专有字段；`tenant_id` 与 `?tenant=` 入参同一 ID 空间（多客户部署 = 客户号，单库部署 = 租户 UUID），`atlas_tenant_id` 是 Atlas 内部注册的租户 UUID，两者不混用同名。同时在同一 DTO 层输出需求 #7 的兼容公共字段（不落库）：`source_id`（=`resource_id`）、`source_asset_id` / `asset_code`（=`src_resource_id`）、`asset_name`（=`resource_name`）、`asset_type`（类型编码见下表）、`cloud_vendor`（由 `cloud_account` 前缀派生：`tencent`→`TENCENT_CLOUD`、`aliyun`→`ALIYUN`）、`cloud_account_id`（`cloud_account` 冒号后的账号 ID）、`asset_status`（=`status`）、`cloud_create_time`（=`created_time`）、`cloud_update_time`（=`updated_at`）。

| 内部 `resource_type` | 对外 `asset_type` |
|---|---|
| `vpc_peering` | `VPC_PEERING` |
| `cloud_network` | `CCN` |
| `network_interface` | `ENI` |
| `nat_gateway` | `NAT` |
| `load_balancer` | `CLB` |
| `network_acl` | `ACL` |
| `security_group` | `SECURITY_GROUP` |
| `public_address` | 按 `address_kind`：`EIP` / `WANIP` / `NAT_PUBLIC_IP` / `ENI_PUBLIC_IP` / `LOAD_BALANCER_VIP` / `PUBLIC_ADDRESS` |

`deleted` 语义（与 stale 新鲜度区分）：

- `deleted=true`：资源已被判定删除/退役（内部 `stale_at` 非空，行不物理删除，历史保留）；第一梯队列表默认不返回，详情按 `resource_id` 可返回并带 `deleted=true`；
- 数据新鲜度是另一条轴：看 `last_seen_at` /（主机额外）`observation_state`（`live` / `quiet` / `silent`），不叫 `deleted`；V2 不使用 `include_stale` 参数；后续如需按新鲜度过滤，另加 `observed_before` / `observation_state` 类参数；
- 旧 V1 的 `include_stale` 是历史命名债（实际过滤的是 `stale_at` 即退役行），V1 冻结不动，V2 不继承这个名字；
- 内部列 `stale_at` 保留存量名称（兼容现有存储/测试），仅在 V2 DTO 映射为 `deleted`（可选同时返回 `deleted_at` 以保留时间信息）；
- `include_deleted=true` 可按需分页列出已退役资源；默认列表仍只返回未退役资源。

拓扑图（V2）：

- `GET /api/v2/topology/network-domain/{resource_id}`：新增节点/边（旧 `/api/topology/...` 保持原样）：
  - 节点：`NetworkInterface`、`SecurityGroup`、`NatGateway`、`NetworkAcl`、`PublicAddress`（按需）
  - 边：子网→ENI、ENI→主机、ENI→安全组、主机→安全组、子网→ACL、VPC→LoadBalancer、PublicAddress→Host/ENI/NAT/LB（通过 `public_address_binding`）；路由表随后续阶段
- 新增 L1 图接口 `GET /api/v2/topology/cloud-network`：云账号/地域 → VPC（`NetworkDomain`）→ 对等连接 / 云联网及关联实例，用于验收「VPC → 对等连接/云联网 → 对端 VPC」。

> 通用资源检索 `/api/v2/resources` 暂不在第一梯队强行引入；按类型接口已满足对象查询，后续如消费方需要跨类型检索再加。前端渲染（`wist-atlas-graph`）是否同步扩节点不在本设计强制范围。

---

## 6. 兼容性与发布顺序

1. **warp-parse 无改动**：schema 仍是 `atlas.in.inventory.v1`，帧符号仍是 `DSNAP:`。
2. **部署顺序**：
   1. 先升级 `wist-atlas`（新的 adapter 必须能处理「旧 harvest 快照不含新键 / 不含 `type_states`」→ 回退旧语义；不清理）。
   2. 同步补齐云账号只读权限（腾讯 CAM / 阿里云 RAM）。
   3. 再升级 `wist-harvest`（新 AssetType 默认开启；单类型失败进入 `type_states`，不再拖垮整份快照）。
   4. 若某类接口暂不可用，可先在配置里 `assets.<type> = false` 使该类型变为 `skipped`（不影响其他 `complete` 类型退役；旧版 atlas 因 `complete=false` 自动停止全部退役，安全降级）。
   5. 新 harvest + 旧 atlas 兼容：只要存在非 `complete` 类型，`coverage.complete=false`，旧 atlas 不退役；全部 `complete` 时行为与旧版一致。
3. **旧数据迁移**：不做历史回填/迁移。atlas 云汇集数据可空库重建，新表（含 `public_address` / `public_address_binding`）由下一轮 harvest 完整快照自然重建；仅外部人工录入数据（T2/人工来源）必须保留，不得被云快照清扫或覆盖。既有 host / VPC / subnet / EIP 数据与 UUID 规则不变；V1 `elastic_ip` 冻结并作为迁移期投影同步更新。
4. **规模前置检查**：升级前确认目标云账号主机数 ≤ 1000（`service.max_hosts` 默认 1000）；超限账号的 harvest 会 `Aborted` 零帧，不会破坏 atlas 既有数据。
4. **回滚**：回滚 harvest 后新表不再收到数据，旧快照不含新键 → atlas 不做清理；表数据保留。

---

## 7. 验收与测试

### 7.1 harvest 测试

- 每类资源 × 两个厂商：mock API 响应 fixture → `map_*` 字段断言（必填、三态缺席/null/空数组、原始状态保留）。
- 分页：腾讯 `Limit/Offset`（整数/字符串分别验证）、阿里云 `PageNumber/PageSize` + `max_page_size` 夹紧；全局 `CLOUD_NETWORK` 每轮只采一次。
- 嵌套子资源：CCN attachments 嵌套输出与组合外部键。
- 配置：`AssetToggles` 新字段默认值；关闭任一类型时该类型 `type_states.state = skipped`、`coverage.complete = false`，但 `coverage.scope` 不降级（其他 complete 类型仍可退役）。
- 快照：新 `Assets` 数组序列化/反序列化（含旧快照缺字段反序列化成功）。

### 7.2 atlas 测试

- `atlas-wist-ingest`：新快照 → 新 payload 键与拍平关系；旧快照 → 不含新键；账号/厂商注入正确。
- 提取：每个新 payload 数组的 `reported`（键缺失=false、空数组=true）与字段校验。
- 物化与关系：ENI→VPC/子网/主机/SG、`PublicAddress` 派生与绑定（EIP/WanIP、NAT、ENI/host 公网地址）、子网↔ACL、对等连接/云联网关联。
- 正交性：同一公网地址/安全组绑定/ACL 关联只有一个权威查询来源；`PublicAddress` + `public_address_binding` 为暴露面唯一权威，NAT/ENI/host 行上的地址字段仅为投影且按地址去重；ENI 与 HostNetAssoc 不双写；跨账号对等连接合并为一条；关系表（attachment/target/binding/association）不出现在 `resource_type` 注册表。
- 关系时序：端点变化封口旧 interval 并开新 interval；仅属性变化原地更新不新开；解绑 `valid_to` 非空；重现建新行；默认查询只返回 `valid_to IS NULL`；类型 `partial/failed/skipped` 不封口；`public_address_binding` 与 V1 `elastic_ip.bound_*` 投影同步（迁移期）。
- 清扫：完整快照连续 3 轮缺席 → stale；重出现恢复；`reported=false` 不清扫；`partial` 无账号不清理；`type_states` 中 `partial/failed/skipped` 的类型只 upsert、不推进 miss_count；旧快照无 `type_states` 回退全局语义；`rules_state=not_collected` 保留不退化为空规则。
- harvest 类型级 partial：单类型 API 失败/权限不足 → 其他类型仍发布；`complete/partial/failed/skipped` 状态输出正确；全部类型失败 → `Aborted` 零帧；`allow_empty` 失败归该类型 `failed`。
- 规模护栏：`service.max_hosts` 默认 1000；999/1000 台正常；1001 台返回 `unsupported`、`Aborted` 零帧、报告含实际数量；续跑 spool 超限同样拦截。
- sync/async parity + Postgres live SQL。
- HTTP：列表/详情字段、过滤分页、公共身份字段（`resource_id`/`src_resource_id`/`cloud_account`）。
- 冒烟：扩展 `cloud-inventory-smoke.md`，断言新表行数、`cloud_account`/`ingest_scope` 非空、退役与恢复。

### 7.3 需求验收场景（对应 issue #8）

- 云账号 → 地域 → VPC → 子网 → ENI → 主机
- EIP / 公网地址 → ENI → 主机；同一公网地址仅计一个 `PublicAddress`（NAT/ENI/host 投影不重复计数）
- VPC → 对等连接 / 云联网 → 对端 VPC（保留双方账号、地域、VPC 原始 ID）
- 主机 / ENI → 安全组绑定
- NAT 网关 → 绑定公网地址（`PublicAddress` 匹配/派生 + `public_address_binding`）
- 子网 → 网络 ACL 关联（子网 `route_table_id` 仅保留遗留悬挂引用，路由表对象第一梯队不采）
- 规则后置对象返回 `rules_state.state = not_collected`（NAT 含 snat/dnat 分项，安全组含 ingress/egress 分项）

---

## 8. 风险与待确认

1. **阿里云动作名与响应字段**：`ListVpcPeerConnections`（VpcPeer 2022-01-01）与 `ecs.DescribeNetworkInterfaces` 已按官方 OpenAPI 与真实账号 smoke 锁定；CBN 的 `DescribeCenAttachedChildInstances`、ACL 与子网关联字段仍需真实权限账号复核。不确定的字段保持缺席（三态），不编默认值。
2. **跨账号对等连接去重**：同一连接在双方账号返回两行时的合并规则需要实现时确定，最坏先报重复错误而不是静默丢方向。
3. **AWS 是否同步**：本设计只覆盖腾讯云 + 阿里云；`harvest-aws` 的同类 reader 可后续按同一模型补，core/atlas 模型无需改。
4. **帧体积**：第一梯队只支持单账号 ≤ 1000 台主机（§4.7 护栏，超限 `unsupported` 报错）；在该规模下帧体积预计 4–12 MB，32 MB 上限仍保留作为兜底硬错误。大账号需要先做容量实测，资产分片能力另立项。
5. **接口调用量**：LB 已后置；第一梯队调用量主要为列表分页与 CCN 关联实例，按现有顺序抓取即可。
6. **`resource_id` / `cloud_account_id` / `cloud_vendor` 口径**：atlas 内部不新增这些列；对外规范字段为 `resource_id`（需求字段 `source_id` 在 DTO 映射/兼容别名），`cloud_account` 沿用全键，需要时在 DTO 拆分 → `cloud_account_id`、前缀 → `cloud_vendor`，不改变存储结构。
