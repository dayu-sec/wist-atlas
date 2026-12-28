//! `atlas.in.inventory.v1`：云账号资产快照（`wist-harvest`）→ atlas 输入信封。
//!
//! ## 输入
//!
//! wparse `cloud-inventory` sink 分组落下的一行（与 agent-dsnap 同构）：
//!
//! ```json
//! {"schema":"atlas.in.inventory.v1","agent":"tencent-cloud-prod","ts":"…","seq":1,
//!  "body":"{\"schema_native\":\"wist.harvest.snapshot.v1\",\"assets\":{…}}"}
//! ```
//!
//! `body` 是**字符串**——快照原文。这是刻意的：数据面只搬契约对象，结构由消费者解析。
//!
//! ## 输出
//!
//! 标准 `atlas.in.inventory.v1` 信封。`payload` 特意对齐**已有的**抽取器形状
//! （`payload.hosts[]` / `payload.network_segments[]`），这样物料化层一行都不用改：
//!
//! | 云对象 | payload 位置 | 对应抽取器 |
//! | --- | --- | --- |
//! | CLOUD_HOST | `hosts[]` | `extract_host_candidates` |
//! | VPC / SUB_NET | `network_segments[]`（按 `cidr`） | `extract_network_segment_candidates` |
//!
//! ## 完整性声明（`collect.coverage`）
//!
//! 采集器在快照里写 `coverage: { scope, complete, account }` 时，原样透传到信封。
//! **这是主机退役的唯一凭证**：只有 `scope=account && complete && account` 的帧，
//! 缺席才能当作「云上已不存在」。`account` 同时写进每条主机行的 `cloud_account` ——
//! 退役目标靠这两处相等来圈定。
//!
//! 采集器不给就不给：缺省 = 只 upsert、永不判死。**不要在这里替它编一个账号键**
//! （比如拿 `source_code` 顶替），否则哪天采集器改用真 `AccountId`，存量行会永久失配。
//!
//! ## 本版明确不做
//!
//! - **不建 `NetworkDomain`**：现在物料化层只有一个自动创建的 `default` 域，
//!   VPC→Domain 的语义需要另做（涉及建模决定），本版先把 VPC/子网都作为**段**送进来。
//! - **不送 EIP**：EIP 的生命周期与主机独立（机器下线 EIP 还在），是独立对象，
//!   等模型定名后单独接。

use std::collections::BTreeSet;

use chrono::{DateTime, SecondsFormat, Utc};
use serde::Deserialize;
use serde_json::{Value, json};

/// 本适配器负责的 schema。
pub const INVENTORY_SCHEMA: &str = "atlas.in.inventory.v1";
/// 信封里的 `source.system`：**产品名**，换实现（Java → Rust）不变。
const SOURCE_SYSTEM: &str = "wist-harvest";

#[derive(Debug, Default, Deserialize)]
struct SinkLine {
    /// 采集器的生产者标识（wparse 记录里的 `agent`，即 `source_code`）。
    #[serde(default, alias = "agent_id")]
    agent: Option<String>,
    #[serde(default)]
    ts: Option<String>,
    #[serde(default)]
    env: Option<String>,
    #[serde(default)]
    body: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct Snapshot {
    #[serde(default)]
    snap_id: String,
    #[serde(default)]
    collected_at: String,
    #[serde(default)]
    source_code: String,
    #[serde(default)]
    assets: Assets,
    /// 采集器对「这帧能不能当全集用」的声明。缺省 = 没声明 = 不能当全集。
    #[serde(default)]
    coverage: Option<CoverageDecl>,
}

/// `{"scope":"account","complete":true,"account":"tencent:1300000000"}`。
///
/// `account` 是**全键**（`vendor:account`）：atlas 只拿它做相等比较，不解析。
/// 缺账号就不能退役 —— 不知道该扫哪些主机，拿它去扫整个租户是灾难。
#[derive(Debug, Default, Deserialize)]
struct CoverageDecl {
    #[serde(default)]
    scope: String,
    #[serde(default)]
    complete: bool,
    #[serde(default)]
    account: Option<String>,
    #[serde(default)]
    type_states: Option<std::collections::BTreeMap<String, atlas_domain::TypeCoverageState>>,
}

fn canonical_resource_type(asset_type: &str) -> &'static str {
    match asset_type {
        "CLOUD_HOST" => "host",
        "EIP" => "elastic_ip",
        "VPC" => "network_domain",
        "SUB_NET" => "network_segment",
        "NETWORK_INTERFACE" => "network_interface",
        "VPC_PEERING" => "vpc_peering",
        "CLOUD_NETWORK" => "cloud_network",
        "SECURITY_GROUP" => "security_group",
        "NAT_GATEWAY" => "nat_gateway",
        "NETWORK_ACL" => "network_acl",
        "LOAD_BALANCER" => "load_balancer",
        _ => return "unknown",
    }
}

#[derive(Debug, Default, Deserialize)]
struct Assets {
    #[serde(default, rename = "CLOUD_HOST")]
    hosts: Vec<HostRow>,
    #[serde(default, rename = "EIP")]
    eips: Vec<EipRow>,
    #[serde(default, rename = "VPC")]
    vpcs: Vec<NetRow>,
    #[serde(default, rename = "SUB_NET")]
    subnets: Vec<NetRow>,
    #[serde(default, rename = "NETWORK_INTERFACE")]
    network_interfaces: Option<Vec<NetworkInterfaceRow>>,
    #[serde(default, rename = "VPC_PEERING")]
    vpc_peerings: Option<Vec<VpcPeeringRow>>,
    #[serde(default, rename = "CLOUD_NETWORK")]
    cloud_networks: Option<Vec<CloudNetworkRow>>,
    #[serde(default, rename = "SECURITY_GROUP")]
    security_groups: Option<Vec<SecurityGroupRow>>,
    #[serde(default, rename = "NAT_GATEWAY")]
    nat_gateways: Option<Vec<NatGatewayRow>>,
    #[serde(default, rename = "NETWORK_ACL")]
    network_acls: Option<Vec<NetworkAclRow>>,
    #[serde(default, rename = "LOAD_BALANCER")]
    load_balancers: Option<Vec<LoadBalancerRow>>,
}

#[derive(Debug, Default, Deserialize)]
struct HostRow {
    #[serde(default)]
    source_asset_id: String,
    #[serde(default)]
    asset_name: String,
    #[serde(default)]
    host_id: String,
    #[serde(default)]
    os_name: Option<String>,
    #[serde(default)]
    ip: Option<String>,
    #[serde(default)]
    arch: Option<String>,
    /// 所属子网 ID（兼容字段名）。
    #[serde(default)]
    subvpcid: String,
    /// 主网卡 VPC（兼容字段名）。
    #[serde(default)]
    vpcid: String,
    #[serde(default)]
    private_ips: Vec<String>,
    #[serde(default)]
    public_ips: Vec<String>,
    #[serde(default)]
    ipv6_addresses: Vec<String>,
    #[serde(default)]
    security_group_ids: Vec<String>,
    /// `wist-harvest` 的三态标签：缺席 / null / 数组。
    #[serde(default)]
    tags: Option<Vec<TagRow>>,
    /// 云侧 CPU 原值（腾讯云 `CPU` 是 vCPU；AWS 的 `CoreCount` 是物理核）。
    /// **不可跨云比较**：两者单位不同，台账/成本侧要跨云汇总时先自行归一。
    /// 0 = 未知。
    #[serde(default)]
    cpu_core_num: i64,
    /// 云侧内存容量。腾讯云是 GiB；AWS 拿不到时为 0。
    #[serde(default)]
    memory_capacity: i64,
    #[serde(default)]
    region: Option<String>,
    #[serde(default)]
    region_name: Option<String>,
    #[serde(default)]
    zone: Option<String>,
    #[serde(default)]
    project_id: Option<String>,
    #[serde(default)]
    project_name: Option<String>,
    #[serde(default)]
    ins_charge_type: Option<String>,
}

#[derive(Debug, Default, Deserialize, Clone)]
struct TagRow {
    #[serde(rename = "Key", alias = "key", default)]
    key: String,
    #[serde(rename = "Value", alias = "value", default)]
    value: String,
}

#[derive(Debug, Default, Deserialize)]
struct EipRow {
    #[serde(default)]
    source_asset_id: String,
    #[serde(default)]
    asset_name: String,
    #[serde(default)]
    eip_address_type: String,
    #[serde(default)]
    eip_address_ip: String,
    #[serde(default)]
    eip_address_status: String,
    /// 目标类型（`CVM` / `NAT` / `CLB`）。
    #[serde(default)]
    eip_instance_type: String,
    /// 目标 ID（`InstanceId`）。解绑后为空。
    #[serde(default)]
    eip_instance_id: String,
    /// 运营商 / 线路（`InternetServiceProvider`）。
    #[serde(default)]
    eip_provider: String,
    #[serde(default)]
    eip_bandwidth: i64,
    #[serde(default)]
    eip_charge_type: String,
    #[serde(default)]
    region: String,
    #[serde(default)]
    eip_network_interface_id: String,
    #[serde(default)]
    eip_private_address: String,
}

