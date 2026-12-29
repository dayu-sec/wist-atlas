//! 云资产拓扑第一梯队 V2 查询与拓扑接口（§5.7）。
//!
//! 所有字段统一 `snake_case`，分页采用 cursor 分页：
//! `{ "status": "ok", "data": { "items": [...], "next_cursor": "...|null" } }`。

use std::collections::{BTreeMap, BTreeSet};

use atlas_domain::{
    CloudNetwork, CloudNetworkAttachment, CloudNetworkAttachmentCandidate, HostNetAssoc,
    LoadBalancer, NatGateway, NetworkAcl, NetworkAclAssociation, NetworkDomain, NetworkInterface,
    NetworkSegment, PublicAddress, PublicAddressBinding, PublicAddressKind, ResourceType,
    RulesState, SecurityGroup, SecurityGroupBinding, TenantId, VpcPeering,
};
use atlas_storage::{
    AsyncCatalogStore, AsyncCloudNetworkStore, AsyncGovernanceStore, AsyncRuntimeStore,
    CloudDocPageQuery, CloudDocPredicate, CloudTable, Page,
};
use axum::{
    Json,
    extract::{FromRequestParts, Path as AxumPath, Query, State, rejection::QueryRejection},
    http::{StatusCode, request::Parts},
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::{HttpAppState, Resolved, json_error, tenant_error};
use crate::TopologyMonolith;
use crate::cli::parse_uuid_arg;

// ---------------------------------------------------------------------------
// 查询参数与 DTO
// ---------------------------------------------------------------------------

/// 严格解析查询参数：未知字段 / 类型错误统一返回 JSON 400。
pub(super) struct V2Query<T>(pub(super) T);

impl<T, S> FromRequestParts<S> for V2Query<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        match Query::<T>::from_request_parts(parts, state).await {
            Ok(Query(value)) => Ok(Self(value)),
            Err(rejection) => {
                let message = match rejection {
                    QueryRejection::FailedToDeserializeQueryString(err) => err.to_string(),
                    other => other.to_string(),
                };
                Err(json_error(
                    StatusCode::BAD_REQUEST,
                    format!("invalid query parameters: {message}"),
                ))
            }
        }
    }
}

/// IP 过滤集合的上限：单个 `private_ip` / `address` 参数最多接收这么多地址。
/// 归因侧（BFF）按这个上限分批，避免 GET URL 被无限拉长。
const MAX_IP_FILTER_ITEMS: usize = 200;

