//! 监听地址 → 服务实例端点。
//!
//! 这一层做的是**推断**，不是投影：agentd 只报「这个地址在听、socket 属于 pid N」，
//! 而中心侧的模型要求 `InstEp → ServiceInstance → ServiceEntity` 一串都在。
//! 所以这里按可执行文件名造一个逻辑服务、按 (服务, 主机) 造一个实例、再按 pid 绑到进程上。
//!
//! 两条刻意的取舍：
//!
//! - **服务身份按可执行文件名跨主机归并**（`proc:nginx`）。逻辑服务本就该是一对多——
//!   「nginx 跑在 8 台机器上」比「8 个叫 nginx 的服务」有用。代价是两个不同的 `node`
//!   应用会被并成一个，这一版接受，等声明式目录（`business_catalog`）进来再纠正。
//! - **找不到宿主进程的端口直接跳过**。模型的 `InstEp` 必须挂在实例上，而实例必须有
//!   服务；给无名端口编一个 `tcp/8080` 服务只会把目录弄脏。Linux 上 inode→pid 反查
//!   在 root 下几乎是全的，这条路径很少走到。

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use atlas_domain::{
    AnchorKind, BindingScope, Confidence, ContainerRuntime, InstanceEndpoint, ProcessRuntimeState,
    RuntimeBinding, RuntimeObjectType, ServiceBoundary, ServiceEndpointCandidate, ServiceEntity,
    ServiceInstance, ServiceType, SoftwareInstance, SoftwareRole, ValidityWindow,
};
use atlas_storage::{
    AsyncSoftwareStore, CatalogStore, Page, RuntimeStore, SoftwareStore, StorageResult,
};
use chrono::{DateTime, Utc};
use uuid::Uuid;

use super::stable_uuid;
use crate::pipeline::{InMemoryCatalog, frame_host, unique_host_by_machine_id};

/// 一个端口最终要写下去的四类行。同步与异步路径共用这份「计划」，
/// 免得两边的 uuid 推导规则漂移。
struct EndpointPlan {
    service: ServiceEntity,
    instance: ServiceInstance,
    binding: RuntimeBinding,
    endpoint: InstanceEndpoint,
    /// 端口证据里带了 `container_id`、而且这个容器本轮确实被采集到时，
    /// 额外给实例挂一条「属于这个容器」的绑定。
    container_binding: Option<RuntimeBinding>,
}

impl EndpointPlan {
    fn container_id(&self) -> Option<Uuid> {
        self.container_binding
            .as_ref()
            .map(|binding| binding.object_id)
    }
}

/// 本次物化的结果。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct EndpointSweep {
    /// 写进去的监听端口数。
    pub materialized: usize,
    /// 因为找不到宿主或宿主进程而跳过的候选数。
    pub unresolved: usize,
    /// 关闭（`valid_to` 置位）的过期端点数。
    pub closed: u64,
}

/// 一次取多少行。服务实例的端点通常个位数，但清扫要翻页——
/// 只取第一页会把第 101 个以后的端点永远留着。
const ENDPOINT_PAGE_LIMIT: u32 = 200;

/// 绑定翻页的页大小。单个实例的历史绑定会随进程重启累积，不能只取第一页。
const BINDING_PAGE_LIMIT: u32 = 200;

