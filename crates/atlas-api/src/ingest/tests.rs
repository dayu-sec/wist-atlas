use atlas_domain::{IngestEnvelope, IngestMode, NetworkLayer, SourceKind, TenantId};
use chrono::Utc;
use orion_error::conversion::ToStructError;
use orion_error::reason::ErrorIdentityProvider;
use serde_json::json;
use uuid::Uuid;

use super::{
    InMemoryIngestJobRecorder, IngestJobStatus, IngestService, extract_business_catalog_candidates,
    extract_cloud_network_attachment_candidates, extract_cloud_network_candidates,
    extract_elastic_ip_candidates, extract_host_candidates,
    extract_host_exposure_extended_fact_candidates, extract_host_telemetry_candidates,
    extract_library_candidates, extract_nat_gateway_candidates, extract_network_acl_candidates,
    extract_network_domain_candidates, extract_network_interface_candidates,
    extract_network_segment_candidates, extract_process_extended_fact_candidates,
    extract_process_runtime_candidates, extract_process_telemetry_candidates,
    extract_public_address_candidates, extract_responsibility_assignment_candidates,
    extract_security_group_candidates, extract_service_endpoint_candidates,
    extract_software_candidates, extract_subject_candidates, extract_vpc_peering_candidates,
    json_fields::{network_cidr, normalize_cidr},
};

fn envelope(payload_inline: serde_json::Value) -> IngestEnvelope {
    IngestEnvelope {
        ingest_id: "ing-1".to_string(),
        source_kind: SourceKind::BatchImport,
        source_name: "test".to_string(),
        ingest_mode: IngestMode::Snapshot,
        tenant_id: TenantId(Uuid::new_v4()),
        environment_id: None,
        observed_at: None,
        received_at: Utc::now(),
        payload_ref: None,
        payload_inline: Some(payload_inline),
        metadata: Default::default(),
    }
}

#[test]
fn submit_records_ingest_job() {
    let recorder = InMemoryIngestJobRecorder::default();
    let service = IngestService::new(recorder.clone());
    let record = service.submit(envelope(json!({ "items": [] }))).unwrap();

    assert_eq!(record.status, IngestJobStatus::Accepted);
    assert_eq!(recorder.records().unwrap().len(), 1);
}

#[test]
fn submit_rejects_delta_until_supported() {
    let recorder = InMemoryIngestJobRecorder::default();
    let service = IngestService::new(recorder);
    let mut env = envelope(json!({ "items": [] }));
    env.ingest_mode = IngestMode::Delta;

    let err = service.submit(env).unwrap_err();
    assert_eq!(
        err.reason().stable_code(),
        "biz.atlas.api.ingest_mode_unsupported"
    );
}

#[test]
fn extract_business_catalog_from_items() {
    let extracted = extract_business_catalog_candidates(&envelope(json!({
        "items": [{
            "external_ref": "svc-1",
            "business_name": "payments",
            "system_name": "checkout",
            "service_name": "billing",
            "service_type": "application",
            "boundary": "internal"
        }]
    })))
    .unwrap();

    let candidate = &extracted.candidates[0];
    assert_eq!(candidate.business_name, "payments");
    assert_eq!(candidate.service_name.as_deref(), Some("billing"));
}

#[test]
fn extract_hosts_from_hosts_field() {
    let extracted = extract_host_candidates(&envelope(json!({
        "hosts": [{
            "external_ref": "host-1",
            "host_name": "node-01",
            "machine_id": "machine-01",
            "os_name": "linux",
            "os_type": "linux"
        }]
    })))
    .unwrap();

    let candidate = &extracted.candidates[0];
    assert_eq!(candidate.host_name, "node-01");
    assert_eq!(candidate.machine_id.as_deref(), Some("machine-01"));
    assert_eq!(candidate.os_type.as_deref(), Some("linux"));
}

#[test]
fn extract_hosts_reads_cloud_attributes() {
    let extracted = extract_host_candidates(&envelope(json!({
        "hosts": [{
            "host_name": "node-cloud",
            "private_ips": ["10.0.1.10", "10.0.1.11"],
            "public_ips": ["203.0.113.10"],
            "ipv6_addresses": ["2001:db8::1"],
            "region": "ap-guangzhou",
            "region_name": "华南地区(广州)",
            "zone": "ap-guangzhou-6",
            "vpc_external_ref": "vpc-1",
            "cpu_core_num": 4,
            "memory_mib": 8192,
            "security_group_ids": ["sg-1"],
            "tags": [{"Key": "env", "Value": "prod"}],
            "charge_type": "POSTPAID_BY_HOUR",
            "project_id": "0",
            "project_name": "默认项目"
        }]
    })))
    .unwrap();

    let cloud = extracted.candidates[0].cloud.as_ref().expect("cloud attrs");
    assert_eq!(cloud.private_ips, ["10.0.1.10", "10.0.1.11"]);
    assert_eq!(cloud.public_ips, ["203.0.113.10"]);
    assert_eq!(cloud.ipv6_addresses, ["2001:db8::1"]);
    assert_eq!(cloud.region.as_deref(), Some("ap-guangzhou"));
    assert_eq!(cloud.region_name.as_deref(), Some("华南地区(广州)"));
    assert_eq!(cloud.zone.as_deref(), Some("ap-guangzhou-6"));
    assert_eq!(cloud.vpc_external_ref.as_deref(), Some("vpc-1"));
    assert_eq!(cloud.cpu_core_num, Some(4));
    assert_eq!(cloud.memory_mib, Some(8192));
    assert_eq!(cloud.security_group_ids, ["sg-1"]);
    assert_eq!(cloud.tags.as_ref().map(Vec::len), Some(1));
    assert_eq!(cloud.charge_type.as_deref(), Some("POSTPAID_BY_HOUR"));
    assert_eq!(cloud.project_external_ref.as_deref(), Some("0"));
    assert_eq!(cloud.project_name.as_deref(), Some("默认项目"));
}

#[test]
fn extract_hosts_ignores_an_unrelated_cpu_field() {
    // `cpu` 不是一个被采集侧用过的字段名。如果拿它当 `cpu_core_num` 的别名，
    // 厂商型号那种字符串会把整帧判成 `field_invalid` —— 一个未知字段不该拒整帧。
    let extracted = extract_host_candidates(&envelope(json!({
        "hosts": [{
            "host_name": "node-edge",
            "cpu": "Intel(R) Xeon(R) Platinum 8255C",
            "cpu_core_num": 8
        }]
    })))
    .unwrap();

    let cloud = extracted.candidates[0].cloud.as_ref().expect("cloud attrs");
    assert_eq!(cloud.cpu_core_num, Some(8), "只认 `cpu_core_num`");
}

#[test]
fn extract_hosts_leaves_cloud_attributes_absent_for_edge_hosts() {
    // 端侧帧不带这些键：必须保持 None，否则 `merge_from` 会把云侧已有属性覆掉。
    let extracted = extract_host_candidates(&envelope(json!({
        "hosts": [{ "host_name": "node-edge", "machine_id": "machine-1" }]
    })))
    .unwrap();
    assert!(extracted.candidates[0].cloud.is_none());
}

#[test]
fn extract_elastic_ips_reads_cloud_attributes() {
    let extracted = extract_elastic_ip_candidates(&envelope(json!({
        "elastic_ips": [{
            "external_ref": "eip-1",
            "address": "203.0.113.10",
            "status": "BIND",
            "address_type": "WanIP",
            "region": "ap-guangzhou",
            "provider": "BGP",
            "charge_type": "TRAFFIC_POSTPAID_BY_HOUR",
            "bandwidth_mbps": 10,
            "bound_instance_ref": "ins-1",
            "bound_instance_type": "CVM"
        }]
    })))
    .unwrap();

    let candidate = &extracted.candidates[0];
    assert_eq!(candidate.address_type.as_deref(), Some("WanIP"));
    assert_eq!(candidate.region.as_deref(), Some("ap-guangzhou"));
    assert_eq!(candidate.provider.as_deref(), Some("BGP"));
    assert!(extracted.reported);
}

#[test]
fn extract_network_cloud_attributes() {
    let domains = extract_network_domain_candidates(&envelope(json!({
        "network_domains": [{
            "external_ref": "vpc-1",
            "name": "prod-vpc",
            "cidr": "10.0.0.0/16",
            "region": "ap-guangzhou",
            "region_name": "华南地区(广州)",
            "tags": [{"Key": "env", "Value": "prod"}]
        }]
    })))
    .unwrap();
    let domain = &domains.candidates[0];
    assert_eq!(domain.region.as_deref(), Some("ap-guangzhou"));
    assert_eq!(domain.region_name.as_deref(), Some("华南地区(广州)"));
    assert_eq!(domain.tags.as_ref().map(Vec::len), Some(1));

    let segments = extract_network_segment_candidates(&envelope(json!({
        "network_segments": [{
            "segment_name": "prod-a",
            "cidr": "10.0.1.0/24",
            "external_ref": "subnet-1",
            "parent_external_ref": "vpc-1",
            "region": "ap-guangzhou",
            "region_name": "华南地区(广州)",
            "zone": "ap-guangzhou-6",
            "route_table_id": "rtb-1",
            "network_acl_id": "acl-1",
            "tags": [{"Key": "env", "Value": "prod"}]
        }]
    })))
    .unwrap();
    let segment = &segments.candidates[0];
    assert_eq!(segment.region.as_deref(), Some("ap-guangzhou"));
    assert_eq!(segment.zone.as_deref(), Some("ap-guangzhou-6"));
    assert_eq!(segment.route_table_id.as_deref(), Some("rtb-1"));
    assert_eq!(segment.network_acl_id.as_deref(), Some("acl-1"));
    assert_eq!(segment.tags.as_ref().map(Vec::len), Some(1));
}

#[test]
fn extract_hosts_from_target_edge_rows() {
    let extracted = extract_host_candidates(&envelope(json!({
        "hosts": [{
            "hostname": "node-01",
            "machine_id": "machine-01",
            "os": {
                "name": "linux",
                "version": "6.8.0",
                "type": "linux"
            }
        }]
    })))
    .unwrap();

    let candidate = &extracted.candidates[0];
    assert_eq!(candidate.host_name, "node-01");
    assert_eq!(candidate.os_name.as_deref(), Some("linux"));
    assert_eq!(candidate.os_version.as_deref(), Some("6.8.0"));
    assert_eq!(candidate.os_type.as_deref(), Some("linux"));
}

#[test]
fn extract_hosts_from_edge_host_fact_payload() {
    let extracted = extract_host_candidates(&envelope(json!({
        "target_kind": "host",
        "target_ref": "hostname:node-05",
        "external_ref": "hostname:node-05",
        "host_name": "node-05",
        "machine_id": "hostname:node-05"
    })))
    .unwrap();

    let candidate = &extracted.candidates[0];
    assert_eq!(candidate.host_name, "node-05");
    assert_eq!(candidate.machine_id.as_deref(), Some("hostname:node-05"));
    assert_eq!(candidate.external_ref.as_deref(), Some("hostname:node-05"));
}

#[test]
fn extract_hosts_does_not_treat_edge_process_fact_as_host() {
    let extracted = extract_host_candidates(&envelope(json!({
        "target_kind": "process",
        "target_ref": "hostname:node-05:pid:123",
        "external_ref": "hostname:node-05:pid:123",
        "pid": "123"
    })))
    .unwrap();

    assert!(extracted.candidates.is_empty());
}

#[test]
fn extract_network_segments_from_segment_rows() {
    let extracted = extract_network_segment_candidates(&envelope(json!({
        "network_segments": [{
            "segment_name": "office-lan",
            "cidr": "192.168.10.0/24",
            "gateway_ip": "192.168.10.1"
        }]
    })))
    .unwrap();

    let candidate = &extracted.candidates[0];
    assert_eq!(candidate.segment_name.as_deref(), Some("office-lan"));
    assert_eq!(candidate.cidr.as_deref(), Some("192.168.10.0/24"));
    assert_eq!(candidate.ip_addr, None);
}

