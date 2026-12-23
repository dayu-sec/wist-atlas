//! 云侧网络结构：VPC → `NetworkDomain`、子网 → `NetworkSegment`、主机 → 子网。
//!
//! 三条规矩（都是踩过的）：
//!
//! 1. **域/段必须能独立落地**：云侧 VPC/子网没有 `machine_id`/`host_name`，
//!    以前「解析不到主机就整段跳过」，等于云上网络结构一行都没入库。
//! 2. **VPC 不是网段**：塞进 `network_segments[]` 只能靠 CIDR 猜归属；VPC 是地址空间。
//! 3. **主机找子网：先认 `SubnetId`，再按 CIDR 包含（最长前缀）兜底**。

use atlas_domain::{IngestEnvelope, IngestMode, NetworkDomainKind, SourceKind, TenantId};
use atlas_storage::{CatalogStore, Page, RuntimeStore};
use chrono::Utc;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::TopologyIngestService;

fn envelope(ingest_id: &str, payload: Value, tenant_id: TenantId) -> IngestEnvelope {
    IngestEnvelope {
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
    }
}

fn ingest(
    service: &TopologyIngestService<atlas_storage::InMemoryTopologyStore>,
    ingest_id: &str,
    payload: Value,
    tenant_id: TenantId,
) {
    service
        .submit_and_materialize(envelope(ingest_id, payload, tenant_id))
        .expect("ingest");
}

/// 指定 `source_name` 的帧：`ingest_scope` 由它构成，这是「不同主机不同 scope」的由来。
fn ingest_from(
    service: &TopologyIngestService<atlas_storage::InMemoryTopologyStore>,
    source_name: &str,
    ingest_id: &str,
    payload: Value,
    tenant_id: TenantId,
) {
    let mut envelope = envelope(ingest_id, payload, tenant_id);
    envelope.source_name = source_name.to_string();
    service.submit_and_materialize(envelope).expect("ingest");
}

/// 账号级完整快照声明 —— 退役的唯一合法入场券。
fn declare_full_account_coverage(envelope: &mut IngestEnvelope, account: &str) {
    envelope
        .metadata
        .insert("collect.coverage.scope".to_string(), "account".to_string());
    envelope
        .metadata
        .insert("collect.coverage.complete".to_string(), "true".to_string());
    envelope
        .metadata
        .insert("collect.coverage.account".to_string(), account.to_string());
}

/// 一帧云侧网络快照（段/域都带账号）。
fn cloud_network_payload() -> Value {
    let mut payload = vpc("prod-a", "10.0.1.0/24");
    payload["network_segments"][0]["cloud_account"] = json!("tencent:a");
    payload["network_domains"][0]["cloud_account"] = json!("tencent:a");
    payload
}

/// 生产路径是 **async**（`atlas-wist-ingest`、HTTP 写入都是），sync 只给 CLI 用。
/// 两条路径各写一份代码，只改一边就会出真事故：真账号 smoke 子网一行都没带
/// `cloud_account` / `ingest_scope`，退役清扫对它永远失效。
#[tokio::test]
async fn the_async_path_writes_the_same_network_presence_as_the_sync_path() {
    let tenant_id = TenantId(Uuid::new_v4());

    let sync_service = TopologyIngestService::new_in_memory();
    let mut sync_envelope = envelope("ing-1", cloud_network_payload(), tenant_id);
    declare_full_account_coverage(&mut sync_envelope, "tencent:a");
    sync_service
        .submit_and_materialize(sync_envelope)
        .expect("sync ingest");

    let async_service = TopologyIngestService::new_in_memory();
    let mut async_envelope = envelope("ing-1", cloud_network_payload(), tenant_id);
    declare_full_account_coverage(&mut async_envelope, "tencent:a");
    async_service
        .submit_and_materialize_async(async_envelope)
        .await
        .expect("async ingest");

    let from_sync = segments(&sync_service, tenant_id);
    let from_async = segments(&async_service, tenant_id);
    assert_eq!(from_sync.len(), 1);
    assert_eq!(from_async.len(), 1);
    // 不比对 `created_at` / `updated_at`：两边各自 `Utc::now()`，微秒级天然不同。
    // 其余每个字段（尤其是 presence 和身份）都必须一样。
    let shape = |segment: &atlas_domain::NetworkSegment| {
        (
            segment.network_segment_id,
            segment.tenant_id,
            segment.network_domain_id,
            segment.external_ref.clone(),
            segment.name.clone(),
            segment.cidr.clone(),
            segment.cloud_account.clone(),
            segment.stale_at,
            segment.miss_count,
            segment.ingest_scope.clone(),
        )
    };
    assert_eq!(
        shape(&from_async[0]),
        shape(&from_sync[0]),
        "sync / async 落库的段必须逐字段一致（生产走 async，sync 只给 CLI）"
    );

    // 不依赖「两边一样」这个间接证据：直接钉住真正决定退役的字段。
    assert_eq!(
        from_async[0].cloud_account.as_deref(),
        Some("tencent:a"),
        "段不带账号键，退役清扫的账号闸会把它整批跳过"
    );
    assert!(
        from_async[0].ingest_scope.is_some(),
        "ingest_scope 是诊断「这一行最后是谁写的」的唯一线索"
    );
    assert_eq!(from_async[0].miss_count, 0);
    assert!(from_async[0].stale_at.is_none());
}

/// 退役必须两条路径都成立 —— 光「写得一样」不够，行为也得一样。
#[tokio::test]
async fn the_async_path_also_retires_a_deleted_subnet() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    let mut first = envelope("ing-1", cloud_network_payload(), tenant_id);
    declare_full_account_coverage(&mut first, "tencent:a");
    service
        .submit_and_materialize_async(first)
        .await
        .expect("ingest");

    let mut per_round = Vec::new();
    for round in 0..crate::service::materialize::NETWORK_RETIRE_AFTER_COMPLETE_SNAPSHOTS {
        let mut missing = envelope(
            &format!("ing-miss-{round}"),
            json!({ "network_segments": [], "network_domains": [], "hosts": [] }),
            tenant_id,
        );
        declare_full_account_coverage(&mut missing, "tencent:a");
        let summary = service
            .submit_and_materialize_async(missing)
            .await
            .expect("ingest")
            .1;
        per_round.push(summary.stale_network_segment_count);
    }

    assert_eq!(
        per_round.iter().sum::<u64>(),
        1,
        "async 路径也要在达到阈值时退一次：{per_round:?}"
    );
    let rows = segments(&service, tenant_id);
    assert_eq!(rows.len(), 1, "退役不删行");
    assert!(rows[0].stale_at.is_some(), "async 路径也要能退休");
}

fn segments(
    service: &TopologyIngestService<atlas_storage::InMemoryTopologyStore>,
    tenant_id: TenantId,
) -> Vec<atlas_domain::NetworkSegment> {
    CatalogStore::list_network_segments(service.store(), tenant_id, Page::default())
        .expect("list segments")
}

fn assocs(
    service: &TopologyIngestService<atlas_storage::InMemoryTopologyStore>,
    host_id: Uuid,
) -> Vec<atlas_domain::HostNetAssoc> {
    RuntimeStore::list_host_net_assocs(service.store(), host_id, Page::default())
        .expect("list assocs")
}

fn host_id(
    service: &TopologyIngestService<atlas_storage::InMemoryTopologyStore>,
    tenant_id: TenantId,
    name: &str,
) -> Uuid {
    CatalogStore::list_hosts(service.store(), tenant_id, Page::default())
        .expect("list hosts")
        .into_iter()
        .find(|host| host.host_name == name)
        .expect("host")
        .host_id
}

