//! 第一梯队网络对象：ENI ↔ HostNetAssoc、安全组绑定、PublicAddress 派生/绑定切换、类型级退役门控。

use atlas_domain::{
    IngestEnvelope, IngestMode, PublicAddressKind, PublicAddressStatus, ResourceType, SourceKind,
    TenantId,
};
use atlas_storage::{CatalogStore, CloudNetworkStore, CloudTable, Page, RuntimeStore};
use chrono::Utc;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::TopologyIngestService;

const ACCOUNT: &str = "tencent:1300000000";

fn envelope(ingest_id: &str, payload: Value, tenant_id: TenantId) -> IngestEnvelope {
    let mut envelope = IngestEnvelope {
        ingest_id: ingest_id.to_string(),
        source_kind: SourceKind::ExternalSync,
        source_name: "wist-harvest:tencent-cloud-prod".to_string(),
        ingest_mode: IngestMode::Snapshot,
        tenant_id,
        environment_id: None,
        observed_at: None,
        received_at: Utc::now(),
        payload_ref: None,
        payload_inline: Some(payload),
        metadata: Default::default(),
    };
    envelope
        .metadata
        .insert("schema".to_string(), "atlas.in.inventory.v1".to_string());
    envelope
}

fn declare_coverage(envelope: &mut IngestEnvelope, complete: bool, type_states: Value) {
    envelope
        .metadata
        .insert("collect.coverage.scope".to_string(), "account".to_string());
    envelope.metadata.insert(
        "collect.coverage.complete".to_string(),
        complete.to_string(),
    );
    envelope
        .metadata
        .insert("collect.coverage.account".to_string(), ACCOUNT.to_string());
    envelope.metadata.insert(
        "collect.coverage.type_states".to_string(),
        type_states.to_string(),
    );
}

fn base_payload() -> Value {
    json!({
        "network_domains": [{
            "external_ref": "vpc-1",
            "name": "prod-vpc",
            "cidr": "10.0.0.0/16",
            "cloud_account": ACCOUNT
        }],
        "network_segments": [{
            "segment_name": "prod-a",
            "cidr": "10.0.1.0/24",
            "external_ref": "subnet-1",
            "parent_external_ref": "vpc-1",
            "cloud_account": ACCOUNT
        }],
        "hosts": [{
            "host_name": "node-a",
            "cloud_instance_id": "ins-1",
            "ip_addr": "10.0.1.10",
            "subnet_external_ref": "subnet-1",
            "cloud_account": ACCOUNT
        }],
        "network_interfaces": [{
            "external_ref": "eni-1",
            "name": "primary-nic",
            "cloud_account": ACCOUNT,
            "vpc_external_ref": "vpc-1",
            "subnet_external_ref": "subnet-1",
            "attached_instance_external_ref": "ins-1",
            "mac_address": "00:11:22:33:44:55",
            "is_primary": true,
            "status": "AVAILABLE",
            "private_ips": [
                {"address": "10.0.1.10", "is_primary": true, "public_ip_address": "203.0.113.10"},
                {"address": "10.0.1.11", "is_primary": false}
            ],
            "security_group_external_refs": ["sg-1"]
        }],
        "security_groups": [{
            "external_ref": "sg-1",
            "name": "web-sg",
            "cloud_account": ACCOUNT,
            "region": "ap-guangzhou"
        }]
    })
}

fn docs<T: serde::de::DeserializeOwned>(
    service: &TopologyIngestService<atlas_storage::InMemoryTopologyStore>,
    table: CloudTable,
    tenant_id: TenantId,
) -> Vec<T> {
    CloudNetworkStore::list_cloud_documents(service.store(), table, tenant_id)
        .expect("list cloud docs")
        .into_iter()
        .map(|text| serde_json::from_str::<T>(&text).expect("decode doc"))
        .collect()
}

#[test]
fn eni_with_two_private_ips_creates_two_host_net_assocs_with_eni_link() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    service
        .submit_and_materialize(envelope("ing-1", base_payload(), tenant_id))
        .expect("ingest");

    let enis: Vec<atlas_domain::NetworkInterface> =
        docs(&service, CloudTable::NetworkInterface, tenant_id);
    assert_eq!(enis.len(), 1);
    let eni = &enis[0];
    assert_eq!(eni.external_ref, "eni-1");
    assert_eq!(eni.private_ips.as_ref().map(Vec::len), Some(2));
    assert!(eni.attached_host_id.is_some());
    assert!(eni.network_segment_id.is_some());

    let host = atlas_storage::CatalogStore::list_hosts(
        service.store(),
        tenant_id,
        Page {
            limit: 100,
            offset: 0,
        },
    )
    .expect("list hosts")
    .into_iter()
    .next()
    .expect("host");
    let assocs = RuntimeStore::list_host_net_assocs(
        service.store(),
        host.host_id,
        Page {
            limit: 100,
            offset: 0,
        },
    )
    .expect("list assocs");
    assert_eq!(assocs.len(), 2, "两个私网 IP → 两条关联，且不重复");
    for assoc in &assocs {
        assert!(assoc.validity.valid_to.is_none(), "本帧活跃关联必须敞开");
        assert_eq!(assoc.network_interface_id(), Some(eni.network_interface_id));
        assert_eq!(
            assoc.network_interface_external_ref.as_deref(),
            Some("eni-1")
        );
    }

    let bindings: Vec<atlas_domain::SecurityGroupBinding> =
        docs(&service, CloudTable::SecurityGroupBinding, tenant_id);
    assert_eq!(bindings.len(), 1);
    assert_eq!(
        bindings[0].target_resource_type,
        ResourceType::NetworkInterface
    );
    assert_eq!(
        bindings[0].target_resource_id,
        Some(eni.network_interface_id)
    );
    let sgs: Vec<atlas_domain::SecurityGroup> =
        docs(&service, CloudTable::SecurityGroup, tenant_id);
    assert_eq!(bindings[0].security_group_id, sgs[0].security_group_id);

    let public_addresses: Vec<atlas_domain::PublicAddress> =
        docs(&service, CloudTable::PublicAddress, tenant_id);
    assert_eq!(public_addresses.len(), 1);
    assert_eq!(public_addresses[0].address, "203.0.113.10");
    assert_eq!(
        public_addresses[0].address_kind,
        PublicAddressKind::EniPublicIp
    );
    let public_bindings: Vec<atlas_domain::PublicAddressBinding> =
        docs(&service, CloudTable::PublicAddressBinding, tenant_id);
    assert_eq!(public_bindings.len(), 1);
    assert_eq!(
        public_bindings[0].target_resource_type,
        ResourceType::NetworkInterface
    );
    assert_eq!(
        public_bindings[0].target_resource_id,
        Some(eni.network_interface_id)
    );
    assert_eq!(
        public_bindings[0].target_private_address.as_deref(),
        Some("10.0.1.10")
    );
}