#[derive(Debug, Default, Deserialize)]
struct PrivateIpRow {
    #[serde(default)]
    address: String,
    #[serde(default)]
    is_primary: Option<bool>,
    #[serde(default)]
    public_ip_address: Option<String>,
    #[serde(default)]
    address_id: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct NetworkInterfaceRow {
    #[serde(default)]
    src_resource_id: String,
    #[serde(default)]
    resource_name: String,
    #[serde(default)]
    region: String,
    #[serde(default)]
    region_name: String,
    #[serde(default)]
    vpc_id: Option<String>,
    #[serde(default)]
    subnet_id: Option<String>,
    #[serde(default)]
    instance_id: Option<String>,
    #[serde(default)]
    mac_address: Option<String>,
    #[serde(default)]
    is_primary: Option<bool>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    network_state: Option<String>,
    #[serde(default)]
    zone: Option<String>,
    #[serde(default)]
    attachment_business: Option<String>,
    #[serde(default)]
    device_index: Option<i64>,
    #[serde(default)]
    attached_at: Option<String>,
    #[serde(default)]
    private_ips: Option<Vec<PrivateIpRow>>,
    #[serde(default)]
    ipv6_addresses: Option<Vec<String>>,
    #[serde(default)]
    security_group_ids: Option<Vec<String>>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    created_time: Option<String>,
    #[serde(default)]
    tags: Option<Vec<TagRow>>,
    #[serde(default)]
    rules_state: Option<Value>,
}

#[derive(Debug, Default, Deserialize)]
struct VpcPeeringRow {
    #[serde(default)]
    src_resource_id: String,
    #[serde(default)]
    resource_name: String,
    #[serde(default)]
    region: String,
    #[serde(default)]
    region_name: String,
    #[serde(default)]
    vpc_id: Option<String>,
    #[serde(default)]
    vpc_account_id: Option<String>,
    #[serde(default)]
    vpc_region: Option<String>,
    #[serde(default)]
    peer_vpc_id: Option<String>,
    #[serde(default)]
    peer_account_id: Option<String>,
    #[serde(default)]
    peer_region: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    bandwidth_mbps: Option<i64>,
    #[serde(default)]
    charge_type: Option<String>,
    #[serde(default)]
    qos_level: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    created_time: Option<String>,
    #[serde(default)]
    tags: Option<Vec<TagRow>>,
    #[serde(default)]
    rules_state: Option<Value>,
}

#[derive(Debug, Default, Deserialize)]
struct CloudNetworkAttachmentRow {
    #[serde(default)]
    identity_key: String,
    #[serde(default)]
    instance_type: String,
    #[serde(default)]
    reported_instance_type: Option<String>,
    #[serde(default)]
    instance_id: String,
    #[serde(default)]
    instance_name: Option<String>,
    #[serde(default)]
    instance_region: Option<String>,
    #[serde(default)]
    instance_account_id: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    attached_at: Option<String>,
    #[serde(default)]
    route_table_id: Option<String>,
    #[serde(default)]
    cidrs: Option<Vec<String>>,
    #[serde(default)]
    cloud_network_account_id: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct CloudNetworkRow {
    #[serde(default)]
    src_resource_id: String,
    #[serde(default)]
    resource_name: String,
    #[serde(default)]
    account_id: String,
    #[serde(default)]
    region: String,
    #[serde(default)]
    region_name: String,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    bandwidth_mode: Option<String>,
    #[serde(default)]
    route_mode: Option<String>,
    #[serde(default)]
    instance_count: Option<i64>,
    #[serde(default)]
    qos_level: Option<String>,
    #[serde(default)]
    charge_type: Option<String>,
    #[serde(default)]
    metering_type: Option<String>,
    #[serde(default)]
    bandwidth_limit_type: Option<String>,
    #[serde(default)]
    route_table_count: Option<i64>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    created_time: Option<String>,
    #[serde(default)]
    tags: Option<Vec<TagRow>>,
    #[serde(default)]
    attachments: Option<Vec<CloudNetworkAttachmentRow>>,
    #[serde(default)]
    rules_state: Option<Value>,
}

#[derive(Debug, Default, Deserialize)]
struct SecurityGroupRow {
    #[serde(default)]
    src_resource_id: String,
    #[serde(default)]
    resource_name: String,
    #[serde(default)]
    region: String,
    #[serde(default)]
    region_name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    resource_group_id: Option<String>,
    #[serde(default)]
    created_time: Option<String>,
    #[serde(default)]
    tags: Option<Vec<TagRow>>,
    #[serde(default)]
    rules_state: Option<Value>,
}

#[derive(Debug, Default, Deserialize)]
struct NatGatewayRow {
    #[serde(default)]
    src_resource_id: String,
    #[serde(default)]
    resource_name: String,
    #[serde(default)]
    region: String,
    #[serde(default)]
    region_name: String,
    #[serde(default)]
    vpc_id: Option<String>,
    #[serde(default)]
    subnet_id: Option<String>,
    #[serde(default)]
    zone: Option<String>,
    #[serde(default)]
    nat_type: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    network_state: Option<String>,
    #[serde(default)]
    spec: Option<String>,
    #[serde(default)]
    bandwidth_mbps: Option<i64>,
    #[serde(default)]
    internet_max_bandwidth_out: Option<i64>,
    #[serde(default)]
    max_concurrent_connection: Option<i64>,
    #[serde(default)]
    public_ip_addresses: Option<Vec<String>>,
    #[serde(default)]
    public_ip_address_set: Option<Vec<NatPublicIpRow>>,
    #[serde(default)]
    security_group_ids: Option<Vec<String>>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    created_time: Option<String>,
    #[serde(default)]
    tags: Option<Vec<TagRow>>,
    #[serde(default)]
    rules_state: Option<Value>,
}

#[derive(Debug, Default, Deserialize)]
struct NatPublicIpRow {
    #[serde(default)]
    address: Option<String>,
    #[serde(default)]
    address_id: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct LoadBalancerRow {
    #[serde(default)]
    src_resource_id: String,
    #[serde(default)]
    resource_name: String,
    #[serde(default)]
    region: String,
    #[serde(default)]
    region_name: String,
    #[serde(default)]
    vpc_id: Option<String>,
    #[serde(default)]
    subnet_id: Option<String>,
    #[serde(default)]
    zone: Option<String>,
    #[serde(default)]
    load_balancer_type: Option<String>,
    #[serde(default)]
    forward: Option<i64>,
    #[serde(default)]
    domain: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    status_time: Option<String>,
    #[serde(default)]
    resource_group_id: Option<String>,
    #[serde(default)]
    security_group_ids: Option<Vec<String>>,
    #[serde(default)]
    load_balancer_vips: Option<Vec<String>>,
    #[serde(default)]
    vip_isp: Option<String>,
    #[serde(default)]
    charge_type: Option<String>,
    #[serde(default)]
    created_time: Option<String>,
    #[serde(default)]
    tags: Option<Vec<TagRow>>,
    #[serde(default)]
    rules_state: Option<Value>,
}

#[derive(Debug, Default, Deserialize)]
struct NetworkAclRow {
    #[serde(default)]
    src_resource_id: String,
    #[serde(default)]
    resource_name: String,
    #[serde(default)]
    region: String,
    #[serde(default)]
    region_name: String,
    #[serde(default)]
    vpc_id: Option<String>,
    #[serde(default)]
    subnet_ids: Option<Vec<String>>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    created_time: Option<String>,
    #[serde(default)]
    tags: Option<Vec<TagRow>>,
    #[serde(default)]
    rules_state: Option<Value>,
}

fn rules_state_value(state: Option<Value>) -> Value {
    state.unwrap_or_else(|| json!({"state": "unknown"}))
}

fn tag_values(tags: Option<Vec<TagRow>>, explicit_none: bool) -> Option<Vec<Value>> {
    if tags.is_none() && explicit_none {
        return None;
    }
    tags.map(|tags| {
        tags.into_iter()
            .map(|tag| json!({"key": tag.key, "value": tag.value}))
            .collect::<Vec<_>>()
    })
}

#[derive(Debug, Default, Deserialize)]
struct NetRow {
    #[serde(default)]
    source_asset_id: String,
    #[serde(default)]
    asset_name: String,
    #[serde(default)]
    cidr: Option<String>,
    /// 子网所属 VPC（兼容字段名 `parent_source_asset_id`）。
    #[serde(default)]
    parent_source_asset_id: String,
    #[serde(default)]
    region: String,
    #[serde(default)]
    region_name: String,
    /// 子网才有；VPC 为空。
    #[serde(default)]
    zone: String,
    #[serde(default)]
    route_table_id: String,
    #[serde(default)]
    network_acl_id: Option<String>,
    #[serde(default)]
    tags: Option<Vec<TagRow>>,
}

/// 一行 sink 记录 → `atlas.in.inventory.v1` 信封（`Value` 形态，调用方再转类型）。
pub fn envelope_from_sink_line(
    line: &str,
    tenant: &str,
    env_override: Option<&str>,
) -> Result<Value, String> {
    let row: SinkLine = serde_json::from_str(line)
        .map_err(|err| format!("inventory sink line is not JSON: {err}"))?;
    let body = row
        .body
        .as_deref()
        .map(str::trim)
        .filter(|body| !body.is_empty())
        .ok_or_else(|| "inventory sink line has no `body`".to_string())?;
    let snapshot: Snapshot =
        serde_json::from_str(body).map_err(|err| format!("inventory body is not JSON: {err}"))?;

    if snapshot.snap_id.trim().is_empty() {
        return Err("inventory snapshot has no snap_id".to_string());
    }

    let producer = row
        .agent
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| {
            let code = snapshot.source_code.trim();
            if code.is_empty() { None } else { Some(code) }
        })
        .ok_or_else(|| "inventory snapshot has neither `agent` nor `source_code`".to_string())?;

    // 采集时间：优先用采集器记的（与 spool 一致），解析不了才退回当前时间。
    // **不要**用 `ts`（那是 wparse 记录时间，与快照的采集时间不是一回事）。
    let observed_at = parse_rfc3339(&snapshot.collected_at)
        .or_else(|| parse_rfc3339(row.ts.as_deref().unwrap_or_default()))
        .unwrap_or_else(now_rfc3339);

    let env = env_override
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| {
            row.env
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        });