fn vpc(name: &str, subnet_cidr: &str) -> Value {
    json!({
        "network_domains": [{ "external_ref": "vpc-1", "name": "prod-vpc", "cidr": "10.0.0.0/16" }],
        "network_segments": [{
            "segment_name": name,
            "cidr": subnet_cidr,
            "external_ref": "subnet-1",
            "parent_external_ref": "vpc-1",
        }],
    })
}

#[test]
fn edge_frames_adopt_the_unique_cloud_subnet_without_moving_it() {
    // 现场真实事故的对偶：端侧把 `10.0.1.10/24` 归一化成 `10.0.1.0/24` 后，与云上子网
    // 字符串相等。它会**认领**那个云子网（主机因此落回 VPC），但绝不能把归属搬进
    // 兜底域，也不能改写云侧的 presence（agent 每 5 分钟一帧，会把退役计数清零）。
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    let mut cloud = envelope("cloud-1", cloud_network_payload(), tenant_id);
    declare_full_account_coverage(&mut cloud, "tencent:a");
    service.submit_and_materialize(cloud).expect("cloud ingest");

    // 把云子网放到「已经缺了 2 帧、最后写入者是云采集」的状态，用来验证端侧帧不会推进它。
    let mut cloud_segment = segments(&service, tenant_id)[0].clone();
    let cloud_domain = cloud_segment.network_domain_id.expect("云子网挂在 VPC 下");
    cloud_segment.miss_count = 2;
    cloud_segment.ingest_scope = Some("wist-harvest:cloud-a".to_string());
    CatalogStore::upsert_network_segment(service.store(), &cloud_segment).expect("seed presence");

    // 端侧主机报同一个 /24（同一个物理网段）。用不同 source 模拟真实的端侧 scope。
    ingest_from(
        &service,
        "wist:agent-host-a",
        "edge-1",
        json!({
            "hosts": [{ "hostname": "node-a", "machine_id": "machine-a" }],
            "interfaces": [{
                "host_ref": "node-a",
                "machine_id": "machine-a",
                "name": "eth0",
                "addresses": [{ "family": "ipv4", "ip": "10.0.1.10", "prefix": 24 }],
            }],
        }),
        tenant_id,
    );

    let rows = segments(&service, tenant_id);
    assert_eq!(rows.len(), 1, "唯一的云子网应该被认领，不再另建一份");
    let cloud = &rows[0];
    assert_eq!(cloud.external_ref.as_deref(), Some("subnet-1"));
    assert_eq!(
        cloud.network_domain_id,
        Some(cloud_domain),
        "认领不能把云子网搬进兜底域"
    );
    assert_eq!(cloud.cloud_account.as_deref(), Some("tencent:a"));
    assert_eq!(cloud.miss_count, 2, "端侧帧不能推进云子网的退役计数");
    assert_eq!(
        cloud.ingest_scope.as_deref(),
        Some("wist-harvest:cloud-a"),
        "端侧帧不能改写云子网的 ingest_scope"
    );
    assert!(cloud.stale_at.is_none());

    // 主机因此落到 VPC 的子网上（而不是兜底域）。
    let node_a = host_id(&service, tenant_id, "node-a");
    let open: Vec<_> = assocs(&service, node_a)
        .into_iter()
        .filter(|assoc| assoc.validity.valid_to.is_none())
        .collect();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].network_segment_id, cloud.network_segment_id);
    assert_eq!(open[0].layer, atlas_domain::NetworkLayer::Physical);
}

#[test]
fn an_ambiguous_cidr_is_not_adopted() {
    // 两个 VPC 都用 `10.0.1.0/24` 时，端侧到底在哪一个里 —— 不知道。
    // 这种情况不猜：端侧段留在兜底域。
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    for (vpc, subnet) in [("vpc-1", "subnet-1"), ("vpc-2", "subnet-2")] {
        let mut cloud = envelope(
            &format!("cloud-{subnet}"),
            json!({
                "network_domains": [{ "external_ref": vpc, "name": vpc, "cidr": "10.0.0.0/8" }],
                "network_segments": [{
                    "segment_name": subnet,
                    "cidr": "10.0.1.0/24",
                    "external_ref": subnet,
                    "parent_external_ref": vpc,
                    "cloud_account": "tencent:a",
                }],
            }),
            tenant_id,
        );
        declare_full_account_coverage(&mut cloud, "tencent:a");
        service.submit_and_materialize(cloud).expect("cloud ingest");
    }

    ingest_from(
        &service,
        "wist:agent-host-a",
        "edge-1",
        json!({
            "hosts": [{ "hostname": "node-a", "machine_id": "machine-a" }],
            "interfaces": [{
                "host_ref": "node-a",
                "machine_id": "machine-a",
                "name": "eth0",
                "addresses": [{ "family": "ipv4", "ip": "10.0.1.10", "prefix": 24 }],
            }],
        }),
        tenant_id,
    );

    let rows = segments(&service, tenant_id);
    assert_eq!(rows.len(), 3, "两个云子网 + 一个兜底段");
    let edge = rows
        .iter()
        .find(|segment| segment.external_ref.is_none())
        .expect("端侧段留在兜底域");
    assert!(edge.cloud_account.is_none());
    let node_a = host_id(&service, tenant_id, "node-a");
    let open: Vec<_> = assocs(&service, node_a)
        .into_iter()
        .filter(|assoc| assoc.validity.valid_to.is_none())
        .collect();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].network_segment_id, edge.network_segment_id);
}

#[test]
fn a_cloud_subnet_does_not_adopt_an_edge_segment_of_the_same_cidr() {
    // 反向顺序：端侧先发现同一个 /24，云侧再报 VPC + 子网。
    // 云子网不能去「改写」兜底域那一份 —— 两份各自保留，等下一次端侧帧再认领
    // （认领只由端侧发起，且不改变云子网的归属与 presence）。
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    let edge_payload = json!({
        "hosts": [{ "hostname": "node-a", "machine_id": "machine-a" }],
        "interfaces": [{
            "host_ref": "node-a",
            "machine_id": "machine-a",
            "name": "eth0",
            "addresses": [{ "family": "ipv4", "ip": "10.0.1.10", "prefix": 24 }],
        }],
    });
    ingest_from(
        &service,
        "wist:agent-host-a",
        "edge-1",
        edge_payload.clone(),
        tenant_id,
    );
    let edge_before = segments(&service, tenant_id)[0].clone();

    let mut cloud = envelope("cloud-1", cloud_network_payload(), tenant_id);
    declare_full_account_coverage(&mut cloud, "tencent:a");
    service.submit_and_materialize(cloud).expect("cloud ingest");

    let rows = segments(&service, tenant_id);
    assert_eq!(rows.len(), 2, "云子网自己建一份，不接管端侧段");
    let cloud = rows
        .iter()
        .find(|segment| segment.external_ref.as_deref() == Some("subnet-1"))
        .expect("云子网已建成");
    assert_ne!(cloud.network_segment_id, edge_before.network_segment_id);
    assert_ne!(cloud.network_domain_id, edge_before.network_domain_id);
    let edge_after = rows
        .iter()
        .find(|segment| segment.external_ref.is_none())
        .expect("端侧段还在");
    assert_eq!(
        edge_after.network_domain_id, edge_before.network_domain_id,
        "云帧不能把端侧段搬进 VPC"
    );
    assert!(edge_after.stale_at.is_none());
    assert!(edge_after.cloud_account.is_none());

    // 下一帧端侧：现在云子网唯一了，主机会认领它，旧关联被封口。
    ingest_from(
        &service,
        "wist:agent-host-a",
        "edge-2",
        edge_payload,
        tenant_id,
    );
    let node_a = host_id(&service, tenant_id, "node-a");
    let open: Vec<_> = assocs(&service, node_a)
        .into_iter()
        .filter(|assoc| assoc.validity.valid_to.is_none())
        .collect();
    assert_eq!(open.len(), 1);
    assert_eq!(
        open[0].network_segment_id, cloud.network_segment_id,
        "认领后主机应该挂在云子网上（它就在那个 VPC 的子网里）"
    );
    // 旧端侧段没人再报，按空闲窗口退役；它仍然在兜底域，不关云子网的事。
    let rows = segments(&service, tenant_id);
    assert_eq!(rows.len(), 2, "认领不等于删除旧段（交给空闲窗口）");
    let cloud_after = rows
        .iter()
        .find(|segment| segment.external_ref.as_deref() == Some("subnet-1"))
        .expect("云子网");
    assert_eq!(cloud_after.network_domain_id, cloud.network_domain_id);
    assert_eq!(cloud_after.miss_count, 0, "端侧帧不推进云子网的退役计数");
}