#[test]
fn partial_network_interface_does_not_close_eni_assoc_and_complete_retires_after_three() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    service
        .submit_and_materialize(envelope("ing-1", base_payload(), tenant_id))
        .expect("ingest");

    let host = atlas_storage::CatalogStore::list_hosts(
        service.store(),
        tenant_id,
        Page {
            limit: 100,
            offset: 0,
        },
    )
    .expect("list hosts")
    .into_iter()
    .next()
    .expect("host");
    let assoc_id = RuntimeStore::list_host_net_assocs(
        service.store(),
        host.host_id,
        Page {
            limit: 100,
            offset: 0,
        },
    )
    .expect("list assocs")
    .into_iter()
    .find(|assoc| assoc.network_interface_id().is_some())
    .expect("eni assoc")
    .assoc_id;

    // partial：仍 upsert，但不封口、不推进 miss_count。
    let mut partial = envelope(
        "ing-2",
        json!({"hosts": [], "network_interfaces": []}),
        tenant_id,
    );
    declare_coverage(
        &mut partial,
        false,
        json!({"network_interface": {"state": "partial"}}),
    );
    service
        .submit_and_materialize(partial)
        .expect("partial ingest");

    let assoc = |service: &TopologyIngestService<atlas_storage::InMemoryTopologyStore>| {
        RuntimeStore::list_host_net_assocs(
            service.store(),
            host.host_id,
            Page {
                limit: 100,
                offset: 0,
            },
        )
        .expect("list assocs")
        .into_iter()
        .find(|assoc| assoc.assoc_id == assoc_id)
        .expect("assoc")
    };
    assert!(
        assoc(&service).validity.valid_to.is_none(),
        "partial 不封口"
    );
    let enis: Vec<atlas_domain::NetworkInterface> =
        docs(&service, CloudTable::NetworkInterface, tenant_id);
    assert!(enis[0].stale_at.is_none());
    assert_eq!(enis[0].miss_count, 0);

    // 连续 3 份 network_interface complete 快照未见 → 退役；首份 complete 即可封口关联。
    for round in 0..3 {
        let mut complete = envelope(
            &format!("ing-miss-{round}"),
            json!({"hosts": [], "network_interfaces": []}),
            tenant_id,
        );
        declare_coverage(
            &mut complete,
            false,
            json!({"network_interface": {"state": "complete"}}),
        );
        service
            .submit_and_materialize(complete)
            .expect("complete ingest");
        if round == 0 {
            assert!(
                assoc(&service).validity.valid_to.is_some(),
                "complete 后未见 ENI 关联应收口"
            );
        }
    }
    let enis: Vec<atlas_domain::NetworkInterface> =
        docs(&service, CloudTable::NetworkInterface, tenant_id);
    assert_eq!(enis.len(), 1, "退役不删行");
    assert!(enis[0].stale_at.is_some(), "3 份 complete 后应退役");
}

#[test]
fn public_address_rebind_closes_old_binding_and_reuses_address_row() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    let mut first = envelope(
        "ing-1",
        json!({
            "hosts": [
                {"host_name": "node-a", "cloud_instance_id": "ins-1", "cloud_account": ACCOUNT}
            ],
            "elastic_ips": [{
                "external_ref": "eip-1",
                "address": "203.0.113.20",
                "address_type": "EIP",
                "status": "BIND",
                "bound_instance_ref": "ins-1",
                "bound_instance_type": "CVM",
                "cloud_account": ACCOUNT
            }]
        }),
        tenant_id,
    );
    declare_coverage(
        &mut first,
        true,
        json!({"host": {"state": "complete"}, "elastic_ip": {"state": "complete"}}),
    );
    service.submit_and_materialize(first).expect("ingest-1");

    let addresses: Vec<atlas_domain::PublicAddress> =
        docs(&service, CloudTable::PublicAddress, tenant_id);
    assert_eq!(addresses.len(), 1);
    let address_id = addresses[0].public_address_id;
    assert_eq!(addresses[0].address_kind, PublicAddressKind::Eip);

    let mut second = envelope(
        "ing-2",
        json!({
            "hosts": [
                {"host_name": "node-a", "cloud_instance_id": "ins-1", "cloud_account": ACCOUNT},
                {"host_name": "node-b", "cloud_instance_id": "ins-2", "cloud_account": ACCOUNT}
            ],
            "elastic_ips": [{
                "external_ref": "eip-1",
                "address": "203.0.113.20",
                "address_type": "EIP",
                "status": "BIND",
                "bound_instance_ref": "ins-2",
                "bound_instance_type": "CVM",
                "cloud_account": ACCOUNT
            }]
        }),
        tenant_id,
    );
    declare_coverage(
        &mut second,
        true,
        json!({"host": {"state": "complete"}, "elastic_ip": {"state": "complete"}}),
    );
    service.submit_and_materialize(second).expect("ingest-2");

    let addresses: Vec<atlas_domain::PublicAddress> =
        docs(&service, CloudTable::PublicAddress, tenant_id);
    assert_eq!(addresses.len(), 1, "同一地址复用 PublicAddress 行");
    assert_eq!(addresses[0].public_address_id, address_id);

    let bindings: Vec<atlas_domain::PublicAddressBinding> =
        docs(&service, CloudTable::PublicAddressBinding, tenant_id);
    assert_eq!(bindings.len(), 2, "换绑开新窗口，旧窗口封口");
    let open: Vec<_> = bindings
        .iter()
        .filter(|binding| binding.validity.valid_to.is_none())
        .collect();
    let closed: Vec<_> = bindings
        .iter()
        .filter(|binding| binding.validity.valid_to.is_some())
        .collect();
    assert_eq!(open.len(), 1);
    assert_eq!(closed.len(), 1);
    assert_eq!(open[0].public_address_id, address_id);
    assert_eq!(open[0].target_external_ref, "ins-2");
    assert_eq!(closed[0].target_external_ref, "ins-1");

    // 迁移期 V1 elastic_ip 投影与 V2 public_address 权威表保持同步。
    let elastic_ips = CatalogStore::list_elastic_ips(
        service.store(),
        tenant_id,
        Page {
            limit: 100,
            offset: 0,
        },
    )
    .expect("list elastic ips");
    assert_eq!(elastic_ips.len(), 1);
    assert_eq!(elastic_ips[0].external_ref, "eip-1");
    assert_eq!(elastic_ips[0].address, "203.0.113.20");
    let v1_binding = elastic_ips[0].binding.as_ref().expect("v1 binding");
    assert_eq!(v1_binding.external_target_ref.as_deref(), Some("ins-2"));
    assert_eq!(v1_binding.target_kind, atlas_domain::ElasticIpTarget::Host);
    assert!(v1_binding.bound_since.is_some());
    assert!(v1_binding.host_id.is_some());
}

