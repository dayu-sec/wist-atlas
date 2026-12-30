use atlas_domain::{
    AnchorKey, BusinessDomain, BusinessMembership, BusinessTargetKind, BusinessUnit,
    ClusterInventory, ContainerRuntime, ElasticIp, ExternalIdentityLink, ExternalSyncCursor,
    HostAgentIdentity, HostInventory, HostNetAssoc, HostRuntimeState, InstanceEndpoint,
    LibraryInstance, LibraryScanSummary, NamespaceInventory, NetworkDomain, NetworkSegment,
    ObjectKind, PodInventory, PodPlacement, ProcessRuntimeState, ResponsibilityAssignment,
    RetirementOwner, RuntimeBinding, SecureAccessMember, SecureAccessSystem, SecureAccessUnit,
    ServiceEntity, ServiceInstance, SoftwareArtifact, SoftwareArtifactPath, SoftwareFingerprint,
    SoftwareInstance, SoftwareInstanceObservation, Subject, Subsystem, SystemBoundary, TenantId,
    WorkloadEntity, WorkloadPodMembership,
};
use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::{StorageError, StorageResult};

/// 帧事务自身（BEGIN / COMMIT）的失败，与闭包自己的失败分开上报：
/// 事务层无法构造调用方的错误类型（两边的 Reason 不同）。
pub enum FrameTxError<E> {
    /// `framed` 自己返回的错误。
    Inner(E),
    /// 开启 / 提交事务失败。
    Transaction(StorageError),
}