#[test]
fn two_vpcs_may_own_subnets_with_the_same_cidr() {
    // 两个 VPC 都用 `10.0.1.0/24` 很常见（每个账号都有一个 Default-VPC）。
    // 身份是 SubnetId，不是 CIDR：两份都要在，各自挂自己的域。
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    for (vpc, subnet) in [("vpc-1", "subnet-1"), ("vpc-2", "subnet-2")] {
        let mut cloud = envelope(
            &format!("cloud-{subnet}"),
            json!({
                "network_domains": [{ "external_ref": vpc, "name": vpc, "cidr": "10.0.0.0/8" }],
                "network_segments": [{
                    "segment_name": subnet,
                    "cidr": "10.0.1.0/24",
                    "external_ref": subnet,
                    "parent_external_ref": vpc,
                    "cloud_account": "tencent:a",
                }],
            }),
            tenant_id,
        );
        declare_full_account_coverage(&mut cloud, "tencent:a");
        service.submit_and_materialize(cloud).expect("cloud ingest");
    }

    let rows = segments(&service, tenant_id);
    assert_eq!(rows.len(), 2, "同一个 CIDR 在两个 VPC 里是两份");
    let one = rows
        .iter()
        .find(|segment| segment.external_ref.as_deref() == Some("subnet-1"))
        .expect("subnet-1");
    let two = rows
        .iter()
        .find(|segment| segment.external_ref.as_deref() == Some("subnet-2"))
        .expect("subnet-2");
    assert_ne!(one.network_domain_id, two.network_domain_id);
    assert_ne!(one.network_segment_id, two.network_segment_id);
}

#[test]
fn edge_hosts_sharing_a_subnet_collapse_into_one_default_segment() {
    // 加了「同域才按 CIDR 合并」之后，**域内**合并这条必须还在：
    // N 台机报同一个 /24，兜底域里只能是一份，否则又会回到「一台机一个子网」。
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    let ips = ["10.0.5.11", "10.0.5.12", "10.0.5.13"];
    for (idx, ip) in ips.iter().enumerate() {
        let host = format!("node-{idx}");
        let machine = format!("machine-{idx}");
        ingest_from(
            &service,
            &format!("wist:agent-host-{idx}"),
            &format!("edge-{idx}"),
            json!({
                "hosts": [{ "hostname": host.clone(), "machine_id": machine.clone() }],
                "interfaces": [{
                    "host_ref": host,
                    "machine_id": machine,
                    "name": "eth0",
                    "addresses": [{ "family": "ipv4", "ip": ip, "prefix": 24 }],
                }],
            }),
            tenant_id,
        );
    }

    let rows = segments(&service, tenant_id);
    assert_eq!(
        rows.len(),
        1,
        "同一个 /24 只能有一份：{:?}",
        rows.iter().map(|s| s.cidr.clone()).collect::<Vec<_>>()
    );
    assert_eq!(rows[0].cidr.as_deref(), Some("10.0.5.0/24"));
    let segment_id = rows[0].network_segment_id;

    for idx in 0..ips.len() {
        let node = host_id(&service, tenant_id, &format!("node-{idx}"));
        let open: Vec<_> = assocs(&service, node)
            .into_iter()
            .filter(|assoc| assoc.validity.valid_to.is_none())
            .collect();
        assert_eq!(open.len(), 1, "node-{idx} 应该有一条敞开关联");
        assert_eq!(open[0].network_segment_id, segment_id);
    }
}

#[test]
fn edge_hosts_sharing_a_subnet_adopt_the_unique_cloud_subnet_together() {
    // 两台端侧机在同一个 /24 上，而这个 /24 恰好是某个 VPC 的子网：
    // 两台都认领同一份云子网（域内合并的等价结果），不会各建一份、也不会落进兜底域。
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    let mut cloud = envelope("cloud-1", cloud_network_payload(), tenant_id);
    declare_full_account_coverage(&mut cloud, "tencent:a");
    service.submit_and_materialize(cloud).expect("cloud ingest");
    let cloud_segment = segments(&service, tenant_id)[0].clone();

    for idx in 0..2 {
        ingest_from(
            &service,
            &format!("wist:agent-host-{idx}"),
            &format!("edge-{idx}"),
            json!({
                "hosts": [{ "hostname": format!("node-{idx}"), "machine_id": format!("machine-{idx}") }],
                "interfaces": [{
                    "host_ref": format!("node-{idx}"),
                    "machine_id": format!("machine-{idx}"),
                    "name": "eth0",
                    "addresses": [{ "family": "ipv4", "ip": format!("10.0.1.{}", 10 + idx), "prefix": 24 }],
                }],
            }),
            tenant_id,
        );
    }

    let rows = segments(&service, tenant_id);
    assert_eq!(
        rows.len(),
        1,
        "两台机都应该认领同一个云子网：{:?}",
        rows.iter().map(|s| &s.cidr).collect::<Vec<_>>()
    );
    assert_eq!(rows[0].network_segment_id, cloud_segment.network_segment_id);

    for idx in 0..2 {
        let node = host_id(&service, tenant_id, &format!("node-{idx}"));
        let open: Vec<_> = assocs(&service, node)
            .into_iter()
            .filter(|assoc| assoc.validity.valid_to.is_none())
            .collect();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].network_segment_id, cloud_segment.network_segment_id);
    }
}

