//! 安全相关共享库（Linux `.so`）只读查询接口。
//!
//! 与软件资产接口（`/api/software*`）同构：主机视图、跨主机聚合、按库看主机、
//! 跨主机部署位。区别在于共享库的身份是 `(host_id, real_path)`，且 `loaded`
//! 是三态（`true` / `false` / `unknown`）。

use std::collections::{BTreeMap, BTreeSet};

use atlas_domain::{LibraryInstance, LibraryLoadState, LibraryScanSummary, TenantId};
use atlas_storage::{AsyncCatalogStore, AsyncSoftwareStore, Page};
use axum::{
    Json,
    extract::{Path as AxumPath, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::TopologyMonolith;
use crate::cli::parse_uuid_arg;
use crate::platform;

use super::{HttpAppState, host_platform_map, json_error, tenant_error};

/// 跨主机共享库清单一次最多扫多少条现役实例。
///
/// 单机最多 256 条（agentd 的 `listing_cap`），这个上限约覆盖 195 台满配主机；
/// 碰到上限时响应里 `truncated = true`，页面必须显式提示。
const MAX_LIBRARY_SCAN: u32 = 50_000;

// ── 主机视图 ───────────────────────────────────────────────

#[derive(Debug, Clone, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct HostLibraryListQuery {
    limit: Option<u32>,
    offset: Option<u32>,
    tenant: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct HostLibraryListHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: HostLibraryListHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct HostLibraryListHttpView {
    host_id: Uuid,
    host_name: String,
    /// 这台主机的平台（`linux` / `macos` / `windows`）；老快照无 `os.type` 时为 `null`。
    platform: Option<String>,
    libraries: Vec<LibraryInstanceHttpItem>,
    /// 最近一次扫描摘要；没采过共享库时为 `null`。
    scan: Option<LibraryScanHttpItem>,
    limit: u32,
    offset: u32,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct LibraryInstanceHttpItem {
    library_id: Uuid,
    name: String,
    path: String,
    real_path: String,
    category: String,
    arch: Option<String>,
    size_bytes: Option<i64>,
    package_name: Option<String>,
    version: Option<String>,
    version_source: String,
    /// `true` / `false` / `unknown`（`/proc` 视图不完整时是 `unknown`）。
    loaded: String,
    loaded_process_count: Option<i64>,
    loaded_by: Vec<String>,
    first_seen_at: String,
    last_seen_at: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct LibraryScanHttpItem {
    count: i64,
    digest: Option<String>,
    truncated: bool,
    listing_cap: Option<i64>,
    ldconfig_status: String,
    proc_maps_status: String,
    package_index_status: String,
    observed_at: String,
    updated_at: String,
}

fn library_instance_item(instance: &LibraryInstance) -> LibraryInstanceHttpItem {
    LibraryInstanceHttpItem {
        library_id: instance.library_id,
        name: instance.name.clone(),
        path: instance.path.clone(),
        real_path: instance.real_path.clone(),
        category: instance.category.clone(),
        arch: instance.arch.clone(),
        size_bytes: instance.size_bytes,
        package_name: instance.package_name.clone(),
        version: instance.version.clone(),
        version_source: instance.version_source.clone(),
        loaded: instance.loaded.as_str().to_string(),
        loaded_process_count: instance.loaded_process_count,
        loaded_by: instance.loaded_by.clone(),
        first_seen_at: instance.first_seen_at.to_rfc3339(),
        last_seen_at: instance.last_seen_at.to_rfc3339(),
    }
}

fn library_scan_item(scan: &LibraryScanSummary) -> LibraryScanHttpItem {
    LibraryScanHttpItem {
        count: scan.count,
        digest: scan.digest.clone(),
        truncated: scan.truncated,
        listing_cap: scan.listing_cap,
        ldconfig_status: scan.ldconfig_status.clone(),
        proc_maps_status: scan.proc_maps_status.clone(),
        package_index_status: scan.package_index_status.clone(),
        observed_at: scan.observed_at.to_rfc3339(),
        updated_at: scan.updated_at.to_rfc3339(),
    }
}

#[utoipa::path(
    get,
    path = "/api/hosts/{id}/libraries",
    tag = "topology",
    summary = "一台主机上采集到的安全相关共享库（白名单）",
    params(("id" = String, Path, description = "主机 UUID"), HostLibraryListQuery),
    responses(
        (status = 200, description = "主机上的共享库实例与最近扫描摘要", body = HostLibraryListHttpEnvelope),
        (status = 400, description = "id 不是合法 UUID"),
        (status = 404, description = "主机不存在或不属于这个客户"),
    )
)]
pub(super) async fn get_host_libraries(
    State(state): State<HttpAppState>,
    AxumPath(host_id): AxumPath<String>,
    Query(query): Query<HostLibraryListQuery>,
) -> Response {
    let host_id = match parse_uuid_arg(&host_id) {
        Ok(host_id) => host_id,
        Err(err) => return json_error(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let limit = query.limit.unwrap_or(200).clamp(1, 500);
    let offset = query.offset.unwrap_or(0);
    let resolved = match state.resolve(query.tenant.as_deref()) {
        Ok(resolved) => resolved,
        Err(err) => return tenant_error(err),
    };

    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            host_libraries_response(store.clone(), host_id, resolved.tenant, limit, offset).await
        }
        TopologyMonolith::PostgresMock(store) => {
            host_libraries_response(store.clone(), host_id, resolved.tenant, limit, offset).await
        }
        TopologyMonolith::PostgresLive(store) => {
            host_libraries_response(store.clone(), host_id, resolved.tenant, limit, offset).await
        }
    }
}

async fn host_libraries_response<S>(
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
    if let Some(tenant) = tenant
        && host.tenant_id != tenant
    {
        return json_error(StatusCode::NOT_FOUND, format!("host {host_id} not found"));
    }

    let rows =
        match AsyncSoftwareStore::list_libraries_for_host(&store, host_id, Page { limit, offset })
            .await
        {
            Ok(rows) => rows,
            Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
        };
    let scan = match AsyncSoftwareStore::get_library_scan(&store, host_id).await {
        Ok(scan) => scan,
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    };
    (
        StatusCode::OK,
        Json(HostLibraryListHttpEnvelope {
            status: "ok",
            data: HostLibraryListHttpView {
                host_id,
                platform: platform::platform_of_host(&host).map(str::to_string),
                host_name: host.host_name,
                libraries: rows.iter().map(library_instance_item).collect(),
                scan: scan.as_ref().map(library_scan_item),
                limit,
                offset,
            },
        }),
    )
        .into_response()
}

// ── 跨主机聚合 ─────────────────────────────────────────────

#[derive(Debug, Clone, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct LibraryGroupListQuery {
    /// 按库名 / 包名 / 路径 / 版本过滤（大小写不敏感的子串）。
    q: Option<String>,
    /// 类别过滤：`crypto` / `ssh` / `network` / `compression` / `xml` /
    /// `auth` / `image` / `database` / `regex`。
    category: Option<String>,
    /// 加载状态过滤：`true` / `false` / `unknown`（大小写不敏感）。
    loaded: Option<String>,
    /// 平台过滤：`linux` / `macos` / `windows`（大小写不敏感）。
    platform: Option<String>,
    limit: Option<u32>,
    offset: Option<u32>,
    tenant: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct LibraryGroupListHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: LibraryGroupListHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct LibraryGroupListHttpView {
    libraries: Vec<LibraryGroupHttpItem>,
    /// 聚合后的总条数（分页前）。
    total: usize,
    limit: u32,
    offset: u32,
    /// 扫到了上限：本次聚合不是全量。页面必须显式提示。
    truncated: bool,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct LibraryGroupHttpItem {
    key: String,
    name: String,
    package_name: Option<String>,
    categories: Vec<String>,
    host_count: usize,
    loaded_host_count: usize,
    /// 这些主机分布在哪些平台（`linux` / `macos` / `windows`，按字母序）。
    platforms: Vec<String>,
    versions: Vec<LibraryVersionCountHttpItem>,
    last_seen_at: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct LibraryVersionCountHttpItem {
    version: String,
    host_count: usize,
}

struct LibraryGroupAcc {
    key: String,
    name: String,
    package_name: Option<String>,
    hosts: BTreeSet<Uuid>,
    loaded_hosts: BTreeSet<Uuid>,
    categories: BTreeSet<String>,
    platforms: BTreeSet<&'static str>,
    versions: BTreeMap<String, BTreeSet<Uuid>>,
    last_seen_at: chrono::DateTime<chrono::Utc>,
}

fn library_key(instance: &LibraryInstance) -> String {
    instance.name.trim().to_lowercase()
}

fn parse_loaded_filter(raw: Option<&str>) -> Result<Option<LibraryLoadState>, String> {
    let Some(raw) = raw.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    match raw.to_ascii_lowercase().as_str() {
        "true" => Ok(Some(LibraryLoadState::Loaded)),
        "false" => Ok(Some(LibraryLoadState::NotLoaded)),
        "unknown" => Ok(Some(LibraryLoadState::Unknown)),
        other => Err(format!(
            "loaded `{other}` is invalid (expected true, false or unknown)"
        )),
    }
}

fn library_matches(
    instance: &LibraryInstance,
    q: Option<&str>,
    category: Option<&str>,
    loaded: Option<LibraryLoadState>,
) -> bool {
    if let Some(category) = category.map(str::trim).filter(|value| !value.is_empty())
        && !instance.category.eq_ignore_ascii_case(category)
    {
        return false;
    }
    if let Some(loaded) = loaded
        && instance.loaded != loaded
    {
        return false;
    }
    if let Some(q) = q.map(str::trim).filter(|value| !value.is_empty()) {
        let needle = q.to_lowercase();
        let haystack = format!(
            "{} {} {} {} {}",
            instance.name,
            instance.path,
            instance.real_path,
            instance.package_name.as_deref().unwrap_or_default(),
            instance.version.as_deref().unwrap_or_default(),
        )
        .to_lowercase();
        if !haystack.contains(&needle) {
            return false;
        }
    }
    true
}

fn aggregate_libraries(
    instances: &[LibraryInstance],
    q: Option<&str>,
    category: Option<&str>,
    loaded: Option<LibraryLoadState>,
    host_platforms: &BTreeMap<Uuid, Option<&'static str>>,
) -> Vec<LibraryGroupAcc> {
    let mut groups: BTreeMap<String, LibraryGroupAcc> = BTreeMap::new();
    for instance in instances {
        if !library_matches(instance, q, category, loaded) {
            continue;
        }
        let key = library_key(instance);
        if key.is_empty() {
            continue;
        }
        let entry = groups
            .entry(key.clone())
            .or_insert_with(|| LibraryGroupAcc {
                key: key.clone(),
                name: instance.name.clone(),
                package_name: None,
                hosts: BTreeSet::new(),
                loaded_hosts: BTreeSet::new(),
                categories: BTreeSet::new(),
                platforms: BTreeSet::new(),
                versions: BTreeMap::new(),
                last_seen_at: instance.last_seen_at,
            });
        if entry.package_name.is_none() {
            entry.package_name = instance.package_name.clone();
        }
        entry.hosts.insert(instance.host_id);
        if let Some(Some(platform)) = host_platforms.get(&instance.host_id) {
            entry.platforms.insert(platform);
        }
        if instance.loaded == LibraryLoadState::Loaded {
            entry.loaded_hosts.insert(instance.host_id);
        }
        entry.categories.insert(instance.category.clone());
        let version = instance
            .version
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

    let mut groups: Vec<LibraryGroupAcc> = groups.into_values().collect();
    groups.sort_by(|left, right| {
        right
            .hosts
            .len()
            .cmp(&left.hosts.len())
            .then(left.key.cmp(&right.key))
    });
    groups
}

fn library_group_item(group: &LibraryGroupAcc) -> LibraryGroupHttpItem {
    let mut versions: Vec<LibraryVersionCountHttpItem> = group
        .versions
        .iter()
        .map(|(version, hosts)| LibraryVersionCountHttpItem {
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
    LibraryGroupHttpItem {
        key: group.key.clone(),
        name: group.name.clone(),
        package_name: group.package_name.clone(),
        categories: group.categories.iter().cloned().collect(),
        host_count: group.hosts.len(),
        loaded_host_count: group.loaded_hosts.len(),
        platforms: group
            .platforms
            .iter()
            .map(|value| value.to_string())
            .collect(),
        versions,
        last_seen_at: group.last_seen_at.to_rfc3339(),
    }
}

#[utoipa::path(
    get,
    path = "/api/libraries",
    tag = "topology",
    summary = "按共享库看机器（跨主机聚合）",
    params(LibraryGroupListQuery),
    responses(
        (status = 200, description = "共享库清单（按机器数降序）", body = LibraryGroupListHttpEnvelope),
        (status = 400, description = "loaded 不是 true / false / unknown"),
    )
)]
pub(super) async fn get_library_groups(
    State(state): State<HttpAppState>,
    Query(query): Query<LibraryGroupListQuery>,
) -> Response {
    let loaded = match parse_loaded_filter(query.loaded.as_deref()) {
        Ok(loaded) => loaded,
        Err(message) => return json_error(StatusCode::BAD_REQUEST, message),
    };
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
            library_groups_response(
                store.clone(),
                resolved.tenant,
                query.q.as_deref(),
                query.category.as_deref(),
                loaded,
                platform,
                limit,
                offset,
            )
            .await
        }
        TopologyMonolith::PostgresMock(store) => {
            library_groups_response(
                store.clone(),
                resolved.tenant,
                query.q.as_deref(),
                query.category.as_deref(),
                loaded,
                platform,
                limit,
                offset,
            )
            .await
        }
        TopologyMonolith::PostgresLive(store) => {
            library_groups_response(
                store.clone(),
                resolved.tenant,
                query.q.as_deref(),
                query.category.as_deref(),
                loaded,
                platform,
                limit,
                offset,
            )
            .await
        }
    }
}

async fn library_groups_response<S>(
    store: S,
    tenant: Option<TenantId>,
    q: Option<&str>,
    category: Option<&str>,
    loaded: Option<LibraryLoadState>,
    platform: Option<&'static str>,
    limit: u32,
    offset: u32,
) -> Response
where
    S: AsyncSoftwareStore + AsyncCatalogStore,
{
    let host_platforms = match host_platform_map(&store).await {
        Ok(map) => map,
        Err(message) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, message),
    };
    let rows = match AsyncSoftwareStore::list_live_libraries(
        &store,
        Page {
            limit: MAX_LIBRARY_SCAN + 1,
            offset: 0,
        },
    )
    .await
    {
        Ok(rows) => rows,
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    };
    let rows: Vec<LibraryInstance> = rows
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
    let truncated = rows.len() as u32 > MAX_LIBRARY_SCAN;
    let scanned = &rows[..rows.len().min(MAX_LIBRARY_SCAN as usize)];
    let groups = aggregate_libraries(scanned, q, category, loaded, &host_platforms);
    let total = groups.len();
    let libraries: Vec<LibraryGroupHttpItem> = groups
        .iter()
        .skip(offset as usize)
        .take(limit as usize)
        .map(library_group_item)
        .collect();
    (
        StatusCode::OK,
        Json(LibraryGroupListHttpEnvelope {
            status: "ok",
            data: LibraryGroupListHttpView {
                libraries,
                total,
                limit,
                offset,
                truncated,
            },
        }),
    )
        .into_response()
}

// ── 某个库出现在哪些机器上 ─────────────────────────────────

#[derive(Debug, Clone, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct LibraryHostListQuery {
    /// 共享库键（`LibraryGroupHttpItem.key`，即小写化的 soname），大小写不敏感。
    key: String,
    /// 平台过滤：`linux` / `macos` / `windows`（大小写不敏感）。
    platform: Option<String>,
    limit: Option<u32>,
    offset: Option<u32>,
    tenant: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct LibraryHostListHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: LibraryHostListHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct LibraryHostListHttpView {
    key: String,
    name: String,
    package_name: Option<String>,
    hosts: Vec<LibraryHostHttpItem>,
    total: usize,
    limit: u32,
    offset: u32,
    truncated: bool,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct LibraryHostHttpItem {
    host_id: Uuid,
    host_name: String,
    /// 这台主机的平台（`linux` / `macos` / `windows`）；老快照无 `os.type` 时为 `null`。
    platform: Option<String>,
    library_id: Uuid,
    name: String,
    path: String,
    real_path: String,
    category: String,
    package_name: Option<String>,
    version: Option<String>,
    loaded: String,
    loaded_process_count: Option<i64>,
    loaded_by: Vec<String>,
    last_seen_at: String,
}

#[utoipa::path(
    get,
    path = "/api/libraries/hosts",
    tag = "topology",
    summary = "某个共享库出现在哪些机器上",
    params(LibraryHostListQuery),
    responses(
        (status = 200, description = "持有该共享库的机器", body = LibraryHostListHttpEnvelope),
        (status = 400, description = "key 为空"),
    )
)]
pub(super) async fn get_library_hosts(
    State(state): State<HttpAppState>,
    Query(query): Query<LibraryHostListQuery>,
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
            library_hosts_response(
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
            library_hosts_response(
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
            library_hosts_response(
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

async fn library_hosts_response<S>(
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
    let rows = match AsyncSoftwareStore::list_live_libraries(
        &store,
        Page {
            limit: MAX_LIBRARY_SCAN + 1,
            offset: 0,
        },
    )
    .await
    {
        Ok(rows) => rows,
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    };
    let rows: Vec<LibraryInstance> = rows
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
    let truncated = rows.len() as u32 > MAX_LIBRARY_SCAN;
    let scanned = &rows[..rows.len().min(MAX_LIBRARY_SCAN as usize)];
    let mut matching: Vec<&LibraryInstance> = scanned
        .iter()
        .filter(|instance| library_key(instance) == key)
        .collect();
    matching.sort_by(|left, right| {
        left.host_id
            .cmp(&right.host_id)
            .then(left.name.cmp(&right.name))
            .then(left.real_path.cmp(&right.real_path))
    });

    let name = matching
        .first()
        .map(|instance| instance.name.clone())
        .unwrap_or_else(|| key.to_string());
    let package_name = matching
        .iter()
        .find_map(|instance| instance.package_name.clone());
    let total = matching.len();
    let page: Vec<&LibraryInstance> = matching
        .iter()
        .skip(offset as usize)
        .take(limit as usize)
        .copied()
        .collect();

    let hosts: Vec<LibraryHostHttpItem> = page
        .iter()
        .map(|instance| LibraryHostHttpItem {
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
            library_id: instance.library_id,
            name: instance.name.clone(),
            path: instance.path.clone(),
            real_path: instance.real_path.clone(),
            category: instance.category.clone(),
            package_name: instance.package_name.clone(),
            version: instance.version.clone(),
            loaded: instance.loaded.as_str().to_string(),
            loaded_process_count: instance.loaded_process_count,
            loaded_by: instance.loaded_by.clone(),
            last_seen_at: instance.last_seen_at.to_rfc3339(),
        })
        .collect();

    (
        StatusCode::OK,
        Json(LibraryHostListHttpEnvelope {
            status: "ok",
            data: LibraryHostListHttpView {
                key: key.to_string(),
                name,
                package_name,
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

// ── 跨主机部署位 ───────────────────────────────────────────

#[derive(Debug, Clone, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct LibraryDeploymentListQuery {
    /// 按库名 / 包名 / 路径 / 版本过滤（大小写不敏感的子串）。
    q: Option<String>,
    /// 类别过滤。
    category: Option<String>,
    /// 加载状态过滤：`true` / `false` / `unknown`。
    loaded: Option<String>,
    /// 只看某台主机上的共享库。
    host_id: Option<String>,
    limit: Option<u32>,
    offset: Option<u32>,
    tenant: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct LibraryDeploymentListHttpEnvelope {
    #[schema(value_type = String)]
    status: &'static str,
    data: LibraryDeploymentListHttpView,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct LibraryDeploymentListHttpView {
    deployments: Vec<LibraryDeploymentHttpItem>,
    total: usize,
    limit: u32,
    offset: u32,
    truncated: bool,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct LibraryDeploymentHttpItem {
    library_id: Uuid,
    host_id: Uuid,
    host_name: String,
    name: String,
    path: String,
    real_path: String,
    category: String,
    arch: Option<String>,
    size_bytes: Option<i64>,
    package_name: Option<String>,
    version: Option<String>,
    version_source: String,
    loaded: String,
    loaded_process_count: Option<i64>,
    loaded_by: Vec<String>,
    last_seen_at: String,
}

#[utoipa::path(
    get,
    path = "/api/libraries/deployments",
    tag = "topology",
    summary = "跨主机共享库部署位（路径 / 版本 / 加载状态）",
    params(LibraryDeploymentListQuery),
    responses(
        (status = 200, description = "共享库部署位列表", body = LibraryDeploymentListHttpEnvelope),
        (status = 400, description = "host_id 不是合法 UUID 或 loaded 非法"),
    )
)]
pub(super) async fn get_library_deployments(
    State(state): State<HttpAppState>,
    Query(query): Query<LibraryDeploymentListQuery>,
) -> Response {
    let limit = query.limit.unwrap_or(200).clamp(1, 500);
    let offset = query.offset.unwrap_or(0);
    let loaded = match parse_loaded_filter(query.loaded.as_deref()) {
        Ok(loaded) => loaded,
        Err(message) => return json_error(StatusCode::BAD_REQUEST, message),
    };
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

    match &resolved.app {
        TopologyMonolith::Memory(store) => {
            library_deployments_response(
                store.clone(),
                resolved.tenant,
                query.q.as_deref(),
                query.category.as_deref(),
                loaded,
                host_id,
                limit,
                offset,
            )
            .await
        }
        TopologyMonolith::PostgresMock(store) => {
            library_deployments_response(
                store.clone(),
                resolved.tenant,
                query.q.as_deref(),
                query.category.as_deref(),
                loaded,
                host_id,
                limit,
                offset,
            )
            .await
        }
        TopologyMonolith::PostgresLive(store) => {
            library_deployments_response(
                store.clone(),
                resolved.tenant,
                query.q.as_deref(),
                query.category.as_deref(),
                loaded,
                host_id,
                limit,
                offset,
            )
            .await
        }
    }
}

async fn library_deployments_response<S>(
    store: S,
    tenant: Option<TenantId>,
    q: Option<&str>,
    category: Option<&str>,
    loaded: Option<LibraryLoadState>,
    host_id: Option<Uuid>,
    limit: u32,
    offset: u32,
) -> Response
where
    S: AsyncCatalogStore + AsyncSoftwareStore,
{
    let rows = match AsyncSoftwareStore::list_live_libraries(
        &store,
        Page {
            limit: MAX_LIBRARY_SCAN + 1,
            offset: 0,
        },
    )
    .await
    {
        Ok(rows) => rows,
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    };
    let rows: Vec<LibraryInstance> = rows
        .into_iter()
        .filter(|instance| match tenant {
            Some(tenant) => instance.tenant_id == tenant,
            None => true,
        })
        .filter(|instance| host_id.is_none_or(|host_id| instance.host_id == host_id))
        .filter(|instance| library_matches(instance, q, category, loaded))
        .collect();
    let truncated = rows.len() as u32 > MAX_LIBRARY_SCAN;
    let scanned = &rows[..rows.len().min(MAX_LIBRARY_SCAN as usize)];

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

    let mut deployments: Vec<LibraryDeploymentHttpItem> = scanned
        .iter()
        .map(|instance| LibraryDeploymentHttpItem {
            library_id: instance.library_id,
            host_id: instance.host_id,
            host_name: names
                .get(&instance.host_id)
                .cloned()
                .unwrap_or_else(|| instance.host_id.to_string()),
            name: instance.name.clone(),
            path: instance.path.clone(),
            real_path: instance.real_path.clone(),
            category: instance.category.clone(),
            arch: instance.arch.clone(),
            size_bytes: instance.size_bytes,
            package_name: instance.package_name.clone(),
            version: instance.version.clone(),
            version_source: instance.version_source.clone(),
            loaded: instance.loaded.as_str().to_string(),
            loaded_process_count: instance.loaded_process_count,
            loaded_by: instance.loaded_by.clone(),
            last_seen_at: instance.last_seen_at.to_rfc3339(),
        })
        .collect();
    deployments.sort_by(|left, right| {
        left.name
            .to_lowercase()
            .cmp(&right.name.to_lowercase())
            .then_with(|| left.host_name.cmp(&right.host_name))
            .then_with(|| left.real_path.cmp(&right.real_path))
    });

    let total = deployments.len();
    let page: Vec<LibraryDeploymentHttpItem> = deployments
        .into_iter()
        .skip(offset as usize)
        .take(limit as usize)
        .collect();
    (
        StatusCode::OK,
        Json(LibraryDeploymentListHttpEnvelope {
            status: "ok",
            data: LibraryDeploymentListHttpView {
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
