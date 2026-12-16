use atlas_domain::{
    BusinessTargetKind, HostInventory, HostProcessGroupView, HostProcessGroupsPageView,
    HostProcessOverviewView, HostServiceInstanceView, HostServiceView, HostTopologyView,
    ProcessExtendedFact, ProcessRuntimeState, ProcessStateCount, RuntimeObjectType, ServiceType,
};
use atlas_storage::{AsyncCatalogStore, AsyncRuntimeStore, CatalogStore, Page, RuntimeStore};
use chrono::{DateTime, Utc};
use orion_error::conversion::ConvErr;
use uuid::Uuid;

use crate::error::ApiResult;

pub(super) fn list_all_process_runtime_states<S>(
    store: &S,
    host_id: Uuid,
) -> ApiResult<Vec<atlas_domain::ProcessRuntimeState>>
where
    S: RuntimeStore,
{
    let mut items = Vec::new();
    let page_limit = 500;
    let mut offset = 0;

    loop {
        let batch = store
            .list_process_runtime_states(
                host_id,
                Page {
                    limit: page_limit,
                    offset,
                },
            )
            .conv_err()?;
        let batch_len = batch.len();
        if batch_len == 0 {
            break;
        }
        // 快照替换语义的读侧一半：默认不返回已标 stale 的进程。它们已经不在最新一份
        // 快照里了，留下是为了「上周这台机有哪些进程」，不是为了继续出现在现役视图里。
        // 注意分页仍按**原始**批大小算（`batch_len`），不能按过滤后的算。
        items.extend(
            batch
                .into_iter()
                .filter(|process| process.stale_at.is_none()),
        );
        if batch_len < page_limit as usize {
            break;
        }
        offset += batch_len as u32;
    }

    let facts = list_all_process_extended_facts(store, host_id)?;
    for process in &mut items {
        if let Some(fact) = facts.get(&process.process_id) {
            merge_extended_fact(process, fact);
        }
    }
    Ok(items)
}

fn merge_extended_fact(process: &mut ProcessRuntimeState, fact: &ProcessExtendedFact) {
    // `executable` 两边都有：按 observed_at 新者生效，旧调查事实不能盖掉更新的 discovery 观测。
    let fact_is_newer = fact.observed_at.0 >= process.observed_at.0;
    if !fact.executable.trim().is_empty() && (fact_is_newer || process.executable.trim().is_empty())
    {
        process.executable = fact.executable.clone();
    }
    process.ppid = fact.ppid;
    process.account = fact.account.clone();
    process.start_time = fact.start_time;
    process.extended_fact_observed_at = Some(fact.observed_at.0);
    process.extended_fact_command_id = Some(fact.command_id.clone());
}

fn list_all_process_extended_facts<S>(
    store: &S,
    host_id: Uuid,
) -> ApiResult<std::collections::BTreeMap<Uuid, ProcessExtendedFact>>
where
    S: RuntimeStore,
{
    let mut facts = std::collections::BTreeMap::new();
    let page_limit = 500;
    let mut offset = 0;
    loop {
        let batch = store
            .list_process_extended_facts_for_host(
                host_id,
                Page {
                    limit: page_limit,
                    offset,
                },
            )
            .conv_err()?;
        let batch_len = batch.len();
        for fact in batch {
            facts.insert(fact.process_id, fact);
        }
        if batch_len < page_limit as usize {
            break;
        }
        offset += batch_len as u32;
    }
    Ok(facts)
}

async fn list_all_process_extended_facts_async<S>(
    store: &S,
    host_id: Uuid,
) -> ApiResult<std::collections::BTreeMap<Uuid, ProcessExtendedFact>>
where
    S: AsyncRuntimeStore,
{
    let mut facts = std::collections::BTreeMap::new();
    let page_limit = 500;
    let mut offset = 0;
    loop {
        let batch = AsyncRuntimeStore::list_process_extended_facts_for_host(
            store,
            host_id,
            Page {
                limit: page_limit,
                offset,
            },
        )
        .await
        .conv_err()?;
        let batch_len = batch.len();
        for fact in batch {
            facts.insert(fact.process_id, fact);
        }
        if batch_len < page_limit as usize {
            break;
        }
        offset += batch_len as u32;
    }
    Ok(facts)
}

