use atlas_domain::{
    AnchorKey, BusinessMembership, BusinessTargetKind, BusinessUnit, ContainerRuntime,
    HostAgentIdentity, HostInventory, HostNetAssoc, HostRuntimeState, InstanceEndpoint,
    LibraryInstance, LibraryScanSummary, NetworkDomain, NetworkSegment, ObjectKind,
    ProcessRuntimeState, ResponsibilityAssignment, RetirementOwner, RuntimeBinding,
    RuntimeObjectType, SecureAccessMember, SecureAccessSystem, SecureAccessUnit, ServiceEntity,
    ServiceInstance, SoftwareArtifact, SoftwareArtifactPath, SoftwareFingerprint, SoftwareInstance,
    SoftwareInstanceObservation, Subject, TenantId,
};
use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::{
    AsyncCatalogStore, AsyncGovernanceStore, AsyncRuntimeStore, AsyncSoftwareStore, CatalogStore,
    FrameTransaction, FrameTxError, GovernanceStore, IngestStats, IngestStore, Page, RuntimeStore,
    SoftwareStore, StorageResult, memory::AsyncIngestStore, memory::IngestJobEntry,
    migrations::MIGRATIONS, not_configured,
};

mod cloud_doc;
mod sql;

pub trait PostgresExecutor: Clone {
    fn exec(&self, sql: &str, params: &[String]) -> StorageResult<u64>;
    fn query_rows(&self, sql: &str, params: &[String]) -> StorageResult<Vec<Vec<String>>>;

    /// 通用云网络文档写入（默认实现走动态 SQL；替身/真库按需覆写）。
    fn upsert_cloud_doc(
        &self,
        table: &str,
        id_col: &str,
        id: &str,
        tenant: &str,
        data: &str,
        created_at: &str,
        updated_at: &str,
    ) -> StorageResult<()> {
        let sql = cloud_doc::upsert_sql(table, id_col);
        self.exec(
            &sql,
            &[
                id.to_string(),
                tenant.to_string(),
                data.to_string(),
                created_at.to_string(),
                updated_at.to_string(),
            ],
        )?;
        Ok(())
    }

    fn list_cloud_docs(
        &self,
        table: &str,
        id_col: &str,
        tenant: &str,
    ) -> StorageResult<Vec<String>> {
        let sql = cloud_doc::list_sql(table, id_col);
        let rows = self.query_rows(&sql, &[tenant.to_string()])?;
        Ok(rows
            .into_iter()
            .filter_map(|row| row.into_iter().next())
            .collect())
    }

    /// 云网络文档分页查询（默认走内存过滤；真库覆写为 SQL 下推）。
    fn list_cloud_docs_page(
        &self,
        table: &str,
        id_col: &str,
        tenant: &str,
        query: &crate::cloud_network::CloudDocPageQuery,
    ) -> StorageResult<crate::cloud_network::CloudDocPage> {
        let docs = self.list_cloud_docs(table, id_col, tenant)?;
        crate::cloud_network::filter_cloud_doc_page(table, id_col, docs, query)
    }

    fn get_cloud_doc(
        &self,
        table: &str,
        id_col: &str,
        tenant: &str,
        id: &str,
    ) -> StorageResult<Option<String>> {
        let sql = cloud_doc::get_sql(table, id_col);
        let rows = self.query_rows(&sql, &[tenant.to_string(), id.to_string()])?;
        Ok(rows
            .into_iter()
            .next()
            .and_then(|row| row.into_iter().next()))
    }

    fn replace_network_interface_ips(
        &self,
        tenant: &str,
        network_interface_id: &str,
        rows: &[crate::cloud_network::NetworkInterfaceIpRow],
    ) -> StorageResult<()> {
        self.exec(
            cloud_doc::DELETE_NETWORK_INTERFACE_IPS,
            &[tenant.to_string(), network_interface_id.to_string()],
        )?;
        for row in rows {
            self.exec(
                cloud_doc::UPSERT_NETWORK_INTERFACE_IP,
                &[
                    network_interface_id.to_string(),
                    tenant.to_string(),
                    row.address.clone(),
                    row.family.clone(),
                    row.is_primary.map(|v| v.to_string()).unwrap_or_default(),
                    row.public_ip_address.clone().unwrap_or_default(),
                ],
            )?;
        }
        Ok(())
    }