/// 生产走 async，sync 只给 CLI 用：新行为两条路径都得成立。
#[tokio::test]
async fn the_async_path_also_adopts_the_unique_cloud_subnet() {
    let tenant_id = TenantId(Uuid::new_v4());
    let service = TopologyIngestService::new_in_memory();

    let mut cloud = envelope("cloud-1", cloud_network_payload(), tenant_id);
    declare_full_account_coverage(&mut cloud, "tencent:a");
    service
        .submit_and_materialize_async(cloud)
        .await
        .expect("cloud ingest");
    let cloud_domain = segments(&service, tenant_id)[0]
        .network_domain_id
        .expect("云子网挂在 VPC 下");

    // 把云子网放到「已经缺了 2 帧」的状态：生产走 async，这条路径也必须不推进它。
    let mut seeded = segments(&service, tenant_id)[0].clone();
    seeded.miss_count = 2;
    seeded.ingest_scope = Some("wist-harvest:cloud-a".to_string());
    CatalogStore::upsert_network_segment(service.store(), &seeded).expect("seed presence");

    let mut edge = envelope(
        "edge-1",
        json!({
            "hosts": [{ "hostname": "node-a", "machine_id": "machine-a" }],
            "interfaces": [{
                "host_ref": "node-a",
                "machine_id": "machine-a",
                "name": "eth0",
                "addresses": [{ "family": "ipv4", "ip": "10.0.1.10", "prefix": 24 }],
            }],
        }),
        tenant_id,
    );
    edge.source_name = "wist:agent-host-a".to_string();
    service
        .submit_and_materialize_async(edge)
        .await
        .expect("edge ingest");

    let rows = segments(&service, tenant_id);
    assert_eq!(
        rows.len(),
        1,
        "async 路径也要认领唯一的云子网，不再另建一份"
    );
    let cloud = &rows[0];
    assert_eq!(cloud.external_ref.as_deref(), Some("subnet-1"));
    assert_eq!(
        cloud.network_domain_id,
        Some(cloud_domain),
        "async 路径也不许搬走云子网"
    );
    assert_eq!(cloud.miss_count, 2, "async 路径也不许推进云子网的退役计数");
    assert_eq!(
        cloud.ingest_scope.as_deref(),
        Some("wist-harvest:cloud-a"),
        "async 路径也不许改写云子网的 ingest_scope"
    );
}

#[test]
fn associations_carry_the_interface_layer() {
    // 层记在关联上：同一台机的三张网卡分别属于三层，各自存自己的层。
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    ingest(
        &service,
        "edge-layers",
        json!({
            "hosts": [{ "hostname": "node-a", "machine_id": "machine-a" }],
            "interfaces": [
                {
                    "host_ref": "node-a", "machine_id": "machine-a", "name": "eth0",
                    "addresses": [{ "family": "ipv4", "ip": "10.0.1.10", "prefix": 24 }]
                },
                {
                    "host_ref": "node-a", "machine_id": "machine-a", "name": "docker0",
                    "addresses": [{ "family": "ipv4", "ip": "172.17.0.1", "prefix": 16 }]
                },
                {
                    "host_ref": "node-a", "machine_id": "machine-a", "name": "wt0",
                    "addresses": [{ "family": "ipv4", "ip": "100.74.1.1", "prefix": 16 }]
                },
            ],
        }),
        tenant_id,
    );

    let node_a = host_id(&service, tenant_id, "node-a");
    let mut layers: Vec<(String, atlas_domain::NetworkLayer)> = assocs(&service, node_a)
        .into_iter()
        .filter(|assoc| assoc.validity.valid_to.is_none())
        .map(|assoc| (assoc.iface_name.unwrap_or_default(), assoc.layer))
        .collect();
    layers.sort();
    assert_eq!(
        layers,
        vec![
            ("docker0".to_string(), atlas_domain::NetworkLayer::Container),
            ("eth0".to_string(), atlas_domain::NetworkLayer::Physical),
            ("wt0".to_string(), atlas_domain::NetworkLayer::Overlay),
        ]
    );
}

#[test]
fn a_vpc_and_its_subnet_land_without_any_host() {
    // 云侧网络结构没有主机可解析 —— 也必须入库，否则拓扑里看不到网络。
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    ingest(&service, "ing-1", vpc("prod-a", "10.0.1.0/24"), tenant_id);

    let segments = segments(&service, tenant_id);
    assert_eq!(segments.len(), 1, "子网要独立入库");
    let segment = &segments[0];
    assert_eq!(segment.name, "prod-a");
    assert_eq!(segment.cidr.as_deref(), Some("10.0.1.0/24"));

    let domain_id = segment.network_domain_id.expect("挂在某个域下");
    let domain = CatalogStore::get_network_domain(service.store(), domain_id)
        .expect("get domain")
        .expect("domain row");
    assert_eq!(domain.kind, NetworkDomainKind::Vpc, "VPC 是域，不是段");
    assert_eq!(domain.name, "prod-vpc");
    assert_eq!(
        domain.cidr.as_deref(),
        Some("10.0.0.0/16"),
        "VPC 的地址空间是域的核心属性，必须存下来"
    );
    assert_eq!(domain.external_ref.as_deref(), Some("vpc-1"));
}

#[test]
fn a_cloud_host_joins_its_subnet_by_explicit_ref() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    let mut payload = vpc("prod-a", "10.0.1.0/24");
    payload["hosts"] = json!([{
        "hostname": "node-a",
        "cloud_instance_id": "ins-1",
        "ip_addr": "10.0.1.10",
        "subnet_external_ref": "subnet-1",
    }]);
    ingest(&service, "ing-1", payload, tenant_id);

    let host_id = host_id(&service, tenant_id, "node-a");
    let assocs = assocs(&service, host_id);
    assert_eq!(assocs.len(), 1, "主机要挂上子网");
    assert_eq!(assocs[0].ip_addr, "10.0.1.10");
    assert_eq!(
        Some(assocs[0].network_segment_id),
        segments(&service, tenant_id)
            .first()
            .map(|s| s.network_segment_id)
    );
}

#[test]
fn host_summary_carries_its_cloud_subnet_ref_and_name() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    let mut payload = vpc("prod-a", "10.0.1.0/24");
    payload["hosts"] = json!([{
        "hostname": "node-a",
        "cloud_instance_id": "ins-1",
        "ip_addr": "10.0.1.10",
        "subnet_external_ref": "subnet-1",
    }]);
    ingest(&service, "ing-1", payload, tenant_id);

    let view = crate::query::TopologyQueryService::new(service.store().clone());
    let summaries = view
        .host_summaries(
            Page::default(),
            crate::query::HostLifecycleFilter::All,
            Utc::now(),
        )
        .expect("host summaries");
    let node = summaries
        .iter()
        .find(|summary| summary.host.host_name == "node-a")
        .expect("node-a");
    assert_eq!(node.subnet_external_ref.as_deref(), Some("subnet-1"));
    assert_eq!(node.subnet_name.as_deref(), Some("prod-a"));

    // 没挂子网的主机不能拿任意端侧网段充数。
    let mut other = vpc("prod-b", "10.0.2.0/24");
    other["hosts"] = json!([{
        "hostname": "node-b",
        "cloud_instance_id": "ins-2",
        "ip_addr": "192.0.2.9",
    }]);
    ingest(&service, "ing-2", other, tenant_id);
    let view = crate::query::TopologyQueryService::new(service.store().clone());
    let summaries = view
        .host_summaries(
            Page::default(),
            crate::query::HostLifecycleFilter::All,
            Utc::now(),
        )
        .expect("host summaries");
    let node_b = summaries
        .iter()
        .find(|summary| summary.host.host_name == "node-b")
        .expect("node-b");
    assert_eq!(node_b.subnet_external_ref, None);
    assert_eq!(node_b.subnet_name, None);
}

#[test]
fn host_summary_ignores_a_retired_subnet() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    let mut payload = vpc("prod-a", "10.0.1.0/24");
    payload["hosts"] = json!([{
        "hostname": "node-a",
        "cloud_instance_id": "ins-1",
        "ip_addr": "10.0.1.10",
        "subnet_external_ref": "subnet-1",
    }]);
    ingest(&service, "ing-1", payload, tenant_id);

    let mut segment = segments(&service, tenant_id)[0].clone();
    segment.stale_at = Some(Utc::now());
    CatalogStore::upsert_network_segment(service.store(), &segment).expect("mark stale");

    let view = crate::query::TopologyQueryService::new(service.store().clone());
    let summaries = view
        .host_summaries(
            Page::default(),
            crate::query::HostLifecycleFilter::All,
            Utc::now(),
        )
        .expect("host summaries");
    let node = summaries
        .iter()
        .find(|summary| summary.host.host_name == "node-a")
        .expect("node-a");
    assert_eq!(node.subnet_external_ref, None);
    assert_eq!(node.subnet_name, None);
}

