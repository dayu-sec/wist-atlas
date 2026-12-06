//! 现场快照回放：alpha 站点（10.168.0.97）的精简数据。
//!
//! 样本是**输入帧**，不是库快照：
//! - `cloud.json`：云采集的一帧（VPC + 子网 + 云主机）。`子网 → VPC` 是按 VPC 的
//!   `cidr` 包含关系**显式声明**的，没有抄现场库里的 `network_domain_id`
//!   （那一维正是出过错的地方，抄了就等于把错误状态写成期望）。
//! - `edge.jsonl`：每台端侧主机一帧，IP / 网卡 / machine_id 来自 `host_net_assoc`。
//!
//! 断言的是**不变量**，不是数字：数字会随现场漂，不变量不会。
//! `fixtures/site-alpha/README.md` 里记了导出方式与「0.9.2 必须红」的验收门。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::PathBuf;

use atlas_api::TopologyIngestService;
use atlas_domain::{
    HostInventory, IngestEnvelope, IngestMode, NetworkDomain, NetworkLayer, NetworkSegment,
    SourceKind, TenantId, classify_interface,
};
use atlas_storage::{CatalogStore, InMemoryTopologyStore, Page, RuntimeStore};
use chrono::{Duration, TimeZone, Utc};
use serde_json::Value;
use uuid::Uuid;

type Service = TopologyIngestService<InMemoryTopologyStore>;

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/site-alpha")
}

fn full_page() -> Page {
    Page {
        limit: i32::MAX as u32,
        offset: 0,
    }
}

fn read_json(path: &std::path::Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).expect("样本可读")).expect("样本是合法 JSON")
}

fn read_jsonl(path: &std::path::Path) -> Vec<Value> {
    fs::read_to_string(path)
        .expect("样本可读")
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("每行是合法 JSON"))
        .collect()
}

fn envelope(
    ingest_id: String,
    source_kind: SourceKind,
    source_name: String,
    ingest_mode: IngestMode,
    payload: Value,
    tenant_id: TenantId,
    at: chrono::DateTime<Utc>,
) -> IngestEnvelope {
    IngestEnvelope {
        ingest_id,
        source_kind,
        source_name,
        ingest_mode,
        tenant_id,
        environment_id: None,
        observed_at: None,
        received_at: at,
        payload_ref: None,
        payload_inline: Some(payload),
        metadata: Default::default(),
    }
}

/// `10.168.0.12/24` → `10.168.0.0/24`。解析不了就返回原值（断言里会露出来）。
fn network_address(cidr: &str) -> String {
    let Some((ip, prefix)) = cidr.split_once('/') else {
        return cidr.to_string();
    };
    let Ok(prefix) = prefix.parse::<u32>() else {
        return cidr.to_string();
    };
    if let Ok(ip) = ip.parse::<Ipv4Addr>() {
        let mask = if prefix == 0 {
            0
        } else {
            u32::MAX << (32 - prefix)
        };
        return format!("{}/{}", Ipv4Addr::from(u32::from(ip) & mask), prefix);
    }
    if let Ok(ip) = ip.parse::<Ipv6Addr>() {
        let mask = if prefix == 0 {
            0
        } else {
            u128::MAX << (128 - prefix)
        };
        return format!("{}/{}", Ipv6Addr::from(u128::from(ip) & mask), prefix);
    }
    cidr.to_string()
}

/// `outer` 是否包含 `inner`（都用网络地址）。
fn contains(outer: &str, inner: &str) -> bool {
    let parse = |value: &str| -> Option<(u128, u32, bool)> {
        let (ip, prefix) = value.split_once('/')?;
        let prefix: u32 = prefix.parse().ok()?;
        if let Ok(ip) = ip.parse::<Ipv4Addr>() {
            return Some((u32::from(ip) as u128, prefix, true));
        }
        ip.parse::<Ipv6Addr>()
            .ok()
            .map(|ip| (u128::from(ip), prefix, false))
    };
    let (outer_ip, outer_prefix, v4) = match parse(outer) {
        Some(value) => value,
        None => return false,
    };
    let (inner_ip, inner_prefix, inner_v4) = match parse(inner) {
        Some(value) => value,
        None => return false,
    };
    if v4 != inner_v4 || inner_prefix < outer_prefix {
        return false;
    }
    let width = if v4 { 32 } else { 128 };
    let mask = if outer_prefix == 0 {
        0
    } else {
        u128::MAX << (width - outer_prefix)
    };
    inner_ip & mask == outer_ip
}

