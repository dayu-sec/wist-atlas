use atlas_domain::{
    EffectiveResponsibilityView, HostProcessGroupView, HostProcessGroupsPageView,
    HostProcessOverviewView, HostServiceInstanceView, HostServiceView, HostServicesView,
    HostSummaryView, HostTopologyView, NetworkTopologyView, ProcessRuntimeState, ProcessStateCount,
    RuntimeObjectType, ServiceSummaryView,
};
use atlas_storage::{
    AsyncCatalogStore, AsyncGovernanceStore, AsyncRuntimeStore, CatalogStore, GovernanceStore,
    Page, RuntimeStore,
};
use chrono::{DateTime, Utc};
use orion_error::conversion::ConvErr;
use uuid::Uuid;

use crate::error::ApiResult;

/// 主机列表的生命周期口径。闭集：每个值对应一个明确的「要看什么」意图，
/// 不接受「两个筛选条件组合」—— 组合会制造出互相矛盾的非法状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HostLifecycleFilter {
    /// 不过滤（历史行为：含已退役）。
    #[default]
    All,
    /// 仍在资产目录里的（`stale_at IS NULL`）。
    Active,
    /// 已退役，保留行供查历史。
    Retired,
    /// 退役候选：未退役且长期无任何来源观测。
    Unobserved,
}

impl HostLifecycleFilter {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Active => "active",
            Self::Retired => "retired",
            Self::Unobserved => "unobserved",
        }
    }

    pub fn keeps(self, host: &atlas_domain::HostInventory, now: DateTime<Utc>) -> bool {
        match self {
            Self::All => true,
            Self::Active => host.stale_at.is_none(),
            Self::Retired => host.stale_at.is_some(),
            Self::Unobserved => host.is_unobserved(now),
        }
    }
}

pub struct TopologyQueryService<S> {
    store: S,
}

const HOST_SCAN_BATCH: u32 = 500;

/// 把主机行全部扫出来。
///
/// 为什么不用调用方的 `page` 直接下推：过滤器（`active` / `retired` / `unobserved`）
/// 目前是内存谓词，先分页再过滤会把「第 2 页里的候选」永久藏着 —— 候选列表漏报
/// 比慢更不可接受。资产规模是百/千级，全量扫描的代价可控；将来谓词下推到 SQL
/// 时，这里换成 `WHERE` 即可，调用方无感。
fn scan_all_hosts<S>(store: &S) -> ApiResult<Vec<atlas_domain::HostInventory>>
where
    S: CatalogStore,
{
    let mut all = Vec::new();
    let mut offset = 0u32;
    loop {
        let batch = store
            .list_all_hosts(Page {
                limit: HOST_SCAN_BATCH,
                offset,
            })
            .conv_err()?;
        let len = batch.len();
        all.extend(batch);
        if len < HOST_SCAN_BATCH as usize {
            break;
        }
        offset += len as u32;
    }
    Ok(all)
}

async fn scan_all_hosts_async<S>(store: &S) -> ApiResult<Vec<atlas_domain::HostInventory>>
where
    S: AsyncCatalogStore,
{
    let mut all = Vec::new();
    let mut offset = 0u32;
    loop {
        let batch = AsyncCatalogStore::list_all_hosts(
            store,
            Page {
                limit: HOST_SCAN_BATCH,
                offset,
            },
        )
        .await
        .conv_err()?;
        let len = batch.len();
        all.extend(batch);
        if len < HOST_SCAN_BATCH as usize {
            break;
        }
        offset += len as u32;
    }
    Ok(all)
}

const SEGMENT_SCAN_BATCH: u32 = 500;

