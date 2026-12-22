//! 云资产拓扑第一梯队 V2 查询与拓扑接口（§5.7）。
//!
//! 所有字段统一 `snake_case`，分页采用 cursor 分页：
//! `{ "status": "ok", "data": { "items": [...], "next_cursor": "...|null" } }`。

use std::collections::{BTreeMap, BTreeSet};

use atlas_domain::{
    CloudNetwork, CloudNetworkAttachment, CloudNetworkAttachmentCandidate, HostNetAssoc,
    NatGateway, NetworkAcl, NetworkAclAssociation, NetworkDomain, NetworkInterface, NetworkSegment,
    PublicAddress, PublicAddressBinding, PublicAddressKind, ResourceType, RulesState,
    SecurityGroup, SecurityGroupBinding, TenantId, VpcPeering,
};
use atlas_storage::{
    AsyncCatalogStore, AsyncCloudNetworkStore, AsyncGovernanceStore, AsyncRuntimeStore, CloudTable,
    Page,
};
use axum::{
    Json,
    extract::{Path as AxumPath, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::{HttpAppState, Resolved, json_error, resolve_tenant_id, tenant_error};
use crate::TopologyMonolith;
use crate::cli::parse_uuid_arg;

// ---------------------------------------------------------------------------
// 查询参数与 DTO
// ---------------------------------------------------------------------------

/// IP 过滤集合的上限：单个 `private_ip` / `address` 参数最多接收这么多地址。
/// 归因侧（BFF）按这个上限分批，避免 GET URL 被无限拉长。
const MAX_IP_FILTER_ITEMS: usize = 200;

#[derive(Debug, Clone, Default, Deserialize)]
pub(super) struct V2ListQuery {
    pub(super) tenant: Option<String>,
    cloud_account: Option<String>,
    region: Option<String>,
    zone: Option<String>,
    status: Option<String>,
    src_resource_id: Option<String>,
    address_kind: Option<String>,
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

#[derive(Debug, Clone, Serialize)]
struct V2Envelope<T: Serialize> {
    status: &'static str,
    data: T,
}

#[derive(Debug, Clone, Serialize)]
struct V2ListPage<T: Serialize> {
    items: Vec<T>,
    next_cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct V2Identity {
    resource_id: Uuid,
    src_resource_id: String,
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
    rules_state: RulesState,
}

#[derive(Debug, Clone, Serialize)]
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
    region_name: Option<String>,
    description: Option<String>,
    created_time: Option<DateTime<Utc>>,
    tags: Option<Vec<atlas_domain::CloudTag>>,
    private_ips: Vec<atlas_domain::NetworkInterfacePrivateIp>,
    ipv6_addresses: Vec<String>,
    security_group_external_refs: Vec<String>,
    security_group_ids: Vec<Uuid>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    security_group_names: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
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
    description: Option<String>,
    created_time: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize)]
struct CloudNetworkAttachmentSummary {
    attachment_id: Uuid,
    external_ref: String,
    instance_type: String,
    instance_external_ref: String,
    instance_name: Option<String>,
    instance_region: Option<String>,
    instance_account_external_id: Option<String>,
    status: Option<String>,
    target_resource_type: Option<ResourceType>,
    target_resource_id: Option<Uuid>,
    valid_from: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
struct CloudNetworkV2 {
    #[serde(flatten)]
    identity: V2Identity,
    external_ref: String,
    owner_account_external_id: Option<String>,
    bandwidth_mode: Option<String>,
    route_mode: Option<String>,
    description: Option<String>,
    created_time: Option<DateTime<Utc>>,
    tags: Option<Vec<atlas_domain::CloudTag>>,
    attachments: Vec<CloudNetworkAttachmentSummary>,
}

#[derive(Debug, Clone, Serialize)]
struct SecurityGroupBindingSummary {
    binding_id: Uuid,
    target_resource_type: ResourceType,
    target_resource_id: Option<Uuid>,
    target_external_ref: String,
    observed_at: DateTime<Utc>,
    valid_from: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
struct SecurityGroupV2 {
    #[serde(flatten)]
    identity: V2Identity,
    external_ref: String,
    description: Option<String>,
    region_name: Option<String>,
    resource_group_external_ref: Option<String>,
    created_time: Option<DateTime<Utc>>,
    tags: Option<Vec<atlas_domain::CloudTag>>,
    bindings: Vec<SecurityGroupBindingSummary>,
}

#[derive(Debug, Clone, Serialize)]
struct NatGatewayV2 {
    #[serde(flatten)]
    identity: V2Identity,
    external_ref: String,
    vpc_external_ref: Option<String>,
    network_domain_id: Option<Uuid>,
    region_name: Option<String>,
    nat_type: Option<String>,
    spec: Option<String>,
    bandwidth_mbps: Option<i64>,
    public_ip_addresses: Vec<String>,
    security_group_external_refs: Vec<String>,
    description: Option<String>,
    created_time: Option<DateTime<Utc>>,
    tags: Option<Vec<atlas_domain::CloudTag>>,
}

#[derive(Debug, Clone, Serialize)]
struct SegmentSummary {
    network_segment_id: Uuid,
    external_ref: Option<String>,
    name: String,
    cidr: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct NetworkAclAssociationSummary {
    association_id: Uuid,
    network_segment_id: Uuid,
    segment: Option<SegmentSummary>,
    valid_from: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
struct NetworkAclV2 {
    #[serde(flatten)]
    identity: V2Identity,
    external_ref: String,
    vpc_external_ref: Option<String>,
    network_domain_id: Option<Uuid>,
    region_name: Option<String>,
    reported_subnet_external_refs: Vec<String>,
    description: Option<String>,
    created_time: Option<DateTime<Utc>>,
    tags: Option<Vec<atlas_domain::CloudTag>>,
    associations: Vec<NetworkAclAssociationSummary>,
}

#[derive(Debug, Clone, Serialize)]
struct PublicAddressBindingSummary {
    binding_id: Uuid,
    target_resource_type: ResourceType,
    target_resource_id: Option<Uuid>,
    target_external_ref: String,
    target_private_address: Option<String>,
    observed_at: DateTime<Utc>,
    valid_from: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
struct PublicAddressV2 {
    #[serde(flatten)]
    identity: V2Identity,
    identity_key: String,
    external_ref: Option<String>,
    address: String,
    address_kind: &'static str,
    address_family: &'static str,
    reported_status: Option<String>,
    provider: Option<String>,
    charge_type: Option<String>,
    bandwidth_mbps: Option<i64>,
    created_time: Option<DateTime<Utc>>,
    tags: Option<Vec<atlas_domain::CloudTag>>,
    binding: Option<PublicAddressBindingSummary>,
}

// ---------------------------------------------------------------------------
// 文档读取与过滤
// ---------------------------------------------------------------------------

trait V2Doc: DeserializeOwned {
    fn resource_id(&self) -> Uuid;
    fn resource_type(&self) -> &'static str;
    fn src_resource_id(&self) -> String;
    fn resource_name(&self) -> String;
    fn cloud_account(&self) -> Option<&str>;
    fn region(&self) -> Option<&str>;
    fn zone(&self) -> Option<&str>;
    fn status_value(&self) -> Option<String>;
    fn created_at(&self) -> DateTime<Utc>;
    fn last_inventory_at(&self) -> DateTime<Utc>;
    fn updated_at(&self) -> DateTime<Utc>;
    fn stale_at(&self) -> Option<DateTime<Utc>>;
    fn rules_state(&self) -> RulesState;

    fn identity(&self) -> V2Identity {
        V2Identity {
            resource_id: self.resource_id(),
            src_resource_id: self.src_resource_id(),
            resource_type: self.resource_type(),
            resource_name: self.resource_name(),
            cloud_account: self.cloud_account().map(str::to_string),
            region: self.region().map(str::to_string),
            zone: self.zone().map(str::to_string),
            status: self.status_value(),
            first_seen_at: self.created_at(),
            last_seen_at: self.last_inventory_at(),
            updated_at: self.updated_at(),
            deleted: self.stale_at().is_some(),
            deleted_at: self.stale_at(),
            rules_state: self.rules_state(),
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

impl V2Doc for VpcPeering {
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
    fn resource_id(&self) -> Uuid {
        self.public_address_id
    }
    fn resource_type(&self) -> &'static str {
        "public_address"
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

fn matches_filters<T: V2Doc>(doc: &T, query: &V2ListQuery) -> bool {
    if let Some(account) = query.cloud_account.as_deref()
        && doc.cloud_account() != Some(account)
    {
        return false;
    }
    if let Some(region) = query.region.as_deref()
        && doc.region() != Some(region)
    {
        return false;
    }
    if let Some(zone) = query.zone.as_deref()
        && doc.zone() != Some(zone)
    {
        return false;
    }
    if let Some(status) = query.status.as_deref()
        && doc.status_value().as_deref() != Some(status)
    {
        return false;
    }
    if let Some(src) = query.src_resource_id.as_deref()
        && doc.src_resource_id() != src
    {
        return false;
    }
    true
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

fn filter_and_page<T: V2Doc>(
    mut docs: Vec<T>,
    query: &V2ListQuery,
    extra: impl Fn(&T) -> bool,
) -> (Vec<T>, Option<String>) {
    let limit = query.limit.unwrap_or(50).clamp(1, 500) as usize;
    let cursor = query
        .cursor
        .as_deref()
        .and_then(|value| Uuid::parse_str(value.trim()).ok());
    docs.retain(|doc| {
        !doc.stale_at().is_some()
            && extra(doc)
            && matches_filters(doc, query)
            && cursor.is_none_or(|cursor| doc.resource_id() > cursor)
    });
    docs.sort_by_key(|doc| doc.resource_id());
    let has_more = docs.len() > limit;
    if has_more {
        docs.truncate(limit);
    }
    let next_cursor = if has_more {
        docs.last().map(|doc| doc.resource_id().to_string())
    } else {
        None
    };
    (docs, next_cursor)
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
    store: &S,
    resolved: &Resolved,
    raw: Option<&str>,
) -> Result<Option<TenantId>, Response>
where
    S: AsyncCatalogStore,
{
    if let Some(tenant) = resolve_tenant_id(resolved, raw) {
        return Ok(Some(tenant));
    }
    let hosts = AsyncCatalogStore::list_all_hosts(
        store,
        Page {
            limit: 1,
            offset: 0,
        },
    )
    .await
    .map_err(|err| json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
    Ok(hosts.into_iter().next().map(|host| host.tenant_id))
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
        identity: doc.identity(),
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

async fn v2_list_network_interfaces<S>(store: S, tenant: TenantId, query: V2ListQuery) -> Response
where
    S: AsyncCloudNetworkStore + AsyncCatalogStore,
{
    let network_domain_id =
        match parse_uuid_filter("network_domain_id", query.network_domain_id.as_deref()) {
            Ok(value) => value,
            Err(resp) => return resp,
        };
    let network_segment_id =
        match parse_uuid_filter("network_segment_id", query.network_segment_id.as_deref()) {
            Ok(value) => value,
            Err(resp) => return resp,
        };
    let attached_host_id =
        match parse_uuid_filter("attached_host_id", query.attached_host_id.as_deref()) {
            Ok(value) => value,
            Err(resp) => return resp,
        };
    let private_ip = match parse_ip_filter("private_ip", query.private_ip.as_deref()) {
        Ok(value) => value,
        Err(resp) => return resp,
    };
    let subnet_external_ref =
        match parse_text_filter("subnet_external_ref", query.subnet_external_ref.as_deref()) {
            Ok(value) => value,
            Err(resp) => return resp,
        };
    let vpc_external_ref =
        match parse_text_filter("vpc_external_ref", query.vpc_external_ref.as_deref()) {
            Ok(value) => value,
            Err(resp) => return resp,
        };
    let docs: Vec<NetworkInterface> =
        match load_docs(&store, CloudTable::NetworkInterface, tenant).await {
            Ok(docs) => docs,
            Err(resp) => return resp,
        };
    let bindings: Vec<SecurityGroupBinding> =
        load_docs(&store, CloudTable::SecurityGroupBinding, tenant)
            .await
            .unwrap_or_default();
    let sg_map = open_sg_bindings(&bindings);
    let (sg_names, host_names, segment_names) = network_interface_names(&store, tenant).await;
    let (docs, next) = filter_and_page(docs, &query, |doc| {
        if let Some(id) = network_domain_id
            && doc.network_domain_id != Some(id)
        {
            return false;
        }
        if let Some(id) = network_segment_id
            && doc.network_segment_id != Some(id)
        {
            return false;
        }
        if let Some(id) = attached_host_id
            && doc.attached_host_id != Some(id)
        {
            return false;
        }
        if let Some(ips) = private_ip.as_ref()
            && !doc
                .private_ips
                .iter()
                .any(|item| ips.contains(item.address.as_str()))
        {
            return false;
        }
        if let Some(reference) = subnet_external_ref.as_deref()
            && doc.subnet_external_ref.as_deref() != Some(reference)
        {
            return false;
        }
        if let Some(reference) = vpc_external_ref.as_deref()
            && doc.vpc_external_ref.as_deref() != Some(reference)
        {
            return false;
        }
        true
    });
    ok_page(
        docs.into_iter()
            .map(|doc| network_interface_dto(doc, &sg_map, &sg_names, &host_names, &segment_names))
            .collect(),
        next,
    )
}

async fn v2_get_network_interface<S>(store: S, tenant: TenantId, id: Uuid) -> Response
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
        doc,
        &sg_map,
        &sg_names,
        &host_names,
        &segment_names,
    ))
}

fn vpc_peering_dto(doc: VpcPeering) -> VpcPeeringV2 {
    VpcPeeringV2 {
        identity: doc.identity(),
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
        description: doc.description,
        created_time: doc.created_time,
    }
}

async fn v2_list_vpc_peerings<S>(store: S, tenant: TenantId, query: V2ListQuery) -> Response
where
    S: AsyncCloudNetworkStore,
{
    let docs: Vec<VpcPeering> = match load_docs(&store, CloudTable::VpcPeering, tenant).await {
        Ok(docs) => docs,
        Err(resp) => return resp,
    };
    let (docs, next) = filter_and_page(docs, &query, |_| true);
    ok_page(docs.into_iter().map(vpc_peering_dto).collect(), next)
}

async fn v2_get_vpc_peering<S>(store: S, tenant: TenantId, id: Uuid) -> Response
where
    S: AsyncCloudNetworkStore,
{
    match get_doc::<VpcPeering, _>(&store, CloudTable::VpcPeering, tenant, id).await {
        Ok(Some(doc)) => ok_item(vpc_peering_dto(doc)),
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
        target_resource_type: attachment.target_resource_type,
        target_resource_id: attachment.target_resource_id,
        valid_from: attachment.validity.valid_from,
    }
}

fn cloud_network_dto(
    doc: CloudNetwork,
    attachments: Vec<CloudNetworkAttachmentSummary>,
) -> CloudNetworkV2 {
    CloudNetworkV2 {
        identity: doc.identity(),
        external_ref: doc.external_ref,
        owner_account_external_id: doc.owner_account_external_id,
        bandwidth_mode: doc.bandwidth_mode,
        route_mode: doc.route_mode,
        description: doc.description,
        created_time: doc.created_time,
        tags: doc.tags,
        attachments,
    }
}

fn attachments_by_network(
    rows: Vec<CloudNetworkAttachment>,
) -> BTreeMap<Uuid, Vec<CloudNetworkAttachmentSummary>> {
    let mut map: BTreeMap<Uuid, Vec<CloudNetworkAttachmentSummary>> = BTreeMap::new();
    for row in rows {
        if row.validity.valid_to.is_some() {
            continue;
        }
        let network_id = row.cloud_network_id;
        map.entry(network_id)
            .or_default()
            .push(cloud_network_attachment_summary(row));
    }
    map
}

async fn v2_list_cloud_networks<S>(store: S, tenant: TenantId, query: V2ListQuery) -> Response
where
    S: AsyncCloudNetworkStore,
{
    let docs: Vec<CloudNetwork> = match load_docs(&store, CloudTable::CloudNetwork, tenant).await {
        Ok(docs) => docs,
        Err(resp) => return resp,
    };
    let attachments: Vec<CloudNetworkAttachment> =
        load_docs(&store, CloudTable::CloudNetworkAttachment, tenant)
            .await
            .unwrap_or_default();
    let mut attachment_map = attachments_by_network(attachments);
    let (docs, next) = filter_and_page(docs, &query, |_| true);
    ok_page(
        docs.into_iter()
            .map(|doc| {
                let id = doc.cloud_network_id;
                let items = attachment_map.remove(&id).unwrap_or_default();
                cloud_network_dto(doc, items)
            })
            .collect(),
        next,
    )
}

async fn v2_get_cloud_network<S>(store: S, tenant: TenantId, id: Uuid) -> Response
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
    let mut attachment_map = attachments_by_network(attachments);
    let items = attachment_map.remove(&id).unwrap_or_default();
    ok_item(cloud_network_dto(doc, items))
}

fn security_group_binding_summary(binding: SecurityGroupBinding) -> SecurityGroupBindingSummary {
    SecurityGroupBindingSummary {
        binding_id: binding.binding_id,
        target_resource_type: binding.target_resource_type,
        target_resource_id: binding.target_resource_id,
        target_external_ref: binding.target_external_ref,
        observed_at: binding.observed_at,
        valid_from: binding.validity.valid_from,
    }
}

fn bindings_by_security_group(
    rows: Vec<SecurityGroupBinding>,
) -> BTreeMap<Uuid, Vec<SecurityGroupBindingSummary>> {
    let mut map: BTreeMap<Uuid, Vec<SecurityGroupBindingSummary>> = BTreeMap::new();
    for row in rows {
        if row.validity.valid_to.is_some() {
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
    doc: SecurityGroup,
    bindings: Vec<SecurityGroupBindingSummary>,
) -> SecurityGroupV2 {
    SecurityGroupV2 {
        identity: doc.identity(),
        external_ref: doc.external_ref,
        description: doc.description,
        region_name: doc.region_name,
        resource_group_external_ref: doc.resource_group_external_ref,
        created_time: doc.created_time,
        tags: doc.tags,
        bindings,
    }
}

async fn v2_list_security_groups<S>(store: S, tenant: TenantId, query: V2ListQuery) -> Response
where
    S: AsyncCloudNetworkStore,
{
    let docs: Vec<SecurityGroup> = match load_docs(&store, CloudTable::SecurityGroup, tenant).await
    {
        Ok(docs) => docs,
        Err(resp) => return resp,
    };
    let bindings: Vec<SecurityGroupBinding> =
        load_docs(&store, CloudTable::SecurityGroupBinding, tenant)
            .await
            .unwrap_or_default();
    let mut binding_map = bindings_by_security_group(bindings);
    let (docs, next) = filter_and_page(docs, &query, |_| true);
    ok_page(
        docs.into_iter()
            .map(|doc| {
                let id = doc.security_group_id;
                let items = binding_map.remove(&id).unwrap_or_default();
                security_group_dto(doc, items)
            })
            .collect(),
        next,
    )
}

async fn v2_get_security_group<S>(store: S, tenant: TenantId, id: Uuid) -> Response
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
    let mut binding_map = bindings_by_security_group(bindings);
    let items = binding_map.remove(&id).unwrap_or_default();
    ok_item(security_group_dto(doc, items))
}

fn nat_gateway_dto(doc: NatGateway) -> NatGatewayV2 {
    NatGatewayV2 {
        identity: doc.identity(),
        external_ref: doc.external_ref,
        vpc_external_ref: doc.vpc_external_ref,
        network_domain_id: doc.network_domain_id,
        region_name: doc.region_name,
        nat_type: doc.nat_type,
        spec: doc.spec,
        bandwidth_mbps: doc.bandwidth_mbps,
        public_ip_addresses: doc.public_ip_addresses,
        security_group_external_refs: doc.security_group_external_refs,
        description: doc.description,
        created_time: doc.created_time,
        tags: doc.tags,
    }
}

async fn v2_list_nat_gateways<S>(store: S, tenant: TenantId, query: V2ListQuery) -> Response
where
    S: AsyncCloudNetworkStore,
{
    let docs: Vec<NatGateway> = match load_docs(&store, CloudTable::NatGateway, tenant).await {
        Ok(docs) => docs,
        Err(resp) => return resp,
    };
    let (docs, next) = filter_and_page(docs, &query, |_| true);
    ok_page(docs.into_iter().map(nat_gateway_dto).collect(), next)
}

async fn v2_get_nat_gateway<S>(store: S, tenant: TenantId, id: Uuid) -> Response
where
    S: AsyncCloudNetworkStore,
{
    match get_doc::<NatGateway, _>(&store, CloudTable::NatGateway, tenant, id).await {
        Ok(Some(doc)) => ok_item(nat_gateway_dto(doc)),
        Ok(None) => json_error(StatusCode::NOT_FOUND, format!("nat gateway {id} not found")),
        Err(resp) => resp,
    }
}

fn acl_associations(
    rows: Vec<NetworkAclAssociation>,
    segments: &BTreeMap<Uuid, SegmentSummary>,
) -> BTreeMap<Uuid, Vec<NetworkAclAssociationSummary>> {
    let mut map: BTreeMap<Uuid, Vec<NetworkAclAssociationSummary>> = BTreeMap::new();
    for row in rows {
        if row.validity.valid_to.is_some() {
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
            });
    }
    map
}

fn network_acl_dto(
    doc: NetworkAcl,
    associations: Vec<NetworkAclAssociationSummary>,
) -> NetworkAclV2 {
    NetworkAclV2 {
        identity: doc.identity(),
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

async fn v2_list_network_acls<S>(store: S, tenant: TenantId, query: V2ListQuery) -> Response
where
    S: AsyncCloudNetworkStore + AsyncCatalogStore,
{
    let docs: Vec<NetworkAcl> = match load_docs(&store, CloudTable::NetworkAcl, tenant).await {
        Ok(docs) => docs,
        Err(resp) => return resp,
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
    let mut association_map = acl_associations(associations, &segments);
    let (docs, next) = filter_and_page(docs, &query, |_| true);
    ok_page(
        docs.into_iter()
            .map(|doc| {
                let id = doc.network_acl_id;
                let items = association_map.remove(&id).unwrap_or_default();
                network_acl_dto(doc, items)
            })
            .collect(),
        next,
    )
}

async fn v2_get_network_acl<S>(store: S, tenant: TenantId, id: Uuid) -> Response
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
    let mut association_map = acl_associations(associations, &segments);
    let items = association_map.remove(&id).unwrap_or_default();
    ok_item(network_acl_dto(doc, items))
}

fn public_address_dto(
    doc: PublicAddress,
    binding: Option<PublicAddressBinding>,
) -> PublicAddressV2 {
    let address_family = match doc.address_family {
        atlas_domain::AddressFamily::Ipv4 => "ipv4",
        atlas_domain::AddressFamily::Ipv6 => "ipv6",
    };
    let address_kind = doc.address_kind.as_str();
    PublicAddressV2 {
        identity: doc.identity(),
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
        }),
    }
}

fn open_binding_by_address(
    rows: Vec<PublicAddressBinding>,
) -> BTreeMap<Uuid, PublicAddressBinding> {
    rows.into_iter()
        .filter(|row| row.validity.valid_to.is_none())
        .map(|row| (row.public_address_id, row))
        .collect()
}

async fn v2_list_public_addresses<S>(store: S, tenant: TenantId, query: V2ListQuery) -> Response
where
    S: AsyncCloudNetworkStore,
{
    let address = match parse_ip_filter("address", query.address.as_deref()) {
        Ok(value) => value,
        Err(resp) => return resp,
    };
    let docs: Vec<PublicAddress> = match load_docs(&store, CloudTable::PublicAddress, tenant).await
    {
        Ok(docs) => docs,
        Err(resp) => return resp,
    };
    let bindings: Vec<PublicAddressBinding> =
        load_docs(&store, CloudTable::PublicAddressBinding, tenant)
            .await
            .unwrap_or_default();
    let mut binding_map = open_binding_by_address(bindings);
    let kind_filter = query.address_kind.clone();
    let (docs, next) = filter_and_page(docs, &query, |doc| {
        kind_filter
            .as_deref()
            .is_none_or(|kind| doc.address_kind.as_str() == kind)
            && address
                .as_ref()
                .is_none_or(|addresses| addresses.contains(doc.address.as_str()))
    });
    ok_page(
        docs.into_iter()
            .map(|doc| {
                let binding = binding_map.remove(&doc.public_address_id);
                public_address_dto(doc, binding)
            })
            .collect(),
        next,
    )
}

async fn v2_get_public_address<S>(store: S, tenant: TenantId, id: Uuid) -> Response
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
    let binding = open_binding_by_address(bindings).remove(&id);
    ok_item(public_address_dto(doc, binding))
}

// ---------------------------------------------------------------------------
// 路由分发
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
enum V2Kind {
    NetworkInterface,
    VpcPeering,
    CloudNetwork,
    SecurityGroup,
    NatGateway,
    NetworkAcl,
    PublicAddress,
}

async fn dispatch_list(state: HttpAppState, query: V2ListQuery, kind: V2Kind) -> Response {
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
    match kind {
        V2Kind::NetworkInterface => v2_list_network_interfaces(store, tenant, query).await,
        V2Kind::VpcPeering => v2_list_vpc_peerings(store, tenant, query).await,
        V2Kind::CloudNetwork => v2_list_cloud_networks(store, tenant, query).await,
        V2Kind::SecurityGroup => v2_list_security_groups(store, tenant, query).await,
        V2Kind::NatGateway => v2_list_nat_gateways(store, tenant, query).await,
        V2Kind::NetworkAcl => v2_list_network_acls(store, tenant, query).await,
        V2Kind::PublicAddress => v2_list_public_addresses(store, tenant, query).await,
    }
}

async fn dispatch_get(
    state: HttpAppState,
    resource_id: String,
    query: V2ListQuery,
    kind: V2Kind,
) -> Response {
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
    query: V2ListQuery,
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
    match kind {
        V2Kind::NetworkInterface => v2_get_network_interface(store, tenant, id).await,
        V2Kind::VpcPeering => v2_get_vpc_peering(store, tenant, id).await,
        V2Kind::CloudNetwork => v2_get_cloud_network(store, tenant, id).await,
        V2Kind::SecurityGroup => v2_get_security_group(store, tenant, id).await,
        V2Kind::NatGateway => v2_get_nat_gateway(store, tenant, id).await,
        V2Kind::NetworkAcl => v2_get_network_acl(store, tenant, id).await,
        V2Kind::PublicAddress => v2_get_public_address(store, tenant, id).await,
    }
}

pub(super) async fn get_network_interfaces(
    State(state): State<HttpAppState>,
    Query(query): Query<V2ListQuery>,
) -> Response {
    dispatch_list(state, query, V2Kind::NetworkInterface).await
}

pub(super) async fn get_network_interface(
    State(state): State<HttpAppState>,
    AxumPath(resource_id): AxumPath<String>,
    Query(query): Query<V2ListQuery>,
) -> Response {
    dispatch_get(state, resource_id, query, V2Kind::NetworkInterface).await
}

pub(super) async fn get_vpc_peerings(
    State(state): State<HttpAppState>,
    Query(query): Query<V2ListQuery>,
) -> Response {
    dispatch_list(state, query, V2Kind::VpcPeering).await
}

pub(super) async fn get_vpc_peering(
    State(state): State<HttpAppState>,
    AxumPath(resource_id): AxumPath<String>,
    Query(query): Query<V2ListQuery>,
) -> Response {
    dispatch_get(state, resource_id, query, V2Kind::VpcPeering).await
}

pub(super) async fn get_cloud_networks(
    State(state): State<HttpAppState>,
    Query(query): Query<V2ListQuery>,
) -> Response {
    dispatch_list(state, query, V2Kind::CloudNetwork).await
}

pub(super) async fn get_cloud_network(
    State(state): State<HttpAppState>,
    AxumPath(resource_id): AxumPath<String>,
    Query(query): Query<V2ListQuery>,
) -> Response {
    dispatch_get(state, resource_id, query, V2Kind::CloudNetwork).await
}

pub(super) async fn get_security_groups(
    State(state): State<HttpAppState>,
    Query(query): Query<V2ListQuery>,
) -> Response {
    dispatch_list(state, query, V2Kind::SecurityGroup).await
}

pub(super) async fn get_security_group(
    State(state): State<HttpAppState>,
    AxumPath(resource_id): AxumPath<String>,
    Query(query): Query<V2ListQuery>,
) -> Response {
    dispatch_get(state, resource_id, query, V2Kind::SecurityGroup).await
}

pub(super) async fn get_nat_gateways(
    State(state): State<HttpAppState>,
    Query(query): Query<V2ListQuery>,
) -> Response {
    dispatch_list(state, query, V2Kind::NatGateway).await
}

pub(super) async fn get_nat_gateway(
    State(state): State<HttpAppState>,
    AxumPath(resource_id): AxumPath<String>,
    Query(query): Query<V2ListQuery>,
) -> Response {
    dispatch_get(state, resource_id, query, V2Kind::NatGateway).await
}

pub(super) async fn get_network_acls(
    State(state): State<HttpAppState>,
    Query(query): Query<V2ListQuery>,
) -> Response {
    dispatch_list(state, query, V2Kind::NetworkAcl).await
}

pub(super) async fn get_network_acl(
    State(state): State<HttpAppState>,
    AxumPath(resource_id): AxumPath<String>,
    Query(query): Query<V2ListQuery>,
) -> Response {
    dispatch_get(state, resource_id, query, V2Kind::NetworkAcl).await
}

pub(super) async fn get_public_addresses(
    State(state): State<HttpAppState>,
    Query(query): Query<V2ListQuery>,
) -> Response {
    dispatch_list(state, query, V2Kind::PublicAddress).await
}

pub(super) async fn get_public_address(
    State(state): State<HttpAppState>,
    AxumPath(resource_id): AxumPath<String>,
    Query(query): Query<V2ListQuery>,
) -> Response {
    dispatch_get(state, resource_id, query, V2Kind::PublicAddress).await
}

// ---------------------------------------------------------------------------
// V2 拓扑图
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Deserialize)]
pub(super) struct V2TopologyQuery {
    pub(super) tenant: Option<String>,
    cloud_account: Option<String>,
    region: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct V2GraphNode {
    id: String,
    resource_type: &'static str,
    resource_id: Option<Uuid>,
    label: String,
    cloud_account: Option<String>,
    region: Option<String>,
    zone: Option<String>,
    status: Option<String>,
    properties: serde_json::Value,
}

#[derive(Debug, Clone, Serialize)]
struct V2GraphEdge {
    id: String,
    edge_type: &'static str,
    source: String,
    target: String,
    label: Option<String>,
    properties: serde_json::Value,
}

#[derive(Debug, Clone, Serialize)]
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
    let domain = match AsyncCatalogStore::get_network_domain(&store, domain_id).await {
        Ok(Some(domain)) if domain.tenant_id == tenant => domain,
        Ok(_) => {
            return json_error(
                StatusCode::NOT_FOUND,
                format!("network domain {domain_id} not found"),
            );
        }
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    };
    match build_network_domain_v2_graph(&store, tenant, domain, &query).await {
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

pub(super) async fn get_v2_network_domain_topology(
    State(state): State<HttpAppState>,
    AxumPath(resource_id): AxumPath<String>,
    Query(query): Query<V2TopologyQuery>,
) -> Response {
    dispatch_network_domain_topology(state, resource_id, query).await
}

pub(super) async fn get_v2_cloud_network_topology(
    State(state): State<HttpAppState>,
    Query(query): Query<V2TopologyQuery>,
) -> Response {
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
    match build_cloud_network_v2_graph(&store, tenant, &query).await {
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
