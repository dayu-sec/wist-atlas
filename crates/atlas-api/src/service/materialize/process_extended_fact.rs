//! 进程调查扩展事实（`atlas.in.extfact.v1`）物化。
//!
//! 两条硬约束（设计见 `wist-design/doc/design/center/investigation-surfaces.md` §8）：
//!
//! 1. **只 enrich 已存在的 discovery 进程**：按 `(tenant, host, pid, identity)` 精确匹配；
//!    匹配不到只计 `unresolved`，不新建进程行、不写 host、不清/置 `stale_at`。
//! 2. **独立表**：写 `process_extended_fact`，不碰 `process_runtime_state` 的发现列 ——
//!    下一轮 discovery 快照会重写那些列，写同列会被覆盖回 `NULL`。

use std::collections::HashMap;

use atlas_domain::{
    ProcessExtendedFact, ProcessExtendedFactCandidate, ProcessRuntimeState, TenantId,
};
use atlas_storage::{AsyncRuntimeStore, Page, RuntimeStore, StorageResult};
use uuid::Uuid;

use super::host::resolve_host_for_locator;
use crate::pipeline::InMemoryCatalog;

/// 一帧扩展事实的物化结果。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ExtendedFactSweep {
    /// 成功写入的扩展事实条数（含同一事实重复投递）。
    pub materialized: usize,
    /// 匹配不到主机或进程的条数（首期不新建进程行）。
    pub unresolved: usize,
}

impl ExtendedFactSweep {
    pub(super) fn matched(&mut self) {
        self.materialized += 1;
    }

    pub(super) fn unmatched(&mut self) {
        self.unresolved += 1;
    }
}

fn match_process<'a>(
    processes: &'a [ProcessRuntimeState],
    pid: i32,
    identity: &str,
    tenant_id: TenantId,
) -> Option<&'a ProcessRuntimeState> {
    processes.iter().find(|process| {
        process.tenant_id == tenant_id
            && process.pid == pid
            && process.identity.as_deref() == Some(identity)
    })
}

pub(crate) fn materialize_process_extended_facts<S>(
    store: &S,
    catalog: &InMemoryCatalog,
    facts: Vec<ProcessExtendedFactCandidate>,
) -> StorageResult<ExtendedFactSweep>
where
    S: RuntimeStore,
{
    let full_page = Page {
        limit: i32::MAX as u32,
        offset: 0,
    };
    let mut sweep = ExtendedFactSweep::default();
    let mut processes_by_host: HashMap<Uuid, Vec<ProcessRuntimeState>> = HashMap::new();

    for candidate in facts {
        let Some(host) = resolve_host_for_locator(
            catalog,
            candidate.machine_id.as_deref(),
            Some(candidate.host_name.as_str()),
        ) else {
            sweep.unmatched();
            continue;
        };
        if let std::collections::hash_map::Entry::Vacant(slot) =
            processes_by_host.entry(host.host_id)
        {
            let processes = store.list_process_runtime_states(host.host_id, full_page)?;
            slot.insert(processes);
        }
        let processes = processes_by_host
            .get(&host.host_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let Some(process) = match_process(
            processes,
            candidate.pid,
            candidate.identity.as_str(),
            candidate.tenant_id,
        ) else {
            sweep.unmatched();
            continue;
        };

        let fact = ProcessExtendedFact {
            process_id: process.process_id,
            tenant_id: candidate.tenant_id,
            host_id: host.host_id,
            pid: candidate.pid,
            identity: candidate.identity,
            executable: candidate.executable,
            ppid: candidate.ppid,
            account: candidate.account,
            start_time: candidate.start_time,
            observed_at: candidate.observed_at,
            command_id: candidate.command_id,
            topic: candidate.topic,
            source_name: candidate.source_name,
        };
        store.upsert_process_extended_fact(&fact)?;
        sweep.matched();
    }

    Ok(sweep)
}

pub(crate) async fn materialize_process_extended_facts_async<S>(
    store: &S,
    catalog: &InMemoryCatalog,
    facts: Vec<ProcessExtendedFactCandidate>,
) -> StorageResult<ExtendedFactSweep>
where
    S: AsyncRuntimeStore,
{
    let full_page = Page {
        limit: i32::MAX as u32,
        offset: 0,
    };
    let mut sweep = ExtendedFactSweep::default();
    let mut processes_by_host: HashMap<Uuid, Vec<ProcessRuntimeState>> = HashMap::new();

    for candidate in facts {
        let Some(host) = resolve_host_for_locator(
            catalog,
            candidate.machine_id.as_deref(),
            Some(candidate.host_name.as_str()),
        ) else {
            sweep.unmatched();
            continue;
        };
        if let std::collections::hash_map::Entry::Vacant(slot) =
            processes_by_host.entry(host.host_id)
        {
            let processes =
                AsyncRuntimeStore::list_process_runtime_states(store, host.host_id, full_page)
                    .await?;
            slot.insert(processes);
        }
        let processes = processes_by_host
            .get(&host.host_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let Some(process) = match_process(
            processes,
            candidate.pid,
            candidate.identity.as_str(),
            candidate.tenant_id,
        ) else {
            sweep.unmatched();
            continue;
        };

        let fact = ProcessExtendedFact {
            process_id: process.process_id,
            tenant_id: candidate.tenant_id,
            host_id: host.host_id,
            pid: candidate.pid,
            identity: candidate.identity,
            executable: candidate.executable,
            ppid: candidate.ppid,
            account: candidate.account,
            start_time: candidate.start_time,
            observed_at: candidate.observed_at,
            command_id: candidate.command_id,
            topic: candidate.topic,
            source_name: candidate.source_name,
        };
        AsyncRuntimeStore::upsert_process_extended_fact(store, &fact).await?;
        sweep.matched();
    }

    Ok(sweep)
}
