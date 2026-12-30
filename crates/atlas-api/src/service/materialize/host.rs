use std::collections::{BTreeMap, BTreeSet};

use atlas_domain::{
    BindingScope, BusinessCatalogCandidate, Confidence, HostAgentIdentity, HostCandidate,
    HostInventory, HostNetAssoc, HostRuntimeState, HostTelemetryCandidate, NetworkSegmentCandidate,
    ProcessRuntimeCandidate, ProcessRuntimeState, ProcessTelemetryCandidate,
    ResponsibilityAssignment, RuntimeBinding, RuntimeObjectType, ServiceEntity, ServiceInstance,
    SourceKind, Subject, SubjectCandidate, TenantId, ValidityWindow,
};
use atlas_storage::{
    AsyncCatalogStore, AsyncGovernanceStore, AsyncRuntimeStore, CatalogStore,
    InMemoryTopologyStore, Page, RuntimeStore, StorageResult,
};
use chrono::{DateTime, Utc};
use uuid::Uuid;

use super::{find_service_by_ref, find_service_by_ref_async, stable_uuid};
use crate::pipeline::{
    InMemoryCatalog, frame_host, host_net_assoc_for, materialize_host_network, remember_frame_host,
    resolve_host_candidate, resolve_network_candidate, unique_host_by_machine_id, upsert_segment,
};

/// 一次主机/网段物化的结果。
///
/// `host_ids` 是主机的「本次快照覆盖集」，交给退役清扫用 —— 只知道数量是没法比对
/// 「谁没出现」的。
#[derive(Debug, Default, Clone)]
pub(crate) struct MaterializedHosts {
    pub host_ids: BTreeSet<Uuid>,
    /// 本帧覆盖到的网段（与 host_ids 一样，退役比对要知道「谁出现了」）。
    pub network_segment_ids: BTreeSet<Uuid>,
    pub host_count: usize,
    pub network_count: usize,
    pub assoc_count: usize,
}

/// 写一条「主机 ↔ 网段」关联。
///
/// **不在这里封口其它关联**：一帧快照里同一台主机可能上报多条关联（eth0 + 多张
/// docker 网桥），它们**同时有效**。以前「写入一条就关掉该主机其它所有敞开的关联」
/// 会让同一帧里后写的那条把前一条的 `valid_to` 写成与 `valid_from` 相同的时刻，
/// 触发 `host_net_assoc_check`（要求 `valid_to > valid_from`），整帧被判失败。
/// 真实事故：多网卡主机（172.18/172.19 两张网桥）每份快照都被 503 拒绝，
/// `ingest_job` 照写，看板计数器却永远「无数据」。
///
/// 收口交给 [`close_superseded_host_net_assocs`]：一帧处理完，按本帧实际上报的
/// 关联集合封口「本帧没再出现」的旧关联（换 IP / 换子网 / 网卡消失都能收掉）。
fn upsert_host_net_assoc<S>(
    store: &S,
    catalog: &mut InMemoryCatalog,
    assoc: &HostNetAssoc,
) -> StorageResult<()>
where
    S: CatalogStore + RuntimeStore,
{
    store.upsert_host_net_assoc(assoc)?;
    replace_catalog_assoc(catalog, assoc.clone());
    Ok(())
}

async fn upsert_host_net_assoc_async<S>(
    store: &S,
    catalog: &mut InMemoryCatalog,
    assoc: &HostNetAssoc,
) -> StorageResult<()>
where
    S: AsyncCatalogStore + AsyncRuntimeStore,
{
    atlas_storage::AsyncRuntimeStore::upsert_host_net_assoc(store, assoc).await?;
    replace_catalog_assoc(catalog, assoc.clone());
    Ok(())
}

/// 一帧结束时收口：本帧该主机没再上报、但仍然敞开的关联 → 置 `valid_to`。
///
/// - `keep` 是本帧为这台主机写过的全部 `assoc_id`（多网卡就是多个）；
/// - 只封 `valid_from < now` 的行：与 `host_net_assoc_check` 对齐，任何情况下都
///   不写出 `valid_to == valid_from` 的零长度区间。
fn close_superseded_host_net_assocs<S>(
    store: &S,
    catalog: &mut InMemoryCatalog,
    host_id: Uuid,
    keep: &BTreeSet<Uuid>,
    now: DateTime<Utc>,
) -> StorageResult<()>
where
    S: CatalogStore + RuntimeStore,
{
    for mut existing in superseded_open_assocs(catalog, host_id, keep, now) {
        existing.validity.valid_to = Some(now);
        existing.updated_at = now;
        store.upsert_host_net_assoc(&existing)?;
        replace_catalog_assoc(catalog, existing);
    }
    Ok(())
}

async fn close_superseded_host_net_assocs_async<S>(
    store: &S,
    catalog: &mut InMemoryCatalog,
    host_id: Uuid,
    keep: &BTreeSet<Uuid>,
    now: DateTime<Utc>,
) -> StorageResult<()>
where
    S: AsyncCatalogStore + AsyncRuntimeStore,
{
    for mut existing in superseded_open_assocs(catalog, host_id, keep, now) {
        existing.validity.valid_to = Some(now);
        existing.updated_at = now;
        atlas_storage::AsyncRuntimeStore::upsert_host_net_assoc(store, &existing).await?;
        replace_catalog_assoc(catalog, existing);
    }
    Ok(())
}