fn segments(service: &Service, tenant_id: TenantId) -> Vec<NetworkSegment> {
    CatalogStore::list_network_segments(service.store(), tenant_id, full_page()).expect("segments")
}

fn domains(service: &Service, tenant_id: TenantId) -> Vec<NetworkDomain> {
    CatalogStore::list_network_domains(service.store(), tenant_id, full_page()).expect("domains")
}

fn hosts(service: &Service, tenant_id: TenantId) -> Vec<HostInventory> {
    CatalogStore::list_hosts(service.store(), tenant_id, full_page()).expect("hosts")
}

/// 云侧一帧 + 端侧每台机一帧，按现场顺序回放。
///
/// `pass` 只影响 `ingest_id`（它是主键，不能重），用来验证重复回放的幂等性。
fn ingest_all(service: &Service, tenant_id: TenantId, pass: usize) {
    let base = Utc
        .with_ymd_and_hms(2026, 12, 6, 0, 0, 0)
        .single()
        .expect("base time");

    let cloud = read_json(&fixture_dir().join("cloud.json"));
    service
        .submit_and_materialize(envelope(
            format!("site:{pass}:cloud"),
            SourceKind::ExternalSync,
            cloud["source_name"]
                .as_str()
                .expect("source_name")
                .to_string(),
            IngestMode::Snapshot,
            cloud["payload"].clone(),
            tenant_id,
            base,
        ))
        .expect("cloud frame");

    for (idx, frame) in read_jsonl(&fixture_dir().join("edge.jsonl"))
        .into_iter()
        .enumerate()
    {
        let at = base + Duration::minutes(idx as i64 + 1);
        service
            .submit_and_materialize(envelope(
                format!("site:{pass}:edge:{idx}"),
                SourceKind::EdgeDiscovery,
                frame["source_name"]
                    .as_str()
                    .expect("source_name")
                    .to_string(),
                IngestMode::Snapshot,
                frame["payload"].clone(),
                tenant_id,
                at,
            ))
            .expect("edge frame");
    }
}

fn replay() -> (Service, TenantId) {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id =
        TenantId(Uuid::parse_str("11111111-2222-3333-4444-555555555555").expect("tenant uuid"));
    ingest_all(&service, tenant_id, 0);
    (service, tenant_id)
}

/// 现场形状的可计数摘要：重放前后必须完全一致。
fn topology_digest(service: &Service, tenant_id: TenantId) -> (usize, usize, usize, usize, usize) {
    let segments = segments(service, tenant_id);
    let live_segments = segments.iter().filter(|s| s.stale_at.is_none()).count();
    let domains = domains(service, tenant_id).len();
    let hosts = hosts(service, tenant_id);
    let open_assocs: usize = hosts
        .iter()
        .map(|host| {
            RuntimeStore::list_host_net_assocs(service.store(), host.host_id, full_page())
                .expect("assocs")
                .into_iter()
                .filter(|assoc| assoc.validity.valid_to.is_none())
                .count()
        })
        .sum();
    (
        live_segments,
        segments.len(),
        domains,
        hosts.len(),
        open_assocs,
    )
}

