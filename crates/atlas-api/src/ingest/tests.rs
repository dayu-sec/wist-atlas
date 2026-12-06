use atlas_domain::{IngestEnvelope, IngestMode, NetworkLayer, SourceKind, TenantId};
use chrono::Utc;
use orion_error::reason::ErrorIdentityProvider;
use serde_json::json;
use uuid::Uuid;

use super::{
    InMemoryIngestJobRecorder, IngestJobStatus, IngestService, extract_business_catalog_candidates,
    extract_host_candidates, extract_host_telemetry_candidates, extract_network_segment_candidates,
    extract_process_runtime_candidates, extract_process_telemetry_candidates,
    extract_responsibility_assignment_candidates, extract_service_endpoint_candidates,
    extract_software_candidates, extract_subject_candidates,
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
            "os_name": "linux"
        }]
    })))
    .unwrap();

    let candidate = &extracted.candidates[0];
    assert_eq!(candidate.host_name, "node-01");
    assert_eq!(candidate.machine_id.as_deref(), Some("machine-01"));
}

#[test]
fn extract_hosts_from_target_edge_rows() {
    let extracted = extract_host_candidates(&envelope(json!({
        "hosts": [{
            "hostname": "node-01",
            "machine_id": "machine-01",
            "os": {
                "name": "linux",
                "version": "6.8.0"
            }
        }]
    })))
    .unwrap();

    let candidate = &extracted.candidates[0];
    assert_eq!(candidate.host_name, "node-01");
    assert_eq!(candidate.os_name.as_deref(), Some("linux"));
    assert_eq!(candidate.os_version.as_deref(), Some("6.8.0"));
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