pub(crate) fn materialize_service_endpoints<S>(
    store: &S,
    catalog: &InMemoryCatalog,
    candidates: Vec<ServiceEndpointCandidate>,
    reported: bool,
    known_containers: &BTreeSet<Uuid>,
    k8s_hints: &BTreeMap<Uuid, ContainerK8sHints>,
    sweep_hosts: &BTreeSet<Uuid>,
    now: DateTime<Utc>,
) -> StorageResult<EndpointSweep>
where
    S: CatalogStore + RuntimeStore + SoftwareStore,
{
    let mut processes_by_host: BTreeMap<Uuid, Vec<ProcessRuntimeState>> = BTreeMap::new();
    let mut containers_by_host: BTreeMap<Uuid, Vec<ContainerRuntime>> = BTreeMap::new();
    let mut software_by_host: BTreeMap<Uuid, Vec<SoftwareInstance>> = BTreeMap::new();
    let mut sweep = EndpointSweep::default();
    let mut seen_by_instance: BTreeMap<Uuid, BTreeSet<Uuid>> = BTreeMap::new();
    // 同一个服务的多个端口会产生多份相同的“计划”；服务 / 实例只需写一次，
    // 但同一容器里的多条进程绑定都要保留。
    let mut written_services: BTreeSet<Uuid> = BTreeSet::new();
    let mut written_instances: BTreeSet<Uuid> = BTreeSet::new();
    let mut written_bindings: BTreeSet<Uuid> = BTreeSet::new();
    // 同一个进程的多个端口只写一次容器归属。
    let mut attributed_processes: BTreeSet<Uuid> = BTreeSet::new();
    let mut kept_processes_by_instance: BTreeMap<Uuid, BTreeSet<Uuid>> = BTreeMap::new();
    let mut kept_containers_by_instance: BTreeMap<Uuid, BTreeSet<Uuid>> = BTreeMap::new();
    let mut close_at_by_instance: BTreeMap<Uuid, DateTime<Utc>> = BTreeMap::new();
    let mut process_targets: BTreeMap<Uuid, (Uuid, DateTime<Utc>)> = BTreeMap::new();

    for candidate in candidates {
        let Some(host_id) = resolve_host_id(catalog, &candidate) else {
            sweep.unresolved += 1;
            continue;
        };
        let processes = match processes_by_host.get(&host_id) {
            Some(processes) => processes,
            None => {
                let processes = super::process::list_process_runtime_states_paged(store, host_id)?;
                processes_by_host.insert(host_id, processes);
                processes_by_host.get(&host_id).expect("just inserted")
            }
        };
        let Some(process) = pick_process(processes, &candidate) else {
            sweep.unresolved += 1;
            continue;
        };
        // 可执行名是服务身份的最后兜底；空了就归不了类，宁可跳过也别写一条无名服务。
        if process.executable.trim().is_empty() {
            sweep.unresolved += 1;
            continue;
        }

        let k8s = candidate
            .container_id
            .as_deref()
            .map(|key| super::container_uuid(candidate.tenant_id, key))
            .and_then(|container_id| k8s_hints.get(&container_id));
        let bound_container_id = candidate
            .container_id
            .as_deref()
            .map(|key| super::container_uuid(candidate.tenant_id, key))
            .filter(|container_id| known_containers.contains(container_id));
        let container_naming = match bound_container_id {
            Some(container_id) => {
                if !containers_by_host.contains_key(&host_id) {
                    containers_by_host.insert(
                        host_id,
                        list_all_container_runtimes_for_host(store, host_id)?,
                    );
                }
                if !software_by_host.contains_key(&host_id) {
                    software_by_host.insert(
                        host_id,
                        list_all_software_instances_for_host(store, host_id)?,
                    );
                }
                let runtime = containers_by_host
                    .get(&host_id)
                    .and_then(|rows| rows.iter().find(|row| row.container_id == container_id));
                let key = runtime
                    .and_then(|row| row.external_ref.clone())
                    .or_else(|| candidate.container_id.clone())
                    .unwrap_or_default();
                (!key.trim().is_empty()).then(|| ContainerNaming {
                    key,
                    image_ref: runtime.and_then(|row| row.image_ref.clone()),
                })
            }
            None => None,
        };
        let software_rows: &[SoftwareInstance] = software_by_host
            .get(&host_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let plan = plan_endpoint(
            &candidate,
            host_id,
            process,
            now,
            known_containers,
            k8s,
            container_naming.as_ref(),
            software_rows,
        );
        if written_services.insert(plan.service.service_id) {
            store.upsert_service(&plan.service)?;
        }
        if written_instances.insert(plan.instance.instance_id) {
            store.upsert_service_instance(&plan.instance)?;
        }
        if written_bindings.insert(plan.binding.binding_id) {
            store.upsert_runtime_binding(&plan.binding)?;
        }
        if let Some(container_binding) = &plan.container_binding
            && written_bindings.insert(container_binding.binding_id)
        {
            store.upsert_runtime_binding(container_binding)?;
        }
        attribute_process_container(
            store,
            process,
            plan.container_id(),
            &mut attributed_processes,
        )?;
        store.upsert_instance_endpoint(&plan.endpoint)?;

        sweep.materialized += 1;
        let instance_id = plan.instance.instance_id;
        seen_by_instance
            .entry(instance_id)
            .or_default()
            .insert(plan.endpoint.endpoint_id);
        kept_processes_by_instance
            .entry(instance_id)
            .or_default()
            .insert(process.process_id);
        if let Some(container_id) = plan.container_id() {
            kept_containers_by_instance
                .entry(instance_id)
                .or_default()
                .insert(container_id);
        }
        close_at_by_instance
            .entry(instance_id)
            .and_modify(|at| {
                if plan.endpoint.valid_from > *at {
                    *at = plan.endpoint.valid_from;
                }
            })
            .or_insert(plan.endpoint.valid_from);
        process_targets
            .entry(process.process_id)
            .and_modify(|(_, at)| {
                if plan.endpoint.valid_from > *at {
                    *at = plan.endpoint.valid_from;
                }
            })
            .or_insert((instance_id, plan.endpoint.valid_from));
    }

    sweep.closed = close_stale_endpoints(store, reported, sweep_hosts, &seen_by_instance, now)?;
    for (instance_id, kept_processes) in &kept_processes_by_instance {
        let kept_containers = kept_containers_by_instance
            .get(instance_id)
            .cloned()
            .unwrap_or_default();
        let at = close_at_by_instance
            .get(instance_id)
            .copied()
            .unwrap_or(now);
        close_previous_bindings(
            store,
            *instance_id,
            kept_processes,
            &kept_containers,
            at,
            now,
        )?;
    }
    // 服务身份从 proc:<exe> 归一到容器/软件包后，同一进程过去挂在旧实例上的绑定要收尾，
    // 否则旧服务会一直以「活实例」的身份留在主机/业务单元拓扑里。
    for (process_id, (target_instance, at)) in &process_targets {
        close_bindings_outside_instance(store, *process_id, *target_instance, *at, now)?;
    }
    Ok(sweep)
}

pub(crate) async fn materialize_service_endpoints_async<S>(
    store: &S,
    catalog: &InMemoryCatalog,
    candidates: Vec<ServiceEndpointCandidate>,
    reported: bool,
    known_containers: &BTreeSet<Uuid>,
    k8s_hints: &BTreeMap<Uuid, ContainerK8sHints>,
    sweep_hosts: &BTreeSet<Uuid>,
    now: DateTime<Utc>,
) -> StorageResult<EndpointSweep>
where
    S: atlas_storage::AsyncRuntimeStore + atlas_storage::AsyncCatalogStore + AsyncSoftwareStore,
{
    use atlas_storage::{AsyncCatalogStore, AsyncRuntimeStore};

    let mut processes_by_host: BTreeMap<Uuid, Vec<ProcessRuntimeState>> = BTreeMap::new();
    let mut containers_by_host: BTreeMap<Uuid, Vec<ContainerRuntime>> = BTreeMap::new();
    let mut software_by_host: BTreeMap<Uuid, Vec<SoftwareInstance>> = BTreeMap::new();
    let mut sweep = EndpointSweep::default();
    let mut seen_by_instance: BTreeMap<Uuid, BTreeSet<Uuid>> = BTreeMap::new();
    let mut written_services: BTreeSet<Uuid> = BTreeSet::new();
    let mut written_instances: BTreeSet<Uuid> = BTreeSet::new();
    let mut written_bindings: BTreeSet<Uuid> = BTreeSet::new();
    let mut attributed_processes: BTreeSet<Uuid> = BTreeSet::new();
    let mut kept_processes_by_instance: BTreeMap<Uuid, BTreeSet<Uuid>> = BTreeMap::new();
    let mut kept_containers_by_instance: BTreeMap<Uuid, BTreeSet<Uuid>> = BTreeMap::new();
    let mut close_at_by_instance: BTreeMap<Uuid, DateTime<Utc>> = BTreeMap::new();
    let mut process_targets: BTreeMap<Uuid, (Uuid, DateTime<Utc>)> = BTreeMap::new();

    for candidate in candidates {
        let Some(host_id) = resolve_host_id(catalog, &candidate) else {
            sweep.unresolved += 1;
            continue;
        };
        if !processes_by_host.contains_key(&host_id) {
            let processes =
                super::process::list_process_runtime_states_paged_async(store, host_id).await?;
            processes_by_host.insert(host_id, processes);
        }
        let Some(process) = pick_process(
            processes_by_host.get(&host_id).expect("inserted above"),
            &candidate,
        ) else {
            sweep.unresolved += 1;
            continue;
        };
        if process.executable.trim().is_empty() {
            sweep.unresolved += 1;
            continue;
        }

        let k8s = candidate
            .container_id
            .as_deref()
            .map(|key| super::container_uuid(candidate.tenant_id, key))
            .and_then(|container_id| k8s_hints.get(&container_id));
        let bound_container_id = candidate
            .container_id
            .as_deref()
            .map(|key| super::container_uuid(candidate.tenant_id, key))
            .filter(|container_id| known_containers.contains(container_id));
        let container_naming = match bound_container_id {
            Some(container_id) => {
                if !containers_by_host.contains_key(&host_id) {
                    let containers =
                        list_all_container_runtimes_for_host_async(store, host_id).await?;
                    containers_by_host.insert(host_id, containers);
                }
                if !software_by_host.contains_key(&host_id) {
                    let software =
                        list_all_software_instances_for_host_async(store, host_id).await?;
                    software_by_host.insert(host_id, software);
                }
                let runtime = containers_by_host
                    .get(&host_id)
                    .and_then(|rows| rows.iter().find(|row| row.container_id == container_id));
                let key = runtime
                    .and_then(|row| row.external_ref.clone())
                    .or_else(|| candidate.container_id.clone())
                    .unwrap_or_default();
                (!key.trim().is_empty()).then(|| ContainerNaming {
                    key,
                    image_ref: runtime.and_then(|row| row.image_ref.clone()),
                })
            }
            None => None,
        };
        let software_rows: &[SoftwareInstance] = software_by_host
            .get(&host_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let plan = plan_endpoint(
            &candidate,
            host_id,
            process,
            now,
            known_containers,
            k8s,
            container_naming.as_ref(),
            software_rows,
        );
        if written_services.insert(plan.service.service_id) {
            AsyncCatalogStore::upsert_service(store, &plan.service).await?;
        }
        if written_instances.insert(plan.instance.instance_id) {
            AsyncRuntimeStore::upsert_service_instance(store, &plan.instance).await?;
        }
        if written_bindings.insert(plan.binding.binding_id) {
            AsyncRuntimeStore::upsert_runtime_binding(store, &plan.binding).await?;
        }
        if let Some(container_binding) = &plan.container_binding
            && written_bindings.insert(container_binding.binding_id)
        {
            AsyncRuntimeStore::upsert_runtime_binding(store, container_binding).await?;
        }
        attribute_process_container_async(
            store,
            process,
            plan.container_id(),
            &mut attributed_processes,
        )
        .await?;
        AsyncRuntimeStore::upsert_instance_endpoint(store, &plan.endpoint).await?;

        sweep.materialized += 1;
        let instance_id = plan.instance.instance_id;
        seen_by_instance
            .entry(instance_id)
            .or_default()
            .insert(plan.endpoint.endpoint_id);
        kept_processes_by_instance
            .entry(instance_id)
            .or_default()
            .insert(process.process_id);
        if let Some(container_id) = plan.container_id() {
            kept_containers_by_instance
                .entry(instance_id)
                .or_default()
                .insert(container_id);
        }
        close_at_by_instance
            .entry(instance_id)
            .and_modify(|at| {
                if plan.endpoint.valid_from > *at {
                    *at = plan.endpoint.valid_from;
                }
            })
            .or_insert(plan.endpoint.valid_from);
        process_targets
            .entry(process.process_id)
            .and_modify(|(_, at)| {
                if plan.endpoint.valid_from > *at {
                    *at = plan.endpoint.valid_from;
                }
            })
            .or_insert((instance_id, plan.endpoint.valid_from));
    }

    sweep.closed =
        close_stale_endpoints_async(store, reported, sweep_hosts, &seen_by_instance, now).await?;
    for (instance_id, kept_processes) in &kept_processes_by_instance {
        let kept_containers = kept_containers_by_instance
            .get(instance_id)
            .cloned()
            .unwrap_or_default();
        let at = close_at_by_instance
            .get(instance_id)
            .copied()
            .unwrap_or(now);
        close_previous_bindings_async(
            store,
            *instance_id,
            kept_processes,
            &kept_containers,
            at,
            now,
        )
        .await?;
    }
    for (process_id, (target_instance, at)) in &process_targets {
        close_bindings_outside_instance_async(store, *process_id, *target_instance, *at, now)
            .await?;
    }
    Ok(sweep)
}

/// 端口证据顺带回答了「这个进程属于哪个容器」。
/// agentd 的进程探针目前不带容器线索，而持有 socket 的进程与这个 socket 的容器归属
/// 来自同一次观测 —— 用它补 `process_runtime_state.container_id` 是直接证据，不是推测。
///
/// 只在进程**还活着**时写：给一条已经 stale 的行补容器 id，upsert 会把 `stale_at` 抹掉，
/// 等于把退出的进程写活了。
fn attribute_process_container<S>(
    store: &S,
    process: &ProcessRuntimeState,
    container_id: Option<Uuid>,
    attributed: &mut BTreeSet<Uuid>,
) -> StorageResult<()>
where
    S: RuntimeStore,
{
    let Some(container_id) = container_id else {
        return Ok(());
    };
    if process.stale_at.is_some() || process.container_id == Some(container_id) {
        return Ok(());
    }
    if !attributed.insert(process.process_id) {
        return Ok(());
    }
    store.upsert_process_runtime_state(&ProcessRuntimeState {
        container_id: Some(container_id),
        ..process.clone()
    })
}

async fn attribute_process_container_async<S>(
    store: &S,
    process: &ProcessRuntimeState,
    container_id: Option<Uuid>,
    attributed: &mut BTreeSet<Uuid>,
) -> StorageResult<()>
where
    S: atlas_storage::AsyncRuntimeStore,
{
    let Some(container_id) = container_id else {
        return Ok(());
    };
    if process.stale_at.is_some() || process.container_id == Some(container_id) {
        return Ok(());
    }
    if !attributed.insert(process.process_id) {
        return Ok(());
    }
    atlas_storage::AsyncRuntimeStore::upsert_process_runtime_state(
        store,
        &ProcessRuntimeState {
            container_id: Some(container_id),
            ..process.clone()
        },
    )
    .await
}

/// 本帧容器候选里的 k8s 线索（按稳定容器 id 索引）。
///
/// 只保留三件套齐全的（namespace / pod_uid / pod_name）：缺一个就拼不出稳定的
/// 服务身份，宁可按可执行名退回，也不要造一个会漂的名字。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContainerK8sHints {
    pub namespace: String,
    pub pod_uid: String,
    pub pod_name: String,
}

pub(crate) fn k8s_hints_by_container(
    candidates: &[atlas_domain::ContainerRuntimeCandidate],
) -> BTreeMap<Uuid, ContainerK8sHints> {
    let mut hints = BTreeMap::new();
    for candidate in candidates {
        let (Some(namespace), Some(pod_uid), Some(pod_name)) = (
            candidate.k8s_namespace.as_deref(),
            candidate.k8s_pod_uid.as_deref(),
            candidate.k8s_pod_name.as_deref(),
        ) else {
            continue;
        };
        if namespace.trim().is_empty() || pod_uid.trim().is_empty() || pod_name.trim().is_empty() {
            continue;
        }
        hints.insert(
            super::container_uuid(candidate.tenant_id, &candidate.container_key),
            ContainerK8sHints {
                namespace: namespace.to_string(),
                pod_uid: pod_uid.to_string(),
                pod_name: pod_name.to_string(),
            },
        );
    }
    hints
}

/// 从 pod 名里剥掉生成后缀，拿工作负载名。
///
/// - Deployment：`<app>-<rs-hash>-<pod-hash>` → `<app>`
/// - DaemonSet / Job：`<app>-<hash>` → `<app>`
/// - StatefulSet：`<app>-<ordinal>` → `<app>`
///
/// 认不出后缀就原样保留（例如 `nginx-abc`），不做更激进的猜测。
pub(crate) fn k8s_app_name(pod_name: &str) -> String {
    let parts: Vec<&str> = pod_name.split('-').collect();
    let is_hash = |part: &str| {
        (5..=10).contains(&part.len())
            && part
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            && part.chars().any(|c| c.is_ascii_digit())
    };
    let is_ordinal = |part: &str| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit());

    let mut keep = parts.len();
    if keep >= 2 && is_ordinal(parts[keep - 1]) {
        keep -= 1;
    } else if keep >= 3 && is_hash(parts[keep - 1]) && is_hash(parts[keep - 2]) {
        keep -= 2;
    } else if keep >= 2 && is_hash(parts[keep - 1]) {
        keep -= 1;
    }
    let base = parts[..keep].join("-");
    if base.is_empty() {
        pod_name.to_string()
    } else {
        base
    }
}

