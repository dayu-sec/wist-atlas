use atlas_domain::{
    BusinessMembership, BusinessTargetKind, BusinessUnit, ElasticIp, HostAgentIdentity,
    HostInventory, HostNetAssoc, HostRuntimeState, NetworkDomain, NetworkSegment, ObjectKind,
    ProcessRuntimeState, ResponsibilityAssignment, RetirementOwner, RuntimeBinding,
    RuntimeObjectType, SecureAccessMember, SecureAccessSystem, SecureAccessUnit, ServiceEntity,
    ServiceInstance, Subject, TenantId,
};
use uuid::Uuid;

use crate::memory::IngestJobEntry;
use crate::{
    AsyncCatalogStore, AsyncGovernanceStore, AsyncIngestStore, AsyncRuntimeStore, Page,
    StorageResult, not_configured,
};

use super::super::{LivePostgresExecutor, PostgresTopologyStore, row_decode::*, sql};

impl AsyncCatalogStore for PostgresTopologyStore<LivePostgresExecutor> {
    async fn upsert_business(&self, _business: &atlas_domain::BusinessDomain) -> StorageResult<()> {
        Err(not_configured())
    }

    async fn get_business(
        &self,
        _business_id: Uuid,
    ) -> StorageResult<Option<atlas_domain::BusinessDomain>> {
        Ok(None)
    }

    async fn list_businesses(
        &self,
        _tenant_id: TenantId,
        _page: Page,
    ) -> StorageResult<Vec<atlas_domain::BusinessDomain>> {
        Ok(Vec::new())
    }

    async fn upsert_business_unit(&self, unit: &BusinessUnit) -> StorageResult<()> {
        self.executor
            .exec_async(
                sql::UPSERT_BUSINESS_UNIT,
                &[
                    unit.business_unit_id.to_string(),
                    unit.tenant_id.0.to_string(),
                    unit.source_system.clone().unwrap_or_default(),
                    unit.external_id.clone().unwrap_or_default(),
                    unit.origin.as_str().to_string(),
                    unit.parent_id.map(|id| id.to_string()).unwrap_or_default(),
                    unit.name.clone(),
                    unit.state.as_str().to_string(),
                    unit.created_at.to_rfc3339(),
                    unit.updated_at.to_rfc3339(),
                ],
            )
            .await?;
        Ok(())
    }

    async fn get_business_unit(
        &self,
        business_unit_id: Uuid,
    ) -> StorageResult<Option<BusinessUnit>> {
        let rows = self
            .executor
            .query_rows_async(sql::GET_BUSINESS_UNIT, &[business_unit_id.to_string()])
            .await?;
        Ok(rows
            .into_iter()
            .next()
            .map(|row| decode_business_unit(&row))
            .transpose()?)
    }