#[test]
fn extract_network_segments_from_ip_rows() {
    let extracted = extract_network_segment_candidates(&envelope(json!({
        "ips": [{
            "ip": "10.0.0.12",
            "iface_name": "eth0"
        }]
    })))
    .unwrap();

    let candidate = &extracted.candidates[0];
    assert_eq!(candidate.ip_addr.as_deref(), Some("10.0.0.12"));
    assert_eq!(candidate.iface_name.as_deref(), Some("eth0"));
    assert_eq!(candidate.cidr, None);
}

#[test]
fn extract_network_segments_from_target_interfaces() {
    let extracted = extract_network_segment_candidates(&envelope(json!({
        "hosts": [{
            "hostname": "node-01",
            "machine_id": "machine-01"
        }],
        "interfaces": [{
            "host_ref": "node-01",
            "name": "eth0",
            "addresses": [{
                "family": "ipv4",
                "ip": "192.168.10.52",
                "prefix": 24,
                "gateway": "192.168.10.1"
            }]
        }]
    })))
    .unwrap();

    let candidate = &extracted.candidates[0];
    assert_eq!(candidate.host_name.as_deref(), Some("node-01"));
    assert_eq!(candidate.iface_name.as_deref(), Some("eth0"));
    assert_eq!(candidate.ip_addr.as_deref(), Some("192.168.10.52"));
    assert_eq!(candidate.cidr.as_deref(), Some("192.168.10.0/24"));
    assert_eq!(candidate.segment_name.as_deref(), Some("192.168.10.0/24"));
}

#[test]
fn extract_network_segments_normalizes_cidr_to_the_network_address() {
    // 现场的实际形状：上报的 `cidr` 是「主机地址/掩码」。用它建段会让同一个 /24
    // 里每台机各成一个「子网」（10.168.0.12/24、10.168.0.97/24 …）。
    let extracted = extract_network_segment_candidates(&envelope(json!({
        "hosts": [{ "hostname": "node-01", "machine_id": "machine-01" }],
        "interfaces": [{
            "host_ref": "node-01",
            "name": "eth0",
            "addresses": [{
                "family": "ipv4",
                "ip": "10.168.0.12",
                "prefix": 24,
                "cidr": "10.168.0.12/24"
            }]
        }]
    })))
    .unwrap();

    let candidate = &extracted.candidates[0];
    assert_eq!(candidate.cidr.as_deref(), Some("10.168.0.0/24"));
    assert_eq!(candidate.segment_name.as_deref(), Some("10.168.0.0/24"));
    // 主机自己的地址仍按原样保留（它才是「这台机是谁」）。
    assert_eq!(candidate.ip_addr.as_deref(), Some("10.168.0.12"));
}

#[test]
fn extract_network_segments_skips_virtual_interfaces() {
    // k8s 节点：`kube-ipvs0` 挂着每个 Service 的 ClusterIP，不是主机所在网段。
    let extracted = extract_network_segment_candidates(&envelope(json!({
        "hosts": [{ "hostname": "node-01", "machine_id": "machine-01" }],
        "interfaces": [
            {
                "host_ref": "node-01",
                "name": "kube-ipvs0",
                "addresses": [
                    { "family": "ipv4", "ip": "10.96.0.1", "prefix": 32 },
                    { "family": "ipv4", "ip": "10.98.12.127", "prefix": 32 }
                ]
            },
            {
                "host_ref": "node-01",
                "name": "eth0",
                "addresses": [{ "family": "ipv4", "ip": "10.168.0.12", "prefix": 24 }]
            }
        ]
    })))
    .unwrap();

    assert_eq!(extracted.candidates.len(), 1);
    assert_eq!(extracted.candidates[0].iface_name.as_deref(), Some("eth0"));
    assert_eq!(
        extracted.candidates[0].cidr.as_deref(),
        Some("10.168.0.0/24")
    );
}

#[test]
fn extract_network_segments_classifies_docker_bridges_as_container_layer() {
    // `docker0` / `br-*` 是真实的网络，但属于**容器层**：段要建、数据要留，
    // 拓扑默认只看物理层时它们不该出现。
    let extracted = extract_network_segment_candidates(&envelope(json!({
        "hosts": [{ "hostname": "node-01", "machine_id": "machine-01" }],
        "interfaces": [
            {
                "host_ref": "node-01",
                "name": "docker0",
                "addresses": [{ "family": "ipv4", "ip": "172.17.0.1", "prefix": 16 }]
            },
            {
                "host_ref": "node-01",
                "name": "br-afa95e6833a2",
                "addresses": [{ "family": "ipv4", "ip": "172.18.0.1", "prefix": 16 }]
            },
            {
                "host_ref": "node-01",
                "name": "eth0",
                "addresses": [{ "family": "ipv4", "ip": "10.168.0.12", "prefix": 24 }]
            }
        ]
    })))
    .unwrap();

    let cidrs: Vec<_> = extracted
        .candidates
        .iter()
        .filter_map(|candidate| candidate.cidr.as_deref())
        .collect();
    assert_eq!(
        cidrs,
        vec!["172.17.0.0/16", "172.18.0.0/16", "10.168.0.0/24"]
    );
    let layers: Vec<_> = extracted
        .candidates
        .iter()
        .map(|candidate| candidate.iface_layer)
        .collect();
    assert_eq!(
        layers,
        vec![
            NetworkLayer::Container,
            NetworkLayer::Container,
            NetworkLayer::Physical
        ]
    );
}

#[test]
fn extract_network_segments_classifies_vpn_overlays_as_overlay_layer() {
    // `wt0` 是隧道网卡：它不是这台机在物理网络里的位置，但它是真实的网络，要建段。
    let extracted = extract_network_segment_candidates(&envelope(json!({
        "hosts": [{ "hostname": "node-01", "machine_id": "machine-01" }],
        "interfaces": [
            {
                "host_ref": "node-01",
                "name": "wt0",
                "addresses": [
                    { "family": "ipv4", "ip": "100.74.111.48", "prefix": 16 },
                    { "family": "ipv6", "ip": "fd96:b0cc:d7c:c1d3:44cc:4c54:d304:2f5a", "prefix": 64 }
                ]
            },
            {
                "host_ref": "node-01",
                "name": "eth0",
                "addresses": [{ "family": "ipv4", "ip": "10.168.0.12", "prefix": 24 }]
            }
        ]
    })))
    .unwrap();

    assert_eq!(extracted.candidates.len(), 3);
    assert_eq!(extracted.candidates[0].iface_layer, NetworkLayer::Overlay);
    assert_eq!(extracted.candidates[1].iface_layer, NetworkLayer::Overlay);
    assert_eq!(extracted.candidates[2].iface_layer, NetworkLayer::Physical);
    assert_eq!(
        extracted.candidates[0].cidr.as_deref(),
        Some("100.74.0.0/16")
    );
}

#[test]
fn network_cidr_normalizes_ipv6_too() {
    // /64 的地址归一化后才是网段；不归一化会让同一段里每台机各成一个「子网」。
    assert_eq!(
        network_cidr("fd96:b0cc:d7c:c1d3:44cc:4c54:d304:2f5a", 64),
        "fd96:b0cc:d7c:c1d3::/64"
    );
    assert_eq!(network_cidr("10.168.0.12", 24), "10.168.0.0/24");
    // 拿不到合法的 ip / 前缀时原样返回，不猜。
    assert_eq!(network_cidr("not-an-ip", 24), "not-an-ip/24");
}

#[test]
fn extract_network_segments_from_edge_network_fact_payload() {
    let extracted = extract_network_segment_candidates(&envelope(json!({
        "target_kind": "network_interface",
        "host_name": "node-06",
        "machine_id": "hostname:node-06",
        "iface_name": "eth0",
        "ip": "192.168.20.15",
        "prefix": 24,
        // 上报的 cidr 是「主机地址/掩码」，不能拿它当中段身份。
        "cidr": "192.168.20.15/24",
        "gateway": "192.168.20.1"
    })))
    .unwrap();

    let candidate = &extracted.candidates[0];
    assert_eq!(candidate.host_name.as_deref(), Some("node-06"));
    assert_eq!(candidate.machine_id.as_deref(), Some("hostname:node-06"));
    assert_eq!(candidate.iface_name.as_deref(), Some("eth0"));
    assert_eq!(candidate.ip_addr.as_deref(), Some("192.168.20.15"));
    assert_eq!(candidate.cidr.as_deref(), Some("192.168.20.0/24"));
    assert_eq!(candidate.gateway_ip.as_deref(), Some("192.168.20.1"));
    assert_eq!(candidate.segment_name.as_deref(), Some("192.168.20.0/24"));
}

#[test]
fn extract_network_segments_normalizes_cidr_without_ip_and_prefix() {
    // 只有 `cidr`（常见于 ip_address 单事实）：它仍是「主机地址/掩码」，不归一化
    // 就等于把归一化留了个后门 —— 同一个 /24 里每台机又会各成一段。
    let extracted = extract_network_segment_candidates(&envelope(json!({
        "target_kind": "network_interface",
        "host_name": "node-07",
        "iface_name": "eth0",
        "cidr": "10.168.0.97/24"
    })))
    .unwrap();

    assert_eq!(
        extracted.candidates[0].cidr.as_deref(),
        Some("10.168.0.0/24")
    );
    assert_eq!(
        extracted.candidates[0].segment_name.as_deref(),
        Some("10.168.0.0/24")
    );

    // `interfaces[].addresses[]` 那条路径同样要兜住。
    let extracted = extract_network_segment_candidates(&envelope(json!({
        "hosts": [{ "hostname": "node-08", "machine_id": "machine-08" }],
        "interfaces": [{
            "host_ref": "node-08",
            "name": "eth0",
            "addresses": [{ "family": "ipv4", "cidr": "192.168.20.15/24" }]
        }]
    })))
    .unwrap();
    assert_eq!(
        extracted.candidates[0].cidr.as_deref(),
        Some("192.168.20.0/24")
    );

    // 拿不到合法前缀时原样保留，不猜。
    assert_eq!(normalize_cidr("not-an-ip/24"), "not-an-ip/24");
    assert_eq!(normalize_cidr("10.0.0.0/abc"), "10.0.0.0/abc");
    assert_eq!(normalize_cidr("10.0.0.5"), "10.0.0.5");
}

#[test]
fn extract_network_segments_skips_virtual_edge_network_fact() {
    // 单事实路径（不包在 `interfaces[]` 里）也要滤虚拟网卡：k8s 节点的
    // `kube-ipvs0` 每个 Service 挂一个 /32。
    let extracted = extract_network_segment_candidates(&envelope(json!({
        "target_kind": "network_interface",
        "host_name": "node-09",
        "iface_name": "kube-ipvs0",
        "ip": "10.96.0.1",
        "prefix": 32
    })))
    .unwrap();

    assert!(extracted.candidates.is_empty());
    // 关键：不能报 `reported: true` + 空结果 —— 同一 scope 下真实网卡的段
    // 会被当成「这一帧没看到」而退役。
    assert!(!extracted.reported, "虚拟网卡的单事实不构成网段观测");
}

#[test]
fn extract_network_segments_does_not_read_row_name_as_interface() {
    // `name` 在这一层可能已经是段名（不是网卡名），拿它做虚拟网卡过滤会误杀
    // 叫 `vnet-prod` / `kube-lan` 这类真实网段。只认显式的 `iface_name`。
    let extracted = extract_network_segment_candidates(&envelope(json!({
        "target_kind": "network_interface",
        "host_name": "node-10",
        "name": "vnet-prod",
        "ip": "10.30.0.5",
        "prefix": 24
    })))
    .unwrap();

    assert_eq!(extracted.candidates.len(), 1);
    assert!(extracted.reported);
    assert_eq!(
        extracted.candidates[0].cidr.as_deref(),
        Some("10.30.0.0/24")
    );
}

#[test]
fn extract_network_segments_does_not_treat_edge_process_fact_as_network() {
    let extracted = extract_network_segment_candidates(&envelope(json!({
        "target_kind": "process",
        "pid": "123",
        "external_ref": "hostname:node-06:pid:123"
    })))
    .unwrap();

    assert!(extracted.candidates.is_empty());
}