/// 同一台主机上、本帧没再出现、仍然敞开、且允许封口的关联。
fn superseded_open_assocs(
    catalog: &InMemoryCatalog,
    host_id: Uuid,
    keep: &BTreeSet<Uuid>,
    now: DateTime<Utc>,
) -> Vec<HostNetAssoc> {
    catalog
        .host_net_assocs
        .iter()
        .filter(|existing| {
            existing.host_id == host_id
                && existing.validity.valid_to.is_none()
                // ENI 补全的关联由 NETWORK_INTERFACE 类型级门控统一封口，
                // 主机物化不能因为主机摘要里只有主 IP 就把它封掉（设计 §5.4.1）。
                && existing.network_interface_id().is_none()
                && !keep.contains(&existing.assoc_id)
                // 同一帧刚建的关联 valid_from == now；封它会写出零长度区间。
                && existing.validity.valid_from < now
        })
        .cloned()
        .collect()
}

fn replace_catalog_assoc(catalog: &mut InMemoryCatalog, assoc: HostNetAssoc) {
    if let Some(existing) = catalog
        .host_net_assocs
        .iter_mut()
        .find(|item| item.assoc_id == assoc.assoc_id)
    {
        *existing = assoc;
    } else {
        catalog.host_net_assocs.push(assoc);
    }
}

/// 连续多少份完整快照都没有这个子网，才判定它已被删除。与主机同一阈值。
pub(crate) const NETWORK_RETIRE_AFTER_COMPLETE_SNAPSHOTS: i64 = 3;

/// 端侧段「无人认领」多久之后允许退役。
///
/// 端侧没有账号级快照，段的死活只能看「有人报它」或「有现役主机挂着」。生产者
/// 彻底消失时（agent 卸载 / 主机下线 / 换了 scope）**永远不会再来一帧**替它退役 ——
/// 这就是兜底域里那些几个月前的 `/32` 一直挂着的原因。
///
/// 所以用时间去兜底：超过这个窗口、且没有任何现役主机关联的端侧段，才进入正常的
/// `NETWORK_RETIRE_AFTER_COMPLETE_SNAPSHOTS` 计数。慢的 agent 是几小时一帧，
/// 24h 已经是十倍余量；真被误判了也不丢东西 —— 下次上报会把它原样复活。
pub(crate) const EDGE_SEGMENT_IDLE_RETIRE_AFTER: chrono::Duration = chrono::Duration::hours(24);

fn full_page() -> Page {
    Page {
        limit: i32::MAX as u32,
        offset: 0,
    }
}

/// 子网退役清扫；顺带把「一个活子网都不剩」的域也标退役。
///
/// 域不单独上报（它只随段出现），所以用「域下还有没有活段」推导，避免再引入一套
/// 「域覆盖集」。代价是**没有子网的 VPC 永远不会退役** —— 少见，且方向安全。
///
/// `seen` 可以为空：那是「这个账号的子网全被删了」，正是最该退役的情形。
/// 「这一帧有没有观测网络」的判断在调用方（`sweep_stale_networks` 的 `reported` 闸）。
///
/// 注意与主机的**不对称**：`mark_stale_hosts` 遇到空集会整轮跳过（防采集器抽风），
/// 子网这里不跳 —— 空集在这里是有意义的事实，不是缺证据。
pub(crate) fn mark_stale_network_segments<S>(
    store: &S,
    tenant_id: TenantId,
    seen: &BTreeSet<Uuid>,
    account: Option<&str>,
    scope: &str,
    at: DateTime<Utc>,
) -> StorageResult<u64>
where
    S: CatalogStore + RuntimeStore,
{
    // 端侧段没有账号级快照可对齐：它的死活看「同一生产者写过、且已经没有现役主机挂着」，
    // 或者生产者已经超过空闲窗口没再露面（见 `EDGE_SEGMENT_IDLE_RETIRE_AFTER`）。
    // 云侧快照不需要这个查询。
    let open_segments: BTreeSet<Uuid> = if account.is_none() {
        store
            .list_open_assoc_segment_ids(tenant_id)?
            .into_iter()
            .collect()
    } else {
        BTreeSet::new()
    };
    let mut touched_domains: BTreeSet<Uuid> = BTreeSet::new();
    let mut retired_now: BTreeSet<Uuid> = BTreeSet::new();
    let mut newly_stale = 0;
    let listing = store.list_network_segments(tenant_id, full_page())?;
    for mut segment in listing.clone() {
        if seen.contains(&segment.network_segment_id) || segment.stale_at.is_some() {
            continue;
        }
        // 云侧：本账号的快照没看到它。
        // 端侧：同一主机（scope 按主机划分）不再报它，或生产者已经很久没露面，
        // 且没有任何现役主机挂着（段存在的前提就是有主机）。
        let cloud_owned =
            account.is_some_and(|account| segment.cloud_account.as_deref() == Some(account));
        let edge_owned = account.is_none()
            && segment.cloud_account.is_none()
            && (segment.ingest_scope.as_deref() == Some(scope)
                || at.signed_duration_since(segment.updated_at) >= EDGE_SEGMENT_IDLE_RETIRE_AFTER)
            && !open_segments.contains(&segment.network_segment_id);
        if !cloud_owned && !edge_owned {
            continue;
        }

        segment.miss_count += 1;
        if segment.miss_count >= NETWORK_RETIRE_AFTER_COMPLETE_SNAPSHOTS {
            segment.stale_at = Some(at);
            segment.updated_at = at;
            newly_stale += 1;
            retired_now.insert(segment.network_segment_id);
            if let Some(domain_id) = segment.network_domain_id {
                touched_domains.insert(domain_id);
            }
        }
        store.upsert_network_segment(&segment)?;
    }

    // 域不单独上报，只看「域下还有没有活段」。存活判断在**改前的快照**上做：
    // 本轮刚标记退役的段不算活（`retired_now`），改动前就已经 stale 的也不算。
    for domain_id in touched_domains {
        let has_live = listing.iter().any(|segment| {
            segment.network_domain_id == Some(domain_id)
                && segment.stale_at.is_none()
                && !retired_now.contains(&segment.network_segment_id)
        });
        if has_live {
            continue;
        }
        if let Some(mut domain) = store.get_network_domain(domain_id)?
            && domain.stale_at.is_none()
        {
            domain.stale_at = Some(at);
            domain.updated_at = at;
            store.upsert_network_domain(&domain)?;
        }
    }

    Ok(newly_stale)
}