#[tokio::test]
async fn async_path_materializes_the_same_first_tier_objects() {
    let tenant_id = TenantId(Uuid::new_v4());
    let sync_service = TopologyIngestService::new_in_memory();
    sync_service
        .submit_and_materialize(envelope("ing-1", base_payload(), tenant_id))
        .expect("sync ingest");
    let async_service = TopologyIngestService::new_in_memory();
    async_service
        .submit_and_materialize_async(envelope("ing-1", base_payload(), tenant_id))
        .await
        .expect("async ingest");

    let sync_eni: Vec<atlas_domain::NetworkInterface> =
        docs(&sync_service, CloudTable::NetworkInterface, tenant_id);
    let async_eni: Vec<atlas_domain::NetworkInterface> =
        docs(&async_service, CloudTable::NetworkInterface, tenant_id);
    assert_eq!(sync_eni.len(), 1);
    assert_eq!(async_eni.len(), 1);
    assert_eq!(
        sync_eni[0].network_interface_id,
        async_eni[0].network_interface_id
    );
    assert_eq!(sync_eni[0].private_ips, async_eni[0].private_ips);
    assert_eq!(
        sync_eni[0].attached_host_id.is_some(),
        async_eni[0].attached_host_id.is_some()
    );

    let sync_pa: Vec<atlas_domain::PublicAddress> =
        docs(&sync_service, CloudTable::PublicAddress, tenant_id);
    let async_pa: Vec<atlas_domain::PublicAddress> =
        docs(&async_service, CloudTable::PublicAddress, tenant_id);
    assert_eq!(sync_pa.len(), 1);
    assert_eq!(async_pa.len(), 1);
    assert_eq!(sync_pa[0].public_address_id, async_pa[0].public_address_id);
    assert_eq!(sync_pa[0].address, async_pa[0].address);
}

#[test]
fn nat_gateway_public_address_binds_nat_target() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let payload = json!({
        "network_domains": [{
            "external_ref": "vpc-1",
            "name": "prod-vpc",
            "cidr": "10.0.0.0/16",
            "cloud_account": ACCOUNT
        }],
        "nat_gateways": [{
            "external_ref": "nat-1",
            "name": "egress-nat",
            "cloud_account": ACCOUNT,
            "vpc_external_ref": "vpc-1",
            "region": "ap-guangzhou",
            "zone": "ap-guangzhou-3",
            "public_ip_addresses": ["203.0.113.50"]
        }]
    });
    service
        .submit_and_materialize(envelope("ing-nat", payload, tenant_id))
        .expect("ingest");

    let nats: Vec<atlas_domain::NatGateway> = docs(&service, CloudTable::NatGateway, tenant_id);
    assert_eq!(nats.len(), 1);
    let nat = &nats[0];
    assert!(nat.network_domain_id.is_some(), "NAT 应解析到所属 VPC 域");

    let addresses: Vec<atlas_domain::PublicAddress> =
        docs(&service, CloudTable::PublicAddress, tenant_id);
    assert_eq!(addresses.len(), 1);
    assert_eq!(addresses[0].address, "203.0.113.50");
    assert_eq!(addresses[0].address_kind, PublicAddressKind::NatPublicIp);
    assert_eq!(
        addresses[0].status,
        PublicAddressStatus::Bound,
        "NAT 公网地址绑定到 NAT 网关，不能被 NAT 网关的 Available 误判为 unbound"
    );
    let bindings: Vec<atlas_domain::PublicAddressBinding> =
        docs(&service, CloudTable::PublicAddressBinding, tenant_id);
    assert_eq!(bindings.len(), 1);
    assert_eq!(bindings[0].target_resource_type, ResourceType::NatGateway);
    assert_eq!(bindings[0].target_resource_id, Some(nat.nat_gateway_id));
    assert_eq!(bindings[0].target_external_ref, "nat-1");
}

#[test]
fn public_address_deduplicates_eip_and_host_projection_and_keeps_eip_metadata() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let payload = json!({
        "hosts": [{
            "host_name": "node-a",
            "cloud_instance_id": "ins-1",
            "cloud_account": ACCOUNT,
            "public_ips": ["203.0.113.60"]
        }],
        "elastic_ips": [{
            "external_ref": "eip-1",
            "address": "203.0.113.60",
            "address_type": "EIP",
            "status": "BIND",
            "provider": "BGP",
            "charge_type": "TRAFFIC_POSTPAID_BY_HOUR",
            "bandwidth_mbps": 10,
            "bound_instance_ref": "ins-1",
            "bound_instance_type": "CVM",
            "cloud_account": ACCOUNT
        }]
    });
    service
        .submit_and_materialize(envelope("ing-dedupe", payload, tenant_id))
        .expect("ingest");

    let addresses: Vec<atlas_domain::PublicAddress> =
        docs(&service, CloudTable::PublicAddress, tenant_id);
    assert_eq!(addresses.len(), 1, "同一地址按 PublicAddress 去重");
    assert_eq!(addresses[0].address_kind, PublicAddressKind::Eip);
    assert_eq!(addresses[0].external_ref.as_deref(), Some("eip-1"));
    assert_eq!(addresses[0].provider.as_deref(), Some("BGP"));
    let bindings: Vec<atlas_domain::PublicAddressBinding> =
        docs(&service, CloudTable::PublicAddressBinding, tenant_id);
    assert_eq!(bindings.len(), 1);
    assert_eq!(bindings[0].target_resource_type, ResourceType::Host);
    assert_eq!(bindings[0].target_external_ref, "ins-1");
}