#[test]
fn extract_process_runtime_from_edge_process_fact_payload() {
    let extracted = extract_process_runtime_candidates(&envelope(json!({
        "target_kind": "process",
        "host_name": "node-08",
        "machine_id": "hostname:node-08",
        "pid": "231",
        "identity": "ps_lstart:Tue May 12 05:38:01 2026",
        "process_key": "hostname:node-08:pid:231:ps_lstart:Tue May 12 05:38:01 2026",
        "executable_name": "/usr/sbin/sshd",
        "observed_at": "2026-05-12T03:16:03Z"
    })))
    .unwrap();

    let candidate = &extracted.candidates[0];
    assert_eq!(candidate.host_name.as_deref(), Some("node-08"));
    assert_eq!(candidate.machine_id.as_deref(), Some("hostname:node-08"));
    assert_eq!(candidate.pid, 231);
    assert_eq!(candidate.executable, "/usr/sbin/sshd");
    assert_eq!(
        candidate.identity.as_deref(),
        Some("ps_lstart:Tue May 12 05:38:01 2026")
    );
    assert_eq!(candidate.service_ref, None);
    assert!(candidate.observed_at.is_some());
}

#[test]
fn observed_at_later_than_receipt_is_capped_at_receipt() {
    // 时钟偏快的 agent 会把窗口起点写成未来：之后每一次收尾都只能靠 1µs 兜底，
    // `last_seen_at` 也会显示未来时间。push 协议下「观测先于送达」恒成立。
    let received_at = Utc::now();

    let at = |observed: chrono::DateTime<Utc>| {
        let mut item = envelope(json!({
            "processes": [{
                "pid": 1,
                "executable": "/usr/sbin/sshd",
                "host_name": "node-09",
                "observed_at": observed.to_rfc3339()
            }]
        }));
        item.received_at = received_at;
        extract_process_runtime_candidates(&item)
            .unwrap()
            .candidates[0]
            .observed_at
            .map(|value| value.0)
    };

    assert_eq!(
        at(received_at + chrono::Duration::hours(2)),
        Some(received_at),
        "未来时刻必须收口到本帧接收时刻"
    );
    assert_eq!(
        at(received_at - chrono::Duration::hours(1)),
        Some(received_at - chrono::Duration::hours(1)),
        "过去的观测时刻原样保留"
    );
}

#[test]
fn extract_process_runtime_from_processes_array() {
    let extracted = extract_process_runtime_candidates(&envelope(json!({
        "processes": [
            {
                "pid": "231",
                "host_name": "node-08",
                "machine_id": "machine-08",
                "identity": "ps_lstart:a",
                "executable_name": "/usr/sbin/sshd"
            },
            {
                "pid": "232",
                "host_ref": "node-08",
                "machine_id": "machine-08",
                "identity": "ps_lstart:b",
                "executable_name": "/usr/bin/nginx"
            }
        ]
    })))
    .unwrap();

    assert_eq!(extracted.candidates.len(), 2);
    assert_eq!(extracted.candidates[0].pid, 231);
    assert_eq!(extracted.candidates[1].pid, 232);
    assert_eq!(extracted.candidates[1].executable, "/usr/bin/nginx");
    assert_eq!(
        extracted.candidates[1].host_name.as_deref(),
        Some("node-08")
    );
    assert_eq!(
        extracted.candidates[1].machine_id.as_deref(),
        Some("machine-08")
    );
}

#[test]
fn extract_process_runtime_from_empty_processes_array_yields_nothing() {
    // 空数组是「这个快照里没有进程」，**不是**「没有 processes 字段」。
    // 不能落回单对象路径 —— 那里会去看顶层 pid，把信封自己的字段当成一个进程。
    let extracted = extract_process_runtime_candidates(&envelope(json!({
        "processes": [],
        "pid": "999",
        "process_key": "machine-08:pid:999:start:1",
        "executable_name": "/usr/sbin/sshd"
    })))
    .unwrap();

    assert!(extracted.candidates.is_empty());
}

#[test]
fn extract_process_runtime_treats_a_null_processes_field_as_absent() {
    // 生产端把可选列表序列化成 `null` 是常态；一个 `null` 不该让整个信封被打回。
    let extracted = extract_process_runtime_candidates(&envelope(json!({
        "processes": null,
        "pid": "999",
        "process_key": "machine-08:pid:999:start:1",
        "executable_name": "/usr/sbin/sshd"
    })))
    .unwrap();

    assert_eq!(extracted.candidates.len(), 1);
    assert_eq!(extracted.candidates[0].pid, 999);
}

#[test]
fn extract_process_runtime_processes_array_wins_over_top_level_fact() {
    // 两种形状同时在（网关补字段是常态）：数组是权威，不能两个路径都跑一遍导致重复计数。
    let extracted = extract_process_runtime_candidates(&envelope(json!({
        "pid": "1",
        "process_key": "machine-01:pid:1:start:1",
        "executable_name": "/sbin/launchd",
        "processes": [
            { "pid": "231", "executable_name": "/usr/sbin/sshd" },
            { "pid": "232", "executable_name": "/usr/bin/nginx" }
        ]
    })))
    .unwrap();

    assert_eq!(extracted.candidates.len(), 2);
    let pids: Vec<i32> = extracted.candidates.iter().map(|c| c.pid).collect();
    assert_eq!(pids, vec![231, 232]);
}

#[test]
fn extract_process_runtime_accepts_numeric_pid_in_a_processes_row() {
    // 目标态 `atlas.in.edge.v1` 里 `pid` 是数字，不是字符串。
    let extracted = extract_process_runtime_candidates(&envelope(json!({
        "processes": [{ "pid": 210, "executable_name": "/usr/sbin/sshd" }]
    })))
    .unwrap();

    assert_eq!(extracted.candidates.len(), 1);
    assert_eq!(extracted.candidates[0].pid, 210);
}

#[test]
fn extract_process_runtime_accepts_numeric_pid_in_an_edge_process_fact() {
    let extracted = extract_process_runtime_candidates(&envelope(json!({
        "pid": 4242,
        "process_key": "machine-08:pid:4242:start:9",
        "executable_name": "/usr/bin/nginx"
    })))
    .unwrap();

    assert_eq!(extracted.candidates.len(), 1);
    assert_eq!(extracted.candidates[0].pid, 4242);
    assert_eq!(extracted.candidates[0].executable, "/usr/bin/nginx");
}

#[test]
fn extract_process_runtime_rejects_a_non_object_processes_row() {
    let err = extract_process_runtime_candidates(&envelope(json!({
        "processes": [{ "pid": 1, "executable_name": "/a" }, "not-an-object"]
    })))
    .unwrap_err();

    assert_eq!(err.reason().stable_code(), "biz.atlas.api.field_invalid");
}

#[test]
fn extract_process_runtime_still_rejects_a_scalar_processes_field() {
    // `null` 宽容了，但类型错（比如误写成字符串）必须继续硬失败：
    // 静默当成空列表会把一个缩进错的生产端伪装成「这台机没进程」。
    let err = extract_process_runtime_candidates(&envelope(json!({
        "processes": "oops"
    })))
    .unwrap_err();

    assert_eq!(err.reason().stable_code(), "biz.atlas.api.field_invalid");
}

#[test]
fn extract_process_runtime_rejects_an_unparsable_pid() {
    let err = extract_process_runtime_candidates(&envelope(json!({
        "processes": [{ "pid": "not-a-pid", "executable_name": "/a" }]
    })))
    .unwrap_err();

    assert_eq!(err.reason().stable_code(), "biz.atlas.api.field_invalid");
}

#[test]
fn extract_process_runtime_reports_a_missing_pid() {
    let err = extract_process_runtime_candidates(&envelope(json!({
        "processes": [{ "executable_name": "/a" }]
    })))
    .unwrap_err();

    assert_eq!(err.reason().stable_code(), "biz.atlas.api.field_missing");
}

#[test]
fn extract_process_runtime_derives_host_locator_from_process_key() {
    let extracted = extract_process_runtime_candidates(&envelope(json!({
        "target_kind": "process",
        "pid": "231",
        "identity": "ps_lstart:Tue May 12 05:38:01 2026",
        "process_key": "hostname:node-08:pid:231:ps_lstart:Tue May 12 05:38:01 2026",
        "executable_name": "/usr/sbin/sshd",
        "observed_at": "2026-05-12T03:16:03Z"
    })))
    .unwrap();

    let candidate = &extracted.candidates[0];
    assert_eq!(candidate.host_name.as_deref(), Some("node-08"));
    assert_eq!(candidate.machine_id.as_deref(), Some("hostname:node-08"));
    assert_eq!(candidate.pid, 231);
}

#[test]
fn extract_process_runtime_does_not_treat_host_fact_as_process() {
    let extracted = extract_process_runtime_candidates(&envelope(json!({
        "target_kind": "host",
        "host_name": "node-08",
        "machine_id": "hostname:node-08"
    })))
    .unwrap();

    assert!(extracted.candidates.is_empty());
}

fn extfact_envelope(payload: serde_json::Value) -> IngestEnvelope {
    let mut item = envelope(payload);
    item.metadata
        .insert("schema".to_string(), "atlas.in.extfact.v1".to_string());
    item
}

#[test]
fn extract_process_extended_facts_from_payload() {
    let extracted = extract_process_extended_fact_candidates(&extfact_envelope(json!({
        "topic": "process",
        "command_id": "cmd-process-1",
        "observed_at": "2026-12-16T15:40:00Z",
        "host": { "host_name": "node-02", "machine_id": "hostname:node-02" },
        "processes": [{
            "pid": 1234,
            "identity": "linux_proc_start:123456789",
            "executable": "/usr/bin/nginx",
            "ppid": 1,
            "account": { "kind": "unix-uid", "id": "0", "name": "root" },
            "start_time": 1765790000
        }]
    })))
    .unwrap();

    assert_eq!(extracted.candidates.len(), 1);
    let candidate = &extracted.candidates[0];
    assert_eq!(candidate.host_name, "node-02");
    assert_eq!(candidate.machine_id.as_deref(), Some("hostname:node-02"));
    assert_eq!(candidate.pid, 1234);
    assert_eq!(candidate.identity, "linux_proc_start:123456789");
    assert_eq!(candidate.executable, "/usr/bin/nginx");
    assert_eq!(candidate.ppid, Some(1));
    let account = candidate.account.as_ref().expect("account");
    assert_eq!(account.kind, "unix-uid");
    assert_eq!(account.id, "0");
    assert_eq!(account.name.as_deref(), Some("root"));
    assert_eq!(
        candidate.start_time.map(|value| value.timestamp()),
        Some(1765790000)
    );
    assert_eq!(candidate.command_id, "cmd-process-1");
    assert_eq!(candidate.topic, "process");
    assert_eq!(candidate.source_name, "test");
}

#[test]
fn extract_process_extended_facts_rejects_a_non_extfact_envelope() {
    // 只有 `atlas.in.extfact.v1` 能走这个抽取器；别的 family 即使 payload 碰巧长得像
    // 也不得被当成调查事实。
    let err = extract_process_extended_fact_candidates(&envelope(json!({
        "topic": "process",
        "command_id": "cmd-process-1",
        "host": { "host_name": "node-02" },
        "processes": []
    })))
    .unwrap_err();
    assert_eq!(err.reason().stable_code(), "biz.atlas.api.field_invalid");
}

#[test]
fn extract_process_extended_facts_requires_identity() {
    let err = extract_process_extended_fact_candidates(&extfact_envelope(json!({
        "topic": "process",
        "command_id": "cmd-process-1",
        "host": { "host_name": "node-02" },
        "processes": [{ "pid": 1234, "executable": "/usr/bin/nginx" }]
    })))
    .unwrap_err();
    assert_eq!(err.reason().stable_code(), "biz.atlas.api.field_missing");
}