/// 现场真实事故的回归：端侧帧不能把云子网搬进兜底域，子网 CIDR 必须是网络地址。
#[test]
fn replaying_the_site_snapshot_keeps_cloud_subnets_in_their_vpc() {
    let (service, tenant_id) = replay();
    let segments = segments(&service, tenant_id);
    let domains = domains(&service, tenant_id);
    let domain_by_id: BTreeMap<Uuid, &NetworkDomain> = domains
        .iter()
        .map(|domain| (domain.network_domain_id, domain))
        .collect();

    let live: Vec<&NetworkSegment> = segments
        .iter()
        .filter(|segment| segment.stale_at.is_none())
        .collect();
    assert!(!live.is_empty(), "回放完应该已经有网段");

    for segment in &live {
        // 不变量 1：每种子网都必须是**网络地址**（不是「主机地址/掩码」）。
        let cidr = segment
            .cidr
            .as_deref()
            .unwrap_or_else(|| panic!("活段没有 cidr：{:?}", segment.name));
        assert_eq!(
            cidr,
            network_address(cidr),
            "段的 cidr 不是网络地址（归一化漏了）：{cidr}"
        );

        // 不变量 2：云子网必须落在「CIDR 包含它」的 VPC 里，且不能掉进兜底域。
        if segment.cloud_account.is_some() {
            let domain = segment
                .network_domain_id
                .and_then(|id| domain_by_id.get(&id))
                .unwrap_or_else(|| panic!("云子网 {cidr} 没有域"));
            assert_ne!(
                domain.name, "default",
                "云子网 {cidr} 被搬进了兜底域（VPC 会变成 0 子网）"
            );
            let domain_cidr = domain
                .cidr
                .as_deref()
                .unwrap_or_else(|| panic!("VPC {} 没有 cidr", domain.name));
            assert!(
                contains(domain_cidr, cidr),
                "云子网 {cidr} 不在 VPC {} ({domain_cidr}) 里",
                domain.name
            );
        }
    }
}

/// 端侧段在兜底域里按**网络地址**去重：N 台机报同一个 /24 只能有一份。
#[test]
fn replaying_the_site_snapshot_dedupes_edge_segments_by_network_address() {
    let (service, tenant_id) = replay();
    let domains = domains(&service, tenant_id);
    let default_id = domains
        .iter()
        .find(|domain| domain.name == "default")
        .map(|domain| domain.network_domain_id)
        .expect("兜底域");

    // 期望值直接从样本算：每条地址归一化后去重；**能唯一对上云子网的不算**（它们被认领了）。
    let cloud = read_json(&fixture_dir().join("cloud.json"));
    let cloud_cidrs: BTreeMap<String, usize> = cloud["payload"]["network_segments"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|segment| segment["cidr"].as_str())
        .fold(BTreeMap::new(), |mut acc, cidr| {
            *acc.entry(cidr.to_string()).or_insert(0) += 1;
            acc
        });
    let mut expected: BTreeSet<String> = BTreeSet::new();
    for frame in read_jsonl(&fixture_dir().join("edge.jsonl")) {
        for interface in frame["payload"]["interfaces"]
            .as_array()
            .into_iter()
            .flatten()
        {
            for address in interface["addresses"].as_array().into_iter().flatten() {
                let ip = address["ip"].as_str().expect("ip");
                let prefix = address["prefix"].as_u64().expect("prefix");
                let cidr = network_address(&format!("{ip}/{prefix}"));
                if cloud_cidrs.get(&cidr) == Some(&1) {
                    continue;
                }
                expected.insert(cidr);
            }
        }
    }

    let actual: BTreeSet<String> = segments(&service, tenant_id)
        .into_iter()
        .filter(|segment| {
            segment.stale_at.is_none()
                && segment.network_domain_id == Some(default_id)
                && segment.cloud_account.is_none()
        })
        .filter_map(|segment| segment.cidr)
        .collect();

    assert_eq!(
        actual, expected,
        "兜底域的端侧段与样本里的地址不一一对应（重复建段 / 漏段）"
    );

    // 云子网一个都不许出现在兜底域。
    let leaked: Vec<_> = segments(&service, tenant_id)
        .into_iter()
        .filter(|segment| {
            segment.stale_at.is_none()
                && segment.network_domain_id == Some(default_id)
                && segment.cloud_account.is_some()
        })
        .map(|segment| segment.cidr.unwrap_or_default())
        .collect();
    assert!(leaked.is_empty(), "兜底域里有云子网：{leaked:?}");
}

