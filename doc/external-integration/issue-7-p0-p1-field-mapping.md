# 需求 #7（2026-12-28 更新）P0 / P1 字段映射说明

> 需求：<https://github.com/dayu-sec/wist-atlas/issues/7>
> 本文只做**需求字段 → 数据工厂 harvest 行 → atlas payload / 模型 / V2 API** 的映射与差异说明。
> 规格设计与完整对象定义见 [`cloud-network-first-tier-design.md`](./cloud-network-first-tier-design.md)，
> 命名规则见 [`resource-naming-convention.md`](./resource-naming-convention.md)。

## 1. 优先级与本轮实现范围

| 需求优先级 | 需求资产类型 | 需求编码 | harvest `AssetType` | atlas `resource_type` | V2 API |
|---|---|---|---|---|---|
| P0 | VPC 对等连接 | `VPC_PEERING` | `VPC_PEERING` | `vpc_peering` | `/api/v2/vpc-peerings` |
| P0 | 云联网 | `CCN` | `CLOUD_NETWORK` | `cloud_network` | `/api/v2/cloud-networks` |
| P0 | 弹性网卡 | `ENI` | `NETWORK_INTERFACE` | `network_interface` | `/api/v2/network-interfaces` |
| P1 | NAT 网关 | `NAT` | `NAT_GATEWAY` | `nat_gateway` | `/api/v2/nat-gateways` |
| P1 | 负载均衡 | `CLB` | `LOAD_BALANCER` | `load_balancer` | `/api/v2/load-balancers` |

P2（`NETWORK_ACL` / `SECURITY_GROUP` / `ROUTE_TABLE`）前两项已在前一轮实现；路由表继续后置。
本轮不采监听器/转发规则/后端/健康检查、SNAT/DNAT、安全组/ACL 规则与路由表规则。

## 2. 通用身份字段映射

| 需求字段 | harvest 行 | atlas 存储 | V2 API 规范字段 | V2 API 兼容别名（同 DTO 输出） |
|---|---|---|---|---|
| `tenant_id` | 部署租户决定，不在源数据 | `tenant_id`（内部注册 UUID） | `tenant_id`（对外客户号，与 `?tenant=` 同一 ID 空间） | — |
| `atlas_tenant_id`（Atlas 内部） | — | `tenant_id`（内部注册 UUID） | `atlas_tenant_id`（Atlas 内部租户 UUID） | — |
| `source_id` | 不生成（采集器不造 atlas ID） | 对象主键 UUID（如 `load_balancer_id`） | `resource_id` | `source_id` |
| `source_asset_id` | `src_resource_id` | `external_ref` | `src_resource_id` | `source_asset_id` / `asset_code` |
| `asset_name` | `resource_name`（空回退 ID） | `name` | `resource_name` | `asset_name` |
| `asset_type` | `AssetType`（如 `LOAD_BALANCER`） | 对象类型 | `resource_type`（如 `load_balancer`） | `asset_type`（编码见下表） |
| `cloud_vendor` | 快照 `vendor`（`TENCENT_CLOUD` / `ALIYUN`） | 由 `cloud_account` 前缀派生 | `cloud_account` | `cloud_vendor`（前缀派生） |
| `cloud_account_id` | 快照级 `coverage.account` 注入 | `cloud_account`（`vendor:AccountId`） | `cloud_account` | `cloud_account_id`（冒号后的账号 ID） |
| `region` / `region_name` / `zone` | `region` / `region_name` / `zone` | 同名 | `region` / `region_name` / `zone` | — |
| `asset_status` / `cloud_state` | `status` | `status` | `status` | `asset_status` |
| `description` / `tags` | `description` / `tags` | 同名 | `description` / `tags` | — |
| `cloud_create_time` | `created_time`（RFC3339 UTC） | `created_time` | `created_time` | `cloud_create_time` |
| `cloud_update_time` | 未提供 | `updated_at`（atlas 最近更新） | `updated_at` | `cloud_update_time` |
| `first_seen_at` / `last_seen_at` | `collected_at` | `created_at` / `last_inventory_at` | `first_seen_at` / `last_seen_at` | — |

类型编码映射（`asset_type`）：

