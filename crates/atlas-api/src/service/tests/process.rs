use atlas_domain::{IngestEnvelope, IngestMode, RuntimeObjectType, SourceKind, TenantId};
use atlas_storage::{CatalogStore, RuntimeStore};
use chrono::Utc;
use serde_json::json;
use uuid::Uuid;

use crate::TopologyIngestService;
use crate::query::TopologyQueryService;
use crate::service::materialize::stable_uuid;

#[test]
fn submit_and_materialize_links_network_fact_to_previously_materialized_host() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    let host_envelope = IngestEnvelope {
        ingest_id: "ing-host-seed".to_string(),
        source_kind: SourceKind::EdgeDiscovery,
        source_name: "warp-insight:agent-01".to_string(),
        ingest_mode: IngestMode::Snapshot,
        tenant_id,
        environment_id: None,
        observed_at: None,
        received_at: Utc::now(),
        payload_ref: None,
        payload_inline: Some(json!({
            "target_kind": "host",
            "host_name": "node-07",
            "machine_id": "hostname:node-07",
            "external_ref": "hostname:node-07"
        })),
        metadata: Default::default(),
    };
    service.submit_and_materialize(host_envelope).unwrap();

    let network_envelope = IngestEnvelope {
        ingest_id: "ing-network-followup".to_string(),
        source_kind: SourceKind::EdgeDiscovery,
        source_name: "warp-insight:agent-01".to_string(),
        ingest_mode: IngestMode::Snapshot,
        tenant_id,
        environment_id: None,
        observed_at: None,
        received_at: Utc::now(),
        payload_ref: None,
        payload_inline: Some(json!({
            "target_kind": "network_interface",
            "host_name": "node-07",
            "machine_id": "hostname:node-07",
            "iface_name": "eth0",
            "ip": "10.7.0.12",
            "prefix": 24,
            "gateway": "10.7.0.1"
        })),
        metadata: Default::default(),
    };

    let (_record, summary) = service.submit_and_materialize(network_envelope).unwrap();

    assert_eq!(summary.host_count, 1);
    assert_eq!(summary.network_count, 1);
    assert_eq!(summary.assoc_count, 1);

    let host = CatalogStore::list_hosts(service.store(), tenant_id, atlas_storage::Page::default())
        .unwrap()
        .into_iter()
        .find(|host| host.host_name == "node-07")
        .unwrap();
    let host_view = TopologyQueryService::new(service.store().clone())
        .host_topology_view(host.host_id)
        .unwrap()
        .unwrap();

    assert_eq!(host_view.network_segments.len(), 1);
    assert_eq!(
        host_view.network_segments[0].cidr.as_deref(),
        Some("10.7.0.0/24")
    );
    assert_eq!(host_view.network_assocs.len(), 1);
    assert_eq!(host_view.network_assocs[0].ip_addr, "10.7.0.12");
}

#[test]
fn submit_and_materialize_persists_process_fact_for_existing_host() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    let host_envelope = IngestEnvelope {
        ingest_id: "ing-host-for-process".to_string(),
        source_kind: SourceKind::EdgeDiscovery,
        source_name: "warp-insight:agent-01".to_string(),
        ingest_mode: IngestMode::Snapshot,
        tenant_id,
        environment_id: None,
        observed_at: None,
        received_at: Utc::now(),
        payload_ref: None,
        payload_inline: Some(json!({
            "target_kind": "host",
            "host_name": "node-09",
            "machine_id": "hostname:node-09",
            "external_ref": "hostname:node-09"
        })),
        metadata: Default::default(),
    };
    service.submit_and_materialize(host_envelope).unwrap();

    let process_envelope = IngestEnvelope {
        ingest_id: "ing-process-followup".to_string(),
        source_kind: SourceKind::EdgeDiscovery,
        source_name: "warp-insight:agent-01".to_string(),
        ingest_mode: IngestMode::Snapshot,
        tenant_id,
        environment_id: None,
        observed_at: None,
        received_at: Utc::now(),
        payload_ref: None,
        payload_inline: Some(json!({
            "target_kind": "process",
            "host_name": "node-09",
            "machine_id": "hostname:node-09",
            "pid": "231",
            "identity": "ps_lstart:Tue May 12 05:38:01 2026",
            "process_key": "hostname:node-09:pid:231:ps_lstart:Tue May 12 05:38:01 2026",
            "executable_name": "/usr/sbin/sshd",
            "observed_at": "2026-05-12T03:16:03Z"
        })),
        metadata: Default::default(),
    };

    service.submit_and_materialize(process_envelope).unwrap();

    let host = CatalogStore::list_hosts(service.store(), tenant_id, atlas_storage::Page::default())
        .unwrap()
        .into_iter()
        .find(|host| host.host_name == "node-09")
        .unwrap();
    let processes = RuntimeStore::list_process_runtime_states(
        service.store(),
        host.host_id,
        atlas_storage::Page::default(),
    )
    .unwrap();

    assert_eq!(processes.len(), 1);
    assert_eq!(processes[0].pid, 231);
    assert_eq!(processes[0].executable, "/usr/sbin/sshd");
}