/// 端点所在容器的命名线索（来自 `container_runtime` / `software_instance`）。
///
/// 容器里的进程可执行名通常只是运行时壳子（`python3.10` / `java` / `node`），
/// 不是业务服务名；优先用容器绑定的软件包名，其次用镜像仓库名。
struct ContainerNaming {
    /// 采集侧容器 id（`container_runtime.external_ref`，也是 `software_instance.anchor_value`）。
    key: String,
    image_ref: Option<String>,
}

/// 把镜像引用拆成「仓库名」：去掉 digest / tag / registry / 组织路径。
///
/// 例：`dysec.../zalando/spilo-16:3.3-p1` → `spilo-16`；
/// `docker.io/library/postgres:16` → `postgres`；`registry:5000/team/app:1.2` → `app`。
fn image_service_name(image_ref: &str) -> Option<String> {
    let trimmed = image_ref.trim();
    if trimmed.is_empty() {
        return None;
    }
    let without_digest = trimmed.split('@').next().unwrap_or(trimmed).trim();
    let last_slash = without_digest.rfind('/');
    let last_colon = without_digest.rfind(':');
    let without_tag = match last_colon {
        Some(index) if last_slash.is_none_or(|slash| index > slash) => &without_digest[..index],
        _ => without_digest,
    };
    let name = without_tag.rsplit('/').next().unwrap_or("").trim();
    (!name.is_empty()).then(|| name.to_string())
}

