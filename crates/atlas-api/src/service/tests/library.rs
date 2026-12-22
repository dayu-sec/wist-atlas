//! 安全相关共享库 → `library_instance` / `library_scan` 的物化与清扫。
//!
//! 必须成立的四件事：
//! 1. 明细落在快照对应主机上，扫描摘要跟着落库；
//! 2. `loaded = unknown` 原样保留（不能退化成 false）；
//! 3. 字段缺席不清扫，`items: []` 才清扫（旧 agentd / 探针不可用 ≠ 没有库）；
//! 4. 找不到主机时一行也不写、不清扫。

use atlas_domain::{
    IngestEnvelope, IngestMode, LibraryCandidate, LibraryInstance, LibraryLoadState,
    LibraryScanCandidate, LibraryScanSummary, SourceKind, TenantId,
};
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

fn frame(ingest_id: &str, tenant_id: TenantId, libraries: Value) -> IngestEnvelope {
    envelope(
        ingest_id,
        tenant_id,
        json!({
            "hosts": [{
                "host_name": "node-s",
                "external_ref": "hostname:node-s"
            }],
            "libraries": libraries
        }),
    )
}

fn scan_object(items: Value) -> Value {
    json!({
        "items": items,
        "count": 1,
        "digest": "sha256:abc",
        "truncated": false,
        "listing_cap": 256,
        "ldconfig_status": "ok",
        "proc_maps_status": "ok",
        "package_index_status": "ok"
    })
}

fn one_row(loaded: &str) -> Value {
    json!([{
        "name": "libssl.so.3",
        "path": "/usr/lib/x86_64-linux-gnu/libssl.so.3",
        "real_path": "/usr/lib/x86_64-linux-gnu/libssl.so.3.0.13",
        "category": "crypto",
        "arch": "x86_64",
        "size_bytes": 733184,
        "package_name": "libssl3t64",
        "version": "3.0.13-0ubuntu3.15",
        "version_source": "package",
        "loaded": loaded,
        "loaded_process_count": 2,
        "loaded_by": ["nginx", "sshd"]
    }])
}

fn libraries_for_host(
    service: &TopologyIngestService<atlas_storage::InMemoryTopologyStore>,
    tenant_id: TenantId,
) -> Vec<LibraryInstance> {
    let host = CatalogStore::list_hosts(service.store(), tenant_id, Page::default())
        .unwrap()
        .into_iter()
        .find(|host| host.host_name == "node-s")
        .expect("host should be materialized");
    SoftwareStore::list_libraries_for_host(service.store(), host.host_id, Page::default()).unwrap()
}

fn scan_for_host(
    service: &TopologyIngestService<atlas_storage::InMemoryTopologyStore>,
    tenant_id: TenantId,
) -> Option<LibraryScanSummary> {
    let host = CatalogStore::list_hosts(service.store(), tenant_id, Page::default())
        .unwrap()
        .into_iter()
        .find(|host| host.host_name == "node-s")?;
    SoftwareStore::get_library_scan(service.store(), host.host_id).unwrap()
}

#[test]
fn libraries_land_on_the_host_with_summary_and_counts() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    let (_record, summary) = service
        .submit_and_materialize(frame("ing-1", tenant_id, scan_object(one_row("true"))))
        .unwrap();

    assert_eq!(summary.library_count, 1);
    assert_eq!(summary.stale_library_count, 0);
    assert_eq!(summary.unresolved_library_count, 0);

    let rows = libraries_for_host(&service, tenant_id);
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.name, "libssl.so.3");
    assert_eq!(row.real_path, "/usr/lib/x86_64-linux-gnu/libssl.so.3.0.13");
    assert_eq!(row.category, "crypto");
    assert_eq!(row.arch.as_deref(), Some("x86_64"));
    assert_eq!(row.size_bytes, Some(733184));
    assert_eq!(row.package_name.as_deref(), Some("libssl3t64"));
    assert_eq!(row.version.as_deref(), Some("3.0.13-0ubuntu3.15"));
    assert_eq!(row.version_source, "package");
    assert_eq!(row.loaded, LibraryLoadState::Loaded);
    assert_eq!(row.loaded_process_count, Some(2));
    assert_eq!(row.loaded_by, vec!["nginx", "sshd"]);
    assert!(row.is_live());

    let scan = scan_for_host(&service, tenant_id).expect("scan summary");
    assert_eq!(scan.count, 1);
    assert_eq!(scan.digest.as_deref(), Some("sha256:abc"));
    assert!(!scan.truncated);
    assert_eq!(scan.listing_cap, Some(256));
    assert_eq!(scan.ldconfig_status, "ok");
    assert_eq!(scan.proc_maps_status, "ok");
    assert_eq!(scan.package_index_status, "ok");
}

