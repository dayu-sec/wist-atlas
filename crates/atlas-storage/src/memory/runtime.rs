use atlas_domain::{
    HostExposureExtendedFact, HostInventory, HostNetAssoc, HostRuntimeState, InstanceEndpoint,
    NetworkDomain, NetworkSegment, ProcessExtendedFact, ProcessRuntimeState,
    ResponsibilityAssignment, RuntimeBinding, ServiceEntity, ServiceInstance, Subject, TenantId,
};
use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::{
    CatalogStore, GovernanceStore, IngestStore, Page, RuntimeStore, StorageResult, not_configured,
};

use super::{InMemoryTopologyStore, IngestJobEntry};

impl RuntimeStore for InMemoryTopologyStore {
    fn insert_host_runtime_state(
        &self,
        state: &atlas_domain::HostRuntimeState,
    ) -> StorageResult<()> {
        self.with_state(|store| {
            if let Some(existing) = store
                .host_runtime_states
                .iter_mut()
                .find(|item| item.host_id == state.host_id && item.observed_at == state.observed_at)
            {
                *existing = state.clone();
            } else {
                store.host_runtime_states.push(state.clone());
            }
        })
    }

    fn list_host_runtime_states(
        &self,
        host_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<atlas_domain::HostRuntimeState>> {
        self.with_state(|state| {
            let start = page.offset as usize;
            state
                .host_runtime_states
                .iter()
                .filter(|item| item.host_id == host_id)
                .skip(start)
                .take(page.limit as usize)
                .cloned()
                .collect()
        })
    }

    fn upsert_process_runtime_state(
        &self,
        state: &atlas_domain::ProcessRuntimeState,
    ) -> StorageResult<()> {
        self.with_state(|store| {
            if let Some(existing) = store
                .process_runtime_states
                .iter_mut()
                .find(|item| item.process_id == state.process_id)
            {
                // 对齐 SQL 的 `GREATEST`：最近观测时间只能往前走；
                // 身份令牌只增不删（对齐 SQL 的 COALESCE，旧 payload 不能抹掉匹配键）。
                let preserved_identity = existing.identity.clone();
                let mut next = state.clone();
                next.observed_at =
                    atlas_domain::ObservedAt(next.observed_at.0.max(existing.observed_at.0));
                next.identity = next.identity.or(preserved_identity);
                *existing = next;
            } else {
                store.process_runtime_states.push(state.clone());
            }
        })
    }

    fn list_process_runtime_states(
        &self,
        host_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<atlas_domain::ProcessRuntimeState>> {
        self.with_state(|state| {
            let start = page.offset as usize;
            state
                .process_runtime_states
                .iter()
                .filter(|item| item.host_id == host_id)
                .skip(start)
                .take(page.limit as usize)
                .cloned()
                .collect()
        })
    }

    fn upsert_process_extended_fact(&self, fact: &ProcessExtendedFact) -> StorageResult<()> {
        self.with_state(|store| {
            if let Some(existing) = store
                .process_extended_facts
                .iter_mut()
                .find(|item| item.process_id == fact.process_id)
            {
                // 对齐 SQL：同一进程同字段按 observed_at 新者生效，旧调查事实不覆盖新事实。
                if fact.observed_at.0 >= existing.observed_at.0 {
                    *existing = fact.clone();
                }
            } else {
                store.process_extended_facts.push(fact.clone());
            }
        })
    }

    fn list_process_extended_facts_for_host(
        &self,
        host_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<ProcessExtendedFact>> {
        self.with_state(|state| {
            let mut rows: Vec<ProcessExtendedFact> = state
                .process_extended_facts
                .iter()
                .filter(|item| item.host_id == host_id)
                .cloned()
                .collect();
            rows.sort_by_key(|item| item.process_id);
            let start = page.offset as usize;
            rows.into_iter()
                .skip(start)
                .take(page.limit as usize)
                .collect()
        })
    }

    fn upsert_host_exposure_extended_fact(
        &self,
        fact: &HostExposureExtendedFact,
    ) -> StorageResult<()> {
        self.with_state(|store| {
            if let Some(existing) = store
                .host_exposure_facts
                .iter_mut()
                .find(|item| item.host_id == fact.host_id)
            {
                // 对齐 SQL：同一主机按 observed_at 新者生效，旧调查事实不覆盖新事实。
                if fact.observed_at.0 >= existing.observed_at.0 {
                    *existing = fact.clone();
                }
            } else {
                store.host_exposure_facts.push(fact.clone());
            }
        })
    }

    fn get_host_exposure_extended_fact(
        &self,
        host_id: Uuid,
    ) -> StorageResult<Option<HostExposureExtendedFact>> {
        self.with_state(|state| {
            state
                .host_exposure_facts
                .iter()
                .find(|item| item.host_id == host_id)
                .cloned()
        })
    }

    fn list_host_exposure_extended_facts(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<HostExposureExtendedFact>> {
        self.with_state(|state| {
            let mut facts: Vec<HostExposureExtendedFact> = state
                .host_exposure_facts
                .iter()
                .filter(|item| item.tenant_id == tenant_id)
                .cloned()
                .collect();
            facts.sort_by(|left, right| {
                right
                    .observed_at
                    .0
                    .cmp(&left.observed_at.0)
                    .then(left.host_id.cmp(&right.host_id))
            });
            facts
                .into_iter()
                .skip(page.offset as usize)
                .take(page.limit as usize)
                .collect()
        })
    }

    fn list_host_process_counts(&self, page: Page) -> StorageResult<Vec<(Uuid, i64)>> {
        self.with_state(|state| {
            let mut counts: std::collections::BTreeMap<Uuid, i64> =
                std::collections::BTreeMap::new();
            for item in state
                .process_runtime_states
                .iter()
                .filter(|item| item.stale_at.is_none())
            {
                *counts.entry(item.host_id).or_insert(0) += 1;
            }
            // Uuid 的 BTreeMap 序与 SQL 的 ORDER BY host_id 一致。
            counts
                .into_iter()
                .skip(page.offset as usize)
                .take(page.limit as usize)
                .collect()
        })
    }

    fn upsert_container_runtime(
        &self,
        container: &atlas_domain::ContainerRuntime,
    ) -> StorageResult<()> {
        self.with_state(|state| {
            if let Some(existing) = state
                .container_runtimes
                .iter_mut()
                .find(|item| item.container_id == container.container_id)
            {
                // 对齐 SQL 的 `GREATEST`：最后看到时间只能往前走。
                let mut next = container.clone();
                next.last_seen_at = next.last_seen_at.max(existing.last_seen_at);
                *existing = next;
            } else {
                state.container_runtimes.push(container.clone());
            }
        })
    }

    fn list_container_runtimes_for_host(
        &self,
        host_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<atlas_domain::ContainerRuntime>> {
        self.with_state(|state| {
            let mut rows: Vec<atlas_domain::ContainerRuntime> = state
                .container_runtimes
                .iter()
                .filter(|item| item.host_id == host_id && item.stale_at.is_none())
                .cloned()
                .collect();
            // 与 SQL 的 `ORDER BY container_name, container_id` 对齐。
            rows.sort_by(|left, right| {
                left.container_name
                    .cmp(&right.container_name)
                    .then(left.container_id.cmp(&right.container_id))
            });
            rows.into_iter()
                .skip(page.offset as usize)
                .take(page.limit as usize)
                .collect()
        })
    }

    fn upsert_service_instance(
        &self,
        instance: &atlas_domain::ServiceInstance,
    ) -> StorageResult<()> {
        self.with_state(|state| {
            if let Some(existing) = state
                .service_instances
                .iter_mut()
                .find(|item| item.instance_id == instance.instance_id)
            {
                // 对齐 SQL 的 `GREATEST`：最后看到时间只能往前走。
                let mut next = instance.clone();
                next.last_seen_at = next.last_seen_at.max(existing.last_seen_at);
                *existing = next;
            } else {
                state.service_instances.push(instance.clone());
            }
        })
    }

    fn get_service_instance(
        &self,
        instance_id: Uuid,
    ) -> StorageResult<Option<atlas_domain::ServiceInstance>> {
        self.with_state(|state| {
            state
                .service_instances
                .iter()
                .find(|item| item.instance_id == instance_id)
                .cloned()
        })
    }

    fn list_service_instances(
        &self,
        service_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<atlas_domain::ServiceInstance>> {
        self.with_state(|state| {
            let start = page.offset as usize;
            state
                .service_instances
                .iter()
                .filter(|item| item.service_id == service_id)
                .skip(start)
                .take(page.limit as usize)
                .cloned()
                .collect()
        })
    }

    fn upsert_instance_endpoint(&self, endpoint: &InstanceEndpoint) -> StorageResult<()> {
        self.with_state(|state| {
            if let Some(existing) = state
                .instance_endpoints
                .iter_mut()
                .find(|item| item.endpoint_id == endpoint.endpoint_id)
            {
                // 与 SQL 里的 CASE 对齐：窗口未关就保留最早的起点，
                // 关过又重开则重新计（否则重开后的 valid_from 会跑到上一段窗口）。
                let valid_from = if existing.valid_to.is_some() {
                    endpoint.valid_from
                } else {
                    existing.valid_from.min(endpoint.valid_from)
                };
                *existing = InstanceEndpoint {
                    valid_from,
                    ..endpoint.clone()
                };
            } else {
                state.instance_endpoints.push(endpoint.clone());
            }
        })
    }

    fn list_instance_endpoints(
        &self,
        instance_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<InstanceEndpoint>> {
        self.with_state(|state| {
            let start = page.offset as usize;
            let mut rows: Vec<InstanceEndpoint> = state
                .instance_endpoints
                .iter()
                .filter(|item| item.instance_id == instance_id && item.valid_to.is_none())
                .cloned()
                .collect();
            // 与 SQL 的 ORDER BY protocol, address, port 对齐：顺序不同会让测试替身
            // 掩盖掉真实数据库的分页差异。
            rows.sort_by(|left, right| {
                (&left.protocol, &left.address, left.port).cmp(&(
                    &right.protocol,
                    &right.address,
                    right.port,
                ))
            });
            rows.into_iter()
                .skip(start)
                .take(page.limit as usize)
                .collect()
        })
    }

    fn list_endpoints(
        &self,
        tenant_id: TenantId,
        filter: &atlas_domain::EndpointFilter,
        page: Page,
    ) -> StorageResult<Vec<atlas_domain::EndpointEntry>> {
        self.with_state(|state| {
            let mut rows: Vec<atlas_domain::EndpointEntry> = state
                .instance_endpoints
                .iter()
                .filter(|endpoint| endpoint.valid_to.is_none() && endpoint.tenant_id == tenant_id)
                .filter(|endpoint| filter.port.is_none_or(|port| endpoint.port == port))
                .filter(|endpoint| {
                    filter
                        .protocol
                        .as_deref()
                        .is_none_or(|protocol| endpoint.protocol == protocol)
                })
                .filter_map(|endpoint| {
                    // 实例 / 服务行缺失 = 外键在内存里也能断：按 SQL 的 INNER JOIN
                    // 语义直接不输出，而不是编一个空名字。
                    let instance = state
                        .service_instances
                        .iter()
                        .find(|item| item.instance_id == endpoint.instance_id)?;
                    if filter
                        .service_id
                        .is_some_and(|service_id| instance.service_id != service_id)
                    {
                        return None;
                    }
                    let service = state
                        .services
                        .iter()
                        .find(|item| item.service_id == instance.service_id)?;
                    let host_id = state
                        .runtime_bindings
                        .iter()
                        .filter(|binding| {
                            binding.instance_id == endpoint.instance_id
                                && binding.object_type
                                    == atlas_domain::RuntimeObjectType::Process
                                // 绑定带有效期：封过口的是历史，不是现在的归属。
                                && binding.validity.valid_to.is_none()
                        })
                        .filter_map(|binding| {
                            state
                                .process_runtime_states
                                .iter()
                                .find(|process| {
                                    process.process_id == binding.object_id
                                        && process.stale_at.is_none()
                                })
                                .map(|process| process.host_id)
                        })
                        .min();
                    if let Some(wanted) = filter.host_id {
                        if host_id != Some(wanted) {
                            return None;
                        }
                    }
                    let in_container = state.runtime_bindings.iter().any(|binding| {
                        binding.instance_id == endpoint.instance_id
                            && binding.object_type == atlas_domain::RuntimeObjectType::Container
                            && binding.validity.valid_to.is_none()
                    });
                    Some(atlas_domain::EndpointEntry {
                        endpoint: endpoint.clone(),
                        service_id: instance.service_id,
                        service_name: service.name.clone(),
                        host_id,
                        in_container,
                    })
                })
                .collect();
            // 与 SQL 的 ORDER BY host_id, port, protocol, address, endpoint_id 对齐；
            // PG 的 ASC 默认是 NULLS LAST，这里显式把空主机排到后面。
            rows.sort_by(|left, right| {
                left.host_id
                    .is_none()
                    .cmp(&right.host_id.is_none())
                    .then(left.host_id.cmp(&right.host_id))
                    .then(left.endpoint.port.cmp(&right.endpoint.port))
                    .then(left.endpoint.protocol.cmp(&right.endpoint.protocol))
                    .then(left.endpoint.address.cmp(&right.endpoint.address))
                    .then(left.endpoint.endpoint_id.cmp(&right.endpoint.endpoint_id))
            });
            rows.into_iter()
                .skip(page.offset as usize)
                .take(page.limit as usize)
                .collect()
        })
    }

    fn close_instance_endpoint(&self, endpoint_id: Uuid, at: DateTime<Utc>) -> StorageResult<()> {
        self.with_state(|state| {
            for item in state.instance_endpoints.iter_mut() {
                if item.endpoint_id == endpoint_id && item.valid_to.is_none() {
                    item.valid_to = Some(at);
                    item.updated_at = at;
                }
            }
        })
    }

    fn list_instance_ids_for_host(&self, host_id: Uuid) -> StorageResult<Vec<Uuid>> {
        self.with_state(|state| {
            let live_process_ids: std::collections::BTreeSet<Uuid> = state
                .process_runtime_states
                .iter()
                .filter(|item| item.host_id == host_id && item.stale_at.is_none())
                .map(|item| item.process_id)
                .collect();
            // 容器里跑的服务（k8s 工作负载）绑定在容器上：只认 Process 会漏掉一整类。
            let live_container_ids: std::collections::BTreeSet<Uuid> = state
                .container_runtimes
                .iter()
                .filter(|item| item.host_id == host_id && item.stale_at.is_none())
                .map(|item| item.container_id)
                .collect();
            let mut instance_ids: Vec<Uuid> = state
                .runtime_bindings
                .iter()
                .filter(|item| item.validity.valid_to.is_none())
                .filter(|item| match item.object_type {
                    atlas_domain::RuntimeObjectType::Process => {
                        live_process_ids.contains(&item.object_id)
                    }
                    atlas_domain::RuntimeObjectType::Container => {
                        live_container_ids.contains(&item.object_id)
                    }
                    // 内存实现不持有 pod 目录；Pod 绑定只在 Postgres 实现里解析。
                    atlas_domain::RuntimeObjectType::Pod => false,
                })
                .map(|item| item.instance_id)
                .collect();
            // 与 SQL 的 DISTINCT 对齐：一个实例可能有多个进程绑定。
            instance_ids.sort();
            instance_ids.dedup();
            instance_ids
        })
    }

    fn upsert_runtime_binding(&self, binding: &atlas_domain::RuntimeBinding) -> StorageResult<()> {
        self.with_state(|state| {
            if let Some(existing) = state
                .runtime_bindings
                .iter_mut()
                .find(|item| item.binding_id == binding.binding_id)
            {
                // 对齐 SQL 的 CASE：
                // - 开放窗口与「迟到旧证据」都要保留最早起点；
                // - 关过的窗口收到迟到的旧证据时不能重开。
                let mut next = binding.clone();
                let old_closed_at = existing.validity.valid_to;
                let late_replay = match old_closed_at {
                    Some(closed_at) => {
                        next.validity.valid_to.is_none() && next.validity.valid_from < closed_at
                    }
                    None => false,
                };
                if old_closed_at.is_none() || late_replay {
                    next.validity.valid_from =
                        next.validity.valid_from.min(existing.validity.valid_from);
                }
                if late_replay {
                    next.validity.valid_to = old_closed_at;
                }
                *existing = next;
            } else {
                state.runtime_bindings.push(binding.clone());
            }
        })
    }

    fn get_runtime_binding(
        &self,
        binding_id: Uuid,
    ) -> StorageResult<Option<atlas_domain::RuntimeBinding>> {
        self.with_state(|state| {
            state
                .runtime_bindings
                .iter()
                .find(|item| item.binding_id == binding_id)
                .cloned()
        })
    }

    fn list_runtime_bindings_for_instance(
        &self,
        instance_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<atlas_domain::RuntimeBinding>> {
        self.with_state(|state| {
            let start = page.offset as usize;
            state
                .runtime_bindings
                .iter()
                .filter(|item| item.instance_id == instance_id)
                .skip(start)
                .take(page.limit as usize)
                .cloned()
                .collect()
        })
    }

    fn list_runtime_bindings_for_object(
        &self,
        object_type: atlas_domain::RuntimeObjectType,
        object_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<atlas_domain::RuntimeBinding>> {
        self.with_state(|state| {
            let start = page.offset as usize;
            state
                .runtime_bindings
                .iter()
                .filter(|item| item.object_type == object_type && item.object_id == object_id)
                .skip(start)
                .take(page.limit as usize)
                .cloned()
                .collect()
        })
    }

    fn upsert_workload_pod_membership(
        &self,
        _membership: &atlas_domain::WorkloadPodMembership,
    ) -> StorageResult<()> {
        Err(not_configured())
    }

    fn upsert_pod_placement(&self, _placement: &atlas_domain::PodPlacement) -> StorageResult<()> {
        Err(not_configured())
    }

    fn upsert_host_net_assoc(&self, assoc: &HostNetAssoc) -> StorageResult<()> {
        self.with_state(|state| {
            if let Some(existing) = state
                .host_net_assocs
                .iter_mut()
                .find(|item| item.assoc_id == assoc.assoc_id)
            {
                *existing = assoc.clone();
            } else {
                state.host_net_assocs.push(assoc.clone());
            }
        })
    }

    fn list_host_net_assocs(&self, host_id: Uuid, page: Page) -> StorageResult<Vec<HostNetAssoc>> {
        self.with_state(|state| {
            let start = page.offset as usize;
            state
                .host_net_assocs
                .iter()
                .filter(|item| item.host_id == host_id)
                .skip(start)
                .take(page.limit as usize)
                .cloned()
                .collect()
        })
    }

    fn list_open_assoc_segment_ids(&self, tenant_id: TenantId) -> StorageResult<Vec<Uuid>> {
        self.with_state(|state| {
            // 已退役主机的敞开关联不算：它不会再上报，拿它当证据会让段永远退不了役。
            let live_hosts: std::collections::BTreeSet<Uuid> = state
                .hosts
                .iter()
                .filter(|host| host.tenant_id == tenant_id && host.stale_at.is_none())
                .map(|host| host.host_id)
                .collect();
            let mut ids: Vec<Uuid> = state
                .host_net_assocs
                .iter()
                .filter(|item| {
                    item.tenant_id == tenant_id
                        && item.validity.valid_to.is_none()
                        && live_hosts.contains(&item.host_id)
                })
                .map(|item| item.network_segment_id)
                .collect();
            ids.sort();
            ids.dedup();
            ids
        })
    }
}