| 需求编码 | V2 `resource_type` |
|---|---|
| `VPC_PEERING` | `vpc_peering` |
| `CCN` | `cloud_network` |
| `ENI` | `network_interface` |
| `NAT` | `nat_gateway` |
| `CLB` | `load_balancer` |
| `ACL` | `network_acl` |
| `SECURITY_GROUP` | `security_group` |

`public_address` 的 `asset_type` 按 `address_kind` 输出：`EIP` / `WANIP` / `NAT_PUBLIC_IP` / `ENI_PUBLIC_IP` / `LOAD_BALANCER_VIP` / `PUBLIC_ADDRESS`。兼容别名只在 DTO 层输出，不新增存储列，也不替代规范字段。

约定：

- 关联字段保留云厂商原始资源 ID；一对多关系用数组并保留每个对象的属性（ENI 私网 IP、CCN 关联实例、NAT 公网地址集合、LB VIP）。
- 关系数组三态：`[]` = 已采集且无关联；`null` = 未采集或来源不支持；非空数组 = 已采集关联。覆盖 ENI `private_ips` / `ipv6_addresses` / `security_group_external_refs`、CCN 关联 `cidrs`、NAT `public_ip_address_set` / `security_group_external_refs`、LB `load_balancer_vips` / `security_group_external_refs`、ACL `reported_subnet_external_refs`。
- `source_id` 与 `source_asset_id` 同时保留且不可互替。
- NAT 对外只输出规范字段 `public_ip_address_set`（含 `address_external_ref`）；内部 `public_ip_addresses` 仅作兼容/派生投影，不再在 V2 响应中重复输出。
- 关系解绑：关系行不物理删除，封口时写 `valid_to`；默认详情只返回开放关系（`valid_to=null`），详情传 `include_history=true` 时返回历史关系并在摘要中带 `valid_to`（列表为摘要，不含关系）。
- 退役资源：默认列表不返回（`stale_at` 非空）；`include_deleted=true` 时包含并标 `deleted=true`；详情按 `resource_id` 始终可查。

## 3. P0 — 跨网络互联资源

### 3.1 VPC 对等连接（`VPC_PEERING` → `vpc_peering`）

| 需求字段 | harvest 行 | atlas / V2 API | 说明 |
|---|---|---|---|
| `source_asset_id` | `src_resource_id` | `external_ref` / `src_resource_id` | 腾讯 `PeeringConnectionId` / 阿里云 `InstanceId` |
| `asset_name` | `resource_name` | `name` / `resource_name` | 空回退 ID |
| `source_vpc_id` | `vpc_id` | `vpc_external_ref` | 本端 VPC 原始 ID |
| `source_region` | `vpc_region` | `vpc_region` | 本端地域 |
| `source_uin` | `vpc_account_id` | `vpc_account_external_id` | 本端云账号；缺失时用采集运行账号兜底 |
| `destination_vpc_id` | `peer_vpc_id` | `peer_vpc_external_ref` | 对端 VPC 原始 ID |
| `destination_region` | `peer_region` | `peer_region` | 对端地域 |
| `peer_uin` | `peer_account_id` | `peer_account_external_id` | 对端云账号 |
| `cloud_state` | `status` | `status` | 连接状态原值 |
| `bandwidth` | `bandwidth_mbps` | `bandwidth_mbps` | 带宽 |
| `charge_type` | `charge_type` | `charge_type` | 计费类型 |
| `qos_level` | `qos_level` | `qos_level` | 服务质量等级 |
| `cloud_create_time` | `created_time` | `created_time` | RFC3339 UTC |
| `tags` | `tags` | `tags` | 标签集合 |

### 3.2 云联网（`CLOUD_NETWORK` → `cloud_network`）

| 需求字段 | harvest 行 | atlas / V2 API |
|---|---|---|
| `source_asset_id` | `src_resource_id` | `external_ref` / `src_resource_id` |
| `asset_name` | `resource_name` | `name` / `resource_name` |
| `description` | `description` | `description` |
| `cloud_state` | `status` | `status` |
| `instance_count` | `instance_count` | `instance_count` |
| `qos_level` | `qos_level` | `qos_level` |
| `charge_type` | `charge_type` | `charge_type` |
| `metering_type` | `metering_type` | `metering_type` |
| `bandwidth_limit_type` | `bandwidth_limit_type` | `bandwidth_limit_type` |
| `route_table_count` | `route_table_count` | `route_table_count` |
| `cloud_create_time` | `created_time` | `created_time` |
| `tags` | `tags` | `tags` |