#[derive(Debug, Clone, Default, Deserialize, utoipa::IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub(super) struct V2ListQuery {
    pub(super) tenant: Option<String>,
    cloud_account: Option<String>,
    region: Option<String>,
    zone: Option<String>,
    status: Option<String>,
    src_resource_id: Option<String>,
    address_kind: Option<String>,
    /// 是否在列表中包含已退役（`stale_at` 非空）的资源；默认 false（仅列表参数）。
    include_deleted: Option<bool>,
    /// 列表不返回关系；传 `include_history` 会返回 400（仅详情接口支持）。
    include_history: Option<bool>,
    /// ENI 精确过滤：所属 VPC（`network_domain_id`，UUID）/ 所属子网（`network_segment_id`，UUID）/
    /// 挂载主机（`attached_host_id`，UUID）/ 私网地址（`private_ip`，单个 IP 或逗号分隔的 IP 集合，
    /// 集合内 OR、跨参数 AND，IP 文本等值）。
    network_domain_id: Option<String>,
    network_segment_id: Option<String>,
    attached_host_id: Option<String>,
    private_ip: Option<String>,
    subnet_external_ref: Option<String>,
    vpc_external_ref: Option<String>,
    /// 统一公网地址精确过滤（单个 IP 或逗号分隔的 IP 集合，IP 文本等值）。
    address: Option<String>,
    limit: Option<u32>,
    cursor: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, utoipa::IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub(super) struct V2DetailQuery {
    pub(super) tenant: Option<String>,
    /// 详情关系摘要是否包含已封口（`valid_to` 非空）的历史关系；仅 cloud-networks / security-groups / network-acls / public-addresses 支持。
    include_history: Option<bool>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
struct V2Envelope<T: Serialize> {
    #[schema(value_type = String)]
    status: &'static str,
    data: T,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
struct V2ListPage<T: Serialize> {
    items: Vec<T>,
    next_cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
struct V2Identity {
    /// 对外租户标识：与 `?tenant=` 入参同一 ID 空间（多客户 = 客户号；单库 = 租户 UUID）。
    tenant_id: String,
    /// Atlas 内部注册的租户 UUID（与对外的 `tenant_id` 区分开，避免同名异义）。
    atlas_tenant_id: Uuid,
    resource_id: Uuid,
    src_resource_id: String,
    #[schema(value_type = String)]
    resource_type: &'static str,
    resource_name: String,
    cloud_account: Option<String>,
    region: Option<String>,
    zone: Option<String>,
    status: Option<String>,
    first_seen_at: DateTime<Utc>,
    last_seen_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    deleted: bool,
    deleted_at: Option<DateTime<Utc>>,
    #[schema(value_type = Object)]
    rules_state: RulesState,
    // 需求 #7 公共身份字段的 DTO 兼容别名（不落库）。
    source_id: String,
    source_asset_id: String,
    asset_code: String,
    asset_name: String,
    #[schema(value_type = String)]
    asset_type: &'static str,
    cloud_vendor: Option<String>,
    cloud_account_id: Option<String>,
    asset_status: Option<String>,
    cloud_create_time: Option<DateTime<Utc>>,
    cloud_update_time: DateTime<Utc>,
}

/// 一次 V2 查询解析出的租户：内部存储过滤用 `id`，响应对外用 `external_id`。
#[derive(Debug, Clone)]
struct V2Tenant {
    id: TenantId,
    external_id: String,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
struct NetworkInterfaceV2 {
    #[serde(flatten)]
    identity: V2Identity,
    external_ref: String,
    vpc_external_ref: Option<String>,
    network_domain_id: Option<Uuid>,
    subnet_external_ref: Option<String>,
    network_segment_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    network_segment_name: Option<String>,
    attached_instance_external_ref: Option<String>,
    attached_host_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    attached_host_name: Option<String>,
    mac_address: Option<String>,
    is_primary: Option<bool>,
    network_state: Option<String>,
    attachment_business: Option<String>,
    device_index: Option<i64>,
    attached_at: Option<DateTime<Utc>>,
    region_name: Option<String>,
    description: Option<String>,
    created_time: Option<DateTime<Utc>>,
    #[schema(value_type = Option<Vec<Object>>)]
    tags: Option<Vec<atlas_domain::CloudTag>>,
    #[schema(value_type = Option<Vec<Object>>)]
    private_ips: Option<Vec<atlas_domain::NetworkInterfacePrivateIp>>,
    ipv6_addresses: Option<Vec<String>>,
    security_group_external_refs: Option<Vec<String>>,
    security_group_ids: Vec<Uuid>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    security_group_names: Vec<String>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
struct VpcPeeringV2 {
    #[serde(flatten)]
    identity: V2Identity,
    external_ref: String,
    vpc_external_ref: Option<String>,
    vpc_account_external_id: Option<String>,
    vpc_region: Option<String>,
    peer_vpc_external_ref: Option<String>,
    peer_account_external_id: Option<String>,
    peer_region: Option<String>,
    local_domain_id: Option<Uuid>,
    peer_domain_id: Option<Uuid>,
    bandwidth_mbps: Option<i64>,
    charge_type: Option<String>,
    qos_level: Option<String>,
    description: Option<String>,
    created_time: Option<DateTime<Utc>>,
    #[schema(value_type = Option<Vec<Object>>)]
    tags: Option<Vec<atlas_domain::CloudTag>>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
struct CloudNetworkAttachmentSummary {
    attachment_id: Uuid,
    external_ref: String,
    instance_type: String,
    instance_external_ref: String,
    instance_name: Option<String>,
    instance_region: Option<String>,
    instance_account_external_id: Option<String>,
    status: Option<String>,
    attached_at: Option<DateTime<Utc>>,
    cidrs: Option<Vec<String>>,
    owner_account_external_id: Option<String>,
    #[schema(value_type = Option<String>)]
    target_resource_type: Option<ResourceType>,
    target_resource_id: Option<Uuid>,
    valid_from: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    valid_to: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
struct CloudNetworkV2 {
    #[serde(flatten)]
    identity: V2Identity,
    external_ref: String,
    owner_account_external_id: Option<String>,
    bandwidth_mode: Option<String>,
    route_mode: Option<String>,
    instance_count: Option<i64>,
    qos_level: Option<String>,
    charge_type: Option<String>,
    metering_type: Option<String>,
    bandwidth_limit_type: Option<String>,
    route_table_count: Option<i64>,
    description: Option<String>,
    created_time: Option<DateTime<Utc>>,
    #[schema(value_type = Option<Vec<Object>>)]
    tags: Option<Vec<atlas_domain::CloudTag>>,
    attachments: Vec<CloudNetworkAttachmentSummary>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
struct SecurityGroupBindingSummary {
    binding_id: Uuid,
    #[schema(value_type = String)]
    target_resource_type: ResourceType,
    target_resource_id: Option<Uuid>,
    target_external_ref: String,
    observed_at: DateTime<Utc>,
    valid_from: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    valid_to: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
struct SecurityGroupV2 {
    #[serde(flatten)]
    identity: V2Identity,
    external_ref: String,
    description: Option<String>,
    region_name: Option<String>,
    resource_group_external_ref: Option<String>,
    created_time: Option<DateTime<Utc>>,
    #[schema(value_type = Option<Vec<Object>>)]
    tags: Option<Vec<atlas_domain::CloudTag>>,
    bindings: Vec<SecurityGroupBindingSummary>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
struct NatGatewayV2 {
    #[serde(flatten)]
    identity: V2Identity,
    external_ref: String,
    vpc_external_ref: Option<String>,
    network_domain_id: Option<Uuid>,
    subnet_external_ref: Option<String>,
    region_name: Option<String>,
    nat_type: Option<String>,
    network_state: Option<String>,
    spec: Option<String>,
    bandwidth_mbps: Option<i64>,
    internet_max_bandwidth_out: Option<i64>,
    max_concurrent_connection: Option<i64>,
    /// 规范公网地址集合（含 `address_external_ref`）；`public_ip_addresses` 仅作内部投影不对外输出。
    #[schema(value_type = Option<Vec<Object>>)]
    public_ip_address_set: Option<Vec<atlas_domain::NatGatewayPublicIp>>,
    security_group_external_refs: Option<Vec<String>>,
    description: Option<String>,
    created_time: Option<DateTime<Utc>>,
    #[schema(value_type = Option<Vec<Object>>)]
    tags: Option<Vec<atlas_domain::CloudTag>>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
struct LoadBalancerV2 {
    #[serde(flatten)]
    identity: V2Identity,
    external_ref: String,
    vpc_external_ref: Option<String>,
    network_domain_id: Option<Uuid>,
    subnet_external_ref: Option<String>,
    region_name: Option<String>,
    load_balancer_type: Option<String>,
    forward: Option<i64>,
    domain: Option<String>,
    status_time: Option<DateTime<Utc>>,
    resource_group_external_ref: Option<String>,
    security_group_external_refs: Option<Vec<String>>,
    load_balancer_vips: Option<Vec<String>>,
    vip_isp: Option<String>,
    charge_type: Option<String>,
    created_time: Option<DateTime<Utc>>,
    #[schema(value_type = Option<Vec<Object>>)]
    tags: Option<Vec<atlas_domain::CloudTag>>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
struct SegmentSummary {
    network_segment_id: Uuid,
    external_ref: Option<String>,
    name: String,
    cidr: Option<String>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
struct NetworkAclAssociationSummary {
    association_id: Uuid,
    network_segment_id: Uuid,
    segment: Option<SegmentSummary>,
    valid_from: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    valid_to: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
struct NetworkAclV2 {
    #[serde(flatten)]
    identity: V2Identity,
    external_ref: String,
    vpc_external_ref: Option<String>,
    network_domain_id: Option<Uuid>,
    region_name: Option<String>,
    reported_subnet_external_refs: Option<Vec<String>>,
    description: Option<String>,
    created_time: Option<DateTime<Utc>>,
    #[schema(value_type = Option<Vec<Object>>)]
    tags: Option<Vec<atlas_domain::CloudTag>>,
    associations: Vec<NetworkAclAssociationSummary>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
struct PublicAddressBindingSummary {
    binding_id: Uuid,
    #[schema(value_type = String)]
    target_resource_type: ResourceType,
    target_resource_id: Option<Uuid>,
    target_external_ref: String,
    target_private_address: Option<String>,
    observed_at: DateTime<Utc>,
    valid_from: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    valid_to: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
struct PublicAddressV2 {
    #[serde(flatten)]
    identity: V2Identity,
    identity_key: String,
    external_ref: Option<String>,
    address: String,
    #[schema(value_type = String)]
    address_kind: &'static str,
    #[schema(value_type = String)]
    address_family: &'static str,
    reported_status: Option<String>,
    provider: Option<String>,
    charge_type: Option<String>,
    bandwidth_mbps: Option<i64>,
    created_time: Option<DateTime<Utc>>,
    #[schema(value_type = Option<Vec<Object>>)]
    tags: Option<Vec<atlas_domain::CloudTag>>,
    binding: Option<PublicAddressBindingSummary>,
}

// 列表摘要 DTO：只含公共身份块与关键属性，不加载/返回关系与长数组；
// 完整对象与关系摘要通过详情接口获取。

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
struct NetworkInterfaceSummaryV2 {
    #[serde(flatten)]
    identity: V2Identity,
    external_ref: String,
    vpc_external_ref: Option<String>,
    network_domain_id: Option<Uuid>,
    subnet_external_ref: Option<String>,
    network_segment_id: Option<Uuid>,
    attached_host_id: Option<Uuid>,
    mac_address: Option<String>,
    is_primary: Option<bool>,
    network_state: Option<String>,
    region_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
struct VpcPeeringSummaryV2 {
    #[serde(flatten)]
    identity: V2Identity,
    external_ref: String,
    vpc_external_ref: Option<String>,
    vpc_region: Option<String>,
    peer_vpc_external_ref: Option<String>,
    peer_region: Option<String>,
    bandwidth_mbps: Option<i64>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
struct CloudNetworkSummaryV2 {
    #[serde(flatten)]
    identity: V2Identity,
    external_ref: String,
    owner_account_external_id: Option<String>,
    bandwidth_mode: Option<String>,
    route_mode: Option<String>,
    instance_count: Option<i64>,
    qos_level: Option<String>,
    charge_type: Option<String>,
    metering_type: Option<String>,
    bandwidth_limit_type: Option<String>,
    route_table_count: Option<i64>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
struct SecurityGroupSummaryV2 {
    #[serde(flatten)]
    identity: V2Identity,
    external_ref: String,
    description: Option<String>,
    region_name: Option<String>,
    resource_group_external_ref: Option<String>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
struct NatGatewaySummaryV2 {
    #[serde(flatten)]
    identity: V2Identity,
    external_ref: String,
    vpc_external_ref: Option<String>,
    network_domain_id: Option<Uuid>,
    subnet_external_ref: Option<String>,
    region_name: Option<String>,
    nat_type: Option<String>,
    network_state: Option<String>,
    spec: Option<String>,
    bandwidth_mbps: Option<i64>,
    internet_max_bandwidth_out: Option<i64>,
    max_concurrent_connection: Option<i64>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
struct LoadBalancerSummaryV2 {
    #[serde(flatten)]
    identity: V2Identity,
    external_ref: String,
    vpc_external_ref: Option<String>,
    network_domain_id: Option<Uuid>,
    subnet_external_ref: Option<String>,
    region_name: Option<String>,
    load_balancer_type: Option<String>,
    forward: Option<i64>,
    domain: Option<String>,
    status_time: Option<DateTime<Utc>>,
    vip_isp: Option<String>,
    charge_type: Option<String>,
    load_balancer_vips: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
struct NetworkAclSummaryV2 {
    #[serde(flatten)]
    identity: V2Identity,
    external_ref: String,
    vpc_external_ref: Option<String>,
    network_domain_id: Option<Uuid>,
    region_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
struct PublicAddressSummaryV2 {
    #[serde(flatten)]
    identity: V2Identity,
    identity_key: String,
    external_ref: Option<String>,
    address: String,
    #[schema(value_type = String)]
    address_kind: &'static str,
    #[schema(value_type = String)]
    address_family: &'static str,
    reported_status: Option<String>,
    provider: Option<String>,
    charge_type: Option<String>,
    bandwidth_mbps: Option<i64>,
}

// ---------------------------------------------------------------------------
// 文档读取与过滤
// ---------------------------------------------------------------------------

fn cloud_vendor_of(account: Option<&str>) -> Option<String> {
    let prefix = account?.split(':').next()?.trim();
    if prefix.is_empty() {
        return None;
    }
    match prefix.to_ascii_lowercase().as_str() {
        "tencent" | "tencent_cloud" | "qcloud" => Some("TENCENT_CLOUD".to_string()),
        "aliyun" | "ali" | "alibaba" => Some("ALIYUN".to_string()),
        other => Some(other.to_ascii_uppercase()),
    }
}

fn cloud_account_id_of(account: Option<&str>) -> Option<String> {
    let account = account?.trim();
    if account.is_empty() {
        return None;
    }
    Some(
        account
            .split_once(':')
            .map(|(_, id)| id)
            .unwrap_or(account)
            .to_string(),
    )
}

fn asset_type_code_of(resource_type: &str) -> &'static str {
    match resource_type {
        "vpc_peering" => "VPC_PEERING",
        "cloud_network" => "CCN",
        "network_interface" => "ENI",
        "nat_gateway" => "NAT",
        "load_balancer" => "CLB",
        "network_acl" => "ACL",
        "security_group" => "SECURITY_GROUP",
        "public_address" => "PUBLIC_ADDRESS",
        _ => "UNKNOWN",
    }
}

trait V2Doc: DeserializeOwned {
    fn atlas_tenant_id(&self) -> Uuid;
    fn resource_id(&self) -> Uuid;
    fn resource_type(&self) -> &'static str;
    fn src_resource_id(&self) -> String;
    fn resource_name(&self) -> String;
    fn cloud_account(&self) -> Option<&str>;
    fn region(&self) -> Option<&str>;
    fn zone(&self) -> Option<&str>;
    fn status_value(&self) -> Option<String>;
    fn created_at(&self) -> DateTime<Utc>;
    fn cloud_create_time(&self) -> Option<DateTime<Utc>> {
        None
    }
    fn last_inventory_at(&self) -> DateTime<Utc>;
    fn updated_at(&self) -> DateTime<Utc>;
    fn stale_at(&self) -> Option<DateTime<Utc>>;
    fn rules_state(&self) -> RulesState;
    fn asset_type_code(&self) -> &'static str {
        asset_type_code_of(self.resource_type())
    }

    fn identity(&self, tenant_id: &str) -> V2Identity {
        let resource_id = self.resource_id();
        let src_resource_id = self.src_resource_id();
        let resource_name = self.resource_name();
        let cloud_account = self.cloud_account();
        let status = self.status_value();
        V2Identity {
            tenant_id: tenant_id.to_string(),
            atlas_tenant_id: self.atlas_tenant_id(),
            resource_id,
            src_resource_id: src_resource_id.clone(),
            resource_type: self.resource_type(),
            resource_name: resource_name.clone(),
            cloud_account: cloud_account.map(str::to_string),
            region: self.region().map(str::to_string),
            zone: self.zone().map(str::to_string),
            status: status.clone(),
            first_seen_at: self.created_at(),
            last_seen_at: self.last_inventory_at(),
            updated_at: self.updated_at(),
            deleted: self.stale_at().is_some(),
            deleted_at: self.stale_at(),
            rules_state: self.rules_state(),
            source_id: resource_id.to_string(),
            source_asset_id: src_resource_id.clone(),
            asset_code: src_resource_id,
            asset_name: resource_name,
            asset_type: self.asset_type_code(),
            cloud_vendor: cloud_vendor_of(cloud_account),
            cloud_account_id: cloud_account_id_of(cloud_account),
            asset_status: status,
            cloud_create_time: self.cloud_create_time(),
            cloud_update_time: self.updated_at(),
        }
    }
}

macro_rules! impl_v2_doc {
    (
        $ty:ty,
        $id:ident,
        $resource_type:literal,
        $name:ident,
        $region:ident,
        $zone:ident,
        $status:expr
    ) => {
        impl V2Doc for $ty {
            fn atlas_tenant_id(&self) -> Uuid {
                self.tenant_id.0
            }
            fn resource_id(&self) -> Uuid {
                self.$id
            }
            fn resource_type(&self) -> &'static str {
                $resource_type
            }
            fn src_resource_id(&self) -> String {
                self.external_ref.clone()
            }
            fn resource_name(&self) -> String {
                self.$name.clone()
            }
            fn cloud_account(&self) -> Option<&str> {
                self.cloud_account.as_deref()
            }
            fn region(&self) -> Option<&str> {
                self.$region.as_deref()
            }
            fn zone(&self) -> Option<&str> {
                self.$zone.as_deref()
            }
            fn status_value(&self) -> Option<String> {
                $status(self)
            }
            fn created_at(&self) -> DateTime<Utc> {
                self.created_at
            }
            fn cloud_create_time(&self) -> Option<DateTime<Utc>> {
                self.created_time
            }
            fn last_inventory_at(&self) -> DateTime<Utc> {
                self.last_inventory_at
            }
            fn updated_at(&self) -> DateTime<Utc> {
                self.updated_at
            }
            fn stale_at(&self) -> Option<DateTime<Utc>> {
                self.stale_at
            }
            fn rules_state(&self) -> RulesState {
                self.rules_state.clone()
            }
        }
    };
}

impl_v2_doc!(
    NetworkInterface,
    network_interface_id,
    "network_interface",
    name,
    region,
    zone,
    |doc: &NetworkInterface| doc.status.clone()
);
impl_v2_doc!(
    NatGateway,
    nat_gateway_id,
    "nat_gateway",
    name,
    region,
    zone,
    |doc: &NatGateway| doc.status.clone()
);
impl_v2_doc!(
    LoadBalancer,
    load_balancer_id,
    "load_balancer",
    name,
    region,
    zone,
    |doc: &LoadBalancer| doc.status.clone()
);

impl V2Doc for VpcPeering {
    fn atlas_tenant_id(&self) -> Uuid {
        self.tenant_id.0
    }
    fn resource_id(&self) -> Uuid {
        self.vpc_peering_id
    }
    fn resource_type(&self) -> &'static str {
        "vpc_peering"
    }
    fn src_resource_id(&self) -> String {
        self.external_ref.clone()
    }
    fn resource_name(&self) -> String {
        self.name.clone()
    }
    fn cloud_account(&self) -> Option<&str> {
        self.cloud_account.as_deref()
    }
    fn region(&self) -> Option<&str> {
        self.vpc_region.as_deref()
    }
    fn zone(&self) -> Option<&str> {
        None
    }
    fn status_value(&self) -> Option<String> {
        self.status.clone()
    }
    fn created_at(&self) -> DateTime<Utc> {
        self.created_at
    }
    fn cloud_create_time(&self) -> Option<DateTime<Utc>> {
        self.created_time
    }
    fn last_inventory_at(&self) -> DateTime<Utc> {
        self.last_inventory_at
    }
    fn updated_at(&self) -> DateTime<Utc> {
        self.updated_at
    }
    fn stale_at(&self) -> Option<DateTime<Utc>> {
        self.stale_at
    }
    fn rules_state(&self) -> RulesState {
        self.rules_state.clone()
    }
}

impl V2Doc for CloudNetwork {
    fn atlas_tenant_id(&self) -> Uuid {
        self.tenant_id.0
    }
    fn resource_id(&self) -> Uuid {
        self.cloud_network_id
    }
    fn resource_type(&self) -> &'static str {
        "cloud_network"
    }
    fn src_resource_id(&self) -> String {
        self.external_ref.clone()
    }
    fn resource_name(&self) -> String {
        self.name.clone()
    }
    fn cloud_account(&self) -> Option<&str> {
        self.cloud_account.as_deref()
    }
    fn region(&self) -> Option<&str> {
        // CloudNetwork（云联网）是全局资源，没有地域归属。
        None
    }
    fn zone(&self) -> Option<&str> {
        None
    }
    fn status_value(&self) -> Option<String> {
        self.status.clone()
    }
    fn created_at(&self) -> DateTime<Utc> {
        self.created_at
    }
    fn cloud_create_time(&self) -> Option<DateTime<Utc>> {
        self.created_time
    }
    fn last_inventory_at(&self) -> DateTime<Utc> {
        self.last_inventory_at
    }
    fn updated_at(&self) -> DateTime<Utc> {
        self.updated_at
    }
    fn stale_at(&self) -> Option<DateTime<Utc>> {
        self.stale_at
    }
    fn rules_state(&self) -> RulesState {
        self.rules_state.clone()
    }
}

impl V2Doc for SecurityGroup {
    fn atlas_tenant_id(&self) -> Uuid {
        self.tenant_id.0
    }
    fn resource_id(&self) -> Uuid {
        self.security_group_id
    }
    fn resource_type(&self) -> &'static str {
        "security_group"
    }
    fn src_resource_id(&self) -> String {
        self.external_ref.clone()
    }
    fn resource_name(&self) -> String {
        self.name.clone()
    }
    fn cloud_account(&self) -> Option<&str> {
        self.cloud_account.as_deref()
    }
    fn region(&self) -> Option<&str> {
        self.region.as_deref()
    }
    fn zone(&self) -> Option<&str> {
        None
    }
    fn status_value(&self) -> Option<String> {
        None
    }
    fn created_at(&self) -> DateTime<Utc> {
        self.created_at
    }
    fn cloud_create_time(&self) -> Option<DateTime<Utc>> {
        self.created_time
    }
    fn last_inventory_at(&self) -> DateTime<Utc> {
        self.last_inventory_at
    }
    fn updated_at(&self) -> DateTime<Utc> {
        self.updated_at
    }
    fn stale_at(&self) -> Option<DateTime<Utc>> {
        self.stale_at
    }
    fn rules_state(&self) -> RulesState {
        self.rules_state.clone()
    }
}

impl V2Doc for NetworkAcl {
    fn atlas_tenant_id(&self) -> Uuid {
        self.tenant_id.0
    }
    fn resource_id(&self) -> Uuid {
        self.network_acl_id
    }
    fn resource_type(&self) -> &'static str {
        "network_acl"
    }
    fn src_resource_id(&self) -> String {
        self.external_ref.clone()
    }
    fn resource_name(&self) -> String {
        self.name.clone()
    }
    fn cloud_account(&self) -> Option<&str> {
        self.cloud_account.as_deref()
    }
    fn region(&self) -> Option<&str> {
        self.region.as_deref()
    }
    fn zone(&self) -> Option<&str> {
        None
    }
    fn status_value(&self) -> Option<String> {
        None
    }
    fn created_at(&self) -> DateTime<Utc> {
        self.created_at
    }
    fn cloud_create_time(&self) -> Option<DateTime<Utc>> {
        self.created_time
    }
    fn last_inventory_at(&self) -> DateTime<Utc> {
        self.last_inventory_at
    }
    fn updated_at(&self) -> DateTime<Utc> {
        self.updated_at
    }
    fn stale_at(&self) -> Option<DateTime<Utc>> {
        self.stale_at
    }
    fn rules_state(&self) -> RulesState {
        self.rules_state.clone()
    }
}

impl V2Doc for PublicAddress {
    fn atlas_tenant_id(&self) -> Uuid {
        self.tenant_id.0
    }
    fn resource_id(&self) -> Uuid {
        self.public_address_id
    }
    fn resource_type(&self) -> &'static str {
        "public_address"
    }
    fn asset_type_code(&self) -> &'static str {
        match self.address_kind {
            PublicAddressKind::Eip => "EIP",
            PublicAddressKind::WanIp => "WANIP",
            PublicAddressKind::NatPublicIp => "NAT_PUBLIC_IP",
            PublicAddressKind::EniPublicIp => "ENI_PUBLIC_IP",
            PublicAddressKind::LoadBalancerVip => "LOAD_BALANCER_VIP",
            PublicAddressKind::Unknown => "PUBLIC_ADDRESS",
        }
    }
    fn src_resource_id(&self) -> String {
        self.external_ref
            .clone()
            .unwrap_or_else(|| self.identity_key.clone())
    }
    fn resource_name(&self) -> String {
        self.address.clone()
    }
    fn cloud_account(&self) -> Option<&str> {
        self.cloud_account.as_deref()
    }
    fn region(&self) -> Option<&str> {
        self.region.as_deref()
    }
    fn zone(&self) -> Option<&str> {
        self.zone.as_deref()
    }
    fn status_value(&self) -> Option<String> {
        Some(self.status.as_str().to_string())
    }
    fn created_at(&self) -> DateTime<Utc> {
        self.created_at
    }
    fn cloud_create_time(&self) -> Option<DateTime<Utc>> {
        self.created_time
    }
    fn last_inventory_at(&self) -> DateTime<Utc> {
        self.last_inventory_at
    }
    fn updated_at(&self) -> DateTime<Utc> {
        self.updated_at
    }
    fn stale_at(&self) -> Option<DateTime<Utc>> {
        self.stale_at
    }
    fn rules_state(&self) -> RulesState {
        RulesState::not_applicable()
    }
}

async fn load_docs<T: DeserializeOwned, S: AsyncCloudNetworkStore>(
    store: &S,
    table: CloudTable,
    tenant: TenantId,
) -> Result<Vec<T>, Response> {
    let raw = AsyncCloudNetworkStore::list_cloud_documents(store, table, tenant)
        .await
        .map_err(|err| json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
    raw.into_iter()
        .map(|text| {
            serde_json::from_str::<T>(&text)
                .map_err(|err| json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))
        })
        .collect()
}

async fn get_doc<T: DeserializeOwned, S: AsyncCloudNetworkStore>(
    store: &S,
    table: CloudTable,
    tenant: TenantId,
    id: Uuid,
) -> Result<Option<T>, Response> {
    let raw = AsyncCloudNetworkStore::get_cloud_document(store, table, tenant, id)
        .await
        .map_err(|err| json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
    raw.map(|text| {
        serde_json::from_str::<T>(&text)
            .map_err(|err| json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))
    })
    .transpose()
}

/// 可选 UUID 过滤参数：出现空串或非法 UUID 都是 400，不静默当成「未过滤」。
fn parse_uuid_filter(name: &str, raw: Option<&str>) -> Result<Option<Uuid>, Response> {
    let Some(value) = raw else {
        return Ok(None);
    };
    let value = value.trim();
    if value.is_empty() {
        return Err(json_error(
            StatusCode::BAD_REQUEST,
            format!("{name} must not be empty"),
        ));
    }
    Uuid::parse_str(value)
        .map(Some)
        .map_err(|_| json_error(StatusCode::BAD_REQUEST, format!("{name} must be a UUID")))
}

/// 可选 IP 文本过滤参数：单个 IP 或逗号分隔的 IP 集合。
///
/// 只校验形状、保留原始文本做等值比较（不改写 IPv6 / 前导零）；集合内 OR，跨参数 AND。
fn parse_ip_filter(name: &str, raw: Option<&str>) -> Result<Option<BTreeSet<String>>, Response> {
    let Some(value) = raw else {
        return Ok(None);
    };
    if value.is_empty() {
        return Err(json_error(
            StatusCode::BAD_REQUEST,
            format!("{name} must not be empty"),
        ));
    }
    let mut values = BTreeSet::new();
    for token in value.split(',') {
        if token.is_empty() {
            return Err(json_error(
                StatusCode::BAD_REQUEST,
                format!("{name} must not contain empty addresses"),
            ));
        }
        if token.parse::<std::net::IpAddr>().is_err() {
            return Err(json_error(
                StatusCode::BAD_REQUEST,
                format!("{name} must contain only valid IP addresses"),
            ));
        }
        values.insert(token.to_string());
    }
    if values.len() > MAX_IP_FILTER_ITEMS {
        return Err(json_error(
            StatusCode::BAD_REQUEST,
            format!("{name} accepts at most {MAX_IP_FILTER_ITEMS} addresses"),
        ));
    }
    Ok(Some(values))
}

/// 可选字符串精确过滤：出现空串是 400；值本身原样比较。
fn parse_text_filter(name: &str, raw: Option<&str>) -> Result<Option<String>, Response> {
    match raw {
        None => Ok(None),
        Some("") => Err(json_error(
            StatusCode::BAD_REQUEST,
            format!("{name} must not be empty"),
        )),
        Some(value) => Ok(Some(value.to_string())),
    }
}

/// 把已校验的查询参数翻译为存储层下推谓词。
fn v2_page_predicates(
    kind: V2Kind,
    query: &V2ListQuery,
) -> Result<Vec<CloudDocPredicate>, Response> {
    let mut predicates = Vec::new();
    if let Some(account) = query.cloud_account.as_deref() {
        predicates.push(CloudDocPredicate::JsonTextEq {
            field: "cloud_account",
            value: account.to_string(),
        });
    }
    if let Some(region) = query.region.as_deref() {
        let field = match kind {
            V2Kind::VpcPeering => "vpc_region",
            _ => "region",
        };
        predicates.push(CloudDocPredicate::JsonTextEq {
            field,
            value: region.to_string(),
        });
    }
    if let Some(zone) = query.zone.as_deref() {
        predicates.push(CloudDocPredicate::JsonTextEq {
            field: "zone",
            value: zone.to_string(),
        });
    }
    if let Some(status) = query.status.as_deref() {
        predicates.push(CloudDocPredicate::JsonTextEq {
            field: "status",
            value: status.to_string(),
        });
    }
    if let Some(src) = query.src_resource_id.as_deref() {
        match kind {
            V2Kind::PublicAddress => {
                predicates.push(CloudDocPredicate::JsonTextEqOr {
                    fields: &["external_ref", "identity_key"],
                    value: src.to_string(),
                });
            }
            _ => {
                predicates.push(CloudDocPredicate::JsonTextEq {
                    field: "external_ref",
                    value: src.to_string(),
                });
            }
        }
    }
    match kind {
        V2Kind::NetworkInterface => {
            if let Some(id) =
                parse_uuid_filter("network_domain_id", query.network_domain_id.as_deref())?
            {
                predicates.push(CloudDocPredicate::JsonTextEq {
                    field: "network_domain_id",
                    value: id.to_string(),
                });
            }
            if let Some(id) =
                parse_uuid_filter("network_segment_id", query.network_segment_id.as_deref())?
            {
                predicates.push(CloudDocPredicate::JsonTextEq {
                    field: "network_segment_id",
                    value: id.to_string(),
                });
            }
            if let Some(id) =
                parse_uuid_filter("attached_host_id", query.attached_host_id.as_deref())?
            {
                predicates.push(CloudDocPredicate::JsonTextEq {
                    field: "attached_host_id",
                    value: id.to_string(),
                });
            }
            if let Some(ips) = parse_ip_filter("private_ip", query.private_ip.as_deref())? {
                predicates.push(CloudDocPredicate::JsonArrayElemTextAny {
                    array_field: "private_ips",
                    elem_field: "address",
                    values: ips.into_iter().collect(),
                });
            }
            if let Some(reference) =
                parse_text_filter("subnet_external_ref", query.subnet_external_ref.as_deref())?
            {
                predicates.push(CloudDocPredicate::JsonTextEq {
                    field: "subnet_external_ref",
                    value: reference,
                });
            }
            if let Some(reference) =
                parse_text_filter("vpc_external_ref", query.vpc_external_ref.as_deref())?
            {
                predicates.push(CloudDocPredicate::JsonTextEq {
                    field: "vpc_external_ref",
                    value: reference,
                });
            }
        }
        V2Kind::PublicAddress => {
            if let Some(kind) = query.address_kind.as_deref() {
                predicates.push(CloudDocPredicate::JsonTextEq {
                    field: "address_kind",
                    value: kind.to_string(),
                });
            }
            if let Some(addresses) = parse_ip_filter("address", query.address.as_deref())? {
                predicates.push(CloudDocPredicate::JsonTextAny {
                    field: "address",
                    values: addresses.into_iter().collect(),
                });
            }
        }
        _ => {}
    }
    Ok(predicates)
}

async fn load_docs_page<T, S>(
    store: &S,
    table: CloudTable,
    tenant: TenantId,
    kind: V2Kind,
    query: &V2ListQuery,
) -> Result<(Vec<T>, Option<String>), Response>
where
    T: V2Doc,
    S: AsyncCloudNetworkStore,
{
    let predicates = v2_page_predicates(kind, query)?;
    let page_query = CloudDocPageQuery {
        include_deleted: query.include_deleted.unwrap_or(false),
        after: query
            .cursor
            .as_deref()
            .and_then(|value| Uuid::parse_str(value.trim()).ok()),
        limit: query.limit.unwrap_or(50) as usize,
        predicates,
    };
    let page = AsyncCloudNetworkStore::list_cloud_documents_page(store, table, tenant, &page_query)
        .await
        .map_err(|err| json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
    let docs: Vec<T> = page
        .docs
        .into_iter()
        .map(|text| {
            serde_json::from_str::<T>(&text)
                .map_err(|err| json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))
        })
        .collect::<Result<Vec<T>, Response>>()?;
    let next_cursor = if page.has_more {
        docs.last().map(|doc| doc.resource_id().to_string())
    } else {
        None
    };
    Ok((docs, next_cursor))
}

fn ok_page<T: Serialize>(items: Vec<T>, next_cursor: Option<String>) -> Response {
    (
        StatusCode::OK,
        Json(V2Envelope {
            status: "ok",
            data: V2ListPage { items, next_cursor },
        }),
    )
        .into_response()
}

fn ok_item<T: Serialize>(item: T) -> Response {
    (
        StatusCode::OK,
        Json(V2Envelope {
            status: "ok",
            data: item,
        }),
    )
        .into_response()
}

fn empty_page() -> Response {
    ok_page(Vec::<serde_json::Value>::new(), None)
}

async fn resolve_v2_tenant<S>(
    _store: &S,
    resolved: &Resolved,
    raw: Option<&str>,
) -> Result<Option<V2Tenant>, Response>
where
    S: AsyncCatalogStore,
{
    // 多客户/cell 部署已由 `state.resolve` 选择并校验租户。
    if let Some(tenant) = resolved.tenant {
        let external_id = resolved
            .tenant_ref
            .clone()
            .unwrap_or_else(|| tenant.0.to_string());
        return Ok(Some(V2Tenant {
            id: tenant,
            external_id,
        }));
    }
    // 单库模式：V2 必须显式给出 tenant，禁止回退到“第一台主机的租户”。
    let Some(raw) = raw else {
        return Err(json_error(
            StatusCode::BAD_REQUEST,
            "tenant is required for v2 asset queries".to_string(),
        ));
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(json_error(
            StatusCode::BAD_REQUEST,
            "tenant must not be empty".to_string(),
        ));
    }
    let id = Uuid::parse_str(trimmed)
        .map(TenantId)
        .map_err(|_| json_error(StatusCode::BAD_REQUEST, "tenant must be a UUID".to_string()))?;
    Ok(Some(V2Tenant {
        id,
        external_id: trimmed.to_string(),
    }))
}

async fn load_all_segments<S: AsyncCatalogStore>(
    store: &S,
    tenant: TenantId,
) -> Result<Vec<NetworkSegment>, Response> {
    let mut all = Vec::new();
    let mut offset = 0u32;
    loop {
        let batch =
            AsyncCatalogStore::list_network_segments(store, tenant, Page { limit: 500, offset })
                .await
                .map_err(|err| json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
        let len = batch.len();
        all.extend(batch);
        if len < 500 {
            break;
        }
        offset += 500;
    }
    Ok(all)
}

async fn load_all_hosts<S: AsyncCatalogStore>(
    store: &S,
    tenant: TenantId,
) -> Result<Vec<atlas_domain::HostInventory>, Response> {
    let mut all = Vec::new();
    let mut offset = 0u32;
    loop {
        let batch = AsyncCatalogStore::list_hosts(store, tenant, Page { limit: 500, offset })
            .await
            .map_err(|err| json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
        let len = batch.len();
        all.extend(batch);
        if len < 500 {
            break;
        }
        offset += 500;
    }
    Ok(all)
}

// ---------------------------------------------------------------------------
// 列表 / 详情：每个对象类型各一组
// ---------------------------------------------------------------------------

fn open_sg_bindings(
    bindings: &[SecurityGroupBinding],
) -> BTreeMap<(ResourceType, Uuid), Vec<Uuid>> {
    let mut map: BTreeMap<(ResourceType, Uuid), Vec<Uuid>> = BTreeMap::new();
    for binding in bindings {
        if binding.validity.valid_to.is_some() {
            continue;
        }
        if let Some(target_id) = binding.target_resource_id {
            map.entry((binding.target_resource_type, target_id))
                .or_default()
                .push(binding.security_group_id);
        }
    }
    map
}

fn network_interface_dto(
    tenant_ref: &str,
    doc: NetworkInterface,
    sg_map: &BTreeMap<(ResourceType, Uuid), Vec<Uuid>>,
    sg_names: &BTreeMap<Uuid, String>,
    host_names: &BTreeMap<Uuid, String>,
    segment_names: &BTreeMap<Uuid, String>,
) -> NetworkInterfaceV2 {
    let security_group_ids = sg_map
        .get(&(ResourceType::NetworkInterface, doc.network_interface_id))
        .cloned()
        .unwrap_or_default();
    let security_group_names = security_group_ids
        .iter()
        .filter_map(|id| sg_names.get(id).cloned())
        .collect();
    NetworkInterfaceV2 {
        identity: doc.identity(tenant_ref),
        external_ref: doc.external_ref,
        vpc_external_ref: doc.vpc_external_ref,
        network_domain_id: doc.network_domain_id,
        subnet_external_ref: doc.subnet_external_ref,
        network_segment_id: doc.network_segment_id,
        attached_instance_external_ref: doc.attached_instance_external_ref,
        attached_host_id: doc.attached_host_id,
        attached_host_name: doc
            .attached_host_id
            .and_then(|id| host_names.get(&id).cloned()),
        network_segment_name: doc
            .network_segment_id
            .and_then(|id| segment_names.get(&id).cloned()),
        mac_address: doc.mac_address,
        is_primary: doc.is_primary,
        network_state: doc.network_state,
        attachment_business: doc.attachment_business,
        device_index: doc.device_index,
        attached_at: doc.attached_at,
        region_name: doc.region_name,
        description: doc.description,
        created_time: doc.created_time,
        tags: doc.tags,
        private_ips: doc.private_ips,
        ipv6_addresses: doc.ipv6_addresses,
        security_group_external_refs: doc.security_group_external_refs,
        security_group_ids,
        security_group_names,
    }
}

async fn network_interface_names<S>(
    store: &S,
    tenant: TenantId,
) -> (
    BTreeMap<Uuid, String>,
    BTreeMap<Uuid, String>,
    BTreeMap<Uuid, String>,
)
where
    S: AsyncCatalogStore + AsyncCloudNetworkStore,
{
    let sg_names: BTreeMap<Uuid, String> =
        load_docs::<SecurityGroup, _>(store, CloudTable::SecurityGroup, tenant)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|sg| (sg.security_group_id, sg.name))
            .collect();
    let host_names: BTreeMap<Uuid, String> = load_all_hosts(store, tenant)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|host| (host.host_id, host.host_name))
        .collect();
    let segment_names: BTreeMap<Uuid, String> = load_all_segments(store, tenant)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|segment| (segment.network_segment_id, segment.name))
        .collect();
    (sg_names, host_names, segment_names)
}

fn network_interface_summary(tenant_ref: &str, doc: NetworkInterface) -> NetworkInterfaceSummaryV2 {
    NetworkInterfaceSummaryV2 {
        identity: doc.identity(tenant_ref),
        external_ref: doc.external_ref,
        vpc_external_ref: doc.vpc_external_ref,
        network_domain_id: doc.network_domain_id,
        subnet_external_ref: doc.subnet_external_ref,
        network_segment_id: doc.network_segment_id,
        attached_host_id: doc.attached_host_id,
        mac_address: doc.mac_address,
        is_primary: doc.is_primary,
        network_state: doc.network_state,
        region_name: doc.region_name,
    }
}

async fn v2_list_network_interfaces<S>(
    store: S,
    tenant: TenantId,
    tenant_ref: &str,
    query: V2ListQuery,
) -> Response
where
    S: AsyncCloudNetworkStore + AsyncCatalogStore,
{
    let (docs, next) = match load_docs_page::<NetworkInterface, _>(
        &store,
        CloudTable::NetworkInterface,
        tenant,
        V2Kind::NetworkInterface,
        &query,
    )
    .await
    {
        Ok(value) => value,
        Err(resp) => return resp,
    };
    ok_page(
        docs.into_iter()
            .map(|doc| network_interface_summary(tenant_ref, doc))
            .collect(),
        next,
    )
}

async fn v2_get_network_interface<S>(
    store: S,
    tenant: TenantId,
    tenant_ref: &str,
    id: Uuid,
) -> Response
where
    S: AsyncCloudNetworkStore + AsyncCatalogStore,
{
    let doc: Option<NetworkInterface> =
        match get_doc(&store, CloudTable::NetworkInterface, tenant, id).await {
            Ok(doc) => doc,
            Err(resp) => return resp,
        };
    let Some(doc) = doc else {
        return json_error(
            StatusCode::NOT_FOUND,
            format!("network interface {id} not found"),
        );
    };
    let bindings: Vec<SecurityGroupBinding> =
        load_docs(&store, CloudTable::SecurityGroupBinding, tenant)
            .await
            .unwrap_or_default();
    let sg_map = open_sg_bindings(&bindings);
    let (sg_names, host_names, segment_names) = network_interface_names(&store, tenant).await;
    ok_item(network_interface_dto(
        tenant_ref,
        doc,
        &sg_map,
        &sg_names,
        &host_names,
        &segment_names,
    ))
}

fn vpc_peering_dto(tenant_ref: &str, doc: VpcPeering) -> VpcPeeringV2 {
    VpcPeeringV2 {
        identity: doc.identity(tenant_ref),
        external_ref: doc.external_ref,
        vpc_external_ref: doc.vpc_external_ref,
        vpc_account_external_id: doc.vpc_account_external_id,
        vpc_region: doc.vpc_region,
        peer_vpc_external_ref: doc.peer_vpc_external_ref,
        peer_account_external_id: doc.peer_account_external_id,
        peer_region: doc.peer_region,
        local_domain_id: doc.local_domain_id,
        peer_domain_id: doc.peer_domain_id,
        bandwidth_mbps: doc.bandwidth_mbps,
        charge_type: doc.charge_type,
        qos_level: doc.qos_level,
        description: doc.description,
        created_time: doc.created_time,
        tags: doc.tags,
    }
}

fn vpc_peering_summary(tenant_ref: &str, doc: VpcPeering) -> VpcPeeringSummaryV2 {
    VpcPeeringSummaryV2 {
        identity: doc.identity(tenant_ref),
        external_ref: doc.external_ref,
        vpc_external_ref: doc.vpc_external_ref,
        vpc_region: doc.vpc_region,
        peer_vpc_external_ref: doc.peer_vpc_external_ref,
        peer_region: doc.peer_region,
        bandwidth_mbps: doc.bandwidth_mbps,
    }
}

async fn v2_list_vpc_peerings<S>(
    store: S,
    tenant: TenantId,
    tenant_ref: &str,
    query: V2ListQuery,
) -> Response
where
    S: AsyncCloudNetworkStore,
{
    let (docs, next) = match load_docs_page::<VpcPeering, _>(
        &store,
        CloudTable::VpcPeering,
        tenant,
        V2Kind::VpcPeering,
        &query,
    )
    .await
    {
        Ok(value) => value,
        Err(resp) => return resp,
    };
    ok_page(
        docs.into_iter()
            .map(|doc| vpc_peering_summary(tenant_ref, doc))
            .collect(),
        next,
    )
}

async fn v2_get_vpc_peering<S>(store: S, tenant: TenantId, tenant_ref: &str, id: Uuid) -> Response
where
    S: AsyncCloudNetworkStore,
{
    match get_doc::<VpcPeering, _>(&store, CloudTable::VpcPeering, tenant, id).await {
        Ok(Some(doc)) => ok_item(vpc_peering_dto(tenant_ref, doc)),
        Ok(None) => json_error(StatusCode::NOT_FOUND, format!("vpc peering {id} not found")),
        Err(resp) => resp,
    }
}

fn cloud_network_attachment_summary(
    attachment: CloudNetworkAttachment,
) -> CloudNetworkAttachmentSummary {
    CloudNetworkAttachmentSummary {
        attachment_id: attachment.attachment_id,
        external_ref: attachment.external_ref,
        instance_type: attachment.instance_type,
        instance_external_ref: attachment.instance_external_ref,
        instance_name: attachment.instance_name,
        instance_region: attachment.instance_region,
        instance_account_external_id: attachment.instance_account_external_id,
        status: attachment.status,
        attached_at: attachment.attached_at,
        cidrs: attachment.cidrs,
        owner_account_external_id: attachment.owner_account_external_id,
        target_resource_type: attachment.target_resource_type,
        target_resource_id: attachment.target_resource_id,
        valid_from: attachment.validity.valid_from,
        valid_to: attachment.validity.valid_to,
    }
}

fn cloud_network_dto(
    tenant_ref: &str,
    doc: CloudNetwork,
    attachments: Vec<CloudNetworkAttachmentSummary>,
) -> CloudNetworkV2 {
    CloudNetworkV2 {
        identity: doc.identity(tenant_ref),
        external_ref: doc.external_ref,
        owner_account_external_id: doc.owner_account_external_id,
        bandwidth_mode: doc.bandwidth_mode,
        route_mode: doc.route_mode,
        instance_count: doc.instance_count,
        qos_level: doc.qos_level,
        charge_type: doc.charge_type,
        metering_type: doc.metering_type,
        bandwidth_limit_type: doc.bandwidth_limit_type,
        route_table_count: doc.route_table_count,
        description: doc.description,
        created_time: doc.created_time,
        tags: doc.tags,
        attachments,
    }
}

fn attachments_by_network(
    rows: Vec<CloudNetworkAttachment>,
    include_history: bool,
) -> BTreeMap<Uuid, Vec<CloudNetworkAttachmentSummary>> {
    let mut map: BTreeMap<Uuid, Vec<CloudNetworkAttachmentSummary>> = BTreeMap::new();
    for row in rows {
        if !include_history && row.validity.valid_to.is_some() {
            continue;
        }
        let network_id = row.cloud_network_id;
        map.entry(network_id)
            .or_default()
            .push(cloud_network_attachment_summary(row));
    }
    map
}

fn cloud_network_summary(tenant_ref: &str, doc: CloudNetwork) -> CloudNetworkSummaryV2 {
    CloudNetworkSummaryV2 {
        identity: doc.identity(tenant_ref),
        external_ref: doc.external_ref,
        owner_account_external_id: doc.owner_account_external_id,
        bandwidth_mode: doc.bandwidth_mode,
        route_mode: doc.route_mode,
        instance_count: doc.instance_count,
        qos_level: doc.qos_level,
        charge_type: doc.charge_type,
        metering_type: doc.metering_type,
        bandwidth_limit_type: doc.bandwidth_limit_type,
        route_table_count: doc.route_table_count,
    }
}

async fn v2_list_cloud_networks<S>(
    store: S,
    tenant: TenantId,
    tenant_ref: &str,
    query: V2ListQuery,
) -> Response
where
    S: AsyncCloudNetworkStore,
{
    let (docs, next) = match load_docs_page::<CloudNetwork, _>(
        &store,
        CloudTable::CloudNetwork,
        tenant,
        V2Kind::CloudNetwork,
        &query,
    )
    .await
    {
        Ok(value) => value,
        Err(resp) => return resp,
    };
    ok_page(
        docs.into_iter()
            .map(|doc| cloud_network_summary(tenant_ref, doc))
            .collect(),
        next,
    )
}

async fn v2_get_cloud_network<S>(
    store: S,
    tenant: TenantId,
    tenant_ref: &str,
    id: Uuid,
    include_history: bool,
) -> Response
where
    S: AsyncCloudNetworkStore,
{
    let doc: Option<CloudNetwork> =
        match get_doc(&store, CloudTable::CloudNetwork, tenant, id).await {
            Ok(doc) => doc,
            Err(resp) => return resp,
        };
    let Some(doc) = doc else {
        return json_error(
            StatusCode::NOT_FOUND,
            format!("cloud network {id} not found"),
        );
    };
    let attachments: Vec<CloudNetworkAttachment> =
        load_docs(&store, CloudTable::CloudNetworkAttachment, tenant)
            .await
            .unwrap_or_default();
    let mut attachment_map = attachments_by_network(attachments, include_history);
    let items = attachment_map.remove(&id).unwrap_or_default();
    ok_item(cloud_network_dto(tenant_ref, doc, items))
}

fn security_group_binding_summary(binding: SecurityGroupBinding) -> SecurityGroupBindingSummary {
    SecurityGroupBindingSummary {
        binding_id: binding.binding_id,
        target_resource_type: binding.target_resource_type,
        target_resource_id: binding.target_resource_id,
        target_external_ref: binding.target_external_ref,
        observed_at: binding.observed_at,
        valid_from: binding.validity.valid_from,
        valid_to: binding.validity.valid_to,
    }
}

fn bindings_by_security_group(
    rows: Vec<SecurityGroupBinding>,
    include_history: bool,
) -> BTreeMap<Uuid, Vec<SecurityGroupBindingSummary>> {
    let mut map: BTreeMap<Uuid, Vec<SecurityGroupBindingSummary>> = BTreeMap::new();
    for row in rows {
        if !include_history && row.validity.valid_to.is_some() {
            continue;
        }
        let sg_id = row.security_group_id;
        map.entry(sg_id)
            .or_default()
            .push(security_group_binding_summary(row));
    }
    map
}

fn security_group_dto(
    tenant_ref: &str,
    doc: SecurityGroup,
    bindings: Vec<SecurityGroupBindingSummary>,
) -> SecurityGroupV2 {
    SecurityGroupV2 {
        identity: doc.identity(tenant_ref),
        external_ref: doc.external_ref,
        description: doc.description,
        region_name: doc.region_name,
        resource_group_external_ref: doc.resource_group_external_ref,
        created_time: doc.created_time,
        tags: doc.tags,
        bindings,
    }
}

fn security_group_summary(tenant_ref: &str, doc: SecurityGroup) -> SecurityGroupSummaryV2 {
    SecurityGroupSummaryV2 {
        identity: doc.identity(tenant_ref),
        external_ref: doc.external_ref,
        description: doc.description,
        region_name: doc.region_name,
        resource_group_external_ref: doc.resource_group_external_ref,
    }
}

async fn v2_list_security_groups<S>(
    store: S,
    tenant: TenantId,
    tenant_ref: &str,
    query: V2ListQuery,
) -> Response
where
    S: AsyncCloudNetworkStore,
{
    let (docs, next) = match load_docs_page::<SecurityGroup, _>(
        &store,
        CloudTable::SecurityGroup,
        tenant,
        V2Kind::SecurityGroup,
        &query,
    )
    .await
    {
        Ok(value) => value,
        Err(resp) => return resp,
    };
    ok_page(
        docs.into_iter()
            .map(|doc| security_group_summary(tenant_ref, doc))
            .collect(),
        next,
    )
}

async fn v2_get_security_group<S>(
    store: S,
    tenant: TenantId,
    tenant_ref: &str,
    id: Uuid,
    include_history: bool,
) -> Response
where
    S: AsyncCloudNetworkStore,
{
    let doc: Option<SecurityGroup> =
        match get_doc(&store, CloudTable::SecurityGroup, tenant, id).await {
            Ok(doc) => doc,
            Err(resp) => return resp,
        };
    let Some(doc) = doc else {
        return json_error(
            StatusCode::NOT_FOUND,
            format!("security group {id} not found"),
        );
    };
    let bindings: Vec<SecurityGroupBinding> =
        load_docs(&store, CloudTable::SecurityGroupBinding, tenant)
            .await
            .unwrap_or_default();
    let mut binding_map = bindings_by_security_group(bindings, include_history);
    let items = binding_map.remove(&id).unwrap_or_default();
    ok_item(security_group_dto(tenant_ref, doc, items))
}

fn nat_gateway_dto(tenant_ref: &str, doc: NatGateway) -> NatGatewayV2 {
    NatGatewayV2 {
        identity: doc.identity(tenant_ref),
        external_ref: doc.external_ref,
        vpc_external_ref: doc.vpc_external_ref,
        network_domain_id: doc.network_domain_id,
        subnet_external_ref: doc.subnet_external_ref,
        region_name: doc.region_name,
        nat_type: doc.nat_type,
        network_state: doc.network_state,
        spec: doc.spec,
        bandwidth_mbps: doc.bandwidth_mbps,
        internet_max_bandwidth_out: doc.internet_max_bandwidth_out,
        max_concurrent_connection: doc.max_concurrent_connection,
        public_ip_address_set: doc.public_ip_address_set,
        security_group_external_refs: doc.security_group_external_refs,
        description: doc.description,
        created_time: doc.created_time,
        tags: doc.tags,
    }
}

fn nat_gateway_summary(tenant_ref: &str, doc: NatGateway) -> NatGatewaySummaryV2 {
    NatGatewaySummaryV2 {
        identity: doc.identity(tenant_ref),
        external_ref: doc.external_ref,
        vpc_external_ref: doc.vpc_external_ref,
        network_domain_id: doc.network_domain_id,
        subnet_external_ref: doc.subnet_external_ref,
        region_name: doc.region_name,
        nat_type: doc.nat_type,
        network_state: doc.network_state,
        spec: doc.spec,
        bandwidth_mbps: doc.bandwidth_mbps,
        internet_max_bandwidth_out: doc.internet_max_bandwidth_out,
        max_concurrent_connection: doc.max_concurrent_connection,
    }
}

async fn v2_list_nat_gateways<S>(
    store: S,
    tenant: TenantId,
    tenant_ref: &str,
    query: V2ListQuery,
) -> Response
where
    S: AsyncCloudNetworkStore,
{
    let (docs, next) = match load_docs_page::<NatGateway, _>(
        &store,
        CloudTable::NatGateway,
        tenant,
        V2Kind::NatGateway,
        &query,
    )
    .await
    {
        Ok(value) => value,
        Err(resp) => return resp,
    };
    ok_page(
        docs.into_iter()
            .map(|doc| nat_gateway_summary(tenant_ref, doc))
            .collect(),
        next,
    )
}

async fn v2_get_nat_gateway<S>(store: S, tenant: TenantId, tenant_ref: &str, id: Uuid) -> Response
where
    S: AsyncCloudNetworkStore,
{
    match get_doc::<NatGateway, _>(&store, CloudTable::NatGateway, tenant, id).await {
        Ok(Some(doc)) => ok_item(nat_gateway_dto(tenant_ref, doc)),
        Ok(None) => json_error(StatusCode::NOT_FOUND, format!("nat gateway {id} not found")),
        Err(resp) => resp,
    }
}

fn load_balancer_dto(tenant_ref: &str, doc: LoadBalancer) -> LoadBalancerV2 {
    LoadBalancerV2 {
        identity: doc.identity(tenant_ref),
        external_ref: doc.external_ref,
        vpc_external_ref: doc.vpc_external_ref,
        network_domain_id: doc.network_domain_id,
        subnet_external_ref: doc.subnet_external_ref,
        region_name: doc.region_name,
        load_balancer_type: doc.load_balancer_type,
        forward: doc.forward,
        domain: doc.domain,
        status_time: doc.status_time,
        resource_group_external_ref: doc.resource_group_external_ref,
        security_group_external_refs: doc.security_group_external_refs,
        load_balancer_vips: doc.load_balancer_vips,
        vip_isp: doc.vip_isp,
        charge_type: doc.charge_type,
        created_time: doc.created_time,
        tags: doc.tags,
    }
}

fn load_balancer_summary(tenant_ref: &str, doc: LoadBalancer) -> LoadBalancerSummaryV2 {
    LoadBalancerSummaryV2 {
        identity: doc.identity(tenant_ref),
        external_ref: doc.external_ref,
        vpc_external_ref: doc.vpc_external_ref,
        network_domain_id: doc.network_domain_id,
        subnet_external_ref: doc.subnet_external_ref,
        region_name: doc.region_name,
        load_balancer_type: doc.load_balancer_type,
        forward: doc.forward,
        domain: doc.domain,
        status_time: doc.status_time,
        vip_isp: doc.vip_isp,
        charge_type: doc.charge_type,
        load_balancer_vips: doc.load_balancer_vips,
    }
}

async fn v2_list_load_balancers<S>(
    store: S,
    tenant: TenantId,
    tenant_ref: &str,
    query: V2ListQuery,
) -> Response
where
    S: AsyncCloudNetworkStore,
{
    let (docs, next) = match load_docs_page::<LoadBalancer, _>(
        &store,
        CloudTable::LoadBalancer,
        tenant,
        V2Kind::LoadBalancer,
        &query,
    )
    .await
    {
        Ok(value) => value,
        Err(resp) => return resp,
    };
    ok_page(
        docs.into_iter()
            .map(|doc| load_balancer_summary(tenant_ref, doc))
            .collect(),
        next,
    )
}

async fn v2_get_load_balancer<S>(store: S, tenant: TenantId, tenant_ref: &str, id: Uuid) -> Response
where
    S: AsyncCloudNetworkStore,
{
    match get_doc::<LoadBalancer, _>(&store, CloudTable::LoadBalancer, tenant, id).await {
        Ok(Some(doc)) => ok_item(load_balancer_dto(tenant_ref, doc)),
        Ok(None) => json_error(
            StatusCode::NOT_FOUND,
            format!("load balancer {id} not found"),
        ),
        Err(resp) => resp,
    }
}

fn acl_associations(
    rows: Vec<NetworkAclAssociation>,
    segments: &BTreeMap<Uuid, SegmentSummary>,
    include_history: bool,
) -> BTreeMap<Uuid, Vec<NetworkAclAssociationSummary>> {
    let mut map: BTreeMap<Uuid, Vec<NetworkAclAssociationSummary>> = BTreeMap::new();
    for row in rows {
        if !include_history && row.validity.valid_to.is_some() {
            continue;
        }
        let acl_id = row.network_acl_id;
        let segment = segments.get(&row.network_segment_id).cloned();
        map.entry(acl_id)
            .or_default()
            .push(NetworkAclAssociationSummary {
                association_id: row.association_id,
                network_segment_id: row.network_segment_id,
                segment,
                valid_from: row.validity.valid_from,
                valid_to: row.validity.valid_to,
            });
    }
    map
}

fn network_acl_dto(
    tenant_ref: &str,
    doc: NetworkAcl,
    associations: Vec<NetworkAclAssociationSummary>,
) -> NetworkAclV2 {
    NetworkAclV2 {
        identity: doc.identity(tenant_ref),
        external_ref: doc.external_ref,
        vpc_external_ref: doc.vpc_external_ref,
        network_domain_id: doc.network_domain_id,
        region_name: doc.region_name,
        reported_subnet_external_refs: doc.reported_subnet_external_refs,
        description: doc.description,
        created_time: doc.created_time,
        tags: doc.tags,
        associations,
    }
}

fn network_acl_summary(tenant_ref: &str, doc: NetworkAcl) -> NetworkAclSummaryV2 {
    NetworkAclSummaryV2 {
        identity: doc.identity(tenant_ref),
        external_ref: doc.external_ref,
        vpc_external_ref: doc.vpc_external_ref,
        network_domain_id: doc.network_domain_id,
        region_name: doc.region_name,
    }
}

async fn v2_list_network_acls<S>(
    store: S,
    tenant: TenantId,
    tenant_ref: &str,
    query: V2ListQuery,
) -> Response
where
    S: AsyncCloudNetworkStore + AsyncCatalogStore,
{
    let (docs, next) = match load_docs_page::<NetworkAcl, _>(
        &store,
        CloudTable::NetworkAcl,
        tenant,
        V2Kind::NetworkAcl,
        &query,
    )
    .await
    {
        Ok(value) => value,
        Err(resp) => return resp,
    };
    ok_page(
        docs.into_iter()
            .map(|doc| network_acl_summary(tenant_ref, doc))
            .collect(),
        next,
    )
}

async fn v2_get_network_acl<S>(
    store: S,
    tenant: TenantId,
    tenant_ref: &str,
    id: Uuid,
    include_history: bool,
) -> Response
where
    S: AsyncCloudNetworkStore + AsyncCatalogStore,
{
    let doc: Option<NetworkAcl> = match get_doc(&store, CloudTable::NetworkAcl, tenant, id).await {
        Ok(doc) => doc,
        Err(resp) => return resp,
    };
    let Some(doc) = doc else {
        return json_error(StatusCode::NOT_FOUND, format!("network acl {id} not found"));
    };
    let associations: Vec<NetworkAclAssociation> =
        load_docs(&store, CloudTable::NetworkAclAssociation, tenant)
            .await
            .unwrap_or_default();
    let segments: BTreeMap<Uuid, SegmentSummary> = load_all_segments(&store, tenant)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|segment| {
            (
                segment.network_segment_id,
                SegmentSummary {
                    network_segment_id: segment.network_segment_id,
                    external_ref: segment.external_ref,
                    name: segment.name,
                    cidr: segment.cidr,
                },
            )
        })
        .collect();
    let mut association_map = acl_associations(associations, &segments, include_history);
    let items = association_map.remove(&id).unwrap_or_default();
    ok_item(network_acl_dto(tenant_ref, doc, items))
}

fn address_family_str(family: atlas_domain::AddressFamily) -> &'static str {
    match family {
        atlas_domain::AddressFamily::Ipv4 => "ipv4",
        atlas_domain::AddressFamily::Ipv6 => "ipv6",
    }
}

fn public_address_summary(tenant_ref: &str, doc: PublicAddress) -> PublicAddressSummaryV2 {
    let address_kind = doc.address_kind.as_str();
    let address_family = address_family_str(doc.address_family);
    PublicAddressSummaryV2 {
        identity: doc.identity(tenant_ref),
        identity_key: doc.identity_key,
        external_ref: doc.external_ref,
        address: doc.address,
        address_kind,
        address_family,
        reported_status: doc.reported_status,
        provider: doc.provider,
        charge_type: doc.charge_type,
        bandwidth_mbps: doc.bandwidth_mbps,
    }
}

fn public_address_dto(
    tenant_ref: &str,
    doc: PublicAddress,
    binding: Option<PublicAddressBinding>,
) -> PublicAddressV2 {
    let address_family = address_family_str(doc.address_family);
    let address_kind = doc.address_kind.as_str();
    PublicAddressV2 {
        identity: doc.identity(tenant_ref),
        identity_key: doc.identity_key,
        external_ref: doc.external_ref,
        address: doc.address,
        address_kind,
        address_family,
        reported_status: doc.reported_status,
        provider: doc.provider,
        charge_type: doc.charge_type,
        bandwidth_mbps: doc.bandwidth_mbps,
        created_time: doc.created_time,
        tags: doc.tags,
        binding: binding.map(|binding| PublicAddressBindingSummary {
            binding_id: binding.binding_id,
            target_resource_type: binding.target_resource_type,
            target_resource_id: binding.target_resource_id,
            target_external_ref: binding.target_external_ref,
            target_private_address: binding.target_private_address,
            observed_at: binding.observed_at,
            valid_from: binding.validity.valid_from,
            valid_to: binding.validity.valid_to,
        }),
    }
}

fn binding_by_address(
    rows: Vec<PublicAddressBinding>,
    include_history: bool,
) -> BTreeMap<Uuid, PublicAddressBinding> {
    let mut map: BTreeMap<Uuid, PublicAddressBinding> = BTreeMap::new();
    for row in rows {
        if !include_history && row.validity.valid_to.is_some() {
            continue;
        }
        let replace = match map.get(&row.public_address_id) {
            None => true,
            Some(existing) => {
                (existing.validity.valid_to.is_some() && row.validity.valid_to.is_none())
                    || (existing.validity.valid_to.is_some() == row.validity.valid_to.is_some()
                        && row.validity.valid_from > existing.validity.valid_from)
            }
        };
        if replace {
            map.insert(row.public_address_id, row);
        }
    }
    map
}

async fn v2_list_public_addresses<S>(
    store: S,
    tenant: TenantId,
    tenant_ref: &str,
    query: V2ListQuery,
) -> Response
where
    S: AsyncCloudNetworkStore,
{
    let (docs, next) = match load_docs_page::<PublicAddress, _>(
        &store,
        CloudTable::PublicAddress,
        tenant,
        V2Kind::PublicAddress,
        &query,
    )
    .await
    {
        Ok(value) => value,
        Err(resp) => return resp,
    };
    ok_page(
        docs.into_iter()
            .map(|doc| public_address_summary(tenant_ref, doc))
            .collect(),
        next,
    )
}

async fn v2_get_public_address<S>(
    store: S,
    tenant: TenantId,
    tenant_ref: &str,
    id: Uuid,
    include_history: bool,
) -> Response
where
    S: AsyncCloudNetworkStore,
{
    let doc: Option<PublicAddress> =
        match get_doc(&store, CloudTable::PublicAddress, tenant, id).await {
            Ok(doc) => doc,
            Err(resp) => return resp,
        };
    let Some(doc) = doc else {
        return json_error(
            StatusCode::NOT_FOUND,
            format!("public address {id} not found"),
        );
    };
    let bindings: Vec<PublicAddressBinding> =
        load_docs(&store, CloudTable::PublicAddressBinding, tenant)
            .await
            .unwrap_or_default();
    let binding = binding_by_address(bindings, include_history).remove(&id);
    ok_item(public_address_dto(tenant_ref, doc, binding))
}

// ---------------------------------------------------------------------------
// 路由分发
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum V2Kind {
    NetworkInterface,
    VpcPeering,
    CloudNetwork,
    SecurityGroup,
    NatGateway,
    NetworkAcl,
    LoadBalancer,
    PublicAddress,
}

impl V2Kind {
    fn as_str(self) -> &'static str {
        match self {
            Self::NetworkInterface => "network_interfaces",
            Self::VpcPeering => "vpc_peerings",
            Self::CloudNetwork => "cloud_networks",
            Self::SecurityGroup => "security_groups",
            Self::NatGateway => "nat_gateways",
            Self::NetworkAcl => "network_acls",
            Self::LoadBalancer => "load_balancers",
            Self::PublicAddress => "public_addresses",
        }
    }
}

/// 审计日志：记录一次 V2 查询的租户与对象（不含凭据）。
fn audit_v2(action: &str, endpoint: &str, tenant: TenantId, resource_id: Option<Uuid>) {
    eprintln!(
        "atlas v2 audit action={action} endpoint={endpoint} tenant_id={} resource_id={}",
        tenant.0,
        resource_id
            .map(|id| id.to_string())
            .unwrap_or_else(|| "-".to_string())
    );
}

fn ensure_non_empty_param(name: &str, value: Option<&str>) -> Result<(), Response> {
    if let Some(value) = value
        && value.trim().is_empty()
    {
        return Err(json_error(
            StatusCode::BAD_REQUEST,
            format!("{name} must not be empty"),
        ));
    }
    Ok(())
}

fn validate_query_syntax(query: &V2ListQuery) -> Result<(), Response> {
    for (name, value) in [
        ("cloud_account", query.cloud_account.as_deref()),
        ("region", query.region.as_deref()),
        ("zone", query.zone.as_deref()),
        ("status", query.status.as_deref()),
        ("src_resource_id", query.src_resource_id.as_deref()),
        ("address_kind", query.address_kind.as_deref()),
        ("network_domain_id", query.network_domain_id.as_deref()),
        ("network_segment_id", query.network_segment_id.as_deref()),
        ("attached_host_id", query.attached_host_id.as_deref()),
        ("private_ip", query.private_ip.as_deref()),
        ("subnet_external_ref", query.subnet_external_ref.as_deref()),
        ("vpc_external_ref", query.vpc_external_ref.as_deref()),
        ("address", query.address.as_deref()),
        ("cursor", query.cursor.as_deref()),
    ] {
        ensure_non_empty_param(name, value)?;
    }
    if let Some(limit) = query.limit
        && !(1..=500).contains(&limit)
    {
        return Err(json_error(
            StatusCode::BAD_REQUEST,
            "limit must be between 1 and 500".to_string(),
        ));
    }
    if let Some(cursor) = query.cursor.as_deref()
        && Uuid::parse_str(cursor.trim()).is_err()
    {
        return Err(json_error(
            StatusCode::BAD_REQUEST,
            "cursor must be a cursor returned by the previous page".to_string(),
        ));
    }
    if let Some(kind) = query.address_kind.as_deref()
        && ![
            "eip",
            "wan_ip",
            "nat_public_ip",
            "eni_public_ip",
            "load_balancer_vip",
            "unknown",
        ]
        .contains(&kind)
    {
        return Err(json_error(
            StatusCode::BAD_REQUEST,
            "address_kind is not a supported public address kind".to_string(),
        ));
    }
    Ok(())
}

fn validate_filter_support(kind: V2Kind, query: &V2ListQuery) -> Result<(), Response> {
    let reject = |name: &str| {
        json_error(
            StatusCode::BAD_REQUEST,
            format!("{name} is not supported by this endpoint"),
        )
    };
    if !matches!(kind, V2Kind::NetworkInterface) {
        for (name, present) in [
            ("network_domain_id", query.network_domain_id.is_some()),
            ("network_segment_id", query.network_segment_id.is_some()),
            ("attached_host_id", query.attached_host_id.is_some()),
            ("private_ip", query.private_ip.is_some()),
            ("subnet_external_ref", query.subnet_external_ref.is_some()),
            ("vpc_external_ref", query.vpc_external_ref.is_some()),
        ] {
            if present {
                return Err(reject(name));
            }
        }
    }
    if !matches!(kind, V2Kind::PublicAddress) {
        for (name, present) in [
            ("address_kind", query.address_kind.is_some()),
            ("address", query.address.is_some()),
        ] {
            if present {
                return Err(reject(name));
            }
        }
    }
    if matches!(
        kind,
        V2Kind::VpcPeering | V2Kind::CloudNetwork | V2Kind::SecurityGroup | V2Kind::NetworkAcl
    ) && query.zone.is_some()
    {
        return Err(reject("zone"));
    }
    if matches!(kind, V2Kind::CloudNetwork) && query.region.is_some() {
        return Err(json_error(
            StatusCode::BAD_REQUEST,
            "region is not supported by this endpoint: cloud_network is a global resource"
                .to_string(),
        ));
    }
    if matches!(kind, V2Kind::SecurityGroup | V2Kind::NetworkAcl) && query.status.is_some() {
        return Err(reject("status"));
    }
    if query.include_history.is_some() {
        return Err(json_error(
            StatusCode::BAD_REQUEST,
            "include_history is only supported on detail endpoints".to_string(),
        ));
    }
    Ok(())
}

fn ensure_tenant_present(tenant: Option<&str>) -> Result<(), Response> {
    match tenant.map(str::trim) {
        None | Some("") => Err(json_error(
            StatusCode::BAD_REQUEST,
            "tenant is required for v2 asset queries".to_string(),
        )),
        Some(_) => Ok(()),
    }
}

fn validate_list_query(kind: V2Kind, query: &V2ListQuery) -> Result<(), Response> {
    ensure_tenant_present(query.tenant.as_deref())?;
    validate_query_syntax(query)?;
    validate_filter_support(kind, query)
}

fn validate_detail_query(kind: V2Kind, query: &V2DetailQuery) -> Result<(), Response> {
    ensure_tenant_present(query.tenant.as_deref())?;
    if query.include_history.is_some()
        && !matches!(
            kind,
            V2Kind::CloudNetwork
                | V2Kind::SecurityGroup
                | V2Kind::NetworkAcl
                | V2Kind::PublicAddress
        )
    {
        return Err(json_error(
            StatusCode::BAD_REQUEST,
            "include_history is not supported by this endpoint".to_string(),
        ));
    }
    Ok(())
}

async fn dispatch_list(state: HttpAppState, query: V2ListQuery, kind: V2Kind) -> Response {
    if let Err(resp) = validate_list_query(kind, &query) {
        return resp;
    }
    if let Err(resp) = ensure_non_empty_param("tenant", query.tenant.as_deref()) {
        return resp;
    }
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };
    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            v2_list_response(store.clone(), resolved, query, kind).await
        }
        TopologyMonolith::PostgresMock(store) => {
            v2_list_response(store.clone(), resolved, query, kind).await
        }
        TopologyMonolith::PostgresLive(store) => {
            v2_list_response(store.clone(), resolved, query, kind).await
        }
    }
}

async fn v2_list_response<S>(
    store: S,
    resolved: Resolved,
    query: V2ListQuery,
    kind: V2Kind,
) -> Response
where
    S: Clone
        + AsyncCatalogStore
        + AsyncRuntimeStore
        + AsyncGovernanceStore
        + AsyncCloudNetworkStore,
{
    let tenant = match resolve_v2_tenant(&store, &resolved, query.tenant.as_deref()).await {
        Ok(Some(tenant)) => tenant,
        Ok(None) => return empty_page(),
        Err(resp) => return resp,
    };
    audit_v2("list", kind.as_str(), tenant.id, None);
    let tenant_ref = tenant.external_id.as_str();
    match kind {
        V2Kind::NetworkInterface => {
            v2_list_network_interfaces(store, tenant.id, tenant_ref, query).await
        }
        V2Kind::VpcPeering => v2_list_vpc_peerings(store, tenant.id, tenant_ref, query).await,
        V2Kind::CloudNetwork => v2_list_cloud_networks(store, tenant.id, tenant_ref, query).await,
        V2Kind::SecurityGroup => v2_list_security_groups(store, tenant.id, tenant_ref, query).await,
        V2Kind::NatGateway => v2_list_nat_gateways(store, tenant.id, tenant_ref, query).await,
        V2Kind::NetworkAcl => v2_list_network_acls(store, tenant.id, tenant_ref, query).await,
        V2Kind::LoadBalancer => v2_list_load_balancers(store, tenant.id, tenant_ref, query).await,
        V2Kind::PublicAddress => {
            v2_list_public_addresses(store, tenant.id, tenant_ref, query).await
        }
    }
}

async fn dispatch_get(
    state: HttpAppState,
    resource_id: String,
    query: V2DetailQuery,
    kind: V2Kind,
) -> Response {
    if let Err(resp) = validate_detail_query(kind, &query) {
        return resp;
    }
    let id = match parse_uuid_arg(&resource_id) {
        Ok(id) => id,
        Err(err) => return json_error(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };
    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            v2_get_response(store.clone(), resolved, query, id, kind).await
        }
        TopologyMonolith::PostgresMock(store) => {
            v2_get_response(store.clone(), resolved, query, id, kind).await
        }
        TopologyMonolith::PostgresLive(store) => {
            v2_get_response(store.clone(), resolved, query, id, kind).await
        }
    }
}

async fn v2_get_response<S>(
    store: S,
    resolved: Resolved,
    query: V2DetailQuery,
    id: Uuid,
    kind: V2Kind,
) -> Response
where
    S: Clone
        + AsyncCatalogStore
        + AsyncRuntimeStore
        + AsyncGovernanceStore
        + AsyncCloudNetworkStore,
{
    let tenant = match resolve_v2_tenant(&store, &resolved, query.tenant.as_deref()).await {
        Ok(Some(tenant)) => tenant,
        Ok(None) => return json_error(StatusCode::NOT_FOUND, "resource not found".to_string()),
        Err(resp) => return resp,
    };
    audit_v2("get", kind.as_str(), tenant.id, Some(id));
    let include_history = query.include_history.unwrap_or(false);
    let tenant_ref = tenant.external_id.as_str();
    match kind {
        V2Kind::NetworkInterface => {
            v2_get_network_interface(store, tenant.id, tenant_ref, id).await
        }
        V2Kind::VpcPeering => v2_get_vpc_peering(store, tenant.id, tenant_ref, id).await,
        V2Kind::CloudNetwork => {
            v2_get_cloud_network(store, tenant.id, tenant_ref, id, include_history).await
        }
        V2Kind::SecurityGroup => {
            v2_get_security_group(store, tenant.id, tenant_ref, id, include_history).await
        }
        V2Kind::NatGateway => v2_get_nat_gateway(store, tenant.id, tenant_ref, id).await,
        V2Kind::NetworkAcl => {
            v2_get_network_acl(store, tenant.id, tenant_ref, id, include_history).await
        }
        V2Kind::LoadBalancer => v2_get_load_balancer(store, tenant.id, tenant_ref, id).await,
        V2Kind::PublicAddress => {
            v2_get_public_address(store, tenant.id, tenant_ref, id, include_history).await
        }
    }
}

#[utoipa::path(
    get,
    path = "/api/v2/network-interfaces",
    tag = "v2-cloud-network",
    summary = "弹性网卡列表（摘要 + cursor 分页）",
    params(V2ListQuery),
    responses(
        (status = 200, description = "弹性网卡摘要页", body = V2Envelope<V2ListPage<NetworkInterfaceSummaryV2>>),
        (status = 400, description = "查询参数非法"),
        (status = 401, description = "缺少或无效 Bearer token"),
    )
)]
pub(super) async fn get_network_interfaces(
    State(state): State<HttpAppState>,
    V2Query(query): V2Query<V2ListQuery>,
) -> Response {
    dispatch_list(state, query, V2Kind::NetworkInterface).await
}

#[utoipa::path(
    get,
    path = "/api/v2/network-interfaces/{resource_id}",
    tag = "v2-cloud-network",
    summary = "弹性网卡详情（含 IP、安全组与主机/子网摘要）",
    params(("resource_id" = String, Path, description = "资源 UUID"), V2DetailQuery),
    responses(
        (status = 200, description = "弹性网卡详情", body = V2Envelope<NetworkInterfaceV2>),
        (status = 400, description = "参数非法"),
        (status = 404, description = "资源不存在"),
    )
)]
pub(super) async fn get_network_interface(
    State(state): State<HttpAppState>,
    AxumPath(resource_id): AxumPath<String>,
    V2Query(query): V2Query<V2DetailQuery>,
) -> Response {
    dispatch_get(state, resource_id, query, V2Kind::NetworkInterface).await
}

#[utoipa::path(
    get,
    path = "/api/v2/vpc-peerings",
    tag = "v2-cloud-network",
    summary = "VPC 对等连接列表（摘要 + cursor 分页）",
    params(V2ListQuery),
    responses(
        (status = 200, description = "对等连接摘要页", body = V2Envelope<V2ListPage<VpcPeeringSummaryV2>>),
        (status = 400, description = "查询参数非法"),
    )
)]
pub(super) async fn get_vpc_peerings(
    State(state): State<HttpAppState>,
    V2Query(query): V2Query<V2ListQuery>,
) -> Response {
    dispatch_list(state, query, V2Kind::VpcPeering).await
}