/// 一帧物化的原子边界。
///
/// `POST /internal/atlas` 的一帧包含几十上百条写（主机 / 进程 / 端口 / 绑定 / 软件…）。
/// 它们必须同生共死：半帧落库会让「谁在跑」「哪些端口开着」同时出现两个答案。
/// 真实事故：一次约束拒绝后，新进程的绑定已经写进去了、旧绑定没收尾。
///
/// 返回 `Ok` 才提交，`Err` 整体回滚。内存实现直接把它跑完（它的写本来就在一把锁下）。
#[allow(async_fn_in_trait)]
pub trait FrameTransaction {
    async fn in_frame_transaction<T, E, Fut>(&self, framed: Fut) -> Result<T, FrameTxError<E>>
    where
        Fut: std::future::Future<Output = Result<T, E>>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Page {
    pub limit: u32,
    pub offset: u32,
}

impl Default for Page {
    fn default() -> Self {
        Self {
            limit: 100,
            offset: 0,
        }
    }
}

pub trait CatalogStore {
    fn upsert_business(&self, business: &BusinessDomain) -> StorageResult<()>;
    fn get_business(&self, business_id: Uuid) -> StorageResult<Option<BusinessDomain>>;
    fn list_businesses(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<BusinessDomain>>;

    fn upsert_business_unit(&self, unit: &BusinessUnit) -> StorageResult<()>;
    fn get_business_unit(&self, business_unit_id: Uuid) -> StorageResult<Option<BusinessUnit>>;
    fn list_business_units(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<BusinessUnit>>;

    fn upsert_business_membership(&self, membership: &BusinessMembership) -> StorageResult<()>;
    fn get_business_membership(
        &self,
        membership_id: Uuid,
    ) -> StorageResult<Option<BusinessMembership>>;
    /// 全部当前归属（`valid_to IS NULL`，不含历史行）。
    fn list_business_memberships(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<BusinessMembership>>;
    /// 某个业务单元的当前归属（`valid_to IS NULL`）。
    fn list_active_business_memberships_for_unit(
        &self,
        tenant_id: TenantId,
        business_unit_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<BusinessMembership>>;
    /// 某个资产的当前归属（`valid_to IS NULL`），用于来源优先级判断。
    fn list_active_business_memberships_for_target(
        &self,
        tenant_id: TenantId,
        target_kind: BusinessTargetKind,
        target_id: Uuid,
    ) -> StorageResult<Vec<BusinessMembership>>;

    fn upsert_secure_access_unit(&self, unit: &SecureAccessUnit) -> StorageResult<()>;
    fn get_secure_access_unit(&self, unit_id: Uuid) -> StorageResult<Option<SecureAccessUnit>>;
    fn list_secure_access_units(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<SecureAccessUnit>>;
    /// 安全访问系统：单元的上一层分组（导出 ZTNA 资产模型用）。
    fn upsert_secure_access_system(&self, system: &SecureAccessSystem) -> StorageResult<()>;
    fn get_secure_access_system(
        &self,
        system_id: Uuid,
    ) -> StorageResult<Option<SecureAccessSystem>>;
    fn list_secure_access_systems(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<SecureAccessSystem>>;
    fn upsert_secure_access_member(&self, member: &SecureAccessMember) -> StorageResult<()>;
    fn get_secure_access_member(
        &self,
        member_id: Uuid,
    ) -> StorageResult<Option<SecureAccessMember>>;
    /// 某个安全访问单元的全部成员（含 `excluded`，不含已关闭历史行）。
    fn list_secure_access_members_for_unit(
        &self,
        tenant_id: TenantId,
        unit_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<SecureAccessMember>>;

    fn upsert_system(&self, system: &SystemBoundary) -> StorageResult<()>;
    fn get_system(&self, system_id: Uuid) -> StorageResult<Option<SystemBoundary>>;

    fn upsert_subsystem(&self, subsystem: &Subsystem) -> StorageResult<()>;
    fn get_subsystem(&self, subsystem_id: Uuid) -> StorageResult<Option<Subsystem>>;

    fn upsert_service(&self, service: &ServiceEntity) -> StorageResult<()>;
    fn get_service(&self, service_id: Uuid) -> StorageResult<Option<ServiceEntity>>;
    fn list_services(&self, tenant_id: TenantId, page: Page) -> StorageResult<Vec<ServiceEntity>>;

    fn upsert_cluster(&self, cluster: &ClusterInventory) -> StorageResult<()>;
    fn get_cluster(&self, cluster_id: Uuid) -> StorageResult<Option<ClusterInventory>>;

    fn upsert_namespace(&self, namespace: &NamespaceInventory) -> StorageResult<()>;
    fn get_namespace(&self, namespace_id: Uuid) -> StorageResult<Option<NamespaceInventory>>;

    fn upsert_workload(&self, workload: &WorkloadEntity) -> StorageResult<()>;
    fn get_workload(&self, workload_id: Uuid) -> StorageResult<Option<WorkloadEntity>>;

    fn upsert_pod(&self, pod: &PodInventory) -> StorageResult<()>;
    fn get_pod(&self, pod_id: Uuid) -> StorageResult<Option<PodInventory>>;

    fn upsert_host(&self, host: &HostInventory) -> StorageResult<()>;
    fn get_host(&self, host_id: Uuid) -> StorageResult<Option<HostInventory>>;
    fn list_hosts(&self, tenant_id: TenantId, page: Page) -> StorageResult<Vec<HostInventory>>;
    fn list_all_hosts(&self, page: Page) -> StorageResult<Vec<HostInventory>>;

    fn upsert_host_agent_identity(&self, identity: &HostAgentIdentity) -> StorageResult<()>;
    /// 单库部署的全量读取；多客户部署里 store 本身就是按 cell 分的。
    fn list_all_host_agent_identities(&self) -> StorageResult<Vec<HostAgentIdentity>>;

    fn upsert_network_domain(&self, domain: &NetworkDomain) -> StorageResult<()>;
    fn get_network_domain(&self, network_domain_id: Uuid) -> StorageResult<Option<NetworkDomain>>;
    fn list_network_domains(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<NetworkDomain>>;

    /// 这个云账号的退役权现在归谁。没有登记过就是 `None`。
    fn get_retirement_owner(
        &self,
        tenant_id: TenantId,
        cloud_account: &str,
    ) -> StorageResult<Option<RetirementOwner>>;
    /// 登记 / 刷新退役权持有者。
    fn upsert_retirement_owner(&self, owner: &RetirementOwner) -> StorageResult<()>;

    fn upsert_network_segment(&self, segment: &NetworkSegment) -> StorageResult<()>;
    fn get_network_segment(
        &self,
        network_segment_id: Uuid,
    ) -> StorageResult<Option<NetworkSegment>>;
    fn list_network_segments(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<NetworkSegment>>;

    fn upsert_subject(&self, subject: &Subject) -> StorageResult<()>;
    fn get_subject(&self, subject_id: Uuid) -> StorageResult<Option<Subject>>;
    fn list_subjects(&self, tenant_id: TenantId, page: Page) -> StorageResult<Vec<Subject>>;

    /// 弹性公网 IP：**独立资产**，生命周期不跟主机（机器下线 EIP 还在）。
    fn upsert_elastic_ip(&self, ip: &ElasticIp) -> StorageResult<()>;
    fn list_elastic_ips(&self, tenant_id: TenantId, page: Page) -> StorageResult<Vec<ElasticIp>>;
    /// 单库部署（一个库一个租户）的全量读取。与 `list_all_hosts` 同一条纪律。
    fn list_all_elastic_ips(&self, page: Page) -> StorageResult<Vec<ElasticIp>>;
}

#[allow(async_fn_in_trait)]
pub trait AsyncCatalogStore: Sync {
    async fn upsert_business(&self, business: &BusinessDomain) -> StorageResult<()>;
    async fn get_business(&self, business_id: Uuid) -> StorageResult<Option<BusinessDomain>>;
    async fn list_businesses(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<BusinessDomain>>;
    async fn upsert_business_unit(&self, unit: &BusinessUnit) -> StorageResult<()>;
    async fn get_business_unit(
        &self,
        business_unit_id: Uuid,
    ) -> StorageResult<Option<BusinessUnit>>;
    async fn list_business_units(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<BusinessUnit>>;
    async fn upsert_business_membership(
        &self,
        membership: &BusinessMembership,
    ) -> StorageResult<()>;
    async fn get_business_membership(
        &self,
        membership_id: Uuid,
    ) -> StorageResult<Option<BusinessMembership>>;
    /// 全部当前归属（`valid_to IS NULL`，不含历史行）。
    async fn list_business_memberships(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<BusinessMembership>>;
    async fn list_active_business_memberships_for_unit(
        &self,
        tenant_id: TenantId,
        business_unit_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<BusinessMembership>>;
    async fn list_active_business_memberships_for_target(
        &self,
        tenant_id: TenantId,
        target_kind: BusinessTargetKind,
        target_id: Uuid,
    ) -> StorageResult<Vec<BusinessMembership>>;
    async fn upsert_secure_access_unit(&self, unit: &SecureAccessUnit) -> StorageResult<()>;
    async fn get_secure_access_unit(
        &self,
        unit_id: Uuid,
    ) -> StorageResult<Option<SecureAccessUnit>>;
    async fn list_secure_access_units(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<SecureAccessUnit>>;
    /// 安全访问系统：单元的上一层分组（导出 ZTNA 资产模型用）。
    async fn upsert_secure_access_system(&self, system: &SecureAccessSystem) -> StorageResult<()>;
    async fn get_secure_access_system(
        &self,
        system_id: Uuid,
    ) -> StorageResult<Option<SecureAccessSystem>>;
    async fn list_secure_access_systems(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<SecureAccessSystem>>;
    async fn upsert_secure_access_member(&self, member: &SecureAccessMember) -> StorageResult<()>;
    async fn get_secure_access_member(
        &self,
        member_id: Uuid,
    ) -> StorageResult<Option<SecureAccessMember>>;
    async fn list_secure_access_members_for_unit(
        &self,
        tenant_id: TenantId,
        unit_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<SecureAccessMember>>;
    async fn upsert_system(&self, system: &SystemBoundary) -> StorageResult<()>;
    async fn get_system(&self, system_id: Uuid) -> StorageResult<Option<SystemBoundary>>;
    async fn upsert_subsystem(&self, subsystem: &Subsystem) -> StorageResult<()>;
    async fn get_subsystem(&self, subsystem_id: Uuid) -> StorageResult<Option<Subsystem>>;
    async fn upsert_service(&self, service: &ServiceEntity) -> StorageResult<()>;
    async fn get_service(&self, service_id: Uuid) -> StorageResult<Option<ServiceEntity>>;
    async fn list_services(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<ServiceEntity>>;
    async fn upsert_cluster(&self, cluster: &ClusterInventory) -> StorageResult<()>;
    async fn get_cluster(&self, cluster_id: Uuid) -> StorageResult<Option<ClusterInventory>>;
    async fn upsert_namespace(&self, namespace: &NamespaceInventory) -> StorageResult<()>;
    async fn get_namespace(&self, namespace_id: Uuid) -> StorageResult<Option<NamespaceInventory>>;
    async fn upsert_workload(&self, workload: &WorkloadEntity) -> StorageResult<()>;
    async fn get_workload(&self, workload_id: Uuid) -> StorageResult<Option<WorkloadEntity>>;
    async fn upsert_pod(&self, pod: &PodInventory) -> StorageResult<()>;
    async fn get_pod(&self, pod_id: Uuid) -> StorageResult<Option<PodInventory>>;
    async fn upsert_host(&self, host: &HostInventory) -> StorageResult<()>;
    async fn get_host(&self, host_id: Uuid) -> StorageResult<Option<HostInventory>>;
    async fn list_hosts(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<HostInventory>>;
    async fn list_all_hosts(&self, page: Page) -> StorageResult<Vec<HostInventory>>;
    async fn upsert_host_agent_identity(&self, identity: &HostAgentIdentity) -> StorageResult<()>;
    async fn list_all_host_agent_identities(&self) -> StorageResult<Vec<HostAgentIdentity>>;
    async fn upsert_network_domain(&self, domain: &NetworkDomain) -> StorageResult<()>;
    async fn get_network_domain(
        &self,
        network_domain_id: Uuid,
    ) -> StorageResult<Option<NetworkDomain>>;
    async fn list_network_domains(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<NetworkDomain>>;
    async fn get_retirement_owner(
        &self,
        tenant_id: TenantId,
        cloud_account: &str,
    ) -> StorageResult<Option<RetirementOwner>>;
    async fn upsert_retirement_owner(&self, owner: &RetirementOwner) -> StorageResult<()>;
    async fn upsert_network_segment(&self, segment: &NetworkSegment) -> StorageResult<()>;
    async fn get_network_segment(
        &self,
        network_segment_id: Uuid,
    ) -> StorageResult<Option<NetworkSegment>>;
    async fn list_network_segments(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<NetworkSegment>>;
    async fn upsert_subject(&self, subject: &Subject) -> StorageResult<()>;
    async fn get_subject(&self, subject_id: Uuid) -> StorageResult<Option<Subject>>;
    async fn list_subjects(&self, tenant_id: TenantId, page: Page) -> StorageResult<Vec<Subject>>;
    async fn upsert_elastic_ip(&self, elastic_ip: &ElasticIp) -> StorageResult<()>;
    async fn list_elastic_ips(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<ElasticIp>>;
    async fn list_all_elastic_ips(&self, page: Page) -> StorageResult<Vec<ElasticIp>>;
}

pub trait RuntimeStore {
    fn insert_host_runtime_state(&self, state: &HostRuntimeState) -> StorageResult<()>;
    fn list_host_runtime_states(
        &self,
        host_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<HostRuntimeState>>;

    fn upsert_process_runtime_state(&self, state: &ProcessRuntimeState) -> StorageResult<()>;
    fn list_process_runtime_states(
        &self,
        host_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<ProcessRuntimeState>>;

    /// 写一条进程调查扩展事实。按 `observed_at` 新者生效（旧调查事实不覆盖新事实）。
    fn upsert_process_extended_fact(
        &self,
        fact: &atlas_domain::ProcessExtendedFact,
    ) -> StorageResult<()>;
    fn list_process_extended_facts_for_host(
        &self,
        host_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<atlas_domain::ProcessExtendedFact>>;

    /// 写一条主机暴露面扩展事实。按 `(tenant, host)` 只保留最新一份：
    /// `observed_at` 旧于已存事实时不覆盖。
    fn upsert_host_exposure_extended_fact(
        &self,
        fact: &atlas_domain::HostExposureExtendedFact,
    ) -> StorageResult<()>;
    /// 一台主机最近一次暴露面调查的扩展事实；从未调查过为 `None`。
    fn get_host_exposure_extended_fact(
        &self,
        host_id: Uuid,
    ) -> StorageResult<Option<atlas_domain::HostExposureExtendedFact>>;
    /// 一个租户下所有主机的暴露面扩展事实（按 `observed_at` 降序，其次 `host_id`）。
    fn list_host_exposure_extended_facts(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<atlas_domain::HostExposureExtendedFact>>;

    fn upsert_container_runtime(&self, container: &ContainerRuntime) -> StorageResult<()>;
    /// 这台主机**当前活着**的容器（`stale_at IS NULL`）。
    ///
    /// 退役行留在表里供回溯，但不能进现役视图 —— 与进程、端口的读侧口径一致。
    fn list_container_runtimes_for_host(
        &self,
        host_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<ContainerRuntime>>;

    /// 每台主机当前的存活进程数（`stale_at IS NULL`），已按 `host_id` 排序。
    ///
    /// 主机列表页要显示每台机的规模；让前端逐台翻页数进程会把一页列表变成
    /// N 次查询，而这是 `process_runtime_state` 上一次 GROUP BY 就能算完的事。
    /// 没有任何存活进程的主机不会出现在结果里（调用方按缺失当 0）。
    fn list_host_process_counts(&self, page: Page) -> StorageResult<Vec<(Uuid, i64)>>;

    fn upsert_service_instance(&self, instance: &ServiceInstance) -> StorageResult<()>;
    fn get_service_instance(&self, instance_id: Uuid) -> StorageResult<Option<ServiceInstance>>;
    fn list_service_instances(
        &self,
        service_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<ServiceInstance>>;

    fn upsert_instance_endpoint(&self, endpoint: &InstanceEndpoint) -> StorageResult<()>;
    fn list_instance_endpoints(
        &self,
        instance_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<InstanceEndpoint>>;
    fn close_instance_endpoint(&self, endpoint_id: Uuid, at: DateTime<Utc>) -> StorageResult<()>;

    /// 端点台账：按主机 / 服务 / 端口 / 协议筛现役端点，并带上所属服务与主机。
    ///
    /// 单条 SQL（带 LATERAL 取主机）而不是「先列实例再逐个反查」：后者是一页几十次
    /// 查询的 N+1，且服务维度的查询根本走不到主机的值。
    fn list_endpoints(
        &self,
        tenant_id: TenantId,
        filter: &atlas_domain::EndpointFilter,
        page: Page,
    ) -> StorageResult<Vec<atlas_domain::EndpointEntry>>;

    /// 这台主机上**仍然活着**（进程未标 stale）的服务实例 id，已去重。
    ///
    /// 导入「本轮没有任何端口在听」的快照时要关掉该主机的活端点；按进程逐个反查
    /// binding 在千级进程规模下会把一次导入放大成上千次查询，所以按 host 直接取。
    fn list_instance_ids_for_host(&self, host_id: Uuid) -> StorageResult<Vec<Uuid>>;

    fn upsert_runtime_binding(&self, binding: &RuntimeBinding) -> StorageResult<()>;
    fn get_runtime_binding(&self, binding_id: Uuid) -> StorageResult<Option<RuntimeBinding>>;
    fn list_runtime_bindings_for_instance(
        &self,
        instance_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<RuntimeBinding>>;
    fn list_runtime_bindings_for_object(
        &self,
        object_type: atlas_domain::RuntimeObjectType,
        object_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<RuntimeBinding>>;

    fn upsert_workload_pod_membership(
        &self,
        membership: &WorkloadPodMembership,
    ) -> StorageResult<()>;

    fn upsert_pod_placement(&self, placement: &PodPlacement) -> StorageResult<()>;

    fn upsert_host_net_assoc(&self, assoc: &HostNetAssoc) -> StorageResult<()>;
    fn list_host_net_assocs(&self, host_id: Uuid, page: Page) -> StorageResult<Vec<HostNetAssoc>>;
    /// 这一租户里「还挂着敞开关联」的网段（去重）。
    ///
    /// 端侧发现的段没有账号级快照可对齐，只能靠「还有没有主机挂着」判死活 ——
    /// 段存在的前提就是某台机的网卡落在上面。
    fn list_open_assoc_segment_ids(&self, tenant_id: TenantId) -> StorageResult<Vec<Uuid>>;
}

#[allow(async_fn_in_trait)]
pub trait AsyncRuntimeStore: Sync {
    async fn insert_host_runtime_state(&self, state: &HostRuntimeState) -> StorageResult<()>;
    async fn list_host_runtime_states(
        &self,
        host_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<HostRuntimeState>>;
    async fn upsert_process_runtime_state(&self, state: &ProcessRuntimeState) -> StorageResult<()>;
    async fn list_process_runtime_states(
        &self,
        host_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<ProcessRuntimeState>>;
    async fn upsert_process_extended_fact(
        &self,
        fact: &atlas_domain::ProcessExtendedFact,
    ) -> StorageResult<()>;
    async fn list_process_extended_facts_for_host(
        &self,
        host_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<atlas_domain::ProcessExtendedFact>>;
    async fn upsert_host_exposure_extended_fact(
        &self,
        fact: &atlas_domain::HostExposureExtendedFact,
    ) -> StorageResult<()>;
    async fn get_host_exposure_extended_fact(
        &self,
        host_id: Uuid,
    ) -> StorageResult<Option<atlas_domain::HostExposureExtendedFact>>;
    async fn list_host_exposure_extended_facts(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<atlas_domain::HostExposureExtendedFact>>;
    async fn upsert_container_runtime(&self, container: &ContainerRuntime) -> StorageResult<()>;
    async fn list_container_runtimes_for_host(
        &self,
        host_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<ContainerRuntime>>;
    async fn list_host_process_counts(&self, page: Page) -> StorageResult<Vec<(Uuid, i64)>>;
    async fn upsert_service_instance(&self, instance: &ServiceInstance) -> StorageResult<()>;
    async fn get_service_instance(
        &self,
        instance_id: Uuid,
    ) -> StorageResult<Option<ServiceInstance>>;
    async fn list_service_instances(
        &self,
        service_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<ServiceInstance>>;
    async fn upsert_instance_endpoint(&self, endpoint: &InstanceEndpoint) -> StorageResult<()>;
    async fn list_instance_endpoints(
        &self,
        instance_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<InstanceEndpoint>>;
    async fn close_instance_endpoint(
        &self,
        endpoint_id: Uuid,
        at: DateTime<Utc>,
    ) -> StorageResult<()>;
    async fn list_endpoints(
        &self,
        tenant_id: TenantId,
        filter: &atlas_domain::EndpointFilter,
        page: Page,
    ) -> StorageResult<Vec<atlas_domain::EndpointEntry>>;
    async fn list_instance_ids_for_host(&self, host_id: Uuid) -> StorageResult<Vec<Uuid>>;
    async fn upsert_runtime_binding(&self, binding: &RuntimeBinding) -> StorageResult<()>;
    async fn get_runtime_binding(&self, binding_id: Uuid) -> StorageResult<Option<RuntimeBinding>>;
    async fn list_runtime_bindings_for_instance(
        &self,
        instance_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<RuntimeBinding>>;
    async fn list_runtime_bindings_for_object(
        &self,
        object_type: atlas_domain::RuntimeObjectType,
        object_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<RuntimeBinding>>;
    async fn upsert_workload_pod_membership(
        &self,
        membership: &WorkloadPodMembership,
    ) -> StorageResult<()>;
    async fn upsert_pod_placement(&self, placement: &PodPlacement) -> StorageResult<()>;
    async fn upsert_host_net_assoc(&self, assoc: &HostNetAssoc) -> StorageResult<()>;
    async fn list_host_net_assocs(
        &self,
        host_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<HostNetAssoc>>;
    /// 同 [`RuntimeStore::list_open_assoc_segment_ids`]。
    async fn list_open_assoc_segment_ids(&self, tenant_id: TenantId) -> StorageResult<Vec<Uuid>>;
}

pub trait GovernanceStore {
    fn upsert_responsibility_assignment(
        &self,
        assignment: &ResponsibilityAssignment,
    ) -> StorageResult<()>;

    fn get_responsibility_assignment(
        &self,
        assignment_id: Uuid,
    ) -> StorageResult<Option<ResponsibilityAssignment>>;

    fn list_responsibility_assignments_for_target(
        &self,
        target_kind: ObjectKind,
        target_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<ResponsibilityAssignment>>;
}

#[allow(async_fn_in_trait)]
pub trait AsyncGovernanceStore: Sync {
    async fn upsert_responsibility_assignment(
        &self,
        assignment: &ResponsibilityAssignment,
    ) -> StorageResult<()>;
    async fn get_responsibility_assignment(
        &self,
        assignment_id: Uuid,
    ) -> StorageResult<Option<ResponsibilityAssignment>>;
    async fn list_responsibility_assignments_for_target(
        &self,
        target_kind: ObjectKind,
        target_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<ResponsibilityAssignment>>;
}

pub trait SyncStore {
    fn upsert_external_identity_link(&self, link: &ExternalIdentityLink) -> StorageResult<()>;
    fn get_external_identity_link(
        &self,
        link_id: Uuid,
    ) -> StorageResult<Option<ExternalIdentityLink>>;

    fn upsert_external_sync_cursor(&self, cursor: &ExternalSyncCursor) -> StorageResult<()>;
    fn get_external_sync_cursor(
        &self,
        cursor_id: Uuid,
    ) -> StorageResult<Option<ExternalSyncCursor>>;
}

#[allow(async_fn_in_trait)]
pub trait AsyncSyncStore: Sync {
    async fn upsert_external_identity_link(&self, link: &ExternalIdentityLink)
    -> StorageResult<()>;
    async fn get_external_identity_link(
        &self,
        link_id: Uuid,
    ) -> StorageResult<Option<ExternalIdentityLink>>;
    async fn upsert_external_sync_cursor(&self, cursor: &ExternalSyncCursor) -> StorageResult<()>;
    async fn get_external_sync_cursor(
        &self,
        cursor_id: Uuid,
    ) -> StorageResult<Option<ExternalSyncCursor>>;
}

/// 软件指纹与实例（客户域）。
///
/// 写入语义是**归并**不是整表替换：一个部署位（`host × anchor`）跨轮次是同一行，
/// 只有本轮快照里没出现才标 `stale_at`。整表替换会把「第一轮就见过、本轮没采到」
/// 与「这台机从来没装过」混为一谈。
pub trait SoftwareStore {
    fn upsert_artifact(&self, artifact: &SoftwareArtifact) -> StorageResult<()>;
    fn get_artifact(&self, artifact_id: &str) -> StorageResult<Option<SoftwareArtifact>>;

    /// 按 `(host_id, anchor_kind, anchor_value)` 归并：已存在则更新，不存在则插入。
    fn upsert_instance(&self, instance: &SoftwareInstance) -> StorageResult<()>;
    fn get_instance(&self, instance_id: Uuid) -> StorageResult<Option<SoftwareInstance>>;
    fn get_instance_by_anchor(
        &self,
        host_id: Uuid,
        anchor: &AnchorKey,
    ) -> StorageResult<Option<SoftwareInstance>>;
    /// 这台主机上**现役**的实例（`stale_at IS NULL`）。退役行留在表里供回溯。
    fn list_instances_for_host(
        &self,
        host_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<SoftwareInstance>>;

    /// 所有主机上的**现役**实例（跨主机软件清单的原料）。
    ///
    /// “现役” = 实例未退役 **且** 所属主机未退役：主机下线后它的软件行不一定被标 stale
    /// （只有“来了一轮新快照”才会标），不排除就会把关机/下线的机器一直算进“机器数”。
    ///
    /// 为什么不在 SQL 里 `GROUP BY`：站点规模是「主机数 × 每台几十条」，一次取回在
    /// API 侧聚合，比在三种存储实现里各写一遍分组逻辑更不容易漂；`page.limit` 是硬上限，
    /// 调用方必须把「截断了」如实告诉用户，不能假装拿到了全量。
    fn list_live_instances(&self, page: Page) -> StorageResult<Vec<SoftwareInstance>>;

    /// 本轮快照里没出现的现役实例标为退役。返回被标的数量。
    ///
    /// 只在同一台主机内比对：跨主机按 anchor 清会把别的机器的实例一起清掉。
    fn mark_instances_stale(
        &self,
        host_id: Uuid,
        seen: &[AnchorKey],
        at: DateTime<Utc>,
    ) -> StorageResult<u64>;

    /// 按 `(host_id, real_path)` 归并共享库实例：已存在则更新，不存在则插入。
    fn upsert_library(&self, library: &LibraryInstance) -> StorageResult<()>;
    fn get_library(&self, library_id: Uuid) -> StorageResult<Option<LibraryInstance>>;
    /// 这台主机上**现役**的共享库（`stale_at IS NULL`）。
    fn list_libraries_for_host(
        &self,
        host_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<LibraryInstance>>;
    /// 所有主机上的**现役**共享库（实例与主机都未退役）。
    fn list_live_libraries(&self, page: Page) -> StorageResult<Vec<LibraryInstance>>;
    /// 本轮没出现的现役共享库标为退役（按 `real_path` 比对，仅限同一主机）。
    fn mark_libraries_stale(
        &self,
        host_id: Uuid,
        seen: &[String],
        at: DateTime<Utc>,
    ) -> StorageResult<u64>;
    /// 记录一次扫描摘要（每主机一行）。
    fn upsert_library_scan(&self, scan: &LibraryScanSummary) -> StorageResult<()>;
    fn get_library_scan(&self, host_id: Uuid) -> StorageResult<Option<LibraryScanSummary>>;

    fn upsert_fingerprint(&self, fingerprint: &SoftwareFingerprint) -> StorageResult<()>;
    fn list_fingerprints_for_host(
        &self,
        host_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<SoftwareFingerprint>>;

    fn record_observation(&self, observation: &SoftwareInstanceObservation) -> StorageResult<()>;
    fn list_observations_for_instance(
        &self,
        instance_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<SoftwareInstanceObservation>>;

    fn upsert_artifact_path(&self, path: &SoftwareArtifactPath) -> StorageResult<()>;
    fn list_artifact_paths_for_instance(
        &self,
        instance_id: Uuid,
    ) -> StorageResult<Vec<SoftwareArtifactPath>>;
}

#[allow(async_fn_in_trait)]
pub trait AsyncSoftwareStore: Sync {
    async fn upsert_artifact(&self, artifact: &SoftwareArtifact) -> StorageResult<()>;
    async fn get_artifact(&self, artifact_id: &str) -> StorageResult<Option<SoftwareArtifact>>;
    async fn upsert_instance(&self, instance: &SoftwareInstance) -> StorageResult<()>;
    async fn get_instance(&self, instance_id: Uuid) -> StorageResult<Option<SoftwareInstance>>;
    async fn get_instance_by_anchor(
        &self,
        host_id: Uuid,
        anchor: &AnchorKey,
    ) -> StorageResult<Option<SoftwareInstance>>;
    async fn list_instances_for_host(
        &self,
        host_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<SoftwareInstance>>;
    /// 所有主机上的**现役**实例，口径与 [`SoftwareStore::list_live_instances`] 一致
    /// （实例未退役且主机未退役）。
    async fn list_live_instances(&self, page: Page) -> StorageResult<Vec<SoftwareInstance>>;
    async fn mark_instances_stale(
        &self,
        host_id: Uuid,
        seen: &[AnchorKey],
        at: DateTime<Utc>,
    ) -> StorageResult<u64>;
    async fn upsert_library(&self, library: &LibraryInstance) -> StorageResult<()>;
    async fn get_library(&self, library_id: Uuid) -> StorageResult<Option<LibraryInstance>>;
    async fn list_libraries_for_host(
        &self,
        host_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<LibraryInstance>>;
    async fn list_live_libraries(&self, page: Page) -> StorageResult<Vec<LibraryInstance>>;
    async fn mark_libraries_stale(
        &self,
        host_id: Uuid,
        seen: &[String],
        at: DateTime<Utc>,
    ) -> StorageResult<u64>;
    async fn upsert_library_scan(&self, scan: &LibraryScanSummary) -> StorageResult<()>;
    async fn get_library_scan(&self, host_id: Uuid) -> StorageResult<Option<LibraryScanSummary>>;
    async fn upsert_fingerprint(&self, fingerprint: &SoftwareFingerprint) -> StorageResult<()>;
    async fn list_fingerprints_for_host(
        &self,
        host_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<SoftwareFingerprint>>;
    async fn record_observation(
        &self,
        observation: &SoftwareInstanceObservation,
    ) -> StorageResult<()>;
    async fn list_observations_for_instance(
        &self,
        instance_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<SoftwareInstanceObservation>>;
    async fn upsert_artifact_path(&self, path: &SoftwareArtifactPath) -> StorageResult<()>;
    async fn list_artifact_paths_for_instance(
        &self,
        instance_id: Uuid,
    ) -> StorageResult<Vec<SoftwareArtifactPath>>;
}