关联网络实例（嵌套 `attachments[]` → atlas `cloud_network_attachment` / API `attachments[]`）：

| 需求字段 | harvest 行 | atlas / V2 API |
|---|---|---|
| `CcnId` | 父对象 `src_resource_id`，拍平为 `cloud_network_external_ref` | `cloud_network_id` |
| `instance_id` | `instance_id` | `instance_external_ref` |
| `instance_type` | `instance_type`（归一 `vpc`/`vbr`/`dcgw`/`vpn`；原值 `reported_instance_type`） | `instance_type` / `reported_instance_type` |
| `instance_name` | `instance_name` | `instance_name` |
| `instance_region` | `instance_region` | `instance_region` |
| `instance_uin` | `instance_account_id` | `instance_account_external_id` |
| `ccn_uin` | `cloud_network_account_id` | `owner_account_external_id` |
| `cidrs` | `cidrs` | `cidrs` |
| `state` | `status` | `status` |
| `attached_time` | `attached_at` | `attached_at` |

### 3.3 弹性网卡（`NETWORK_INTERFACE` → `network_interface`）

| 需求字段 | harvest 行 | atlas / V2 API |
|---|---|---|
| `source_asset_id` | `src_resource_id` | `external_ref` / `src_resource_id` |
| `asset_name` | `resource_name` | `name` / `resource_name` |
| `description` | `description` | `description` |
| `mac` | `mac_address` | `mac_address` |
| `vpcid` | `vpc_id` | `vpc_external_ref` / `network_domain_id` |
| `subvpcid` | `subnet_id` | `subnet_external_ref` / `network_segment_id` |
| `zone` | `zone` | `zone` |
| `asset_status` | `status` | `status` |
| `network_state` | `network_state` | `network_state` |
| `is_primary` | `is_primary` | `is_primary` |
| `attached_instance_id` | `instance_id` | `attached_instance_external_ref` / `attached_host_id` |
| `attachment_business` | `attachment_business` | `attachment_business` |
| `device_index` | `device_index` | `device_index` |
| `attach_time` | `attached_at` | `attached_at` |
| `private_ip_address_set` | `private_ips[]` | `private_ips[]` |
| `ipv6_address_set` | `ipv6_addresses[]` | `ipv6_addresses[]` |
| `security_group_ids` | `security_group_ids[]` | `security_group_external_refs[]` + `security_group_ids[]`（UUID） |
| `cloud_create_time` | `created_time` | `created_time` |
| `tags` | `tags` | `tags` |

私网地址集合元素：`PrivateIpAddress`→`address`；`Primary`→`is_primary`；`PublicIpAddress`→`public_ip_address`；`AddressId`→`address_id`（atlas `public_address_external_ref`）。

## 4. P1 — 网络出入口资源

### 4.1 NAT 网关（`NAT_GATEWAY` → `nat_gateway`）

| 需求字段 | harvest 行 | atlas / V2 API |
|---|---|---|
| `source_asset_id` | `src_resource_id` | `external_ref` / `src_resource_id` |
| `asset_name` | `resource_name` | `name` / `resource_name` |
| `vpcid` | `vpc_id` | `vpc_external_ref` / `network_domain_id` |
| `subvpcid` | `subnet_id` | `subnet_external_ref` |
| `zone` | `zone` | `zone` |
| `asset_status` | `status` | `status` |
| `network_state` | `network_state` | `network_state` |
| `nat_type` | `nat_type` | `nat_type` |
| `public_ip_address_set` | `public_ip_address_set[]`（`address` + `address_id`）；兼容输入 `public_ip_addresses[]` | `public_ip_address_set[]`（`address` + `address_external_ref`） |
| `security_group_ids` | `security_group_ids[]` | `security_group_external_refs[]` + 绑定关系 |
| `internet_max_bandwidth_out` | `internet_max_bandwidth_out` | `internet_max_bandwidth_out` |
| `max_concurrent_connection` | `max_concurrent_connection` | `max_concurrent_connection` |
| `cloud_create_time` | `created_time` | `created_time` |
| `tags` | `tags` | `tags` |

