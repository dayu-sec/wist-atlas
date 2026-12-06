//! 容器物化：把 `containers[]` 候选写成 `container_runtime` 行。
//!
//! 与进程同一套 presence 语义：容器从某轮完整快照里消失时只标 `stale_at`，不删行 ——
//! 「上周这台机跑过哪些容器」是这个资产目录该能回答的问题。两条自我限制也照抄进程：
//!
//! 1. **只比同作用域的行**：一台主机可能被多个生产者看着，不按 `ingest_scope` 过滤
//!    就会把别人的容器一起清掉。
//! 2. **快照不完整就不清扫**：宿主解析不到、或者容器列表为空时直接返回。
//!    「看不懂」与「不存在」在数据上不可区分，误标一批评活的代价更大。

use std::collections::{BTreeMap, BTreeSet};

use atlas_domain::{ContainerRuntime, ContainerRuntimeCandidate, RuntimeType};
use atlas_storage::{AsyncRuntimeStore, Page, RuntimeStore, StorageResult};
use chrono::{DateTime, Utc};
use uuid::Uuid;

use super::stable_uuid;
use crate::pipeline::{InMemoryCatalog, frame_host, unique_host_by_machine_id};

/// 一次容器物化的覆盖面，喂给快照替换清扫。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct ContainerSweep {
    pub seen: BTreeSet<Uuid>,
    pub hosts: BTreeSet<Uuid>,
    /// 宿主解析不到的候选数。大于 0 就不敢清扫。
    pub unresolved: usize,
}

pub(crate) fn materialize_containers<S>(
    store: &S,
    catalog: &InMemoryCatalog,
    containers: Vec<ContainerRuntimeCandidate>,
    now: DateTime<Utc>,
    scope: &str,
) -> StorageResult<ContainerSweep>
where
    S: RuntimeStore,
{
    let mut sweep = ContainerSweep::default();
    for candidate in containers {
        let Some(host_id) = resolve_host_id(catalog, &candidate) else {
            sweep.unresolved += 1;
            continue;
        };
        let container = build_container(&candidate, host_id, now, scope);
        store.upsert_container_runtime(&container)?;
        sweep.seen.insert(container.container_id);
        sweep.hosts.insert(container.host_id);
    }
    Ok(sweep)
}

pub(crate) async fn materialize_containers_async<S>(
    store: &S,
    catalog: &InMemoryCatalog,
    containers: Vec<ContainerRuntimeCandidate>,
    now: DateTime<Utc>,
    scope: &str,
) -> StorageResult<ContainerSweep>
where
    S: AsyncRuntimeStore,
{
    let mut sweep = ContainerSweep::default();
    for candidate in containers {
        let Some(host_id) = resolve_host_id(catalog, &candidate) else {
            sweep.unresolved += 1;
            continue;
        };
        let container = build_container(&candidate, host_id, now, scope);
        AsyncRuntimeStore::upsert_container_runtime(store, &container).await?;
        sweep.seen.insert(container.container_id);
        sweep.hosts.insert(container.host_id);
    }
    Ok(sweep)
}

/// 把本次快照没出现的容器标成 stale（只标，不删；只标首次消失那次）。
pub(crate) fn mark_stale_containers<S>(
    store: &S,
    sweep: &ContainerSweep,
    frame_hosts: &BTreeSet<Uuid>,
    scope: &str,
    at: DateTime<Utc>,
) -> StorageResult<u64>
where
    S: RuntimeStore,
{
    if sweep.unresolved > 0 {
        return Ok(0);
    }

    let mut marked = 0u64;
    for host_id in sweep_hosts(sweep, frame_hosts) {
        for mut container in list_containers_paged(store, host_id)? {
            if container.ingest_scope.as_deref() != Some(scope) {
                continue;
            }
            if sweep.seen.contains(&container.container_id) {
                continue;
            }
            container.stale_at = Some(at);
            store.upsert_container_runtime(&container)?;
            marked += 1;
        }
    }
    Ok(marked)
}

/// 清扫要作用的机器集合。
///
/// 正常情况用容器候选自带的 host。**清单为空**（`docker compose down` 之后一个容器都不剩）
/// 时只能靠“这一帧恰好一台机”确定归属 —— 多主机导入时不敢猜，宁可这轮不扫。
pub(crate) fn sweep_hosts(sweep: &ContainerSweep, frame_hosts: &BTreeSet<Uuid>) -> Vec<Uuid> {
    if !sweep.hosts.is_empty() {
        return sweep.hosts.iter().copied().collect();
    }
    if frame_hosts.len() == 1 {
        return frame_hosts.iter().copied().collect();
    }
    Vec::new()
}

pub(crate) async fn mark_stale_containers_async<S>(
    store: &S,
    sweep: &ContainerSweep,
    frame_hosts: &BTreeSet<Uuid>,
    scope: &str,
    at: DateTime<Utc>,
) -> StorageResult<u64>
where
    S: AsyncRuntimeStore,
{
    if sweep.unresolved > 0 {
        return Ok(0);
    }

    let mut marked = 0u64;
    for host_id in sweep_hosts(sweep, frame_hosts) {
        for mut container in list_containers_paged_async(store, host_id).await? {
            if container.ingest_scope.as_deref() != Some(scope) {
                continue;
            }
            if sweep.seen.contains(&container.container_id) {
                continue;
            }
            container.stale_at = Some(at);
            AsyncRuntimeStore::upsert_container_runtime(store, &container).await?;
            marked += 1;
        }
    }
    Ok(marked)
}

