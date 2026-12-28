//! 第一梯队网络对象的物化、关系解析、PublicAddress 派生与退役。

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;

use atlas_domain::{
    AddressFamily, CloudNetwork, CloudNetworkAttachment, CloudNetworkAttachmentCandidate,
    CloudNetworkCandidate, HostCandidate, HostNetAssoc, IngestEnvelope, LoadBalancer,
    LoadBalancerCandidate, NatGateway, NatGatewayCandidate, NetworkAcl, NetworkAclAssociation,
    NetworkAclCandidate, NetworkInterface, NetworkInterfaceCandidate, NetworkLayer, NetworkSegment,
    PublicAddress, PublicAddressBinding, PublicAddressCandidate, PublicAddressKind,
    PublicAddressStatus, ResourceType, RulesState, SecurityGroup, SecurityGroupBinding,
    SecurityGroupCandidate, TenantId, ValidityWindow, VpcPeering, VpcPeeringCandidate,
};
use atlas_storage::{
    AsyncCatalogStore, AsyncCloudNetworkStore, AsyncRuntimeStore, CatalogStore, CloudNetworkStore,
    CloudTable, NetworkInterfaceIpRow, RuntimeStore, StorageResult, operation_failed,
};
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use serde::de::DeserializeOwned;
use uuid::Uuid;

use crate::pipeline::InMemoryCatalog;

use super::stable_uuid;

/// 物化层最小存储接口：sync/async 两条路径共用同一份逻辑。
#[allow(async_fn_in_trait)]
pub(crate) trait CloudIo {
    async fn upsert_doc(
        &self,
        table: CloudTable,
        id: Uuid,
        tenant_id: TenantId,
        data: String,
        created_at: DateTime<Utc>,
        updated_at: DateTime<Utc>,
    ) -> StorageResult<()>;

    async fn list_docs(&self, table: CloudTable, tenant_id: TenantId)
    -> StorageResult<Vec<String>>;

    async fn upsert_host_net_assoc(&self, assoc: HostNetAssoc) -> StorageResult<()>;

    async fn upsert_network_segment(&self, segment: NetworkSegment) -> StorageResult<()>;

    async fn replace_network_interface_ips(
        &self,
        tenant_id: TenantId,
        network_interface_id: Uuid,
        rows: &[NetworkInterfaceIpRow],
    ) -> StorageResult<()>;
}

pub(crate) struct SyncCloudIo<'a, S>(pub(crate) &'a S);

impl<S> CloudIo for SyncCloudIo<'_, S>
where
    S: CloudNetworkStore + RuntimeStore + CatalogStore,
{
    async fn upsert_doc(
        &self,
        table: CloudTable,
        id: Uuid,
        tenant_id: TenantId,
        data: String,
        created_at: DateTime<Utc>,
        updated_at: DateTime<Utc>,
    ) -> StorageResult<()> {
        self.0
            .upsert_cloud_document(table, id, tenant_id, &data, created_at, updated_at)
    }

    async fn list_docs(
        &self,
        table: CloudTable,
        tenant_id: TenantId,
    ) -> StorageResult<Vec<String>> {
        self.0.list_cloud_documents(table, tenant_id)
    }

    async fn upsert_host_net_assoc(&self, assoc: HostNetAssoc) -> StorageResult<()> {
        self.0.upsert_host_net_assoc(&assoc)
    }

    async fn upsert_network_segment(&self, segment: NetworkSegment) -> StorageResult<()> {
        self.0.upsert_network_segment(&segment)
    }

    async fn replace_network_interface_ips(
        &self,
        tenant_id: TenantId,
        network_interface_id: Uuid,
        rows: &[NetworkInterfaceIpRow],
    ) -> StorageResult<()> {
        self.0
            .replace_network_interface_ips(tenant_id, network_interface_id, rows)
    }
}

pub(crate) struct AsyncCloudIo<'a, S>(pub(crate) &'a S);

impl<S> CloudIo for AsyncCloudIo<'_, S>
where
    S: AsyncCloudNetworkStore + AsyncRuntimeStore + AsyncCatalogStore + Sync,
{
    async fn upsert_doc(
        &self,
        table: CloudTable,
        id: Uuid,
        tenant_id: TenantId,
        data: String,
        created_at: DateTime<Utc>,
        updated_at: DateTime<Utc>,
    ) -> StorageResult<()> {
        self.0
            .upsert_cloud_document(table, id, tenant_id, &data, created_at, updated_at)
            .await
    }

    async fn list_docs(
        &self,
        table: CloudTable,
        tenant_id: TenantId,
    ) -> StorageResult<Vec<String>> {
        self.0.list_cloud_documents(table, tenant_id).await
    }

    async fn upsert_host_net_assoc(&self, assoc: HostNetAssoc) -> StorageResult<()> {
        AsyncRuntimeStore::upsert_host_net_assoc(self.0, &assoc).await
    }

    async fn upsert_network_segment(&self, segment: NetworkSegment) -> StorageResult<()> {
        AsyncCatalogStore::upsert_network_segment(self.0, &segment).await
    }

    async fn replace_network_interface_ips(
        &self,
        tenant_id: TenantId,
        network_interface_id: Uuid,
        rows: &[NetworkInterfaceIpRow],
    ) -> StorageResult<()> {
        AsyncCloudNetworkStore::replace_network_interface_ips(
            self.0,
            tenant_id,
            network_interface_id,
            rows,
        )
        .await
    }
}

/// 同步路径驱动一个「所有 IO future 都立即就绪」的异步物化函数。
pub(crate) fn block_on_ready<F: Future>(future: F) -> F::Output {
    use std::task::{Context, Poll, Waker};
    let mut future = std::pin::pin!(future);
    let mut cx = Context::from_waker(Waker::noop());
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(value) => return value,
            Poll::Pending => panic!("sync cloud materialization future must be immediately ready"),
        }
    }
}

fn serialize_doc<T: Serialize>(value: &T) -> StorageResult<String> {
    serde_json::to_string(value).map_err(|err| operation_failed(format!("serialize: {err}")))
}

fn deserialize_docs<T: DeserializeOwned>(raw: Vec<String>) -> StorageResult<Vec<T>> {
    raw.into_iter()
        .map(|text| {
            serde_json::from_str(&text)
                .map_err(|err| operation_failed(format!("decode cloud doc: {err}")))
        })
        .collect()
}

async fn load_docs<T: DeserializeOwned, Io: CloudIo>(
    io: &Io,
    table: CloudTable,
    tenant_id: TenantId,
) -> StorageResult<Vec<T>> {
    let raw = io.list_docs(table, tenant_id).await?;
    deserialize_docs(raw)
}

async fn save_doc<T: Serialize, Io: CloudIo>(
    io: &Io,
    table: CloudTable,
    id: Uuid,
    tenant_id: TenantId,
    value: &T,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
) -> StorageResult<()> {
    let data = serialize_doc(value)?;
    io.upsert_doc(table, id, tenant_id, data, created_at, updated_at)
        .await
}

/// 关系行 ID：首次出现用确定性 ID；业务键关闭后重现时必须生成新 ID，
/// 避免 Postgres/Memory upsert 覆盖已封口的历史窗口（设计 §5.4.2 规则 8）。
fn relation_row_id(
    kind: &str,
    tenant_id: TenantId,
    business_key: &str,
    existing_ids: &BTreeSet<Uuid>,
    now: DateTime<Utc>,
) -> Uuid {
    let base = stable_uuid(kind, &format!("{}:{business_key}", tenant_id.0));
    if !existing_ids.contains(&base) {
        return base;
    }
    let seed = format!(
        "{}:{}:{}",
        tenant_id.0,
        business_key,
        now.timestamp_nanos_opt().unwrap_or_default()
    );
    let mut candidate = stable_uuid(kind, &seed);
    let mut counter = 0u32;
    while existing_ids.contains(&candidate) {
        counter += 1;
        candidate = stable_uuid(kind, &format!("{seed}:{counter}"));
    }
    candidate
}

fn name_or_ref(name: Option<&str>, external_ref: &str) -> String {
    match name.map(str::trim).filter(|value| !value.is_empty()) {
        Some(name) => name.to_string(),
        None => external_ref.to_string(),
    }
}

fn find_domain_id(catalog: &InMemoryCatalog, external_ref: Option<&str>) -> Option<Uuid> {
    let external_ref = external_ref?.trim();
    if external_ref.is_empty() {
        return None;
    }
    catalog
        .network_domains
        .iter()
        .find(|domain| domain.external_ref.as_deref() == Some(external_ref))
        .map(|domain| domain.network_domain_id)
}

fn account_matches(domain_account: Option<&str>, account: Option<&str>) -> bool {
    match (domain_account, account) {
        (Some(have), Some(want)) => have == want || have.ends_with(&format!(":{want}")),
        (_, None) => true,
        (None, Some(_)) => false,
    }
}

/// 按云侧 VPC ID + 账号/地域解析域；跨账号同 VPC ID 不误合并（§5.4）。
fn find_domain_for_endpoint(
    catalog: &InMemoryCatalog,
    external_ref: Option<&str>,
    account: Option<&str>,
    region: Option<&str>,
) -> Option<Uuid> {
    let external_ref = external_ref?.trim();
    if external_ref.is_empty() {
        return None;
    }
    let candidates: Vec<_> = catalog
        .network_domains
        .iter()
        .filter(|domain| domain.external_ref.as_deref() == Some(external_ref))
        .collect();
    if candidates.is_empty() {
        return None;
    }
    candidates
        .iter()
        .find(|domain| {
            account_matches(domain.cloud_account.as_deref(), account)
                && region.is_none_or(|region| domain.region.as_deref() == Some(region))
        })
        .or_else(|| {
            candidates
                .iter()
                .find(|domain| account_matches(domain.cloud_account.as_deref(), account))
        })
        .or_else(|| {
            region.and_then(|region| {
                candidates
                    .iter()
                    .find(|domain| domain.region.as_deref() == Some(region))
            })
        })
        .map(|domain| domain.network_domain_id)
        .or_else(|| candidates.first().map(|domain| domain.network_domain_id))
}

fn find_segment(
    catalog: &InMemoryCatalog,
    external_ref: Option<&str>,
    account: Option<&str>,
    region: Option<&str>,
) -> Option<(Uuid, Uuid)> {
    let external_ref = external_ref?.trim();
    if external_ref.is_empty() {
        return None;
    }
    let candidates: Vec<_> = catalog
        .network_segments
        .iter()
        .filter(|segment| {
            segment.external_ref.as_deref() == Some(external_ref)
                && segment.network_domain_id.is_some()
        })
        .collect();
    let picked = candidates
        .iter()
        .copied()
        .find(|segment| {
            account_matches(segment.cloud_account.as_deref(), account)
                && region.is_none_or(|region| segment.region.as_deref() == Some(region))
        })
        .or_else(|| {
            candidates
                .iter()
                .copied()
                .find(|segment| account_matches(segment.cloud_account.as_deref(), account))
        })
        .or_else(|| {
            region.and_then(|region| {
                candidates
                    .iter()
                    .copied()
                    .find(|segment| segment.region.as_deref() == Some(region))
            })
        })
        .or_else(|| candidates.first().copied())?;
    picked
        .network_domain_id
        .map(|domain_id| (picked.network_segment_id, domain_id))
}

