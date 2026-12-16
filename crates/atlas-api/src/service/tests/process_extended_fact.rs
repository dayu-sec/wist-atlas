use std::collections::BTreeMap;

use atlas_domain::{IngestEnvelope, IngestMode, ObservedAt, ProcessAccount, SourceKind, TenantId};
use atlas_storage::{CatalogStore, Page, RuntimeStore};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::TopologyIngestService;
use crate::query::TopologyQueryService;

fn seed_host(
    service: &TopologyIngestService<atlas_storage::InMemoryTopologyStore>,
    tenant_id: TenantId,
    host_name: &str,
) -> atlas_domain::HostInventory {
    let machine_id = format!("hostname:{host_name}");
    let envelope = IngestEnvelope {
        ingest_id: format!("ing-host-{host_name}"),
        source_kind: SourceKind::EdgeDiscovery,
        source_name: "wist:agent-01".to_string(),
        ingest_mode: IngestMode::Snapshot,
        tenant_id,
        environment_id: None,
        observed_at: None,
        received_at: Utc::now(),
        payload_ref: None,
        payload_inline: Some(json!({
            "target_kind": "host",
            "host_name": host_name,
            "machine_id": machine_id,
            "external_ref": machine_id
        })),
        metadata: BTreeMap::new(),
    };
    service.submit_and_materialize(envelope).unwrap();
    CatalogStore::list_hosts(service.store(), tenant_id, Page::default())
        .unwrap()
        .into_iter()
        .find(|host| host.host_name == host_name)
        .expect("seeded host")
}

fn discovery_process_envelope(
    tenant_id: TenantId,
    ingest_id: &str,
    host_name: &str,
    processes: Value,
    at: &str,
) -> IngestEnvelope {
    IngestEnvelope {
        ingest_id: ingest_id.to_string(),
        source_kind: SourceKind::EdgeDiscovery,
        source_name: "wist:agent-01".to_string(),
        ingest_mode: IngestMode::Snapshot,
        tenant_id,
        environment_id: None,
        observed_at: Some(ObservedAt(parse_time(at))),
        received_at: parse_time("2026-12-16T16:00:00Z"),
        payload_ref: None,
        payload_inline: Some(json!({
            "processes": with_host_locator(processes, host_name, at),
            "observed_at": at,
        })),
        metadata: BTreeMap::new(),
    }
}

fn extfact_envelope(
    tenant_id: TenantId,
    ingest_id: &str,
    host_name: &str,
    observed_at: &str,
    processes: Value,
) -> IngestEnvelope {
    IngestEnvelope {
        ingest_id: ingest_id.to_string(),
        source_kind: SourceKind::EdgeDiscovery,
        source_name: "wist:agent-01".to_string(),
        ingest_mode: IngestMode::Snapshot,
        tenant_id,
        environment_id: None,
        observed_at: Some(ObservedAt(parse_time(observed_at))),
        received_at: parse_time("2026-12-16T16:00:00Z"),
        payload_ref: None,
        payload_inline: Some(json!({
            "schema": "wist.extfact.process/v1",
            "observed_at": observed_at,
            "command_id": "cmd-process-1",
            "topic": "process",
            "host": {
                "host_name": host_name,
                "machine_id": format!("hostname:{host_name}")
            },
            "processes": processes,
        })),
        metadata: BTreeMap::from([("schema".to_string(), "atlas.in.extfact.v1".to_string())]),
    }
}

fn with_host_locator(processes: Value, host_name: &str, observed_at: &str) -> Value {
    let machine_id = format!("hostname:{host_name}");
    Value::Array(
        processes
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(|mut row| {
                if let Some(object) = row.as_object_mut() {
                    object.insert("host_name".to_string(), json!(host_name));
                    object.insert("machine_id".to_string(), json!(machine_id));
                    object.insert("observed_at".to_string(), json!(observed_at));
                }
                row
            })
            .collect(),
    )
}

fn parse_time(raw: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(raw)
        .unwrap()
        .with_timezone(&Utc)
}

