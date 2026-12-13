use atlas_domain::{
    BusinessMembership, BusinessTargetKind, BusinessUnit, BusinessUnitState, HostAgentIdentity,
    HostInventory, HostNetAssoc, HostRuntimeState, NetworkDomain, NetworkSegment,
    ProcessRuntimeState, ResponsibilityAssignment, RetirementOwner, RuntimeBinding,
    SecureAccessMember, SecureAccessSystem, SecureAccessUnit, ServiceEntity, ServiceInstance,
    Subject, TenantId,
};
use uuid::Uuid;

use crate::{
    CatalogStore, GovernanceStore, IngestStore, Page, RuntimeStore, StorageResult, not_configured,
    operation_failed,
};

use super::{InMemoryTopologyStore, IngestJobEntry};

impl CatalogStore for InMemoryTopologyStore {
    fn upsert_business(&self, _business: &atlas_domain::BusinessDomain) -> StorageResult<()> {
        Err(not_configured())
    }

    fn get_business(
        &self,
        _business_id: Uuid,
    ) -> StorageResult<Option<atlas_domain::BusinessDomain>> {
        Ok(None)
    }

    fn list_businesses(
        &self,
        _tenant_id: TenantId,
        _page: Page,
    ) -> StorageResult<Vec<atlas_domain::BusinessDomain>> {
        Ok(Vec::new())
    }

    fn upsert_business_unit(&self, unit: &BusinessUnit) -> StorageResult<()> {
        // 与 Postgres 的唯一索引对齐：同租户内 (source_system, external_id) 不能重。
        if unit.external_id.is_some() {
            let clash = self.with_state(|state| {
                state.business_units.iter().any(|item| {
                    item.business_unit_id != unit.business_unit_id
                        && item.tenant_id == unit.tenant_id
                        && item.source_system == unit.source_system
                        && item.external_id == unit.external_id
                })
            })?;
            if clash {
                return Err(operation_failed(
                    "conflict: duplicate business unit external_id",
                ));
            }
        }
        // 与 Postgres 的部分唯一索引对齐：同租户内**生效**单元 trim + 小写后不能重名；
        // 退役单元保留原名作为历史记录，不占名字。
        let name_key = unit.name.trim().to_lowercase();
        let name_clash = self.with_state(|state| {
            unit.state == BusinessUnitState::Active
                && state.business_units.iter().any(|item| {
                    item.business_unit_id != unit.business_unit_id
                        && item.tenant_id == unit.tenant_id
                        && item.state == BusinessUnitState::Active
                        && item.name.trim().to_lowercase() == name_key
                })
        })?;
        if name_clash {
            return Err(operation_failed("conflict: duplicate business unit name"));
        }
        self.with_state(|state| {
            if let Some(existing) = state
                .business_units
                .iter_mut()
                .find(|item| item.business_unit_id == unit.business_unit_id)
            {
                *existing = unit.clone();
            } else {
                state.business_units.push(unit.clone());
            }
        })
    }

    fn get_business_unit(&self, business_unit_id: Uuid) -> StorageResult<Option<BusinessUnit>> {
        self.with_state(|state| {
            state
                .business_units
                .iter()
                .find(|item| item.business_unit_id == business_unit_id)
                .cloned()
        })
    }