/// 主机一台都不能丢：样本里每台机都要有行，报过地址的都要有敞开关联。
#[test]
fn replaying_the_site_snapshot_keeps_every_host() {
    let (service, tenant_id) = replay();
    let hosts = hosts(&service, tenant_id);
    let by_name: BTreeMap<&str, &HostInventory> = hosts
        .iter()
        .map(|host| (host.host_name.as_str(), host))
        .collect();

    for frame in read_jsonl(&fixture_dir().join("edge.jsonl")) {
        let name = frame["payload"]["hosts"][0]["hostname"]
            .as_str()
            .expect("hostname");
        let host = by_name
            .get(name)
            .unwrap_or_else(|| panic!("端侧主机 {name} 没有落库"));

        let open = RuntimeStore::list_host_net_assocs(service.store(), host.host_id, full_page())
            .expect("assocs")
            .into_iter()
            .filter(|assoc| assoc.validity.valid_to.is_none())
            .count();
        let addresses = frame["payload"]["interfaces"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|interface| interface["addresses"].as_array().into_iter().flatten())
            .count();
        assert_eq!(
            open, addresses,
            "端侧主机 {name} 的敞开关联数对不上（报 {addresses} 个地址）"
        );
    }

    // 云主机：样本里每条「主机 + 子网」都要变成一条敞开关联。
    let cloud = read_json(&fixture_dir().join("cloud.json"));
    for host_payload in cloud["payload"]["hosts"].as_array().into_iter().flatten() {
        let name = host_payload["hostname"].as_str().expect("hostname");
        let host = by_name
            .get(name)
            .unwrap_or_else(|| panic!("云主机 {name} 没有落库"));
        let open = RuntimeStore::list_host_net_assocs(service.store(), host.host_id, full_page())
            .expect("assocs")
            .into_iter()
            .filter(|assoc| assoc.validity.valid_to.is_none())
            .count();
        assert_eq!(open, 1, "云主机 {name} 应该挂在子网上");
    }

    assert_eq!(
        hosts.len(),
        22,
        "现场精简集是 22 台现役主机（13 端侧 + 9 云）"
    );
}

/// 端侧主机应该落在它所在 VPC 的子网上（唯一 CIDR 认领）。
///
/// 现场的五台端侧机分别在 `10.118/10.158/10.168/10.178` 这几个网段上，
/// 而它们各自恰好是 vpc-lab / vpc-sec / vpc-dev / vpc-ops 的唯一子网。
#[test]
fn replaying_the_site_snapshot_puts_edge_hosts_on_their_vpc_subnet() {
    let (service, tenant_id) = replay();
    let hosts = hosts(&service, tenant_id);
    let by_name: BTreeMap<&str, &HostInventory> = hosts
        .iter()
        .map(|host| (host.host_name.as_str(), host))
        .collect();

    let cloud_segments: BTreeMap<String, Uuid> = segments(&service, tenant_id)
        .into_iter()
        .filter(|segment| segment.external_ref.is_some() && segment.stale_at.is_none())
        .filter_map(|segment| segment.cidr.map(|cidr| (cidr, segment.network_segment_id)))
        .collect();

    let mut adopted = 0usize;
    for frame in read_jsonl(&fixture_dir().join("edge.jsonl")) {
        let name = frame["payload"]["hosts"][0]["hostname"]
            .as_str()
            .expect("hostname");
        let host = by_name
            .get(name)
            .unwrap_or_else(|| panic!("端侧主机 {name} 没有落库"));
        let open: Vec<Uuid> =
            RuntimeStore::list_host_net_assocs(service.store(), host.host_id, full_page())
                .expect("assocs")
                .into_iter()
                .filter(|assoc| assoc.validity.valid_to.is_none())
                .map(|assoc| assoc.network_segment_id)
                .collect();

        for interface in frame["payload"]["interfaces"]
            .as_array()
            .into_iter()
            .flatten()
        {
            for address in interface["addresses"].as_array().into_iter().flatten() {
                let ip = address["ip"].as_str().expect("ip");
                let prefix = address["prefix"].as_u64().expect("prefix");
                let cidr = network_address(&format!("{ip}/{prefix}"));
                if let Some(segment_id) = cloud_segments.get(&cidr) {
                    assert!(
                        open.contains(segment_id),
                        "{name} 在 {cidr} 上，应该关联到云子网 {segment_id}"
                    );
                    adopted += 1;
                }
            }
        }
    }

    assert!(
        adopted >= 5,
        "现场样本里至少 5 台端侧机落在 VPC 子网上（实际 {adopted} 条）"
    );

    // 认领过的那几个 CIDR 不再在兜底域另建一份。
    let domains = domains(&service, tenant_id);
    let default_id = domains
        .iter()
        .find(|domain| domain.name == "default")
        .map(|domain| domain.network_domain_id)
        .expect("兜底域");
    let default_cidrs: BTreeSet<String> = segments(&service, tenant_id)
        .into_iter()
        .filter(|segment| segment.network_domain_id == Some(default_id))
        .filter_map(|segment| segment.cidr)
        .collect();
    for adopted_cidr in ["10.118.0.0/24", "10.158.0.0/24", "10.178.0.0/24"] {
        assert!(
            !default_cidrs.contains(adopted_cidr),
            "{adopted_cidr} 已被认领，不该再出现在兜底域"
        );
    }
}