fn software_rank(row: &SoftwareInstance, port: i32) -> (u8, u8) {
    let port_match = row.listeners.iter().any(|listener| listener.port == port) as u8;
    let role = row
        .role
        .iter()
        .map(|role| match role {
            SoftwareRole::BusinessRuntime | SoftwareRole::ExposedService => 3u8,
            SoftwareRole::Middleware => 2,
            SoftwareRole::Runtime => 1,
            SoftwareRole::Agent => 0,
        })
        .max()
        .unwrap_or(0);
    (port_match, role)
}

/// 这个容器上最具体的一个软件包：先看 listener 端口是否命中，再看角色权重。
fn pick_software_package<'a>(
    rows: &'a [SoftwareInstance],
    container_key: &str,
    port: i32,
) -> Option<&'a SoftwareInstance> {
    let key = container_key.trim();
    if key.is_empty() {
        return None;
    }
    let mut matches: Vec<&SoftwareInstance> = rows
        .iter()
        .filter(|row| {
            row.anchor_kind == AnchorKind::Container
                && row.anchor_value.trim() == key
                && row
                    .claimed_package_name
                    .as_deref()
                    .is_some_and(|name| !name.trim().is_empty())
        })
        .collect();
    matches.sort_by(|left, right| {
        software_rank(right, port)
            .cmp(&software_rank(left, port))
            .then_with(|| {
                let left_name = left.claimed_package_name.as_deref().unwrap_or("").trim();
                let right_name = right.claimed_package_name.as_deref().unwrap_or("").trim();
                left_name.cmp(right_name)
            })
            .then_with(|| left.claimed_version.cmp(&right.claimed_version))
    });
    matches.into_iter().next()
}

fn service_type_for_roles(roles: &[SoftwareRole]) -> ServiceType {
    if roles.contains(&SoftwareRole::Middleware) {
        ServiceType::Data
    } else if roles.contains(&SoftwareRole::BusinessRuntime)
        || roles.contains(&SoftwareRole::ExposedService)
    {
        ServiceType::Application
    } else {
        ServiceType::Platform
    }
}

fn resolve_service_identity(
    executable_name: &str,
    k8s: Option<&ContainerK8sHints>,
    container: Option<&ContainerNaming>,
    software: &[SoftwareInstance],
    port: i32,
) -> (String, String, ServiceType, Option<String>, &'static str) {
    // 容器带 k8s 线索时按「命名空间 + 工作负载」识别服务：同一个 Deployment 的
    // 多个副本归成一个服务，名字也不再是压缩包里的可执行名（`java` / `nginx`）。
    if let Some(hints) = k8s {
        let app = k8s_app_name(&hints.pod_name);
        return (
            app.clone(),
            format!("k8s:{}:{}", hints.namespace, app),
            ServiceType::Application,
            Some(hints.namespace.clone()),
            "wist:k8s",
        );
    }

    if let Some(naming) = container {
        // 1) 容器上有 governed_software 的证据：包名就是最接近业务服务的名字。
        if let Some(row) = pick_software_package(software, &naming.key, port) {
            let name = row
                .claimed_package_name
                .as_deref()
                .unwrap_or("")
                .trim()
                .to_string();
            return (
                name.clone(),
                format!("pkg:{}", name.to_ascii_lowercase()),
                service_type_for_roles(&row.role),
                None,
                "wist:software",
            );
        }
        // 2) 没有软件清单就退到镜像仓库名（去掉 tag / registry）。
        if let Some(repo) = naming.image_ref.as_deref().and_then(image_service_name) {
            return (
                repo.clone(),
                format!("image:{}", repo.to_ascii_lowercase()),
                ServiceType::Platform,
                None,
                "wist:container",
            );
        }
    }

    // 3) 兜底：可执行文件 basename。
    (
        executable_name.to_string(),
        format!("proc:{executable_name}"),
        // 从进程推断不出业务语义，给一个最不误导的默认值：
        // 「本机平台组件」，边界按内部资源处理。声明式目录进来后会覆盖。
        ServiceType::Platform,
        None,
        "wist:discovery",
    )
}