pub(crate) async fn mark_stale_network_segments_async<S>(
    store: &S,
    tenant_id: TenantId,
    seen: &BTreeSet<Uuid>,
    account: Option<&str>,
    scope: &str,
    at: DateTime<Utc>,
) -> StorageResult<u64>
where
    S: AsyncCatalogStore + AsyncRuntimeStore,
{
    let open_segments: BTreeSet<Uuid> = if account.is_none() {
        store
            .list_open_assoc_segment_ids(tenant_id)
            .await?
            .into_iter()
            .collect()
    } else {
        BTreeSet::new()
    };
    let mut touched_domains: BTreeSet<Uuid> = BTreeSet::new();
    let mut retired_now: BTreeSet<Uuid> = BTreeSet::new();
    let mut newly_stale = 0;
    let listing = store.list_network_segments(tenant_id, full_page()).await?;
    for mut segment in listing.clone() {
        if seen.contains(&segment.network_segment_id) || segment.stale_at.is_some() {
            continue;
        }
        let cloud_owned =
            account.is_some_and(|account| segment.cloud_account.as_deref() == Some(account));
        let edge_owned = account.is_none()
            && segment.cloud_account.is_none()
            && (segment.ingest_scope.as_deref() == Some(scope)
                || at.signed_duration_since(segment.updated_at) >= EDGE_SEGMENT_IDLE_RETIRE_AFTER)
            && !open_segments.contains(&segment.network_segment_id);
        if !cloud_owned && !edge_owned {
            continue;
        }

        segment.miss_count += 1;
        if segment.miss_count >= NETWORK_RETIRE_AFTER_COMPLETE_SNAPSHOTS {
            segment.stale_at = Some(at);
            segment.updated_at = at;
            newly_stale += 1;
            retired_now.insert(segment.network_segment_id);
            if let Some(domain_id) = segment.network_domain_id {
                touched_domains.insert(domain_id);
            }
        }
        store.upsert_network_segment(&segment).await?;
    }

    for domain_id in touched_domains {
        let has_live = listing.iter().any(|segment| {
            segment.network_domain_id == Some(domain_id)
                && segment.stale_at.is_none()
                && !retired_now.contains(&segment.network_segment_id)
        });
        if has_live {
            continue;
        }
        if let Some(mut domain) = store.get_network_domain(domain_id).await?
            && domain.stale_at.is_none()
        {
            domain.stale_at = Some(at);
            domain.updated_at = at;
            store.upsert_network_domain(&domain).await?;
        }
    }

    Ok(newly_stale)
}

/// 网络域（云侧 VPC）落地。**必须在网段之前**：段靠域的稳定 ID 挂进去。
pub(crate) fn materialize_network_domains<S>(
    store: &S,
    catalog: &mut InMemoryCatalog,
    candidates: Vec<atlas_domain::NetworkDomainCandidate>,
    scope: &str,
    now: DateTime<Utc>,
) -> StorageResult<usize>
where
    S: CatalogStore,
{
    let count = candidates.len();
    for candidate in candidates {
        let id = crate::pipeline::ensure_cloud_network_domain(
            catalog,
            candidate.tenant_id,
            &candidate.external_ref,
            candidate.name.as_deref(),
            candidate.cidr.as_deref(),
            now,
        );
        // 看到了就复活（与主机/段的 stale 语义一致）。
        if let Some(domain) = catalog
            .network_domains
            .iter_mut()
            .find(|domain| domain.network_domain_id == id)
        {
            domain.cloud_account = candidate
                .cloud_account
                .clone()
                .or_else(|| domain.cloud_account.clone());
            // 云侧属性只在本帧真的带了的时候覆盖（与段同一口径）。
            if candidate.region.is_some() {
                domain.region = candidate.region.clone();
            }
            if candidate.region_name.is_some() {
                domain.region_name = candidate.region_name.clone();
            }
            if candidate.tags.is_some() {
                domain.tags = candidate.tags.clone();
            }
            domain.stale_at = None;
            domain.miss_count = 0;
            domain.ingest_scope = Some(scope.to_string());
            domain.updated_at = now;
        }
    }
    for domain in &catalog.network_domains {
        store.upsert_network_domain(domain)?;
    }
    Ok(count)
}