fn seeded_process() -> (
    TopologyIngestService<atlas_storage::InMemoryTopologyStore>,
    TenantId,
    atlas_domain::HostInventory,
) {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let host = seed_host(&service, tenant_id, "node-ext");
    service
        .submit_and_materialize(discovery_process_envelope(
            tenant_id,
            "ing-discovery-1",
            "node-ext",
            json!([{
                "pid": 231,
                "identity": "ps_lstart:abc",
                "executable": "/usr/sbin/sshd",
                "observed_at": "2026-12-16T15:00:00Z"
            }]),
            "2026-12-16T15:00:00Z",
        ))
        .unwrap();
    (service, tenant_id, host)
}

#[test]
fn extfact_enriches_existing_process_without_touching_discovery_row() {
    let (service, tenant_id, host) = seeded_process();
    let observed_at = "2026-12-16T15:40:00Z";
    let (_record, summary) = service
        .submit_and_materialize(extfact_envelope(
            tenant_id,
            "ing-extfact-1",
            "node-ext",
            observed_at,
            json!([{
                "pid": 231,
                "identity": "ps_lstart:abc",
                "executable": "/usr/sbin/openssh-daemon",
                "ppid": 1,
                "account": { "kind": "unix-uid", "id": "0", "name": "root" },
                "start_time": 1765790000
            }]),
        ))
        .unwrap();

    assert_eq!(summary.extended_fact_count, 1);
    assert_eq!(summary.unresolved_extended_fact_count, 0);
    // 扩展事实不参与 discovery 清扫 / 主机计数。
    assert_eq!(summary.stale_process_count, 0);
    assert_eq!(summary.host_count, 0);

    let view = TopologyQueryService::new(service.store().clone())
        .host_topology_view(host.host_id)
        .unwrap()
        .expect("host view");
    assert_eq!(view.processes.len(), 1);
    let process = &view.processes[0];
    assert_eq!(process.executable, "/usr/sbin/openssh-daemon");
    assert_eq!(process.identity.as_deref(), Some("ps_lstart:abc"));
    assert_eq!(process.ppid, Some(1));
    assert_eq!(
        process.account,
        Some(ProcessAccount {
            kind: "unix-uid".to_string(),
            id: "0".to_string(),
            name: Some("root".to_string()),
        })
    );
    assert_eq!(
        process.start_time.map(|value| value.timestamp()),
        Some(1765790000)
    );
    assert_eq!(
        process.extended_fact_observed_at,
        Some(parse_time(observed_at))
    );
    assert_eq!(
        process.extended_fact_command_id.as_deref(),
        Some("cmd-process-1")
    );

    // 扩展事实独立存表：discovery 行本身仍是原值（字段为 None，stale_at 不变）。
    let stored =
        RuntimeStore::list_process_runtime_states(service.store(), host.host_id, Page::default())
            .unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].executable, "/usr/sbin/sshd");
    assert_eq!(stored[0].ppid, None);
    assert_eq!(stored[0].account, None);
    assert_eq!(stored[0].start_time, None);
    assert_eq!(stored[0].stale_at, None);
    assert_eq!(stored[0].identity.as_deref(), Some("ps_lstart:abc"));

    let facts = RuntimeStore::list_process_extended_facts_for_host(
        service.store(),
        host.host_id,
        Page::default(),
    )
    .unwrap();
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0].process_id, stored[0].process_id);
    assert_eq!(facts[0].command_id, "cmd-process-1");
}

#[test]
fn extfact_does_not_match_a_reused_pid_with_another_identity() {
    let (service, tenant_id, host) = seeded_process();
    let (_record, summary) = service
        .submit_and_materialize(extfact_envelope(
            tenant_id,
            "ing-extfact-reuse",
            "node-ext",
            "2026-12-16T15:40:00Z",
            json!([{
                "pid": 231,
                "identity": "ps_lstart:old-process",
                "executable": "/usr/bin/other",
                "ppid": 1
            }]),
        ))
        .unwrap();

    assert_eq!(summary.extended_fact_count, 0);
    assert_eq!(summary.unresolved_extended_fact_count, 1);
    let view = TopologyQueryService::new(service.store().clone())
        .host_topology_view(host.host_id)
        .unwrap()
        .expect("host view");
    assert_eq!(view.processes[0].ppid, None);
    assert_eq!(view.processes[0].extended_fact_observed_at, None);
}