fn find_host_id(
    catalog: &InMemoryCatalog,
    instance_external_ref: Option<&str>,
    cloud_account: Option<&str>,
) -> Option<Uuid> {
    let instance_ref = instance_external_ref?.trim();
    if instance_ref.is_empty() {
        return None;
    }
    catalog
        .hosts
        .iter()
        .find(|host| {
            let same_instance = host.cloud_instance_id.as_deref() == Some(instance_ref);
            let same_account = match (cloud_account, host.cloud_account.as_deref()) {
                (Some(want), Some(have)) => want == have,
                _ => true,
            };
            same_instance && same_account
        })
        .map(|host| host.host_id)
}

// ---------------------------------------------------------------------------
// 对象物化
// ---------------------------------------------------------------------------

fn network_interface_ip_rows(
    tenant_id: TenantId,
    network_interface_id: Uuid,
    candidate: &NetworkInterfaceCandidate,
) -> Vec<NetworkInterfaceIpRow> {
    let mut rows: Vec<NetworkInterfaceIpRow> = Vec::new();
    for ip in candidate.private_ips.iter().flatten() {
        let address = ip.address.trim();
        if address.is_empty() || rows.iter().any(|row| row.address == address) {
            continue;
        }
        let public_ip_address = ip
            .public_ip_address
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToString::to_string);
        let public_address_external_ref = ip
            .public_address_external_ref
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToString::to_string);
        rows.push(NetworkInterfaceIpRow {
            network_interface_id,
            tenant_id,
            address: address.to_string(),
            family: "ipv4".to_string(),
            is_primary: ip.is_primary,
            public_ip_address,
            public_address_external_ref,
        });
    }
    for address in candidate.ipv6_addresses.iter().flatten() {
        let address = address.trim();
        if address.is_empty() || rows.iter().any(|row| row.address == address) {
            continue;
        }
        rows.push(NetworkInterfaceIpRow {
            network_interface_id,
            tenant_id,
            address: address.to_string(),
            family: "ipv6".to_string(),
            is_primary: None,
            public_ip_address: None,
            public_address_external_ref: None,
        });
    }
    rows
}

async fn materialize_network_interfaces<Io: CloudIo>(
    io: &Io,
    catalog: &mut InMemoryCatalog,
    tenant_id: TenantId,
    candidates: &[NetworkInterfaceCandidate],
    scope: &str,
    now: DateTime<Utc>,
    eni_complete: bool,
    account: Option<&str>,
) -> StorageResult<BTreeSet<Uuid>> {
    let existing: Vec<NetworkInterface> =
        load_docs(io, CloudTable::NetworkInterface, tenant_id).await?;
    let existing_by_id: BTreeMap<Uuid, NetworkInterface> = existing
        .into_iter()
        .map(|item| (item.network_interface_id, item))
        .collect();

    let mut seen = BTreeSet::new();
    let mut assoc_keep: BTreeSet<Uuid> = BTreeSet::new();

    for candidate in candidates {
        let Some(external_ref) = candidate.external_ref.as_deref() else {
            continue;
        };
        let id = stable_uuid(
            "network_interface",
            &format!("{}:{external_ref}", tenant_id.0),
        );
        let previous = existing_by_id.get(&id);
        let resolved_domain = find_domain_for_endpoint(
            catalog,
            candidate.vpc_external_ref.as_deref(),
            candidate.cloud_account.as_deref(),
            candidate.region.as_deref(),
        );
        let resolved_segment = find_segment(
            catalog,
            candidate.subnet_external_ref.as_deref(),
            candidate.cloud_account.as_deref(),
            candidate.region.as_deref(),
        )
        .map(|(id, _)| id);
        let resolved_host = find_host_id(
            catalog,
            candidate.attached_instance_external_ref.as_deref(),
            candidate.cloud_account.as_deref(),
        );

        let eni = NetworkInterface {
            network_interface_id: id,
            tenant_id,
            environment_id: candidate.environment_id,
            cloud_account: candidate.cloud_account.clone(),
            external_ref: external_ref.to_string(),
            name: name_or_ref(candidate.name.as_deref(), external_ref),
            vpc_external_ref: candidate.vpc_external_ref.clone(),
            network_domain_id: resolved_domain,
            subnet_external_ref: candidate.subnet_external_ref.clone(),
            network_segment_id: resolved_segment,
            attached_instance_external_ref: candidate.attached_instance_external_ref.clone(),
            attached_host_id: resolved_host,
            mac_address: candidate.mac_address.clone(),
            is_primary: candidate.is_primary,
            status: candidate.status.clone(),
            network_state: candidate.network_state.clone(),
            region: candidate.region.clone(),
            region_name: candidate.region_name.clone(),
            zone: candidate.zone.clone(),
            attachment_business: candidate.attachment_business.clone(),
            device_index: candidate.device_index,
            attached_at: candidate.attached_at,
            description: candidate.description.clone(),
            created_time: candidate.created_time,
            tags: candidate.tags.clone(),
            private_ips: candidate.private_ips.clone(),
            ipv6_addresses: candidate.ipv6_addresses.clone(),
            security_group_external_refs: candidate.security_group_external_refs.clone(),
            rules_state: candidate.rules_state.clone(),
            source_system: Some("wist-harvest".to_string()),
            source_tier: Some("t0".to_string()),
            created_at: previous.map(|item| item.created_at).unwrap_or(now),
            updated_at: now,
            last_inventory_at: now,
            stale_at: None,
            miss_count: 0,
            ingest_scope: Some(scope.to_string()),
        };
        save_doc(
            io,
            CloudTable::NetworkInterface,
            id,
            tenant_id,
            &eni,
            eni.created_at,
            eni.updated_at,
        )
        .await?;
        io.replace_network_interface_ips(
            tenant_id,
            id,
            &network_interface_ip_rows(tenant_id, id, candidate),
        )
        .await?;
        seen.insert(id);

        // ENI ↔ HostNetAssoc：HostNetAssoc 仍是主机接入关系的唯一权威。
        if let (Some(host_id), Some(segment_id)) = (resolved_host, resolved_segment) {
            let mut addresses: Vec<String> = candidate
                .private_ips
                .iter()
                .flatten()
                .map(|ip| ip.address.trim().to_string())
                .filter(|address| !address.is_empty())
                .collect();
            for address in candidate.ipv6_addresses.iter().flatten() {
                let address = address.trim();
                if !address.is_empty() && !addresses.iter().any(|item| item == address) {
                    addresses.push(address.to_string());
                }
            }
            for ip_addr in addresses {
                // 同 host+ip 已在其他网段有敞开关联：
                // - 已有 ENI 关联：多 ENI 冲突，记日志并保留已有开放关联，不新建；
                // - 主机摘要兜底：以 ENI 显式 subnet 为准，封口旧段关联后重建。
                let open_same_endpoint = catalog
                    .host_net_assocs
                    .iter()
                    .find(|assoc| {
                        assoc.validity.valid_to.is_none()
                            && assoc.host_id == host_id
                            && assoc.ip_addr == ip_addr
                    })
                    .cloned();
                if let Some(existing) = open_same_endpoint.as_ref()
                    && existing.network_segment_id != segment_id
                {
                    if existing.network_interface_id().is_some() {
                        eprintln!(
                            "warn: host {host_id} ip {ip_addr} 同时被 ENI {external_ref} 与已有 ENI {:?} 指向不同网段（{} != {}），保留已有开放关联",
                            existing.network_interface_external_ref,
                            existing.network_segment_id,
                            segment_id
                        );
                        continue;
                    }
                    let mut closed = existing.clone();
                    let close_at = if closed.validity.valid_from >= now {
                        closed.validity.valid_from + Duration::microseconds(1)
                    } else {
                        now
                    };
                    closed.validity.valid_to = Some(close_at);
                    closed.updated_at = now;
                    io.upsert_host_net_assoc(closed.clone()).await?;
                    if let Some(item) = catalog
                        .host_net_assocs
                        .iter_mut()
                        .find(|item| item.assoc_id == closed.assoc_id)
                    {
                        *item = closed;
                    }
                }
                let assoc_id =
                    crate::pipeline::host_net_assoc_id(catalog, host_id, segment_id, &ip_addr, now);
                let existing_assoc = catalog
                    .host_net_assocs
                    .iter()
                    .find(|assoc| assoc.assoc_id == assoc_id)
                    .cloned();
                let (valid_from, iface_name, created_at) = match existing_assoc {
                    Some(ref assoc) => (
                        assoc.validity.valid_from,
                        assoc.iface_name.clone(),
                        assoc.created_at,
                    ),
                    None => (now, None, now),
                };
                let assoc = HostNetAssoc {
                    assoc_id,
                    tenant_id,
                    host_id,
                    network_segment_id: segment_id,
                    ip_addr,
                    iface_name,
                    layer: NetworkLayer::Physical,
                    network_interface_id: Some(id),
                    network_interface_external_ref: Some(external_ref.to_string()),
                    validity: ValidityWindow {
                        valid_from,
                        valid_to: None,
                    },
                    created_at,
                    updated_at: now,
                };
                io.upsert_host_net_assoc(assoc.clone()).await?;
                if let Some(existing) = catalog
                    .host_net_assocs
                    .iter_mut()
                    .find(|item| item.assoc_id == assoc.assoc_id)
                {
                    *existing = assoc;
                } else {
                    catalog.host_net_assocs.push(assoc);
                }
                assoc_keep.insert(assoc_id);
            }
        }
    }

    // ENI 关联封口：仅当 NETWORK_INTERFACE 本帧 complete 时才允许因未见而封口。
    if eni_complete {
        let to_close: Vec<HostNetAssoc> = catalog
            .host_net_assocs
            .iter()
            .filter(|assoc| {
                assoc.network_interface_id().is_some()
                    && assoc.validity.valid_to.is_none()
                    && !assoc_keep.contains(&assoc.assoc_id)
                    && assoc.validity.valid_from < now
                    && account.is_some_and(|account| {
                        catalog.hosts.iter().any(|host| {
                            host.host_id == assoc.host_id
                                && host.cloud_account.as_deref() == Some(account)
                        })
                    })
            })
            .cloned()
            .collect();
        for mut assoc in to_close {
            assoc.validity.valid_to = Some(now);
            assoc.updated_at = now;
            io.upsert_host_net_assoc(assoc.clone()).await?;
            if let Some(existing) = catalog
                .host_net_assocs
                .iter_mut()
                .find(|item| item.assoc_id == assoc.assoc_id)
            {
                *existing = assoc;
            }
        }
    }

    Ok(seen)
}