/// 主机所在云侧子网：只认当前有效、未退役、带云侧 `external_ref` 的网段。
///
/// 一台机可能同时挂云子网 + docker bridge（没有 `external_ref`），
/// 多网卡时取确定的一条（优先物理层，再按 `external_ref` 字典序），避免列表抖动。
fn pick_host_subnet(
    assocs: &[atlas_domain::HostNetAssoc],
    segments: &std::collections::HashMap<Uuid, atlas_domain::NetworkSegment>,
) -> (Option<String>, Option<String>) {
    let best = assocs
        .iter()
        .filter(|assoc| assoc.validity.valid_to.is_none())
        .filter_map(|assoc| {
            let segment = segments.get(&assoc.network_segment_id)?;
            if segment.stale_at.is_some() {
                return None;
            }
            let external_ref = segment.external_ref.as_deref()?.trim();
            if external_ref.is_empty() {
                return None;
            }
            Some((
                assoc.layer == atlas_domain::NetworkLayer::Physical,
                segment.cloud_account.is_some(),
                external_ref.to_string(),
                segment.name.clone(),
            ))
        })
        .max_by(|left, right| {
            left.0
                .cmp(&right.0)
                .then(left.1.cmp(&right.1))
                .then(left.2.cmp(&right.2))
        });
    match best {
        Some((_, _, external_ref, name)) => (Some(external_ref), Some(name)),
        None => (None, None),
    }
}

/// 主机在**端侧观测到的物理层私网地址**：只认当前有效（未封口）的 `Physical` 层关联。
///
/// `docker0` / `br-*` / `wt0` / `vxlan*` 这些是容器桥或隧道地址，不是主机自己的内网地址。
/// 云端未采集的主机（IDC 或别的云账号）只有这一份地址。去重并按字典序，保证列表不抖动。
pub fn observed_physical_ips(assocs: &[atlas_domain::HostNetAssoc]) -> Vec<String> {
    let mut ips = std::collections::BTreeSet::new();
    for assoc in assocs {
        if assoc.layer != atlas_domain::NetworkLayer::Physical || assoc.validity.valid_to.is_some()
        {
            continue;
        }
        let ip = assoc.ip_addr.trim();
        if !ip.is_empty() {
            ips.insert(ip.to_string());
        }
    }
    ips.into_iter().collect()
}

/// 主机有效私网地址：**端侧观测（physical）优先，云侧 `private_ips` 补齐**，去重。
///
/// `privateIps` / `ip` 的统一口径；`ip` 取这个列表首项。
pub fn effective_private_ips(observed: &[String], cloud_private_ips: &[String]) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    let mut merged = Vec::new();
    for ip in observed.iter().chain(cloud_private_ips.iter()) {
        let ip = ip.trim();
        if ip.is_empty() || !seen.insert(ip.to_string()) {
            continue;
        }
        merged.push(ip.to_string());
    }
    merged
}

fn load_segment_index<S>(
    store: &S,
    tenant_id: atlas_domain::TenantId,
) -> ApiResult<std::collections::HashMap<Uuid, atlas_domain::NetworkSegment>>
where
    S: CatalogStore,
{
    let mut map = std::collections::HashMap::new();
    let mut offset = 0u32;
    loop {
        let batch = store
            .list_network_segments(
                tenant_id,
                Page {
                    limit: SEGMENT_SCAN_BATCH,
                    offset,
                },
            )
            .conv_err()?;
        let len = batch.len();
        for segment in batch {
            map.insert(segment.network_segment_id, segment);
        }
        if len < SEGMENT_SCAN_BATCH as usize {
            break;
        }
        offset += len as u32;
    }
    Ok(map)
}

async fn load_segment_index_async<S>(
    store: &S,
    tenant_id: atlas_domain::TenantId,
) -> ApiResult<std::collections::HashMap<Uuid, atlas_domain::NetworkSegment>>
where
    S: AsyncCatalogStore,
{
    let mut map = std::collections::HashMap::new();
    let mut offset = 0u32;
    loop {
        let batch = AsyncCatalogStore::list_network_segments(
            store,
            tenant_id,
            Page {
                limit: SEGMENT_SCAN_BATCH,
                offset,
            },
        )
        .await
        .conv_err()?;
        let len = batch.len();
        for segment in batch {
            map.insert(segment.network_segment_id, segment);
        }
        if len < SEGMENT_SCAN_BATCH as usize {
            break;
        }
        offset += len as u32;
    }
    Ok(map)
}