    fn list_network_interface_ips(
        &self,
        tenant: &str,
        network_interface_id: &str,
    ) -> StorageResult<Vec<crate::cloud_network::NetworkInterfaceIpRow>> {
        let rows = self.query_rows(
            cloud_doc::LIST_NETWORK_INTERFACE_IPS,
            &[tenant.to_string(), network_interface_id.to_string()],
        )?;
        rows.into_iter()
            .map(cloud_doc::parse_network_interface_ip_row)
            .collect()
    }
    fn exec_batch(&self, sql: &str) -> StorageResult<()> {
        self.exec(sql, &[]).map(|_| ())
    }
    fn reset_public_schema(&self) -> StorageResult<()> {
        self.exec_batch(sql::RESET_PUBLIC_SCHEMA)
    }
}

/// 能在事务边界里执行一组写的 executor。
///
/// 默认实现直接跑（内存替身 / 录制替身没有事务）。真库实现见
/// `LivePostgresExecutor`：它必须开一条**独立连接**跑 `BEGIN … COMMIT`，
/// 因为事务绑定在连接上 —— 共享连接上的事务会把并发请求的写一起卷进来。
#[allow(async_fn_in_trait)]
pub trait FrameExecutor {
    async fn in_frame_transaction<T, E, Fut>(&self, framed: Fut) -> Result<T, FrameTxError<E>>
    where
        Fut: std::future::Future<Output = Result<T, E>>,
    {
        framed.await.map_err(FrameTxError::Inner)
    }
}

#[derive(Debug, Clone)]
pub struct PostgresTopologyStore<E> {
    executor: E,
}

impl<E> PostgresTopologyStore<E> {
    pub fn new(executor: E) -> Self {
        Self { executor }
    }
}

/// `UPSERT_PROCESS_EXTENDED_FACT` 的按序号参数。
pub(super) fn process_extended_fact_params(
    fact: &atlas_domain::ProcessExtendedFact,
) -> Vec<String> {
    let (account_kind, account_id, account_name) = match fact.account.as_ref() {
        Some(account) => (
            account.kind.clone(),
            account.id.clone(),
            account.name.clone().unwrap_or_default(),
        ),
        None => (String::new(), String::new(), String::new()),
    };
    vec![
        fact.process_id.to_string(),
        fact.tenant_id.0.to_string(),
        fact.host_id.to_string(),
        fact.pid.to_string(),
        fact.identity.clone(),
        fact.executable.clone(),
        fact.ppid.map(|v| v.to_string()).unwrap_or_default(),
        account_kind,
        account_id,
        account_name,
        fact.start_time
            .map(|value| value.to_rfc3339())
            .unwrap_or_default(),
        fact.observed_at.0.to_rfc3339(),
        fact.command_id.clone(),
        fact.topic.clone(),
        fact.source_name.clone(),
    ]
}

/// `UPSERT_HOST_EXPOSURE_EXTENDED_FACT` 的按序号参数。
///
/// 列表/可达性结果存 JSONB 列：它们是观测快照，不参与跨表关联（不建子表）。
pub(super) fn host_exposure_extended_fact_params(
    fact: &atlas_domain::HostExposureExtendedFact,
) -> Vec<String> {
    let listeners = serde_json::to_string(&fact.listeners).expect("listeners encode");
    let reachability = serde_json::to_string(&fact.reachability).expect("reachability encode");
    let reachability_directions = serde_json::to_string(&fact.reachability_directions)
        .expect("reachability directions encode");
    let external_reachability =
        serde_json::to_string(&fact.external_reachability).expect("external reachability encode");
    let external_probes =
        serde_json::to_string(&fact.external_probes).expect("external probes encode");
    let external_targets =
        serde_json::to_string(&fact.external_targets).expect("external targets encode");
    let external_claims =
        serde_json::to_string(&fact.external_claims).expect("external claims encode");
    vec![
        fact.host_id.to_string(),
        fact.tenant_id.0.to_string(),
        fact.network_exposure_level
            .map(|value| value.to_string())
            .unwrap_or_default(),
        fact.threat_level.clone(),
        listeners,
        reachability,
        fact.observed_at.0.to_rfc3339(),
        fact.command_id.clone(),
        fact.topic.clone(),
        fact.source_name.clone(),
        reachability_directions,
        external_reachability,
        external_probes,
        external_targets,
        external_claims,
    ]
}