async fn materialize_vpc_peerings<Io: CloudIo>(
    io: &Io,
    catalog: &InMemoryCatalog,
    tenant_id: TenantId,
    candidates: &[VpcPeeringCandidate],
    scope: &str,
    now: DateTime<Utc>,
) -> StorageResult<BTreeSet<Uuid>> {
    let existing: Vec<VpcPeering> = load_docs(io, CloudTable::VpcPeering, tenant_id).await?;
    let existing_by_id: BTreeMap<Uuid, VpcPeering> = existing
        .into_iter()
        .map(|item| (item.vpc_peering_id, item))
        .collect();
    let mut seen = BTreeSet::new();
    for candidate in candidates {
        let Some(external_ref) = candidate.external_ref.as_deref() else {
            continue;
        };
        let id = stable_uuid("vpc_peering", &format!("{}:{external_ref}", tenant_id.0));
        let previous = existing_by_id.get(&id);
        // 跨账号对等连接：两端信息按 (account, region, vpc) 确定性排序（§3.4 / §5.4），
        // 两边分别上报同一连接时不会因上报方向不同而翻转对象语义。
        let mut vpc_external_ref = candidate.vpc_external_ref.clone();
        let mut vpc_account_external_id = candidate.vpc_account_external_id.clone();
        let mut vpc_region = candidate.vpc_region.clone();
        let mut peer_vpc_external_ref = candidate.peer_vpc_external_ref.clone();
        let mut peer_account_external_id = candidate.peer_account_external_id.clone();
        let mut peer_region = candidate.peer_region.clone();
        if vpc_external_ref.is_some() && peer_vpc_external_ref.is_some() {
            let local_key = (
                vpc_account_external_id.clone().unwrap_or_default(),
                vpc_region.clone().unwrap_or_default(),
                vpc_external_ref.clone().unwrap_or_default(),
            );
            let peer_key = (
                peer_account_external_id.clone().unwrap_or_default(),
                peer_region.clone().unwrap_or_default(),
                peer_vpc_external_ref.clone().unwrap_or_default(),
            );
            if peer_key < local_key {
                std::mem::swap(&mut vpc_external_ref, &mut peer_vpc_external_ref);
                std::mem::swap(&mut vpc_account_external_id, &mut peer_account_external_id);
                std::mem::swap(&mut vpc_region, &mut peer_region);
            }
        }
        let local_domain_id = find_domain_for_endpoint(
            catalog,
            vpc_external_ref.as_deref(),
            vpc_account_external_id.as_deref(),
            vpc_region.as_deref(),
        );
        let peer_domain_id = find_domain_for_endpoint(
            catalog,
            peer_vpc_external_ref.as_deref(),
            peer_account_external_id.as_deref(),
            peer_region.as_deref(),
        );
        let peering = VpcPeering {
            vpc_peering_id: id,
            tenant_id,
            environment_id: candidate.environment_id,
            cloud_account: candidate.cloud_account.clone(),
            external_ref: external_ref.to_string(),
            name: name_or_ref(candidate.name.as_deref(), external_ref),
            status: candidate.status.clone(),
            vpc_external_ref,
            vpc_account_external_id,
            vpc_region,
            peer_vpc_external_ref,
            peer_account_external_id,
            peer_region,
            local_domain_id,
            peer_domain_id,
            bandwidth_mbps: candidate.bandwidth_mbps,
            charge_type: candidate.charge_type.clone(),
            qos_level: candidate.qos_level.clone(),
            description: candidate.description.clone(),
            created_time: candidate.created_time,
            tags: candidate.tags.clone(),
            rules_state: candidate.rules_state.clone(),
            source_system: Some("wist-harvest".to_string()),
            source_tier: Some("t0".to_string()),
            created_at: previous.map(|item| item.created_at).unwrap_or(now),
            updated_at: now,
            last_inventory_at: now,
            stale_at: None,
            miss_count: 0,
            ingest_scope: Some(scope.to_string()),
        };
        save_doc(
            io,
            CloudTable::VpcPeering,
            id,
            tenant_id,
            &peering,
            peering.created_at,
            peering.updated_at,
        )
        .await?;
        seen.insert(id);
    }
    Ok(seen)
}

async fn materialize_cloud_networks<Io: CloudIo>(
    io: &Io,
    tenant_id: TenantId,
    candidates: &[CloudNetworkCandidate],
    scope: &str,
    now: DateTime<Utc>,
) -> StorageResult<(BTreeSet<Uuid>, BTreeMap<String, Uuid>)> {
    let existing: Vec<CloudNetwork> = load_docs(io, CloudTable::CloudNetwork, tenant_id).await?;
    let existing_by_id: BTreeMap<Uuid, CloudNetwork> = existing
        .into_iter()
        .map(|item| (item.cloud_network_id, item))
        .collect();
    let mut seen = BTreeSet::new();
    let mut by_ref = BTreeMap::new();
    for candidate in candidates {
        let Some(external_ref) = candidate.external_ref.as_deref() else {
            continue;
        };
        let id = stable_uuid("cloud_network", &format!("{}:{external_ref}", tenant_id.0));
        let previous = existing_by_id.get(&id);
        let network = CloudNetwork {
            cloud_network_id: id,
            tenant_id,
            environment_id: candidate.environment_id,
            cloud_account: candidate.cloud_account.clone(),
            external_ref: external_ref.to_string(),
            name: name_or_ref(candidate.name.as_deref(), external_ref),
            status: candidate.status.clone(),
            owner_account_external_id: candidate.owner_account_external_id.clone(),
            bandwidth_mode: candidate.bandwidth_mode.clone(),
            route_mode: candidate.route_mode.clone(),
            instance_count: candidate.instance_count,
            qos_level: candidate.qos_level.clone(),
            charge_type: candidate.charge_type.clone(),
            metering_type: candidate.metering_type.clone(),
            bandwidth_limit_type: candidate.bandwidth_limit_type.clone(),
            route_table_count: candidate.route_table_count,
            description: candidate.description.clone(),
            created_time: candidate.created_time,
            tags: candidate.tags.clone(),
            rules_state: candidate.rules_state.clone(),
            source_system: Some("wist-harvest".to_string()),
            source_tier: Some("t0".to_string()),
            created_at: previous.map(|item| item.created_at).unwrap_or(now),
            updated_at: now,
            last_inventory_at: now,
            stale_at: None,
            miss_count: 0,
            ingest_scope: Some(scope.to_string()),
        };
        save_doc(
            io,
            CloudTable::CloudNetwork,
            id,
            tenant_id,
            &network,
            network.created_at,
            network.updated_at,
        )
        .await?;
        seen.insert(id);
        by_ref.insert(external_ref.to_string(), id);
    }
    Ok((seen, by_ref))
}

async fn materialize_security_groups<Io: CloudIo>(
    io: &Io,
    tenant_id: TenantId,
    candidates: &[SecurityGroupCandidate],
    scope: &str,
    now: DateTime<Utc>,
) -> StorageResult<(BTreeSet<Uuid>, BTreeMap<String, Uuid>)> {
    let existing: Vec<SecurityGroup> = load_docs(io, CloudTable::SecurityGroup, tenant_id).await?;
    let existing_by_id: BTreeMap<Uuid, SecurityGroup> = existing
        .into_iter()
        .map(|item| (item.security_group_id, item))
        .collect();
    let mut seen = BTreeSet::new();
    let mut by_ref = BTreeMap::new();
    for candidate in candidates {
        let Some(external_ref) = candidate.external_ref.as_deref() else {
            continue;
        };
        let id = stable_uuid("security_group", &format!("{}:{external_ref}", tenant_id.0));
        let previous = existing_by_id.get(&id);
        let group = SecurityGroup {
            security_group_id: id,
            tenant_id,
            environment_id: candidate.environment_id,
            cloud_account: candidate.cloud_account.clone(),
            external_ref: external_ref.to_string(),
            name: name_or_ref(candidate.name.as_deref(), external_ref),
            description: candidate.description.clone(),
            region: candidate.region.clone(),
            region_name: candidate.region_name.clone(),
            resource_group_external_ref: candidate.resource_group_external_ref.clone(),
            created_time: candidate.created_time,
            tags: candidate.tags.clone(),
            rules_state: candidate.rules_state.clone(),
            source_system: Some("wist-harvest".to_string()),
            source_tier: Some("t0".to_string()),
            created_at: previous.map(|item| item.created_at).unwrap_or(now),
            updated_at: now,
            last_inventory_at: now,
            stale_at: None,
            miss_count: 0,
            ingest_scope: Some(scope.to_string()),
        };
        save_doc(
            io,
            CloudTable::SecurityGroup,
            id,
            tenant_id,
            &group,
            group.created_at,
            group.updated_at,
        )
        .await?;
        seen.insert(id);
        by_ref.insert(external_ref.to_string(), id);
    }
    Ok((seen, by_ref))
}

async fn materialize_nat_gateways<Io: CloudIo>(
    io: &Io,
    catalog: &InMemoryCatalog,
    tenant_id: TenantId,
    candidates: &[NatGatewayCandidate],
    scope: &str,
    now: DateTime<Utc>,
) -> StorageResult<(BTreeSet<Uuid>, BTreeMap<String, Uuid>)> {
    let existing: Vec<NatGateway> = load_docs(io, CloudTable::NatGateway, tenant_id).await?;
    let existing_by_id: BTreeMap<Uuid, NatGateway> = existing
        .into_iter()
        .map(|item| (item.nat_gateway_id, item))
        .collect();
    let mut seen = BTreeSet::new();
    let mut by_ref = BTreeMap::new();
    for candidate in candidates {
        let Some(external_ref) = candidate.external_ref.as_deref() else {
            continue;
        };
        let id = stable_uuid("nat_gateway", &format!("{}:{external_ref}", tenant_id.0));
        let previous = existing_by_id.get(&id);
        let gateway = NatGateway {
            nat_gateway_id: id,
            tenant_id,
            environment_id: candidate.environment_id,
            cloud_account: candidate.cloud_account.clone(),
            external_ref: external_ref.to_string(),
            name: name_or_ref(candidate.name.as_deref(), external_ref),
            vpc_external_ref: candidate.vpc_external_ref.clone(),
            network_domain_id: find_domain_for_endpoint(
                catalog,
                candidate.vpc_external_ref.as_deref(),
                candidate.cloud_account.as_deref(),
                candidate.region.as_deref(),
            ),
            subnet_external_ref: candidate.subnet_external_ref.clone(),
            region: candidate.region.clone(),
            region_name: candidate.region_name.clone(),
            zone: candidate.zone.clone(),
            nat_type: candidate.nat_type.clone(),
            status: candidate.status.clone(),
            network_state: candidate.network_state.clone(),
            spec: candidate.spec.clone(),
            bandwidth_mbps: candidate.bandwidth_mbps,
            internet_max_bandwidth_out: candidate.internet_max_bandwidth_out,
            max_concurrent_connection: candidate.max_concurrent_connection,
            public_ip_addresses: candidate.public_ip_addresses.clone(),
            public_ip_address_set: candidate.public_ip_address_set.clone(),
            security_group_external_refs: candidate.security_group_external_refs.clone(),
            description: candidate.description.clone(),
            created_time: candidate.created_time,
            tags: candidate.tags.clone(),
            rules_state: candidate.rules_state.clone(),
            source_system: Some("wist-harvest".to_string()),
            source_tier: Some("t0".to_string()),
            created_at: previous.map(|item| item.created_at).unwrap_or(now),
            updated_at: now,
            last_inventory_at: now,
            stale_at: None,
            miss_count: 0,
            ingest_scope: Some(scope.to_string()),
        };
        save_doc(
            io,
            CloudTable::NatGateway,
            id,
            tenant_id,
            &gateway,
            gateway.created_at,
            gateway.updated_at,
        )
        .await?;
        seen.insert(id);
        by_ref.insert(external_ref.to_string(), id);
    }
    Ok((seen, by_ref))
}