impl<S> TopologyQueryService<S> {
    pub fn new(store: S) -> Self {
        Self { store }
    }
}

impl<S> TopologyQueryService<S>
where
    S: CatalogStore + RuntimeStore + GovernanceStore,
{
    /// 主机列表：选主机用的最小集合。
    ///
    /// 口径由 [`HostLifecycleFilter`] 明确指定：已退役的主机保留行是为了历史，
    /// 默认的全部里也在，但前端要「现在有哪几台」时应传 [`HostLifecycleFilter::Active`]。
    pub fn host_summaries(
        &self,
        page: Page,
        lifecycle: HostLifecycleFilter,
        now: DateTime<Utc>,
    ) -> ApiResult<Vec<HostSummaryView>> {
        let hosts = scan_all_hosts(&self.store)?;
        let counts: std::collections::BTreeMap<Uuid, i64> = list_all_process_counts(&self.store)
            .conv_err()?
            .into_iter()
            .collect();

        let mut segment_cache: std::collections::HashMap<
            atlas_domain::TenantId,
            std::collections::HashMap<Uuid, atlas_domain::NetworkSegment>,
        > = std::collections::HashMap::new();

        let mut views = Vec::with_capacity(hosts.len());
        for host in hosts {
            if !lifecycle.keeps(&host, now) {
                continue;
            }
            let assocs = self
                .store
                .list_host_net_assocs(host.host_id, Page::default())
                .conv_err()?;
            let segment_count = assocs.len();
            if !segment_cache.contains_key(&host.tenant_id) {
                let index = load_segment_index(&self.store, host.tenant_id)?;
                segment_cache.insert(host.tenant_id, index);
            }
            let (subnet_external_ref, subnet_name) = pick_host_subnet(
                &assocs,
                segment_cache.get(&host.tenant_id).expect("segment index"),
            );
            let observed_private_ips = observed_physical_ips(&assocs);
            views.push(HostSummaryView {
                process_count: counts.get(&host.host_id).copied().unwrap_or(0),
                segment_count,
                subnet_external_ref,
                subnet_name,
                observed_private_ips,
                host,
            });
        }
        // 分页在过滤**之后**：否则候选会被前面的现役行挤掉。
        Ok(views
            .into_iter()
            .skip(page.offset as usize)
            .take(page.limit as usize)
            .collect())
    }

    pub fn host_topology_view(&self, host_id: Uuid) -> ApiResult<Option<HostTopologyView>> {
        let host = self.store.get_host(host_id).conv_err()?;
        let Some(host) = host else {
            return Ok(None);
        };

        let network_assocs = self
            .store
            .list_host_net_assocs(host_id, Page::default())
            .conv_err()?;
        let mut network_segments = Vec::new();
        for assoc in &network_assocs {
            if let Some(segment) = self
                .store
                .get_network_segment(assoc.network_segment_id)
                .conv_err()?
            {
                network_segments.push(segment);
            }
        }

        let assignments = self
            .store
            .list_responsibility_assignments_for_target(
                atlas_domain::ObjectKind::Host,
                host.host_id,
                Page::default(),
            )
            .conv_err()?;
        let processes = list_all_process_runtime_states(&self.store, host.host_id)?;
        let services = build_host_services(&self.store, &processes)?;
        let latest_runtime = self
            .store
            .list_host_runtime_states(host.host_id, Page::default())
            .conv_err()?
            .into_iter()
            .max_by_key(|state| state.observed_at.0);
        let containers = list_all_containers_for_host(&self.store, host.host_id)?;
        let exposure_fact = self
            .store
            .get_host_exposure_extended_fact(host.host_id)
            .conv_err()?;

        Ok(Some(HostTopologyView {
            host,
            latest_runtime,
            process_groups: build_process_groups(&processes),
            processes,
            network_segments,
            network_assocs,
            services,
            containers,
            exposure_fact,
            assignments,
            generated_at: Utc::now(),
        }))
    }

    pub fn host_process_topology_view(&self, host_id: Uuid) -> ApiResult<Option<HostTopologyView>> {
        self.host_topology_view(host_id)
    }

    /// 单机服务清单：只回答「这台机上有哪些服务、在哪听」。
    pub fn host_services_view(&self, host_id: Uuid) -> ApiResult<Option<HostServicesView>> {
        let host = self.store.get_host(host_id).conv_err()?;
        let Some(host) = host else {
            return Ok(None);
        };
        let processes = list_all_process_runtime_states(&self.store, host_id)?;
        let services = build_host_services(&self.store, &processes)?;
        Ok(Some(HostServicesView {
            host,
            services,
            generated_at: Utc::now(),
        }))
    }

    pub fn host_process_overview_view(
        &self,
        host_id: Uuid,
        top_n: usize,
    ) -> ApiResult<Option<HostProcessOverviewView>> {
        let host = self.store.get_host(host_id).conv_err()?;
        let Some(host) = host else {
            return Ok(None);
        };
        let processes = list_all_process_runtime_states(&self.store, host_id)?;
        Ok(Some(build_host_process_overview_view(
            host,
            &processes,
            Utc::now(),
            top_n,
        )))
    }

    pub fn host_process_groups_page_view(
        &self,
        host_id: Uuid,
        offset: usize,
        limit: usize,
    ) -> ApiResult<Option<HostProcessGroupsPageView>> {
        let host = self.store.get_host(host_id).conv_err()?;
        let Some(host) = host else {
            return Ok(None);
        };
        let processes = list_all_process_runtime_states(&self.store, host_id)?;
        Ok(Some(build_host_process_groups_page_view(
            host,
            &processes,
            Utc::now(),
            offset,
            limit,
        )))
    }

    pub fn network_topology_view(
        &self,
        network_segment_id: Uuid,
    ) -> ApiResult<Option<NetworkTopologyView>> {
        let segment = self
            .store
            .get_network_segment(network_segment_id)
            .conv_err()?;
        let Some(segment) = segment else {
            return Ok(None);
        };

        let mut hosts = Vec::new();
        let mut host_assocs = Vec::new();
        for host in self
            .store
            .list_hosts(segment.tenant_id, Page::default())
            .conv_err()?
        {
            let assocs = self
                .store
                .list_host_net_assocs(host.host_id, Page::default())
                .conv_err()?;
            let matched: Vec<_> = assocs
                .into_iter()
                .filter(|assoc| assoc.network_segment_id == network_segment_id)
                .collect();
            if !matched.is_empty() {
                hosts.push(host);
                host_assocs.extend(matched);
            }
        }

        let assignments = self
            .store
            .list_responsibility_assignments_for_target(
                atlas_domain::ObjectKind::NetworkSegment,
                network_segment_id,
                Page::default(),
            )
            .conv_err()?;

        Ok(Some(NetworkTopologyView {
            segment,
            hosts,
            host_assocs,
            assignments,
            generated_at: Utc::now(),
        }))
    }

    pub fn effective_responsibility_view(
        &self,
        target_kind: atlas_domain::ObjectKind,
        target_id: Uuid,
    ) -> ApiResult<Vec<EffectiveResponsibilityView>> {
        let assignments = self
            .store
            .list_responsibility_assignments_for_target(target_kind, target_id, Page::default())
            .conv_err()?;

        let mut views = Vec::new();
        for assignment in assignments {
            if let Some(subject) = self.store.get_subject(assignment.subject_id).conv_err()? {
                views.push(EffectiveResponsibilityView {
                    subject,
                    assignment,
                    generated_at: Utc::now(),
                });
            }
        }

        Ok(views)
    }
}