/// 把候选推导成几行。纯函数，方便单测。
///
/// `known_containers` 是本轮采集到的容器 id：端口证据里带的 `container_id` 只有
/// 在容器本身也被看到时才建绑定 —— 否则会造出一条指向不存在容器的边。
fn plan_endpoint(
    candidate: &ServiceEndpointCandidate,
    host_id: Uuid,
    process: &ProcessRuntimeState,
    now: DateTime<Utc>,
    known_containers: &BTreeSet<Uuid>,
    k8s: Option<&ContainerK8sHints>,
    container: Option<&ContainerNaming>,
    software: &[SoftwareInstance],
) -> EndpointPlan {
    let tenant_id = candidate.tenant_id;
    let observed_at = candidate.observed_at.map(|item| item.0).unwrap_or(now);

    // 服务名取可执行文件的 basename：`/usr/sbin/sshd` → `sshd`。
    // 进程候选里带的是 agentd 的 `process.executable.name`，Linux 上是全路径。
    let executable_name = Path::new(&process.executable)
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or(&process.executable)
        .to_string();

    let bound_container_id = candidate
        .container_id
        .as_deref()
        .map(|key| super::container_uuid(tenant_id, key))
        .filter(|container_id| known_containers.contains(container_id));

    let (service_name, service_ref, service_type, service_namespace, provider) =
        resolve_service_identity(&executable_name, k8s, container, software, candidate.port);
    let service_id = stable_uuid("service", &format!("{}:{}", tenant_id.0, service_ref));

    let service = ServiceEntity {
        service_id,
        tenant_id,
        business_id: None,
        system_id: None,
        subsystem_id: None,
        name: service_name,
        namespace: service_namespace,
        service_type,
        boundary: ServiceBoundary::Internal,
        provider: Some(provider.to_string()),
        external_ref: Some(service_ref),
        created_at: now,
        updated_at: now,
    };

    // 端点归属的容器（只认本轮确实采到的容器）。
    // 实例粒度：
    // - k8s：按 pod 分，同一台机上的多个副本不会并成一个；
    // - 普通容器：按容器分，同一台机上两个容器监听同一个端口也不会撞 stable uuid；
    // - 裸进程：一台主机一个实例。
    let instance_scope = match (k8s, bound_container_id) {
        (Some(hints), _) => format!("pod:{}", hints.pod_uid),
        (None, Some(container_id)) => format!("container:{container_id}"),
        (None, None) => format!("host:{host_id}"),
    };
    let instance_id = stable_uuid(
        "service_instance",
        &format!("{}:{}:{}", tenant_id.0, service_id, instance_scope),
    );
    let instance = ServiceInstance {
        instance_id,
        tenant_id,
        service_id,
        workload_id: None,
        started_at: process.started_at,
        ended_at: None,
        last_seen_at: observed_at,
    };

    let binding = RuntimeBinding {
        binding_id: stable_uuid(
            "runtime_binding",
            &format!("{}:{}:process", instance_id, process.process_id),
        ),
        instance_id,
        object_type: RuntimeObjectType::Process,
        object_id: process.process_id,
        scope: BindingScope::Observed,
        // socket owner 是强证据：这个进程确实持有这个监听 socket。
        confidence: Confidence::High,
        source: "runtime_probe".to_string(),
        validity: ValidityWindow {
            valid_from: observed_at,
            valid_to: None,
        },
        created_at: now,
        updated_at: now,
    };

    let endpoint_id = stable_uuid(
        "instance_endpoint",
        &format!(
            "{}:{}:{}:{}",
            instance_id, candidate.protocol, candidate.address, candidate.port
        ),
    );
    let endpoint = InstanceEndpoint {
        endpoint_id,
        tenant_id,
        instance_id,
        address: candidate.address.clone(),
        port: candidate.port,
        protocol: candidate.protocol.clone(),
        source: "runtime_probe".to_string(),
        valid_from: observed_at,
        valid_to: None,
        created_at: now,
        updated_at: now,
    };

    let container_binding = bound_container_id.map(|container_id| RuntimeBinding {
        binding_id: stable_uuid(
            "runtime_binding",
            &format!("{instance_id}:{container_id}:container"),
        ),
        instance_id,
        object_type: RuntimeObjectType::Container,
        object_id: container_id,
        scope: BindingScope::Observed,
        // 端口探针同时给出了 socket 归属和容器归属：这是直接观测，不是推测。
        confidence: Confidence::High,
        source: "runtime_probe".to_string(),
        validity: ValidityWindow {
            valid_from: observed_at,
            valid_to: None,
        },
        created_at: now,
        updated_at: now,
    });

    EndpointPlan {
        service,
        instance,
        binding,
        endpoint,
        container_binding,
    }
}

/// 在主机进程里挑出持有该 socket 的那一个。
///
/// pid 会被复用，`list_process_runtime_states` 又会把已 stale 的行一起返回，
/// 所以不能 `find(pid == ...)` 了事：
///
/// 1. 有 `process_identity` 时先按身份精确匹配（只有它能区分同 pid 的不同进程）；
/// 2. 否则在同 pid 里优先**没 stale** 的，再比 `observed_at` 取最新。
fn pick_process<'a>(
    processes: &'a [ProcessRuntimeState],
    candidate: &ServiceEndpointCandidate,
) -> Option<&'a ProcessRuntimeState> {
    let pid = candidate.pid?;
    let mut same_pid = processes.iter().filter(|process| process.pid == pid);
    let first = same_pid.next()?;
    let mut candidates = vec![first];
    candidates.extend(same_pid);

    if let Some(identity) = candidate.process_identity.as_deref() {
        let matched = candidates
            .iter()
            .copied()
            .filter(|process| {
                process
                    .external_ref
                    .as_deref()
                    .map(|reference| reference.ends_with(identity))
                    .unwrap_or(false)
            })
            .max_by_key(|process| (process.stale_at.is_none(), process.observed_at.0));
        if let Some(process) = matched {
            return Some(process);
        }
    }

    candidates
        .into_iter()
        .max_by_key(|process| (process.stale_at.is_none(), process.observed_at.0))
}