async fn materialize_load_balancers<Io: CloudIo>(
    io: &Io,
    catalog: &InMemoryCatalog,
    tenant_id: TenantId,
    candidates: &[LoadBalancerCandidate],
    scope: &str,
    now: DateTime<Utc>,
) -> StorageResult<(BTreeSet<Uuid>, BTreeMap<String, Uuid>)> {
    let existing: Vec<LoadBalancer> = load_docs(io, CloudTable::LoadBalancer, tenant_id).await?;
    let existing_by_id: BTreeMap<Uuid, LoadBalancer> = existing
        .into_iter()
        .map(|item| (item.load_balancer_id, item))
        .collect();
    let mut seen = BTreeSet::new();
    let mut by_ref = BTreeMap::new();
    for candidate in candidates {
        let Some(external_ref) = candidate.external_ref.as_deref() else {
            continue;
        };
        let id = stable_uuid("load_balancer", &format!("{}:{external_ref}", tenant_id.0));
        let previous = existing_by_id.get(&id);
        let balancer = LoadBalancer {
            load_balancer_id: id,
            tenant_id,
            environment_id: candidate.environment_id,
            cloud_account: candidate.cloud_account.clone(),
            external_ref: external_ref.to_string(),
            name: name_or_ref(candidate.name.as_deref(), external_ref),
            vpc_external_ref: candidate.vpc_external_ref.clone(),
            network_domain_id: find_domain_for_endpoint(
                catalog,
                candidate.vpc_external_ref.as_deref(),
                candidate.cloud_account.as_deref(),
                candidate.region.as_deref(),
            ),
            subnet_external_ref: candidate.subnet_external_ref.clone(),
            region: candidate.region.clone(),
            region_name: candidate.region_name.clone(),
            zone: candidate.zone.clone(),
            load_balancer_type: candidate.load_balancer_type.clone(),
            forward: candidate.forward,
            domain: candidate.domain.clone(),
            status: candidate.status.clone(),
            status_time: candidate.status_time,
            resource_group_external_ref: candidate.resource_group_external_ref.clone(),
            security_group_external_refs: candidate.security_group_external_refs.clone(),
            load_balancer_vips: candidate.load_balancer_vips.clone(),
            vip_isp: candidate.vip_isp.clone(),
            charge_type: candidate.charge_type.clone(),
            created_time: candidate.created_time,
            tags: candidate.tags.clone(),
            rules_state: candidate.rules_state.clone(),
            source_system: Some("wist-harvest".to_string()),
            source_tier: Some("t0".to_string()),
            created_at: previous.map(|item| item.created_at).unwrap_or(now),
            updated_at: now,
            last_inventory_at: now,
            stale_at: None,
            miss_count: 0,
            ingest_scope: Some(scope.to_string()),
        };
        save_doc(
            io,
            CloudTable::LoadBalancer,
            id,
            tenant_id,
            &balancer,
            balancer.created_at,
            balancer.updated_at,
        )
        .await?;
        seen.insert(id);
        by_ref.insert(external_ref.to_string(), id);
    }
    Ok((seen, by_ref))
}

async fn materialize_network_acls<Io: CloudIo>(
    io: &Io,
    catalog: &InMemoryCatalog,
    tenant_id: TenantId,
    candidates: &[NetworkAclCandidate],
    scope: &str,
    now: DateTime<Utc>,
) -> StorageResult<(BTreeSet<Uuid>, BTreeMap<String, Uuid>)> {
    let existing: Vec<NetworkAcl> = load_docs(io, CloudTable::NetworkAcl, tenant_id).await?;
    let existing_by_id: BTreeMap<Uuid, NetworkAcl> = existing
        .into_iter()
        .map(|item| (item.network_acl_id, item))
        .collect();
    let mut seen = BTreeSet::new();
    let mut by_ref = BTreeMap::new();
    for candidate in candidates {
        let Some(external_ref) = candidate.external_ref.as_deref() else {
            continue;
        };
        let id = stable_uuid("network_acl", &format!("{}:{external_ref}", tenant_id.0));
        let previous = existing_by_id.get(&id);
        let acl = NetworkAcl {
            network_acl_id: id,
            tenant_id,
            environment_id: candidate.environment_id,
            cloud_account: candidate.cloud_account.clone(),
            external_ref: external_ref.to_string(),
            name: name_or_ref(candidate.name.as_deref(), external_ref),
            vpc_external_ref: candidate.vpc_external_ref.clone(),
            network_domain_id: find_domain_for_endpoint(
                catalog,
                candidate.vpc_external_ref.as_deref(),
                candidate.cloud_account.as_deref(),
                candidate.region.as_deref(),
            ),
            region: candidate.region.clone(),
            region_name: candidate.region_name.clone(),
            reported_subnet_external_refs: candidate.reported_subnet_external_refs.clone(),
            description: candidate.description.clone(),
            created_time: candidate.created_time,
            tags: candidate.tags.clone(),
            rules_state: candidate.rules_state.clone(),
            source_system: Some("wist-harvest".to_string()),
            source_tier: Some("t0".to_string()),
            created_at: previous.map(|item| item.created_at).unwrap_or(now),
            updated_at: now,
            last_inventory_at: now,
            stale_at: None,
            miss_count: 0,
            ingest_scope: Some(scope.to_string()),
        };
        save_doc(
            io,
            CloudTable::NetworkAcl,
            id,
            tenant_id,
            &acl,
            acl.created_at,
            acl.updated_at,
        )
        .await?;
        seen.insert(id);
        by_ref.insert(external_ref.to_string(), id);
    }
    Ok((seen, by_ref))
}

// ---------------------------------------------------------------------------
// 关系：云联网关联、安全组绑定、ACL 关联
// ---------------------------------------------------------------------------

async fn materialize_cloud_network_attachments<Io: CloudIo>(
    io: &Io,
    catalog: &InMemoryCatalog,
    tenant_id: TenantId,
    candidates: &[CloudNetworkAttachmentCandidate],
    cloud_network_by_ref: &BTreeMap<String, Uuid>,
    all_cloud_networks: &[CloudNetwork],
    cloud_network_complete: bool,
    account: Option<&str>,
    scope: &str,
    now: DateTime<Utc>,
) -> StorageResult<BTreeSet<Uuid>> {
    let existing: Vec<CloudNetworkAttachment> =
        load_docs(io, CloudTable::CloudNetworkAttachment, tenant_id).await?;
    let mut existing_ids: BTreeSet<Uuid> = existing.iter().map(|item| item.attachment_id).collect();
    let mut open_by_ref: BTreeMap<String, CloudNetworkAttachment> = existing
        .iter()
        .filter(|item| item.validity.valid_to.is_none())
        .map(|item| (item.external_ref.clone(), item.clone()))
        .collect();
    let mut seen = BTreeSet::new();

    for candidate in candidates {
        let Some(cloud_network_ref) = candidate.cloud_network_external_ref.as_deref() else {
            continue;
        };
        let cloud_network_id = cloud_network_by_ref
            .get(cloud_network_ref)
            .copied()
            .or_else(|| {
                all_cloud_networks
                    .iter()
                    .find(|network| network.external_ref == cloud_network_ref)
                    .map(|network| network.cloud_network_id)
            });
        let Some(cloud_network_id) = cloud_network_id else {
            continue;
        };
        let external_ref = candidate.external_ref.clone().unwrap_or_else(|| {
            format!(
                "{cloud_network_ref}:{}:{}",
                candidate.instance_type, candidate.instance_external_ref
            )
        });
        let (target_resource_type, target_resource_id) = if candidate.instance_type == "vpc" {
            let domain_id = find_domain_for_endpoint(
                catalog,
                Some(&candidate.instance_external_ref),
                candidate
                    .instance_account_external_id
                    .as_deref()
                    .or(candidate.cloud_account.as_deref()),
                candidate.instance_region.as_deref(),
            );
            (Some(ResourceType::NetworkDomain), domain_id)
        } else {
            (Some(ResourceType::Unknown), None)
        };
        let previous = open_by_ref.get(&external_ref);
        let (id, valid_from, created_at) = match previous {
            Some(prev) => (
                prev.attachment_id,
                prev.validity.valid_from,
                prev.created_at,
            ),
            None => {
                let id = relation_row_id(
                    "cloud_network_attachment",
                    tenant_id,
                    &external_ref,
                    &existing_ids,
                    now,
                );
                existing_ids.insert(id);
                (id, now, now)
            }
        };
        let attachment = CloudNetworkAttachment {
            attachment_id: id,
            tenant_id,
            cloud_network_id,
            external_ref: external_ref.clone(),
            instance_type: candidate.instance_type.clone(),
            reported_instance_type: candidate.reported_instance_type.clone(),
            instance_external_ref: candidate.instance_external_ref.clone(),
            instance_name: candidate.instance_name.clone(),
            instance_region: candidate.instance_region.clone(),
            instance_account_external_id: candidate.instance_account_external_id.clone(),
            status: candidate.status.clone(),
            attached_at: candidate.attached_at,
            route_table_external_ref: candidate.route_table_external_ref.clone(),
            cidrs: candidate.cidrs.clone(),
            owner_account_external_id: candidate.owner_account_external_id.clone(),
            target_resource_type,
            target_resource_id,
            validity: ValidityWindow {
                valid_from,
                valid_to: None,
            },
            cloud_account: candidate.cloud_account.clone(),
            source_system: Some("wist-harvest".to_string()),
            source_tier: Some("t0".to_string()),
            created_at,
            updated_at: now,
            last_inventory_at: now,
            stale_at: None,
            miss_count: 0,
            ingest_scope: Some(scope.to_string()),
        };
        save_doc(
            io,
            CloudTable::CloudNetworkAttachment,
            id,
            tenant_id,
            &attachment,
            attachment.created_at,
            attachment.updated_at,
        )
        .await?;
        open_by_ref.insert(external_ref, attachment);
        seen.insert(id);
    }

    // 父对象类型 complete 时封口未见关联（仅限本帧账号的云联网，不跨账号清扫）。
    for (_, mut attachment) in open_by_ref.into_iter() {
        let same_account = account.is_some_and(|account| {
            all_cloud_networks.iter().any(|network| {
                network.cloud_network_id == attachment.cloud_network_id
                    && network.cloud_account.as_deref() == Some(account)
            })
        });
        if !seen.contains(&attachment.attachment_id)
            && cloud_network_complete
            && same_account
            && attachment.validity.valid_from < now
        {
            attachment.validity.valid_to = Some(now);
            attachment.updated_at = now;
            save_doc(
                io,
                CloudTable::CloudNetworkAttachment,
                attachment.attachment_id,
                tenant_id,
                &attachment,
                attachment.created_at,
                attachment.updated_at,
            )
            .await?;
        }
    }
    Ok(seen)
}