    // 账号键：以采集器声明为准。它同时写进 `collect.coverage.account`（帧级）和各主机行，
    // 两处用同一个值——退役判定靠它们相等。采集器不给就不给：宁可退不了役，
    // 也不要自己编一个键出来把别人的机器扫掉。
    let account = snapshot
        .coverage
        .as_ref()
        .and_then(|coverage| coverage.account.as_deref())
        .map(str::trim)
        .filter(|account| !account.is_empty())
        .map(str::to_string);

    // 声明的归一化：认不出来的 `scope` 一律降级成 `partial`（少退役，不误删）。
    let coverage_value = snapshot.coverage.as_ref().map(|coverage| {
        let scope = if coverage.scope.trim().eq_ignore_ascii_case("account") {
            "account"
        } else {
            "partial"
        };
        let mut value = json!({ "scope": scope, "complete": coverage.complete });
        if let Some(account) = account.as_ref() {
            value["account"] = json!(account);
        }
        if let Some(type_states) = coverage.type_states.as_ref() {
            let mapped: std::collections::BTreeMap<String, &atlas_domain::TypeCoverageState> =
                type_states
                    .iter()
                    .map(|(asset_type, state)| {
                        (canonical_resource_type(asset_type).to_string(), state)
                    })
                    .collect();
            if let Ok(encoded) = serde_json::to_value(mapped) {
                value["type_states"] = encoded;
            }
        }
        value
    });

    // 同快照里的 EIP 地址：`host.publicIps` 的口径是「只保留 WanIP」，
    // 可独立申请/解绑的 EIP 由 `ElasticIp` 资产行表达，不再重复写进主机属性。
    // 只剔除类型明确为 EIP 的地址：类型缺失/认不出来的保留，宁可多留不可误删。
    let eip_addresses: BTreeSet<String> = snapshot
        .assets
        .eips
        .iter()
        .filter(|row| row.eip_address_type.trim().eq_ignore_ascii_case("EIP"))
        .map(|row| row.eip_address_ip.trim().to_string())
        .filter(|address| !address.is_empty())
        .collect();

    let hosts: Vec<Value> = snapshot
        .assets
        .hosts
        .iter()
        .filter(|host| !host.source_asset_id.trim().is_empty())
        .map(|host| {
            let name = if host.asset_name.trim().is_empty() {
                host.host_id.as_str()
            } else {
                host.asset_name.as_str()
            };
            json!({
                // 抽取器读 `host_name` / `hostname` 两种写法，这里给语义最直白的那个。
                "host_name": name,
                // 云侧外部 ID：资源匹配与后续跨来源归并都以它为准。
                "external_ref": host.source_asset_id,
                // 跨来源归并键：agentd 从元数据服务读到的 instance-id 与它相等即同一台机。
                "cloud_instance_id": host.source_asset_id,
                // 账号归属：退役判定的作用域（云侧独占写）。
                "cloud_account": account,
                "os_name": host.os_name,
                "ip": host.ip,
                // 私网 IP 与所属子网：拓扑里「这台机在哪个子网」靠这两个。
                "ip_addr": host.ip,
                "subnet_external_ref": host.subvpcid,
                "arch": host.arch,
                // 云侧属性：只搬事实，不在适配层做业务判断。
                "private_ips": host.private_ips.clone(),
                "public_ips": host
                    .public_ips
                    .iter()
                    .filter(|address| !eip_addresses.contains(address.trim()))
                    .cloned()
                    .collect::<Vec<_>>(),
                "ipv6_addresses": host.ipv6_addresses.clone(),
                "security_group_ids": host.security_group_ids.clone(),
                "tags": host.tags.clone().map(|tags| {
                    tags.into_iter()
                        .map(|tag| json!({"key": tag.key, "value": tag.value}))
                        .collect::<Vec<_>>()
                }),
                "region": non_empty(host.region.clone()),
                "region_name": non_empty(host.region_name.clone()),
                "zone": non_empty(host.zone.clone()),
                "vpc_external_ref": non_empty_str(&host.vpcid),
                // 0 = 采集侧未知（AWS 拿不到内存）；不要当成真实容量。
                "cpu_core_num": (host.cpu_core_num > 0).then_some(host.cpu_core_num),
                "memory_mib": (host.memory_capacity > 0)
                    .then(|| host.memory_capacity.saturating_mul(1024)),
                "charge_type": non_empty(host.ins_charge_type.clone()),
                "project_external_ref": non_empty(host.project_id.clone()),
                "project_name": non_empty(host.project_name.clone()),
            })
        })
        .collect();

    // EIP：独立资产。地址 ID 是稳定键，公网地址是它的属性，绑定目标另存。
    let elastic_ips: Vec<Value> = snapshot
        .assets
        .eips
        .iter()
        .filter(|row| {
            !row.source_asset_id.trim().is_empty() && !row.eip_address_ip.trim().is_empty()
        })
        .map(|row| {
            let bound_ref = row.eip_instance_id.trim();
            json!({
                "external_ref": row.source_asset_id,
                "address": row.eip_address_ip,
                "status": row.eip_address_status,
                "address_type": non_empty_str(&row.eip_address_type),
                "region": non_empty_str(&row.region),
                "provider": non_empty_str(&row.eip_provider),
                "charge_type": row.eip_charge_type,
                "bandwidth_mbps": row.eip_bandwidth,
                "cloud_account": account,
                "bound_instance_ref": if bound_ref.is_empty() { None } else { Some(bound_ref) },
                "bound_instance_type": row.eip_instance_type,
                "network_interface_external_ref": non_empty_str(&row.eip_network_interface_id),
                "private_address": non_empty_str(&row.eip_private_address),
            })
        })
        .collect();

    // VPC 是**地址空间**（域），不是网段：塞进 network_segments 会只能靠 CIDR 猜归属。
    let domains: Vec<Value> = snapshot
        .assets
        .vpcs
        .iter()
        .filter(|row| !row.source_asset_id.trim().is_empty())
        .map(|row| {
            json!({
                "external_ref": row.source_asset_id,
                "name": row.asset_name,
                // VPC 的 CIDR 是地址空间本身：不存就只能每次回云上问。
                "cidr": row.cidr,
                "region": non_empty_str(&row.region),
                "region_name": non_empty_str(&row.region_name),
                "tags": net_tags(&row.tags),
                // 账号归属：域退役也按账号圈定，漏了这个字段域就永远不会退役。
                "cloud_account": account,
            })
        })
        .collect();

    let mut segments: Vec<Value> = Vec::new();
    for row in &snapshot.assets.subnets {
        // 抽取器要求 `cidr` 或 `ip_addr` 至少有一个，两者都空的行会被整批打回。
        let Some(cidr) = row.cidr.as_deref().map(str::trim).filter(|c| !c.is_empty()) else {
            continue;
        };
        let name = if row.asset_name.trim().is_empty() {
            row.source_asset_id.as_str()
        } else {
            row.asset_name.as_str()
        };
        let parent = row.parent_source_asset_id.trim();
        segments.push(json!({
            "segment_name": name,
            "cidr": cidr,
            // 子网 ID 是段的稳定键；所属 VPC ID 让它稳定挂进对应的域。
            "external_ref": row.source_asset_id,
            "parent_external_ref": if parent.is_empty() { Value::Null } else { json!(parent) },
            "region": non_empty_str(&row.region),
            "region_name": non_empty_str(&row.region_name),
            "zone": non_empty_str(&row.zone),
            "route_table_id": non_empty_str(&row.route_table_id),
            "network_acl_id": non_empty(row.network_acl_id.clone()),
            "tags": net_tags(&row.tags),
            // 账号归属：子网退役按账号圈定，漏了这个字段段就永远不会退役。
            "cloud_account": account,
        }));
    }

    // --- 第一梯队网络对象（旧版 harvest 快照没有这些键 → payload 不输出） ---
    let network_interfaces: Option<Vec<Value>> =
        snapshot.assets.network_interfaces.as_ref().map(|rows| {
            rows.iter()
                .filter(|row| !row.src_resource_id.trim().is_empty())
                .map(|row| {
                    let name = if row.resource_name.trim().is_empty() {
                        row.src_resource_id.as_str()
                    } else {
                        row.resource_name.as_str()
                    };
                    let private_ips = row.private_ips.as_ref().map(|ips| {
                        ips.iter()
                            .filter(|ip| !ip.address.trim().is_empty())
                            .map(|ip| {
                                json!({
                                    "address": ip.address,
                                    "is_primary": ip.is_primary,
                                    "public_ip_address": ip.public_ip_address,
                                    "public_address_external_ref": non_empty(ip.address_id.clone()),
                                })
                            })
                            .collect::<Vec<_>>()
                    });
                    json!({
                        "external_ref": row.src_resource_id,
                        "name": name,
                        "cloud_account": account,
                        "vpc_external_ref": non_empty(row.vpc_id.clone()),
                        "subnet_external_ref": non_empty(row.subnet_id.clone()),
                        "attached_instance_external_ref": non_empty(row.instance_id.clone()),
                        "mac_address": non_empty(row.mac_address.clone()),
                        "is_primary": row.is_primary,
                        "status": non_empty(row.status.clone()),
                        "network_state": non_empty(row.network_state.clone()),
                        "region": non_empty_str(&row.region),
                        "region_name": non_empty_str(&row.region_name),
                        "zone": non_empty(row.zone.clone()),
                        "attachment_business": non_empty(row.attachment_business.clone()),
                        "device_index": row.device_index,
                        "attached_at": non_empty(row.attached_at.clone()),
                        "description": non_empty(row.description.clone()),
                        "created_time": non_empty(row.created_time.clone()),
                        "tags": tag_values(row.tags.clone(), false),
                        "private_ips": private_ips,
                        "ipv6_addresses": row.ipv6_addresses,
                        "security_group_external_refs": row.security_group_ids,
                        "rules_state": rules_state_value(row.rules_state.clone()),
                    })
                })
                .collect()
        });

