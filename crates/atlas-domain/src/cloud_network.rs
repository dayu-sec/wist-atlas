//! 云资产拓扑第一梯队：网络对象与关联关系（§3 / §5.3）。

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{AddressFamily, CloudTag, EnvironmentId, TenantId, ValidityWindow};

/// 对外规范资源类型（§2.2 命名规范）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceType {
    Host,
    NetworkDomain,
    NetworkSegment,
    PublicAddress,
    ElasticIp,
    NetworkInterface,
    VpcPeering,
    CloudNetwork,
    SecurityGroup,
    NatGateway,
    NetworkAcl,
    LoadBalancer,
    Unknown,
}

impl ResourceType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::NetworkDomain => "network_domain",
            Self::NetworkSegment => "network_segment",
            Self::PublicAddress => "public_address",
            Self::ElasticIp => "elastic_ip",
            Self::NetworkInterface => "network_interface",
            Self::VpcPeering => "vpc_peering",
            Self::CloudNetwork => "cloud_network",
            Self::SecurityGroup => "security_group",
            Self::NatGateway => "nat_gateway",
            Self::NetworkAcl => "network_acl",
            Self::LoadBalancer => "load_balancer",
            Self::Unknown => "unknown",
        }
    }
}

impl std::fmt::Display for ResourceType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for ResourceType {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim() {
            "host" => Ok(Self::Host),
            "network_domain" => Ok(Self::NetworkDomain),
            "network_segment" => Ok(Self::NetworkSegment),
            "public_address" => Ok(Self::PublicAddress),
            "elastic_ip" => Ok(Self::ElasticIp),
            "network_interface" => Ok(Self::NetworkInterface),
            "vpc_peering" => Ok(Self::VpcPeering),
            "cloud_network" => Ok(Self::CloudNetwork),
            "security_group" => Ok(Self::SecurityGroup),
            "nat_gateway" => Ok(Self::NatGateway),
            "network_acl" => Ok(Self::NetworkAcl),
            "load_balancer" => Ok(Self::LoadBalancer),
            _ => Ok(Self::Unknown),
        }
    }
}

/// 跨类型内部引用（命名规范 §3.5）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceRef {
    pub resource_type: ResourceType,
    pub resource_id: Uuid,
}

impl ResourceRef {
    pub fn new(resource_type: ResourceType, resource_id: Uuid) -> Self {
        Self {
            resource_type,
            resource_id,
        }
    }
}

/// 规则采集状态（§3.3）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulesState {
    pub state: RuleCollectionState,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub parts: BTreeMap<String, RuleCollectionState>,
}

impl Default for RulesState {
    fn default() -> Self {
        Self {
            state: RuleCollectionState::Unknown,
            parts: BTreeMap::new(),
        }
    }
}

impl RulesState {
    pub fn not_applicable() -> Self {
        Self {
            state: RuleCollectionState::NotApplicable,
            parts: BTreeMap::new(),
        }
    }

    pub fn not_collected() -> Self {
        Self {
            state: RuleCollectionState::NotCollected,
            parts: BTreeMap::new(),
        }
    }

    pub fn not_collected_with_parts(parts: &[&str]) -> Self {
        Self {
            state: RuleCollectionState::NotCollected,
            parts: parts
                .iter()
                .map(|part| ((*part).to_string(), RuleCollectionState::NotCollected))
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleCollectionState {
    NotApplicable,
    NotCollected,
    CollectedEmpty,
    Collected,
    Partial,
    Failed,
    PermissionDenied,
    Unknown,
}

impl RuleCollectionState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotApplicable => "not_applicable",
            Self::NotCollected => "not_collected",
            Self::CollectedEmpty => "collected_empty",
            Self::Collected => "collected",
            Self::Partial => "partial",
            Self::Failed => "failed",
            Self::PermissionDenied => "permission_denied",
            Self::Unknown => "unknown",
        }
    }
}