NAT 公网地址同时派生统一 `PublicAddress`（`address_kind=nat_public_ip`），`AddressId` 作为 `external_ref` 优先匹配既有 EIP 台账。

### 4.2 负载均衡（`LOAD_BALANCER` → `load_balancer`）

| 需求字段 | harvest 行 | atlas / V2 API |
|---|---|---|
| `source_asset_id` | `src_resource_id` | `external_ref` / `src_resource_id` |
| `asset_name` | `resource_name` | `name` / `resource_name` |
| `vpcid` | `vpc_id` | `vpc_external_ref` / `network_domain_id` |
| `subvpcid` | `subnet_id` | `subnet_external_ref` |
| `zone` | `zone` | `zone` |
| `load_balancer_type` | `load_balancer_type` | `load_balancer_type` |
| `forward` | `forward` | `forward` |
| `domain` | `domain` | `domain` |
| `asset_status` | `status` | `status` |
| `status_time` | `status_time` | `status_time` |
| `project_id` | `resource_group_id` | `resource_group_external_ref` |
| `security_group_ids` | `security_group_ids[]` | `security_group_external_refs[]` + 绑定关系 |
| `load_balancer_vips` | `load_balancer_vips[]` | `load_balancer_vips[]` |
| `vip_isp` | `vip_isp` | `vip_isp` |
| `charge_type` | `charge_type` | `charge_type` |
| `cloud_create_time` | `created_time` | `created_time` |
| `tags` | `tags` | `tags` |

公网 LB 的 VIP 额外派生 `PublicAddress`（`address_kind=load_balancer_vip`），绑定目标为 `load_balancer`；内网 LB VIP 不生成公网地址。

## 5. API 与验收关联

| 验收场景 | 关联路径 | 可核对接口 / 拓扑 |
|---|---|---|
| P0 对等连接 | 本端 VPC → 对等连接 → 对端 VPC | `/api/v2/vpc-peerings`；`/api/v2/topology/network-domain/{id}` 的 `vpc_peering_local_domain` / `vpc_peering_peer_domain` 边 |
| P0 云联网 | VPC → 云联网 → 其他关联 VPC | `/api/v2/cloud-networks`；`/api/v2/topology/cloud-network` 的 `cloud_network_attachment` 边 |
| P0 弹性网卡 | VPC → 子网 → 网卡 → 主机/IP | `/api/v2/network-interfaces`（支持 VPC/子网/主机/私网 IP 过滤） |
| P1 NAT 网关 | VPC → NAT 网关 → 公网 IP | `/api/v2/nat-gateways`；`/api/v2/public-addresses`（`address_kind=nat_public_ip`） |
| P1 负载均衡 | VPC → 负载均衡 → VIP | `/api/v2/load-balancers`；`/api/v2/public-addresses`（`address_kind=load_balancer_vip`） |

说明：列表接口返回摘要字段（不含关系与长数组）；关系/数组与完整对象字段通过对应详情接口获取（如 `/api/v2/cloud-networks/{resource_id}` 的 `attachments`、`/api/v2/network-interfaces/{resource_id}` 的 `private_ips`）。

## 6. 状态枚举说明

- `status` 保留云侧原始状态字符串（如腾讯 `ACTIVE`/`AVAILABLE`/`OPEN`，阿里云 `Active`/`Available`/`active`），不跨云强行归一；
- `PublicAddress.status` 归一为 `bound` / `unbound` / `unknown`，同时保留 `reported_status` 云原值；
- `rules_state`：ENI、对等连接为 `not_applicable`；NAT、安全组、ACL、云联网、负载均衡为 `not_collected`，并在 `parts` 中标记未采集的规则分项；`collected_empty` 不等同于未采集；
- 云侧资源创建时间统一 RFC3339 UTC（`created_time`），解析失败保持缺失（`null`），不使用 1970 占位。