/// 端点挂在哪台主机：帧内定位表 → `machine_id`（**唯一命中才算**）→ 主机名。
fn resolve_host_id(
    catalog: &InMemoryCatalog,
    candidate: &ServiceEndpointCandidate,
) -> Option<Uuid> {
    // 帧内定位表优先：克隆镜像会让多台机共用 machine_id。
    if let Some(host) = frame_host(
        catalog,
        candidate.machine_id.as_deref(),
        candidate.host_name.as_deref(),
    ) {
        return Some(host.host_id);
    }
    if let Some(machine_id) = candidate.machine_id.as_deref()
        && let Some(host) = unique_host_by_machine_id(catalog, machine_id)
    {
        return Some(host.host_id);
    }

    let host_name = candidate.host_name.as_deref()?;
    catalog
        .hosts
        .iter()
        .find(|host| host.host_name == host_name)
        .map(|host| host.host_id)
}

/// 本次快照里没再出现的端点：置 `valid_to`，不删行。
///
/// 两层差异：
///
/// - **本轮的实例**：跟本轮的端口集比，没出现的关掉（端口集变了，进程还活着）；
/// - **本主机上本轮根本没碰到的实例**（进程还在、端口全关了）：按 host 把实例拉出来一起比。
///   不这么做的话，关掉的端口会永远显示在暴露面上 —— 那比缺数据更糟。
///
/// `reported == false`（输入里没 `service_endpoints` 字段）时一律不清扫：
/// 采集端不支持端点的情况不能当成「一个端口都没开」。
fn close_stale_endpoints<S>(
    store: &S,
    reported: bool,
    sweep_hosts: &BTreeSet<Uuid>,
    seen_by_instance: &BTreeMap<Uuid, BTreeSet<Uuid>>,
    now: DateTime<Utc>,
) -> StorageResult<u64>
where
    S: RuntimeStore,
{
    if !reported {
        return Ok(0);
    }

    let mut instance_ids: BTreeSet<Uuid> = seen_by_instance.keys().copied().collect();
    for host_id in sweep_hosts {
        instance_ids.extend(store.list_instance_ids_for_host(*host_id)?);
    }

    let empty: BTreeSet<Uuid> = BTreeSet::new();
    let mut closed = 0;
    for instance_id in instance_ids {
        let seen = seen_by_instance.get(&instance_id).unwrap_or(&empty);
        for endpoint in list_live_endpoints(store, instance_id)? {
            if seen.contains(&endpoint.endpoint_id) {
                continue;
            }
            // 和 `close_superseded_host_net_assocs` 同一套判断：只封**严格早于本帧**
            // 打开的行。端点起点来自采集端的 `observed_at`，乱序快照或时钟偏差时可能
            // 晚于帧时间 —— 那时「本帧没看到它」不构成关闭证据，硬写 `valid_to = now`
            // 就是倒挂窗口，`instance_endpoint_check` 会拒掉整帧。宁可留给下一帧。
            //
            // 门槛留 1µs：`timestamptz` 是微秒精度，写入时会四舍五入；
            // 比起点晚不到 1µs 的时刻落库后可能和起点相等，照样触发 CHECK。
            if now < endpoint.valid_from + chrono::Duration::microseconds(1) {
                continue;
            }
            store.close_instance_endpoint(endpoint.endpoint_id, now)?;
            closed += 1;
        }
    }
    Ok(closed)
}

/// 把该实例指向**其它进程**的未关闭绑定收尾。
///
/// `runtime_binding` 的有效期就是「这段时间这个实例由这个进程在跑」。
/// 进程重启后接管同一个端口时，实例 id 不变（服务 + 主机决定），
/// 但宿主进程变了 —— 旧绑定到此为止。
fn close_previous_bindings<S>(
    store: &S,
    instance_id: Uuid,
    keep_processes: &BTreeSet<Uuid>,
    keep_containers: &BTreeSet<Uuid>,
    at: DateTime<Utc>,
    now: DateTime<Utc>,
) -> StorageResult<()>
where
    S: RuntimeStore,
{
    for binding in list_bindings_for_instance(store, instance_id)? {
        if binding.validity.valid_to.is_some() {
            continue;
        }
        let still_current = match binding.object_type {
            RuntimeObjectType::Process => keep_processes.contains(&binding.object_id),
            RuntimeObjectType::Container => keep_containers.contains(&binding.object_id),
            // pod 绑定不由这里维护。
            RuntimeObjectType::Pod => true,
        };
        if still_current {
            continue;
        }
        // 只有**严格更新**的证据才能收尾。`at` 是这一帧的端点观测时刻；它不晚于
        // 绑定起点时（乱序快照 / 采集端时钟偏差），这条证据描述的是比窗口更早的
        // 状态，无权宣布「旧绑定到此为止」。
        //
        // 硬写会得到 `valid_to <= valid_from`，`runtime_binding_check` 拒掉整帧；
        // 编一个 1µs 最短窗口虽然能绕过约束，却会把「谁在跑」篡改成假答案。
        // 两条证据互相矛盾时，不行动、留给下一帧才是唯一诚实的做法。
        //
        // 门槛留 1µs：`timestamptz` 是微秒精度，写入时会四舍五入；比起点晚
        // 不到 1µs 的时刻落库后可能和起点相等，照样触发 CHECK。
        if at < binding.validity.valid_from + chrono::Duration::microseconds(1) {
            continue;
        }
        close_runtime_binding(store, &binding, at, now)?;
    }
    Ok(())
}

fn close_runtime_binding<S>(
    store: &S,
    binding: &RuntimeBinding,
    at: DateTime<Utc>,
    now: DateTime<Utc>,
) -> StorageResult<()>
where
    S: RuntimeStore,
{
    let closed = RuntimeBinding {
        validity: ValidityWindow {
            valid_from: binding.validity.valid_from,
            valid_to: Some(at),
        },
        updated_at: now,
        ..binding.clone()
    };
    store.upsert_runtime_binding(&closed)
}