#[test]
fn public_address_retirement_uses_derived_source_type_gate() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let all_complete = json!({
        "host": {"state": "complete"},
        "elastic_ip": {"state": "complete"},
        "nat_gateway": {"state": "complete"},
        "network_interface": {"state": "complete"}
    });
    let initial = json!({
        "hosts": [{
            "host_name": "node-a",
            "cloud_instance_id": "ins-1",
            "cloud_account": ACCOUNT,
            "public_ips": ["203.0.113.40"]
        }],
        "elastic_ips": [{
            "external_ref": "eip-1",
            "address": "203.0.113.30",
            "address_type": "EIP",
            "status": "BIND",
            "bound_instance_ref": "ins-1",
            "bound_instance_type": "CVM",
            "cloud_account": ACCOUNT
        }],
        "network_interfaces": [{
            "external_ref": "eni-1",
            "name": "primary",
            "cloud_account": ACCOUNT,
            "private_ips": [
                {"address": "10.0.1.10", "is_primary": true, "public_ip_address": "203.0.113.10"}
            ]
        }],
        "nat_gateways": [{
            "external_ref": "nat-1",
            "name": "egress",
            "cloud_account": ACCOUNT,
            "public_ip_addresses": ["203.0.113.20"]
        }]
    });
    let mut first = envelope("ing-pa", initial, tenant_id);
    declare_coverage(&mut first, true, all_complete);
    service
        .submit_and_materialize(first)
        .expect("initial ingest");
    let before: Vec<atlas_domain::PublicAddress> =
        docs(&service, CloudTable::PublicAddress, tenant_id);
    assert_eq!(before.len(), 4);

    for round in 0..3 {
        let mut missing = envelope(
            &format!("ing-pa-miss-{round}"),
            json!({
                "hosts": [{
                    "host_name": "node-a",
                    "cloud_instance_id": "ins-1",
                    "cloud_account": ACCOUNT,
                    "public_ips": []
                }],
                "elastic_ips": [],
                "network_interfaces": [],
                "nat_gateways": []
            }),
            tenant_id,
        );
        declare_coverage(
            &mut missing,
            false,
            json!({
                "host": {"state": "complete"},
                "elastic_ip": {"state": "complete"},
                "nat_gateway": {"state": "complete"},
                "network_interface": {"state": "partial"}
            }),
        );
        service
            .submit_and_materialize(missing)
            .expect("missing ingest");
    }

    let after: Vec<atlas_domain::PublicAddress> =
        docs(&service, CloudTable::PublicAddress, tenant_id);
    let by_kind = |kind: PublicAddressKind| {
        after
            .iter()
            .find(|address| address.address_kind == kind)
            .unwrap_or_else(|| panic!("缺 {kind:?}"))
    };
    assert!(
        by_kind(PublicAddressKind::Eip).stale_at.is_some(),
        "EIP 来源 complete 应退役"
    );
    assert!(
        by_kind(PublicAddressKind::NatPublicIp).stale_at.is_some(),
        "NAT 来源 complete 应退役"
    );
    assert!(
        by_kind(PublicAddressKind::WanIp).stale_at.is_some(),
        "host 来源 complete 应退役"
    );
    let eni_address = by_kind(PublicAddressKind::EniPublicIp);
    assert!(
        eni_address.stale_at.is_none() && eni_address.miss_count == 0,
        "ENI 来源 partial 不得推进退役: {:?}",
        eni_address
    );
}

#[test]
fn acl_association_is_inferred_from_segment_network_acl_id_and_acl_reported_subnets() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let payload = json!({
        "network_domains": [{
            "external_ref": "vpc-1",
            "name": "prod-vpc",
            "cidr": "10.0.0.0/16",
            "cloud_account": ACCOUNT
        }],
        "network_segments": [
            {
                "segment_name": "sub-1",
                "cidr": "10.0.1.0/24",
                "external_ref": "subnet-1",
                "parent_external_ref": "vpc-1",
                "network_acl_id": "acl-1",
                "cloud_account": ACCOUNT
            },
            {
                "segment_name": "sub-2",
                "cidr": "10.0.2.0/24",
                "external_ref": "subnet-2",
                "parent_external_ref": "vpc-1",
                "cloud_account": ACCOUNT
            }
        ],
        "network_acls": [{
            "external_ref": "acl-2",
            "name": "acl-two",
            "cloud_account": ACCOUNT,
            "vpc_external_ref": "vpc-1",
            "reported_subnet_external_refs": ["subnet-2"]
        }]
    });
    let mut env = envelope("ing-acl", payload, tenant_id);
    declare_coverage(
        &mut env,
        true,
        json!({
            "network_segment": {"state": "complete"},
            "network_acl": {"state": "complete"}
        }),
    );
    service.submit_and_materialize(env).expect("ingest");

    let segments: Vec<atlas_domain::NetworkSegment> =
        atlas_storage::CatalogStore::list_network_segments(
            service.store(),
            tenant_id,
            Page {
                limit: 100,
                offset: 0,
            },
        )
        .expect("segments");
    let seg_id = |name: &str| {
        segments
            .iter()
            .find(|segment| segment.name == name)
            .expect("segment")
            .network_segment_id
    };
    let associations: Vec<atlas_domain::NetworkAclAssociation> =
        docs(&service, CloudTable::NetworkAclAssociation, tenant_id);
    assert_eq!(associations.len(), 2, "两个子网各有一条 ACL 关联");
    assert!(
        associations
            .iter()
            .any(|assoc| assoc.network_segment_id == seg_id("sub-1")),
        "子网 network_acl_id 反推关联"
    );
    assert!(
        associations
            .iter()
            .any(|assoc| assoc.network_segment_id == seg_id("sub-2")),
        "ACL reported_subnet_external_refs 生成关联"
    );
    let sub2 = segments
        .iter()
        .find(|segment| segment.name == "sub-2")
        .expect("sub-2");
    assert_eq!(
        sub2.network_acl_id.as_deref(),
        Some("acl-2"),
        "当前态投影同步更新"
    );
}