    fn list_business_units(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<BusinessUnit>> {
        self.with_state(|state| {
            let mut items: Vec<BusinessUnit> = state
                .business_units
                .iter()
                .filter(|item| item.tenant_id == tenant_id)
                .cloned()
                .collect();
            items.sort_by(|left, right| {
                left.name
                    .cmp(&right.name)
                    .then(left.business_unit_id.cmp(&right.business_unit_id))
            });
            items
                .into_iter()
                .skip(page.offset as usize)
                .take(page.limit as usize)
                .collect()
        })
    }

    fn upsert_business_membership(&self, membership: &BusinessMembership) -> StorageResult<()> {
        // 与 Postgres 的两个部分唯一索引对齐：(unit, kind, target) 只能有一条 active，
        // 同一个 target 也只能有一条 active primary。
        let (open_clash, primary_clash) = self.with_state(|state| {
            let mut open_clash = false;
            let mut primary_clash = false;
            for item in &state.business_memberships {
                if item.membership_id == membership.membership_id
                    || item.tenant_id != membership.tenant_id
                    || !item.is_active()
                {
                    continue;
                }
                if item.business_unit_id == membership.business_unit_id
                    && item.target_kind == membership.target_kind
                    && item.target_id == membership.target_id
                {
                    open_clash = true;
                }
                if membership.is_primary
                    && item.is_primary
                    && item.target_kind == membership.target_kind
                    && item.target_id == membership.target_id
                {
                    primary_clash = true;
                }
            }
            (open_clash, primary_clash)
        })?;
        if open_clash {
            return Err(operation_failed("conflict: duplicate active membership"));
        }
        if primary_clash {
            return Err(operation_failed(
                "conflict: target already has another active primary membership",
            ));
        }
        self.with_state(|state| {
            if let Some(existing) = state
                .business_memberships
                .iter_mut()
                .find(|item| item.membership_id == membership.membership_id)
            {
                *existing = membership.clone();
            } else {
                state.business_memberships.push(membership.clone());
            }
        })
    }

    fn get_business_membership(
        &self,
        membership_id: Uuid,
    ) -> StorageResult<Option<BusinessMembership>> {
        self.with_state(|state| {
            state
                .business_memberships
                .iter()
                .find(|item| item.membership_id == membership_id)
                .cloned()
        })
    }

    fn list_business_memberships(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<BusinessMembership>> {
        self.with_state(|state| {
            let mut items: Vec<BusinessMembership> = state
                .business_memberships
                .iter()
                .filter(|item| item.tenant_id == tenant_id && item.is_active())
                .cloned()
                .collect();
            items.sort_by(|left, right| right.updated_at.cmp(&left.updated_at));
            items
                .into_iter()
                .skip(page.offset as usize)
                .take(page.limit as usize)
                .collect()
        })
    }

    fn list_active_business_memberships_for_unit(
        &self,
        tenant_id: TenantId,
        business_unit_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<BusinessMembership>> {
        self.with_state(|state| {
            let mut items: Vec<BusinessMembership> = state
                .business_memberships
                .iter()
                .filter(|item| {
                    item.tenant_id == tenant_id
                        && item.business_unit_id == business_unit_id
                        && item.is_active()
                })
                .cloned()
                .collect();
            items.sort_by(|left, right| {
                right
                    .is_primary
                    .cmp(&left.is_primary)
                    .then(left.target_kind.as_str().cmp(right.target_kind.as_str()))
                    .then(left.target_id.cmp(&right.target_id))
            });
            items
                .into_iter()
                .skip(page.offset as usize)
                .take(page.limit as usize)
                .collect()
        })
    }

    fn list_active_business_memberships_for_target(
        &self,
        tenant_id: TenantId,
        target_kind: BusinessTargetKind,
        target_id: Uuid,
    ) -> StorageResult<Vec<BusinessMembership>> {
        self.with_state(|state| {
            state
                .business_memberships
                .iter()
                .filter(|item| {
                    item.tenant_id == tenant_id
                        && item.target_kind == target_kind
                        && item.target_id == target_id
                        && item.is_active()
                })
                .cloned()
                .collect()
        })
    }

    fn upsert_secure_access_unit(&self, unit: &SecureAccessUnit) -> StorageResult<()> {
        // 与 Postgres 的 "code" 归一唯一索引对齐。
        if unit.code.is_some() {
            let clash = self.with_state(|state| {
                state.secure_access_units.iter().any(|item| {
                    item.unit_id != unit.unit_id
                        && item.tenant_id == unit.tenant_id
                        && item.source_system == unit.source_system
                        && item.code == unit.code
                })
            })?;
            if clash {
                return Err(operation_failed(
                    "conflict: duplicate secure access unit code",
                ));
            }
        }
        // 与 Postgres 的部分唯一索引对齐：同租户内**生效**单元 trim + 小写后不能重名；
        // 退役单元保留原名作为历史记录，不占名字。
        let name_key = unit.name.trim().to_lowercase();
        let name_clash = self.with_state(|state| {
            unit.is_active()
                && state.secure_access_units.iter().any(|item| {
                    item.unit_id != unit.unit_id
                        && item.tenant_id == unit.tenant_id
                        && item.is_active()
                        && item.name.trim().to_lowercase() == name_key
                })
        })?;
        if name_clash {
            return Err(operation_failed(
                "conflict: duplicate secure access unit name",
            ));
        }
        self.with_state(|state| {
            if let Some(existing) = state
                .secure_access_units
                .iter_mut()
                .find(|item| item.unit_id == unit.unit_id)
            {
                *existing = unit.clone();
            } else {
                state.secure_access_units.push(unit.clone());
            }
        })
    }

    fn get_secure_access_unit(&self, unit_id: Uuid) -> StorageResult<Option<SecureAccessUnit>> {
        self.with_state(|state| {
            state
                .secure_access_units
                .iter()
                .find(|item| item.unit_id == unit_id)
                .cloned()
        })
    }

    fn list_secure_access_units(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<SecureAccessUnit>> {
        self.with_state(|state| {
            let mut items: Vec<SecureAccessUnit> = state
                .secure_access_units
                .iter()
                .filter(|item| item.tenant_id == tenant_id)
                .cloned()
                .collect();
            items.sort_by(|left, right| {
                left.name
                    .cmp(&right.name)
                    .then(left.unit_id.cmp(&right.unit_id))
            });
            items
                .into_iter()
                .skip(page.offset as usize)
                .take(page.limit as usize)
                .collect()
        })
    }

    fn upsert_secure_access_system(&self, system: &SecureAccessSystem) -> StorageResult<()> {
        // 与 0028 的部分唯一索引对齐：同租户内**生效**系统名 trim + 小写后不能重名。
        let name_key = system.name.trim().to_lowercase();
        let clash = self.with_state(|state| {
            system.is_active()
                && state.secure_access_systems.iter().any(|item| {
                    item.system_id != system.system_id
                        && item.tenant_id == system.tenant_id
                        && item.is_active()
                        && item.name.trim().to_lowercase() == name_key
                })
        })?;
        if clash {
            return Err(operation_failed(
                "conflict: duplicate secure access system name",
            ));
        }
        self.with_state(|state| {
            if let Some(existing) = state
                .secure_access_systems
                .iter_mut()
                .find(|item| item.system_id == system.system_id)
            {
                *existing = system.clone();
            } else {
                state.secure_access_systems.push(system.clone());
            }
        })
    }

    fn get_secure_access_system(
        &self,
        system_id: Uuid,
    ) -> StorageResult<Option<SecureAccessSystem>> {
        self.with_state(|state| {
            state
                .secure_access_systems
                .iter()
                .find(|item| item.system_id == system_id)
                .cloned()
        })
    }

    fn list_secure_access_systems(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<SecureAccessSystem>> {
        self.with_state(|state| {
            let mut items: Vec<SecureAccessSystem> = state
                .secure_access_systems
                .iter()
                .filter(|item| item.tenant_id == tenant_id)
                .cloned()
                .collect();
            items.sort_by(|left, right| {
                left.name
                    .cmp(&right.name)
                    .then(left.system_id.cmp(&right.system_id))
            });
            items
                .into_iter()
                .skip(page.offset as usize)
                .take(page.limit as usize)
                .collect()
        })
    }

    fn upsert_secure_access_member(&self, member: &SecureAccessMember) -> StorageResult<()> {
        // 与 Postgres 的成员身份唯一索引对齐：同一身份在有效期内只有一行。
        let clash = self.with_state(|state| {
            state.secure_access_members.iter().any(|item| {
                item.member_id != member.member_id
                    && item.tenant_id == member.tenant_id
                    && item.unit_id == member.unit_id
                    && item.target_kind == member.target_kind
                    && item.host_id == member.host_id
                    && item.addr == member.addr
                    && item.iface_name == member.iface_name
                    && item.segment_id == member.segment_id
                    && item.is_open()
            })
        })?;
        if clash {
            return Err(operation_failed(
                "conflict: duplicate active secure access member",
            ));
        }
        self.with_state(|state| {
            if let Some(existing) = state
                .secure_access_members
                .iter_mut()
                .find(|item| item.member_id == member.member_id)
            {
                *existing = member.clone();
            } else {
                state.secure_access_members.push(member.clone());
            }
        })
    }

    fn get_secure_access_member(
        &self,
        member_id: Uuid,
    ) -> StorageResult<Option<SecureAccessMember>> {
        self.with_state(|state| {
            state
                .secure_access_members
                .iter()
                .find(|item| item.member_id == member_id)
                .cloned()
        })
    }

    fn list_secure_access_members_for_unit(
        &self,
        tenant_id: TenantId,
        unit_id: Uuid,
        page: Page,
    ) -> StorageResult<Vec<SecureAccessMember>> {
        self.with_state(|state| {
            let mut items: Vec<SecureAccessMember> = state
                .secure_access_members
                .iter()
                .filter(|item| {
                    item.tenant_id == tenant_id && item.unit_id == unit_id && item.is_open()
                })
                .cloned()
                .collect();
            items.sort_by(|left, right| {
                left.target_kind
                    .as_str()
                    .cmp(right.target_kind.as_str())
                    .then(left.host_id.cmp(&right.host_id))
                    .then(left.addr.cmp(&right.addr))
                    .then(left.iface_name.cmp(&right.iface_name))
                    .then(left.member_id.cmp(&right.member_id))
            });
            items
                .into_iter()
                .skip(page.offset as usize)
                .take(page.limit as usize)
                .collect()
        })
    }

    fn upsert_system(&self, _system: &atlas_domain::SystemBoundary) -> StorageResult<()> {
        Err(not_configured())
    }

    fn get_system(&self, _system_id: Uuid) -> StorageResult<Option<atlas_domain::SystemBoundary>> {
        Ok(None)
    }

    fn upsert_subsystem(&self, _subsystem: &atlas_domain::Subsystem) -> StorageResult<()> {
        Err(not_configured())
    }

    fn get_subsystem(&self, _subsystem_id: Uuid) -> StorageResult<Option<atlas_domain::Subsystem>> {
        Ok(None)
    }

    fn upsert_service(&self, service: &atlas_domain::ServiceEntity) -> StorageResult<()> {
        self.with_state(|state| {
            if let Some(existing) = state
                .services
                .iter_mut()
                .find(|item| item.service_id == service.service_id)
            {
                *existing = service.clone();
            } else {
                state.services.push(service.clone());
            }
        })
    }

    fn get_service(&self, service_id: Uuid) -> StorageResult<Option<atlas_domain::ServiceEntity>> {
        self.with_state(|state| {
            state
                .services
                .iter()
                .find(|item| item.service_id == service_id)
                .cloned()
        })
    }

    fn list_services(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<atlas_domain::ServiceEntity>> {
        self.with_state(|state| {
            let start = page.offset as usize;
            state
                .services
                .iter()
                .filter(|item| item.tenant_id == tenant_id)
                .skip(start)
                .take(page.limit as usize)
                .cloned()
                .collect()
        })
    }

    fn upsert_cluster(&self, _cluster: &atlas_domain::ClusterInventory) -> StorageResult<()> {
        Err(not_configured())
    }

    fn get_cluster(
        &self,
        _cluster_id: Uuid,
    ) -> StorageResult<Option<atlas_domain::ClusterInventory>> {
        Ok(None)
    }

    fn upsert_namespace(&self, _namespace: &atlas_domain::NamespaceInventory) -> StorageResult<()> {
        Err(not_configured())
    }

    fn get_namespace(
        &self,
        _namespace_id: Uuid,
    ) -> StorageResult<Option<atlas_domain::NamespaceInventory>> {
        Ok(None)
    }

    fn upsert_workload(&self, _workload: &atlas_domain::WorkloadEntity) -> StorageResult<()> {
        Err(not_configured())
    }

    fn get_workload(
        &self,
        _workload_id: Uuid,
    ) -> StorageResult<Option<atlas_domain::WorkloadEntity>> {
        Ok(None)
    }

    fn upsert_pod(&self, _pod: &atlas_domain::PodInventory) -> StorageResult<()> {
        Err(not_configured())
    }

    fn get_pod(&self, _pod_id: Uuid) -> StorageResult<Option<atlas_domain::PodInventory>> {
        Ok(None)
    }

    fn upsert_host(&self, host: &HostInventory) -> StorageResult<()> {
        self.with_state(|state| {
            if let Some(existing) = state
                .hosts
                .iter_mut()
                .find(|item| item.host_id == host.host_id)
            {
                // 对齐 SQL 的 `GREATEST`：最后盘点时间只能往前走，
                // 否则乱序快照 / 补发历史会让它倒流。
                let mut next = host.clone();
                next.last_inventory_at = next.last_inventory_at.max(existing.last_inventory_at);
                *existing = next;
            } else {
                state.hosts.push(host.clone());
            }
        })
    }

    fn get_host(&self, host_id: Uuid) -> StorageResult<Option<HostInventory>> {
        self.with_state(|state| {
            state
                .hosts
                .iter()
                .find(|item| item.host_id == host_id)
                .cloned()
        })
    }

    fn list_hosts(&self, tenant_id: TenantId, page: Page) -> StorageResult<Vec<HostInventory>> {
        self.with_state(|state| {
            let start = page.offset as usize;
            state
                .hosts
                .iter()
                .filter(|item| item.tenant_id == tenant_id)
                .skip(start)
                .take(page.limit as usize)
                .cloned()
                .collect()
        })
    }

    fn list_all_hosts(&self, page: Page) -> StorageResult<Vec<HostInventory>> {
        self.with_state(|state| {
            let start = page.offset as usize;
            let mut hosts = state.hosts.clone();
            hosts.sort_by(|left, right| {
                left.host_name
                    .cmp(&right.host_name)
                    .then(left.host_id.cmp(&right.host_id))
            });
            hosts
                .into_iter()
                .skip(start)
                .take(page.limit as usize)
                .collect()
        })
    }

    fn upsert_host_agent_identity(&self, identity: &HostAgentIdentity) -> StorageResult<()> {
        self.with_state(|state| {
            if let Some(existing) = state.host_agent_identities.iter_mut().find(|item| {
                item.tenant_id == identity.tenant_id
                    && item.host_id == identity.host_id
                    && item.agent_id == identity.agent_id
            }) {
                existing.first_seen_at = existing.first_seen_at.min(identity.first_seen_at);
                existing.last_seen_at = existing.last_seen_at.max(identity.last_seen_at);
            } else {
                state.host_agent_identities.push(identity.clone());
            }
        })
    }

    fn list_all_host_agent_identities(&self) -> StorageResult<Vec<HostAgentIdentity>> {
        self.with_state(|state| {
            let mut items = state.host_agent_identities.clone();
            items.sort_by(|left, right| {
                right
                    .last_seen_at
                    .cmp(&left.last_seen_at)
                    .then(left.agent_id.cmp(&right.agent_id))
            });
            items
        })
    }

    fn upsert_network_domain(&self, domain: &NetworkDomain) -> StorageResult<()> {
        self.with_state(|state| {
            if let Some(existing) = state
                .network_domains
                .iter_mut()
                .find(|item| item.network_domain_id == domain.network_domain_id)
            {
                *existing = domain.clone();
            } else {
                state.network_domains.push(domain.clone());
            }
        })
    }

    fn get_network_domain(&self, network_domain_id: Uuid) -> StorageResult<Option<NetworkDomain>> {
        self.with_state(|state| {
            state
                .network_domains
                .iter()
                .find(|item| item.network_domain_id == network_domain_id)
                .cloned()
        })
    }

    fn list_network_domains(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<NetworkDomain>> {
        self.with_state(|state| {
            let start = page.offset as usize;
            state
                .network_domains
                .iter()
                .filter(|item| item.tenant_id == tenant_id)
                .skip(start)
                .take(page.limit as usize)
                .cloned()
                .collect()
        })
    }

    fn get_retirement_owner(
        &self,
        tenant_id: TenantId,
        cloud_account: &str,
    ) -> StorageResult<Option<RetirementOwner>> {
        self.with_state(|state| {
            state
                .retirement_owners
                .iter()
                .find(|owner| owner.tenant_id == tenant_id && owner.cloud_account == cloud_account)
                .cloned()
        })
    }

    fn upsert_retirement_owner(&self, owner: &RetirementOwner) -> StorageResult<()> {
        self.with_state(|state| {
            if let Some(existing) = state.retirement_owners.iter_mut().find(|item| {
                item.tenant_id == owner.tenant_id && item.cloud_account == owner.cloud_account
            }) {
                *existing = owner.clone();
            } else {
                state.retirement_owners.push(owner.clone());
            }
        })
    }

    fn upsert_network_segment(&self, segment: &NetworkSegment) -> StorageResult<()> {
        self.with_state(|state| {
            if let Some(existing) = state
                .network_segments
                .iter_mut()
                .find(|item| item.network_segment_id == segment.network_segment_id)
            {
                *existing = segment.clone();
            } else {
                state.network_segments.push(segment.clone());
            }
        })
    }

    fn get_network_segment(
        &self,
        network_segment_id: Uuid,
    ) -> StorageResult<Option<NetworkSegment>> {
        self.with_state(|state| {
            state
                .network_segments
                .iter()
                .find(|item| item.network_segment_id == network_segment_id)
                .cloned()
        })
    }

    fn list_network_segments(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<NetworkSegment>> {
        self.with_state(|state| {
            let start = page.offset as usize;
            state
                .network_segments
                .iter()
                .filter(|item| item.tenant_id == tenant_id)
                .skip(start)
                .take(page.limit as usize)
                .cloned()
                .collect()
        })
    }

    fn upsert_elastic_ip(&self, ip: &atlas_domain::ElasticIp) -> StorageResult<()> {
        self.with_state(|state| {
            if let Some(existing) = state
                .elastic_ips
                .iter_mut()
                .find(|item| item.elastic_ip_id == ip.elastic_ip_id)
            {
                // 与 SQL 同口径：最后盘点时间单调。
                let mut next = ip.clone();
                next.last_inventory_at = next.last_inventory_at.max(existing.last_inventory_at);
                *existing = next;
            } else {
                state.elastic_ips.push(ip.clone());
            }
        })
    }

    fn list_elastic_ips(
        &self,
        tenant_id: TenantId,
        page: Page,
    ) -> StorageResult<Vec<atlas_domain::ElasticIp>> {
        self.with_state(|state| {
            let mut items: Vec<atlas_domain::ElasticIp> = state
                .elastic_ips
                .iter()
                .filter(|item| item.tenant_id == tenant_id)
                .cloned()
                .collect();
            items.sort_by(|left, right| {
                left.address
                    .cmp(&right.address)
                    .then(left.elastic_ip_id.cmp(&right.elastic_ip_id))
            });
            items
                .into_iter()
                .skip(page.offset as usize)
                .take(page.limit as usize)
                .collect()
        })
    }

    fn list_all_elastic_ips(&self, page: Page) -> StorageResult<Vec<atlas_domain::ElasticIp>> {
        self.with_state(|state| {
            let mut items: Vec<atlas_domain::ElasticIp> = state.elastic_ips.clone();
            items.sort_by(|left, right| {
                left.address
                    .cmp(&right.address)
                    .then(left.elastic_ip_id.cmp(&right.elastic_ip_id))
            });
            items
                .into_iter()
                .skip(page.offset as usize)
                .take(page.limit as usize)
                .collect()
        })
    }

    fn upsert_subject(&self, subject: &Subject) -> StorageResult<()> {
        self.with_state(|state| {
            if let Some(existing) = state
                .subjects
                .iter_mut()
                .find(|item| item.subject_id == subject.subject_id)
            {
                *existing = subject.clone();
            } else {
                state.subjects.push(subject.clone());
            }
        })
    }

    fn get_subject(&self, subject_id: Uuid) -> StorageResult<Option<Subject>> {
        self.with_state(|state| {
            state
                .subjects
                .iter()
                .find(|item| item.subject_id == subject_id)
                .cloned()
        })
    }

    fn list_subjects(&self, tenant_id: TenantId, page: Page) -> StorageResult<Vec<Subject>> {
        self.with_state(|state| {
            let start = page.offset as usize;
            state
                .subjects
                .iter()
                .filter(|item| item.tenant_id == tenant_id)
                .skip(start)
                .take(page.limit as usize)
                .cloned()
                .collect()
        })
    }
}