#[test]
fn extfact_does_not_create_missing_processes_or_hosts() {
    let (service, tenant_id, host) = seeded_process();
    let (_record, summary) = service
        .submit_and_materialize(extfact_envelope(
            tenant_id,
            "ing-extfact-missing",
            "node-ext",
            "2026-12-16T15:40:00Z",
            json!([
                {
                    "pid": 999,
                    "identity": "ps_lstart:missing",
                    "executable": "/usr/bin/missing"
                },
                {
                    "pid": 231,
                    "identity": "ps_lstart:abc",
                    "executable": "/usr/sbin/sshd"
                }
            ]),
        ))
        .unwrap();
    assert_eq!(summary.extended_fact_count, 1);
    assert_eq!(summary.unresolved_extended_fact_count, 1);
    let processes =
        RuntimeStore::list_process_runtime_states(service.store(), host.host_id, Page::default())
            .unwrap();
    assert_eq!(processes.len(), 1, "扩展事实不能新建进程行");

    let (_record, summary) = service
        .submit_and_materialize(extfact_envelope(
            tenant_id,
            "ing-extfact-missing-host",
            "node-unknown",
            "2026-12-16T15:40:00Z",
            json!([{
                "pid": 231,
                "identity": "ps_lstart:abc",
                "executable": "/usr/sbin/sshd"
            }]),
        ))
        .unwrap();
    assert_eq!(summary.extended_fact_count, 0);
    assert_eq!(summary.unresolved_extended_fact_count, 1);
}

#[test]
fn extfact_survives_the_next_discovery_snapshot() {
    let (service, tenant_id, host) = seeded_process();
    service
        .submit_and_materialize(extfact_envelope(
            tenant_id,
            "ing-extfact-keep",
            "node-ext",
            "2026-12-16T15:40:00Z",
            json!([{
                "pid": 231,
                "identity": "ps_lstart:abc",
                "executable": "/usr/sbin/sshd",
                "ppid": 7,
                "account": { "kind": "unix-uid", "id": "1000", "name": "nginx" }
            }]),
        ))
        .unwrap();

    // 下一轮 discovery 快照仍带这个进程（重新物化会重写 discovery 列）。
    service
        .submit_and_materialize(discovery_process_envelope(
            tenant_id,
            "ing-discovery-2",
            "node-ext",
            json!([{
                "pid": 231,
                "identity": "ps_lstart:abc",
                "executable": "/usr/sbin/sshd",
                "observed_at": "2026-12-16T15:50:00Z"
            }]),
            "2026-12-16T15:50:00Z",
        ))
        .unwrap();

    let view = TopologyQueryService::new(service.store().clone())
        .host_topology_view(host.host_id)
        .unwrap()
        .expect("host view");
    assert_eq!(view.processes.len(), 1);
    assert_eq!(view.processes[0].ppid, Some(7));
    assert_eq!(
        view.processes[0]
            .account
            .as_ref()
            .map(|a| a.name.as_deref()),
        Some(Some("nginx"))
    );
}

