use std::sync::{Arc, Mutex};

use atlas_domain::{
    BusinessMembership, BusinessUnit, ContainerRuntime, ElasticIp, HostAgentIdentity,
    HostExposureExtendedFact, HostInventory, HostNetAssoc, HostRuntimeState, InstanceEndpoint,
    LibraryInstance, LibraryScanSummary, NetworkDomain, NetworkSegment, ProcessExtendedFact,
    ProcessRuntimeState, ResponsibilityAssignment, RetirementOwner, RuntimeBinding,
    SecureAccessMember, SecureAccessSystem, SecureAccessUnit, ServiceEntity, ServiceInstance,
    SoftwareArtifact, SoftwareArtifactPath, SoftwareFingerprint, SoftwareInstance,
    SoftwareInstanceObservation, Subject, TenantId,
};
use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::{
    CatalogStore, FrameTransaction, FrameTxError, GovernanceStore, Page, RuntimeStore,
    StorageResult, lock_failed, not_configured,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IngestJobEntry {
    pub ingest_id: String,
    pub tenant_id: TenantId,
    pub source_name: String,
    pub source_kind: String,
    pub received_at: DateTime<Utc>,
    pub status: String,
    pub payload_ref: Option<String>,
    pub error: Option<String>,
}

/// 窗口内的投递计数（看板用）。
///
/// 一行 `ingest_job` = 数据面发来的**一批**（一次 `POST /internal/atlas`，
/// `batch_size > 1` 时一批里有多条记录），所以这里的单位是批而不是条。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IngestStats {
    pub received: u64,
    pub last_received_at: Option<DateTime<Utc>>,
}

pub trait IngestStore {
    fn record_ingest_job(&self, entry: IngestJobEntry) -> StorageResult<()>;
    fn get_ingest_job(&self, ingest_id: &str) -> StorageResult<Option<IngestJobEntry>>;
    /// 窗口内的投递批次计数（看板用）：`since` 之前的不算。
    fn ingest_stats(&self, tenant_id: TenantId, since: DateTime<Utc>)
    -> StorageResult<IngestStats>;
}

#[allow(async_fn_in_trait)]
pub trait AsyncIngestStore: Sync {
    async fn record_ingest_job(&self, entry: IngestJobEntry) -> StorageResult<()>;
    async fn get_ingest_job(&self, ingest_id: &str) -> StorageResult<Option<IngestJobEntry>>;
    async fn ingest_stats(
        &self,
        tenant_id: TenantId,
        since: DateTime<Utc>,
    ) -> StorageResult<IngestStats>;
}

#[derive(Debug, Default)]
struct MemoryState {
    hosts: Vec<HostInventory>,
    host_agent_identities: Vec<HostAgentIdentity>,
    elastic_ips: Vec<ElasticIp>,
    network_domains: Vec<NetworkDomain>,
    network_segments: Vec<NetworkSegment>,
    retirement_owners: Vec<RetirementOwner>,
    host_net_assocs: Vec<HostNetAssoc>,
    host_runtime_states: Vec<HostRuntimeState>,
    process_runtime_states: Vec<ProcessRuntimeState>,
    process_extended_facts: Vec<ProcessExtendedFact>,
    host_exposure_facts: Vec<HostExposureExtendedFact>,
    container_runtimes: Vec<ContainerRuntime>,
    services: Vec<ServiceEntity>,
    business_units: Vec<BusinessUnit>,
    business_memberships: Vec<BusinessMembership>,
    secure_access_units: Vec<SecureAccessUnit>,
    secure_access_systems: Vec<SecureAccessSystem>,
    secure_access_members: Vec<SecureAccessMember>,
    service_instances: Vec<ServiceInstance>,
    instance_endpoints: Vec<InstanceEndpoint>,
    runtime_bindings: Vec<RuntimeBinding>,
    subjects: Vec<Subject>,
    responsibility_assignments: Vec<ResponsibilityAssignment>,
    ingest_jobs: Vec<IngestJobEntry>,
    software_artifacts: Vec<SoftwareArtifact>,
    software_instances: Vec<SoftwareInstance>,
    software_fingerprints: Vec<SoftwareFingerprint>,
    software_instance_observations: Vec<SoftwareInstanceObservation>,
    software_artifact_paths: Vec<SoftwareArtifactPath>,
    library_instances: Vec<LibraryInstance>,
    library_scans: Vec<LibraryScanSummary>,
    /// 第一梯队网络对象/关系的 JSON 文档：table -> id -> (tenant_id, data)。
    cloud_documents:
        std::collections::BTreeMap<String, std::collections::BTreeMap<String, (String, String)>>,
    /// ENI 私网 IP 子表：`tenant_id:network_interface_id` -> rows。
    network_interface_ips:
        std::collections::BTreeMap<String, Vec<crate::cloud_network::NetworkInterfaceIpRow>>,
}

#[derive(Debug, Clone, Default)]
pub struct InMemoryTopologyStore {
    state: Arc<Mutex<MemoryState>>,
}

impl InMemoryTopologyStore {
    fn with_state<T>(&self, f: impl FnOnce(&mut MemoryState) -> T) -> StorageResult<T> {
        let mut state = self.state.lock().map_err(|_| lock_failed())?;
        Ok(f(&mut state))
    }
}

impl FrameTransaction for InMemoryTopologyStore {
    /// 内存实现不包事务：它的每条写本来就在同一把锁下完成，
    /// 单测里没有「半帧落库」这种状态。
    async fn in_frame_transaction<T, E, Fut>(&self, framed: Fut) -> Result<T, FrameTxError<E>>
    where
        Fut: std::future::Future<Output = Result<T, E>>,
    {
        framed.await.map_err(FrameTxError::Inner)
    }
}

mod async_impl;

mod catalog;
mod cloud_network;
mod governance;
mod ingest;
mod runtime;
mod software;

#[cfg(test)]
mod tests;