/// 一台机的全部活容器。默认页大小 100，节点上跑几十个 Pod 是常态。
pub(super) fn list_all_containers_for_host<S>(
    store: &S,
    host_id: Uuid,
) -> ApiResult<Vec<atlas_domain::ContainerRuntime>>
where
    S: RuntimeStore,
{
    let mut items = Vec::new();
    let page_limit = 200;
    let mut offset = 0;
    loop {
        let batch = store
            .list_container_runtimes_for_host(
                host_id,
                Page {
                    limit: page_limit,
                    offset,
                },
            )
            .conv_err()?;
        let batch_len = batch.len();
        items.extend(batch);
        if batch_len < page_limit as usize {
            break;
        }
        offset += batch_len as u32;
    }
    Ok(items)
}

pub(super) async fn list_all_containers_for_host_async<S>(
    store: &S,
    host_id: Uuid,
) -> ApiResult<Vec<atlas_domain::ContainerRuntime>>
where
    S: AsyncRuntimeStore,
{
    let mut items = Vec::new();
    let page_limit = 200;
    let mut offset = 0;
    loop {
        let batch = AsyncRuntimeStore::list_container_runtimes_for_host(
            store,
            host_id,
            Page {
                limit: page_limit,
                offset,
            },
        )
        .await
        .conv_err()?;
        let batch_len = batch.len();
        items.extend(batch);
        if batch_len < page_limit as usize {
            break;
        }
        offset += batch_len as u32;
    }
    Ok(items)
}

/// 活实例 → 主机：同一份快照里每个活服务实例落在哪台机器上。
///
/// 查询方向是**按主机**取的（`list_instance_ids_for_host` 一台机一条），不是按实例
/// 逐条反查 binding —— 后者在「服务数 × 实例数」上会变成平方级查询。
pub(super) async fn live_instance_hosts_async<S>(
    store: &S,
) -> ApiResult<std::collections::BTreeMap<Uuid, Uuid>>
where
    S: AsyncCatalogStore + AsyncRuntimeStore,
{
    let mut host_by_instance = std::collections::BTreeMap::new();
    let page_limit = 200;
    let mut offset = 0;
    loop {
        let hosts = AsyncCatalogStore::list_all_hosts(
            store,
            Page {
                limit: page_limit,
                offset,
            },
        )
        .await
        .conv_err()?;
        let batch_len = hosts.len();
        for host in hosts {
            let instance_ids = AsyncRuntimeStore::list_instance_ids_for_host(store, host.host_id)
                .await
                .conv_err()?;
            for instance_id in instance_ids {
                host_by_instance.insert(instance_id, host.host_id);
            }
        }
        if batch_len < page_limit as usize {
            break;
        }
        offset += batch_len as u32;
    }
    Ok(host_by_instance)
}

/// 一个服务的全部实例。默认页大小 100，跨机房铺开的服务会超过它。
pub(super) async fn list_all_service_instances_async<S>(
    store: &S,
    service_id: Uuid,
) -> ApiResult<Vec<atlas_domain::ServiceInstance>>
where
    S: AsyncRuntimeStore,
{
    let mut items = Vec::new();
    let page_limit = 200;
    let mut offset = 0;
    loop {
        let batch = AsyncRuntimeStore::list_service_instances(
            store,
            service_id,
            Page {
                limit: page_limit,
                offset,
            },
        )
        .await
        .conv_err()?;
        let batch_len = batch.len();
        items.extend(batch);
        if batch_len < page_limit as usize {
            break;
        }
        offset += batch_len as u32;
    }
    Ok(items)
}