#[utoipa::path(
    get,
    path = "/api/v2/vpc-peerings/{resource_id}",
    tag = "v2-cloud-network",
    summary = "VPC 对等连接详情",
    params(("resource_id" = String, Path, description = "资源 UUID"), V2DetailQuery),
    responses(
        (status = 200, description = "对等连接详情", body = V2Envelope<VpcPeeringV2>),
        (status = 400, description = "参数非法"),
        (status = 404, description = "资源不存在"),
    )
)]
pub(super) async fn get_vpc_peering(
    State(state): State<HttpAppState>,
    AxumPath(resource_id): AxumPath<String>,
    V2Query(query): V2Query<V2DetailQuery>,
) -> Response {
    dispatch_get(state, resource_id, query, V2Kind::VpcPeering).await
}

#[utoipa::path(
    get,
    path = "/api/v2/cloud-networks",
    tag = "v2-cloud-network",
    summary = "云联网列表（摘要 + cursor 分页）",
    params(V2ListQuery),
    responses(
        (status = 200, description = "云联网摘要页", body = V2Envelope<V2ListPage<CloudNetworkSummaryV2>>),
        (status = 400, description = "查询参数非法"),
    )
)]
pub(super) async fn get_cloud_networks(
    State(state): State<HttpAppState>,
    V2Query(query): V2Query<V2ListQuery>,
) -> Response {
    dispatch_list(state, query, V2Kind::CloudNetwork).await
}