/// 同一个进程已经挂到新实例时，把它过去挂在其它实例上的未关闭绑定收尾。
///
/// 服务身份从 `proc:<exe>` 归一到容器/软件包后，旧实例的绑定如果不关，
/// 旧服务会一直被 `list_instance_ids_for_host` 当成现役服务挂回拓扑。
async fn close_bindings_outside_instance_async<S>(
    store: &S,
    process_id: Uuid,
    keep_instance: Uuid,
    at: DateTime<Utc>,
    now: DateTime<Utc>,
) -> StorageResult<()>
where
    S: atlas_storage::AsyncRuntimeStore,
{
    use atlas_storage::AsyncRuntimeStore;

    let mut old_instances = BTreeSet::new();
    for binding in
        list_bindings_for_object_async(store, RuntimeObjectType::Process, process_id).await?
    {
        if binding.validity.valid_to.is_some() || binding.instance_id == keep_instance {
            continue;
        }
        if at < binding.validity.valid_from + chrono::Duration::microseconds(1) {
            continue;
        }
        let closed = RuntimeBinding {
            validity: ValidityWindow {
                valid_from: binding.validity.valid_from,
                valid_to: Some(at),
            },
            updated_at: now,
            ..binding
        };
        AsyncRuntimeStore::upsert_runtime_binding(store, &closed).await?;
        old_instances.insert(closed.instance_id);
    }
    for old_instance in old_instances {
        for binding in list_bindings_for_instance_async(store, old_instance).await? {
            if binding.validity.valid_to.is_some() {
                continue;
            }
            if at < binding.validity.valid_from + chrono::Duration::microseconds(1) {
                continue;
            }
            let closed = RuntimeBinding {
                validity: ValidityWindow {
                    valid_from: binding.validity.valid_from,
                    valid_to: Some(at),
                },
                updated_at: now,
                ..binding
            };
            AsyncRuntimeStore::upsert_runtime_binding(store, &closed).await?;
        }
    }
    Ok(())
}

async fn close_previous_bindings_async<S>(
    store: &S,
    instance_id: Uuid,
    keep_processes: &BTreeSet<Uuid>,
    keep_containers: &BTreeSet<Uuid>,
    at: DateTime<Utc>,
    now: DateTime<Utc>,
) -> StorageResult<()>
where
    S: atlas_storage::AsyncRuntimeStore,
{
    use atlas_storage::AsyncRuntimeStore;

    for binding in list_bindings_for_instance_async(store, instance_id).await? {
        if binding.validity.valid_to.is_some() {
            continue;
        }
        let still_current = match binding.object_type {
            RuntimeObjectType::Process => keep_processes.contains(&binding.object_id),
            RuntimeObjectType::Container => keep_containers.contains(&binding.object_id),
            RuntimeObjectType::Pod => true,
        };
        if still_current {
            continue;
        }
        // 与同步版同一判断：证据不比窗口起点新 1µs 以上，就不能用它收尾。
        if at < binding.validity.valid_from + chrono::Duration::microseconds(1) {
            continue;
        }
        let closed = RuntimeBinding {
            validity: ValidityWindow {
                valid_from: binding.validity.valid_from,
                valid_to: Some(at),
            },
            updated_at: now,
            ..binding
        };
        AsyncRuntimeStore::upsert_runtime_binding(store, &closed).await?;
    }
    Ok(())
}

fn close_bindings_outside_instance<S>(
    store: &S,
    process_id: Uuid,
    keep_instance: Uuid,
    at: DateTime<Utc>,
    now: DateTime<Utc>,
) -> StorageResult<()>
where
    S: RuntimeStore,
{
    let mut old_instances = BTreeSet::new();
    for binding in list_bindings_for_object(store, RuntimeObjectType::Process, process_id)? {
        if binding.validity.valid_to.is_some() || binding.instance_id == keep_instance {
            continue;
        }
        if at < binding.validity.valid_from + chrono::Duration::microseconds(1) {
            continue;
        }
        close_runtime_binding(store, &binding, at, now)?;
        old_instances.insert(binding.instance_id);
    }
    for old_instance in old_instances {
        for binding in list_bindings_for_instance(store, old_instance)? {
            if binding.validity.valid_to.is_some() {
                continue;
            }
            if at < binding.validity.valid_from + chrono::Duration::microseconds(1) {
                continue;
            }
            close_runtime_binding(store, &binding, at, now)?;
        }
    }
    Ok(())
}

/// 按对象读绑定（`list_runtime_bindings_for_object` 分页）。

/// 翻页取完一个实例的活端点：只取第一页会把第 101 个之后的端点永远留着。
fn list_live_endpoints<S>(store: &S, instance_id: Uuid) -> StorageResult<Vec<InstanceEndpoint>>
where
    S: RuntimeStore,
{
    let mut items = Vec::new();
    let mut offset = 0;
    loop {
        let batch = store.list_instance_endpoints(
            instance_id,
            Page {
                limit: ENDPOINT_PAGE_LIMIT,
                offset,
            },
        )?;
        let len = batch.len();
        items.extend(batch);
        if len < ENDPOINT_PAGE_LIMIT as usize {
            break;
        }
        offset += len as u32;
    }
    Ok(items)
}

async fn list_live_endpoints_async<S>(
    store: &S,
    instance_id: Uuid,
) -> StorageResult<Vec<InstanceEndpoint>>
where
    S: atlas_storage::AsyncRuntimeStore,
{
    use atlas_storage::AsyncRuntimeStore;

    let mut items = Vec::new();
    let mut offset = 0;
    loop {
        let batch = AsyncRuntimeStore::list_instance_endpoints(
            store,
            instance_id,
            Page {
                limit: ENDPOINT_PAGE_LIMIT,
                offset,
            },
        )
        .await?;
        let len = batch.len();
        items.extend(batch);
        if len < ENDPOINT_PAGE_LIMIT as usize {
            break;
        }
        offset += len as u32;
    }
    Ok(items)
}

/// 翻页取完一个实例的绑定。
///
/// 收尾时不能只看第一页：真库按 `created_at ASC` 排序，重启反复的实例会把
/// 未关闭的绑定推到 100 条以后，旧绑定就永远收不了尾（「谁在跑」两个答案）。
fn list_bindings_for_instance<S>(store: &S, instance_id: Uuid) -> StorageResult<Vec<RuntimeBinding>>
where
    S: RuntimeStore,
{
    let mut items = Vec::new();
    let mut offset = 0;
    loop {
        let batch = store.list_runtime_bindings_for_instance(
            instance_id,
            Page {
                limit: BINDING_PAGE_LIMIT,
                offset,
            },
        )?;
        let len = batch.len();
        items.extend(batch);
        if len < BINDING_PAGE_LIMIT as usize {
            break;
        }
        offset += len as u32;
    }
    Ok(items)
}