impl Default for RuleCollectionState {
    fn default() -> Self {
        Self::Unknown
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkInterfacePrivateIp {
    pub address: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_primary: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_ip_address: Option<String>,
    /// 对应弹性公网 IP / 公网地址的云侧资源 ID（腾讯 `AddressId`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_address_external_ref: Option<String>,
}

/// 弹性网卡（ENI）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkInterface {
    pub network_interface_id: Uuid,
    pub tenant_id: TenantId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<EnvironmentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_account: Option<String>,
    pub external_ref: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vpc_external_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_domain_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subnet_external_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_segment_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attached_instance_external_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attached_host_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mac_address: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_primary: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment_business: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_index: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attached_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_time: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<CloudTag>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub private_ips: Option<Vec<NetworkInterfacePrivateIp>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipv6_addresses: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub security_group_external_refs: Option<Vec<String>>,
    #[serde(default)]
    pub rules_state: RulesState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_system: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_tier: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub last_inventory_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub miss_count: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ingest_scope: Option<String>,
}

/// 对等连接。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VpcPeering {
    pub vpc_peering_id: Uuid,
    pub tenant_id: TenantId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<EnvironmentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_account: Option<String>,
    pub external_ref: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vpc_external_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vpc_account_external_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vpc_region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_vpc_external_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_account_external_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_domain_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_domain_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bandwidth_mbps: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charge_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qos_level: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_time: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<CloudTag>>,
    #[serde(default)]
    pub rules_state: RulesState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_system: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_tier: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub last_inventory_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub miss_count: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ingest_scope: Option<String>,
}

/// 云联网 CCN / CEN。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudNetwork {
    pub cloud_network_id: Uuid,
    pub tenant_id: TenantId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<EnvironmentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_account: Option<String>,
    pub external_ref: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_account_external_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bandwidth_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_count: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qos_level: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charge_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metering_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bandwidth_limit_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_table_count: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_time: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<CloudTag>>,
    #[serde(default)]
    pub rules_state: RulesState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_system: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_tier: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub last_inventory_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub miss_count: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ingest_scope: Option<String>,
}

/// 云联网关联实例（关系表行）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudNetworkAttachment {
    pub attachment_id: Uuid,
    pub tenant_id: TenantId,
    pub cloud_network_id: Uuid,
    /// 组合身份键 `{cloud_network_id}:{instance_type}:{instance_id}`。
    pub external_ref: String,
    pub instance_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported_instance_type: Option<String>,
    pub instance_external_ref: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_account_external_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attached_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_table_external_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cidrs: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_account_external_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_resource_type: Option<ResourceType>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_resource_id: Option<Uuid>,
    pub validity: ValidityWindow,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_system: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_tier: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub last_inventory_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub miss_count: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ingest_scope: Option<String>,
}

/// 安全组。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecurityGroup {
    pub security_group_id: Uuid,
    pub tenant_id: TenantId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<EnvironmentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_account: Option<String>,
    pub external_ref: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_group_external_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_time: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<CloudTag>>,
    #[serde(default)]
    pub rules_state: RulesState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_system: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_tier: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub last_inventory_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub miss_count: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ingest_scope: Option<String>,
}

/// 安全组绑定关系（时序）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecurityGroupBinding {
    pub binding_id: Uuid,
    pub tenant_id: TenantId,
    /// 关系稳定键（`{sg_ref}:{target_type}:{target_ref}`）。
    #[serde(default)]
    pub external_ref: String,
    pub security_group_id: Uuid,
    pub target_resource_type: ResourceType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_resource_id: Option<Uuid>,
    pub target_external_ref: String,
    pub observed_at: DateTime<Utc>,
    pub validity: ValidityWindow,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_system: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_tier: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_inventory_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub miss_count: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ingest_scope: Option<String>,
}

/// NAT 网关。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NatGateway {
    pub nat_gateway_id: Uuid,
    pub tenant_id: TenantId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<EnvironmentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_account: Option<String>,
    pub external_ref: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vpc_external_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_domain_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subnet_external_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nat_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bandwidth_mbps: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub internet_max_bandwidth_out: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_concurrent_connection: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_ip_addresses: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_ip_address_set: Option<Vec<NatGatewayPublicIp>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub security_group_external_refs: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_time: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<CloudTag>>,
    #[serde(default)]
    pub rules_state: RulesState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_system: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_tier: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub last_inventory_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub miss_count: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ingest_scope: Option<String>,
}