#[test]
fn vpc_peering_endpoints_are_normalized_and_resolve_both_domains() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let account_a = "tencent:1300000000";
    let account_b = "tencent:1300000001";
    let payload = json!({
        "network_domains": [
            {
                "external_ref": "vpc-a",
                "name": "vpc-a",
                "cidr": "10.0.0.0/16",
                "region": "ap-guangzhou",
                "cloud_account": account_a
            },
            {
                "external_ref": "vpc-b",
                "name": "vpc-b",
                "cidr": "10.1.0.0/16",
                "region": "ap-shanghai",
                "cloud_account": account_b
            }
        ],
        "vpc_peerings": [{
            "external_ref": "pcx-1",
            "name": "peer",
            "cloud_account": account_b,
            "vpc_external_ref": "vpc-b",
            "vpc_account_external_id": "1300000001",
            "vpc_region": "ap-shanghai",
            "peer_vpc_external_ref": "vpc-a",
            "peer_account_external_id": "1300000000",
            "peer_region": "ap-guangzhou",
            "status": "ACTIVE"
        }]
    });
    service
        .submit_and_materialize(envelope("ing-peer", payload, tenant_id))
        .expect("ingest");

    let domains: Vec<atlas_domain::NetworkDomain> =
        atlas_storage::CatalogStore::list_network_domains(
            service.store(),
            tenant_id,
            Page {
                limit: 100,
                offset: 0,
            },
        )
        .expect("domains");
    let domain_id = |reference: &str| {
        domains
            .iter()
            .find(|domain| domain.external_ref.as_deref() == Some(reference))
            .expect("domain")
            .network_domain_id
    };
    let peerings: Vec<atlas_domain::VpcPeering> = docs(&service, CloudTable::VpcPeering, tenant_id);
    assert_eq!(peerings.len(), 1);
    let peering = &peerings[0];
    assert_eq!(
        peering.vpc_external_ref.as_deref(),
        Some("vpc-a"),
        "两端按 (account, region, vpc) 规范化排序"
    );
    assert_eq!(peering.peer_vpc_external_ref.as_deref(), Some("vpc-b"));
    assert_eq!(
        peering.vpc_account_external_id.as_deref(),
        Some("1300000000")
    );
    assert_eq!(
        peering.peer_account_external_id.as_deref(),
        Some("1300000001")
    );
    assert_eq!(peering.local_domain_id, Some(domain_id("vpc-a")));
    assert_eq!(peering.peer_domain_id, Some(domain_id("vpc-b")));
}

fn host_assocs(
    service: &TopologyIngestService<atlas_storage::InMemoryTopologyStore>,
    host_id: Uuid,
) -> Vec<atlas_domain::HostNetAssoc> {
    RuntimeStore::list_host_net_assocs(
        service.store(),
        host_id,
        Page {
            limit: 100,
            offset: 0,
        },
    )
    .expect("list host net assocs")
}

#[test]
fn host_materialization_preserves_eni_links_and_partial_eni_keeps_associations_open() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let mut first = envelope("ing-host-eni", base_payload(), tenant_id);
    declare_coverage(
        &mut first,
        true,
        json!({
            "host": {"state": "complete"},
            "network_interface": {"state": "complete"},
            "security_group": {"state": "complete"}
        }),
    );
    service.submit_and_materialize(first).expect("first ingest");
    let host_id = atlas_storage::CatalogStore::list_hosts(
        service.store(),
        tenant_id,
        Page {
            limit: 100,
            offset: 0,
        },
    )
    .expect("list hosts")
    .into_iter()
    .next()
    .expect("host")
    .host_id;
    let before: std::collections::BTreeMap<Uuid, (chrono::DateTime<Utc>, Option<Uuid>)> =
        host_assocs(&service, host_id)
            .into_iter()
            .filter(|assoc| assoc.network_interface_id().is_some())
            .map(|assoc| {
                (
                    assoc.assoc_id,
                    (assoc.validity.valid_from, assoc.network_interface_id),
                )
            })
            .collect();
    assert_eq!(before.len(), 2, "ENI 两个私网 IP 应各有一条关联");

    // 下一帧 NETWORK_INTERFACE 只有 partial、ENI 列表为空：主机摘要仍在上报，
    // 不能覆盖/封口已有的 ENI 关联。
    let mut second = envelope(
        "ing-host-eni-partial",
        json!({
            "hosts": base_payload()["hosts"].clone(),
            "network_interfaces": []
        }),
        tenant_id,
    );
    declare_coverage(
        &mut second,
        false,
        json!({
            "host": {"state": "complete"},
            "network_interface": {"state": "partial"}
        }),
    );
    service
        .submit_and_materialize(second)
        .expect("partial ingest");

    let after = host_assocs(&service, host_id);
    assert_eq!(after.len(), 2, "不应因为主机摘要重新上报而丢失 ENI 关联");
    for (assoc_id, (valid_from, eni_id)) in before {
        let assoc = after
            .iter()
            .find(|assoc| assoc.assoc_id == assoc_id)
            .unwrap_or_else(|| panic!("关联 {assoc_id} 丢失"));
        assert!(
            assoc.validity.valid_to.is_none(),
            "partial 不得封口 ENI 关联"
        );
        assert_eq!(assoc.network_interface_id, eni_id);
        assert_eq!(
            assoc.validity.valid_from, valid_from,
            "主机摘要兜底不能重置已有 ENI 关联的 valid_from"
        );
    }
}

#[test]
fn host_fallback_association_is_enriched_when_eni_arrives_later() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let mut first_payload = base_payload();
    first_payload
        .as_object_mut()
        .unwrap()
        .remove("network_interfaces");
    first_payload
        .as_object_mut()
        .unwrap()
        .remove("security_groups");
    service
        .submit_and_materialize(envelope("ing-fallback", first_payload, tenant_id))
        .expect("host fallback ingest");
    let host_id = atlas_storage::CatalogStore::list_hosts(
        service.store(),
        tenant_id,
        Page {
            limit: 100,
            offset: 0,
        },
    )
    .expect("list hosts")
    .into_iter()
    .next()
    .expect("host")
    .host_id;
    let initial = host_assocs(&service, host_id);
    assert_eq!(initial.len(), 1);
    assert_eq!(initial[0].network_interface_id(), None);
    let assoc_id = initial[0].assoc_id;
    let valid_from = initial[0].validity.valid_from;

    let mut second_payload = base_payload();
    second_payload["network_interfaces"][0]["private_ips"] = json!([
        {"address": "10.0.1.10", "is_primary": true}
    ]);
    service
        .submit_and_materialize(envelope("ing-eni-later", second_payload, tenant_id))
        .expect("eni ingest");
    let after = host_assocs(&service, host_id);
    assert_eq!(after.len(), 1, "主机摘要 + ENI 同键必须合并为一条关联");
    let assoc = after
        .iter()
        .find(|assoc| assoc.assoc_id == assoc_id)
        .expect("same assoc");
    assert_eq!(
        assoc.network_interface_external_ref.as_deref(),
        Some("eni-1")
    );
    assert!(assoc.network_interface_id().is_some());
    assert_eq!(assoc.validity.valid_from, valid_from);
}

