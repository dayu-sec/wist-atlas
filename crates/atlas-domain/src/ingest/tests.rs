use chrono::Utc;
use orion_error::reason::ErrorIdentityProvider;
use serde_json::json;
use uuid::Uuid;

use crate::TenantId;

use super::{AtlasInputEnvelope, AtlasInputMode, IngestEnvelope, IngestMode, SourceKind};

#[test]
fn atlas_input_accepts_extfact_family() {
    let input: AtlasInputEnvelope = serde_json::from_value(json!({
        "schema": "atlas.in.extfact.v1",
        "source": {
            "system": "wist",
            "producer": "agent-01",
            "tenant": "demo"
        },
        "collect": {
            "mode": "snapshot",
            "snap_id": "extfact:cmd-1",
            "observed_at": "2026-12-16T15:40:00Z"
        },
        "payload": {
            "topic": "process",
            "command_id": "cmd-1",
            "host": { "host_name": "node-02" },
            "processes": []
        }
    }))
    .unwrap();

    input.validate().unwrap();
    assert_eq!(input.schema_family(), Some("extfact"));
    assert_eq!(input.source_kind(), crate::SourceKind::EdgeDiscovery);
    let envelope = input.into_ingest_envelope(TenantId(Uuid::new_v4()), None, Utc::now());
    assert!(envelope.is_extfact());
}

#[test]
fn atlas_input_validate_accepts_target_snapshot() {
    let input: AtlasInputEnvelope = serde_json::from_value(json!({
        "schema": "atlas.in.edge.v1",
        "source": {
            "system": "warp-insight",
            "producer": "agent-01",
            "tenant": "demo",
            "env": "prod"
        },
        "collect": {
            "mode": "snapshot",
            "snap_id": "snap-001",
            "observed_at": "2026-04-26T02:20:30Z"
        },
        "payload": {
            "hosts": []
        }
    }))
    .unwrap();

    input.validate().unwrap();
    assert_eq!(input.schema_family(), Some("edge"));
    assert!(matches!(input.collect.mode, AtlasInputMode::Snapshot));
}

#[test]
fn atlas_input_accepts_legacy_dayu_schema_prefix() {
    // 兼容别名：旧 `dayu.in.*` 仍可解析，避免升级时把在路上的数据整批拒掉。
    let input: AtlasInputEnvelope = serde_json::from_value(json!({
        "schema": "dayu.in.edge.v1",
        "source": {
            "system": "warp-insight",
            "producer": "agent-01",
            "tenant": "demo",
            "env": "prod"
        },
        "collect": {
            "mode": "snapshot",
            "snap_id": "snap-001",
            "observed_at": "2026-04-26T02:20:30Z"
        },
        "payload": {
            "hosts": []
        }
    }))
    .unwrap();

    input.validate().unwrap();
    assert_eq!(input.schema_family(), Some("edge"));
}

#[test]
fn atlas_input_rejects_snapshot_without_snap_id() {
    let input: AtlasInputEnvelope = serde_json::from_value(json!({
        "schema": "atlas.in.edge.v1",
        "source": {
            "system": "warp-insight",
            "producer": "agent-01",
            "tenant": "demo"
        },
        "collect": {
            "mode": "snapshot",
            "observed_at": "2026-04-26T02:20:30Z"
        },
        "payload": {}
    }))
    .unwrap();

    let err = input.validate().unwrap_err();
    assert_eq!(err.reason().stable_code(), "biz.atlas.domain.field_missing");
    assert!(
        err.detail()
            .as_deref()
            .is_some_and(|detail| detail.contains("collect.snap_id"))
    );
}

#[test]
fn atlas_input_uses_standard_snapshot_idempotency_key_as_ingest_id() {
    let input: AtlasInputEnvelope = serde_json::from_value(json!({
        "schema": "atlas.in.edge.v1",
        "source": {
            "system": "warp-insight",
            "producer": "agent-01",
            "tenant": "demo",
            "env": "prod"
        },
        "collect": {
            "mode": "snapshot",
            "snap_id": "snap-001",
            "observed_at": "2026-04-26T02:20:30Z"
        },
        "payload": {}
    }))
    .unwrap();

    let ingest = input.into_ingest_envelope(TenantId(Uuid::new_v4()), None, Utc::now());

    assert_eq!(
        ingest.ingest_id,
        "atlas.in.edge.v1:warp-insight:agent-01:demo:prod:snap-001"
    );
    assert_eq!(
        ingest.metadata.get("idempotency_key").map(String::as_str),
        Some("atlas.in.edge.v1:warp-insight:agent-01:demo:prod:snap-001")
    );
}