pub(crate) async fn materialize_network_domains_async<S>(
    store: &S,
    catalog: &mut InMemoryCatalog,
    candidates: Vec<atlas_domain::NetworkDomainCandidate>,
    scope: &str,
    now: DateTime<Utc>,
) -> StorageResult<usize>
where
    S: AsyncCatalogStore,
{
    let count = candidates.len();
    for candidate in candidates {
        let id = crate::pipeline::ensure_cloud_network_domain(
            catalog,
            candidate.tenant_id,
            &candidate.external_ref,
            candidate.name.as_deref(),
            candidate.cidr.as_deref(),
            now,
        );
        if let Some(domain) = catalog
            .network_domains
            .iter_mut()
            .find(|domain| domain.network_domain_id == id)
        {
            domain.cloud_account = candidate
                .cloud_account
                .clone()
                .or_else(|| domain.cloud_account.clone());
            // 云侧属性只在本帧真的带了的时候覆盖（与段同一口径）。
            if candidate.region.is_some() {
                domain.region = candidate.region.clone();
            }
            if candidate.region_name.is_some() {
                domain.region_name = candidate.region_name.clone();
            }
            if candidate.tags.is_some() {
                domain.tags = candidate.tags.clone();
            }
            domain.stale_at = None;
            domain.miss_count = 0;
            domain.ingest_scope = Some(scope.to_string());
            domain.updated_at = now;
        }
    }
    for domain in &catalog.network_domains {
        atlas_storage::AsyncCatalogStore::upsert_network_domain(store, domain).await?;
    }
    Ok(count)
}

pub(crate) fn materialize_candidates<S>(
    store: &S,
    catalog: &mut InMemoryCatalog,
    hosts: Vec<HostCandidate>,
    networks: Vec<NetworkSegmentCandidate>,
    now: DateTime<Utc>,
    scope: &str,
) -> StorageResult<MaterializedHosts>
where
    S: CatalogStore + RuntimeStore,
{
    let mut result = MaterializedHosts::default();
    // 本帧每台主机实际写过的关联；一帧结束才据此收口（多网卡不会互相封口）。
    let mut assocs_by_host: BTreeMap<Uuid, BTreeSet<Uuid>> = BTreeMap::new();

    for network_candidate in networks {
        // 段与域**独立落地**：云侧的 VPC / 子网没有 machine_id / host_name，
        // 解析不到主机。以前这种情况整段被跳过，等于云上网络结构一行都没入库。
        let network_resolution = resolve_network_candidate(catalog, &network_candidate, now);
        let mut segment = network_resolution.segment.clone();
        // 端侧帧只是在「同一个网段」上看到云侧子网（唯一 CIDR 认领）：
        // - 不能推进云子网的 presence —— 否则 agent 每 5 分钟把 `miss_count` 清零，
        //   云上删掉的子网永远退不了役；
        // - 也不改写它的 `ingest_scope` / 名字 / 归属（`resolve` 已原样返回）。
        let edge_touching_cloud =
            network_candidate.external_ref.is_none() && segment.cloud_account.is_some();
        // presence 与主机同一套：看到就复活，账号归属由云侧独占写。
        segment.cloud_account = network_candidate
            .cloud_account
            .clone()
            .or_else(|| segment.cloud_account.clone());
        if !edge_touching_cloud {
            segment.stale_at = None;
            segment.miss_count = 0;
            segment.ingest_scope = Some(scope.to_string());
            segment.updated_at = now;
        }
        upsert_segment(catalog, segment.clone());
        for domain in &catalog.network_domains {
            store.upsert_network_domain(domain)?;
        }
        store.upsert_network_segment(&segment)?;
        result
            .network_segment_ids
            .insert(segment.network_segment_id);
        result.network_count += 1;

        // 有地址、且能对上主机，才建「主机 ↔ 网段」关联。
        if network_candidate.ip_addr.is_none() {
            continue;
        }
        let Some(host_candidate) =
            resolve_host_candidate_for_network(&hosts, catalog, &network_candidate)
        else {
            continue;
        };

        let materialized =
            materialize_host_network(catalog, &host_candidate, &network_candidate, now);
        let mut host = materialized.host;
        mark_seen(&mut host, &host_candidate, scope, now);
        upsert_catalog_host(catalog, host.clone());
        remember_frame_host(catalog, &host_candidate, host.host_id);
        store.upsert_host(&host)?;
        record_agent_identity(store, &host_candidate, host.host_id, scope, now)?;
        store.upsert_network_segment(&materialized.segment)?;
        if let Some(assoc) = &materialized.assoc {
            upsert_host_net_assoc(store, catalog, assoc)?;
            assocs_by_host
                .entry(assoc.host_id)
                .or_default()
                .insert(assoc.assoc_id);
            result.assoc_count += 1;
        }
        result.host_ids.insert(host.host_id);
        result.host_count += 1;
    }

    for host_candidate in hosts {
        let host_resolution = resolve_host_candidate(catalog, &host_candidate, now);
        if result.host_ids.contains(&host_resolution.host.host_id) {
            continue;
        }

        let mut host = host_resolution.host;
        mark_seen(&mut host, &host_candidate, scope, now);
        upsert_catalog_host(catalog, host.clone());
        remember_frame_host(catalog, &host_candidate, host.host_id);
        store.upsert_host(&host)?;
        record_agent_identity(store, &host_candidate, host.host_id, scope, now)?;
        // 云侧主机带了私网 IP：把「它在哪个子网」建成关联。
        // 优先用 SubnetId，没有就按 CIDR 包含（最长前缀）兜底。
        if let Some(assoc) = host_net_assoc_for(catalog, &host_candidate, host.host_id, now) {
            upsert_host_net_assoc(store, catalog, &assoc)?;
            assocs_by_host
                .entry(assoc.host_id)
                .or_default()
                .insert(assoc.assoc_id);
            result.assoc_count += 1;
        }
        result.host_ids.insert(host.host_id);
        result.host_count += 1;
    }

    // 一帧结束才收口：本帧上报过的关联都算「仍在」，只有没再出现的旧关联封口。
    for (host_id, keep) in &assocs_by_host {
        close_superseded_host_net_assocs(store, catalog, *host_id, keep, now)?;
    }

    Ok(result)
}