#[utoipa::path(
    get,
    path = "/api/v2/cloud-networks/{resource_id}",
    tag = "v2-cloud-network",
    summary = "云联网详情（含关联实例摘要）",
    params(("resource_id" = String, Path, description = "资源 UUID"), V2DetailQuery),
    responses(
        (status = 200, description = "云联网详情", body = V2Envelope<CloudNetworkV2>),
        (status = 400, description = "参数非法"),
        (status = 404, description = "资源不存在"),
    )
)]
pub(super) async fn get_cloud_network(
    State(state): State<HttpAppState>,
    AxumPath(resource_id): AxumPath<String>,
    V2Query(query): V2Query<V2DetailQuery>,
) -> Response {
    dispatch_get(state, resource_id, query, V2Kind::CloudNetwork).await
}

#[utoipa::path(
    get,
    path = "/api/v2/security-groups",
    tag = "v2-cloud-network",
    summary = "安全组列表（摘要 + cursor 分页）",
    params(V2ListQuery),
    responses(
        (status = 200, description = "安全组摘要页", body = V2Envelope<V2ListPage<SecurityGroupSummaryV2>>),
        (status = 400, description = "查询参数非法"),
    )
)]
pub(super) async fn get_security_groups(
    State(state): State<HttpAppState>,
    V2Query(query): V2Query<V2ListQuery>,
) -> Response {
    dispatch_list(state, query, V2Kind::SecurityGroup).await
}