#[test]
fn atlas_input_accepts_short_source_aliases_and_numeric_res_ver() {
    let input: AtlasInputEnvelope = serde_json::from_value(json!({
        "schema": "atlas.in.edge.v1",
        "source": {
            "kind": "edge",
            "system": "warp-insight",
            "producer": "agent-local-01",
            "tenant_ref": "tenant-demo",
            "env_ref": "office"
        },
        "collect": {
            "mode": "snapshot",
            "snap_id": "edge-snap-local-01",
            "observed_at": "2026-05-12T03:16:04Z",
            "collected_at": "2026-05-12T03:16:05Z",
            "res_ver": 4
        },
        "payload": {
            "host_name": "local-host"
        }
    }))
    .unwrap();

    input.validate().unwrap();
    assert_eq!(input.source.tenant, "tenant-demo");
    assert_eq!(input.source.env.as_deref(), Some("office"));
    assert_eq!(input.collect.res_ver.as_deref(), Some("4"));
    assert_eq!(
        input.idempotency_key(),
        "atlas.in.edge.v1:warp-insight:agent-local-01:tenant-demo:office:edge-snap-local-01"
    );
}

/// 完整性声明是「能不能拿缺席当删除证据」的唯一开关。
#[test]
fn coverage_must_be_account_and_complete_to_be_authoritative() {
    let build = |coverage: serde_json::Value| -> AtlasInputEnvelope {
        serde_json::from_value(json!({
            "schema": "atlas.in.inventory.v1",
            "source": {
                "system": "wist-harvest",
                "producer": "tencent-cloud-prod",
                "tenant": "demo"
            },
            "collect": {
                "mode": "snapshot",
                "snap_id": "snap-1",
                "coverage": coverage
            },
            "payload": { "hosts": [] }
        }))
        .unwrap()
    };

    let declarations = |input: AtlasInputEnvelope| -> (bool, bool) {
        let authoritative = input
            .collect
            .coverage
            .as_ref()
            .is_some_and(|coverage| coverage.is_authoritative());
        let envelope = input.into_ingest_envelope(TenantId(Uuid::new_v4()), None, Utc::now());
        (authoritative, envelope.declares_full_account_coverage())
    };

    assert_eq!(
        declarations(build(
            json!({"scope": "account", "complete": true, "account": "tencent:1300000000"})
        )),
        (true, true)
    );
    assert_eq!(
        declarations(build(json!({"scope": "partial", "complete": true}))),
        (false, false),
        "手写地域子集：没有它什么也不证明"
    );
    assert_eq!(
        declarations(build(json!({"scope": "account", "complete": false}))),
        (false, false),
        "采集器自己说没采全"
    );
    assert_eq!(
        declarations(build(
            json!({"scope": "account", "complete": true, "account": "  "})
        )),
        (false, false),
        "没有账号键就不知道该扫哪些主机，不能当证据"
    );
    // 没声明 = 什么也没说。老采集器/端侧都走这条路。
    assert_eq!(declarations(build(json!(null))), (false, false));
}

#[test]
fn reported_for_sweep_gates_each_type_and_falls_back_for_legacy_frames() {
    let mut env = IngestEnvelope {
        ingest_id: "id".into(),
        source_kind: SourceKind::ExternalSync,
        source_name: "wist-harvest:tencent-cloud-prod".into(),
        ingest_mode: IngestMode::Snapshot,
        tenant_id: TenantId(Uuid::new_v4()),
        environment_id: None,
        observed_at: None,
        received_at: Utc::now(),
        payload_ref: None,
        payload_inline: None,
        metadata: Default::default(),
    };
    env.metadata
        .insert("collect.coverage.scope".into(), "account".into());
    env.metadata
        .insert("collect.coverage.complete".into(), "false".into());
    env.metadata.insert(
        "collect.coverage.account".into(),
        "tencent:1300000000".into(),
    );
    env.metadata.insert(
        "collect.coverage.type_states".into(),
        json!({
            "host": {"state": "complete"},
            "network_interface": {"state": "partial", "completed_items": 1, "failed_items": 1},
            "security_group": {"state": "skipped"}
        })
        .to_string(),
    );

    assert!(env.reported_for_sweep("host", true));
    assert!(!env.reported_for_sweep("host", false));
    assert!(!env.reported_for_sweep("network_interface", true));
    assert!(!env.reported_for_sweep("security_group", true));
    assert!(!env.reported_for_sweep("elastic_ip", true));

    // 手工/非 snapshot 都不触发清扫，即使 host 标注 complete。
    let mut not_snapshot = env.clone();
    not_snapshot.ingest_mode = IngestMode::BatchUpsert;
    assert!(!not_snapshot.reported_for_sweep("host", true));

    // 旧快照无 type_states：回退到 scope=account && complete=true && account 存在。
    let mut legacy = env.clone();
    legacy.metadata.remove("collect.coverage.type_states");
    legacy
        .metadata
        .insert("collect.coverage.complete".into(), "true".into());
    assert!(legacy.reported_for_sweep("host", true));
    legacy
        .metadata
        .insert("collect.coverage.complete".into(), "false".into());
    assert!(!legacy.reported_for_sweep("host", true));
}