/// 快照替换语义的读侧一半：**默认不返回已标 stale 的进程**。
///
/// 语义上这些进程已经不在最新一份快照里了；留行是为了能回答「上周这台机有哪些进程」，
/// 不是为了让它们继续出现在现役视图里。
///
/// 分页必须按**原始**批大小算（`batch_len`）——按过滤后的算会跳过一大批活进程。
pub async fn list_all_process_runtime_states_async<S>(
    store: &S,
    host_id: Uuid,
) -> ApiResult<Vec<atlas_domain::ProcessRuntimeState>>
where
    S: AsyncRuntimeStore,
{
    let mut items = Vec::new();
    let page_limit = 500;
    let mut offset = 0;

    loop {
        let batch = AsyncRuntimeStore::list_process_runtime_states(
            store,
            host_id,
            Page {
                limit: page_limit,
                offset,
            },
        )
        .await
        .conv_err()?;
        let batch_len = batch.len();
        if batch_len == 0 {
            break;
        }
        items.extend(
            batch
                .into_iter()
                .filter(|process| process.stale_at.is_none()),
        );
        if batch_len < page_limit as usize {
            break;
        }
        offset += batch_len as u32;
    }

    let facts = list_all_process_extended_facts_async(store, host_id).await?;
    for process in &mut items {
        if let Some(fact) = facts.get(&process.process_id) {
            merge_extended_fact(process, fact);
        }
    }
    Ok(items)
}

pub(super) fn build_host_services<S>(
    store: &S,
    processes: &[ProcessRuntimeState],
) -> ApiResult<Vec<HostServiceView>>
where
    S: CatalogStore + RuntimeStore,
{
    let mut views = Vec::new();
    let mut seen_instance_ids = std::collections::BTreeSet::new();
    let process_by_id: std::collections::BTreeMap<Uuid, ProcessRuntimeState> = processes
        .iter()
        .cloned()
        .map(|process| (process.process_id, process))
        .collect();

    for process in processes {
        let bindings = store
            .list_runtime_bindings_for_object(
                RuntimeObjectType::Process,
                process.process_id,
                Page::default(),
            )
            .conv_err()?;
        for binding in bindings {
            if !seen_instance_ids.insert(binding.instance_id) {
                continue;
            }
            let Some(instance) = store.get_service_instance(binding.instance_id).conv_err()? else {
                continue;
            };
            let Some(service) = store.get_service(instance.service_id).conv_err()? else {
                continue;
            };

            let instance_bindings = store
                .list_runtime_bindings_for_instance(instance.instance_id, Page::default())
                .conv_err()?;
            let instance_processes = collect_bound_processes(&process_by_id, &instance_bindings);
            let endpoints = store
                .list_instance_endpoints(instance.instance_id, Page::default())
                .conv_err()?;
            push_host_service_view(
                &mut views,
                service,
                HostServiceInstanceView {
                    instance,
                    bindings: instance_bindings,
                    processes: instance_processes,
                    endpoints,
                },
            );
        }
    }

    sort_host_service_views(&mut views);
    rank_host_services(store, views)
}

pub(super) async fn build_host_services_async<S>(
    store: &S,
    processes: &[ProcessRuntimeState],
) -> ApiResult<Vec<HostServiceView>>
where
    S: AsyncCatalogStore + AsyncRuntimeStore,
{
    let mut views = Vec::new();
    let mut seen_instance_ids = std::collections::BTreeSet::new();
    let process_by_id: std::collections::BTreeMap<Uuid, ProcessRuntimeState> = processes
        .iter()
        .cloned()
        .map(|process| (process.process_id, process))
        .collect();

    for process in processes {
        let bindings = AsyncRuntimeStore::list_runtime_bindings_for_object(
            store,
            RuntimeObjectType::Process,
            process.process_id,
            Page::default(),
        )
        .await
        .conv_err()?;
        for binding in bindings {
            if !seen_instance_ids.insert(binding.instance_id) {
                continue;
            }
            let Some(instance) =
                AsyncRuntimeStore::get_service_instance(store, binding.instance_id)
                    .await
                    .conv_err()?
            else {
                continue;
            };
            let Some(service) = AsyncCatalogStore::get_service(store, instance.service_id)
                .await
                .conv_err()?
            else {
                continue;
            };

            let instance_bindings = AsyncRuntimeStore::list_runtime_bindings_for_instance(
                store,
                instance.instance_id,
                Page::default(),
            )
            .await
            .conv_err()?;
            let instance_processes = collect_bound_processes(&process_by_id, &instance_bindings);
            let endpoints = AsyncRuntimeStore::list_instance_endpoints(
                store,
                instance.instance_id,
                Page::default(),
            )
            .await
            .conv_err()?;
            push_host_service_view(
                &mut views,
                service,
                HostServiceInstanceView {
                    instance,
                    bindings: instance_bindings,
                    processes: instance_processes,
                    endpoints,
                },
            );
        }
    }

    sort_host_service_views(&mut views);
    rank_host_services_async(store, views).await
}