#[allow(clippy::too_many_arguments)]
async fn materialize_security_group_bindings<Io: CloudIo>(
    io: &Io,
    catalog: &InMemoryCatalog,
    tenant_id: TenantId,
    hosts: &[HostCandidate],
    network_interfaces: &[NetworkInterfaceCandidate],
    nat_gateways: &[NatGatewayCandidate],
    load_balancers: &[LoadBalancerCandidate],
    sg_by_ref: &BTreeMap<String, Uuid>,
    all_sgs: &[SecurityGroup],
    sg_complete: bool,
    host_complete: bool,
    eni_complete: bool,
    nat_complete: bool,
    load_balancer_complete: bool,
    account: Option<&str>,
    scope: &str,
    now: DateTime<Utc>,
) -> StorageResult<BTreeSet<Uuid>> {
    let existing: Vec<SecurityGroupBinding> =
        load_docs(io, CloudTable::SecurityGroupBinding, tenant_id).await?;
    let mut existing_ids: BTreeSet<Uuid> = existing.iter().map(|item| item.binding_id).collect();
    let mut open_by_ref: BTreeMap<String, SecurityGroupBinding> = existing
        .iter()
        .filter(|item| item.validity.valid_to.is_none())
        .map(|item| (item.external_ref.clone(), item.clone()))
        .collect();
    let mut seen = BTreeSet::new();

    let mut bindings: Vec<(
        Uuid,
        ResourceType,
        Option<Uuid>,
        String,
        Option<String>,
        Option<String>,
        String,
    )> = Vec::new();
    for host in hosts {
        let Some(sg_ids) = host.cloud.as_ref().map(|cloud| &cloud.security_group_ids) else {
            continue;
        };
        let Some(host_ref) = host
            .cloud_instance_id
            .as_deref()
            .or(host.external_ref.as_deref())
        else {
            continue;
        };
        let host_id = find_host_id(catalog, Some(host_ref), host.cloud_account.as_deref());
        for sg_ref in sg_ids {
            bindings.push((
                resolve_security_group_id(sg_ref, sg_by_ref, all_sgs, tenant_id)?,
                ResourceType::Host,
                host_id,
                host_ref.to_string(),
                None,
                host.cloud_account.clone(),
                sg_ref.clone(),
            ));
        }
    }
    for eni in network_interfaces {
        let Some(eni_ref) = eni.external_ref.as_deref() else {
            continue;
        };
        let eni_id = stable_uuid("network_interface", &format!("{}:{eni_ref}", tenant_id.0));
        for sg_ref in eni.security_group_external_refs.iter().flatten() {
            bindings.push((
                resolve_security_group_id(sg_ref, sg_by_ref, all_sgs, tenant_id)?,
                ResourceType::NetworkInterface,
                Some(eni_id),
                eni_ref.to_string(),
                None,
                eni.cloud_account.clone(),
                sg_ref.clone(),
            ));
        }
    }
    for nat in nat_gateways {
        let Some(nat_ref) = nat.external_ref.as_deref() else {
            continue;
        };
        let nat_id = stable_uuid("nat_gateway", &format!("{}:{nat_ref}", tenant_id.0));
        for sg_ref in nat.security_group_external_refs.iter().flatten() {
            bindings.push((
                resolve_security_group_id(sg_ref, sg_by_ref, all_sgs, tenant_id)?,
                ResourceType::NatGateway,
                Some(nat_id),
                nat_ref.to_string(),
                None,
                nat.cloud_account.clone(),
                sg_ref.clone(),
            ));
        }
    }
    for lb in load_balancers {
        let Some(lb_ref) = lb.external_ref.as_deref() else {
            continue;
        };
        let lb_id = stable_uuid("load_balancer", &format!("{}:{lb_ref}", tenant_id.0));
        for sg_ref in lb.security_group_external_refs.iter().flatten() {
            bindings.push((
                resolve_security_group_id(sg_ref, sg_by_ref, all_sgs, tenant_id)?,
                ResourceType::LoadBalancer,
                Some(lb_id),
                lb_ref.to_string(),
                None,
                lb.cloud_account.clone(),
                sg_ref.clone(),
            ));
        }
    }

    for (sg_id, target_type, target_id, target_ref, _, cloud_account, sg_ref) in bindings {
        // 关系稳定键必须用云侧原始 sg_ref，而不是可能随详情到达而变化的内部 UUID。
        let external_ref = format!("{sg_ref}:{target_type}:{target_ref}");
        let previous = open_by_ref.get(&external_ref).cloned().or_else(|| {
            open_by_ref
                .values()
                .find(|binding| {
                    binding.security_group_id == sg_id
                        && binding.target_resource_type == target_type
                        && binding.target_external_ref == target_ref
                })
                .cloned()
        });
        if let Some(prev) = previous.as_ref() {
            open_by_ref.retain(|_, binding| binding.binding_id != prev.binding_id);
        }
        let (id, valid_from, created_at) = match previous {
            Some(prev) => (prev.binding_id, prev.validity.valid_from, prev.created_at),
            None => {
                let id = relation_row_id(
                    "security_group_binding",
                    tenant_id,
                    &external_ref,
                    &existing_ids,
                    now,
                );
                existing_ids.insert(id);
                (id, now, now)
            }
        };
        let binding = SecurityGroupBinding {
            binding_id: id,
            tenant_id,
            external_ref: external_ref.clone(),
            security_group_id: sg_id,
            target_resource_type: target_type,
            target_resource_id: target_id,
            target_external_ref: target_ref,
            observed_at: now,
            validity: ValidityWindow {
                valid_from,
                valid_to: None,
            },
            cloud_account,
            source_system: Some("wist-harvest".to_string()),
            source_tier: Some("t0".to_string()),
            created_at,
            updated_at: now,
            last_inventory_at: Some(now),
            stale_at: None,
            miss_count: 0,
            ingest_scope: Some(scope.to_string()),
        };
        save_doc(
            io,
            CloudTable::SecurityGroupBinding,
            id,
            tenant_id,
            &binding,
            binding.created_at,
            binding.updated_at,
        )
        .await?;
        open_by_ref.insert(external_ref, binding);
        seen.insert(id);
    }

    for (_, mut binding) in open_by_ref {
        let target_complete = match binding.target_resource_type {
            ResourceType::Host => host_complete,
            ResourceType::NetworkInterface => eni_complete,
            ResourceType::NatGateway => nat_complete,
            ResourceType::LoadBalancer => load_balancer_complete,
            _ => false,
        };
        let same_account = account.is_some_and(|account| match binding.cloud_account.as_deref() {
            Some(have) => have == account,
            None => true,
        });
        if !seen.contains(&binding.binding_id)
            && sg_complete
            && target_complete
            && same_account
            && all_sgs
                .iter()
                .any(|sg| sg.security_group_id == binding.security_group_id)
            && binding.validity.valid_from < now
        {
            binding.validity.valid_to = Some(now);
            binding.updated_at = now;
            save_doc(
                io,
                CloudTable::SecurityGroupBinding,
                binding.binding_id,
                tenant_id,
                &binding,
                binding.created_at,
                binding.updated_at,
            )
            .await?;
        }
    }
    Ok(seen)
}

fn resolve_security_group_id(
    sg_ref: &str,
    sg_by_ref: &BTreeMap<String, Uuid>,
    all_sgs: &[SecurityGroup],
    tenant_id: TenantId,
) -> StorageResult<Uuid> {
    if let Some(id) = sg_by_ref.get(sg_ref) {
        return Ok(*id);
    }
    if let Some(sg) = all_sgs.iter().find(|sg| sg.external_ref == sg_ref) {
        return Ok(sg.security_group_id);
    }
    // 安全组详情缺失时仍按引用派生稳定 ID，保证绑定关系不丢；
    // 必须与正常物化的 stable_uuid 输入完全一致（tenant_id + external_ref）。
    Ok(stable_uuid(
        "security_group",
        &format!("{}:{sg_ref}", tenant_id.0),
    ))
}