pub(crate) async fn materialize_candidates_async<S>(
    store: &S,
    catalog: &mut InMemoryCatalog,
    hosts: Vec<HostCandidate>,
    networks: Vec<NetworkSegmentCandidate>,
    now: DateTime<Utc>,
    scope: &str,
) -> StorageResult<MaterializedHosts>
where
    S: AsyncCatalogStore + AsyncRuntimeStore,
{
    let mut result = MaterializedHosts::default();
    // 与 sync 路径同一口径：一帧结束才按「本帧上报过的关联集合」收口。
    let mut assocs_by_host: BTreeMap<Uuid, BTreeSet<Uuid>> = BTreeMap::new();

    for network_candidate in networks {
        let network_resolution = resolve_network_candidate(catalog, &network_candidate, now);
        // presence 与 sync 路径**必须逐字一致**：这条才是生产路径，sync 只给 CLI 用。
        // （真账号 smoke 踩过：只改了 sync，结果子网一行都没带 cloud_account / ingest_scope，
        //   退役清扫永远对它失效。）
        let mut segment = network_resolution.segment.clone();
        // 与 sync 路径同一套（见上面的说明）：端侧认领云子网时，不推进它的 presence、
        // 不改写它的 `ingest_scope`。
        let edge_touching_cloud =
            network_candidate.external_ref.is_none() && segment.cloud_account.is_some();
        segment.cloud_account = network_candidate
            .cloud_account
            .clone()
            .or_else(|| segment.cloud_account.clone());
        if !edge_touching_cloud {
            segment.stale_at = None;
            segment.miss_count = 0;
            segment.ingest_scope = Some(scope.to_string());
            segment.updated_at = now;
        }
        upsert_segment(catalog, segment.clone());
        for domain in &catalog.network_domains {
            atlas_storage::AsyncCatalogStore::upsert_network_domain(store, domain).await?;
        }
        atlas_storage::AsyncCatalogStore::upsert_network_segment(store, &segment).await?;
        result
            .network_segment_ids
            .insert(segment.network_segment_id);
        result.network_count += 1;

        if network_candidate.ip_addr.is_none() {
            continue;
        }
        let Some(host_candidate) =
            resolve_host_candidate_for_network(&hosts, catalog, &network_candidate)
        else {
            continue;
        };

        let materialized =
            materialize_host_network(catalog, &host_candidate, &network_candidate, now);
        let mut host = materialized.host;
        mark_seen(&mut host, &host_candidate, scope, now);
        upsert_catalog_host(catalog, host.clone());
        remember_frame_host(catalog, &host_candidate, host.host_id);
        atlas_storage::AsyncCatalogStore::upsert_host(store, &host).await?;
        record_agent_identity_async(store, &host_candidate, host.host_id, scope, now).await?;
        if let Some(assoc) = &materialized.assoc {
            upsert_host_net_assoc_async(store, catalog, assoc).await?;
            assocs_by_host
                .entry(assoc.host_id)
                .or_default()
                .insert(assoc.assoc_id);
            result.assoc_count += 1;
        }
        result.host_ids.insert(host.host_id);
        result.host_count += 1;
    }

    for host_candidate in hosts {
        let host_resolution = resolve_host_candidate(catalog, &host_candidate, now);
        if result.host_ids.contains(&host_resolution.host.host_id) {
            continue;
        }

        let mut host = host_resolution.host;
        mark_seen(&mut host, &host_candidate, scope, now);
        upsert_catalog_host(catalog, host.clone());
        remember_frame_host(catalog, &host_candidate, host.host_id);
        atlas_storage::AsyncCatalogStore::upsert_host(store, &host).await?;
        record_agent_identity_async(store, &host_candidate, host.host_id, scope, now).await?;
        if let Some(assoc) = host_net_assoc_for(catalog, &host_candidate, host.host_id, now) {
            upsert_host_net_assoc_async(store, catalog, &assoc).await?;
            assocs_by_host
                .entry(assoc.host_id)
                .or_default()
                .insert(assoc.assoc_id);
            result.assoc_count += 1;
        }
        result.host_ids.insert(host.host_id);
        result.host_count += 1;
    }

    for (host_id, keep) in &assocs_by_host {
        close_superseded_host_net_assocs_async(store, catalog, *host_id, keep, now).await?;
    }

    Ok(result)
}