#[test]
fn extract_process_extended_facts_rejects_unknown_account_kind() {
    let err = extract_process_extended_fact_candidates(&extfact_envelope(json!({
        "topic": "process",
        "command_id": "cmd-process-1",
        "host": { "host_name": "node-02" },
        "processes": [{
            "pid": 1234,
            "identity": "linux_proc_start:1",
            "executable": "/usr/bin/nginx",
            "account": { "kind": "unix-name", "id": "root" }
        }]
    })))
    .unwrap_err();
    assert_eq!(err.reason().stable_code(), "biz.atlas.api.field_invalid");
}

#[test]
fn extract_process_extended_facts_rejects_negative_ppid_and_wrong_payload_schema() {
    let err = extract_process_extended_fact_candidates(&extfact_envelope(json!({
        "topic": "process",
        "command_id": "cmd-process-1",
        "host": { "host_name": "node-02" },
        "processes": [{
            "pid": 1234,
            "identity": "linux_proc_start:1",
            "executable": "/usr/bin/nginx",
            "ppid": -1
        }]
    })))
    .unwrap_err();
    assert_eq!(err.reason().stable_code(), "biz.atlas.api.field_invalid");

    let err = extract_process_extended_fact_candidates(&extfact_envelope(json!({
        "schema": "wist.extfact.process/v2",
        "topic": "process",
        "command_id": "cmd-process-1",
        "host": { "host_name": "node-02" },
        "processes": []
    })))
    .unwrap_err();
    assert_eq!(err.reason().stable_code(), "biz.atlas.api.field_invalid");
}

#[test]
fn extract_process_extended_facts_accepts_empty_process_list() {
    let extracted = extract_process_extended_fact_candidates(&extfact_envelope(json!({
        "topic": "process",
        "command_id": "cmd-process-1",
        "host": { "host_name": "node-02" },
        "processes": []
    })))
    .unwrap();
    assert!(extracted.candidates.is_empty());
}

#[test]
fn extract_process_extended_facts_rejects_unparsable_ppid_and_start_time() {
    for (field, value) in [
        ("ppid", json!("not-a-number")),
        ("ppid", json!(1.5)),
        ("start_time", json!("bad-time")),
        ("start_time", json!(1.5)),
    ] {
        let mut row = json!({
            "pid": 1234,
            "identity": "linux_proc_start:1",
            "executable": "/usr/bin/nginx"
        });
        row[field] = value;
        let err = extract_process_extended_fact_candidates(&extfact_envelope(json!({
            "topic": "process",
            "command_id": "cmd-process-1",
            "host": { "host_name": "node-02" },
            "processes": [row]
        })))
        .unwrap_err();
        assert_eq!(
            err.reason().stable_code(),
            "biz.atlas.api.field_invalid",
            "{field} should reject invalid value"
        );
    }
}

#[test]
fn extract_process_extended_facts_caps_future_observed_at_at_receipt() {
    let received_at = Utc::now();
    let mut item = extfact_envelope(json!({
        "topic": "process",
        "command_id": "cmd-process-1",
        "observed_at": (received_at + chrono::Duration::hours(2)).to_rfc3339(),
        "host": { "host_name": "node-02" },
        "processes": []
    }));
    item.received_at = received_at;
    // 只验证解析（空列表无 candidate），用单条进程验证 observed_at 封顶。
    item.payload_inline.as_mut().unwrap()["processes"] = json!([{
        "pid": 1234,
        "identity": "linux_proc_start:1",
        "executable": "/usr/bin/nginx"
    }]);
    let extracted = extract_process_extended_fact_candidates(&item).unwrap();
    assert_eq!(extracted.candidates[0].observed_at.0, received_at);
}

#[test]
fn extract_process_extended_facts_requires_host_and_command_id() {
    let err = extract_process_extended_fact_candidates(&extfact_envelope(json!({
        "topic": "process",
        "command_id": "cmd-process-1",
        "processes": []
    })))
    .unwrap_err();
    assert_eq!(err.reason().stable_code(), "biz.atlas.api.field_missing");

    let err = extract_process_extended_fact_candidates(&extfact_envelope(json!({
        "topic": "process",
        "host": { "host_name": "node-02" },
        "processes": []
    })))
    .unwrap_err();
    assert_eq!(err.reason().stable_code(), "biz.atlas.api.field_missing");
}

#[test]
fn validation_errors_are_permanent_ingest_errors_but_ingest_rejected_is_not() {
    let permanent = extract_process_extended_fact_candidates(&extfact_envelope(json!({
        "topic": "process",
        "command_id": "cmd-process-1",
        "host": { "host_name": "node-02" },
        "processes": [{ "pid": 1, "executable": "/a" }]
    })))
    .unwrap_err();
    assert!(crate::is_permanent_ingest_error(&permanent));

    let transient = crate::error::ApiReason::IngestRejected.to_err();
    assert!(!crate::is_permanent_ingest_error(&transient));
}

#[test]
fn extract_process_extended_facts_rejects_unknown_topic() {
    let err = extract_process_extended_fact_candidates(&extfact_envelope(json!({
        "topic": "network",
        "command_id": "cmd-process-1",
        "host": { "host_name": "node-02" },
        "processes": []
    })))
    .unwrap_err();
    assert_eq!(err.reason().stable_code(), "biz.atlas.api.field_invalid");
}

fn exposure_extfact_envelope(payload: serde_json::Value) -> IngestEnvelope {
    let mut item = extfact_envelope(payload);
    item.payload_inline
        .as_mut()
        .and_then(|value| value.as_object_mut())
        .map(|object| {
            object.insert("schema".to_string(), json!("wist.extfact.exposure/v1"));
            object.insert("topic".to_string(), json!("exposure"));
        });
    item
}

fn exposure_extfact_envelope_v2(payload: serde_json::Value) -> IngestEnvelope {
    let mut item = exposure_extfact_envelope(payload);
    item.payload_inline
        .as_mut()
        .and_then(|value| value.as_object_mut())
        .map(|object| {
            object.insert("schema".to_string(), json!("wist.extfact.exposure/v2"));
        });
    item
}

#[test]
fn extract_exposure_v2_extended_facts_carries_directions_and_network() {
    let extracted =
        extract_host_exposure_extended_fact_candidates(&exposure_extfact_envelope_v2(json!({
            "command_id": "cmd-exposure-v2",
            "observed_at": "2026-12-27T15:39:31Z",
            "host": { "host_name": "node-02" },
            "network_exposure_level": 2,
            "threat_level": "low",
            "listeners": [],
            "reachability": [{
                "vantage_id": "internal-DAYU01",
                "vantage_kind": "internal",
                "lighthouse_id": "internal-DAYU01",
                "proto": "tcp",
                "family": "v4",
                "port": 22,
                "outcome": "timeout",
                "observed_source_ip": "10.158.0.10",
                "egress_attribution": "direct_interface",
                "binding_outcome": "timeout",
                "binding_port": 8443,
                "vantage_network": "10.168.0.0/24",
                "direction": "outbound_only"
            }],
            "reachability_directions": [
                {
                    "vantage_id": "internal-DAYU01",
                    "vantage_kind": "internal",
                    "lighthouse_id": "internal-DAYU01",
                    "vantage_network": "10.168.0.0/24",
                    "direction": "outbound_only",
                    "observed_source_ip": "10.158.0.10",
                    "binding_outcome": "timeout",
                    "binding_port": 8443
                },
                {
                    "vantage_id": "internal-dysec-hk",
                    "direction": "outbound_blocked",
                    "failure_class": "timeout"
                }
            ]
        })))
        .unwrap();
    let candidate = &extracted.candidates[0];
    assert_eq!(candidate.network_exposure_level, Some(2));
    assert_eq!(
        candidate.reachability[0].vantage_network.as_deref(),
        Some("10.168.0.0/24")
    );
    assert_eq!(
        candidate.reachability[0].direction.as_deref(),
        Some("outbound_only")
    );
    assert_eq!(candidate.reachability_directions.len(), 2);
    assert_eq!(
        candidate.reachability_directions[1].direction,
        "outbound_blocked"
    );
    assert_eq!(
        candidate.reachability_directions[1]
            .failure_class
            .as_deref(),
        Some("timeout")
    );

    // 方向 token / failure_class 闭集违例要拒。
    for bad in [
        json!({
            "command_id": "cmd-bad",
            "host": { "host_name": "node-02" },
            "threat_level": "unknown",
            "listeners": [],
            "reachability": [],
            "reachability_directions": [{"vantage_id": "v", "direction": "sideways"}]
        }),
        json!({
            "command_id": "cmd-bad",
            "host": { "host_name": "node-02" },
            "threat_level": "unknown",
            "listeners": [],
            "reachability": [],
            "reachability_directions": [{"vantage_id": "v", "direction": "outbound_blocked", "failure_class": "weird"}]
        }),
        json!({
            "command_id": "cmd-bad",
            "host": { "host_name": "node-02" },
            "threat_level": "unknown",
            "listeners": [],
            "reachability": [{
                "vantage_id": "v", "proto": "tcp", "family": "v4", "port": 22,
                "outcome": "timeout", "direction": "sideways"
            }]
        }),
    ] {
        assert!(
            extract_host_exposure_extended_fact_candidates(&exposure_extfact_envelope_v2(bad))
                .is_err()
        );
    }
}

fn exposure_extfact_envelope_v3(payload: serde_json::Value) -> IngestEnvelope {
    let mut item = exposure_extfact_envelope(payload);
    item.payload_inline
        .as_mut()
        .and_then(|value| value.as_object_mut())
        .map(|object| {
            object.insert("schema".to_string(), json!("wist.extfact.exposure/v3"));
        });
    item
}

#[test]
fn extract_exposure_v3_extended_facts_carries_external_reachability() {
    let external = |overrides: serde_json::Value| {
        let mut base = json!({
            "vantage_id": "internet-lh1",
            "vantage_kind": "internet",
            "lighthouse_id": "internet-lh1",
            "external_ip": "203.0.113.10",
            "family": "v4",
            "kind": "eip",
            "sharing": "dedicated",
            "proto": "tcp",
            "port": 443,
            "outcome": "reachable",
            "local_port": 443,
            "terminated_at_host": "confirmed",
            "local_inbound": "syn_from_198.51.100.7:51234",
            "port_source": "scan_fresh",
            "scan_state": "scanned",
            "scan_expires_at": "2026-12-28T08:40:00Z",
            "observed_source_ip": "198.51.100.7",
            "inbound_match": "probe_marker",
            "marker_ttl": 195,
            "marker_tos": 28,
            "marker_hops": 6,
            "dscp_cleared": false
        });
        if let (Some(base), Some(patch)) = (base.as_object_mut(), overrides.as_object()) {
            for (key, value) in patch {
                base.insert(key.clone(), value.clone());
            }
        }
        base
    };
    let extracted =
        extract_host_exposure_extended_fact_candidates(&exposure_extfact_envelope_v3(json!({
            "command_id": "cmd-exposure-v3",
            "observed_at": "2026-12-28T07:45:00Z",
            "host": { "host_name": "node-02" },
            "threat_level": "unknown",
            "listeners": [],
            "reachability": [],
            "external_reachability": [external(json!({}))]
        })))
        .unwrap();
    let candidate = &extracted.candidates[0];
    assert_eq!(candidate.external_reachability.len(), 1);
    let fact = &candidate.external_reachability[0];
    assert_eq!(fact.external_ip, "203.0.113.10");
    assert_eq!(fact.kind, "eip");
    assert_eq!(fact.sharing.as_deref(), Some("dedicated"));
    assert_eq!(fact.local_port, Some(443));
    assert_eq!(fact.terminated_at_host, "confirmed");
    assert_eq!(fact.port_source, "scan_fresh");
    assert_eq!(fact.scan_state.as_deref(), Some("scanned"));
    assert_eq!(fact.inbound_match.as_deref(), Some("probe_marker"));
    assert_eq!(fact.marker_ttl, Some(195));
    assert_eq!(fact.marker_tos, Some(28));
    assert_eq!(fact.marker_hops, Some(6));
    assert_eq!(fact.dscp_cleared, Some(false));
    assert_eq!(fact.inbound_ambiguous, None);

    // v1/v2 旧载荷缺 external_reachability 时仍可读（默认空）。
    let legacy =
        extract_host_exposure_extended_fact_candidates(&exposure_extfact_envelope_v2(json!({
            "command_id": "cmd-exposure-v2",
            "host": { "host_name": "node-02" },
            "threat_level": "unknown",
            "listeners": [],
            "reachability": []
        })))
        .unwrap();
    assert!(legacy.candidates[0].external_reachability.is_empty());
    assert!(legacy.candidates[0].external_probes.is_empty());
    assert!(legacy.candidates[0].external_targets.is_empty());
    assert!(legacy.candidates[0].external_claims.is_empty());
    // v3 载荷没有 v4 顶层数组时同样默认空。
    let legacy_v3 =
        extract_host_exposure_extended_fact_candidates(&exposure_extfact_envelope_v3(json!({
            "command_id": "cmd-exposure-v3",
            "host": { "host_name": "node-02" },
            "threat_level": "unknown",
            "listeners": [],
            "reachability": []
        })))
        .unwrap();
    assert!(legacy_v3.candidates[0].external_probes.is_empty());
    assert!(legacy_v3.candidates[0].external_targets.is_empty());
    assert!(legacy_v3.candidates[0].external_claims.is_empty());

    // 闭集 / IPv4 / 字段类型违例要拒。
    for bad in [
        external(json!({ "kind": "bogus" })),
        external(json!({ "sharing": "sometimes" })),
        external(json!({ "external_ip": "2001:db8::1" })),
        external(json!({ "family": "v6" })),
        external(json!({ "outcome": "open" })),
        external(json!({ "terminated_at_host": "maybe" })),
        external(json!({ "local_inbound": "heard" })),
        external(json!({ "port_source": "mixed" })),
        external(json!({ "scan_state": "weird" })),
        external(json!({ "local_port": 0 })),
        external(json!({ "inbound_match": "hearsay" })),
        external(json!({ "marker_hops": 0 })),
        external(json!({ "marker_hops": 65 })),
        external(json!({ "marker_ttl": 300 })),
        external(json!({ "dscp_cleared": "yes" })),
        external(json!({ "inbound_ambiguous": 1 })),
    ] {
        let err =
            extract_host_exposure_extended_fact_candidates(&exposure_extfact_envelope_v3(json!({
                "command_id": "cmd-exposure-v3",
                "host": { "host_name": "node-02" },
                "threat_level": "unknown",
                "listeners": [],
                "reachability": [],
                "external_reachability": [bad]
            })))
            .unwrap_err();
        assert_eq!(err.reason().stable_code(), "biz.atlas.api.field_invalid");
    }
}