#[test]
fn host_summary_prefers_the_physical_cloud_subnet_over_container_bridges() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    let mut payload = vpc("prod-a", "10.0.1.0/24");
    payload["hosts"] = json!([{
        "hostname": "node-a",
        "cloud_instance_id": "ins-1",
        "ip_addr": "10.0.1.10",
        "subnet_external_ref": "subnet-1",
    }]);
    ingest(&service, "ing-1", payload, tenant_id);
    let node_id = host_id(&service, tenant_id, "node-a");
    let cloud = segments(&service, tenant_id)[0].clone();

    // 容器桥也带着 external_ref / cloud_account，且字典序更大：
    // 主机摘要仍必须取物理层的云子网，不能让 docker 网桥盖掉。
    let container_id = Uuid::new_v4();
    let now = Utc::now();
    CatalogStore::upsert_network_segment(
        service.store(),
        &atlas_domain::NetworkSegment {
            network_segment_id: container_id,
            tenant_id,
            network_domain_id: cloud.network_domain_id,
            environment_id: None,
            external_ref: Some("subnet-z".to_string()),
            name: "br-zzz".to_string(),
            cidr: Some("172.17.0.0/16".to_string()),
            gateway_ip: None,
            address_family: atlas_domain::AddressFamily::Ipv4,
            region: None,
            region_name: None,
            zone: None,
            route_table_id: None,
            network_acl_id: None,
            tags: None,
            cloud_account: Some("tencent:a".to_string()),
            stale_at: None,
            miss_count: 0,
            ingest_scope: None,
            created_at: now,
            updated_at: now,
        },
    )
    .expect("container segment");
    RuntimeStore::upsert_host_net_assoc(
        service.store(),
        &atlas_domain::HostNetAssoc {
            assoc_id: Uuid::new_v4(),
            tenant_id,
            host_id: node_id,
            network_segment_id: container_id,
            ip_addr: "172.17.0.2".to_string(),
            iface_name: Some("docker0".to_string()),
            layer: atlas_domain::NetworkLayer::Container,
            network_interface_id: None,
            network_interface_external_ref: None,
            validity: atlas_domain::ValidityWindow {
                valid_from: now,
                valid_to: None,
            },
            created_at: now,
            updated_at: now,
        },
    )
    .expect("container assoc");

    let view = crate::query::TopologyQueryService::new(service.store().clone());
    let summaries = view
        .host_summaries(
            Page::default(),
            crate::query::HostLifecycleFilter::All,
            Utc::now(),
        )
        .expect("host summaries");
    let node = summaries
        .iter()
        .find(|summary| summary.host.host_id == node_id)
        .expect("node-a");
    assert_eq!(node.subnet_external_ref.as_deref(), Some("subnet-1"));
    assert_eq!(node.subnet_name.as_deref(), Some("prod-a"));
}

/// 主机摘要里带上端侧观测的物理层地址：容器桥 / 隧道不算，已封口关联不算；
/// sync / async 两条查询路径口径一致。
#[tokio::test]
async fn host_summaries_expose_observed_physical_private_ips() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    ingest_from(
        &service,
        "wist:agent-host-a",
        "edge-1",
        json!({
            "hosts": [{ "hostname": "idc-01", "machine_id": "machine-a" }],
            "interfaces": [
                {
                    "host_ref": "idc-01",
                    "machine_id": "machine-a",
                    "name": "eth0",
                    "addresses": [{ "family": "ipv4", "ip": "10.98.1.4", "prefix": 24 }],
                },
                {
                    "host_ref": "idc-01",
                    "machine_id": "machine-a",
                    "name": "docker0",
                    "addresses": [{ "family": "ipv4", "ip": "172.17.0.1", "prefix": 16 }],
                },
                {
                    "host_ref": "idc-01",
                    "machine_id": "machine-a",
                    "name": "wt0",
                    "addresses": [{ "family": "ipv4", "ip": "100.74.1.1", "prefix": 32 }],
                },
            ],
        }),
        tenant_id,
    );
    let node_id = host_id(&service, tenant_id, "idc-01");
    let now = Utc::now();
    RuntimeStore::upsert_host_net_assoc(
        service.store(),
        &atlas_domain::HostNetAssoc {
            assoc_id: Uuid::new_v4(),
            tenant_id,
            host_id: node_id,
            network_segment_id: Uuid::new_v4(),
            ip_addr: "10.98.1.9".to_string(),
            iface_name: Some("eth1".to_string()),
            layer: atlas_domain::NetworkLayer::Physical,
            network_interface_id: None,
            network_interface_external_ref: None,
            validity: atlas_domain::ValidityWindow {
                valid_from: now,
                valid_to: Some(now),
            },
            created_at: now,
            updated_at: now,
        },
    )
    .expect("closed assoc");

    let view = crate::query::TopologyQueryService::new(service.store().clone());
    let sync = view
        .host_summaries(
            Page::default(),
            crate::query::HostLifecycleFilter::All,
            Utc::now(),
        )
        .expect("host summaries");
    let sync_node = sync
        .iter()
        .find(|summary| summary.host.host_name == "idc-01")
        .expect("idc-01");
    assert_eq!(sync_node.observed_private_ips, vec!["10.98.1.4"]);

    let async_summaries = view
        .host_summaries_async(
            Page::default(),
            crate::query::HostLifecycleFilter::All,
            Utc::now(),
        )
        .await
        .expect("host summaries async");
    let async_node = async_summaries
        .iter()
        .find(|summary| summary.host.host_name == "idc-01")
        .expect("idc-01");
    assert_eq!(
        async_node.observed_private_ips, sync_node.observed_private_ips,
        "sync / async 查询口径必须一致"
    );
}

#[test]
fn network_acl_id_is_refreshed_and_not_erased_by_a_later_frame() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    let mut first = vpc("prod-a", "10.0.1.0/24");
    first["network_segments"][0]["network_acl_id"] = json!("acl-1");
    ingest(&service, "ing-1", first, tenant_id);
    assert_eq!(
        segments(&service, tenant_id)[0].network_acl_id.as_deref(),
        Some("acl-1")
    );

    // 后续一帧没带 ACL（比如补充接口失败）：不能把已有的值擦掉。
    ingest(&service, "ing-2", vpc("prod-a", "10.0.1.0/24"), tenant_id);
    assert_eq!(
        segments(&service, tenant_id)[0].network_acl_id.as_deref(),
        Some("acl-1")
    );

    // 带了新值就以新值为准。
    let mut third = vpc("prod-a", "10.0.1.0/24");
    third["network_segments"][0]["network_acl_id"] = json!("acl-2");
    ingest(&service, "ing-3", third, tenant_id);
    assert_eq!(
        segments(&service, tenant_id)[0].network_acl_id.as_deref(),
        Some("acl-2")
    );
}