    let vpc_peerings: Option<Vec<Value>> = snapshot.assets.vpc_peerings.as_ref().map(|rows| {
        rows.iter()
            .filter(|row| !row.src_resource_id.trim().is_empty())
            .map(|row| {
                let name = if row.resource_name.trim().is_empty() {
                    row.src_resource_id.as_str()
                } else {
                    row.resource_name.as_str()
                };
                json!({
                    "external_ref": row.src_resource_id,
                    "name": name,
                    "cloud_account": account,
                    "region": non_empty_str(&row.region),
                    "region_name": non_empty_str(&row.region_name),
                    "vpc_external_ref": non_empty(row.vpc_id.clone()),
                    "vpc_account_external_id": non_empty(row.vpc_account_id.clone()),
                    "vpc_region": non_empty(row.vpc_region.clone()),
                    "peer_vpc_external_ref": non_empty(row.peer_vpc_id.clone()),
                    "peer_account_external_id": non_empty(row.peer_account_id.clone()),
                    "peer_region": non_empty(row.peer_region.clone()),
                    "status": non_empty(row.status.clone()),
                    "bandwidth_mbps": row.bandwidth_mbps,
                    "charge_type": non_empty(row.charge_type.clone()),
                    "qos_level": non_empty(row.qos_level.clone()),
                    "description": non_empty(row.description.clone()),
                    "created_time": non_empty(row.created_time.clone()),
                    "tags": tag_values(row.tags.clone(), false),
                    "rules_state": rules_state_value(row.rules_state.clone()),
                })
            })
            .collect()
    });

    let mut cloud_networks: Option<Vec<Value>> = None;
    let mut cloud_network_attachments: Option<Vec<Value>> = None;
    if let Some(rows) = snapshot.assets.cloud_networks.as_ref() {
        let mut networks = Vec::new();
        let mut attachments = Vec::new();
        for row in rows {
            if row.src_resource_id.trim().is_empty() {
                continue;
            }
            let name = if row.resource_name.trim().is_empty() {
                row.src_resource_id.as_str()
            } else {
                row.resource_name.as_str()
            };
            let owner = {
                let raw = row.account_id.trim();
                if raw.is_empty() {
                    None
                } else {
                    Some(raw.to_string())
                }
            };
            networks.push(json!({
                "external_ref": row.src_resource_id,
                "name": name,
                "cloud_account": account,
                "owner_account_external_id": row.account_id,
                "owner_account_key": owner,
                "region": non_empty_str(&row.region),
                "region_name": non_empty_str(&row.region_name),
                "status": non_empty(row.status.clone()),
                "bandwidth_mode": non_empty(row.bandwidth_mode.clone()),
                "route_mode": non_empty(row.route_mode.clone()),
                "instance_count": row.instance_count,
                "qos_level": non_empty(row.qos_level.clone()),
                "charge_type": non_empty(row.charge_type.clone()),
                "metering_type": non_empty(row.metering_type.clone()),
                "bandwidth_limit_type": non_empty(row.bandwidth_limit_type.clone()),
                "route_table_count": row.route_table_count,
                "description": non_empty(row.description.clone()),
                "created_time": non_empty(row.created_time.clone()),
                "tags": tag_values(row.tags.clone(), false),
                "rules_state": rules_state_value(row.rules_state.clone()),
            }));
            for attachment in row.attachments.as_ref().map(Vec::as_slice).unwrap_or(&[]) {
                if attachment.identity_key.trim().is_empty()
                    && attachment.instance_id.trim().is_empty()
                {
                    continue;
                }
                let external_ref = if attachment.identity_key.trim().is_empty() {
                    format!(
                        "{}:{}:{}",
                        row.src_resource_id, attachment.instance_type, attachment.instance_id
                    )
                } else {
                    attachment.identity_key.clone()
                };
                attachments.push(json!({
                    "cloud_network_external_ref": row.src_resource_id,
                    "external_ref": external_ref,
                    "instance_type": attachment.instance_type,
                    "reported_instance_type": non_empty(attachment.reported_instance_type.clone()),
                    "instance_external_ref": attachment.instance_id,
                    "instance_name": non_empty(attachment.instance_name.clone()),
                    "instance_region": non_empty(attachment.instance_region.clone()),
                    "instance_account_external_id": non_empty(attachment.instance_account_id.clone()),
                    "status": non_empty(attachment.status.clone()),
                    "attached_at": non_empty(attachment.attached_at.clone()),
                    "route_table_external_ref": non_empty(attachment.route_table_id.clone()),
                    "cidrs": attachment.cidrs.clone(),
                    "owner_account_external_id": non_empty(attachment.cloud_network_account_id.clone()),
                    "cloud_account": account,
                }));
            }
        }
        cloud_networks = Some(networks);
        cloud_network_attachments = Some(attachments);
    }

    let security_groups: Option<Vec<Value>> =
        snapshot.assets.security_groups.as_ref().map(|rows| {
            rows.iter()
                .filter(|row| !row.src_resource_id.trim().is_empty())
                .map(|row| {
                    let name = if row.resource_name.trim().is_empty() {
                        row.src_resource_id.as_str()
                    } else {
                        row.resource_name.as_str()
                    };
                    json!({
                        "external_ref": row.src_resource_id,
                        "name": name,
                        "cloud_account": account,
                        "description": non_empty(row.description.clone()),
                        "region": non_empty_str(&row.region),
                        "region_name": non_empty_str(&row.region_name),
                        "resource_group_external_ref": non_empty(row.resource_group_id.clone()),
                        "created_time": non_empty(row.created_time.clone()),
                        "tags": tag_values(row.tags.clone(), false),
                        "rules_state": rules_state_value(row.rules_state.clone()),
                    })
                })
                .collect()
        });

    let nat_gateways: Option<Vec<Value>> = snapshot.assets.nat_gateways.as_ref().map(|rows| {
        rows.iter()
            .filter(|row| !row.src_resource_id.trim().is_empty())
            .map(|row| {
                let name = if row.resource_name.trim().is_empty() {
                    row.src_resource_id.as_str()
                } else {
                    row.resource_name.as_str()
                };
                json!({
                    "external_ref": row.src_resource_id,
                    "name": name,
                    "cloud_account": account,
                    "vpc_external_ref": non_empty(row.vpc_id.clone()),
                    "subnet_external_ref": non_empty(row.subnet_id.clone()),
                    "region": non_empty_str(&row.region),
                    "region_name": non_empty_str(&row.region_name),
                    "zone": non_empty(row.zone.clone()),
                    "nat_type": non_empty(row.nat_type.clone()),
                    "status": non_empty(row.status.clone()),
                    "network_state": non_empty(row.network_state.clone()),
                    "spec": non_empty(row.spec.clone()),
                    "bandwidth_mbps": row.bandwidth_mbps,
                    "internet_max_bandwidth_out": row.internet_max_bandwidth_out,
                    "max_concurrent_connection": row.max_concurrent_connection,
                    "public_ip_addresses": row.public_ip_addresses,
                    "public_ip_address_set": row.public_ip_address_set.as_ref().map(|items| {
                        items.iter().map(|item| json!({
                            "address": item.address,
                            "address_external_ref": non_empty(item.address_id.clone()),
                        })).collect::<Vec<_>>()
                    }),
                    "security_group_external_refs": row.security_group_ids,
                    "description": non_empty(row.description.clone()),
                    "created_time": non_empty(row.created_time.clone()),
                    "tags": tag_values(row.tags.clone(), false),
                    "rules_state": rules_state_value(row.rules_state.clone()),
                })
            })
            .collect()
    });

    let load_balancers: Option<Vec<Value>> = snapshot.assets.load_balancers.as_ref().map(|rows| {
        rows.iter()
            .filter(|row| !row.src_resource_id.trim().is_empty())
            .map(|row| {
                let name = if row.resource_name.trim().is_empty() {
                    row.src_resource_id.as_str()
                } else {
                    row.resource_name.as_str()
                };
                json!({
                    "external_ref": row.src_resource_id,
                    "name": name,
                    "cloud_account": account,
                    "vpc_external_ref": non_empty(row.vpc_id.clone()),
                    "subnet_external_ref": non_empty(row.subnet_id.clone()),
                    "region": non_empty_str(&row.region),
                    "region_name": non_empty_str(&row.region_name),
                    "zone": non_empty(row.zone.clone()),
                    "load_balancer_type": non_empty(row.load_balancer_type.clone()),
                    "forward": row.forward,
                    "domain": non_empty(row.domain.clone()),
                    "status": non_empty(row.status.clone()),
                    "status_time": non_empty(row.status_time.clone()),
                    "resource_group_external_ref": non_empty(row.resource_group_id.clone()),
                    "security_group_external_refs": row.security_group_ids,
                    "load_balancer_vips": row.load_balancer_vips,
                    "vip_isp": non_empty(row.vip_isp.clone()),
                    "charge_type": non_empty(row.charge_type.clone()),
                    "created_time": non_empty(row.created_time.clone()),
                    "tags": tag_values(row.tags.clone(), false),
                    "rules_state": rules_state_value(row.rules_state.clone()),
                })
            })
            .collect()
    });

    let network_acls: Option<Vec<Value>> = snapshot.assets.network_acls.as_ref().map(|rows| {
        rows.iter()
            .filter(|row| !row.src_resource_id.trim().is_empty())
            .map(|row| {
                let name = if row.resource_name.trim().is_empty() {
                    row.src_resource_id.as_str()
                } else {
                    row.resource_name.as_str()
                };
                json!({
                    "external_ref": row.src_resource_id,
                    "name": name,
                    "cloud_account": account,
                    "vpc_external_ref": non_empty(row.vpc_id.clone()),
                    "region": non_empty_str(&row.region),
                    "region_name": non_empty_str(&row.region_name),
                    "reported_subnet_external_refs": row.subnet_ids,
                    "description": non_empty(row.description.clone()),
                    "created_time": non_empty(row.created_time.clone()),
                    "tags": tag_values(row.tags.clone(), false),
                    "rules_state": rules_state_value(row.rules_state.clone()),
                })
            })
            .collect()
    });