#[test]
fn loaded_unknown_is_preserved_and_loaded_by_is_capped_at_eight() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let mut row = one_row("unknown");
    row[0]["loaded_by"] = json!(["p1", "p2", "p3", "p4", "p5", "p6", "p7", "p8", "p9", "p10"]);
    row[0]["loaded_process_count"] = json!(10);

    service
        .submit_and_materialize(frame("ing-1", tenant_id, scan_object(row)))
        .unwrap();

    let rows = libraries_for_host(&service, tenant_id);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].loaded, LibraryLoadState::Unknown);
    assert_eq!(rows[0].loaded_process_count, Some(10));
    assert_eq!(
        rows[0].loaded_by.len(),
        8,
        "列表最多 8 个，完整数量看 count"
    );
}

#[test]
fn an_empty_reported_scan_retires_libraries_but_a_missing_field_does_not() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    service
        .submit_and_materialize(frame("ing-1", tenant_id, scan_object(one_row("false"))))
        .unwrap();
    let first_rows = libraries_for_host(&service, tenant_id);
    assert_eq!(first_rows.len(), 1);
    let library_id = first_rows[0].library_id;
    let first_scan = scan_for_host(&service, tenant_id).expect("scan");

    // 字段缺席 = 旧 agentd / 探针不可用：不清扫，也不覆盖上次摘要。
    let without_field = envelope(
        "ing-2",
        tenant_id,
        json!({ "hosts": [{ "host_name": "node-s" }] }),
    );
    let (_record, summary) = service.submit_and_materialize(without_field).unwrap();
    assert_eq!(summary.stale_library_count, 0);
    assert_eq!(libraries_for_host(&service, tenant_id).len(), 1);
    assert_eq!(scan_for_host(&service, tenant_id), Some(first_scan));

    // 摘要明确报了空列表 = 真的没有命中：清扫。
    let empty_scan = json!({
        "items": [],
        "count": 0,
        "digest": "sha256:empty",
        "truncated": false,
        "listing_cap": 256,
        "ldconfig_status": "ok",
        "proc_maps_status": "ok",
        "package_index_status": "ok"
    });
    let (_record, summary) = service
        .submit_and_materialize(frame("ing-3", tenant_id, empty_scan))
        .unwrap();
    assert_eq!(summary.library_count, 0);
    assert_eq!(summary.stale_library_count, 1);
    assert!(libraries_for_host(&service, tenant_id).is_empty());

    // 退役行不删：按 library_id 仍能查到。
    let retired = SoftwareStore::get_library(service.store(), library_id)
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
            "hosts": [],
            "libraries": scan_object(one_row("true"))
        }),
    );
    let (_record, summary) = service.submit_and_materialize(without_hosts).unwrap();
    assert_eq!(summary.library_count, 0);
    assert_eq!(summary.unresolved_library_count, 1, "归属不明要报出来");
    assert_eq!(summary.stale_library_count, 0);
    assert!(scan_for_host(&service, tenant_id).is_none());
}

#[tokio::test]
async fn async_path_materializes_and_sweeps_the_same_way() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let (_record, summary) = service
        .submit_and_materialize_async(frame("ing-1", tenant_id, scan_object(one_row("true"))))
        .await
        .unwrap();
    assert_eq!(summary.library_count, 1);
    assert_eq!(libraries_for_host(&service, tenant_id).len(), 1);

    let (_record, summary) = service
        .submit_and_materialize_async(frame(
            "ing-2",
            tenant_id,
            json!({
                "items": [],
                "count": 0,
                "digest": "sha256:empty",
                "truncated": false,
                "ldconfig_status": "ok",
                "proc_maps_status": "ok",
                "package_index_status": "ok"
            }),
        ))
        .await
        .unwrap();
    assert_eq!(summary.stale_library_count, 1);
    assert!(libraries_for_host(&service, tenant_id).is_empty());
}

fn two_rows() -> Value {
    let mut rows = one_row("true");
    if let Some(items) = rows.as_array_mut() {
        items.push(json!({
            "name": "libz.so.1",
            "path": "/lib/x86_64-linux-gnu/libz.so.1",
            "category": "compression",
            "package_name": "zlib1g",
            "version": "1:1.3.dfsg-3.1ubuntu2",
            "version_source": "package",
            "loaded": "true"
        }));
    }
    rows
}