#[test]
fn submit_and_materialize_links_process_fact_using_process_key_host_prefix() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    let host_envelope = IngestEnvelope {
        ingest_id: "ing-host-for-derived-process".to_string(),
        source_kind: SourceKind::EdgeDiscovery,
        source_name: "warp-insight:agent-01".to_string(),
        ingest_mode: IngestMode::Snapshot,
        tenant_id,
        environment_id: None,
        observed_at: None,
        received_at: Utc::now(),
        payload_ref: None,
        payload_inline: Some(json!({
            "target_kind": "host",
            "host_name": "node-09",
            "machine_id": "hostname:node-09",
            "external_ref": "hostname:node-09"
        })),
        metadata: Default::default(),
    };
    service.submit_and_materialize(host_envelope).unwrap();

    let process_envelope = IngestEnvelope {
        ingest_id: "ing-process-followup-derived".to_string(),
        source_kind: SourceKind::EdgeDiscovery,
        source_name: "warp-insight:agent-01".to_string(),
        ingest_mode: IngestMode::Snapshot,
        tenant_id,
        environment_id: None,
        observed_at: None,
        received_at: Utc::now(),
        payload_ref: None,
        payload_inline: Some(json!({
            "target_kind": "process",
            "pid": "231",
            "identity": "ps_lstart:Tue May 12 05:38:01 2026",
            "process_key": "hostname:node-09:pid:231:ps_lstart:Tue May 12 05:38:01 2026",
            "executable_name": "/usr/sbin/sshd",
            "observed_at": "2026-05-12T03:16:03Z"
        })),
        metadata: Default::default(),
    };

    service.submit_and_materialize(process_envelope).unwrap();

    let host = CatalogStore::list_hosts(service.store(), tenant_id, atlas_storage::Page::default())
        .unwrap()
        .into_iter()
        .find(|host| host.host_name == "node-09")
        .unwrap();
    let processes = RuntimeStore::list_process_runtime_states(
        service.store(),
        host.host_id,
        atlas_storage::Page::default(),
    )
    .unwrap();

    assert_eq!(processes.len(), 1);
    assert_eq!(processes[0].pid, 231);
    assert_eq!(processes[0].executable, "/usr/sbin/sshd");
}