#[test]
fn a_host_without_a_subnet_ref_is_matched_by_cidr_containment() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    // 两个子网都在同一条地址轴上：10.1.0.0/16 包住 10.1.2.0/24。
    let mut payload = json!({
        "network_domains": [{ "external_ref": "vpc-1", "name": "prod-vpc", "cidr": "10.0.0.0/16" }],
        "network_segments": [
            { "segment_name": "wide", "cidr": "10.1.0.0/16", "external_ref": "subnet-wide",
              "parent_external_ref": "vpc-1" },
            { "segment_name": "narrow", "cidr": "10.1.2.0/24", "external_ref": "subnet-narrow",
              "parent_external_ref": "vpc-1" },
        ],
    });
    payload["hosts"] = json!([{
        "hostname": "node-a",
        "cloud_instance_id": "ins-1",
        "ip_addr": "10.1.2.7",
    }]);
    ingest(&service, "ing-1", payload, tenant_id);

    let host_id = host_id(&service, tenant_id, "node-a");
    let assocs = assocs(&service, host_id);
    assert_eq!(assocs.len(), 1, "没给 SubnetId 也要能按 CIDR 对上");

    let narrow = segments(&service, tenant_id)
        .into_iter()
        .find(|segment| segment.name == "narrow")
        .expect("narrow");
    assert_eq!(
        assocs[0].network_segment_id, narrow.network_segment_id,
        "最长前缀胜出：10.1.2.0/24 比 10.1.0.0/16 更精确"
    );
}

#[test]
fn a_host_outside_every_subnet_gets_no_association() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    let mut payload = vpc("prod-a", "10.0.1.0/24");
    payload["hosts"] = json!([{
        "hostname": "node-a",
        "cloud_instance_id": "ins-1",
        "ip_addr": "192.0.2.9",
    }]);
    ingest(&service, "ing-1", payload, tenant_id);

    let host_id = host_id(&service, tenant_id, "node-a");
    assert!(
        assocs(&service, host_id).is_empty(),
        "对不上子网就不要编一条关联出来"
    );
}

#[test]
fn changing_a_subnet_cidr_keeps_the_segment_identity() {
    // 身份是 SubnetId：改 CIDR 不该分裂成两个段。
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    ingest(&service, "ing-1", vpc("prod-a", "10.0.1.0/24"), tenant_id);
    let before = segments(&service, tenant_id).remove(0);

    ingest(&service, "ing-2", vpc("prod-a", "10.0.9.0/24"), tenant_id);
    let after = segments(&service, tenant_id);

    assert_eq!(after.len(), 1, "同一个子网不能变成两行");
    assert_eq!(after[0].network_segment_id, before.network_segment_id);
    assert_eq!(after[0].cidr.as_deref(), Some("10.0.9.0/24"), "CIDR 要更新");
}

#[test]
fn moving_a_host_to_another_subnet_closes_the_old_association() {
    // 关联 ID 里含 IP，换子网就是一条新行。旧的那条必须封口（valid_to 置位），
    // 否则一台机在拓扑里同时挂在两个子网、两个 IP 上，而且看起来都「现在有效」。
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    let two_subnets = json!({
        "network_domains": [{ "external_ref": "vpc-1", "name": "prod-vpc", "cidr": "10.0.0.0/16" }],
        "network_segments": [
            { "segment_name": "a", "cidr": "10.0.1.0/24", "external_ref": "subnet-a",
              "parent_external_ref": "vpc-1" },
            { "segment_name": "b", "cidr": "10.0.2.0/24", "external_ref": "subnet-b",
              "parent_external_ref": "vpc-1" },
        ],
    });

    let mut first = two_subnets.clone();
    first["hosts"] = json!([{
        "hostname": "node-a",
        "cloud_instance_id": "ins-1",
        "ip_addr": "10.0.1.10",
        "subnet_external_ref": "subnet-a",
    }]);
    ingest(&service, "ing-1", first, tenant_id);

    let node_a = host_id(&service, tenant_id, "node-a");
    assert_eq!(
        assocs(&service, node_a)
            .iter()
            .filter(|assoc| assoc.validity.valid_to.is_none())
            .count(),
        1
    );

    // 换子网（连带换 IP）。
    let mut second = two_subnets;
    second["hosts"] = json!([{
        "hostname": "node-a",
        "cloud_instance_id": "ins-1",
        "ip_addr": "10.0.2.10",
        "subnet_external_ref": "subnet-b",
    }]);
    ingest(&service, "ing-2", second, tenant_id);

    let rows = assocs(&service, node_a);
    let open: Vec<_> = rows
        .iter()
        .filter(|assoc| assoc.validity.valid_to.is_none())
        .collect();
    assert_eq!(open.len(), 1, "同时只能有一条「现在有效」的关联");
    assert_eq!(open[0].ip_addr, "10.0.2.10");

    let closed: Vec<_> = rows
        .iter()
        .filter(|assoc| assoc.validity.valid_to.is_some())
        .collect();
    assert_eq!(closed.len(), 1, "旧的关联要封口，不能删（历史要留）");
    assert_eq!(closed[0].ip_addr, "10.0.1.10");
}

#[test]
fn a_deleted_subnet_is_retired_after_complete_snapshots() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    let mut first = envelope("ing-1", vpc("prod-a", "10.0.1.0/24"), tenant_id);
    declare_full_account_coverage(&mut first, "tencent:a");
    // 候选要带账号，退役目标才圈得住。
    first.payload_inline = Some({
        let mut payload = vpc("prod-a", "10.0.1.0/24");
        payload["network_segments"][0]["cloud_account"] = json!("tencent:a");
        payload["network_domains"][0]["cloud_account"] = json!("tencent:a");
        payload["hosts"] = json!([{
            "hostname": "node-a",
            "cloud_instance_id": "ins-1",
            "cloud_account": "tencent:a",
            "ip_addr": "10.0.1.10",
            "subnet_external_ref": "subnet-1",
        }]);
        payload
    });
    service.submit_and_materialize(first).expect("ingest");

    assert_eq!(segments(&service, tenant_id).len(), 1);
    assert!(segments(&service, tenant_id)[0].stale_at.is_none());

    // 云上删了子网：后续完整快照里没有它（但主机还在，只是没有子网可挂）。
    let mut per_round = Vec::new();
    for round in 0..crate::service::materialize::NETWORK_RETIRE_AFTER_COMPLETE_SNAPSHOTS {
        let mut missing = envelope(
            &format!("ing-miss-{round}"),
            json!({ "network_segments": [], "network_domains": [], "hosts": [] }),
            tenant_id,
        );
        declare_full_account_coverage(&mut missing, "tencent:a");
        let summary = service.submit_and_materialize(missing).expect("ingest").1;
        per_round.push(summary.stale_network_segment_count);
    }

    assert_eq!(
        per_round.iter().sum::<u64>(),
        1,
        "只在达到阈值那一轮报一次，不能每轮都报：{per_round:?}"
    );
    assert_eq!(
        per_round.last().copied(),
        Some(1),
        "阈值是最后一轮到达的：{per_round:?}"
    );
    let rows = segments(&service, tenant_id);
    assert_eq!(rows.len(), 1, "退役不删行");
    assert!(rows[0].stale_at.is_some(), "云上没了的子网要标退役");

    // 域跟着「一个活段都不剩」一起退役。
    let domain_id = rows[0].network_domain_id.expect("domain");
    let domain = CatalogStore::get_network_domain(service.store(), domain_id)
        .expect("get domain")
        .expect("domain row");
    assert!(domain.stale_at.is_some(), "段都没了，域也该退役");
}