pub(crate) fn resolve_host_candidate_for_network(
    hosts: &[HostCandidate],
    catalog: &InMemoryCatalog,
    network_candidate: &NetworkSegmentCandidate,
) -> Option<HostCandidate> {
    if let Some(machine_id) = network_candidate.machine_id.as_ref() {
        if let Some(host) = hosts
            .iter()
            .find(|host| host.machine_id.as_ref() == Some(machine_id))
        {
            return Some(host.clone());
        }

        if let Some(host) = catalog
            .hosts
            .iter()
            .find(|host| host.machine_id.as_ref() == Some(machine_id))
        {
            return Some(HostCandidate {
                tenant_id: host.tenant_id,
                environment_id: host.environment_id,
                source_kind: network_candidate.source_kind,
                external_ref: None,
                host_name: host.host_name.clone(),
                machine_id: host.machine_id.clone(),
                hardware_uuid: host.hardware_uuid.clone(),
                cloud_instance_id: host.cloud_instance_id.clone(),
                cloud_account: host.cloud_account.clone(),
                os_name: host.os_name.clone(),
                os_version: host.os_version.clone(),
                os_type: host.os_type.clone(),
                arch: host.arch.clone(),
                ip_addr: None,
                subnet_external_ref: None,
                cloud: host.cloud.clone(),
            });
        }
    }

    if let Some(host_name) = network_candidate.host_name.as_ref() {
        if let Some(host) = hosts.iter().find(|host| &host.host_name == host_name) {
            return Some(host.clone());
        }

        if let Some(host) = catalog
            .hosts
            .iter()
            .find(|host| &host.host_name == host_name)
        {
            return Some(HostCandidate {
                tenant_id: host.tenant_id,
                environment_id: host.environment_id,
                source_kind: network_candidate.source_kind,
                external_ref: None,
                host_name: host.host_name.clone(),
                machine_id: host.machine_id.clone(),
                hardware_uuid: host.hardware_uuid.clone(),
                cloud_instance_id: host.cloud_instance_id.clone(),
                cloud_account: host.cloud_account.clone(),
                os_name: host.os_name.clone(),
                os_version: host.os_version.clone(),
                os_type: host.os_type.clone(),
                arch: host.arch.clone(),
                ip_addr: None,
                subnet_external_ref: None,
                cloud: host.cloud.clone(),
            });
        }
    }

    None
}

/// 进程挂在哪台主机：**帧内定位表优先**（本帧解析出的主机），其次才是全局反查。
///
/// 克隆镜像会让多台机共用同一个 `machine_id`；直接全局反查会把进程挂到第一台机上。
pub(crate) fn resolve_host_candidate_for_process(
    catalog: &InMemoryCatalog,
    process_candidate: &ProcessRuntimeCandidate,
) -> Option<HostInventory> {
    resolve_host_for_locator(
        catalog,
        process_candidate.machine_id.as_deref(),
        process_candidate.host_name.as_deref(),
    )
}

/// 按 `machine_id` / `host_name` 定位**已存在**的主机（帧内定位表优先，克隆镜像不挂错）。
///
/// 与 [`resolve_host_candidate_for_process`] 同一口径；扩展事实只 enrich 已有进程，
/// 不创建主机，找不到就直接当未匹配。
pub(crate) fn resolve_host_for_locator(
    catalog: &InMemoryCatalog,
    machine_id: Option<&str>,
    host_name: Option<&str>,
) -> Option<HostInventory> {
    if let Some(host) = frame_host(catalog, machine_id, host_name) {
        return Some(host);
    }

    if let Some(machine_id) = machine_id
        && let Some(host) = unique_host_by_machine_id(catalog, machine_id)
    {
        return Some(host);
    }

    let host_name = host_name?;
    catalog
        .hosts
        .iter()
        .find(|host| host.host_name == host_name)
        .cloned()
}

