# 更新日志

本文件记录 `wist-atlas` 的所有重要变更。格式遵循 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/)，
版本号遵循[语义化版本](https://semver.org/lang/zh-CN/)。

## [0.31.0-alpha] · 2027-01-01

### 新增

- 边缘发现快照转换新增 `payload.packages`（已安装软件清单）：消费 agentd 的
  `kind = "package"` 资源，输出 `items[]`（含 `name` / `kind` / `product_id` / `category` /
  `version` / `source` / `publisher` / `architecture` 等）与摘要字段（`count` / `digest` /
  `truncated` / `listing_cap` / `scanned` / `filtered_out` / 采集器状态）；`os` 行单独放
  `packages.os`。只有看到摘要（含非负 `count` 与 `digest`）才产出 `packages`，
  缺席不触发清扫；摘要行与重复 `os` 行不进软件明细。

## [0.30.0-alpha] · 2026-12-30

### 新增

- 暴露面数据对外只读接口：
  - `GET /api/exposure/hosts`：按租户分页列出已入库暴露面调查的主机摘要（等级/威胁、监听与
    实测计数、外部地址确认到达本机的端口清单），按 `observed_at` 降序；
  - `GET /api/hosts/{id}/exposure`：单台主机的完整最近一次暴露面事实（与
    `GET /api/topology/host/{id}` 的 `exposureFact` 同口径，含 v4 的 probes/targets/claims）。
- 存储层新增按租户列举暴露面事实（`list_host_exposure_extended_facts`）；OpenAPI 同步新增
  `exposure` tag 与相关 schema。

## [0.29.0-alpha] · 2026-12-30

### 新增

- 接收并存储暴露面扩展事实 `wist.extfact.exposure/v4`（`external_probes[]` /
  `external_targets[]` / `external_claims[]` + 逐目标证据字段），新增迁移
  `0038_host_exposure_external_evidence`（三个 JSONB 列，旧行默认空数组）。
- `GET /api/topology/host/{id}` 的 `exposureFact` 带出 v4 字段（OpenAPI 同步：
  `ExposureExternalProbeDoc` / `ExposureCoverageDoc` / `ExposureExternalTargetDoc` /
  `ExposureExternalClaimDoc`，以及逐目标 `latency_ms` / `started_at` / `finished_at` /
  `hit_ttl` / `hit_tos` / `source_ip` / `source_port`）；v3 旧事实仍可读。

### 修复

- 外部目标扫描状态闭集补 `pending`（与 `wist-contracts` 对齐，之前会被误拒）。

## [0.28.0-alpha] · 2026-12-30

### 新增

- 主机落库平台标识 `os_type`（agentd 快照 `os.type`：`linux` / `macos` / `windows`；
  迁移 `0037_host_os_type`），适配器投影 `os.type`。API 层归一成 `platform` 对外暴露。
- 软件资产与安全相关共享库**分平台呈现**：
  - `GET /api/software`、`GET /api/libraries`：每个聚合组增加 `platforms`（主机平台分布，
    按字母序），并支持 `?platform=linux|windows|macos`（先按主机平台过滤再聚合；
    认不出的平台返回 400）；
  - `GET /api/software/hosts`、`GET /api/software/deployments`、`GET /api/libraries/hosts`：
    每条带 `platform`，并支持同样的 `?platform=` 过滤；
  - `GET /api/hosts/{id}/software`、`GET /api/hosts/{id}/libraries` 与 `GET /api/hosts`
    主机项带 `platform`；老快照没有 `os.type` 时为 `null`（不猜）。

## [0.27.0-alpha] · 2026-12-29

### 新增

- `atlas-wist-adapter` 透传 `governed_software[].product_id`（`wist-contracts 0.27.5`）与
  `windows_service` 锚点、`registry_uninstall` / `appx` 声称来源。
- 软件候选与物化落库 `claimed_product_id`（此前恒为空）；`atlas-app` `software_key()`
  改为**产品 id 优先、包名兜底**，同一软件在不同平台/发行版下聚合为一条；旧数据无产品 id
  时行为不变。
- 补单测：跨包名同产品按 `product_id` 分组、`windows_service` 锚点/来源解析与 materialize 传递。

## [0.26.1-alpha] · 2026-12-29

### 修复

- `/api/v2/*` 公共身份块不再把 Atlas 内部注册的租户 UUID 冒充 `tenant_id`：
  响应字段拆分——`tenant_id` 统一为对外客户号（与 `?tenant=` 入参同一 ID 空间，多客户部署 = 客户号、
  单库部署 = 租户 UUID），内部注册 UUID 改由 `atlas_tenant_id` 输出。
- 覆盖全部 v2 列表/详情接口（`vpc-peerings` / `cloud-networks` 等），并同步接口文档与回归测试。

## [0.26.0-alpha] · 2026-12-29

### 新增

- 暴露面扩展事实 `external_reachability[]` 接收并落库归属证据字段：`inbound_match`
  （闭集 `EXPOSURE_INBOUND_MATCH_VALUES`）、`marker_ttl` / `marker_tos`、`marker_hops`（`1..=64`）、
  `dscp_cleared`、`inbound_ambiguous`；旧事实缺字段仍可读。
  `atlas-app` OpenAPI `ExposureExternalReachabilityDoc` 同步输出。

## [0.25.1-alpha] · 2026-12-29

### 兼容

- `EXPOSURE_TERMINATED_AT_HOST_VALUES` 新增 `not_exposed`：
  接受 agentd `terminated_at_host=not_exposed`（可达但本机入站观测未匹配到可归属 SYN）。

## [0.25.0-alpha] · 2026-12-28

### 新增

- **暴露面扩展事实 v3 入库**：`atlas-wist-ingest` 与 `atlas-api` 同时接收
  `wist.extfact.exposure/v1` / `/v2` / `/v3`；v3 新增可选 `external_reachability[]`
  （外部 IP:端口实测 + `terminated_at_host` / `local_inbound` / `port_source` / `scan_state` 等）
  并按闭集严格校验（`kind` / `sharing` / `outcome` / `terminated_at_host` / `port_source` /
  `scan_state` / IPv4 / 端口范围）。
- 迁移 `0036_host_exposure_external_reachability`：`host_exposure_extended_fact` 新增
  `external_reachability JSONB NOT NULL DEFAULT '[]'::jsonb`（旧 v1/v2 数据默认空）；
  主机拓扑 `GET /api/topology/host/{id}` 的 `exposureFact` 与 OpenAPI
  `HostExposureFactDoc` / `ExposureExternalReachabilityDoc` 同步输出。

## [0.24.0-alpha] · 2026-12-28

### 新增

- 新增客户外部地址导出 `GET /api/export/external-addresses?tenant=<cust_id>`（schema
  `wist.external_addresses/v1`，供 field-api 分发到 Center）：只导出未退役的 IPv4
  `public_address` 与未封口绑定；`sharing` 推断（EIP/WanIP/ENI 单一主机/ENI 绑定 → `dedicated`，
  NAT/LB 或多绑定 → `shared`，其余 `unknown`）；同 IP 去重合并并确定性排序，`observed_at` 取最新
  `last_inventory_at`。

## [0.23.0-alpha] · 2026-12-28

### 新增

- **云资产拓扑第一梯队 P0/P1**：新增负载均衡（`load_balancer`）领域模型、存储与迁移 `0035`
  （公网 VIP 派生 `PublicAddress`）；ENI、VPC 对等连接、云联网（含关联实例 `cidrs`）、
  NAT 与网络 ACL 字段补齐；新增 `/api/v2/load-balancers` 列表/详情及拓扑节点/边。
- **V2 查询契约强化**：`tenant` 显式必填与查询审计日志；未知/不支持参数统一 400 JSON；
  新增 `include_deleted`、详情 `include_history`（返回封口关系 `valid_to`）、关系数组三态语义；
  输出需求 #7 兼容字段别名（`source_id` / `source_asset_id` / `asset_type` / `cloud_vendor` / `cloud_account_id` 等）。
- **列表/详情拆分与 SQL 分页下推**：列表返回摘要 DTO，详情返回完整对象与关系摘要；
  `/api/v2` 全部纳入 OpenAPI；PostgreSQL 列表查询将过滤/游标/分页下推 SQL，内存与真库语义一致。

### 变更

- NAT 的 V2 响应只输出规范字段 `public_ip_address_set`，不再重复输出 `public_ip_addresses`；
  `cloud_network` 明确为全局资源，拒绝 `region` 过滤。

## [0.22.0-alpha] · 2026-12-28

### 新增

- **暴露面扩展事实 v2 入库**：同时接收 `wist.extfact.exposure/v1` 与 `/v2`；
  `reachability[]` 新增灯塔侧网段 `vantage_network` 与方向结论 `direction`；
  新增逐灯塔 `reachability_directions[]`（含认领失败灯塔的 `failure_class`），
  迁移 `0034` 存 `reachability_directions` JSONB，旧 v1 默认空数组。
- 主机拓扑视图 / OpenAPI 新增 `reachability_directions`、`ExposureReachabilityDirectionDoc` 与
  `vantage_network` / `direction` 字段；`network_exposure_level` 支持 `0..=4`（4 映射 `none`）。

## [0.21.0-alpha] · 2026-12-26

### 新增

- **主机暴露面扩展事实（Exposure ExtendedFact）**：`atlas.in.extfact.v1` 按 body schema / topic
  分派（`wist.extfact.process/v1` 与新增的 `wist.extfact.exposure/v1`）。exposure 载荷写入独立表
  `host_exposure_extended_fact`（迁移 `0033`，主键 `host_id`，`listeners` / `reachability` 存 JSONB，
  `observed_at` 新者生效）；只 enrich 已存在主机（定位不到计 `unresolved_extended_fact_count`，
  **不新建主机、不参与 discovery 清扫 / `stale_at`**）；Memory 与 Postgres 同步/异步存储实现。
- **主机拓扑视图带暴露面事实**：`HostTopologyView` / `GET /api/topology/host/{id}` 新增
  `exposure_fact` / `exposureFact`（`host_id`、`network_exposure_level`、`threat_level`、
  `listeners[]`、`reachability[]`、`observed_at`、`command_id`、`topic`、`source_name`）；
  未调查过的主机省略该字段；OpenAPI 新增 `HostExposureFactDoc` / `ExposureListenerDoc` /
  `ExposureReachabilityDoc`。

## [0.20.0-alpha] · 2026-12-23

### 修复

- **主机私网地址优先取端侧观测**：`/api/hosts` 与主机 DTO（`/api/topology/host/{id}`、
  `/services`、`/process-overview`、`/process-groups`）的 `privateIps` / `ip` 现在优先使用
  端侧观测到的物理层地址（`host_net_assoc` 中未封口的 `Physical` 层），云侧
  `HostCloudAttributes.private_ips` 补齐并去重；云侧快照未覆盖的主机（IDC 或其他云账号）
  不再返回空地址。容器桥 / 隧道地址与已封口关联不计入。

## [0.19.0-alpha] · 2026-12-22

### 新增

- **安全相关共享库资产（Linux `.so`）**：适配器消费 agentd `kind = "library"` 资源
  （明细 + `library.kind = "summary"` 摘要），新增 `payload.libraries`（`None` = 未采，
  不触发清扫）；领域模型 `LibraryInstance` / `LibraryScanSummary`；迁移
  `0032_library_instance.sql`（`library_instance`、`library_scan`）；ingest 物化与
  `library_count` / `stale_library_count` / `unresolved_library_count` 回执计数；
  Memory / Postgres 同步与异步存储实现。
- **共享库只读 API**：`GET /api/hosts/{id}/libraries`、`GET /api/libraries`、
  `GET /api/libraries/hosts`、`GET /api/libraries/deployments`；`loaded` 保持
  `true` / `false` / `unknown` 三态，支持 `q` / `category` / `loaded` / `host_id` 过滤。

## [0.18.0-alpha] · 2026-12-22

### 新增

- **云资产拓扑第一梯队网络对象与关联关系**：新增 ENI（`NetworkInterface`）、VPC 对等连接
  （`VpcPeering`）、云联网（`CloudNetwork` / `CloudNetworkAttachment`）、安全组
  （`SecurityGroup` / `SecurityGroupBinding`）、NAT 网关（`NatGateway`）、网络 ACL
  （`NetworkAcl` / `NetworkAclAssociation`）与统一公网地址（`PublicAddress` /
  `PublicAddressBinding`）的领域模型、迁移 `0031_cloud_network_first_tier.sql`、
  Memory / Postgres 存储及关系时序与退役语义；ingest 支持第一梯队提取物化与
  PublicAddress 派生绑定。
- **V2 查询与拓扑 API**：新增 7 类网络对象的列表 / 详情接口，以及网络域拓扑与云互联拓扑接口；
  `network-interfaces` 支持 `network_domain_id` / `network_segment_id` / `attached_host_id` /
  `private_ip` / `subnet_external_ref` / `vpc_external_ref` 精确过滤，
  `public-addresses` 支持 `address` 精确过滤；`private_ip` 与 `address` 可传单个 IP 或
  逗号分隔集合（单次最多 200 个、集合内 OR、跨参数 AND），供归因侧按批查询。

## [0.17.1-alpha] · 2026-12-18

### 变更

- **安全访问环境单元允许重名**：同一租户下可创建多个同名「安全访问单元」（如多个「线上」）；
  新增迁移 `0030_secure_access_unit_name_allow_duplicate.sql` 删除旧的名称部分唯一索引，
  废弃 `0026` 的重名清理/唯一索引逻辑；接口与内存实现移除重名拦截，`code` 唯一性保持不变。
  系统单元与业务单元的名称唯一性规则不变。

## [0.17.0-alpha] · 2026-12-17

### 新增

- **支持进程调查扩展事实 `atlas.in.extfact.v1`（issue #6）**：适配器按 `wist.extfact.process/v1`
  接收调查任务产出的进程扩展事实（`host` / `processes`），写入独立 `process_extended_fact` 表，
  按 `(tenant, host, pid, identity)` 只 enrich 已存在的 discovery 进程，不新建主机/进程、
  不改变 `stale_at` 清扫。
- **进程视图合并扩展字段**：`ProcessRuntimeState` 补充 `ppid` / `account` / `start_time` /
  `executable`（新者生效）以及 `extended_fact_observed_at` / `extended_fact_command_id`，
  调查到的父进程、账号、启动时间与可执行路径出现在 Atlas 进程视图。
- Atlas ingest 回执新增 `extended_facts` / `unresolved_extended_facts` 计数；迁移
  `0029_process_extended_fact.sql` 新增 `process_runtime_state.identity` 与 `process_extended_fact` 表。

## [0.16.0-alpha] · 2026-12-16

### 新增

- **新增单机服务清单 `GET /api/hosts/{id}/services`**：返回一台主机上去重后的服务、
  实例与监听端点，并给每个服务打「主服务」分数：业务单元归属、业务目录、服务类型、
  provider、监听暴露度加权，基础设施组件降权且排除出 TOP；同服务名的软件 / 工作负载
  身份与进程兜底身份按证据强度去重。
- **新增主机服务简化拓扑 `GET /api/topology/host/{id}/services`**：只保留主机与去重后的
  服务节点（`host_service_assoc` 边），节点属性带 `endpoints` / `instanceCount` /
  `primaryScore` / `primaryRank` / `primaryReasons`，主服务 TOP3 标注名次。
- **主机拓扑服务节点补主服务属性**：`HostServiceView` 输出 `primary_rank` /
  `primary_score` / `primary_reasons`；完整主机拓扑图的异步装配路径同步携带这些属性，
  且服务 TopN 优先保留主服务。

## [0.15.0-alpha] · 2026-12-15

### 新增

- **主机拓扑节点增加 `publicIps` 属性**：下发主机云侧观测到的普通公网 IP（WanIP）列表，
  空列表不下发属性；VPC 网络域图的主机卡据此展示公网地址（WanIP 不画成独立 `ElasticIp`
  节点，EIP 仍由 `ElasticIp` 节点 / 黄色行表达）。总览图、网段图、服务图与完整拓扑图
  的主机节点同口径携带该属性。

## [0.14.0-alpha] · 2026-12-15

### 新增

- **`GET /api/hosts` 增加单值主地址字段 `ip` / `publicIp`**：分别取 `privateIps` / `publicIps`
  的首个非空项，没有地址时为 `null`（完整列表字段不变）。主机拓扑节点 DTO 同步输出。
  补齐 `wist-agentd#62` 资产字段反馈里单值地址的缺口。

## [0.13.0-alpha] · 2026-12-15

### 新增

- **`GET /api/hosts` 增加主机所在云子网信息**：输出 `subnetExternalRef` 与 `subnetName`，
  只取当前有效、未退役且带云侧 `external_ref` 的网段；多网卡时优先物理层、再按云账号与
  `external_ref` 确定性选取，避免列表抖动。

### 变更（破坏性：公网 IP 接口正名）

- **`GET /api/elastic-ips` 改名为 `GET /api/public-ips`**：响应数据键由 `elasticIps` 改为
  `publicIps`；列表同时返回弹性公网 IP（EIP）与普通公网 IP（WanIP），用 `addressType` 区分
  （`eip` / `wan_ip` / `unknown`）。旧 `/api/elastic-ips` 路径移除。
- 公网 IP 台账不再过滤 WanIP：采集侧两路 `DescribeAddresses` 合并来的 WanIP 也落行，
  历史已退役的 WanIP 随新帧复活；网络域拓扑图的 `ElasticIp` 节点与 `elasticIpCount` 仍只统计
  真正的 EIP，不把 WanIP 画成独立 EIP 节点。

### 修复 / 兼容

- **网络域 `segments[].networkAclId`** 可由采集侧 `DescribeNetworkAcls` 兜底补齐（需
  `wist-harvest >= 0.10.0`）；采集快照中 `network_acl_id: null` 不再导致整份快照被拒收。

## [0.12.1-alpha] · 2026-12-14

### 变更（端点服务身份归一）

- **端点服务按业务身份归一**：同一容器内的进程不再各成一个 `proc:<exe>` 服务，
  而是优先用容器绑定的软件包名识别服务名（如 `spilo` / `postgres`），
  没有软件证据时退回容器镜像仓库名，最后才用可执行名兜底；同一容器里的多条
  进程绑定合并到同一服务实例，同时保留各自进程归属。
- **软件清单先于端点物化**：同一帧和上一帧的 `software_instance` 都可被端点用于
  服务命名，避免软件上报与端点上报先后错位时服务名抖动。
- **身份变更收尾旧绑定与端点**：服务身份从进程名归一到容器/软件包后，同一进程
  过去挂在旧实例上的发现绑定会被关闭，旧服务不再以「活实例」身份留在主机 / 业务
  单元拓扑里。

## [0.12.0-alpha] · 2026-12-14

### 新增（系统单元与 ZTNA 资产模型）

- **安全访问系统**（`SecureAccessSystem`）：`系统单元 → 环境单元 → 主机` 的上一层分组，
  只带名称与状态、不带地址。新增 `GET/POST /api/secure-access-systems`、
  `PATCH /api/secure-access-systems/{id}`、`POST /api/secure-access-systems/{id}/retire`；
  安全访问单元新增 `systemId`（空 = 未归系统）。migration `0028_secure_access_system`。
- **`GET /api/export/ztna/asset-model`**：给 Warp ZTNA 引接的全量资产模型。
  节点 `sys:<uuid>` / `sau:<code>` / `<sau-id>:addrs` / `host:<uuid>`，边 `aggregates` / `contains`；
  `schema_version = 2`，`snapshot_etag` 由规范化后的 nodes/edges 取 sha256，
  `If-None-Match`（或 `etag` 头）命中返回 `304`。
- **`GET /api/secure-access-units/export`**：扁平导出 `{ id, name, state, addrs }`，
  给只做策略同步、不需要拓扑的下游。

### 变更（破坏性：`external_id` → `code`）

- 安全访问单元的对外稳定标识由 `external_id` 改名为 **`code`**（JSON 字段、DB 列、
  唯一索引 `idx_secure_access_unit_code_norm`）。读 `externalId` 的调用方要改读 `code`。
- 节点 id 不随改名变化：导出仍是 `sau:<code>`；没设 `code` 才退回 `sau:<uuid>`。
- migration `0025` 幂等原地改名，兼容历史列名 `external_id` / `key` / `slug`；数据不丢。
- 新增依赖 `sha2`（`snapshot_etag`）。

## [0.11.1-alpha] · 2026-12-13

### 修复（分组名唯一）

- **安全访问单元**与**业务单元**的名称在**同租户内唯一**（忽略大小写与首尾空白）：
  新建 / 重命名撞名返回 `409 secure_access_unit_name_conflict` /
  `409 business_unit_name_conflict`，列表里不再出现两个无法区分的同名单元。
- 新增 migration `0026_secure_access_unit_name_unique`、`0027_business_unit_name_unique`：
  升级时先把历史重名确定性改成 ` (2)` / ` (3)`，再建 `WHERE state = 'active'` 的表达式唯一索引。
- 唯一性只约束**生效中**的单元：退役单元保留原名作为历史记录，不占用名字，
  退役后仍可重建同名单元。

## [0.11.0-alpha] · 2026-12-13

### 新增（安全访问单元）

- 新增**安全访问单元**：一组命名的源地址，供下游防火墙 / 网关 / 安全组按单元授权。
  成员可以是**主机**（按解析时的当前私网地址计算）、**字面 IP** 或 **CIDR**；
  端口 / 协议 / 方向不在这里表达，留给下游策略。
- 支持**从业务单元导入**主机成员：快照语义，导入后不随业务单元自动变化。
- `GET /api/secure-access-units/{id}/effective-ips` 把授权意图解析成地址集合，
  **空集合 = 拒绝全部**（fail-closed）；`?mode=live` 可预览实时解析。
- `POST /api/secure-access-units/{id}/pin` 确认并固化 pinned 快照；确认后成员变化不会自动替换，
  需再次确认。损坏的 pinned 快照直接报 500，不静默回落实时。
- 成员支持关闭（收口授权）与剔除（保留记录、抑制重新导入）；默认只取私网地址，公网需显式开启。
- 新增 migration `0025_secure_access_unit`；内存 / Postgres 两套存储、BFF 代理与 OpenAPI 文档同步。

## [0.10.1-alpha] · 2026-12-13

### 修复（结构图把退役的网段又画回来了）

端侧先报的子网（名字就是 CIDR）在云侧台账接手同一张网后会被退役，主机↔网段的旧关联
也会封口。业务单元结构图遍历关联时既没认封口、也没认退役，于是同一个 CIDR 出现两条：
一条端侧旧段（还带出兜底域 `default`），一条云侧真名（如 `sn-dev-gz06-a`）——
看着像两张网。

现在只画现役：封口的关联跳过，`stale_at` 的网段 / 网域跳过；网域被跳过时它的边也不加，
不留悬空边。

## [0.10.0-alpha] · 2026-12-13

### 新增（业务单元：把主机、服务、网络收进一个业务视角）

- **业务单元与归属**：`GET/POST /api/business-units`、`GET/PUT /api/business-units/{id}`、
  `POST /api/business-units/{id}/retire`，以及归属明细 `GET /api/business-units/{id}/memberships`。
  单元状态只有在役 / 退役，退役不抹历史归属；主机数、服务数按真实归属算，不再拿列表长度充数。
- **结构图** `GET /api/business-units/{id}/topology`：一次返回网域 → 网段 → 主机 → 服务
  四层节点与边，只取物理网络层（容器桥 / overlay 不进图）；单次最多展开 200 台主机，
  超出时以 `truncated` 明示。
- **服务节点带监听端口**：`properties.ports` 是该服务在所有归属主机上的端口并集
  （去重、升序，只收 1–65535）；没采到端点时给空数组，不编造。
- **k8s 工作负载按工作负载识别服务**：同一个 Deployment 的多个 Pod 不再各算一个服务。
- **从 field-api 导入业务单元**：保留来源标识，并记下主机上的 agent 身份（`hostAgentId`），
  可与 field-api 的既有归属对齐。

### 修复（容器里的服务在业务单元里整片消失）

容器 / Pod 上的服务实例绑在容器对象上，而「实例属于哪台主机」原来只认进程绑定，
所以主机视图与业务单元结构里这些服务全都不见了。实例列表、端点台账、同端口端点区分
三处归属解析统一改成进程 / 容器 / Pod 三类都认。

### 升级注意

- 迁移 `0022`–`0024` 纯增量（建表 / `ADD COLUMN IF NOT EXISTS` / 唯一索引归一），无需手工动数据。
- 业务单元目前只能手工建；从 CMDB 自动导入仍是空位。

## [0.9.14-alpha] · 2026-12-12

### 新增（云资产台账字段贯通）

数据面早就采到了，缺的是 atlas 这一层没往外吐（源自 `wist-field-api#13`）。

- **主机**新增 `privateIps` / `publicIps` / `ipv6Addresses` / `region` / `regionName` /
  `zone` / `vpcExternalRef` / `cpuCoreNum` / `memoryMib` / `securityGroupIds` / `tags` /
  `chargeType` / `projectExternalRef` / `projectName`（`/api/hosts` 与主机拓扑都有）。
  `cpuCoreNum` 是厂商原值，**不可跨云比较**（腾讯云 vCPU / AWS 物理核）；`memoryMib` 统一
  MiB。两者的 `0` 都当作「读不到」（AWS 拿不到物理核 / 内存），输出 `null` 而不是 0。
- **弹性公网 IP** 新增 `addressType`（`eip` / `wan_ip` / `unknown`）、`region`、`provider`。
- **网络域 / 网段** 新增 `region` / `regionName`，网段另有 `zone` / `routeTableId` /
  `networkAclId` / `tags`；`/api/network-domains` 列表开始输出 `kind`。
- **软件部署位** 新增 `listeners[]`（agentd 自报的监听端口），并新增
  `GET /api/software/deployments`：跨主机平表，可按软件键 / 角色 / 主机筛。
- **新增 `GET /api/endpoints`**：端口台账。可按 `host_id` / `service_id` / `port` /
  `protocol` 筛，返回端点 + 所属服务 + 所在主机，并派生 `addressScope`
  （`loopback` / `wildcard` / `private` / `public`）与 `scope`（`host` / `container`）。
  `/api/services` 保持精简，没有塞端点明细。
- 网络拓扑 `GET /api/topology/network-domain/{id}` 的 OpenAPI 描述里写明了
  节点 / 边闭集与语义（`CONTAINS` / `ATTACHED_TO` / `BOUND_TO`）与「不分页」的口径。

### 修复（真库上带 jsonb 列的读接口会 500）

`row_to_strings` 只认 uuid / text / timestamptz / bool / 整数 / 浮点，**不认 `jsonb`**。
云属性、网络标签、监听地址都是 jsonb，所以在 PostgreSQL 上 `/api/hosts`、
`/api/network-domains`、软件列表会直接报 `unsupported postgres column type: jsonb`。
打开 `tokio-postgres` 的 `with-serde_json-1` 补齐解码；真库回归用例从 3 红转 6 绿。

### 修复（端点台账的两个口径）

- 只认**未封闭**的进程 / 容器绑定：容器换掉后绑定只封口、不删行，不过滤会让
  `scope` 永远停在 `container`。
- `cpu` 不再是 `cpuCoreNum` 的别名：采集侧从来没有这个字段，而厂商型号这种字符串
  会让整帧被判 `field_invalid`。

### 升级注意

- 迁移 `0018`–`0021` 全部是 `ADD COLUMN IF NOT EXISTS`，纯增量，不需要手工动数据。
- **WanIP 会从 EIP 台账里退出**：`ElasticIp` 只保留可独立申请 / 解绑的 EIP，历史 WanIP 行
  标 `stale_at`（不物理删除）；公网地址由 `host.publicIps` 表达，且 `publicIps` 现在
  **只含 WanIP**，EIP 地址不再重复出现在主机属性里。
- `projectId` 的云侧默认值 `"0"` **原样保留**（未归一成 `null`），跨云口径未定。
- 安全组只有 ID（没有规则 / ENI 维度）；`clusterRole`、容器端口发布（`published` scope）
  暂无数据源，不会出现在响应里。

## [0.9.13-alpha] · 2026-12-07

### 修复（有克隆机的站点 atlas 起不来）

迁移是**每次启动全量重放**的（不按版本跳过），而 `0001` 里还留着 `machine_id` 的
**唯一索引**：`0017` 把它删掉之后，下一次启动 `0001` 又建回来。库里只要有克隆机
（多台共用一个 `/etc/machine-id`），这一步就撞 `23505`，`0001` 整份 batch 回滚，
迁移永远走不到 `0017` —— 现象是 atlas 无限重启、拓扑页空白。

- **`0001` 不再创建 `idx_host_inventory_machine_id`**：`machine_id` 的索引统一由 `0017` 建
  （`(tenant_id, machine_id)` 普通索引），两个文件不会在重放时互相拆台。
- **回归测试钉住**：`0001` 里不得再出现那条 `CREATE UNIQUE INDEX`，否则同名的启动死循环
  会重现。
- **修正 `UPSERT_HOST` 的注释**：`machine_id` 的重复不由 DB 拦，由解析层
  `resolve_host_candidate`（`cloud_instance_id` → `hardware_uuid` → `machine_id` → `host_name`
  加冲突守卫）判定。

已有站点升级后无需手工动数据：`0017` 会 `DROP INDEX IF EXISTS` 残留的唯一索引、
建好租户内普通索引，克隆机继续按 `cloud_instance_id` 各占一行。

## [0.9.12-alpha] · 2026-12-06

### 修复（装了 agentd 的主机显示「无 Agent」）

镜像克隆出来的机器共用同一个 `/etc/machine-id`，解析层按它归并后只剩一台主机，
其余几台的发现快照全被并走 —— 页面表现就是「agentd 明明在跑，卡片却是无 Agent / 遥测未接入」。

- **主机归并按强证据优先**：`cloud_instance_id` → `hardware_uuid` → `machine_id` → `host_name`。
  `machine_id` 命中时还要看更强的证据有没有冲突，冲突就不合并 —— 宁可拆成两行（可见、可修），
  也不静默合并（不可见）。
- **`machine_id` 不再是全局唯一**（迁移 `0017`）：旧的全局唯一索引会让第二台克隆机的写入
  直接撞 `23505`，整份快照被丢。改成 `(tenant_id, machine_id)` 普通索引，唯一性交给解析层。
- **进程 / 容器 / 端点 / 软件按「本帧解析出的主机」归属**，不再按全局 `machine_id` 反查；
  帧里没有主机行、而 `machine_id` 指向多台时，宁可不落地也不猜一台。

### 新增（`hardware_uuid`）

- 主机新增 `hardware_uuid`（Linux `/sys/class/dmi/id/product_uuid` / macOS `IOPlatformUUID`），
  作为 `cloud_instance_id` 之外的第二强证据：由固件 / 虚拟化平台分配，**镜像克隆不会复用**。
- 需要 `wist-agentd` ≥ 0.56.0 才会报这个属性。在那之前主机仍按
  `cloud_instance_id` / `machine_id` 归并 —— 云上共用 machine-id 的克隆机本版即可拆开。

### 升级注意

- 迁移 `0017` 在启动时自动执行且可重放：加列 + 删旧的全局唯一索引 + 建租户内索引。
- **历史数据不会自动拆回**：已经被并到某一台的进程 / 网段关联，等 presence 过期自然退役，
  或按 `cloud_instance_id` 手工拆。**不要直接删主机行**（`identity` / `retirement_owner` 有引用）。
- 一次性变化：某个 `machine_id` 从「独占」变成「多台共用」后，这些进程的稳定键会从
  `machine_id:…` 切到 `host_id:…`，旧行按 presence 退役。

## [0.9.11-alpha] · 2026-12-06

### 修复（生产路径漏了「不推进云子网 presence」）

- 0.9.10 的认领保护只加在了 **sync** 路径，生产走的是 **async**：端侧帧仍会把云子网的
  `miss_count` 清零、`ingest_scope` 改写成 agent scope。现在两条路径逐字一致，
  并在 async 用例里直接断言 `miss_count` / `ingest_scope` 不变。

## [0.9.10-alpha] · 2026-12-06

### 新增（端侧主机回到它所在的 VPC）

- **唯一 CIDR 认领**：端侧上报的**物理层**网段，如果全局恰好对应一个活着的云子网，
  就直接关联到那个云子网：不新建段、不改归属。所以 `10.118.0.0/22 → vpc-lab` 这类
  主机会回到自己的 VPC，`default` 里不再多出一份。
  - 0 个候选、或多个候选（两个 VPC 用同一个 /24）→ 不猜，仍然建兜底段。
  - 容器桥 / overlay 的网段不参与认领（它们不是主机在 VPC 里的位置）。
  - **不推进云子网的 presence**：agent 每 5 分钟一帧，如果让它把 `miss_count` 清零，
    云上删掉的子网就永远退不了役。
- **无可关联的段不再以空框留在图上**：没有关联的段里只有**云子网**算物理层；
  端侧段一旦没人挂着就不再是「主机的位置」（它会按空闲窗口退役）。否则认领后
  旧的兜底副本会在图上多待 24h。

### 修复（图例）

- 迁移 `0016_network_endpoint_assocs`：把 0.9.3 之前建出的每端点网卡关联
  （`veth*` / `cali*` / `flannel*` / `kube-*` / `dummy*` / `vnet*` / `lo`）封口。
  它们不建模，0.9.9 的层级回填会把它们算成 `physical`。

### 测试

- 认领：不搬家、不改名字/scope、不动 `miss_count`；主机落在 VPC 子网上。
- 二义性：两个 VPC 同 CIDR → 不认领，留在兜底域。
- 顺序：端侧先到 / 云侧先到，两种顺序都会收敛到同一份云子网。
- 回放样本：端侧主机确实挂在 vpc-lab / vpc-sec / vpc-dev / vpc-ops 的子网上，
  且这些 CIDR 不再出现在兜底域。
- 迁移 `0016` 在真 PG 上验证：`veth*`/`kube-*`/`cali*`/`lo` 被封口，`eth0`/`docker0` 不动。

## [0.9.9-alpha] · 2026-12-06

### 新增（网络分层：物理 / 容器桥 / overlay）

- **层记在关联上**：`host_net_assoc.layer`。`docker0` / `br-<12 位 hex>` / `cni0` /
  `nerdctl0` / `safeline-*` / `virbr*` 是 `container`；`tun*` / `tap*` / `wg*` / `wt0` /
  `tailscale*` / `vxlan*` 是 `overlay`；其余是 `physical`。`veth*` / `cali*` /
  `flannel*` / `kube-*` 这类每端点噪声仍然不建段（一台 k8s 节点几十上百条）。
- **API 按层看**：`/api/network-domains` 与 `/api/topology/network-domain/{id}` 新增
  `layer=physical|container|overlay`（默认 `physical`，非法值 400）。子网属于哪一层由
  它的**关联**推导（同一个 CIDR 可能在这台机是物理、在那台机是桥）；没有关联的云子网
  归物理层。`hostCount` 只数本层的关联。
- **迁移** `0015_network_layer`：加列、按网卡名回填、加索引。
- 效果：兜底域里那 11 个 `docker0` / `br-*` / `wt0` 段不再进默认拓扑；
  容器 / overlay 层可以单独查。

### 测试

- `classify_interface` 的完整映射（物理 / 容器 / overlay / 不建段）；层与文本互转。
- 建段：`docker0` / `br-*` → 容器层，`wt0` → overlay 层，`veth*` / `kube-ipvs0` → 不建段。
- 关联落库：同一台机的 eth0 / docker0 / wt0 三层各自存对。
- API：默认物理层、`layer=container|overlay`、非法值 400；图接口同一套过滤。
- 回放样本：每层与网卡名一致，物理层里没有 docker0/br-*/wt0。

## [0.9.8-alpha] · 2026-12-06

### 修复（域的主机数会把「只剩退役子网」的主机算进去）

- `/api/network-domains` 的域级 `hostCount` 现在与列表可见性一致：默认视图只数落在
  **未退役子网**上的主机。以前域的映射包含退役段，云快照退役一个子网后，还挂在它上面的
  现役主机会让「域 5 台 / 子网相加只有 4 台」，而且那台机在页面上一个子网卡都找不到。
  `include_stale=true` 时退役段与挂在它上面的主机一起算回来。

### 测试（本轮 review 补的）

- `http_router_groups_subnets_under_their_vpc`：退役子网上的主机不进默认视图的域主机数
  （打开 `include_stale` 时算回来）。
- `the_async_path_does_not_steal_a_cloud_subnet_either`：sync / async 两条路径都不许搬走云子网。
- `edge_hosts_sharing_a_subnet_dedupe_into_one_default_segment_even_with_a_same_cidr_cloud_subnet`：
  存在同 CIDR 云子网时，端侧仍按「域内合并」共用一份。
- `replaying_the_site_snapshot_twice_is_idempotent`：现场样本重放两遍，拓扑摘要不变。
- 样本导出脚本去掉了两处无用变量；重跑与入库样本逐字节一致（README 除外）。

## [0.9.7-alpha] · 2026-12-06

### 修复（端侧帧会把云子网「偷」进兜底域，VPC 因此变空）

- **按 CIDR 合并只在同一域内发生**：0.9.3 把端侧的「主机地址/掩码」归一化成网络地址后，
  `10.118.0.0/24` 这类字符串与云上 vpc-lab 的子网完全相同。`resolve_network_candidate`
  原来只看 CIDR、不看域，端侧帧命中后会把 `network_domain_id` 改写成兜底域 ——
  现场 5 个云子网（vpc-dev / vpc-lab / vpc-ops / vpc-sec）被搬进 `default`，
  对应 VPC 页面变成「0 子网 · 0 台主机」，主机全显在兜底域里。
- 现在：云子网按 `SubnetId` 匹配（不变），CIDR 兜底匹配额外要求
  `network_domain_id` 相同。端侧会在兜底域建自己那一份，不再动云侧归属。
- 测试（四个方向）：`edge_frames_do_not_steal_a_cloud_subnet_into_the_default_domain`
  （云先到、端侧后到）、`a_cloud_subnet_does_not_adopt_an_edge_segment_of_the_same_cidr`
  （端侧先到、云后到）、`two_vpcs_may_own_subnets_with_the_same_cidr`（CIDR 不是身份）、
  `edge_hosts_sharing_a_subnet_collapse_into_one_default_segment`（域内合并不能砍）。
- **现场样本 + 回放测试**：`fixtures/site-alpha/`（24 KB：10 VPC / 20 云子网 / 22 主机 /
  47 条关联）+ `crates/atlas-api/tests/site_snapshot_replay.rs`。样本是输入帧、不是库快照，
  `子网 → VPC` 按 VPC CIDR 包含关系显式声明；断言不变量（云子网归属、CIDR 归一化、
  域内去重、主机不丢）。去掉本版的修复或归一化，这三个用例都会红。
- `scripts/export-site-fixtures.{sql,py}`：从现场库只读导出并脱敏，同一份 dump 重跑结果一致；
  `scripts/check-site-invariants.sql`：现场只读体检，违规则非零退出（当前会报那 5 个被搬走的子网）。
- 既有的被搬走数据：下一帧云采集快照会按 `SubnetId` 把子网重新挂回原 VPC
  （`materialize` 会清 `stale_at`），不需手动处理。

## [0.9.6-alpha] · 2026-12-06

### 修复（生产者消失后的无主段永远不退役）

- **端侧段新增空闲窗口兜底**：清扫只看「本帧的 `ingest_scope`」，生产者彻底消失时
  （agent 卸载 / 主机下线 / 换了 scope）永远不会再来一帧替它退役 —— 现场兜底域里
  从 11 月挂到现在的 `/32`、旧「主机地址/掩码」段就是这么留下来的。
  现在：端侧段（`cloud_account` 为空）、**没有任何现役主机挂着**、且已经超过
  `EDGE_SEGMENT_IDLE_RETIRE_AFTER`（24h）没被上报过的，进入正常的
  `NETWORK_RETIRE_AFTER_COMPLETE_SNAPSHOTS` 计数，三帧后退役。
- **不会误杀**：还在上报的段当帧就跳过；有现役主机关联的段一律退役不了；刚静默、
  没过窗口的段也不动 —— 真被误判了，下次上报会原样复活（`stale_at` 会被清掉）。
- 测试：`fresh_orphan_edge_segments_survive_the_idle_window`、
  `idle_edge_segments_from_a_gone_producer_retire_eventually`；原先的静默主机用例
  改用不同 `source_name` 模拟真实的不同 scope。

## [0.9.5-alpha] · 2026-12-06

### 修复（归一化留的两个后门 + 子网主机数重复）

- **只有 `cidr` 的上报也会归一化**：`interfaces[].addresses[]` 与 `network_interface` 单事实
  里若只给 `cidr`（没有 `ip` + `prefix`），以前会原样入库 —— `10.168.0.97/24` 直接当段身份，
  0.9.3 的「一台机一个 /24」会在这些入口原地复活。现在统一按 `ip & mask` 归一化，
  拿不到合法前缀才原样保留。
- **单事实路径同样跳过虚拟网卡**：`kube-ipvs0` / `veth*` / `cali*` 等作为独立事实上报时，
  以前仍会建段。这些帧现在返回「不构成网段观测」（`reported: false`），而不是
  「观测到 0 个段」—— 后者会把同一 scope 下真实网卡的段当成缺席而退役。
  只认显式的 `iface_name` / `interface_name`：`name` 在这一层可能已经是段名。
- **子网 `hostCount` 按主机去重**：同一台机在同一个 /24 里有两个地址（`eth0` + `br-*`）
  会留下两条敞开关联，以前按关联条数算会多一台；现在与域级口径一致。
- **边界测试**：静默主机的段不会被别的主机的帧扫掉（清扫 scope 按主机划分）。

## [0.9.4-alpha] · 2026-12-05

### 修复（兜底域的段永远退不了役）

- **端侧段现在会退役**：子网清扫以前只认 `cloud_account`，而端侧发现的段没有账号，
  于是一个主机消失后它留下的段永远活着（`default` 域堆满了「一台机一个」的旧段）。
  现在同一生产者（`ingest_scope`）写过、且**没有任何现役主机挂着**的段，连续
  `NETWORK_RETIRE_AFTER_COMPLETE_SNAPSHOTS` 帧就退役。
- **已退役主机的敞开关联不算证据**：它不会再上报，拿它当「还有人挂着」会让那些段
  永远退不了役（现场一台退役的 k8s 节点留着 77 条敞开关联）。
- 存储层新增 `list_open_assoc_segment_ids`（一条去重查询，只数现役主机的关联）。

## [0.9.3-alpha] · 2026-12-05

### 修复（兜底域里的「子网」其实是地址）

- **网段归一化**：端侧上报的 `cidr` 是「主机地址/掩码」（`10.168.0.12/24`），入库时被直接当成
  网段身份 —— 同一个 /24 里每台机各成一个「子网」（现场 21 台机的 `10.168.0.0/24` 被拆成 6 个）。
  现在优先用 `ip & mask` 归一化后的**网络地址**建段，上报的字符串只在拿不到 prefix 时兜底。
  IPv6 同样归一化。
- **虚拟网卡不再当网段**：k8s 节点会在 `kube-ipvs0` 上挂每个 Service 的 ClusterIP（一台机
  几十个 /32），`tunl*` / `ip6tnl*` / `veth*` / `cali*` / `flannel*` / `virbr*` /
  `vxlan*` / `dummy*` 同理 —— 它们是服务地址或容器内部地址，不是这台机在物理网络上的位置。
  这些地址在建段前就跳过（`docker0` / `cni0` / `br-*` 是真实共享网段，保留）。
- **另一条建段入口同样修**：`network_interface` 单事实（`payload` 里直接给 `ip` / `prefix` /
  `cidr`，不包在 `interfaces[]` 里）原来也优先用上报 `cidr`，现在同口径归一化。
- **`/api/network-domains` 新增域级 `hostCount`**：域里**不同**的主机数。以前前端只能把子网
  `hostCount` 相加，多网卡主机重复计数（现场 21 台机加出 85 台）。

影响：兜底域的段数量会明显下降。旧段在不完整快照里不再被刷新，按既有的
`NETWORK_RETIRE_AFTER_COMPLETE_SNAPSHOTS` 规则退役，多等几帧就收敛。

## [0.9.2-alpha] · 2026-12-03

### 修复（快照被 23514 整份拒收）

- **运行时绑定的窗口起点不再被每份快照推后**：`runtime_binding` 同一行重复写入时保留最早一次观测。
  以前起点每写一次就往后挪，再用较早的端点观测时间收尾就会写出 `valid_to <= valid_from`，
  触发 `runtime_binding_check`，`/internal/atlas` 返回 503、整份 DSNAP 被拒。
- **更旧的证据不再收尾、也不再重开窗口**：收尾只认严格晚于窗口起点的证据。乱序快照或采集端
  时钟偏差让「新证据」比起点还早时，这一帧先不动（下一个更新的帧会正常收尾）——既不会写出
  倒挂窗口，也不会把已收尾的窗口重新打开、用一次陈旧观测篡改「谁在跑」。
- **端点窗口同一规则**：`instance_endpoint` 只在帧时间严格晚于窗口起点时关闭，否则留到下一帧
  （与 `host_net_assoc` 的既有守卫对齐），避免一条倒挂时间戳把整份快照连坐。
- **绑定收尾改为翻页读取**：单个实例的历史绑定超过 100 条时（反复重启的实例很容易到），
  未关闭的旧绑定不会再因为不在第一页而永远敞着。
- **整帧物化跑在一个事务里**：`/internal/atlas` 的一帧（主机 / 进程 / 端口 / 绑定 / 软件…）
  要么全落库、要么全回滚。以前任何一条写失败都会留下半帧（新绑定已开、旧绑定未收尾），
  让「谁在跑」同时出现两个答案。job 行仍在事务外：失败也要留下可查的记录。
- **「最后一次看到」不再倒流**：主机盘点时间、进程 / 实例 / 容器 / 软件的最后看到时间
  改为单调（`GREATEST`）。乱序帧或补发历史现在会被接受，旧观测不能把时间拨回去。
- **采集端观测时间收口**：`observed_at` 晚于本帧接收时刻时按接收时刻封顶，时钟偏快的 agent
  不再把窗口起点写到未来。

### 修复（拓扑画布）

- **退役主机不再上画布**：资产总览 / 多主机画布不再下发 `stale_at` 的主机节点，
  `metadata.hostCount` 也只算现役。`/api/hosts` 默认就不返回退役主机，画布之前是唯一的漏网口。
  导出完整图与**显式聚焦某台主机**仍然保留（那是点名要看它）；VPC 网络图本来就是只画现役。

## [0.9.1-alpha] · 2026-12-03

### 修复

- **资产拓扑不再把没装 agent 的主机显示成「在线」**：主机状态改用每台机自己的 lastInventoryAt / observationState 判定。没有 agentd 的主机显示「无 Agent」，已退役显示「已退役」，只有 agentd 最近有上报才显示「在线」。
- **agentd 标记不再依赖主机级遥测**：host_runtime_state 为空时用进程上报作为兜底证据，装了 agentd 的机器能正常显示徽标。

### 新增

- **资产退役**：主机列表增加 lifecycle 过滤（active / retired / all / unobserved）；新增 POST /api/hosts/{id}/retire，只允许退役 3 天内没有任何来源观测的主机（否则 409），复用 stale_at 作为唯一退役语义，采集再次看到会自动复活。

## [0.9.0-alpha] · 2026-12-01

### 新增（VPC 级网络/设备图）

- 新增 `GET /api/topology/network-domain/{id}`：一个地址空间 → 子网 → 主机，
  以及绑在主机上的 EIP。节点 `NetworkDomain` / `NetworkSegment` / `HostInventory` /
  `ElasticIp`；边 `network_domain_assoc` / `host_network_assoc` / `eip_host_assoc`。
- 只画现役对象（`stale_at` 过滤）；**未绑定 EIP 不上图** —— 它没有 VPC 归属，
  塞进每个 VPC 会重复且误导，仍由 `/api/elastic-ips` 列表负责。
- 网段节点补 `networkDomainId`，客户端不必再反查所属 VPC。
- 脏数据边界：没有云主机的纯端侧网段仍挂在兜底域下，图上按普通子网展示。

## [0.8.0-alpha] · 2026-11-29

### 新增（软件资产：DSNAP `governed_software[]` → `software_instance`）

- 适配层 `Payload.software: Option<Vec<Software>>`：**键缺席与空数组语义不同**。
  缺席 = 旧 agentd / 没采，**不触发清扫**；空数组 = 这台机确实没有值得管的软件，**触发清扫**。
  不能用 `Vec` + `skip_serializing_if`，否则两种情况在线上长得一样，清扫永远不触发。
- `SoftwareCandidate` 提取（`software[]` 行 + `hosts[0]` 定位主机）与
  `service/materialize/software.rs`：投影到 `software_instance`。本期不采 hash，
  `current_artifact_id` 恒空，`identity_missing_reason` 必有值，不拿声称版本伪造身份。
- `AnchorKind` 新增 `AppBundle`（`app_bundle`）：macOS 的 `.app` 部署位就是用它做锚。
  以前没有这个变体，一条 macOS 行映射失败会让 `materialize_software` 关掉整台主机的清扫
  （`all_planned`），存量行从此不会退役 —— 新增用例专门盯住这条。
- sync / async 两条 ingest 路径都接上，trait bound 增加 `SoftwareStore` / `AsyncSoftwareStore`。
- 新增三个只读接口：
  - `GET /api/hosts/{id}/software`：单机软件清单；
  - `GET /api/software`：按软件看机器（含 `total` / `unnamedHostCount` / `truncated`）；
  - `GET /api/software/hosts?key=`：某个软件的机器列表。
- 跨主机视图只算**现役**：实例未退役 **且** 主机未退役（显式 join `host_inventory`，
  因为 `software_instance` 不会因主机退役自动标 stale）。
- 聚合规则：包名优先（小写），其次产品标识，两者都没有则**不猜**、只计入 `unnamedHostCount`。

### 修复

- **软件行的主机归属只认了 `hostname` 别名**：`hosts[]` 的正名是 `host_name`（`hostname` 只是兼容别名）。
  没有 `machine_id` 的帧会整批解析不到主机 → 行全丢，而且因为“有一条映射失败就不清扫”，
  那台机的软件资产会永远停在旧状态。现在两个键都认，并有回归用例。
- **软件清扫结果不再被丢掉**：`PipelineRunSummary` 新增 `software_count` /
  `stale_software_count` / `unresolved_software_count`，与 endpoint / container 同口径。
  `unresolved_software_count > 0` 是“锚点不认识”的唯一可见信号 —— 以前它只能靠翻日志猜。

### 修复（容器 / 端点的“全没了”永远不退役）

- DSNAP 适配层的 `containers` 与 `service_endpoints` 改成 `Option<Vec<_>>`，
  用快照的 `origins[].probe` 当能力信号：
  - 探针跑过但一个都没有 → 发空数组 → 中心清扫；
  - 探针没跑过（旧 agentd / 探针失败）→ 字段缺席 → 不清扫。

  以前空列表被 `skip_serializing_if` 省掉，与“没采”在 wire 上一模一样，
  所以 `docker compose down` 之后容器资产会永远挂着，升级 agentd 也无用。
- 中心侧：空容器清单现在能真的清扫。一帧只有一台机时归属是确定的；
  多主机帧（文件导入）不敢猜，这一轮不扫。

## [0.7.3] · 2026-11-25

### 修复（多网卡主机的每份快照都被 503 拒绝）

`host_net_assoc` 的收口逻辑假设「一台主机只有一个网络关联」：每写一条关联就把该主机
其它**所有**敞开关联的 `valid_to` 置成同一个快照时间。多网卡主机（例如同时有
`172.18.0.1` / `172.19.0.1` 两张 docker 网桥）在同一帧里上报多条关联时，后写的那条会把
先写的那条封成 `valid_to == valid_from` 的零长度区间，触发 `host_net_assoc_check`
（要求 `valid_to > valid_from`），整帧被 PG 拒绝。

- 影响：多网卡主机的**每一份**发现快照都返回 503（数据面重试后落 rescue）；
  `ingest_job` 仍会落行且状态 `accepted`，但 `/internal/atlas/stats` 的
  `total` / `last_at_ms` 不前进，看板一直显示「无数据 / 未接入」；
- 修复：一帧处理完再收口 —— 按本帧为该主机实际写过的 `assoc_id` 集合（多网卡就是多个）
  封口「本帧没再出现」的旧关联；同一帧里上报的关联都保持有效；
- 换 IP / 换子网 / 网卡消失仍然会封旧行；封口只作用于 `valid_from < now` 的行，
  不再产生零长度区间；
- 新增用例：多网卡同帧保持有效（sync + async）、下一帧消失的网卡收口。

### 修复（`ingest_job` 的失败不再伪装成 `accepted`）

job 行以前在**物化之前**就写 `accepted`，失败也不改状态。于是「库里有行」会被当成
「数据已经进来了」，而实际上一帧都没写进去（看板一直「无数据」，`ingest_job` 却一直在长）。

- 收到时先写 `pending`：进程在物化中途挂掉，库里能看出「收到了但没跑完」；
- 物化成功收尾成 `accepted`，失败收尾成 `failed` 并把错误写进 `error`（收尾本身失败不覆盖原始错误）；
- `/internal/atlas/stats`（含计数器 seed 与窗口计数）只数 `accepted`，失败帧留证据但不冒充数据；
- 新增用例：失败帧落 `failed`（sync + async）、失败帧不计入 `received`。

## [0.7.2] · 2026-11-15

### 新增（累计写入条数：`/internal/atlas/stats` 的 `total`）

看板要秒级刷新「累计写进来多少 + 最后一次什么时候」，而每次 `count(*)` 会随 `ingest_job`
变长而反复扫表。改成按租户的**进程内计数器**：投递成功按快照里的记录条数累加、
记最后一次投递时间，读只读两个原子量；每个租户**第一次读**用一次 `count(*)` 对齐基线
（取 `max`，不抹掉刚计过的写）。

- 响应扩成 `{window_seconds, received, total, last_at_ms}`；
- **`window_seconds=0` = 只看累计**：不算窗口、不做 count（`window_seconds` / `received` 为 `null`），
  概览页的 3 秒轮询走这条；
- 计数单位是**条**（原来 `received` 报的是批次数，两列不再混用同一个数）：BFF 的
  `/api/ingest/stats` 也跟着把 Atlas 那一路的单位改成「条」；
- 空投递（`count = 0`）不计。

## [0.7.1] · 2026-11-15

### 新增（投递批次计数：`GET /internal/atlas/stats`）

看板要回答「数据有没有进来」，而探活只证明端口通。新端点返回窗口内的投递**批次**数与
最后一次投递时间（`{received, last_at_ms}`）：

- 一行 `ingest_job` = 数据面一次 `POST /internal/atlas`（`batch_size > 1` 时一批里有多条记录），
  所以单位是**批**，不是条；
- 客户号走写入时同一条 `resolve_write` 解析（`cust_id` → 内部 UUID），**未登记一律 400**，
  不静默汇总成全租户 —— 多客户站点上那样会把不同客户的数加在一起；
- 挂在需要 `Authorization: Bearer` 的读路由上，不返回任何内容。

## [0.7.0] · 2026-11-13

### 新增（云账号资产进目录：EIP / VPC / 子网）

以前 atlas 里只有「主机」和「主机看到的网段」，云侧的地址规划与暴露面进不来。这一版把
云账号采集（`atlas.in.inventory.v1`）的另外三类也落进目录：

- **弹性公网 IP 是独立资产**（`ElasticIp`）：生命周期与主机解耦 —— 机器下线、地址还在。
  唯一关系是 `binding → host`，绑定状态按快照态维护（解绑就是解绑，不是「这帧没提到」）。
  新接口 `GET /api/elastic-ips`。
- **VPC → `NetworkDomain`、子网 → `NetworkSegment`**，主机挂到子网；域**存自己的 CIDR**
  —— 每个地域都有的 `Default-VPC` 同名，只能靠 CIDR 区分。新接口
  `GET /api/network-domains`（VPC → 子网 + 每段主机数）。
- 子网 / VPC 也参与退役（云上删掉的段不会永远占着目录）；主机换子网时封掉旧的主机↔网段关联。
- 主机读接口暴露 `cloudInstanceId` / `cloudAccount`：前端不用再猜这台机是哪朵云的哪个账号。

### 新增（主机上的 agentd 标记）

主机节点带 `agentd` / `agentdHealth` / `agentdObservedAt`。

判据是**这台机有运行时报文**（启动时间 / 负载 / 内存只有 agent 采得到，云 API 给不了静态值）。
总览、网段视图、服务视图、单机视图四处一致；没有运行时的主机显式给 `false`，不是缺字段 ——
「测出来没有」和「没测」在资产界面上是两件事。

### 变更（退役口径：只信账号级完整快照）

- 主机退役只认 `collect.coverage = scope:account + complete + account`：端侧「这一轮没出现」
  不再等于消失。采集器抖动一次不会把还在的机器判死。
- 退役目标按 `cloud_account` 圈定，不再看「最后谁写过」——多来源写同一台机时，最后写的人
  决定谁的事，本来就是错的。
- 同一账号有多个生产者都声称账号级完整覆盖时，**退役权先到先得**
  （`retirement_owner` 表 + 7 天 TTL 心跳）：否则每帧双方都把 `miss_count` 加一，
  退役速度直接翻倍（3 轮变 1.5 轮）。
- 导入报告把「主机退役」与「进程退役」分开计数。

### 修复

- **PG 错误文案带 SQLSTATE / 约束名 / detail**（P2-11）。以前只有 `db error`，
  唯一约束冲突和网络抖动在日志里长得一模一样。改用静态 SQL 守卫后顺带扫出 5 处同款隐藏
  问题（参数是 `&str` 时 tokio-postgres 会按列类型推成 uuid，必须 `NULLIF($1,'')::uuid`）。
- 主机按 `cloud_instance_id` 归并双来源，命中已有主机时回填空属性。

### 变更（多主机总览只给资产图：2.8 MB 的响应降到 ~21 KB）

资产拓扑页打开慢，主因不在画布，而在**总览图里塞了画布根本不会画的进程树**。

`GET /api/topology/host/first/processes` 在站点有**两台以上主机**时返回的就是资产总览
（主机卡 + 共享网段）—— 画布端 `buildOverviewDisplay` 会把进程、进程分组、服务、实例、
容器整棵丢掉。但后端仍然逐台机 `host_topology_view`：读全部进程行、逐进程一条
`list_runtime_bindings_for_object`、算服务/容器/责任归属，最后只被前端丢掉。
一个 12 台机 / 2876 个进程的站点：响应 ~2.8 MB、3117 条边、上千条 SQL。

- **多主机走新的 `graph::overview`**：主机行 + 网段关联 + 每台机的进程计数（一条聚合 SQL）。
  同口径实测（12 台机 / 2876 进程）：**911 ms / 2025 KiB → 31 ms / 21 KiB**，节点 3129 → 19。
  网段节点顺带按 `network_segment_id` 去重（以前同一网段每台机各发一份，前端自己按 CIDR 合并）。
- **单主机（含聚焦某台机）不变**：进程分组还要能展开，完整图照旧。
- **`process-overview` / `process-groups` 不再先建完整主机视图再截断**：只取进程行 +
  一次 `build_process_groups`。省掉「为了一份 top-12 分组，把整棵进程树 + 服务 + 容器 +
  网段 + 责任归属全读一遍」，其中最大头是每台机上「逐进程一条 binding 查询」。
  12 台机各要一份概览时，11 条并发请求的合计耗时 1270 ms → 84 ms。

### 不兼容

站点有**多台主机**时，`/api/topology/host/first/processes` 的 `nodes` 只含
`HostInventory` 与 `NetworkSegment`，`edges` 只含 `host_network_assoc`；
`metadata.hostCount` / `metadata.processCount` 照旧给规模。要进程树请用
`/api/topology/host/{id}/processes`（单机聚焦）。

`export-visualization` **不受影响**：导出始终是完整图（几台主机都导进程树）——
首屏的优化不该把离线排查用的快照抽小。这条由
`export_visualization_keeps_the_full_fleet_graph` 守住。

主机 UPSERT 的仲裁列从 `machine_id` 换成 `host_id`：云侧先建行（`machine_id` 为空）、
端侧后到补上 `machine_id` 时，插入会撞主键，而 PK 冲突不在 `ON CONFLICT (machine_id)`
的仲裁范围内 —— 真 PG 直接 `duplicate key`。`machine_id` 重复仍由唯一索引拦：宁可让这一帧
失败，也不把一台机器静默改挂到另一个 `host_id`。

## [0.5.1] · 2026-11-12

### 修复（0.5.0 的两处默认库残留）

0.5.0 的目标是「去掉默认库：一个客户清单都没有就不启动」，但两处还在往默认库上靠，
现场表现为容器无限重启 + 探针误报绿。

- **`serve` 不再连默认库**：`postgres-live serve`（以及 `memory serve` / `postgres-mock serve`）
  启动时不再先连 `DATABASE_URL` 指向的默认库。以前它在客户清单装配**之前**就建 monolith，
  而栈里已经删掉 `DATABASE_URL`，于是去连 `localhost:5432` 失败：
  `wist-atlas monolith failed to initialize: input load failed -> connect postgres`。
  现在 `serve` 只按客户清单连库（每个客户一个），没有清单照旧报「没有客户清单」退出。
- **写探针改成每客户一份**：探针原来拿默认 monolith + 一个保留租户写，cells 模式下
  要么写进已删的默认库、要么写进占位内存库 —— `/healthz` 报 `last_ok: true`，
  但**什么都没落库**，是最坏的一种绿。现在每拍对**每个客户各写一次**（写进该客户自己的库，
  租户用该客户的 `tenant_id`），任一客户失败整拍记失败并在日志里点名 `cust_id`。
  `ProbeStatus` 形状不变（星象台的接口可用性页照旧只认这一份）。

## [0.5.0] · 2026-11-12

### 变更（去掉默认库：一个客户都没有就不启动）

以前 `serve` 允许「没有客户清单」：那是单库（默认库）形态，靠 `DATABASE_URL` 连一个库，
写入口接受 UUID 形式的 `cust_id`。在多客户 data-field 栈里那个库**没有任何客户在用**，
只是死重量，而且会让「客户拓扑写进默认库」这件事有机可乘。

- **`serve` 启动时必须有客户清单**（`WIST_ATLAS_CELLS_FILE` 至少一条 cell），
  否则直接报错退出（错误里给出现场的修法：`sys/scripts/add-customer.sh <cust_id>`
  + `gops sys localize`）。单客户站点也登记一条 cell。
- **不向后兼容**：以前只配了 `DATABASE_URL` + 没配清单的部署升上来会启不来，
  需要先用 `add-customer.sh` 把现有库登记成一个 cell（`cust_id` = 那个默认租户的客户号）。
- `/healthz` 始终回显启动时读到的客户清单（`cells[].cust_id` / `tenant_id`，
  **不含连接串与口令**）—— 现场靠它确认「这个客户有没有连上」。

### 其他

- `wist-field-stack` 同步删掉默认的 `atlas-postgres` 容器与 `DATABASE_URL`。

## [0.4.1] · 2026-11-11

### 变更（镜像构建对齐生态做法）

镜像不再在 Docker 里 `cargo build`。改成与 `wist-field-api` / `wist-gateway` 同一套：
CI 按平台**原生**编译（`x86_64-unknown-linux-gnu` / `aarch64-unknown-linux-gnu` / `aarch64-apple-darwin`），
镜像只负责打包（`docker/<arch>/` 两个二进制）。

- 起因：`platforms: linux/amd64,linux/arm64` 一次构建时，arm64 那一段要在 amd64 runner 上
  过 QEMU 编译整个 workspace，`Build and push` 一步就 30 分钟起。
- 随之对齐的几处：
  - `docker/Dockerfile`：`COPY ${TARGETARCH}/…`，不再带 `rust` / `debian` 构建阶段；
    运行基底换成 `ubuntu:24.04`（与原生构建 runner 同代 glibc）。
  - 证书与静态 busybox 仍从现成镜像拷（**不引 apt**，与 0.4.0 一样）。
  - ghcr 与 TCR 拆成两个工作流：`release.yml` 只出 ghcr + GitHub Release 资产；
    `release-tcr.yml` 单独同步 TCR（跨境上传慢，失败不拖住发版）。
  - 新增 GitHub Release 资产：每个平台一个 tarball（含 `wist-atlas` 与 `atlas-wist-ingest`）。

## [0.4.0] · 2026-11-11

> ⚠ 这个版本**没有可用镜像**：它的构建跑在旧的「镜像里编译」流水线上（arm64 过 QEMU
> 30 分钟起），发布到一半就被 0.4.1 的构建改造取代并取消。部署请用 0.4.1 及以后
> （代码内容与本版一致，只改了打包方式）。

### 新增（多客户：一个进程、每客户一个库）

配合 `wist-field` 的多客户 data-field：一个 atlas 进程按客户连多个库，数据物理隔离。

- **客户清单**：环境变量 `WIST_ATLAS_CELLS_FILE` 指向的 JSON 列出
  `cust_id → {tenant_id, host, database, user}`；口令走 `WIST_ATLAS_PG_PASSWORD`，清单本身**不含密钥**。
- **写入口接受客户号**：`POST /internal/atlas` 的 `cust_id` 在多客户部署下是**客户号**，
  按清单解析成内部租户 UUID；未登记 → **400 `tenant_unregistered`**（不静默派生、不落默认库）。
  **兼容期**：`cust_id` 能解析成 UUID 且**精确等于**某个已登记租户的 `tenant_id` 时照用
  （让“先加 cells、后切数据面”的分两次上线不会把数据打成 400；切完可删）。
  单库部署仍要求 `cust_id` 本身就是 UUID（老行为）。
- **读接口带租户**：10 个 `/api/*` 读接口接受 `?tenant=<cust_id>`；不带且客户数 > 1 →
  `400 tenant_required`，清单外 → `403 tenant_not_allowed`（不回显客户清单）；只有一个客户时自动选中。
  按 id 取的单体接口会比对租户，跨客户一律 **404**（403 会变成枚举 oracle）。
- **迁移 `0007_tenant_registry`**：新增 `tenant(tenant_id uuid pk, tenant_ref text unique)`。
  启动时按清单**幂等播种**，让 `psql` 能反查 “这个 UUID 是哪个客户”，也让库在掉清单时仍能自证归属。
- `/healthz` 多一个 `cells` 块（只报 `cust_id` / `tenant_id`，不输出连接串）。
- `WIST_ATLAS_DEFAULT_TENANT`：单库部署的默认客户（仅用于诊断日志）。

### 明确不做

- **不在运行时派生租户 UUID**（`uuid5(cust_id)` 那类）：跨站点会撞号，且把租户身份绑在客户号上。
  生成器在“登记那一刻”跑一次，结果固化进清单与库。
- 不把 `tenant_id` 列改成 `text`：22 张表 / 10 个约束 / 700+ 处引用，收益只是可读性。

## [未发布]

### 变更（读接口要令牌）

`serve` 模式的读接口（`/api/*`）现在要 `Authorization: Bearer <token>`，令牌来自环境变量
`WIST_ATLAS_TOKEN`：

```sh
WIST_ATLAS_TOKEN=<随机串> wist-atlas postgres-live serve --listen 0.0.0.0:8080
```

- **必填，fail-closed**：拿不到令牌直接启动失败（与 `wist-field-api` 的“没有不校验这一档”
  同一条纪律）。不会默默降级成“谁都能读”。
- **不要求令牌的四个**：`/healthz`（容器与 BFF 探活）、`/internal/atlas`（数据面写入；已在栈里只绑
  环回，它的鉴权是数据面的事）、`/api/openapi.json` 与 `/api/docs`（接口形状，不含数据；
  浏览器也没法给导航请求加 `Authorization` 头）。
- 校验用常数时间比较；401 带 `WWW-Authenticate: Bearer`，响应体与其他错误同一信封。
- `/api/docs` 阅读页顶部说明鉴权、每个接口标「需要令牌」——OpenAPI 里的令牌是
  `securityScheme`，不是请求参数，所以参数表里本来就不会有一行 token。
- **每个接口带 curl 示例**（基址取页面 origin，路径参数写成 `<id>`，令牌用
  `$WIST_ATLAS_TOKEN`），带「复制」按钮；页面顶部另有一份快速调用示例。
- spec 里声明了 `bearer` 安全方案（`components.securitySchemes` + 全局 `security`）。
- 两条单测：“每个读接口都挡”（直接打 Router）、“spec 声明了 bear”、“探活/文档/写入入口不挡”。

### 新增（OpenAPI 3.1：接口文档从代码生成）

`serve` 模式新增两个端点：

- `GET /api/openapi.json` —— 机器可读的 spec；
- `GET /api/docs` —— 自包含 HTML 阅读页（**不引 CDN**，计算区可能没有外网）。

spec 在**编译期**生成（`utoipa` + `utoipa-axum`）：路径来自 `routes!`（handler 上有
`#[utoipa::path]` 就会自动收录），字段名来自 serde（`rename_all = "camelCase"` 直接反映到
schema）—— 不再有手写文档跟着 DTO 漂的问题。

- **全部 10 个读接口**都已标注（`hosts` / `services` / 主机焦点与第一台、进程概览/分组/拓扑、
  网段拓扑、服务拓扑）；新接口忘了进 `documented_routes()` 会有单测变红。
- 写入口 `/internal/atlas` **有意不进 spec**（它不是对外接口）。`/api/openapi.json` 与其余读接口
  一样无鉴权 —— 鉴权在 BFF（`/api/atlas/openapi.json` 走 `wist-field-api` 的令牌校验）。
- 深层嵌套（`HostRuntimeState` / `ProcessRuntimeState` / `NetworkSegment` / 服务实例链 /
  容器 / 责任归属）在 `http_schema.rs` 用一组**只给 schema 用的镜像 DTO** 展开，不给
  `atlas-domain` 加 `ToSchema`（文档关注点不进领域层）。
- 三道单测守卫：标注了 = spec 里有、每个 `$ref` 能解析、**真实响应 vs spec**（多一个字段 /
  少一个必填字段 / 类型不对都红 —— 镜像 DTO 的防腐层）。

## [0.3.2] - 2026-11-05

### 新增（HTTP 接收 DSNAP：数据面直接投递，两字段契约）

`serve` 模式新增 `POST /internal/atlas[?env=<env>]`：

```json
{ "cust_id": "<租户 UUID>", "content": { /* DSNAP 记录或数组 */ } }
```

wparse 的 `agent-discovery` sink 分组可以直接把 `DSNAP:` 记录 POST 过来，不再必须落文件。

- **两字段而不是三字段**：证据服务的 `cmd_id` 是它自己的幂等键（写入是「一次命令的产物」）；
  atlas 写的是状态快照，幂等键在快照里（`snap_id`），再加一个不参与判重的 id 只会让数据面编值。
  多传的键（如旧的 `cmd_id`）会被忽略，不会让一帧合法快照进 rescue。

- **与文件路径共用一份转换**：`content` 就是 sink 文件里那一行（单个对象或对象数组），
  经 `atlas_wist_ingest::convert_sink_line` 转 `atlas.in.edge.v1`，两条入口不会各写一份解析。
- **回执语义对齐数据面**：全部成功（含幂等重复）`200` + `{count, ingested, rejected, hosts, failures}`；
  永久性失败 `400` 并带 `failures[]`；写库失败 `503` 让数据面重试；body 超限 `413`。
- **刻意与 evidence 不同的一点**：不报 `duplicates` —— 幂等由快照 `snap_id` 决定，回执上区分不了。
- **body 上限 16 MB**（axum 默认 2 MB 放不下一帧快照），单请求最多 64 条记录；空 `content` 按
  「请求发错了」拒掉，不当成一次空快照。
- **不要求 `Content-Type`**：数据面的 http 连接器默认不带它，用 415 拒掉合法快照是最难排查的一类故障。
- 新增 `crates/atlas-app/src/ingest_http.rs`；`atlas-app` 依赖 `atlas-wist-ingest`（复用转换）。

数据面侧配见 `wist-console-stack/examples/warp-parse/`（`atlas_uplink.toml` + `40-atlas_sink.toml`）。
部署注意：端点尚未鉴权（与网关内部接入端点同一档降级），只绑环回或内网；
`http` 连接器能发 HTTPS 但没有 TLS 参数，自签证书验不过。文件 sink 建议保留作回放。

### 新增（可视化：深色 / 浅色双主题 + 聚焦模式 + 状态 / 示例遥测）

设计记录与截图见 [`doc/frontend/visual-design.md`](doc/frontend/visual-design.md)。

- **双主题**：新增 `useTheme` + 顶栏月亮/太阳切换。`index.css` 用一套语义令牌
  （`--color-shell/canvas/surface/ink/...`）在 `[data-theme="dark"]` 下换值，组件不再写
  `dark:` 变体；`index.html` 的同步脚本避免刷新闪白。默认跟随 `prefers-color-scheme`，
  手动选择持久化到 `localStorage`。cytoscape 连线颜色随主题切换，不重建实例、不重排。
- **聚焦模式**：`focusNodeId` 进 reducer（`FOCUS_NODE` / `CLEAR_FOCUS`）。卡片双击或抽屉
  「在图中聚焦」进入；只亮焦点 + 一跳邻居，其余压暗；镜头收到「焦点 + 一跳邻居」并给右侧
  抽屉留 336px；聚焦条、抽屉、`Esc` 都能退出。抽屉保持覆盖层，选中节点不再让整图跳一下。
- **状态色**：新增 `resolveNodeStatus`：主机/运行时看盘点新鲜度，网段看关联关系，
  进程看 state；顶栏汇总「全部正常 / N 注意 / N 异常」，图例、卡片、抽屉共用一份状态。
  没有遥测就返回 `未采集`，不硬编健康。
- **示例遥测**：新增 `buildTelemetry`（确定性示例值）+ 顶栏「示例数据」开关。
  网段卡显示 ↓/↑，主机卡/左栏显示吞吐与 sparkline，运行时卡显示进程状态分布，
  详情抽屉显示吞吐/状态/趋势。**开发环境默认开、生产默认关**；所有示例值带「示例」标识，
  关闭后显示「遥测未接入」，不冒充真实数据。
- **节点卡**：网段卡右侧加吞吐列，主机卡加吞吐行 + 迷你 sparkline（高度 176），运行时卡加
  状态分布条 + 「聚焦中」角标；服务/容器/分组卡补状态点；`NODE_STYLES` 改 CSS 变量。
- **修复**：sparkline 只设 viewBox 不设高度导致图表被拉满（详情抽屉里尤其明显）；深色下
  cytoscape 连线颜色；聚焦时抽屉遮挡焦点卡片。
- 新增 `hooks/useTheme.ts`、`utils/status.ts`、`utils/telemetry.ts`、`components/Sparkline.tsx`、
  `StatusDot.tsx`、`FocusBar.tsx`；`npm run lint` / `tsc -b` / `vite build` 均通过。

### 新增（服务焦点图显示容器）

- 服务焦点图带上「实例跑在哪个容器里」：容器节点与实例同列、上下相临，边是
  `container_service_assoc`。多开一条车道会让「服务 → 实例」的阅读方向多拐一次弯。
- 只画**有实例落在里面**的容器：服务视图问的是「这个服务在哪」，不是「主机上还有什么」。
- 容器节点的属性构造抽成 `container_node`，主机视图与服务视图共用 —— 两个视图里
  同一张卡片必须显示同样的信息。

### 新增（容器面板列出进程）

- 容器详情新增「进程（N）」：从主机进程表按 `container_id` 筛，不从图上找 ——
  进程节点只有展开分组后才上画布。默认列 8 个，其余折叠成一行提示。

### 新增（进程探针直报容器归属）

- `wist-agentd`：进程探针从 `/proc/<pid>/cgroup` 推出容器 id，写进 `container.id` /
  `container.ref`。cgroup → 容器 id 的判定从端点探针抽到 `discovery::cgroup`，
  两处共用一份（规则盘成两份会让同一个容器被认成两个）。
  macOS 上容器跑在虚拟机里，宿主 `ps` 看不到归属，字段保持不出现。
- 适配器把 `container.id` 投影成 `processes[].container_id`；中心侧只有在该容器
  本轮确实被采集到时才写引用，否则留空。
- 这条链路让**不监听端口的容器化进程**（批处理、sidecar）也能挂到容器上 ——
  之前只能靠端口证据反推。

### 新增（容器上画布：主机 → 容器 → 服务实例）

- 主机焦点图新增 `ContainerRuntime` 节点层：容器挂在主机下（`host_container_assoc`），
  实例落在哪个容器里靠 `container_service_assoc`。版式上是独立的一列车道：
  `网络接口 ← 主机 → 容器 → 运行时/服务`，数量多时按网格铺（与右栏服务同一策略）。
- 展开「运行时」的版式也带上容器（排在分组网格之后）：否则一台有容器的机器一展开
  就退回 dagre。
- 前端：新增节点类型、卡片（名字 + 镜像）、详情面板（运行时 / 镜像 / 命名空间 /
  K8s Pod 与 Namespace / 容器里监听的端点 / 容器 id）、图标与图例。
- 「服务焦点图」的判据收敛成 `isServiceFocusGraph`：**没有任何 `host_process_assoc`**
  才算服务视图。之前只看「有没有服务 + 实例」，一台主机只有一个进程时主机视图会被
  误当成服务视图（画成主机/实例/进程三栏）。
- 焦点版式的「还是这颗星的内部结构」拆成限定深度的可达性：三层以内且中间节点只能是
  容器 / 服务 / 服务实例。展开后的进程树（汇总 → 分组 → 进程）仍交给 dagre。

### 新增（容器 ↔ 服务实例 / 进程 归属）

- 端口证据（`service_endpoints[].container_id`）现在真的用上了：
  - 实例上多一条 `RuntimeBinding { object_type: Container }`，画成 `container_service_assoc`；
  - 持有 socket 的进程补上 `process_runtime_state.container_id` —— agentd 的进程探针
    本身不带容器线索，而「谁持有 socket」和「这个 socket 属于哪个容器」是同一次观测。
- 两条自我限制：只有容器本轮**确实被采集到**才建绑定（避免指向不存在容器的边）；
  只有进程**还活着**才补容器 id（upsert 会把 `stale_at` 抹掉，等于把退出进程写活）。
- 实例换容器 / 容器消失时，旧的 Container 绑定会被关闭（`valid_to`），与进程绑定同一套。

### 修复（目录读取只取第一页）

- `find_service_by_ref`、`hydrate_catalog`（主机 / 网段 / 接口关联）、责任人分配的主机与
  网段匹配，都还是 `Page::default()`（100 行）—— 库里有 100 台以上主机或 100 套以上服务时，
  新增数据会静默关联不上（表现为「主机解析不到」「服务没挂上业务」）。
  现在统一走 `list_all_*` 翻页取全。

### 新增（容器资产：采集 → 存储 → 视图）

- **采集侧已就绪**：agentd 的 container discovery 早就把容器当 `kind="container"` 的资源上报
  （`container.id` / `name` / `runtime` / `runtime.namespace` / `k8s.*`），但适配器一直没投影。
  现在 `atlas-wist-adapter` 输出 `payload.containers[]`：空列表**不序列化** —— 「字段不存在」
  与「空数组」在中心侧语义不同，前者说明没采，不能触发清扫。
- **存储**：新表 `container_runtime`（migration `0005`）。与进程同一套 presence 语义：
  `stale_at` 保留首次消失时间、`ingest_scope` 限定清扫作用域。`container_id` 由
  「租户 + 运行时容器 id」派生稳定 UUID，容器重建会拿到新 id —— 旧容器是被替换掉的。
  K8s 线索（`pod_uid` / `pod_name` / `k8s_namespace`）原样存下：pod 目录还没有，
  丢了就再也拿不回来。
- **物化与清扫**：`containers[]` → `container_runtime`；两条自我限制照抄进程 ——
  只比同作用域的行、快照不完整（宿主解析不到 / 列表为空）就不清扫。
  `PipelineRunSummary` 新增 `container_count` / `stale_container_count` /
  `unresolved_container_count`。
- **视图**：`GET /api/topology/host/{id}` 新增 `containers[]`；主机详情面板给出
  「容器（N）」清单（名字 / 运行时 / 镜像 / K8s pod），左栏资产卡多一行「容器 N」。
- **容器暂不上画布**：一台开发机常见的容器数是 0~2，为它单独开一层节点类型、
  一套卡片和一条版式车道不划算；先在主机详情里列清楚。

### 修复（资产卡与图请求抢跑）

- 左栏资产卡原来在每次图加载成功时**无条件清空**，而「加载资产卡」是另一条并行请求：
  小图 + 快接口下后回来的图请求会把已经加载好的资产卡抹掉（盘点时间显示 `—`、
  服务/进程分组全空）。现在只在图**换了主机**时才清空。

### 新增（服务清单：`GET /api/services`）

- 返回每个服务的**实例数**与**主机数**，按主机数（其次实例数）降序 —— 这个列表的
  用途是「先看哪套服务动了好几台机」。端点与实例明细不放进来，那属于服务焦点视图。
- 实例→主机不逐实例查 binding：按主机取一次活实例 id（`list_instance_ids_for_host`），
  成本从「服务数 × 实例数」的平方级降到「主机数 + 服务数」的线性级。
- `instance_count` 只数**还有存活进程绑定**的实例：服务停了就归零，不拿旧行充数。
- 前端：左栏「服务」指标改为可点（右侧提示「清单 ›」），展开后是服务清单
  （按主机数排序、默认 12 行、点一行进服务焦点视图）。不打开不查询。

### 新增（服务焦点视图：服务 → 实例 → 进程 → 主机）

- **`GET /api/topology/service/{id}`**：一个服务 + 它的全部实例 + 监听进程 + 所在主机。
  服务卡上写着 `tcp/22 0.0.0.0`，但以前点不进去 —— 看不到**是谁在监听**，也看不到
  「同一套服务还跑在哪些主机上」。
- 实例到主机没有直接外键（`runtime_binding` 只连到进程），所以主机靠进程行的
  `host_id` 反查：按主机拉一遍现役进程表再建索引，比按进程 id 逐个查便宜。
- 服务节点的 `endpoints` 是所有实例的并集并去重：两台机都听 `0.0.0.0:22` 时只留一条，
  实例各自保留自己的完整端点。
- 节点 id / 边类型沿用主机视图的约定（`service:` / `service-instance:` / 
  `host_service_assoc` …），前端不需要新的节点类型。
- 入口：服务卡片 → 详情面板「查看监听详情」；左栏也加了「服务对象 ID」查询框。
- 顺手把 `list_all_process_runtime_states_async` 从 `atlas-api` 内部提到 crate 根导出：
  「一台机的现役进程」的 stale 过滤与翻页口径只该有一份实现，焦点图组装在 `atlas-app`
  也要用同一份。

### 新增（网段焦点视图：网段 → 主机）

- **`GET /api/topology/network/{id}`**：一个网段 + 连在它上面的主机（含接口名与 IP），
  图的形状与主机视图同一套，前端不需要新的节点类型。
- 入口：主机视图里点网段卡片 → 详情面板「查看该网段里的主机」；网段视图里点主机卡片
  → 「聚焦这台主机」切回去。此前前端已经在调 `fetchNetworkTopology`，但后端没有这条
  路由 —— 一直是个死链接。
- 顺手修：`hostStats`（图级汇总）只在图上**恰好一台**主机时传给卡片。
  在网段视图里它曾把「整张图的网段数」当成「每台主机的网段数」画到卡上。

### 新增（主机列表与顶栏切换器）

- **`GET /api/hosts`**：返回主机列表与规模指标（未退役进程数、关联网段数、系统/架构、
  最后盘点时间、`stale` 标记），支持 `?include_stale=`（默认不开 —— 退役主机保留行是为了历史，
  不该出现在「现在有哪几台机」）与 `limit/offset`。进程数是存储层的一条 `GROUP BY`，
  不是对每台机翻页数出来的。
- **前端顶栏变成主机切换器**：多于一台主机时，面包屑的「主机」后面变成下拉（含
  「全部主机（总览）」项），选一台就切到那台的聚焦视图；只有一台时仍是纯文本，观感不变。
- 默认聚焦第一台主机：以前不指定主机时画布给的是全局图、左栏却只显示第一台的资产卡，
  两边说的不是同一台机器。想看全局从下拉选「全部主机（总览）」。
- 「按对象 ID 查询」的输入框与切换器拆成两个状态 —— 以前共用一个 `hostId`，
  选主机时会把 UUID 填进查询框。

### 改进（服务在画布上改 TopN）

- 真实监听端口接进来之后，一台开发机就是 28 个服务、38 个节点：焦点版式因此弃权
  退回 dagre，整张图被压到 **14%** 缩放。现在画布只放 **6 个服务**（按对外暴露的
  端点数排序，`0.0.0.0` / `::` 优先），其余收进可展开/收起的「+N 个服务」卡片，
  缩放回到 **72%**。左栏的「服务 28」保持真实计数。
- `FOCUS_LEAF_LIMIT` 16 → 20：这个阈值算的是**所有**叶子（网段 + 运行时 + 服务 + 溢出），
  原来服务只能占 7 个名额，稍微多点服务版式就弃权。
- 右栏服务改**网格**：数量 > 4 时运行时卡片独占一列、服务按列铺开（每列最多 14 行），
  阈值提到 64（现在只是防呆上限）。展开全部 28 个服务从「一列竖排 14%」变成
  「2 列 × 14 行 54%」，点点看得到端口。
- 服务卡副标题只显示最值得看的一个端点 + 剩余数量（`tcp/1053 0.0.0.0 +13`），
  完整列表放 tooltip —— 232px 宽的卡片塞不下十几个端点。

### 新增（监听端口 → 服务暴露面）

- **`atlas.in.edge.v1` 新增 `service_endpoints[]`**：一个快照里的全部监听地址
  （协议 / 绑定地址 / 端口 / 持有进程）。来源是 agentd 的 `service_endpoint` 资源 ——
  Linux 上 endpoint probe 早就在采，只是此前没有消费者，所以服务数恒为 0。
- **落库为 `InstEp`**（`doc/model/business-system-service-topology-model.md` §5.7）：
  迁移 `0004_instance_endpoint`、领域类型 `InstanceEndpoint`，以及
  `upsert / list / close / list_instance_ids_for_host` 四个存储方法（同步 + 异步）。
  关闭用 `valid_to`，不删行，与 `RuntimeBinding` 的有效期语义一致。
- **按可执行文件名推断逻辑服务**：`InstEp → ServiceInstance → ServiceEntity`
  （`external_ref = proc:<basename>`，跨主机归并，`Platform / Internal`）。
  这是**推断**不是投影：`InstEp` 必须挂在实例上，而实例必须有服务。
  - 两个不同的 `node` 应用会被并成一个服务，这一版接受；声明式
    `business_catalog` 进来后能覆盖。
  - 找不到宿主进程的端口直接跳过并计入 `unresolved_endpoint_count` ——
    给无名端口编一个 `tcp/8080` 服务只会把目录弄脏。
- **缺字段 ≠ 空数组**：`service_endpoints` 缺失（来源不支持端口采集）不触发清扫；
  空数组表示「确认没有端口在听」，会把该主机上的活端点置 `valid_to`。
  这条区分是必需的：macOS 上报任何快照都是「没有端口」，不能据此清空 Linux 侧的历史。
- 主机视图与拓扑图带上端点：`HostServiceInstanceView.endpoints`；
  服务卡片直接显示 `tcp/22 0.0.0.0`，实例节点标题也从 `instance xxxxxxxx` 改成实际监听地址。
- `PipelineRunSummary` 加 `service_endpoint_count` / `unresolved_endpoint_count`。
- 适配器新增 `service_endpoint` 资源投影（`build_service_endpoints`），
  空列表不序列化 —— 保持与 0.1.x 输出逐字节兼容。
- **窗口语义**：端口一直开着时 `valid_from` 保留最早时间（否则退化成「上次上报」）；
  关掉再打开算新一段窗口，起点重置。`last_seen_at` 由实例承担。
- 进程重启后接管同一端口：实例不变，旧进程的 `runtime_binding` 收尾（置 `valid_to`），
  否则「这个实例由谁在跑」会同时有两个答案。
- 输入校验：端口必须落在 `1..=65535`；协议统一小写后再去重（`TCP` 与 `tcp` 是同一个 socket）。
- **限制**：macOS 的探针还没写（agentd 的 `discover_service_endpoints()` 在非 Linux
  平台直接返回空）。本机验证靠构造快照，见
  `doc/external-integration/warp-insight-adapter-spec.md` §7.4。

## [0.3.1] - 2026-10-28

### 修复

- 后端镜像健康检查改用静态 musl busybox：`busybox:stable` 动态链接 `GLIBC_2.38`，
  在 Debian bookworm（2.36）上执行即报 `GLIBC_2.38 not found`，容器被判为 unhealthy。
- 应用本身无变更；`v0.3.0` 的 API 镜像可运行，但 stack 的 `service_healthy` 依赖会卡住，请升级到本版。

## [0.3.0] - 2026-10-28

### 变更（仓库拆分：前端独立、交付分层）

- 前端从 `visualization/` 拆到独立仓 `wist-atlas-web`，含完整提交历史；本仓只保留后端与 API 契约。
- 前端构建产物从 `build/` 改为 `dist/`，发布态由 `wist-atlas-web` 镜像内的 nginx 托管静态资源，
  并把 `/api` 反代到 `wist-atlas`；后端不再承担静态托管。
- 新增后端 `Dockerfile`（产出 `wist-atlas` 与 `atlas-wist-ingest`）与 CI / release 流水线；
  release 推送多架构镜像到 GHCR。
- 新增编排仓 `wist-atlas-stack`：compose 组合 `web` + `atlas` + `postgres`，变量走 gops。
- `doc/frontend/{architecture,api-contract,visual-design}.md` 的部署说明改为独立前端仓 + 同域反代。

### 配套

- 前端：`wist-atlas-web v0.1.0`
- 编排：`wist-atlas-stack v0.1.0`

## [0.2.0] - 2026-10-25

这一版把「边缘发现 → 中心资产目录」打通成**无人值守**的链路：网关落盘的 sink 文件被
自动消费、退出进程会被标 stale、主机多了架构与退役判据、前端能一眼读出这台机器有什么。

### 改进（拓扑可视化视觉改版）

细节与参考产品见 [`doc/frontend/visual-design.md`](doc/frontend/visual-design.md)。

- **构图从「圆环」改成「横向剖面」**：网络接口（左）→ 主机（中）→ 运行时（右）。
  上一版把 8 个网段绕着主机摆成椭圆，每条边等长、方向随机，读不出结构；
  现在两侧栏有标题、计数和分隔线，宽屏也用上了。
- **节点从几何体改成信息卡**：接口名从关联边 `host_network_assoc.properties.ifaceName`
  读出来做标题，CIDR 做副标题；主机卡带系统/架构/盘点时间；运行时卡带
  「1,120 进程 / 705 程序 / 高频程序 Top 3」。颜色只留在 28–44px 的图标块里。
- **页面壳收敛**：56px 深色顶栏 + 44px 工具条改成 52px 顶栏 + 画布左上浮动工具条；
  左栏变成主机档案（身份 / 四个指标 / 高频进程条形图 / 图例 / 对象查询）。
- **搜索索引补上边属性**：`bridge`、`en0`、CIDR 都能搜到网段；零命中时不再把整张图压暗。
- **运行时展开**：卡片正文看详情、底部按钮展开；12 个分组按两列网格铺开（约 76%），
  不再被 dagre 排成一列后缩到 39%。
- **修复**：
  - 选中节点 / 输入搜索会导致整图重新布局并重置视口（`displayGraph` 身份不稳定）；
  - cytoscape 把容器 inline `position` 改成 `relative`，`absolute inset-0` 高度塌成 0，
    fit 只横向居中，图被顶到画布上沿；
  - 图层开关只改 state、画布没消费；
  - 浮动工具条压住栏标题。
- 新增 `visualization/src/utils/focus-layout.ts`、`presentation.ts`、`search.ts`，
  以及 `components/NodeCard.tsx` / `AppHeader.tsx` / `icons.tsx`。

### 新增（主机架构与退役）

- **`host_inventory` 加 `arch`**：CPU 架构（`aarch64` / `x86_64`）。包与二进制匹配、
  漏洞影响面判断都要它 —— 只知道「一台 macOS 26.6.2 的机器」分不出该发哪种产物。
  取值与事实摘要的 `arch` 同源（`std::env::consts::ARCH`）。
  HTTP 的 host 视图也带上了（`arch`）。
- **主机退役（stale）**：与进程**判据不同**。进程按「一份快照没出现」算；主机按
  **连续 N 份完整快照都没出现**（`HOST_STALE_AFTER_MISSES`，默认 3）——
  主机消失可能只是一轮探针失败，误标一台活主机的代价远大于晚几轮才标。
  - 看到即归零，退役后冻结首次时间、不再累加；
  - 只动同作用域的行；存量行没有作用域就不参与清扫（宁可不标也不误标）；
  - 查询与导入汇总默认不返回退役主机。
  - **限制**：需要多主机快照才会触发。当前适配器一台机一个信封，所以这条清扫
    要等网关侧聚合 / CMDB 同步这类输入才会真正生效。
- 迁移 `0003_host_arch_presence`：`host_inventory` 加 `arch` / `stale_at` /
  `ingest_scope` / `miss_count`（`DEFAULT 0`）与两个部分索引，幂等。

### 新增（自动消费网关 sink 文件）

- **新增 crate `atlas-wist-ingest` / 可执行文件 `atlas-wist-ingest`**：增量读网关
  `agent-discovery` sink 落下的文件，转成 `atlas.in.edge.v1` 直接入库。从此不需要有人手跑
  适配器、手拷文件、手敲 `import-jsonl`。
  - **不丢帧**：网关的 `http_sink` 只有 `max_retries = 3`，之后帧就没了；sink 文件是追加写的，
    atlas 停机期间帧还在长，恢复后自动补。
  - **不需要新端口与新鉴权**：信任边界就是文件权限；写 atlas 的只有 atlas 自己。
  - 偏移检查点原子写；只消费完整行（半写中的帧不会进解析器）；轮转/截断自动从 0 重读。
  - 失败分两类：格式坏行跳过并推进（永远修不好），写库失败不推进（下一轮重试）。
  - 配套：`atlas-wist-adapter` 新增 `envelope_from_sink_line`（sink 行里的 `body` 是**字符串**，
    和 `DSNAP:` 帧的裸正文不是同一形状）。

### 新增（快照替换语义）

- **`mode = snapshot` 现在会标记「这次没出现的进程」为 stale**，不再让退出的进程永久停在
  资产目录里。之前 `process_id` 是稳定 UUID + `ON CONFLICT DO UPDATE`，所以退出的进程
  只会被覆盖、永远不会消失 —— pid 一换，目录很快就全是死进程。
  - 按作用域 `(schema, system, producer, tenant, env)` 划界，同一台主机上其它生产者
    （如容器采集器）报的进程不会被误标。
  - **不删行**：只写 `stale_at`（首次消失时间）；查询与导入汇总默认不返回已 stale 的行。
  - 进程重新出现时 `stale_at` 自动清掉；`observed_at` 保持最后一次真实观测时间。
  - 三条防误标约束：空列表不清扫、有对象解析不到宿主就整体跳过、只动本次快照覆盖到的主机。
  - `incremental` / `window` / `correction` 不做清扫（部分观测不能当全集比对）。
- 迁移 `0002_presence_stale`：`process_runtime_state` 加 `stale_at` / `ingest_scope`
  两列与两个部分索引，幂等（`ADD COLUMN IF NOT EXISTS`）。

### 变更（适配器移植到 Rust）

- **发现快照适配器改用 Rust 实现**：新增 crate `atlas-wist-adapter` / 可执行文件
  `atlas-wist-adapter`，替换 0.1.0 的 `scripts/wist-snapshot-to-atlas.py`。
  - 命令行开关（`--state-dir` / `--report` / `--agent-id` / `--tenant` / `--env` / `--out` / `--jsonl`）
    与 `atlas.in.edge.v1` 输出**逐字节一致**，切换不需要改调用方。
  - 换成 Rust 的理由：映射规则能被 `cargo test` 守住、能进 CI，而一个脚本改错一个属性名
    只会静默产出空资产。
  - 输入解析**故意**不用 `wist-contracts` 的类型：那些类型带 `deny_unknown_fields`，
    对新版 agentd 多出来的字段会把**整帧**打回 —— 对消费端那是反的。
  - 裁剪过的 macOS fixture（1 host / 2 网卡 / 3 进程）作为 golden，改映射规则必须同步重新生成。

### 说明

- 本版仍未接入 CI 与打包流水线：`version.txt` 与 `Cargo.toml` 的 workspace 版本同步为
  `0.2.0`，不产出发布附件。

## [0.1.0-alpha] - 2026-10-25

首个以 `wist-atlas` 之名发布的版本（前身 `dayu-topology`）。

### 变更（仓库改名）

- **仓库与制品改名**：`dayu-topology` → `wist-atlas`；crate `topology-*` → `atlas-*`；
  可执行文件 `wist-atlas`；数据库 `wist_atlas`、用户 `atlas`。
- **输入 schema**：`atlas.in.*`。旧 `dayu.in.*` 仍被接受，改名期间的存量投递不会被打回。
- **错误码**：`*.dayu.*` → `*.atlas.*`。
- **环境变量**：`WIST_ATLAS_*`；旧 `DAYU_*` 作为兜底保留。

### 新增（边缘资产接入）

- **接受 `processes[]` 数组**：一个快照里的全部进程可以一次投递，不必每进程一个信封。
  数组与旧的单进程对象同时存在时**以数组为准**，不会重复计数。
- **`pid` 接受数字或字符串**：目标态输入用数字（`"pid": 210`），存量样例用字符串，两者都收。
- **`host_ref` 作为主机名回退**：在 `host_name` / `hostname` 之后、`process_key` 推导之前。
- **Wist 边缘快照适配器**（`scripts/wist-snapshot-to-atlas.py`）：把 `wist-agentd` 的发现快照
  （`--state-dir` 的 state 目录，或 `--report` 的 `DSNAP:` 帧体）转成 `atlas.in.edge.v1` 信封。

### 说明

- 本仓尚无 CI 与打包流水线：`version.txt` 目前只是版本记录，不产出发布附件。