#[utoipa::path(
    get,
    path = "/api/v2/security-groups/{resource_id}",
    tag = "v2-cloud-network",
    summary = "安全组详情（含绑定摘要）",
    params(("resource_id" = String, Path, description = "资源 UUID"), V2DetailQuery),
    responses(
        (status = 200, description = "安全组详情", body = V2Envelope<SecurityGroupV2>),
        (status = 400, description = "参数非法"),
        (status = 404, description = "资源不存在"),
    )
)]
pub(super) async fn get_security_group(
    State(state): State<HttpAppState>,
    AxumPath(resource_id): AxumPath<String>,
    V2Query(query): V2Query<V2DetailQuery>,
) -> Response {
    dispatch_get(state, resource_id, query, V2Kind::SecurityGroup).await
}

#[utoipa::path(
    get,
    path = "/api/v2/nat-gateways",
    tag = "v2-cloud-network",
    summary = "NAT 网关列表（摘要 + cursor 分页）",
    params(V2ListQuery),
    responses(
        (status = 200, description = "NAT 网关摘要页", body = V2Envelope<V2ListPage<NatGatewaySummaryV2>>),
        (status = 400, description = "查询参数非法"),
    )
)]
pub(super) async fn get_nat_gateways(
    State(state): State<HttpAppState>,
    V2Query(query): V2Query<V2ListQuery>,
) -> Response {
    dispatch_list(state, query, V2Kind::NatGateway).await
}