pub(super) fn collect_bound_processes(
    process_by_id: &std::collections::BTreeMap<Uuid, ProcessRuntimeState>,
    bindings: &[atlas_domain::RuntimeBinding],
) -> Vec<ProcessRuntimeState> {
    let mut items = Vec::new();
    for binding in bindings {
        if binding.object_type != RuntimeObjectType::Process {
            continue;
        }
        if let Some(process) = process_by_id.get(&binding.object_id) {
            items.push(process.clone());
        }
    }
    items.sort_by(|left, right| {
        left.pid
            .cmp(&right.pid)
            .then(left.process_id.cmp(&right.process_id))
    });
    items
}

pub(super) fn push_host_service_view(
    views: &mut Vec<HostServiceView>,
    service: atlas_domain::ServiceEntity,
    instance_view: HostServiceInstanceView,
) {
    if let Some(existing) = views
        .iter_mut()
        .find(|item| item.service.service_id == service.service_id)
    {
        existing.instances.push(instance_view);
        return;
    }
    views.push(HostServiceView {
        service,
        instances: vec![instance_view],
        primary_rank: None,
        primary_score: 0,
        primary_reasons: Vec::new(),
    });
}

/// 简化图 / 列表最多标几个「主服务」。
pub(super) const PRIMARY_SERVICE_LIMIT: usize = 3;

fn is_infrastructure_service(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    lower.starts_with("systemd")
        || lower.starts_with("kube")
        || lower.starts_with("calico")
        || lower.starts_with("etcd")
        || lower.contains("coredns")
        || matches!(
            lower.as_str(),
            "containerd"
                | "dockerd"
                | "docker-proxy"
                | "chronyd"
                | "sshd"
                | "cron"
                | "crond"
                | "rsyslogd"
                | "dbus-daemon"
                | "kthreadd"
        )
}

fn endpoint_score(instances: &[HostServiceInstanceView]) -> (i32, Option<&'static str>) {
    let mut endpoints: Vec<(String, String, i32)> = instances
        .iter()
        .flat_map(|instance| instance.endpoints.iter())
        .map(|endpoint| {
            (
                endpoint.protocol.clone(),
                endpoint.address.clone(),
                endpoint.port,
            )
        })
        .collect();
    endpoints.sort();
    endpoints.dedup();
    if endpoints.is_empty() {
        return (0, None);
    }
    let mut wildcard = 0usize;
    let mut routable = 0usize;
    for (_, address, _) in &endpoints {
        let addr = address.trim();
        if addr == "*" || addr == "0.0.0.0" || addr == "::" {
            wildcard += 1;
            continue;
        }
        let bare = addr.trim_start_matches('[').trim_end_matches(']');
        if let Ok(ip) = bare.parse::<std::net::IpAddr>() {
            let loopback = match ip {
                std::net::IpAddr::V4(v4) => v4.is_loopback(),
                std::net::IpAddr::V6(v6) => v6.is_loopback(),
            };
            if !loopback {
                routable += 1;
            }
        }
    }
    if wildcard > 0 {
        (20 + (wildcard.min(3) as i32) * 2, Some("对外监听"))
    } else if routable > 0 {
        (12, Some("网卡监听"))
    } else {
        (3, Some("本机监听"))
    }
}