    let new_has_rows = [
        network_interfaces.as_ref(),
        vpc_peerings.as_ref(),
        cloud_networks.as_ref(),
        cloud_network_attachments.as_ref(),
        security_groups.as_ref(),
        nat_gateways.as_ref(),
        network_acls.as_ref(),
        load_balancers.as_ref(),
    ]
    .into_iter()
    .flatten()
    .any(|rows| !rows.is_empty());

    if hosts.is_empty()
        && domains.is_empty()
        && segments.is_empty()
        && elastic_ips.is_empty()
        && !new_has_rows
    {
        return Err("inventory snapshot carries neither hosts nor network segments".to_string());
    }

    let mut payload = serde_json::Map::new();
    payload.insert("hosts".to_string(), json!(hosts));
    payload.insert("network_domains".to_string(), json!(domains));
    payload.insert("elastic_ips".to_string(), json!(elastic_ips));
    payload.insert("network_segments".to_string(), json!(segments));
    if let Some(rows) = network_interfaces {
        payload.insert("network_interfaces".to_string(), json!(rows));
    }
    if let Some(rows) = vpc_peerings {
        payload.insert("vpc_peerings".to_string(), json!(rows));
    }
    if let Some(rows) = cloud_networks {
        payload.insert("cloud_networks".to_string(), json!(rows));
    }
    if let Some(rows) = cloud_network_attachments {
        payload.insert("cloud_network_attachments".to_string(), json!(rows));
    }
    if let Some(rows) = security_groups {
        payload.insert("security_groups".to_string(), json!(rows));
    }
    if let Some(rows) = nat_gateways {
        payload.insert("nat_gateways".to_string(), json!(rows));
    }
    if let Some(rows) = network_acls {
        payload.insert("network_acls".to_string(), json!(rows));
    }
    if let Some(rows) = load_balancers {
        payload.insert("load_balancers".to_string(), json!(rows));
    }