pub(crate) fn upsert_catalog_host(
    catalog: &mut InMemoryCatalog,
    host: atlas_domain::HostInventory,
) {
    if let Some(existing) = catalog
        .hosts
        .iter_mut()
        .find(|existing| existing.host_id == host.host_id)
    {
        *existing = host;
    } else {
        catalog.hosts.push(host);
    }
}

/// 把「本次快照看到了它」写进这条主机记录。
///
/// 六件事：**刷新描述字段**、刷新 `last_inventory_at`、作用域归属、缺失计数归零、
/// 清掉 stale —— 也就是「重新出现即复活」。
///
/// 为什么必须显式刷新：`resolve_host_candidate` 匹配到已有主机时是**克隆旧行**的，
/// 不刷新的话一条主机记录的 `os_name` / `arch` 会永远停在它**第一次**被看到时的值 ——
/// 升级 agentd 补了新属性也永远进不来（第一次看到它的往往是老版本）。
///
/// `last_inventory_at` 同理：它是「可达性」的唯一事实来源，只建行时写一次的话，
/// 一台天天在上报的机器会永远显示「最后采集于首次发现时间」。
///
/// 只覆盖**候选给了值**的字段：老 agentd 不报 `os.*` / `arch`，用 `None` 擦掉已知值
/// 比不刷新更糟（会把一次降级安装变成一次数据丢失）。
///
/// `stale_at` 只由退役清扫写（云端确认销毁才写），这里一律写 `None`。
/// 端侧帧才记录 agent id；云快照不能写，也不能覆盖历史身份。
fn record_agent_identity<S>(
    store: &S,
    candidate: &HostCandidate,
    host_id: Uuid,
    scope: &str,
    now: DateTime<Utc>,
) -> StorageResult<()>
where
    S: CatalogStore,
{
    if candidate.source_kind != SourceKind::EdgeDiscovery {
        return Ok(());
    }
    let Some(agent_id) = scope
        .split(':')
        .nth(2)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return Ok(());
    };
    store.upsert_host_agent_identity(&HostAgentIdentity {
        tenant_id: candidate.tenant_id,
        host_id,
        agent_id: agent_id.to_string(),
        first_seen_at: now,
        last_seen_at: now,
    })
}

async fn record_agent_identity_async<S>(
    store: &S,
    candidate: &HostCandidate,
    host_id: Uuid,
    scope: &str,
    now: DateTime<Utc>,
) -> StorageResult<()>
where
    S: AsyncCatalogStore,
{
    if candidate.source_kind != SourceKind::EdgeDiscovery {
        return Ok(());
    }
    let Some(agent_id) = scope
        .split(':')
        .nth(2)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return Ok(());
    };
    store
        .upsert_host_agent_identity(&HostAgentIdentity {
            tenant_id: candidate.tenant_id,
            host_id,
            agent_id: agent_id.to_string(),
            first_seen_at: now,
            last_seen_at: now,
        })
        .await
}

fn mark_seen(host: &mut HostInventory, candidate: &HostCandidate, scope: &str, now: DateTime<Utc>) {
    if candidate.os_name.is_some() {
        host.os_name = candidate.os_name.clone();
    }
    if candidate.os_version.is_some() {
        host.os_version = candidate.os_version.clone();
    }
    if candidate.arch.is_some() {
        host.arch = candidate.arch.clone();
    }
    // 云侧属性只由云快照写：端侧帧（`cloud = None`）不会把已有值擦掉。
    if let Some(observed) = candidate.cloud.as_ref() {
        match host.cloud.as_mut() {
            Some(current) => current.merge_from(observed),
            None => host.cloud = Some(observed.clone()),
        }
    }
    // 账号归属由云侧独占写入；端侧候选通常把它留空，所以只在前者给值时才动。
    // 用「有值就覆盖」而不是「空才填」：采集器改了账号键（source_code → AccountId）
    // 时，存量行要能自我修正，否则它们永远匹配不上退役判定。
    if candidate.cloud_account.is_some() {
        host.cloud_account = candidate.cloud_account.clone();
    }
    host.last_inventory_at = now;
    host.stale_at = None;
    host.miss_count = 0;
    host.ingest_scope = Some(scope.to_string());
}

/// 连续多少份**声明账号级完整**的快照没看到一台主机之后，判定它已在云端销毁。
///
/// 为什么是「完整的快照」而不是「没看到它」：云 API 少一页、一个地域超时、限流、
/// 权限不足，在数据上跟「实例被销毁」长得一模一样。不完整的那一轮根本不是一份快照，
/// 既不加计数也不清零。
///
/// 为什么是 3 轮：一个账号级快照的成本很高（全地域全类型），失败一轮很常见；
/// 误删一台活主机的代价远大于晚几轮才标记。
pub(crate) const HOST_RETIRE_AFTER_COMPLETE_SNAPSHOTS: i64 = 3;

/// 一次主机退役清扫的结果。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HostStaleSweep {
    /// 本轮**新**判定退役的主机数（已达阈值且此前未标）。
    pub newly_stale: u64,
    /// 本轮被判为「缺失」的主机数（含还没达到阈值的）。
    pub missing: u64,
    /// 本次快照里没有主机 → 放弃清扫（空不等于「全没了」）。
    pub skipped_empty: bool,
}