fn score_host_service(
    service: &atlas_domain::ServiceEntity,
    instances: &[HostServiceInstanceView],
    has_business_membership: bool,
) -> (i32, Vec<&'static str>) {
    let mut score = 0i32;
    let mut reasons = Vec::new();
    if has_business_membership {
        score += 50;
        reasons.push("业务单元归属");
    }
    if service.business_id.is_some() {
        score += 30;
        reasons.push("业务目录");
    }
    match service.service_type {
        ServiceType::Application => {
            score += 30;
            reasons.push("应用服务");
        }
        ServiceType::Data => {
            score += 25;
            reasons.push("数据服务");
        }
        ServiceType::Shared => {
            score += 10;
            reasons.push("共享服务");
        }
        ServiceType::Platform => {
            score += 5;
        }
    }
    match service.provider.as_deref() {
        Some("wist:software") => {
            score += 15;
            reasons.push("软件资产");
        }
        Some("wist:k8s") => {
            score += 12;
            reasons.push("K8s 工作负载");
        }
        Some("wist:container") => {
            score += 6;
            reasons.push("容器镜像");
        }
        _ => {}
    }
    let (endpoint_points, endpoint_reason) = endpoint_score(instances);
    score += endpoint_points;
    if let Some(reason) = endpoint_reason {
        reasons.push(reason);
    }
    if is_infrastructure_service(&service.name) {
        score -= 60;
        reasons.push("基础设施组件");
    }
    (score, reasons)
}

fn host_service_identity_rank(view: &HostServiceView) -> (i32, usize, bool) {
    let endpoints: std::collections::BTreeSet<(String, String, i32)> = view
        .instances
        .iter()
        .flat_map(|instance| instance.endpoints.iter())
        .map(|endpoint| {
            (
                endpoint.protocol.clone(),
                endpoint.address.clone(),
                endpoint.port,
            )
        })
        .collect();
    (
        view.primary_score,
        endpoints.len(),
        view.service.provider.as_deref() != Some("wist:discovery"),
    )
}

fn finalize_ranked_host_services(mut views: Vec<HostServiceView>) -> Vec<HostServiceView> {
    // 同一台机上同一个服务可能有两种身份：软件/工作负载身份（带监听端点）与
    // 进程兜底身份（`proc:*`，无端点）。按服务名去重，保留证据更强的那条。
    let mut best_by_name: std::collections::BTreeMap<String, HostServiceView> =
        std::collections::BTreeMap::new();
    for view in views.drain(..) {
        let key = view.service.name.trim().to_ascii_lowercase();
        let replace = match best_by_name.get(&key) {
            None => true,
            Some(existing) => {
                let existing_rank = host_service_identity_rank(existing);
                let new_rank = host_service_identity_rank(&view);
                new_rank > existing_rank
                    || (new_rank == existing_rank
                        && view.service.service_id < existing.service.service_id)
            }
        };
        if replace {
            best_by_name.insert(key, view);
        }
    }
    let mut ranked: Vec<HostServiceView> = best_by_name.into_values().collect();
    ranked.sort_by(|left, right| {
        right
            .primary_score
            .cmp(&left.primary_score)
            .then_with(|| left.service.name.cmp(&right.service.name))
            .then_with(|| left.service.service_id.cmp(&right.service.service_id))
    });
    let mut next_rank = 1usize;
    for view in ranked.iter_mut() {
        if !is_infrastructure_service(&view.service.name)
            && view.primary_score >= 20
            && next_rank <= PRIMARY_SERVICE_LIMIT
        {
            view.primary_rank = Some(next_rank);
            next_rank += 1;
        }
    }
    ranked
}

fn rank_host_services<S>(
    store: &S,
    mut views: Vec<HostServiceView>,
) -> ApiResult<Vec<HostServiceView>>
where
    S: CatalogStore,
{
    for view in views.iter_mut() {
        let memberships = store
            .list_active_business_memberships_for_target(
                view.service.tenant_id,
                BusinessTargetKind::Service,
                view.service.service_id,
            )
            .conv_err()?;
        let (score, reasons) =
            score_host_service(&view.service, &view.instances, !memberships.is_empty());
        view.primary_score = score;
        view.primary_reasons = reasons.into_iter().map(str::to_string).collect();
    }
    Ok(finalize_ranked_host_services(views))
}