#[utoipa::path(
    get,
    path = "/api/v2/nat-gateways/{resource_id}",
    tag = "v2-cloud-network",
    summary = "NAT 网关详情（含绑定公网地址集合）",
    params(("resource_id" = String, Path, description = "资源 UUID"), V2DetailQuery),
    responses(
        (status = 200, description = "NAT 网关详情", body = V2Envelope<NatGatewayV2>),
        (status = 400, description = "参数非法"),
        (status = 404, description = "资源不存在"),
    )
)]
pub(super) async fn get_nat_gateway(
    State(state): State<HttpAppState>,
    AxumPath(resource_id): AxumPath<String>,
    V2Query(query): V2Query<V2DetailQuery>,
) -> Response {
    dispatch_get(state, resource_id, query, V2Kind::NatGateway).await
}

#[utoipa::path(
    get,
    path = "/api/v2/network-acls",
    tag = "v2-cloud-network",
    summary = "网络 ACL 列表（摘要 + cursor 分页）",
    params(V2ListQuery),
    responses(
        (status = 200, description = "网络 ACL 摘要页", body = V2Envelope<V2ListPage<NetworkAclSummaryV2>>),
        (status = 400, description = "查询参数非法"),
    )
)]
pub(super) async fn get_network_acls(
    State(state): State<HttpAppState>,
    V2Query(query): V2Query<V2ListQuery>,
) -> Response {
    dispatch_list(state, query, V2Kind::NetworkAcl).await
}

#[utoipa::path(
    get,
    path = "/api/v2/network-acls/{resource_id}",
    tag = "v2-cloud-network",
    summary = "网络 ACL 详情（含关联子网摘要）",
    params(("resource_id" = String, Path, description = "资源 UUID"), V2DetailQuery),
    responses(
        (status = 200, description = "网络 ACL 详情", body = V2Envelope<NetworkAclV2>),
        (status = 400, description = "参数非法"),
        (status = 404, description = "资源不存在"),
    )
)]
pub(super) async fn get_network_acl(
    State(state): State<HttpAppState>,
    AxumPath(resource_id): AxumPath<String>,
    V2Query(query): V2Query<V2DetailQuery>,
) -> Response {
    dispatch_get(state, resource_id, query, V2Kind::NetworkAcl).await
}

#[utoipa::path(
    get,
    path = "/api/v2/load-balancers",
    tag = "v2-cloud-network",
    summary = "负载均衡列表（摘要 + cursor 分页）",
    params(V2ListQuery),
    responses(
        (status = 200, description = "负载均衡摘要页", body = V2Envelope<V2ListPage<LoadBalancerSummaryV2>>),
        (status = 400, description = "查询参数非法"),
    )
)]
pub(super) async fn get_load_balancers(
    State(state): State<HttpAppState>,
    V2Query(query): V2Query<V2ListQuery>,
) -> Response {
    dispatch_list(state, query, V2Kind::LoadBalancer).await
}

#[utoipa::path(
    get,
    path = "/api/v2/load-balancers/{resource_id}",
    tag = "v2-cloud-network",
    summary = "负载均衡详情（含 VIP 与安全组引用）",
    params(("resource_id" = String, Path, description = "资源 UUID"), V2DetailQuery),
    responses(
        (status = 200, description = "负载均衡详情", body = V2Envelope<LoadBalancerV2>),
        (status = 400, description = "参数非法"),
        (status = 404, description = "资源不存在"),
    )
)]
pub(super) async fn get_load_balancer(
    State(state): State<HttpAppState>,
    AxumPath(resource_id): AxumPath<String>,
    V2Query(query): V2Query<V2DetailQuery>,
) -> Response {
    dispatch_get(state, resource_id, query, V2Kind::LoadBalancer).await
}

#[utoipa::path(
    get,
    path = "/api/v2/public-addresses",
    tag = "v2-cloud-network",
    summary = "统一公网地址列表（摘要 + cursor 分页）",
    params(V2ListQuery),
    responses(
        (status = 200, description = "公网地址摘要页", body = V2Envelope<V2ListPage<PublicAddressSummaryV2>>),
        (status = 400, description = "查询参数非法"),
    )
)]
pub(super) async fn get_public_addresses(
    State(state): State<HttpAppState>,
    V2Query(query): V2Query<V2ListQuery>,
) -> Response {
    dispatch_list(state, query, V2Kind::PublicAddress).await
}

#[utoipa::path(
    get,
    path = "/api/v2/public-addresses/{resource_id}",
    tag = "v2-cloud-network",
    summary = "统一公网地址详情（含绑定摘要）",
    params(("resource_id" = String, Path, description = "资源 UUID"), V2DetailQuery),
    responses(
        (status = 200, description = "公网地址详情", body = V2Envelope<PublicAddressV2>),
        (status = 400, description = "参数非法"),
        (status = 404, description = "资源不存在"),
    )
)]
pub(super) async fn get_public_address(
    State(state): State<HttpAppState>,
    AxumPath(resource_id): AxumPath<String>,
    V2Query(query): V2Query<V2DetailQuery>,
) -> Response {
    dispatch_get(state, resource_id, query, V2Kind::PublicAddress).await
}