#[test]
fn a_frame_that_does_not_report_networks_never_retires_them() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    let mut first = envelope("ing-1", vpc("prod-a", "10.0.1.0/24"), tenant_id);
    first.payload_inline = Some({
        let mut payload = vpc("prod-a", "10.0.1.0/24");
        payload["network_segments"][0]["cloud_account"] = json!("tencent:a");
        payload["network_domains"][0]["cloud_account"] = json!("tencent:a");
        payload
    });
    declare_full_account_coverage(&mut first, "tencent:a");
    service.submit_and_materialize(first).expect("ingest");

    for round in 0..crate::service::materialize::NETWORK_RETIRE_AFTER_COMPLETE_SNAPSHOTS + 1 {
        // 没有 network_segments / ip_addresses / ips 任一键 = 本帧不表态。
        // coverage 元数据仍齐全，所以这里唯一拦着退役的就是 `reported` 闸。
        let mut quiet = envelope(
            &format!("ing-nokeys-{round}"),
            json!({ "hosts": [] }),
            tenant_id,
        );
        declare_full_account_coverage(&mut quiet, "tencent:a");
        let summary = service.submit_and_materialize(quiet).expect("ingest").1;
        assert_eq!(summary.stale_network_segment_count, 0, "没观测 ≠ 删除");
    }

    let rows = segments(&service, tenant_id);
    assert_eq!(rows.len(), 1);
    assert!(rows[0].stale_at.is_none(), "没观测 ≠ 删除");
    assert_eq!(rows[0].miss_count, 0, "miss_count 一次都不该被推进");
}

/// 一台机同时上报多张网卡（eth0 + docker 网桥）的发现快照。
///
/// 现场实例：`dev-int-wist-gateway-01` 同时有 172.18.0.1 / 172.19.0.1 两张网桥。
/// 旧逻辑「每写一条关联就关掉该主机其它所有敞开关联」会把先写的那条封成
/// `valid_to == valid_from`，PG 的 `host_net_assoc_check` 直接拒掉整帧。
fn multi_nic_payload(with_bridge: bool) -> Value {
    let mut interfaces = vec![json!({
        "host_ref": "node-a",
        "machine_id": "machine-a",
        "name": "eth0",
        "addresses": [{ "family": "ipv4", "ip": "10.0.1.10", "prefix": 24 }],
    })];
    if with_bridge {
        interfaces.push(json!({
            "host_ref": "node-a",
            "machine_id": "machine-a",
            "name": "br-afa95e6833a2",
            "addresses": [{ "family": "ipv4", "ip": "172.18.0.1", "prefix": 16 }],
        }));
    }
    json!({
        "hosts": [{ "hostname": "node-a", "machine_id": "machine-a" }],
        "interfaces": interfaces,
    })
}

fn assert_no_zero_length_interval(rows: &[atlas_domain::HostNetAssoc]) {
    assert!(
        rows.iter().all(|assoc| assoc
            .validity
            .valid_to
            .map(|to| to > assoc.validity.valid_from)
            .unwrap_or(true)),
        "任何一行都不能是零长度区间（host_net_assoc_check 会拒掉整帧）：{:?}",
        rows.iter()
            .map(|assoc| (
                &assoc.ip_addr,
                assoc.validity.valid_from,
                assoc.validity.valid_to
            ))
            .collect::<Vec<_>>()
    );
}

#[test]
fn a_multi_nic_host_keeps_every_reported_association_open() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    ingest(
        &service,
        "ing-multi-nic",
        multi_nic_payload(true),
        tenant_id,
    );

    let node_a = host_id(&service, tenant_id, "node-a");
    let rows = assocs(&service, node_a);
    assert_eq!(rows.len(), 2, "多网卡就是多条关联，不能只剩一条");
    assert!(
        rows.iter().all(|assoc| assoc.validity.valid_to.is_none()),
        "同一帧里上报的关联都同时有效：{:?}",
        rows.iter()
            .map(|assoc| (&assoc.ip_addr, assoc.validity.valid_to))
            .collect::<Vec<_>>()
    );
    assert_no_zero_length_interval(&rows);
}

#[tokio::test]
async fn the_async_path_also_keeps_multi_nic_associations_open() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    service
        .submit_and_materialize_async(envelope(
            "ing-multi-nic-async",
            multi_nic_payload(true),
            tenant_id,
        ))
        .await
        .expect("ingest");

    let node_a = host_id(&service, tenant_id, "node-a");
    let rows = assocs(&service, node_a);
    assert_eq!(rows.len(), 2, "async 路径也要保住两张网卡");
    assert!(
        rows.iter().all(|assoc| assoc.validity.valid_to.is_none()),
        "同一帧里上报的关联都同时有效"
    );
    assert_no_zero_length_interval(&rows);
}

#[test]
fn an_association_missing_from_the_next_frame_is_closed() {
    // 收口仍然要发生：下一帧不再上报的网卡，它的关联必须封口（不能永远「现在有效」）。
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    ingest(
        &service,
        "ing-multi-nic",
        multi_nic_payload(true),
        tenant_id,
    );
    ingest(
        &service,
        "ing-eth0-only",
        multi_nic_payload(false),
        tenant_id,
    );

    let node_a = host_id(&service, tenant_id, "node-a");
    let rows = assocs(&service, node_a);
    let open: Vec<_> = rows
        .iter()
        .filter(|assoc| assoc.validity.valid_to.is_none())
        .collect();
    let closed: Vec<_> = rows
        .iter()
        .filter(|assoc| assoc.validity.valid_to.is_some())
        .collect();

    assert_eq!(open.len(), 1, "只剩这张网卡还在上报");
    assert_eq!(open[0].ip_addr, "10.0.1.10");
    assert_eq!(closed.len(), 1, "消失的网卡要封口，不能删（历史要留）");
    assert_eq!(closed[0].ip_addr, "172.18.0.1");
    assert_no_zero_length_interval(&rows);
}

/// 一台机的端侧网卡快照（无云账号）：`with_second_nic` 控制第二张网卡在不在。
fn edge_payload(with_second_nic: bool) -> Value {
    let mut interfaces = vec![json!({
        "host_ref": "node-a",
        "machine_id": "machine-a",
        "name": "eth0",
        "addresses": [{ "family": "ipv4", "ip": "10.0.1.10", "prefix": 24 }],
    })];
    if with_second_nic {
        interfaces.push(json!({
            "host_ref": "node-a",
            "machine_id": "machine-a",
            "name": "eth1",
            "addresses": [{ "family": "ipv4", "ip": "10.0.2.10", "prefix": 24 }],
        }));
    }
    json!({
        "hosts": [{ "hostname": "node-a", "machine_id": "machine-a" }],
        "interfaces": interfaces,
    })
}

#[test]
fn edge_segments_retire_once_no_live_host_reports_them() {
    // 兜底域的段没有云账号，以前永远退不了役（清扫只认 cloud_account），
    // 于是 `default` 域会一直堆着「一台机一个」的伪段。
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    ingest(&service, "edge-1", edge_payload(true), tenant_id);
    let live: Vec<_> = segments(&service, tenant_id)
        .into_iter()
        .filter(|segment| segment.stale_at.is_none())
        .collect();
    assert_eq!(live.len(), 2, "两张网卡两个段");

    // 之后连续三轮只报 eth0：eth1 的关联被收口，段在三帧后退役。
    for round in 0..crate::service::materialize::NETWORK_RETIRE_AFTER_COMPLETE_SNAPSHOTS {
        ingest(
            &service,
            &format!("edge-eth0-only-{round}"),
            edge_payload(false),
            tenant_id,
        );
    }

    let rows = segments(&service, tenant_id);
    let by_cidr = |cidr: &str| {
        rows.iter()
            .find(|segment| segment.cidr.as_deref() == Some(cidr))
            .unwrap_or_else(|| panic!("缺少段 {cidr}"))
    };
    assert!(
        by_cidr("10.0.1.0/24").stale_at.is_none(),
        "还在上报的网卡不能退役"
    );
    assert!(
        by_cidr("10.0.2.0/24").stale_at.is_some(),
        "没主机挂着的端侧段应该退役"
    );
}