async fn rank_host_services_async<S>(
    store: &S,
    mut views: Vec<HostServiceView>,
) -> ApiResult<Vec<HostServiceView>>
where
    S: AsyncCatalogStore,
{
    for view in views.iter_mut() {
        let memberships = AsyncCatalogStore::list_active_business_memberships_for_target(
            store,
            view.service.tenant_id,
            BusinessTargetKind::Service,
            view.service.service_id,
        )
        .await
        .conv_err()?;
        let (score, reasons) =
            score_host_service(&view.service, &view.instances, !memberships.is_empty());
        view.primary_score = score;
        view.primary_reasons = reasons.into_iter().map(str::to_string).collect();
    }
    Ok(finalize_ranked_host_services(views))
}

pub(super) fn sort_host_service_views(views: &mut [HostServiceView]) {
    for view in views.iter_mut() {
        view.instances.sort_by(|left, right| {
            right
                .instance
                .last_seen_at
                .cmp(&left.instance.last_seen_at)
                .then(left.instance.instance_id.cmp(&right.instance.instance_id))
        });
    }
    views.sort_by(|left, right| left.service.name.cmp(&right.service.name));
}

pub(super) fn build_process_groups(processes: &[ProcessRuntimeState]) -> Vec<HostProcessGroupView> {
    let mut grouped: std::collections::BTreeMap<String, Vec<&ProcessRuntimeState>> =
        std::collections::BTreeMap::new();
    for process in processes {
        grouped
            .entry(process.executable.clone())
            .or_default()
            .push(process);
    }

    let mut views: Vec<_> = grouped
        .into_iter()
        .map(|(executable, members)| {
            let process_count = members.len();
            let total_memory_rss_kib = members.iter().filter_map(|item| item.memory_rss_kib).sum();

            let mut state_counts: std::collections::BTreeMap<String, usize> =
                std::collections::BTreeMap::new();
            for member in &members {
                let state = member
                    .process_state
                    .clone()
                    .unwrap_or_else(|| "-".to_string());
                *state_counts.entry(state).or_insert(0) += 1;
            }

            let mut state_summary: Vec<ProcessStateCount> = state_counts
                .into_iter()
                .map(|(state, count)| ProcessStateCount { state, count })
                .collect();
            state_summary.sort_by(|left, right| {
                right
                    .count
                    .cmp(&left.count)
                    .then(left.state.cmp(&right.state))
            });

            HostProcessGroupView {
                display_name: executable
                    .rsplit('/')
                    .next()
                    .filter(|item| !item.is_empty())
                    .unwrap_or(executable.as_str())
                    .to_string(),
                executable,
                process_count,
                total_memory_rss_kib,
                dominant_state: state_summary.first().map(|item| item.state.clone()),
                state_summary,
            }
        })
        .collect();

    views.sort_by(|left, right| {
        right
            .process_count
            .cmp(&left.process_count)
            .then(right.total_memory_rss_kib.cmp(&left.total_memory_rss_kib))
            .then(left.display_name.cmp(&right.display_name))
    });
    views
}

/// 进程概览 / 分页只关心「进程分组」，不关心服务、容器、网段、责任归属。
///
/// 以前这两个读模型都是从 `host_topology_view` 截出来的 —— 为了一份 top-N 分组，
/// 会把整棵进程树、每台机的服务（逐进程一条 binding 查询）、容器、网段全取一遍。
/// 一台上千进程的机器因此要付上千条查询，而调用方（画布主机卡）只要几个数。
/// 这里只取进程行 + 一条 `build_process_groups`。
pub(super) fn build_host_process_overview_view(
    host: HostInventory,
    processes: &[ProcessRuntimeState],
    generated_at: DateTime<Utc>,
    top_n: usize,
) -> HostProcessOverviewView {
    let total_processes = processes.len();
    let process_groups = build_process_groups(processes);
    let total_groups = process_groups.len();
    let top_groups = process_groups.into_iter().take(top_n).collect::<Vec<_>>();
    let truncated_group_count = total_groups.saturating_sub(top_groups.len());

    HostProcessOverviewView {
        host,
        total_processes,
        total_groups,
        top_groups,
        truncated_group_count,
        generated_at,
    }
}