#[test]
fn submit_and_materialize_enriches_existing_process_from_telemetry() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    let host_envelope = IngestEnvelope {
        ingest_id: "ing-host-for-process-telemetry".to_string(),
        source_kind: SourceKind::EdgeDiscovery,
        source_name: "warp-insight:agent-01".to_string(),
        ingest_mode: IngestMode::Snapshot,
        tenant_id,
        environment_id: None,
        observed_at: None,
        received_at: Utc::now(),
        payload_ref: None,
        payload_inline: Some(json!({
            "target_kind": "host",
            "host_name": "node-11",
            "machine_id": "hostname:node-11",
            "external_ref": "hostname:node-11"
        })),
        metadata: Default::default(),
    };
    service.submit_and_materialize(host_envelope).unwrap();

    let process_envelope = IngestEnvelope {
        ingest_id: "ing-process-for-telemetry".to_string(),
        source_kind: SourceKind::EdgeDiscovery,
        source_name: "warp-insight:agent-01".to_string(),
        ingest_mode: IngestMode::Snapshot,
        tenant_id,
        environment_id: None,
        observed_at: None,
        received_at: Utc::now(),
        payload_ref: None,
        payload_inline: Some(json!({
            "target_kind": "process",
            "pid": "231",
            "identity": "ps_lstart:Tue May 12 05:38:01 2026",
            "process_key": "hostname:node-11:pid:231:ps_lstart:Tue May 12 05:38:01 2026",
            "executable_name": "/usr/sbin/sshd",
            "observed_at": "2026-05-12T03:16:03Z"
        })),
        metadata: Default::default(),
    };
    service.submit_and_materialize(process_envelope).unwrap();

    let telemetry_envelope = IngestEnvelope {
        ingest_id: "ing-process-telemetry".to_string(),
        source_kind: SourceKind::TelemetrySummary,
        source_name: "warp-insight:agent-01".to_string(),
        ingest_mode: IngestMode::Snapshot,
        tenant_id,
        environment_id: None,
        observed_at: Some(atlas_domain::ObservedAt(
            chrono::DateTime::parse_from_rfc3339("2026-05-12T03:16:04Z")
                .unwrap()
                .with_timezone(&Utc),
        )),
        received_at: Utc::now(),
        payload_ref: None,
        payload_inline: Some(json!({
            "collection_kind": "process_metrics",
            "metric_name": "process.memory.rss",
            "resource_ref": "hostname:node-11:pid:231:ps_lstart:Tue May 12 05:38:01 2026",
            "target_ref": "hostname:node-11:pid:231:ps_lstart:Tue May 12 05:38:01 2026:process",
            "value": 7456
        })),
        metadata: Default::default(),
    };
    service.submit_and_materialize(telemetry_envelope).unwrap();

    let host = CatalogStore::list_hosts(service.store(), tenant_id, atlas_storage::Page::default())
        .unwrap()
        .into_iter()
        .find(|host| host.host_name == "node-11")
        .unwrap();
    let processes = RuntimeStore::list_process_runtime_states(
        service.store(),
        host.host_id,
        atlas_storage::Page::default(),
    )
    .unwrap();

    assert_eq!(processes.len(), 1);
    assert_eq!(processes[0].memory_rss_kib, Some(7456));
    assert_eq!(
        processes[0].external_ref.as_deref(),
        Some("hostname:node-11:pid:231:ps_lstart:Tue May 12 05:38:01 2026")
    );
}