impl<S> TopologyQueryService<S>
where
    S: AsyncCatalogStore + AsyncRuntimeStore + AsyncGovernanceStore,
{
    pub async fn host_summaries_async(
        &self,
        page: Page,
        lifecycle: HostLifecycleFilter,
        now: DateTime<Utc>,
    ) -> ApiResult<Vec<HostSummaryView>> {
        let hosts = scan_all_hosts_async(&self.store).await?;
        let counts: std::collections::BTreeMap<Uuid, i64> =
            list_all_process_counts_async(&self.store)
                .await
                .conv_err()?
                .into_iter()
                .collect();

        let mut segment_cache: std::collections::HashMap<
            atlas_domain::TenantId,
            std::collections::HashMap<Uuid, atlas_domain::NetworkSegment>,
        > = std::collections::HashMap::new();

        let mut views = Vec::with_capacity(hosts.len());
        for host in hosts {
            if !lifecycle.keeps(&host, now) {
                continue;
            }
            let assocs =
                AsyncRuntimeStore::list_host_net_assocs(&self.store, host.host_id, Page::default())
                    .await
                    .conv_err()?;
            let segment_count = assocs.len();
            if !segment_cache.contains_key(&host.tenant_id) {
                let index = load_segment_index_async(&self.store, host.tenant_id).await?;
                segment_cache.insert(host.tenant_id, index);
            }
            let (subnet_external_ref, subnet_name) = pick_host_subnet(
                &assocs,
                segment_cache.get(&host.tenant_id).expect("segment index"),
            );
            let observed_private_ips = observed_physical_ips(&assocs);
            views.push(HostSummaryView {
                process_count: counts.get(&host.host_id).copied().unwrap_or(0),
                segment_count,
                subnet_external_ref,
                subnet_name,
                observed_private_ips,
                host,
            });
        }
        // 分页在过滤**之后**：否则候选会被前面的现役行挤掉。
        Ok(views
            .into_iter()
            .skip(page.offset as usize)
            .take(page.limit as usize)
            .collect())
    }

    /// 单租户部署下的「当前租户」：取第一台主机所属的租户。
    ///
    /// 多租户路由还没做，HTTP 层也没有租户上下文。与其在接口上加一个必填 query
    /// 参数让前端去猜，不如按现有数据回答 —— 库里只有一个租户时这就是它。
    pub async fn default_tenant_id_async(&self) -> ApiResult<Option<atlas_domain::TenantId>> {
        let hosts = AsyncCatalogStore::list_all_hosts(
            &self.store,
            Page {
                limit: 1,
                offset: 0,
            },
        )
        .await
        .conv_err()?;
        Ok(hosts.into_iter().next().map(|host| host.tenant_id))
    }

    /// 服务列表：哪个服务铺得最广。
    ///
    /// 端点明细不放进来（那属于服务焦点视图）；这里只回答「有多少实例、落在几台主机」。
    /// 实例→主机靠 `live_instance_hosts_async` 按主机反查一次，不逐实例查 binding。
    pub async fn service_summaries_async(
        &self,
        tenant_id: atlas_domain::TenantId,
        page: Page,
    ) -> ApiResult<Vec<ServiceSummaryView>> {
        let services = AsyncCatalogStore::list_services(&self.store, tenant_id, page)
            .await
            .conv_err()?;
        let host_by_instance = live_instance_hosts_async(&self.store).await?;

        let mut views = Vec::with_capacity(services.len());
        for service in services {
            let instances =
                list_all_service_instances_async(&self.store, service.service_id).await?;
            let mut hosts = std::collections::BTreeSet::new();
            let mut live_instances = 0usize;
            for instance in &instances {
                if let Some(host_id) = host_by_instance.get(&instance.instance_id) {
                    live_instances += 1;
                    hosts.insert(*host_id);
                }
            }
            views.push(ServiceSummaryView {
                service,
                instance_count: live_instances,
                host_count: hosts.len(),
            });
        }

        // 铺得广的排前面：这个列表的用途是「先看哪套服务动了好几台机」。
        views.sort_by(|left, right| {
            right
                .host_count
                .cmp(&left.host_count)
                .then(right.instance_count.cmp(&left.instance_count))
                .then(left.service.name.cmp(&right.service.name))
        });
        Ok(views)
    }

    pub async fn host_topology_view_async(
        &self,
        host_id: Uuid,
    ) -> ApiResult<Option<HostTopologyView>> {
        let host = AsyncCatalogStore::get_host(&self.store, host_id)
            .await
            .conv_err()?;
        let Some(host) = host else {
            return Ok(None);
        };

        let network_assocs =
            AsyncRuntimeStore::list_host_net_assocs(&self.store, host_id, Page::default())
                .await
                .conv_err()?;
        let mut network_segments = Vec::new();
        for assoc in &network_assocs {
            if let Some(segment) =
                AsyncCatalogStore::get_network_segment(&self.store, assoc.network_segment_id)
                    .await
                    .conv_err()?
            {
                network_segments.push(segment);
            }
        }

        let assignments = AsyncGovernanceStore::list_responsibility_assignments_for_target(
            &self.store,
            atlas_domain::ObjectKind::Host,
            host.host_id,
            Page::default(),
        )
        .await
        .conv_err()?;
        let processes = list_all_process_runtime_states_async(&self.store, host.host_id).await?;
        let services = build_host_services_async(&self.store, &processes).await?;
        let latest_runtime =
            AsyncRuntimeStore::list_host_runtime_states(&self.store, host.host_id, Page::default())
                .await
                .conv_err()?
                .into_iter()
                .max_by_key(|state| state.observed_at.0);
        let containers = list_all_containers_for_host_async(&self.store, host.host_id).await?;
        let exposure_fact =
            AsyncRuntimeStore::get_host_exposure_extended_fact(&self.store, host.host_id)
                .await
                .conv_err()?;

        Ok(Some(HostTopologyView {
            host,
            latest_runtime,
            process_groups: build_process_groups(&processes),
            processes,
            network_segments,
            network_assocs,
            services,
            containers,
            exposure_fact,
            assignments,
            generated_at: Utc::now(),
        }))
    }

    pub async fn host_process_topology_view_async(
        &self,
        host_id: Uuid,
    ) -> ApiResult<Option<HostTopologyView>> {
        self.host_topology_view_async(host_id).await
    }

    /// 单机服务清单（异步路径）：与同步路径同口径。
    pub async fn host_services_view_async(
        &self,
        host_id: Uuid,
    ) -> ApiResult<Option<HostServicesView>> {
        let host = AsyncCatalogStore::get_host(&self.store, host_id)
            .await
            .conv_err()?;
        let Some(host) = host else {
            return Ok(None);
        };
        let processes = list_all_process_runtime_states_async(&self.store, host_id).await?;
        let services = build_host_services_async(&self.store, &processes).await?;
        Ok(Some(HostServicesView {
            host,
            services,
            generated_at: Utc::now(),
        }))
    }

    pub async fn host_process_overview_view_async(
        &self,
        host_id: Uuid,
        top_n: usize,
    ) -> ApiResult<Option<HostProcessOverviewView>> {
        let host = AsyncCatalogStore::get_host(&self.store, host_id)
            .await
            .conv_err()?;
        let Some(host) = host else {
            return Ok(None);
        };
        let processes = list_all_process_runtime_states_async(&self.store, host_id).await?;
        Ok(Some(build_host_process_overview_view(
            host,
            &processes,
            Utc::now(),
            top_n,
        )))
    }

    pub async fn host_process_groups_page_view_async(
        &self,
        host_id: Uuid,
        offset: usize,
        limit: usize,
    ) -> ApiResult<Option<HostProcessGroupsPageView>> {
        let host = AsyncCatalogStore::get_host(&self.store, host_id)
            .await
            .conv_err()?;
        let Some(host) = host else {
            return Ok(None);
        };
        let processes = list_all_process_runtime_states_async(&self.store, host_id).await?;
        Ok(Some(build_host_process_groups_page_view(
            host,
            &processes,
            Utc::now(),
            offset,
            limit,
        )))
    }

    pub async fn network_topology_view_async(
        &self,
        network_segment_id: Uuid,
    ) -> ApiResult<Option<NetworkTopologyView>> {
        let segment = AsyncCatalogStore::get_network_segment(&self.store, network_segment_id)
            .await
            .conv_err()?;
        let Some(segment) = segment else {
            return Ok(None);
        };

        let mut hosts = Vec::new();
        let mut host_assocs = Vec::new();
        for host in AsyncCatalogStore::list_hosts(&self.store, segment.tenant_id, Page::default())
            .await
            .conv_err()?
        {
            let assocs =
                AsyncRuntimeStore::list_host_net_assocs(&self.store, host.host_id, Page::default())
                    .await
                    .conv_err()?;
            let matched: Vec<_> = assocs
                .into_iter()
                .filter(|assoc| assoc.network_segment_id == network_segment_id)
                .collect();
            if !matched.is_empty() {
                hosts.push(host);
                host_assocs.extend(matched);
            }
        }

        let assignments = AsyncGovernanceStore::list_responsibility_assignments_for_target(
            &self.store,
            atlas_domain::ObjectKind::NetworkSegment,
            network_segment_id,
            Page::default(),
        )
        .await
        .conv_err()?;

        Ok(Some(NetworkTopologyView {
            segment,
            hosts,
            host_assocs,
            assignments,
            generated_at: Utc::now(),
        }))
    }

    pub async fn effective_responsibility_view_async(
        &self,
        target_kind: atlas_domain::ObjectKind,
        target_id: Uuid,
    ) -> ApiResult<Vec<EffectiveResponsibilityView>> {
        let assignments = AsyncGovernanceStore::list_responsibility_assignments_for_target(
            &self.store,
            target_kind,
            target_id,
            Page::default(),
        )
        .await
        .conv_err()?;

        let mut views = Vec::new();
        for assignment in assignments {
            if let Some(subject) =
                AsyncCatalogStore::get_subject(&self.store, assignment.subject_id)
                    .await
                    .conv_err()?
            {
                views.push(EffectiveResponsibilityView {
                    subject,
                    assignment,
                    generated_at: Utc::now(),
                });
            }
        }

        Ok(views)
    }
}