/// NAT 网关绑定的公网地址项（公网 IP + 云侧地址 ID）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NatGatewayPublicIp {
    pub address: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address_external_ref: Option<String>,
}

/// 负载均衡（CLB / SLB）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadBalancer {
    pub load_balancer_id: Uuid,
    pub tenant_id: TenantId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<EnvironmentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_account: Option<String>,
    pub external_ref: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vpc_external_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_domain_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subnet_external_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_balancer_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forward: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_time: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_group_external_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub security_group_external_refs: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_balancer_vips: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vip_isp: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charge_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_time: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<CloudTag>>,
    #[serde(default)]
    pub rules_state: RulesState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_system: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_tier: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub last_inventory_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub miss_count: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ingest_scope: Option<String>,
}

/// 网络 ACL。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkAcl {
    pub network_acl_id: Uuid,
    pub tenant_id: TenantId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<EnvironmentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_account: Option<String>,
    pub external_ref: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vpc_external_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_domain_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported_subnet_external_refs: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_time: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<CloudTag>>,
    #[serde(default)]
    pub rules_state: RulesState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_system: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_tier: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub last_inventory_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub miss_count: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ingest_scope: Option<String>,
}

/// 子网 ↔ ACL 关联（时序）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkAclAssociation {
    pub association_id: Uuid,
    pub tenant_id: TenantId,
    /// 关系稳定键（`{acl_ref}:{segment_id}`）。
    #[serde(default)]
    pub external_ref: String,
    pub network_acl_id: Uuid,
    pub network_segment_id: Uuid,
    pub validity: ValidityWindow,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_system: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_tier: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_inventory_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub miss_count: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ingest_scope: Option<String>,
}

/// 统一公网地址类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PublicAddressKind {
    Eip,
    WanIp,
    NatPublicIp,
    EniPublicIp,
    LoadBalancerVip,
    Unknown,
}

impl PublicAddressKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Eip => "eip",
            Self::WanIp => "wan_ip",
            Self::NatPublicIp => "nat_public_ip",
            Self::EniPublicIp => "eni_public_ip",
            Self::LoadBalancerVip => "load_balancer_vip",
            Self::Unknown => "unknown",
        }
    }
}

impl Default for PublicAddressKind {
    fn default() -> Self {
        Self::Unknown
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PublicAddressStatus {
    Bound,
    Unbound,
    Unknown,
}

impl PublicAddressStatus {
    pub fn from_reported(value: &str) -> Self {
        match value.trim().to_ascii_uppercase().as_str() {
            "BIND" | "BOUND" | "INUSE" | "IN_USE" | "ASSOCIATED" => Self::Bound,
            "UNBIND" | "UNBOUND" | "AVAILABLE" | "IDLE" => Self::Unbound,
            _ => Self::Unknown,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bound => "bound",
            Self::Unbound => "unbound",
            Self::Unknown => "unknown",
        }
    }
}

impl Default for PublicAddressStatus {
    fn default() -> Self {
        Self::Unknown
    }
}

/// 统一公网地址（EIP / WanIP / NAT / ENI）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicAddress {
    pub public_address_id: Uuid,
    pub tenant_id: TenantId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<EnvironmentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_account: Option<String>,
    pub identity_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_ref: Option<String>,
    pub address: String,
    pub address_family: AddressFamily,
    pub address_kind: PublicAddressKind,
    pub status: PublicAddressStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charge_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bandwidth_mbps: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<CloudTag>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_time: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_system: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_tier: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub last_inventory_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub miss_count: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ingest_scope: Option<String>,
}

/// 公网地址 → 目标绑定（时序）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicAddressBinding {
    pub binding_id: Uuid,
    pub tenant_id: TenantId,
    pub public_address_id: Uuid,
    pub target_resource_type: ResourceType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_resource_id: Option<Uuid>,
    pub target_external_ref: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_private_address: Option<String>,
    pub observed_at: DateTime<Utc>,
    pub validity: ValidityWindow,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_system: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_tier: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_inventory_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub miss_count: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ingest_scope: Option<String>,
}