#[test]
fn submit_and_materialize_creates_runtime_binding_when_service_ref_is_present() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let now = Utc::now();

    CatalogStore::upsert_service(
        service.store(),
        &atlas_domain::ServiceEntity {
            service_id: Uuid::new_v4(),
            tenant_id,
            business_id: None,
            system_id: None,
            subsystem_id: None,
            name: "sshd".to_string(),
            namespace: None,
            service_type: atlas_domain::ServiceType::Platform,
            boundary: atlas_domain::ServiceBoundary::Internal,
            provider: None,
            external_ref: Some("svc:sshd".to_string()),
            created_at: now,
            updated_at: now,
        },
    )
    .unwrap();

    let host_envelope = IngestEnvelope {
        ingest_id: "ing-host-for-binding".to_string(),
        source_kind: SourceKind::EdgeDiscovery,
        source_name: "warp-insight:agent-01".to_string(),
        ingest_mode: IngestMode::Snapshot,
        tenant_id,
        environment_id: None,
        observed_at: None,
        received_at: now,
        payload_ref: None,
        payload_inline: Some(json!({
            "target_kind": "host",
            "host_name": "node-10",
            "machine_id": "hostname:node-10",
            "external_ref": "hostname:node-10"
        })),
        metadata: Default::default(),
    };
    service.submit_and_materialize(host_envelope).unwrap();

    let process_envelope = IngestEnvelope {
        ingest_id: "ing-process-binding".to_string(),
        source_kind: SourceKind::EdgeDiscovery,
        source_name: "warp-insight:agent-01".to_string(),
        ingest_mode: IngestMode::Snapshot,
        tenant_id,
        environment_id: None,
        observed_at: None,
        received_at: now,
        payload_ref: None,
        payload_inline: Some(json!({
            "target_kind": "process",
            "host_name": "node-10",
            "machine_id": "hostname:node-10",
            "pid": "222",
            "identity": "sshd:instance-a",
            "process_key": "hostname:node-10:pid:222:sshd:instance-a",
            "executable_name": "/usr/sbin/sshd",
            "service_ref": "svc:sshd",
            "instance_key": "process:sshd:instance-a",
            "observed_at": "2026-05-12T03:16:03Z"
        })),
        metadata: Default::default(),
    };
    service.submit_and_materialize(process_envelope).unwrap();

    let service_entity =
        CatalogStore::list_services(service.store(), tenant_id, atlas_storage::Page::default())
            .unwrap()
            .into_iter()
            .find(|item| item.external_ref.as_deref() == Some("svc:sshd"))
            .unwrap();
    let host = CatalogStore::list_hosts(service.store(), tenant_id, atlas_storage::Page::default())
        .unwrap()
        .into_iter()
        .find(|host| host.host_name == "node-10")
        .unwrap();
    let processes = RuntimeStore::list_process_runtime_states(
        service.store(),
        host.host_id,
        atlas_storage::Page::default(),
    )
    .unwrap();
    assert_eq!(processes.len(), 1);

    let instance_id = stable_uuid(
        "service_instance",
        &format!(
            "{}:{}:{}",
            tenant_id.0, service_entity.service_id, "process:sshd:instance-a"
        ),
    );
    let instance = RuntimeStore::get_service_instance(service.store(), instance_id)
        .unwrap()
        .expect("service instance should exist");
    assert_eq!(instance.service_id, service_entity.service_id);

    let binding_id = stable_uuid(
        "runtime_binding",
        &format!(
            "{}:{}:{}",
            instance.instance_id, processes[0].process_id, "process"
        ),
    );
    let binding = RuntimeStore::get_runtime_binding(service.store(), binding_id)
        .unwrap()
        .expect("runtime binding should exist");
    assert_eq!(binding.instance_id, instance.instance_id);
    assert_eq!(binding.object_id, processes[0].process_id);
    assert!(matches!(binding.object_type, RuntimeObjectType::Process));
}

/// 克隆机共用 machine_id 时，同一帧里的进程要挂到「本帧解析出的主机」，
/// 而不是全局按 machine_id 命中的第一台。
#[test]
fn process_in_the_same_frame_follows_the_resolved_host() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    for (name, instance) in [("host-a", "ins-a"), ("host-b", "ins-b")] {
        let envelope = IngestEnvelope {
            ingest_id: format!("ing-{name}"),
            source_kind: SourceKind::EdgeDiscovery,
            source_name: "warp-insight:agent-01".to_string(),
            ingest_mode: IngestMode::Snapshot,
            tenant_id,
            environment_id: None,
            observed_at: None,
            received_at: Utc::now(),
            payload_ref: None,
            payload_inline: Some(json!({
                "target_kind": "host",
                "host_name": name,
                "machine_id": "clone-mid",
                "cloud_instance_id": instance,
                "external_ref": "clone-mid"
            })),
            metadata: Default::default(),
        };
        service.submit_and_materialize(envelope).unwrap();
    }

    let hosts =
        CatalogStore::list_hosts(service.store(), tenant_id, atlas_storage::Page::default())
            .unwrap();
    assert_eq!(hosts.len(), 2, "相同 machine_id、不同云实例应保留两台");
    let host_a = hosts.iter().find(|h| h.host_name == "host-a").unwrap();
    let host_b = hosts.iter().find(|h| h.host_name == "host-b").unwrap();

    let envelope = IngestEnvelope {
        ingest_id: "ing-frame-b".to_string(),
        source_kind: SourceKind::EdgeDiscovery,
        source_name: "warp-insight:agent-01".to_string(),
        ingest_mode: IngestMode::Snapshot,
        tenant_id,
        environment_id: None,
        observed_at: None,
        received_at: Utc::now(),
        payload_ref: None,
        payload_inline: Some(json!({
            "hosts": [{
                "host_name": "host-b",
                "machine_id": "clone-mid",
                "cloud_instance_id": "ins-b",
                "external_ref": "clone-mid"
            }],
            "processes": [{
                "host_name": "host-b",
                "machine_id": "clone-mid",
                "pid": "777",
                "identity": "ps_lstart:Tue May 12 05:38:01 2026",
                "executable_name": "/usr/sbin/sshd",
                "observed_at": "2026-05-12T03:16:03Z"
            }]
        })),
        metadata: Default::default(),
    };
    service.submit_and_materialize(envelope).unwrap();

    let processes_b = RuntimeStore::list_process_runtime_states(
        service.store(),
        host_b.host_id,
        atlas_storage::Page::default(),
    )
    .unwrap();
    assert_eq!(processes_b.len(), 1, "进程应挂在 host-b 上");
    assert_eq!(processes_b[0].pid, 777);

    let processes_a = RuntimeStore::list_process_runtime_states(
        service.store(),
        host_a.host_id,
        atlas_storage::Page::default(),
    )
    .unwrap();
    assert!(processes_a.is_empty(), "不能挂到同 machine_id 的另一台机上");
}