#[test]
fn extfact_never_revives_a_stale_process() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let host = seed_host(&service, tenant_id, "node-stale");
    service
        .submit_and_materialize(discovery_process_envelope(
            tenant_id,
            "ing-discovery-both",
            "node-stale",
            json!([
                {
                    "pid": 10,
                    "identity": "ps_lstart:gone",
                    "executable": "/usr/bin/gone",
                    "observed_at": "2026-12-16T15:00:00Z"
                },
                {
                    "pid": 20,
                    "identity": "ps_lstart:alive",
                    "executable": "/usr/bin/alive",
                    "observed_at": "2026-12-16T15:00:00Z"
                }
            ]),
            "2026-12-16T15:00:00Z",
        ))
        .unwrap();
    // 下一轮只看到 alive → gone 被标 stale。
    let (_record, summary) = service
        .submit_and_materialize(discovery_process_envelope(
            tenant_id,
            "ing-discovery-alive",
            "node-stale",
            json!([{
                "pid": 20,
                "identity": "ps_lstart:alive",
                "executable": "/usr/bin/alive",
                "observed_at": "2026-12-16T15:10:00Z"
            }]),
            "2026-12-16T15:10:00Z",
        ))
        .unwrap();
    assert_eq!(summary.stale_process_count, 1);

    let (_record, summary) = service
        .submit_and_materialize(extfact_envelope(
            tenant_id,
            "ing-extfact-stale",
            "node-stale",
            "2026-12-16T15:20:00Z",
            json!([{
                "pid": 10,
                "identity": "ps_lstart:gone",
                "executable": "/usr/bin/gone",
                "ppid": 1
            }]),
        ))
        .unwrap();
    assert_eq!(summary.extended_fact_count, 1);
    assert_eq!(summary.unresolved_extended_fact_count, 0);
    assert_eq!(summary.stale_process_count, 0);

    let processes =
        RuntimeStore::list_process_runtime_states(service.store(), host.host_id, Page::default())
            .unwrap();
    let stale = processes
        .iter()
        .find(|process| process.pid == 10)
        .expect("stale process row");
    assert!(stale.stale_at.is_some(), "扩展事实不能清掉 stale_at");

    // 现役视图仍然只显示活进程，扩展事实不让 stale 进程“复活”。
    let view = TopologyQueryService::new(service.store().clone())
        .host_topology_view(host.host_id)
        .unwrap()
        .expect("host view");
    assert_eq!(view.processes.len(), 1);
    assert_eq!(view.processes[0].pid, 20);
}

#[test]
fn older_extfact_does_not_overwrite_a_newer_one() {
    let (service, tenant_id, host) = seeded_process();
    service
        .submit_and_materialize(extfact_envelope(
            tenant_id,
            "ing-extfact-new",
            "node-ext",
            "2026-12-16T15:40:00Z",
            json!([{
                "pid": 231,
                "identity": "ps_lstart:abc",
                "executable": "/usr/sbin/sshd",
                "ppid": 1
            }]),
        ))
        .unwrap();
    service
        .submit_and_materialize(extfact_envelope(
            tenant_id,
            "ing-extfact-old",
            "node-ext",
            "2026-12-16T15:30:00Z",
            json!([{
                "pid": 231,
                "identity": "ps_lstart:abc",
                "executable": "/usr/sbin/sshd",
                "ppid": 2
            }]),
        ))
        .unwrap();

    let view = TopologyQueryService::new(service.store().clone())
        .host_topology_view(host.host_id)
        .unwrap()
        .expect("host view");
    assert_eq!(view.processes[0].ppid, Some(1));
}

#[test]
fn older_extfact_does_not_override_newer_discovery_executable() {
    let (service, tenant_id, host) = seeded_process();
    let (_record, summary) = service
        .submit_and_materialize(extfact_envelope(
            tenant_id,
            "ing-extfact-old-exe",
            "node-ext",
            "2026-12-16T14:50:00Z",
            json!([{
                "pid": 231,
                "identity": "ps_lstart:abc",
                "executable": "/usr/bin/stale-path",
                "ppid": 1,
                "account": { "kind": "unix-uid", "id": "0", "name": "root" }
            }]),
        ))
        .unwrap();
    assert_eq!(summary.extended_fact_count, 1);

    let view = TopologyQueryService::new(service.store().clone())
        .host_topology_view(host.host_id)
        .unwrap()
        .expect("host view");
    // discovery 观测更新：旧调查事实不能盖掉 executable；但 ppid/account 仍是扩展事实独有字段。
    assert_eq!(view.processes[0].executable, "/usr/sbin/sshd");
    assert_eq!(view.processes[0].ppid, Some(1));
    assert_eq!(
        view.processes[0].account.as_ref().map(|a| a.id.as_str()),
        Some("0")
    );
}

#[test]
fn extfact_matches_host_by_name_when_machine_id_is_absent() {
    let (service, tenant_id, host) = seeded_process();
    let mut envelope = extfact_envelope(
        tenant_id,
        "ing-extfact-hostname-only",
        "node-ext",
        "2026-12-16T15:40:00Z",
        json!([{
            "pid": 231,
            "identity": "ps_lstart:abc",
            "executable": "/usr/sbin/sshd",
            "ppid": 5
        }]),
    );
    envelope.payload_inline.as_mut().unwrap()["host"] = json!({ "host_name": "node-ext" });
    let (_record, summary) = service.submit_and_materialize(envelope).unwrap();
    assert_eq!(summary.extended_fact_count, 1);
    assert_eq!(summary.unresolved_extended_fact_count, 0);

    let view = TopologyQueryService::new(service.store().clone())
        .host_topology_view(host.host_id)
        .unwrap()
        .expect("host view");
    assert_eq!(view.processes[0].ppid, Some(5));
}