mod helpers;
use helpers::{
    build_host_process_groups_page_view, build_host_process_overview_view, build_host_services,
    build_host_services_async, build_process_groups, list_all_containers_for_host,
    list_all_containers_for_host_async, list_all_process_runtime_states,
    list_all_service_instances_async, live_instance_hosts_async,
};
// 焦点图的组装在 `atlas-app`，但「一台机的现役进程」这条读取语义只该有一份实现，
// 所以在 crate 根上重新导出，避免两边各写一遍 stale 过滤和翻页口径。
pub use helpers::list_all_process_runtime_states_async;

/// 一次取多少个主机的进程计数。主机数通常个位数，但这个查询也要翻页 ——
/// 只取第一页会让第 101 台之后的主机在列表里显示成「0 进程」。
const HOST_COUNT_PAGE_LIMIT: u32 = 200;

fn list_all_process_counts<S>(store: &S) -> atlas_storage::StorageResult<Vec<(Uuid, i64)>>
where
    S: RuntimeStore,
{
    let mut items = Vec::new();
    let mut offset = 0;
    loop {
        let batch = store.list_host_process_counts(Page {
            limit: HOST_COUNT_PAGE_LIMIT,
            offset,
        })?;
        let len = batch.len();
        items.extend(batch);
        if len < HOST_COUNT_PAGE_LIMIT as usize {
            break;
        }
        offset += len as u32;
    }
    Ok(items)
}

