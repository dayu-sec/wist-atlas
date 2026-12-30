use atlas_api::{
    HostLifecycleFilter, TopologyQueryService, effective_private_ips, observed_physical_ips,
};
use atlas_domain::{
    AddressFamily, BusinessMembership, BusinessTargetKind, BusinessUnit, BusinessUnitOrigin,
    BusinessUnitState, Confidence, EffectiveSecureAccessIp, EndpointFilter, MembershipSource,
    NetworkLayer, PublicAddress, PublicAddressBinding, PublicAddressKind, ResourceType,
    SecureAccessAddressClass, SecureAccessAddressFamily, SecureAccessEvalMode,
    SecureAccessIpOrigin, SecureAccessMember, SecureAccessMemberSource, SecureAccessMemberState,
    SecureAccessSystem, SecureAccessTargetKind, SecureAccessUnit, SecureAccessUnitOrigin,
    SecureAccessUnitState, SoftwareInstance, TenantId, ValidityWindow,
};
use atlas_storage::{
    AsyncCatalogStore, AsyncCloudNetworkStore, AsyncGovernanceStore, AsyncRuntimeStore,
    AsyncSoftwareStore, CloudTable, Page, StorageResult,
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path as AxumPath, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
};
use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr};

use serde::Serialize;
use serde_json::json;
use uuid::Uuid;

use crate::TopologyMonolith;
use crate::cli::parse_uuid_arg;
use crate::graph::{
    HostProcessTopologyGraph, build_host_process_topology_graph_async,
    build_host_services_graph_async, build_network_domain_graph_async,
    build_network_topology_graph_async, build_service_topology_graph_async,
};
use crate::http_schema::*;
use crate::platform;
#[path = "http_library.rs"]
mod library;
#[path = "http_v2.rs"]
mod v2;
use crate::ingest_http::{MAX_INGEST_BODY_BYTES, ingest_atlas};
use library::{
    HostLibraryListHttpEnvelope, HostLibraryListHttpView, LibraryDeploymentHttpItem,
    LibraryDeploymentListHttpEnvelope, LibraryDeploymentListHttpView, LibraryGroupHttpItem,
    LibraryGroupListHttpEnvelope, LibraryGroupListHttpView, LibraryHostHttpItem,
    LibraryHostListHttpEnvelope, LibraryHostListHttpView, LibraryInstanceHttpItem,
    LibraryScanHttpItem, LibraryVersionCountHttpItem,
};
use utoipa::OpenApi as _;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

#[derive(Debug, Clone, Serialize, ToSchema)]
pub(crate) struct VisualizationEnvelope {
    #[schema(value_type = String)]
    pub(crate) status: &'static str,
    pub(crate) data: HostProcessTopologyGraph,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct HostTopologyHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: HostTopologyHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct HostProcessOverviewHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: HostProcessOverviewHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct HostProcessGroupsPageHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: HostProcessGroupsPageHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct HostTopologyHttpView {
    host: HostTopologyHostDto,
    #[schema(value_type = Option<HostRuntimeStateDoc>)]
    latest_runtime: Option<atlas_domain::HostRuntimeState>,
    #[schema(value_type = Vec<HostProcessGroupViewDoc>)]
    process_groups: Vec<atlas_domain::HostProcessGroupView>,
    #[schema(value_type = Vec<ProcessRuntimeStateDoc>)]
    processes: Vec<atlas_domain::ProcessRuntimeState>,
    #[schema(value_type = Vec<NetworkSegmentDoc>)]
    network_segments: Vec<atlas_domain::NetworkSegment>,
    #[schema(value_type = Vec<HostNetAssocDoc>)]
    network_assocs: Vec<atlas_domain::HostNetAssoc>,
    #[schema(value_type = Vec<HostServiceViewDoc>)]
    services: Vec<atlas_domain::HostServiceView>,
    #[schema(value_type = Vec<ContainerRuntimeDoc>)]
    containers: Vec<atlas_domain::ContainerRuntime>,
    /// 最近一次暴露面调查的扩展事实；没调查过的主机省略该字段。
    #[schema(value_type = Option<HostExposureFactDoc>)]
    exposure_fact: Option<atlas_domain::HostExposureExtendedFact>,
    #[schema(value_type = Vec<ResponsibilityAssignmentDoc>)]
    assignments: Vec<atlas_domain::ResponsibilityAssignment>,
    generated_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct HostServicesHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: HostServicesHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct HostServicesHttpView {
    host: HostTopologyHostDto,
    #[schema(value_type = Vec<HostServiceViewDoc>)]
    services: Vec<atlas_domain::HostServiceView>,
    generated_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct HostProcessOverviewHttpView {
    host: HostTopologyHostDto,
    total_processes: usize,
    total_groups: usize,
    #[schema(value_type = Vec<HostProcessGroupViewDoc>)]
    top_groups: Vec<atlas_domain::HostProcessGroupView>,
    truncated_group_count: usize,
    generated_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct HostProcessGroupsPageHttpView {
    host: HostTopologyHostDto,
    total_processes: usize,
    total_groups: usize,
    #[schema(value_type = Vec<HostProcessGroupViewDoc>)]
    groups: Vec<atlas_domain::HostProcessGroupView>,
    limit: usize,
    offset: usize,
    has_more: bool,
    generated_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct HostTopologyHostDto {
    id: Uuid,
    host_name: String,
    machine_id: Option<String>,
    os_name: Option<String>,
    os_version: Option<String>,
    arch: Option<String>,
    /// 云侧实例 ID。有它 = 这台机器是云上归并来的（或端侧认出了 instance-id）。
    cloud_instance_id: Option<String>,
    /// 云账号归属（`vendor:AccountId`）。只有云侧来源才有。
    cloud_account: Option<String>,
    /// 首个内网地址（`privateIps` 首项）；没有则为 `null`。
    ip: Option<String>,
    /// 首个公网地址（`publicIps` 首项）；没有则为 `null`。
    public_ip: Option<String>,
    /// 有效私网地址：端侧观测（physical 层）优先，云侧 `HostCloudAttributes.private_ips` 补齐。
    private_ips: Vec<String>,
    public_ips: Vec<String>,
    ipv6_addresses: Vec<String>,
    region: Option<String>,
    region_name: Option<String>,
    zone: Option<String>,
    vpc_external_ref: Option<String>,
    /// 云侧 CPU 原值。**不可跨云比较**：腾讯云是 vCPU 数，AWS 是物理核数。
    cpu_core_num: Option<i64>,
    memory_mib: Option<i64>,
    security_group_ids: Vec<String>,
    tags: Option<Vec<CloudTagHttpItem>>,
    charge_type: Option<String>,
    project_external_ref: Option<String>,
    project_name: Option<String>,
}

/// 云标签的 HTTP 形态。
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct CloudTagHttpItem {
    key: String,
    value: String,
}

impl From<atlas_domain::CloudTag> for CloudTagHttpItem {
    fn from(tag: atlas_domain::CloudTag) -> Self {
        Self {
            key: tag.key,
            value: tag.value,
        }
    }
}

/// 单值主地址：对应数组里首个非空项；没有则为 `None`。
///
/// 完整列表仍在 `privateIps` / `publicIps`，这里只提供卡片/台账常用的首项。
fn first_ip(addresses: &[String]) -> Option<String> {
    addresses
        .iter()
        .find(|address| !address.trim().is_empty())
        .cloned()
}

fn host_topology_dto(
    host: &atlas_domain::HostInventory,
    observed_private_ips: &[String],
) -> HostTopologyHostDto {
    let cloud = host.cloud.clone().unwrap_or_default();
    let private_ips = effective_private_ips(observed_private_ips, &cloud.private_ips);
    let ip = first_ip(&private_ips);
    let public_ip = first_ip(&cloud.public_ips);
    HostTopologyHostDto {
        id: host.host_id,
        host_name: host.host_name.clone(),
        machine_id: host.machine_id.clone(),
        os_name: host.os_name.clone(),
        os_version: host.os_version.clone(),
        arch: host.arch.clone(),
        cloud_instance_id: host.cloud_instance_id.clone(),
        cloud_account: host.cloud_account.clone(),
        ip,
        public_ip,
        private_ips,
        public_ips: cloud.public_ips,
        ipv6_addresses: cloud.ipv6_addresses,
        region: cloud.region,
        region_name: cloud.region_name,
        zone: cloud.zone,
        vpc_external_ref: cloud.vpc_external_ref,
        cpu_core_num: cloud.cpu_core_num,
        memory_mib: cloud.memory_mib,
        security_group_ids: cloud.security_group_ids,
        tags: cloud
            .tags
            .map(|tags| tags.into_iter().map(CloudTagHttpItem::from).collect()),
        charge_type: cloud.charge_type,
        project_external_ref: cloud.project_external_ref,
        project_name: cloud.project_name,
    }
}

#[derive(Clone)]
pub(crate) struct HttpAppState {
    /// 单库部署（历史形态）的默认 store。
    ///
    /// **`serve` 形态下恒为 `None`**：0.5.0 去掉了默认库，生产入口只用
    /// [`HttpAppState::cells_only`] 构造状态 —— 每个客户的库都在 `cells` 里。
    app: Option<TopologyMonolith>,
    /// `Some` = 写探针已启用（由 serve 启动时开）——`/healthz` 多一个 `probe` 块。
    probe: Option<crate::probe::SharedProbe>,
    /// `Some` = 读接口要 `Authorization: Bearer <token>`（**serve 模式必有**）。
    token: Option<std::sync::Arc<str>>,
    /// `Some` = 多客户部署：按 `?tenant=` 选库（见 `cells` 模块）。
    /// 用 `Arc`：`HttpAppState` 每请求都会被 clone 一次，没必要跟着克隆客户表。
    cells: Option<std::sync::Arc<crate::cells::CellRouter>>,
    /// 单库部署的默认客户（`WIST_ATLAS_DEFAULT_TENANT`）；只在日志/告警里用。
    default_tenant: Option<String>,
    /// 看板用的投递计数（累计 + 最后一次），读取是 O(1)。
    pub(crate) ingest: std::sync::Arc<crate::ingest_http::IngestCounter>,
}

/// 一次请求解析出的目标：用哪个库、以及在该库里的租户。
///
/// `tenant` 为 `None` = 单库部署（没有 cells）：老库里的行没有可信的租户边界，
/// 只读不隔离（这是**已知且被 BFF 闸门挡住**的状态，见 multi-customer.md §5.7）。
pub(crate) struct Resolved {
    pub app: TopologyMonolith,
    pub tenant: Option<atlas_domain::TenantId>,
    /// 多客户部署下的对外客户号（`?tenant=` 的值）；单库部署为 `None`。
    pub tenant_ref: Option<String>,
}

/// 写入口解析出的目标。与读侧的 `Resolved` 分开：写侧**必须有**租户
/// （没有租户就不知道这行属于谁），读侧在单库部署下可以没有。
pub(crate) struct ResolvedWrite {
    pub app: TopologyMonolith,
    pub tenant: atlas_domain::TenantId,
}

impl HttpAppState {
    pub(crate) fn new(app: TopologyMonolith) -> Self {
        Self {
            app: Some(app),
            probe: None,
            token: None,
            cells: None,
            default_tenant: None,
            ingest: Default::default(),
        }
    }

    /// `serve` 专用：只有客户库，没有默认 store。
    ///
    /// 故意留空 `app` 而不是塞一个占位 store：`resolve` / `resolve_write` 在 `cells`
    /// 存在时一定走 router 分支，真走到“没有 cells”那一行就 `expect` 炸掉 ——
    /// 「客户的数据被写进默认库/占位库」这件事变成开发期就能发现的构造错误，
    /// 而不是线上一个悄悄变绿的探针。
    pub(crate) fn cells_only(cells: crate::cells::CellRouter) -> Self {
        Self {
            app: None,
            probe: None,
            token: None,
            cells: Some(std::sync::Arc::new(cells)),
            default_tenant: None,
            ingest: Default::default(),
        }
    }

    /// 打开写探针状态位：`/healthz` 会把最近一次探针结果一并报出去。
    pub(crate) fn with_probe(mut self, probe: crate::probe::SharedProbe) -> Self {
        self.probe = Some(probe);
        self
    }

    /// 给读接口上锁。只有 `serve` 路径调它（环境变量 `WIST_ATLAS_TOKEN`）；
    /// 单元测试用 `new()` 不起鉴权 —— 生产入口缺失 token 会直接启动失败。
    pub(crate) fn with_token(mut self, token: impl Into<std::sync::Arc<str>>) -> Self {
        self.token = Some(token.into());
        self
    }

    /// 单库部署的默认客户（仅用于诊断日志）。
    pub(crate) fn with_default_tenant(mut self, tenant: impl Into<String>) -> Self {
        self.default_tenant = Some(tenant.into());
        self
    }

    /// 选出这次请求该用哪个库 + 哪个租户。
    ///
    /// 多客户部署的规则与 BFF 的 `resolve_tenant` 同口径（只多一条「单 cell 自动选中」）；
    /// 单库部署没有租户维度，`?tenant=` 一律忽略（老行为，闸门在 BFF）。
    pub(crate) fn resolve(
        &self,
        requested: Option<&str>,
    ) -> Result<Resolved, crate::cells::ResolveError> {
        if let Some(router) = self.cells.as_ref() {
            let cell = router.resolve(requested)?;
            return Ok(Resolved {
                app: cell.app.clone(),
                tenant: Some(cell.tenant),
                tenant_ref: Some(cell.cust_id.clone()),
            });
        }
        Ok(Resolved {
            app: self
                .app
                .as_ref()
                .expect(
                    "HttpAppState reached the single-store branch without a store: \
                     `serve` only builds `cells_only` state (app = None, cells = Some), \
                     so no cell request can land here. Construct the state with `new()` \
                     for the single-store shape or `cells_only()` for cells.",
                )
                .clone(),
            tenant: None,
            tenant_ref: None,
        })
    }

    /// `/healthz` 用：已登记的客户（不输出连接串）。
    pub(crate) fn cells_summary(&self) -> Vec<(String, Uuid)> {
        self.cells
            .as_ref()
            .map(|router| router.describe())
            .unwrap_or_default()
    }

    /// 写入口：`cust_id` 是**客户号**。
    ///
    /// 多客户部署：按清单解析，未登记 → `Err(说明)`（写入口逐条记入 `failures[]`）；
    /// 单库部署：沿用历史约定（`cust_id` 必须本身是 UUID）。
    ///
    /// 多客户部署下**空值单独拦**：单 cell 站点的 `resolve()` 会“自动选中唯一客户”，
    /// 不在入口拦住的话，数据面漏传 `cust_id` 会被静默记到那一个客户头上。
    /// 单库部署保持旧口径（空串走 UUID 校验）—— “你得填一个 UUID”比“你填了空”
    /// 更能告诉现场该填什么。
    pub(crate) fn resolve_write(&self, cust_id: &str) -> Result<ResolvedWrite, String> {
        let cust_id = cust_id.trim();
        if let Some(router) = self.cells.as_ref() {
            if cust_id.is_empty() {
                return Err(
                    "cust_id is empty; on a multi-customer atlas it must be the customer id \
                     this snapshot belongs to"
                        .to_string(),
                );
            }
            return router
                .resolve(Some(cust_id))
                .map(|cell| ResolvedWrite {
                    app: cell.app.clone(),
                    tenant: cell.tenant,
                })
                .map_err(|_| {
                    format!(
                        "cust_id `{cust_id}` is not registered on this atlas; \
                         register it with the stack's `add-customer.sh` and restart atlas"
                    )
                });
        }
        Uuid::parse_str(cust_id)
            .map(|id| ResolvedWrite {
                app: self
                    .app
                    .as_ref()
                    .expect(
                        "HttpAppState reached the single-store branch without a store: \
                         `serve` only builds `cells_only` state (app = None, cells = Some), \
                         so no write can land here. Construct the state with `new()` for the \
                         single-store shape or `cells_only()` for cells.",
                    )
                    .clone(),
                tenant: atlas_domain::TenantId(id),
            })
            .map_err(|_| {
                format!(
                    "cust_id `{cust_id}` is not a UUID; on a single-database atlas it is \
                     the internal tenant id, not an external customer number"
                )
            })
    }

    pub(crate) fn default_tenant(&self) -> Option<&str> {
        self.default_tenant.as_deref()
    }
}

/// 租户错误的响应：**与 BFF 同一套错误码**，前端只需要认一套。
pub(super) fn tenant_error(error: crate::cells::ResolveError) -> Response {
    match error {
        crate::cells::ResolveError::Required => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "status": "error", "code": "tenant_required",
                "message": "this atlas serves multiple customers; pass ?tenant=<cust_id>" })),
        )
            .into_response(),
        // 越界不回显客户清单（会泄露“有哪些客户”）。
        crate::cells::ResolveError::Unknown => (
            StatusCode::FORBIDDEN,
            Json(json!({ "status": "error", "code": "tenant_not_allowed",
                "message": "the requested tenant is not in this atlas' customer list" })),
        )
            .into_response(),
    }
}

/// 只有 `?tenant=` 的查询参数（给路径参数型读接口用）。
#[derive(Debug, Clone, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct TenantQuery {
    /// 多客户部署必填：客户号（与写入 body 的 `cust_id` 一致）。
    tenant: Option<String>,
}

#[derive(Debug, Clone, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct HostProcessOverviewQuery {
    top_n: Option<usize>,
    tenant: Option<String>,
}

/// `lifecycle` 的专有值。用枚举而不是字符串：闭集才会进 OpenAPI 的 `enum`，
/// 调用方在文档里就能看到可选值；未知值由 serde 拒绝（400）。
#[derive(Debug, Clone, Copy, serde::Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
enum HostLifecycleParam {
    All,
    Active,
    Retired,
    Unobserved,
}

impl From<HostLifecycleParam> for HostLifecycleFilter {
    fn from(value: HostLifecycleParam) -> Self {
        match value {
            HostLifecycleParam::All => HostLifecycleFilter::All,
            HostLifecycleParam::Active => HostLifecycleFilter::Active,
            HostLifecycleParam::Retired => HostLifecycleFilter::Retired,
            HostLifecycleParam::Unobserved => HostLifecycleFilter::Unobserved,
        }
    }
}

#[derive(Debug, Clone, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct HostListQuery {
    /// 生命周期口径：`active`（缺省，只现役，与历史行为一致）/ `retired` / `all` / `unobserved`。
    ///
    /// `unobserved` = 未退役且长期（3 天）无任何来源观测：既不在 agent 上报里、
    /// 也不在云资产快照里。它是「退役候选」，不是自动退役。
    lifecycle: Option<HostLifecycleParam>,
    limit: Option<u32>,
    offset: Option<u32>,
    tenant: Option<String>,
}

#[derive(Debug, Clone, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct NetworkDomainListQuery {
    /// 默认不开：云上已删掉的 VPC / 子网保留行是为了历史。
    include_stale: Option<bool>,
    limit: Option<u32>,
    offset: Option<u32>,
    tenant: Option<String>,
    /// 看哪一层网络：`physical`（默认）/ `container` / `overlay`。
    layer: Option<String>,
}

#[derive(Debug, Clone, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct NetworkTopologyQuery {
    tenant: Option<String>,
    /// 看哪一层网络：`physical`（默认）/ `container` / `overlay`。
    layer: Option<String>,
}

/// 把查询参数解析成层。默认物理层；非法值走 400，不静默降级。
fn parse_layer(value: Option<&str>) -> Result<atlas_domain::NetworkLayer, String> {
    match value {
        None | Some("") => Ok(atlas_domain::NetworkLayer::Physical),
        Some(value) => value.parse().map_err(|()| {
            format!("未知的网络层 `{value}`（只支持 physical / container / overlay）")
        }),
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct NetworkDomainListHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: NetworkDomainListHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct NetworkDomainListHttpView {
    networkDomains: Vec<NetworkDomainHttpItem>,
    limit: u32,
    offset: u32,
}

/// 一个网络域 = 一个 VPC（云侧的地址空间）。
///
/// 子网挂在它下面一起返回：前端要画「VPC → 子网」两级，分两次请求会让面板闪两下，
/// 而子网本来就是域的子集，一次给全更贴近数据形状。
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct NetworkDomainHttpItem {
    id: Uuid,
    /// 云侧 `VpcId`。**名字不是身份**：腾讯云每个地域都送建 `Default-VPC`。
    external_ref: Option<String>,
    name: String,
    /// 地址空间（`10.0.0.0/16`）。
    cidr: Option<String>,
    /// 域类型（`Vpc` / `Unknown` …）。
    kind: String,
    region: Option<String>,
    region_name: Option<String>,
    tags: Option<Vec<CloudTagHttpItem>>,
    cloud_account: Option<String>,
    stale: bool,
    stale_at: Option<String>,
    /// 这个域里**不同**的主机数（多网卡主机只算一次）。
    ///
    /// 不能拿子网的 `hostCount` 相加：同一台机在几个子网里有网卡就重复计几次
    /// （现场 21 台机曾经加出 85 台）。
    host_count: usize,
    segments: Vec<NetworkSegmentHttpItem>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct NetworkSegmentHttpItem {
    id: Uuid,
    external_ref: Option<String>,
    name: String,
    cidr: Option<String>,
    gateway_ip: Option<String>,
    address_family: String,
    region: Option<String>,
    region_name: Option<String>,
    zone: Option<String>,
    route_table_id: Option<String>,
    network_acl_id: Option<String>,
    tags: Option<Vec<CloudTagHttpItem>>,
    cloud_account: Option<String>,
    stale: bool,
    /// 还挂在这个子网上的主机数（关联未封口）。
    host_count: usize,
}

#[derive(Debug, Clone, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct PublicIpListQuery {
    /// 默认不开：退役（云上已释放）的公网 IP 保留行是为了历史，不该混进「现在有哪些公网地址」。
    include_stale: Option<bool>,
    limit: Option<u32>,
    offset: Option<u32>,
    tenant: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct PublicIpListHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: PublicIpListHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct PublicIpListHttpView {
    publicIps: Vec<PublicIpHttpItem>,
    limit: u32,
    offset: u32,
}

/// 一个公网 IP（EIP 或普通公网 IP WanIP）。
///
/// 两种地址的生命周期不同（EIP 可独立申请/解绑/换绑，WanIP 随实例走），
/// 但都通过 `addressType` 区分后放在同一张「公网 IP」列表里。
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct PublicIpHttpItem {
    id: Uuid,
    /// 云侧地址 ID（如 `eip-xxxx`）。**地址不是身份**：释放后地址可能被别人申请走。
    external_ref: String,
    address: String,
    /// `bound` / `unbound` / 其它（云侧原样给的状态）。
    status: String,
    /// 地址类型：`eip` / `wan_ip` / `unknown`。`None` = 本帧未观测。
    address_type: Option<String>,
    /// 地址是地域级资源，没有可用区。
    region: Option<String>,
    /// 运营商 / 线路（`BGP` 等）。
    provider: Option<String>,
    charge_type: Option<String>,
    bandwidth_mbps: Option<i64>,
    cloud_account: Option<String>,
    /// 绑定目标的类型（`host` / `nat` / `clb` …）。
    bound_target_kind: Option<String>,
    /// 绑定到的主机。`None` = 没绑、或绑的是 atlas 里没有的对象（NAT/CLB）。
    bound_host_id: Option<Uuid>,
    /// 绑定的云侧目标 ID（跟 `bound_host_id` 互为兜底：认不出主机时至少知道绑了谁）。
    bound_external_target_ref: Option<String>,
    bound_since: Option<String>,
    last_inventory_at: String,
    /// 云上已确认释放。行不删 —— 历史要留。
    stale: bool,
    stale_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct HostListHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: HostListHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct HostListHttpView {
    hosts: Vec<HostSummaryHttpItem>,
    limit: u32,
    offset: u32,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct HostSummaryHttpItem {
    id: Uuid,
    /// 端侧 agent id（从 `ingest_scope` 的 producer 段取）。
    /// 纯云采集 / 最后写入者是云侧时为空。
    agent_id: Option<String>,
    host_name: String,
    machine_id: Option<String>,
    os_name: Option<String>,
    os_version: Option<String>,
    arch: Option<String>,
    /// 平台（`linux` / `macos` / `windows`）；老快照无 `os.type` 时为 `null`。
    platform: Option<String>,
    process_count: i64,
    segment_count: usize,
    last_inventory_at: String,
    /// 可达性：`live` / `quiet` / `silent`。**与存在性无关** —— `silent` 只说明
    /// 很久没有观测（关机 / agent 停掉 / 网络不通在服务侧是同一件事），
    /// 不代表这台机器不存在。真退役看 `stale`。
    observation_state: String,
    stale: bool,
    stale_at: Option<String>,
    /// 退役候选：未退役且长期无任何来源观测。列出「可退役」时用它，
    /// 不要前端自己拿 `lastInventoryAt` 再算一遍（阈值会漂移）。
    unobserved: bool,
    /// 云侧实例 ID。没有 = 这台是端侧发现的（或还没跟云侧归并上）。
    cloud_instance_id: Option<String>,
    /// 云账号归属。没有 = 非云侧来源。
    cloud_account: Option<String>,
    /// 首个内网地址（`privateIps` 首项）；没有则为 `null`。
    ip: Option<String>,
    /// 首个公网地址（`publicIps` 首项）；没有则为 `null`。
    public_ip: Option<String>,
    /// 有效私网地址：端侧观测（physical 层）优先，云侧 `HostCloudAttributes.private_ips` 补齐。
    private_ips: Vec<String>,
    public_ips: Vec<String>,
    ipv6_addresses: Vec<String>,
    region: Option<String>,
    region_name: Option<String>,
    zone: Option<String>,
    vpc_external_ref: Option<String>,
    /// 主机所在云子网的外部 ID（`SubnetId`）。端侧 / 未挂云子网的主机为 null。
    subnet_external_ref: Option<String>,
    /// 主机所在云子网的名称。
    subnet_name: Option<String>,
    /// 云侧 CPU 原值。**不可跨云比较**：腾讯云是 vCPU 数，AWS 是物理核数。
    cpu_core_num: Option<i64>,
    memory_mib: Option<i64>,
    security_group_ids: Vec<String>,
    tags: Option<Vec<CloudTagHttpItem>>,
    charge_type: Option<String>,
    project_external_ref: Option<String>,
    project_name: Option<String>,
}

#[derive(Debug, Clone, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct HostProcessGroupsQuery {
    limit: Option<usize>,
    offset: Option<usize>,
    tenant: Option<String>,
}

#[derive(Debug, Clone, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct ServiceListQuery {
    limit: Option<u32>,
    offset: Option<u32>,
    tenant: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct ServiceListHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: ServiceListHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct ServiceListHttpView {
    services: Vec<ServiceSummaryHttpItem>,
    limit: u32,
    offset: u32,
}

/// 服务列表只给规模指标：端点、实例明细都在服务焦点视图里。
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct ServiceSummaryHttpItem {
    id: Uuid,
    name: String,
    service_type: String,
    boundary: String,
    external_ref: Option<String>,
    instance_count: usize,
    host_count: usize,
}

/// 跨主机软件清单一次最多扫多少条现役实例。
///
/// 站点规模是「主机数 × 每台几十条」，这个上限远高于实际；真碰到它就说明规模已经
/// 不是这个形态了，应当改成 SQL 分组（届时响应里的 `truncated` 就是触发信号）。
const MAX_SOFTWARE_SCAN: u32 = 20_000;

#[derive(Debug, Clone, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct HostSoftwareListQuery {
    limit: Option<u32>,
    offset: Option<u32>,
    tenant: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct HostSoftwareListHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: HostSoftwareListHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct HostSoftwareListHttpView {
    host_id: Uuid,
    host_name: String,
    /// 这台主机的平台（`linux` / `macos` / `windows`）；老快照无 `os.type` 时为 `null`。
    platform: Option<String>,
    software: Vec<SoftwareInstanceHttpItem>,
    limit: u32,
    offset: u32,
}

/// 一个部署位上的软件实例。
///
/// **没有监听端口**：那是 `governed_software[]` 落库后才有的东西；现在只能给
/// `role` / `reason`（“对外 / 属于数据库”）。
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SoftwareInstanceHttpItem {
    instance_id: Uuid,
    anchor_kind: String,
    anchor_value: String,
    package_name: Option<String>,
    product_id: Option<String>,
    version: Option<String>,
    source: Option<String>,
    role: Vec<String>,
    reason: Vec<String>,
    /// 部署位自己报告的监听地址（`governed_software[].listeners`）。
    listeners: Vec<SoftwareListenerHttpItem>,
    status: String,
    /// 算不出权威 ID（hash）时的原因。有它就说明这条没有可信指纹。
    identity_missing_reason: Option<String>,
    first_seen_at: String,
    last_seen_at: String,
}

/// 部署位报告的监听地址（HTTP 形态）。
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SoftwareListenerHttpItem {
    protocol: String,
    address: String,
    port: i32,
}

impl From<atlas_domain::SoftwareListener> for SoftwareListenerHttpItem {
    fn from(listener: atlas_domain::SoftwareListener) -> Self {
        Self {
            protocol: listener.protocol,
            address: listener.address,
            port: listener.port,
        }
    }
}

#[derive(Debug, Clone, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct SoftwareGroupListQuery {
    /// 按软件的键过滤（包名 / 产品 id，大小写不敏感的子串）。
    q: Option<String>,
    /// 角色过滤：`exposed_service` / `business_runtime` / `middleware` / `runtime` / `agent`。
    role: Option<String>,
    /// 只留对外提供服务的（等价于 `role=exposed_service`，给页面一个短参数）。
    exposed: Option<bool>,
    /// 平台过滤：`linux` / `macos` / `windows`（大小写不敏感）。
    /// 只统计该平台的主机（`host_count` 等一并按筛选后算）。
    platform: Option<String>,
    limit: Option<u32>,
    offset: Option<u32>,
    tenant: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SoftwareGroupListHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: SoftwareGroupListHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SoftwareGroupListHttpView {
    software: Vec<SoftwareGroupHttpItem>,
    /// 聚合后的总条数（分页前）。页面用它区分「就这么多」与「只显示了前 limit 条」。
    total: usize,
    /// 有现役实例、但既没有包名也没有产品 id 的主机数。**不进上面的列表** ——
    /// 猜一个键会把不同软件合并成一条假资产。
    ///
    /// 它按 `role` / `exposed` 过滤（那两条能作用于“无名”实例），**不受 `q` 影响**：
    /// 搜索是找包名，无名条目的包名本来就不存在。UI 在搜索时不会展示它。
    unnamed_host_count: usize,
    limit: u32,
    offset: u32,
    /// 扫到了上限：本次聚合不是全量。页面必须显式提示。
    truncated: bool,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SoftwareGroupHttpItem {
    key: String,
    package_name: Option<String>,
    product_id: Option<String>,
    host_count: usize,
    exposed_host_count: usize,
    /// 这个软件的现役主机分布在哪些平台（`linux` / `macos` / `windows`，按字母序）。
    platforms: Vec<String>,
    versions: Vec<SoftwareVersionCountHttpItem>,
    last_seen_at: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SoftwareVersionCountHttpItem {
    version: String,
    host_count: usize,
}

#[derive(Debug, Clone, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct SoftwareHostListQuery {
    /// 软件键（`SoftwareGroupHttpItem.key`），大小写不敏感。
    key: String,
    /// 平台过滤：`linux` / `macos` / `windows`（大小写不敏感）。
    platform: Option<String>,
    limit: Option<u32>,
    offset: Option<u32>,
    tenant: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SoftwareHostListHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: SoftwareHostListHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SoftwareHostListHttpView {
    key: String,
    package_name: Option<String>,
    product_id: Option<String>,
    hosts: Vec<SoftwareHostHttpItem>,
    /// 持有该软件的部署位总数（分页前）。
    total: usize,
    limit: u32,
    offset: u32,
    truncated: bool,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SoftwareHostHttpItem {
    host_id: Uuid,
    host_name: String,
    /// 这台主机的平台（`linux` / `macos` / `windows`）；老快照无 `os.type` 时为 `null`。
    platform: Option<String>,
    anchor_kind: String,
    anchor_value: String,
    version: Option<String>,
    role: Vec<String>,
    reason: Vec<String>,
    listeners: Vec<SoftwareListenerHttpItem>,
    status: String,
    last_seen_at: String,
}

#[derive(Debug, Clone, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct SoftwareDeploymentListQuery {
    /// 按软件键 / 包名 / 产品 id 过滤（大小写不敏感的子串）。
    q: Option<String>,
    /// 角色过滤：`exposed_service` / `business_runtime` / `middleware` / `runtime` / `agent`。
    role: Option<String>,
    /// 平台过滤：`linux` / `macos` / `windows`（大小写不敏感）。
    platform: Option<String>,
    /// 只看某台主机的部署位。
    host_id: Option<String>,
    limit: Option<u32>,
    offset: Option<u32>,
    tenant: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SoftwareDeploymentListHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: SoftwareDeploymentListHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SoftwareDeploymentListHttpView {
    deployments: Vec<SoftwareDeploymentHttpItem>,
    /// 过滤后的部署位总数（分页前）。
    total: usize,
    limit: u32,
    offset: u32,
    /// 扫到了聚合上限：本次结果不是全量。页面必须显式提示。
    truncated: bool,
}

/// 一个部署位（跨主机视图）。
///
/// 与 `/api/software` 的聚合行不同：这里保留 `hostId` / `anchor` / `listeners`，
/// 可以直接落台账；`softwareKey` 为空 = 没有包名/产品 id 的条目（不猜键）。
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SoftwareDeploymentHttpItem {
    software_key: Option<String>,
    package_name: Option<String>,
    product_id: Option<String>,
    version: Option<String>,
    host_id: Uuid,
    host_name: String,
    /// 这台主机的平台（`linux` / `macos` / `windows`）；老快照无 `os.type` 时为 `null`。
    platform: Option<String>,
    anchor_kind: String,
    anchor_value: String,
    role: Vec<String>,
    reason: Vec<String>,
    status: String,
    listeners: Vec<SoftwareListenerHttpItem>,
    last_seen_at: String,
}

/// 聚合中间态：只在 API 层用，不对外。
struct SoftwareGroupAcc {
    key: String,
    package_name: Option<String>,
    product_id: Option<String>,
    hosts: BTreeSet<Uuid>,
    exposed_hosts: BTreeSet<Uuid>,
    platforms: BTreeSet<&'static str>,
    versions: BTreeMap<String, BTreeSet<Uuid>>,
    last_seen_at: chrono::DateTime<chrono::Utc>,
}

/// “同一个软件”的键：**规范产品 id 优先**（跨平台归一的键），其次包名。
///
/// 边缘的软件身份解析器会把 `postgresql-16`（Linux）/ `PostgreSQL 16`（Windows）→
/// `postgresql`；有产品 id 就按它聚合，让同一个软件在不同平台/发行版下是一条。
/// 旧数据没有产品 id 时退回包名（与之前一致）。
/// 两者都没有就返回 `None`：调用方把它计入 `unnamed_host_count`，**不猜**。
fn software_key(instance: &SoftwareInstance) -> Option<String> {
    let product = instance
        .claimed_product_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let package = instance
        .claimed_package_name
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    product.or(package).map(|value| value.to_lowercase())
}

fn is_exposed(instance: &SoftwareInstance) -> bool {
    instance
        .role
        .iter()
        .any(|role| role.as_str() == "exposed_service")
}

fn role_matches(instance: &SoftwareInstance, role: Option<&str>, exposed_only: bool) -> bool {
    if exposed_only && !is_exposed(instance) {
        return false;
    }
    if let Some(role) = role
        && !instance.role.iter().any(|item| item.as_str() == role)
    {
        return false;
    }
    true
}

fn instance_matches(
    instance: &SoftwareInstance,
    key: &str,
    q: Option<&str>,
    role: Option<&str>,
    exposed_only: bool,
) -> bool {
    if !role_matches(instance, role, exposed_only) {
        return false;
    }
    if let Some(q) = q {
        let needle = q.trim().to_lowercase();
        if !needle.is_empty() {
            let haystack = format!(
                "{} {} {}",
                key,
                instance.claimed_package_name.as_deref().unwrap_or_default(),
                instance.claimed_product_id.as_deref().unwrap_or_default()
            )
            .to_lowercase();
            if !haystack.contains(&needle) {
                return false;
            }
        }
    }
    true
}

/// 按软件键聚合。排序固定为「机器多的在前，同数按键字典序」，否则“哪些软件最普遍”看不出来。
/// 主机 `host_id → 平台` 映射（软件 / 共享库接口的 `platform` 徽标与 `?platform=` 过滤共用）。
///
/// 一次取全主机表（站点规模百级），不做 N+1。
async fn host_platform_map<S>(store: &S) -> Result<BTreeMap<Uuid, Option<&'static str>>, String>
where
    S: AsyncCatalogStore,
{
    let hosts = AsyncCatalogStore::list_all_hosts(
        store,
        Page {
            limit: 10_000,
            offset: 0,
        },
    )
    .await
    .map_err(|err| err.to_string())?;
    Ok(hosts
        .into_iter()
        .map(|host| (host.host_id, platform::platform_of_host(&host)))
        .collect())
}

fn aggregate_software(
    instances: &[SoftwareInstance],
    q: Option<&str>,
    role: Option<&str>,
    exposed_only: bool,
    host_platforms: &BTreeMap<Uuid, Option<&'static str>>,
) -> (Vec<SoftwareGroupAcc>, usize) {
    let mut groups: BTreeMap<String, SoftwareGroupAcc> = BTreeMap::new();
    let mut unnamed_hosts: BTreeSet<Uuid> = BTreeSet::new();

    for instance in instances {
        let Some(key) = software_key(instance) else {
            // 筛选条件同样作用于“无包名”的计数：只看对外时，无名的非对外实例不该算进去。
            if role_matches(instance, role, exposed_only) {
                unnamed_hosts.insert(instance.host_id);
            }
            continue;
        };
        if !instance_matches(instance, &key, q, role, exposed_only) {
            continue;
        }
        let entry = groups
            .entry(key.clone())
            .or_insert_with(|| SoftwareGroupAcc {
                key: key.clone(),
                package_name: None,
                product_id: None,
                hosts: BTreeSet::new(),
                exposed_hosts: BTreeSet::new(),
                platforms: BTreeSet::new(),
                versions: BTreeMap::new(),
                last_seen_at: instance.last_seen_at,
            });
        if entry.package_name.is_none() {
            entry.package_name = instance.claimed_package_name.clone();
        }
        if entry.product_id.is_none() {
            entry.product_id = instance.claimed_product_id.clone();
        }
        entry.hosts.insert(instance.host_id);
        if let Some(Some(platform)) = host_platforms.get(&instance.host_id) {
            entry.platforms.insert(platform);
        }
        if is_exposed(instance) {
            entry.exposed_hosts.insert(instance.host_id);
        }
        let version = instance
            .claimed_version
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("unknown")
            .to_string();
        entry
            .versions
            .entry(version)
            .or_default()
            .insert(instance.host_id);
        if instance.last_seen_at > entry.last_seen_at {
            entry.last_seen_at = instance.last_seen_at;
        }
    }

    let mut groups: Vec<SoftwareGroupAcc> = groups.into_values().collect();
    groups.sort_by(|left, right| {
        right
            .hosts
            .len()
            .cmp(&left.hosts.len())
            .then(left.key.cmp(&right.key))
    });
    (groups, unnamed_hosts.len())
}

fn software_instance_item(instance: &SoftwareInstance) -> SoftwareInstanceHttpItem {
    SoftwareInstanceHttpItem {
        instance_id: instance.instance_id,
        anchor_kind: instance.anchor_kind.as_str().to_string(),
        anchor_value: instance.anchor_value.clone(),
        package_name: instance.claimed_package_name.clone(),
        product_id: instance.claimed_product_id.clone(),
        version: instance.claimed_version.clone(),
        source: instance
            .claimed_source
            .map(|value| value.as_str().to_string()),
        role: instance
            .role
            .iter()
            .map(|value| value.as_str().to_string())
            .collect(),
        reason: instance
            .reason
            .iter()
            .map(|value| value.as_str().to_string())
            .collect(),
        listeners: instance
            .listeners
            .iter()
            .cloned()
            .map(SoftwareListenerHttpItem::from)
            .collect(),
        status: instance.status.as_str().to_string(),
        identity_missing_reason: instance.identity_missing_reason.clone(),
        first_seen_at: instance.first_seen_at.to_rfc3339(),
        last_seen_at: instance.last_seen_at.to_rfc3339(),
    }
}

fn software_group_item(group: &SoftwareGroupAcc) -> SoftwareGroupHttpItem {
    let mut versions: Vec<SoftwareVersionCountHttpItem> = group
        .versions
        .iter()
        .map(|(version, hosts)| SoftwareVersionCountHttpItem {
            version: version.clone(),
            host_count: hosts.len(),
        })
        .collect();
    versions.sort_by(|left, right| {
        right
            .host_count
            .cmp(&left.host_count)
            .then(left.version.cmp(&right.version))
    });
    SoftwareGroupHttpItem {
        key: group.key.clone(),
        package_name: group.package_name.clone(),
        product_id: group.product_id.clone(),
        platforms: group
            .platforms
            .iter()
            .map(|value| value.to_string())
            .collect(),
        host_count: group.hosts.len(),
        exposed_host_count: group.exposed_hosts.len(),
        versions,
        last_seen_at: group.last_seen_at.to_rfc3339(),
    }
}

async fn healthz(State(state): State<HttpAppState>) -> Json<serde_json::Value> {
    let mut body = serde_json::json!({ "status": "ok" });
    // 多客户：报「已登记哪些客户」。**不输出连接串**（口令在 URL 里）。
    let cells = state.cells_summary();
    if !cells.is_empty() {
        body["cells"] = serde_json::json!(
            cells
                .into_iter()
                .map(|(cust_id, tenant_id)| serde_json::json!({
                    "cust_id": cust_id,
                    "tenant_id": tenant_id.to_string(),
                }))
                .collect::<Vec<_>>()
        );
    }
    // 开了写探针就把最近一次结果带出去：上游能区分「进程活着」与「真写得进去」。
    // 字段形状与 `wist-evidence` 的 `probe` 块保持一致，星象台的接口可用性页只认这一份。
    if let Some(probe) = state.probe.as_ref()
        && let Ok(status) = probe.read()
        && let Ok(value) = serde_json::to_value(&*status)
    {
        body["probe"] = value;
    }
    // 单库部署的默认客户（部署给定）：多客户站点不显示。
    if let Some(default) = state.default_tenant() {
        body["default_tenant"] = serde_json::json!(default);
    }
    Json(body)
}

/// 主机进程拓扑图（节点 + 边）。
#[utoipa::path(
    get,
    path = "/api/topology/host/{id}/processes",
    tag = "topology",
    summary = "主机进程拓扑图",
    params(("id" = String, Path, description = "主机 UUID"), TenantQuery),
    responses(
        (status = 200, description = "拓扑图", body = VisualizationEnvelope),
        (status = 400, description = "id 不是合法 UUID"),
        (status = 404, description = "主机不存在"),
    )
)]
async fn get_host_process_topology(
    State(state): State<HttpAppState>,
    AxumPath(host_id): AxumPath<String>,
    Query(query): Query<TenantQuery>,
) -> Response {
    let host_id = match parse_uuid_arg(&host_id) {
        Ok(host_id) => host_id,
        Err(err) => return json_error(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };

    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            host_process_topology_response(store.clone(), Some(host_id), resolved.tenant).await
        }
        TopologyMonolith::PostgresMock(store) => {
            host_process_topology_response(store.clone(), Some(host_id), resolved.tenant).await
        }
        TopologyMonolith::PostgresLive(store) => {
            host_process_topology_response(store.clone(), Some(host_id), resolved.tenant).await
        }
    }
}

/// 主机服务拓扑图（简化版）：只给「主机 → 服务」两层。
///
/// 服务节点已按服务名去重，并带上主服务 TOP3 的 `primaryRank` / `primaryScore`
/// / `primaryReasons`；边 `host_service_assoc` 保留给布局用，画布上不画线。
#[utoipa::path(
    get,
    path = "/api/topology/host/{id}/services",
    tag = "topology",
    summary = "主机服务拓扑图（简化：主机 → 服务）",
    description = "节点只有 HostInventory 与去重后的 ServiceEntity（properties 带 serviceName / endpoints / instanceCount / primaryRank / primaryScore / primaryReasons）；边为 host_service_assoc，仅用于布局，不要求渲染。",
    params(("id" = String, Path, description = "主机 UUID"), TenantQuery),
    responses(
        (status = 200, description = "拓扑图", body = VisualizationEnvelope),
        (status = 400, description = "id 不是合法 UUID"),
        (status = 404, description = "主机不存在或不属于这个客户"),
    )
)]
async fn get_host_services_topology(
    State(state): State<HttpAppState>,
    AxumPath(host_id): AxumPath<String>,
    Query(query): Query<TenantQuery>,
) -> Response {
    let host_id = match parse_uuid_arg(&host_id) {
        Ok(host_id) => host_id,
        Err(err) => return json_error(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };

    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            host_services_topology_response(store.clone(), host_id, resolved.tenant).await
        }
        TopologyMonolith::PostgresMock(store) => {
            host_services_topology_response(store.clone(), host_id, resolved.tenant).await
        }
        TopologyMonolith::PostgresLive(store) => {
            host_services_topology_response(store.clone(), host_id, resolved.tenant).await
        }
    }
}

async fn host_services_topology_response<S>(
    store: S,
    host_id: Uuid,
    tenant: Option<TenantId>,
) -> Response
where
    S: Clone + AsyncCatalogStore + AsyncRuntimeStore + AsyncGovernanceStore,
{
    if let Some(response) = ensure_host_in_tenant(&store, host_id, tenant).await {
        return response;
    }
    match build_host_services_graph_async(store, host_id).await {
        Ok(Some(graph)) => (
            StatusCode::OK,
            Json(VisualizationEnvelope {
                status: "ok",
                data: graph,
            }),
        )
            .into_response(),
        Ok(None) => json_error(StatusCode::NOT_FOUND, format!("host {host_id} not found")),
        Err(err) => json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    }
}

/// 第一台主机的进程拓扑图（节点 + 边）。
/// 资产总览图（节点 + 边）。
///
/// 站点有多台主机时返回的是**资产总览**：只有 `HostInventory` 与 `NetworkSegment`
/// （以及 `host_network_assoc` 边）—— 画布在多主机形态下只画这两类卡，进程树会被整棵丢掉，
/// 所以不传。单主机站点仍是完整的主机进程图（分组可展开）。
/// 详见 `graph::overview`。
#[utoipa::path(
    get,
    path = "/api/topology/host/first/processes",
    tag = "topology",
    summary = "资产总览图（多主机时只有主机与共享网段）",
    params(TenantQuery),
    responses(
        (status = 200, description = "拓扑图", body = VisualizationEnvelope),
        (status = 404, description = "还没有任何主机"),
    )
)]
async fn get_first_host_process_topology(
    State(state): State<HttpAppState>,
    Query(query): Query<TenantQuery>,
) -> Response {
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };
    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            host_process_topology_response(store.clone(), None, resolved.tenant).await
        }
        TopologyMonolith::PostgresMock(store) => {
            host_process_topology_response(store.clone(), None, resolved.tenant).await
        }
        TopologyMonolith::PostgresLive(store) => {
            host_process_topology_response(store.clone(), None, resolved.tenant).await
        }
    }
}

/// 主机焦点视图：一台机器的运行时状态 / 进程 / 网段 / 服务 / 容器 / 责任归属。
#[utoipa::path(
    get,
    path = "/api/topology/host/{id}",
    tag = "topology",
    summary = "主机焦点视图",
    params(("id" = String, Path, description = "主机 UUID"), TenantQuery),
    responses(
        (status = 200, description = "主机焦点视图", body = HostTopologyHttpEnvelope),
        (status = 400, description = "id 不是合法 UUID"),
        (status = 404, description = "主机不存在或已物化失败"),
    )
)]
async fn get_host_topology(
    State(state): State<HttpAppState>,
    AxumPath(host_id): AxumPath<String>,
    Query(query): Query<TenantQuery>,
) -> Response {
    let host_id = match parse_uuid_arg(&host_id) {
        Ok(host_id) => host_id,
        Err(err) => return json_error(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };

    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            host_topology_response(store.clone(), host_id, resolved.tenant).await
        }
        TopologyMonolith::PostgresMock(store) => {
            host_topology_response(store.clone(), host_id, resolved.tenant).await
        }
        TopologyMonolith::PostgresLive(store) => {
            host_topology_response(store.clone(), host_id, resolved.tenant).await
        }
    }
}

/// 第一台主机的焦点视图：给画布首屏用，省一次「先列主机再取详情」。
#[utoipa::path(
    get,
    path = "/api/topology/host/first",
    tag = "topology",
    summary = "第一台主机的焦点视图",
    params(TenantQuery),
    responses(
        (status = 200, description = "主机焦点视图", body = HostTopologyHttpEnvelope),
        (status = 404, description = "还没有任何主机"),
    )
)]
async fn get_first_host_topology(
    State(state): State<HttpAppState>,
    Query(query): Query<TenantQuery>,
) -> Response {
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };
    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            first_host_topology_response(store.clone(), resolved.tenant).await
        }
        TopologyMonolith::PostgresMock(store) => {
            first_host_topology_response(store.clone(), resolved.tenant).await
        }
        TopologyMonolith::PostgresLive(store) => {
            first_host_topology_response(store.clone(), resolved.tenant).await
        }
    }
}

/// 进程概览：只给前 top_n 个进程组与总数，给画布首屏用。
#[utoipa::path(
    get,
    path = "/api/topology/host/{id}/process-overview",
    tag = "topology",
    summary = "主机进程概览（截断）",
    params(
        ("id" = String, Path, description = "主机 UUID"),
        HostProcessOverviewQuery,
    ),
    responses(
        (status = 200, description = "进程概览", body = HostProcessOverviewHttpEnvelope),
        (status = 400, description = "id 不是合法 UUID"),
    )
)]
async fn get_host_process_overview(
    State(state): State<HttpAppState>,
    AxumPath(host_id): AxumPath<String>,
    Query(query): Query<HostProcessOverviewQuery>,
) -> Response {
    let host_id = match parse_uuid_arg(&host_id) {
        Ok(host_id) => host_id,
        Err(err) => return json_error(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let top_n = query.top_n.unwrap_or(12).clamp(1, 200);
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };

    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            host_process_overview_response(store.clone(), host_id, top_n, resolved.tenant).await
        }
        TopologyMonolith::PostgresMock(store) => {
            host_process_overview_response(store.clone(), host_id, top_n, resolved.tenant).await
        }
        TopologyMonolith::PostgresLive(store) => {
            host_process_overview_response(store.clone(), host_id, top_n, resolved.tenant).await
        }
    }
}

/// 进程组分页：与 `process-overview` 同一份数据，多了 `limit` / `offset`。
#[utoipa::path(
    get,
    path = "/api/topology/host/{id}/process-groups",
    tag = "topology",
    summary = "主机进程组分页",
    params(
        ("id" = String, Path, description = "主机 UUID"),
        HostProcessGroupsQuery,
    ),
    responses(
        (status = 200, description = "进程组分页", body = HostProcessGroupsPageHttpEnvelope),
        (status = 400, description = "id 不是合法 UUID"),
    )
)]
async fn get_host_process_groups_page(
    State(state): State<HttpAppState>,
    AxumPath(host_id): AxumPath<String>,
    Query(query): Query<HostProcessGroupsQuery>,
) -> Response {
    let host_id = match parse_uuid_arg(&host_id) {
        Ok(host_id) => host_id,
        Err(err) => return json_error(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let limit = query.limit.unwrap_or(50).clamp(1, 500);
    let offset = query.offset.unwrap_or(0);
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };

    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            host_process_groups_page_response(
                store.clone(),
                host_id,
                offset,
                limit,
                resolved.tenant,
            )
            .await
        }
        TopologyMonolith::PostgresMock(store) => {
            host_process_groups_page_response(
                store.clone(),
                host_id,
                offset,
                limit,
                resolved.tenant,
            )
            .await
        }
        TopologyMonolith::PostgresLive(store) => {
            host_process_groups_page_response(
                store.clone(),
                host_id,
                offset,
                limit,
                resolved.tenant,
            )
            .await
        }
    }
}

/// 主机的端侧观测物理层私网地址（未封口、`Physical` 层），供 host DTO 合并。
async fn host_observed_private_ips<S>(
    store: &S,
    host_id: Uuid,
) -> atlas_storage::StorageResult<Vec<String>>
where
    S: AsyncRuntimeStore,
{
    let assocs = AsyncRuntimeStore::list_host_net_assocs(store, host_id, Page::default()).await?;
    Ok(observed_physical_ips(&assocs))
}

async fn host_topology_response<S>(store: S, host_id: Uuid, tenant: Option<TenantId>) -> Response
where
    S: Clone + AsyncCatalogStore + AsyncRuntimeStore + AsyncGovernanceStore,
{
    if let Some(response) = ensure_host_in_tenant(&store, host_id, tenant).await {
        return response;
    }
    let query = TopologyQueryService::new(store);
    match query.host_topology_view_async(host_id).await {
        Ok(Some(view)) => {
            let observed_private_ips = observed_physical_ips(&view.network_assocs);
            let payload = HostTopologyHttpEnvelope {
                status: "ok",
                data: HostTopologyHttpView {
                    host: host_topology_dto(&view.host, &observed_private_ips),
                    latest_runtime: view.latest_runtime,
                    process_groups: view.process_groups,
                    processes: view.processes,
                    network_segments: view.network_segments,
                    network_assocs: view.network_assocs,
                    services: view.services,
                    containers: view.containers,
                    exposure_fact: view.exposure_fact,
                    assignments: view.assignments,
                    generated_at: view.generated_at,
                },
            };
            (StatusCode::OK, Json(payload)).into_response()
        }
        Ok(None) => json_error(StatusCode::NOT_FOUND, format!("host {host_id} not found")),
        Err(err) => json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    }
}

#[utoipa::path(
    get,
    path = "/api/hosts/{id}/services",
    tag = "topology",
    summary = "一台主机上的服务（去重、含实例与监听端点、标注主服务 TOP3）",
    description = "按服务名去重（同一服务名优先保留带端点 / 软件或 K8s 身份的那条），按主服务打分降序返回；主服务 TOP1..3 输出 primary_rank，其余服务省略该字段。primary_score 与 primary_reasons（打分依据）每个服务都有。",
    params(("id" = String, Path, description = "主机 UUID"), TenantQuery),
    responses(
        (status = 200, description = "主机上的服务", body = HostServicesHttpEnvelope),
        (status = 400, description = "id 不是合法 UUID"),
        (status = 404, description = "主机不存在或不属于这个客户"),
    )
)]
async fn get_host_services(
    State(state): State<HttpAppState>,
    AxumPath(host_id): AxumPath<String>,
    Query(query): Query<TenantQuery>,
) -> Response {
    let host_id = match parse_uuid_arg(&host_id) {
        Ok(host_id) => host_id,
        Err(err) => return json_error(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };

    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            host_services_response(store.clone(), host_id, resolved.tenant).await
        }
        TopologyMonolith::PostgresMock(store) => {
            host_services_response(store.clone(), host_id, resolved.tenant).await
        }
        TopologyMonolith::PostgresLive(store) => {
            host_services_response(store.clone(), host_id, resolved.tenant).await
        }
    }
}

async fn host_services_response<S>(store: S, host_id: Uuid, tenant: Option<TenantId>) -> Response
where
    S: Clone + AsyncCatalogStore + AsyncRuntimeStore + AsyncGovernanceStore,
{
    if let Some(response) = ensure_host_in_tenant(&store, host_id, tenant).await {
        return response;
    }
    let observed_private_ips = match host_observed_private_ips(&store, host_id).await {
        Ok(ips) => ips,
        Err(err) => return storage_error_response(err),
    };
    let query = TopologyQueryService::new(store);
    match query.host_services_view_async(host_id).await {
        Ok(Some(view)) => (
            StatusCode::OK,
            Json(HostServicesHttpEnvelope {
                status: "ok",
                data: HostServicesHttpView {
                    host: host_topology_dto(&view.host, &observed_private_ips),
                    services: view.services,
                    generated_at: view.generated_at,
                },
            }),
        )
            .into_response(),
        Ok(None) => json_error(StatusCode::NOT_FOUND, format!("host {host_id} not found")),
        Err(err) => json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    }
}

async fn first_host_topology_response<S>(store: S, tenant: Option<TenantId>) -> Response
where
    S: Clone + AsyncCatalogStore + AsyncRuntimeStore + AsyncGovernanceStore,
{
    let hosts = match AsyncCatalogStore::list_all_hosts(&store, Page::default()).await {
        Ok(hosts) => hosts,
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    };
    // 已退役的主机不能代表「当前这台机」—— 保留行是为了历史，不是为了出现在现役视图里。
    let Some(host) = hosts.into_iter().find(|host| host.stale_at.is_none()) else {
        return json_error(StatusCode::NOT_FOUND, "no host found".to_string());
    };
    host_topology_response(store, host.host_id, tenant).await
}

async fn host_process_overview_response<S>(
    store: S,
    host_id: Uuid,
    top_n: usize,
    tenant: Option<TenantId>,
) -> Response
where
    S: Clone + AsyncCatalogStore + AsyncRuntimeStore + AsyncGovernanceStore,
{
    if let Some(response) = ensure_host_in_tenant(&store, host_id, tenant).await {
        return response;
    }
    let observed_private_ips = match host_observed_private_ips(&store, host_id).await {
        Ok(ips) => ips,
        Err(err) => return storage_error_response(err),
    };
    let query = TopologyQueryService::new(store);
    match query.host_process_overview_view_async(host_id, top_n).await {
        Ok(Some(view)) => {
            let payload = HostProcessOverviewHttpEnvelope {
                status: "ok",
                data: HostProcessOverviewHttpView {
                    host: host_topology_dto(&view.host, &observed_private_ips),
                    total_processes: view.total_processes,
                    total_groups: view.total_groups,
                    top_groups: view.top_groups,
                    truncated_group_count: view.truncated_group_count,
                    generated_at: view.generated_at,
                },
            };
            (StatusCode::OK, Json(payload)).into_response()
        }
        Ok(None) => json_error(StatusCode::NOT_FOUND, format!("host {host_id} not found")),
        Err(err) => json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    }
}

async fn host_process_groups_page_response<S>(
    store: S,
    host_id: Uuid,
    offset: usize,
    limit: usize,
    tenant: Option<TenantId>,
) -> Response
where
    S: Clone + AsyncCatalogStore + AsyncRuntimeStore + AsyncGovernanceStore,
{
    if let Some(response) = ensure_host_in_tenant(&store, host_id, tenant).await {
        return response;
    }
    let observed_private_ips = match host_observed_private_ips(&store, host_id).await {
        Ok(ips) => ips,
        Err(err) => return storage_error_response(err),
    };
    let query = TopologyQueryService::new(store);
    match query
        .host_process_groups_page_view_async(host_id, offset, limit)
        .await
    {
        Ok(Some(view)) => {
            let payload = HostProcessGroupsPageHttpEnvelope {
                status: "ok",
                data: HostProcessGroupsPageHttpView {
                    host: host_topology_dto(&view.host, &observed_private_ips),
                    total_processes: view.total_processes,
                    total_groups: view.total_groups,
                    groups: view.groups,
                    limit: view.limit,
                    offset: view.offset,
                    has_more: view.has_more,
                    generated_at: view.generated_at,
                },
            };
            (StatusCode::OK, Json(payload)).into_response()
        }
        Ok(None) => json_error(StatusCode::NOT_FOUND, format!("host {host_id} not found")),
        Err(err) => json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    }
}

async fn host_process_topology_response<S>(
    store: S,
    focus_host_id: Option<Uuid>,
    tenant: Option<TenantId>,
) -> Response
where
    S: Clone + AsyncCatalogStore + AsyncRuntimeStore + AsyncGovernanceStore,
{
    if let Some(host_id) = focus_host_id
        && let Some(response) = ensure_host_in_tenant(&store, host_id, tenant).await
    {
        return response;
    }
    match build_host_process_topology_graph_async(store, focus_host_id).await {
        Ok(graph) => {
            let payload = VisualizationEnvelope {
                status: "ok",
                data: graph,
            };
            (StatusCode::OK, Json(payload)).into_response()
        }
        Err(err) => json_error(StatusCode::NOT_FOUND, err.to_string()),
    }
}

/// 网段拓扑图：段 + 主机 + 归属关系。
#[utoipa::path(
    get,
    path = "/api/topology/network/{id}",
    tag = "topology",
    summary = "网段拓扑图",
    params(("id" = String, Path, description = "网段 UUID"), TenantQuery),
    responses(
        (status = 200, description = "拓扑图", body = VisualizationEnvelope),
        (status = 400, description = "id 不是合法 UUID"),
        (status = 404, description = "网段不存在"),
    )
)]
async fn get_network_topology(
    State(state): State<HttpAppState>,
    AxumPath(segment_id): AxumPath<String>,
    Query(query): Query<TenantQuery>,
) -> Response {
    let segment_id = match parse_uuid_arg(&segment_id) {
        Ok(segment_id) => segment_id,
        Err(err) => return json_error(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };

    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            network_topology_response(store.clone(), segment_id, resolved.tenant).await
        }
        TopologyMonolith::PostgresMock(store) => {
            network_topology_response(store.clone(), segment_id, resolved.tenant).await
        }
        TopologyMonolith::PostgresLive(store) => {
            network_topology_response(store.clone(), segment_id, resolved.tenant).await
        }
    }
}

/// 网段焦点图：一个网段 + 连在它上面的主机。
///
/// 与主机焦点图方向相反（那边是「这台机接在哪些网段」），但共用同一套图形状，
/// 前端不需要新的节点类型。
async fn network_topology_response<S>(
    store: S,
    segment_id: Uuid,
    tenant: Option<TenantId>,
) -> Response
where
    S: Clone + AsyncCatalogStore + AsyncRuntimeStore + AsyncGovernanceStore,
{
    if let Some(response) = ensure_segment_in_tenant(&store, segment_id, tenant).await {
        return response;
    }
    match build_network_topology_graph_async(store, segment_id).await {
        Ok(Some(graph)) => {
            let payload = VisualizationEnvelope {
                status: "ok",
                data: graph,
            };
            (StatusCode::OK, Json(payload)).into_response()
        }
        Ok(None) => json_error(
            StatusCode::NOT_FOUND,
            format!("network segment {segment_id} not found"),
        ),
        Err(err) => json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    }
}

/// VPC 网络/设备图：一个地址空间 → 子网 → 主机 + 公网出口。
///
/// 与 `/api/topology/network/{id}`（单个子网）互补：那边看「这一网段有几台机」，
/// 这边看「整个 VPC 怎么分段、每台机器落在哪、谁有公网入口」。
#[utoipa::path(
    get,
    path = "/api/topology/network-domain/{id}",
    tag = "topology",
    summary = "VPC 网络/设备图",
    description = "节点闭集（`objectKind`）：`NetworkDomain` / `NetworkSegment` / \
`HostInventory` / `ElasticIp`。`objectId` 与列表接口的稳定 UUID 一一对应（可直接关\
联 `/api/network-domains`、`/api/hosts`、`/api/public-ips`）；节点自身的 `id` 带类型前缀，\
只用于画布内引用。\n\n\
边闭集（`edgeKind`）与语义：\n\
- `network_domain_assoc` ≈ `CONTAINS`：域 → 段（子网属于 VPC）；\n\
- `host_network_assoc` ≈ `ATTACHED_TO`：主机 → 段（网卡落在该段）；\n\
- `eip_host_assoc` ≈ `BOUND_TO`：EIP → 主机（公网地址绑定到这台机）。\n\
边的 `id` 是合成值（`edge:` 前缀 + 端点或关联行 id），仅用于画布内去重，**不是数据库主键**；\n\
要回查具体对象请用 `source` / `target`（它们的值就是节点 `id`）。\n\n\
本接口**不分页、不截断**：内部按 500 条/页取全量后一次性返回。站点规模（百级主机）\
下可接受；真到需要分页时应当另开一个分页子资源，而不是在这里加 `limit`。\n\n\
暂**不**会出现 `eni` / `nat` / `route_table` / `security_group` / `acl` 节点：\
这几类的数据源（harvest 的 `exposure` 组）还没落地，先不做占位节点，避免画布上出现\
「有名字、无内容」的空框。",
    params(
        ("id" = String, Path, description = "网络域（VPC）UUID"),
        NetworkTopologyQuery
    ),
    responses(
        (status = 200, description = "拓扑图", body = VisualizationEnvelope),
        (status = 400, description = "id 不是合法 UUID"),
        (status = 404, description = "网络域不存在"),
    )
)]
async fn get_network_domain_topology(
    State(state): State<HttpAppState>,
    AxumPath(domain_id): AxumPath<String>,
    Query(query): Query<NetworkTopologyQuery>,
) -> Response {
    let domain_id = match parse_uuid_arg(&domain_id) {
        Ok(domain_id) => domain_id,
        Err(err) => return json_error(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let layer = match parse_layer(query.layer.as_deref()) {
        Ok(layer) => layer,
        Err(err) => return json_error(StatusCode::BAD_REQUEST, err),
    };
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };

    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            network_domain_topology_response(store.clone(), domain_id, resolved.tenant, layer).await
        }
        TopologyMonolith::PostgresMock(store) => {
            network_domain_topology_response(store.clone(), domain_id, resolved.tenant, layer).await
        }
        TopologyMonolith::PostgresLive(store) => {
            network_domain_topology_response(store.clone(), domain_id, resolved.tenant, layer).await
        }
    }
}

/// VPC 焦点图：域 + 域下子网 + 子网里的主机 + 绑在主机上的 EIP。
async fn network_domain_topology_response<S>(
    store: S,
    domain_id: Uuid,
    tenant: Option<TenantId>,
    layer: atlas_domain::NetworkLayer,
) -> Response
where
    S: Clone + AsyncCatalogStore + AsyncRuntimeStore + AsyncGovernanceStore,
{
    if let Some(response) = ensure_domain_in_tenant(&store, domain_id, tenant).await {
        return response;
    }
    match build_network_domain_graph_async(store, domain_id, layer).await {
        Ok(Some(graph)) => {
            let payload = VisualizationEnvelope {
                status: "ok",
                data: graph,
            };
            (StatusCode::OK, Json(payload)).into_response()
        }
        Ok(None) => json_error(
            StatusCode::NOT_FOUND,
            format!("network domain {domain_id} not found"),
        ),
        Err(err) => json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    }
}

/// 服务拓扑图：实例 + 主机 + 归属关系。
#[utoipa::path(
    get,
    path = "/api/topology/service/{id}",
    tag = "topology",
    summary = "服务拓扑图",
    params(("id" = String, Path, description = "服务 UUID"), TenantQuery),
    responses(
        (status = 200, description = "拓扑图", body = VisualizationEnvelope),
        (status = 400, description = "id 不是合法 UUID"),
        (status = 404, description = "服务不存在"),
    )
)]
async fn get_service_topology(
    State(state): State<HttpAppState>,
    AxumPath(service_id): AxumPath<String>,
    Query(query): Query<TenantQuery>,
) -> Response {
    let service_id = match parse_uuid_arg(&service_id) {
        Ok(service_id) => service_id,
        Err(err) => return json_error(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };

    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            service_topology_response(store.clone(), service_id, resolved.tenant).await
        }
        TopologyMonolith::PostgresMock(store) => {
            service_topology_response(store.clone(), service_id, resolved.tenant).await
        }
        TopologyMonolith::PostgresLive(store) => {
            service_topology_response(store.clone(), service_id, resolved.tenant).await
        }
    }
}

/// 服务焦点图：一个服务 + 它的实例 + 监听进程 + 所在主机。
///
/// 与主机焦点图方向相反（那边是「这台机上有哪些服务」），但共用同一套节点 id
/// 约定与边类型，前端不需要新的渲染分支。
async fn service_topology_response<S>(
    store: S,
    service_id: Uuid,
    tenant: Option<TenantId>,
) -> Response
where
    S: Clone + AsyncCatalogStore + AsyncRuntimeStore + AsyncGovernanceStore,
{
    if let Some(response) = ensure_service_in_tenant(&store, service_id, tenant).await {
        return response;
    }
    match build_service_topology_graph_async(store, service_id).await {
        Ok(Some(graph)) => {
            let payload = VisualizationEnvelope {
                status: "ok",
                data: graph,
            };
            (StatusCode::OK, Json(payload)).into_response()
        }
        Ok(None) => json_error(
            StatusCode::NOT_FOUND,
            format!("service {service_id} not found"),
        ),
        Err(err) => json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    }
}

/// 服务列表（分页）：只给规模指标，端点 / 实例明细在服务焦点视图里。
#[utoipa::path(
    get,
    path = "/api/services",
    tag = "topology",
    summary = "服务列表（分页）",
    params(ServiceListQuery),
    responses((status = 200, description = "服务列表", body = ServiceListHttpEnvelope))
)]
async fn get_services(
    State(state): State<HttpAppState>,
    Query(query): Query<ServiceListQuery>,
) -> Response {
    // 服务数量是「不同监听程序」的量级（百级），默认一次给足；分页参数保留给大集群。
    let limit = query.limit.unwrap_or(200).clamp(1, 500);
    let offset = query.offset.unwrap_or(0);
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };

    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            service_list_response(store.clone(), limit, offset, resolved.tenant).await
        }
        TopologyMonolith::PostgresMock(store) => {
            service_list_response(store.clone(), limit, offset, resolved.tenant).await
        }
        TopologyMonolith::PostgresLive(store) => {
            service_list_response(store.clone(), limit, offset, resolved.tenant).await
        }
    }
}

async fn service_list_response<S>(
    store: S,
    limit: u32,
    offset: u32,
    tenant: Option<TenantId>,
) -> Response
where
    S: Clone + AsyncCatalogStore + AsyncRuntimeStore + AsyncGovernanceStore,
{
    let query = TopologyQueryService::new(store);
    // 多客户部署：租户就是本次选中的那个（每个库只有一个租户，过滤是防御性的）；
    // 单库部署：沿用「库里第一个 host 的租户」—— 那是目前唯一能给出默认值的来源。
    let tenant_id = match tenant {
        Some(tenant_id) => Some(tenant_id),
        None => match query.default_tenant_id_async().await {
            Ok(tenant_id) => tenant_id,
            Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
        },
    };
    let Some(tenant_id) = tenant_id else {
        // 空库不是错误：前端拿空列表就够了。
        return (
            StatusCode::OK,
            Json(ServiceListHttpEnvelope {
                status: "ok",
                data: ServiceListHttpView {
                    services: Vec::new(),
                    limit,
                    offset,
                },
            }),
        )
            .into_response();
    };

    match query
        .service_summaries_async(tenant_id, Page { limit, offset })
        .await
    {
        Ok(views) => {
            let services: Vec<ServiceSummaryHttpItem> = views
                .into_iter()
                .map(|view| ServiceSummaryHttpItem {
                    id: view.service.service_id,
                    name: view.service.name,
                    service_type: format!("{:?}", view.service.service_type),
                    boundary: format!("{:?}", view.service.boundary),
                    external_ref: view.service.external_ref,
                    instance_count: view.instance_count,
                    host_count: view.host_count,
                })
                .collect();
            (
                StatusCode::OK,
                Json(ServiceListHttpEnvelope {
                    status: "ok",
                    data: ServiceListHttpView {
                        services,
                        limit,
                        offset,
                    },
                }),
            )
                .into_response()
        }
        Err(err) => json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    }
}

pub(super) fn json_error(status: StatusCode, message: String) -> Response {
    (
        status,
        Json(serde_json::json!({
            "status": "error",
            "code": status.as_u16().to_string(),
            "message": message,
        })),
    )
        .into_response()
}

/// 主机列表（分页）：「现在有哪几台机」，写探针主机已剔除。
/// 网络域（VPC）列表：域 + 子网 + 每段主机数。
#[utoipa::path(
    get,
    path = "/api/network-domains",
    tag = "topology",
    summary = "网络域（VPC）与子网列表（分页）",
    params(NetworkDomainListQuery),
    responses((status = 200, description = "VPC 与子网", body = NetworkDomainListHttpEnvelope))
)]
async fn get_network_domains(
    State(state): State<HttpAppState>,
    Query(query): Query<NetworkDomainListQuery>,
) -> Response {
    let include_stale = query.include_stale.unwrap_or(false);
    let limit = query.limit.unwrap_or(50).clamp(1, 500);
    let offset = query.offset.unwrap_or(0);
    let layer = match parse_layer(query.layer.as_deref()) {
        Ok(layer) => layer,
        Err(err) => return json_error(StatusCode::BAD_REQUEST, err),
    };
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };

    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            network_domain_list_response(
                store.clone(),
                resolved.tenant,
                include_stale,
                limit,
                offset,
                layer,
            )
            .await
        }
        TopologyMonolith::PostgresMock(store) => {
            network_domain_list_response(
                store.clone(),
                resolved.tenant,
                include_stale,
                limit,
                offset,
                layer,
            )
            .await
        }
        TopologyMonolith::PostgresLive(store) => {
            network_domain_list_response(
                store.clone(),
                resolved.tenant,
                include_stale,
                limit,
                offset,
                layer,
            )
            .await
        }
    }
}

async fn network_domain_list_response<S>(
    store: S,
    tenant: Option<TenantId>,
    include_stale: bool,
    limit: u32,
    offset: u32,
    layer: atlas_domain::NetworkLayer,
) -> Response
where
    S: Clone + AsyncCatalogStore + AsyncRuntimeStore + AsyncGovernanceStore,
{
    let page = Page { limit, offset };
    let query = TopologyQueryService::new(store.clone());
    // 租户口径与其它列表一致：多客户部署用选中的那个，单库部署退回库里唯一的那个。
    let domains = match tenant {
        Some(tenant_id) => AsyncCatalogStore::list_network_domains(&store, tenant_id, page).await,
        None => match query.default_tenant_id_async().await {
            Ok(Some(tenant_id)) => {
                AsyncCatalogStore::list_network_domains(&store, tenant_id, page).await
            }
            // 空库：没有租户就等于没有资产。
            Ok(None) => Ok(Vec::new()),
            Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
        },
    };
    let domains = match domains {
        Ok(domains) => domains,
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    };

    // 子网与主机关联各读一遍再分组：面板要的是「整个账号的网络」，逐域逐段查会 N+M 次往返。
    let tenant_id = domains.first().map(|domain| domain.tenant_id);
    let segments = match tenant_id {
        Some(tenant_id) => {
            AsyncCatalogStore::list_network_segments(&store, tenant_id, full_page()).await
        }
        None => Ok(Vec::new()),
    };
    let segments = match segments {
        Ok(segments) => segments,
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    };
    let hosts = match tenant_id {
        Some(tenant_id) => AsyncCatalogStore::list_hosts(&store, tenant_id, full_page()).await,
        None => Ok(Vec::new()),
    };
    let hosts = match hosts {
        Ok(hosts) => hosts,
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    };

    // 每个子网还挂着几台机：只数没封口的关联，且**按主机去重** —— 同一台机在同一个
    // /24 里有两个地址（eth0 + br-*）会留下两条敞开关联，按关联条数算会多一台。
    // 同一个扫描顺手按域去重：子网计数相加会把多网卡主机算多次。
    //
    // 域的子网映射要和列表用**同一个可见性**：默认视图里退役段不列出，那它上面的主机
    // 也不能算进域的主机数 —— 否则会出现「域上有 5 台，子网相加只有 4 台」，而且那台
    // 主机在页面上一个子网卡都找不到。
    //
    // 层同理：每层只看**本层**的关联。子网属于哪一层由「它的关联」推导，
    // 没有关联的段（云子网）归物理层。
    let segment_domain: std::collections::BTreeMap<Uuid, Uuid> = segments
        .iter()
        .filter(|segment| include_stale || segment.stale_at.is_none())
        .filter_map(|segment| {
            segment
                .network_domain_id
                .map(|domain| (segment.network_segment_id, domain))
        })
        .collect();
    let mut segment_layers: std::collections::BTreeMap<
        Uuid,
        std::collections::BTreeSet<atlas_domain::NetworkLayer>,
    > = std::collections::BTreeMap::new();
    let mut segment_hosts: std::collections::BTreeMap<Uuid, std::collections::BTreeSet<Uuid>> =
        std::collections::BTreeMap::new();
    let mut domain_hosts: std::collections::BTreeMap<Uuid, std::collections::BTreeSet<Uuid>> =
        std::collections::BTreeMap::new();
    for host in &hosts {
        if host.stale_at.is_some() {
            continue;
        }
        let Ok(assocs) =
            AsyncRuntimeStore::list_host_net_assocs(&store, host.host_id, full_page()).await
        else {
            continue;
        };
        for assoc in assocs {
            if assoc.validity.valid_to.is_some() {
                continue;
            }
            segment_layers
                .entry(assoc.network_segment_id)
                .or_default()
                .insert(assoc.layer);
            if assoc.layer != layer {
                continue;
            }
            segment_hosts
                .entry(assoc.network_segment_id)
                .or_default()
                .insert(host.host_id);
            if let Some(domain) = segment_domain.get(&assoc.network_segment_id) {
                domain_hosts
                    .entry(*domain)
                    .or_default()
                    .insert(host.host_id);
            }
        }
    }
    // 子网属于哪一层：有关联就看请求的层在不在；没有关联的**只有云子网**算物理层。
    // 端侧段一旦没人挂着，它就不再是「这台机的位置」（它会按空闲窗口退役）——
    // 不能让它在图上以空框形式多待 24h。
    let cloud_owned: std::collections::BTreeSet<Uuid> = segments
        .iter()
        .filter(|segment| segment.cloud_account.is_some() || segment.external_ref.is_some())
        .map(|segment| segment.network_segment_id)
        .collect();
    let visible = |segment_id: Uuid| -> bool {
        match segment_layers.get(&segment_id) {
            Some(layers) => layers.contains(&layer),
            None => {
                layer == atlas_domain::NetworkLayer::Physical && cloud_owned.contains(&segment_id)
            }
        }
    };

    let mut by_domain: std::collections::BTreeMap<Uuid, Vec<NetworkSegmentHttpItem>> =
        std::collections::BTreeMap::new();
    for segment in segments {
        if !include_stale && segment.stale_at.is_some() {
            continue;
        }
        if !visible(segment.network_segment_id) {
            continue;
        }
        let item = NetworkSegmentHttpItem {
            id: segment.network_segment_id,
            external_ref: segment.external_ref,
            name: segment.name,
            cidr: segment.cidr,
            gateway_ip: segment.gateway_ip,
            address_family: format!("{:?}", segment.address_family),
            region: segment.region,
            region_name: segment.region_name,
            zone: segment.zone,
            route_table_id: segment.route_table_id,
            network_acl_id: segment.network_acl_id,
            tags: segment
                .tags
                .map(|tags| tags.into_iter().map(CloudTagHttpItem::from).collect()),
            cloud_account: segment.cloud_account,
            stale: segment.stale_at.is_some(),
            host_count: segment_hosts
                .get(&segment.network_segment_id)
                .map_or(0, std::collections::BTreeSet::len),
        };
        if let Some(domain_id) = segment.network_domain_id {
            by_domain.entry(domain_id).or_default().push(item);
        }
    }

    let network_domains: Vec<NetworkDomainHttpItem> = domains
        .into_iter()
        .filter(|domain| include_stale || domain.stale_at.is_none())
        .map(|domain| NetworkDomainHttpItem {
            id: domain.network_domain_id,
            external_ref: domain.external_ref,
            name: domain.name,
            cidr: domain.cidr,
            kind: format!("{:?}", domain.kind),
            region: domain.region,
            region_name: domain.region_name,
            tags: domain
                .tags
                .map(|tags| tags.into_iter().map(CloudTagHttpItem::from).collect()),
            cloud_account: domain.cloud_account,
            stale: domain.stale_at.is_some(),
            stale_at: domain.stale_at.map(|at| at.to_rfc3339()),
            host_count: domain_hosts
                .get(&domain.network_domain_id)
                .map_or(0, std::collections::BTreeSet::len),
            segments: by_domain
                .remove(&domain.network_domain_id)
                .unwrap_or_default(),
        })
        .collect();

    (
        StatusCode::OK,
        Json(NetworkDomainListHttpEnvelope {
            status: "ok",
            data: NetworkDomainListHttpView {
                networkDomains: network_domains,
                limit,
                offset,
            },
        }),
    )
        .into_response()
}

/// 列表接口内部用的「不限页」。
fn full_page() -> Page {
    Page {
        limit: i32::MAX as u32,
        offset: 0,
    }
}

/// 公网 IP 列表（分页）：EIP 与普通公网 IP（WanIP）都在内，靠 `addressType` 区分。
#[utoipa::path(
    get,
    path = "/api/public-ips",
    tag = "topology",
    summary = "公网 IP 列表（分页）",
    params(PublicIpListQuery),
    responses((status = 200, description = "公网 IP 列表（EIP + WanIP）", body = PublicIpListHttpEnvelope))
)]
async fn get_public_ips(
    State(state): State<HttpAppState>,
    Query(query): Query<PublicIpListQuery>,
) -> Response {
    let include_stale = query.include_stale.unwrap_or(false);
    let limit = query.limit.unwrap_or(50).clamp(1, 500);
    let offset = query.offset.unwrap_or(0);
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };

    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            public_ip_list_response(store.clone(), resolved.tenant, include_stale, limit, offset)
                .await
        }
        TopologyMonolith::PostgresMock(store) => {
            public_ip_list_response(store.clone(), resolved.tenant, include_stale, limit, offset)
                .await
        }
        TopologyMonolith::PostgresLive(store) => {
            public_ip_list_response(store.clone(), resolved.tenant, include_stale, limit, offset)
                .await
        }
    }
}

async fn public_ip_list_response<S>(
    store: S,
    tenant: Option<TenantId>,
    include_stale: bool,
    limit: u32,
    offset: u32,
) -> Response
where
    S: Clone + AsyncCatalogStore + AsyncRuntimeStore + AsyncGovernanceStore,
{
    // 租户口径与其它列表一致：多客户部署用选中的那个，单库部署退回库里唯一的那个。
    let query = TopologyQueryService::new(store.clone());
    let tenant_id = match tenant {
        Some(tenant_id) => Some(tenant_id),
        None => match query.default_tenant_id_async().await {
            Ok(tenant_id) => tenant_id,
            Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
        },
    };
    let page = Page { limit, offset };
    let listed = match tenant_id {
        Some(tenant_id) => AsyncCatalogStore::list_elastic_ips(&store, tenant_id, page).await,
        // 空库：没有租户就等于没有资产，返回空列表而不是错误。
        None => AsyncCatalogStore::list_all_elastic_ips(&store, page).await,
    };
    let ips = match listed {
        Ok(ips) => ips,
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    };
    let public_ips: Vec<PublicIpHttpItem> = ips
        .into_iter()
        .filter(|ip| include_stale || ip.stale_at.is_none())
        .map(|ip| {
            let binding = ip.binding;
            PublicIpHttpItem {
                id: ip.elastic_ip_id,
                external_ref: ip.external_ref,
                address: ip.address,
                status: ip.status.as_str().to_string(),
                address_type: ip.address_type.map(|value| value.as_str().to_string()),
                region: ip.region,
                provider: ip.provider,
                charge_type: ip.charge_type,
                bandwidth_mbps: ip.bandwidth_mbps,
                cloud_account: ip.cloud_account,
                bound_target_kind: binding
                    .as_ref()
                    .map(|binding| binding.target_kind.as_str().to_string()),
                bound_host_id: binding.as_ref().and_then(|binding| binding.host_id),
                bound_external_target_ref: binding
                    .as_ref()
                    .and_then(|binding| binding.external_target_ref.clone()),
                bound_since: binding
                    .as_ref()
                    .and_then(|binding| binding.bound_since)
                    .map(|at| at.to_rfc3339()),
                last_inventory_at: ip.last_inventory_at.to_rfc3339(),
                stale: ip.stale_at.is_some(),
                stale_at: ip.stale_at.map(|at| at.to_rfc3339()),
            }
        })
        .collect();
    (
        StatusCode::OK,
        Json(PublicIpListHttpEnvelope {
            status: "ok",
            data: PublicIpListHttpView {
                publicIps: public_ips,
                limit,
                offset,
            },
        }),
    )
        .into_response()
}

#[utoipa::path(
    get,
    path = "/api/hosts",
    tag = "topology",
    summary = "主机列表（分页）",
    params(HostListQuery),
    responses(
        (status = 200, description = "主机列表", body = HostListHttpEnvelope),
    )
)]
async fn get_hosts(
    State(state): State<HttpAppState>,
    Query(query): Query<HostListQuery>,
) -> Response {
    // 缺省 = active：`/api/hosts` 一直回答「现在有哪几台机」，
    // 退役行保留只是为了历史，不能因为多了一个筛选参数就悄悄把默认口径改宽。
    let lifecycle = query
        .lifecycle
        .map(HostLifecycleFilter::from)
        .unwrap_or(HostLifecycleFilter::Active);
    let limit = query.limit.unwrap_or(50).clamp(1, 500);
    let offset = query.offset.unwrap_or(0);
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };

    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            host_list_response(store.clone(), lifecycle, limit, offset).await
        }
        TopologyMonolith::PostgresMock(store) => {
            host_list_response(store.clone(), lifecycle, limit, offset).await
        }
        TopologyMonolith::PostgresLive(store) => {
            host_list_response(store.clone(), lifecycle, limit, offset).await
        }
    }
}

// ---------------------------------------------------------------------------
// 业务单元（BusinessUnit）
//
// 业务域（BusinessDomain）是架构树；业务单元是与其正交的归属维度。
// 这里只放业务单元的读面；写面在后续提交里加（需要 X-Actor + write 角色）。
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct BusinessUnitListQuery {
    tenant: Option<String>,
    limit: Option<u32>,
    offset: Option<u32>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct BusinessUnitHttpItem {
    id: Uuid,
    name: String,
    external_id: Option<String>,
    source_system: Option<String>,
    origin: String,
    parent_id: Option<Uuid>,
    state: String,
    host_count: usize,
    service_count: usize,
    created_at: String,
    updated_at: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct BusinessMembershipHttpItem {
    id: Uuid,
    business_unit_id: Uuid,
    target_kind: String,
    target_id: Uuid,
    /// 目标的可读名（主机名 / 服务名）；解析不到就是 `null`。
    target_name: Option<String>,
    source: String,
    confidence: String,
    primary: bool,
    allocation_weight: Option<f64>,
    rule: Option<String>,
    valid_from: String,
    valid_to: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct BusinessUnitListHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: BusinessUnitListHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct BusinessUnitListHttpView {
    units: Vec<BusinessUnitHttpItem>,
    limit: u32,
    offset: u32,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct BusinessUnitDetailHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: BusinessUnitDetailHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct BusinessUnitDetailHttpView {
    unit: BusinessUnitHttpItem,
    memberships: Vec<BusinessMembershipHttpItem>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct BusinessMembershipListHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: BusinessMembershipListHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct BusinessMembershipListHttpView {
    memberships: Vec<BusinessMembershipHttpItem>,
    limit: u32,
    offset: u32,
}

fn tenant_required_response() -> Response {
    tenant_error(crate::cells::ResolveError::Required)
}

/// 多客户部署从 cell 拿租户；单库部署允许用 `?tenant=<uuid>` 显式给一个。
///
/// 单库模式本来没有租户边界；业务单元必须有租户，所以这里只接受 UUID，
/// 不接受客户号（客户号由 cells 解析，走到这里已经解析过了）。
fn resolve_tenant_id(resolved: &Resolved, raw: Option<&str>) -> Option<TenantId> {
    resolved.tenant.or_else(|| {
        raw.and_then(|value| Uuid::parse_str(value.trim()).ok())
            .map(TenantId)
    })
}

#[utoipa::path(
    get,
    path = "/api/business-units",
    tag = "business-unit",
    summary = "业务单元列表",
    params(BusinessUnitListQuery),
    responses(
        (status = 200, description = "业务单元列表", body = BusinessUnitListHttpEnvelope),
        (status = 400, description = "多客户部署缺少 tenant"),
    )
)]
async fn get_business_units(
    State(state): State<HttpAppState>,
    Query(query): Query<BusinessUnitListQuery>,
) -> Response {
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };
    let Some(tenant) = resolve_tenant_id(&resolved, query.tenant.as_deref()) else {
        return tenant_required_response();
    };
    let limit = query.limit.unwrap_or(50).clamp(1, 500);
    let offset = query.offset.unwrap_or(0);
    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            business_unit_list_response(store.clone(), tenant, limit, offset).await
        }
        TopologyMonolith::PostgresMock(store) => {
            business_unit_list_response(store.clone(), tenant, limit, offset).await
        }
        TopologyMonolith::PostgresLive(store) => {
            business_unit_list_response(store.clone(), tenant, limit, offset).await
        }
    }
}

#[utoipa::path(
    get,
    path = "/api/business-units/{id}",
    tag = "business-unit",
    summary = "业务单元详情",
    params(
        ("id" = Uuid, Path, description = "业务单元 ID"),
        ("tenant" = Option<String>, Query, description = "多客户部署：选择客户库"),
    ),
    responses(
        (status = 200, description = "业务单元详情", body = BusinessUnitDetailHttpEnvelope),
        (status = 404, description = "业务单元不存在或不在该客户"),
    )
)]
async fn get_business_unit(
    State(state): State<HttpAppState>,
    AxumPath(id): AxumPath<Uuid>,
    Query(query): Query<TenantQuery>,
) -> Response {
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };
    let Some(tenant) = resolve_tenant_id(&resolved, query.tenant.as_deref()) else {
        return tenant_required_response();
    };
    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            business_unit_detail_response(store.clone(), tenant, id).await
        }
        TopologyMonolith::PostgresMock(store) => {
            business_unit_detail_response(store.clone(), tenant, id).await
        }
        TopologyMonolith::PostgresLive(store) => {
            business_unit_detail_response(store.clone(), tenant, id).await
        }
    }
}

/// 业务单元结构图的单次最多处理主机数。
///
/// 每台主机要多查几项（网卡关联 / 服务实例）；上限保证响应时间可控，
/// 超出时返回 `truncated = true`。
const BUSINESS_UNIT_TOPOLOGY_HOST_LIMIT: usize = 200;
/// 每台主机拉多少条端点（只为聚合服务的监听端口，不返回明细）。
const BUSINESS_UNIT_TOPOLOGY_ENDPOINT_PAGE: u32 = 500;
/// 单台主机最多扫多少条端点：防止病态主机（大量临时端口）把响应拖死。
const BUSINESS_UNIT_TOPOLOGY_ENDPOINT_SCAN_LIMIT: u32 = 2000;

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct BusinessUnitTopologyHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: BusinessUnitTopologyHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct BusinessUnitTopologyHttpView {
    business_unit: BusinessUnitRefHttpView,
    nodes: Vec<TopologyNodeHttpView>,
    edges: Vec<TopologyEdgeHttpView>,
    metadata: BusinessUnitTopologyMetaHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct BusinessUnitRefHttpView {
    id: Uuid,
    name: String,
}

/// 节点：`kind` 是闭集 `host | service | network_segment | network_domain`。
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct TopologyNodeHttpView {
    /// `"<kind>:<uuid>"`：跨类型不会撞 id。
    id: String,
    kind: String,
    label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    properties: Option<serde_json::Value>,
}

/// 边：`kind` 是 `host_network_assoc | network_domain_assoc | host_service_assoc`。
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct TopologyEdgeHttpView {
    id: String,
    kind: String,
    source: String,
    target: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct BusinessUnitTopologyMetaHttpView {
    host_count: usize,
    service_count: usize,
    segment_count: usize,
    domain_count: usize,
    generated_at: String,
    truncated: bool,
}

fn topology_node_id(kind: &str, id: Uuid) -> String {
    format!("{kind}:{id}")
}

#[utoipa::path(
    get,
    path = "/api/business-units/{id}/topology",
    tag = "business-unit",
    summary = "业务单元结构（主机 / 服务 / 网络）",
    params(
        ("id" = Uuid, Path, description = "业务单元 ID"),
        ("tenant" = Option<String>, Query, description = "多客户部署：选择客户库"),
    ),
    responses(
        (status = 200, description = "结构图", body = BusinessUnitTopologyHttpEnvelope),
        (status = 404, description = "业务单元不存在或不在该客户"),
    )
)]
async fn get_business_unit_topology(
    State(state): State<HttpAppState>,
    AxumPath(id): AxumPath<Uuid>,
    Query(query): Query<TenantQuery>,
) -> Response {
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };
    let Some(tenant) = resolve_tenant_id(&resolved, query.tenant.as_deref()) else {
        return tenant_required_response();
    };
    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            business_unit_topology_response(store.clone(), tenant, id).await
        }
        TopologyMonolith::PostgresMock(store) => {
            business_unit_topology_response(store.clone(), tenant, id).await
        }
        TopologyMonolith::PostgresLive(store) => {
            business_unit_topology_response(store.clone(), tenant, id).await
        }
    }
}

async fn business_unit_topology_response<S>(store: S, tenant: TenantId, id: Uuid) -> Response
where
    S: Clone + AsyncCatalogStore + AsyncRuntimeStore,
{
    let unit = match store.get_business_unit(id).await {
        Ok(Some(unit)) if unit.tenant_id == tenant => unit,
        Ok(_) => return business_unit_not_found(),
        Err(err) => return storage_error_response(err),
    };

    let memberships = match store
        .list_active_business_memberships_for_unit(
            tenant,
            id,
            Page {
                limit: 500,
                offset: 0,
            },
        )
        .await
    {
        Ok(items) => items,
        Err(err) => return storage_error_response(err),
    };
    let mut truncated = memberships.len() >= 500;

    let mut hosts = Vec::new();
    for membership in memberships
        .iter()
        .filter(|membership| membership.target_kind == BusinessTargetKind::Host)
    {
        if hosts.len() >= BUSINESS_UNIT_TOPOLOGY_HOST_LIMIT {
            truncated = true;
            break;
        }
        match store.get_host(membership.target_id).await {
            Ok(Some(host)) if host.tenant_id == tenant => hosts.push(host),
            Ok(_) => {}
            Err(err) => return storage_error_response(err),
        }
    }

    let mut domains: BTreeMap<Uuid, atlas_domain::NetworkDomain> = BTreeMap::new();
    let mut segments: BTreeMap<Uuid, atlas_domain::NetworkSegment> = BTreeMap::new();
    let mut services: BTreeMap<Uuid, atlas_domain::ServiceEntity> = BTreeMap::new();
    // 服务 → 监听端口（跨主机去重）：分层（接入/应用/中间件/数据）的事实依据。
    let mut service_ports: BTreeMap<Uuid, BTreeSet<i32>> = BTreeMap::new();
    // (kind, source, target)：同一台主机多次报同一子网时只留一条边。
    let mut edges: BTreeSet<(String, String, String)> = BTreeSet::new();

    for host in &hosts {
        let host_node = topology_node_id("host", host.host_id);

        let assocs = match store
            .list_host_net_assocs(
                host.host_id,
                Page {
                    limit: 200,
                    offset: 0,
                },
            )
            .await
        {
            Ok(items) => items,
            Err(err) => return storage_error_response(err),
        };
        for assoc in assocs {
            // 换过网的机器会同时留下两条关联：封口的那条是历史。结构图只画现在，
            // 否则同一台机会同时连到「端侧报的旧网段」和「云侧登记的现网段」。
            if assoc.validity.valid_to.is_some() {
                continue;
            }
            // 结构图只看物理网络（VPC / 子网）：容器桥和 overlay 会把同一台机
            // 连到一堆 docker0 / veth 上，读不出「这个单元在哪些网络里」。
            if assoc.layer != NetworkLayer::Physical {
                continue;
            }
            match store.get_network_segment(assoc.network_segment_id).await {
                // 退役（`stale_at`）的网段不画：端侧先报、云侧台账接手后旧行会退役，
                // 两条同 CIDR 的段并排出现只会让人以为有两张网。
                Ok(Some(segment)) if segment.tenant_id == tenant && segment.stale_at.is_none() => {
                    let segment_node =
                        topology_node_id("network_segment", segment.network_segment_id);
                    edges.insert((
                        "host_network_assoc".to_string(),
                        host_node.clone(),
                        segment_node.clone(),
                    ));
                    if let Some(domain_id) = segment.network_domain_id {
                        match store.get_network_domain(domain_id).await {
                            Ok(Some(domain))
                                if domain.tenant_id == tenant && domain.stale_at.is_none() =>
                            {
                                edges.insert((
                                    "network_domain_assoc".to_string(),
                                    topology_node_id("network_domain", domain_id),
                                    segment_node,
                                ));
                                domains.insert(domain_id, domain);
                            }
                            Ok(_) => {}
                            Err(err) => return storage_error_response(err),
                        }
                    }
                    segments.insert(segment.network_segment_id, segment);
                }
                Ok(_) => {}
                Err(err) => return storage_error_response(err),
            }
        }

        // 主机上的服务：进程 → binding → service_instance → service。
        let instance_ids = match store.list_instance_ids_for_host(host.host_id).await {
            Ok(items) => items,
            Err(err) => return storage_error_response(err),
        };
        // 端口台账按主机拉，再按服务聚合。
        // 为什么不放在前端关联 `/api/endpoints`：结构图一次要看几十个服务，
        // 前端逐个筛是 N 次请求；这里一次主机查询就能覆盖这台机上的所有服务。
        // 分页不是为了完整性（端口聚合不需要全量），是为了在「上限」处有个明确边界。
        // 覆盖范围取决于存储层如何把端点归到主机：两个实现都只认 Process 绑定
        // （见 `LIST_ENDPOINTS`），所以只有容器 / Pod 绑定的实例拿不到端口，
        // 前端会退回按服务名分层 —— 宁可没端口，也不猜。
        let endpoint_filter = atlas_domain::EndpointFilter {
            host_id: Some(host.host_id),
            service_id: None,
            port: None,
            protocol: None,
        };
        let mut offset = 0u32;
        loop {
            let items = match store
                .list_endpoints(
                    tenant,
                    &endpoint_filter,
                    Page {
                        limit: BUSINESS_UNIT_TOPOLOGY_ENDPOINT_PAGE,
                        offset,
                    },
                )
                .await
            {
                Ok(items) => items,
                Err(err) => return storage_error_response(err),
            };
            for item in &items {
                // 端口来自采集端，不做合法性信任：0 / 负数 / 越界一律丢掉。
                let port = item.endpoint.port;
                if (1..=65535).contains(&port) {
                    service_ports
                        .entry(item.service_id)
                        .or_default()
                        .insert(port);
                }
            }
            if (items.len() as u32) < BUSINESS_UNIT_TOPOLOGY_ENDPOINT_PAGE {
                break;
            }
            offset += BUSINESS_UNIT_TOPOLOGY_ENDPOINT_PAGE;
            if offset >= BUSINESS_UNIT_TOPOLOGY_ENDPOINT_SCAN_LIMIT {
                break;
            }
        }
        for instance_id in instance_ids {
            let instance = match store.get_service_instance(instance_id).await {
                Ok(Some(instance)) if instance.tenant_id == tenant => instance,
                Ok(_) => continue,
                Err(err) => return storage_error_response(err),
            };
            match store.get_service(instance.service_id).await {
                Ok(Some(service)) if service.tenant_id == tenant => {
                    edges.insert((
                        "host_service_assoc".to_string(),
                        host_node.clone(),
                        topology_node_id("service", service.service_id),
                    ));
                    services.insert(service.service_id, service);
                }
                Ok(_) => {}
                Err(err) => return storage_error_response(err),
            }
        }
    }

    let mut nodes =
        Vec::with_capacity(domains.len() + segments.len() + hosts.len() + services.len());
    for domain in domains.values() {
        nodes.push(TopologyNodeHttpView {
            id: topology_node_id("network_domain", domain.network_domain_id),
            kind: "network_domain".to_string(),
            label: domain.name.clone(),
            properties: Some(json!({
                "cidr": domain.cidr,
                "networkDomainKind": domain.kind,
            })),
        });
    }
    for segment in segments.values() {
        let domain_name = segment
            .network_domain_id
            .and_then(|domain_id| domains.get(&domain_id))
            .map(|domain| domain.name.clone());
        nodes.push(TopologyNodeHttpView {
            id: topology_node_id("network_segment", segment.network_segment_id),
            kind: "network_segment".to_string(),
            label: segment.name.clone(),
            properties: Some(json!({
                "cidr": segment.cidr,
                "gatewayIp": segment.gateway_ip,
                "domainName": domain_name,
            })),
        });
    }
    for host in &hosts {
        nodes.push(TopologyNodeHttpView {
            id: topology_node_id("host", host.host_id),
            kind: "host".to_string(),
            label: host.host_name.clone(),
            properties: Some(json!({
                "hostName": host.host_name,
                "machineId": host.machine_id,
                "stale": host.stale_at.is_some(),
            })),
        });
    }
    for service in services.values() {
        nodes.push(TopologyNodeHttpView {
            id: topology_node_id("service", service.service_id),
            kind: "service".to_string(),
            label: service.name.clone(),
            properties: Some(json!({
                "serviceType": service.service_type,
                "boundary": service.boundary,
                // 前端按端口分层（80/443/8080 接入、5432/3306 … 数据）；
                // 没采到端点的服务给空数组，不编造。
                "ports": service_ports
                    .get(&service.service_id)
                    .map(|ports| ports.iter().copied().collect::<Vec<_>>())
                    .unwrap_or_default(),
            })),
        });
    }

    let edge_items = edges
        .into_iter()
        .map(|(kind, source, target)| TopologyEdgeHttpView {
            id: format!("{kind}:{source}->{target}"),
            kind,
            source,
            target,
        })
        .collect();

    (
        StatusCode::OK,
        Json(BusinessUnitTopologyHttpEnvelope {
            status: "ok",
            data: BusinessUnitTopologyHttpView {
                business_unit: BusinessUnitRefHttpView {
                    id: unit.business_unit_id,
                    name: unit.name,
                },
                nodes,
                edges: edge_items,
                metadata: BusinessUnitTopologyMetaHttpView {
                    host_count: hosts.len(),
                    service_count: services.len(),
                    segment_count: segments.len(),
                    domain_count: domains.len(),
                    generated_at: chrono::Utc::now().to_rfc3339(),
                    truncated,
                },
            },
        }),
    )
        .into_response()
}

#[utoipa::path(
    get,
    path = "/api/business-units/{id}/memberships",
    tag = "business-unit",
    summary = "业务单元归属明细",
    params(
        ("id" = Uuid, Path, description = "业务单元 ID"),
        BusinessUnitMembershipListQuery,
    ),
    responses(
        (status = 200, description = "归属明细", body = BusinessMembershipListHttpEnvelope),
        (status = 404, description = "业务单元不存在或不在该客户"),
    )
)]
async fn get_business_unit_memberships(
    State(state): State<HttpAppState>,
    AxumPath(id): AxumPath<Uuid>,
    Query(query): Query<BusinessUnitMembershipListQuery>,
) -> Response {
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };
    let Some(tenant) = resolve_tenant_id(&resolved, query.tenant.as_deref()) else {
        return tenant_required_response();
    };
    let limit = query.limit.unwrap_or(100).clamp(1, 500);
    let offset = query.offset.unwrap_or(0);
    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            business_membership_list_response(store.clone(), tenant, id, limit, offset).await
        }
        TopologyMonolith::PostgresMock(store) => {
            business_membership_list_response(store.clone(), tenant, id, limit, offset).await
        }
        TopologyMonolith::PostgresLive(store) => {
            business_membership_list_response(store.clone(), tenant, id, limit, offset).await
        }
    }
}

#[derive(Debug, Clone, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct BusinessUnitMembershipListQuery {
    tenant: Option<String>,
    limit: Option<u32>,
    offset: Option<u32>,
}

fn business_unit_item(
    unit: &BusinessUnit,
    host_count: usize,
    service_count: usize,
) -> BusinessUnitHttpItem {
    BusinessUnitHttpItem {
        id: unit.business_unit_id,
        name: unit.name.clone(),
        external_id: unit.external_id.clone(),
        source_system: unit.source_system.clone(),
        origin: unit.origin.as_str().to_string(),
        parent_id: unit.parent_id,
        state: unit.state.as_str().to_string(),
        host_count,
        service_count,
        created_at: unit.created_at.to_rfc3339(),
        updated_at: unit.updated_at.to_rfc3339(),
    }
}

fn business_membership_item(
    membership: &BusinessMembership,
    target_name: Option<String>,
) -> BusinessMembershipHttpItem {
    BusinessMembershipHttpItem {
        id: membership.membership_id,
        business_unit_id: membership.business_unit_id,
        target_kind: membership.target_kind.as_str().to_string(),
        target_id: membership.target_id,
        target_name,
        source: membership.source.as_str().to_string(),
        confidence: format!("{:?}", membership.confidence).to_lowercase(),
        primary: membership.is_primary,
        allocation_weight: membership.allocation_weight,
        rule: membership.rule.clone(),
        valid_from: membership.validity.valid_from.to_rfc3339(),
        valid_to: membership.validity.valid_to.map(|value| value.to_rfc3339()),
    }
}

/// 按业务单元统计当前 active 归属数。
///
/// P0 用分页扫一遍，不新增聚合查询；数据量起来后再换成 `GROUP BY`。
async fn active_membership_counts<S>(
    store: &S,
    tenant: TenantId,
) -> StorageResult<std::collections::BTreeMap<Uuid, (usize, usize)>>
where
    S: AsyncCatalogStore,
{
    let mut counts = std::collections::BTreeMap::new();
    let mut offset = 0u32;
    loop {
        let batch = store
            .list_business_memberships(tenant, Page { limit: 500, offset })
            .await?;
        if batch.is_empty() {
            break;
        }
        let len = batch.len();
        for membership in batch {
            if !membership.is_active() {
                continue;
            }
            let entry = counts
                .entry(membership.business_unit_id)
                .or_insert((0usize, 0usize));
            match membership.target_kind {
                BusinessTargetKind::Host => entry.0 += 1,
                BusinessTargetKind::Service => entry.1 += 1,
                _ => {}
            }
        }
        if len < 500 {
            break;
        }
        offset += 500;
    }
    Ok(counts)
}

async fn business_unit_list_response<S>(
    store: S,
    tenant: TenantId,
    limit: u32,
    offset: u32,
) -> Response
where
    S: Clone + AsyncCatalogStore,
{
    let units = match store
        .list_business_units(tenant, Page { limit, offset })
        .await
    {
        Ok(units) => units,
        Err(err) => return storage_error_response(err),
    };
    let counts = match active_membership_counts(&store, tenant).await {
        Ok(counts) => counts,
        Err(err) => return storage_error_response(err),
    };
    let items = units
        .iter()
        .map(|unit| {
            let (host_count, service_count) = counts
                .get(&unit.business_unit_id)
                .copied()
                .unwrap_or((0, 0));
            business_unit_item(unit, host_count, service_count)
        })
        .collect();
    (
        StatusCode::OK,
        Json(BusinessUnitListHttpEnvelope {
            status: "ok",
            data: BusinessUnitListHttpView {
                units: items,
                limit,
                offset,
            },
        }),
    )
        .into_response()
}

async fn business_membership_target_name<S>(
    store: &S,
    membership: &BusinessMembership,
) -> Option<String>
where
    S: AsyncCatalogStore,
{
    match membership.target_kind {
        BusinessTargetKind::Host => store
            .get_host(membership.target_id)
            .await
            .ok()
            .flatten()
            .map(|host| host.host_name),
        BusinessTargetKind::Service => store
            .get_service(membership.target_id)
            .await
            .ok()
            .flatten()
            .map(|service| service.name),
        _ => None,
    }
}

async fn business_unit_detail_response<S>(store: S, tenant: TenantId, id: Uuid) -> Response
where
    S: Clone + AsyncCatalogStore,
{
    let unit = match store.get_business_unit(id).await {
        Ok(Some(unit)) if unit.tenant_id == tenant => unit,
        Ok(_) => return business_unit_not_found(),
        Err(err) => return storage_error_response(err),
    };
    let memberships = match store
        .list_active_business_memberships_for_unit(
            tenant,
            id,
            Page {
                limit: 200,
                offset: 0,
            },
        )
        .await
    {
        Ok(items) => items,
        Err(err) => return storage_error_response(err),
    };
    let mut items = Vec::with_capacity(memberships.len());
    for membership in memberships {
        let name = business_membership_target_name(&store, &membership).await;
        items.push(business_membership_item(&membership, name));
    }
    let counts = match active_membership_counts(&store, tenant).await {
        Ok(counts) => counts,
        Err(err) => return storage_error_response(err),
    };
    let (host_count, service_count) = counts.get(&id).copied().unwrap_or((0, 0));
    (
        StatusCode::OK,
        Json(BusinessUnitDetailHttpEnvelope {
            status: "ok",
            data: BusinessUnitDetailHttpView {
                unit: business_unit_item(&unit, host_count, service_count),
                memberships: items,
            },
        }),
    )
        .into_response()
}

async fn business_membership_list_response<S>(
    store: S,
    tenant: TenantId,
    id: Uuid,
    limit: u32,
    offset: u32,
) -> Response
where
    S: Clone + AsyncCatalogStore,
{
    match store.get_business_unit(id).await {
        Ok(Some(unit)) if unit.tenant_id == tenant => {}
        Ok(_) => return business_unit_not_found(),
        Err(err) => return storage_error_response(err),
    }
    let memberships = match store
        .list_active_business_memberships_for_unit(tenant, id, Page { limit, offset })
        .await
    {
        Ok(items) => items,
        Err(err) => return storage_error_response(err),
    };
    let items = memberships
        .iter()
        .map(|membership| business_membership_item(membership, None))
        .collect();
    (
        StatusCode::OK,
        Json(BusinessMembershipListHttpEnvelope {
            status: "ok",
            data: BusinessMembershipListHttpView {
                memberships: items,
                limit,
                offset,
            },
        }),
    )
        .into_response()
}

fn business_unit_not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(
            json!({ "status": "error", "code": "business_unit_not_found",
            "message": "business unit not found in this tenant" }),
        ),
    )
        .into_response()
}

fn storage_error_response(err: atlas_storage::StorageError) -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({ "status": "error", "code": "storage_error",
            "message": err.to_string() })),
    )
        .into_response()
}

// ---------------------------------------------------------------------------
// 业务单元写面（P0：手工维护）
//
// 写请求必须带 `X-Actor`（由 BFF 从已认证的 `principal.subject` 注入）；
// 角色校验在 BFF 侧完成，Atlas 侧只要求 actor 非空。
// 完整的审计列（created_by / updated_by）放在 P1，与推断引擎一起做。
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, serde::Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct CreateBusinessUnitRequest {
    name: String,
    #[serde(default)]
    external_id: Option<String>,
    #[serde(default)]
    source_system: Option<String>,
    #[serde(default)]
    parent_id: Option<Uuid>,
}

#[derive(Debug, Clone, serde::Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct UpdateBusinessUnitRequest {
    #[serde(default)]
    name: Option<String>,
    /// 缺省 = 不改；显式 `null` = 清空父单元。
    #[serde(default, deserialize_with = "deserialize_some")]
    #[schema(value_type = Option<Uuid>)]
    parent_id: Option<Option<Uuid>>,
}

/// 区分「字段缺省」与「显式 null」：前者不动，后者清空。
fn deserialize_some<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de>,
{
    <Option<T> as serde::Deserialize>::deserialize(deserializer).map(Some)
}

/// 父单元必须存在、属于同一租户、且仍是生效状态；自己不能当自己的父。
async fn validate_parent_unit<S>(
    store: &S,
    tenant: TenantId,
    unit_id: Option<Uuid>,
    parent_id: Uuid,
) -> Result<(), Response>
where
    S: AsyncCatalogStore,
{
    if Some(parent_id) == unit_id {
        return Err(bad_request(
            "invalid_parent",
            "a unit cannot be its own parent",
        ));
    }
    match store.get_business_unit(parent_id).await {
        Ok(Some(parent)) if parent.tenant_id == tenant => {
            if parent.state != BusinessUnitState::Active {
                return Err(bad_request("invalid_parent", "parent unit is not active"));
            }
            Ok(())
        }
        Ok(_) => Err(bad_request(
            "invalid_parent",
            "parent unit not found in this tenant",
        )),
        Err(err) => Err(storage_error_response(err)),
    }
}

#[derive(Debug, Clone, serde::Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct UpsertBusinessMembershipRequest {
    business_unit_id: Uuid,
    target_kind: String,
    target_id: Uuid,
    #[serde(default)]
    primary: Option<bool>,
    #[serde(default)]
    allocation_weight: Option<f64>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct BusinessUnitHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: BusinessUnitHttpItem,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct BusinessMembershipHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: BusinessMembershipHttpItem,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct WriteAckHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: WriteAckHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct WriteAckHttpView {
    id: Uuid,
    retired: bool,
}

fn require_actor(headers: &HeaderMap) -> Result<String, Response> {
    headers
        .get("x-actor")
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "status": "error", "code": "actor_required",
                    "message": "write requests must carry X-Actor" })),
            )
                .into_response()
        })
}

fn resolve_write_target(
    state: &HttpAppState,
    tenant: Option<&str>,
) -> Result<(TopologyMonolith, TenantId), Response> {
    let resolved = state.resolve(tenant).map_err(tenant_error)?;
    let Some(tenant_id) = resolve_tenant_id(&resolved, tenant) else {
        return Err(tenant_required_response());
    };
    Ok((resolved.app, tenant_id))
}

fn bad_request(code: &str, message: impl Into<String>) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "status": "error", "code": code, "message": message.into() })),
    )
        .into_response()
}

fn conflict(code: &str, message: impl Into<String>) -> Response {
    (
        StatusCode::CONFLICT,
        Json(json!({ "status": "error", "code": code, "message": message.into() })),
    )
        .into_response()
}

#[utoipa::path(
    get,
    path = "/api/business-memberships",
    tag = "business-unit",
    summary = "全部业务单元归属（active）",
    params(BusinessUnitMembershipListQuery),
    responses(
        (status = 200, description = "归属列表", body = BusinessMembershipListHttpEnvelope),
    )
)]
async fn get_business_memberships(
    State(state): State<HttpAppState>,
    Query(query): Query<BusinessUnitMembershipListQuery>,
) -> Response {
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };
    let Some(tenant) = resolve_tenant_id(&resolved, query.tenant.as_deref()) else {
        return tenant_required_response();
    };
    let limit = query.limit.unwrap_or(500).clamp(1, 500);
    let offset = query.offset.unwrap_or(0);
    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            all_business_memberships_response(store.clone(), tenant, limit, offset).await
        }
        TopologyMonolith::PostgresMock(store) => {
            all_business_memberships_response(store.clone(), tenant, limit, offset).await
        }
        TopologyMonolith::PostgresLive(store) => {
            all_business_memberships_response(store.clone(), tenant, limit, offset).await
        }
    }
}

async fn all_business_memberships_response<S>(
    store: S,
    tenant: TenantId,
    limit: u32,
    offset: u32,
) -> Response
where
    S: Clone + AsyncCatalogStore,
{
    let memberships = match store
        .list_business_memberships(tenant, Page { limit, offset })
        .await
    {
        Ok(items) => items,
        Err(err) => return storage_error_response(err),
    };
    let items = memberships
        .iter()
        .filter(|membership| membership.is_active())
        .map(|membership| business_membership_item(membership, None))
        .collect();
    (
        StatusCode::OK,
        Json(BusinessMembershipListHttpEnvelope {
            status: "ok",
            data: BusinessMembershipListHttpView {
                memberships: items,
                limit,
                offset,
            },
        }),
    )
        .into_response()
}

#[utoipa::path(
    post,
    path = "/api/business-units",
    tag = "business-unit",
    summary = "新建业务单元（手工）",
    params(("tenant" = Option<String>, Query, description = "多客户部署：选择客户库")),
    request_body = CreateBusinessUnitRequest,
    responses(
        (status = 200, description = "已创建", body = BusinessUnitHttpEnvelope),
        (status = 401, description = "缺少 X-Actor"),
        (status = 409, description = "名称在租户内已被生效单元占用，或 external_id 冲突"),
    )
)]
async fn create_business_unit(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    Query(query): Query<TenantQuery>,
    Json(request): Json<CreateBusinessUnitRequest>,
) -> Response {
    let _actor = match require_actor(&headers) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let (app, tenant) = match resolve_write_target(&state, query.tenant.as_deref()) {
        Ok(target) => target,
        Err(response) => return response,
    };
    let name = request.name.trim().to_string();
    if name.is_empty() {
        return bad_request("invalid_name", "name must not be empty");
    }
    let now = chrono::Utc::now();
    let unit = BusinessUnit {
        business_unit_id: Uuid::new_v4(),
        tenant_id: tenant,
        source_system: request
            .source_system
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty()),
        external_id: request
            .external_id
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty()),
        origin: BusinessUnitOrigin::Manual,
        parent_id: request.parent_id,
        name,
        state: BusinessUnitState::Active,
        created_at: now,
        updated_at: now,
    };
    match &app {
        TopologyMonolith::Memory(store) => business_unit_create_response(store.clone(), unit).await,
        TopologyMonolith::PostgresMock(store) => {
            business_unit_create_response(store.clone(), unit).await
        }
        TopologyMonolith::PostgresLive(store) => {
            business_unit_create_response(store.clone(), unit).await
        }
    }
}

/// 同租户内名称（trim + 小写）不能重复，只约束**生效中**的业务单元。
///
/// 权威判据是 PG 的表达式部分唯一索引（`0027`）；这里先查一遍，是为了给出可读的
/// `business_unit_name_conflict`，而不是把底层 23505 原文直接抛给用户。
/// 分页翻全量；退役单元保留原名、不占名字。
async fn ensure_business_unit_name_free<S>(store: &S, unit: &BusinessUnit) -> Result<(), Response>
where
    S: Clone + AsyncCatalogStore,
{
    if unit.state != BusinessUnitState::Active {
        return Ok(());
    }
    let key = unit.name.trim().to_lowercase();
    let mut offset = 0u32;
    loop {
        let units = match store
            .list_business_units(unit.tenant_id, Page { limit: 500, offset })
            .await
        {
            Ok(units) => units,
            Err(err) => return Err(storage_error_response(err)),
        };
        if units.is_empty() {
            break;
        }
        let taken = units.iter().any(|item| {
            item.business_unit_id != unit.business_unit_id
                && item.state == BusinessUnitState::Active
                && item.name.trim().to_lowercase() == key
        });
        if taken {
            return Err(conflict(
                "business_unit_name_conflict",
                "a business unit with this name already exists in this tenant",
            ));
        }
        offset += units.len() as u32;
    }
    Ok(())
}

async fn business_unit_create_response<S>(store: S, unit: BusinessUnit) -> Response
where
    S: Clone + AsyncCatalogStore,
{
    if let Some(parent_id) = unit.parent_id {
        let checked = validate_parent_unit(&store, unit.tenant_id, None, parent_id).await;
        if let Err(response) = checked {
            return response;
        }
    }
    if let Err(response) = ensure_business_unit_name_free(&store, &unit).await {
        return response;
    }
    match store.upsert_business_unit(&unit).await {
        Ok(()) => {}
        // 唯一索引冲突（external_id + source_system）→ 409；其他存储错误照实报 500。
        Err(err) if atlas_storage::is_conflict(&err) => {
            return conflict("business_unit_conflict", err.to_string());
        }
        Err(err) => return storage_error_response(err),
    }
    (
        StatusCode::OK,
        Json(BusinessUnitHttpEnvelope {
            status: "ok",
            data: business_unit_item(&unit, 0, 0),
        }),
    )
        .into_response()
}

#[utoipa::path(
    patch,
    path = "/api/business-units/{id}",
    tag = "business-unit",
    summary = "编辑业务单元",
    params(
        ("id" = Uuid, Path, description = "业务单元 ID"),
        ("tenant" = Option<String>, Query, description = "多客户部署：选择客户库"),
    ),
    request_body = UpdateBusinessUnitRequest,
    responses(
        (status = 200, description = "已更新", body = BusinessUnitHttpEnvelope),
        (status = 404, description = "业务单元不存在或不在该客户"),
    )
)]
async fn update_business_unit(
    State(state): State<HttpAppState>,
    AxumPath(id): AxumPath<Uuid>,
    headers: HeaderMap,
    Query(query): Query<TenantQuery>,
    Json(request): Json<UpdateBusinessUnitRequest>,
) -> Response {
    let _actor = match require_actor(&headers) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let (app, tenant) = match resolve_write_target(&state, query.tenant.as_deref()) {
        Ok(target) => target,
        Err(response) => return response,
    };
    let request_name = request.name.map(|value| value.trim().to_string());
    if request_name.as_deref() == Some("") {
        return bad_request("invalid_name", "name must not be empty");
    }
    match &app {
        TopologyMonolith::Memory(store) => {
            business_unit_update_response(
                store.clone(),
                tenant,
                id,
                request_name,
                request.parent_id,
            )
            .await
        }
        TopologyMonolith::PostgresMock(store) => {
            business_unit_update_response(
                store.clone(),
                tenant,
                id,
                request_name,
                request.parent_id,
            )
            .await
        }
        TopologyMonolith::PostgresLive(store) => {
            business_unit_update_response(
                store.clone(),
                tenant,
                id,
                request_name,
                request.parent_id,
            )
            .await
        }
    }
}

async fn business_unit_update_response<S>(
    store: S,
    tenant: TenantId,
    id: Uuid,
    name: Option<String>,
    parent_id: Option<Option<Uuid>>,
) -> Response
where
    S: Clone + AsyncCatalogStore,
{
    let mut unit = match store.get_business_unit(id).await {
        Ok(Some(unit)) if unit.tenant_id == tenant => unit,
        Ok(_) => return business_unit_not_found(),
        Err(err) => return storage_error_response(err),
    };
    if let Some(name) = name {
        unit.name = name;
    }
    // 缺省 = 不动；`Some(None)` = 清空；`Some(Some(id))` = 换父单元。
    if let Some(parent) = parent_id {
        if let Some(parent_id) = parent {
            let checked = validate_parent_unit(&store, tenant, Some(id), parent_id).await;
            if let Err(response) = checked {
                return response;
            }
        }
        unit.parent_id = parent;
    }
    // 第一次手工编辑即翻转为 manual：声明同步之后不再覆盖这一行。
    unit.origin = BusinessUnitOrigin::Manual;
    unit.updated_at = chrono::Utc::now();
    if let Err(response) = ensure_business_unit_name_free(&store, &unit).await {
        return response;
    }
    match store.upsert_business_unit(&unit).await {
        Ok(()) => {}
        Err(err) if atlas_storage::is_conflict(&err) => {
            return conflict("business_unit_conflict", err.to_string());
        }
        Err(err) => return storage_error_response(err),
    }
    let counts = match active_membership_counts(&store, tenant).await {
        Ok(counts) => counts,
        Err(err) => return storage_error_response(err),
    };
    let (host_count, service_count) = counts.get(&id).copied().unwrap_or((0, 0));
    (
        StatusCode::OK,
        Json(BusinessUnitHttpEnvelope {
            status: "ok",
            data: business_unit_item(&unit, host_count, service_count),
        }),
    )
        .into_response()
}

#[utoipa::path(
    post,
    path = "/api/business-units/{id}/retire",
    tag = "business-unit",
    summary = "退役业务单元",
    description = "仍有 active 归属时返回 409；先迁移归属再退役。",
    params(
        ("id" = Uuid, Path, description = "业务单元 ID"),
        ("tenant" = Option<String>, Query, description = "多客户部署：选择客户库"),
    ),
    responses(
        (status = 200, description = "已退役", body = WriteAckHttpEnvelope),
        (status = 404, description = "业务单元不存在或不在该客户"),
        (status = 409, description = "仍有 active 归属"),
    )
)]
async fn retire_business_unit(
    State(state): State<HttpAppState>,
    AxumPath(id): AxumPath<Uuid>,
    headers: HeaderMap,
    Query(query): Query<TenantQuery>,
) -> Response {
    let _actor = match require_actor(&headers) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let (app, tenant) = match resolve_write_target(&state, query.tenant.as_deref()) {
        Ok(target) => target,
        Err(response) => return response,
    };
    match &app {
        TopologyMonolith::Memory(store) => {
            business_unit_retire_response(store.clone(), tenant, id).await
        }
        TopologyMonolith::PostgresMock(store) => {
            business_unit_retire_response(store.clone(), tenant, id).await
        }
        TopologyMonolith::PostgresLive(store) => {
            business_unit_retire_response(store.clone(), tenant, id).await
        }
    }
}

async fn business_unit_retire_response<S>(store: S, tenant: TenantId, id: Uuid) -> Response
where
    S: Clone + AsyncCatalogStore,
{
    let mut unit = match store.get_business_unit(id).await {
        Ok(Some(unit)) if unit.tenant_id == tenant => unit,
        Ok(_) => return business_unit_not_found(),
        Err(err) => return storage_error_response(err),
    };
    let active = match store
        .list_active_business_memberships_for_unit(
            tenant,
            id,
            Page {
                limit: 1,
                offset: 0,
            },
        )
        .await
    {
        Ok(items) => items,
        Err(err) => return storage_error_response(err),
    };
    if !active.is_empty() {
        return conflict(
            "business_unit_has_memberships",
            "unit still has active memberships; migrate them before retiring",
        );
    }
    unit.state = BusinessUnitState::Retired;
    unit.origin = BusinessUnitOrigin::Manual;
    unit.updated_at = chrono::Utc::now();
    if let Err(err) = store.upsert_business_unit(&unit).await {
        return storage_error_response(err);
    }
    (
        StatusCode::OK,
        Json(WriteAckHttpEnvelope {
            status: "ok",
            data: WriteAckHttpView {
                id: unit.business_unit_id,
                retired: true,
            },
        }),
    )
        .into_response()
}

#[utoipa::path(
    put,
    path = "/api/business-memberships",
    tag = "business-unit",
    summary = "归入业务单元（手工 upsert）",
    params(("tenant" = Option<String>, Query, description = "多客户部署：选择客户库")),
    request_body = UpsertBusinessMembershipRequest,
    responses(
        (status = 200, description = "已归入", body = BusinessMembershipHttpEnvelope),
        (status = 400, description = "目标类型 / 权重不合法"),
        (status = 404, description = "业务单元或目标资产不存在"),
    )
)]
async fn upsert_business_membership(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    Query(query): Query<TenantQuery>,
    Json(request): Json<UpsertBusinessMembershipRequest>,
) -> Response {
    let _actor = match require_actor(&headers) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let (app, tenant) = match resolve_write_target(&state, query.tenant.as_deref()) {
        Ok(target) => target,
        Err(response) => return response,
    };
    let target_kind = match request.target_kind.parse::<BusinessTargetKind>() {
        Ok(kind) => kind,
        Err(()) => return bad_request("invalid_target_kind", "unsupported target kind"),
    };
    if let Some(weight) = request.allocation_weight {
        let valid = (0.0..=1.0).contains(&weight) && weight != 0.0;
        if !valid {
            return bad_request("invalid_weight", "allocation_weight must be in (0, 1]");
        }
    }
    match &app {
        TopologyMonolith::Memory(store) => {
            business_membership_upsert_response(
                store.clone(),
                tenant,
                request.business_unit_id,
                target_kind,
                request.target_id,
                request.primary.unwrap_or(false),
                request.allocation_weight,
            )
            .await
        }
        TopologyMonolith::PostgresMock(store) => {
            business_membership_upsert_response(
                store.clone(),
                tenant,
                request.business_unit_id,
                target_kind,
                request.target_id,
                request.primary.unwrap_or(false),
                request.allocation_weight,
            )
            .await
        }
        TopologyMonolith::PostgresLive(store) => {
            business_membership_upsert_response(
                store.clone(),
                tenant,
                request.business_unit_id,
                target_kind,
                request.target_id,
                request.primary.unwrap_or(false),
                request.allocation_weight,
            )
            .await
        }
    }
}

async fn target_exists<S>(
    store: &S,
    tenant: TenantId,
    target_kind: BusinessTargetKind,
    target_id: Uuid,
) -> Result<bool, atlas_storage::StorageError>
where
    S: AsyncCatalogStore,
{
    let owns = match target_kind {
        BusinessTargetKind::Host => store
            .get_host(target_id)
            .await?
            .map(|host| host.tenant_id == tenant),
        BusinessTargetKind::Service => store
            .get_service(target_id)
            .await?
            .map(|service| service.tenant_id == tenant),
        BusinessTargetKind::Cluster => store
            .get_cluster(target_id)
            .await?
            .map(|cluster| cluster.tenant_id == tenant),
        BusinessTargetKind::NetworkSegment => store
            .get_network_segment(target_id)
            .await?
            .map(|segment| segment.tenant_id == tenant),
        // P1 目标在 P0 不接受手工写入。
        BusinessTargetKind::SoftwareInstance | BusinessTargetKind::ServiceInstance => Some(false),
    };
    Ok(owns.unwrap_or(false))
}

async fn business_membership_upsert_response<S>(
    store: S,
    tenant: TenantId,
    business_unit_id: Uuid,
    target_kind: BusinessTargetKind,
    target_id: Uuid,
    primary: bool,
    allocation_weight: Option<f64>,
) -> Response
where
    S: Clone + AsyncCatalogStore,
{
    let unit = match store.get_business_unit(business_unit_id).await {
        Ok(Some(unit)) if unit.tenant_id == tenant => unit,
        Ok(_) => return business_unit_not_found(),
        Err(err) => return storage_error_response(err),
    };
    if unit.state != BusinessUnitState::Active {
        return conflict("business_unit_retired", "cannot assign to a retired unit");
    }
    match target_exists(&store, tenant, target_kind, target_id).await {
        Ok(true) => {}
        Ok(false) => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "status": "error", "code": "target_not_found",
                    "message": "target asset not found in this tenant" })),
            )
                .into_response();
        }
        Err(err) => return storage_error_response(err),
    }
    let now = chrono::Utc::now();
    let existing = match store
        .list_active_business_memberships_for_target(tenant, target_kind, target_id)
        .await
    {
        Ok(items) => items,
        Err(err) => return storage_error_response(err),
    };
    // 换 primary：先把同一目标上的其他 primary 收口。
    if primary {
        for membership in existing.iter().filter(|membership| {
            membership.business_unit_id != business_unit_id && membership.is_primary
        }) {
            let mut closed = membership.clone();
            closed.validity.valid_to = Some(now);
            closed.updated_at = now;
            if let Err(err) = store.upsert_business_membership(&closed).await {
                return storage_error_response(err);
            }
        }
    }
    let same_unit = existing
        .iter()
        .find(|membership| membership.business_unit_id == business_unit_id);
    // 显式手工覆盖：非 manual 的旧行先收口，保留历史。
    if let Some(membership) =
        same_unit.filter(|membership| membership.source != MembershipSource::Manual)
    {
        let mut closed = membership.clone();
        closed.validity.valid_to = Some(now);
        closed.updated_at = now;
        if let Err(err) = store.upsert_business_membership(&closed).await {
            return storage_error_response(err);
        }
    }
    let membership =
        match same_unit.filter(|membership| membership.source == MembershipSource::Manual) {
            Some(existing) => BusinessMembership {
                is_primary: primary,
                allocation_weight,
                updated_at: now,
                ..existing.clone()
            },
            None => BusinessMembership {
                membership_id: Uuid::new_v4(),
                tenant_id: tenant,
                business_unit_id,
                target_kind,
                target_id,
                source: MembershipSource::Manual,
                source_system: None,
                confidence: Confidence::High,
                is_primary: primary,
                allocation_weight,
                derived_from_kind: None,
                derived_from_id: None,
                rule: None,
                validity: ValidityWindow {
                    valid_from: now,
                    valid_to: None,
                },
                created_at: now,
                updated_at: now,
            },
        };
    if let Err(err) = store.upsert_business_membership(&membership).await {
        // 并发下可能撞上「同一目标只能一个 primary」的唯一索引：报 409 而不是 500。
        if atlas_storage::is_conflict(&err) {
            return conflict("membership_conflict", err.to_string());
        }
        return storage_error_response(err);
    }
    let target_name = business_membership_target_name(&store, &membership).await;
    (
        StatusCode::OK,
        Json(BusinessMembershipHttpEnvelope {
            status: "ok",
            data: business_membership_item(&membership, target_name),
        }),
    )
        .into_response()
}

#[utoipa::path(
    delete,
    path = "/api/business-memberships/{id}",
    tag = "business-unit",
    summary = "移出业务单元（关闭归属）",
    params(
        ("id" = Uuid, Path, description = "归属关系 ID"),
        ("tenant" = Option<String>, Query, description = "多客户部署：选择客户库"),
    ),
    responses(
        (status = 200, description = "已关闭", body = WriteAckHttpEnvelope),
        (status = 404, description = "归属关系不存在或不在该客户"),
    )
)]
async fn close_business_membership(
    State(state): State<HttpAppState>,
    AxumPath(id): AxumPath<Uuid>,
    headers: HeaderMap,
    Query(query): Query<TenantQuery>,
) -> Response {
    let _actor = match require_actor(&headers) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let (app, tenant) = match resolve_write_target(&state, query.tenant.as_deref()) {
        Ok(target) => target,
        Err(response) => return response,
    };
    match &app {
        TopologyMonolith::Memory(store) => {
            business_membership_close_response(store.clone(), tenant, id).await
        }
        TopologyMonolith::PostgresMock(store) => {
            business_membership_close_response(store.clone(), tenant, id).await
        }
        TopologyMonolith::PostgresLive(store) => {
            business_membership_close_response(store.clone(), tenant, id).await
        }
    }
}

async fn business_membership_close_response<S>(store: S, tenant: TenantId, id: Uuid) -> Response
where
    S: Clone + AsyncCatalogStore,
{
    let mut membership = match store.get_business_membership(id).await {
        Ok(Some(membership)) if membership.tenant_id == tenant => membership,
        Ok(_) => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "status": "error", "code": "membership_not_found",
                    "message": "membership not found in this tenant" })),
            )
                .into_response();
        }
        Err(err) => return storage_error_response(err),
    };
    if membership.validity.valid_to.is_none() {
        let now = chrono::Utc::now();
        membership.validity.valid_to = Some(now);
        membership.updated_at = now;
        if let Err(err) = store.upsert_business_membership(&membership).await {
            return storage_error_response(err);
        }
    }
    (
        StatusCode::OK,
        Json(WriteAckHttpEnvelope {
            status: "ok",
            data: WriteAckHttpView {
                id: membership.membership_id,
                retired: false,
            },
        }),
    )
        .into_response()
}

#[derive(Debug, Clone, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct RetireHostQuery {
    /// 多客户部署：选择客户库。
    tenant: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct HostRetireHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: HostRetireHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct HostRetireHttpView {
    id: Uuid,
    host_name: String,
    /// 现在是否处于退役态（本次刚设或之前已设，接口幂等）。
    retired: bool,
    retired_at: Option<String>,
}

/// 人工确认退役。
///
/// **为什么复用 `stale_at`**：仓库里「退役」只有一个语义 —— 权威来源确认它不在了。
/// 另开一个 `retired_at` 会让「这台机还在不在」出现两个答案。
/// 同一个字段也带来一个明确行为：日后 agent/云采集再看到它会**自动复活**，
/// 这正是期望的（机器回来了）；候选集本身就是「长期两个来源都没有」，不会被误复活。
#[utoipa::path(
    post,
    path = "/api/hosts/{id}/retire",
    tag = "topology",
    summary = "人工把主机标记为退役",
    description = "用于「既不在 agent 上报、也不在云资产快照里」的主机：\n\n- 先 `GET /api/hosts?lifecycle=unobserved` 拿候选；\n- 退役幂等；已退役时也返回 200；\n- 退役后采集再次看到它会自动复活。",
    params(
        ("id" = Uuid, Path, description = "主机 ID"),
        ("tenant" = Option<String>, Query, description = "多客户部署：选择客户库"),
    ),
    responses(
        (status = 200, description = "已退役（幂等）", body = HostRetireHttpEnvelope),
        (status = 404, description = "主机不存在或不在该客户"),
        (status = 409, description = "主机仍在上报：不是退役候选"),
    )
)]
async fn retire_host(
    State(state): State<HttpAppState>,
    AxumPath(host_id): AxumPath<Uuid>,
    Query(query): Query<RetireHostQuery>,
) -> Response {
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };

    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            retire_host_impl(store.clone(), host_id, resolved.tenant).await
        }
        TopologyMonolith::PostgresMock(store) => {
            retire_host_impl(store.clone(), host_id, resolved.tenant).await
        }
        TopologyMonolith::PostgresLive(store) => {
            retire_host_impl(store.clone(), host_id, resolved.tenant).await
        }
    }
}

async fn retire_host_impl<S>(store: S, host_id: Uuid, tenant: Option<TenantId>) -> Response
where
    S: AsyncCatalogStore,
{
    let mut host = match AsyncCatalogStore::get_host(&store, host_id).await {
        Ok(Some(host)) => host,
        Ok(None) => return json_error(StatusCode::NOT_FOUND, format!("host {host_id} not found")),
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    };
    // 跨客户取单体对象一律当「不存在」（与 `ensure_host_in_tenant` 同一条纪律）。
    if let Some(tenant) = tenant {
        if host.tenant_id != tenant {
            return json_error(StatusCode::NOT_FOUND, format!("host {host_id} not found"));
        }
    }

    if host.stale_at.is_none() {
        let now = chrono::Utc::now();
        // 只对候选生效：仍在被 agent / 云采集刷新的主机不能被退役 ——
        // 写下去下一轮采集就复活，等于静默失败。
        if !host.is_unobserved(now) {
            return json_error(
                StatusCode::CONFLICT,
                format!("host {host_id} is still being observed; refusing to retire"),
            );
        }
        host.stale_at = Some(now);
        if let Err(err) = AsyncCatalogStore::upsert_host(&store, &host).await {
            return json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string());
        }
    }

    let retired_at = host.stale_at.map(|at| at.to_rfc3339());
    (
        StatusCode::OK,
        Json(HostRetireHttpEnvelope {
            status: "ok",
            data: HostRetireHttpView {
                id: host.host_id,
                host_name: host.host_name,
                retired: retired_at.is_some(),
                retired_at,
            },
        }),
    )
        .into_response()
}

/// 租户守卫：`tenant` 为 `None`（单库部署）时直接放行。
///
/// 为什么是 404 而不是 403：403 等于告诉调用方「这个 id 存在，但属于别人」，
/// 那就成了一个枚举 oracle。跨客户取**单体对象**，一律当「不存在」。
///
/// 返回 `Some(response)` = 直接回回去；`None` = 放行。
async fn ensure_host_in_tenant<S>(
    store: &S,
    host_id: Uuid,
    tenant: Option<TenantId>,
) -> Option<Response>
where
    S: AsyncCatalogStore,
{
    let tenant = tenant?;
    match AsyncCatalogStore::get_host(store, host_id).await {
        Ok(Some(host)) if host.tenant_id == tenant => None,
        Ok(_) => Some(json_error(
            StatusCode::NOT_FOUND,
            format!("host {host_id} not found"),
        )),
        Err(err) => Some(json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            err.to_string(),
        )),
    }
}

async fn ensure_segment_in_tenant<S>(
    store: &S,
    segment_id: Uuid,
    tenant: Option<TenantId>,
) -> Option<Response>
where
    S: AsyncCatalogStore,
{
    let tenant = tenant?;
    match AsyncCatalogStore::get_network_segment(store, segment_id).await {
        Ok(Some(segment)) if segment.tenant_id == tenant => None,
        Ok(_) => Some(json_error(
            StatusCode::NOT_FOUND,
            format!("network segment {segment_id} not found"),
        )),
        Err(err) => Some(json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            err.to_string(),
        )),
    }
}

async fn ensure_domain_in_tenant<S>(
    store: &S,
    domain_id: Uuid,
    tenant: Option<TenantId>,
) -> Option<Response>
where
    S: AsyncCatalogStore,
{
    let tenant = tenant?;
    match AsyncCatalogStore::get_network_domain(store, domain_id).await {
        Ok(Some(domain)) if domain.tenant_id == tenant => None,
        Ok(_) => Some(json_error(
            StatusCode::NOT_FOUND,
            format!("network domain {domain_id} not found"),
        )),
        Err(err) => Some(json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            err.to_string(),
        )),
    }
}

async fn ensure_service_in_tenant<S>(
    store: &S,
    service_id: Uuid,
    tenant: Option<TenantId>,
) -> Option<Response>
where
    S: AsyncCatalogStore,
{
    let tenant = tenant?;
    match AsyncCatalogStore::get_service(store, service_id).await {
        Ok(Some(service)) if service.tenant_id == tenant => None,
        Ok(_) => Some(json_error(
            StatusCode::NOT_FOUND,
            format!("service {service_id} not found"),
        )),
        Err(err) => Some(json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            err.to_string(),
        )),
    }
}

/// `ingest_scope` = `schema:system:producer:tenant:env`，producer 段就是端侧 agent id。
/// 这是**最后写入者**的副作用：云快照覆盖后这里可能为空；导入脚本只把它当 best-effort 线索。
fn agent_id_from_scope(scope: Option<&str>) -> Option<String> {
    scope
        .and_then(|value| value.split(':').nth(2))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

async fn host_list_response<S>(
    store: S,
    lifecycle: HostLifecycleFilter,
    limit: u32,
    offset: u32,
) -> Response
where
    S: Clone + AsyncCatalogStore + AsyncRuntimeStore + AsyncGovernanceStore,
{
    // 每台主机当前 / 最近的端侧 agent id。查询失败不阻断列表：退回 `ingest_scope` 推导。
    let agent_ids: BTreeMap<Uuid, String> =
        match AsyncCatalogStore::list_all_host_agent_identities(&store).await {
            Ok(rows) => {
                let mut map = BTreeMap::new();
                for row in rows {
                    map.entry(row.host_id).or_insert(row.agent_id);
                }
                map
            }
            Err(_) => BTreeMap::new(),
        };
    let query = TopologyQueryService::new(store);
    // 同一次响应里所有主机用同一个「现在」：每行各算一次会让同一页的边界值不一致。
    let now = chrono::Utc::now();
    match query
        .host_summaries_async(Page { limit, offset }, lifecycle, now)
        .await
    {
        Ok(views) => {
            let hosts: Vec<HostSummaryHttpItem> = views
                .into_iter()
                // 写探针的主机不进展示：它不是资产，只是「写入能跑通」的证据。
                // 与 evidence 把 `_probe` 从列表里藏起来是同一条纪律。
                .filter(|view| view.host.host_name != crate::probe::PROBE_HOST)
                .map(|view| {
                    // 先算再搬：`host` 的字段会被逐个 move 进响应结构。
                    let observation_state = view.host.observation_state(now).as_str().to_string();
                    let unobserved = view.host.is_unobserved(now);
                    let cloud = view.host.cloud.clone().unwrap_or_default();
                    let private_ips =
                        effective_private_ips(&view.observed_private_ips, &cloud.private_ips);
                    let ip = first_ip(&private_ips);
                    let public_ip = first_ip(&cloud.public_ips);
                    HostSummaryHttpItem {
                        id: view.host.host_id,
                        agent_id: agent_ids
                            .get(&view.host.host_id)
                            .cloned()
                            .or_else(|| agent_id_from_scope(view.host.ingest_scope.as_deref())),
                        host_name: view.host.host_name,
                        machine_id: view.host.machine_id,
                        platform: platform::host_platform(view.host.os_type.as_deref())
                            .map(str::to_string),
                        os_name: view.host.os_name,
                        os_version: view.host.os_version,
                        arch: view.host.arch,
                        process_count: view.process_count,
                        segment_count: view.segment_count,
                        last_inventory_at: view.host.last_inventory_at.to_rfc3339(),
                        observation_state,
                        stale: view.host.stale_at.is_some(),
                        stale_at: view.host.stale_at.map(|at| at.to_rfc3339()),
                        unobserved,
                        cloud_instance_id: view.host.cloud_instance_id,
                        cloud_account: view.host.cloud_account,
                        ip,
                        public_ip,
                        private_ips,
                        public_ips: cloud.public_ips,
                        ipv6_addresses: cloud.ipv6_addresses,
                        region: cloud.region,
                        region_name: cloud.region_name,
                        zone: cloud.zone,
                        vpc_external_ref: cloud.vpc_external_ref,
                        subnet_external_ref: view.subnet_external_ref,
                        subnet_name: view.subnet_name,
                        cpu_core_num: cloud.cpu_core_num,
                        memory_mib: cloud.memory_mib,
                        security_group_ids: cloud.security_group_ids,
                        tags: cloud
                            .tags
                            .map(|tags| tags.into_iter().map(CloudTagHttpItem::from).collect()),
                        charge_type: cloud.charge_type,
                        project_external_ref: cloud.project_external_ref,
                        project_name: cloud.project_name,
                    }
                })
                .collect();
            (
                StatusCode::OK,
                Json(HostListHttpEnvelope {
                    status: "ok",
                    data: HostListHttpView {
                        hosts,
                        limit,
                        offset,
                    },
                }),
            )
                .into_response()
        }
        Err(err) => json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    }
}

// ── 暴露面事实（只读外部接口） ────────────────────────────────

#[derive(Debug, Clone, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct ExposureHostListQuery {
    tenant: Option<String>,
    limit: Option<u32>,
    offset: Option<u32>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct ExposureConfirmedPortHttpItem {
    proto: String,
    family: String,
    external_ip: String,
    port: u16,
    local_port: Option<u16>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct ExposureHostSummaryHttpItem {
    host_id: Uuid,
    /// 主机记录缺失时为 `null`（正常情况下不会发生）。
    host_name: Option<String>,
    machine_id: Option<String>,
    platform: Option<String>,
    network_exposure_level: Option<u8>,
    threat_level: String,
    observed_at: String,
    command_id: String,
    topic: String,
    source_name: String,
    /// 本次调查的监听套接字总数（`listeners[]`）。
    listener_count: usize,
    /// 灯塔逐端口回连实测数（`reachability[]`）。
    reachability_count: usize,
    /// 灯塔回连中 `outcome=reachable` 的端口数。
    reachable_port_count: usize,
    /// 外部地址数（v4 `external_targets[]` 优先；旧事实退回去重后的 `external_ip` 数）。
    external_address_count: usize,
    /// 外部地址端口实测结果数（`external_reachability[]`）。
    external_result_count: usize,
    /// 外部地址结果中 `outcome=reachable` 的数量。
    reachable_external_count: usize,
    /// `terminated_at_host=confirmed` 的外部端口数。
    confirmed_exposed_count: usize,
    /// `terminated_at_host=not_exposed` 的数量。
    not_exposed_count: usize,
    /// `terminated_at_host=unconfirmed` 的数量。
    unconfirmed_count: usize,
    /// 确认终止在本机的外部端口清单（`terminated_at_host=confirmed`）。
    confirmed_exposed_ports: Vec<ExposureConfirmedPortHttpItem>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct ExposureHostListHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: ExposureHostListHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct ExposureHostListHttpView {
    hosts: Vec<ExposureHostSummaryHttpItem>,
    limit: u32,
    offset: u32,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct HostExposureHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: HostExposureHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct HostExposureHttpView {
    host_id: Uuid,
    host_name: String,
    machine_id: Option<String>,
    platform: Option<String>,
    /// 最近一次暴露面调查的扩展事实；从未调查过时为 `null`。
    #[schema(value_type = Option<HostExposureFactDoc>)]
    exposure_fact: Option<atlas_domain::HostExposureExtendedFact>,
}

fn exposure_summary_item(
    fact: atlas_domain::HostExposureExtendedFact,
    host: Option<atlas_domain::HostInventory>,
) -> ExposureHostSummaryHttpItem {
    let confirmed_ports: Vec<ExposureConfirmedPortHttpItem> = fact
        .external_reachability
        .iter()
        .filter(|item| item.terminated_at_host == "confirmed")
        .map(|item| ExposureConfirmedPortHttpItem {
            proto: item.proto.clone(),
            family: item.family.clone(),
            external_ip: item.external_ip.clone(),
            port: item.port,
            local_port: item.local_port,
        })
        .collect();
    let confirmed_exposed_count = confirmed_ports.len();
    let not_exposed_count = fact
        .external_reachability
        .iter()
        .filter(|item| item.terminated_at_host == "not_exposed")
        .count();
    let external_result_count = fact.external_reachability.len();
    let unconfirmed_count = external_result_count
        .saturating_sub(confirmed_exposed_count)
        .saturating_sub(not_exposed_count);
    let reachable_external_count = fact
        .external_reachability
        .iter()
        .filter(|item| item.outcome == "reachable")
        .count();
    let external_address_count = if fact.external_targets.is_empty() {
        let mut ips = BTreeSet::new();
        for item in &fact.external_reachability {
            ips.insert(item.external_ip.as_str());
        }
        ips.len()
    } else {
        fact.external_targets.len()
    };
    let (host_name, machine_id, platform) = match host {
        Some(host) => {
            let platform = platform::platform_of_host(&host).map(str::to_string);
            (Some(host.host_name), host.machine_id, platform)
        }
        None => (None, None, None),
    };
    ExposureHostSummaryHttpItem {
        host_id: fact.host_id,
        host_name,
        machine_id,
        platform,
        network_exposure_level: fact.network_exposure_level,
        threat_level: fact.threat_level,
        observed_at: fact.observed_at.0.to_rfc3339(),
        command_id: fact.command_id,
        topic: fact.topic,
        source_name: fact.source_name,
        listener_count: fact.listeners.len(),
        reachability_count: fact.reachability.len(),
        reachable_port_count: fact
            .reachability
            .iter()
            .filter(|item| item.outcome == "reachable")
            .count(),
        external_address_count,
        external_result_count,
        reachable_external_count,
        confirmed_exposed_count,
        not_exposed_count,
        unconfirmed_count,
        confirmed_exposed_ports: confirmed_ports,
    }
}

#[utoipa::path(
    get,
    path = "/api/exposure/hosts",
    tag = "exposure",
    summary = "主机暴露面事实列表（分页）",
    description = "按主机返回最近一次 exposure 调查的摘要：声明等级/威胁等级、监听与实测数量、外部地址确认到达本机的端口。完整事实用 `GET /api/hosts/{id}/exposure` 获取。\n\n- 只返回已入库过暴露面调查的主机，按 `observed_at` 降序（其次 `host_id`）；\n- 不新建主机、不推断未调查主机为“无暴露”；\n- 需带 `?tenant=<客户号 | 租户 UUID>`（与其余导出/租户级读接口同口径）。",
    params(ExposureHostListQuery),
    responses(
        (status = 200, description = "主机暴露面事实摘要列表", body = ExposureHostListHttpEnvelope),
    )
)]
async fn get_exposure_hosts(
    State(state): State<HttpAppState>,
    Query(query): Query<ExposureHostListQuery>,
) -> Response {
    let limit = query.limit.unwrap_or(50).clamp(1, 500);
    let offset = query.offset.unwrap_or(0);
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };
    let Some(tenant) = resolve_tenant_id(&resolved, query.tenant.as_deref()) else {
        return tenant_required_response();
    };
    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            exposure_hosts_response(store.clone(), tenant, limit, offset).await
        }
        TopologyMonolith::PostgresMock(store) => {
            exposure_hosts_response(store.clone(), tenant, limit, offset).await
        }
        TopologyMonolith::PostgresLive(store) => {
            exposure_hosts_response(store.clone(), tenant, limit, offset).await
        }
    }
}

async fn exposure_hosts_response<S>(store: S, tenant: TenantId, limit: u32, offset: u32) -> Response
where
    S: Clone + AsyncCatalogStore + AsyncRuntimeStore,
{
    let facts = match AsyncRuntimeStore::list_host_exposure_extended_facts(
        &store,
        tenant,
        Page { limit, offset },
    )
    .await
    {
        Ok(facts) => facts,
        Err(err) => return storage_error_response(err),
    };
    let mut hosts = Vec::with_capacity(facts.len());
    for fact in facts {
        let host = match AsyncCatalogStore::get_host(&store, fact.host_id).await {
            Ok(host) => host,
            Err(err) => return storage_error_response(err),
        };
        hosts.push(exposure_summary_item(fact, host));
    }
    (
        StatusCode::OK,
        Json(ExposureHostListHttpEnvelope {
            status: "ok",
            data: ExposureHostListHttpView {
                hosts,
                limit,
                offset,
            },
        }),
    )
        .into_response()
}

#[utoipa::path(
    get,
    path = "/api/hosts/{id}/exposure",
    tag = "exposure",
    summary = "一台主机的最近一次暴露面事实",
    description = "返回主机基本信息与最近一次 exposure 调查的完整扩展事实（`exposureFact`，字段与 `GET /api/topology/host/{id}` 同口径）。主机存在但从未调查过时 `exposureFact` 为 `null`；主机不存在或不属于该客户时返回 404。",
    params(("id" = String, Path, description = "主机 UUID"), TenantQuery),
    responses(
        (status = 200, description = "主机暴露面事实", body = HostExposureHttpEnvelope),
        (status = 400, description = "id 不是合法 UUID"),
        (status = 404, description = "主机不存在或不属于这个客户"),
    )
)]
async fn get_host_exposure(
    State(state): State<HttpAppState>,
    AxumPath(host_id): AxumPath<String>,
    Query(query): Query<TenantQuery>,
) -> Response {
    let host_id = match parse_uuid_arg(&host_id) {
        Ok(host_id) => host_id,
        Err(err) => return json_error(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };
    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            host_exposure_response(store.clone(), host_id, resolved.tenant).await
        }
        TopologyMonolith::PostgresMock(store) => {
            host_exposure_response(store.clone(), host_id, resolved.tenant).await
        }
        TopologyMonolith::PostgresLive(store) => {
            host_exposure_response(store.clone(), host_id, resolved.tenant).await
        }
    }
}

async fn host_exposure_response<S>(store: S, host_id: Uuid, tenant: Option<TenantId>) -> Response
where
    S: Clone + AsyncCatalogStore + AsyncRuntimeStore,
{
    let host = match AsyncCatalogStore::get_host(&store, host_id).await {
        Ok(Some(host)) => host,
        Ok(None) => return json_error(StatusCode::NOT_FOUND, format!("host {host_id} not found")),
        Err(err) => return storage_error_response(err),
    };
    // 跨客户取单体对象一律当「不存在」：403 会变成枚举 oracle。
    if let Some(tenant) = tenant
        && host.tenant_id != tenant
    {
        return json_error(StatusCode::NOT_FOUND, format!("host {host_id} not found"));
    }
    let exposure_fact =
        match AsyncRuntimeStore::get_host_exposure_extended_fact(&store, host.host_id).await {
            Ok(fact) => fact,
            Err(err) => return storage_error_response(err),
        };
    let platform = platform::platform_of_host(&host).map(str::to_string);
    (
        StatusCode::OK,
        Json(HostExposureHttpEnvelope {
            status: "ok",
            data: HostExposureHttpView {
                host_id: host.host_id,
                host_name: host.host_name,
                machine_id: host.machine_id,
                platform,
                exposure_fact,
            },
        }),
    )
        .into_response()
}

// ── 软件资产（只读）─────────────────────────────────────────────

#[utoipa::path(
    get,
    path = "/api/hosts/{id}/software",
    tag = "topology",
    summary = "一台主机上值得管的软件（部署位 + 包/版本）",
    params(("id" = String, Path, description = "主机 UUID"), HostSoftwareListQuery),
    responses(
        (status = 200, description = "主机上的软件实例", body = HostSoftwareListHttpEnvelope),
        (status = 400, description = "id 不是合法 UUID"),
        (status = 404, description = "主机不存在或不属于这个客户"),
    )
)]
async fn get_host_software(
    State(state): State<HttpAppState>,
    AxumPath(host_id): AxumPath<String>,
    Query(query): Query<HostSoftwareListQuery>,
) -> Response {
    let host_id = match parse_uuid_arg(&host_id) {
        Ok(host_id) => host_id,
        Err(err) => return json_error(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let limit = query.limit.unwrap_or(100).clamp(1, 500);
    let offset = query.offset.unwrap_or(0);
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };

    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            host_software_response(store.clone(), host_id, resolved.tenant, limit, offset).await
        }
        TopologyMonolith::PostgresMock(store) => {
            host_software_response(store.clone(), host_id, resolved.tenant, limit, offset).await
        }
        TopologyMonolith::PostgresLive(store) => {
            host_software_response(store.clone(), host_id, resolved.tenant, limit, offset).await
        }
    }
}

async fn host_software_response<S>(
    store: S,
    host_id: Uuid,
    tenant: Option<TenantId>,
    limit: u32,
    offset: u32,
) -> Response
where
    S: AsyncCatalogStore + AsyncSoftwareStore,
{
    let host = match AsyncCatalogStore::get_host(&store, host_id).await {
        Ok(Some(host)) => host,
        Ok(None) => {
            return json_error(StatusCode::NOT_FOUND, format!("host {host_id} not found"));
        }
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    };
    // 跨客户取单体对象一律当「不存在」：403 会变成枚举 oracle。
    if let Some(tenant) = tenant
        && host.tenant_id != tenant
    {
        return json_error(StatusCode::NOT_FOUND, format!("host {host_id} not found"));
    }

    match AsyncSoftwareStore::list_instances_for_host(&store, host_id, Page { limit, offset }).await
    {
        Ok(rows) => {
            let software: Vec<SoftwareInstanceHttpItem> =
                rows.iter().map(software_instance_item).collect();
            (
                StatusCode::OK,
                Json(HostSoftwareListHttpEnvelope {
                    status: "ok",
                    data: HostSoftwareListHttpView {
                        host_id,
                        platform: platform::platform_of_host(&host).map(str::to_string),
                        host_name: host.host_name,
                        software,
                        limit,
                        offset,
                    },
                }),
            )
                .into_response()
        }
        Err(err) => json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    }
}

#[utoipa::path(
    get,
    path = "/api/software",
    tag = "topology",
    summary = "按软件看机器（跨主机聚合）",
    params(SoftwareGroupListQuery),
    responses(
        (status = 200, description = "软件清单（按机器数降序）", body = SoftwareGroupListHttpEnvelope),
    )
)]
async fn get_software_groups(
    State(state): State<HttpAppState>,
    Query(query): Query<SoftwareGroupListQuery>,
) -> Response {
    let limit = query.limit.unwrap_or(100).clamp(1, 500);
    let offset = query.offset.unwrap_or(0);
    let exposed_only = query.exposed.unwrap_or(false);
    let platform = match platform::parse_platform_filter(query.platform.as_deref()) {
        Ok(platform) => platform,
        Err(message) => return json_error(StatusCode::BAD_REQUEST, message),
    };
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };

    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            software_groups_response(
                store.clone(),
                resolved.tenant,
                query.q.as_deref(),
                query.role.as_deref(),
                exposed_only,
                platform,
                limit,
                offset,
            )
            .await
        }
        TopologyMonolith::PostgresMock(store) => {
            software_groups_response(
                store.clone(),
                resolved.tenant,
                query.q.as_deref(),
                query.role.as_deref(),
                exposed_only,
                platform,
                limit,
                offset,
            )
            .await
        }
        TopologyMonolith::PostgresLive(store) => {
            software_groups_response(
                store.clone(),
                resolved.tenant,
                query.q.as_deref(),
                query.role.as_deref(),
                exposed_only,
                platform,
                limit,
                offset,
            )
            .await
        }
    }
}

async fn software_groups_response<S>(
    store: S,
    tenant: Option<TenantId>,
    q: Option<&str>,
    role: Option<&str>,
    exposed_only: bool,
    platform: Option<&'static str>,
    limit: u32,
    offset: u32,
) -> Response
where
    S: AsyncSoftwareStore + AsyncCatalogStore,
{
    // 平台维度的数据源：一次取全的主机表（站点规模百级）；`platform` 徽标与 `?platform=`
    // 过滤都靠它。
    let host_platforms = match host_platform_map(&store).await {
        Ok(map) => map,
        Err(message) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, message),
    };
    // 多取一条用来区分「刚好等于上限」与「被截断」。
    let rows = match AsyncSoftwareStore::list_live_instances(
        &store,
        Page {
            limit: MAX_SOFTWARE_SCAN + 1,
            offset: 0,
        },
    )
    .await
    {
        Ok(rows) => rows,
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    };
    // 单库部署按“一个库一个租户”跑，但这里仍显式过滤：多租户混进同一条流时，
    // 跨客户泄漏比“多查一次”贵得多。
    let rows: Vec<SoftwareInstance> = rows
        .into_iter()
        .filter(|instance| match tenant {
            Some(tenant) => instance.tenant_id == tenant,
            None => true,
        })
        .filter(|instance| match platform {
            Some(platform) => {
                host_platforms.get(&instance.host_id).copied().flatten() == Some(platform)
            }
            None => true,
        })
        .collect();
    let truncated = rows.len() as u32 > MAX_SOFTWARE_SCAN;
    let scanned = &rows[..rows.len().min(MAX_SOFTWARE_SCAN as usize)];
    let (groups, unnamed_host_count) =
        aggregate_software(scanned, q, role, exposed_only, &host_platforms);
    let total = groups.len();
    let software: Vec<SoftwareGroupHttpItem> = groups
        .iter()
        .skip(offset as usize)
        .take(limit as usize)
        .map(software_group_item)
        .collect();
    (
        StatusCode::OK,
        Json(SoftwareGroupListHttpEnvelope {
            status: "ok",
            data: SoftwareGroupListHttpView {
                software,
                total,
                unnamed_host_count,
                limit,
                offset,
                truncated,
            },
        }),
    )
        .into_response()
}

#[utoipa::path(
    get,
    path = "/api/software/hosts",
    tag = "topology",
    summary = "某个软件出现在哪些机器上",
    params(SoftwareHostListQuery),
    responses(
        (status = 200, description = "持有该软件的机器", body = SoftwareHostListHttpEnvelope),
        (status = 400, description = "key 为空"),
    )
)]
async fn get_software_hosts(
    State(state): State<HttpAppState>,
    Query(query): Query<SoftwareHostListQuery>,
) -> Response {
    let key = query.key.trim().to_lowercase();
    if key.is_empty() {
        return json_error(StatusCode::BAD_REQUEST, "key is required".to_string());
    }
    let platform = match platform::parse_platform_filter(query.platform.as_deref()) {
        Ok(platform) => platform,
        Err(message) => return json_error(StatusCode::BAD_REQUEST, message),
    };
    let limit = query.limit.unwrap_or(100).clamp(1, 500);
    let offset = query.offset.unwrap_or(0);
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };

    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            software_hosts_response(
                store.clone(),
                resolved.tenant,
                &key,
                platform,
                limit,
                offset,
            )
            .await
        }
        TopologyMonolith::PostgresMock(store) => {
            software_hosts_response(
                store.clone(),
                resolved.tenant,
                &key,
                platform,
                limit,
                offset,
            )
            .await
        }
        TopologyMonolith::PostgresLive(store) => {
            software_hosts_response(
                store.clone(),
                resolved.tenant,
                &key,
                platform,
                limit,
                offset,
            )
            .await
        }
    }
}

async fn software_hosts_response<S>(
    store: S,
    tenant: Option<TenantId>,
    key: &str,
    platform: Option<&'static str>,
    limit: u32,
    offset: u32,
) -> Response
where
    S: AsyncCatalogStore + AsyncSoftwareStore,
{
    // 主机名与平台一起从一次主机表查询里取（站点规模百级，不做 N+1）。
    let hosts = match AsyncCatalogStore::list_all_hosts(
        &store,
        Page {
            limit: 10_000,
            offset: 0,
        },
    )
    .await
    {
        Ok(hosts) => hosts,
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    };
    let names: BTreeMap<Uuid, String> = hosts
        .iter()
        .map(|host| (host.host_id, host.host_name.clone()))
        .collect();
    let host_platforms: BTreeMap<Uuid, Option<&'static str>> = hosts
        .iter()
        .map(|host| (host.host_id, platform::platform_of_host(host)))
        .collect();
    let rows = match AsyncSoftwareStore::list_live_instances(
        &store,
        Page {
            limit: MAX_SOFTWARE_SCAN + 1,
            offset: 0,
        },
    )
    .await
    {
        Ok(rows) => rows,
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    };
    let rows: Vec<SoftwareInstance> = rows
        .into_iter()
        .filter(|instance| match tenant {
            Some(tenant) => instance.tenant_id == tenant,
            None => true,
        })
        .filter(|instance| match platform {
            Some(platform) => {
                host_platforms.get(&instance.host_id).copied().flatten() == Some(platform)
            }
            None => true,
        })
        .collect();
    let truncated = rows.len() as u32 > MAX_SOFTWARE_SCAN;
    let scanned = &rows[..rows.len().min(MAX_SOFTWARE_SCAN as usize)];

    let mut matching: Vec<&SoftwareInstance> = scanned
        .iter()
        .filter(|instance| software_key(instance).as_deref() == Some(key))
        .collect();
    // 同一台机器上同一软件可能有多个部署位，按部署位排；再按主机分组看起来才稳定。
    matching.sort_by(|left, right| {
        left.host_id
            .cmp(&right.host_id)
            .then(left.anchor_kind.as_str().cmp(right.anchor_kind.as_str()))
            .then(left.anchor_value.cmp(&right.anchor_value))
    });

    let package_name = matching
        .first()
        .and_then(|instance| instance.claimed_package_name.clone());
    let product_id = matching
        .first()
        .and_then(|instance| instance.claimed_product_id.clone());
    let total = matching.len();

    let page: Vec<&SoftwareInstance> = matching
        .iter()
        .skip(offset as usize)
        .take(limit as usize)
        .copied()
        .collect();

    let hosts: Vec<SoftwareHostHttpItem> = page
        .iter()
        .map(|instance| SoftwareHostHttpItem {
            host_id: instance.host_id,
            host_name: names
                .get(&instance.host_id)
                .cloned()
                .unwrap_or_else(|| instance.host_id.to_string()),
            platform: host_platforms
                .get(&instance.host_id)
                .copied()
                .flatten()
                .map(str::to_string),
            anchor_kind: instance.anchor_kind.as_str().to_string(),
            anchor_value: instance.anchor_value.clone(),
            version: instance.claimed_version.clone(),
            role: instance
                .role
                .iter()
                .map(|value| value.as_str().to_string())
                .collect(),
            reason: instance
                .reason
                .iter()
                .map(|value| value.as_str().to_string())
                .collect(),
            listeners: instance
                .listeners
                .iter()
                .cloned()
                .map(SoftwareListenerHttpItem::from)
                .collect(),
            status: instance.status.as_str().to_string(),
            last_seen_at: instance.last_seen_at.to_rfc3339(),
        })
        .collect();

    (
        StatusCode::OK,
        Json(SoftwareHostListHttpEnvelope {
            status: "ok",
            data: SoftwareHostListHttpView {
                key: key.to_string(),
                package_name,
                product_id,
                hosts,
                total,
                limit,
                offset,
                truncated,
            },
        }),
    )
        .into_response()
}

#[utoipa::path(
    get,
    path = "/api/software/deployments",
    tag = "topology",
    summary = "跨主机软件部署位（含监听地址）",
    params(SoftwareDeploymentListQuery),
    responses(
        (status = 200, description = "部署位列表", body = SoftwareDeploymentListHttpEnvelope),
        (status = 400, description = "host_id 不是合法 UUID"),
    )
)]
async fn get_software_deployments(
    State(state): State<HttpAppState>,
    Query(query): Query<SoftwareDeploymentListQuery>,
) -> Response {
    let limit = query.limit.unwrap_or(200).clamp(1, 500);
    let offset = query.offset.unwrap_or(0);
    let host_id = match query
        .host_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(raw) => match Uuid::parse_str(raw) {
            Ok(host_id) => Some(host_id),
            Err(_) => {
                return json_error(
                    StatusCode::BAD_REQUEST,
                    format!("host_id `{raw}` is not a UUID"),
                );
            }
        },
        None => None,
    };
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };
    let platform = match platform::parse_platform_filter(query.platform.as_deref()) {
        Ok(platform) => platform,
        Err(message) => return json_error(StatusCode::BAD_REQUEST, message),
    };

    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            software_deployments_response(
                store.clone(),
                resolved.tenant,
                query.q.as_deref(),
                query.role.as_deref(),
                platform,
                host_id,
                limit,
                offset,
            )
            .await
        }
        TopologyMonolith::PostgresMock(store) => {
            software_deployments_response(
                store.clone(),
                resolved.tenant,
                query.q.as_deref(),
                query.role.as_deref(),
                platform,
                host_id,
                limit,
                offset,
            )
            .await
        }
        TopologyMonolith::PostgresLive(store) => {
            software_deployments_response(
                store.clone(),
                resolved.tenant,
                query.q.as_deref(),
                query.role.as_deref(),
                platform,
                host_id,
                limit,
                offset,
            )
            .await
        }
    }
}

fn deployment_matches(instance: &SoftwareInstance, q: Option<&str>) -> bool {
    let Some(q) = q else {
        return true;
    };
    let needle = q.trim().to_lowercase();
    if needle.is_empty() {
        return true;
    }
    let key = software_key(instance).unwrap_or_default();
    let haystack = format!(
        "{} {} {}",
        key,
        instance.claimed_package_name.as_deref().unwrap_or_default(),
        instance.claimed_product_id.as_deref().unwrap_or_default()
    )
    .to_lowercase();
    haystack.contains(&needle)
}

async fn software_deployments_response<S>(
    store: S,
    tenant: Option<TenantId>,
    q: Option<&str>,
    role: Option<&str>,
    platform: Option<&'static str>,
    host_id: Option<Uuid>,
    limit: u32,
    offset: u32,
) -> Response
where
    S: AsyncCatalogStore + AsyncSoftwareStore,
{
    // 主机名与平台一起从一次主机表查询里取（站点规模百级，不做 N+1）。
    let hosts = match AsyncCatalogStore::list_all_hosts(
        &store,
        Page {
            limit: 10_000,
            offset: 0,
        },
    )
    .await
    {
        Ok(hosts) => hosts,
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    };
    let names: BTreeMap<Uuid, String> = hosts
        .iter()
        .map(|host| (host.host_id, host.host_name.clone()))
        .collect();
    let host_platforms: BTreeMap<Uuid, Option<&'static str>> = hosts
        .iter()
        .map(|host| (host.host_id, platform::platform_of_host(host)))
        .collect();
    // 与 `/api/software` 同一个扫描上限；真到上限时响应里 `truncated = true`。
    let rows = match AsyncSoftwareStore::list_live_instances(
        &store,
        Page {
            limit: MAX_SOFTWARE_SCAN + 1,
            offset: 0,
        },
    )
    .await
    {
        Ok(rows) => rows,
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    };
    let rows: Vec<SoftwareInstance> = rows
        .into_iter()
        .filter(|instance| match tenant {
            Some(tenant) => instance.tenant_id == tenant,
            None => true,
        })
        .filter(|instance| match platform {
            Some(platform) => {
                host_platforms.get(&instance.host_id).copied().flatten() == Some(platform)
            }
            None => true,
        })
        .filter(|instance| host_id.is_none_or(|host_id| instance.host_id == host_id))
        .filter(|instance| role_matches(instance, role, false))
        .filter(|instance| deployment_matches(instance, q))
        .collect();
    let truncated = rows.len() as u32 > MAX_SOFTWARE_SCAN;
    let scanned = &rows[..rows.len().min(MAX_SOFTWARE_SCAN as usize)];

    let mut deployments: Vec<SoftwareDeploymentHttpItem> = scanned
        .iter()
        .map(|instance| SoftwareDeploymentHttpItem {
            software_key: software_key(instance),
            package_name: instance.claimed_package_name.clone(),
            product_id: instance.claimed_product_id.clone(),
            version: instance.claimed_version.clone(),
            host_id: instance.host_id,
            host_name: names
                .get(&instance.host_id)
                .cloned()
                .unwrap_or_else(|| instance.host_id.to_string()),
            platform: host_platforms
                .get(&instance.host_id)
                .copied()
                .flatten()
                .map(str::to_string),
            anchor_kind: instance.anchor_kind.as_str().to_string(),
            anchor_value: instance.anchor_value.clone(),
            role: instance
                .role
                .iter()
                .map(|value| value.as_str().to_string())
                .collect(),
            reason: instance
                .reason
                .iter()
                .map(|value| value.as_str().to_string())
                .collect(),
            status: instance.status.as_str().to_string(),
            listeners: instance
                .listeners
                .iter()
                .cloned()
                .map(SoftwareListenerHttpItem::from)
                .collect(),
            last_seen_at: instance.last_seen_at.to_rfc3339(),
        })
        .collect();

    // 无序列表：先按软件键（无名条目排最后），再按主机与锚点，分页才稳定。
    deployments.sort_by(|left, right| {
        left.software_key
            .is_none()
            .cmp(&right.software_key.is_none())
            .then_with(|| left.software_key.cmp(&right.software_key))
            .then_with(|| left.host_name.cmp(&right.host_name))
            .then_with(|| left.anchor_kind.cmp(&right.anchor_kind))
            .then_with(|| left.anchor_value.cmp(&right.anchor_value))
    });

    let total = deployments.len();
    let page: Vec<SoftwareDeploymentHttpItem> = deployments
        .into_iter()
        .skip(offset as usize)
        .take(limit as usize)
        .collect();
    (
        StatusCode::OK,
        Json(SoftwareDeploymentListHttpEnvelope {
            status: "ok",
            data: SoftwareDeploymentListHttpView {
                deployments: page,
                total,
                limit,
                offset,
                truncated,
            },
        }),
    )
        .into_response()
}

#[derive(Debug, Clone, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct EndpointListQuery {
    /// 只看这台主机上开着的端口。
    host_id: Option<String>,
    /// 只看这套服务在哪些主机上听。
    service_id: Option<String>,
    port: Option<i32>,
    protocol: Option<String>,
    limit: Option<u32>,
    offset: Option<u32>,
    tenant: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct EndpointListHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: EndpointListHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct EndpointListHttpView {
    endpoints: Vec<EndpointHttpItem>,
    limit: u32,
    offset: u32,
}

/// 一行端口台账：端点 + 它在哪个实例 / 服务 / 主机上。
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct EndpointHttpItem {
    endpoint_id: Uuid,
    instance_id: Uuid,
    service_id: Uuid,
    service_name: String,
    /// 端点所在主机。只有「进程绑定已消失、端点行还没关」的残留行才会是 `null`。
    host_id: Option<Uuid>,
    host_name: Option<String>,
    address: String,
    port: i32,
    protocol: String,
    /// 地址的暴露面：`loopback` / `wildcard` / `private` / `public` / `unknown`。
    /// 读时从地址派生，不落库。
    address_scope: String,
    /// `container`（实例有容器绑定）/ `host`。容器端口发布（`published`）
    /// 需要 agentd 上报端口映射，当前没有数据源。
    scope: String,
    source: String,
    valid_from: String,
}

/// 地址 → 暴露面。
///
/// 口径只看「这个地址能不能从公网直接连」：`0.0.0.0` / `::` 是通配（监听所有网卡），
/// 回环、RFC1918、链路本地、IPv6 ULA 都算内网，其余算公网。
pub(crate) fn address_scope(address: &str) -> &'static str {
    let trimmed = address.trim();
    if trimmed.is_empty() {
        return "unknown";
    }
    if trimmed == "*" {
        return "wildcard";
    }
    // `[::1]` 是 URL 写法；`fe80::1%eth0` 带 zone id —— 两者都要先剥掉才能解析。
    let bare = trimmed.trim_start_matches('[').trim_end_matches(']');
    let bare = bare.split('%').next().unwrap_or(bare);
    match bare.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => {
            if v4.is_loopback() {
                "loopback"
            } else if v4.is_unspecified() {
                "wildcard"
            } else if v4.is_private() || v4.is_link_local() {
                "private"
            } else {
                "public"
            }
        }
        Ok(IpAddr::V6(v6)) => {
            // `::ffff:127.0.0.1` 这种 IPv4-mapped 地址要按 IPv4 判：采集侧
            // 从内核 socket 表拿到的双栈监听就是这个形式。
            if let Some(v4) = v6.to_ipv4_mapped() {
                return address_scope(&v4.to_string());
            }
            if v6.is_loopback() {
                "loopback"
            } else if v6.is_unspecified() {
                "wildcard"
            } else if v6.is_unique_local() || v6.is_unicast_link_local() {
                "private"
            } else {
                "public"
            }
        }
        // 采集侧偶尔给主机名或占位串：不猜，直接说不知道。
        Err(_) => "unknown",
    }
}

#[utoipa::path(
    get,
    path = "/api/endpoints",
    tag = "topology",
    summary = "服务端点台账（按主机 / 服务 / 端口 / 协议筛）",
    params(EndpointListQuery),
    responses(
        (status = 200, description = "端点列表（平表，不是服务树）", body = EndpointListHttpEnvelope),
        (status = 400, description = "host_id / service_id 不是合法 UUID"),
    )
)]
async fn get_endpoints(
    State(state): State<HttpAppState>,
    Query(query): Query<EndpointListQuery>,
) -> Response {
    let limit = query.limit.unwrap_or(200).clamp(1, 500);
    let offset = query.offset.unwrap_or(0);
    let host_id = match parse_optional_uuid_param("host_id", query.host_id.as_deref()) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let service_id = match parse_optional_uuid_param("service_id", query.service_id.as_deref()) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let filter = EndpointFilter {
        host_id,
        service_id,
        port: query.port,
        protocol: query
            .protocol
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_ascii_lowercase),
    };
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };

    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            endpoint_list_response(store.clone(), resolved.tenant, filter, limit, offset).await
        }
        TopologyMonolith::PostgresMock(store) => {
            endpoint_list_response(store.clone(), resolved.tenant, filter, limit, offset).await
        }
        TopologyMonolith::PostgresLive(store) => {
            endpoint_list_response(store.clone(), resolved.tenant, filter, limit, offset).await
        }
    }
}

/// 可选的 UUID 查询参数：给了就必须是 UUID——静默当成「没筛」会让调用方
/// 以为拿到的是单台主机的端口，实际是整个租户的。
fn parse_optional_uuid_param(name: &str, raw: Option<&str>) -> Result<Option<Uuid>, Response> {
    match raw.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => Uuid::parse_str(value).map(Some).map_err(|_| {
            json_error(
                StatusCode::BAD_REQUEST,
                format!("{name} `{value}` is not a UUID"),
            )
        }),
        None => Ok(None),
    }
}

async fn endpoint_list_response<S>(
    store: S,
    tenant: Option<TenantId>,
    filter: EndpointFilter,
    limit: u32,
    offset: u32,
) -> Response
where
    S: Clone + AsyncCatalogStore + AsyncRuntimeStore + AsyncGovernanceStore,
{
    let query = TopologyQueryService::new(store.clone());
    // 与 `/api/services` 同一个租户口径：显式 `?tenant=` 优先，否则取库里第一个主机的租户。
    let tenant_id = match tenant {
        Some(tenant_id) => Some(tenant_id),
        None => match query.default_tenant_id_async().await {
            Ok(tenant_id) => tenant_id,
            Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
        },
    };
    let Some(tenant_id) = tenant_id else {
        // 空库不是错误：空列表比 404 好解释。
        return (
            StatusCode::OK,
            Json(EndpointListHttpEnvelope {
                status: "ok",
                data: EndpointListHttpView {
                    endpoints: Vec::new(),
                    limit,
                    offset,
                },
            }),
        )
            .into_response();
    };

    let entries =
        match AsyncRuntimeStore::list_endpoints(&store, tenant_id, &filter, Page { limit, offset })
            .await
        {
            Ok(entries) => entries,
            Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
        };

    // 主机名只用于展示；一次取全（站点规模是百级），不做 N+1。
    let names: BTreeMap<Uuid, String> = match AsyncCatalogStore::list_all_hosts(
        &store,
        Page {
            limit: 10_000,
            offset: 0,
        },
    )
    .await
    {
        Ok(hosts) => hosts
            .into_iter()
            .map(|host| (host.host_id, host.host_name))
            .collect(),
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    };

    let endpoints: Vec<EndpointHttpItem> = entries
        .into_iter()
        .map(|entry| EndpointHttpItem {
            endpoint_id: entry.endpoint.endpoint_id,
            instance_id: entry.endpoint.instance_id,
            service_id: entry.service_id,
            service_name: entry.service_name,
            host_id: entry.host_id,
            host_name: entry
                .host_id
                .and_then(|host_id| names.get(&host_id).cloned()),
            address_scope: address_scope(&entry.endpoint.address).to_string(),
            address: entry.endpoint.address,
            port: entry.endpoint.port,
            protocol: entry.endpoint.protocol,
            scope: if entry.in_container {
                "container"
            } else {
                "host"
            }
            .to_string(),
            source: entry.endpoint.source,
            valid_from: entry.endpoint.valid_from.to_rfc3339(),
        })
        .collect();

    (
        StatusCode::OK,
        Json(EndpointListHttpEnvelope {
            status: "ok",
            data: EndpointListHttpView {
                endpoints,
                limit,
                offset,
            },
        }),
    )
        .into_response()
}

// ---------------------------------------------------------------------------
// 安全访问单元（访问授权维度）
//
// 与业务单元正交：业务单元是导入种子，导入后不随其自动变化。
// 生效集合默认 `pinned`；空集合语义 = 拒绝全部（fail-closed）。
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct SecureAccessUnitListQuery {
    tenant: Option<String>,
    limit: Option<u32>,
    offset: Option<u32>,
}

#[derive(Debug, Clone, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct SecureAccessEffectiveIpsQuery {
    tenant: Option<String>,
    /// `pinned` | `live`；不传按单元 `eval_mode`。`live` 用于在 pinned 单元上预览实时解析。
    mode: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SecureAccessUnitHttpItem {
    id: Uuid,
    name: String,
    purpose: Option<String>,
    /// 单元编码（人类可读业务键）；导出 ZTNA 时作为 `sau:<code>` 的后缀。
    code: Option<String>,
    source_system: Option<String>,
    origin: String,
    source_business_unit_id: Option<Uuid>,
    /// 所属安全访问系统（导出 ZTNA 资产模型时的上一层）。
    system_id: Option<Uuid>,
    eval_mode: String,
    state: String,
    member_count: usize,
    created_at: String,
    updated_at: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SecureAccessMemberHttpItem {
    id: Uuid,
    unit_id: Uuid,
    target_kind: String,
    host_id: Option<Uuid>,
    addr: Option<String>,
    address_family: Option<String>,
    address_classes: Vec<String>,
    iface_name: Option<String>,
    segment_id: Option<Uuid>,
    source: String,
    source_business_unit_id: Option<Uuid>,
    state: String,
    valid_from: String,
    valid_to: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SecureAccessUnitListHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: SecureAccessUnitListHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SecureAccessUnitListHttpView {
    units: Vec<SecureAccessUnitHttpItem>,
    limit: u32,
    offset: u32,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SecureAccessUnitDetailHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: SecureAccessUnitDetailHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SecureAccessUnitDetailHttpView {
    unit: SecureAccessUnitHttpItem,
    members: Vec<SecureAccessMemberHttpItem>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SecureAccessUnitHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: SecureAccessUnitHttpItem,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SecureAccessMemberHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: SecureAccessMemberHttpItem,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SecureAccessMemberAckHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: SecureAccessMemberAckHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SecureAccessMemberAckHttpView {
    id: Uuid,
    closed: bool,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SecureAccessImportHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: SecureAccessImportHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SecureAccessImportHttpView {
    imported: usize,
    skipped: usize,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct EffectiveSecureAccessIpHttpItem {
    addr: String,
    family: String,
    address_class: String,
    host_id: Option<Uuid>,
    origin: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SecureAccessEffectiveIpsHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: SecureAccessEffectiveIpsHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SecureAccessEffectiveIpsHttpView {
    unit_id: Uuid,
    mode: String,
    resolved_at: String,
    /// 始终为 `deny`：空集合 = 拒绝全部，不能当作“不限制”。
    empty_means: &'static str,
    entries: Vec<EffectiveSecureAccessIpHttpItem>,
}

/// 全量导出：下游（防火墙 / 网关白名单 / 云安全组）一次拉齐所有单元的地址集合。
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SecureAccessUnitExportHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: SecureAccessUnitExportHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SecureAccessUnitExportHttpView {
    /// 按名称排序，下游 diff 更稳定。
    units: Vec<SecureAccessUnitExportItem>,
}

/// 导出项只保留下游真正需要的东西：稳定标识、名字（给人看）、是否还在、地址列表。
/// 地址的溯源（主机、来源、地址类别）在单单元的 `effective-ips` 里查。
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SecureAccessUnitExportItem {
    /// 单元的稳定标识：改名不变，下游按它对账 / 改策略。
    id: Uuid,
    /// 展示名；可随编辑变化，不要拿来当主键。
    name: String,
    /// `active` | `retired`。退役单元导出空地址列表。
    state: String,
    /// IP / CIDR，已去重并按字面排序。
    addrs: Vec<String>,
}

#[derive(Debug, Clone, serde::Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct CreateSecureAccessUnitRequest {
    name: String,
    #[serde(default)]
    purpose: Option<String>,
    /// 单元编码；创建后不可改，不传则导出时退回内部 UUID。
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    source_system: Option<String>,
    #[serde(default)]
    eval_mode: Option<String>,
    /// 所属系统；不传 = 不归系统（导出时按顶层资产）。
    #[serde(default)]
    system_id: Option<Uuid>,
}

#[derive(Debug, Clone, serde::Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct UpdateSecureAccessUnitRequest {
    #[serde(default)]
    name: Option<String>,
    /// 缺省 = 不改；空串 = 清空用途。
    #[serde(default)]
    purpose: Option<String>,
    #[serde(default)]
    eval_mode: Option<String>,
    /// 缺省 = 不改；显式 `null` = 移出系统。
    #[serde(default, deserialize_with = "deserialize_some")]
    #[schema(value_type = Option<Uuid>)]
    system_id: Option<Option<Uuid>>,
}

#[derive(Debug, Clone, serde::Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct ImportSecureAccessUnitRequest {
    unit_id: Uuid,
    business_unit_id: Uuid,
    #[serde(default)]
    iface_name: Option<String>,
    #[serde(default)]
    segment_id: Option<Uuid>,
    /// 缺省 = `{private}`；显式给 `[]` 也按私网默认处理。
    #[serde(default)]
    address_classes: Option<Vec<String>>,
}

#[derive(Debug, Clone, serde::Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct UpsertSecureAccessMemberRequest {
    unit_id: Uuid,
    target_kind: String,
    #[serde(default)]
    host_id: Option<Uuid>,
    #[serde(default)]
    addr: Option<String>,
    #[serde(default)]
    address_classes: Option<Vec<String>>,
    #[serde(default)]
    iface_name: Option<String>,
    #[serde(default)]
    segment_id: Option<Uuid>,
    #[serde(default)]
    state: Option<String>,
}

fn secure_access_unit_item(
    unit: &SecureAccessUnit,
    member_count: usize,
) -> SecureAccessUnitHttpItem {
    SecureAccessUnitHttpItem {
        id: unit.unit_id,
        name: unit.name.clone(),
        purpose: unit.purpose.clone(),
        code: unit.code.clone(),
        source_system: unit.source_system.clone(),
        origin: unit.origin.as_str().to_string(),
        source_business_unit_id: unit.source_business_unit_id,
        system_id: unit.system_id,
        eval_mode: unit.eval_mode.as_str().to_string(),
        state: unit.state.as_str().to_string(),
        member_count,
        created_at: unit.created_at.to_rfc3339(),
        updated_at: unit.updated_at.to_rfc3339(),
    }
}

fn secure_access_member_item(member: &SecureAccessMember) -> SecureAccessMemberHttpItem {
    SecureAccessMemberHttpItem {
        id: member.member_id,
        unit_id: member.unit_id,
        target_kind: member.target_kind.as_str().to_string(),
        host_id: member.host_id,
        addr: member.addr.clone(),
        address_family: member
            .address_family
            .map(|family| family.as_str().to_string()),
        address_classes: member
            .address_classes
            .iter()
            .map(|class| class.as_str().to_string())
            .collect(),
        iface_name: member.iface_name.clone(),
        segment_id: member.segment_id,
        source: member.source.as_str().to_string(),
        source_business_unit_id: member.source_business_unit_id,
        state: member.state.as_str().to_string(),
        valid_from: member.validity.valid_from.to_rfc3339(),
        valid_to: member.validity.valid_to.map(|value| value.to_rfc3339()),
    }
}

fn secure_access_unit_not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(
            json!({ "status": "error", "code": "secure_access_unit_not_found",
            "message": "secure access unit not found in this tenant" }),
        ),
    )
        .into_response()
}

fn secure_access_member_not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(
            json!({ "status": "error", "code": "secure_access_member_not_found",
            "message": "secure access member not found in this tenant" }),
        ),
    )
        .into_response()
}

fn parse_secure_access_address_classes(
    values: Option<&Vec<String>>,
) -> Result<Vec<SecureAccessAddressClass>, Response> {
    match values {
        None => Ok(Vec::new()),
        Some(values) => values
            .iter()
            .map(|value| {
                value
                    .trim()
                    .parse::<SecureAccessAddressClass>()
                    .map_err(|_| bad_request("invalid_address_class", "unknown address class"))
            })
            .collect(),
    }
}

fn secure_access_ip_family(addr: &str) -> Option<SecureAccessAddressFamily> {
    let bare = addr.split('/').next().unwrap_or(addr).trim();
    match bare.parse::<IpAddr>() {
        Ok(IpAddr::V4(_)) => Some(SecureAccessAddressFamily::Ipv4),
        Ok(IpAddr::V6(_)) => Some(SecureAccessAddressFamily::Ipv6),
        Err(_) => None,
    }
}

fn push_effective_ip(
    map: &mut BTreeMap<String, EffectiveSecureAccessIp>,
    addr: String,
    family: SecureAccessAddressFamily,
    address_class: SecureAccessAddressClass,
    host_id: Option<Uuid>,
    origin: SecureAccessIpOrigin,
) {
    map.entry(addr.clone()).or_insert(EffectiveSecureAccessIp {
        addr,
        family,
        address_class,
        host_id,
        origin,
    });
}

/// 把成员的授权意图解析成生效 IP 集合。
///
/// 观测地址优先，云侧声明地址做兜底；`public` / `elastic` 默认不纳入。
async fn collect_effective_ips<S>(
    store: &S,
    unit: &SecureAccessUnit,
) -> atlas_storage::StorageResult<Vec<EffectiveSecureAccessIp>>
where
    S: AsyncCatalogStore + AsyncRuntimeStore,
{
    let members = store
        .list_secure_access_members_for_unit(
            unit.tenant_id,
            unit.unit_id,
            Page {
                limit: 500,
                offset: 0,
            },
        )
        .await?;
    let mut map: BTreeMap<String, EffectiveSecureAccessIp> = BTreeMap::new();
    for member in members {
        if !member.is_effective() {
            continue;
        }
        match member.target_kind {
            SecureAccessTargetKind::Host => {
                let Some(host_id) = member.host_id else {
                    continue;
                };
                let host = match store.get_host(host_id).await? {
                    Some(host) if host.tenant_id == unit.tenant_id && host.stale_at.is_none() => {
                        host
                    }
                    _ => continue,
                };
                let classes = member.effective_address_classes();
                let want_private = classes.contains(&SecureAccessAddressClass::Private);
                let want_public = classes.contains(&SecureAccessAddressClass::Public);
                let filtered = member.iface_name.is_some() || member.segment_id.is_some();
                if want_private {
                    let assocs = store
                        .list_host_net_assocs(
                            host_id,
                            Page {
                                limit: 500,
                                offset: 0,
                            },
                        )
                        .await?;
                    for assoc in assocs {
                        if assoc.tenant_id != unit.tenant_id
                            || assoc.layer != NetworkLayer::Physical
                            || assoc.validity.valid_to.is_some()
                        {
                            continue;
                        }
                        if let Some(iface) = member.iface_name.as_deref() {
                            if assoc.iface_name.as_deref() != Some(iface) {
                                continue;
                            }
                        }
                        if let Some(segment) = member.segment_id {
                            if assoc.network_segment_id != segment {
                                continue;
                            }
                        }
                        let Some(family) = secure_access_ip_family(&assoc.ip_addr) else {
                            continue;
                        };
                        push_effective_ip(
                            &mut map,
                            assoc.ip_addr,
                            family,
                            SecureAccessAddressClass::Private,
                            Some(host_id),
                            SecureAccessIpOrigin::Observed,
                        );
                    }
                    if !filtered {
                        if let Some(cloud) = host.cloud.as_ref() {
                            for ip in &cloud.private_ips {
                                let Some(family) = secure_access_ip_family(ip) else {
                                    continue;
                                };
                                push_effective_ip(
                                    &mut map,
                                    ip.clone(),
                                    family,
                                    SecureAccessAddressClass::Private,
                                    Some(host_id),
                                    SecureAccessIpOrigin::Cloud,
                                );
                            }
                        }
                    }
                }
                if want_public && !filtered {
                    if let Some(cloud) = host.cloud.as_ref() {
                        for ip in &cloud.public_ips {
                            let Some(family) = secure_access_ip_family(ip) else {
                                continue;
                            };
                            push_effective_ip(
                                &mut map,
                                ip.clone(),
                                family,
                                SecureAccessAddressClass::Public,
                                Some(host_id),
                                SecureAccessIpOrigin::Cloud,
                            );
                        }
                    }
                }
            }
            SecureAccessTargetKind::Ip | SecureAccessTargetKind::Cidr => {
                let Some(addr) = member.addr.clone() else {
                    continue;
                };
                let Some(family) = secure_access_ip_family(&addr) else {
                    continue;
                };
                push_effective_ip(
                    &mut map,
                    addr,
                    family,
                    SecureAccessAddressClass::Unknown,
                    None,
                    SecureAccessIpOrigin::Manual,
                );
            }
        }
    }
    Ok(map.into_values().collect())
}

// ── 安全访问系统（单元的上一层分组，供 ZTNA 资产模型导出） ──

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SecureAccessSystemHttpItem {
    id: Uuid,
    name: String,
    state: String,
    unit_count: usize,
    created_at: String,
    updated_at: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SecureAccessSystemListHttpView {
    systems: Vec<SecureAccessSystemHttpItem>,
    limit: u32,
    offset: u32,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SecureAccessSystemListHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: SecureAccessSystemListHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SecureAccessSystemHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: SecureAccessSystemHttpItem,
}

#[derive(Debug, Clone, serde::Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct CreateSecureAccessSystemRequest {
    name: String,
}

#[derive(Debug, Clone, serde::Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct UpdateSecureAccessSystemRequest {
    #[serde(default)]
    name: Option<String>,
}

/// 同租户内生效系统名（trim + 小写）不能重复。
async fn ensure_secure_access_system_name_free<S>(
    store: &S,
    system: &SecureAccessSystem,
) -> Result<(), Response>
where
    S: Clone + AsyncCatalogStore,
{
    if !system.is_active() {
        return Ok(());
    }
    let key = system.name.trim().to_lowercase();
    let mut offset = 0u32;
    loop {
        let systems = match store
            .list_secure_access_systems(system.tenant_id, Page { limit: 500, offset })
            .await
        {
            Ok(systems) => systems,
            Err(err) => return Err(storage_error_response(err)),
        };
        if systems.is_empty() {
            break;
        }
        let taken = systems.iter().any(|item| {
            item.system_id != system.system_id
                && item.is_active()
                && item.name.trim().to_lowercase() == key
        });
        if taken {
            return Err(conflict(
                "secure_access_system_name_conflict",
                "a secure access system with this name already exists in this tenant",
            ));
        }
        offset += systems.len() as u32;
    }
    Ok(())
}

/// 分页取全量单元，给系统列表统计挂载数。
async fn all_secure_access_units<S>(
    store: &S,
    tenant: TenantId,
) -> Result<Vec<SecureAccessUnit>, Response>
where
    S: Clone + AsyncCatalogStore,
{
    let mut units = Vec::new();
    let mut offset = 0u32;
    loop {
        let batch = match store
            .list_secure_access_units(tenant, Page { limit: 500, offset })
            .await
        {
            Ok(batch) => batch,
            Err(err) => return Err(storage_error_response(err)),
        };
        if batch.is_empty() {
            break;
        }
        offset += batch.len() as u32;
        units.extend(batch);
    }
    Ok(units)
}

async fn secure_access_system_list_response<S>(
    store: S,
    tenant: TenantId,
    limit: u32,
    offset: u32,
) -> Response
where
    S: Clone + AsyncCatalogStore,
{
    let systems = match store
        .list_secure_access_systems(tenant, Page { limit, offset })
        .await
    {
        Ok(systems) => systems,
        Err(err) => return storage_error_response(err),
    };
    let units = match all_secure_access_units(&store, tenant).await {
        Ok(units) => units,
        Err(response) => return response,
    };
    let items: Vec<SecureAccessSystemHttpItem> = systems
        .iter()
        .map(|system| {
            let unit_count = units
                .iter()
                .filter(|unit| unit.is_active() && unit.system_id == Some(system.system_id))
                .count();
            secure_access_system_item(system, unit_count)
        })
        .collect();
    (
        StatusCode::OK,
        Json(SecureAccessSystemListHttpEnvelope {
            status: "ok",
            data: SecureAccessSystemListHttpView {
                systems: items,
                limit,
                offset,
            },
        }),
    )
        .into_response()
}

fn secure_access_system_item(
    system: &SecureAccessSystem,
    unit_count: usize,
) -> SecureAccessSystemHttpItem {
    SecureAccessSystemHttpItem {
        id: system.system_id,
        name: system.name.clone(),
        state: system.state.as_str().to_string(),
        unit_count,
        created_at: system.created_at.to_rfc3339(),
        updated_at: system.updated_at.to_rfc3339(),
    }
}

async fn secure_access_system_create_response<S>(store: S, system: SecureAccessSystem) -> Response
where
    S: Clone + AsyncCatalogStore,
{
    if let Err(response) = ensure_secure_access_system_name_free(&store, &system).await {
        return response;
    }
    match store.upsert_secure_access_system(&system).await {
        Ok(()) => {}
        Err(err) if atlas_storage::is_conflict(&err) => {
            return conflict("secure_access_system_name_conflict", err.to_string());
        }
        Err(err) => return storage_error_response(err),
    }
    (
        StatusCode::OK,
        Json(SecureAccessSystemHttpEnvelope {
            status: "ok",
            data: secure_access_system_item(&system, 0),
        }),
    )
        .into_response()
}

async fn secure_access_system_update_response<S>(
    store: S,
    tenant: TenantId,
    id: Uuid,
    name: Option<String>,
) -> Response
where
    S: Clone + AsyncCatalogStore,
{
    let mut system = match store.get_secure_access_system(id).await {
        Ok(Some(system)) if system.tenant_id == tenant => system,
        Ok(_) => return secure_access_system_not_found(),
        Err(err) => return storage_error_response(err),
    };
    if let Some(name) = name {
        system.name = name;
    }
    system.updated_at = chrono::Utc::now();
    if let Err(response) = ensure_secure_access_system_name_free(&store, &system).await {
        return response;
    }
    if let Err(err) = store.upsert_secure_access_system(&system).await {
        return storage_error_response(err);
    }
    let units = match all_secure_access_units(&store, tenant).await {
        Ok(units) => units,
        Err(response) => return response,
    };
    let unit_count = units
        .iter()
        .filter(|unit| unit.is_active() && unit.system_id == Some(system.system_id))
        .count();
    (
        StatusCode::OK,
        Json(SecureAccessSystemHttpEnvelope {
            status: "ok",
            data: secure_access_system_item(&system, unit_count),
        }),
    )
        .into_response()
}

async fn secure_access_system_retire_response<S>(store: S, tenant: TenantId, id: Uuid) -> Response
where
    S: Clone + AsyncCatalogStore,
{
    let mut system = match store.get_secure_access_system(id).await {
        Ok(Some(system)) if system.tenant_id == tenant => system,
        Ok(_) => return secure_access_system_not_found(),
        Err(err) => return storage_error_response(err),
    };
    if system.state == atlas_domain::SecureAccessSystemState::Retired {
        return (
            StatusCode::OK,
            Json(json!({ "status": "ok", "data": { "id": system.system_id, "retired": true } })),
        )
            .into_response();
    }
    let units = match all_secure_access_units(&store, tenant).await {
        Ok(units) => units,
        Err(response) => return response,
    };
    let attached = units
        .iter()
        .filter(|unit| unit.is_active() && unit.system_id == Some(system.system_id))
        .count();
    if attached > 0 {
        return conflict(
            "secure_access_system_has_units",
            "system still has active units; move them to another system before retiring",
        );
    }
    system.state = atlas_domain::SecureAccessSystemState::Retired;
    system.updated_at = chrono::Utc::now();
    if let Err(err) = store.upsert_secure_access_system(&system).await {
        return storage_error_response(err);
    }
    (
        StatusCode::OK,
        Json(json!({ "status": "ok", "data": { "id": system.system_id, "retired": true } })),
    )
        .into_response()
}

fn secure_access_system_not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(
            json!({ "status": "error", "code": "secure_access_system_not_found",
            "message": "secure access system not found in this tenant" }),
        ),
    )
        .into_response()
}

#[utoipa::path(
    get,
    path = "/api/secure-access-systems",
    tag = "secure-access",
    summary = "安全访问系统列表",
    params(SecureAccessUnitListQuery),
    responses(
        (status = 200, description = "安全访问系统列表", body = SecureAccessSystemListHttpEnvelope),
    )
)]
async fn get_secure_access_systems(
    State(state): State<HttpAppState>,
    Query(query): Query<SecureAccessUnitListQuery>,
) -> Response {
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };
    let Some(tenant) = resolve_tenant_id(&resolved, query.tenant.as_deref()) else {
        return tenant_required_response();
    };
    let limit = query.limit.unwrap_or(50).clamp(1, 500);
    let offset = query.offset.unwrap_or(0);
    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            secure_access_system_list_response(store.clone(), tenant, limit, offset).await
        }
        TopologyMonolith::PostgresMock(store) => {
            secure_access_system_list_response(store.clone(), tenant, limit, offset).await
        }
        TopologyMonolith::PostgresLive(store) => {
            secure_access_system_list_response(store.clone(), tenant, limit, offset).await
        }
    }
}

#[utoipa::path(
    post,
    path = "/api/secure-access-systems",
    tag = "secure-access",
    summary = "新建安全访问系统",
    params(("tenant" = Option<String>, Query, description = "多客户部署：选择客户库")),
    request_body = CreateSecureAccessSystemRequest,
    responses(
        (status = 200, description = "已创建", body = SecureAccessSystemHttpEnvelope),
        (status = 401, description = "缺少 X-Actor"),
        (status = 409, description = "名称在租户内已被生效系统占用"),
    )
)]
async fn create_secure_access_system(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    Query(query): Query<TenantQuery>,
    Json(request): Json<CreateSecureAccessSystemRequest>,
) -> Response {
    let _actor = match require_actor(&headers) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let (app, tenant) = match resolve_write_target(&state, query.tenant.as_deref()) {
        Ok(target) => target,
        Err(response) => return response,
    };
    let name = request.name.trim().to_string();
    if name.is_empty() {
        return bad_request("invalid_name", "name must not be empty");
    }
    let now = chrono::Utc::now();
    let system = SecureAccessSystem {
        system_id: Uuid::new_v4(),
        tenant_id: tenant,
        name,
        state: atlas_domain::SecureAccessSystemState::Active,
        created_at: now,
        updated_at: now,
    };
    match &app {
        TopologyMonolith::Memory(store) => {
            secure_access_system_create_response(store.clone(), system).await
        }
        TopologyMonolith::PostgresMock(store) => {
            secure_access_system_create_response(store.clone(), system).await
        }
        TopologyMonolith::PostgresLive(store) => {
            secure_access_system_create_response(store.clone(), system).await
        }
    }
}

#[utoipa::path(
    patch,
    path = "/api/secure-access-systems/{id}",
    tag = "secure-access",
    summary = "重命名安全访问系统",
    params(
        ("id" = Uuid, Path, description = "系统 ID"),
        ("tenant" = Option<String>, Query, description = "多客户部署：选择客户库"),
    ),
    request_body = UpdateSecureAccessSystemRequest,
    responses(
        (status = 200, description = "已更新", body = SecureAccessSystemHttpEnvelope),
        (status = 404, description = "系统不存在或不在该客户"),
    )
)]
async fn update_secure_access_system(
    State(state): State<HttpAppState>,
    AxumPath(id): AxumPath<Uuid>,
    headers: HeaderMap,
    Query(query): Query<TenantQuery>,
    Json(request): Json<UpdateSecureAccessSystemRequest>,
) -> Response {
    let _actor = match require_actor(&headers) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let (app, tenant) = match resolve_write_target(&state, query.tenant.as_deref()) {
        Ok(target) => target,
        Err(response) => return response,
    };
    let name = match request.name.map(|value| value.trim().to_string()) {
        Some(value) if value.is_empty() => {
            return bad_request("invalid_name", "name must not be empty");
        }
        other => other,
    };
    match &app {
        TopologyMonolith::Memory(store) => {
            secure_access_system_update_response(store.clone(), tenant, id, name).await
        }
        TopologyMonolith::PostgresMock(store) => {
            secure_access_system_update_response(store.clone(), tenant, id, name).await
        }
        TopologyMonolith::PostgresLive(store) => {
            secure_access_system_update_response(store.clone(), tenant, id, name).await
        }
    }
}

#[utoipa::path(
    post,
    path = "/api/secure-access-systems/{id}/retire",
    tag = "secure-access",
    summary = "退役安全访问系统",
    description = "仍有生效单元挂在该系统时返回 409；先把单元移走再退役。",
    params(
        ("id" = Uuid, Path, description = "系统 ID"),
        ("tenant" = Option<String>, Query, description = "多客户部署：选择客户库"),
    ),
    responses(
        (status = 200, description = "已退役"),
        (status = 404, description = "系统不存在或不在该客户"),
        (status = 409, description = "仍有生效单元"),
    )
)]
async fn retire_secure_access_system(
    State(state): State<HttpAppState>,
    AxumPath(id): AxumPath<Uuid>,
    headers: HeaderMap,
    Query(query): Query<TenantQuery>,
) -> Response {
    let _actor = match require_actor(&headers) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let (app, tenant) = match resolve_write_target(&state, query.tenant.as_deref()) {
        Ok(target) => target,
        Err(response) => return response,
    };
    match &app {
        TopologyMonolith::Memory(store) => {
            secure_access_system_retire_response(store.clone(), tenant, id).await
        }
        TopologyMonolith::PostgresMock(store) => {
            secure_access_system_retire_response(store.clone(), tenant, id).await
        }
        TopologyMonolith::PostgresLive(store) => {
            secure_access_system_retire_response(store.clone(), tenant, id).await
        }
    }
}

/// ZTNA 资产引接：返回全量快照（系统 → 环境 → 主机）。
///
/// ZTNA 发起 `GET` 并在 `etag` 请求头带上上一次的 `snapshot_etag`；
/// 内容未变时返回 `304`（无响应体）。
#[utoipa::path(
    get,
    path = "/api/export/ztna/asset-model",
    tag = "secure-access",
    summary = "导出 ZTNA 资产模型",
    description = "下游（ZTNA）拉资产模型的全量快照：系统（application）→ 环境（安全访问单元，application）→ 主机（infrastructure/node）。\n\n- `snapshot_etag` 由规范化后的 nodes/edges 计算，内容不变；与请求头 `etag`（或 `If-None-Match`）相同时返回 304；\n- 退役单元 / 系统 / stale 主机不导出；\n- 主机 `ips` = 观测物理地址 + 云侧内网地址。",
    params(("tenant" = Option<String>, Query, description = "多客户部署：选择客户库")),
    responses(
        (status = 200, description = "资产模型快照", body = ZtnaAssetModelHttp),
        (status = 304, description = "自上次拉取后未变化"),
    )
)]
async fn export_ztna_asset_model(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    Query(query): Query<TenantQuery>,
) -> Response {
    let client_etag = headers
        .get("etag")
        .or_else(|| headers.get("if-none-match"))
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };
    let Some(tenant) = resolve_tenant_id(&resolved, query.tenant.as_deref()) else {
        return tenant_required_response();
    };
    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            ztna_asset_model_response(store.clone(), tenant, client_etag).await
        }
        TopologyMonolith::PostgresMock(store) => {
            ztna_asset_model_response(store.clone(), tenant, client_etag).await
        }
        TopologyMonolith::PostgresLive(store) => {
            ztna_asset_model_response(store.clone(), tenant, client_etag).await
        }
    }
}

// ── 客户外部地址导出（Atlas → Center 快照，见 exposure-reachability-lighthouse.md §18.2） ──

/// 客户外部地址快照（`wist.external_addresses/v1`）：Centers / Field-API 直接按原样推送。
#[derive(Debug, Clone, Serialize, ToSchema)]
struct ExternalAddressSnapshotHttp {
    schema: String,
    observed_at: String,
    addresses: Vec<ExternalAddressHttp>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
struct ExternalAddressHttp {
    ip: String,
    family: String,
    kind: String,
    sharing: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    external_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    port_hints: Vec<u16>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    port_mappings: Vec<PortMappingHttp>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
struct PortMappingHttp {
    proto: String,
    external_port: u16,
    internal_ip: String,
    internal_port: u16,
}

/// 导出客户外部地址（`public_address` + 未封口 `public_address_binding`）。
///
/// 同 IP 多条记录按 `ip` 去重合并；`external_ref` 按 `(external_ref, id)` 字典序取首条，
/// `sharing` 取更保守的 `shared`；`observed_at` 取所导出地址的最新 `last_inventory_at`（无地址时取当前时刻）。
#[utoipa::path(
    get,
    path = "/api/export/external-addresses",
    tag = "cloud-network",
    summary = "导出客户外部地址",
    description = "下游（field-api → Center）按客户拉取客户外部地址快照（schema `wist.external_addresses/v1`）。\n\n- 只导出未退役（`stale_at` 为空）的 IPv4 `public_address`；\n- 只计未封口（`validity.valid_to` 为空且 `stale_at` 为空）的 `public_address_binding`；\n- `sharing`：eip/wan_ip/eni_public_ip 且单一主机/ENI 绑定 → dedicated；nat_public_ip / load_balancer_vip 或多绑定 → shared；无法判断 → unknown。",
    params(("tenant" = Option<String>, Query, description = "多客户部署：选择客户库")),
    responses(
        (status = 200, description = "客户外部地址快照（wist.external_addresses/v1）", body = ExternalAddressSnapshotHttp),
    )
)]
async fn export_external_addresses(
    State(state): State<HttpAppState>,
    Query(query): Query<TenantQuery>,
) -> Response {
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };
    let Some(tenant) = resolve_tenant_id(&resolved, query.tenant.as_deref()) else {
        return tenant_required_response();
    };
    match &resolved.app {
        TopologyMonolith::Memory(store) => external_addresses_response(store.clone(), tenant).await,
        TopologyMonolith::PostgresMock(store) => {
            external_addresses_response(store.clone(), tenant).await
        }
        TopologyMonolith::PostgresLive(store) => {
            external_addresses_response(store.clone(), tenant).await
        }
    }
}

async fn load_cloud_docs<T, S>(
    store: &S,
    table: CloudTable,
    tenant: TenantId,
) -> Result<Vec<T>, Response>
where
    T: serde::de::DeserializeOwned,
    S: AsyncCloudNetworkStore,
{
    let raw = AsyncCloudNetworkStore::list_cloud_documents(store, table, tenant)
        .await
        .map_err(storage_error_response)?;
    raw.into_iter()
        .map(|text| {
            serde_json::from_str::<T>(&text)
                .map_err(|err| json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))
        })
        .collect()
}

async fn external_addresses_response<S>(store: S, tenant: TenantId) -> Response
where
    S: AsyncCloudNetworkStore,
{
    let addresses = match load_cloud_docs::<PublicAddress, _>(
        &store,
        CloudTable::PublicAddress,
        tenant,
    )
    .await
    {
        Ok(addresses) => addresses,
        Err(response) => return response,
    };
    let bindings = match load_cloud_docs::<PublicAddressBinding, _>(
        &store,
        CloudTable::PublicAddressBinding,
        tenant,
    )
    .await
    {
        Ok(bindings) => bindings,
        Err(response) => return response,
    };
    Json(build_external_address_snapshot(
        addresses,
        bindings,
        chrono::Utc::now(),
    ))
    .into_response()
}

/// 把 `public_address` + `public_address_binding` 聚合为对外快照（纯函数，便于单测）。
fn build_external_address_snapshot(
    addresses: Vec<PublicAddress>,
    bindings: Vec<PublicAddressBinding>,
    now: chrono::DateTime<chrono::Utc>,
) -> ExternalAddressSnapshotHttp {
    let mut active_bindings: BTreeMap<Uuid, Vec<PublicAddressBinding>> = BTreeMap::new();
    for binding in bindings {
        // 当前未封口绑定：已退役（stale）与已封口（valid_to 非空）的历史行都不参与共享推断。
        if binding.stale_at.is_some() || binding.validity.valid_to.is_some() {
            continue;
        }
        active_bindings
            .entry(binding.public_address_id)
            .or_default()
            .push(binding);
    }
    let mut grouped: BTreeMap<Ipv4Addr, Vec<PublicAddress>> = BTreeMap::new();
    for address in addresses {
        if address.stale_at.is_some() {
            continue;
        }
        if address.address_family != AddressFamily::Ipv4 {
            continue;
        }
        let Ok(ip) = address.address.parse::<Ipv4Addr>() else {
            continue;
        };
        grouped.entry(ip).or_default().push(address);
    }
    let mut observed_at: Option<chrono::DateTime<chrono::Utc>> = None;
    let mut out = Vec::with_capacity(grouped.len());
    for (ip, mut records) in grouped {
        records.sort_by(|left, right| {
            (left.external_ref.clone(), left.public_address_id)
                .cmp(&(right.external_ref.clone(), right.public_address_id))
        });
        let mut sharing = "dedicated";
        for record in &records {
            if observed_at.is_none_or(|current| record.last_inventory_at > current) {
                observed_at = Some(record.last_inventory_at);
            }
            let record_bindings = active_bindings
                .get(&record.public_address_id)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let record_sharing = inferred_address_sharing(record.address_kind, record_bindings);
            sharing = conservative_sharing(sharing, record_sharing);
        }
        let kind = records
            .iter()
            .map(|record| record.address_kind)
            .find(|kind| *kind != PublicAddressKind::Unknown)
            .unwrap_or(PublicAddressKind::Unknown)
            .as_str()
            .to_string();
        let external_ref = records
            .iter()
            .find_map(|record| record.external_ref.clone())
            .filter(|value| !value.trim().is_empty());
        let provider = records
            .iter()
            .find_map(|record| record.provider.clone())
            .filter(|value| !value.trim().is_empty());
        out.push(ExternalAddressHttp {
            ip: ip.to_string(),
            family: "v4".to_string(),
            kind,
            sharing: sharing.to_string(),
            provider,
            external_ref,
            port_hints: Vec::new(),
            port_mappings: Vec::new(),
        });
    }
    ExternalAddressSnapshotHttp {
        schema: "wist.external_addresses/v1".to_string(),
        observed_at: observed_or_now(observed_at, now),
        addresses: out,
    }
}

fn observed_or_now(
    observed_at: Option<chrono::DateTime<chrono::Utc>>,
    now: chrono::DateTime<chrono::Utc>,
) -> String {
    observed_at
        .unwrap_or(now)
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn inferred_address_sharing(
    kind: PublicAddressKind,
    bindings: &[PublicAddressBinding],
) -> &'static str {
    match kind {
        PublicAddressKind::NatPublicIp | PublicAddressKind::LoadBalancerVip => "shared",
        PublicAddressKind::Eip | PublicAddressKind::WanIp | PublicAddressKind::EniPublicIp => {
            match bindings {
                [] => "unknown",
                [single] => match single.target_resource_type {
                    ResourceType::Host | ResourceType::NetworkInterface => "dedicated",
                    _ => "unknown",
                },
                _ => "shared",
            }
        }
        PublicAddressKind::Unknown => "unknown",
    }
}

fn conservative_sharing(left: &'static str, right: &'static str) -> &'static str {
    fn rank(value: &str) -> u8 {
        match value {
            "shared" => 2,
            "unknown" => 1,
            _ => 0,
        }
    }
    if rank(left) >= rank(right) {
        left
    } else {
        right
    }
}

// ── ZTNA 资产模型导出（系统 → 环境 → 主机） ──

/// ZTNA 资产模型快照（schema_version = 2）。
#[derive(Debug, Clone, Serialize, ToSchema)]
struct ZtnaAssetModelHttp {
    schema_version: u32,
    generated_at: String,
    snapshot_etag: String,
    nodes: Vec<ZtnaNodeHttp>,
    edges: Vec<ZtnaEdgeHttp>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
struct ZtnaNodeHttp {
    asset_kind: String,
    base: ZtnaBaseHttp,
    #[serde(skip_serializing_if = "Option::is_none")]
    infra_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ips: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
struct ZtnaBaseHttp {
    id: String,
    name: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
struct ZtnaEdgeHttp {
    source: String,
    target: String,
    kind: String,
}

fn ztna_application_node(id: String, name: String) -> ZtnaNodeHttp {
    ZtnaNodeHttp {
        asset_kind: "application".to_string(),
        base: ZtnaBaseHttp { id, name },
        infra_type: None,
        ips: None,
    }
}

fn ztna_infra_node(id: String, name: String, infra_type: &str, ips: Vec<String>) -> ZtnaNodeHttp {
    ZtnaNodeHttp {
        asset_kind: "infrastructure".to_string(),
        base: ZtnaBaseHttp { id, name },
        infra_type: Some(infra_type.to_string()),
        ips: Some(ips),
    }
}

/// 主机的资产地址：观测物理地址 + 云侧内网地址（与安全访问默认口径一致）。
async fn host_asset_ips<S>(
    store: &S,
    tenant: TenantId,
    host: &atlas_domain::HostInventory,
) -> atlas_storage::StorageResult<Vec<String>>
where
    S: AsyncCatalogStore + AsyncRuntimeStore,
{
    let mut addrs = BTreeSet::new();
    let assocs = store
        .list_host_net_assocs(
            host.host_id,
            Page {
                limit: 500,
                offset: 0,
            },
        )
        .await?;
    for assoc in assocs {
        if assoc.tenant_id != tenant
            || assoc.layer != NetworkLayer::Physical
            || assoc.validity.valid_to.is_some()
        {
            continue;
        }
        if secure_access_ip_family(&assoc.ip_addr).is_some() {
            addrs.insert(assoc.ip_addr.clone());
        }
    }
    if let Some(cloud) = host.cloud.as_ref() {
        for ip in &cloud.private_ips {
            if secure_access_ip_family(ip).is_some() {
                addrs.insert(ip.clone());
            }
        }
    }
    Ok(addrs.into_iter().collect())
}

async fn ztna_asset_model_response<S>(
    store: S,
    tenant: TenantId,
    client_etag: Option<String>,
) -> Response
where
    S: Clone + AsyncCatalogStore + AsyncRuntimeStore,
{
    // 系统（只导出生效的）
    let mut systems = Vec::new();
    let mut offset = 0u32;
    loop {
        let batch = match store
            .list_secure_access_systems(tenant, Page { limit: 500, offset })
            .await
        {
            Ok(batch) => batch,
            Err(err) => return storage_error_response(err),
        };
        if batch.is_empty() {
            break;
        }
        offset += batch.len() as u32;
        systems.extend(batch.into_iter().filter(|system| system.is_active()));
    }
    systems.sort_by(|left, right| left.system_id.cmp(&right.system_id));
    let exported_systems: BTreeSet<Uuid> = systems.iter().map(|system| system.system_id).collect();
    // 节点 id 必须全文档唯一。统一用 `<kind>:<key>`：
    //   sys:<uuid> / sau:<code 或 uuid> / host:<uuid>
    // 单元优先用 `code`——它创建后不可改，重建库也能对上；
    // 没有 code 才退回内部 UUID（换成即失效，只适合临时环境）。
    let mut used_node_ids: BTreeSet<String> = systems
        .iter()
        .map(|system| format!("sys:{}", system.system_id))
        .collect();

    let units = match all_secure_access_units(&store, tenant).await {
        Ok(units) => units
            .into_iter()
            .filter(|unit| unit.is_active())
            .collect::<Vec<_>>(),
        Err(response) => return response,
    };

    let mut nodes: Vec<ZtnaNodeHttp> = systems
        .iter()
        .map(|system| {
            ztna_application_node(format!("sys:{}", system.system_id), system.name.clone())
        })
        .collect();
    let mut edges: Vec<ZtnaEdgeHttp> = Vec::new();
    // 同一台主机可能属于多个环境：节点只建一份，边各连一条。
    let mut host_nodes: BTreeSet<Uuid> = BTreeSet::new();
    let mut host_edges: Vec<(String, Uuid)> = Vec::new();

    for unit in &units {
        let unit_node_id = {
            let preferred = unit
                .code
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(|value| format!("sau:{value}"));
            match preferred {
                Some(id) if !used_node_ids.contains(&id) => id,
                _ => format!("sau:{}", unit.unit_id),
            }
        };
        used_node_ids.insert(unit_node_id.clone());
        nodes.push(ztna_application_node(
            unit_node_id.clone(),
            unit.name.clone(),
        ));
        if let Some(system_id) = unit.system_id {
            if exported_systems.contains(&system_id) {
                edges.push(ZtnaEdgeHttp {
                    source: format!("sys:{system_id}"),
                    target: unit_node_id.clone(),
                    kind: "aggregates".to_string(),
                });
            }
        }

        let members = match store
            .list_secure_access_members_for_unit(
                tenant,
                unit.unit_id,
                Page {
                    limit: 500,
                    offset: 0,
                },
            )
            .await
        {
            Ok(members) => members,
            Err(err) => return storage_error_response(err),
        };
        let mut literal_addrs: BTreeSet<String> = BTreeSet::new();
        for member in members.iter().filter(|member| member.is_effective()) {
            match member.target_kind {
                SecureAccessTargetKind::Host => {
                    if let Some(host_id) = member.host_id {
                        host_nodes.insert(host_id);
                        host_edges.push((unit_node_id.clone(), host_id));
                    }
                }
                SecureAccessTargetKind::Ip | SecureAccessTargetKind::Cidr => {
                    if let Some(addr) = member.addr.as_deref() {
                        if secure_access_ip_family(addr).is_some() {
                            literal_addrs.insert(addr.to_string());
                        }
                    }
                }
            }
        }
        if !literal_addrs.is_empty() {
            let addrs_node_id = format!("{unit_node_id}:addrs");
            nodes.push(ztna_infra_node(
                addrs_node_id.clone(),
                format!("{}（手工地址）", unit.name),
                "technology_service",
                literal_addrs.into_iter().collect(),
            ));
            edges.push(ZtnaEdgeHttp {
                source: unit_node_id,
                target: addrs_node_id,
                kind: "depends_on".to_string(),
            });
        }
    }

    for host_id in host_nodes {
        let host = match store.get_host(host_id).await {
            Ok(Some(host)) if host.tenant_id == tenant && host.stale_at.is_none() => host,
            Ok(_) => continue,
            Err(err) => return storage_error_response(err),
        };
        let ips = match host_asset_ips(&store, tenant, &host).await {
            Ok(ips) => ips,
            Err(err) => return storage_error_response(err),
        };
        nodes.push(ztna_infra_node(
            format!("host:{}", host.host_id),
            host.host_name.clone(),
            "node",
            ips,
        ));
    }
    for (unit_node_id, host_id) in host_edges {
        // 退役 / stale 主机不导出节点，边也不再指向它。
        if !nodes
            .iter()
            .any(|node| node.base.id == format!("host:{host_id}"))
        {
            continue;
        }
        edges.push(ZtnaEdgeHttp {
            source: unit_node_id,
            target: format!("host:{host_id}"),
            kind: "deployed_on".to_string(),
        });
    }

    nodes.sort_by(|left, right| left.base.id.cmp(&right.base.id));
    nodes.dedup_by(|left, right| left.base.id == right.base.id);
    edges.sort_by(|left, right| {
        (
            left.kind.as_str(),
            left.source.as_str(),
            left.target.as_str(),
        )
            .cmp(&(
                right.kind.as_str(),
                right.source.as_str(),
                right.target.as_str(),
            ))
    });
    edges.dedup_by(|left, right| {
        left.kind == right.kind && left.source == right.source && left.target == right.target
    });

    let snapshot_etag = {
        use sha2::{Digest, Sha256};
        let canonical = serde_json::json!({ "nodes": &nodes, "edges": &edges });
        let bytes = serde_json::to_vec(&canonical).unwrap_or_default();
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    if client_etag
        .as_deref()
        .map(str::trim)
        .is_some_and(|value| value == snapshot_etag)
    {
        return StatusCode::NOT_MODIFIED.into_response();
    }

    (
        StatusCode::OK,
        Json(ZtnaAssetModelHttp {
            schema_version: 2,
            generated_at: chrono::Utc::now().to_rfc3339(),
            snapshot_etag,
            nodes,
            edges,
        }),
    )
        .into_response()
}

#[utoipa::path(
    get,
    path = "/api/secure-access-units",
    tag = "secure-access",
    summary = "安全访问单元列表",
    params(SecureAccessUnitListQuery),
    responses(
        (status = 200, description = "安全访问单元列表", body = SecureAccessUnitListHttpEnvelope),
        (status = 400, description = "多客户部署缺少 tenant"),
    )
)]
async fn get_secure_access_units(
    State(state): State<HttpAppState>,
    Query(query): Query<SecureAccessUnitListQuery>,
) -> Response {
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };
    let Some(tenant) = resolve_tenant_id(&resolved, query.tenant.as_deref()) else {
        return tenant_required_response();
    };
    let limit = query.limit.unwrap_or(50).clamp(1, 500);
    let offset = query.offset.unwrap_or(0);
    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            secure_access_unit_list_response(store.clone(), tenant, limit, offset).await
        }
        TopologyMonolith::PostgresMock(store) => {
            secure_access_unit_list_response(store.clone(), tenant, limit, offset).await
        }
        TopologyMonolith::PostgresLive(store) => {
            secure_access_unit_list_response(store.clone(), tenant, limit, offset).await
        }
    }
}

async fn secure_access_unit_list_response<S>(
    store: S,
    tenant: TenantId,
    limit: u32,
    offset: u32,
) -> Response
where
    S: Clone + AsyncCatalogStore,
{
    let units = match store
        .list_secure_access_units(tenant, Page { limit, offset })
        .await
    {
        Ok(units) => units,
        Err(err) => return storage_error_response(err),
    };
    let mut items = Vec::with_capacity(units.len());
    for unit in &units {
        let count = match store
            .list_secure_access_members_for_unit(
                tenant,
                unit.unit_id,
                Page {
                    limit: 500,
                    offset: 0,
                },
            )
            .await
        {
            Ok(members) => members.len(),
            Err(err) => return storage_error_response(err),
        };
        items.push(secure_access_unit_item(unit, count));
    }
    (
        StatusCode::OK,
        Json(SecureAccessUnitListHttpEnvelope {
            status: "ok",
            data: SecureAccessUnitListHttpView {
                units: items,
                limit,
                offset,
            },
        }),
    )
        .into_response()
}

#[utoipa::path(
    get,
    path = "/api/secure-access-units/{id}",
    tag = "secure-access",
    summary = "安全访问单元详情",
    params(
        ("id" = Uuid, Path, description = "安全访问单元 ID"),
        ("tenant" = Option<String>, Query, description = "多客户部署：选择客户库"),
    ),
    responses(
        (status = 200, description = "安全访问单元详情", body = SecureAccessUnitDetailHttpEnvelope),
        (status = 404, description = "安全访问单元不存在或不在该客户"),
    )
)]
async fn get_secure_access_unit(
    State(state): State<HttpAppState>,
    AxumPath(id): AxumPath<Uuid>,
    Query(query): Query<TenantQuery>,
) -> Response {
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };
    let Some(tenant) = resolve_tenant_id(&resolved, query.tenant.as_deref()) else {
        return tenant_required_response();
    };
    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            secure_access_unit_detail_response(store.clone(), tenant, id).await
        }
        TopologyMonolith::PostgresMock(store) => {
            secure_access_unit_detail_response(store.clone(), tenant, id).await
        }
        TopologyMonolith::PostgresLive(store) => {
            secure_access_unit_detail_response(store.clone(), tenant, id).await
        }
    }
}

async fn secure_access_unit_detail_response<S>(store: S, tenant: TenantId, id: Uuid) -> Response
where
    S: Clone + AsyncCatalogStore,
{
    let unit = match store.get_secure_access_unit(id).await {
        Ok(Some(unit)) if unit.tenant_id == tenant => unit,
        Ok(_) => return secure_access_unit_not_found(),
        Err(err) => return storage_error_response(err),
    };
    let members = match store
        .list_secure_access_members_for_unit(
            tenant,
            id,
            Page {
                limit: 500,
                offset: 0,
            },
        )
        .await
    {
        Ok(items) => items,
        Err(err) => return storage_error_response(err),
    };
    let member_items: Vec<SecureAccessMemberHttpItem> =
        members.iter().map(secure_access_member_item).collect();
    (
        StatusCode::OK,
        Json(SecureAccessUnitDetailHttpEnvelope {
            status: "ok",
            data: SecureAccessUnitDetailHttpView {
                unit: secure_access_unit_item(&unit, member_items.len()),
                members: member_items,
            },
        }),
    )
        .into_response()
}

#[utoipa::path(
    get,
    path = "/api/secure-access-units/{id}/effective-ips",
    tag = "secure-access",
    summary = "安全访问单元生效 IP 集合",
    description = "空集合语义固定为 deny（fail-closed）。`mode=live` 可在 pinned 单元上预览实时解析；损坏的 pinned 快照返回 500，不静默回落实时。",
    params(
        ("id" = Uuid, Path, description = "安全访问单元 ID"),
        ("tenant" = Option<String>, Query, description = "多客户部署：选择客户库"),
        ("mode" = Option<String>, Query, description = "pinned | live；不传按单元 eval_mode"),
    ),
    responses(
        (status = 200, description = "生效 IP 集合", body = SecureAccessEffectiveIpsHttpEnvelope),
        (status = 400, description = "mode 非法，或对 tracking 单元请求 pinned"),
        (status = 404, description = "安全访问单元不存在或不在该客户"),
        (status = 500, description = "pinned 快照无法解析"),
    )
)]
async fn get_secure_access_unit_effective_ips(
    State(state): State<HttpAppState>,
    AxumPath(id): AxumPath<Uuid>,
    Query(query): Query<SecureAccessEffectiveIpsQuery>,
) -> Response {
    let requested_mode = match query
        .mode
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        None => None,
        Some("pinned") => Some("pinned"),
        Some("live") => Some("live"),
        Some(_) => return bad_request("invalid_mode", "mode must be pinned|live"),
    };
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };
    let Some(tenant) = resolve_tenant_id(&resolved, query.tenant.as_deref()) else {
        return tenant_required_response();
    };
    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            secure_access_effective_ips_response(store.clone(), tenant, id, requested_mode).await
        }
        TopologyMonolith::PostgresMock(store) => {
            secure_access_effective_ips_response(store.clone(), tenant, id, requested_mode).await
        }
        TopologyMonolith::PostgresLive(store) => {
            secure_access_effective_ips_response(store.clone(), tenant, id, requested_mode).await
        }
    }
}

async fn secure_access_effective_ips_response<S>(
    store: S,
    tenant: TenantId,
    id: Uuid,
    requested_mode: Option<&str>,
) -> Response
where
    S: Clone + AsyncCatalogStore + AsyncRuntimeStore,
{
    let unit = match store.get_secure_access_unit(id).await {
        Ok(Some(unit)) if unit.tenant_id == tenant => unit,
        Ok(_) => return secure_access_unit_not_found(),
        Err(err) => return storage_error_response(err),
    };

    // `mode=live` 显式绕过快照，供 pinned 单元预览实时差异；其余按单元 `eval_mode`。
    let serve_live = match requested_mode {
        Some("live") => true,
        Some("pinned") => {
            if unit.eval_mode != SecureAccessEvalMode::Pinned {
                return bad_request(
                    "mode_not_supported",
                    "tracking units have no pinned snapshot",
                );
            }
            false
        }
        _ => unit.eval_mode != SecureAccessEvalMode::Pinned,
    };

    if unit.state == SecureAccessUnitState::Retired {
        let mode = if unit.eval_mode == SecureAccessEvalMode::Pinned {
            "pinned"
        } else {
            "live"
        };
        return secure_access_effective_ips_http(&unit, Vec::new(), chrono::Utc::now(), mode);
    }

    if !serve_live {
        if let Some(snapshot) = unit.pinned_snapshot.as_ref() {
            return match serde_json::from_value::<Vec<EffectiveSecureAccessIp>>(snapshot.clone()) {
                Ok(entries) => secure_access_effective_ips_http(
                    &unit,
                    entries,
                    // 快照的 `resolvedAt` 是**确认那一刻**，不是每次 GET 的时间。
                    unit.pinned_at.unwrap_or_else(chrono::Utc::now),
                    "pinned",
                ),
                Err(err) => (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({
                        "status": "error",
                        "code": "secure_access_snapshot_invalid",
                        "message": err.to_string(),
                    })),
                )
                    .into_response(),
            };
        }
    }

    let entries = match collect_effective_ips(&store, &unit).await {
        Ok(entries) => entries,
        Err(err) => return storage_error_response(err),
    };
    secure_access_effective_ips_http(&unit, entries, chrono::Utc::now(), "live")
}

/// 全量导出：下游策略同步只需一次请求。
///
/// 每个单元按自己的口径给集合：pinned 给已确认快照，tracking 给实时解析；
/// 退役单元导出空集合（fail-closed）。`?mode=live` 强制全部实时预览，
/// 用于上线前比对快照与现状。
#[utoipa::path(
    get,
    path = "/api/secure-access-units/export",
    tag = "secure-access",
    summary = "导出全部安全访问单元",
    description = "下游（防火墙 / 网关白名单 / 云安全组）的一次性拉取入口：按名称排序返回 `{ id, name, state, addrs }`。\n\n- `id` 是稳定标识（改名不变），`name` 仅用于展示；\n- `addrs` 是已去重、排序后的 IP / CIDR 字面值；pinned 单元给已确认快照，tracking 单元给实时解析；\n- 退役单元 `state=retired` 且 `addrs` 为空（空集合 = 拒绝全部，fail-closed）；\n- `?mode=live` 可强制全部按实时解析预览；损坏的 pinned 快照返回 500，不静默回落。",
    params(
        ("tenant" = Option<String>, Query, description = "多客户部署：选择客户库"),
        ("mode" = Option<String>, Query, description = "只接受 live：强制实时解析；不传按每个单元的 evalMode"),
    ),
    responses(
        (status = 200, description = "全部单元的生效地址集合", body = SecureAccessUnitExportHttpEnvelope),
        (status = 400, description = "mode 非法"),
        (status = 500, description = "pinned 快照无法解析"),
    )
)]
async fn export_secure_access_units(
    State(state): State<HttpAppState>,
    Query(query): Query<SecureAccessEffectiveIpsQuery>,
) -> Response {
    let force_live = match query
        .mode
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        None => false,
        Some("live") => true,
        Some(_) => {
            return bad_request(
                "invalid_mode",
                "mode only accepts live; omit it to use each unit's evalMode",
            );
        }
    };
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };
    let Some(tenant) = resolve_tenant_id(&resolved, query.tenant.as_deref()) else {
        return tenant_required_response();
    };
    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            secure_access_units_export_response(store.clone(), tenant, force_live).await
        }
        TopologyMonolith::PostgresMock(store) => {
            secure_access_units_export_response(store.clone(), tenant, force_live).await
        }
        TopologyMonolith::PostgresLive(store) => {
            secure_access_units_export_response(store.clone(), tenant, force_live).await
        }
    }
}

async fn secure_access_units_export_response<S>(
    store: S,
    tenant: TenantId,
    force_live: bool,
) -> Response
where
    S: Clone + AsyncCatalogStore + AsyncRuntimeStore,
{
    // 一次拉齐：翻页直到空（与名称检查同一套写法），避免单元数超过一页时漏导。
    let mut units: Vec<SecureAccessUnit> = Vec::new();
    let mut offset = 0u32;
    loop {
        let batch = match store
            .list_secure_access_units(tenant, Page { limit: 500, offset })
            .await
        {
            Ok(batch) => batch,
            Err(err) => return storage_error_response(err),
        };
        if batch.is_empty() {
            break;
        }
        offset += batch.len() as u32;
        units.extend(batch);
    }
    units.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then(left.unit_id.cmp(&right.unit_id))
    });

    let mut items = Vec::with_capacity(units.len());
    for unit in &units {
        let addrs = match export_secure_access_addrs(&store, unit, force_live).await {
            Ok(addrs) => addrs,
            Err(response) => return response,
        };
        items.push(SecureAccessUnitExportItem {
            id: unit.unit_id,
            name: unit.name.clone(),
            state: unit.state.as_str().to_string(),
            addrs,
        });
    }

    (
        StatusCode::OK,
        Json(SecureAccessUnitExportHttpEnvelope {
            status: "ok",
            data: SecureAccessUnitExportHttpView { units: items },
        }),
    )
        .into_response()
}

/// 单个单元在导出里的口径：退役 → 空；pinned → 已确认快照；其余 → 实时解析。
async fn export_secure_access_addrs<S>(
    store: &S,
    unit: &SecureAccessUnit,
    force_live: bool,
) -> Result<Vec<String>, Response>
where
    S: AsyncCatalogStore + AsyncRuntimeStore,
{
    if unit.state == SecureAccessUnitState::Retired {
        return Ok(Vec::new());
    }
    if !force_live && unit.eval_mode == SecureAccessEvalMode::Pinned {
        if let Some(snapshot) = unit.pinned_snapshot.as_ref() {
            return match serde_json::from_value::<Vec<EffectiveSecureAccessIp>>(snapshot.clone()) {
                Ok(entries) => Ok(entries.into_iter().map(|entry| entry.addr).collect()),
                Err(err) => Err((
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({
                        "status": "error",
                        "code": "secure_access_snapshot_invalid",
                        "message": err.to_string(),
                    })),
                )
                    .into_response()),
            };
        }
    }
    let entries = collect_effective_ips(store, unit)
        .await
        .map_err(storage_error_response)?;
    Ok(entries.into_iter().map(|entry| entry.addr).collect())
}

#[utoipa::path(
    post,
    path = "/api/secure-access-units",
    tag = "secure-access",
    summary = "新建安全访问单元（手工）",
    params(("tenant" = Option<String>, Query, description = "多客户部署：选择客户库")),
    request_body = CreateSecureAccessUnitRequest,
    responses(
        (status = 200, description = "已创建", body = SecureAccessUnitHttpEnvelope),
        (status = 401, description = "缺少 X-Actor"),
        (status = 409, description = "code 在租户内同源冲突"),
    )
)]
async fn create_secure_access_unit(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    Query(query): Query<TenantQuery>,
    Json(request): Json<CreateSecureAccessUnitRequest>,
) -> Response {
    let _actor = match require_actor(&headers) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let (app, tenant) = match resolve_write_target(&state, query.tenant.as_deref()) {
        Ok(target) => target,
        Err(response) => return response,
    };
    let name = request.name.trim().to_string();
    if name.is_empty() {
        return bad_request("invalid_name", "name must not be empty");
    }
    let eval_mode = match request.eval_mode.as_deref() {
        None => SecureAccessEvalMode::Pinned,
        Some(value) => match value.trim().parse::<SecureAccessEvalMode>() {
            Ok(mode) => mode,
            Err(_) => return bad_request("invalid_eval_mode", "unknown eval mode"),
        },
    };
    let now = chrono::Utc::now();
    let unit = SecureAccessUnit {
        unit_id: Uuid::new_v4(),
        tenant_id: tenant,
        name,
        purpose: request
            .purpose
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty()),
        source_system: request
            .source_system
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty()),
        code: request
            .code
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty()),
        origin: SecureAccessUnitOrigin::Manual,
        source_business_unit_id: None,
        system_id: request.system_id,
        eval_mode,
        state: SecureAccessUnitState::Active,
        pinned_snapshot: None,
        pinned_at: None,
        created_at: now,
        updated_at: now,
    };
    match &app {
        TopologyMonolith::Memory(store) => {
            secure_access_unit_create_response(store.clone(), unit).await
        }
        TopologyMonolith::PostgresMock(store) => {
            secure_access_unit_create_response(store.clone(), unit).await
        }
        TopologyMonolith::PostgresLive(store) => {
            secure_access_unit_create_response(store.clone(), unit).await
        }
    }
}

/// 单元挂的系统必须是本租户的**生效**系统。
async fn ensure_secure_access_system_link<S>(
    store: &S,
    unit: &SecureAccessUnit,
) -> Result<(), Response>
where
    S: Clone + AsyncCatalogStore,
{
    let Some(system_id) = unit.system_id else {
        return Ok(());
    };
    match store.get_secure_access_system(system_id).await {
        Ok(Some(system)) if system.tenant_id == unit.tenant_id && system.is_active() => Ok(()),
        Ok(_) => Err(bad_request(
            "invalid_system",
            "unknown or retired secure access system",
        )),
        Err(err) => Err(storage_error_response(err)),
    }
}

async fn secure_access_unit_create_response<S>(store: S, unit: SecureAccessUnit) -> Response
where
    S: Clone + AsyncCatalogStore,
{
    if let Err(response) = ensure_secure_access_system_link(&store, &unit).await {
        return response;
    }
    match store.upsert_secure_access_unit(&unit).await {
        Ok(()) => {}
        Err(err) if atlas_storage::is_conflict(&err) => {
            return conflict("secure_access_unit_conflict", err.to_string());
        }
        Err(err) => return storage_error_response(err),
    }
    (
        StatusCode::OK,
        Json(SecureAccessUnitHttpEnvelope {
            status: "ok",
            data: secure_access_unit_item(&unit, 0),
        }),
    )
        .into_response()
}

#[utoipa::path(
    patch,
    path = "/api/secure-access-units/{id}",
    tag = "secure-access",
    summary = "编辑安全访问单元",
    params(
        ("id" = Uuid, Path, description = "安全访问单元 ID"),
        ("tenant" = Option<String>, Query, description = "多客户部署：选择客户库"),
    ),
    request_body = UpdateSecureAccessUnitRequest,
    responses(
        (status = 200, description = "已更新", body = SecureAccessUnitHttpEnvelope),
        (status = 404, description = "安全访问单元不存在或不在该客户"),
    )
)]
async fn update_secure_access_unit(
    State(state): State<HttpAppState>,
    AxumPath(id): AxumPath<Uuid>,
    headers: HeaderMap,
    Query(query): Query<TenantQuery>,
    Json(request): Json<UpdateSecureAccessUnitRequest>,
) -> Response {
    let _actor = match require_actor(&headers) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let (app, tenant) = match resolve_write_target(&state, query.tenant.as_deref()) {
        Ok(target) => target,
        Err(response) => return response,
    };
    let name = request.name.map(|value| value.trim().to_string());
    if name.as_deref() == Some("") {
        return bad_request("invalid_name", "name must not be empty");
    }
    let eval_mode = match request.eval_mode.as_deref() {
        None => None,
        Some(value) => match value.trim().parse::<SecureAccessEvalMode>() {
            Ok(mode) => Some(mode),
            Err(_) => return bad_request("invalid_eval_mode", "unknown eval mode"),
        },
    };
    match &app {
        TopologyMonolith::Memory(store) => {
            secure_access_unit_update_response(
                store.clone(),
                tenant,
                id,
                name,
                request.purpose,
                eval_mode,
                request.system_id,
            )
            .await
        }
        TopologyMonolith::PostgresMock(store) => {
            secure_access_unit_update_response(
                store.clone(),
                tenant,
                id,
                name,
                request.purpose,
                eval_mode,
                request.system_id,
            )
            .await
        }
        TopologyMonolith::PostgresLive(store) => {
            secure_access_unit_update_response(
                store.clone(),
                tenant,
                id,
                name,
                request.purpose,
                eval_mode,
                request.system_id,
            )
            .await
        }
    }
}

async fn secure_access_unit_update_response<S>(
    store: S,
    tenant: TenantId,
    id: Uuid,
    name: Option<String>,
    purpose: Option<String>,
    eval_mode: Option<SecureAccessEvalMode>,
    system_id: Option<Option<Uuid>>,
) -> Response
where
    S: Clone + AsyncCatalogStore,
{
    let mut unit = match store.get_secure_access_unit(id).await {
        Ok(Some(unit)) if unit.tenant_id == tenant => unit,
        Ok(_) => return secure_access_unit_not_found(),
        Err(err) => return storage_error_response(err),
    };
    if let Some(name) = name {
        unit.name = name;
    }
    if let Some(purpose) = purpose {
        unit.purpose = Some(purpose.trim().to_string()).filter(|value| !value.is_empty());
    }
    if let Some(eval_mode) = eval_mode {
        unit.eval_mode = eval_mode;
    }
    if let Some(system_id) = system_id {
        unit.system_id = system_id;
    }
    unit.updated_at = chrono::Utc::now();
    if let Err(response) = ensure_secure_access_system_link(&store, &unit).await {
        return response;
    }
    match store.upsert_secure_access_unit(&unit).await {
        Ok(()) => {}
        Err(err) if atlas_storage::is_conflict(&err) => {
            return conflict("secure_access_unit_conflict", err.to_string());
        }
        Err(err) => return storage_error_response(err),
    }
    let count = match store
        .list_secure_access_members_for_unit(
            tenant,
            id,
            Page {
                limit: 500,
                offset: 0,
            },
        )
        .await
    {
        Ok(members) => members.len(),
        Err(err) => return storage_error_response(err),
    };
    (
        StatusCode::OK,
        Json(SecureAccessUnitHttpEnvelope {
            status: "ok",
            data: secure_access_unit_item(&unit, count),
        }),
    )
        .into_response()
}

#[utoipa::path(
    post,
    path = "/api/secure-access-units/{id}/retire",
    tag = "secure-access",
    summary = "退役安全访问单元",
    description = "退役后导出空集合（fail-closed）。",
    params(
        ("id" = Uuid, Path, description = "安全访问单元 ID"),
        ("tenant" = Option<String>, Query, description = "多客户部署：选择客户库"),
    ),
    responses(
        (status = 200, description = "已退役", body = WriteAckHttpEnvelope),
        (status = 404, description = "安全访问单元不存在或不在该客户"),
    )
)]
async fn retire_secure_access_unit(
    State(state): State<HttpAppState>,
    AxumPath(id): AxumPath<Uuid>,
    headers: HeaderMap,
    Query(query): Query<TenantQuery>,
) -> Response {
    let _actor = match require_actor(&headers) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let (app, tenant) = match resolve_write_target(&state, query.tenant.as_deref()) {
        Ok(target) => target,
        Err(response) => return response,
    };
    match &app {
        TopologyMonolith::Memory(store) => {
            secure_access_unit_retire_response(store.clone(), tenant, id).await
        }
        TopologyMonolith::PostgresMock(store) => {
            secure_access_unit_retire_response(store.clone(), tenant, id).await
        }
        TopologyMonolith::PostgresLive(store) => {
            secure_access_unit_retire_response(store.clone(), tenant, id).await
        }
    }
}

async fn secure_access_unit_retire_response<S>(store: S, tenant: TenantId, id: Uuid) -> Response
where
    S: Clone + AsyncCatalogStore,
{
    let mut unit = match store.get_secure_access_unit(id).await {
        Ok(Some(unit)) if unit.tenant_id == tenant => unit,
        Ok(_) => return secure_access_unit_not_found(),
        Err(err) => return storage_error_response(err),
    };
    unit.state = SecureAccessUnitState::Retired;
    unit.updated_at = chrono::Utc::now();
    if let Err(err) = store.upsert_secure_access_unit(&unit).await {
        return storage_error_response(err);
    }
    (
        StatusCode::OK,
        Json(WriteAckHttpEnvelope {
            status: "ok",
            data: WriteAckHttpView {
                id: unit.unit_id,
                retired: true,
            },
        }),
    )
        .into_response()
}

#[utoipa::path(
    post,
    path = "/api/secure-access-units/{id}/pin",
    tag = "secure-access",
    summary = "确认并固化 pinned 快照",
    description = "只对 `eval_mode = pinned` 的生效单元有效；重复调用会用当前解析结果替换快照。",
    params(
        ("id" = Uuid, Path, description = "安全访问单元 ID"),
        ("tenant" = Option<String>, Query, description = "多客户部署：选择客户库"),
    ),
    responses(
        (status = 200, description = "已固化的生效集合", body = SecureAccessEffectiveIpsHttpEnvelope),
        (status = 404, description = "安全访问单元不存在或不在该客户"),
        (status = 409, description = "单元已退役或不是 pinned 模式"),
    )
)]
async fn pin_secure_access_unit(
    State(state): State<HttpAppState>,
    AxumPath(id): AxumPath<Uuid>,
    headers: HeaderMap,
    Query(query): Query<TenantQuery>,
) -> Response {
    let _actor = match require_actor(&headers) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let (app, tenant) = match resolve_write_target(&state, query.tenant.as_deref()) {
        Ok(target) => target,
        Err(response) => return response,
    };
    match &app {
        TopologyMonolith::Memory(store) => {
            pin_secure_access_unit_response(store.clone(), tenant, id).await
        }
        TopologyMonolith::PostgresMock(store) => {
            pin_secure_access_unit_response(store.clone(), tenant, id).await
        }
        TopologyMonolith::PostgresLive(store) => {
            pin_secure_access_unit_response(store.clone(), tenant, id).await
        }
    }
}

async fn pin_secure_access_unit_response<S>(store: S, tenant: TenantId, id: Uuid) -> Response
where
    S: Clone + AsyncCatalogStore + AsyncRuntimeStore,
{
    let mut unit = match store.get_secure_access_unit(id).await {
        Ok(Some(unit)) if unit.tenant_id == tenant => unit,
        Ok(_) => return secure_access_unit_not_found(),
        Err(err) => return storage_error_response(err),
    };
    if unit.state != SecureAccessUnitState::Active {
        return conflict("secure_access_unit_retired", "unit is retired");
    }
    if unit.eval_mode != SecureAccessEvalMode::Pinned {
        return conflict(
            "secure_access_unit_not_pinned",
            "only pinned units keep a confirmed snapshot",
        );
    }
    let entries = match collect_effective_ips(&store, &unit).await {
        Ok(entries) => entries,
        Err(err) => return storage_error_response(err),
    };
    let snapshot = match serde_json::to_value(&entries) {
        Ok(snapshot) => snapshot,
        Err(err) => {
            return json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string());
        }
    };
    let now = chrono::Utc::now();
    unit.pinned_snapshot = Some(snapshot);
    unit.pinned_at = Some(now);
    unit.updated_at = now;
    if let Err(err) = store.upsert_secure_access_unit(&unit).await {
        return storage_error_response(err);
    }
    secure_access_effective_ips_http(&unit, entries, now, "pinned")
}

fn secure_access_effective_ips_http(
    unit: &SecureAccessUnit,
    entries: Vec<EffectiveSecureAccessIp>,
    resolved_at: chrono::DateTime<chrono::Utc>,
    mode: &str,
) -> Response {
    let entries: Vec<EffectiveSecureAccessIpHttpItem> = entries
        .into_iter()
        .map(effective_secure_access_ip_item)
        .collect();
    (
        StatusCode::OK,
        Json(SecureAccessEffectiveIpsHttpEnvelope {
            status: "ok",
            data: SecureAccessEffectiveIpsHttpView {
                unit_id: unit.unit_id,
                mode: mode.to_string(),
                resolved_at: resolved_at.to_rfc3339(),
                empty_means: "deny",
                entries,
            },
        }),
    )
        .into_response()
}

fn effective_secure_access_ip_item(
    entry: EffectiveSecureAccessIp,
) -> EffectiveSecureAccessIpHttpItem {
    EffectiveSecureAccessIpHttpItem {
        addr: entry.addr,
        family: entry.family.as_str().to_string(),
        address_class: entry.address_class.as_str().to_string(),
        host_id: entry.host_id,
        origin: entry.origin.as_str().to_string(),
    }
}

#[utoipa::path(
    post,
    path = "/api/secure-access-units/import-from-business-unit",
    tag = "secure-access",
    summary = "从业务单元导入主机成员",
    description = "快照语义：只生成缺失成员，不删除已剔除/已有成员。",
    params(("tenant" = Option<String>, Query, description = "多客户部署：选择客户库")),
    request_body = ImportSecureAccessUnitRequest,
    responses(
        (status = 200, description = "导入结果", body = SecureAccessImportHttpEnvelope),
        (status = 404, description = "单元或业务单元不存在"),
    )
)]
async fn import_secure_access_unit_from_business_unit(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    Query(query): Query<TenantQuery>,
    Json(request): Json<ImportSecureAccessUnitRequest>,
) -> Response {
    let _actor = match require_actor(&headers) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let (app, tenant) = match resolve_write_target(&state, query.tenant.as_deref()) {
        Ok(target) => target,
        Err(response) => return response,
    };
    let address_classes =
        match parse_secure_access_address_classes(request.address_classes.as_ref()) {
            Ok(classes) => classes,
            Err(response) => return response,
        };
    match &app {
        TopologyMonolith::Memory(store) => {
            import_secure_access_from_bu_response(store.clone(), tenant, request, address_classes)
                .await
        }
        TopologyMonolith::PostgresMock(store) => {
            import_secure_access_from_bu_response(store.clone(), tenant, request, address_classes)
                .await
        }
        TopologyMonolith::PostgresLive(store) => {
            import_secure_access_from_bu_response(store.clone(), tenant, request, address_classes)
                .await
        }
    }
}

async fn import_secure_access_from_bu_response<S>(
    store: S,
    tenant: TenantId,
    request: ImportSecureAccessUnitRequest,
    address_classes: Vec<SecureAccessAddressClass>,
) -> Response
where
    S: Clone + AsyncCatalogStore,
{
    let unit = match store.get_secure_access_unit(request.unit_id).await {
        Ok(Some(unit)) if unit.tenant_id == tenant => unit,
        Ok(_) => return secure_access_unit_not_found(),
        Err(err) => return storage_error_response(err),
    };
    if unit.state != SecureAccessUnitState::Active {
        return conflict("secure_access_unit_retired", "unit is retired");
    }
    let business_unit = match store.get_business_unit(request.business_unit_id).await {
        Ok(Some(business_unit)) if business_unit.tenant_id == tenant => business_unit,
        Ok(_) => return business_unit_not_found(),
        Err(err) => return storage_error_response(err),
    };
    if business_unit.state != BusinessUnitState::Active {
        return conflict("business_unit_retired", "business unit is retired");
    }
    let memberships = match store
        .list_active_business_memberships_for_unit(
            tenant,
            business_unit.business_unit_id,
            Page {
                limit: 500,
                offset: 0,
            },
        )
        .await
    {
        Ok(items) => items,
        Err(err) => return storage_error_response(err),
    };
    let existing = match store
        .list_secure_access_members_for_unit(
            tenant,
            unit.unit_id,
            Page {
                limit: 500,
                offset: 0,
            },
        )
        .await
    {
        Ok(items) => items,
        Err(err) => return storage_error_response(err),
    };
    let mut imported = 0usize;
    let mut skipped = 0usize;
    let now = chrono::Utc::now();
    for membership in memberships {
        if membership.target_kind != BusinessTargetKind::Host {
            continue;
        }
        let host_id = membership.target_id;
        let already = existing.iter().any(|member| {
            member.target_kind == SecureAccessTargetKind::Host
                && member.host_id == Some(host_id)
                && member.iface_name == request.iface_name
                && member.segment_id == request.segment_id
        });
        if already {
            skipped += 1;
            continue;
        }
        let member = SecureAccessMember {
            member_id: Uuid::new_v4(),
            tenant_id: tenant,
            unit_id: unit.unit_id,
            target_kind: SecureAccessTargetKind::Host,
            host_id: Some(host_id),
            addr: None,
            address_family: None,
            address_classes: address_classes.clone(),
            iface_name: request.iface_name.clone(),
            segment_id: request.segment_id,
            source: SecureAccessMemberSource::Imported,
            source_business_unit_id: Some(business_unit.business_unit_id),
            state: SecureAccessMemberState::Active,
            validity: ValidityWindow {
                valid_from: now,
                valid_to: None,
            },
            created_at: now,
            updated_at: now,
        };
        match store.upsert_secure_access_member(&member).await {
            Ok(()) => imported += 1,
            Err(err) => return storage_error_response(err),
        }
    }
    (
        StatusCode::OK,
        Json(SecureAccessImportHttpEnvelope {
            status: "ok",
            data: SecureAccessImportHttpView { imported, skipped },
        }),
    )
        .into_response()
}

#[utoipa::path(
    put,
    path = "/api/secure-access-members",
    tag = "secure-access",
    summary = "新增或更新安全访问成员（手工）",
    params(("tenant" = Option<String>, Query, description = "多客户部署：选择客户库")),
    request_body = UpsertSecureAccessMemberRequest,
    responses(
        (status = 200, description = "已保存", body = SecureAccessMemberHttpEnvelope),
        (status = 400, description = "目标 / 地址不合法"),
        (status = 404, description = "单元或主机不存在"),
    )
)]
async fn upsert_secure_access_member(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    Query(query): Query<TenantQuery>,
    Json(request): Json<UpsertSecureAccessMemberRequest>,
) -> Response {
    let _actor = match require_actor(&headers) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let (app, tenant) = match resolve_write_target(&state, query.tenant.as_deref()) {
        Ok(target) => target,
        Err(response) => return response,
    };
    let target_kind = match request.target_kind.trim().parse::<SecureAccessTargetKind>() {
        Ok(kind) => kind,
        Err(_) => return bad_request("invalid_target_kind", "unknown target kind"),
    };
    let address_classes =
        match parse_secure_access_address_classes(request.address_classes.as_ref()) {
            Ok(classes) => classes,
            Err(response) => return response,
        };
    let state_value = match request.state.as_deref() {
        None => SecureAccessMemberState::Active,
        Some(value) => match value.trim().parse::<SecureAccessMemberState>() {
            Ok(state) => state,
            Err(_) => return bad_request("invalid_state", "unknown member state"),
        },
    };
    let mut addr = request
        .addr
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let mut host_id = request.host_id;
    let address_family = match target_kind {
        SecureAccessTargetKind::Host => {
            if host_id.is_none() {
                return bad_request("invalid_target", "host target requires hostId");
            }
            if addr.is_some() {
                return bad_request("invalid_target", "host target must not carry addr");
            }
            None
        }
        SecureAccessTargetKind::Ip | SecureAccessTargetKind::Cidr => {
            if host_id.is_some() {
                return bad_request("invalid_target", "literal target must not carry hostId");
            }
            let Some(value) = addr.as_deref() else {
                return bad_request("invalid_target", "literal target requires addr");
            };
            let Some(family) = secure_access_ip_family(value) else {
                return bad_request("invalid_addr", "addr is not a valid IP or CIDR");
            };
            if target_kind == SecureAccessTargetKind::Cidr && !value.contains('/') {
                return bad_request("invalid_addr", "cidr target requires a prefix");
            }
            addr = Some(value.to_string());
            host_id = None;
            Some(family)
        }
    };
    match &app {
        TopologyMonolith::Memory(store) => {
            upsert_secure_access_member_response(
                store.clone(),
                tenant,
                request.unit_id,
                target_kind,
                host_id,
                addr,
                address_family,
                address_classes,
                request.iface_name,
                request.segment_id,
                state_value,
            )
            .await
        }
        TopologyMonolith::PostgresMock(store) => {
            upsert_secure_access_member_response(
                store.clone(),
                tenant,
                request.unit_id,
                target_kind,
                host_id,
                addr,
                address_family,
                address_classes,
                request.iface_name,
                request.segment_id,
                state_value,
            )
            .await
        }
        TopologyMonolith::PostgresLive(store) => {
            upsert_secure_access_member_response(
                store.clone(),
                tenant,
                request.unit_id,
                target_kind,
                host_id,
                addr,
                address_family,
                address_classes,
                request.iface_name,
                request.segment_id,
                state_value,
            )
            .await
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn upsert_secure_access_member_response<S>(
    store: S,
    tenant: TenantId,
    unit_id: Uuid,
    target_kind: SecureAccessTargetKind,
    host_id: Option<Uuid>,
    addr: Option<String>,
    address_family: Option<SecureAccessAddressFamily>,
    address_classes: Vec<SecureAccessAddressClass>,
    iface_name: Option<String>,
    segment_id: Option<Uuid>,
    state: SecureAccessMemberState,
) -> Response
where
    S: Clone + AsyncCatalogStore,
{
    let unit = match store.get_secure_access_unit(unit_id).await {
        Ok(Some(unit)) if unit.tenant_id == tenant => unit,
        Ok(_) => return secure_access_unit_not_found(),
        Err(err) => return storage_error_response(err),
    };
    if unit.state != SecureAccessUnitState::Active {
        return conflict("secure_access_unit_retired", "unit is retired");
    }
    if let Some(host_id) = host_id {
        match store.get_host(host_id).await {
            Ok(Some(host)) if host.tenant_id == tenant => {}
            Ok(_) => return bad_request("unknown_host", "host not found in this tenant"),
            Err(err) => return storage_error_response(err),
        }
    }
    let existing = match store
        .list_secure_access_members_for_unit(
            tenant,
            unit_id,
            Page {
                limit: 500,
                offset: 0,
            },
        )
        .await
    {
        Ok(items) => items,
        Err(err) => return storage_error_response(err),
    };
    let duplicate = existing.iter().find(|member| {
        member.target_kind == target_kind
            && member.host_id == host_id
            && member.addr == addr
            && member.iface_name == iface_name
            && member.segment_id == segment_id
    });
    let now = chrono::Utc::now();
    let member = SecureAccessMember {
        member_id: duplicate
            .map(|item| item.member_id)
            .unwrap_or_else(Uuid::new_v4),
        tenant_id: tenant,
        unit_id,
        target_kind,
        host_id,
        addr,
        address_family,
        address_classes,
        iface_name,
        segment_id,
        source: SecureAccessMemberSource::Manual,
        source_business_unit_id: None,
        state,
        validity: ValidityWindow {
            valid_from: duplicate
                .map(|item| item.validity.valid_from)
                .unwrap_or(now),
            valid_to: None,
        },
        created_at: duplicate.map(|item| item.created_at).unwrap_or(now),
        updated_at: now,
    };
    match store.upsert_secure_access_member(&member).await {
        Ok(()) => {}
        Err(err) if atlas_storage::is_conflict(&err) => {
            return conflict("secure_access_member_conflict", err.to_string());
        }
        Err(err) => return storage_error_response(err),
    }
    (
        StatusCode::OK,
        Json(SecureAccessMemberHttpEnvelope {
            status: "ok",
            data: secure_access_member_item(&member),
        }),
    )
        .into_response()
}

#[utoipa::path(
    delete,
    path = "/api/secure-access-members/{id}",
    tag = "secure-access",
    summary = "关闭安全访问成员",
    params(
        ("id" = Uuid, Path, description = "成员 ID"),
        ("tenant" = Option<String>, Query, description = "多客户部署：选择客户库"),
    ),
    responses(
        (status = 200, description = "已关闭", body = SecureAccessMemberAckHttpEnvelope),
        (status = 404, description = "成员不存在或不在该客户"),
    )
)]
async fn close_secure_access_member(
    State(state): State<HttpAppState>,
    AxumPath(id): AxumPath<Uuid>,
    headers: HeaderMap,
    Query(query): Query<TenantQuery>,
) -> Response {
    let _actor = match require_actor(&headers) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let (app, tenant) = match resolve_write_target(&state, query.tenant.as_deref()) {
        Ok(target) => target,
        Err(response) => return response,
    };
    match &app {
        TopologyMonolith::Memory(store) => {
            close_secure_access_member_response(store.clone(), tenant, id).await
        }
        TopologyMonolith::PostgresMock(store) => {
            close_secure_access_member_response(store.clone(), tenant, id).await
        }
        TopologyMonolith::PostgresLive(store) => {
            close_secure_access_member_response(store.clone(), tenant, id).await
        }
    }
}

async fn close_secure_access_member_response<S>(store: S, tenant: TenantId, id: Uuid) -> Response
where
    S: Clone + AsyncCatalogStore,
{
    let mut member = match store.get_secure_access_member(id).await {
        Ok(Some(member)) if member.tenant_id == tenant => member,
        Ok(_) => return secure_access_member_not_found(),
        Err(err) => return storage_error_response(err),
    };
    let now = chrono::Utc::now();
    member.validity.valid_to = Some(now);
    member.updated_at = now;
    if let Err(err) = store.upsert_secure_access_member(&member).await {
        return storage_error_response(err);
    }
    (
        StatusCode::OK,
        Json(SecureAccessMemberAckHttpEnvelope {
            status: "ok",
            data: SecureAccessMemberAckHttpView { id, closed: true },
        }),
    )
        .into_response()
}

#[utoipa::path(
    post,
    path = "/api/secure-access-members/{id}/exclude",
    tag = "secure-access",
    summary = "从导入中剔除成员",
    description = "保留行（state = excluded），抑制重新导入时复活。",
    params(
        ("id" = Uuid, Path, description = "成员 ID"),
        ("tenant" = Option<String>, Query, description = "多客户部署：选择客户库"),
    ),
    responses(
        (status = 200, description = "已剔除", body = SecureAccessMemberHttpEnvelope),
        (status = 404, description = "成员不存在或不在该客户"),
    )
)]
async fn exclude_secure_access_member(
    State(state): State<HttpAppState>,
    AxumPath(id): AxumPath<Uuid>,
    headers: HeaderMap,
    Query(query): Query<TenantQuery>,
) -> Response {
    let _actor = match require_actor(&headers) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let (app, tenant) = match resolve_write_target(&state, query.tenant.as_deref()) {
        Ok(target) => target,
        Err(response) => return response,
    };
    match &app {
        TopologyMonolith::Memory(store) => {
            exclude_secure_access_member_response(store.clone(), tenant, id).await
        }
        TopologyMonolith::PostgresMock(store) => {
            exclude_secure_access_member_response(store.clone(), tenant, id).await
        }
        TopologyMonolith::PostgresLive(store) => {
            exclude_secure_access_member_response(store.clone(), tenant, id).await
        }
    }
}

async fn exclude_secure_access_member_response<S>(store: S, tenant: TenantId, id: Uuid) -> Response
where
    S: Clone + AsyncCatalogStore,
{
    let mut member = match store.get_secure_access_member(id).await {
        Ok(Some(member)) if member.tenant_id == tenant => member,
        Ok(_) => return secure_access_member_not_found(),
        Err(err) => return storage_error_response(err),
    };
    member.state = SecureAccessMemberState::Excluded;
    member.updated_at = chrono::Utc::now();
    if let Err(err) = store.upsert_secure_access_member(&member).await {
        return storage_error_response(err);
    }
    (
        StatusCode::OK,
        Json(SecureAccessMemberHttpEnvelope {
            status: "ok",
            data: secure_access_member_item(&member),
        }),
    )
        .into_response()
}

pub(crate) fn build_http_router(state: HttpAppState) -> Router {
    let token = state.token.clone();
    let openapi = openapi_spec();

    // 读接口全部走 `routes!`：路径只有一份源（handler 上的 `#[utoipa::path]`），
    // Router 与 spec 不会各写一份。一个 `.routes()` 只对应**一条路径**
    // （utoipa-axum 把同一路径上的多个方法合成一个 MethodRouter），所以逐个写。
    let (protected, _documented) = documented_routes().split_for_parts();
    // 非 OpenAPI 的只读端点（看板用的聚合值）：走同一道令牌，并进上面的 protected。
    let protected = protected.route(
        "/internal/atlas/stats",
        get(crate::ingest_http::ingest_stats),
    );
    // 没有 token 的 router 只在单元测试里出现；`serve` 入口拿不到 `WIST_ATLAS_TOKEN` 会直接失败。
    let protected = match token {
        Some(expected) => protected.layer(axum::middleware::from_fn(
            move |request: axum::extract::Request, next: axum::middleware::Next| {
                let expected = expected.clone();
                async move {
                    if authorized(request.headers(), &expected) {
                        next.run(request).await
                    } else {
                        unauthorized()
                    }
                }
            },
        )),
        None => protected,
    };

    // 刻意**不**要求令牌的几条：
    //   /healthz            容器与 BFF 的探活；带上令牌就没法用 busybox wget 了；
    //   /internal/atlas     数据面写入入口（已在栈里只绑环回；它的鉴权是数据面的事）；
    //   /api/openapi.json   接口形状，不含数据；浏览器拿它校验页面；
    //   /api/docs           自包含阅读页（浏览器打开时没法塞 Authorization 头）。
    let public = Router::new()
        .route("/healthz", get(healthz))
        // body 上限单独放宽（axum 默认 2 MB，放不下 0.9 MB 的快照加上多进程主机）。
        .route(
            "/internal/atlas",
            post(ingest_atlas).layer(DefaultBodyLimit::max(MAX_INGEST_BODY_BYTES)),
        )
        .route(
            "/api/openapi.json",
            get(move || {
                let openapi = openapi.clone();
                async move { Json(openapi) }
            }),
        )
        .route("/api/docs", get(openapi_docs));

    public.merge(protected).with_state(state)
}

/// `Authorization: Bearer <token>` 校验。
///
/// 常数时间比较：token 是部署方给的随机串，但“比较耗时随前缀相同字节数增长”这种
/// 便宜事没理由留着。
fn authorized(headers: &axum::http::HeaderMap, expected: &str) -> bool {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim)
        .is_some_and(|found| constant_time_eq(found.as_bytes(), expected.as_bytes()))
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    left.iter()
        .zip(right)
        .fold(0u8, |acc, (a, b)| acc | (a ^ b))
        == 0
}

fn unauthorized() -> Response {
    let mut response = json_error(
        StatusCode::UNAUTHORIZED,
        "missing or invalid bearer token".to_string(),
    );
    response.headers_mut().insert(
        axum::http::header::WWW_AUTHENTICATE,
        axum::http::HeaderValue::from_static("Bearer"),
    );
    response
}

/// `GET /api/docs` —— 一个不依赖外网的 spec 阅读页。
///
/// 为什么不引 Scalar / Swagger UI：它们从 CDN 拉脚本，计算区常常没有外网；
/// 这一页只需要 spec 本身，先把「接口清单可读」这件事做好。
async fn openapi_docs() -> impl IntoResponse {
    (
        [(axum::http::header::CONTENT_TYPE, "text/html; charset=utf-8")],
        DOCS_HTML,
    )
}

const DOCS_HTML: &str = include_str!("openapi_docs.html");

/// 所有**对外**读接口（带 `#[utoipa::path]` 标注）。
///
/// 只在一个地方列：Router 和 spec 都从这里来。新增接口时只加一行，两边同时生效。
fn documented_routes() -> OpenApiRouter<HttpAppState> {
    OpenApiRouter::new()
        .routes(routes!(get_hosts))
        .routes(routes!(get_business_units))
        .routes(routes!(get_business_unit))
        .routes(routes!(get_business_unit_topology))
        .routes(routes!(get_business_unit_memberships))
        .routes(routes!(get_business_memberships))
        .routes(routes!(create_business_unit))
        .routes(routes!(update_business_unit))
        .routes(routes!(retire_business_unit))
        .routes(routes!(upsert_business_membership))
        .routes(routes!(close_business_membership))
        .routes(routes!(get_secure_access_units, create_secure_access_unit))
        .routes(routes!(get_secure_access_unit, update_secure_access_unit))
        .routes(routes!(
            get_secure_access_systems,
            create_secure_access_system
        ))
        .routes(routes!(update_secure_access_system))
        .routes(routes!(retire_secure_access_system))
        .routes(routes!(export_ztna_asset_model))
        .routes(routes!(export_external_addresses))
        .routes(routes!(get_secure_access_unit_effective_ips))
        .routes(routes!(export_secure_access_units))
        .routes(routes!(retire_secure_access_unit))
        .routes(routes!(pin_secure_access_unit))
        .routes(routes!(import_secure_access_unit_from_business_unit))
        .routes(routes!(upsert_secure_access_member))
        .routes(routes!(close_secure_access_member))
        .routes(routes!(exclude_secure_access_member))
        .routes(routes!(retire_host))
        .routes(routes!(get_public_ips))
        .routes(routes!(get_network_domains))
        .routes(routes!(get_services))
        .routes(routes!(get_first_host_topology))
        .routes(routes!(get_host_topology))
        .routes(routes!(get_host_services))
        .routes(routes!(get_host_process_overview))
        .routes(routes!(get_host_process_groups_page))
        .routes(routes!(get_first_host_process_topology))
        .routes(routes!(get_host_process_topology))
        .routes(routes!(get_host_services_topology))
        .routes(routes!(get_network_topology))
        .routes(routes!(get_network_domain_topology))
        .routes(routes!(get_service_topology))
        .routes(routes!(get_host_software))
        .routes(routes!(get_exposure_hosts))
        .routes(routes!(get_host_exposure))
        .routes(routes!(get_software_groups))
        .routes(routes!(get_software_hosts))
        .routes(routes!(get_software_deployments))
        .routes(routes!(library::get_host_libraries))
        .routes(routes!(library::get_library_groups))
        .routes(routes!(library::get_library_hosts))
        .routes(routes!(library::get_library_deployments))
        .routes(routes!(get_endpoints))
        .routes(routes!(v2::get_network_interfaces))
        .routes(routes!(v2::get_network_interface))
        .routes(routes!(v2::get_vpc_peerings))
        .routes(routes!(v2::get_vpc_peering))
        .routes(routes!(v2::get_cloud_networks))
        .routes(routes!(v2::get_cloud_network))
        .routes(routes!(v2::get_security_groups))
        .routes(routes!(v2::get_security_group))
        .routes(routes!(v2::get_nat_gateways))
        .routes(routes!(v2::get_nat_gateway))
        .routes(routes!(v2::get_network_acls))
        .routes(routes!(v2::get_network_acl))
        .routes(routes!(v2::get_load_balancers))
        .routes(routes!(v2::get_load_balancer))
        .routes(routes!(v2::get_public_addresses))
        .routes(routes!(v2::get_public_address))
        .routes(routes!(v2::get_v2_network_domain_topology))
        .routes(routes!(v2::get_v2_cloud_network_topology))
}

/// 完整 spec：路径来自 `routes!`（标注了就在），描述与复用 schema 来自 `ApiDoc`。
fn openapi_spec() -> utoipa::openapi::OpenApi {
    let (_, documented) = documented_routes().split_for_parts();
    let mut openapi = ApiDoc::openapi();
    openapi.paths.paths.extend(documented.paths.paths);
    if let Some(components) = documented.components {
        match openapi.components.as_mut() {
            Some(current) => current.schemas.extend(components.schemas),
            None => openapi.components = Some(components),
        }
    }
    openapi
}

#[derive(utoipa::OpenApi)]
#[openapi(
    info(
        title = "wist-atlas 只读 API",
        version = env!("CARGO_PKG_VERSION"),
        description = "资产与运行拓扑的接口（数据面写入入口 `/internal/atlas` 不在本文档里）。\n\n管理动作只有主机的「人工退役」（`POST /api/hosts/{id}/retire`），它复用的就是资产目录里\n唯一的退役语义 `stale_at`。\n\n这份 spec 由 handler 标注与 DTO 的 `ToSchema` 在**编译期**生成：字段名跟 serde 走，接口路径跟 Router 走。"
    ),
    tags(
        (name = "topology", description = "资产与运行拓扑（只读）"),
        (name = "exposure", description = "主机暴露面事实（只读）"),
        (name = "v2-cloud-network", description = "云资产拓扑 V2 查询与拓扑（只读）")
    ),
    // 读接口要令牌（`WIST_ATLAS_TOKEN`）。spec / 阅读页本身不要令牌，它们不在 paths 里。
    security(("bearer" = [])),
    modifiers(&SecurityAddon),
    components(
        schemas(
        HostListHttpEnvelope,
        HostListHttpView,
        HostSummaryHttpItem,
        CloudTagHttpItem,
        HostLifecycleParam,
        HostRetireHttpEnvelope,
        HostRetireHttpView,
        PublicIpListHttpEnvelope,
        PublicIpListHttpView,
        PublicIpHttpItem,
        NetworkDomainListHttpEnvelope,
        NetworkDomainListHttpView,
        NetworkDomainHttpItem,
        NetworkSegmentHttpItem,
        HostTopologyHttpEnvelope,
        HostTopologyHttpView,
        HostTopologyHostDto,
        HostServicesHttpEnvelope,
        HostServicesHttpView,
        HostProcessOverviewHttpEnvelope,
        HostProcessOverviewHttpView,
        HostProcessGroupsPageHttpEnvelope,
        HostProcessGroupsPageHttpView,
        ServiceListHttpEnvelope,
        ServiceListHttpView,
        ServiceSummaryHttpItem,
        EndpointListHttpEnvelope,
        EndpointListHttpView,
        EndpointHttpItem,
        HostSoftwareListHttpEnvelope,
        HostSoftwareListHttpView,
        SoftwareInstanceHttpItem,
        SoftwareGroupListHttpEnvelope,
        SoftwareGroupListHttpView,
        SoftwareGroupHttpItem,
        SoftwareVersionCountHttpItem,
        SoftwareHostListHttpEnvelope,
        SoftwareHostListHttpView,
        SoftwareHostHttpItem,
        SoftwareListenerHttpItem,
        SoftwareDeploymentListHttpEnvelope,
        SoftwareDeploymentListHttpView,
        SoftwareDeploymentHttpItem,
        HostLibraryListHttpEnvelope,
        HostLibraryListHttpView,
        LibraryInstanceHttpItem,
        LibraryScanHttpItem,
        LibraryGroupListHttpEnvelope,
        LibraryGroupListHttpView,
        LibraryGroupHttpItem,
        LibraryVersionCountHttpItem,
        LibraryHostListHttpEnvelope,
        LibraryHostListHttpView,
        LibraryHostHttpItem,
        LibraryDeploymentListHttpEnvelope,
        LibraryDeploymentListHttpView,
        LibraryDeploymentHttpItem,
        VisualizationEnvelope,
        crate::graph::HostProcessTopologyGraph,
        crate::graph::HostProcessTopologyMetadata,
        ContainerRuntimeDoc,
        ExposureListenerDoc,
        ExposureReachabilityDoc,
        ExposureReachabilityDirectionDoc,
        ExposureExternalReachabilityDoc,
        ExposureExternalProbeDoc,
        ExposureCoverageDoc,
        ExposureExternalTargetDoc,
        ExposureExternalClaimDoc,
        HostExposureFactDoc,
        ExposureHostListHttpEnvelope,
        ExposureHostListHttpView,
        ExposureHostSummaryHttpItem,
        ExposureConfirmedPortHttpItem,
        HostExposureHttpEnvelope,
        HostExposureHttpView,
        HostNetAssocDoc,
        HostProcessGroupViewDoc,
        HostRuntimeStateDoc,
        HostServiceViewDoc,
        NetworkSegmentDoc,
        ProcessAccountDoc, ProcessRuntimeStateDoc,
        ResponsibilityAssignmentDoc,
        AgentHealthDoc,
        AddressFamilyDoc,
        BindingScopeDoc,
        ConfidenceDoc,
        HostServiceInstanceViewDoc,
        InstanceEndpointDoc,
        ObjectKindDoc,
        ProcessStateCountDoc,
        ResponsibilityRoleDoc,
        RuntimeBindingDoc,
        RuntimeObjectTypeDoc,
        RuntimeTypeDoc,
        ServiceBoundaryDoc,
        ServiceEntityDoc,
        ServiceInstanceDoc,
        ServiceTypeDoc,
        ValidityWindowDoc,
        EffectiveSecureAccessIpHttpItem,
        SecureAccessUnitHttpItem,
        SecureAccessMemberHttpItem,
        SecureAccessUnitListHttpEnvelope,
        SecureAccessUnitListHttpView,
        SecureAccessUnitDetailHttpEnvelope,
        SecureAccessUnitDetailHttpView,
        SecureAccessUnitHttpEnvelope,
        SecureAccessMemberHttpEnvelope,
        SecureAccessMemberAckHttpEnvelope,
        SecureAccessMemberAckHttpView,
        SecureAccessImportHttpEnvelope,
        SecureAccessImportHttpView,
        SecureAccessEffectiveIpsHttpEnvelope,
        SecureAccessEffectiveIpsHttpView,
        EffectiveSecureAccessIpHttpItem,
        ExternalAddressSnapshotHttp,
        ExternalAddressHttp,
        PortMappingHttp,
        CreateSecureAccessUnitRequest,
        UpdateSecureAccessUnitRequest,
        ImportSecureAccessUnitRequest,
        UpsertSecureAccessMemberRequest,
    ))
)]
struct ApiDoc;

/// 声明 `Authorization: Bearer <token>` 这个安全方案。
///
/// utoipa 的 derive 只认 `components(schemas/responses)`，安全方案要经由 modifier 往
/// `components.securitySchemes` 里塞。
struct SecurityAddon;

impl utoipa::Modify for SecurityAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};

        let components = openapi.components.get_or_insert_default();
        components.add_security_scheme(
            "bearer",
            SecurityScheme::Http(
                HttpBuilder::new()
                    .scheme(HttpAuthScheme::Bearer)
                    .bearer_format("opaque")
                    .build(),
            ),
        );
    }
}

#[cfg(test)]
mod openapi_tests {
    use super::*;
    use atlas_storage::{CatalogStore, Page};
    use axum::body::Body;
    use axum::http::Request;
    use serde_json::Value;
    use tower::util::ServiceExt;

    /// 对外读接口清单：少一个就是忘进 `documented_routes()`。
    const DOCUMENTED_PATHS: &[&str] = &[
        "/api/hosts",
        "/api/business-units",
        "/api/business-units/{id}",
        "/api/business-units/{id}/topology",
        "/api/business-units/{id}/memberships",
        "/api/business-memberships",
        "/api/secure-access-units",
        "/api/secure-access-units/{id}",
        "/api/secure-access-units/{id}/effective-ips",
        "/api/secure-access-units/export",
        "/api/secure-access-systems",
        "/api/secure-access-systems/{id}",
        "/api/secure-access-systems/{id}/retire",
        "/api/export/ztna/asset-model",
        "/api/export/external-addresses",
        "/api/secure-access-units/import-from-business-unit",
        "/api/secure-access-units/{id}/retire",
        "/api/secure-access-units/{id}/pin",
        "/api/secure-access-members",
        "/api/secure-access-members/{id}",
        "/api/secure-access-members/{id}/exclude",
        "/api/network-domains",
        "/api/public-ips",
        "/api/exposure/hosts",
        "/api/hosts/{id}/exposure",
        "/api/services",
        "/api/topology/host/first",
        "/api/topology/host/{id}",
        "/api/hosts/{id}/services",
        "/api/topology/host/{id}/process-overview",
        "/api/topology/host/{id}/process-groups",
        "/api/topology/host/first/processes",
        "/api/topology/host/{id}/processes",
        "/api/topology/host/{id}/services",
        "/api/topology/network/{id}",
        "/api/topology/network-domain/{id}",
        "/api/topology/service/{id}",
        "/api/software/deployments",
        "/api/hosts/{id}/libraries",
        "/api/libraries",
        "/api/libraries/hosts",
        "/api/libraries/deployments",
        "/api/endpoints",
        "/api/v2/network-interfaces",
        "/api/v2/network-interfaces/{resource_id}",
        "/api/v2/vpc-peerings",
        "/api/v2/vpc-peerings/{resource_id}",
        "/api/v2/cloud-networks",
        "/api/v2/cloud-networks/{resource_id}",
        "/api/v2/security-groups",
        "/api/v2/security-groups/{resource_id}",
        "/api/v2/nat-gateways",
        "/api/v2/nat-gateways/{resource_id}",
        "/api/v2/network-acls",
        "/api/v2/network-acls/{resource_id}",
        "/api/v2/load-balancers",
        "/api/v2/load-balancers/{resource_id}",
        "/api/v2/public-addresses",
        "/api/v2/public-addresses/{resource_id}",
        "/api/v2/topology/network-domain/{resource_id}",
        "/api/v2/topology/cloud-network",
    ];

    /// 路径由 `routes!` 收集，不是手抄的字符串：新增一个带 `#[utoipa::path]` 的 handler
    /// 忘了进 `documented_routes()` 时这里会红。
    #[test]
    fn spec_documents_every_read_route() {
        let spec = openapi_spec();
        for path in DOCUMENTED_PATHS {
            assert!(spec.paths.paths.contains_key(*path), "spec 里没有 {path}");
        }
        assert_eq!(spec.info.title, "wist-atlas 只读 API");
        // 字段名跟 serde 走（`camelCase`），不是手写的 `snake_case`。
        let schemas = serde_json::to_value(&spec.components.as_ref().expect("components").schemas)
            .expect("schemas to json");
        let props = schemas["HostSummaryHttpItem"]["properties"]
            .as_object()
            .expect("properties");
        assert!(props.contains_key("hostName"), "{props:?}");
        assert!(props.contains_key("lastInventoryAt"), "{props:?}");
        // V2 云网络接口与摘要/详情 schema 也进入 spec。
        assert!(schemas.get("V2Identity").is_some(), "{schemas:?}");
        assert!(
            schemas.get("NetworkInterfaceSummaryV2").is_some(),
            "{schemas:?}"
        );
        assert!(schemas.get("NetworkInterfaceV2").is_some(), "{schemas:?}");
        assert!(schemas.get("NatGatewayV2").is_some(), "{schemas:?}");
        assert!(schemas.get("V2Graph").is_some(), "{schemas:?}");
        fn collect_property_names(
            schemas: &Value,
            schema: &Value,
            out: &mut std::collections::BTreeSet<String>,
        ) {
            if let Some(reference) = schema.get("$ref").and_then(Value::as_str)
                && let Some(name) = reference.rsplit('/').next()
                && let Some(target) = schemas.get(name)
            {
                collect_property_names(schemas, target, out);
            }
            if let Some(props) = schema.get("properties").and_then(Value::as_object) {
                out.extend(props.keys().cloned());
            }
            if let Some(items) = schema.get("allOf").and_then(Value::as_array) {
                for item in items {
                    collect_property_names(schemas, item, out);
                }
            }
            if let Some(items) = schema.get("oneOf").and_then(Value::as_array) {
                for item in items {
                    collect_property_names(schemas, item, out);
                }
            }
        }
        let props_of = |name: &str| {
            let mut out = std::collections::BTreeSet::new();
            collect_property_names(&schemas, &schemas[name], &mut out);
            out
        };
        let summary_props = props_of("NetworkInterfaceSummaryV2");
        assert!(!summary_props.contains("private_ips"), "{summary_props:?}");
        assert!(
            !summary_props.contains("security_group_ids"),
            "{summary_props:?}"
        );
        assert!(summary_props.contains("resource_id"), "{summary_props:?}");
        let detail_props = props_of("NetworkInterfaceV2");
        assert!(detail_props.contains("private_ips"), "{detail_props:?}");
        let nat_props = props_of("NatGatewayV2");
        assert!(nat_props.contains("public_ip_address_set"), "{nat_props:?}");
        assert!(!nat_props.contains("public_ip_addresses"), "{nat_props:?}");
        let v2_params = serde_json::to_value(&spec.paths.paths["/api/v2/network-interfaces"])
            .expect("v2 path json");
        assert!(
            v2_params["get"]["parameters"]
                .as_array()
                .is_some_and(|params| !params.is_empty()),
            "{v2_params}"
        );
    }

    /// 写入口是内部接口，不应该被当成对外文档暴露。
    #[test]
    fn write_endpoint_is_not_documented() {
        let spec = openapi_spec();
        assert!(!spec.paths.paths.contains_key("/internal/atlas"));
        assert!(!spec.paths.paths.contains_key("/healthz"));
    }

    /// 读接口要令牌；探活 / 文档 / 写入入口不要。
    ///
    /// 这条测试直接打 Router：“哪个路径受保护”不靠人看代码数——多层/漏层都会红。
    #[tokio::test]
    async fn read_endpoints_require_a_bearer_token() {
        let app = TopologyMonolith::new_in_memory();
        let router = build_http_router(HttpAppState::new(app).with_token("t-test-123"));

        let status = |uri: &'static str, bearer: Option<&'static str>| {
            let router = router.clone();
            async move {
                let mut request = Request::builder().uri(uri);
                if let Some(token) = bearer {
                    request = request.header("authorization", format!("Bearer {token}"));
                }
                router
                    .oneshot(request.body(Body::empty()).unwrap())
                    .await
                    .unwrap()
                    .status()
            }
        };

        assert_eq!(status("/api/hosts", None).await, StatusCode::UNAUTHORIZED);
        assert_eq!(
            status("/api/hosts", Some("wrong")).await,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            status("/api/hosts", Some("t-test-123")).await,
            StatusCode::OK
        );
        assert_eq!(
            status("/api/topology/host/first", None).await,
            StatusCode::UNAUTHORIZED,
            "每个读接口都要挡，不能只挡列表"
        );
        // 新增读接口同样要挡：漏掛一层就是默认暴露全部端口台账。
        for uri in [
            "/api/endpoints",
            "/api/software/deployments",
            "/api/libraries",
            "/api/libraries/deployments",
            "/api/hosts/00000000-0000-0000-0000-000000000000/libraries",
            "/api/hosts/00000000-0000-0000-0000-000000000000/exposure",
            "/api/exposure/hosts",
            "/api/public-ips",
            "/api/network-domains",
            "/api/hosts/00000000-0000-0000-0000-000000000000/services",
            "/api/topology/host/00000000-0000-0000-0000-000000000000/services",
            "/api/v2/network-interfaces",
            "/api/v2/public-addresses",
            "/api/v2/topology/cloud-network",
        ] {
            assert_eq!(status(uri, None).await, StatusCode::UNAUTHORIZED, "{uri}");
        }

        // 不需要令牌的四个：容器探活、接口形状（spec / 阅读页）、数据面写入入口。
        for uri in ["/healthz", "/api/docs", "/api/openapi.json"] {
            assert_ne!(status(uri, None).await, StatusCode::UNAUTHORIZED, "{uri}");
        }
    }

    /// 业务单元 P0 闭环：建单元 → 归入主机 → 详情计数 → 移出 → 退役。
    #[tokio::test]
    async fn business_unit_write_flow_round_trips() {
        use atlas_domain::HostInventory;

        let app = TopologyMonolith::new_in_memory();
        let TopologyMonolith::Memory(store) = &app else {
            panic!("expected memory store");
        };
        let store = store.clone();
        let tenant_uuid = Uuid::new_v4();
        let tenant = TenantId(tenant_uuid);
        let now = chrono::Utc::now();
        let host_id = Uuid::new_v4();
        CatalogStore::upsert_host(
            &store,
            &HostInventory {
                host_id,
                tenant_id: tenant,
                environment_id: None,
                host_name: "node-1".to_string(),
                machine_id: Some("machine-1".to_string()),
                hardware_uuid: None,
                cloud_instance_id: None,
                cloud_account: None,
                os_name: None,
                os_type: None,
                os_version: None,
                arch: None,
                cloud: None,
                created_at: now,
                last_inventory_at: now,
                stale_at: None,
                miss_count: 0,
                ingest_scope: None,
            },
        )
        .unwrap();

        let router = build_http_router(HttpAppState::new(app));
        let tenant_query = format!("tenant={tenant_uuid}");

        let call = |method: &'static str, uri: String, body: Option<Value>| {
            let router = router.clone();
            async move {
                let mut builder = Request::builder()
                    .method(method)
                    .uri(uri)
                    .header("x-actor", "alice@example.com");
                let body = match body {
                    Some(body) => {
                        builder = builder.header("content-type", "application/json");
                        Body::from(body.to_string())
                    }
                    None => Body::empty(),
                };
                let response = router.oneshot(builder.body(body).unwrap()).await.unwrap();
                let status = response.status();
                let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .unwrap();
                (status, serde_json::from_slice::<Value>(&bytes).unwrap())
            }
        };

        let (status, created) = call(
            "POST",
            format!("/api/business-units?{tenant_query}"),
            Some(json!({ "name": "电商事业部" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{created}");
        let unit_id = created["data"]["id"].as_str().unwrap().to_string();

        let (status, assigned) = call(
            "PUT",
            format!("/api/business-memberships?{tenant_query}"),
            Some(json!({
                "businessUnitId": unit_id,
                "targetKind": "host",
                "targetId": host_id,
                "primary": true
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{assigned}");
        let membership_id = assigned["data"]["id"].as_str().unwrap().to_string();

        let (status, detail) = call(
            "GET",
            format!("/api/business-units/{unit_id}?{tenant_query}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{detail}");
        assert_eq!(detail["data"]["unit"]["hostCount"], 1);
        assert_eq!(detail["data"]["memberships"][0]["targetName"], "node-1");

        let (status, _) = call(
            "DELETE",
            format!("/api/business-memberships/{membership_id}?{tenant_query}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);

        let (status, detail) = call(
            "GET",
            format!("/api/business-units/{unit_id}?{tenant_query}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{detail}");
        assert_eq!(detail["data"]["unit"]["hostCount"], 0);
        assert!(detail["data"]["memberships"].as_array().unwrap().is_empty());

        let (status, _) = call(
            "POST",
            format!("/api/business-units/{unit_id}/retire?{tenant_query}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
    }

    /// 安全访问单元 P0 闭环：建单元 → 加主机成员 → 解析 IP → 从业务单元导入 → 退役后空集。
    #[tokio::test]
    async fn secure_access_unit_write_flow_round_trips() {
        use atlas_domain::{
            BusinessMembership, BusinessUnit, BusinessUnitOrigin, BusinessUnitState, Confidence,
            HostInventory, HostNetAssoc, MembershipSource, NetworkLayer, ValidityWindow,
        };
        use atlas_storage::RuntimeStore;

        let app = TopologyMonolith::new_in_memory();
        let TopologyMonolith::Memory(store) = &app else {
            panic!("expected memory store");
        };
        let store = store.clone();
        let tenant_uuid = Uuid::new_v4();
        let tenant = TenantId(tenant_uuid);
        let now = chrono::Utc::now();
        let host_id = Uuid::new_v4();
        CatalogStore::upsert_host(
            &store,
            &HostInventory {
                host_id,
                tenant_id: tenant,
                environment_id: None,
                host_name: "node-1".to_string(),
                machine_id: Some("machine-1".to_string()),
                hardware_uuid: None,
                cloud_instance_id: None,
                cloud_account: None,
                os_name: None,
                os_type: None,
                os_version: None,
                arch: None,
                cloud: None,
                created_at: now,
                last_inventory_at: now,
                stale_at: None,
                miss_count: 0,
                ingest_scope: None,
            },
        )
        .unwrap();
        RuntimeStore::upsert_host_net_assoc(
            &store,
            &HostNetAssoc {
                assoc_id: Uuid::new_v4(),
                tenant_id: tenant,
                host_id,
                network_segment_id: Uuid::new_v4(),
                ip_addr: "10.0.0.10".to_string(),
                iface_name: Some("eth0".to_string()),
                layer: NetworkLayer::Physical,
                network_interface_id: None,
                network_interface_external_ref: None,
                validity: ValidityWindow {
                    valid_from: now,
                    valid_to: None,
                },
                created_at: now,
                updated_at: now,
            },
        )
        .unwrap();

        let router = build_http_router(HttpAppState::new(app));
        let tenant_query = format!("tenant={tenant_uuid}");
        let call = |method: &'static str, uri: String, body: Option<Value>| {
            let router = router.clone();
            async move {
                let mut builder = Request::builder()
                    .method(method)
                    .uri(uri)
                    .header("x-actor", "alice@example.com");
                let body = match body {
                    Some(body) => {
                        builder = builder.header("content-type", "application/json");
                        Body::from(body.to_string())
                    }
                    None => Body::empty(),
                };
                let response = router.oneshot(builder.body(body).unwrap()).await.unwrap();
                let status = response.status();
                let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .unwrap();
                (status, serde_json::from_slice::<Value>(&bytes).unwrap())
            }
        };

        let (status, created) = call(
            "POST",
            format!("/api/secure-access-units?{tenant_query}"),
            Some(json!({ "name": "生产出口" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{created}");
        let unit_id = created["data"]["id"].as_str().unwrap().to_string();

        let (status, member) = call(
            "PUT",
            format!("/api/secure-access-members?{tenant_query}"),
            Some(json!({
                "unitId": unit_id,
                "targetKind": "host",
                "hostId": host_id
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{member}");

        let (status, effective) = call(
            "GET",
            format!("/api/secure-access-units/{unit_id}/effective-ips?{tenant_query}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{effective}");
        assert_eq!(effective["data"]["emptyMeans"], "deny");
        let addrs: Vec<&str> = effective["data"]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|entry| entry["addr"].as_str())
            .collect();
        assert!(addrs.contains(&"10.0.0.10"), "{effective}");

        // 从业务单元导入：同一台主机的成员已存在，应计 skipped。
        let business_unit_id = Uuid::new_v4();
        CatalogStore::upsert_business_unit(
            &store,
            &BusinessUnit {
                business_unit_id,
                tenant_id: tenant,
                source_system: None,
                external_id: None,
                origin: BusinessUnitOrigin::Manual,
                parent_id: None,
                name: "电商事业部".to_string(),
                state: BusinessUnitState::Active,
                created_at: now,
                updated_at: now,
            },
        )
        .unwrap();
        CatalogStore::upsert_business_membership(
            &store,
            &BusinessMembership {
                membership_id: Uuid::new_v4(),
                tenant_id: tenant,
                business_unit_id,
                target_kind: BusinessTargetKind::Host,
                target_id: host_id,
                source: MembershipSource::Manual,
                source_system: None,
                confidence: Confidence::High,
                is_primary: true,
                allocation_weight: None,
                derived_from_kind: None,
                derived_from_id: None,
                rule: None,
                validity: ValidityWindow {
                    valid_from: now,
                    valid_to: None,
                },
                created_at: now,
                updated_at: now,
            },
        )
        .unwrap();

        let (status, imported) = call(
            "POST",
            format!("/api/secure-access-units/import-from-business-unit?{tenant_query}"),
            Some(json!({
                "unitId": unit_id,
                "businessUnitId": business_unit_id
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{imported}");
        assert_eq!(imported["data"]["skipped"], 1);

        let (status, _) = call(
            "POST",
            format!("/api/secure-access-units/{unit_id}/retire?{tenant_query}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);

        let (status, effective) = call(
            "GET",
            format!("/api/secure-access-units/{unit_id}/effective-ips?{tenant_query}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{effective}");
        assert!(effective["data"]["entries"].as_array().unwrap().is_empty());
    }

    /// 主机拓扑视图必须把主机暴露面扩展事实写进 OpenAPI。
    #[test]
    fn host_topology_schema_documents_exposure_fact_fields() {
        let spec = serde_json::to_value(openapi_spec()).expect("spec to json");
        let props = &spec["components"]["schemas"]["HostTopologyHttpView"]["properties"];
        assert!(
            props.get("exposureFact").is_some(),
            "HostTopologyHttpView 缺 exposureFact: {props}"
        );
        let fact = &spec["components"]["schemas"]["HostExposureFactDoc"]["properties"];
        for field in [
            "host_id",
            "tenant_id",
            "network_exposure_level",
            "threat_level",
            "listeners",
            "reachability",
            "reachability_directions",
            "external_reachability",
            "external_probes",
            "external_targets",
            "external_claims",
            "observed_at",
            "command_id",
            "topic",
            "source_name",
        ] {
            assert!(
                fact.get(field).is_some(),
                "HostExposureFactDoc 缺 {field}: {fact}"
            );
        }
        let listener = &spec["components"]["schemas"]["ExposureListenerDoc"]["properties"];
        for field in [
            "proto",
            "address",
            "port",
            "bind_scope",
            "uid",
            "pids",
            "process_names",
        ] {
            assert!(
                listener.get(field).is_some(),
                "ExposureListenerDoc 缺 {field}: {listener}"
            );
        }
        let reachability = &spec["components"]["schemas"]["ExposureReachabilityDoc"]["properties"];
        for field in [
            "vantage_id",
            "vantage_kind",
            "lighthouse_id",
            "proto",
            "family",
            "port",
            "outcome",
            "observed_source_ip",
            "egress_attribution",
            "binding_outcome",
            "binding_port",
            "vantage_network",
            "direction",
        ] {
            assert!(
                reachability.get(field).is_some(),
                "ExposureReachabilityDoc 缺 {field}: {reachability}"
            );
        }
        let direction =
            &spec["components"]["schemas"]["ExposureReachabilityDirectionDoc"]["properties"];
        for field in [
            "vantage_id",
            "vantage_kind",
            "lighthouse_id",
            "vantage_network",
            "direction",
            "observed_source_ip",
            "binding_outcome",
            "binding_port",
            "failure_class",
        ] {
            assert!(
                direction.get(field).is_some(),
                "ExposureReachabilityDirectionDoc 缺 {field}: {direction}"
            );
        }
        let external =
            &spec["components"]["schemas"]["ExposureExternalReachabilityDoc"]["properties"];
        for field in [
            "vantage_id",
            "vantage_kind",
            "lighthouse_id",
            "external_ip",
            "family",
            "kind",
            "sharing",
            "proto",
            "port",
            "outcome",
            "local_port",
            "terminated_at_host",
            "local_inbound",
            "port_source",
            "scan_state",
            "scan_expires_at",
            "observed_source_ip",
            "inbound_match",
            "marker_ttl",
            "marker_tos",
            "marker_hops",
            "dscp_cleared",
            "inbound_ambiguous",
            "latency_ms",
            "started_at",
            "finished_at",
            "hit_ttl",
            "hit_tos",
            "source_ip",
            "source_port",
        ] {
            assert!(
                external.get(field).is_some(),
                "ExposureExternalReachabilityDoc 缺 {field}: {external}"
            );
        }
        let probe = &spec["components"]["schemas"]["ExposureExternalProbeDoc"]["properties"];
        for field in [
            "vantage_id",
            "vantage_kind",
            "lighthouse_id",
            "vantage_network",
            "lighthouse_label",
            "observed_source_ip",
            "probe_id",
            "mode",
            "started_at",
            "finished_at",
            "coverage",
        ] {
            assert!(
                probe.get(field).is_some(),
                "ExposureExternalProbeDoc 缺 {field}: {probe}"
            );
        }
        let target = &spec["components"]["schemas"]["ExposureExternalTargetDoc"]["properties"];
        for field in [
            "external_ip",
            "family",
            "kind",
            "sharing",
            "port_source",
            "scan_state",
            "scan_scanned_at",
            "scan_expires_at",
            "scan_open_ports_count",
            "scan_truncated",
        ] {
            assert!(
                target.get(field).is_some(),
                "ExposureExternalTargetDoc 缺 {field}: {target}"
            );
        }
        let claim = &spec["components"]["schemas"]["ExposureExternalClaimDoc"]["properties"];
        for field in ["verdict", "claim", "evidence"] {
            assert!(
                claim.get(field).is_some(),
                "ExposureExternalClaimDoc 缺 {field}: {claim}"
            );
        }
    }

    /// 暴露面对外接口的路径与 DTO 字段必须进入 OpenAPI。
    #[test]
    fn exposure_api_schema_documents_summary_and_detail_fields() {
        let spec = serde_json::to_value(openapi_spec()).expect("spec to json");
        assert!(spec["paths"]["/api/exposure/hosts"].get("get").is_some());
        assert!(
            spec["paths"]["/api/hosts/{id}/exposure"]
                .get("get")
                .is_some()
        );
        let summary = &spec["components"]["schemas"]["ExposureHostSummaryHttpItem"]["properties"];
        for field in [
            "hostId",
            "hostName",
            "machineId",
            "platform",
            "networkExposureLevel",
            "threatLevel",
            "observedAt",
            "commandId",
            "topic",
            "sourceName",
            "listenerCount",
            "reachabilityCount",
            "reachablePortCount",
            "externalAddressCount",
            "externalResultCount",
            "reachableExternalCount",
            "confirmedExposedCount",
            "notExposedCount",
            "unconfirmedCount",
            "confirmedExposedPorts",
        ] {
            assert!(
                summary.get(field).is_some(),
                "ExposureHostSummaryHttpItem 缺 {field}: {summary}"
            );
        }
        let detail = &spec["components"]["schemas"]["HostExposureHttpView"]["properties"];
        for field in [
            "hostId",
            "hostName",
            "machineId",
            "platform",
            "exposureFact",
        ] {
            assert!(
                detail.get(field).is_some(),
                "HostExposureHttpView 缺 {field}: {detail}"
            );
        }
        let params = &spec["paths"]["/api/exposure/hosts"]["get"]["parameters"];
        assert!(
            params.is_array() && !params.as_array().unwrap().is_empty(),
            "列表接口要声明查询参数: {params}"
        );
    }

    /// 进程扩展事实字段必须进 OpenAPI，且 `command_line` 等空字段要写明语义。
    #[test]
    fn process_runtime_state_schema_documents_extended_fact_fields() {
        let spec = serde_json::to_value(openapi_spec()).expect("spec to json");
        let props = &spec["components"]["schemas"]["ProcessRuntimeStateDoc"]["properties"];
        for field in [
            "identity",
            "ppid",
            "account",
            "start_time",
            "extended_fact_observed_at",
            "extended_fact_command_id",
        ] {
            assert!(
                props.get(field).is_some(),
                "ProcessRuntimeStateDoc 缺 {field}: {props}"
            );
        }
        let account = &spec["components"]["schemas"]["ProcessAccountDoc"]["properties"];
        for field in ["kind", "id", "name"] {
            assert!(account.get(field).is_some(), "ProcessAccountDoc 缺 {field}");
        }
        let command_line = &props["command_line"];
        let description = command_line["description"].as_str().unwrap_or_default();
        assert!(
            description.contains("null"),
            "command_line 一定要说明为何为空: {command_line}"
        );
    }

    /// spec 里要能看到这个安全方案，否则页面/生成物不知道要带令牌。
    #[test]
    fn spec_declares_the_bearer_scheme() {
        let spec = serde_json::to_value(openapi_spec()).expect("spec to json");
        assert_eq!(
            spec["components"]["securitySchemes"]["bearer"]["scheme"],
            "bearer"
        );
        assert_eq!(spec["security"][0]["bearer"], serde_json::json!([]));
    }

    /// 拓扑图的节点 / 边闭集写在 spec 描述里。
    ///
    /// 这条测试不检查画布代码，而是检查**对外文档**：使用者是照每个 `objectKind` /
    /// `edgeKind` 写解析逻辑的，描述里漏一种就等于让人去猜。
    #[test]
    fn network_domain_topology_documents_its_closed_sets() {
        let spec = serde_json::to_value(openapi_spec()).expect("spec to json");
        let description = spec["paths"]["/api/topology/network-domain/{id}"]["get"]["description"]
            .as_str()
            .expect("network-domain topology description");
        for token in [
            "NetworkDomain",
            "NetworkSegment",
            "HostInventory",
            "ElasticIp",
            "network_domain_assoc",
            "host_network_assoc",
            "eip_host_assoc",
        ] {
            assert!(
                description.contains(token),
                "拓扑描述里缺 {token}：{description}"
            );
        }
    }

    /// spec 里每个 `$ref` 都要能解析 —— 漏注册一个 schema 就会留下悬空引用。
    #[test]
    fn every_ref_resolves() {
        let spec = openapi_spec();
        let value = serde_json::to_value(&spec).expect("spec to json");
        let schemas = value["components"]["schemas"].clone();
        let mut missing = Vec::new();
        collect_refs(&value, &schemas, &mut missing);
        assert!(missing.is_empty(), "悬空 $ref：{missing:?}");
    }

    fn collect_refs(value: &Value, schemas: &Value, missing: &mut Vec<String>) {
        match value {
            Value::Object(map) => {
                if let Some(reference) = map.get("$ref").and_then(Value::as_str) {
                    let name = reference.rsplit('/').next().unwrap_or_default();
                    if schemas.get(name).is_none() {
                        missing.push(reference.to_string());
                    }
                }
                for child in map.values() {
                    collect_refs(child, schemas, missing);
                }
            }
            Value::Array(items) => {
                for item in items {
                    collect_refs(item, schemas, missing);
                }
            }
            _ => {}
        }
    }

    /// 真实响应 vs spec：多一个字段、少一个必填字段、类型不对，都算文档说错了。
    ///
    /// 这是「文档 DTO」的防腐层：`http_schema.rs` 里那些镜像结构体没有编译期的
    /// 绑定，只能靠这一层把漂移钉住。
    #[tokio::test]
    async fn responses_match_the_spec() {
        let app = TopologyMonolith::new_in_memory();
        for fixture in [
            "atlas_edge_service_binding_sample.jsonl",
            "atlas_edge_host_process_sample.jsonl",
            "atlas_edge_network_hosts_sample.jsonl",
            "atlas_edge_container_sample.jsonl",
            "atlas_telemetry_host_sample.jsonl",
            "atlas_telemetry_process_sample.jsonl",
        ] {
            let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures")
                .join(fixture);
            app.replay_jsonl(path).expect("fixture replays");
        }

        let (host_ids, tenants) = {
            let store = app.store().expect("memory store");
            let hosts = CatalogStore::list_all_hosts(store, Page::default()).expect("hosts");
            let tenants: Vec<_> = {
                let mut seen = Vec::new();
                for host in &hosts {
                    if !seen.contains(&host.tenant_id) {
                        seen.push(host.tenant_id);
                    }
                }
                seen
            };
            let ids: Vec<_> = hosts.iter().map(|host| host.host_id).collect();
            assert!(!ids.is_empty(), "fixtures 里应该有主机");
            (ids, tenants)
        };
        // 几个 fixture 不一定同一个租户：逐个找，只要有就跑。
        let (segment_id, service_id, domain_id) = {
            let store = app.store().expect("memory store");
            let segment = tenants
                .iter()
                .find_map(|tenant| {
                    CatalogStore::list_network_segments(store, *tenant, Page::default())
                        .ok()
                        .and_then(|segments| segments.first().map(|s| s.network_segment_id))
                })
                .expect("a segment in the fixtures");
            let service = tenants
                .iter()
                .find_map(|tenant| {
                    CatalogStore::list_services(store, *tenant, Page::default())
                        .ok()
                        .and_then(|services| services.first().map(|s| s.service_id))
                })
                .expect("a service in the fixtures");
            // 端侧网段没有云侧父域时，`ensure_default_network_domain` 会造一个兜底域。
            let domain = tenants
                .iter()
                .find_map(|tenant| {
                    CatalogStore::list_network_domains(store, *tenant, Page::default())
                        .ok()
                        .and_then(|domains| domains.first().map(|d| d.network_domain_id))
                })
                .expect("a network domain in the fixtures");
            (segment, service, domain)
        };

        let router = build_http_router(HttpAppState::new(app));
        let spec = openapi_spec();
        let spec_json = serde_json::to_value(&spec).expect("spec to json");
        let schemas = spec_json["components"]["schemas"].clone();

        let mut requests: Vec<(String, &str)> = vec![
            ("/api/hosts".to_string(), "/api/hosts"),
            ("/api/public-ips".to_string(), "/api/public-ips"),
            ("/api/network-domains".to_string(), "/api/network-domains"),
            ("/api/services".to_string(), "/api/services"),
            ("/api/endpoints".to_string(), "/api/endpoints"),
            (
                "/api/software/deployments".to_string(),
                "/api/software/deployments",
            ),
            (
                "/api/topology/host/first".to_string(),
                "/api/topology/host/first",
            ),
            (
                "/api/topology/host/first/processes".to_string(),
                "/api/topology/host/first/processes",
            ),
            (
                format!("/api/topology/network/{segment_id}"),
                "/api/topology/network/{id}",
            ),
            (
                format!("/api/topology/network-domain/{domain_id}"),
                "/api/topology/network-domain/{id}",
            ),
            (
                format!("/api/topology/service/{service_id}"),
                "/api/topology/service/{id}",
            ),
        ];
        // 每台主机都跑一遍：不同 fixture 覆盖不同的嵌套（运行时 / 容器 / 服务绑定）。
        for host_id in &host_ids {
            requests.push((
                format!("/api/topology/host/{host_id}"),
                "/api/topology/host/{id}",
            ));
            requests.push((
                format!("/api/hosts/{host_id}/services"),
                "/api/hosts/{id}/services",
            ));
            requests.push((
                format!("/api/topology/host/{host_id}/process-overview?top_n=5"),
                "/api/topology/host/{id}/process-overview",
            ));
            requests.push((
                format!("/api/topology/host/{host_id}/process-groups?limit=5"),
                "/api/topology/host/{id}/process-groups",
            ));
            requests.push((
                format!("/api/topology/host/{host_id}/processes"),
                "/api/topology/host/{id}/processes",
            ));
            requests.push((
                format!("/api/topology/host/{host_id}/services"),
                "/api/topology/host/{id}/services",
            ));
        }
        // `?tenant=` 在单库部署下被忽略（`resolve()` 只给多 cell 路由用），
        // 所以端点台账的「有行」验证不在这里：见 `endpoint_ledger_response_matches_the_spec`。
        let mut saw_runtime = false;
        let mut saw_processes = false;
        for (uri, template) in requests {
            let response = router
                .clone()
                .oneshot(Request::builder().uri(&uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{uri}");
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let payload: Value = serde_json::from_slice(&body).expect("json body");
            let schema = &spec_json["paths"][template]["get"]["responses"]["200"]["content"]["application/json"]
                ["schema"];
            let mut errors = Vec::new();
            validate(&payload, schema, &schemas, template, &mut errors);
            assert!(errors.is_empty(), "{template} 与响应不一致：{errors:#?}");

            // 深度视图不能是空壳 —— 否则这个测试看着绿、实际没验到镜像类型。
            if template == "/api/topology/host/{id}" {
                let data = &payload["data"];
                saw_runtime |= !data["latestRuntime"].is_null();
                saw_processes |= data["processes"]
                    .as_array()
                    .is_some_and(|processes| !processes.is_empty());
            }
        }

        assert!(
            saw_runtime,
            "没有任何一台主机带 latestRuntime，嵌套 schema 没被验到"
        );
        assert!(
            saw_processes,
            "没有任何一台主机带进程，嵌套 schema 没被验到"
        );
    }

    /// 端点台账的**项** schema 也要验。
    ///
    /// 不能搭在 `responses_match_the_spec` 里：`?tenant=` 在单库部署下被 `resolve()`
    /// 忽略，多个 fixture 混在一起时默认租户不一定是「有端口那个」。这里只回放端点
    /// fixture，保证一定有行，项级字段才能真被校验到。
    #[tokio::test]
    async fn endpoint_ledger_response_matches_the_spec() {
        let app = TopologyMonolith::new_in_memory();
        let fixture = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/atlas_edge_service_endpoint_sample.jsonl");
        app.replay_jsonl(fixture).expect("fixture replays");
        let router = build_http_router(HttpAppState::new(app));

        let response = router
            .oneshot(
                Request::builder()
                    .uri("/api/endpoints")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let payload: Value = serde_json::from_slice(&body).expect("json body");
        assert!(
            !payload["data"]["endpoints"]
                .as_array()
                .expect("endpoints")
                .is_empty(),
            "fixture 应该产出至少一个端点：{payload}"
        );

        let spec_json = serde_json::to_value(openapi_spec()).expect("spec to json");
        let schemas = spec_json["components"]["schemas"].clone();
        let schema = &spec_json["paths"]["/api/endpoints"]["get"]["responses"]["200"]["content"]["application/json"]
            ["schema"];
        let mut errors = Vec::new();
        validate(&payload, schema, &schemas, "/api/endpoints", &mut errors);
        assert!(errors.is_empty(), "端点台账与 spec 不一致：{errors:#?}");
    }

    /// 极简校验器：只看「响应的字段 spec 里有没有、类型对不对」。
    /// 不实现完整 JSON Schema —— 这里要的是漂移告警，不是通用验证器。
    fn validate(
        value: &Value,
        schema: &Value,
        schemas: &Value,
        at: &str,
        errors: &mut Vec<String>,
    ) {
        if let Some(reference) = schema.get("$ref").and_then(Value::as_str) {
            let name = reference.rsplit('/').next().unwrap_or_default();
            match schemas.get(name) {
                Some(target) => validate(value, target, schemas, at, errors),
                None => errors.push(format!("{at}: $ref {reference} 解析不到")),
            }
            return;
        }
        if let Some(options) = schema
            .get("oneOf")
            .or_else(|| schema.get("anyOf"))
            .and_then(Value::as_array)
        {
            let mut branch_errors = Vec::new();
            for option in options {
                let mut candidate = Vec::new();
                validate(value, option, schemas, at, &mut candidate);
                if candidate.is_empty() {
                    return;
                }
                branch_errors.push(candidate);
            }
            errors.push(format!("{at}: 不匹配 anyOf/oneOf（{branch_errors:?}）"));
            return;
        }
        let types: Vec<&str> = match schema.get("type") {
            Some(Value::String(kind)) => vec![kind.as_str()],
            Some(Value::Array(items)) => items.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        if value.is_null() {
            if !types.is_empty() && !types.contains(&"null") {
                errors.push(format!("{at}: 值为 null，但 spec 没标可空"));
            }
            return;
        }
        if types.is_empty() {
            return;
        }
        if types.contains(&"object") {
            let Some(map) = value.as_object() else {
                errors.push(format!("{at}: 不是对象"));
                return;
            };
            let properties = schema.get("properties").and_then(Value::as_object);
            for (key, child) in map {
                match properties.and_then(|props| props.get(key)) {
                    Some(child_schema) => {
                        validate(child, child_schema, schemas, &format!("{at}.{key}"), errors)
                    }
                    None => {
                        // `properties` 为空 = 自由形状（如 `Object` 占位），不比对。
                        if properties.is_some() {
                            errors.push(format!("{at}.{key}: 响应里有、spec 里没有"));
                        }
                    }
                }
            }
            for required in schema
                .get("required")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if !map.contains_key(required) {
                    errors.push(format!("{at}.{required}: spec 标了必填、响应里没有"));
                }
            }
            return;
        }
        if types.contains(&"array") {
            let Some(items) = value.as_array() else {
                errors.push(format!("{at}: 不是数组"));
                return;
            };
            if let Some(item_schema) = schema.get("items") {
                for (index, item) in items.iter().enumerate() {
                    validate(
                        item,
                        item_schema,
                        schemas,
                        &format!("{at}[{index}]"),
                        errors,
                    );
                }
            }
            return;
        }
        let matched = types.iter().any(|kind| match *kind {
            "string" => value.is_string(),
            "boolean" => value.is_boolean(),
            "integer" => {
                value.as_i64().is_some()
                    || value.as_u64().is_some()
                    || value.as_f64().is_some_and(|number| number.fract() == 0.0)
            }
            "number" => value.is_number(),
            _ => true,
        });
        if !matched {
            errors.push(format!("{at}: {value} 不是 {types:?}"));
        }
    }
}

/// 业务单元写面的接口行为（内存后端）。
///
/// 这些用例盯的是**契约**：状态码、错误码、计数、租户隔离、父单元约束。
/// 存储层自己的唯一约束由 `atlas-storage` 的单测锁住。
#[cfg(test)]
mod business_unit_tests {
    use super::*;
    use atlas_domain::{HostInventory, TenantId};
    use atlas_storage::CatalogStore;
    use axum::body::Body;
    use axum::http::Request;
    use serde_json::{Value, json};
    use tower::util::ServiceExt;

    struct Fixture {
        router: axum::Router,
        store: atlas_storage::InMemoryTopologyStore,
        tenant: Uuid,
        hosts: Vec<Uuid>,
    }

    fn fixture(host_count: usize) -> Fixture {
        let app = TopologyMonolith::new_in_memory();
        let TopologyMonolith::Memory(store) = &app else {
            panic!("expected memory store");
        };
        let store = store.clone();
        let tenant = Uuid::new_v4();
        let tenant_id = TenantId(tenant);
        let now = chrono::Utc::now();
        let mut hosts = Vec::new();
        for index in 0..host_count {
            let host_id = Uuid::new_v4();
            CatalogStore::upsert_host(
                &store,
                &HostInventory {
                    host_id,
                    tenant_id,
                    environment_id: None,
                    host_name: format!("node-{index}"),
                    machine_id: Some(format!("machine-{index}")),
                    hardware_uuid: None,
                    cloud_instance_id: None,
                    cloud_account: None,
                    os_name: None,
                    os_type: None,
                    os_version: None,
                    arch: None,
                    cloud: None,
                    created_at: now,
                    last_inventory_at: now,
                    stale_at: None,
                    miss_count: 0,
                    ingest_scope: None,
                },
            )
            .unwrap();
            hosts.push(host_id);
        }
        Fixture {
            router: build_http_router(HttpAppState::new(app)),
            store,
            tenant,
            hosts,
        }
    }

    async fn send(
        router: &axum::Router,
        method: &'static str,
        uri: String,
        actor: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder().method(method).uri(uri);
        if let Some(actor) = actor {
            builder = builder.header("x-actor", actor);
        }
        let body = match body {
            Some(body) => {
                builder = builder.header("content-type", "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        let response = router
            .clone()
            .oneshot(builder.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let value = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        (status, value)
    }

    async fn call(
        router: &axum::Router,
        method: &'static str,
        uri: String,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        send(router, method, uri, Some("alice@example.com"), body).await
    }

    async fn create_unit(
        router: &axum::Router,
        tenant: Uuid,
        name: &str,
        external_id: Option<&str>,
    ) -> String {
        let body = match external_id {
            Some(external_id) => json!({ "name": name, "externalId": external_id }),
            None => json!({ "name": name }),
        };
        let (status, created) = call(
            router,
            "POST",
            format!("/api/business-units?tenant={tenant}"),
            Some(body),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{created}");
        created["data"]["id"].as_str().unwrap().to_string()
    }

    async fn assign(
        router: &axum::Router,
        tenant: Uuid,
        unit_id: &str,
        target_kind: &str,
        target_id: Uuid,
        primary: bool,
    ) -> (StatusCode, Value) {
        call(
            router,
            "PUT",
            format!("/api/business-memberships?tenant={tenant}"),
            Some(json!({
                "businessUnitId": unit_id,
                "targetKind": target_kind,
                "targetId": target_id,
                "primary": primary,
            })),
        )
        .await
    }

    #[tokio::test]
    async fn writes_require_actor_and_non_empty_name() {
        let fixture = fixture(0);
        let uri = format!("/api/business-units?tenant={}", fixture.tenant);

        let (status, body) = send(
            &fixture.router,
            "POST",
            uri.clone(),
            None,
            Some(json!({ "name": "无身份" })),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
        assert_eq!(body["code"], "actor_required");

        let (status, body) =
            call(&fixture.router, "POST", uri, Some(json!({ "name": "   " }))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["code"], "invalid_name");
    }

    #[tokio::test]
    async fn external_id_conflict_is_409() {
        let fixture = fixture(0);
        create_unit(&fixture.router, fixture.tenant, "单元一", Some("bu-1")).await;
        let (status, body) = call(
            &fixture.router,
            "POST",
            format!("/api/business-units?tenant={}", fixture.tenant),
            Some(json!({ "name": "单元二", "externalId": "bu-1" })),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["code"], "business_unit_conflict");
    }

    #[tokio::test]
    async fn unit_names_are_unique_per_tenant() {
        let fixture = fixture(0);
        let tenant = fixture.tenant;
        let uri = format!("/api/business-units?tenant={tenant}");

        let first_id = create_unit(&fixture.router, tenant, "基础设施", None).await;

        // trim / 大小写归一后重名都要拒绝。
        for name in [" 基础设施 ", "基础设施"] {
            let (status, body) = call(
                &fixture.router,
                "POST",
                uri.clone(),
                Some(json!({ "name": name })),
            )
            .await;
            assert_eq!(status, StatusCode::CONFLICT, "{body}");
            assert_eq!(body["code"], "business_unit_name_conflict", "{body}");
        }
        create_unit(&fixture.router, tenant, "Prod", None).await;
        let (status, body) = call(
            &fixture.router,
            "POST",
            uri.clone(),
            Some(json!({ "name": "prod" })),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");

        let dev_id = create_unit(&fixture.router, tenant, "开发环境", None).await;

        // 编辑成别人的名字 → 409；改成自己的名字（仅空白差异）→ 200。
        let (status, body) = call(
            &fixture.router,
            "PATCH",
            format!("/api/business-units/{dev_id}?tenant={tenant}"),
            Some(json!({ "name": "基础设施" })),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["code"], "business_unit_name_conflict");
        let (status, body) = call(
            &fixture.router,
            "PATCH",
            format!("/api/business-units/{first_id}?tenant={tenant}"),
            Some(json!({ "name": " 基础设施 " })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");

        // 退役后名字释放（部分索引只约束生效中的单元）。
        let (status, body) = call(
            &fixture.router,
            "POST",
            format!("/api/business-units/{first_id}/retire?tenant={tenant}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        create_unit(&fixture.router, tenant, "基础设施", None).await;

        // 另一个租户可以用同名。
        let other = Uuid::new_v4();
        create_unit(&fixture.router, other, "基础设施", None).await;
    }

    #[tokio::test]
    async fn membership_rejects_retired_unit_unknown_target_and_bad_input() {
        let fixture = fixture(1);
        let host_id = fixture.hosts[0];

        // 未知目标 / 非法类型 / 非法权重
        let unit_id = create_unit(&fixture.router, fixture.tenant, "单元", None).await;
        let (status, body) = assign(
            &fixture.router,
            fixture.tenant,
            &unit_id,
            "host",
            Uuid::new_v4(),
            true,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
        assert_eq!(body["code"], "target_not_found");

        let (status, body) = assign(
            &fixture.router,
            fixture.tenant,
            &unit_id,
            "planet",
            host_id,
            true,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["code"], "invalid_target_kind");

        for weight in [0.0, 1.5, -0.1] {
            let (status, body) = call(
                &fixture.router,
                "PUT",
                format!("/api/business-memberships?tenant={}", fixture.tenant),
                Some(json!({
                    "businessUnitId": unit_id,
                    "targetKind": "host",
                    "targetId": host_id,
                    "allocationWeight": weight,
                })),
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
            assert_eq!(body["code"], "invalid_weight");
        }

        // 退役后不能再归入
        let (status, _) = call(
            &fixture.router,
            "POST",
            format!(
                "/api/business-units/{unit_id}/retire?tenant={}",
                fixture.tenant
            ),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (status, body) = assign(
            &fixture.router,
            fixture.tenant,
            &unit_id,
            "host",
            host_id,
            true,
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["code"], "business_unit_retired");
    }

    #[tokio::test]
    async fn primary_moves_between_units_and_counts_follow() {
        let fixture = fixture(1);
        let host_id = fixture.hosts[0];
        let unit_a = create_unit(&fixture.router, fixture.tenant, "A", None).await;
        let unit_b = create_unit(&fixture.router, fixture.tenant, "B", None).await;

        let (status, _) = assign(
            &fixture.router,
            fixture.tenant,
            &unit_a,
            "host",
            host_id,
            true,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (_, detail) = call(
            &fixture.router,
            "GET",
            format!("/api/business-units/{unit_a}?tenant={}", fixture.tenant),
            None,
        )
        .await;
        assert_eq!(detail["data"]["unit"]["hostCount"], 1);

        // 改归到 B：A 的旧 primary 必须被关掉，B 成为唯一 primary。
        let (status, _) = assign(
            &fixture.router,
            fixture.tenant,
            &unit_b,
            "host",
            host_id,
            true,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (_, detail_a) = call(
            &fixture.router,
            "GET",
            format!("/api/business-units/{unit_a}?tenant={}", fixture.tenant),
            None,
        )
        .await;
        assert_eq!(detail_a["data"]["unit"]["hostCount"], 0);
        assert!(
            detail_a["data"]["memberships"]
                .as_array()
                .unwrap()
                .is_empty()
        );

        let (_, detail_b) = call(
            &fixture.router,
            "GET",
            format!("/api/business-units/{unit_b}?tenant={}", fixture.tenant),
            None,
        )
        .await;
        assert_eq!(detail_b["data"]["unit"]["hostCount"], 1);

        // 列表接口只保留一条 active primary。
        let (_, memberships) = call(
            &fixture.router,
            "GET",
            format!("/api/business-memberships?tenant={}", fixture.tenant),
            None,
        )
        .await;
        let rows = memberships["data"]["memberships"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["primary"], true);
        assert_eq!(rows[0]["businessUnitId"], unit_b);

        // 改名不应把计数写回 0。
        let (status, renamed) = call(
            &fixture.router,
            "PATCH",
            format!("/api/business-units/{unit_b}?tenant={}", fixture.tenant),
            Some(json!({ "name": "B2" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{renamed}");
        assert_eq!(renamed["data"]["name"], "B2");
        assert_eq!(renamed["data"]["hostCount"], 1);
    }

    #[tokio::test]
    async fn retire_is_blocked_until_members_are_removed() {
        let fixture = fixture(1);
        let host_id = fixture.hosts[0];
        let unit_id = create_unit(&fixture.router, fixture.tenant, "单元", None).await;

        let (_, assigned) = assign(
            &fixture.router,
            fixture.tenant,
            &unit_id,
            "host",
            host_id,
            true,
        )
        .await;
        let membership_id = assigned["data"]["id"].as_str().unwrap().to_string();

        let (status, body) = call(
            &fixture.router,
            "POST",
            format!(
                "/api/business-units/{unit_id}/retire?tenant={}",
                fixture.tenant
            ),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["code"], "business_unit_has_memberships");

        let (status, _) = call(
            &fixture.router,
            "DELETE",
            format!(
                "/api/business-memberships/{membership_id}?tenant={}",
                fixture.tenant
            ),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);

        // 关闭后的历史行不应再出现在 active 列表里。
        let (_, memberships) = call(
            &fixture.router,
            "GET",
            format!("/api/business-memberships?tenant={}", fixture.tenant),
            None,
        )
        .await;
        assert!(
            memberships["data"]["memberships"]
                .as_array()
                .unwrap()
                .is_empty()
        );

        let (status, ack) = call(
            &fixture.router,
            "POST",
            format!(
                "/api/business-units/{unit_id}/retire?tenant={}",
                fixture.tenant
            ),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{ack}");
        assert_eq!(ack["data"]["retired"], true);
    }

    #[tokio::test]
    async fn business_units_are_tenant_scoped() {
        let fixture = fixture(1);
        let host_id = fixture.hosts[0];
        let unit_id = create_unit(&fixture.router, fixture.tenant, "单元", None).await;
        let (_, assigned) = assign(
            &fixture.router,
            fixture.tenant,
            &unit_id,
            "host",
            host_id,
            true,
        )
        .await;
        let membership_id = assigned["data"]["id"].as_str().unwrap().to_string();

        let other = Uuid::new_v4();
        let (status, _) = call(
            &fixture.router,
            "GET",
            format!("/api/business-units/{unit_id}?tenant={other}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        let (status, _) = call(
            &fixture.router,
            "PATCH",
            format!("/api/business-units/{unit_id}?tenant={other}"),
            Some(json!({ "name": "改名" })),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        let (status, _) = call(
            &fixture.router,
            "DELETE",
            format!("/api/business-memberships/{membership_id}?tenant={other}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        let (_, list) = call(
            &fixture.router,
            "GET",
            format!("/api/business-units?tenant={other}"),
            None,
        )
        .await;
        assert!(list["data"]["units"].as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn parent_must_be_active_same_tenant_and_can_be_cleared() {
        let fixture = fixture(0);
        let tenant = fixture.tenant;
        let parent = create_unit(&fixture.router, tenant, "父", None).await;

        // 另一个租户的单元不能当父。
        let other = Uuid::new_v4();
        let (status, body) = call(
            &fixture.router,
            "POST",
            format!("/api/business-units?tenant={tenant}"),
            Some(json!({ "name": "子", "parentId": format!("{other}") })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["code"], "invalid_parent");

        let (status, created) = call(
            &fixture.router,
            "POST",
            format!("/api/business-units?tenant={tenant}"),
            Some(json!({ "name": "子", "parentId": parent })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{created}");
        let child = created["data"]["id"].as_str().unwrap().to_string();
        assert_eq!(created["data"]["parentId"], parent);

        // 自己不能当自己的父。
        let (status, body) = call(
            &fixture.router,
            "PATCH",
            format!("/api/business-units/{child}?tenant={tenant}"),
            Some(json!({ "parentId": child })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["code"], "invalid_parent");

        // 显式 null = 清空父单元。
        let (status, cleared) = call(
            &fixture.router,
            "PATCH",
            format!("/api/business-units/{child}?tenant={tenant}"),
            Some(json!({ "parentId": null })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{cleared}");
        assert!(cleared["data"]["parentId"].is_null());
    }
    /// 结构图：主机 ←→ 网段 ← 网域，主机 → 服务，全部按 tenant 收敛。
    #[tokio::test]
    async fn topology_links_networks_and_services() {
        use atlas_domain::{
            AddressFamily, BindingScope, Confidence, HostNetAssoc, NetworkDomain,
            NetworkDomainKind, NetworkLayer, NetworkSegment, ObservedAt, ProcessRuntimeState,
            RuntimeBinding, RuntimeObjectType, ServiceBoundary, ServiceEntity, ServiceInstance,
            ServiceType, ValidityWindow,
        };

        let fixture = fixture(1);
        let tenant = TenantId(fixture.tenant);
        let host_id = fixture.hosts[0];
        let now = chrono::Utc::now();

        let domain_id = Uuid::new_v4();
        let segment_id = Uuid::new_v4();
        let service_id = Uuid::new_v4();
        let instance_id = Uuid::new_v4();
        let process_id = Uuid::new_v4();

        AsyncCatalogStore::upsert_network_domain(
            &fixture.store,
            &NetworkDomain {
                network_domain_id: domain_id,
                tenant_id: tenant,
                environment_id: None,
                external_ref: None,
                name: "vpc-prod".to_string(),
                kind: NetworkDomainKind::Vpc,
                cidr: Some("10.0.0.0/16".to_string()),
                region: None,
                region_name: None,
                tags: None,
                description: None,
                cloud_account: None,
                stale_at: None,
                miss_count: 0,
                ingest_scope: None,
                created_at: now,
                updated_at: now,
            },
        )
        .await
        .unwrap();
        AsyncCatalogStore::upsert_network_segment(
            &fixture.store,
            &NetworkSegment {
                network_segment_id: segment_id,
                tenant_id: tenant,
                network_domain_id: Some(domain_id),
                environment_id: None,
                external_ref: None,
                name: "subnet-a".to_string(),
                cidr: Some("10.0.1.0/24".to_string()),
                gateway_ip: Some("10.0.1.1".to_string()),
                address_family: AddressFamily::Ipv4,
                region: None,
                region_name: None,
                zone: None,
                route_table_id: None,
                network_acl_id: None,
                tags: None,
                cloud_account: None,
                stale_at: None,
                miss_count: 0,
                ingest_scope: None,
                created_at: now,
                updated_at: now,
            },
        )
        .await
        .unwrap();
        AsyncRuntimeStore::upsert_host_net_assoc(
            &fixture.store,
            &HostNetAssoc {
                assoc_id: Uuid::new_v4(),
                tenant_id: tenant,
                host_id,
                network_segment_id: segment_id,
                ip_addr: "10.0.1.10".to_string(),
                iface_name: Some("eth0".to_string()),
                layer: NetworkLayer::Physical,
                network_interface_id: None,
                network_interface_external_ref: None,
                validity: ValidityWindow {
                    valid_from: now,
                    valid_to: None,
                },
                created_at: now,
                updated_at: now,
            },
        )
        .await
        .unwrap();

        AsyncCatalogStore::upsert_service(
            &fixture.store,
            &ServiceEntity {
                service_id,
                tenant_id: tenant,
                business_id: None,
                system_id: None,
                subsystem_id: None,
                name: "mysql".to_string(),
                namespace: None,
                service_type: ServiceType::Data,
                boundary: ServiceBoundary::Internal,
                provider: None,
                external_ref: None,
                created_at: now,
                updated_at: now,
            },
        )
        .await
        .unwrap();
        AsyncRuntimeStore::upsert_service_instance(
            &fixture.store,
            &ServiceInstance {
                instance_id,
                tenant_id: tenant,
                service_id,
                workload_id: None,
                started_at: now,
                ended_at: None,
                last_seen_at: now,
            },
        )
        .await
        .unwrap();
        AsyncRuntimeStore::upsert_process_runtime_state(
            &fixture.store,
            &ProcessRuntimeState {
                process_id,
                tenant_id: tenant,
                host_id,
                container_id: None,
                external_ref: None,
                pid: 4242,
                executable: "/usr/sbin/mysqld".to_string(),
                command_line: None,
                process_state: Some("running".to_string()),
                memory_rss_kib: Some(1024),
                started_at: now,
                observed_at: ObservedAt(now),
                stale_at: None,
                ingest_scope: None,
                identity: None,
                ppid: None,
                account: None,
                start_time: None,
                extended_fact_observed_at: None,
                extended_fact_command_id: None,
            },
        )
        .await
        .unwrap();
        AsyncRuntimeStore::upsert_runtime_binding(
            &fixture.store,
            &RuntimeBinding {
                binding_id: Uuid::new_v4(),
                instance_id,
                object_type: RuntimeObjectType::Process,
                object_id: process_id,
                scope: BindingScope::Observed,
                confidence: Confidence::High,
                source: "test".to_string(),
                validity: ValidityWindow {
                    valid_from: now,
                    valid_to: None,
                },
                created_at: now,
                updated_at: now,
            },
        )
        .await
        .unwrap();

        let unit_id = create_unit(&fixture.router, fixture.tenant, "结构单元", None).await;
        let (status, _) = assign(
            &fixture.router,
            fixture.tenant,
            &unit_id,
            "host",
            host_id,
            true,
        )
        .await;
        assert_eq!(status, StatusCode::OK);

        let (status, body) = call(
            &fixture.router,
            "GET",
            format!(
                "/api/business-units/{unit_id}/topology?tenant={}",
                fixture.tenant
            ),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");

        let nodes = body["data"]["nodes"].as_array().unwrap();
        let kinds: Vec<&str> = nodes
            .iter()
            .map(|node| node["kind"].as_str().unwrap())
            .collect();
        for kind in ["host", "service", "network_segment", "network_domain"] {
            assert!(kinds.contains(&kind), "缺 {kind} 节点：{kinds:?}");
        }
        let service = nodes.iter().find(|node| node["kind"] == "service").unwrap();
        assert_eq!(service["label"], "mysql");
        let segment = nodes
            .iter()
            .find(|node| node["kind"] == "network_segment")
            .unwrap();
        assert_eq!(segment["properties"]["domainName"], "vpc-prod");

        let edges = body["data"]["edges"].as_array().unwrap();
        let edge_kinds: Vec<&str> = edges
            .iter()
            .map(|edge| edge["kind"].as_str().unwrap())
            .collect();
        for kind in [
            "host_network_assoc",
            "network_domain_assoc",
            "host_service_assoc",
        ] {
            assert!(edge_kinds.contains(&kind), "缺 {kind} 边：{edge_kinds:?}");
        }
        // 边的两端必须都能在节点里找到。
        let ids: std::collections::BTreeSet<&str> = nodes
            .iter()
            .map(|node| node["id"].as_str().unwrap())
            .collect();
        for edge in edges {
            assert!(ids.contains(edge["source"].as_str().unwrap()));
            assert!(ids.contains(edge["target"].as_str().unwrap()));
        }

        let meta = &body["data"]["metadata"];
        assert_eq!(meta["hostCount"], 1);
        assert_eq!(meta["serviceCount"], 1);
        assert_eq!(meta["segmentCount"], 1);
        assert_eq!(meta["domainCount"], 1);
        assert_eq!(meta["truncated"], false);

        // 跨租户不可见。
        let (status, _) = call(
            &fixture.router,
            "GET",
            format!(
                "/api/business-units/{unit_id}/topology?tenant={}",
                Uuid::new_v4()
            ),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
}

/// 安全访问单元的行为契约：校验、成员生命周期、客户隔离、导入快照。
///
/// 与 `openapi_tests` 里那条「建单元 → 加主机 → 解析 → 退役」互补：
/// 这里专门盯**失败面**和**状态迁移**，因为那两类最容易静默退化。
#[cfg(test)]
mod secure_access_tests {
    use super::*;
    use atlas_domain::{
        BusinessMembership, BusinessTargetKind, BusinessUnit, BusinessUnitOrigin,
        BusinessUnitState, Confidence, HostInventory, HostNetAssoc, MembershipSource, NetworkLayer,
        TenantId, ValidityWindow,
    };
    use atlas_storage::{CatalogStore, RuntimeStore};
    use axum::body::Body;
    use axum::http::Request;
    use serde_json::{Value, json};
    use tower::util::ServiceExt;

    struct Fixture {
        router: axum::Router,
        store: atlas_storage::InMemoryTopologyStore,
        tenant: Uuid,
        host: Uuid,
    }

    /// 一台物理层主机 + 一个私网地址（`10.0.0.10`），供 host 成员解析。
    fn fixture() -> Fixture {
        let app = TopologyMonolith::new_in_memory();
        let TopologyMonolith::Memory(store) = &app else {
            panic!("expected memory store");
        };
        let store = store.clone();
        let tenant = Uuid::new_v4();
        let tenant_id = TenantId(tenant);
        let now = chrono::Utc::now();
        let host = Uuid::new_v4();
        CatalogStore::upsert_host(
            &store,
            &HostInventory {
                host_id: host,
                tenant_id,
                environment_id: None,
                host_name: "node-1".to_string(),
                machine_id: Some("machine-1".to_string()),
                hardware_uuid: None,
                cloud_instance_id: None,
                cloud_account: None,
                os_name: None,
                os_type: None,
                os_version: None,
                arch: None,
                cloud: None,
                created_at: now,
                last_inventory_at: now,
                stale_at: None,
                miss_count: 0,
                ingest_scope: None,
            },
        )
        .unwrap();
        RuntimeStore::upsert_host_net_assoc(
            &store,
            &HostNetAssoc {
                assoc_id: Uuid::new_v4(),
                tenant_id,
                host_id: host,
                network_segment_id: Uuid::new_v4(),
                ip_addr: "10.0.0.10".to_string(),
                iface_name: Some("eth0".to_string()),
                layer: NetworkLayer::Physical,
                network_interface_id: None,
                network_interface_external_ref: None,
                validity: ValidityWindow {
                    valid_from: now,
                    valid_to: None,
                },
                created_at: now,
                updated_at: now,
            },
        )
        .unwrap();
        Fixture {
            router: build_http_router(HttpAppState::new(app)),
            store,
            tenant,
            host,
        }
    }

    async fn call(
        router: &axum::Router,
        method: &'static str,
        uri: String,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder()
            .method(method)
            .uri(uri)
            .header("x-actor", "alice@example.com");
        let body = match body {
            Some(body) => {
                builder = builder.header("content-type", "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        let response = router
            .clone()
            .oneshot(builder.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let value = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        (status, value)
    }

    async fn create_unit(router: &axum::Router, tenant: Uuid, name: &str) -> String {
        let (status, created) = call(
            router,
            "POST",
            format!("/api/secure-access-units?tenant={tenant}"),
            Some(json!({ "name": name })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{created}");
        created["data"]["id"].as_str().unwrap().to_string()
    }

    fn effective_addrs(effective: &Value) -> Vec<String> {
        effective["data"]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|entry| entry["addr"].as_str().map(str::to_string))
            .collect()
    }

    fn export_addrs(item: &Value) -> Vec<String> {
        item["addrs"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|addr| addr.as_str().map(str::to_string))
            .collect()
    }

    #[tokio::test]
    async fn member_validation_rejects_bad_shapes_and_classes() {
        let fixture = fixture();
        let unit = create_unit(&fixture.router, fixture.tenant, "生产出口").await;
        let uri = format!("/api/secure-access-members?tenant={}", fixture.tenant);
        let cases = [
            (
                json!({ "unitId": unit, "targetKind": "bogus" }),
                "invalid_target_kind",
            ),
            (
                json!({ "unitId": unit, "targetKind": "host" }),
                "invalid_target",
            ),
            (
                json!({ "unitId": unit, "targetKind": "ip" }),
                "invalid_target",
            ),
            (
                json!({ "unitId": unit, "targetKind": "ip", "addr": "not-an-ip" }),
                "invalid_addr",
            ),
            (
                json!({ "unitId": unit, "targetKind": "cidr", "addr": "10.0.0.0" }),
                "invalid_addr",
            ),
            (
                json!({
                    "unitId": unit,
                    "targetKind": "ip",
                    "addr": "10.0.0.1",
                    "hostId": Uuid::new_v4()
                }),
                "invalid_target",
            ),
            (
                json!({
                    "unitId": unit,
                    "targetKind": "ip",
                    "addr": "10.0.0.1",
                    "addressClasses": ["bogus"]
                }),
                "invalid_address_class",
            ),
            (
                json!({
                    "unitId": unit,
                    "targetKind": "host",
                    "hostId": Uuid::new_v4()
                }),
                "unknown_host",
            ),
        ];
        for (body, code) in cases {
            let (status, response) =
                call(&fixture.router, "PUT", uri.clone(), Some(body.clone())).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{body} -> {response}");
            assert_eq!(response["code"], code, "{body} -> {response}");
        }
    }

    #[tokio::test]
    async fn member_lifecycle_revives_on_readd_and_exclude_hides_from_effective() {
        let fixture = fixture();
        let tenant = fixture.tenant;
        let unit = create_unit(&fixture.router, tenant, "生产出口").await;
        let members_uri = format!("/api/secure-access-members?tenant={tenant}");
        let effective_uri =
            format!("/api/secure-access-units/{unit}/effective-ips?tenant={tenant}");

        // 主机成员：默认只取私网，解析到观测地址。
        let (status, host_member) = call(
            &fixture.router,
            "PUT",
            members_uri.clone(),
            Some(json!({ "unitId": unit, "targetKind": "host", "hostId": fixture.host })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{host_member}");
        assert_eq!(host_member["data"]["addressClasses"], json!([]));

        // 手工 IP：原样纳入，来源 manual、类别 unknown。
        let (status, manual) = call(
            &fixture.router,
            "PUT",
            members_uri.clone(),
            Some(json!({ "unitId": unit, "targetKind": "ip", "addr": "203.0.113.7" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{manual}");
        let manual_id = manual["data"]["id"].as_str().unwrap().to_string();

        let (status, effective) = call(&fixture.router, "GET", effective_uri.clone(), None).await;
        assert_eq!(status, StatusCode::OK, "{effective}");
        let addrs = effective_addrs(&effective);
        assert!(addrs.iter().any(|addr| addr == "10.0.0.10"), "{effective}");
        assert!(
            addrs.iter().any(|addr| addr == "203.0.113.7"),
            "{effective}"
        );
        let manual_entry = effective["data"]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["addr"] == "203.0.113.7")
            .unwrap();
        assert_eq!(manual_entry["origin"], "manual");
        assert_eq!(manual_entry["addressClass"], "unknown");

        // 关闭：有效窗口收口，生效集合里消失。
        let (status, ack) = call(
            &fixture.router,
            "DELETE",
            format!("/api/secure-access-members/{manual_id}?tenant={tenant}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{ack}");
        assert_eq!(ack["data"]["closed"], true);
        let (status, effective) = call(&fixture.router, "GET", effective_uri.clone(), None).await;
        assert_eq!(status, StatusCode::OK, "{effective}");
        assert!(
            !effective_addrs(&effective)
                .iter()
                .any(|a| a == "203.0.113.7")
        );

        // 手工再加同一身份：复用原行（id 不变），重新生效。
        let (status, revived) = call(
            &fixture.router,
            "PUT",
            members_uri.clone(),
            Some(json!({ "unitId": unit, "targetKind": "ip", "addr": "203.0.113.7" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{revived}");
        // 关闭会把行从「开放成员」查询里排除，因此重新加入是新窗口、新 id。
        assert_ne!(
            revived["data"]["id"].as_str().unwrap(),
            manual_id.as_str(),
            "关闭后的行不再参与身份匹配，重新加入是新窗口"
        );
        let (status, effective) = call(&fixture.router, "GET", effective_uri.clone(), None).await;
        assert_eq!(status, StatusCode::OK, "{effective}");
        assert!(
            effective_addrs(&effective)
                .iter()
                .any(|a| a == "203.0.113.7")
        );

        // 剔除：显示为 excluded，且不进生效集合。
        let (status, extra) = call(
            &fixture.router,
            "PUT",
            members_uri.clone(),
            Some(json!({ "unitId": unit, "targetKind": "ip", "addr": "198.51.100.9" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{extra}");
        let extra_id = extra["data"]["id"].as_str().unwrap().to_string();
        let (status, excluded) = call(
            &fixture.router,
            "POST",
            format!("/api/secure-access-members/{extra_id}/exclude?tenant={tenant}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{excluded}");
        assert_eq!(excluded["data"]["state"], "excluded");
        let (status, effective) = call(&fixture.router, "GET", effective_uri, None).await;
        assert_eq!(status, StatusCode::OK, "{effective}");
        assert!(
            !effective_addrs(&effective)
                .iter()
                .any(|a| a == "198.51.100.9")
        );
    }

    #[tokio::test]
    async fn pinning_freezes_the_effective_snapshot() {
        let fixture = fixture();
        let tenant = fixture.tenant;
        let unit_id = create_unit(&fixture.router, tenant, "生产出口").await;
        let effective_uri =
            format!("/api/secure-access-units/{unit_id}/effective-ips?tenant={tenant}");
        let pin_uri = format!("/api/secure-access-units/{unit_id}/pin?tenant={tenant}");
        let members_uri = format!("/api/secure-access-members?tenant={tenant}");

        let (status, _) = call(
            &fixture.router,
            "PUT",
            members_uri.clone(),
            Some(json!({ "unitId": unit_id, "targetKind": "ip", "addr": "203.0.113.7" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);

        // 未确认：pinned 先按实时解析（mode=live）。
        let (status, effective) = call(&fixture.router, "GET", effective_uri.clone(), None).await;
        assert_eq!(status, StatusCode::OK, "{effective}");
        assert_eq!(effective["data"]["mode"], "live");
        assert_eq!(effective_addrs(&effective), vec!["203.0.113.7"]);

        // 确认：固化当前集合。
        let (status, pinned) = call(&fixture.router, "POST", pin_uri.clone(), None).await;
        assert_eq!(status, StatusCode::OK, "{pinned}");
        assert_eq!(effective_addrs(&pinned), vec!["203.0.113.7"]);
        let pinned_at = pinned["data"]["resolvedAt"].as_str().unwrap().to_string();

        // 成员再变也不会自动改快照；GET 返回确认时刻。
        let (status, _) = call(
            &fixture.router,
            "PUT",
            members_uri,
            Some(json!({ "unitId": unit_id, "targetKind": "ip", "addr": "198.51.100.9" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (status, effective) = call(&fixture.router, "GET", effective_uri.clone(), None).await;
        assert_eq!(status, StatusCode::OK, "{effective}");
        assert_eq!(effective["data"]["mode"], "pinned");
        assert_eq!(effective_addrs(&effective), vec!["203.0.113.7"]);
        assert_eq!(effective["data"]["resolvedAt"], pinned_at.as_str());

        // `mode=live` 预览：实时解析能看到新成员，但不替换已确认快照。
        let (status, live) = call(
            &fixture.router,
            "GET",
            format!("{effective_uri}&mode=live"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{live}");
        assert_eq!(live["data"]["mode"], "live");
        let live_addrs = effective_addrs(&live);
        assert!(live_addrs.iter().any(|a| a == "203.0.113.7"));
        assert!(live_addrs.iter().any(|a| a == "198.51.100.9"));

        // 再次确认：快照跟上当前解析结果。
        let (status, repinned) = call(&fixture.router, "POST", pin_uri.clone(), None).await;
        assert_eq!(status, StatusCode::OK, "{repinned}");
        let addrs = effective_addrs(&repinned);
        assert!(addrs.iter().any(|a| a == "203.0.113.7"));
        assert!(addrs.iter().any(|a| a == "198.51.100.9"));

        // 退役单元不能 pin。
        let (status, _) = call(
            &fixture.router,
            "POST",
            format!("/api/secure-access-units/{unit_id}/retire?tenant={tenant}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (status, body) = call(&fixture.router, "POST", pin_uri, None).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["code"], "secure_access_unit_retired");

        // tracking 模式没有「确认快照」这回事。
        let (status, tracking) = call(
            &fixture.router,
            "POST",
            format!("/api/secure-access-units?tenant={tenant}"),
            Some(json!({ "name": "跟踪单元", "evalMode": "tracking" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{tracking}");
        let tracking_id = tracking["data"]["id"].as_str().unwrap();
        let (status, body) = call(
            &fixture.router,
            "POST",
            format!("/api/secure-access-units/{tracking_id}/pin?tenant={tenant}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["code"], "secure_access_unit_not_pinned");
    }

    #[tokio::test]
    async fn export_returns_every_unit_with_effective_ips() {
        let fixture = fixture();
        let tenant = fixture.tenant;
        let members_uri = format!("/api/secure-access-members?tenant={tenant}");

        // A：pinned 单元，手工地址 + 已确认快照。
        let prod = create_unit(&fixture.router, tenant, "A 生产出口").await;
        let (status, _) = call(
            &fixture.router,
            "PUT",
            members_uri.clone(),
            Some(json!({ "unitId": prod, "targetKind": "ip", "addr": "203.0.113.7" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (status, _) = call(
            &fixture.router,
            "POST",
            format!("/api/secure-access-units/{prod}/pin?tenant={tenant}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        // 确认后再加一条成员：快照不该动，默认导出也看不到它。
        let (status, _) = call(
            &fixture.router,
            "PUT",
            members_uri.clone(),
            Some(json!({ "unitId": prod, "targetKind": "ip", "addr": "203.0.113.8" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);

        // B：tracking 单元，实时解析。
        let (status, tracking) = call(
            &fixture.router,
            "POST",
            format!("/api/secure-access-units?tenant={tenant}"),
            Some(json!({ "name": "B 跟踪单元", "evalMode": "tracking" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{tracking}");
        let tracking_id = tracking["data"]["id"].as_str().unwrap().to_string();
        let (status, _) = call(
            &fixture.router,
            "PUT",
            members_uri,
            Some(json!({ "unitId": tracking_id, "targetKind": "ip", "addr": "198.51.100.9" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);

        // C：退役单元 → 导出空地址列表。
        let retired = create_unit(&fixture.router, tenant, "C 已退役").await;
        let (status, _) = call(
            &fixture.router,
            "POST",
            format!("/api/secure-access-units/{retired}/retire?tenant={tenant}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);

        let (status, export) = call(
            &fixture.router,
            "GET",
            format!("/api/secure-access-units/export?tenant={tenant}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{export}");
        let units = export["data"]["units"].as_array().unwrap();
        let names: Vec<&str> = units
            .iter()
            .filter_map(|unit| unit["name"].as_str())
            .collect();
        assert_eq!(
            names,
            vec!["A 生产出口", "B 跟踪单元", "C 已退役"],
            "按名称排序"
        );
        // 导出项 = 稳定 id + 展示名 + 状态 + 地址，不带口径/溯源字段。
        let mut keys: Vec<&str> = units[0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(keys, vec!["addrs", "id", "name", "state"], "{export}");

        let by_name = |name: &str| {
            units
                .iter()
                .find(|unit| unit["name"] == name)
                .unwrap_or_else(|| panic!("missing {name}: {export}"))
        };
        let prod_item = by_name("A 生产出口");
        assert_eq!(prod_item["id"], prod.as_str(), "id 是稳定标识");
        assert_eq!(prod_item["state"], "active");
        assert_eq!(
            export_addrs(prod_item),
            vec!["203.0.113.7"],
            "pinned 单元只给已确认快照"
        );

        let tracking_item = by_name("B 跟踪单元");
        assert_eq!(tracking_item["id"], tracking_id.as_str());
        assert_eq!(export_addrs(tracking_item), vec!["198.51.100.9"]);

        let retired_item = by_name("C 已退役");
        assert_eq!(retired_item["id"], retired.as_str());
        assert_eq!(retired_item["state"], "retired");
        assert!(export_addrs(retired_item).is_empty(), "退役单元导出空列表");

        // mode=live：连 pinned 单元也按实时解析（能看到确认后新加的地址），退役仍为空。
        let (status, live) = call(
            &fixture.router,
            "GET",
            format!("/api/secure-access-units/export?tenant={tenant}&mode=live"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{live}");
        let live_units = live["data"]["units"].as_array().unwrap();
        let live_prod = live_units
            .iter()
            .find(|unit| unit["name"] == "A 生产出口")
            .unwrap();
        assert_eq!(
            export_addrs(live_prod),
            vec!["203.0.113.7", "203.0.113.8"],
            "mode=live 看到当前成员"
        );
        let live_retired = live_units
            .iter()
            .find(|unit| unit["name"] == "C 已退役")
            .unwrap();
        assert!(export_addrs(live_retired).is_empty());

        // 只接受 live：给别的值直接 400，避免把快照误当成预览。
        let (status, body) = call(
            &fixture.router,
            "GET",
            format!("/api/secure-access-units/export?tenant={tenant}&mode=pinned"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["code"], "invalid_mode");
    }

    async fn get_with_etag(
        router: &axum::Router,
        uri: String,
        etag: Option<&str>,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder().method("GET").uri(uri);
        if let Some(etag) = etag {
            builder = builder.header("etag", etag);
        }
        let response = router
            .clone()
            .oneshot(builder.body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let value = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        (status, value)
    }

    /// ZTNA 资产模型：系统 → 环境（单元）→ 主机，外加手动地址与 etag/304。
    #[tokio::test]
    async fn ztna_asset_model_exports_system_environment_and_host() {
        let fixture = fixture();
        let tenant = fixture.tenant;
        let systems_uri = format!("/api/secure-access-systems?tenant={tenant}");
        let units_uri = format!("/api/secure-access-units?tenant={tenant}");
        let members_uri = format!("/api/secure-access-members?tenant={tenant}");

        // 系统：同名冲突 → 409。
        let (status, system) = call(
            &fixture.router,
            "POST",
            systems_uri.clone(),
            Some(json!({ "name": "订单系统" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{system}");
        let system_id = system["data"]["id"].as_str().unwrap().to_string();
        let (status, body) = call(
            &fixture.router,
            "POST",
            systems_uri.clone(),
            Some(json!({ "name": " 订单系统 " })),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["code"], "secure_access_system_name_conflict");

        // 环境（单元）挂系统；成员是 fixture 里的主机。
        let (status, unit) = call(
            &fixture.router,
            "POST",
            units_uri.clone(),
            Some(json!({ "name": "生产环境", "systemId": system_id, "code": "prod-ops" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{unit}");
        assert_eq!(unit["data"]["systemId"], system_id.as_str());
        let unit_id = unit["data"]["id"].as_str().unwrap().to_string();
        let (status, _) = call(
            &fixture.router,
            "PUT",
            members_uri.clone(),
            Some(json!({ "unitId": unit_id, "targetKind": "host", "hostId": fixture.host })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);

        // 未归系统的环境 + 字面地址。
        let (status, loose) = call(
            &fixture.router,
            "POST",
            units_uri.clone(),
            Some(json!({ "name": "临时出口" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{loose}");
        let loose_id = loose["data"]["id"].as_str().unwrap().to_string();
        let (status, _) = call(
            &fixture.router,
            "PUT",
            members_uri,
            Some(json!({ "unitId": loose_id, "targetKind": "ip", "addr": "203.0.113.7" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);

        // 退役的环境不导出。
        let (status, retired) = call(
            &fixture.router,
            "POST",
            units_uri,
            Some(json!({ "name": "旧环境", "systemId": system_id })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{retired}");
        let retired_id = retired["data"]["id"].as_str().unwrap().to_string();
        let (status, _) = call(
            &fixture.router,
            "POST",
            format!("/api/secure-access-units/{retired_id}/retire?tenant={tenant}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);

        let export_uri = format!("/api/export/ztna/asset-model?tenant={tenant}");
        let (status, model) = get_with_etag(&fixture.router, export_uri.clone(), None).await;
        assert_eq!(status, StatusCode::OK, "{model}");
        assert_eq!(model["schema_version"], 2);
        let etag = model["snapshot_etag"].as_str().unwrap().to_string();

        let nodes = model["nodes"].as_array().unwrap();
        let node_ids: Vec<&str> = nodes
            .iter()
            .map(|node| node["base"]["id"].as_str().unwrap())
            .collect();
        assert!(
            node_ids.contains(&format!("sys:{system_id}").as_str()),
            "{model}"
        );
        assert!(node_ids.contains(&"sau:prod-ops"));
        assert!(node_ids.contains(&format!("host:{}", fixture.host).as_str()));
        assert!(node_ids.contains(&format!("sau:{loose_id}:addrs").as_str()));
        assert!(!node_ids.contains(&format!("sau:{retired_id}").as_str()));

        let by_id = |id: &str| {
            nodes
                .iter()
                .find(|node| node["base"]["id"] == id)
                .unwrap_or_else(|| panic!("missing {id}: {model}"))
        };
        let sys_node = by_id(&format!("sys:{system_id}"));
        assert_eq!(sys_node["asset_kind"], "application");
        assert_eq!(sys_node["base"]["name"], "订单系统");
        let host_node = by_id(&format!("host:{}", fixture.host));
        assert_eq!(host_node["asset_kind"], "infrastructure");
        assert_eq!(host_node["infra_type"], "node");
        assert_eq!(host_node["ips"], json!(["10.0.0.10"]));
        let addrs_node = by_id(&format!("sau:{loose_id}:addrs"));
        assert_eq!(addrs_node["infra_type"], "technology_service");
        assert_eq!(addrs_node["ips"], json!(["203.0.113.7"]));

        let edges = model["edges"].as_array().unwrap();
        let has_edge = |source: String, target: String, kind: &str| {
            edges.iter().any(|edge| {
                edge["source"] == source.as_str()
                    && edge["target"] == target.as_str()
                    && edge["kind"] == kind
            })
        };
        assert!(has_edge(
            format!("sys:{system_id}"),
            "sau:prod-ops".to_string(),
            "aggregates"
        ));
        assert!(has_edge(
            "sau:prod-ops".to_string(),
            format!("host:{}", fixture.host),
            "deployed_on"
        ));
        assert!(has_edge(
            format!("sau:{loose_id}"),
            format!("sau:{loose_id}:addrs"),
            "depends_on"
        ));

        // etag 命中 → 304；内容不变时 etag 稳定。
        let (status, _) = get_with_etag(&fixture.router, export_uri.clone(), Some(&etag)).await;
        assert_eq!(status, StatusCode::NOT_MODIFIED);
        let (status, again) = get_with_etag(&fixture.router, export_uri.clone(), None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(again["snapshot_etag"], etag.as_str(), "内容不变，etag 稳定");

        // 加成员 → etag 变化。
        let (status, _) = call(
            &fixture.router,
            "PUT",
            format!("/api/secure-access-members?tenant={tenant}"),
            Some(json!({ "unitId": unit_id, "targetKind": "ip", "addr": "198.51.100.9" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (status, changed) = get_with_etag(&fixture.router, export_uri, Some(&etag)).await;
        assert_eq!(status, StatusCode::OK);
        assert_ne!(changed["snapshot_etag"], etag.as_str());

        // 系统退役：还有生效单元挂载 → 409。
        let (status, body) = call(
            &fixture.router,
            "POST",
            format!("/api/secure-access-systems/{system_id}/retire?tenant={tenant}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["code"], "secure_access_system_has_units");
    }

    #[tokio::test]
    async fn corrupt_pinned_snapshot_fails_loudly_but_live_preview_still_works() {
        let fixture = fixture();
        let tenant = fixture.tenant;
        let unit_id = create_unit(&fixture.router, tenant, "生产出口").await;
        let unit_uuid = Uuid::parse_str(&unit_id).unwrap();
        let effective_uri =
            format!("/api/secure-access-units/{unit_id}/effective-ips?tenant={tenant}");

        let (status, _) = call(
            &fixture.router,
            "PUT",
            format!("/api/secure-access-members?tenant={tenant}"),
            Some(json!({ "unitId": unit_id, "targetKind": "ip", "addr": "203.0.113.7" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (status, _) = call(
            &fixture.router,
            "POST",
            format!("/api/secure-access-units/{unit_id}/pin?tenant={tenant}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);

        // 把已确认快照写坏：读 pinned 必须报错，不能静默变成实时集合。
        let mut unit = CatalogStore::get_secure_access_unit(&fixture.store, unit_uuid)
            .unwrap()
            .unwrap();
        unit.pinned_snapshot = Some(json!({ "oops": "not an array" }));
        CatalogStore::upsert_secure_access_unit(&fixture.store, &unit).unwrap();

        let (status, body) = call(&fixture.router, "GET", effective_uri.clone(), None).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
        assert_eq!(body["code"], "secure_access_snapshot_invalid");

        // 排障通道：显式 `mode=live` 不碰快照。
        let (status, live) = call(
            &fixture.router,
            "GET",
            format!("{effective_uri}&mode=live"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{live}");
        assert_eq!(live["data"]["mode"], "live");
        assert!(effective_addrs(&live).iter().any(|a| a == "203.0.113.7"));

        // 非法 mode。
        let (status, body) = call(
            &fixture.router,
            "GET",
            format!("{effective_uri}&mode=bogus"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["code"], "invalid_mode");

        // tracking 单元没有 pinned 快照，请求 pinned 应当拒绝。
        let (status, tracking) = call(
            &fixture.router,
            "POST",
            format!("/api/secure-access-units?tenant={tenant}"),
            Some(json!({ "name": "跟踪单元", "evalMode": "tracking" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{tracking}");
        let tracking_id = tracking["data"]["id"].as_str().unwrap();
        let (status, body) = call(
            &fixture.router,
            "GET",
            format!(
                "/api/secure-access-units/{tracking_id}/effective-ips?tenant={tenant}&mode=pinned"
            ),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["code"], "mode_not_supported");
    }

    #[tokio::test]
    async fn unit_names_may_repeat_per_tenant() {
        let fixture = fixture();
        let tenant = fixture.tenant;
        let create_uri = format!("/api/secure-access-units?tenant={tenant}");

        let (status, first) = call(
            &fixture.router,
            "POST",
            create_uri.clone(),
            Some(json!({ "name": "线上" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{first}");
        let first_id = first["data"]["id"].as_str().unwrap().to_string();

        // 同名（含空白 / 大小写变体）允许多个。
        for name in [" 线上 ", "线上"] {
            let (status, body) = call(
                &fixture.router,
                "POST",
                create_uri.clone(),
                Some(json!({ "name": name })),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{body}");
        }

        let (status, other) = call(
            &fixture.router,
            "POST",
            create_uri,
            Some(json!({ "name": "生产" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{other}");
        let other_id = other["data"]["id"].as_str().unwrap();

        // 编辑成已存在的名称也允许。
        let (status, body) = call(
            &fixture.router,
            "PATCH",
            format!("/api/secure-access-units/{other_id}?tenant={tenant}"),
            Some(json!({ "name": "线上" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let (status, body) = call(
            &fixture.router,
            "PATCH",
            format!("/api/secure-access-units/{first_id}?tenant={tenant}"),
            Some(json!({ "name": " 线上 " })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    #[tokio::test]
    async fn units_and_members_are_tenant_scoped() {
        let fixture = fixture();
        let unit = create_unit(&fixture.router, fixture.tenant, "生产出口").await;
        let other = Uuid::new_v4();

        let (status, body) = call(
            &fixture.router,
            "GET",
            format!("/api/secure-access-units/{unit}?tenant={other}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
        assert_eq!(body["code"], "secure_access_unit_not_found");

        let (status, body) = call(
            &fixture.router,
            "PUT",
            format!("/api/secure-access-members?tenant={other}"),
            Some(json!({ "unitId": unit, "targetKind": "ip", "addr": "10.0.0.1" })),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

        let (status, list) = call(
            &fixture.router,
            "GET",
            format!("/api/secure-access-units?tenant={other}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{list}");
        assert!(list["data"]["units"].as_array().unwrap().is_empty());

        let (status, body) = call(
            &fixture.router,
            "GET",
            format!("/api/secure-access-units/{unit}/effective-ips?tenant={other}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    }

    #[tokio::test]
    async fn importing_from_business_unit_revives_closed_but_excluded_stays_suppressed() {
        let fixture = fixture();
        let tenant = fixture.tenant;
        let tenant_id = TenantId(tenant);
        let now = chrono::Utc::now();
        let business_unit_id = Uuid::new_v4();
        CatalogStore::upsert_business_unit(
            &fixture.store,
            &BusinessUnit {
                business_unit_id,
                tenant_id,
                source_system: None,
                external_id: None,
                origin: BusinessUnitOrigin::Manual,
                parent_id: None,
                name: "研发部".to_string(),
                state: BusinessUnitState::Active,
                created_at: now,
                updated_at: now,
            },
        )
        .unwrap();
        CatalogStore::upsert_business_membership(
            &fixture.store,
            &BusinessMembership {
                membership_id: Uuid::new_v4(),
                tenant_id,
                business_unit_id,
                target_kind: BusinessTargetKind::Host,
                target_id: fixture.host,
                source: MembershipSource::Manual,
                source_system: None,
                confidence: Confidence::High,
                is_primary: true,
                allocation_weight: None,
                derived_from_kind: None,
                derived_from_id: None,
                rule: None,
                validity: ValidityWindow {
                    valid_from: now,
                    valid_to: None,
                },
                created_at: now,
                updated_at: now,
            },
        )
        .unwrap();

        let unit = create_unit(&fixture.router, tenant, "生产出口").await;
        let import_uri =
            format!("/api/secure-access-units/import-from-business-unit?tenant={tenant}");
        let import_body = json!({ "unitId": unit, "businessUnitId": business_unit_id });

        let (status, first) = call(
            &fixture.router,
            "POST",
            import_uri.clone(),
            Some(import_body.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{first}");
        assert_eq!(first["data"]["imported"], 1, "{first}");
        assert_eq!(first["data"]["skipped"], 0, "{first}");

        let (status, second) = call(
            &fixture.router,
            "POST",
            import_uri.clone(),
            Some(import_body.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{second}");
        assert_eq!(second["data"]["imported"], 0);
        assert_eq!(second["data"]["skipped"], 1);

        // 关闭导入成员后，身份行仍在，重新导入必须继续跳过（不会复活）。
        let (status, detail) = call(
            &fixture.router,
            "GET",
            format!("/api/secure-access-units/{unit}?tenant={tenant}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{detail}");
        let member_id = detail["data"]["members"].as_array().unwrap()[0]["id"]
            .as_str()
            .unwrap()
            .to_string();
        let (status, _) = call(
            &fixture.router,
            "DELETE",
            format!("/api/secure-access-members/{member_id}?tenant={tenant}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);

        // 关闭（移出）只收口有效窗口：行不再算「开放成员」，重新导入会新建一条。
        let (status, third) = call(
            &fixture.router,
            "POST",
            import_uri.clone(),
            Some(import_body.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{third}");
        assert_eq!(third["data"]["imported"], 1, "{third}");
        assert_eq!(third["data"]["skipped"], 0, "{third}");

        // 剔除（excluded）保留开放行，才会真正抑制重新导入。
        let (status, detail) = call(
            &fixture.router,
            "GET",
            format!("/api/secure-access-units/{unit}?tenant={tenant}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{detail}");
        let open_member_id = detail["data"]["members"].as_array().unwrap()[0]["id"]
            .as_str()
            .unwrap()
            .to_string();
        let (status, excluded) = call(
            &fixture.router,
            "POST",
            format!("/api/secure-access-members/{open_member_id}/exclude?tenant={tenant}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{excluded}");
        assert_eq!(excluded["data"]["state"], "excluded");

        let (status, fourth) = call(&fixture.router, "POST", import_uri, Some(import_body)).await;
        assert_eq!(status, StatusCode::OK, "{fourth}");
        assert_eq!(fourth["data"]["imported"], 0, "{fourth}");
        assert_eq!(fourth["data"]["skipped"], 1, "{fourth}");
    }
}

#[cfg(test)]
mod external_address_tests {
    use super::*;
    use atlas_storage::CloudNetworkStore;
    use axum::body::Body;
    use axum::http::Request;
    use serde_json::{Value, json};
    use tower::util::ServiceExt;

    fn seed_address(
        store: &atlas_storage::InMemoryTopologyStore,
        tenant: TenantId,
        id: Uuid,
        ip: &str,
        family: &str,
        kind: &str,
        external_ref: Option<&str>,
        stale: bool,
        ts: chrono::DateTime<chrono::Utc>,
    ) {
        let doc = json!({
            "public_address_id": id.to_string(),
            "tenant_id": tenant.0.to_string(),
            "identity_key": format!("key-{ip}-{id}"),
            "address": ip,
            "address_family": family,
            "address_kind": kind,
            "status": "bound",
            "provider": "tencentcloud",
            "external_ref": external_ref,
            "created_at": ts,
            "updated_at": ts,
            "last_inventory_at": ts,
            "stale_at": if stale { Some(ts) } else { None },
        });
        let parsed: atlas_domain::PublicAddress = serde_json::from_value(doc).expect("address");
        CloudNetworkStore::upsert_cloud_document(
            store,
            CloudTable::PublicAddress,
            id,
            tenant,
            &serde_json::to_string(&parsed).expect("json"),
            ts,
            ts,
        )
        .expect("upsert address");
    }

    fn seed_binding_with(
        store: &atlas_storage::InMemoryTopologyStore,
        tenant: TenantId,
        address_id: Uuid,
        target_type: &str,
        stale: bool,
        closed: bool,
        ts: chrono::DateTime<chrono::Utc>,
    ) {
        let id = Uuid::new_v4();
        let doc = json!({
            "binding_id": id.to_string(),
            "tenant_id": tenant.0.to_string(),
            "public_address_id": address_id.to_string(),
            "target_resource_type": target_type,
            "target_external_ref": format!("target-{id}"),
            "observed_at": ts,
            "validity": {
                "valid_from": ts,
                "valid_to": if closed { Some(ts) } else { None },
            },
            "created_at": ts,
            "updated_at": ts,
            "stale_at": if stale { Some(ts) } else { None },
        });
        let parsed: atlas_domain::PublicAddressBinding =
            serde_json::from_value(doc).expect("binding");
        CloudNetworkStore::upsert_cloud_document(
            store,
            CloudTable::PublicAddressBinding,
            id,
            tenant,
            &serde_json::to_string(&parsed).expect("json"),
            ts,
            ts,
        )
        .expect("upsert binding");
    }

    /// 当前未封口的绑定（正常活跃行）。
    fn seed_binding(
        store: &atlas_storage::InMemoryTopologyStore,
        tenant: TenantId,
        address_id: Uuid,
        target_type: &str,
        stale: bool,
        ts: chrono::DateTime<chrono::Utc>,
    ) {
        seed_binding_with(store, tenant, address_id, target_type, stale, false, ts);
    }

    /// 已封口的历史绑定（`validity.valid_to` 非空）。
    fn seed_closed_binding(
        store: &atlas_storage::InMemoryTopologyStore,
        tenant: TenantId,
        address_id: Uuid,
        target_type: &str,
        ts: chrono::DateTime<chrono::Utc>,
    ) {
        seed_binding_with(store, tenant, address_id, target_type, false, true, ts);
    }

    #[tokio::test]
    async fn external_addresses_export_dedupes_sorts_and_infers_sharing() {
        let store = atlas_storage::InMemoryTopologyStore::default();
        let tenant = TenantId(Uuid::new_v4());
        let base = chrono::DateTime::parse_from_rfc3339("2026-12-28T07:00:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        let later = chrono::DateTime::parse_from_rfc3339("2026-12-28T08:30:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc);

        // EIP 单一主机绑定 → dedicated。
        let eip_id = Uuid::new_v4();
        seed_address(
            &store,
            tenant,
            eip_id,
            "203.0.113.10",
            "Ipv4",
            "eip",
            Some("eip-1"),
            false,
            base,
        );
        seed_binding(&store, tenant, eip_id, "host", false, base);

        // 多绑定 → shared。
        let multi_id = Uuid::new_v4();
        seed_address(
            &store,
            tenant,
            multi_id,
            "203.0.113.11",
            "Ipv4",
            "eip",
            Some("eip-2"),
            false,
            base,
        );
        seed_binding(&store, tenant, multi_id, "host", false, base);
        seed_binding(&store, tenant, multi_id, "network_interface", false, base);

        // 同 IP 两条记录：按 (external_ref, id) 取 eip-0，sharing 取更保守的 shared。
        let dup_eip = Uuid::new_v4();
        seed_address(
            &store,
            tenant,
            dup_eip,
            "203.0.113.12",
            "Ipv4",
            "eip",
            Some("eip-0"),
            false,
            base,
        );
        seed_binding(&store, tenant, dup_eip, "host", false, base);
        let dup_nat = Uuid::new_v4();
        seed_address(
            &store,
            tenant,
            dup_nat,
            "203.0.113.12",
            "Ipv4",
            "nat_public_ip",
            Some("nat-0"),
            false,
            base,
        );

        // stale binding 忽略，剩余单一主机绑定 → dedicated。
        let stale_binding_id = Uuid::new_v4();
        seed_address(
            &store,
            tenant,
            stale_binding_id,
            "203.0.113.13",
            "Ipv4",
            "eni_public_ip",
            Some("eni-1"),
            false,
            base,
        );
        seed_binding(&store, tenant, stale_binding_id, "host", false, base);
        seed_binding(&store, tenant, stale_binding_id, "host", true, base);

        // NAT 网关地址 → shared（同时 latest observed_at）。
        let nat_id = Uuid::new_v4();
        seed_address(
            &store,
            tenant,
            nat_id,
            "203.0.113.50",
            "Ipv4",
            "nat_public_ip",
            Some("nat-1"),
            false,
            later,
        );
        seed_binding(&store, tenant, nat_id, "nat_gateway", false, later);

        // 换绑后的当前绑定（旧已封口 + 新 open）→ 只算当前那条，仍 dedicated。
        let rebound_id = Uuid::new_v4();
        seed_address(
            &store,
            tenant,
            rebound_id,
            "203.0.113.14",
            "Ipv4",
            "eip",
            Some("eip-rebound"),
            false,
            base,
        );
        seed_closed_binding(&store, tenant, rebound_id, "host", base);
        seed_binding(&store, tenant, rebound_id, "network_interface", false, base);

        // 只有已封口的历史绑定 → 无当前绑定 → unknown。
        let closed_only_id = Uuid::new_v4();
        seed_address(
            &store,
            tenant,
            closed_only_id,
            "203.0.113.15",
            "Ipv4",
            "eip",
            Some("eip-closed-only"),
            false,
            base,
        );
        seed_closed_binding(&store, tenant, closed_only_id, "host", base);

        // 已退役的地址与 IPv6 地址都不导出。
        let stale_id = Uuid::new_v4();
        seed_address(
            &store,
            tenant,
            stale_id,
            "203.0.113.99",
            "Ipv4",
            "eip",
            Some("eip-stale"),
            true,
            base,
        );
        let v6_id = Uuid::new_v4();
        seed_address(
            &store,
            tenant,
            v6_id,
            "2001:db8::1",
            "Ipv6",
            "eip",
            Some("eip-v6"),
            false,
            base,
        );
        // 无绑定的 EIP → unknown。
        let unbound_id = Uuid::new_v4();
        seed_address(
            &store,
            tenant,
            unbound_id,
            "203.0.113.60",
            "Ipv4",
            "eip",
            Some("eip-unbound"),
            false,
            base,
        );

        let app = TopologyMonolith::Memory(store);
        let router = build_http_router(HttpAppState::new(app));
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/export/external-addresses?tenant={}",
                        tenant.0
                    ))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body: Value = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(body["schema"], "wist.external_addresses/v1");
        assert_eq!(body["observed_at"], "2026-12-28T08:30:00Z");
        let addresses = body["addresses"].as_array().expect("addresses");
        let ips: Vec<&str> = addresses
            .iter()
            .map(|address| address["ip"].as_str().unwrap())
            .collect();
        assert_eq!(
            ips,
            vec![
                "203.0.113.10",
                "203.0.113.11",
                "203.0.113.12",
                "203.0.113.13",
                "203.0.113.14",
                "203.0.113.15",
                "203.0.113.50",
                "203.0.113.60"
            ]
        );
        let by_ip = |ip: &str| {
            addresses
                .iter()
                .find(|address| address["ip"] == ip)
                .unwrap_or_else(|| panic!("missing {ip}"))
        };
        let dedicated = by_ip("203.0.113.10");
        assert_eq!(dedicated["family"], "v4");
        assert_eq!(dedicated["kind"], "eip");
        assert_eq!(dedicated["sharing"], "dedicated");
        assert_eq!(dedicated["external_ref"], "eip-1");
        assert_eq!(dedicated["provider"], "tencentcloud");

        assert_eq!(by_ip("203.0.113.11")["sharing"], "shared");

        let merged = by_ip("203.0.113.12");
        assert_eq!(merged["sharing"], "shared");
        assert_eq!(merged["external_ref"], "eip-0");
        assert_eq!(merged["kind"], "eip");

        assert_eq!(by_ip("203.0.113.13")["sharing"], "dedicated");
        assert_eq!(by_ip("203.0.113.14")["sharing"], "dedicated");
        assert_eq!(by_ip("203.0.113.15")["sharing"], "unknown");
        assert_eq!(by_ip("203.0.113.50")["sharing"], "shared");
        assert_eq!(by_ip("203.0.113.60")["sharing"], "unknown");

        // 空租户：空列表 + observed_at 为当前时刻。
        let other = Uuid::new_v4();
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/export/external-addresses?tenant={other}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body: Value = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(body["addresses"], json!([]));
        assert!(body["observed_at"].as_str().unwrap().ends_with('Z'));

        // 缺 tenant：多客户部署必须带客户号。
        let response = router
            .oneshot(
                Request::builder()
                    .uri("/api/export/external-addresses")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body: Value = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(body["code"], "tenant_required");
    }
}