/// 同一帧里两台主机抢同一个 `machine_id`（批量导入 / 克隆机合并快照）：
/// 只带 machine_id 的进程属于哪台无从判断 —— 帧内定位键作废，宁可不落地。
#[test]
fn processes_are_not_guessed_when_two_hosts_in_one_frame_share_a_machine_id() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    let envelope = IngestEnvelope {
        ingest_id: "ing-ambiguous-frame".to_string(),
        source_kind: SourceKind::EdgeDiscovery,
        source_name: "warp-insight:agent-01".to_string(),
        ingest_mode: IngestMode::Snapshot,
        tenant_id,
        environment_id: None,
        observed_at: None,
        received_at: Utc::now(),
        payload_ref: None,
        payload_inline: Some(json!({
            "hosts": [
                {"host_name": "host-a", "machine_id": "clone-mid",
                 "cloud_instance_id": "ins-a", "external_ref": "clone-mid"},
                {"host_name": "host-b", "machine_id": "clone-mid",
                 "cloud_instance_id": "ins-b", "external_ref": "clone-mid"}
            ],
            "processes": [{
                "machine_id": "clone-mid",
                "pid": 999,
                "identity": "ps_lstart:Mon May 12 06:00:00 2026",
                "executable_name": "/usr/sbin/sshd",
                "observed_at": "2026-05-12T03:16:03Z"
            }]
        })),
        metadata: Default::default(),
    };
    service.submit_and_materialize(envelope).unwrap();

    let hosts =
        CatalogStore::list_hosts(service.store(), tenant_id, atlas_storage::Page::default())
            .unwrap();
    assert_eq!(hosts.len(), 2, "两台克隆机各自独立");
    for host in &hosts {
        let rows = RuntimeStore::list_process_runtime_states(
            service.store(),
            host.host_id,
            atlas_storage::Page::default(),
        )
        .unwrap();
        assert!(
            rows.is_empty(),
            "machine_id 指向两台机时，进程不能猜着挂到 {} 上",
            host.host_name
        );
    }

    // 正向对照：带上主机名就能落地，说明上面失败的原因是歧义而不是载荷写错。
    let envelope = IngestEnvelope {
        ingest_id: "ing-named-frame".to_string(),
        source_kind: SourceKind::EdgeDiscovery,
        source_name: "warp-insight:agent-01".to_string(),
        ingest_mode: IngestMode::Snapshot,
        tenant_id,
        environment_id: None,
        observed_at: None,
        received_at: Utc::now(),
        payload_ref: None,
        payload_inline: Some(json!({
            "hosts": [{"host_name": "host-b", "machine_id": "clone-mid",
                       "cloud_instance_id": "ins-b", "external_ref": "clone-mid"}],
            "processes": [{
                "host_name": "host-b",
                "machine_id": "clone-mid",
                "pid": 999,
                "identity": "ps_lstart:Mon May 12 06:00:00 2026",
                "executable_name": "/usr/sbin/sshd",
                "observed_at": "2026-05-12T03:16:03Z"
            }]
        })),
        metadata: Default::default(),
    };
    service.submit_and_materialize(envelope).unwrap();

    let host_b = hosts
        .iter()
        .find(|host| host.host_name == "host-b")
        .unwrap();
    let rows = RuntimeStore::list_process_runtime_states(
        service.store(),
        host_b.host_id,
        atlas_storage::Page::default(),
    )
    .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].pid, 999);
}