// ---------------------------------------------------------------------------
// V2 拓扑图
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Deserialize, utoipa::IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub(super) struct V2TopologyQuery {
    pub(super) tenant: Option<String>,
    cloud_account: Option<String>,
    region: Option<String>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
struct V2GraphNode {
    id: String,
    #[schema(value_type = String)]
    resource_type: &'static str,
    resource_id: Option<Uuid>,
    label: String,
    cloud_account: Option<String>,
    region: Option<String>,
    zone: Option<String>,
    status: Option<String>,
    #[schema(value_type = Object)]
    properties: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
struct V2GraphEdge {
    id: String,
    #[schema(value_type = String)]
    edge_type: &'static str,
    source: String,
    target: String,
    label: Option<String>,
    #[schema(value_type = Object)]
    properties: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
struct V2Graph {
    nodes: Vec<V2GraphNode>,
    edges: Vec<V2GraphEdge>,
}

fn node_id(resource_type: &str, resource_id: Uuid) -> String {
    format!("{resource_type}:{resource_id}")
}

fn add_node(nodes: &mut BTreeMap<String, V2GraphNode>, node: V2GraphNode) {
    nodes.entry(node.id.clone()).or_insert(node);
}

fn add_edge(edges: &mut BTreeMap<String, V2GraphEdge>, edge: V2GraphEdge) {
    edges.entry(edge.id.clone()).or_insert(edge);
}

fn graph_edge(
    edge_type: &'static str,
    source: String,
    target: String,
    label: Option<String>,
) -> V2GraphEdge {
    let id = format!("edge:{edge_type}:{source}:{target}");
    V2GraphEdge {
        id,
        edge_type,
        source,
        target,
        label,
        properties: json!({}),
    }
}

async fn dispatch_network_domain_topology(
    state: HttpAppState,
    resource_id: String,
    query: V2TopologyQuery,
) -> Response {
    if let Err(resp) = ensure_tenant_present(query.tenant.as_deref()) {
        return resp;
    }
    if query.cloud_account.is_some() || query.region.is_some() {
        return json_error(
            StatusCode::BAD_REQUEST,
            "cloud_account/region are not supported by network-domain topology; use /api/v2/topology/cloud-network".to_string(),
        );
    }
    let domain_id = match parse_uuid_arg(&resource_id) {
        Ok(id) => id,
        Err(err) => return json_error(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };
    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            v2_network_domain_graph_response(store.clone(), resolved, query, domain_id).await
        }
        TopologyMonolith::PostgresMock(store) => {
            v2_network_domain_graph_response(store.clone(), resolved, query, domain_id).await
        }
        TopologyMonolith::PostgresLive(store) => {
            v2_network_domain_graph_response(store.clone(), resolved, query, domain_id).await
        }
    }
}

async fn v2_network_domain_graph_response<S>(
    store: S,
    resolved: Resolved,
    query: V2TopologyQuery,
    domain_id: Uuid,
) -> Response
where
    S: Clone
        + AsyncCatalogStore
        + AsyncRuntimeStore
        + AsyncGovernanceStore
        + AsyncCloudNetworkStore,
{
    let tenant = match resolve_v2_tenant(&store, &resolved, query.tenant.as_deref()).await {
        Ok(Some(tenant)) => tenant,
        Ok(None) => {
            return json_error(
                StatusCode::NOT_FOUND,
                format!("network domain {domain_id} not found"),
            );
        }
        Err(resp) => return resp,
    };
    audit_v2(
        "topology",
        "network_domain_topology",
        tenant.id,
        Some(domain_id),
    );
    let domain = match AsyncCatalogStore::get_network_domain(&store, domain_id).await {
        Ok(Some(domain)) if domain.tenant_id == tenant.id => domain,
        Ok(_) => {
            return json_error(
                StatusCode::NOT_FOUND,
                format!("network domain {domain_id} not found"),
            );
        }
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    };
    match build_network_domain_v2_graph(&store, tenant.id, domain, &query).await {
        Ok(graph) => ok_item(graph),
        Err(resp) => resp,
    }
}

async fn build_network_domain_v2_graph<S>(
    store: &S,
    tenant: TenantId,
    domain: NetworkDomain,
    query: &V2TopologyQuery,
) -> Result<V2Graph, Response>
where
    S: AsyncCloudNetworkStore + AsyncCatalogStore + AsyncRuntimeStore,
{
    let mut nodes: BTreeMap<String, V2GraphNode> = BTreeMap::new();
    let mut edges: BTreeMap<String, V2GraphEdge> = BTreeMap::new();

    let domain_node_id = node_id("network_domain", domain.network_domain_id);
    add_node(
        &mut nodes,
        V2GraphNode {
            id: domain_node_id.clone(),
            resource_type: "network_domain",
            resource_id: Some(domain.network_domain_id),
            label: domain.name.clone(),
            cloud_account: domain.cloud_account.clone(),
            region: domain.region.clone(),
            zone: None,
            status: None,
            properties: json!({
                "external_ref": domain.external_ref,
                "cidr": domain.cidr,
            }),
        },
    );

    let segments: Vec<NetworkSegment> = load_all_segments(store, tenant)
        .await?
        .into_iter()
        .filter(|segment| {
            segment.network_domain_id == Some(domain.network_domain_id)
                && segment.stale_at.is_none()
        })
        .collect();
    let segment_ids: BTreeSet<Uuid> = segments
        .iter()
        .map(|segment| segment.network_segment_id)
        .collect();
    let segment_external_refs: BTreeSet<String> = segments
        .iter()
        .filter_map(|segment| segment.external_ref.clone())
        .collect();
    for segment in &segments {
        let seg_node_id = node_id("network_segment", segment.network_segment_id);
        add_node(
            &mut nodes,
            V2GraphNode {
                id: seg_node_id.clone(),
                resource_type: "network_segment",
                resource_id: Some(segment.network_segment_id),
                label: segment.name.clone(),
                cloud_account: segment.cloud_account.clone(),
                region: segment.region.clone(),
                zone: segment.zone.clone(),
                status: None,
                properties: json!({
                    "external_ref": segment.external_ref,
                    "cidr": segment.cidr,
                }),
            },
        );
        add_edge(
            &mut edges,
            graph_edge(
                "network_domain_assoc",
                domain_node_id.clone(),
                seg_node_id,
                None,
            ),
        );
    }

    let hosts = load_all_hosts(store, tenant).await?;
    let hosts_by_id: BTreeMap<Uuid, atlas_domain::HostInventory> = hosts
        .iter()
        .cloned()
        .map(|host| (host.host_id, host))
        .collect();
    let hosts_by_instance: BTreeMap<String, Uuid> = hosts
        .iter()
        .filter_map(|host| {
            host.cloud_instance_id
                .clone()
                .map(|instance| (instance, host.host_id))
        })
        .collect();
    let mut included_hosts: BTreeSet<Uuid> = BTreeSet::new();
    for host in &hosts {
        if host.stale_at.is_some() {
            continue;
        }
        let assocs = AsyncRuntimeStore::list_host_net_assocs(
            store,
            host.host_id,
            Page {
                limit: 500,
                offset: 0,
            },
        )
        .await
        .map_err(|err| json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
        for assoc in assocs
            .iter()
            .filter(|assoc| assoc.validity.valid_to.is_none())
        {
            if !segment_ids.contains(&assoc.network_segment_id) {
                continue;
            }
            included_hosts.insert(host.host_id);
            let host_node_id = node_id("host", host.host_id);
            add_node(
                &mut nodes,
                V2GraphNode {
                    id: host_node_id.clone(),
                    resource_type: "host",
                    resource_id: Some(host.host_id),
                    label: host.host_name.clone(),
                    cloud_account: host.cloud_account.clone(),
                    region: host.cloud.as_ref().and_then(|cloud| cloud.region.clone()),
                    zone: host.cloud.as_ref().and_then(|cloud| cloud.zone.clone()),
                    status: None,
                    properties: json!({
                        "ip_addr": assoc.ip_addr,
                        "iface_name": assoc.iface_name,
                        "network_interface_id": assoc.network_interface_id,
                    }),
                },
            );
            add_edge(
                &mut edges,
                graph_edge(
                    "host_network_assoc",
                    host_node_id.clone(),
                    node_id("network_segment", assoc.network_segment_id),
                    None,
                ),
            );
        }
    }

    let network_interfaces: Vec<NetworkInterface> =
        load_docs::<NetworkInterface, _>(store, CloudTable::NetworkInterface, tenant)
            .await?
            .into_iter()
            .filter(|eni| {
                eni.stale_at.is_none()
                    && (eni.network_domain_id == Some(domain.network_domain_id)
                        || eni
                            .network_segment_id
                            .is_some_and(|id| segment_ids.contains(&id))
                        || eni
                            .subnet_external_ref
                            .as_deref()
                            .is_some_and(|subnet| segment_external_refs.contains(subnet)))
            })
            .collect();
    let eni_ids: BTreeSet<Uuid> = network_interfaces
        .iter()
        .map(|eni| eni.network_interface_id)
        .collect();
    let mut eni_host_edges: Vec<(Uuid, Uuid)> = Vec::new();
    for eni in &network_interfaces {
        let eni_node_id = node_id("network_interface", eni.network_interface_id);
        add_node(
            &mut nodes,
            V2GraphNode {
                id: eni_node_id.clone(),
                resource_type: "network_interface",
                resource_id: Some(eni.network_interface_id),
                label: eni.name.clone(),
                cloud_account: eni.cloud_account.clone(),
                region: eni.region.clone(),
                zone: eni.zone.clone(),
                status: eni.status.clone(),
                properties: json!({
                    "external_ref": eni.external_ref,
                    "mac_address": eni.mac_address,
                    "private_ips": eni.private_ips,
                }),
            },
        );
        if let Some(segment_id) = eni.network_segment_id.filter(|id| segment_ids.contains(id)) {
            add_edge(
                &mut edges,
                graph_edge(
                    "subnet_to_network_interface",
                    node_id("network_segment", segment_id),
                    eni_node_id.clone(),
                    None,
                ),
            );
        }
        let host_id = eni.attached_host_id.or_else(|| {
            eni.attached_instance_external_ref
                .as_deref()
                .and_then(|instance| hosts_by_instance.get(instance).copied())
        });
        if let Some(host_id) = host_id
            && let Some(host) = hosts_by_id.get(&host_id)
        {
            included_hosts.insert(host_id);
            let host_node_id = node_id("host", host_id);
            add_node(
                &mut nodes,
                V2GraphNode {
                    id: host_node_id.clone(),
                    resource_type: "host",
                    resource_id: Some(host_id),
                    label: host.host_name.clone(),
                    cloud_account: host.cloud_account.clone(),
                    region: host.cloud.as_ref().and_then(|cloud| cloud.region.clone()),
                    zone: host.cloud.as_ref().and_then(|cloud| cloud.zone.clone()),
                    status: None,
                    properties: json!({}),
                },
            );
            add_edge(
                &mut edges,
                graph_edge(
                    "network_interface_to_host",
                    eni_node_id.clone(),
                    host_node_id,
                    None,
                ),
            );
            eni_host_edges.push((eni.network_interface_id, host_id));
        }
    }

    let nat_gateways: Vec<NatGateway> =
        load_docs::<NatGateway, _>(store, CloudTable::NatGateway, tenant)
            .await?
            .into_iter()
            .filter(|nat| {
                nat.stale_at.is_none()
                    && (nat.network_domain_id == Some(domain.network_domain_id)
                        || (domain.external_ref.is_some()
                            && nat.vpc_external_ref == domain.external_ref))
            })
            .collect();
    let nat_ids: BTreeSet<Uuid> = nat_gateways.iter().map(|nat| nat.nat_gateway_id).collect();
    for nat in &nat_gateways {
        let nat_node_id = node_id("nat_gateway", nat.nat_gateway_id);
        add_node(
            &mut nodes,
            V2GraphNode {
                id: nat_node_id.clone(),
                resource_type: "nat_gateway",
                resource_id: Some(nat.nat_gateway_id),
                label: nat.name.clone(),
                cloud_account: nat.cloud_account.clone(),
                region: nat.region.clone(),
                zone: nat.zone.clone(),
                status: nat.status.clone(),
                properties: json!({
                    "external_ref": nat.external_ref,
                    "public_ip_addresses": nat.public_ip_addresses,
                }),
            },
        );
        add_edge(
            &mut edges,
            graph_edge(
                "network_domain_nat_gateway",
                domain_node_id.clone(),
                nat_node_id,
                None,
            ),
        );
    }

    let load_balancers: Vec<LoadBalancer> =
        load_docs::<LoadBalancer, _>(store, CloudTable::LoadBalancer, tenant)
            .await?
            .into_iter()
            .filter(|lb| {
                lb.stale_at.is_none()
                    && (lb.network_domain_id == Some(domain.network_domain_id)
                        || (domain.external_ref.is_some()
                            && lb.vpc_external_ref == domain.external_ref))
            })
            .collect();
    let load_balancer_ids: BTreeSet<Uuid> = load_balancers
        .iter()
        .map(|lb| lb.load_balancer_id)
        .collect();
    for lb in &load_balancers {
        let lb_node_id = node_id("load_balancer", lb.load_balancer_id);
        add_node(
            &mut nodes,
            V2GraphNode {
                id: lb_node_id.clone(),
                resource_type: "load_balancer",
                resource_id: Some(lb.load_balancer_id),
                label: lb.name.clone(),
                cloud_account: lb.cloud_account.clone(),
                region: lb.region.clone(),
                zone: lb.zone.clone(),
                status: lb.status.clone(),
                properties: json!({
                    "external_ref": lb.external_ref,
                    "load_balancer_type": lb.load_balancer_type,
                    "load_balancer_vips": lb.load_balancer_vips,
                    "vip_isp": lb.vip_isp,
                }),
            },
        );
        add_edge(
            &mut edges,
            graph_edge(
                "network_domain_load_balancer",
                domain_node_id.clone(),
                lb_node_id,
                None,
            ),
        );
    }

    let security_groups: Vec<SecurityGroup> =
        load_docs(store, CloudTable::SecurityGroup, tenant).await?;
    let sg_ids: BTreeSet<Uuid> = security_groups
        .iter()
        .map(|sg| sg.security_group_id)
        .collect();
    let sg_bindings: Vec<SecurityGroupBinding> =
        load_docs(store, CloudTable::SecurityGroupBinding, tenant).await?;
    for binding in sg_bindings
        .iter()
        .filter(|binding| binding.validity.valid_to.is_none())
    {
        if !sg_ids.contains(&binding.security_group_id) {
            continue;
        }
        let target_node = match (binding.target_resource_type, binding.target_resource_id) {
            (ResourceType::Host, Some(id)) if included_hosts.contains(&id) => node_id("host", id),
            (ResourceType::NetworkInterface, Some(id)) if eni_ids.contains(&id) => {
                node_id("network_interface", id)
            }
            (ResourceType::NatGateway, Some(id)) if nat_ids.contains(&id) => {
                node_id("nat_gateway", id)
            }
            (ResourceType::LoadBalancer, Some(id)) if load_balancer_ids.contains(&id) => {
                node_id("load_balancer", id)
            }
            _ => continue,
        };
        let sg = security_groups
            .iter()
            .find(|sg| sg.security_group_id == binding.security_group_id);
        let Some(sg) = sg else { continue };
        let sg_node_id = node_id("security_group", sg.security_group_id);
        add_node(
            &mut nodes,
            V2GraphNode {
                id: sg_node_id.clone(),
                resource_type: "security_group",
                resource_id: Some(sg.security_group_id),
                label: sg.name.clone(),
                cloud_account: sg.cloud_account.clone(),
                region: sg.region.clone(),
                zone: None,
                status: None,
                properties: json!({ "external_ref": sg.external_ref }),
            },
        );
        add_edge(
            &mut edges,
            graph_edge("security_group_binding", target_node, sg_node_id, None),
        );
    }

    let network_acls: Vec<NetworkAcl> = load_docs(store, CloudTable::NetworkAcl, tenant).await?;
    let acl_ids: BTreeSet<Uuid> = network_acls.iter().map(|acl| acl.network_acl_id).collect();
    let acl_associations: Vec<NetworkAclAssociation> =
        load_docs(store, CloudTable::NetworkAclAssociation, tenant).await?;
    for assoc in acl_associations
        .iter()
        .filter(|assoc| assoc.validity.valid_to.is_none())
    {
        if !segment_ids.contains(&assoc.network_segment_id)
            || !acl_ids.contains(&assoc.network_acl_id)
        {
            continue;
        }
        let Some(acl) = network_acls
            .iter()
            .find(|acl| acl.network_acl_id == assoc.network_acl_id)
        else {
            continue;
        };
        let acl_node_id = node_id("network_acl", acl.network_acl_id);
        add_node(
            &mut nodes,
            V2GraphNode {
                id: acl_node_id.clone(),
                resource_type: "network_acl",
                resource_id: Some(acl.network_acl_id),
                label: acl.name.clone(),
                cloud_account: acl.cloud_account.clone(),
                region: acl.region.clone(),
                zone: None,
                status: None,
                properties: json!({ "external_ref": acl.external_ref }),
            },
        );
        add_edge(
            &mut edges,
            graph_edge(
                "network_acl_association",
                node_id("network_segment", assoc.network_segment_id),
                acl_node_id,
                None,
            ),
        );
    }

    let public_addresses: Vec<PublicAddress> =
        load_docs(store, CloudTable::PublicAddress, tenant).await?;
    let public_bindings: Vec<PublicAddressBinding> =
        load_docs(store, CloudTable::PublicAddressBinding, tenant).await?;
    let public_by_id: BTreeMap<Uuid, PublicAddress> = public_addresses
        .into_iter()
        .map(|address| (address.public_address_id, address))
        .collect();
    for binding in public_bindings
        .iter()
        .filter(|binding| binding.validity.valid_to.is_none())
    {
        let Some(address) = public_by_id.get(&binding.public_address_id) else {
            continue;
        };
        if address.stale_at.is_some() {
            continue;
        }
        let target_node = match (binding.target_resource_type, binding.target_resource_id) {
            (ResourceType::Host, Some(id)) if included_hosts.contains(&id) => node_id("host", id),
            (ResourceType::NetworkInterface, Some(id)) if eni_ids.contains(&id) => {
                node_id("network_interface", id)
            }
            (ResourceType::NatGateway, Some(id)) if nat_ids.contains(&id) => {
                node_id("nat_gateway", id)
            }
            (ResourceType::LoadBalancer, Some(id)) if load_balancer_ids.contains(&id) => {
                node_id("load_balancer", id)
            }
            _ => continue,
        };
        let pa_node_id = node_id("public_address", address.public_address_id);
        add_node(
            &mut nodes,
            V2GraphNode {
                id: pa_node_id.clone(),
                resource_type: "public_address",
                resource_id: Some(address.public_address_id),
                label: address.address.clone(),
                cloud_account: address.cloud_account.clone(),
                region: address.region.clone(),
                zone: address.zone.clone(),
                status: Some(address.status.as_str().to_string()),
                properties: json!({
                    "address_kind": address.address_kind.as_str(),
                    "address": address.address,
                }),
            },
        );
        add_edge(
            &mut edges,
            graph_edge("public_address_binding", pa_node_id, target_node, None),
        );
    }

    let _ = (query, eni_host_edges);
    Ok(V2Graph {
        nodes: nodes.into_values().collect(),
        edges: edges.into_values().collect(),
    })
}

#[utoipa::path(
    get,
    path = "/api/v2/topology/network-domain/{resource_id}",
    tag = "v2-cloud-network",
    summary = "VPC 域内一/二梯队资产拓扑图",
    params(
        ("resource_id" = String, Path, description = "网络域 UUID"),
        V2TopologyQuery
    ),
    responses(
        (status = 200, description = "拓扑图", body = V2Envelope<V2Graph>),
        (status = 400, description = "参数非法或使用了不支持的 cloud_account/region"),
        (status = 404, description = "网络域不存在"),
    )
)]
pub(super) async fn get_v2_network_domain_topology(
    State(state): State<HttpAppState>,
    AxumPath(resource_id): AxumPath<String>,
    V2Query(query): V2Query<V2TopologyQuery>,
) -> Response {
    dispatch_network_domain_topology(state, resource_id, query).await
}

#[utoipa::path(
    get,
    path = "/api/v2/topology/cloud-network",
    tag = "v2-cloud-network",
    summary = "云账号/地域 → VPC → 对等连接/云联网拓扑图",
    params(V2TopologyQuery),
    responses(
        (status = 200, description = "拓扑图", body = V2Envelope<V2Graph>),
        (status = 400, description = "查询参数非法"),
    )
)]
pub(super) async fn get_v2_cloud_network_topology(
    State(state): State<HttpAppState>,
    V2Query(query): V2Query<V2TopologyQuery>,
) -> Response {
    if let Err(resp) = ensure_tenant_present(query.tenant.as_deref()) {
        return resp;
    }
    for (name, value) in [
        ("tenant", query.tenant.as_deref()),
        ("cloud_account", query.cloud_account.as_deref()),
        ("region", query.region.as_deref()),
    ] {
        if let Err(resp) = ensure_non_empty_param(name, value) {
            return resp;
        }
    }
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };
    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            v2_cloud_network_graph_response(store.clone(), resolved, query).await
        }
        TopologyMonolith::PostgresMock(store) => {
            v2_cloud_network_graph_response(store.clone(), resolved, query).await
        }
        TopologyMonolith::PostgresLive(store) => {
            v2_cloud_network_graph_response(store.clone(), resolved, query).await
        }
    }
}