async fn list_bindings_for_instance_async<S>(
    store: &S,
    instance_id: Uuid,
) -> StorageResult<Vec<RuntimeBinding>>
where
    S: atlas_storage::AsyncRuntimeStore,
{
    use atlas_storage::AsyncRuntimeStore;

    let mut items = Vec::new();
    let mut offset = 0;
    loop {
        let batch = AsyncRuntimeStore::list_runtime_bindings_for_instance(
            store,
            instance_id,
            Page {
                limit: BINDING_PAGE_LIMIT,
                offset,
            },
        )
        .await?;
        let len = batch.len();
        items.extend(batch);
        if len < BINDING_PAGE_LIMIT as usize {
            break;
        }
        offset += len as u32;
    }
    Ok(items)
}

fn list_bindings_for_object<S>(
    store: &S,
    object_type: RuntimeObjectType,
    object_id: Uuid,
) -> StorageResult<Vec<RuntimeBinding>>
where
    S: RuntimeStore,
{
    let mut items = Vec::new();
    let mut offset = 0;
    loop {
        let batch = store.list_runtime_bindings_for_object(
            object_type,
            object_id,
            Page {
                limit: BINDING_PAGE_LIMIT,
                offset,
            },
        )?;
        let len = batch.len();
        items.extend(batch);
        if len < BINDING_PAGE_LIMIT as usize {
            break;
        }
        offset += len as u32;
    }
    Ok(items)
}

async fn list_bindings_for_object_async<S>(
    store: &S,
    object_type: RuntimeObjectType,
    object_id: Uuid,
) -> StorageResult<Vec<RuntimeBinding>>
where
    S: atlas_storage::AsyncRuntimeStore,
{
    use atlas_storage::AsyncRuntimeStore;

    let mut items = Vec::new();
    let mut offset = 0;
    loop {
        let batch = AsyncRuntimeStore::list_runtime_bindings_for_object(
            store,
            object_type,
            object_id,
            Page {
                limit: BINDING_PAGE_LIMIT,
                offset,
            },
        )
        .await?;
        let len = batch.len();
        items.extend(batch);
        if len < BINDING_PAGE_LIMIT as usize {
            break;
        }
        offset += len as u32;
    }
    Ok(items)
}

const CACHE_PAGE_LIMIT: u32 = 200;

fn list_all_container_runtimes_for_host<S>(
    store: &S,
    host_id: Uuid,
) -> StorageResult<Vec<ContainerRuntime>>
where
    S: RuntimeStore,
{
    let mut items = Vec::new();
    let mut offset = 0;
    loop {
        let batch = store.list_container_runtimes_for_host(
            host_id,
            Page {
                limit: CACHE_PAGE_LIMIT,
                offset,
            },
        )?;
        let len = batch.len();
        items.extend(batch);
        if len < CACHE_PAGE_LIMIT as usize {
            break;
        }
        offset += len as u32;
    }
    Ok(items)
}

async fn list_all_container_runtimes_for_host_async<S>(
    store: &S,
    host_id: Uuid,
) -> StorageResult<Vec<ContainerRuntime>>
where
    S: atlas_storage::AsyncRuntimeStore,
{
    use atlas_storage::AsyncRuntimeStore;

    let mut items = Vec::new();
    let mut offset = 0;
    loop {
        let batch = AsyncRuntimeStore::list_container_runtimes_for_host(
            store,
            host_id,
            Page {
                limit: CACHE_PAGE_LIMIT,
                offset,
            },
        )
        .await?;
        let len = batch.len();
        items.extend(batch);
        if len < CACHE_PAGE_LIMIT as usize {
            break;
        }
        offset += len as u32;
    }
    Ok(items)
}

fn list_all_software_instances_for_host<S>(
    store: &S,
    host_id: Uuid,
) -> StorageResult<Vec<SoftwareInstance>>
where
    S: SoftwareStore,
{
    let mut items = Vec::new();
    let mut offset = 0;
    loop {
        let batch = store.list_instances_for_host(
            host_id,
            Page {
                limit: CACHE_PAGE_LIMIT,
                offset,
            },
        )?;
        let len = batch.len();
        items.extend(batch);
        if len < CACHE_PAGE_LIMIT as usize {
            break;
        }
        offset += len as u32;
    }
    Ok(items)
}

async fn list_all_software_instances_for_host_async<S>(
    store: &S,
    host_id: Uuid,
) -> StorageResult<Vec<SoftwareInstance>>
where
    S: AsyncSoftwareStore,
{
    let mut items = Vec::new();
    let mut offset = 0;
    loop {
        let batch = AsyncSoftwareStore::list_instances_for_host(
            store,
            host_id,
            Page {
                limit: CACHE_PAGE_LIMIT,
                offset,
            },
        )
        .await?;
        let len = batch.len();
        items.extend(batch);
        if len < CACHE_PAGE_LIMIT as usize {
            break;
        }
        offset += len as u32;
    }
    Ok(items)
}

async fn close_stale_endpoints_async<S>(
    store: &S,
    reported: bool,
    sweep_hosts: &BTreeSet<Uuid>,
    seen_by_instance: &BTreeMap<Uuid, BTreeSet<Uuid>>,
    now: DateTime<Utc>,
) -> StorageResult<u64>
where
    S: atlas_storage::AsyncRuntimeStore,
{
    use atlas_storage::AsyncRuntimeStore;

    if !reported {
        return Ok(0);
    }

    let mut instance_ids: BTreeSet<Uuid> = seen_by_instance.keys().copied().collect();
    for host_id in sweep_hosts {
        instance_ids.extend(AsyncRuntimeStore::list_instance_ids_for_host(store, *host_id).await?);
    }

    let empty: BTreeSet<Uuid> = BTreeSet::new();
    let mut closed = 0;
    for instance_id in instance_ids {
        let seen = seen_by_instance.get(&instance_id).unwrap_or(&empty);
        for endpoint in list_live_endpoints_async(store, instance_id).await? {
            if seen.contains(&endpoint.endpoint_id) {
                continue;
            }
            // 与同步版同一判断：起点不早于本帧时间（含 1µs 舍入余量）的行，
            // 不能拿本帧「没看到」收尾。
            if now < endpoint.valid_from + chrono::Duration::microseconds(1) {
                continue;
            }
            AsyncRuntimeStore::close_instance_endpoint(store, endpoint.endpoint_id, now).await?;
            closed += 1;
        }
    }
    Ok(closed)
}