fn exposure_extfact_envelope_v4(payload: serde_json::Value) -> IngestEnvelope {
    let mut item = exposure_extfact_envelope(payload);
    item.payload_inline
        .as_mut()
        .and_then(|value| value.as_object_mut())
        .map(|object| {
            object.insert("schema".to_string(), json!("wist.extfact.exposure/v4"));
        });
    item
}

#[test]
fn extract_exposure_v4_extended_facts_carries_probe_targets_and_claims() {
    let extracted =
        extract_host_exposure_extended_fact_candidates(&exposure_extfact_envelope_v4(json!({
            "command_id": "cmd-exposure-v4",
            "observed_at": "2026-12-28T07:45:00Z",
            "host": { "host_name": "node-02" },
            "threat_level": "unknown",
            "listeners": [],
            "reachability": [],
            "external_reachability": [{
                "vantage_id": "internet-lh1",
                "external_ip": "203.0.113.10",
                "family": "v4",
                "kind": "eip",
                "proto": "tcp",
                "port": 443,
                "outcome": "reachable",
                "terminated_at_host": "confirmed",
                "port_source": "scan_fresh",
                "latency_ms": 3,
                "started_at": "2026-12-28T07:44:59Z",
                "finished_at": "2026-12-28T07:45:00Z",
                "hit_ttl": 189,
                "hit_tos": 28,
                "source_ip": "198.51.100.7",
                "source_port": 51234
            }],
            "external_probes": [{
                "vantage_id": "internet-lh1",
                "lighthouse_label": "light.example:2034",
                "probe_id": "prb_fixture",
                "mode": "existing_listener",
                "started_at": "2026-12-28T07:44:59Z",
                "finished_at": "2026-12-28T07:45:00Z",
                "coverage": { "read": 1, "rejected": 0, "skipped": 0 }
            }],
            "external_targets": [{
                "external_ip": "203.0.113.10",
                "family": "v4",
                "kind": "eip",
                "port_source": "scan_fresh",
                "scan_state": "scanned",
                "scan_scanned_at": "2026-12-28T07:40:00Z",
                "scan_expires_at": "2026-12-28T08:40:00Z",
                "scan_open_ports_count": 1,
                "scan_truncated": false
            }],
            "external_claims": [{
                "verdict": "proof",
                "claim": "tcp/v4/203.0.113.10:443 经 NAT/转发终止在本机",
                "evidence": "入站 SYN 匹配探测信标"
            }]
        })))
        .unwrap();
    let candidate = &extracted.candidates[0];
    assert_eq!(candidate.external_reachability[0].latency_ms, Some(3));
    assert_eq!(candidate.external_reachability[0].hit_ttl, Some(189));
    assert_eq!(candidate.external_reachability[0].source_port, Some(51234));
    assert_eq!(candidate.external_probes.len(), 1);
    assert_eq!(
        candidate.external_probes[0].lighthouse_label.as_deref(),
        Some("light.example:2034")
    );
    assert_eq!(candidate.external_probes[0].coverage.read, 1);
    assert_eq!(candidate.external_targets.len(), 1);
    assert_eq!(candidate.external_targets[0].scan_open_ports_count, Some(1));
    assert_eq!(candidate.external_claims.len(), 1);
    assert_eq!(candidate.external_claims[0].verdict, "proof");

    for bad in [
        json!({ "verdict": "guess", "claim": "x", "evidence": "y" }),
        json!({ "verdict": "proof", "claim": "", "evidence": "y" }),
    ] {
        let err =
            extract_host_exposure_extended_fact_candidates(&exposure_extfact_envelope_v4(json!({
                "command_id": "cmd-exposure-v4",
                "host": { "host_name": "node-02" },
                "threat_level": "unknown",
                "listeners": [],
                "reachability": [],
                "external_claims": [bad]
            })))
            .unwrap_err();
        assert!(!err.reason().stable_code().is_empty());
    }
}