impl<E> PostgresTopologyStore<E>
where
    E: PostgresExecutor,
{
    pub fn run_migrations(&self) -> StorageResult<()> {
        for migration in MIGRATIONS {
            self.executor.exec_batch(migration.sql)?;
        }
        Ok(())
    }

    pub fn reset_public_schema(&self) -> StorageResult<()> {
        self.executor.reset_public_schema()?;
        self.run_migrations()
    }
}

impl<E> FrameTransaction for PostgresTopologyStore<E>
where
    E: FrameExecutor,
{
    async fn in_frame_transaction<T, ErrType, Fut>(
        &self,
        framed: Fut,
    ) -> Result<T, FrameTxError<ErrType>>
    where
        Fut: std::future::Future<Output = Result<T, ErrType>>,
    {
        self.executor.in_frame_transaction(framed).await
    }
}

impl PostgresTopologyStore<LivePostgresExecutor> {
    pub async fn run_migrations_async(&self) -> StorageResult<()> {
        for migration in MIGRATIONS {
            self.executor.exec_batch_async(migration.sql).await?;
        }
        Ok(())
    }

    /// 幂等写入租户注册表（启动时按客户清单播种）。
    ///
    /// 为什么在**启动时**写、而不是 ingest 时写：ingest 路径只读不写是一条纪律 ——
    /// 能往库里写哪个租户，不该由一次外部请求决定；客户清单本身才是权威。
    /// 重复启动 / 同一客户重复登记不会报错（
    /// `ON CONFLICT` 同时修复 `tenant_ref` 改名的情况）。
    ///
    /// `NULLIF($1, '')::uuid` 而不是 `$1::uuid`：本仓的参数一律以**文本**绑定
    /// （`PostgresExecutor` 只收 `&[String]`，见 `postgres/sql.rs` 全部同形），
    /// 直接写 `$1::uuid` 会让 tokio-postgres 把参数推断成 `uuid` 类型，
    /// 启动时在 `to_sql` 就报 "Cannot convert String to uuid"。
    pub async fn upsert_tenant_async(
        &self,
        tenant_id: Uuid,
        tenant_ref: &str,
    ) -> StorageResult<()> {
        const SQL: &str = "\
INSERT INTO tenant (tenant_id, tenant_ref) VALUES (NULLIF($1, '')::uuid, $2) \
ON CONFLICT (tenant_id) DO UPDATE SET tenant_ref = EXCLUDED.tenant_ref, updated_at = now()";
        self.executor
            .exec_async(SQL, &[tenant_id.to_string(), tenant_ref.to_string()])
            .await?;
        Ok(())
    }

    pub async fn reset_public_schema_async(&self) -> StorageResult<()> {
        self.executor
            .exec_batch_async(sql::RESET_PUBLIC_SCHEMA)
            .await?;
        self.run_migrations_async().await
    }
}

