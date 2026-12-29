//! 治理软件 → `software_instance` 的物化与快照替换清扫。
//!
//! 四件事必须成立，否则软件资产会「看起来有、其实是错的」：
//! 1. 行能落到快照里的那台主机上，并且身份状态是 `identity_missing`（本期不采 hash）；
//! 2. 有一条候选映射不了时，**本帧不清扫** —— 否则那条对应的存量行会被误标成「卸载了」；
//! 3. 字段缺席不清扫，空数组才清扫（旧 agentd 不支持这个字段）；
//! 4. 帧里没有主机时一行也不写，且不清扫（归属不明确时宁可不标）。

use atlas_domain::{IngestEnvelope, IngestMode, SourceKind, TenantId};
use atlas_storage::{CatalogStore, Page, SoftwareStore};
use chrono::Utc;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::TopologyIngestService;

fn envelope(ingest_id: &str, tenant_id: TenantId, payload: Value) -> IngestEnvelope {
    IngestEnvelope {
        ingest_id: ingest_id.to_string(),
        source_kind: SourceKind::EdgeDiscovery,
        source_name: "wist:agent-s".to_string(),
        ingest_mode: IngestMode::Snapshot,
        tenant_id,
        environment_id: None,
        observed_at: None,
        received_at: Utc::now(),
        payload_ref: None,
        payload_inline: Some(payload),
        metadata: Default::default(),
    }
}

/// 一帧「一台主机 + 一份软件清单」。
///
/// 主机**只给 `host_name`、不给 `machine_id`**：软件行的归属必须能靠名字解析出来
/// （`host_name` 才是正名，`hostname` 只是兼容别名）。
fn frame(ingest_id: &str, tenant_id: TenantId, software: Value) -> IngestEnvelope {
    envelope(
        ingest_id,
        tenant_id,
        json!({
            "hosts": [{
                "host_name": "node-s",
                "external_ref": "hostname:node-s"
            }],
            "software": software
        }),
    )
}

fn one_row(anchor_kind: &str, anchor_value: &str) -> Value {
    json!([{
        "anchor_kind": anchor_kind,
        "anchor_value": anchor_value,
        "executable": "/usr/sbin/nginx",
        "package_name": "nginx",
        "product_id": "nginx",
        "version": "1.24",
        "source": "path_package",
        "roles": ["exposed_service"],
        "reasons": ["listener"]
    }])
}

fn software_for_host(
    service: &TopologyIngestService<atlas_storage::InMemoryTopologyStore>,
    tenant_id: TenantId,
) -> Vec<atlas_domain::SoftwareInstance> {
    let host = CatalogStore::list_hosts(service.store(), tenant_id, Page::default())
        .unwrap()
        .into_iter()
        .find(|host| host.host_name == "node-s")
        .expect("host should be materialized");
    SoftwareStore::list_instances_for_host(service.store(), host.host_id, Page::default()).unwrap()
}

#[test]
fn software_lands_on_the_host_and_is_counted_in_the_summary() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    let (_record, summary) = service
        .submit_and_materialize(frame(
            "ing-1",
            tenant_id,
            one_row("systemd_unit", "nginx.service"),
        ))
        .unwrap();

    assert_eq!(summary.software_count, 1);
    assert_eq!(summary.stale_software_count, 0);
    assert_eq!(summary.unresolved_software_count, 0);

    let rows = software_for_host(&service, tenant_id);
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.anchor_kind.as_str(), "systemd_unit");
    assert_eq!(row.anchor_value, "nginx.service");
    assert_eq!(row.claimed_package_name.as_deref(), Some("nginx"));
    assert_eq!(row.claimed_product_id.as_deref(), Some("nginx"));
    assert_eq!(row.claimed_version.as_deref(), Some("1.24"));
    // 本期不采 hash：允许没有 ID，但不许假装有。
    assert!(row.current_artifact_id.is_none());
    assert_eq!(row.status.as_str(), "identity_missing");
    assert!(row.identity_missing_reason.is_some());
    assert!(row.is_live());
}