#[test]
fn extract_exposure_v4_rejects_bad_probe_target_and_evidence_fields() {
    let mut base = serde_json::json!({
        "command_id": "cmd-exposure-v4",
        "observed_at": "2026-12-28T07:45:00Z",
        "host": { "host_name": "node-02" },
        "threat_level": "unknown",
        "listeners": [],
        "reachability": [],
        "external_reachability": [{
            "vantage_id": "internet-lh1",
            "external_ip": "203.0.113.10",
            "family": "v4",
            "kind": "eip",
            "proto": "tcp",
            "port": 443,
            "outcome": "reachable",
            "terminated_at_host": "confirmed",
            "port_source": "scan_fresh",
            "latency_ms": 3,
            "hit_ttl": 189,
            "hit_tos": 28,
            "source_ip": "198.51.100.7",
            "source_port": 51234
        }],
        "external_probes": [{
            "vantage_id": "internet-lh1",
            "probe_id": "prb_fixture",
            "mode": "existing_listener",
            "coverage": { "read": 1, "rejected": 0, "skipped": 0 }
        }],
        "external_targets": [{
            "external_ip": "203.0.113.10",
            "family": "v4",
            "kind": "eip",
            "port_source": "scan_fresh",
            "scan_state": "scanned",
            "scan_open_ports_count": 1,
            "scan_truncated": false
        }],
        "external_claims": [{
            "verdict": "proof",
            "claim": "claim",
            "evidence": "evidence"
        }]
    });
    // 基准载荷必须能过，否则用例无效。
    extract_host_exposure_extended_fact_candidates(&exposure_extfact_envelope_v4(base.clone()))
        .expect("base v4 payload must extract");

    type Mutation = Box<dyn Fn(&mut serde_json::Value)>;
    let cases: Vec<(&str, Mutation)> = vec![
        (
            "probe bad mode",
            Box::new(|v| v["external_probes"][0]["mode"] = serde_json::json!("bogus")),
        ),
        (
            "probe missing coverage",
            Box::new(|v| {
                v["external_probes"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove("coverage");
            }),
        ),
        (
            "probe negative coverage",
            Box::new(|v| v["external_probes"][0]["coverage"]["read"] = serde_json::json!(-1)),
        ),
        (
            "probe empty vantage",
            Box::new(|v| v["external_probes"][0]["vantage_id"] = serde_json::json!("")),
        ),
        (
            "target bad ip",
            Box::new(|v| {
                v["external_targets"][0]["external_ip"] = serde_json::json!("2001:db8::1")
            }),
        ),
        (
            "target bad kind",
            Box::new(|v| v["external_targets"][0]["kind"] = serde_json::json!("bogus")),
        ),
        (
            "target bad port_source",
            Box::new(|v| v["external_targets"][0]["port_source"] = serde_json::json!("mixed")),
        ),
        (
            "target bad scan_state",
            Box::new(|v| v["external_targets"][0]["scan_state"] = serde_json::json!("weird")),
        ),
        (
            "target negative open ports",
            Box::new(|v| v["external_targets"][0]["scan_open_ports_count"] = serde_json::json!(-1)),
        ),
        (
            "result negative latency",
            Box::new(|v| v["external_reachability"][0]["latency_ms"] = serde_json::json!(-1)),
        ),
        (
            "result zero source_port",
            Box::new(|v| v["external_reachability"][0]["source_port"] = serde_json::json!(0)),
        ),
        (
            "result zero hit_ttl",
            Box::new(|v| v["external_reachability"][0]["hit_ttl"] = serde_json::json!(0)),
        ),
        (
            "result bad source_ip",
            Box::new(|v| {
                v["external_reachability"][0]["source_ip"] = serde_json::json!("not-an-ip")
            }),
        ),
        (
            "claim bad verdict",
            Box::new(|v| v["external_claims"][0]["verdict"] = serde_json::json!("guess")),
        ),
    ];
    for (name, mutate) in cases {
        let mut payload = base.clone();
        mutate(&mut payload);
        let result =
            extract_host_exposure_extended_fact_candidates(&exposure_extfact_envelope_v4(payload));
        assert!(result.is_err(), "{name} must be rejected");
    }
    // 基准载荷恢复后仍可正常提取。
    base["external_probes"][0]["mode"] = serde_json::json!("existing_listener");
    extract_host_exposure_extended_fact_candidates(&exposure_extfact_envelope_v4(base))
        .expect("base payload still valid");
}

#[test]
fn extract_exposure_extended_facts_from_payload() {
    let extracted =
        extract_host_exposure_extended_fact_candidates(&exposure_extfact_envelope(json!({
            "command_id": "cmd-exposure-1",
            "observed_at": "2026-12-26T06:13:37Z",
            "host": { "host_name": "node-02", "machine_id": "hostname:node-02" },
            "network_exposure_level": 1,
            "threat_level": "medium",
            "listeners": [{
                "proto": "tcp",
                "address": "0.0.0.0",
                "port": 443,
                "bind_scope": "all",
                "uid": 0,
                "pids": [1234],
                "process_names": ["nginx"]
            }],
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
        })))
        .unwrap();

    assert_eq!(extracted.candidates.len(), 1);
    let candidate = &extracted.candidates[0];
    assert_eq!(candidate.host_name, "node-02");
    assert_eq!(candidate.machine_id.as_deref(), Some("hostname:node-02"));
    assert_eq!(candidate.network_exposure_level, Some(1));
    assert_eq!(candidate.threat_level, "medium");
    assert_eq!(candidate.topic, "exposure");
    assert_eq!(candidate.command_id, "cmd-exposure-1");
    assert_eq!(candidate.listeners.len(), 1);
    assert_eq!(candidate.listeners[0].port, 443);
    assert_eq!(candidate.listeners[0].bind_scope, "all");
    assert_eq!(candidate.listeners[0].uid, Some(0));
    assert_eq!(candidate.listeners[0].pids, vec![1234]);
    assert_eq!(candidate.reachability.len(), 1);
    assert_eq!(candidate.reachability[0].outcome, "reachable");
    assert_eq!(candidate.reachability[0].binding_port, Some(18443));
    assert_eq!(
        candidate.reachability[0].egress_attribution.as_deref(),
        Some("direct_interface")
    );
}

#[test]
fn extract_exposure_extended_facts_accepts_empty_collections_and_unset_level() {
    let extracted =
        extract_host_exposure_extended_fact_candidates(&exposure_extfact_envelope(json!({
            "command_id": "cmd-exposure-2",
            "host": { "host_name": "node-02" },
            "threat_level": "unknown",
            "listeners": [],
            "reachability": []
        })))
        .unwrap();
    let candidate = &extracted.candidates[0];
    assert_eq!(candidate.network_exposure_level, None);
    assert_eq!(candidate.threat_level, "unknown");
    assert!(candidate.listeners.is_empty());
    assert!(candidate.reachability.is_empty());
    assert!(candidate.reachability_directions.is_empty());
}

#[test]
fn extract_exposure_extended_facts_accepts_level_four_and_rejects_five() {
    let extracted =
        extract_host_exposure_extended_fact_candidates(&exposure_extfact_envelope(json!({
            "command_id": "cmd-exposure-level4",
            "host": { "host_name": "node-02" },
            "network_exposure_level": 4,
            "threat_level": "none",
            "listeners": [],
            "reachability": []
        })))
        .unwrap();
    assert_eq!(extracted.candidates[0].network_exposure_level, Some(4));
    assert_eq!(extracted.candidates[0].threat_level, "none");

    let bad = extract_host_exposure_extended_fact_candidates(&exposure_extfact_envelope(json!({
        "command_id": "cmd-exposure-level5",
        "host": { "host_name": "node-02" },
        "network_exposure_level": 5,
        "threat_level": "unknown",
        "listeners": [],
        "reachability": []
    })));
    assert!(bad.is_err(), "network_exposure_level > 4 必须拒");
}

#[test]
fn extract_exposure_extended_facts_rejects_inconsistent_threat_and_out_of_domain_values() {
    // threat_level 与 network_exposure_level 不一致。
    let err = extract_host_exposure_extended_fact_candidates(&exposure_extfact_envelope(json!({
        "command_id": "cmd-exposure-3",
        "host": { "host_name": "node-02" },
        "network_exposure_level": 0,
        "threat_level": "low",
        "listeners": [],
        "reachability": []
    })))
    .unwrap_err();
    assert_eq!(err.reason().stable_code(), "biz.atlas.api.field_invalid");

    // bind_scope 不在闭集。
    let err = extract_host_exposure_extended_fact_candidates(&exposure_extfact_envelope(json!({
        "command_id": "cmd-exposure-4",
        "host": { "host_name": "node-02" },
        "threat_level": "unknown",
        "listeners": [{
            "proto": "tcp",
            "address": "0.0.0.0",
            "port": 443,
            "bind_scope": "public"
        }],
        "reachability": []
    })))
    .unwrap_err();
    assert_eq!(err.reason().stable_code(), "biz.atlas.api.field_invalid");

    // outcome 不在闭集。
    let err = extract_host_exposure_extended_fact_candidates(&exposure_extfact_envelope(json!({
        "command_id": "cmd-exposure-5",
        "host": { "host_name": "node-02" },
        "threat_level": "unknown",
        "listeners": [],
        "reachability": [{
            "vantage_id": "internet",
            "proto": "tcp",
            "family": "v4",
            "port": 443,
            "outcome": "open"
        }]
    })))
    .unwrap_err();
    assert_eq!(err.reason().stable_code(), "biz.atlas.api.field_invalid");

    // 缺 listeners / reachability。
    for missing in ["listeners", "reachability"] {
        let mut payload = json!({
            "command_id": "cmd-exposure-6",
            "host": { "host_name": "node-02" },
            "threat_level": "unknown",
            "listeners": [],
            "reachability": []
        });
        payload.as_object_mut().unwrap().remove(missing);
        let err =
            extract_host_exposure_extended_fact_candidates(&exposure_extfact_envelope(payload))
                .unwrap_err();
        assert_eq!(err.reason().stable_code(), "biz.atlas.api.field_missing");
    }
}

#[test]
fn extfact_payload_kind_dispatches_process_and_exposure() {
    use super::{ExtFactPayloadKind, extfact_payload_kind};

    let process = extfact_envelope(json!({
        "schema": "wist.extfact.process/v1",
        "topic": "process",
        "command_id": "cmd-1",
        "host": { "host_name": "node-02" },
        "processes": []
    }));
    assert_eq!(
        extfact_payload_kind(&process).unwrap(),
        ExtFactPayloadKind::Process
    );
    let exposure = exposure_extfact_envelope(json!({
        "command_id": "cmd-2",
        "host": { "host_name": "node-02" },
        "threat_level": "unknown",
        "listeners": [],
        "reachability": []
    }));
    assert_eq!(
        extfact_payload_kind(&exposure).unwrap(),
        ExtFactPayloadKind::Exposure
    );
}

#[test]
fn extfact_envelope_is_not_extracted_as_discovery_processes() {
    let extracted = extract_process_runtime_candidates(&extfact_envelope(json!({
        "topic": "process",
        "command_id": "cmd-process-1",
        "host": { "host_name": "node-02" },
        "processes": [{
            "pid": 1234,
            "identity": "linux_proc_start:1",
            "executable": "/usr/bin/nginx"
        }]
    })))
    .unwrap();
    assert!(extracted.candidates.is_empty());
}

#[test]
fn extract_host_telemetry_from_atlas_telemetry_payload() {
    let extracted = extract_host_telemetry_candidates(&IngestEnvelope {
        ingest_id: "telemetry-1".to_string(),
        source_kind: SourceKind::TelemetrySummary,
        source_name: "test".to_string(),
        ingest_mode: IngestMode::Snapshot,
        tenant_id: TenantId(Uuid::new_v4()),
        environment_id: None,
        observed_at: Some(atlas_domain::ObservedAt(Utc::now())),
        received_at: Utc::now(),
        payload_ref: None,
        payload_inline: Some(json!({
            "collection_kind": "host_metrics",
            "metric_name": "system.target.count",
            "target_ref": "hostname:node-11:host",
            "resource_ref": "hostname:node-11",
            "value": 1
        })),
        metadata: Default::default(),
    })
    .unwrap();

    let candidate = &extracted.candidates[0];
    assert_eq!(candidate.host_name.as_deref(), Some("node-11"));
    assert_eq!(candidate.machine_id.as_deref(), Some("hostname:node-11"));
    assert_eq!(candidate.metric_name, "system.target.count");
    assert_eq!(candidate.value_i64, Some(1));
}

#[test]
fn extract_process_telemetry_from_atlas_telemetry_payload() {
    let extracted = extract_process_telemetry_candidates(&IngestEnvelope {
        ingest_id: "telemetry-process-1".to_string(),
        source_kind: SourceKind::TelemetrySummary,
        source_name: "test".to_string(),
        ingest_mode: IngestMode::Snapshot,
        tenant_id: TenantId(Uuid::new_v4()),
        environment_id: None,
        observed_at: Some(atlas_domain::ObservedAt(Utc::now())),
        received_at: Utc::now(),
        payload_ref: None,
        payload_inline: Some(json!({
            "collection_kind": "process_metrics",
            "metric_name": "process.memory.rss",
            "target_ref": "hostname:node-11:pid:231:started:abc:process",
            "resource_ref": "hostname:node-11:pid:231:started:abc",
            "value": 7456
        })),
        metadata: Default::default(),
    })
    .unwrap();

    let candidate = &extracted.candidates[0];
    assert_eq!(candidate.host_name.as_deref(), Some("node-11"));
    assert_eq!(candidate.machine_id.as_deref(), Some("hostname:node-11"));
    assert_eq!(candidate.pid, 231);
    assert_eq!(
        candidate.process_ref,
        "hostname:node-11:pid:231:started:abc"
    );
    assert_eq!(candidate.metric_name, "process.memory.rss");
    assert_eq!(candidate.value_i64, Some(7456));
}

#[test]
fn extract_subjects_from_rows() {
    let extracted = extract_subject_candidates(&envelope(json!({
        "subjects": [{
            "display_name": "alice",
            "email": "alice@example.com",
            "subject_type": "user"
        }]
    })))
    .unwrap();

    let candidate = &extracted.candidates[0];
    assert_eq!(candidate.display_name, "alice");
    assert_eq!(candidate.email.as_deref(), Some("alice@example.com"));
}

#[test]
fn extract_subjects_from_target_users_and_groups() {
    let extracted = extract_subject_candidates(&envelope(json!({
        "users": [{
            "external_id": "user-alice",
            "display_name": "Alice",
            "email": "alice@example.com"
        }],
        "groups": [{
            "external_id": "team-platform",
            "name": "platform",
            "group_type": "team"
        }]
    })))
    .unwrap();

    assert_eq!(extracted.candidates.len(), 2);
    assert_eq!(
        extracted.candidates[0].external_ref.as_deref(),
        Some("user-alice")
    );
    assert_eq!(extracted.candidates[1].display_name, "platform");
    assert!(matches!(
        extracted.candidates[1].subject_type,
        atlas_domain::SubjectType::Team
    ));
}

#[test]
fn extract_responsibility_assignments_from_rows() {
    let extracted = extract_responsibility_assignment_candidates(&envelope(json!({
        "responsibility_assignments": [{
            "subject_display_name": "alice",
            "subject_email": "alice@example.com",
            "target_kind": "host",
            "target_external_ref": "node-01",
            "role": "owner"
        }]
    })))
    .unwrap();

    let candidate = &extracted.candidates[0];
    assert_eq!(candidate.subject_display_name.as_deref(), Some("alice"));
    assert_eq!(
        candidate.subject_email.as_deref(),
        Some("alice@example.com")
    );
    assert!(matches!(
        candidate.target_kind,
        atlas_domain::ObjectKind::Host
    ));
}

#[test]
fn extract_service_endpoints_reject_out_of_range_ports() {
    // 端口 0 是内核「随便给一个」的占位，65536 以上不可能出现在监听表里；
    // 两种都属于解析错位，宁可不入库也不要污染服务实例。
    for bad in [0, 65536, -1] {
        let error = extract_service_endpoint_candidates(&envelope(json!({
            "service_endpoints": [{
                "address": "0.0.0.0",
                "port": bad
            }]
        })))
        .expect_err("端口越界必须拒掉");
        assert_eq!(error.reason().stable_code(), "biz.atlas.api.field_invalid");
    }
}

#[test]
fn extract_service_endpoints_accepts_number_or_string_fields() {
    let extracted = extract_service_endpoint_candidates(&envelope(json!({
        "service_endpoints": [
            {
                "protocol": "TCP",
                "address": "0.0.0.0",
                "port": 22,
                "pid": 4242,
                "process_executable": "/usr/sbin/sshd"
            },
            {
                "address": "127.0.0.1",
                "port": "8080"
            }
        ]
    })))
    .unwrap();

    assert_eq!(extracted.candidates.len(), 2);
    let first = &extracted.candidates[0];
    // 协议统一成小写：后端按 (protocol, address, port) 算稳定 uuid，
    // `TCP` 和 `tcp` 变成两行就白采了。
    assert_eq!(first.protocol, "tcp");
    assert_eq!(first.port, 22);
    assert_eq!(first.pid, Some(4242));
    assert_eq!(first.process_executable.as_deref(), Some("/usr/sbin/sshd"));

    let second = &extracted.candidates[1];
    // 没给 protocol 时默认 tcp；没给 pid 不算错，只是不知道谁在听。
    assert_eq!(second.protocol, "tcp");
    assert_eq!(second.port, 8080);
    assert_eq!(second.pid, None);
}

#[test]
fn extract_software_reports_absence_when_the_key_is_missing() {
    // 旧 agentd 根本不发 `software`：这不代表「这台机没有治理软件」，
    // 所以 reported=false，上游不能拿它去清扫已有实例。
    let extracted = extract_software_candidates(&envelope(json!({
        "hosts": [{ "hostname": "web-01", "machine_id": "m-1" }]
    })))
    .unwrap();

    assert!(!extracted.reported);
    assert!(extracted.candidates.is_empty());
    assert_eq!(extracted.host_name.as_deref(), Some("web-01"));
    assert_eq!(extracted.machine_id.as_deref(), Some("m-1"));
}

#[test]
fn extract_software_reports_an_empty_array_as_reported() {
    // 字段在、数组为空 = 采集器明确表态「这台机没有值得管的软件」，可以清扫。
    let extracted = extract_software_candidates(&envelope(json!({ "software": [] }))).unwrap();

    assert!(extracted.reported);
    assert!(extracted.candidates.is_empty());
    assert_eq!(extracted.host_name, None);
    assert_eq!(extracted.machine_id, None);
}

#[test]
fn extract_software_reads_rows_and_the_host_locator() {
    let extracted = extract_software_candidates(&envelope(json!({
        "hosts": [{ "hostname": "db-01", "machine_id": "abc" }],
        "software": [{
            "anchor_kind": "systemd_unit",
            "anchor_value": "postgresql.service",
            "executable": "/usr/lib/postgresql/16/bin/postgres",
            "package_name": "PostgreSQL",
            "version": "16.4",
            "source": "path_package",
            "roles": ["middleware", "business_runtime", 7],
            "reasons": ["listener", "governance_class"]
        }]
    })))
    .unwrap();

    assert!(extracted.reported);
    assert_eq!(extracted.candidates.len(), 1);
    let row = &extracted.candidates[0];
    assert_eq!(row.host_name.as_deref(), Some("db-01"));
    assert_eq!(row.machine_id.as_deref(), Some("abc"));
    assert_eq!(row.anchor_kind, "systemd_unit");
    assert_eq!(row.anchor_value, "postgresql.service");
    assert_eq!(
        row.executable.as_deref(),
        Some("/usr/lib/postgresql/16/bin/postgres")
    );
    assert_eq!(row.package_name.as_deref(), Some("PostgreSQL"));
    assert_eq!(row.version.as_deref(), Some("16.4"));
    assert_eq!(row.claimed_source.as_deref(), Some("path_package"));
    // 非字符串条目直接丢弃，不能把数字偷偷塞进角色表。
    assert_eq!(row.roles, vec!["middleware", "business_runtime"]);
    assert_eq!(row.reasons, vec!["listener", "governance_class"]);
}

#[test]
fn extract_software_reads_listeners_and_normalizes_them() {
    let extracted = extract_software_candidates(&envelope(json!({
        "software": [{
            "anchor_kind": "systemd_unit",
            "anchor_value": "nginx.service",
            "listeners": [
                // 端口给数字、`protocol` 大小写混写：统一成小写后落库。
                { "protocol": "TCP", "address": "0.0.0.0", "port": 80 },
                // agentd 的旧字段名是 `bind_ip`，端口偶尔是字符串。
                { "protocol": "udp", "bind_ip": "127.0.0.1", "port": "53" },
                // 端口 0 / 越界不是合法监听，丢弃而不是记成 0。
                { "protocol": "tcp", "address": "0.0.0.0", "port": 0 },
                { "protocol": "tcp", "address": "0.0.0.0", "port": 70000 },
                // 缺协议或缺地址都无法回答「谁在听」，直接丢。
                { "address": "0.0.0.0", "port": 8080 },
                { "protocol": "tcp", "port": 8081 },
                // 非对象条目不应让整行失败。
                "tcp/80"
            ]
        }]
    })))
    .unwrap();

    let listeners = &extracted.candidates[0].listeners;
    assert_eq!(listeners.len(), 2, "{listeners:?}");
    assert_eq!(listeners[0].protocol, "tcp");
    assert_eq!(listeners[0].address, "0.0.0.0");
    assert_eq!(listeners[0].port, 80);
    assert_eq!(listeners[1].protocol, "udp");
    assert_eq!(listeners[1].address, "127.0.0.1");
    assert_eq!(listeners[1].port, 53);
}

#[test]
fn extract_software_treats_absent_listeners_as_empty() {
    // 旧 agentd 不发 `listeners`：部署位照样要能对上，不能因为缺这个字段整行丢掉。
    let extracted = extract_software_candidates(&envelope(json!({
        "software": [{
            "anchor_kind": "systemd_unit",
            "anchor_value": "nginx.service"
        }]
    })))
    .unwrap();

    assert_eq!(extracted.candidates.len(), 1);
    assert!(extracted.candidates[0].listeners.is_empty());
}

#[test]
fn extract_software_rejects_a_scalar_software_field() {
    // `software` 必须是数组；标量说明采集侧序列化错了，不接。
    let error = extract_software_candidates(&envelope(json!({ "software": "nginx" })))
        .expect_err("标量必须拒掉");

    assert_eq!(error.reason().stable_code(), "biz.atlas.api.field_invalid");
}

#[test]
fn extract_software_reads_the_host_locator_from_either_key() {
    // `host_name` 是正名，`hostname` 是兼容别名。只认别名会让没有 machine_id 的帧
    // 整批匹配不到主机 —— 行全丢，而且清扫会被永久关掉。
    for (key, value) in [("host_name", "web-01"), ("hostname", "web-01")] {
        let mut host = serde_json::Map::new();
        host.insert(key.to_string(), json!(value));
        let extracted = extract_software_candidates(&envelope(json!({
            "hosts": [host],
            "software": []
        })))
        .unwrap();
        assert_eq!(extracted.host_name.as_deref(), Some("web-01"), "{key}");
        assert_eq!(extracted.machine_id, None);
    }
}

#[test]
fn extract_software_rejects_a_row_without_anchor() {
    // 缺 anchor_value 属于必填字段缺失，别在解析阶段编一个占位锚点。
    let error = extract_software_candidates(&envelope(json!({
        "software": [{ "anchor_kind": "systemd_unit" }]
    })))
    .expect_err("缺 anchor_value 必须拒掉");

    assert_eq!(error.reason().stable_code(), "biz.atlas.api.field_missing");
}

#[test]
fn extract_software_rejects_a_non_object_row() {
    let error = extract_software_candidates(&envelope(json!({ "software": ["nginx"] })))
        .expect_err("software[] 必须是对象");

    assert_eq!(error.reason().stable_code(), "biz.atlas.api.field_invalid");
}

#[test]
fn extract_first_tier_candidates_default_rules_state_per_object_type() {
    let env = envelope(json!({
        "network_interfaces": [{
            "external_ref": "eni-1",
            "private_ips": [{"address": "10.0.0.1", "is_primary": true}]
        }],
        "vpc_peerings": [{"external_ref": "pcx-1", "vpc_external_ref": "vpc-1"}],
        "cloud_networks": [{"external_ref": "ccn-1"}],
        "security_groups": [{"external_ref": "sg-1"}],
        "nat_gateways": [{"external_ref": "nat-1"}],
        "network_acls": [{"external_ref": "acl-1"}],
        "cloud_network_attachments": [{
            "cloud_network_external_ref": "ccn-1",
            "external_ref": "ccn-1:vpc:vpc-1",
            "instance_type": "vpc",
            "instance_external_ref": "vpc-1"
        }]
    }));
    use atlas_domain::RuleCollectionState::{NotApplicable, NotCollected};

    let eni = extract_network_interface_candidates(&env).unwrap();
    assert!(eni.reported);
    assert_eq!(eni.candidates[0].rules_state.state, NotApplicable);
    assert!(eni.candidates[0].rules_state.parts.is_empty());

    let peering = extract_vpc_peering_candidates(&env).unwrap();
    assert_eq!(peering.candidates[0].rules_state.state, NotApplicable);

    let cloud_network = extract_cloud_network_candidates(&env).unwrap();
    let state = &cloud_network.candidates[0].rules_state;
    assert_eq!(state.state, NotCollected);
    assert_eq!(state.parts.get("route_tables"), Some(&NotCollected));
    assert_eq!(state.parts.get("routes"), Some(&NotCollected));

    let sg = extract_security_group_candidates(&env).unwrap();
    assert_eq!(sg.candidates[0].rules_state.state, NotCollected);
    assert_eq!(
        sg.candidates[0].rules_state.parts.get("ingress"),
        Some(&NotCollected)
    );
    assert_eq!(
        sg.candidates[0].rules_state.parts.get("egress"),
        Some(&NotCollected)
    );

    let nat = extract_nat_gateway_candidates(&env).unwrap();
    assert_eq!(nat.candidates[0].rules_state.state, NotCollected);
    assert_eq!(
        nat.candidates[0].rules_state.parts.get("snat"),
        Some(&NotCollected)
    );
    assert_eq!(
        nat.candidates[0].rules_state.parts.get("dnat"),
        Some(&NotCollected)
    );

    let acl = extract_network_acl_candidates(&env).unwrap();
    assert_eq!(acl.candidates[0].rules_state.state, NotCollected);
    assert_eq!(
        acl.candidates[0].rules_state.parts.get("ingress"),
        Some(&NotCollected)
    );
    let attachments = extract_cloud_network_attachment_candidates(&env).unwrap();
    assert_eq!(attachments.candidates.len(), 1);

    let empty = envelope(json!({}));
    assert!(
        !extract_network_interface_candidates(&empty)
            .unwrap()
            .reported
    );
    assert!(!extract_vpc_peering_candidates(&empty).unwrap().reported);
    assert!(!extract_cloud_network_candidates(&empty).unwrap().reported);
    assert!(!extract_security_group_candidates(&empty).unwrap().reported);
    assert!(!extract_nat_gateway_candidates(&empty).unwrap().reported);
    assert!(!extract_network_acl_candidates(&empty).unwrap().reported);
}

#[test]
fn extract_public_addresses_reports_sources_and_derives_from_all_objects() {
    let env = envelope(json!({
        "elastic_ips": [{
            "external_ref": "eip-1",
            "address": "203.0.113.1",
            "address_type": "EIP",
            "status": "BIND",
            "bound_instance_ref": "ins-1",
            "bound_instance_type": "CVM",
            "cloud_account": "tencent:1300000000"
        }],
        "nat_gateways": [{
            "external_ref": "nat-1",
            "status": "Available",
            "public_ip_addresses": ["203.0.113.2"],
            "cloud_account": "tencent:1300000000"
        }],
        "network_interfaces": [{
            "external_ref": "eni-1",
            "cloud_account": "tencent:1300000000",
            "private_ips": [{
                "address": "10.0.0.1",
                "public_ip_address": "203.0.113.3"
            }]
        }],
        "hosts": [{
            "host_name": "node-a",
            "external_ref": "ins-1",
            "public_ips": ["203.0.113.1"],
            "cloud_account": "tencent:1300000000"
        }]
    }));
    use atlas_domain::{PublicAddressKind, ResourceType};

    let extracted = extract_public_address_candidates(&env).unwrap();
    assert!(extracted.reported);
    assert!(extracted.eip_reported);
    assert!(extracted.nat_reported);
    assert!(extracted.eni_reported);
    assert!(extracted.host_reported);

    let find = |key: &str| {
        extracted
            .candidates
            .iter()
            .find(|candidate| candidate.identity_key == key)
            .unwrap_or_else(|| panic!("缺少 {key}"))
    };
    let eip = find("eip:eip-1");
    assert_eq!(eip.address_kind, PublicAddressKind::Eip);
    assert_eq!(eip.target_resource_type, Some(ResourceType::Host));
    assert_eq!(eip.target_external_ref.as_deref(), Some("ins-1"));

    let nat = find("nat:nat-1:203.0.113.2");
    assert_eq!(nat.address_kind, PublicAddressKind::NatPublicIp);
    assert_eq!(nat.reported_status, None);
    assert_eq!(nat.target_resource_type, Some(ResourceType::NatGateway));

    let eni = find("eni:eni-1:10.0.0.1:203.0.113.3");
    assert_eq!(eni.address_kind, PublicAddressKind::EniPublicIp);
    assert_eq!(eni.target_private_address.as_deref(), Some("10.0.0.1"));

    let host = find("wan_ip:host:ins-1:203.0.113.1");
    assert_eq!(host.address_kind, PublicAddressKind::WanIp);

    let only_eip = extract_public_address_candidates(&envelope(json!({
        "elastic_ips": [{
            "external_ref": "eip-only",
            "address": "198.51.100.1",
            "address_type": "WanIP"
        }]
    })))
    .unwrap();
    assert!(only_eip.eip_reported);
    assert!(!only_eip.nat_reported);
    assert!(!only_eip.eni_reported);
    assert!(!only_eip.host_reported);
    assert_eq!(only_eip.candidates[0].identity_key, "wan_ip:eip-only");
}

// ── 共享库（library） ────────────────────────────────────────

#[test]
fn extract_libraries_reports_absence_when_the_object_is_missing_or_null() {
    for payload in [
        json!({ "hosts": [{ "host_name": "web-01" }] }),
        json!({ "hosts": [{ "host_name": "web-01" }], "libraries": null }),
    ] {
        let extracted = extract_library_candidates(&envelope(payload)).unwrap();
        assert!(!extracted.reported, "缺席/null 不能触发清扫");
        assert!(extracted.candidates.is_empty());
        assert!(extracted.summary.is_none());
    }
}

#[test]
fn extract_libraries_rejects_a_scalar_libraries_field() {
    let error = extract_library_candidates(&envelope(json!({ "libraries": "libssl.so.3" })))
        .expect_err("标量必须拒掉");
    assert_eq!(error.reason().stable_code(), "biz.atlas.api.field_invalid");
}

#[test]
fn extract_libraries_requires_an_items_array_to_claim_reported() {
    // 只有摘要没有 `items` 数组：不把它当成「确认没有库」，不能清扫。
    let extracted = extract_library_candidates(&envelope(json!({
        "libraries": { "count": 0, "digest": "sha256:empty" }
    })))
    .unwrap();
    assert!(!extracted.reported);
    assert!(extracted.summary.is_none());
}

#[test]
fn extract_libraries_reads_rows_summary_and_host_locator() {
    let extracted = extract_library_candidates(&envelope(json!({
        "hosts": [{ "hostname": "db-01", "machine_id": "abc" }],
        "libraries": {
            "count": 2,
            "digest": "sha256:abc",
            "truncated": true,
            "listing_cap": 256,
            "ldconfig_status": "ok",
            "proc_maps_status": "partial",
            "package_index_status": "missing_tool",
            "items": [{
                "name": "libssl.so.3",
                "path": "/usr/lib/libssl.so.3",
                "real_path": "/usr/lib/libssl.so.3.0.13",
                "category": "crypto",
                "arch": "x86_64",
                "size_bytes": 733184,
                "package_name": "libssl3t64",
                "version": "3.0.13-0ubuntu3.15",
                "version_source": "package",
                "loaded": "true",
                "loaded_process_count": 2,
                "loaded_by": ["nginx", "sshd", 7]
            }, {
                "name": "libz.so.1",
                "path": "/lib/libz.so.1",
                // 没有 loaded：三态默认 unknown，不能猜 false。
                "loaded_by": "nginx, curl"
            }]
        }
    })))
    .unwrap();

    assert!(extracted.reported);
    assert_eq!(extracted.host_name.as_deref(), Some("db-01"));
    assert_eq!(extracted.machine_id.as_deref(), Some("abc"));
    let summary = extracted.summary.as_ref().expect("summary");
    assert_eq!(summary.count, 2);
    assert_eq!(summary.digest.as_deref(), Some("sha256:abc"));
    assert!(summary.truncated);
    assert_eq!(summary.listing_cap, Some(256));
    assert_eq!(summary.proc_maps_status, "partial");
    assert_eq!(summary.package_index_status, "missing_tool");

    assert_eq!(extracted.candidates.len(), 2);
    let ssl = &extracted.candidates[0];
    assert_eq!(ssl.real_path.as_deref(), Some("/usr/lib/libssl.so.3.0.13"));
    assert_eq!(ssl.category, "crypto");
    assert_eq!(ssl.size_bytes, Some(733184));
    assert_eq!(ssl.version_source, "package");
    assert_eq!(ssl.loaded, atlas_domain::LibraryLoadState::Loaded);
    assert_eq!(ssl.loaded_process_count, Some(2));
    assert_eq!(ssl.loaded_by, vec!["nginx", "sshd"]);

    let z = &extracted.candidates[1];
    assert_eq!(z.real_path, None);
    assert_eq!(z.category, "unknown");
    assert_eq!(z.version_source, "unknown");
    assert_eq!(z.loaded, atlas_domain::LibraryLoadState::Unknown);
    assert_eq!(z.loaded_by, vec!["nginx", "curl"]);
}

#[test]
fn extract_libraries_accepts_boolean_loaded_and_defaults_the_summary_count() {
    let extracted = extract_library_candidates(&envelope(json!({
        "libraries": {
            "items": [{
                "name": "libz.so.1",
                "path": "/lib/libz.so.1",
                "loaded": false
            }, {
                "name": "libbz2.so.1",
                "path": "/lib/libbz2.so.1",
                "loaded": true
            }]
        }
    })))
    .unwrap();
    assert_eq!(extracted.candidates.len(), 2);
    assert_eq!(
        extracted.candidates[0].loaded,
        atlas_domain::LibraryLoadState::NotLoaded
    );
    assert_eq!(
        extracted.candidates[1].loaded,
        atlas_domain::LibraryLoadState::Loaded
    );
    let summary = extracted.summary.as_ref().expect("summary");
    assert_eq!(summary.count, 2, "缺 count 时按实际行数记");
    assert_eq!(summary.ldconfig_status, "unknown");
}

#[test]
fn extract_libraries_rejects_a_row_without_name_or_path() {
    for row in [
        json!({ "path": "/lib/libz.so.1" }),
        json!({ "name": "libz.so.1" }),
    ] {
        let error = extract_library_candidates(&envelope(json!({
            "libraries": { "items": [row] }
        })))
        .expect_err("缺必填字段必须拒掉");
        assert_eq!(error.reason().stable_code(), "biz.atlas.api.field_missing");
    }
}

#[test]
fn extract_libraries_rejects_non_array_items_and_non_object_rows() {
    for payload in [
        json!({ "libraries": { "items": "libssl.so.3" } }),
        json!({ "libraries": { "items": ["libssl.so.3"] } }),
    ] {
        let error = extract_library_candidates(&envelope(payload)).expect_err("形状不对必须拒掉");
        assert_eq!(error.reason().stable_code(), "biz.atlas.api.field_invalid");
    }
    // `items: null` 与缺席同义：不是一次有效上报。
    let extracted = extract_library_candidates(&envelope(json!({
        "libraries": { "items": null, "count": 0 }
    })))
    .unwrap();
    assert!(!extracted.reported);
}

#[test]
fn extract_libraries_tolerates_loose_scalar_forms_and_preserves_paths_with_spaces() {
    let extracted = extract_library_candidates(&envelope(json!({
        "libraries": {
            "truncated": "TRUE",
            "items": [{
                "name": "libssl.so.3",
                "path": "/opt/My App/lib/libssl.so.3",
                "size_bytes": "733184",
                "loaded_process_count": "2",
                "loaded": "TRUE",
                "loaded_by": " nginx , , sshd "
            }]
        }
    })))
    .unwrap();
    let row = &extracted.candidates[0];
    assert_eq!(row.path, "/opt/My App/lib/libssl.so.3");
    assert_eq!(row.size_bytes, Some(733184));
    assert_eq!(row.loaded_process_count, Some(2));
    assert_eq!(row.loaded, atlas_domain::LibraryLoadState::Loaded);
    assert_eq!(row.loaded_by, vec!["nginx", "sshd"]);
    assert!(extracted.summary.as_ref().unwrap().truncated);
}

#[test]
fn extract_libraries_maps_an_unrecognized_loaded_value_to_unknown() {
    for value in [json!("maybe"), json!(1), json!(null)] {
        let extracted = extract_library_candidates(&envelope(json!({
            "libraries": { "items": [{
                "name": "libz.so.1",
                "path": "/lib/libz.so.1",
                "loaded": value
            }] }
        })))
        .unwrap();
        assert_eq!(
            extracted.candidates[0].loaded,
            atlas_domain::LibraryLoadState::Unknown,
            "{value}"
        );
    }
}

#[test]
fn extract_first_tier_relation_arrays_preserve_three_state() {
    let env = envelope(json!({
        "network_interfaces": [
            {"external_ref": "eni-missing"},
            {
                "external_ref": "eni-empty",
                "private_ips": [],
                "ipv6_addresses": [],
                "security_group_ids": []
            }
        ],
        "nat_gateways": [
            {"external_ref": "nat-missing"},
            {
                "external_ref": "nat-empty",
                "public_ip_addresses": [],
                "public_ip_address_set": [],
                "security_group_ids": []
            },
            {
                "external_ref": "nat-set-only",
                "public_ip_address_set": [{"address": "203.0.113.9", "address_id": "eip-9"}]
            }
        ],
        "network_acls": [
            {"external_ref": "acl-missing"},
            {"external_ref": "acl-empty", "subnet_ids": []}
        ],
        "cloud_network_attachments": [
            {
                "cloud_network_external_ref": "ccn-1",
                "instance_type": "vpc",
                "instance_external_ref": "vpc-1"
            },
            {
                "cloud_network_external_ref": "ccn-1",
                "instance_type": "vpc",
                "instance_external_ref": "vpc-2",
                "cidrs": []
            }
        ],
        "load_balancers": [
            {"external_ref": "lb-missing"},
            {
                "external_ref": "lb-empty",
                "security_group_ids": [],
                "load_balancer_vips": []
            }
        ]
    }));

    let enis = extract_network_interface_candidates(&env).unwrap();
    let missing = &enis.candidates[0];
    let empty = &enis.candidates[1];
    assert_eq!(missing.private_ips, None);
    assert_eq!(missing.ipv6_addresses, None);
    assert_eq!(missing.security_group_external_refs, None);
    assert_eq!(empty.private_ips, Some(vec![]));
    assert_eq!(empty.ipv6_addresses, Some(vec![]));
    assert_eq!(empty.security_group_external_refs, Some(vec![]));

    let nats = extract_nat_gateway_candidates(&env).unwrap();
    let missing = &nats.candidates[0];
    let empty = &nats.candidates[1];
    let set_only = &nats.candidates[2];
    assert_eq!(missing.public_ip_addresses, None);
    assert_eq!(missing.public_ip_address_set, None);
    assert_eq!(missing.security_group_external_refs, None);
    assert_eq!(empty.public_ip_addresses, Some(vec![]));
    assert_eq!(empty.public_ip_address_set, Some(vec![]));
    assert_eq!(empty.security_group_external_refs, Some(vec![]));
    assert_eq!(
        set_only.public_ip_addresses,
        Some(vec!["203.0.113.9".to_string()])
    );
    assert_eq!(
        set_only.public_ip_address_set.as_ref().map(Vec::len),
        Some(1)
    );

    let acls = extract_network_acl_candidates(&env).unwrap();
    assert_eq!(acls.candidates[0].reported_subnet_external_refs, None);
    assert_eq!(
        acls.candidates[1].reported_subnet_external_refs,
        Some(vec![])
    );

    let attachments = extract_cloud_network_attachment_candidates(&env).unwrap();
    assert_eq!(attachments.candidates[0].cidrs, None);
    assert_eq!(attachments.candidates[1].cidrs, Some(vec![]));

    let lbs = super::extract_load_balancer_candidates(&env).unwrap();
    let missing = &lbs.candidates[0];
    let empty = &lbs.candidates[1];
    assert_eq!(missing.security_group_external_refs, None);
    assert_eq!(missing.load_balancer_vips, None);
    assert_eq!(empty.security_group_external_refs, Some(vec![]));
    assert_eq!(empty.load_balancer_vips, Some(vec![]));
}
