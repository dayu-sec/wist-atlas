//! 主机云属性的合并口径。
//!
//! 守的是「缺席 ≠ 确认没有」：云侧帧整份替换列表、端侧帧什么都不动。
//! 边界写错就是静默数据丢失 —— 现场表现是「云上明明有内网 IP，台账里是空的」。

use atlas_domain::{HostCloudAttributes, IngestEnvelope, IngestMode, SourceKind, TenantId};
use atlas_storage::{CatalogStore, InMemoryTopologyStore, Page};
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

/// 端侧帧（agentd）：`cloud_instance_id` 是从云元数据服务读到的，与云侧帧相等。
/// **不带任何云侧属性** —— 这正是「不能拿它覆写」的那一帧。
fn edge_envelope(
    ingest_id: &str,
    host_name: &str,
    machine_id: &str,
    tenant_id: TenantId,
) -> IngestEnvelope {
    IngestEnvelope {
        ingest_id: ingest_id.to_string(),
        source_kind: SourceKind::EdgeDiscovery,
        source_name: "wist:agent-01".to_string(),
        ingest_mode: IngestMode::Snapshot,
        tenant_id,
        environment_id: None,
        observed_at: None,
        received_at: Utc::now(),
        payload_ref: None,
        payload_inline: Some(json!({
            "hosts": [{
                "host_name": host_name,
                "machine_id": machine_id,
                "cloud_instance_id": "ins-1",
            }]
        })),
        metadata: Default::default(),
    }
}

fn cloud_host(name: &str, instance_id: &str, extra: Value) -> Value {
    let mut host = json!({
        "host_name": name,
        "cloud_instance_id": instance_id,
        "cloud_account": ACCOUNT,
    });
    if let (Some(target), Some(source)) = (host.as_object_mut(), extra.as_object()) {
        for (key, value) in source {
            target.insert(key.clone(), value.clone());
        }
    }
    json!({ "hosts": [host] })
}

fn ingest(
    service: &TopologyIngestService<InMemoryTopologyStore>,
    envelope: IngestEnvelope,
) -> crate::PipelineRunSummary {
    service.submit_and_materialize(envelope).expect("ingest").1
}

fn cloud_of(
    service: &TopologyIngestService<InMemoryTopologyStore>,
    tenant_id: TenantId,
    host_name: &str,
) -> Option<HostCloudAttributes> {
    CatalogStore::list_hosts(service.store(), tenant_id, Page::default())
        .expect("list hosts")
        .into_iter()
        .find(|host| host.host_name == host_name)
        .expect("host")
        .cloud
}

#[test]
fn a_cloud_frame_replaces_the_observed_lists() {
    // 云主机行总是带完整列表：`publicIps` 从有到无是事实，不是「没观测」。
    let tenant_id = TenantId(Uuid::new_v4());
    let service = TopologyIngestService::new_in_memory();

    ingest(
        &service,
        envelope(
            "frame-1",
            cloud_host(
                "web-01",
                "ins-1",
                json!({
                    "private_ips": ["10.0.1.10"],
                    "public_ips": ["203.0.113.10"],
                    "security_group_ids": ["sg-1"],
                }),
            ),
            tenant_id,
        ),
    );

    ingest(
        &service,
        envelope(
            "frame-2",
            cloud_host(
                "web-01",
                "ins-1",
                json!({
                    "private_ips": ["10.0.1.10", "10.0.1.11"],
                    "public_ips": [],
                    "security_group_ids": [],
                }),
            ),
            tenant_id,
        ),
    );

    let cloud = cloud_of(&service, tenant_id, "web-01").expect("cloud attrs");
    assert_eq!(cloud.private_ips, ["10.0.1.10", "10.0.1.11"]);
    assert!(cloud.public_ips.is_empty(), "解绑公网 IP 后要能清空");
    assert!(cloud.security_group_ids.is_empty());
}