pub(super) fn build_host_process_groups_page_view(
    host: HostInventory,
    processes: &[ProcessRuntimeState],
    generated_at: DateTime<Utc>,
    offset: usize,
    limit: usize,
) -> HostProcessGroupsPageView {
    let total_processes = processes.len();
    let process_groups = build_process_groups(processes);
    let total_groups = process_groups.len();
    let groups = process_groups
        .into_iter()
        .skip(offset)
        .take(limit)
        .collect::<Vec<_>>();
    let has_more = offset.saturating_add(groups.len()) < total_groups;

    HostProcessGroupsPageView {
        host,
        total_processes,
        total_groups,
        groups,
        limit,
        offset,
        has_more,
        generated_at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_domain::{
        InstanceEndpoint, ServiceBoundary, ServiceEntity, ServiceInstance, TenantId,
    };

    fn service_view(name: &str, service_type: ServiceType, provider: &str) -> HostServiceView {
        let now = Utc::now();
        HostServiceView {
            service: ServiceEntity {
                service_id: Uuid::new_v4(),
                tenant_id: TenantId(Uuid::nil()),
                business_id: None,
                system_id: None,
                subsystem_id: None,
                name: name.to_string(),
                namespace: None,
                service_type,
                boundary: ServiceBoundary::Internal,
                provider: Some(provider.to_string()),
                external_ref: Some(format!("test:{name}")),
                created_at: now,
                updated_at: now,
            },
            instances: Vec::new(),
            primary_rank: None,
            primary_score: 0,
            primary_reasons: Vec::new(),
        }
    }

    fn instance_with_endpoints(endpoints: &[(&str, &str, i32)]) -> HostServiceInstanceView {
        let now = Utc::now();
        let tenant_id = TenantId(Uuid::nil());
        let instance_id = Uuid::new_v4();
        HostServiceInstanceView {
            instance: ServiceInstance {
                instance_id,
                tenant_id,
                service_id: Uuid::nil(),
                workload_id: None,
                started_at: now,
                ended_at: None,
                last_seen_at: now,
            },
            bindings: Vec::new(),
            processes: Vec::new(),
            endpoints: endpoints
                .iter()
                .map(|(protocol, address, port)| InstanceEndpoint {
                    endpoint_id: Uuid::new_v4(),
                    tenant_id,
                    instance_id,
                    address: (*address).to_string(),
                    port: *port,
                    protocol: (*protocol).to_string(),
                    source: "test".to_string(),
                    valid_from: now,
                    valid_to: None,
                    created_at: now,
                    updated_at: now,
                })
                .collect(),
        }
    }

    #[test]
    fn endpoint_score_prefers_wildcard_then_routable_then_loopback() {
        assert_eq!(
            endpoint_score(&[instance_with_endpoints(&[("tcp", "0.0.0.0", 80)])]).0,
            22
        );
        assert_eq!(
            endpoint_score(&[instance_with_endpoints(&[("tcp", "::", 80)])]).0,
            22
        );
        assert_eq!(
            endpoint_score(&[instance_with_endpoints(&[("tcp", "10.0.0.5", 80)])]).0,
            12
        );
        assert_eq!(
            endpoint_score(&[instance_with_endpoints(&[("tcp", "127.0.0.1", 80)])]).0,
            3
        );
        assert_eq!(endpoint_score(&[]).0, 0);
    }

    #[test]
    fn score_host_service_rewards_business_and_penalizes_infrastructure() {
        let service = service_view("wist-evidence", ServiceType::Application, "wist:software");
        let instances = [instance_with_endpoints(&[("tcp", "0.0.0.0", 8080)])];
        let (score, reasons) = score_host_service(&service.service, &instances, true);
        assert_eq!(score, 50 + 30 + 15 + 22);
        for reason in ["业务单元归属", "应用服务", "软件资产", "对外监听"] {
            assert!(
                reasons.contains(&reason),
                "缺少依据：{reason}（{reasons:?}）"
            );
        }

        let sshd = service_view("sshd", ServiceType::Platform, "wist:discovery");
        let (score, reasons) = score_host_service(&sshd.service, &[], false);
        assert_eq!(score, 5 - 60);
        assert!(reasons.contains(&"基础设施组件"));
    }

    #[test]
    fn finalize_ranked_host_services_dedupes_by_name_keeping_stronger_identity() {
        let mut proc_identity =
            service_view("Wist-Evidence", ServiceType::Platform, "wist:discovery");
        proc_identity.primary_score = 30;
        proc_identity.instances = vec![instance_with_endpoints(&[])];
        let mut software_identity =
            service_view("wist-evidence", ServiceType::Application, "wist:software");
        software_identity.primary_score = 30;
        software_identity.instances = vec![instance_with_endpoints(&[("tcp", "0.0.0.0", 8080)])];

        let ranked = finalize_ranked_host_services(vec![proc_identity, software_identity]);
        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].service.provider.as_deref(), Some("wist:software"));
        assert_eq!(ranked[0].instances[0].endpoints.len(), 1);
        assert_eq!(ranked[0].primary_rank, Some(1));
    }

    #[test]
    fn finalize_ranked_host_services_caps_primary_at_three_and_skips_infrastructure() {
        let mut ranked = Vec::new();
        for (name, score) in [
            ("kube-apiserver", 90),
            ("app-a", 70),
            ("app-b", 60),
            ("app-c", 50),
            ("app-d", 40),
        ] {
            let mut view = service_view(name, ServiceType::Application, "wist:software");
            view.primary_score = score;
            ranked.push(view);
        }

        let ranked = finalize_ranked_host_services(ranked);
        assert_eq!(
            ranked
                .iter()
                .map(|view| view.service.name.as_str())
                .collect::<Vec<_>>(),
            vec!["kube-apiserver", "app-a", "app-b", "app-c", "app-d"]
        );
        assert_eq!(ranked[0].primary_rank, None, "基础设施组件不能占 TOP 名额");
        assert_eq!(ranked[1].primary_rank, Some(1));
        assert_eq!(ranked[2].primary_rank, Some(2));
        assert_eq!(ranked[3].primary_rank, Some(3));
        assert_eq!(ranked[4].primary_rank, None);
    }

    #[test]
    fn finalize_ranked_host_services_requires_score_threshold_for_primary() {
        let mut ranked = Vec::new();
        for (name, score) in [("app-high", 25), ("app-edge", 20), ("app-low", 19)] {
            let mut view = service_view(name, ServiceType::Application, "wist:software");
            view.primary_score = score;
            ranked.push(view);
        }

        let ranked = finalize_ranked_host_services(ranked);
        assert_eq!(ranked[0].primary_rank, Some(1));
        assert_eq!(ranked[1].primary_rank, Some(2), "刚好 20 分还算主服务");
        assert_eq!(ranked[2].primary_rank, None, "低于 20 分不标主服务");
    }

    #[test]
    fn finalize_ranked_host_services_dedupes_case_insensitively_and_deterministically() {
        let mut first = service_view("Wist-Evidence", ServiceType::Platform, "wist:discovery");
        first.primary_score = 30;
        first.service.service_id = Uuid::from_u128(1);
        let mut second = service_view("wist-evidence", ServiceType::Platform, "wist:discovery");
        second.primary_score = 30;
        second.service.service_id = Uuid::from_u128(2);

        let forward = finalize_ranked_host_services(vec![first.clone(), second.clone()]);
        let backward = finalize_ranked_host_services(vec![second, first]);
        assert_eq!(forward.len(), 1);
        assert_eq!(backward.len(), 1);
        assert_eq!(
            forward[0].service.service_id, backward[0].service.service_id,
            "同分同证据时必须按 service_id 稳定取舍，不能随输入顺序变"
        );
        assert_eq!(forward[0].service.service_id, Uuid::from_u128(1));
    }

    #[test]
    fn finalize_ranked_host_services_prefers_endpoint_evidence_on_tie() {
        let mut bare = service_view("demo", ServiceType::Platform, "wist:discovery");
        bare.primary_score = 40;
        bare.instances = vec![instance_with_endpoints(&[])];
        let mut listening = service_view("demo", ServiceType::Platform, "wist:discovery");
        listening.primary_score = 40;
        listening.instances = vec![instance_with_endpoints(&[("tcp", "0.0.0.0", 8080)])];

        let ranked = finalize_ranked_host_services(vec![bare, listening]);
        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].instances[0].endpoints.len(), 1);
    }
}