#[test]
fn security_group_binding_fallback_uses_tenant_stable_id_until_sg_collected() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let payload = json!({
        "hosts": [{
            "host_name": "node-a",
            "cloud_instance_id": "ins-1",
            "cloud_account": ACCOUNT,
            "security_group_ids": ["sg-late"]
        }]
    });
    service
        .submit_and_materialize(envelope("ing-sg-missing", payload, tenant_id))
        .expect("host-only ingest");
    let bindings: Vec<atlas_domain::SecurityGroupBinding> =
        docs(&service, CloudTable::SecurityGroupBinding, tenant_id);
    assert_eq!(bindings.len(), 1, "主机 security_group_ids 应生成绑定");
    assert_eq!(bindings[0].cloud_account.as_deref(), Some(ACCOUNT));
    let fallback_sg_id = bindings[0].security_group_id;

    let payload_with_sg = json!({
        "hosts": [{
            "host_name": "node-a",
            "cloud_instance_id": "ins-1",
            "cloud_account": ACCOUNT,
            "security_group_ids": ["sg-late"]
        }],
        "security_groups": [{
            "external_ref": "sg-late",
            "name": "late-sg",
            "cloud_account": ACCOUNT
        }]
    });
    service
        .submit_and_materialize(envelope("ing-sg-collected", payload_with_sg, tenant_id))
        .expect("sg ingest");
    let sgs: Vec<atlas_domain::SecurityGroup> =
        docs(&service, CloudTable::SecurityGroup, tenant_id);
    assert_eq!(sgs.len(), 1);
    assert_eq!(
        sgs[0].security_group_id, fallback_sg_id,
        "安全组详情缺失时的回退 ID 必须与后补详情推导出的稳定 ID 一致"
    );
    let bindings: Vec<atlas_domain::SecurityGroupBinding> =
        docs(&service, CloudTable::SecurityGroupBinding, tenant_id);
    assert_eq!(bindings.len(), 1);
    assert_eq!(bindings[0].security_group_id, sgs[0].security_group_id);
}

#[test]
fn public_address_binding_resolves_target_id_when_host_appears_later() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let eip = json!({
        "external_ref": "eip-late",
        "address": "203.0.113.77",
        "address_type": "EIP",
        "status": "BIND",
        "bound_instance_ref": "ins-late",
        "bound_instance_type": "CVM",
        "cloud_account": ACCOUNT
    });
    service
        .submit_and_materialize(envelope(
            "ing-pa-late-1",
            json!({"hosts": [], "elastic_ips": [eip.clone()]}),
            tenant_id,
        ))
        .expect("ingest 1");
    let bindings: Vec<atlas_domain::PublicAddressBinding> =
        docs(&service, CloudTable::PublicAddressBinding, tenant_id);
    assert_eq!(bindings.len(), 1);
    assert_eq!(
        bindings[0].target_resource_id, None,
        "目标主机尚未入库时保留 external_ref，不编 UUID"
    );

    service
        .submit_and_materialize(envelope(
            "ing-pa-late-2",
            json!({
                "hosts": [{
                    "host_name": "late-host",
                    "cloud_instance_id": "ins-late",
                    "cloud_account": ACCOUNT
                }],
                "elastic_ips": [eip]
            }),
            tenant_id,
        ))
        .expect("ingest 2");
    let host = atlas_storage::CatalogStore::list_hosts(
        service.store(),
        tenant_id,
        Page {
            limit: 100,
            offset: 0,
        },
    )
    .expect("list hosts")
    .into_iter()
    .next()
    .expect("host");
    let bindings: Vec<atlas_domain::PublicAddressBinding> =
        docs(&service, CloudTable::PublicAddressBinding, tenant_id);
    assert_eq!(bindings.len(), 1, "同一目标原地补全，不新开窗口");
    assert_eq!(bindings[0].target_resource_id, Some(host.host_id));
}

#[test]
fn cloud_network_attachment_closes_when_cloud_network_complete_and_absent() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let mut first = envelope(
        "ing-ccn-attach-1",
        json!({
            "cloud_networks": [{
                "external_ref": "ccn-1",
                "name": "global-ccn",
                "cloud_account": ACCOUNT,
                "owner_account_external_id": "1300000000"
            }],
            "cloud_network_attachments": [{
                "cloud_network_external_ref": "ccn-1",
                "external_ref": "ccn-1:vpc:vpc-1",
                "instance_type": "vpc",
                "instance_external_ref": "vpc-1",
                "cloud_account": ACCOUNT
            }]
        }),
        tenant_id,
    );
    declare_coverage(
        &mut first,
        true,
        json!({"cloud_network": {"state": "complete"}}),
    );
    service
        .submit_and_materialize(first)
        .expect("ingest attachment");
    let attachments: Vec<atlas_domain::CloudNetworkAttachment> =
        docs(&service, CloudTable::CloudNetworkAttachment, tenant_id);
    assert_eq!(attachments.len(), 1);
    assert!(attachments[0].validity.valid_to.is_none());

    std::thread::sleep(std::time::Duration::from_millis(2));
    let mut second = envelope(
        "ing-ccn-attach-2",
        json!({"cloud_networks": [], "cloud_network_attachments": []}),
        tenant_id,
    );
    declare_coverage(
        &mut second,
        false,
        json!({"cloud_network": {"state": "complete"}}),
    );
    service
        .submit_and_materialize(second)
        .expect("ingest empty complete");
    let attachments: Vec<atlas_domain::CloudNetworkAttachment> =
        docs(&service, CloudTable::CloudNetworkAttachment, tenant_id);
    assert_eq!(attachments.len(), 1, "关系行保留不物理删");
    assert!(
        attachments[0].validity.valid_to.is_some(),
        "cloud_network complete 且父对象缺席时应封口关联"
    );
}

#[test]
fn relation_reappearing_after_close_creates_a_new_interval_row() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let hosts = json!(base_payload()["hosts"].clone());
    let bound_eip = json!({
        "external_ref": "eip-1",
        "address": "203.0.113.90",
        "address_type": "EIP",
        "status": "BIND",
        "bound_instance_ref": "ins-1",
        "bound_instance_type": "CVM",
        "cloud_account": ACCOUNT
    });
    let unbound_eip = json!({
        "external_ref": "eip-1",
        "address": "203.0.113.90",
        "address_type": "EIP",
        "status": "UNBIND",
        "cloud_account": ACCOUNT
    });

    service
        .submit_and_materialize(envelope(
            "ing-reopen-1",
            json!({"hosts": hosts.clone(), "elastic_ips": [bound_eip.clone()]}),
            tenant_id,
        ))
        .expect("frame 1");
    std::thread::sleep(std::time::Duration::from_millis(2));
    service
        .submit_and_materialize(envelope(
            "ing-reopen-2",
            json!({"hosts": hosts.clone(), "elastic_ips": [unbound_eip]}),
            tenant_id,
        ))
        .expect("frame 2");
    std::thread::sleep(std::time::Duration::from_millis(2));
    service
        .submit_and_materialize(envelope(
            "ing-reopen-3",
            json!({"hosts": hosts, "elastic_ips": [bound_eip]}),
            tenant_id,
        ))
        .expect("frame 3");

    let bindings: Vec<atlas_domain::PublicAddressBinding> =
        docs(&service, CloudTable::PublicAddressBinding, tenant_id);
    assert_eq!(bindings.len(), 2, "关闭后重现应新开一行，历史行保留");
    let mut ids: Vec<Uuid> = bindings.iter().map(|binding| binding.binding_id).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 2, "新 interval 必须使用新的 binding_id");
    let open: Vec<_> = bindings
        .iter()
        .filter(|binding| binding.validity.valid_to.is_none())
        .collect();
    let closed: Vec<_> = bindings
        .iter()
        .filter(|binding| binding.validity.valid_to.is_some())
        .collect();
    assert_eq!(open.len(), 1);
    assert_eq!(closed.len(), 1);
    assert_eq!(open[0].target_external_ref, "ins-1");
    assert!(closed[0].validity.valid_from < open[0].validity.valid_from);
}