    Ok(json!({
        "schema": INVENTORY_SCHEMA,
        "source": {
            "system": SOURCE_SYSTEM,
            "producer": producer,
            "tenant": tenant,
            "env": env,
        },
        "collect": {
            "mode": "snapshot",
            "snap_id": snapshot.snap_id,
            "observed_at": observed_at,
            "collected_at": observed_at,
            // 采集器没声明就不带这个键：缺席与 `partial` 同义，但下游能看出
            // 「这个采集器还没升级」，而不是以为它宣称了不完整。
            "coverage": coverage_value.unwrap_or(Value::Null),
        },
        "payload": Value::Object(payload),
    }))
}

fn non_empty(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn non_empty_str(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}

fn net_tags(tags: &Option<Vec<TagRow>>) -> Option<Vec<Value>> {
    tags.as_ref().map(|tags| {
        tags.iter()
            .map(|tag| json!({"key": tag.key, "value": tag.value}))
            .collect()
    })
}

fn parse_rfc3339(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let parsed = DateTime::parse_from_rfc3339(raw).ok()?;
    Some(
        parsed
            .with_timezone(&Utc)
            .to_rfc3339_opts(SecondsFormat::Micros, true),
    )
}

fn now_rfc3339() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sink_line(body: &str) -> String {
        json!({
            "schema": INVENTORY_SCHEMA,
            "agent": "tencent-cloud-prod",
            "ts": "2026-11-12T10:35:13Z",
            "seq": 1,
            "body": body,
        })
        .to_string()
    }

    fn snapshot() -> String {
        json!({
            "schema_native": "wist.harvest.snapshot.v1",
            "snap_id": "tencent-cloud-prod-inventory-abc-20261112T103513Z",
            "collected_at": "2026-11-12T18:35:13+08:00",
            "source_code": "tencent-cloud-prod",
            "assets": {
                "CLOUD_HOST": [
                    {"source_asset_id":"ins-1","asset_name":"order-api-01","os_name":"Ubuntu 22.04 LTS","ip":"10.0.1.10","arch":null,"subvpcid":"subnet-1"},
                    {"source_asset_id":"ins-2","asset_name":"","host_id":"ins-2","os_name":null}
                ],
                "VPC": [{"source_asset_id":"vpc-1","asset_name":"prod-vpc","cidr":"10.0.0.0/16"}],
                "SUB_NET": [
                    {"source_asset_id":"subnet-1","asset_name":"prod-a","cidr":"10.0.1.0/24",
                     "parent_source_asset_id":"vpc-1"},
                    {"source_asset_id":"subnet-2","asset_name":"无网段","cidr":""}
                ]
            }
        })
        .to_string()
    }

    #[test]
    fn maps_hosts_and_segments() {
        let value = envelope_from_sink_line(&sink_line(&snapshot()), "DEV-X4", None).unwrap();
        assert_eq!(value["schema"], INVENTORY_SCHEMA);
        assert_eq!(value["source"]["system"], "wist-harvest");
        assert_eq!(value["source"]["producer"], "tencent-cloud-prod");
        assert_eq!(value["source"]["tenant"], "DEV-X4");
        assert_eq!(value["collect"]["mode"], "snapshot");

        let hosts = value["payload"]["hosts"].as_array().unwrap();
        assert_eq!(hosts.len(), 2, "两台主机都要保留");
        assert_eq!(hosts[0]["host_name"], "order-api-01");
        assert_eq!(hosts[0]["external_ref"], "ins-1");
        assert_eq!(hosts[0]["cloud_instance_id"], "ins-1");
        // 名称为空时回退 host_id —— 不能送一个空 hostname（抽取器会拒）
        assert_eq!(hosts[1]["host_name"], "ins-2");

        // VPC 是地址空间（域），子网才是网段，两者分开送。
        let domains = value["payload"]["network_domains"].as_array().unwrap();
        assert_eq!(domains.len(), 1, "一个 VPC 一个域");
        assert_eq!(domains[0]["external_ref"], "vpc-1");
        assert_eq!(domains[0]["name"], "prod-vpc");
        assert_eq!(
            domains[0]["cidr"], "10.0.0.0/16",
            "VPC 的地址空间要随域一起送"
        );

        let segments = value["payload"]["network_segments"].as_array().unwrap();
        assert_eq!(segments.len(), 1, "cidr 为空的段要丢掉，否则整批被拒");
        assert_eq!(segments[0]["cidr"], "10.0.1.0/24");
        assert_eq!(
            segments[0]["external_ref"], "subnet-1",
            "子网 ID 是段的稳定键"
        );
        assert_eq!(
            segments[0]["parent_external_ref"], "vpc-1",
            "子网要能稳定挂进对应的域"
        );
    }

    #[test]
    fn passes_through_the_coverage_declaration_and_account_key() {
        // 没有这个声明，atlas 就只能二选一：把采集不全当销毁，或者永不退役。
        let mut snapshot: Value = serde_json::from_str(&snapshot()).unwrap();
        snapshot["coverage"] = json!({
            "scope": "account",
            "complete": true,
            "account": "tencent:1300000000"
        });

        let value =
            envelope_from_sink_line(&sink_line(&snapshot.to_string()), "DEV-X4", None).unwrap();
        assert_eq!(value["collect"]["coverage"]["scope"], "account");
        assert_eq!(value["collect"]["coverage"]["complete"], true);
        assert_eq!(
            value["collect"]["coverage"]["account"],
            "tencent:1300000000"
        );
        // 主机行也要带账号键：退役判定靠它与帧级声明相等。
        assert_eq!(
            value["payload"]["hosts"][0]["cloud_account"],
            "tencent:1300000000"
        );
        // 子网 / VPC 同样要带：它们也有退役清扫，漏了就永远是 NULL、永远不被扫到。
        // （真账号 smoke 踩过：库里 20 个子网、10 个 VPC 的 cloud_account 全是 NULL。）
        assert_eq!(
            value["payload"]["network_segments"][0]["cloud_account"],
            "tencent:1300000000"
        );
        assert_eq!(
            value["payload"]["network_domains"][0]["cloud_account"],
            "tencent:1300000000"
        );
    }

    /// 加了新集合却忘了带 `cloud_account` 的守卫。
    ///
    /// 真账号 smoke 踩过：主机和 EIP 带了账号键，子网和 VPC 忘写 —— 库里 20 个段、
    /// 10 个域全是 NULL，而退役清扫按账号圈定，它们永远不被扫到（既不退役也不报错）。
    /// 这里按「集合」遍历而不是逐个断言，就是让下一个新集合躲不过去。
    #[test]
    fn every_collection_carries_the_account_key() {
        let mut snapshot: Value = serde_json::from_str(&snapshot()).unwrap();
        snapshot["coverage"] = json!({
            "scope": "account",
            "complete": true,
            "account": "tencent:100041355715"
        });
        snapshot["assets"]["EIP"] = json!([{
            "source_asset_id": "eip-1",
            "eip_address_ip": "114.132.225.16",
            "eip_address_status": "BIND",
            "eip_instance_id": "ins-1",
            "eip_instance_type": "CVM",
            "eip_charge_type": "TRAFFIC_POSTPAID_BY_HOUR",
            "eip_bandwidth": 200
        }]);

        let value =
            envelope_from_sink_line(&sink_line(&snapshot.to_string()), "DEV-X4", None).unwrap();

        // 四个集合都必须非空，否则这条用例会漏掉某一类。
        for collection in [
            "hosts",
            "elastic_ips",
            "network_domains",
            "network_segments",
        ] {
            let rows = value["payload"][collection]
                .as_array()
                .unwrap_or_else(|| panic!("payload 里没有 {collection}"));
            assert!(!rows.is_empty(), "{collection} 不该是空的");
            for (index, row) in rows.iter().enumerate() {
                assert_eq!(
                    row["cloud_account"], "tencent:100041355715",
                    "{collection}[{index}] 没带账号键：退役清扫按账号圈定，漏了它就永远扫不到"
                );
            }
        }
    }

    /// 跨服务的字段名契约：harvest 的原生字段名 → atlas 抽取器读的字段名。
    ///
    /// 这不是类型系统能保证的部分，改一边不改另一边编译器不会响。真账号 smoke 里
    /// `subvpcid` 一旦没映射成 `subnet_external_ref`，26 台机器会一台都挂不上子网，
    /// 而且没有任何报错。
    #[test]
    fn harvest_field_names_map_onto_what_atlas_reads() {
        let mut snapshot: Value = serde_json::from_str(&snapshot()).unwrap();
        snapshot["assets"]["EIP"] = json!([{
            "source_asset_id": "eip-1",
            "eip_address_ip": "114.132.225.16",
            "eip_address_status": "BIND",
            "eip_instance_id": "ins-1",
            "eip_instance_type": "CVM"
        }]);
        let value =
            envelope_from_sink_line(&sink_line(&snapshot.to_string()), "DEV-X4", None).unwrap();

        let host = &value["payload"]["hosts"][0];
        // `source_asset_id` 同时是外部引用和跨来源归并键。
        assert_eq!(host["external_ref"], "ins-1");
        assert_eq!(host["cloud_instance_id"], "ins-1");
        // `subvpcid` 是腾讯云给子网 ID 的字段名，atlas 侧叫 `subnet_external_ref`。
        assert_eq!(host["subnet_external_ref"], "subnet-1");
        // `asset_name` → `host_name`；为空时回退 `host_id`。
        assert_eq!(host["host_name"], "order-api-01");
        assert_eq!(value["payload"]["hosts"][1]["host_name"], "ins-2");

        let domain = &value["payload"]["network_domains"][0];
        assert_eq!(domain["external_ref"], "vpc-1");
        assert_eq!(domain["cidr"], "10.0.0.0/16", "VPC 的地址空间要随域一起送");

        let segment = &value["payload"]["network_segments"][0];
        assert_eq!(segment["external_ref"], "subnet-1");
        // `parent_source_asset_id` → `parent_external_ref`：段靠它挂进域。
        assert_eq!(segment["parent_external_ref"], "vpc-1");

        let ip = &value["payload"]["elastic_ips"][0];
        assert_eq!(ip["external_ref"], "eip-1", "地址 ID 是稳定键");
        assert_eq!(ip["address"], "114.132.225.16");
        // `eip_instance_id` / `eip_instance_type` → 绑定目标两件套。
        assert_eq!(ip["bound_instance_ref"], "ins-1");
        assert_eq!(ip["bound_instance_type"], "CVM");
    }

    #[test]
    fn maps_network_cloud_attributes() {
        let mut snapshot: Value = serde_json::from_str(&snapshot()).unwrap();
        snapshot["assets"]["VPC"][0] = json!({
            "source_asset_id": "vpc-1",
            "asset_name": "prod-vpc",
            "cidr": "10.0.0.0/16",
            "region": "ap-guangzhou",
            "region_name": "华南地区(广州)",
            "tags": [{"Key": "env", "Value": "prod"}]
        });
        snapshot["assets"]["SUB_NET"][0] = json!({
            "source_asset_id": "subnet-1",
            "asset_name": "prod-a",
            "cidr": "10.0.1.0/24",
            "parent_source_asset_id": "vpc-1",
            "region": "ap-guangzhou",
            "region_name": "华南地区(广州)",
            "zone": "ap-guangzhou-6",
            "route_table_id": "rtb-1",
            "network_acl_id": "acl-1",
            "tags": [{"Key": "env", "Value": "prod"}]
        });

        let value =
            envelope_from_sink_line(&sink_line(&snapshot.to_string()), "DEV-X4", None).unwrap();
        let domain = &value["payload"]["network_domains"][0];
        assert_eq!(domain["region"], json!("ap-guangzhou"));
        assert_eq!(domain["region_name"], json!("华南地区(广州)"));
        assert_eq!(domain["tags"], json!([{"key": "env", "value": "prod"}]));

        let segment = &value["payload"]["network_segments"][0];
        assert_eq!(segment["region"], json!("ap-guangzhou"));
        assert_eq!(segment["region_name"], json!("华南地区(广州)"));
        assert_eq!(segment["zone"], json!("ap-guangzhou-6"));
        assert_eq!(segment["route_table_id"], json!("rtb-1"));
        assert_eq!(segment["network_acl_id"], json!("acl-1"));
        assert_eq!(segment["tags"], json!([{"key": "env", "value": "prod"}]));
    }

    #[test]
    fn accepts_null_network_acl_id_from_a_collector() {
        // 采集器三态里的 `null` 不能把整份快照打回："字段缺席"与"明确为空"都是合法的。
        let mut snapshot: Value = serde_json::from_str(&snapshot()).unwrap();
        snapshot["assets"]["SUB_NET"][0] = json!({
            "source_asset_id": "subnet-1",
            "asset_name": "prod-a",
            "cidr": "10.0.1.0/24",
            "parent_source_asset_id": "vpc-1",
            "network_acl_id": null
        });

        let value =
            envelope_from_sink_line(&sink_line(&snapshot.to_string()), "DEV-X4", None).unwrap();
        let segment = &value["payload"]["network_segments"][0];
        assert!(segment["network_acl_id"].is_null());
    }

    #[test]
    fn does_not_invent_coverage_when_the_collector_omits_it() {
        // 采集器没声明就什么都不说：宁可退不了役，也不要自己编一个账号键。
        let value = envelope_from_sink_line(&sink_line(&snapshot()), "DEV-X4", None).unwrap();
        assert!(value["collect"]["coverage"].is_null());
        assert!(value["payload"]["hosts"][0]["cloud_account"].is_null());
    }

    #[test]
    fn an_unknown_coverage_scope_degrades_to_partial() {
        let mut snapshot: Value = serde_json::from_str(&snapshot()).unwrap();
        snapshot["coverage"] = json!({"scope": "everything", "complete": true});
        let value =
            envelope_from_sink_line(&sink_line(&snapshot.to_string()), "DEV-X4", None).unwrap();
        assert_eq!(
            value["collect"]["coverage"]["scope"], "partial",
            "认不出来的 scope 一律降级：少退役，不误删"
        );
    }

    #[test]
    fn maps_cloud_host_attributes_and_normalizes_the_memory_unit() {
        let mut snapshot: Value = serde_json::from_str(&snapshot()).unwrap();
        snapshot["assets"]["CLOUD_HOST"][0] = json!({
            "source_asset_id": "ins-1",
            "asset_name": "order-api-01",
            "ip": "10.0.1.10",
            "subvpcid": "subnet-1",
            "vpcid": "vpc-1",
            "private_ips": ["10.0.1.10", "10.0.1.11"],
            "public_ips": ["203.0.113.10", "198.51.100.20"],
            "ipv6_addresses": ["2001:db8::1"],
            "security_group_ids": ["sg-1"],
            "tags": [{"Key": "env", "Value": "prod"}],
            "cpu_core_num": 4,
            "memory_capacity": 8,
            "region": "ap-guangzhou",
            "region_name": "华南地区(广州)",
            "zone": "ap-guangzhou-6",
            "project_id": "0",
            "project_name": "默认项目",
            "ins_charge_type": "POSTPAID_BY_HOUR"
        });
        // 同快照的 EIP：203.0.113.10 是可独立解绑的 EIP，要从 host.publicIps 剔除；
        // 198.51.100.20 是 WanIP，留在主机属性里。
        snapshot["assets"]["EIP"] = json!([
            {
                "source_asset_id": "eip-1",
                "eip_address_ip": "203.0.113.10",
                "eip_address_status": "BIND",
                "eip_address_type": "EIP"
            },
            {
                "source_asset_id": "wan-1",
                "eip_address_ip": "198.51.100.20",
                "eip_address_status": "BIND",
                "eip_address_type": "WanIP"
            }
        ]);

        let value =
            envelope_from_sink_line(&sink_line(&snapshot.to_string()), "DEV-X4", None).unwrap();
        let host = &value["payload"]["hosts"][0];
        assert_eq!(host["private_ips"], json!(["10.0.1.10", "10.0.1.11"]));
        assert_eq!(
            host["public_ips"],
            json!(["198.51.100.20"]),
            "host.publicIps 只保留 WanIP，EIP 地址由 ElasticIp 资产行表达"
        );
        assert_eq!(host["ipv6_addresses"], json!(["2001:db8::1"]));
        assert_eq!(host["security_group_ids"], json!(["sg-1"]));
        assert_eq!(host["tags"], json!([{"key": "env", "value": "prod"}]));
        assert_eq!(host["region"], json!("ap-guangzhou"));
        assert_eq!(host["region_name"], json!("华南地区(广州)"));
        assert_eq!(host["zone"], json!("ap-guangzhou-6"));
        assert_eq!(host["vpc_external_ref"], json!("vpc-1"));
        assert_eq!(host["cpu_core_num"], json!(4));
        // 腾讯云 `Memory` 的单位是 GiB，atlas 侧统一存 MiB。
        assert_eq!(host["memory_mib"], json!(8192));
        assert_eq!(host["charge_type"], json!("POSTPAID_BY_HOUR"));
        assert_eq!(host["project_external_ref"], json!("0"));
        assert_eq!(host["project_name"], json!("默认项目"));
        // 兼容字段不受影响。
        assert_eq!(host["ip_addr"], json!("10.0.1.10"));
        assert_eq!(host["subnet_external_ref"], json!("subnet-1"));
    }

    #[test]
    fn zero_capacity_is_reported_as_unknown_not_as_a_real_value() {
        // AWS 的 `DescribeInstances` 不返回内存，采集侧填 0；0 不能当成 0 MiB。
        let mut snapshot: Value = serde_json::from_str(&snapshot()).unwrap();
        snapshot["assets"]["CLOUD_HOST"][0]["cpu_core_num"] = json!(0);
        snapshot["assets"]["CLOUD_HOST"][0]["memory_capacity"] = json!(0);

        let value =
            envelope_from_sink_line(&sink_line(&snapshot.to_string()), "DEV-X4", None).unwrap();
        let host = &value["payload"]["hosts"][0];
        assert_eq!(host["cpu_core_num"], Value::Null);
        assert_eq!(host["memory_mib"], Value::Null);
    }

    #[test]
    fn maps_eips_as_independent_assets() {
        // EIP 不是主机的字段：地址 ID 是身份，绑定目标是快照态。
        let mut snapshot: Value = serde_json::from_str(&snapshot()).unwrap();
        snapshot["coverage"] = json!({
            "scope": "account",
            "complete": true,
            "account": "tencent:1300000000"
        });
        snapshot["assets"]["EIP"] = json!([
            {
                "source_asset_id": "eip-1",
                "asset_name": "prod-eip",
                "eip_address_ip": "203.0.113.10",
                "eip_address_status": "BIND",
                "eip_address_type": "EIP",
                "eip_provider": "BGP",
                "region": "ap-guangzhou",
                "eip_instance_type": "CVM",
                "eip_instance_id": "ins-1",
                "eip_bandwidth": 10,
                "eip_charge_type": "TRAFFIC_POSTPAID_BY_HOUR"
            },
            {
                "source_asset_id": "eip-2",
                "asset_name": "",
                "eip_address_ip": "203.0.113.11",
                "eip_address_status": "UNBIND",
                "eip_instance_type": "",
                "eip_instance_id": "",
                "eip_bandwidth": 5,
                "eip_charge_type": "BANDWIDTH_PREPAID"
            }
        ]);

        let value =
            envelope_from_sink_line(&sink_line(&snapshot.to_string()), "DEV-X4", None).unwrap();
        let ips = value["payload"]["elastic_ips"].as_array().unwrap();
        assert_eq!(ips.len(), 2);
        assert_eq!(ips[0]["external_ref"], "eip-1");
        assert_eq!(ips[0]["address"], "203.0.113.10");
        assert_eq!(ips[0]["status"], "BIND");
        assert_eq!(ips[0]["address_type"], "EIP");
        assert_eq!(ips[0]["region"], "ap-guangzhou");
        assert_eq!(ips[0]["provider"], "BGP");
        assert_eq!(ips[0]["bound_instance_ref"], "ins-1");
        assert_eq!(ips[0]["bound_instance_type"], "CVM");
        assert_eq!(
            ips[0]["cloud_account"], "tencent:1300000000",
            "账号键同时写进 EIP：退役判定靠它圈定目标"
        );
        assert!(
            ips[1]["bound_instance_ref"].is_null(),
            "解绑的 EIP 不能带目标"
        );
        assert!(ips[1]["address_type"].is_null(), "没报类型时不要编一个");
    }

    #[test]
    fn the_elastic_ips_key_is_present_even_when_empty() {
        // 键必须在：下游据此判断「本帧观测了 EIP」，缺席与空数组语义不同。
        let value = envelope_from_sink_line(&sink_line(&snapshot()), "DEV-X4", None).unwrap();
        assert_eq!(
            value["payload"]["elastic_ips"],
            json!([]),
            "采集器没采到 EIP 时也要给空数组"
        );
    }

    #[test]
    fn normalizes_collected_at_to_utc() {
        let value = envelope_from_sink_line(&sink_line(&snapshot()), "DEV-X4", None).unwrap();
        assert_eq!(
            value["collect"]["observed_at"],
            "2026-11-12T10:35:13.000000Z"
        );
    }

    #[test]
    fn rejects_missing_body_and_snap_id() {
        let no_body = json!({"schema": INVENTORY_SCHEMA, "agent": "a"}).to_string();
        assert!(envelope_from_sink_line(&no_body, "t", None).is_err());

        let no_snap = json!({"snap_id": "", "assets": {"CLOUD_HOST": []}}).to_string();
        assert!(envelope_from_sink_line(&sink_line(&no_snap), "t", None).is_err());
    }

    #[test]
    fn rejects_snapshot_without_any_asset() {
        let empty =
            json!({"snap_id": "s1", "assets": {"CLOUD_HOST": [], "VPC": [], "SUB_NET": []}})
                .to_string();
        let err = envelope_from_sink_line(&sink_line(&empty), "t", None).unwrap_err();
        assert!(err.contains("neither hosts nor network segments"), "{err}");
    }

    #[test]
    fn maps_first_tier_network_assets_and_type_states() {
        let mut snapshot: Value = serde_json::from_str(&snapshot()).unwrap();
        snapshot["coverage"] = json!({
            "scope": "account",
            "complete": false,
            "account": "tencent:1300000000",
            "type_states": {
                "CLOUD_HOST": {"state": "complete"},
                "NETWORK_INTERFACE": {"state": "complete"},
                "SECURITY_GROUP": {"state": "partial"},
                "LOAD_BALANCER": {"state": "complete"}
            }
        });
        snapshot["assets"]["NETWORK_INTERFACE"] = json!([{
            "src_resource_id": "eni-1",
            "resource_name": "primary-nic",
            "region": "ap-guangzhou",
            "vpc_id": "vpc-1",
            "subnet_id": "subnet-1",
            "instance_id": "ins-1",
            "mac_address": "00:11:22:33:44:55",
            "is_primary": true,
            "status": "AVAILABLE",
            "network_state": "ATTACHED",
            "attachment_business": "CVM",
            "device_index": 1,
            "attached_at": "2026-10-01T10:00:00Z",
            "private_ips": [{"address": "10.0.1.10", "is_primary": true, "public_ip_address": "203.0.113.10", "address_id": "eip-1"}],
            "security_group_ids": ["sg-1"],
            "rules_state": {"state": "not_applicable"}
        }]);
        snapshot["assets"]["VPC_PEERING"] = json!([{
            "src_resource_id": "pcx-1",
            "resource_name": "peer-a",
            "vpc_id": "vpc-1",
            "peer_vpc_id": "vpc-2",
            "peer_account_id": "1300000001",
            "peer_region": "ap-shanghai",
            "status": "ACTIVE",
            "charge_type": "POSTPAID_BY_HOUR",
            "qos_level": "BGP",
            "tags": [{"Key": "env", "Value": "prod"}]
        }]);
        snapshot["assets"]["CLOUD_NETWORK"] = json!([{
            "src_resource_id": "ccn-1",
            "resource_name": "global-ccn",
            "account_id": "1300000000",
            "status": "AVAILABLE",
            "route_mode": "STAR",
            "instance_count": 1,
            "qos_level": "BGP",
            "charge_type": "POSTPAID_BY_HOUR",
            "metering_type": "MONTHLY",
            "bandwidth_limit_type": "ALL",
            "route_table_count": 2,
            "attachments": [{
                "identity_key": "ccn-1:vpc:vpc-1",
                "instance_type": "vpc",
                "instance_id": "vpc-1",
                "instance_name": "prod-vpc",
                "instance_region": "ap-guangzhou",
                "instance_account_id": "1300000000",
                "cloud_network_account_id": "1300000000",
                "cidrs": ["10.0.0.0/16"],
                "status": "AVAILABLE"
            }]
        }]);
        snapshot["assets"]["SECURITY_GROUP"] = json!([{
            "src_resource_id": "sg-1",
            "resource_name": "web-sg",
            "region": "ap-guangzhou",
            "rules_state": {"state": "not_collected", "parts": {"ingress": "not_collected"}}
        }]);
        snapshot["assets"]["NAT_GATEWAY"] = json!([{
            "src_resource_id": "nat-1",
            "resource_name": "nat-a",
            "vpc_id": "vpc-1",
            "subnet_id": "subnet-1",
            "zone": "ap-guangzhou-3",
            "network_state": "NORMAL",
            "internet_max_bandwidth_out": 100,
            "max_concurrent_connection": 1000000,
            "public_ip_addresses": ["203.0.113.30"],
            "public_ip_address_set": [{"address": "203.0.113.30", "address_id": "eip-1"}],
            "security_group_ids": ["sg-1"]
        }]);
        snapshot["assets"]["NETWORK_ACL"] = json!([{
            "src_resource_id": "acl-1",
            "resource_name": "acl-a",
            "vpc_id": "vpc-1",
            "subnet_ids": ["subnet-1"]
        }]);
        snapshot["assets"]["LOAD_BALANCER"] = json!([{
            "src_resource_id": "lb-1",
            "resource_name": "web-clb",
            "region": "ap-guangzhou",
            "vpc_id": "vpc-1",
            "subnet_id": "subnet-1",
            "zone": "ap-guangzhou-6",
            "load_balancer_type": "OPEN",
            "forward": 1,
            "domain": "lb.example.com",
            "status": "OPEN",
            "status_time": "2026-10-01T10:00:00Z",
            "resource_group_id": "0",
            "security_group_ids": ["sg-1"],
            "load_balancer_vips": ["203.0.113.40"],
            "vip_isp": "BGP",
            "charge_type": "POSTPAID_BY_HOUR",
            "created_time": "2026-10-01 10:00:00",
            "tags": [{"Key": "env", "Value": "prod"}],
            "rules_state": {"state": "not_collected", "parts": {"listeners": "not_collected", "rules": "not_collected"}}
        }]);

        let value =
            envelope_from_sink_line(&sink_line(&snapshot.to_string()), "DEV-X4", None).unwrap();
        let payload = &value["payload"];

        let eni = &payload["network_interfaces"][0];
        assert_eq!(eni["external_ref"], "eni-1");
        assert_eq!(eni["vpc_external_ref"], "vpc-1");
        assert_eq!(eni["subnet_external_ref"], "subnet-1");
        assert_eq!(eni["attached_instance_external_ref"], "ins-1");
        assert_eq!(eni["security_group_external_refs"], json!(["sg-1"]));
        assert_eq!(eni["cloud_account"], "tencent:1300000000");
        assert_eq!(eni["network_state"], "ATTACHED");
        assert_eq!(eni["attachment_business"], "CVM");
        assert_eq!(eni["device_index"], 1);
        assert_eq!(
            eni["private_ips"][0]["public_address_external_ref"],
            "eip-1"
        );

        assert_eq!(
            payload["vpc_peerings"][0]["peer_account_external_id"],
            "1300000001"
        );
        assert_eq!(
            payload["vpc_peerings"][0]["charge_type"],
            "POSTPAID_BY_HOUR"
        );
        assert_eq!(payload["vpc_peerings"][0]["qos_level"], "BGP");
        assert_eq!(payload["vpc_peerings"][0]["tags"][0]["key"], "env");
        assert_eq!(
            payload["cloud_networks"][0]["owner_account_external_id"],
            "1300000000"
        );
        let attachment = &payload["cloud_network_attachments"][0];
        assert_eq!(attachment["cloud_network_external_ref"], "ccn-1");
        assert_eq!(attachment["instance_external_ref"], "vpc-1");
        assert_eq!(attachment["external_ref"], "ccn-1:vpc:vpc-1");
        assert_eq!(attachment["cidrs"], json!(["10.0.0.0/16"]));
        assert_eq!(attachment["owner_account_external_id"], "1300000000");
        assert_eq!(payload["cloud_networks"][0]["instance_count"], 1);
        assert_eq!(payload["cloud_networks"][0]["route_table_count"], 2);
        assert_eq!(payload["cloud_networks"][0]["metering_type"], "MONTHLY");

        assert_eq!(
            payload["security_groups"][0]["rules_state"]["state"],
            "not_collected"
        );
        assert_eq!(
            payload["nat_gateways"][0]["public_ip_addresses"],
            json!(["203.0.113.30"])
        );
        assert_eq!(
            payload["nat_gateways"][0]["subnet_external_ref"],
            "subnet-1"
        );
        assert_eq!(payload["nat_gateways"][0]["network_state"], "NORMAL");
        assert_eq!(
            payload["nat_gateways"][0]["public_ip_address_set"][0]["address_external_ref"],
            "eip-1"
        );
        assert_eq!(
            payload["network_acls"][0]["reported_subnet_external_refs"],
            json!(["subnet-1"])
        );
        let lb = &payload["load_balancers"][0];
        assert_eq!(lb["external_ref"], "lb-1");
        assert_eq!(lb["load_balancer_type"], "OPEN");
        assert_eq!(lb["load_balancer_vips"], json!(["203.0.113.40"]));
        assert_eq!(lb["vip_isp"], "BGP");
        assert_eq!(lb["resource_group_external_ref"], "0");
        assert_eq!(lb["security_group_external_refs"], json!(["sg-1"]));
        assert_eq!(lb["cloud_account"], "tencent:1300000000");

        for collection in [
            "network_interfaces",
            "vpc_peerings",
            "cloud_networks",
            "cloud_network_attachments",
            "security_groups",
            "nat_gateways",
            "network_acls",
            "load_balancers",
        ] {
            for (index, row) in payload[collection].as_array().unwrap().iter().enumerate() {
                assert_eq!(
                    row["cloud_account"], "tencent:1300000000",
                    "{collection}[{index}] 缺 cloud_account"
                );
            }
        }

        let type_states = &value["collect"]["coverage"]["type_states"];
        assert_eq!(type_states["host"]["state"], "complete");
        assert_eq!(type_states["network_interface"]["state"], "complete");
        assert_eq!(type_states["security_group"]["state"], "partial");
        assert_eq!(type_states["load_balancer"]["state"], "complete");
    }

    #[test]
    fn old_snapshot_does_not_emit_first_tier_keys() {
        let value = envelope_from_sink_line(&sink_line(&snapshot()), "DEV-X4", None).unwrap();
        for collection in [
            "network_interfaces",
            "vpc_peerings",
            "cloud_networks",
            "cloud_network_attachments",
            "security_groups",
            "nat_gateways",
            "network_acls",
            "load_balancers",
        ] {
            assert!(
                value["payload"].get(collection).is_none(),
                "旧快照不应凭空输出 {collection}"
            );
        }
    }

    #[test]
    fn producer_falls_back_to_source_code() {
        let line = json!({"schema": INVENTORY_SCHEMA, "body": snapshot()}).to_string();
        let value = envelope_from_sink_line(&line, "t", None).unwrap();
        assert_eq!(value["source"]["producer"], "tencent-cloud-prod");
    }

    #[test]
    fn first_tier_relation_arrays_preserve_missing_vs_empty() {
        let mut snapshot: Value = serde_json::from_str(&snapshot()).unwrap();
        snapshot["coverage"] = json!({
            "scope": "account",
            "complete": false,
            "account": "tencent:1300000000",
            "type_states": {
                "CLOUD_HOST": {"state": "complete"},
                "NETWORK_INTERFACE": {"state": "complete"},
                "CLOUD_NETWORK": {"state": "complete"},
                "NAT_GATEWAY": {"state": "complete"},
                "NETWORK_ACL": {"state": "complete"},
                "LOAD_BALANCER": {"state": "complete"}
            }
        });
        snapshot["assets"]["NETWORK_INTERFACE"] = json!([
            {
                "src_resource_id": "eni-missing",
                "resource_name": "eni-missing",
                "vpc_id": "vpc-1"
            },
            {
                "src_resource_id": "eni-empty",
                "resource_name": "eni-empty",
                "vpc_id": "vpc-1",
                "private_ips": [],
                "ipv6_addresses": [],
                "security_group_ids": []
            }
        ]);
        snapshot["assets"]["CLOUD_NETWORK"] = json!([{
            "src_resource_id": "ccn-1",
            "resource_name": "ccn-1",
            "account_id": "1300000000",
            "attachments": [
                {
                    "identity_key": "ccn-1:vpc:vpc-1",
                    "instance_type": "vpc",
                    "instance_id": "vpc-1"
                },
                {
                    "identity_key": "ccn-1:vpc:vpc-2",
                    "instance_type": "vpc",
                    "instance_id": "vpc-2",
                    "cidrs": []
                }
            ]
        }]);
        snapshot["assets"]["NAT_GATEWAY"] = json!([
            {
                "src_resource_id": "nat-missing",
                "resource_name": "nat-missing",
                "vpc_id": "vpc-1"
            },
            {
                "src_resource_id": "nat-empty",
                "resource_name": "nat-empty",
                "vpc_id": "vpc-1",
                "public_ip_addresses": [],
                "public_ip_address_set": [],
                "security_group_ids": []
            }
        ]);
        snapshot["assets"]["LOAD_BALANCER"] = json!([
            {
                "src_resource_id": "lb-missing",
                "resource_name": "lb-missing",
                "vpc_id": "vpc-1"
            },
            {
                "src_resource_id": "lb-empty",
                "resource_name": "lb-empty",
                "vpc_id": "vpc-1",
                "security_group_ids": [],
                "load_balancer_vips": []
            }
        ]);
        snapshot["assets"]["NETWORK_ACL"] = json!([
            {
                "src_resource_id": "acl-missing",
                "resource_name": "acl-missing",
                "vpc_id": "vpc-1"
            },
            {
                "src_resource_id": "acl-empty",
                "resource_name": "acl-empty",
                "vpc_id": "vpc-1",
                "subnet_ids": []
            }
        ]);

        let value =
            envelope_from_sink_line(&sink_line(&snapshot.to_string()), "DEV-X4", None).unwrap();
        let payload = &value["payload"];

        let enis = payload["network_interfaces"].as_array().unwrap();
        let eni_missing = &enis[0];
        let eni_empty = &enis[1];
        for field in [
            "private_ips",
            "ipv6_addresses",
            "security_group_external_refs",
        ] {
            assert!(eni_missing[field].is_null(), "{field}: {eni_missing}");
            assert_eq!(eni_empty[field], json!([]), "{field}: {eni_empty}");
        }

        let attachments = payload["cloud_network_attachments"].as_array().unwrap();
        assert!(attachments[0]["cidrs"].is_null(), "{}", attachments[0]);
        assert_eq!(attachments[1]["cidrs"], json!([]));

        let nats = payload["nat_gateways"].as_array().unwrap();
        for field in [
            "public_ip_addresses",
            "public_ip_address_set",
            "security_group_external_refs",
        ] {
            assert!(nats[0][field].is_null(), "{field}: {}", nats[0]);
            assert_eq!(nats[1][field], json!([]), "{field}: {}", nats[1]);
        }

        let lbs = payload["load_balancers"].as_array().unwrap();
        for field in ["security_group_external_refs", "load_balancer_vips"] {
            assert!(lbs[0][field].is_null(), "{field}: {}", lbs[0]);
            assert_eq!(lbs[1][field], json!([]), "{field}: {}", lbs[1]);
        }

        let acls = payload["network_acls"].as_array().unwrap();
        assert!(
            acls[0]["reported_subnet_external_refs"].is_null(),
            "{}",
            acls[0]
        );
        assert_eq!(acls[1]["reported_subnet_external_refs"], json!([]));
    }
}
