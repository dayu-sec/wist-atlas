//! 主机暴露面扩展事实（`atlas.in.extfact.v1` 的 exposure 载荷）物化。
//!
//! 两条硬约束（设计见 `wist-design/doc/design/center/exposure-reachability-lighthouse.md`）：
//!
//! 1. **只 enrich 已存在的 discovery 主机**：按 `machine_id` / `host_name` 精确定位；
//!    定位不到只计 `unresolved`，不新建主机行、不清/置 `stale_at`。
//! 2. **独立表**：写 `host_exposure_extended_fact`（一台主机一份最新观测快照），
//!    不碰 discovery 的 `service_endpoint` 等发现列 —— 下一轮 discovery 快照会重写那些列。

use atlas_domain::{HostExposureExtendedFact, HostExposureExtendedFactCandidate};
use atlas_storage::{AsyncRuntimeStore, RuntimeStore, StorageResult};

use super::host::resolve_host_for_locator;
use super::process_extended_fact::ExtendedFactSweep;
use crate::pipeline::InMemoryCatalog;

pub(crate) fn materialize_host_exposure_extended_facts<S>(
    store: &S,
    catalog: &InMemoryCatalog,
    facts: Vec<HostExposureExtendedFactCandidate>,
) -> StorageResult<ExtendedFactSweep>
where
    S: RuntimeStore,
{
    let mut sweep = ExtendedFactSweep::default();
    for candidate in facts {
        let Some(host) = resolve_host_for_locator(
            catalog,
            candidate.machine_id.as_deref(),
            Some(candidate.host_name.as_str()),
        ) else {
            sweep.unmatched();
            continue;
        };
        let fact = HostExposureExtendedFact {
            host_id: host.host_id,
            tenant_id: candidate.tenant_id,
            network_exposure_level: candidate.network_exposure_level,
            threat_level: candidate.threat_level,
            listeners: candidate.listeners,
            reachability: candidate.reachability,
            reachability_directions: candidate.reachability_directions,
            external_reachability: candidate.external_reachability,
            external_probes: candidate.external_probes,
            external_targets: candidate.external_targets,
            external_claims: candidate.external_claims,
            observed_at: candidate.observed_at,
            command_id: candidate.command_id,
            topic: candidate.topic,
            source_name: candidate.source_name,
        };
        store.upsert_host_exposure_extended_fact(&fact)?;
        sweep.matched();
    }
    Ok(sweep)
}

pub(crate) async fn materialize_host_exposure_extended_facts_async<S>(
    store: &S,
    catalog: &InMemoryCatalog,
    facts: Vec<HostExposureExtendedFactCandidate>,
) -> StorageResult<ExtendedFactSweep>
where
    S: AsyncRuntimeStore,
{
    let mut sweep = ExtendedFactSweep::default();
    for candidate in facts {
        let Some(host) = resolve_host_for_locator(
            catalog,
            candidate.machine_id.as_deref(),
            Some(candidate.host_name.as_str()),
        ) else {
            sweep.unmatched();
            continue;
        };
        let fact = HostExposureExtendedFact {
            host_id: host.host_id,
            tenant_id: candidate.tenant_id,
            network_exposure_level: candidate.network_exposure_level,
            threat_level: candidate.threat_level,
            listeners: candidate.listeners,
            reachability: candidate.reachability,
            reachability_directions: candidate.reachability_directions,
            external_reachability: candidate.external_reachability,
            external_probes: candidate.external_probes,
            external_targets: candidate.external_targets,
            external_claims: candidate.external_claims,
            observed_at: candidate.observed_at,
            command_id: candidate.command_id,
            topic: candidate.topic,
            source_name: candidate.source_name,
        };
        AsyncRuntimeStore::upsert_host_exposure_extended_fact(store, &fact).await?;
        sweep.matched();
    }
    Ok(sweep)
}