#[test]
fn host_assoc_reappearing_after_close_uses_a_new_assoc_id() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let mut payload = base_payload();
    payload["network_interfaces"][0]["private_ips"] = json!([
        {"address": "10.0.1.10", "is_primary": true}
    ]);
    let mut first = envelope("ing-assoc-reopen-1", payload.clone(), tenant_id);
    declare_coverage(
        &mut first,
        true,
        json!({
            "host": {"state": "complete"},
            "network_interface": {"state": "complete"}
        }),
    );
    service.submit_and_materialize(first).expect("frame 1");
    let host_id = atlas_storage::CatalogStore::list_hosts(
        service.store(),
        tenant_id,
        Page {
            limit: 100,
            offset: 0,
        },
    )
    .expect("list hosts")
    .into_iter()
    .next()
    .expect("host")
    .host_id;
    let first_assoc = host_assocs(&service, host_id)
        .into_iter()
        .find(|assoc| assoc.network_interface_id().is_some())
        .expect("first assoc");

    std::thread::sleep(std::time::Duration::from_millis(2));
    let mut gone = envelope(
        "ing-assoc-reopen-2",
        json!({"hosts": [], "network_interfaces": []}),
        tenant_id,
    );
    declare_coverage(
        &mut gone,
        false,
        json!({
            "host": {"state": "complete"},
            "network_interface": {"state": "complete"}
        }),
    );
    service.submit_and_materialize(gone).expect("frame 2");
    assert!(
        host_assocs(&service, host_id)
            .iter()
            .find(|assoc| assoc.assoc_id == first_assoc.assoc_id)
            .is_some_and(|assoc| assoc.validity.valid_to.is_some()),
        "缺席的 complete 快照应封口旧关联"
    );

    std::thread::sleep(std::time::Duration::from_millis(2));
    let mut reopened = envelope("ing-assoc-reopen-3", payload, tenant_id);
    declare_coverage(
        &mut reopened,
        false,
        json!({
            "host": {"state": "complete"},
            "network_interface": {"state": "complete"}
        }),
    );
    service.submit_and_materialize(reopened).expect("frame 3");
    let assocs = host_assocs(&service, host_id);
    let open = assocs
        .iter()
        .find(|assoc| assoc.validity.valid_to.is_none())
        .expect("reopened assoc");
    assert_ne!(
        open.assoc_id, first_assoc.assoc_id,
        "关闭后重现应新建 interval / 新 assoc_id"
    );
    assert!(
        assocs.iter().any(
            |assoc| assoc.assoc_id == first_assoc.assoc_id && assoc.validity.valid_to.is_some()
        ),
        "旧窗口应保留"
    );
    assert_eq!(
        open.network_interface_external_ref.as_deref(),
        Some("eni-1")
    );
}

#[test]
fn eni_explicit_subnet_overrides_host_fallback_segment() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let payload = json!({
        "network_domains": [{
            "external_ref": "vpc-1",
            "name": "prod-vpc",
            "cidr": "10.0.0.0/16",
            "cloud_account": ACCOUNT
        }],
        "network_segments": [
            {
                "segment_name": "host-subnet",
                "cidr": "10.0.1.0/24",
                "external_ref": "subnet-1",
                "parent_external_ref": "vpc-1",
                "cloud_account": ACCOUNT
            },
            {
                "segment_name": "eni-subnet",
                "cidr": "10.0.2.0/24",
                "external_ref": "subnet-2",
                "parent_external_ref": "vpc-1",
                "cloud_account": ACCOUNT
            }
        ],
        "hosts": [{
            "host_name": "node-a",
            "cloud_instance_id": "ins-1",
            "ip_addr": "10.0.1.10",
            "subnet_external_ref": "subnet-1",
            "cloud_account": ACCOUNT
        }],
        "network_interfaces": [{
            "external_ref": "eni-1",
            "name": "primary-nic",
            "cloud_account": ACCOUNT,
            "vpc_external_ref": "vpc-1",
            "subnet_external_ref": "subnet-2",
            "attached_instance_external_ref": "ins-1",
            "private_ips": [{"address": "10.0.1.10", "is_primary": true}]
        }]
    });
    service
        .submit_and_materialize(envelope("ing-eni-subnet", payload, tenant_id))
        .expect("ingest");
    let host_id = atlas_storage::CatalogStore::list_hosts(
        service.store(),
        tenant_id,
        Page {
            limit: 100,
            offset: 0,
        },
    )
    .expect("list hosts")
    .into_iter()
    .next()
    .expect("host")
    .host_id;
    let assocs = host_assocs(&service, host_id);
    let open: Vec<_> = assocs
        .iter()
        .filter(|assoc| assoc.validity.valid_to.is_none())
        .collect();
    assert_eq!(open.len(), 1, "同一 host+ip 只保留一个开放关联");
    assert_eq!(
        open[0].network_interface_external_ref.as_deref(),
        Some("eni-1")
    );
    let eni_segment = atlas_storage::CatalogStore::list_network_segments(
        service.store(),
        tenant_id,
        Page {
            limit: 100,
            offset: 0,
        },
    )
    .expect("segments")
    .into_iter()
    .find(|segment| segment.name == "eni-subnet")
    .expect("eni subnet")
    .network_segment_id;
    assert_eq!(open[0].network_segment_id, eni_segment);
    assert!(
        assocs.iter().any(|assoc| {
            assoc.validity.valid_to.is_some()
                && assoc.validity.valid_to > Some(assoc.validity.valid_from)
        }),
        "旧的主机兜底段关联应被封口且窗口非零长度"
    );
}