/// 同一批帧重放两遍，拓扑不能变：身份是确定的（`segment_uuid` / 主机 id），
/// 重复回放只该刷新时间戳，不该建出第二份段或第二条关联。
#[test]
fn replaying_the_site_snapshot_twice_is_idempotent() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id =
        TenantId(Uuid::parse_str("11111111-2222-3333-4444-555555555555").expect("tenant uuid"));

    ingest_all(&service, tenant_id, 0);
    let first = topology_digest(&service, tenant_id);
    ingest_all(&service, tenant_id, 1);
    let second = topology_digest(&service, tenant_id);

    assert_eq!(
        first, second,
        "重放两遍的拓扑摘要必须一致（活段 / 全部段 / 域 / 主机 / 敞开关联）"
    );
}

/// 现场的三层网络不能混在一块：`docker0` / `br-*` 是容器层，`wt0` 是 overlay 层。
/// 层记在关联上（同一 CIDR 可能在这台机是物理、在那台机是桥）。
#[test]
fn replaying_the_site_snapshot_keeps_the_layers_apart() {
    let (service, tenant_id) = replay();
    let hosts = hosts(&service, tenant_id);
    let segments_by_id: BTreeMap<Uuid, NetworkSegment> = segments(&service, tenant_id)
        .into_iter()
        .map(|segment| (segment.network_segment_id, segment))
        .collect();

    let mut physical_segments: BTreeSet<String> = BTreeSet::new();
    for host in &hosts {
        for assoc in RuntimeStore::list_host_net_assocs(service.store(), host.host_id, full_page())
            .expect("assocs")
            .into_iter()
            .filter(|assoc| assoc.validity.valid_to.is_none())
        {
            // 层跟着网卡名走；没报网卡名的旧路径按物理层存。
            match assoc.iface_name.as_deref() {
                Some(name) => {
                    let expected = classify_interface(name)
                        .unwrap_or_else(|| panic!("每端点噪声不该建段：{name}"));
                    assert_eq!(assoc.layer, expected, "{name} 的层不对");
                }
                None => assert_eq!(assoc.layer, NetworkLayer::Physical),
            }
            if assoc.layer == NetworkLayer::Physical {
                let segment = segments_by_id
                    .get(&assoc.network_segment_id)
                    .expect("assoc 指向的段存在");
                if let Some(cidr) = &segment.cidr {
                    physical_segments.insert(cidr.clone());
                }
            }
        }
    }

    // 物理层里必须没有容器桥 / overlay。
    for unexpected in [
        "172.17.0.0/16",
        "172.18.0.0/16",
        "172.19.0.0/16",
        "100.74.0.0/16",
        "fd96:b0cc:d7c:c1d3::/64",
    ] {
        assert!(
            !physical_segments.contains(unexpected),
            "物理层里混进了非物理网段：{unexpected}"
        );
    }
    // 真实的物理网段要在。
    assert!(physical_segments.contains("10.168.0.0/24"));
    assert!(physical_segments.contains("10.118.0.0/24"));
    assert!(physical_segments.contains("10.158.0.0/24"));
    assert!(physical_segments.contains("10.178.0.0/24"));
}