fn build_container(
    candidate: &ContainerRuntimeCandidate,
    host_id: Uuid,
    now: DateTime<Utc>,
    scope: &str,
) -> ContainerRuntime {
    ContainerRuntime {
        container_id: container_uuid(candidate.tenant_id, &candidate.container_key),
        tenant_id: candidate.tenant_id,
        // pod 目录还没有，先不写悬空外键；K8s 线索留在下面的文本列里。
        pod_id: None,
        host_id,
        runtime_type: RuntimeType::from_reported(&candidate.runtime_type),
        runtime_namespace: candidate.runtime_namespace.clone(),
        container_name: candidate.container_name.clone(),
        image_ref: candidate.image_ref.clone(),
        external_ref: Some(candidate.container_key.clone()),
        started_at: candidate.started_at.map(|item| item.0),
        last_seen_at: candidate.observed_at.map(|item| item.0).unwrap_or(now),
        // 看到的对象一律「活的」：upsert 会把旧的 stale_at 覆盖成 NULL，自然复活。
        stale_at: None,
        ingest_scope: Some(scope.to_string()),
        pod_uid: candidate.k8s_pod_uid.clone(),
        pod_name: candidate.k8s_pod_name.clone(),
        k8s_namespace: candidate.k8s_namespace.clone(),
    }
}

/// 容器的资产 id：由「租户 + 运行时自己的容器 id」派生。
///
/// 两处会用到它 —— 容器物化、以及端口证据里带的 `container_id`（把实例挂到容器上）。
/// 推导规则必须只有一份：盘成两份的话，「同一个容器」会变成两个资产。
pub(crate) fn container_uuid(tenant_id: atlas_domain::TenantId, container_key: &str) -> Uuid {
    stable_uuid(
        "container_runtime",
        &format!("{}:{}", tenant_id.0, container_key),
    )
}

/// 容器挂在哪台主机：帧内定位表 → `machine_id`（**唯一命中才算**）→ 主机名。
fn resolve_host_id(
    catalog: &InMemoryCatalog,
    candidate: &ContainerRuntimeCandidate,
) -> Option<Uuid> {
    // 帧内定位表优先：克隆镜像会让多台机共用 machine_id。
    if let Some(host) = frame_host(
        catalog,
        candidate.machine_id.as_deref(),
        candidate.host_name.as_deref(),
    ) {
        return Some(host.host_id);
    }
    // 帧里没有主机行时只能全局反查，但克隆机有多个同名 machine_id ——
    // 命中多台就宁可查不到，也不能静默挂到第一台。
    if let Some(machine_id) = candidate.machine_id.as_deref()
        && let Some(host) = unique_host_by_machine_id(catalog, machine_id)
    {
        return Some(host.host_id);
    }
    let host_name = candidate.host_name.as_ref()?;
    catalog
        .hosts
        .iter()
        .find(|host| &host.host_name == host_name)
        .map(|host| host.host_id)
}

const SWEEP_PAGE_LIMIT: u32 = 500;

fn list_containers_paged<S>(store: &S, host_id: Uuid) -> StorageResult<Vec<ContainerRuntime>>
where
    S: RuntimeStore,
{
    let mut items = Vec::new();
    let mut offset = 0;
    loop {
        let batch = store.list_container_runtimes_for_host(
            host_id,
            Page {
                limit: SWEEP_PAGE_LIMIT,
                offset,
            },
        )?;
        let len = batch.len();
        items.extend(batch);
        if len < SWEEP_PAGE_LIMIT as usize {
            break;
        }
        offset += len as u32;
    }
    Ok(items)
}

async fn list_containers_paged_async<S>(
    store: &S,
    host_id: Uuid,
) -> StorageResult<Vec<ContainerRuntime>>
where
    S: AsyncRuntimeStore,
{
    let mut items = Vec::new();
    let mut offset = 0;
    loop {
        let batch = AsyncRuntimeStore::list_container_runtimes_for_host(
            store,
            host_id,
            Page {
                limit: SWEEP_PAGE_LIMIT,
                offset,
            },
        )
        .await?;
        let len = batch.len();
        items.extend(batch);
        if len < SWEEP_PAGE_LIMIT as usize {
            break;
        }
        offset += len as u32;
    }
    Ok(items)
}

/// 容器按运行时分组计数（主机卡片上的一行小字）。
pub(crate) fn count_by_runtime(containers: &[ContainerRuntime]) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for container in containers {
        let key = match container.runtime_type {
            RuntimeType::Containerd => "containerd",
            RuntimeType::Docker => "docker",
            RuntimeType::CriO => "cri-o",
            RuntimeType::Process => "process",
            RuntimeType::Unknown => "unknown",
        };
        *counts.entry(key.to_string()).or_insert(0) += 1;
    }
    counts
}