async fn v2_cloud_network_graph_response<S>(
    store: S,
    resolved: Resolved,
    query: V2TopologyQuery,
) -> Response
where
    S: Clone
        + AsyncCatalogStore
        + AsyncRuntimeStore
        + AsyncGovernanceStore
        + AsyncCloudNetworkStore,
{
    let tenant = match resolve_v2_tenant(&store, &resolved, query.tenant.as_deref()).await {
        Ok(Some(tenant)) => tenant,
        Ok(None) => {
            return ok_item(V2Graph {
                nodes: Vec::new(),
                edges: Vec::new(),
            });
        }
        Err(resp) => return resp,
    };
    audit_v2("topology", "cloud_network_topology", tenant.id, None);
    match build_cloud_network_v2_graph(&store, tenant.id, &query).await {
        Ok(graph) => ok_item(graph),
        Err(resp) => resp,
    }
}

async fn build_cloud_network_v2_graph<S>(
    store: &S,
    tenant: TenantId,
    query: &V2TopologyQuery,
) -> Result<V2Graph, Response>
where
    S: AsyncCloudNetworkStore + AsyncCatalogStore + AsyncGovernanceStore,
{
    let mut nodes: BTreeMap<String, V2GraphNode> = BTreeMap::new();
    let mut edges: BTreeMap<String, V2GraphEdge> = BTreeMap::new();

    let mut domains = Vec::new();
    let mut offset = 0u32;
    loop {
        let batch =
            AsyncCatalogStore::list_network_domains(store, tenant, Page { limit: 500, offset })
                .await
                .map_err(|err| json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
        let len = batch.len();
        domains.extend(batch);
        if len < 500 {
            break;
        }
        offset += 500;
    }
    domains.retain(|domain| {
        domain.stale_at.is_none()
            && query
                .cloud_account
                .as_deref()
                .is_none_or(|account| domain.cloud_account.as_deref() == Some(account))
            && query
                .region
                .as_deref()
                .is_none_or(|region| domain.region.as_deref() == Some(region))
    });
    let domains_by_id: BTreeMap<Uuid, NetworkDomain> = domains
        .iter()
        .cloned()
        .map(|domain| (domain.network_domain_id, domain))
        .collect();
    let account_matches = |domain_account: Option<&str>, account: Option<&str>| -> bool {
        match (domain_account, account) {
            (Some(have), Some(want)) => have == want || have.ends_with(&format!(":{want}")),
            (_, None) => true,
            (None, Some(_)) => false,
        }
    };
    let resolve_domain =
        |external_ref: Option<&str>, account: Option<&str>, region: Option<&str>| -> Option<Uuid> {
            let external_ref = external_ref?.trim();
            if external_ref.is_empty() {
                return None;
            }
            let candidates: Vec<&NetworkDomain> = domains
                .iter()
                .filter(|domain| domain.external_ref.as_deref() == Some(external_ref))
                .collect();
            if candidates.is_empty() {
                return None;
            }
            candidates
                .iter()
                .find(|domain| {
                    account_matches(domain.cloud_account.as_deref(), account)
                        && region.is_none_or(|region| domain.region.as_deref() == Some(region))
                })
                .or_else(|| {
                    candidates
                        .iter()
                        .find(|domain| account_matches(domain.cloud_account.as_deref(), account))
                })
                .or_else(|| {
                    region.and_then(|region| {
                        candidates
                            .iter()
                            .find(|domain| domain.region.as_deref() == Some(region))
                    })
                })
                .map(|domain| domain.network_domain_id)
                .or_else(|| candidates.first().map(|domain| domain.network_domain_id))
        };
    let add_domain_placeholder = |nodes: &mut BTreeMap<String, V2GraphNode>,
                                  external_ref: &str,
                                  account: Option<String>,
                                  region: Option<String>|
     -> String {
        let id = format!("network_domain:external:{external_ref}");
        add_node(
            nodes,
            V2GraphNode {
                id: id.clone(),
                resource_type: "network_domain",
                resource_id: None,
                label: external_ref.to_string(),
                cloud_account: account,
                region,
                zone: None,
                status: None,
                properties: json!({
                    "external_ref": external_ref,
                    "resolved": false,
                }),
            },
        );
        id
    };

    for domain in &domains {
        if let Some(account) = domain.cloud_account.clone() {
            let account_node_id = format!("cloud_account:{account}");
            add_node(
                &mut nodes,
                V2GraphNode {
                    id: account_node_id.clone(),
                    resource_type: "cloud_account",
                    resource_id: None,
                    label: account.clone(),
                    cloud_account: Some(account.clone()),
                    region: None,
                    zone: None,
                    status: None,
                    properties: json!({}),
                },
            );
            if let Some(region) = domain.region.clone() {
                let region_node_id = format!("cloud_region:{account}:{region}");
                add_node(
                    &mut nodes,
                    V2GraphNode {
                        id: region_node_id.clone(),
                        resource_type: "cloud_region",
                        resource_id: None,
                        label: region.clone(),
                        cloud_account: Some(account.clone()),
                        region: Some(region.clone()),
                        zone: None,
                        status: None,
                        properties: json!({}),
                    },
                );
                add_edge(
                    &mut edges,
                    graph_edge(
                        "cloud_account_region",
                        account_node_id,
                        region_node_id.clone(),
                        None,
                    ),
                );
                add_edge(
                    &mut edges,
                    graph_edge(
                        "region_contains_domain",
                        region_node_id,
                        node_id("network_domain", domain.network_domain_id),
                        None,
                    ),
                );
            }
        }
        add_node(
            &mut nodes,
            V2GraphNode {
                id: node_id("network_domain", domain.network_domain_id),
                resource_type: "network_domain",
                resource_id: Some(domain.network_domain_id),
                label: domain.name.clone(),
                cloud_account: domain.cloud_account.clone(),
                region: domain.region.clone(),
                zone: None,
                status: None,
                properties: json!({
                    "external_ref": domain.external_ref,
                    "cidr": domain.cidr,
                }),
            },
        );
    }

    let peerings: Vec<VpcPeering> =
        load_docs::<VpcPeering, _>(store, CloudTable::VpcPeering, tenant)
            .await?
            .into_iter()
            .filter(|peering| {
                peering.stale_at.is_none()
                    && query
                        .cloud_account
                        .as_deref()
                        .is_none_or(|account| peering.cloud_account.as_deref() == Some(account))
                    && query.region.as_deref().is_none_or(|region| {
                        peering.vpc_region.as_deref() == Some(region)
                            || peering.peer_region.as_deref() == Some(region)
                    })
            })
            .collect();
    for peering in &peerings {
        let peering_node_id = node_id("vpc_peering", peering.vpc_peering_id);
        add_node(
            &mut nodes,
            V2GraphNode {
                id: peering_node_id.clone(),
                resource_type: "vpc_peering",
                resource_id: Some(peering.vpc_peering_id),
                label: peering.name.clone(),
                cloud_account: peering.cloud_account.clone(),
                region: peering.vpc_region.clone(),
                zone: None,
                status: peering.status.clone(),
                properties: json!({
                    "external_ref": peering.external_ref,
                    "vpc_external_ref": peering.vpc_external_ref,
                    "peer_vpc_external_ref": peering.peer_vpc_external_ref,
                    "peer_region": peering.peer_region,
                    "peer_account_external_id": peering.peer_account_external_id,
                }),
            },
        );
        let local_domain = peering
            .local_domain_id
            .filter(|id| domains_by_id.contains_key(id))
            .or_else(|| {
                resolve_domain(
                    peering.vpc_external_ref.as_deref(),
                    peering.vpc_account_external_id.as_deref(),
                    peering.vpc_region.as_deref(),
                )
            });
        let local_node = if let Some(local_domain) = local_domain {
            Some(node_id("network_domain", local_domain))
        } else {
            peering
                .vpc_external_ref
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(|external_ref| {
                    add_domain_placeholder(
                        &mut nodes,
                        external_ref,
                        peering.vpc_account_external_id.clone(),
                        peering.vpc_region.clone(),
                    )
                })
        };
        if let Some(local_node) = local_node {
            add_edge(
                &mut edges,
                graph_edge(
                    "vpc_peering_local_domain",
                    local_node,
                    peering_node_id.clone(),
                    None,
                ),
            );
        }
        let peer_domain = peering
            .peer_domain_id
            .filter(|id| domains_by_id.contains_key(id))
            .or_else(|| {
                resolve_domain(
                    peering.peer_vpc_external_ref.as_deref(),
                    peering.peer_account_external_id.as_deref(),
                    peering.peer_region.as_deref(),
                )
            });
        let peer_node = if let Some(peer_domain) = peer_domain {
            Some(node_id("network_domain", peer_domain))
        } else {
            peering
                .peer_vpc_external_ref
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(|external_ref| {
                    add_domain_placeholder(
                        &mut nodes,
                        external_ref,
                        peering.peer_account_external_id.clone(),
                        peering.peer_region.clone(),
                    )
                })
        };
        if let Some(peer_node) = peer_node {
            add_edge(
                &mut edges,
                graph_edge(
                    "vpc_peering_peer_domain",
                    peering_node_id,
                    peer_node,
                    Some(peering.peer_region.clone().unwrap_or_default()),
                ),
            );
        }
    }

    let cloud_networks: Vec<CloudNetwork> =
        load_docs::<CloudNetwork, _>(store, CloudTable::CloudNetwork, tenant)
            .await?
            .into_iter()
            .filter(|network| {
                network.stale_at.is_none()
                    && query
                        .cloud_account
                        .as_deref()
                        .is_none_or(|account| network.cloud_account.as_deref() == Some(account))
            })
            .collect();
    let attachments: Vec<CloudNetworkAttachment> =
        load_docs(store, CloudTable::CloudNetworkAttachment, tenant).await?;
    for network in &cloud_networks {
        let network_node_id = node_id("cloud_network", network.cloud_network_id);
        add_node(
            &mut nodes,
            V2GraphNode {
                id: network_node_id.clone(),
                resource_type: "cloud_network",
                resource_id: Some(network.cloud_network_id),
                label: network.name.clone(),
                cloud_account: network.cloud_account.clone(),
                region: None,
                zone: None,
                status: network.status.clone(),
                properties: json!({
                    "external_ref": network.external_ref,
                    "route_mode": network.route_mode,
                    "bandwidth_mode": network.bandwidth_mode,
                }),
            },
        );
        for attachment in attachments.iter().filter(|attachment| {
            attachment.cloud_network_id == network.cloud_network_id
                && attachment.validity.valid_to.is_none()
        }) {
            let target_domain = attachment
                .target_resource_id
                .filter(|id| domains_by_id.contains_key(id))
                .or_else(|| {
                    resolve_domain(
                        Some(&attachment.instance_external_ref),
                        attachment.instance_account_external_id.as_deref(),
                        attachment.instance_region.as_deref(),
                    )
                });
            let is_vpc_attachment = attachment.instance_type.eq_ignore_ascii_case("vpc")
                || attachment.target_resource_type == Some(ResourceType::NetworkDomain);
            if is_vpc_attachment {
                let target_node = if let Some(domain_id) = target_domain {
                    node_id("network_domain", domain_id)
                } else {
                    add_domain_placeholder(
                        &mut nodes,
                        &attachment.instance_external_ref,
                        attachment.instance_account_external_id.clone(),
                        attachment.instance_region.clone(),
                    )
                };
                add_edge(
                    &mut edges,
                    graph_edge(
                        "cloud_network_attachment",
                        network_node_id.clone(),
                        target_node,
                        Some(attachment.instance_external_ref.clone()),
                    ),
                );
            } else {
                let target_node_id = format!("cloud_network_target:{}", attachment.attachment_id);
                add_node(
                    &mut nodes,
                    V2GraphNode {
                        id: target_node_id.clone(),
                        resource_type: "cloud_network_attachment_target",
                        resource_id: attachment.target_resource_id,
                        label: attachment
                            .instance_name
                            .clone()
                            .unwrap_or_else(|| attachment.instance_external_ref.clone()),
                        cloud_account: attachment.instance_account_external_id.clone(),
                        region: attachment.instance_region.clone(),
                        zone: None,
                        status: attachment.status.clone(),
                        properties: json!({
                            "instance_type": attachment.instance_type,
                            "instance_external_ref": attachment.instance_external_ref,
                        }),
                    },
                );
                add_edge(
                    &mut edges,
                    graph_edge(
                        "cloud_network_attachment",
                        network_node_id.clone(),
                        target_node_id,
                        None,
                    ),
                );
            }
        }
    }

    Ok(V2Graph {
        nodes: nodes.into_values().collect(),
        edges: edges.into_values().collect(),
    })
}

// 保留未用导入的类型引用，避免因字段裁剪导致的警告。
#[allow(dead_code)]
fn _v2_types_used(_: CloudNetworkAttachmentCandidate, _: HostNetAssoc, _: PublicAddressKind) {}