async fn materialize_network_acl_associations<Io: CloudIo>(
    io: &Io,
    catalog: &mut InMemoryCatalog,
    tenant_id: TenantId,
    acls: &[NetworkAcl],
    acl_complete: bool,
    account: Option<&str>,
    scope: &str,
    now: DateTime<Utc>,
) -> StorageResult<BTreeSet<Uuid>> {
    let existing: Vec<NetworkAclAssociation> =
        load_docs(io, CloudTable::NetworkAclAssociation, tenant_id).await?;
    let mut existing_ids: BTreeSet<Uuid> =
        existing.iter().map(|item| item.association_id).collect();
    let mut open_by_ref: BTreeMap<String, NetworkAclAssociation> = existing
        .into_iter()
        .filter(|item| item.validity.valid_to.is_none())
        .map(|item| (item.external_ref.clone(), item))
        .collect();
    let mut seen = BTreeSet::new();

    // 关联输入有两个来源：ACL 行上的 reported_subnet_external_refs（快照）
    // 与子网已有的 network_acl_id（当前态投影/遗留字段）。取并集，避免 ACL
    // 列表接口未返回子网信息时关联全部丢失（§4.6.2）。
    let mut pairs: BTreeSet<(String, String)> = BTreeSet::new();
    let account_matches_optional = |have: Option<&str>| match (account, have) {
        (Some(want), Some(have)) => want == have,
        _ => true,
    };
    for acl in acls {
        if !account_matches_optional(acl.cloud_account.as_deref()) {
            continue;
        }
        for subnet_ref in acl.reported_subnet_external_refs.iter().flatten() {
            let subnet_ref = subnet_ref.trim();
            if !subnet_ref.is_empty() && !acl.external_ref.trim().is_empty() {
                pairs.insert((acl.external_ref.clone(), subnet_ref.to_string()));
            }
        }
    }
    for segment in &catalog.network_segments {
        if !account_matches_optional(segment.cloud_account.as_deref()) {
            continue;
        }
        let Some(segment_ref) = segment.external_ref.as_deref().map(str::trim) else {
            continue;
        };
        let Some(acl_ref) = segment.network_acl_id.as_deref().map(str::trim) else {
            continue;
        };
        if !segment_ref.is_empty() && !acl_ref.is_empty() {
            pairs.insert((acl_ref.to_string(), segment_ref.to_string()));
        }
    }

    for (acl_ref, subnet_ref) in pairs {
        let Some((segment_id, _)) = find_segment(catalog, Some(&subnet_ref), account, None) else {
            continue;
        };
        let acl = acls.iter().find(|acl| acl.external_ref == acl_ref);
        let acl_id = acl
            .map(|acl| acl.network_acl_id)
            .unwrap_or_else(|| stable_uuid("network_acl", &format!("{}:{acl_ref}", tenant_id.0)));
        let external_ref = format!("{acl_ref}:{segment_id}");
        let previous = open_by_ref.get(&external_ref);
        let (id, valid_from, created_at) = match previous {
            Some(prev) => (
                prev.association_id,
                prev.validity.valid_from,
                prev.created_at,
            ),
            None => {
                let id = relation_row_id(
                    "network_acl_association",
                    tenant_id,
                    &external_ref,
                    &existing_ids,
                    now,
                );
                existing_ids.insert(id);
                (id, now, now)
            }
        };
        let association = NetworkAclAssociation {
            association_id: id,
            tenant_id,
            external_ref: external_ref.clone(),
            network_acl_id: acl_id,
            network_segment_id: segment_id,
            validity: ValidityWindow {
                valid_from,
                valid_to: None,
            },
            cloud_account: acl.and_then(|acl| acl.cloud_account.clone()),
            source_system: Some("wist-harvest".to_string()),
            source_tier: Some("t0".to_string()),
            created_at,
            updated_at: now,
            last_inventory_at: Some(now),
            stale_at: None,
            miss_count: 0,
            ingest_scope: Some(scope.to_string()),
        };
        save_doc(
            io,
            CloudTable::NetworkAclAssociation,
            id,
            tenant_id,
            &association,
            association.created_at,
            association.updated_at,
        )
        .await?;
        open_by_ref.insert(external_ref, association);
        seen.insert(id);

        // 同步当前态兼容投影 `network_segment.network_acl_id`。
        if let Some(segment) = catalog
            .network_segments
            .iter_mut()
            .find(|segment| segment.network_segment_id == segment_id)
        {
            if segment.network_acl_id.as_deref() != Some(acl_ref.as_str()) {
                segment.network_acl_id = Some(acl_ref.clone());
                segment.updated_at = now;
                io.upsert_network_segment(segment.clone()).await?;
            }
        }
    }

    for (_, mut association) in open_by_ref {
        let same_account =
            account.is_some_and(|account| match association.cloud_account.as_deref() {
                Some(have) => have == account,
                None => true,
            });
        if !seen.contains(&association.association_id)
            && acl_complete
            && same_account
            && association.validity.valid_from < now
        {
            association.validity.valid_to = Some(now);
            association.updated_at = now;
            save_doc(
                io,
                CloudTable::NetworkAclAssociation,
                association.association_id,
                tenant_id,
                &association,
                association.created_at,
                association.updated_at,
            )
            .await?;
            // 关联封口后同步清理子网上的当前态投影（仅在仍指向该 ACL 时）。
            let acl_ref = acls
                .iter()
                .find(|acl| acl.network_acl_id == association.network_acl_id)
                .map(|acl| acl.external_ref.clone());
            if let Some(acl_ref) = acl_ref
                && let Some(segment) = catalog
                    .network_segments
                    .iter_mut()
                    .find(|segment| segment.network_segment_id == association.network_segment_id)
                && segment.network_acl_id.as_deref() == Some(acl_ref.as_str())
            {
                segment.network_acl_id = None;
                segment.updated_at = now;
                io.upsert_network_segment(segment.clone()).await?;
            }
        }
    }
    Ok(seen)
}

// ---------------------------------------------------------------------------
// 统一公网地址 PublicAddress 与 binding
// ---------------------------------------------------------------------------

async fn materialize_public_addresses<Io: CloudIo>(
    io: &Io,
    catalog: &InMemoryCatalog,
    tenant_id: TenantId,
    candidates: &[PublicAddressCandidate],
    scope: &str,
    now: DateTime<Utc>,
) -> StorageResult<(BTreeSet<Uuid>, BTreeMap<PublicAddressKind, BTreeSet<Uuid>>)> {
    let existing: Vec<PublicAddress> = load_docs(io, CloudTable::PublicAddress, tenant_id).await?;
    let mut existing_by_id: BTreeMap<Uuid, PublicAddress> = existing
        .iter()
        .map(|item| (item.public_address_id, item.clone()))
        .collect();
    let mut existing_by_identity: BTreeMap<(Option<String>, String), Uuid> = existing
        .iter()
        .map(|item| {
            (
                (item.cloud_account.clone(), item.identity_key.clone()),
                item.public_address_id,
            )
        })
        .collect();
    let mut existing_by_external_ref: BTreeMap<(Option<String>, String), Uuid> = existing
        .iter()
        .filter_map(|item| {
            item.external_ref.clone().map(|external_ref| {
                (
                    (item.cloud_account.clone(), external_ref),
                    item.public_address_id,
                )
            })
        })
        .collect();
    let mut by_address: BTreeMap<(Option<String>, String), Uuid> = existing
        .iter()
        .map(|item| {
            (
                (item.cloud_account.clone(), item.address.clone()),
                item.public_address_id,
            )
        })
        .collect();

    let existing_bindings: Vec<PublicAddressBinding> =
        load_docs(io, CloudTable::PublicAddressBinding, tenant_id).await?;
    let mut existing_binding_ids: BTreeSet<Uuid> = existing_bindings
        .iter()
        .map(|item| item.binding_id)
        .collect();
    let mut open_bindings: BTreeMap<Uuid, PublicAddressBinding> = existing_bindings
        .into_iter()
        .filter(|item| item.validity.valid_to.is_none())
        .map(|item| (item.public_address_id, item))
        .collect();

    let mut seen = BTreeSet::new();
    let mut seen_by_kind: BTreeMap<PublicAddressKind, BTreeSet<Uuid>> = BTreeMap::new();

    for candidate in candidates {
        let address = candidate.address.trim();
        if address.is_empty() {
            continue;
        }
        let matched_id = candidate
            .external_ref
            .as_deref()
            .and_then(|external_ref| {
                existing_by_external_ref
                    .get(&(candidate.cloud_account.clone(), external_ref.to_string()))
                    .copied()
            })
            .or_else(|| {
                existing_by_identity
                    .get(&(
                        candidate.cloud_account.clone(),
                        candidate.identity_key.clone(),
                    ))
                    .copied()
                    .or_else(|| {
                        candidate.cloud_account.is_none().then(|| {
                            existing_by_id
                                .values()
                                .find(|item| item.identity_key == candidate.identity_key)
                                .map(|item| item.public_address_id)
                        })?
                    })
            })
            .or_else(|| {
                by_address
                    .get(&(candidate.cloud_account.clone(), address.to_string()))
                    .copied()
                    .or_else(|| {
                        candidate.cloud_account.is_none().then(|| {
                            existing_by_id
                                .values()
                                .find(|item| item.address == address)
                                .map(|item| item.public_address_id)
                        })?
                    })
            });
        let id = matched_id.unwrap_or_else(|| {
            stable_uuid(
                "public_address",
                &format!("{}:{}", tenant_id.0, candidate.identity_key),
            )
        });
        let previous = existing_by_id.get(&id);
        let target_present = candidate
            .target_external_ref
            .as_deref()
            .is_some_and(|target| !target.trim().is_empty());
        let mut status = candidate
            .reported_status
            .as_deref()
            .map(PublicAddressStatus::from_reported)
            .unwrap_or(PublicAddressStatus::Unknown);
        if status == PublicAddressStatus::Unknown && target_present {
            status = PublicAddressStatus::Bound;
        }
        if status == PublicAddressStatus::Unknown
            && let Some(previous) = previous
        {
            status = previous.status;
        }
        let address_kind = preferred_address_kind(
            previous.map(|item| item.address_kind),
            candidate.address_kind,
        );
        let public_address = PublicAddress {
            public_address_id: id,
            tenant_id,
            environment_id: candidate
                .environment_id
                .or_else(|| previous.and_then(|item| item.environment_id)),
            cloud_account: candidate
                .cloud_account
                .clone()
                .or_else(|| previous.and_then(|item| item.cloud_account.clone())),
            identity_key: previous
                .map(|item| item.identity_key.clone())
                .unwrap_or_else(|| candidate.identity_key.clone()),
            external_ref: candidate
                .external_ref
                .clone()
                .or_else(|| previous.and_then(|item| item.external_ref.clone())),
            address: address.to_string(),
            address_family: if address.contains(':') {
                AddressFamily::Ipv6
            } else {
                AddressFamily::Ipv4
            },
            address_kind,
            status,
            reported_status: candidate
                .reported_status
                .clone()
                .or_else(|| previous.and_then(|item| item.reported_status.clone())),
            provider: candidate
                .provider
                .clone()
                .or_else(|| previous.and_then(|item| item.provider.clone())),
            charge_type: candidate
                .charge_type
                .clone()
                .or_else(|| previous.and_then(|item| item.charge_type.clone())),
            bandwidth_mbps: candidate
                .bandwidth_mbps
                .or_else(|| previous.and_then(|item| item.bandwidth_mbps)),
            region: candidate
                .region
                .clone()
                .or_else(|| previous.and_then(|item| item.region.clone())),
            zone: candidate
                .zone
                .clone()
                .or_else(|| previous.and_then(|item| item.zone.clone())),
            tags: candidate
                .tags
                .clone()
                .or_else(|| previous.and_then(|item| item.tags.clone())),
            created_time: previous.and_then(|item| item.created_time),
            source_system: Some("wist-harvest".to_string()),
            source_tier: Some("t0".to_string()),
            created_at: previous.map(|item| item.created_at).unwrap_or(now),
            updated_at: now,
            last_inventory_at: now,
            stale_at: None,
            miss_count: 0,
            ingest_scope: Some(scope.to_string()),
        };
        save_doc(
            io,
            CloudTable::PublicAddress,
            id,
            tenant_id,
            &public_address,
            public_address.created_at,
            public_address.updated_at,
        )
        .await?;
        existing_by_id.insert(id, public_address.clone());
        existing_by_identity.insert(
            (
                public_address.cloud_account.clone(),
                public_address.identity_key.clone(),
            ),
            id,
        );
        if let Some(external_ref) = public_address.external_ref.clone() {
            existing_by_external_ref
                .insert((public_address.cloud_account.clone(), external_ref), id);
        }
        by_address.insert(
            (public_address.cloud_account.clone(), address.to_string()),
            id,
        );
        seen.insert(id);
        seen_by_kind.entry(address_kind).or_default().insert(id);

        // 绑定解析
        if target_present {
            let target_type = candidate
                .target_resource_type
                .unwrap_or(ResourceType::Unknown);
            let target_external_ref = candidate.target_external_ref.clone().unwrap_or_default();
            let target_resource_id = resolve_target_id(
                catalog,
                tenant_id,
                target_type,
                &target_external_ref,
                public_address.cloud_account.as_deref(),
            );
            let previous_binding = open_bindings.get(&id);
            let same_target = previous_binding.is_some_and(|binding| {
                binding.target_resource_type == target_type
                    && binding.target_external_ref == target_external_ref
                    && binding.target_private_address == candidate.target_private_address
            });
            if !same_target {
                if let Some(mut previous) = previous_binding.cloned() {
                    if previous.validity.valid_from < now {
                        previous.validity.valid_to = Some(now);
                        previous.updated_at = now;
                        save_doc(
                            io,
                            CloudTable::PublicAddressBinding,
                            previous.binding_id,
                            tenant_id,
                            &previous,
                            previous.created_at,
                            previous.updated_at,
                        )
                        .await?;
                    } else {
                        // 同一帧内重绑：直接覆盖为封口态。
                        previous.validity.valid_to = Some(now);
                        previous.updated_at = now;
                        save_doc(
                            io,
                            CloudTable::PublicAddressBinding,
                            previous.binding_id,
                            tenant_id,
                            &previous,
                            previous.created_at,
                            previous.updated_at,
                        )
                        .await?;
                    }
                }
                let business_key = format!(
                    "{id}:{target_type}:{target_external_ref}:{}",
                    candidate.target_private_address.as_deref().unwrap_or("")
                );
                let binding_id = relation_row_id(
                    "public_address_binding",
                    tenant_id,
                    &business_key,
                    &existing_binding_ids,
                    now,
                );
                existing_binding_ids.insert(binding_id);
                let binding = PublicAddressBinding {
                    binding_id,
                    tenant_id,
                    public_address_id: id,
                    target_resource_type: target_type,
                    target_resource_id,
                    target_external_ref,
                    target_private_address: candidate.target_private_address.clone(),
                    observed_at: now,
                    validity: ValidityWindow {
                        valid_from: now,
                        valid_to: None,
                    },
                    cloud_account: public_address.cloud_account.clone(),
                    source_system: Some("wist-harvest".to_string()),
                    source_tier: Some("t0".to_string()),
                    created_at: now,
                    updated_at: now,
                    last_inventory_at: Some(now),
                    stale_at: None,
                    miss_count: 0,
                    ingest_scope: Some(scope.to_string()),
                };
                save_doc(
                    io,
                    CloudTable::PublicAddressBinding,
                    binding_id,
                    tenant_id,
                    &binding,
                    binding.created_at,
                    binding.updated_at,
                )
                .await?;
                open_bindings.insert(id, binding);
            } else if let Some(mut existing) = open_bindings.get(&id).cloned() {
                // 同一目标原地更新：不新开窗口，但目标 UUID 现在解析出来时要补写，
                // 并刷新观测时间/恢复未 stale 状态。
                let mut changed = false;
                if target_resource_id.is_some() && existing.target_resource_id != target_resource_id
                {
                    existing.target_resource_id = target_resource_id;
                    changed = true;
                }
                if existing.observed_at != now {
                    existing.observed_at = now;
                    changed = true;
                }
                if existing.last_inventory_at != Some(now) {
                    existing.last_inventory_at = Some(now);
                    changed = true;
                }
                if existing.stale_at.is_some() || existing.miss_count != 0 {
                    existing.stale_at = None;
                    existing.miss_count = 0;
                    changed = true;
                }
                if changed {
                    existing.updated_at = now;
                    save_doc(
                        io,
                        CloudTable::PublicAddressBinding,
                        existing.binding_id,
                        tenant_id,
                        &existing,
                        existing.created_at,
                        existing.updated_at,
                    )
                    .await?;
                    open_bindings.insert(id, existing);
                }
            }
        } else if let Some(mut previous) = open_bindings.remove(&id)
            && previous.validity.valid_from < now
        {
            previous.validity.valid_to = Some(now);
            previous.updated_at = now;
            save_doc(
                io,
                CloudTable::PublicAddressBinding,
                previous.binding_id,
                tenant_id,
                &previous,
                previous.created_at,
                previous.updated_at,
            )
            .await?;
        }
    }

    Ok((seen, seen_by_kind))
}