    async fn list_business_units(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<BusinessUnit>> {
        let rows = self
            .executor
            .query_rows_async(
                sql::LIST_BUSINESS_UNITS,
                &[
                    tenant_id.0.to_string(),
                    page.limit.to_string(),
                    page.offset.to_string(),
                ],
            )
            .await?;
        rows.into_iter()
            .map(|row| decode_business_unit(&row))
            .collect()
    }

    async fn upsert_business_membership(
        &self,
        membership: &BusinessMembership,
    ) -> StorageResult<()> {
        self.executor
            .exec_async(
                sql::UPSERT_BUSINESS_MEMBERSHIP,
                &[
                    membership.membership_id.to_string(),
                    membership.tenant_id.0.to_string(),
                    membership.business_unit_id.to_string(),
                    membership.target_kind.as_str().to_string(),
                    membership.target_id.to_string(),
                    membership.source.as_str().to_string(),
                    membership.source_system.clone().unwrap_or_default(),
                    format!("{:?}", membership.confidence),
                    membership.is_primary.to_string(),
                    membership
                        .allocation_weight
                        .map(|value| value.to_string())
                        .unwrap_or_default(),
                    membership
                        .derived_from_kind
                        .map(|kind| kind.as_str().to_string())
                        .unwrap_or_default(),
                    membership
                        .derived_from_id
                        .map(|id| id.to_string())
                        .unwrap_or_default(),
                    membership.rule.clone().unwrap_or_default(),
                    membership.validity.valid_from.to_rfc3339(),
                    membership
                        .validity
                        .valid_to
                        .map(|value| value.to_rfc3339())
                        .unwrap_or_default(),
                    membership.created_at.to_rfc3339(),
                    membership.updated_at.to_rfc3339(),
                ],
            )
            .await?;
        Ok(())
    }

    async fn get_business_membership(
        &self,
        membership_id: Uuid,
    ) -> StorageResult<Option<BusinessMembership>> {
        let rows = self
            .executor
            .query_rows_async(sql::GET_BUSINESS_MEMBERSHIP, &[membership_id.to_string()])
            .await?;
        Ok(rows
            .into_iter()
            .next()
            .map(|row| decode_business_membership(&row))
            .transpose()?)
    }

    async fn list_business_memberships(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<BusinessMembership>> {
        let rows = self
            .executor
            .query_rows_async(
                sql::LIST_BUSINESS_MEMBERSHIPS,
                &[
                    tenant_id.0.to_string(),
                    page.limit.to_string(),
                    page.offset.to_string(),
                ],
            )
            .await?;
        rows.into_iter()
            .map(|row| decode_business_membership(&row))
            .collect()
    }

    async fn list_active_business_memberships_for_unit(
        &self,
        tenant_id: TenantId,
        business_unit_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<BusinessMembership>> {
        let rows = self
            .executor
            .query_rows_async(
                sql::LIST_ACTIVE_BUSINESS_MEMBERSHIPS_FOR_UNIT,
                &[
                    tenant_id.0.to_string(),
                    business_unit_id.to_string(),
                    page.limit.to_string(),
                    page.offset.to_string(),
                ],
            )
            .await?;
        rows.into_iter()
            .map(|row| decode_business_membership(&row))
            .collect()
    }

    async fn list_active_business_memberships_for_target(
        &self,
        tenant_id: TenantId,
        target_kind: BusinessTargetKind,
        target_id: Uuid,
    ) -> StorageResult<Vec<BusinessMembership>> {
        let rows = self
            .executor
            .query_rows_async(
                sql::LIST_ACTIVE_BUSINESS_MEMBERSHIPS_FOR_TARGET,
                &[
                    tenant_id.0.to_string(),
                    target_kind.as_str().to_string(),
                    target_id.to_string(),
                ],
            )
            .await?;
        rows.into_iter()
            .map(|row| decode_business_membership(&row))
            .collect()
    }

    async fn upsert_secure_access_unit(&self, unit: &SecureAccessUnit) -> StorageResult<()> {
        self.executor
            .exec_async(
                sql::UPSERT_SECURE_ACCESS_UNIT,
                &[
                    unit.unit_id.to_string(),
                    unit.tenant_id.0.to_string(),
                    unit.name.clone(),
                    unit.purpose.clone().unwrap_or_default(),
                    unit.source_system.clone().unwrap_or_default(),
                    unit.code.clone().unwrap_or_default(),
                    unit.origin.as_str().to_string(),
                    unit.source_business_unit_id
                        .map(|id| id.to_string())
                        .unwrap_or_default(),
                    unit.system_id.map(|id| id.to_string()).unwrap_or_default(),
                    unit.eval_mode.as_str().to_string(),
                    unit.state.as_str().to_string(),
                    unit.pinned_snapshot
                        .as_ref()
                        .map(|value| value.to_string())
                        .unwrap_or_default(),
                    unit.pinned_at
                        .map(|value| value.to_rfc3339())
                        .unwrap_or_default(),
                    unit.created_at.to_rfc3339(),
                    unit.updated_at.to_rfc3339(),
                ],
            )
            .await?;
        Ok(())
    }

    async fn get_secure_access_unit(
        &self,
        unit_id: Uuid,
    ) -> StorageResult<Option<SecureAccessUnit>> {
        let rows = self
            .executor
            .query_rows_async(sql::GET_SECURE_ACCESS_UNIT, &[unit_id.to_string()])
            .await?;
        Ok(rows
            .into_iter()
            .next()
            .map(|row| decode_secure_access_unit(&row))
            .transpose()?)
    }

    async fn list_secure_access_units(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<SecureAccessUnit>> {
        let rows = self
            .executor
            .query_rows_async(
                sql::LIST_SECURE_ACCESS_UNITS,
                &[
                    tenant_id.0.to_string(),
                    page.limit.to_string(),
                    page.offset.to_string(),
                ],
            )
            .await?;
        rows.into_iter()
            .map(|row| decode_secure_access_unit(&row))
            .collect()
    }

    async fn upsert_secure_access_system(&self, system: &SecureAccessSystem) -> StorageResult<()> {
        self.executor
            .exec_async(
                sql::UPSERT_SECURE_ACCESS_SYSTEM,
                &[
                    system.system_id.to_string(),
                    system.tenant_id.0.to_string(),
                    system.name.clone(),
                    system.state.as_str().to_string(),
                    system.created_at.to_rfc3339(),
                    system.updated_at.to_rfc3339(),
                ],
            )
            .await?;
        Ok(())
    }

    async fn get_secure_access_system(
        &self,
        system_id: Uuid,
    ) -> StorageResult<Option<SecureAccessSystem>> {
        let rows = self
            .executor
            .query_rows_async(sql::GET_SECURE_ACCESS_SYSTEM, &[system_id.to_string()])
            .await?;
        Ok(rows
            .into_iter()
            .next()
            .map(|row| decode_secure_access_system(&row))
            .transpose()?)
    }

    async fn list_secure_access_systems(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<SecureAccessSystem>> {
        let rows = self
            .executor
            .query_rows_async(
                sql::LIST_SECURE_ACCESS_SYSTEMS,
                &[
                    tenant_id.0.to_string(),
                    page.limit.to_string(),
                    page.offset.to_string(),
                ],
            )
            .await?;
        rows.into_iter()
            .map(|row| decode_secure_access_system(&row))
            .collect()
    }

    async fn upsert_secure_access_member(&self, member: &SecureAccessMember) -> StorageResult<()> {
        self.executor
            .exec_async(
                sql::UPSERT_SECURE_ACCESS_MEMBER,
                &[
                    member.member_id.to_string(),
                    member.tenant_id.0.to_string(),
                    member.unit_id.to_string(),
                    member.target_kind.as_str().to_string(),
                    member.host_id.map(|id| id.to_string()).unwrap_or_default(),
                    member.addr.clone().unwrap_or_default(),
                    member
                        .address_family
                        .map(|family| family.as_str().to_string())
                        .unwrap_or_default(),
                    {
                        let classes = member
                            .address_classes
                            .iter()
                            .map(|class| class.as_str())
                            .collect::<Vec<_>>()
                            .join(",");
                        if classes.is_empty() {
                            String::new()
                        } else {
                            format!("{{{classes}}}")
                        }
                    },
                    member.iface_name.clone().unwrap_or_default(),
                    member
                        .segment_id
                        .map(|id| id.to_string())
                        .unwrap_or_default(),
                    member.source.as_str().to_string(),
                    member
                        .source_business_unit_id
                        .map(|id| id.to_string())
                        .unwrap_or_default(),
                    member.state.as_str().to_string(),
                    member.validity.valid_from.to_rfc3339(),
                    member
                        .validity
                        .valid_to
                        .map(|value| value.to_rfc3339())
                        .unwrap_or_default(),
                    member.created_at.to_rfc3339(),
                    member.updated_at.to_rfc3339(),
                ],
            )
            .await?;
        Ok(())
    }

    async fn get_secure_access_member(
        &self,
        member_id: Uuid,
    ) -> StorageResult<Option<SecureAccessMember>> {
        let rows = self
            .executor
            .query_rows_async(sql::GET_SECURE_ACCESS_MEMBER, &[member_id.to_string()])
            .await?;
        Ok(rows
            .into_iter()
            .next()
            .map(|row| decode_secure_access_member(&row))
            .transpose()?)
    }

    async fn list_secure_access_members_for_unit(
        &self,
        tenant_id: TenantId,
        unit_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<SecureAccessMember>> {
        let rows = self
            .executor
            .query_rows_async(
                sql::LIST_SECURE_ACCESS_MEMBERS_FOR_UNIT,
                &[
                    tenant_id.0.to_string(),
                    unit_id.to_string(),
                    page.limit.to_string(),
                    page.offset.to_string(),
                ],
            )
            .await?;
        rows.into_iter()
            .map(|row| decode_secure_access_member(&row))
            .collect()
    }

    async fn upsert_system(&self, _system: &atlas_domain::SystemBoundary) -> StorageResult<()> {
        Err(not_configured())
    }

    async fn get_system(
        &self,
        _system_id: Uuid,
    ) -> StorageResult<Option<atlas_domain::SystemBoundary>> {
        Ok(None)
    }

    async fn upsert_subsystem(&self, _subsystem: &atlas_domain::Subsystem) -> StorageResult<()> {
        Err(not_configured())
    }

    async fn get_subsystem(
        &self,
        _subsystem_id: Uuid,
    ) -> StorageResult<Option<atlas_domain::Subsystem>> {
        Ok(None)
    }

    async fn upsert_service(&self, service: &ServiceEntity) -> StorageResult<()> {
        self.executor
            .exec_async(
                sql::UPSERT_SERVICE,
                &[
                    service.service_id.to_string(),
                    service.tenant_id.0.to_string(),
                    service
                        .business_id
                        .map(|id| id.to_string())
                        .unwrap_or_default(),
                    service
                        .system_id
                        .map(|id| id.to_string())
                        .unwrap_or_default(),
                    service
                        .subsystem_id
                        .map(|id| id.to_string())
                        .unwrap_or_default(),
                    service.name.clone(),
                    service.namespace.clone().unwrap_or_default(),
                    format!("{:?}", service.service_type),
                    format!("{:?}", service.boundary),
                    service.provider.clone().unwrap_or_default(),
                    service.external_ref.clone().unwrap_or_default(),
                    service.created_at.to_rfc3339(),
                    service.updated_at.to_rfc3339(),
                ],
            )
            .await?;
        Ok(())
    }

    async fn get_service(&self, service_id: Uuid) -> StorageResult<Option<ServiceEntity>> {
        let rows = self
            .executor
            .query_rows_async(sql::GET_SERVICE, &[service_id.to_string()])
            .await?;
        Ok(rows
            .into_iter()
            .next()
            .map(|row| decode_service(&row))
            .transpose()?)
    }

    async fn upsert_host(&self, host: &HostInventory) -> StorageResult<()> {
        // 仲裁列是主键（见 `sql::UPSERT_HOST` 的注释）：带不带 machine_id 走同一条语句。
        let sql = sql::UPSERT_HOST;
        self.executor
            .exec_async(
                sql,
                &[
                    host.host_id.to_string(),
                    host.tenant_id.0.to_string(),
                    host.environment_id
                        .map(|id| id.0.to_string())
                        .unwrap_or_default(),
                    host.host_name.clone(),
                    host.machine_id.clone().unwrap_or_default(),
                    host.os_name.clone().unwrap_or_default(),
                    host.os_version.clone().unwrap_or_default(),
                    host.created_at.to_rfc3339(),
                    host.last_inventory_at.to_rfc3339(),
                    host.arch.clone().unwrap_or_default(),
                    host.stale_at
                        .map(|value| value.to_rfc3339())
                        .unwrap_or_default(),
                    host.ingest_scope.clone().unwrap_or_default(),
                    host.miss_count.to_string(),
                    host.cloud_instance_id.clone().unwrap_or_default(),
                    host.cloud_account.clone().unwrap_or_default(),
                    host.hardware_uuid.clone().unwrap_or_default(),
                    host.cloud
                        .as_ref()
                        .and_then(|cloud| serde_json::to_string(cloud).ok())
                        .unwrap_or_default(),
                    host.os_type.clone().unwrap_or_default(),
                ],
            )
            .await?;
        Ok(())
    }

    async fn get_host(&self, host_id: Uuid) -> StorageResult<Option<HostInventory>> {
        let rows = self
            .executor
            .query_rows_async(sql::GET_HOST, &[host_id.to_string()])
            .await?;
        Ok(rows
            .into_iter()
            .next()
            .map(|row| decode_host(&row))
            .transpose()?)
    }

    async fn list_hosts(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<HostInventory>> {
        let rows = self
            .executor
            .query_rows_async(
                sql::LIST_HOSTS,
                &[
                    tenant_id.0.to_string(),
                    page.limit.to_string(),
                    page.offset.to_string(),
                ],
            )
            .await?;
        rows.into_iter().map(|row| decode_host(&row)).collect()
    }

    async fn list_all_hosts(&self, page: Page) -> StorageResult<Vec<HostInventory>> {
        let rows = self
            .executor
            .query_rows_async(
                sql::LIST_ALL_HOSTS,
                &[page.limit.to_string(), page.offset.to_string()],
            )
            .await?;
        rows.into_iter().map(|row| decode_host(&row)).collect()
    }

    async fn upsert_host_agent_identity(&self, identity: &HostAgentIdentity) -> StorageResult<()> {
        self.executor
            .exec_async(
                sql::UPSERT_HOST_AGENT_IDENTITY,
                &[
                    identity.tenant_id.0.to_string(),
                    identity.host_id.to_string(),
                    identity.agent_id.clone(),
                    identity.first_seen_at.to_rfc3339(),
                    identity.last_seen_at.to_rfc3339(),
                ],
            )
            .await?;
        Ok(())
    }

    async fn list_all_host_agent_identities(&self) -> StorageResult<Vec<HostAgentIdentity>> {
        let rows = self
            .executor
            .query_rows_async(sql::LIST_ALL_HOST_AGENT_IDENTITIES, &[])
            .await?;
        rows.into_iter()
            .map(|row| decode_host_agent_identity(&row))
            .collect()
    }

    async fn upsert_network_domain(&self, domain: &NetworkDomain) -> StorageResult<()> {
        self.executor
            .exec_async(
                sql::UPSERT_NETWORK_DOMAIN,
                &[
                    domain.network_domain_id.to_string(),
                    domain.tenant_id.0.to_string(),
                    domain
                        .environment_id
                        .map(|id| id.0.to_string())
                        .unwrap_or_default(),
                    domain.name.clone(),
                    format!("{:?}", domain.kind),
                    domain.description.clone().unwrap_or_default(),
                    domain.created_at.to_rfc3339(),
                    domain.updated_at.to_rfc3339(),
                    domain.external_ref.clone().unwrap_or_default(),
                    domain.cidr.clone().unwrap_or_default(),
                    domain.cloud_account.clone().unwrap_or_default(),
                    domain
                        .stale_at
                        .map(|at| at.to_rfc3339())
                        .unwrap_or_default(),
                    domain.miss_count.to_string(),
                    domain.ingest_scope.clone().unwrap_or_default(),
                    domain.region.clone().unwrap_or_default(),
                    domain.region_name.clone().unwrap_or_default(),
                    domain
                        .tags
                        .as_ref()
                        .and_then(|tags| serde_json::to_string(tags).ok())
                        .unwrap_or_default(),
                ],
            )
            .await?;
        Ok(())
    }

    async fn get_network_segment(
        &self,
        network_segment_id: Uuid,
    ) -> StorageResult<Option<NetworkSegment>> {
        let rows = self
            .executor
            .query_rows_async(sql::GET_NETWORK_SEGMENT, &[network_segment_id.to_string()])
            .await?;
        Ok(rows
            .into_iter()
            .next()
            .map(|row| decode_network_segment(&row))
            .transpose()?)
    }

    async fn list_network_domains(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<NetworkDomain>> {
        let rows = self
            .executor
            .query_rows_async(
                sql::LIST_NETWORK_DOMAINS,
                &[
                    tenant_id.0.to_string(),
                    page.limit.to_string(),
                    page.offset.to_string(),
                ],
            )
            .await?;
        rows.into_iter()
            .map(|row| decode_network_domain(&row))
            .collect()
    }

    async fn get_retirement_owner(
        &self,
        tenant_id: TenantId,
        cloud_account: &str,
    ) -> StorageResult<Option<RetirementOwner>> {
        let rows = self
            .executor
            .query_rows_async(
                sql::GET_RETIREMENT_OWNER,
                &[tenant_id.0.to_string(), cloud_account.to_string()],
            )
            .await?;
        Ok(rows
            .into_iter()
            .next()
            .map(|row| decode_retirement_owner(&row))
            .transpose()?)
    }

    async fn upsert_retirement_owner(&self, owner: &RetirementOwner) -> StorageResult<()> {
        self.executor
            .exec_async(
                sql::UPSERT_RETIREMENT_OWNER,
                &[
                    owner.tenant_id.0.to_string(),
                    owner.cloud_account.clone(),
                    owner.producer.clone(),
                    owner.claimed_at.to_rfc3339(),
                ],
            )
            .await?;
        Ok(())
    }

    async fn upsert_network_segment(&self, segment: &NetworkSegment) -> StorageResult<()> {
        self.executor
            .exec_async(
                sql::UPSERT_NETWORK_SEGMENT,
                &[
                    segment.network_segment_id.to_string(),
                    segment.tenant_id.0.to_string(),
                    segment
                        .network_domain_id
                        .map(|id| id.to_string())
                        .unwrap_or_default(),
                    segment
                        .environment_id
                        .map(|id| id.0.to_string())
                        .unwrap_or_default(),
                    segment.name.clone(),
                    segment.cidr.clone().unwrap_or_default(),
                    segment.gateway_ip.clone().unwrap_or_default(),
                    format!("{:?}", segment.address_family),
                    segment.created_at.to_rfc3339(),
                    segment.updated_at.to_rfc3339(),
                    segment.external_ref.clone().unwrap_or_default(),
                    segment.cloud_account.clone().unwrap_or_default(),
                    segment
                        .stale_at
                        .map(|at| at.to_rfc3339())
                        .unwrap_or_default(),
                    segment.miss_count.to_string(),
                    segment.ingest_scope.clone().unwrap_or_default(),
                    segment.region.clone().unwrap_or_default(),
                    segment.region_name.clone().unwrap_or_default(),
                    segment.zone.clone().unwrap_or_default(),
                    segment.route_table_id.clone().unwrap_or_default(),
                    segment.network_acl_id.clone().unwrap_or_default(),
                    segment
                        .tags
                        .as_ref()
                        .and_then(|tags| serde_json::to_string(tags).ok())
                        .unwrap_or_default(),
                ],
            )
            .await?;
        Ok(())
    }

    async fn list_network_segments(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<NetworkSegment>> {
        let rows = self
            .executor
            .query_rows_async(
                sql::LIST_NETWORK_SEGMENTS,
                &[
                    tenant_id.0.to_string(),
                    page.limit.to_string(),
                    page.offset.to_string(),
                ],
            )
            .await?;
        rows.into_iter()
            .map(|row| decode_network_segment(&row))
            .collect()
    }

    async fn upsert_elastic_ip(&self, ip: &ElasticIp) -> StorageResult<()> {
        let binding = ip.binding.as_ref();
        self.executor
            .exec_async(
                sql::UPSERT_ELASTIC_IP,
                &[
                    ip.elastic_ip_id.to_string(),
                    ip.tenant_id.0.to_string(),
                    ip.environment_id
                        .map(|id| id.0.to_string())
                        .unwrap_or_default(),
                    ip.external_ref.clone(),
                    ip.address.clone(),
                    ip.status.as_str().to_string(),
                    ip.charge_type.clone().unwrap_or_default(),
                    ip.bandwidth_mbps
                        .map(|value| value.to_string())
                        .unwrap_or_default(),
                    ip.cloud_account.clone().unwrap_or_default(),
                    binding
                        .map(|b| b.target_kind.as_str().to_string())
                        .unwrap_or_default(),
                    binding
                        .and_then(|b| b.host_id)
                        .map(|id| id.to_string())
                        .unwrap_or_default(),
                    binding
                        .and_then(|b| b.external_target_ref.clone())
                        .unwrap_or_default(),
                    binding
                        .and_then(|b| b.bound_since)
                        .map(|at| at.to_rfc3339())
                        .unwrap_or_default(),
                    ip.created_at.to_rfc3339(),
                    ip.last_inventory_at.to_rfc3339(),
                    ip.stale_at.map(|at| at.to_rfc3339()).unwrap_or_default(),
                    ip.miss_count.to_string(),
                    ip.ingest_scope.clone().unwrap_or_default(),
                    ip.address_type
                        .map(|value| value.as_str().to_string())
                        .unwrap_or_default(),
                    ip.region.clone().unwrap_or_default(),
                    ip.provider.clone().unwrap_or_default(),
                ],
            )
            .await?;
        Ok(())
    }

    async fn list_elastic_ips(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<ElasticIp>> {
        let rows = self
            .executor
            .query_rows_async(
                sql::LIST_ELASTIC_IPS,
                &[
                    tenant_id.0.to_string(),
                    page.limit.to_string(),
                    page.offset.to_string(),
                ],
            )
            .await?;
        rows.into_iter()
            .map(|row| decode_elastic_ip(&row))
            .collect()
    }

    async fn list_services(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<ServiceEntity>> {
        let rows = self
            .executor
            .query_rows_async(
                sql::LIST_SERVICES,
                &[
                    tenant_id.0.to_string(),
                    page.limit.to_string(),
                    page.offset.to_string(),
                ],
            )
            .await?;
        rows.into_iter().map(|row| decode_service(&row)).collect()
    }

    async fn list_all_elastic_ips(&self, page: Page) -> StorageResult<Vec<ElasticIp>> {
        let rows = self
            .executor
            .query_rows_async(
                sql::LIST_ALL_ELASTIC_IPS,
                &[page.limit.to_string(), page.offset.to_string()],
            )
            .await?;
        rows.into_iter()
            .map(|row| decode_elastic_ip(&row))
            .collect()
    }

    async fn upsert_subject(&self, subject: &Subject) -> StorageResult<()> {
        self.executor
            .exec_async(
                sql::UPSERT_SUBJECT,
                &[
                    subject.subject_id.to_string(),
                    subject.tenant_id.0.to_string(),
                    format!("{:?}", subject.subject_type),
                    subject.display_name.clone(),
                    subject.external_ref.clone().unwrap_or_default(),
                    subject.email.clone().unwrap_or_default(),
                    subject.is_active.to_string(),
                    subject.created_at.to_rfc3339(),
                    subject.updated_at.to_rfc3339(),
                ],
            )
            .await?;
        Ok(())
    }

    async fn get_subject(&self, subject_id: Uuid) -> StorageResult<Option<Subject>> {
        let rows = self
            .executor
            .query_rows_async(sql::GET_SUBJECT, &[subject_id.to_string()])
            .await?;
        Ok(rows
            .into_iter()
            .next()
            .map(|row| decode_subject(&row))
            .transpose()?)
    }

    async fn list_subjects(&self, tenant_id: TenantId, page: Page) -> StorageResult<Vec<Subject>> {
        let rows = self
            .executor
            .query_rows_async(
                "SELECT subject_id, tenant_id, subject_type, display_name, external_ref, email, is_active, created_at, updated_at FROM subject WHERE tenant_id = NULLIF($1, '')::uuid ORDER BY display_name ASC, subject_id ASC LIMIT NULLIF($2, '')::int4 OFFSET NULLIF($3, '')::int4",
                &[
                    tenant_id.0.to_string(),
                    page.limit.to_string(),
                    page.offset.to_string(),
                ],
            )
            .await?;
        rows.into_iter().map(|row| decode_subject(&row)).collect()
    }

    async fn upsert_cluster(&self, _cluster: &atlas_domain::ClusterInventory) -> StorageResult<()> {
        Err(not_configured())
    }

    async fn get_cluster(
        &self,
        _cluster_id: Uuid,
    ) -> StorageResult<Option<atlas_domain::ClusterInventory>> {
        Ok(None)
    }

    async fn upsert_namespace(
        &self,
        _namespace: &atlas_domain::NamespaceInventory,
    ) -> StorageResult<()> {
        Err(not_configured())
    }

    async fn get_namespace(
        &self,
        _namespace_id: Uuid,
    ) -> StorageResult<Option<atlas_domain::NamespaceInventory>> {
        Ok(None)
    }

    async fn upsert_workload(&self, _workload: &atlas_domain::WorkloadEntity) -> StorageResult<()> {
        Err(not_configured())
    }

    async fn get_workload(
        &self,
        _workload_id: Uuid,
    ) -> StorageResult<Option<atlas_domain::WorkloadEntity>> {
        Ok(None)
    }

    async fn upsert_pod(&self, _pod: &atlas_domain::PodInventory) -> StorageResult<()> {
        Err(not_configured())
    }

    async fn get_pod(&self, _pod_id: Uuid) -> StorageResult<Option<atlas_domain::PodInventory>> {
        Ok(None)
    }

    async fn get_network_domain(
        &self,
        network_domain_id: Uuid,
    ) -> StorageResult<Option<NetworkDomain>> {
        let rows = self
            .executor
            .query_rows_async(
                "SELECT network_domain_id, tenant_id, environment_id, name, kind, description, created_at, updated_at, external_ref, cidr, cloud_account, stale_at, miss_count, ingest_scope, region, region_name, tags FROM network_domain WHERE network_domain_id = NULLIF($1, '')::uuid",
                &[network_domain_id.to_string()],
            )
            .await?;
        Ok(rows
            .into_iter()
            .next()
            .map(|row| decode_network_domain(&row))
            .transpose()?)
    }
}