#[test]
fn silent_host_segments_are_not_swept_by_another_hosts_frames() {
    // 边界：端侧帧的 scope 是**按主机**的（`…:agent-host-<id>:…`），清扫只看自己那个
    // scope。一台刚静默的主机还留着敞开关联（没人替它收口），所以它的段会被当成
    // 「还有人挂着」而留着 —— 这是刻意的：没有证据说那台机不在了。
    // 真正的兜底是空闲窗口（`EDGE_SEGMENT_IDLE_RETIRE_AFTER`），见下面两个用例。
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    ingest(&service, "host-a-1", edge_payload(true), tenant_id);
    // 之后主机 a 再也不报，只由主机 b 推帧（b 的 source 不同 → scope 不同）。
    for round in 0..crate::service::materialize::NETWORK_RETIRE_AFTER_COMPLETE_SNAPSHOTS {
        ingest_from(
            &service,
            "wist:agent-host-b",
            &format!("host-b-{round}"),
            other_host_payload(),
            tenant_id,
        );
    }

    let rows = segments(&service, tenant_id);
    let by_cidr = |cidr: &str| {
        rows.iter()
            .find(|segment| segment.cidr.as_deref() == Some(cidr))
            .unwrap_or_else(|| panic!("缺少段 {cidr}"))
    };
    // 主机 a 的段不在 b 的 scope 里：b 的帧不能替它判死。
    assert!(
        by_cidr("10.0.1.0/24").stale_at.is_none(),
        "静默主机的段不该被别人的帧扫掉"
    );
    assert!(
        by_cidr("10.9.9.0/24").stale_at.is_none(),
        "主机 b 自己的段不能退役"
    );
}

/// 另一台机的帧（与被测主机不同 scope）：用来驱动「别人的帧」这条路径。
fn other_host_payload() -> Value {
    json!({
        "hosts": [{ "hostname": "node-b", "machine_id": "machine-b" }],
        "interfaces": [{
            "host_ref": "node-b",
            "machine_id": "machine-b",
            "name": "eth0",
            "addresses": [{ "family": "ipv4", "ip": "10.9.9.9", "prefix": 24 }],
        }],
    })
}

#[test]
fn fresh_orphan_edge_segments_survive_the_idle_window() {
    // 「没人挂着」不等于「可以退役」：主机刚换了一张网卡，旧段还没过空闲窗口，
    // 别人的帧不能把它扫掉 —— 否则一次瞬时漏报就会让子网从图上消失。
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    ingest(&service, "a-1", edge_payload(true), tenant_id);
    // 只报 eth0：eth1 的关联被收口，10.0.2.0/24 从此没有现役主机挂着。
    ingest(&service, "a-2", edge_payload(false), tenant_id);

    for round in 0..crate::service::materialize::NETWORK_RETIRE_AFTER_COMPLETE_SNAPSHOTS {
        ingest_from(
            &service,
            "wist:agent-host-b",
            &format!("b-{round}"),
            other_host_payload(),
            tenant_id,
        );
    }

    let rows = segments(&service, tenant_id);
    let orphan = rows
        .iter()
        .find(|segment| segment.cidr.as_deref() == Some("10.0.2.0/24"))
        .expect("eth1 segment");
    assert!(
        orphan.stale_at.is_none(),
        "没过空闲窗口的无主段不能被别的帧扫掉"
    );
}

#[test]
fn idle_edge_segments_from_a_gone_producer_retire_eventually() {
    // 生产者彻底消失（agent 卸载 / 主机下线 / 换了 scope）时，永远不会再来一帧
    // 替它退役 —— 这就是兜底域里那些几个月前 `/32` 一直挂着的原因。
    // 超过空闲窗口、且没有任何现役主机挂着的端侧段，要由别的帧按时间兜底扫掉。
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    ingest(&service, "gone-1", edge_payload(true), tenant_id);
    ingest(&service, "gone-2", edge_payload(false), tenant_id);

    // 把 eth1 的段放置到空闲窗口之外（模拟它已经好几天没人报了）。
    let stale_since = Utc::now()
        - crate::service::materialize::EDGE_SEGMENT_IDLE_RETIRE_AFTER
        - chrono::Duration::hours(1);
    let mut aged = segments(&service, tenant_id)
        .into_iter()
        .find(|segment| segment.cidr.as_deref() == Some("10.0.2.0/24"))
        .expect("eth1 segment");
    aged.updated_at = stale_since;
    CatalogStore::upsert_network_segment(service.store(), &aged).expect("age segment");

    for round in 0..crate::service::materialize::NETWORK_RETIRE_AFTER_COMPLETE_SNAPSHOTS {
        ingest_from(
            &service,
            "wist:agent-host-b",
            &format!("b-{round}"),
            other_host_payload(),
            tenant_id,
        );
    }

    let rows = segments(&service, tenant_id);
    let by_cidr = |cidr: &str| {
        rows.iter()
            .find(|segment| segment.cidr.as_deref() == Some(cidr))
            .unwrap_or_else(|| panic!("缺少段 {cidr}"))
    };
    assert!(
        by_cidr("10.0.2.0/24").stale_at.is_some(),
        "生产者早已消失、又没人挂着的段要退役"
    );
    assert!(
        by_cidr("10.0.1.0/24").stale_at.is_none(),
        "有现役主机挂着的段不能被时间窗口退役"
    );
    assert!(
        by_cidr("10.9.9.0/24").stale_at.is_none(),
        "还在上报的段不能退役"
    );
}

#[test]
fn changing_the_ip_within_a_segment_closes_the_old_association() {
    // 网卡没变、子网没变，只换了 IP：旧关联要封口，新关联保持敞开。
    // 收口从「每写一条关掉其它所有」挪到「一帧结束按上报集合收口」后，这条必须仍然成立。
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    for (ingest_id, ip) in [("ing-ip-1", "10.0.1.10"), ("ing-ip-2", "10.0.1.11")] {
        ingest(
            &service,
            ingest_id,
            json!({
                "hosts": [{ "hostname": "node-a", "machine_id": "machine-a" }],
                "interfaces": [{
                    "host_ref": "node-a",
                    "machine_id": "machine-a",
                    "name": "eth0",
                    "addresses": [{ "family": "ipv4", "ip": ip, "prefix": 24 }],
                }],
            }),
            tenant_id,
        );
    }

    let node_a = host_id(&service, tenant_id, "node-a");
    let rows = assocs(&service, node_a);
    let open: Vec<_> = rows
        .iter()
        .filter(|assoc| assoc.validity.valid_to.is_none())
        .collect();
    let closed: Vec<_> = rows
        .iter()
        .filter(|assoc| assoc.validity.valid_to.is_some())
        .collect();

    assert_eq!(open.len(), 1, "换 IP 后同时只能有一条「现在有效」");
    assert_eq!(open[0].ip_addr, "10.0.1.11");
    assert_eq!(closed.len(), 1, "旧 IP 要封口，不能删（历史要留）");
    assert_eq!(closed[0].ip_addr, "10.0.1.10");
    assert_no_zero_length_interval(&rows);
}
