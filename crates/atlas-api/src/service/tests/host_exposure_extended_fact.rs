use std::collections::BTreeMap;

use atlas_domain::{IngestEnvelope, IngestMode, ObservedAt, SourceKind, TenantId};
use atlas_storage::{CatalogStore, Page, RuntimeStore};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::TopologyIngestService;
use crate::query::TopologyQueryService;

fn parse_time(raw: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(raw)
        .unwrap()
        .with_timezone(&Utc)
}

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
        received_at: parse_time("2026-12-26T06:00:00Z"),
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

fn exposure_envelope(
    tenant_id: TenantId,
    ingest_id: &str,
    host_name: &str,
    observed_at: &str,
    payload: Value,
) -> IngestEnvelope {
    let mut body = json!({
        "schema": "wist.extfact.exposure/v1",
        "observed_at": observed_at,
        "command_id": format!("cmd-{ingest_id}"),
        "topic": "exposure",
        "host": {
            "host_name": host_name,
            "machine_id": format!("hostname:{host_name}"),
        },
    });
    if let (Some(target), Some(extra)) = (body.as_object_mut(), payload.as_object()) {
        for (key, value) in extra {
            target.insert(key.clone(), value.clone());
        }
    }
    IngestEnvelope {
        ingest_id: ingest_id.to_string(),
        source_kind: SourceKind::EdgeDiscovery,
        source_name: "wist:agent-01".to_string(),
        ingest_mode: IngestMode::Snapshot,
        tenant_id,
        environment_id: None,
        observed_at: Some(ObservedAt(parse_time(observed_at))),
        received_at: parse_time("2026-12-26T06:30:00Z"),
        payload_ref: None,
        payload_inline: Some(body),
        metadata: BTreeMap::from([("schema".to_string(), "atlas.in.extfact.v1".to_string())]),
    }
}

fn full_payload() -> Value {
    json!({
        "network_exposure_level": 1,
        "threat_level": "medium",
        "listeners": [
            {
                "proto": "tcp",
                "address": "0.0.0.0",
                "port": 443,
                "bind_scope": "all",
                "uid": 0,
                "pids": [1234],
                "process_names": ["nginx"]
            },
            {
                "proto": "udp",
                "address": "127.0.0.53",
                "port": 53,
                "bind_scope": "loopback"
            }
        ],
        "reachability": [{
            "vantage_id": "internal-X4",
            "vantage_kind": "internal",
            "lighthouse_id": "internal-X4",
            "proto": "tcp",
            "family": "v4",
            "port": 443,
            "outcome": "reachable",
            "observed_source_ip": "192.168.97.1",
            "egress_attribution": "direct_interface",
            "binding_outcome": "verified",
            "binding_port": 18443
        }]
    })
}

#[test]
fn exposure_extfact_is_stored_for_existing_host_and_shown_in_view() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let host = seed_host(&service, tenant_id, "node-exposure");

    let (_record, summary) = service
        .submit_and_materialize(exposure_envelope(
            tenant_id,
            "ing-exposure-1",
            "node-exposure",
            "2026-12-26T06:13:37Z",
            full_payload(),
        ))
        .unwrap();
    assert_eq!(summary.extended_fact_count, 1);
    assert_eq!(summary.unresolved_extended_fact_count, 0);
    // 扩展事实不参与 discovery 清扫 / 不计主机数。
    assert_eq!(summary.host_count, 0);
    assert_eq!(summary.stale_process_count, 0);
    assert_eq!(summary.stale_endpoint_count, 0);

    let hosts = CatalogStore::list_hosts(service.store(), tenant_id, Page::default()).unwrap();
    assert_eq!(hosts.len(), 1, "扩展事实不能新建主机");

    let view = TopologyQueryService::new(service.store().clone())
        .host_topology_view(host.host_id)
        .expect("query")
        .expect("host view");
    let fact = view.exposure_fact.expect("exposure fact");
    assert_eq!(fact.host_id, host.host_id);
    assert_eq!(fact.tenant_id, tenant_id);
    assert_eq!(fact.network_exposure_level, Some(1));
    assert_eq!(fact.threat_level, "medium");
    assert_eq!(fact.topic, "exposure");
    assert_eq!(fact.command_id, "cmd-ing-exposure-1");
    assert_eq!(fact.observed_at.0, parse_time("2026-12-26T06:13:37Z"));
    assert_eq!(fact.listeners.len(), 2);
    assert_eq!(fact.listeners[0].port, 443);
    assert_eq!(fact.listeners[0].pids, vec![1234]);
    assert_eq!(fact.listeners[1].bind_scope, "loopback");
    assert_eq!(fact.reachability.len(), 1);
    assert_eq!(fact.reachability[0].binding_port, Some(18443));

    // 存储层直接读同口径。
    let stored = RuntimeStore::get_host_exposure_extended_fact(service.store(), host.host_id)
        .unwrap()
        .expect("stored exposure fact");
    assert_eq!(stored, fact);
}

#[test]
fn exposure_extfact_for_unknown_host_is_unresolved_and_creates_no_host() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    let (_record, summary) = service
        .submit_and_materialize(exposure_envelope(
            tenant_id,
            "ing-exposure-unknown",
            "node-ghost",
            "2026-12-26T06:13:37Z",
            full_payload(),
        ))
        .unwrap();
    assert_eq!(summary.extended_fact_count, 0);
    assert_eq!(summary.unresolved_extended_fact_count, 1);
    let hosts = CatalogStore::list_hosts(service.store(), tenant_id, Page::default()).unwrap();
    assert!(hosts.is_empty(), "扩展事实不能新建主机");
}

#[test]
fn older_exposure_fact_does_not_overwrite_newer_one() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let host = seed_host(&service, tenant_id, "node-exposure");

    service
        .submit_and_materialize(exposure_envelope(
            tenant_id,
            "ing-exposure-new",
            "node-exposure",
            "2026-12-26T06:13:37Z",
            full_payload(),
        ))
        .unwrap();
    service
        .submit_and_materialize(exposure_envelope(
            tenant_id,
            "ing-exposure-old",
            "node-exposure",
            "2026-12-25T00:00:00Z",
            json!({
                "threat_level": "unknown",
                "listeners": [],
                "reachability": []
            }),
        ))
        .unwrap();

    let view = TopologyQueryService::new(service.store().clone())
        .host_topology_view(host.host_id)
        .unwrap()
        .unwrap();
    let fact = view.exposure_fact.expect("exposure fact");
    assert_eq!(
        fact.command_id, "cmd-ing-exposure-new",
        "旧观测不能覆盖新事实"
    );
    assert_eq!(fact.threat_level, "medium");
}

#[tokio::test]
async fn exposure_extfact_async_path_stores_the_same_fact() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let host = seed_host(&service, tenant_id, "node-exposure");

    let (_record, summary) = service
        .submit_and_materialize_async(exposure_envelope(
            tenant_id,
            "ing-exposure-async",
            "node-exposure",
            "2026-12-26T06:13:37Z",
            full_payload(),
        ))
        .await
        .unwrap();
    assert_eq!(summary.extended_fact_count, 1);
    assert_eq!(summary.unresolved_extended_fact_count, 0);

    let view = TopologyQueryService::new(service.store().clone())
        .host_topology_view_async(host.host_id)
        .await
        .unwrap()
        .unwrap();
    let fact = view.exposure_fact.expect("exposure fact");
    assert_eq!(fact.command_id, "cmd-ing-exposure-async");
    assert_eq!(fact.listeners.len(), 2);
    assert_eq!(fact.reachability.len(), 1);
}