/// 候选：弹性网卡。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkInterfaceCandidate {
    pub tenant_id: TenantId,
    pub environment_id: Option<EnvironmentId>,
    pub source_kind: crate::SourceKind,
    pub external_ref: Option<String>,
    pub name: Option<String>,
    pub cloud_account: Option<String>,
    pub vpc_external_ref: Option<String>,
    pub subnet_external_ref: Option<String>,
    pub attached_instance_external_ref: Option<String>,
    pub mac_address: Option<String>,
    pub is_primary: Option<bool>,
    pub status: Option<String>,
    pub network_state: Option<String>,
    pub region: Option<String>,
    pub region_name: Option<String>,
    pub zone: Option<String>,
    pub attachment_business: Option<String>,
    pub device_index: Option<i64>,
    pub attached_at: Option<DateTime<Utc>>,
    pub description: Option<String>,
    pub created_time: Option<DateTime<Utc>>,
    pub tags: Option<Vec<CloudTag>>,
    pub private_ips: Option<Vec<NetworkInterfacePrivateIp>>,
    pub ipv6_addresses: Option<Vec<String>>,
    pub security_group_external_refs: Option<Vec<String>>,
    pub rules_state: RulesState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VpcPeeringCandidate {
    pub tenant_id: TenantId,
    pub environment_id: Option<EnvironmentId>,
    pub source_kind: crate::SourceKind,
    pub external_ref: Option<String>,
    pub name: Option<String>,
    pub cloud_account: Option<String>,
    pub vpc_external_ref: Option<String>,
    pub vpc_account_external_id: Option<String>,
    pub vpc_region: Option<String>,
    pub peer_vpc_external_ref: Option<String>,
    pub peer_account_external_id: Option<String>,
    pub peer_region: Option<String>,
    pub status: Option<String>,
    pub bandwidth_mbps: Option<i64>,
    pub charge_type: Option<String>,
    pub qos_level: Option<String>,
    pub description: Option<String>,
    pub created_time: Option<DateTime<Utc>>,
    pub tags: Option<Vec<CloudTag>>,
    pub rules_state: RulesState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudNetworkCandidate {
    pub tenant_id: TenantId,
    pub environment_id: Option<EnvironmentId>,
    pub source_kind: crate::SourceKind,
    pub external_ref: Option<String>,
    pub name: Option<String>,
    pub cloud_account: Option<String>,
    pub owner_account_external_id: Option<String>,
    pub status: Option<String>,
    pub bandwidth_mode: Option<String>,
    pub route_mode: Option<String>,
    pub instance_count: Option<i64>,
    pub qos_level: Option<String>,
    pub charge_type: Option<String>,
    pub metering_type: Option<String>,
    pub bandwidth_limit_type: Option<String>,
    pub route_table_count: Option<i64>,
    pub description: Option<String>,
    pub created_time: Option<DateTime<Utc>>,
    pub tags: Option<Vec<CloudTag>>,
    pub rules_state: RulesState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudNetworkAttachmentCandidate {
    pub tenant_id: TenantId,
    pub environment_id: Option<EnvironmentId>,
    pub source_kind: crate::SourceKind,
    pub cloud_network_external_ref: Option<String>,
    pub external_ref: Option<String>,
    pub instance_type: String,
    pub reported_instance_type: Option<String>,
    pub instance_external_ref: String,
    pub instance_name: Option<String>,
    pub instance_region: Option<String>,
    pub instance_account_external_id: Option<String>,
    pub status: Option<String>,
    pub attached_at: Option<DateTime<Utc>>,
    pub route_table_external_ref: Option<String>,
    pub cidrs: Option<Vec<String>>,
    pub owner_account_external_id: Option<String>,
    pub cloud_account: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecurityGroupCandidate {
    pub tenant_id: TenantId,
    pub environment_id: Option<EnvironmentId>,
    pub source_kind: crate::SourceKind,
    pub external_ref: Option<String>,
    pub name: Option<String>,
    pub cloud_account: Option<String>,
    pub description: Option<String>,
    pub region: Option<String>,
    pub region_name: Option<String>,
    pub resource_group_external_ref: Option<String>,
    pub created_time: Option<DateTime<Utc>>,
    pub tags: Option<Vec<CloudTag>>,
    pub rules_state: RulesState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NatGatewayCandidate {
    pub tenant_id: TenantId,
    pub environment_id: Option<EnvironmentId>,
    pub source_kind: crate::SourceKind,
    pub external_ref: Option<String>,
    pub name: Option<String>,
    pub cloud_account: Option<String>,
    pub vpc_external_ref: Option<String>,
    pub subnet_external_ref: Option<String>,
    pub region: Option<String>,
    pub region_name: Option<String>,
    pub zone: Option<String>,
    pub nat_type: Option<String>,
    pub status: Option<String>,
    pub network_state: Option<String>,
    pub spec: Option<String>,
    pub bandwidth_mbps: Option<i64>,
    pub internet_max_bandwidth_out: Option<i64>,
    pub max_concurrent_connection: Option<i64>,
    pub public_ip_addresses: Option<Vec<String>>,
    pub public_ip_address_set: Option<Vec<NatGatewayPublicIp>>,
    pub security_group_external_refs: Option<Vec<String>>,
    pub description: Option<String>,
    pub created_time: Option<DateTime<Utc>>,
    pub tags: Option<Vec<CloudTag>>,
    pub rules_state: RulesState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkAclCandidate {
    pub tenant_id: TenantId,
    pub environment_id: Option<EnvironmentId>,
    pub source_kind: crate::SourceKind,
    pub external_ref: Option<String>,
    pub name: Option<String>,
    pub cloud_account: Option<String>,
    pub vpc_external_ref: Option<String>,
    pub region: Option<String>,
    pub region_name: Option<String>,
    pub reported_subnet_external_refs: Option<Vec<String>>,
    pub description: Option<String>,
    pub created_time: Option<DateTime<Utc>>,
    pub tags: Option<Vec<CloudTag>>,
    pub rules_state: RulesState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadBalancerCandidate {
    pub tenant_id: TenantId,
    pub environment_id: Option<EnvironmentId>,
    pub source_kind: crate::SourceKind,
    pub external_ref: Option<String>,
    pub name: Option<String>,
    pub cloud_account: Option<String>,
    pub vpc_external_ref: Option<String>,
    pub subnet_external_ref: Option<String>,
    pub region: Option<String>,
    pub region_name: Option<String>,
    pub zone: Option<String>,
    pub load_balancer_type: Option<String>,
    pub forward: Option<i64>,
    pub domain: Option<String>,
    pub status: Option<String>,
    pub status_time: Option<DateTime<Utc>>,
    pub resource_group_external_ref: Option<String>,
    pub security_group_external_refs: Option<Vec<String>>,
    pub load_balancer_vips: Option<Vec<String>>,
    pub vip_isp: Option<String>,
    pub charge_type: Option<String>,
    pub created_time: Option<DateTime<Utc>>,
    pub tags: Option<Vec<CloudTag>>,
    pub rules_state: RulesState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicAddressCandidate {
    pub tenant_id: TenantId,
    pub environment_id: Option<EnvironmentId>,
    pub source_kind: crate::SourceKind,
    pub identity_key: String,
    pub external_ref: Option<String>,
    pub address: String,
    pub address_kind: PublicAddressKind,
    pub reported_status: Option<String>,
    pub provider: Option<String>,
    pub charge_type: Option<String>,
    pub bandwidth_mbps: Option<i64>,
    pub region: Option<String>,
    pub zone: Option<String>,
    pub tags: Option<Vec<CloudTag>>,
    pub cloud_account: Option<String>,
    /// 绑定目标（未解析时 resource_id 为空，保留 external_ref）。
    pub target_resource_type: Option<ResourceType>,
    pub target_resource_id: Option<Uuid>,
    pub target_external_ref: Option<String>,
    pub target_private_address: Option<String>,
}