#[test]
fn an_unmapped_candidate_disables_the_sweep_for_the_whole_frame() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    // 第一帧：正常落一行。
    let (_record, summary) = service
        .submit_and_materialize(frame(
            "ing-1",
            tenant_id,
            one_row("systemd_unit", "nginx.service"),
        ))
        .unwrap();
    assert_eq!(summary.software_count, 1);

    // 第二帧：多了一行 atlas 不认识的锚点（比如新 agentd 加了 anchor 变体）。
    let second = frame(
        "ing-2",
        tenant_id,
        json!([
            {
                "anchor_kind": "systemd_unit",
                "anchor_value": "redis.service",
                "package_name": "redis",
                "version": "7.2",
                "roles": ["middleware"],
                "reasons": ["governance_class"]
            },
            {
                "anchor_kind": "future_anchor",
                "anchor_value": "whatever",
                "package_name": "mystery",
                "version": "1",
                "roles": ["middleware"],
                "reasons": ["governance_class"]
            }
        ]),
    );
    let (_record, summary) = service.submit_and_materialize(second).unwrap();

    assert_eq!(summary.software_count, 1, "认识的那行照常写");
    assert_eq!(summary.unresolved_software_count, 1);
    assert_eq!(
        summary.stale_software_count, 0,
        "有一条映射失败就不能清扫：否则 nginx 会被误标成卸载"
    );

    let rows = software_for_host(&service, tenant_id);
    assert_eq!(rows.len(), 2, "nginx 必须还活着");
    assert!(rows.iter().all(|row| row.is_live()));
}

#[test]
fn a_candidate_with_only_unknown_roles_and_reasons_is_unmapped() {
    // 角色与理由都认不出 = 这条在中心没有语义，不能猜。同样关掉本帧清扫。
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    service
        .submit_and_materialize(frame(
            "ing-1",
            tenant_id,
            one_row("systemd_unit", "nginx.service"),
        ))
        .unwrap();

    let second = frame(
        "ing-2",
        tenant_id,
        json!([{
            "anchor_kind": "systemd_unit",
            "anchor_value": "nginx.service",
            "roles": ["nonsense"],
            "reasons": ["nonsense"]
        }]),
    );
    let (_record, summary) = service.submit_and_materialize(second).unwrap();

    assert_eq!(summary.software_count, 0);
    assert_eq!(summary.unresolved_software_count, 1);
    assert_eq!(summary.stale_software_count, 0);
    assert_eq!(software_for_host(&service, tenant_id).len(), 1);
}

#[test]
fn an_empty_reported_list_retires_software_but_a_missing_field_does_not() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    service
        .submit_and_materialize(frame(
            "ing-1",
            tenant_id,
            one_row("systemd_unit", "nginx.service"),
        ))
        .unwrap();
    assert_eq!(software_for_host(&service, tenant_id).len(), 1);

    // 字段缺席 = 旧 agentd / 没采：不清扫。
    let without_field = envelope(
        "ing-2",
        tenant_id,
        json!({ "hosts": [{ "host_name": "node-s" }] }),
    );
    let (_record, summary) = service.submit_and_materialize(without_field).unwrap();
    assert_eq!(summary.stale_software_count, 0);
    assert_eq!(software_for_host(&service, tenant_id).len(), 1);

    // 空数组 = 真的没有：清扫。
    let empty = envelope(
        "ing-3",
        tenant_id,
        json!({ "hosts": [{ "host_name": "node-s" }], "software": [] }),
    );
    let (_record, summary) = service.submit_and_materialize(empty).unwrap();
    assert_eq!(summary.software_count, 0);
    assert_eq!(summary.stale_software_count, 1);
    assert!(software_for_host(&service, tenant_id).is_empty());

    // 退役行不删：历史仍按 anchor 查得到。
    let host = CatalogStore::list_hosts(service.store(), tenant_id, Page::default())
        .unwrap()
        .into_iter()
        .find(|host| host.host_name == "node-s")
        .unwrap();
    let retired = SoftwareStore::get_instance_by_anchor(
        service.store(),
        host.host_id,
        &atlas_domain::AnchorKey::new(atlas_domain::AnchorKind::SystemdUnit, "nginx.service"),
    )
    .unwrap()
    .expect("退役行应保留");
    assert!(!retired.is_live());
}

#[test]
fn a_frame_without_hosts_writes_nothing_and_does_not_sweep() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    let without_hosts = envelope(
        "ing-1",
        tenant_id,
        json!({
            "software": [{
                "anchor_kind": "systemd_unit",
                "anchor_value": "nginx.service",
                "package_name": "nginx",
                "version": "1.24",
                "roles": ["middleware"],
                "reasons": ["governance_class"]
            }]
        }),
    );
    let (_record, summary) = service.submit_and_materialize(without_hosts).unwrap();

    assert_eq!(summary.software_count, 0);
    assert_eq!(summary.unresolved_software_count, 1, "归属不明要报出来");
    assert_eq!(summary.stale_software_count, 0);
}