async fn list_all_process_counts_async<S>(
    store: &S,
) -> atlas_storage::StorageResult<Vec<(Uuid, i64)>>
where
    S: AsyncRuntimeStore,
{
    let mut items = Vec::new();
    let mut offset = 0;
    loop {
        let batch = AsyncRuntimeStore::list_host_process_counts(
            store,
            Page {
                limit: HOST_COUNT_PAGE_LIMIT,
                offset,
            },
        )
        .await?;
        let len = batch.len();
        items.extend(batch);
        if len < HOST_COUNT_PAGE_LIMIT as usize {
            break;
        }
        offset += len as u32;
    }
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::{effective_private_ips, observed_physical_ips};
    use atlas_domain::{HostNetAssoc, NetworkLayer, TenantId, ValidityWindow};
    use chrono::Utc;
    use uuid::Uuid;

    fn assoc(ip: &str, layer: NetworkLayer, closed: bool) -> HostNetAssoc {
        let now = Utc::now();
        HostNetAssoc {
            assoc_id: Uuid::new_v4(),
            tenant_id: TenantId(Uuid::new_v4()),
            host_id: Uuid::new_v4(),
            network_segment_id: Uuid::new_v4(),
            ip_addr: ip.to_string(),
            iface_name: None,
            layer,
            network_interface_id: None,
            network_interface_external_ref: None,
            validity: ValidityWindow {
                valid_from: now,
                valid_to: closed.then_some(now),
            },
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn observed_physical_ips_keep_only_live_physical_addresses() {
        let assocs = vec![
            assoc("10.0.1.20", NetworkLayer::Physical, false),
            assoc("10.0.1.11", NetworkLayer::Physical, false),
            // 同一地址两条关联：去重。
            assoc("10.0.1.11", NetworkLayer::Physical, false),
            assoc("172.17.0.1", NetworkLayer::Container, false),
            assoc("100.74.1.1", NetworkLayer::Overlay, false),
            assoc("10.0.1.99", NetworkLayer::Physical, true),
            assoc("10.0.1.88", NetworkLayer::Physical, true),
            assoc("   ", NetworkLayer::Physical, false),
        ];
        assert_eq!(
            observed_physical_ips(&assocs),
            vec!["10.0.1.11", "10.0.1.20"],
            "只留未封口的 physical 地址，去重并按字典序"
        );
        assert!(observed_physical_ips(&[]).is_empty());
    }

    #[test]
    fn observed_physical_ips_trims_surrounding_whitespace() {
        let assocs = vec![assoc(" 10.0.1.7 ", NetworkLayer::Physical, false)];
        assert_eq!(observed_physical_ips(&assocs), vec!["10.0.1.7"]);
    }

    #[test]
    fn effective_private_ips_put_observed_first_and_dedup_cloud() {
        let observed = vec![
            "10.0.1.20".to_string(),
            "10.0.1.11".to_string(),
            "10.0.1.20".to_string(),
        ];
        let cloud = vec![
            "10.0.1.11".to_string(),
            "10.0.1.10".to_string(),
            "10.0.1.10".to_string(),
            " ".to_string(),
        ];
        assert_eq!(
            effective_private_ips(&observed, &cloud),
            vec!["10.0.1.20", "10.0.1.11", "10.0.1.10"],
            "端侧优先，云侧只补没出现过的地址"
        );
        assert_eq!(
            effective_private_ips(&[], &cloud),
            vec!["10.0.1.11", "10.0.1.10"]
        );
        assert_eq!(
            effective_private_ips(&observed, &[]),
            vec!["10.0.1.20", "10.0.1.11"]
        );
        assert!(effective_private_ips(&[], &[]).is_empty());
    }
}