#[test]
fn an_edge_frame_never_wipes_cloud_attributes() {
    // 端侧帧（cloud = None）不能碰云属性：它压根没有这些观测，
    // 覆空就是「agentd 一上报，云上 IP 全没了」。
    let tenant_id = TenantId(Uuid::new_v4());
    let service = TopologyIngestService::new_in_memory();

    ingest(
        &service,
        envelope(
            "cloud-1",
            cloud_host(
                "web-01",
                "ins-1",
                json!({
                    "private_ips": ["10.0.1.10"],
                    "public_ips": ["203.0.113.10"],
                    "region": "ap-guangzhou",
                    "cpu_core_num": 4,
                    "memory_mib": 8192,
                    "tags": [{"key": "env", "value": "prod"}],
                }),
            ),
            tenant_id,
        ),
    );
    let before = cloud_of(&service, tenant_id, "web-01").expect("cloud attrs");
    assert_eq!(before.region.as_deref(), Some("ap-guangzhou"));
    assert_eq!(before.private_ips, ["10.0.1.10"]);

    ingest(
        &service,
        edge_envelope("edge-1", "web-01", "hostname:web-01", tenant_id),
    );

    let after = cloud_of(&service, tenant_id, "web-01").expect("cloud attrs");
    assert_eq!(after, before, "端侧帧不得改动云属性");
}

#[test]
fn tags_stay_three_state_across_frames() {
    // `None` = 未观测，`Some([])` = 确认没有。合成一态会让「这轮没带标签」
    // 变成「标签被删了」。
    let tenant_id = TenantId(Uuid::new_v4());
    let service = TopologyIngestService::new_in_memory();

    ingest(
        &service,
        envelope(
            "tags-1",
            cloud_host(
                "web-01",
                "ins-1",
                json!({ "tags": [{"key": "env", "value": "prod"}] }),
            ),
            tenant_id,
        ),
    );
    assert_eq!(
        cloud_of(&service, tenant_id, "web-01")
            .expect("cloud attrs")
            .tags
            .as_ref()
            .map(Vec::len),
        Some(1)
    );

    // 本帧没带 tags：保留已有值。
    ingest(
        &service,
        envelope(
            "tags-2",
            cloud_host("web-01", "ins-1", json!({ "region": "ap-guangzhou" })),
            tenant_id,
        ),
    );
    assert_eq!(
        cloud_of(&service, tenant_id, "web-01")
            .expect("cloud attrs")
            .tags
            .as_ref()
            .map(Vec::len),
        Some(1),
        "没观测 tags 不等于 tags 被清空"
    );

    // 显式给空数组：确认没有标签。
    ingest(
        &service,
        envelope(
            "tags-3",
            cloud_host("web-01", "ins-1", json!({ "tags": [] })),
            tenant_id,
        ),
    );
    let cloud = cloud_of(&service, tenant_id, "web-01").expect("cloud attrs");
    assert_eq!(cloud.tags.as_ref().map(Vec::len), Some(0));
}

#[test]
fn zero_capacity_stays_unknown_instead_of_becoming_a_real_value() {
    // 采集侧用 0 表示「读不到」（AWS 拿不到内存 / 物理核）。落成 0 会让成本与
    // 容量口径失真，所以这一层也要挡住，不能只靠适配器转换。
    let tenant_id = TenantId(Uuid::new_v4());
    let service = TopologyIngestService::new_in_memory();

    ingest(
        &service,
        envelope(
            "zero-1",
            cloud_host(
                "web-01",
                "ins-1",
                json!({ "cpu_core_num": 0, "memory_mib": 0 }),
            ),
            tenant_id,
        ),
    );

    // 两个字段都只剩「未知」时整份观测是空的 → 不落 `cloud`，也就不会去覆已有值。
    assert!(
        cloud_of(&service, tenant_id, "web-01").is_none(),
        "0 不是真实容量，不能变成一份云属性观测"
    );
}