#[test]
fn a_truncated_scan_does_not_retire_the_unseen_libraries() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    let (_record, summary) = service
        .submit_and_materialize(frame("ing-1", tenant_id, scan_object(two_rows())))
        .unwrap();
    assert_eq!(summary.library_count, 2);

    // 第二帧：摘要说总共 3 条但被截断，只带了 1 条明细。
    // 没列出来的 libz 不能被标退役（中心只拿到了子集）。
    let truncated = json!({
        "items": one_row("true"),
        "count": 3,
        "digest": "sha256:truncated",
        "truncated": true,
        "listing_cap": 2,
        "ldconfig_status": "ok",
        "proc_maps_status": "ok",
        "package_index_status": "ok"
    });
    let (_record, summary) = service
        .submit_and_materialize(frame("ing-2", tenant_id, truncated))
        .unwrap();
    assert_eq!(summary.library_count, 1);
    assert_eq!(summary.stale_library_count, 0, "截断时不能清扫");
    let rows = libraries_for_host(&service, tenant_id);
    assert_eq!(rows.len(), 2, "两条都还活着");
    assert!(rows.iter().all(|row| row.is_live()));
    let scan = scan_for_host(&service, tenant_id).expect("scan");
    assert!(scan.truncated);
    assert_eq!(scan.count, 3);
}

#[test]
fn a_count_larger_than_the_received_items_also_disables_the_sweep() {
    // 即使 `truncated` 没写，`count > items 数` 也说明中心没拿到全集。
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    service
        .submit_and_materialize(frame("ing-1", tenant_id, scan_object(two_rows())))
        .unwrap();

    let partial = json!({
        "items": one_row("true"),
        "count": 2,
        "digest": "sha256:partial",
        "truncated": false,
        "ldconfig_status": "ok",
        "proc_maps_status": "ok",
        "package_index_status": "ok"
    });
    let (_record, summary) = service
        .submit_and_materialize(frame("ing-2", tenant_id, partial))
        .unwrap();
    assert_eq!(summary.stale_library_count, 0);
    assert_eq!(libraries_for_host(&service, tenant_id).len(), 2);
}

#[test]
fn a_candidate_failing_materialization_disables_the_sweep_for_the_whole_frame() {
    // ingest 之前就把缺名/缺路径的行挡掉了；这里直接打物化层，守住 all_planned 闸门。
    use crate::service::materialize::materialize_libraries;

    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    service
        .submit_and_materialize(frame("ing-1", tenant_id, scan_object(two_rows())))
        .unwrap();

    let bad = LibraryCandidate {
        tenant_id,
        source_kind: SourceKind::EdgeDiscovery,
        host_name: Some("node-s".to_string()),
        machine_id: None,
        name: "   ".to_string(),
        path: "/lib/libssl.so.3".to_string(),
        real_path: None,
        category: "crypto".to_string(),
        arch: None,
        size_bytes: None,
        package_name: None,
        version: None,
        version_source: "unknown".to_string(),
        loaded: LibraryLoadState::Unknown,
        loaded_process_count: None,
        loaded_by: Vec::new(),
    };
    let good = LibraryCandidate {
        name: "libssl.so.3".to_string(),
        path: "/usr/lib/x86_64-linux-gnu/libssl.so.3".to_string(),
        real_path: Some("/usr/lib/x86_64-linux-gnu/libssl.so.3.0.13".to_string()),
        ..bad.clone()
    };
    let catalog = crate::service::materialize::hydrate_catalog(service.store(), tenant_id).unwrap();
    let sweep = materialize_libraries(
        service.store(),
        &catalog,
        vec![good, bad],
        Some(LibraryScanCandidate {
            tenant_id,
            host_name: Some("node-s".to_string()),
            machine_id: None,
            count: 2,
            digest: Some("sha256:x".to_string()),
            truncated: false,
            listing_cap: Some(256),
            ldconfig_status: "ok".to_string(),
            proc_maps_status: "ok".to_string(),
            package_index_status: "ok".to_string(),
        }),
        true,
        Some("node-s"),
        None,
        Utc::now(),
    )
    .unwrap();
    assert_eq!(sweep.materialized, 1);
    assert_eq!(sweep.unresolved, 1);
    assert_eq!(sweep.stale, 0, "有一条映射失败就不能清扫");
    assert_eq!(
        libraries_for_host(&service, tenant_id).len(),
        2,
        "另一条不能被误标退役"
    );
}