#[test]
fn conflicting_eni_segments_keep_the_first_open_association() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let payload = json!({
        "network_domains": [{
            "external_ref": "vpc-1",
            "name": "prod-vpc",
            "cidr": "10.0.0.0/16",
            "cloud_account": ACCOUNT
        }],
        "network_segments": [
            {
                "segment_name": "subnet-1",
                "cidr": "10.0.1.0/24",
                "external_ref": "subnet-1",
                "parent_external_ref": "vpc-1",
                "cloud_account": ACCOUNT
            },
            {
                "segment_name": "subnet-2",
                "cidr": "10.0.2.0/24",
                "external_ref": "subnet-2",
                "parent_external_ref": "vpc-1",
                "cloud_account": ACCOUNT
            }
        ],
        "hosts": [{
            "host_name": "node-a",
            "cloud_instance_id": "ins-1",
            "ip_addr": "10.0.1.10",
            "subnet_external_ref": "subnet-1",
            "cloud_account": ACCOUNT
        }],
        "network_interfaces": [
            {
                "external_ref": "eni-1",
                "name": "first",
                "cloud_account": ACCOUNT,
                "vpc_external_ref": "vpc-1",
                "subnet_external_ref": "subnet-1",
                "attached_instance_external_ref": "ins-1",
                "private_ips": [{"address": "10.0.1.10", "is_primary": true}]
            },
            {
                "external_ref": "eni-2",
                "name": "second",
                "cloud_account": ACCOUNT,
                "vpc_external_ref": "vpc-1",
                "subnet_external_ref": "subnet-2",
                "attached_instance_external_ref": "ins-1",
                "private_ips": [{"address": "10.0.1.10", "is_primary": true}]
            }
        ]
    });
    service
        .submit_and_materialize(envelope("ing-eni-conflict", payload, tenant_id))
        .expect("ingest");
    let host_id = atlas_storage::CatalogStore::list_hosts(
        service.store(),
        tenant_id,
        Page {
            limit: 100,
            offset: 0,
        },
    )
    .expect("list hosts")
    .into_iter()
    .next()
    .expect("host")
    .host_id;
    let open: Vec<_> = host_assocs(&service, host_id)
        .into_iter()
        .filter(|assoc| assoc.validity.valid_to.is_none())
        .collect();
    assert_eq!(open.len(), 1, "冲突时不能为同一 host+ip 开两条关联");
    assert_eq!(
        open[0].network_interface_external_ref.as_deref(),
        Some("eni-1"),
        "保留已有的未封口关联"
    );
}

fn eni_id_of(
    service: &TopologyIngestService<atlas_storage::InMemoryTopologyStore>,
    tenant_id: TenantId,
) -> Uuid {
    docs::<atlas_domain::NetworkInterface>(service, CloudTable::NetworkInterface, tenant_id)[0]
        .network_interface_id
}

#[test]
fn network_interface_ips_are_persisted_and_replaced_per_frame() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    service
        .submit_and_materialize(envelope("ing-1", base_payload(), tenant_id))
        .expect("ingest");
    let eni_id = eni_id_of(&service, tenant_id);

    let rows = CloudNetworkStore::list_network_interface_ips(service.store(), tenant_id, eni_id)
        .expect("list eni ips");
    assert_eq!(rows.len(), 2);
    let primary = rows
        .iter()
        .find(|row| row.address == "10.0.1.10")
        .expect("primary row");
    assert_eq!(primary.family, "ipv4");
    assert_eq!(primary.is_primary, Some(true));
    assert_eq!(primary.public_ip_address.as_deref(), Some("203.0.113.10"));
    let secondary = rows
        .iter()
        .find(|row| row.address == "10.0.1.11")
        .expect("secondary row");
    assert_eq!(secondary.is_primary, Some(false));
    assert_eq!(secondary.public_ip_address, None);

    // 下一帧 IP 变化：旧行被整组替换，不残留；ipv6 也写入子表。
    let mut next = base_payload();
    next["network_interfaces"][0]["private_ips"] = json!([
        {"address": "10.0.1.10", "is_primary": true, "public_ip_address": "203.0.113.10"},
        {"address": "10.0.1.12", "is_primary": false}
    ]);
    next["network_interfaces"][0]["ipv6_addresses"] = json!(["2402:4e00::10"]);
    service
        .submit_and_materialize(envelope("ing-2", next, tenant_id))
        .expect("ingest second frame");

    let rows = CloudNetworkStore::list_network_interface_ips(service.store(), tenant_id, eni_id)
        .expect("list eni ips after replace");
    let mut addresses: Vec<&str> = rows.iter().map(|row| row.address.as_str()).collect();
    addresses.sort_unstable();
    assert_eq!(addresses, vec!["10.0.1.10", "10.0.1.12", "2402:4e00::10"]);
    assert!(
        rows.iter().all(|row| row.address != "10.0.1.11"),
        "旧 IP 不应残留"
    );
    let v6 = rows
        .iter()
        .find(|row| row.address == "2402:4e00::10")
        .expect("ipv6 row");
    assert_eq!(v6.family, "ipv6");
    assert_eq!(v6.is_primary, None);
}

#[test]
fn network_interface_retirement_clears_owned_ip_rows() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    service
        .submit_and_materialize(envelope("ing-1", base_payload(), tenant_id))
        .expect("ingest");
    let eni_id = eni_id_of(&service, tenant_id);

    // partial 快照不推进退役，IP 子表保持原样。
    let mut partial = envelope(
        "ing-partial",
        json!({"hosts": [], "network_interfaces": []}),
        tenant_id,
    );
    declare_coverage(
        &mut partial,
        false,
        json!({"network_interface": {"state": "partial"}}),
    );
    service
        .submit_and_materialize(partial)
        .expect("partial ingest");
    let rows = CloudNetworkStore::list_network_interface_ips(service.store(), tenant_id, eni_id)
        .expect("list eni ips");
    assert_eq!(rows.len(), 2, "partial 不清理子表");

    // 连续 3 份 complete 未见 → 父对象退役，owned child 同步清理。
    for round in 0..3 {
        let mut complete = envelope(
            &format!("ing-miss-{round}"),
            json!({"hosts": [], "network_interfaces": []}),
            tenant_id,
        );
        declare_coverage(
            &mut complete,
            false,
            json!({"network_interface": {"state": "complete"}}),
        );
        service
            .submit_and_materialize(complete)
            .expect("complete ingest");
    }
    let enis: Vec<atlas_domain::NetworkInterface> =
        docs(&service, CloudTable::NetworkInterface, tenant_id);
    assert!(enis[0].stale_at.is_some());
    let rows = CloudNetworkStore::list_network_interface_ips(service.store(), tenant_id, eni_id)
        .expect("list eni ips after retirement");
    assert!(rows.is_empty(), "ENI 退役后子表同步清理");
}