impl AsyncCatalogStore for PostgresTopologyStore<MemoryPostgresExecutor> {
    async fn upsert_business(&self, business: &atlas_domain::BusinessDomain) -> StorageResult<()> {
        CatalogStore::upsert_business(self, business)
    }
    async fn get_business(
        &self,
        business_id: Uuid,
    ) -> StorageResult<Option<atlas_domain::BusinessDomain>> {
        CatalogStore::get_business(self, business_id)
    }
    async fn list_businesses(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<atlas_domain::BusinessDomain>> {
        CatalogStore::list_businesses(self, tenant_id, page)
    }
    async fn upsert_business_unit(&self, unit: &BusinessUnit) -> StorageResult<()> {
        CatalogStore::upsert_business_unit(self, unit)
    }
    async fn get_business_unit(
        &self,
        business_unit_id: Uuid,
    ) -> StorageResult<Option<BusinessUnit>> {
        CatalogStore::get_business_unit(self, business_unit_id)
    }
    async fn list_business_units(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<BusinessUnit>> {
        CatalogStore::list_business_units(self, tenant_id, page)
    }
    async fn upsert_business_membership(
        &self,
        membership: &BusinessMembership,
    ) -> StorageResult<()> {
        CatalogStore::upsert_business_membership(self, membership)
    }
    async fn get_business_membership(
        &self,
        membership_id: Uuid,
    ) -> StorageResult<Option<BusinessMembership>> {
        CatalogStore::get_business_membership(self, membership_id)
    }
    async fn list_business_memberships(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<BusinessMembership>> {
        CatalogStore::list_business_memberships(self, tenant_id, page)
    }
    async fn list_active_business_memberships_for_unit(
        &self,
        tenant_id: TenantId,
        business_unit_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<BusinessMembership>> {
        CatalogStore::list_active_business_memberships_for_unit(
            self,
            tenant_id,
            business_unit_id,
            page,
        )
    }
    async fn list_active_business_memberships_for_target(
        &self,
        tenant_id: TenantId,
        target_kind: BusinessTargetKind,
        target_id: Uuid,
    ) -> StorageResult<Vec<BusinessMembership>> {
        CatalogStore::list_active_business_memberships_for_target(
            self,
            tenant_id,
            target_kind,
            target_id,
        )
    }
    async fn upsert_secure_access_unit(&self, unit: &SecureAccessUnit) -> StorageResult<()> {
        CatalogStore::upsert_secure_access_unit(self, unit)
    }
    async fn get_secure_access_unit(
        &self,
        unit_id: Uuid,
    ) -> StorageResult<Option<SecureAccessUnit>> {
        CatalogStore::get_secure_access_unit(self, unit_id)
    }
    async fn list_secure_access_units(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<SecureAccessUnit>> {
        CatalogStore::list_secure_access_units(self, tenant_id, page)
    }
    async fn upsert_secure_access_system(&self, system: &SecureAccessSystem) -> StorageResult<()> {
        CatalogStore::upsert_secure_access_system(self, system)
    }
    async fn get_secure_access_system(
        &self,
        system_id: Uuid,
    ) -> StorageResult<Option<SecureAccessSystem>> {
        CatalogStore::get_secure_access_system(self, system_id)
    }
    async fn list_secure_access_systems(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<SecureAccessSystem>> {
        CatalogStore::list_secure_access_systems(self, tenant_id, page)
    }
    async fn upsert_secure_access_member(&self, member: &SecureAccessMember) -> StorageResult<()> {
        CatalogStore::upsert_secure_access_member(self, member)
    }
    async fn get_secure_access_member(
        &self,
        member_id: Uuid,
    ) -> StorageResult<Option<SecureAccessMember>> {
        CatalogStore::get_secure_access_member(self, member_id)
    }
    async fn list_secure_access_members_for_unit(
        &self,
        tenant_id: TenantId,
        unit_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<SecureAccessMember>> {
        CatalogStore::list_secure_access_members_for_unit(self, tenant_id, unit_id, page)
    }
    async fn upsert_system(&self, system: &atlas_domain::SystemBoundary) -> StorageResult<()> {
        CatalogStore::upsert_system(self, system)
    }
    async fn get_system(
        &self,
        system_id: Uuid,
    ) -> StorageResult<Option<atlas_domain::SystemBoundary>> {
        CatalogStore::get_system(self, system_id)
    }
    async fn upsert_subsystem(&self, subsystem: &atlas_domain::Subsystem) -> StorageResult<()> {
        CatalogStore::upsert_subsystem(self, subsystem)
    }
    async fn get_subsystem(
        &self,
        subsystem_id: Uuid,
    ) -> StorageResult<Option<atlas_domain::Subsystem>> {
        CatalogStore::get_subsystem(self, subsystem_id)
    }
    async fn upsert_service(&self, service: &ServiceEntity) -> StorageResult<()> {
        CatalogStore::upsert_service(self, service)
    }
    async fn get_service(&self, service_id: Uuid) -> StorageResult<Option<ServiceEntity>> {
        CatalogStore::get_service(self, service_id)
    }
    async fn list_services(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<ServiceEntity>> {
        CatalogStore::list_services(self, tenant_id, page)
    }
    async fn upsert_cluster(&self, cluster: &atlas_domain::ClusterInventory) -> StorageResult<()> {
        CatalogStore::upsert_cluster(self, cluster)
    }
    async fn get_cluster(
        &self,
        cluster_id: Uuid,
    ) -> StorageResult<Option<atlas_domain::ClusterInventory>> {
        CatalogStore::get_cluster(self, cluster_id)
    }
    async fn upsert_namespace(
        &self,
        namespace: &atlas_domain::NamespaceInventory,
    ) -> StorageResult<()> {
        CatalogStore::upsert_namespace(self, namespace)
    }
    async fn get_namespace(
        &self,
        namespace_id: Uuid,
    ) -> StorageResult<Option<atlas_domain::NamespaceInventory>> {
        CatalogStore::get_namespace(self, namespace_id)
    }
    async fn upsert_workload(&self, workload: &atlas_domain::WorkloadEntity) -> StorageResult<()> {
        CatalogStore::upsert_workload(self, workload)
    }
    async fn get_workload(
        &self,
        workload_id: Uuid,
    ) -> StorageResult<Option<atlas_domain::WorkloadEntity>> {
        CatalogStore::get_workload(self, workload_id)
    }
    async fn upsert_pod(&self, pod: &atlas_domain::PodInventory) -> StorageResult<()> {
        CatalogStore::upsert_pod(self, pod)
    }
    async fn get_pod(&self, pod_id: Uuid) -> StorageResult<Option<atlas_domain::PodInventory>> {
        CatalogStore::get_pod(self, pod_id)
    }
    async fn upsert_host(&self, host: &HostInventory) -> StorageResult<()> {
        CatalogStore::upsert_host(self, host)
    }
    async fn get_host(&self, host_id: Uuid) -> StorageResult<Option<HostInventory>> {
        CatalogStore::get_host(self, host_id)
    }
    async fn list_hosts(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<HostInventory>> {
        CatalogStore::list_hosts(self, tenant_id, page)
    }
    async fn list_all_hosts(&self, page: Page) -> StorageResult<Vec<HostInventory>> {
        CatalogStore::list_all_hosts(self, page)
    }
    async fn upsert_host_agent_identity(&self, identity: &HostAgentIdentity) -> StorageResult<()> {
        CatalogStore::upsert_host_agent_identity(self, identity)
    }
    async fn list_all_host_agent_identities(&self) -> StorageResult<Vec<HostAgentIdentity>> {
        CatalogStore::list_all_host_agent_identities(self)
    }
    async fn upsert_network_domain(&self, domain: &NetworkDomain) -> StorageResult<()> {
        CatalogStore::upsert_network_domain(self, domain)
    }
    async fn get_network_domain(
        &self,
        network_domain_id: Uuid,
    ) -> StorageResult<Option<NetworkDomain>> {
        CatalogStore::get_network_domain(self, network_domain_id)
    }
    async fn list_network_domains(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<NetworkDomain>> {
        CatalogStore::list_network_domains(self, tenant_id, page)
    }
    async fn get_retirement_owner(
        &self,
        tenant_id: TenantId,
        cloud_account: &str,
    ) -> StorageResult<Option<RetirementOwner>> {
        CatalogStore::get_retirement_owner(self, tenant_id, cloud_account)
    }
    async fn upsert_retirement_owner(&self, owner: &RetirementOwner) -> StorageResult<()> {
        CatalogStore::upsert_retirement_owner(self, owner)
    }

    async fn upsert_network_segment(&self, segment: &NetworkSegment) -> StorageResult<()> {
        CatalogStore::upsert_network_segment(self, segment)
    }
    async fn get_network_segment(
        &self,
        network_segment_id: Uuid,
    ) -> StorageResult<Option<NetworkSegment>> {
        CatalogStore::get_network_segment(self, network_segment_id)
    }
    async fn list_network_segments(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<NetworkSegment>> {
        CatalogStore::list_network_segments(self, tenant_id, page)
    }
    async fn upsert_elastic_ip(&self, ip: &atlas_domain::ElasticIp) -> StorageResult<()> {
        CatalogStore::upsert_elastic_ip(self, ip)
    }

    async fn list_elastic_ips(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<atlas_domain::ElasticIp>> {
        CatalogStore::list_elastic_ips(self, tenant_id, page)
    }

    async fn list_all_elastic_ips(
        &self,
        page: Page,
    ) -> StorageResult<Vec<atlas_domain::ElasticIp>> {
        CatalogStore::list_all_elastic_ips(self, page)
    }

    async fn upsert_subject(&self, subject: &Subject) -> StorageResult<()> {
        CatalogStore::upsert_subject(self, subject)
    }
    async fn get_subject(&self, subject_id: Uuid) -> StorageResult<Option<Subject>> {
        CatalogStore::get_subject(self, subject_id)
    }
    async fn list_subjects(&self, tenant_id: TenantId, page: Page) -> StorageResult<Vec<Subject>> {
        CatalogStore::list_subjects(self, tenant_id, page)
    }
}

impl AsyncRuntimeStore for PostgresTopologyStore<MemoryPostgresExecutor> {
    async fn insert_host_runtime_state(&self, state: &HostRuntimeState) -> StorageResult<()> {
        RuntimeStore::insert_host_runtime_state(self, state)
    }
    async fn list_host_runtime_states(
        &self,
        host_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<HostRuntimeState>> {
        RuntimeStore::list_host_runtime_states(self, host_id, page)
    }
    async fn upsert_process_runtime_state(&self, state: &ProcessRuntimeState) -> StorageResult<()> {
        RuntimeStore::upsert_process_runtime_state(self, state)
    }
    async fn list_process_runtime_states(
        &self,
        host_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<ProcessRuntimeState>> {
        RuntimeStore::list_process_runtime_states(self, host_id, page)
    }
    async fn upsert_process_extended_fact(
        &self,
        fact: &atlas_domain::ProcessExtendedFact,
    ) -> StorageResult<()> {
        RuntimeStore::upsert_process_extended_fact(self, fact)
    }
    async fn list_process_extended_facts_for_host(
        &self,
        host_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<atlas_domain::ProcessExtendedFact>> {
        RuntimeStore::list_process_extended_facts_for_host(self, host_id, page)
    }
    async fn upsert_host_exposure_extended_fact(
        &self,
        fact: &atlas_domain::HostExposureExtendedFact,
    ) -> StorageResult<()> {
        RuntimeStore::upsert_host_exposure_extended_fact(self, fact)
    }
    async fn get_host_exposure_extended_fact(
        &self,
        host_id: Uuid,
    ) -> StorageResult<Option<atlas_domain::HostExposureExtendedFact>> {
        RuntimeStore::get_host_exposure_extended_fact(self, host_id)
    }
    async fn list_host_exposure_extended_facts(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<atlas_domain::HostExposureExtendedFact>> {
        RuntimeStore::list_host_exposure_extended_facts(self, tenant_id, page)
    }
    async fn list_host_process_counts(&self, page: Page) -> StorageResult<Vec<(Uuid, i64)>> {
        RuntimeStore::list_host_process_counts(self, page)
    }
    async fn upsert_container_runtime(&self, container: &ContainerRuntime) -> StorageResult<()> {
        RuntimeStore::upsert_container_runtime(self, container)
    }
    async fn list_container_runtimes_for_host(
        &self,
        host_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<ContainerRuntime>> {
        RuntimeStore::list_container_runtimes_for_host(self, host_id, page)
    }
    async fn upsert_service_instance(&self, instance: &ServiceInstance) -> StorageResult<()> {
        RuntimeStore::upsert_service_instance(self, instance)
    }
    async fn get_service_instance(
        &self,
        instance_id: Uuid,
    ) -> StorageResult<Option<ServiceInstance>> {
        RuntimeStore::get_service_instance(self, instance_id)
    }
    async fn list_service_instances(
        &self,
        service_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<ServiceInstance>> {
        RuntimeStore::list_service_instances(self, service_id, page)
    }
    async fn upsert_instance_endpoint(&self, endpoint: &InstanceEndpoint) -> StorageResult<()> {
        RuntimeStore::upsert_instance_endpoint(self, endpoint)
    }
    async fn list_instance_endpoints(
        &self,
        instance_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<InstanceEndpoint>> {
        RuntimeStore::list_instance_endpoints(self, instance_id, page)
    }
    async fn close_instance_endpoint(
        &self,
        endpoint_id: Uuid,
        at: DateTime<Utc>,
    ) -> StorageResult<()> {
        RuntimeStore::close_instance_endpoint(self, endpoint_id, at)
    }
    async fn list_endpoints(
        &self,
        tenant_id: TenantId,
        filter: &atlas_domain::EndpointFilter,
        page: Page,
    ) -> StorageResult<Vec<atlas_domain::EndpointEntry>> {
        RuntimeStore::list_endpoints(self, tenant_id, filter, page)
    }
    async fn list_instance_ids_for_host(&self, host_id: Uuid) -> StorageResult<Vec<Uuid>> {
        RuntimeStore::list_instance_ids_for_host(self, host_id)
    }
    async fn upsert_runtime_binding(&self, binding: &RuntimeBinding) -> StorageResult<()> {
        RuntimeStore::upsert_runtime_binding(self, binding)
    }
    async fn get_runtime_binding(&self, binding_id: Uuid) -> StorageResult<Option<RuntimeBinding>> {
        RuntimeStore::get_runtime_binding(self, binding_id)
    }
    async fn list_runtime_bindings_for_instance(
        &self,
        instance_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<RuntimeBinding>> {
        RuntimeStore::list_runtime_bindings_for_instance(self, instance_id, page)
    }
    async fn list_runtime_bindings_for_object(
        &self,
        object_type: RuntimeObjectType,
        object_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<RuntimeBinding>> {
        RuntimeStore::list_runtime_bindings_for_object(self, object_type, object_id, page)
    }
    async fn upsert_workload_pod_membership(
        &self,
        membership: &atlas_domain::WorkloadPodMembership,
    ) -> StorageResult<()> {
        RuntimeStore::upsert_workload_pod_membership(self, membership)
    }
    async fn upsert_pod_placement(
        &self,
        placement: &atlas_domain::PodPlacement,
    ) -> StorageResult<()> {
        RuntimeStore::upsert_pod_placement(self, placement)
    }
    async fn upsert_host_net_assoc(&self, assoc: &HostNetAssoc) -> StorageResult<()> {
        RuntimeStore::upsert_host_net_assoc(self, assoc)
    }
    async fn list_host_net_assocs(
        &self,
        host_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<HostNetAssoc>> {
        RuntimeStore::list_host_net_assocs(self, host_id, page)
    }
    async fn list_open_assoc_segment_ids(&self, tenant_id: TenantId) -> StorageResult<Vec<Uuid>> {
        RuntimeStore::list_open_assoc_segment_ids(self, tenant_id)
    }
}

impl AsyncGovernanceStore for PostgresTopologyStore<MemoryPostgresExecutor> {
    async fn upsert_responsibility_assignment(
        &self,
        assignment: &ResponsibilityAssignment,
    ) -> StorageResult<()> {
        GovernanceStore::upsert_responsibility_assignment(self, assignment)
    }
    async fn get_responsibility_assignment(
        &self,
        assignment_id: Uuid,
    ) -> StorageResult<Option<ResponsibilityAssignment>> {
        GovernanceStore::get_responsibility_assignment(self, assignment_id)
    }
    async fn list_responsibility_assignments_for_target(
        &self,
        target_kind: ObjectKind,
        target_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<ResponsibilityAssignment>> {
        GovernanceStore::list_responsibility_assignments_for_target(
            self,
            target_kind,
            target_id,
            page,
        )
    }
}

impl AsyncIngestStore for PostgresTopologyStore<MemoryPostgresExecutor> {
    async fn record_ingest_job(&self, entry: IngestJobEntry) -> StorageResult<()> {
        IngestStore::record_ingest_job(self, entry)
    }

    async fn get_ingest_job(&self, ingest_id: &str) -> StorageResult<Option<IngestJobEntry>> {
        IngestStore::get_ingest_job(self, ingest_id)
    }

    async fn ingest_stats(
        &self,
        tenant_id: atlas_domain::TenantId,
        since: chrono::DateTime<chrono::Utc>,
    ) -> StorageResult<IngestStats> {
        IngestStore::ingest_stats(self, tenant_id, since)
    }
}

impl AsyncSoftwareStore for PostgresTopologyStore<MemoryPostgresExecutor> {
    async fn upsert_artifact(&self, artifact: &SoftwareArtifact) -> StorageResult<()> {
        SoftwareStore::upsert_artifact(self, artifact)
    }
    async fn get_artifact(&self, artifact_id: &str) -> StorageResult<Option<SoftwareArtifact>> {
        SoftwareStore::get_artifact(self, artifact_id)
    }
    async fn upsert_instance(&self, instance: &SoftwareInstance) -> StorageResult<()> {
        SoftwareStore::upsert_instance(self, instance)
    }
    async fn get_instance(&self, instance_id: Uuid) -> StorageResult<Option<SoftwareInstance>> {
        SoftwareStore::get_instance(self, instance_id)
    }
    async fn get_instance_by_anchor(
        &self,
        host_id: Uuid,
        anchor: &AnchorKey,
    ) -> StorageResult<Option<SoftwareInstance>> {
        SoftwareStore::get_instance_by_anchor(self, host_id, anchor)
    }
    async fn list_instances_for_host(
        &self,
        host_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<SoftwareInstance>> {
        SoftwareStore::list_instances_for_host(self, host_id, page)
    }
    async fn list_live_instances(&self, page: Page) -> StorageResult<Vec<SoftwareInstance>> {
        SoftwareStore::list_live_instances(self, page)
    }
    async fn mark_instances_stale(
        &self,
        host_id: Uuid,
        seen: &[AnchorKey],
        at: DateTime<Utc>,
    ) -> StorageResult<u64> {
        SoftwareStore::mark_instances_stale(self, host_id, seen, at)
    }
    async fn upsert_library(&self, library: &LibraryInstance) -> StorageResult<()> {
        SoftwareStore::upsert_library(self, library)
    }
    async fn get_library(&self, library_id: Uuid) -> StorageResult<Option<LibraryInstance>> {
        SoftwareStore::get_library(self, library_id)
    }
    async fn list_libraries_for_host(
        &self,
        host_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<LibraryInstance>> {
        SoftwareStore::list_libraries_for_host(self, host_id, page)
    }
    async fn list_live_libraries(&self, page: Page) -> StorageResult<Vec<LibraryInstance>> {
        SoftwareStore::list_live_libraries(self, page)
    }
    async fn mark_libraries_stale(
        &self,
        host_id: Uuid,
        seen: &[String],
        at: DateTime<Utc>,
    ) -> StorageResult<u64> {
        SoftwareStore::mark_libraries_stale(self, host_id, seen, at)
    }
    async fn upsert_library_scan(&self, scan: &LibraryScanSummary) -> StorageResult<()> {
        SoftwareStore::upsert_library_scan(self, scan)
    }
    async fn get_library_scan(&self, host_id: Uuid) -> StorageResult<Option<LibraryScanSummary>> {
        SoftwareStore::get_library_scan(self, host_id)
    }
    async fn upsert_fingerprint(&self, fingerprint: &SoftwareFingerprint) -> StorageResult<()> {
        SoftwareStore::upsert_fingerprint(self, fingerprint)
    }
    async fn list_fingerprints_for_host(
        &self,
        host_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<SoftwareFingerprint>> {
        SoftwareStore::list_fingerprints_for_host(self, host_id, page)
    }
    async fn record_observation(
        &self,
        observation: &SoftwareInstanceObservation,
    ) -> StorageResult<()> {
        SoftwareStore::record_observation(self, observation)
    }
    async fn list_observations_for_instance(
        &self,
        instance_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<SoftwareInstanceObservation>> {
        SoftwareStore::list_observations_for_instance(self, instance_id, page)
    }
    async fn upsert_artifact_path(&self, path: &SoftwareArtifactPath) -> StorageResult<()> {
        SoftwareStore::upsert_artifact_path(self, path)
    }
    async fn list_artifact_paths_for_instance(
        &self,
        instance_id: Uuid,
    ) -> StorageResult<Vec<SoftwareArtifactPath>> {
        SoftwareStore::list_artifact_paths_for_instance(self, instance_id)
    }
}

mod sync_store;

mod executors;
pub use executors::{LivePostgresExecutor, MemoryPostgresExecutor, RecordingExecutor};

mod live_async;

mod row_decode;
use row_decode::*;

#[cfg(test)]
mod sql_guard;
#[cfg(test)]
mod tests;