#[test]
fn extfact_with_empty_process_list_is_a_noop() {
    let (service, tenant_id, host) = seeded_process();
    let (_record, summary) = service
        .submit_and_materialize(extfact_envelope(
            tenant_id,
            "ing-extfact-empty",
            "node-ext",
            "2026-12-16T15:40:00Z",
            json!([]),
        ))
        .unwrap();
    assert_eq!(summary.extended_fact_count, 0);
    assert_eq!(summary.unresolved_extended_fact_count, 0);
    let facts = RuntimeStore::list_process_extended_facts_for_host(
        service.store(),
        host.host_id,
        Page::default(),
    )
    .unwrap();
    assert!(facts.is_empty());
}

#[test]
fn extfact_is_tenant_isolated() {
    let (service, _tenant_a, host_a) = seeded_process();
    let tenant_b = TenantId(Uuid::new_v4());
    let (_record, summary) = service
        .submit_and_materialize(extfact_envelope(
            tenant_b,
            "ing-extfact-tenant-b",
            "node-ext",
            "2026-12-16T15:40:00Z",
            json!([{
                "pid": 231,
                "identity": "ps_lstart:abc",
                "executable": "/usr/sbin/ssh-b",
                "ppid": 9
            }]),
        ))
        .unwrap();
    assert_eq!(summary.extended_fact_count, 0);
    assert_eq!(summary.unresolved_extended_fact_count, 1);

    let view = TopologyQueryService::new(service.store().clone())
        .host_topology_view(host_a.host_id)
        .unwrap()
        .expect("host view");
    assert_eq!(view.processes[0].ppid, None);

    let tenant_a_facts = RuntimeStore::list_process_extended_facts_for_host(
        service.store(),
        host_a.host_id,
        Page::default(),
    )
    .unwrap();
    assert!(tenant_a_facts.is_empty());
}

#[tokio::test]
async fn extfact_materializes_through_the_async_path() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let host_envelope = IngestEnvelope {
        ingest_id: "ing-async-host".to_string(),
        source_kind: SourceKind::EdgeDiscovery,
        source_name: "wist:agent-01".to_string(),
        ingest_mode: IngestMode::Snapshot,
        tenant_id,
        environment_id: None,
        observed_at: None,
        received_at: Utc::now(),
        payload_ref: None,
        payload_inline: Some(json!({
            "target_kind": "host",
            "host_name": "node-async",
            "machine_id": "hostname:node-async"
        })),
        metadata: BTreeMap::new(),
    };
    service
        .submit_and_materialize_async(host_envelope)
        .await
        .unwrap();
    service
        .submit_and_materialize_async(discovery_process_envelope(
            tenant_id,
            "ing-async-discovery",
            "node-async",
            json!([{
                "pid": 42,
                "identity": "ps_lstart:async",
                "executable": "/usr/bin/async",
                "observed_at": "2026-12-16T15:00:00Z"
            }]),
            "2026-12-16T15:00:00Z",
        ))
        .await
        .unwrap();
    let (_record, summary) = service
        .submit_and_materialize_async(extfact_envelope(
            tenant_id,
            "ing-async-extfact",
            "node-async",
            "2026-12-16T15:40:00Z",
            json!([{
                "pid": 42,
                "identity": "ps_lstart:async",
                "executable": "/usr/bin/async",
                "ppid": 1
            }]),
        ))
        .await
        .unwrap();
    assert_eq!(summary.extended_fact_count, 1);

    let host = CatalogStore::list_hosts(service.store(), tenant_id, Page::default())
        .unwrap()
        .into_iter()
        .find(|host| host.host_name == "node-async")
        .expect("host");
    let view = TopologyQueryService::new(service.store().clone())
        .host_topology_view_async(host.host_id)
        .await
        .unwrap()
        .expect("host view");
    assert_eq!(view.processes[0].ppid, Some(1));
}