fn preferred_address_kind(
    previous: Option<PublicAddressKind>,
    candidate: PublicAddressKind,
) -> PublicAddressKind {
    fn rank(kind: PublicAddressKind) -> u8 {
        match kind {
            PublicAddressKind::Eip => 4,
            PublicAddressKind::WanIp => 3,
            PublicAddressKind::NatPublicIp
            | PublicAddressKind::EniPublicIp
            | PublicAddressKind::LoadBalancerVip => 2,
            PublicAddressKind::Unknown => 1,
        }
    }
    let previous = previous.unwrap_or(PublicAddressKind::Unknown);
    if rank(candidate) > rank(previous) {
        candidate
    } else if previous == PublicAddressKind::Unknown {
        candidate
    } else {
        previous
    }
}

fn resolve_target_id(
    catalog: &InMemoryCatalog,
    tenant_id: TenantId,
    target_type: ResourceType,
    target_external_ref: &str,
    cloud_account: Option<&str>,
) -> Option<Uuid> {
    match target_type {
        ResourceType::Host => find_host_id(catalog, Some(target_external_ref), cloud_account),
        ResourceType::NetworkInterface => Some(stable_uuid(
            "network_interface",
            &format!("{}:{target_external_ref}", tenant_id.0),
        )),
        ResourceType::NatGateway => Some(stable_uuid(
            "nat_gateway",
            &format!("{}:{target_external_ref}", tenant_id.0),
        )),
        ResourceType::LoadBalancer => Some(stable_uuid(
            "load_balancer",
            &format!("{}:{target_external_ref}", tenant_id.0),
        )),
        ResourceType::NetworkDomain => find_domain_id(catalog, Some(target_external_ref)),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// 退役清扫
// ---------------------------------------------------------------------------

trait RetirableDoc {
    fn doc_id(&self) -> Uuid;
    fn doc_cloud_account(&self) -> Option<&str>;
    fn doc_created_at(&self) -> DateTime<Utc>;
    fn doc_updated_at(&self) -> DateTime<Utc>;
    fn set_doc_updated_at(&mut self, at: DateTime<Utc>);
    fn miss_count(&self) -> i64;
    fn set_miss_count(&mut self, value: i64);
    fn stale_at(&self) -> Option<DateTime<Utc>>;
    fn set_stale_at(&mut self, value: Option<DateTime<Utc>>);
}

macro_rules! impl_retirable {
    ($($ty:ty => $id:ident),* $(,)?) => {
        $(
            impl RetirableDoc for $ty {
                fn doc_id(&self) -> Uuid { self.$id }
                fn doc_cloud_account(&self) -> Option<&str> { self.cloud_account.as_deref() }
                fn doc_created_at(&self) -> DateTime<Utc> { self.created_at }
                fn doc_updated_at(&self) -> DateTime<Utc> { self.updated_at }
                fn set_doc_updated_at(&mut self, at: DateTime<Utc>) { self.updated_at = at; }
                fn miss_count(&self) -> i64 { self.miss_count }
                fn set_miss_count(&mut self, value: i64) { self.miss_count = value; }
                fn stale_at(&self) -> Option<DateTime<Utc>> { self.stale_at }
                fn set_stale_at(&mut self, value: Option<DateTime<Utc>>) { self.stale_at = value; }
            }
        )*
    };
}

impl_retirable!(
    NetworkInterface => network_interface_id,
    VpcPeering => vpc_peering_id,
    CloudNetwork => cloud_network_id,
    SecurityGroup => security_group_id,
    NatGateway => nat_gateway_id,
    NetworkAcl => network_acl_id,
    LoadBalancer => load_balancer_id,
    PublicAddress => public_address_id,
);

async fn sweep_table<T, Io>(
    io: &Io,
    table: CloudTable,
    tenant_id: TenantId,
    account: Option<&str>,
    seen: &BTreeSet<Uuid>,
    allowed: bool,
    now: DateTime<Utc>,
) -> StorageResult<Vec<Uuid>>
where
    T: Serialize + DeserializeOwned + RetirableDoc,
    Io: CloudIo,
{
    const RETIRE_AFTER: i64 = 3;
    let Some(account) = account else {
        return Ok(Vec::new());
    };
    if !allowed {
        return Ok(Vec::new());
    }
    let docs: Vec<T> = load_docs(io, table, tenant_id).await?;
    let mut newly_stale = Vec::new();
    for mut doc in docs {
        let id = doc.doc_id();
        if doc.doc_cloud_account() != Some(account) {
            continue;
        }
        if seen.contains(&id) || doc.stale_at().is_some() {
            continue;
        }
        let miss = doc.miss_count() + 1;
        doc.set_miss_count(miss);
        if miss >= RETIRE_AFTER {
            doc.set_stale_at(Some(now));
            newly_stale.push(id);
        }
        doc.set_doc_updated_at(now);
        let created_at = doc.doc_created_at();
        let updated_at = doc.doc_updated_at();
        save_doc(io, table, id, tenant_id, &doc, created_at, updated_at).await?;
    }
    Ok(newly_stale)
}

// ---------------------------------------------------------------------------
// 总入口
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub(crate) struct CloudFirstTierInputs {
    pub network_interfaces: Vec<NetworkInterfaceCandidate>,
    pub network_interfaces_reported: bool,
    pub vpc_peerings: Vec<VpcPeeringCandidate>,
    pub vpc_peerings_reported: bool,
    pub cloud_networks: Vec<CloudNetworkCandidate>,
    pub cloud_networks_reported: bool,
    pub cloud_network_attachments: Vec<CloudNetworkAttachmentCandidate>,
    pub cloud_network_attachments_reported: bool,
    pub security_groups: Vec<SecurityGroupCandidate>,
    pub security_groups_reported: bool,
    pub nat_gateways: Vec<NatGatewayCandidate>,
    pub nat_gateways_reported: bool,
    pub network_acls: Vec<NetworkAclCandidate>,
    pub network_acls_reported: bool,
    pub load_balancers: Vec<LoadBalancerCandidate>,
    pub load_balancers_reported: bool,
    pub public_addresses: Vec<PublicAddressCandidate>,
    pub public_address_eip_reported: bool,
    pub public_address_nat_reported: bool,
    pub public_address_eni_reported: bool,
    pub public_address_host_reported: bool,
    pub public_address_load_balancer_reported: bool,
    pub host_candidates: Vec<HostCandidate>,
}

#[derive(Debug, Clone, Default)]
#[allow(dead_code)] // 计数保留给后续观测/报告接入
pub(crate) struct CloudFirstTierSweep {
    pub stale_network_interface_count: u64,
    pub stale_vpc_peering_count: u64,
    pub stale_cloud_network_count: u64,
    pub stale_security_group_count: u64,
    pub stale_nat_gateway_count: u64,
    pub stale_network_acl_count: u64,
    pub stale_load_balancer_count: u64,
    pub stale_public_address_count: u64,
}

async fn materialize_cloud_first_tier_async<Io: CloudIo>(
    io: &Io,
    catalog: &mut InMemoryCatalog,
    envelope: &IngestEnvelope,
    inputs: CloudFirstTierInputs,
    scope: &str,
    retirement_account: Option<&str>,
    now: DateTime<Utc>,
) -> StorageResult<CloudFirstTierSweep> {
    let tenant_id = envelope.tenant_id;
    // 类型级 complete 判定：旧快照（无 type_states）回退完整账号覆盖语义。
    // 关系封口额外要求本帧拿到退役权（retirement_account），否则只 upsert 不动旧关系。
    let type_complete = |resource_type: &str, reported: bool| -> bool {
        if !reported || retirement_account.is_none() {
            return false;
        }
        match envelope.type_states() {
            Some(_) => {
                envelope.declares_account_scope()
                    && envelope.type_state_complete(resource_type) == Some(true)
            }
            None => envelope.declares_full_account_coverage(),
        }
    };
    let eni_complete = type_complete("network_interface", inputs.network_interfaces_reported);
    let cloud_network_complete = type_complete("cloud_network", inputs.cloud_networks_reported);
    let sg_complete = type_complete("security_group", inputs.security_groups_reported);
    let nat_complete_for_relations = type_complete("nat_gateway", inputs.nat_gateways_reported);
    let acl_complete = type_complete("network_acl", inputs.network_acls_reported);
    let load_balancer_complete = type_complete("load_balancer", inputs.load_balancers_reported);
    let host_complete_for_relations = type_complete(
        "host",
        inputs.public_address_host_reported || !inputs.host_candidates.is_empty(),
    );

    let eni_seen = materialize_network_interfaces(
        io,
        catalog,
        tenant_id,
        &inputs.network_interfaces,
        scope,
        now,
        eni_complete,
        retirement_account,
    )
    .await?;
    let peering_seen =
        materialize_vpc_peerings(io, catalog, tenant_id, &inputs.vpc_peerings, scope, now).await?;
    let (cloud_network_seen, cloud_network_by_ref) =
        materialize_cloud_networks(io, tenant_id, &inputs.cloud_networks, scope, now).await?;
    if inputs.cloud_network_attachments_reported {
        let all_cloud_networks: Vec<CloudNetwork> =
            load_docs(io, CloudTable::CloudNetwork, tenant_id).await?;
        let _ = materialize_cloud_network_attachments(
            io,
            catalog,
            tenant_id,
            &inputs.cloud_network_attachments,
            &cloud_network_by_ref,
            &all_cloud_networks,
            cloud_network_complete,
            retirement_account,
            scope,
            now,
        )
        .await?;
    }
    let (sg_seen, sg_by_ref) =
        materialize_security_groups(io, tenant_id, &inputs.security_groups, scope, now).await?;
    if inputs.security_groups_reported
        || inputs.network_interfaces_reported
        || inputs.nat_gateways_reported
        || inputs.load_balancers_reported
        || inputs.public_address_host_reported
        || !inputs.host_candidates.is_empty()
    {
        let all_sgs: Vec<SecurityGroup> =
            load_docs(io, CloudTable::SecurityGroup, tenant_id).await?;
        let _ = materialize_security_group_bindings(
            io,
            catalog,
            tenant_id,
            &inputs.host_candidates,
            &inputs.network_interfaces,
            &inputs.nat_gateways,
            &inputs.load_balancers,
            &sg_by_ref,
            &all_sgs,
            sg_complete,
            host_complete_for_relations,
            eni_complete,
            nat_complete_for_relations,
            load_balancer_complete,
            retirement_account,
            scope,
            now,
        )
        .await?;
    }
    let (nat_seen, _) =
        materialize_nat_gateways(io, catalog, tenant_id, &inputs.nat_gateways, scope, now).await?;
    let (acl_seen, _) =
        materialize_network_acls(io, catalog, tenant_id, &inputs.network_acls, scope, now).await?;
    let (load_balancer_seen, _) =
        materialize_load_balancers(io, catalog, tenant_id, &inputs.load_balancers, scope, now)
            .await?;
    if inputs.network_acls_reported {
        let all_acls: Vec<NetworkAcl> =
            load_docs::<NetworkAcl, _>(io, CloudTable::NetworkAcl, tenant_id)
                .await?
                .into_iter()
                .filter(|acl| acl.stale_at.is_none())
                .collect();
        let _ = materialize_network_acl_associations(
            io,
            catalog,
            tenant_id,
            &all_acls,
            acl_complete,
            retirement_account,
            scope,
            now,
        )
        .await?;
    }
    let (public_seen, public_seen_by_kind) =
        materialize_public_addresses(io, catalog, tenant_id, &inputs.public_addresses, scope, now)
            .await?;

    let stale_network_interface_ids = sweep_table::<NetworkInterface, _>(
        io,
        CloudTable::NetworkInterface,
        tenant_id,
        retirement_account,
        &eni_seen,
        envelope.reported_for_sweep("network_interface", inputs.network_interfaces_reported),
        now,
    )
    .await?;
    // Owned child：ENI 退役时同步清理其 IP 子表（§5.6）。
    for id in &stale_network_interface_ids {
        io.replace_network_interface_ips(tenant_id, *id, &[])
            .await?;
    }
    let stale_network_interface_count = stale_network_interface_ids.len() as u64;
    let stale_vpc_peering_count = sweep_table::<VpcPeering, _>(
        io,
        CloudTable::VpcPeering,
        tenant_id,
        retirement_account,
        &peering_seen,
        envelope.reported_for_sweep("vpc_peering", inputs.vpc_peerings_reported),
        now,
    )
    .await?
    .len() as u64;
    let stale_cloud_network_count = sweep_table::<CloudNetwork, _>(
        io,
        CloudTable::CloudNetwork,
        tenant_id,
        retirement_account,
        &cloud_network_seen,
        envelope.reported_for_sweep("cloud_network", inputs.cloud_networks_reported),
        now,
    )
    .await?
    .len() as u64;
    let stale_security_group_count = sweep_table::<SecurityGroup, _>(
        io,
        CloudTable::SecurityGroup,
        tenant_id,
        retirement_account,
        &sg_seen,
        envelope.reported_for_sweep("security_group", inputs.security_groups_reported),
        now,
    )
    .await?
    .len() as u64;
    let stale_nat_gateway_count = sweep_table::<NatGateway, _>(
        io,
        CloudTable::NatGateway,
        tenant_id,
        retirement_account,
        &nat_seen,
        envelope.reported_for_sweep("nat_gateway", inputs.nat_gateways_reported),
        now,
    )
    .await?
    .len() as u64;
    let stale_network_acl_count = sweep_table::<NetworkAcl, _>(
        io,
        CloudTable::NetworkAcl,
        tenant_id,
        retirement_account,
        &acl_seen,
        envelope.reported_for_sweep("network_acl", inputs.network_acls_reported),
        now,
    )
    .await?
    .len() as u64;
    let stale_load_balancer_count = sweep_table::<LoadBalancer, _>(
        io,
        CloudTable::LoadBalancer,
        tenant_id,
        retirement_account,
        &load_balancer_seen,
        envelope.reported_for_sweep("load_balancer", inputs.load_balancers_reported),
        now,
    )
    .await?
    .len() as u64;

    // PublicAddress 按派生来源组合门控（§5.6）。
    let eip_allowed = envelope.reported_for_sweep("elastic_ip", inputs.public_address_eip_reported);
    let nat_allowed =
        envelope.reported_for_sweep("nat_gateway", inputs.public_address_nat_reported);
    let eni_allowed =
        envelope.reported_for_sweep("network_interface", inputs.public_address_eni_reported);
    let host_allowed = envelope.reported_for_sweep("host", inputs.public_address_host_reported);
    let load_balancer_allowed = envelope.reported_for_sweep(
        "load_balancer",
        inputs.public_address_load_balancer_reported,
    );
    let existing_public: Vec<PublicAddress> =
        load_docs(io, CloudTable::PublicAddress, tenant_id).await?;
    let mut stale_public_address_count = 0u64;
    for mut address in existing_public {
        let id = address.public_address_id;
        if retirement_account.is_none() || address.cloud_account.as_deref() != retirement_account {
            continue;
        }
        if public_seen.contains(&id) || address.stale_at.is_some() {
            continue;
        }
        let allowed = if address.external_ref.is_some() {
            match address.address_kind {
                PublicAddressKind::NatPublicIp => nat_allowed,
                PublicAddressKind::EniPublicIp => eni_allowed,
                PublicAddressKind::LoadBalancerVip => load_balancer_allowed,
                _ => eip_allowed,
            }
        } else {
            match address.address_kind {
                PublicAddressKind::NatPublicIp => nat_allowed,
                PublicAddressKind::EniPublicIp => eni_allowed,
                PublicAddressKind::LoadBalancerVip => load_balancer_allowed,
                PublicAddressKind::Eip | PublicAddressKind::WanIp | PublicAddressKind::Unknown => {
                    host_allowed
                }
            }
        };
        if !allowed {
            continue;
        }
        // 仅在对应来源也未见时推进；简化按 kind 组合判断。
        let _ = public_seen_by_kind.get(&address.address_kind);
        address.miss_count += 1;
        if address.miss_count >= 3 {
            address.stale_at = Some(now);
            stale_public_address_count += 1;
        }
        address.updated_at = now;
        let created_at = address.created_at;
        let updated_at = address.updated_at;
        save_doc(
            io,
            CloudTable::PublicAddress,
            id,
            tenant_id,
            &address,
            created_at,
            updated_at,
        )
        .await?;
    }

    Ok(CloudFirstTierSweep {
        stale_network_interface_count,
        stale_vpc_peering_count,
        stale_cloud_network_count,
        stale_security_group_count,
        stale_nat_gateway_count,
        stale_network_acl_count,
        stale_load_balancer_count,
        stale_public_address_count,
    })
}

/// 同步路径入口（所有 IO future 都由 `SyncCloudIo` 立即就绪）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn materialize_cloud_first_tier<S>(
    store: &S,
    catalog: &mut InMemoryCatalog,
    envelope: &IngestEnvelope,
    inputs: CloudFirstTierInputs,
    scope: &str,
    retirement_account: Option<&str>,
    now: DateTime<Utc>,
) -> StorageResult<CloudFirstTierSweep>
where
    S: CloudNetworkStore + RuntimeStore + CatalogStore,
{
    let io = SyncCloudIo(store);
    block_on_ready(materialize_cloud_first_tier_async(
        &io,
        catalog,
        envelope,
        inputs,
        scope,
        retirement_account,
        now,
    ))
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn materialize_cloud_first_tier_async_store<S>(
    store: &S,
    catalog: &mut InMemoryCatalog,
    envelope: &IngestEnvelope,
    inputs: CloudFirstTierInputs,
    scope: &str,
    retirement_account: Option<&str>,
    now: DateTime<Utc>,
) -> StorageResult<CloudFirstTierSweep>
where
    S: AsyncCloudNetworkStore + AsyncRuntimeStore + AsyncCatalogStore + Sync,
{
    let io = AsyncCloudIo(store);
    materialize_cloud_first_tier_async(
        &io,
        catalog,
        envelope,
        inputs,
        scope,
        retirement_account,
        now,
    )
    .await
}

// 保留类型引用，避免未使用告警。
#[allow(dead_code)]
fn _types_used(
    _: HostNetAssoc,
    _: VpcPeeringCandidate,
    _: CloudNetworkAttachmentCandidate,
    _: RulesState,
) {
}