/// 主机退役清扫：本份快照没出现的主机累加缺失计数，达到阈值才标 `stale_at`。
///
/// **调用方必须先把关**：只有信封声明了 `coverage = account + complete` 才能调它
/// （见 `IngestEnvelope::declares_full_account_coverage`）。这个函数本身分不清
/// 「这一帧没采全」和「这些机器真没了」。
///
/// 与进程清扫的三点不同（都不是可选项）：
///
/// 1. **按阈值、不按单次**。见 [`HOST_RETIRE_AFTER_COMPLETE_SNAPSHOTS`]。
/// 2. **已退役的冻结**：`stale_at` 保留首次判定时间，也不再继续累加计数。
/// 3. **只动本账号的行**：目标集是 `cloud_account == account` 且带 `cloud_instance_id`
///    的主机。**不能用 `ingest_scope`**：那是「最后谁写过」，一台装了 agentd 的云主机
///    每 5 分钟就被端侧覆盖一次，云侧那轮永远扫不到它。`cloud_account` 是资产属性，
///    不随采集顺序变化；IDC 机器没有它，云侧永远不碰。
pub(crate) fn mark_stale_hosts<S>(
    store: &S,
    tenant_id: TenantId,
    seen: &BTreeSet<Uuid>,
    account: &str,
    at: DateTime<Utc>,
) -> StorageResult<HostStaleSweep>
where
    S: CatalogStore,
{
    if seen.is_empty() {
        return Ok(HostStaleSweep {
            skipped_empty: true,
            ..HostStaleSweep::default()
        });
    }

    let mut result = HostStaleSweep::default();
    for mut host in list_hosts_paged(store, tenant_id)? {
        // 本账号的云资产才算本次快照的覆盖对象；端侧发现的主机（没有 cloud_account）不参与。
        if host.cloud_account.as_deref() != Some(account) || host.cloud_instance_id.is_none() {
            continue;
        }
        if seen.contains(&host.host_id) || host.stale_at.is_some() {
            continue;
        }

        host.miss_count += 1;
        result.missing += 1;
        if host.miss_count >= HOST_RETIRE_AFTER_COMPLETE_SNAPSHOTS {
            host.stale_at = Some(at);
            result.newly_stale += 1;
        }
        store.upsert_host(&host)?;
    }

    Ok(result)
}

/// 同 [`mark_stale_hosts`]。
pub(crate) async fn mark_stale_hosts_async<S>(
    store: &S,
    tenant_id: TenantId,
    seen: &BTreeSet<Uuid>,
    account: &str,
    at: DateTime<Utc>,
) -> StorageResult<HostStaleSweep>
where
    S: AsyncCatalogStore,
{
    if seen.is_empty() {
        return Ok(HostStaleSweep {
            skipped_empty: true,
            ..HostStaleSweep::default()
        });
    }

    let mut result = HostStaleSweep::default();
    for mut host in list_hosts_paged_async(store, tenant_id).await? {
        // 本账号的云资产才算本次快照的覆盖对象；端侧发现的主机（没有 cloud_account）不参与。
        if host.cloud_account.as_deref() != Some(account) || host.cloud_instance_id.is_none() {
            continue;
        }
        if seen.contains(&host.host_id) || host.stale_at.is_some() {
            continue;
        }

        host.miss_count += 1;
        result.missing += 1;
        if host.miss_count >= HOST_RETIRE_AFTER_COMPLETE_SNAPSHOTS {
            host.stale_at = Some(at);
            result.newly_stale += 1;
        }
        AsyncCatalogStore::upsert_host(store, &host).await?;
    }

    Ok(result)
}

const HOST_PAGE_LIMIT: u32 = 500;

fn list_hosts_paged<S>(store: &S, tenant_id: TenantId) -> StorageResult<Vec<HostInventory>>
where
    S: CatalogStore,
{
    let mut items = Vec::new();
    let mut offset = 0;
    loop {
        let batch = store.list_hosts(
            tenant_id,
            Page {
                limit: HOST_PAGE_LIMIT,
                offset,
            },
        )?;
        let batch_len = batch.len();
        items.extend(batch);
        if batch_len < HOST_PAGE_LIMIT as usize {
            break;
        }
        offset += batch_len as u32;
    }
    Ok(items)
}

async fn list_hosts_paged_async<S>(
    store: &S,
    tenant_id: TenantId,
) -> StorageResult<Vec<HostInventory>>
where
    S: AsyncCatalogStore,
{
    let mut items = Vec::new();
    let mut offset = 0;
    loop {
        let batch = AsyncCatalogStore::list_hosts(
            store,
            tenant_id,
            Page {
                limit: HOST_PAGE_LIMIT,
                offset,
            },
        )
        .await?;
        let batch_len = batch.len();
        items.extend(batch);
        if batch_len < HOST_PAGE_LIMIT as usize {
            break;
        }
        offset += batch_len as u32;
    }
    Ok(items)
}
