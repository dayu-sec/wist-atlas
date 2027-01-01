//! `atlas-wist-adapter` 的映射规则测试。
//!
//! 与 `lib.rs` 分开的原因只有一个：本仓约定单文件 500 行以下。
//! 断言本身全部是同步纯函数，没有网络也没有时钟依赖。

use super::*;

const OBSERVED_AT: &str = "2026-10-25T07:56:34.061342Z";

fn attrs(pairs: &[(&str, &str)]) -> BTreeMap<String, Value> {
    pairs
        .iter()
        .map(|(key, value)| ((*key).to_string(), Value::String((*value).to_string())))
        .collect()
}

fn resource(resource_id: &str, kind: &str, attributes: &[(&str, &str)]) -> SnapshotResource {
    SnapshotResource {
        resource_id: resource_id.to_string(),
        kind: kind.to_string(),
        attributes: attrs(attributes),
        discovered_at: OBSERVED_AT.to_string(),
    }
}

fn target(resource_ref: &str, kind: &str, hints: &[(&str, &str)]) -> SnapshotTarget {
    SnapshotTarget {
        kind: kind.to_string(),
        resource_ref: resource_ref.to_string(),
        execution_hints: attrs(hints),
    }
}

fn host_resource() -> SnapshotResource {
    resource(
        "machine-abc",
        HOST_KIND,
        &[("host.id", "machine-abc"), ("host.name", "node-1")],
    )
}

fn envelope(resources: &[SnapshotResource], targets: &[SnapshotTarget]) -> EdgeEnvelope {
    let origins = all_probes();
    build_envelope(
        resources,
        targets,
        &origins,
        None,
        SnapshotMeta {
            producer: "agent-1",
            tenant: "tenant-demo",
            env: Some("dev"),
            snapshot_id: "snap-1",
            revision: 7,
            generated_at: OBSERVED_AT,
            collected_at: OBSERVED_AT,
        },
    )
    .expect("build envelope")
}

/// 一台机正常采集时能会跑的探针。`origins[]` 是中心判断「这一帧采没采」的唯一依据。
fn all_probes() -> Vec<SnapshotOrigin> {
    ["host", "network", "process", "endpoint", "container"]
        .into_iter()
        .map(|probe| SnapshotOrigin {
            probe: probe.to_string(),
        })
        .collect()
}

fn probes(names: &[&str]) -> Vec<SnapshotOrigin> {
    names
        .iter()
        .map(|probe| SnapshotOrigin {
            probe: (*probe).to_string(),
        })
        .collect()
}

fn meta() -> SnapshotMeta<'static> {
    SnapshotMeta {
        producer: "agent-1",
        tenant: "tenant-demo",
        env: Some("dev"),
        snapshot_id: "snap-1",
        revision: 7,
        generated_at: OBSERVED_AT,
        collected_at: OBSERVED_AT,
    }
}

#[test]
fn governed_software_is_passed_through_into_the_payload() {
    let governed = vec![SnapshotGovernedSoftware {
        anchor_kind: "systemd_unit".to_string(),
        anchor_value: "nginx".to_string(),
        executable: "/usr/sbin/nginx".to_string(),
        listeners: vec![SnapshotSoftwareListener {
            protocol: "tcp".to_string(),
            bind_ip: "0.0.0.0".to_string(),
            port: 443,
        }],
        package_name: "nginx".to_string(),
        product_id: "nginx".to_string(),
        version: "1.24".to_string(),
        source: "path_package".to_string(),
        roles: vec!["exposed_service".to_string(), "middleware".to_string()],
        reasons: vec!["listener".to_string(), "governance_class".to_string()],
    }];
    let built = build_envelope(
        &[host_resource()],
        &[],
        &all_probes(),
        Some(&governed),
        SnapshotMeta {
            producer: "agent-1",
            tenant: "tenant-demo",
            env: Some("dev"),
            snapshot_id: "snap-1",
            revision: 7,
            generated_at: OBSERVED_AT,
            collected_at: OBSERVED_AT,
        },
    )
    .expect("build envelope");

    let software = built.payload.software.as_ref().expect("software");
    assert_eq!(software.len(), 1);
    let row = &software[0];
    assert_eq!(row.anchor_kind, "systemd_unit");
    assert_eq!(row.anchor_value, "nginx");
    assert_eq!(row.package_name, "nginx");
    assert_eq!(row.product_id, "nginx");
    assert_eq!(row.version, "1.24");
    assert_eq!(row.listeners[0].port, 443);
    assert_eq!(row.roles.len(), 2);
}

#[test]
fn a_snapshot_without_governed_software_serializes_no_software_key() {
    let built = envelope(&[host_resource()], &[]);
    assert!(built.payload.software.is_none());
    let value = serde_json::to_value(&built).unwrap();
    assert!(
        value["payload"].get("software").is_none(),
        "缺字段不该出现在 wire 上（没采 ≠ 没有；不能触发清扫）"
    );
}

#[test]
fn an_explicitly_empty_governed_software_list_is_serialized() {
    let empty: [SnapshotGovernedSoftware; 0] = [];
    let built = build_envelope(
        &[host_resource()],
        &[],
        &all_probes(),
        Some(&empty),
        SnapshotMeta {
            producer: "agent-1",
            tenant: "tenant-demo",
            env: Some("dev"),
            snapshot_id: "snap-1",
            revision: 7,
            generated_at: OBSERVED_AT,
            collected_at: OBSERVED_AT,
        },
    )
    .expect("build envelope");

    assert!(
        built
            .payload
            .software
            .as_ref()
            .is_some_and(|rows| rows.is_empty())
    );
    let value = serde_json::to_value(&built).unwrap();
    assert_eq!(
        value["payload"]["software"],
        serde_json::json!([]),
        "显式空数组必须出现：它是“真的没有治理软件”，要触发清扫"
    );
}

#[test]
fn a_governed_software_row_with_unknown_fields_is_still_parsed() {
    // agentd 以后加字段时，旧中心不能把整份快照拒收。行结构是**容错**的，
    // 与 `DiscoverySnapshot` 的 `deny_unknown_fields` 不同 —— 线上帧永远走这层。
    let json = serde_json::json!({
        "snapshot_id": "snap-1",
        "resources": [],
        "targets": [],
        "governed_software": [{
            "anchor_kind": "systemd_unit",
            "anchor_value": "nginx",
            "future_field": {"nested": 1}
        }]
    });
    let document: SnapshotDocument = serde_json::from_value(json).expect("decode");
    let rows = document.governed_software.expect("software");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].anchor_value, "nginx");
}

#[test]
fn a_null_governed_software_field_means_not_reported() {
    let json = serde_json::json!({
        "resources": [],
        "targets": [],
        "governed_software": null
    });
    let document: SnapshotDocument = serde_json::from_value(json).expect("decode");
    assert!(
        document.governed_software.is_none(),
        "null 与缺字段同义：没采，不触发清扫"
    );
}

#[test]
fn build_software_drops_rows_without_a_usable_anchor() {
    // 锚点是落库唯一键的一半，缺了它入不了库；到了适配层才丢说明边缘有 bug，
    // 但不能让它把整帧带挂。
    let rows = build_software(&[
        SnapshotGovernedSoftware {
            anchor_kind: String::new(),
            anchor_value: "nginx".to_string(),
            ..Default::default()
        },
        SnapshotGovernedSoftware {
            anchor_kind: "systemd_unit".to_string(),
            anchor_value: "   ".to_string(),
            ..Default::default()
        },
        SnapshotGovernedSoftware {
            anchor_kind: "systemd_unit".to_string(),
            anchor_value: "nginx.service".to_string(),
            ..Default::default()
        },
    ]);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].anchor_value, "nginx.service");
}

#[test]
fn build_software_drops_imaginary_ports() {
    // 0 不是“随便给的端口”，是契约里的空值；留着会在中心变成一个假监听。
    let rows = build_software(&[SnapshotGovernedSoftware {
        anchor_kind: "systemd_unit".to_string(),
        anchor_value: "nginx.service".to_string(),
        listeners: vec![
            SnapshotSoftwareListener {
                protocol: "tcp".to_string(),
                bind_ip: "0.0.0.0".to_string(),
                port: 0,
            },
            SnapshotSoftwareListener {
                protocol: "tcp".to_string(),
                bind_ip: "0.0.0.0".to_string(),
                port: 443,
            },
        ],
        ..Default::default()
    }]);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].listeners.len(), 1);
    assert_eq!(rows[0].listeners[0].port, 443);
}

// ── 主机身份 ──────────────────────────────────────────

#[test]
fn real_machine_id_is_used_as_both_ref_and_machine_id() {
    let built = envelope(&[host_resource()], &[]);
    let host = &built.payload.hosts[0];
    assert_eq!(host.external_ref, "machine-abc");
    assert_eq!(host.machine_id.as_deref(), Some("machine-abc"));
    assert_eq!(host.hostname, "node-1");
}

#[test]
fn hostname_fallback_is_not_promoted_to_machine_id() {
    // agentd 读不到 /etc/machine-id 时退化成 `hostname:<name>`。当 machine_id 用会让
    // 「同名不同机」在中心侧合并成一台。
    let built = envelope(
        &[resource(
            "hostname:mac-01",
            HOST_KIND,
            &[("host.name", "mac-01")],
        )],
        &[],
    );
    let host = &built.payload.hosts[0];
    assert_eq!(host.external_ref, "hostname:mac-01");
    assert_eq!(host.machine_id, None);
    assert_eq!(host.hostname, "mac-01");
}

#[test]
fn host_name_falls_back_to_the_resource_id() {
    let built = envelope(&[resource("hostname:mac-01", HOST_KIND, &[])], &[]);
    assert_eq!(built.payload.hosts[0].hostname, "mac-01");
}

#[test]
fn a_snapshot_without_a_host_resource_is_rejected() {
    let err = build_envelope(
        &[resource("if-1", IFACE_KIND, &[("net.if.name", "en0")])],
        &[],
        &all_probes(),
        None,
        SnapshotMeta {
            producer: "agent-1",
            tenant: "t",
            env: None,
            snapshot_id: "s",
            revision: 1,
            generated_at: OBSERVED_AT,
            collected_at: OBSERVED_AT,
        },
    )
    .unwrap_err();
    assert!(matches!(err, AdapterError::MissingHost), "{err}");
}

#[test]
fn os_attributes_are_mapped_onto_the_host() {
    // 没有这两个字段，中心侧的资产卡片就只有「一台叫 node-1 的机器」。
    let built = envelope(
        &[resource(
            "machine-abc",
            HOST_KIND,
            &[
                ("host.id", "machine-abc"),
                ("host.name", "node-1"),
                ("os.name", "macOS"),
                ("os.version", "26.6.2"),
                ("os.type", "macos"),
                ("host.arch", "aarch64"),
            ],
        )],
        &[],
    );
    let host = &built.payload.hosts[0];
    assert_eq!(host.os_name.as_deref(), Some("macOS"));
    assert_eq!(host.os_version.as_deref(), Some("26.6.2"));
    assert_eq!(
        host.arch.as_deref(),
        Some("aarch64"),
        "架构是包/二进制匹配的依据"
    );
}

/// 硬件 UUID 必须能过适配器这一层：属性名是点分的 `host.hardware_uuid`，
/// atlas 输入里叫 `hardware_uuid` —— 映射写错不会报错，只会让归并静默失效。
#[test]
fn hardware_uuid_attribute_lands_on_the_host_row() {
    let built = envelope(
        &[resource(
            "machine-abc",
            HOST_KIND,
            &[
                ("host.id", "machine-abc"),
                ("host.name", "node-1"),
                ("host.hardware_uuid", "99917ea5-16dc-48b4-8d18-bf3b4dbb3fd1"),
            ],
        )],
        &[],
    );
    let host = &built.payload.hosts[0];
    assert_eq!(
        host.hardware_uuid.as_deref(),
        Some("99917ea5-16dc-48b4-8d18-bf3b4dbb3fd1")
    );
    assert_eq!(
        host.machine_id.as_deref(),
        Some("machine-abc"),
        "两个身份必须各就各位，不能互相盖"
    );
}

#[test]
fn a_host_before_os_collection_still_converts() {
    // `os.*` 是后加的：旧 agentd 的快照没有这几个键，不能因此报错，也不能输出空串。
    let built = envelope(&[host_resource()], &[]);
    let host = &built.payload.hosts[0];
    assert_eq!(host.os_name, None);
    assert_eq!(host.os_version, None);
    assert_eq!(host.arch, None);

    let rendered = serde_json::to_string(host).expect("serialize");
    assert!(!rendered.contains("os_name"), "{rendered}");
    assert!(!rendered.contains("arch"), "{rendered}");
    assert!(!rendered.contains("hardware_uuid"), "{rendered}");
}

// ── 网卡与地址 ────────────────────────────────────────

#[test]
fn link_local_and_loopback_addresses_are_dropped() {
    let resources = vec![
        host_resource(),
        resource(
            "if-0",
            IFACE_KIND,
            &[("net.if.name", "lo0"), ("net.if.mac", "00:00:00:00:00:00")],
        ),
        resource(
            "a0",
            ADDR_KIND,
            &[("net.if.name", "lo0"), ("net.if.addr", "127.0.0.1")],
        ),
        resource(
            "a1",
            ADDR_KIND,
            &[("net.if.name", "lo0"), ("net.if.addr", "::1")],
        ),
        resource(
            "a2",
            ADDR_KIND,
            &[
                ("net.if.name", "lo0"),
                ("net.if.addr", "fe80::1"),
                ("net.if.addr.scope", "link_local"),
            ],
        ),
        resource(
            "a3",
            ADDR_KIND,
            &[("net.if.name", "lo0"), ("net.if.addr", "169.254.1.1")],
        ),
    ];
    // 只剩回环/链路本地 → 该网卡整体不进 payload（没有地址的网卡对拓扑无意义）。
    assert!(envelope(&resources, &[]).payload.interfaces.is_empty());
}

#[test]
fn uppercase_link_local_is_also_dropped() {
    // IPv6 十六进制在不同探针上大小写不一致；`FE80:` 与 `fe80:` 是同一个东西。
    let resources = vec![
        host_resource(),
        resource(
            "a0",
            ADDR_KIND,
            &[("net.if.name", "awdl0"), ("net.if.addr", "FE80::1")],
        ),
    ];
    assert!(envelope(&resources, &[]).payload.interfaces.is_empty());
}

#[test]
fn a_scope_marked_link_local_is_dropped_even_with_a_public_looking_address() {
    // 不给地址字符串猜：探针标了 scope 就按 scope 走。
    let resources = vec![
        host_resource(),
        resource(
            "a0",
            ADDR_KIND,
            &[
                ("net.if.name", "en0"),
                ("net.if.addr", "192.168.3.181"),
                ("net.if.addr.scope", "link_local"),
            ],
        ),
    ];
    assert!(envelope(&resources, &[]).payload.interfaces.is_empty());
}

#[test]
fn routable_address_keeps_the_interface_with_full_address_detail() {
    let resources = vec![
        host_resource(),
        resource(
            "if-1",
            IFACE_KIND,
            &[("net.if.name", "en0"), ("net.if.mac", "aa:bb:cc:dd:ee:ff")],
        ),
        resource(
            "a1",
            ADDR_KIND,
            &[
                ("net.if.name", "en0"),
                ("net.if.addr", "192.168.3.181"),
                ("net.if.prefix", "24"),
                ("net.if.cidr", "192.168.3.181/24"),
                ("net.if.gateway", "192.168.3.1"),
            ],
        ),
    ];
    let interfaces = envelope(&resources, &[]).payload.interfaces;
    assert_eq!(interfaces.len(), 1);

    let interface = &interfaces[0];
    assert_eq!(interface.name, "en0");
    assert_eq!(interface.mac.as_deref(), Some("aa:bb:cc:dd:ee:ff"));
    assert_eq!(interface.machine_id.as_deref(), Some("machine-abc"));
    assert_eq!(
        interface.addresses,
        vec![Address {
            family: "ipv4".to_string(),
            ip: "192.168.3.181".to_string(),
            prefix: Some(24),
            cidr: Some("192.168.3.181/24".to_string()),
            gateway: Some("192.168.3.1".to_string()),
        }]
    );
}

#[test]
fn ipv6_address_is_typed_as_ipv6() {
    let resources = vec![
        host_resource(),
        resource(
            "a1",
            ADDR_KIND,
            &[("net.if.name", "en0"), ("net.if.addr", "2001:db8::1")],
        ),
    ];
    let interfaces = envelope(&resources, &[]).payload.interfaces;
    assert_eq!(interfaces[0].addresses[0].family, "ipv6");
}

#[test]
fn address_without_a_network_interface_resource_still_creates_one() {
    // 探针可能只产出 ip_address（没有单独的 network_interface 资源）。
    let resources = vec![
        host_resource(),
        resource(
            "a1",
            ADDR_KIND,
            &[("net.if.name", "en1"), ("net.if.addr", "10.0.0.5")],
        ),
    ];
    let interfaces = envelope(&resources, &[]).payload.interfaces;
    assert_eq!(interfaces.len(), 1);
    assert_eq!(interfaces[0].name, "en1");
    assert_eq!(interfaces[0].mac, None);
}

#[test]
fn a_non_numeric_prefix_is_an_error_rather_than_a_silent_drop() {
    let resources = vec![
        host_resource(),
        resource(
            "a1",
            ADDR_KIND,
            &[
                ("net.if.name", "en0"),
                ("net.if.addr", "10.0.0.5"),
                ("net.if.prefix", "wide"),
            ],
        ),
    ];
    let err = build_envelope(
        &resources,
        &[],
        &all_probes(),
        None,
        SnapshotMeta {
            producer: "agent-1",
            tenant: "t",
            env: None,
            snapshot_id: "s",
            revision: 1,
            generated_at: OBSERVED_AT,
            collected_at: OBSERVED_AT,
        },
    )
    .unwrap_err();
    assert!(
        matches!(
            err,
            AdapterError::NotNumeric {
                field: "net.if.prefix",
                ..
            }
        ),
        "{err}"
    );
}

// ── 进程 ──────────────────────────────────────────────

fn process_resource(resource_id: &str, pid: &str, executable: &str) -> SnapshotResource {
    resource(
        resource_id,
        PROCESS_KIND,
        &[
            ("process.pid", pid),
            ("process.executable.name", executable),
        ],
    )
}

#[test]
fn identity_is_read_from_the_target_not_from_resource_attributes() {
    // 契约里 `process.identity` 在 `targets[].execution_hints`，resource attributes 里没有。
    // 只读 resource 会让所有进程退化成「同一台机上的同 pid」，去重时互相踩。
    let resources = vec![
        host_resource(),
        process_resource("p1", "210", "/usr/sbin/sshd"),
    ];
    let targets = vec![target(
        "p1",
        PROCESS_KIND,
        &[("process.identity", "ps_lstart:9f2c")],
    )];
    let processes = envelope(&resources, &targets).payload.processes;
    assert_eq!(processes[0].identity.as_deref(), Some("ps_lstart:9f2c"));
}

#[test]
fn process_without_identity_still_produces_a_row() {
    let resources = vec![
        host_resource(),
        process_resource("p1", "210", "/usr/sbin/sshd"),
    ];
    let processes = envelope(&resources, &[]).payload.processes;
    assert_eq!(processes.len(), 1);
    assert_eq!(processes[0].identity, None);
    assert_eq!(processes[0].observed_at, OBSERVED_AT);
}

#[test]
fn rows_without_pid_or_executable_are_skipped() {
    let resources = vec![
        host_resource(),
        resource("p1", PROCESS_KIND, &[("process.pid", "210")]),
        resource(
            "p2",
            PROCESS_KIND,
            &[("process.executable.name", "/bin/ls")],
        ),
    ];
    assert!(envelope(&resources, &[]).payload.processes.is_empty());
}

#[test]
fn processes_are_deduplicated_by_pid_and_identity_then_sorted() {
    let resources = vec![
        host_resource(),
        process_resource("p-b", "300", "/bin/b"),
        process_resource("p-a", "100", "/bin/a"),
        // 同 pid + 同 identity（同一个观测量）：只留一条。
        process_resource("p-a", "100", "/bin/a"),
    ];
    let processes = envelope(&resources, &[]).payload.processes;
    let pids: Vec<i64> = processes.iter().map(|process| process.pid).collect();
    assert_eq!(pids, vec![100, 300]);
}

#[test]
fn same_pid_with_different_identity_is_kept_twice() {
    // pid 复用：同一 pid、不同启动时刻，是两个真实进程。
    let resources = vec![
        host_resource(),
        process_resource("p1", "210", "/bin/a"),
        process_resource("p2", "210", "/bin/a"),
    ];
    let targets = vec![
        target("p1", PROCESS_KIND, &[("process.identity", "ps_lstart:aaa")]),
        target("p2", PROCESS_KIND, &[("process.identity", "ps_lstart:bbb")]),
    ];
    assert_eq!(envelope(&resources, &targets).payload.processes.len(), 2);
}

#[test]
fn a_numeric_pid_attribute_is_accepted() {
    // 契约里 attributes 是 String -> String，但生产端把 pid 写成 `1` 是常见手误。
    let mut process = resource("p1", PROCESS_KIND, &[("process.executable.name", "/bin/a")]);
    process
        .attributes
        .insert("process.pid".to_string(), Value::from(4242));
    let resources = vec![host_resource(), process];
    assert_eq!(envelope(&resources, &[]).payload.processes[0].pid, 4242);
}

#[test]
fn a_non_numeric_pid_is_an_error_naming_the_resource() {
    let resources = vec![
        host_resource(),
        process_resource("p1", "not-a-pid", "/bin/a"),
    ];
    let err = build_envelope(
        &resources,
        &[],
        &all_probes(),
        None,
        SnapshotMeta {
            producer: "agent-1",
            tenant: "t",
            env: None,
            snapshot_id: "s",
            revision: 1,
            generated_at: OBSERVED_AT,
            collected_at: OBSERVED_AT,
        },
    )
    .unwrap_err();
    assert!(
        matches!(
            err,
            AdapterError::NotNumeric {
                field: "process.pid",
                ..
            }
        ),
        "{err}"
    );
    assert!(err.to_string().contains("p1"), "{err}");
}

#[test]
fn a_process_without_discovered_at_falls_back_to_the_snapshot_time() {
    let mut process = process_resource("p1", "1", "/sbin/launchd");
    process.discovered_at = String::new();
    let resources = vec![host_resource(), process];
    assert_eq!(
        envelope(&resources, &[]).payload.processes[0].observed_at,
        OBSERVED_AT
    );
}

// ── 信封 ──────────────────────────────────────────────

#[test]
fn envelope_carries_source_collect_and_payload() {
    let built = envelope(&[host_resource()], &[]);
    assert_eq!(built.schema, EDGE_SCHEMA);
    assert_eq!(
        built.source,
        Source {
            system: "wist".to_string(),
            producer: "agent-1".to_string(),
            tenant: "tenant-demo".to_string(),
            env: Some("dev".to_string()),
        }
    );
    assert_eq!(built.collect.mode, "snapshot");
    assert_eq!(built.collect.snap_id, "snap-1");
    assert_eq!(built.collect.res_ver, "7");
    assert_eq!(built.collect.observed_at, OBSERVED_AT);
}

#[test]
fn env_is_omitted_when_not_configured() {
    let built = build_envelope(
        &[host_resource()],
        &[],
        &all_probes(),
        None,
        SnapshotMeta {
            producer: "agent-1",
            tenant: "tenant-demo",
            env: None,
            snapshot_id: "snap-1",
            revision: 1,
            generated_at: OBSERVED_AT,
            collected_at: OBSERVED_AT,
        },
    )
    .expect("build envelope");
    let rendered = serde_json::to_string(&built).expect("serialize");
    assert!(!rendered.contains("\"env\""), "{rendered}");
}

// ── report 模式 ────────────────────────────────────────

fn report_json() -> String {
    serde_json::json!({
        "api_version": "v1",
        "kind": "report_discovery_snapshot",
        "report_id": "disc_agent-1_1",
        "agent_id": "agent-from-report",
        "instance_id": "inst-1",
        "snapshot_id": "discovery:5:2026-10-25T07:56:36Z",
        "revision": 5,
        "generated_at": OBSERVED_AT,
        "report_attempt": 1,
        "report_mode": "full_snapshot",
        "reported_at": "2026-10-25T07:56:38.736786Z",
        "snapshot": {
            "schema_version": "v1",
            "snapshot_id": "discovery:5:2026-10-25T07:56:36Z",
            "revision": 5,
            "generated_at": OBSERVED_AT,
            "origins": [],
            "resources": [{
                "resource_id": "machine-abc",
                "kind": "host",
                "origin_idx": 0,
                "attributes": { "host.id": "machine-abc", "host.name": "node-1" },
                "discovered_at": OBSERVED_AT,
                "last_seen_at": OBSERVED_AT,
                "health": "healthy",
                "source": "host"
            }],
            "targets": []
        }
    })
    .to_string()
}

#[test]
fn snapshot_fields_drive_the_collect_block() {
    let built = envelope_from_report_json(&report_json(), None, "tenant-demo", Some("dev"))
        .expect("convert");
    assert_eq!(built.source.producer, "agent-from-report");
    assert_eq!(built.collect.snap_id, "discovery:5:2026-10-25T07:56:36Z");
    assert_eq!(built.collect.res_ver, "5");
    assert_eq!(built.collect.observed_at, OBSERVED_AT);
    // collected_at 是「我们收到它的时刻」，与快照自带的 generated_at 不同。
    assert_eq!(built.collect.collected_at, "2026-10-25T07:56:38.736786Z");
}

#[test]
fn agent_id_override_wins() {
    let built =
        envelope_from_report_json(&report_json(), Some("override-1"), "t", None).expect("convert");
    assert_eq!(built.source.producer, "override-1");
}

#[test]
fn a_report_without_snapshot_is_rejected() {
    let broken = serde_json::json!({ "agent_id": "a", "kind": "report_discovery_snapshot" });
    let err = envelope_from_report_json(&broken.to_string(), None, "t", None).unwrap_err();
    assert!(matches!(err, AdapterError::MissingReportSnapshot), "{err}");
}

#[test]
fn a_report_without_any_agent_id_is_rejected() {
    let mut document: Value = serde_json::from_str(&report_json()).expect("json");
    document.as_object_mut().expect("object").remove("agent_id");
    let err = envelope_from_report_json(&document.to_string(), None, "t", None).unwrap_err();
    assert!(matches!(err, AdapterError::MissingProducer), "{err}");
}

#[test]
fn a_report_missing_reported_at_falls_back_to_now() {
    let mut document: Value = serde_json::from_str(&report_json()).expect("json");
    document
        .as_object_mut()
        .expect("object")
        .remove("reported_at");
    let built = envelope_from_report_json(&document.to_string(), None, "t", None).expect("convert");
    // 不能是空串：空串会让中心侧按 observed_at 排序时把这条排到最前。
    assert!(!built.collect.collected_at.trim().is_empty());
    assert!(built.collect.collected_at.ends_with('Z'));
}

#[test]
fn unknown_fields_are_ignored() {
    // 这是**不**直接用 wist-contracts 类型的理由：新版 agentd 加字段不该让
    // 旧版适配器整帧打回。加完后必须仍然解析成功且结果不变。
    let mut document: Value = serde_json::from_str(&report_json()).expect("json");
    let object = document.as_object_mut().expect("object");
    object.insert("brand_new_envelope_field".to_string(), Value::from(1));
    let snapshot = object
        .get_mut("snapshot")
        .and_then(Value::as_object_mut)
        .expect("snapshot");
    snapshot.insert("brand_new_snapshot_field".to_string(), Value::from("x"));
    let host = snapshot
        .get_mut("resources")
        .and_then(Value::as_array_mut)
        .and_then(|resources| resources.first_mut())
        .and_then(Value::as_object_mut)
        .expect("resource");
    host.insert("new_resource_field".to_string(), Value::from(true));

    let built = envelope_from_report_json(&document.to_string(), None, "t", None).expect("convert");
    assert_eq!(built.payload.hosts.len(), 1);
    assert_eq!(built.collect.res_ver, "5");
}

// ── 监听端口 ──────────────────────────────────────────

#[test]
fn service_endpoints_project_socket_owner() {
    let resources = vec![
        host_resource(),
        resource(
            "machine-abc:endpoint:tcp:0:22:inode-1",
            SERVICE_ENDPOINT_KIND,
            &[
                ("endpoint.protocol", "TCP"),
                ("endpoint.bind.ip", "0.0.0.0"),
                ("endpoint.bind.port", "22"),
                ("socket.inode", "inode-1"),
                ("process.pid", "4242"),
                ("process.executable.name", "/usr/sbin/sshd"),
                ("runtime.binding.confidence", "single_owner"),
            ],
        ),
        // 拿不到持有者也得留：地址本身就是暴露面事实。
        resource(
            "machine-abc:endpoint:tcp:1:9999:inode-2",
            SERVICE_ENDPOINT_KIND,
            &[
                ("endpoint.protocol", "tcp"),
                ("endpoint.bind.ip", "127.0.0.1"),
                ("endpoint.bind.port", "9999"),
                ("socket.inode", "inode-2"),
            ],
        ),
    ];

    let built = envelope(&resources, &[]);
    let endpoints = built.payload.service_endpoints.as_ref().expect("endpoints");
    assert_eq!(endpoints.len(), 2);

    let sshd = &endpoints[0];
    assert_eq!(sshd.protocol, "tcp");
    assert_eq!(sshd.address, "0.0.0.0");
    assert_eq!(sshd.port, 22);
    assert_eq!(sshd.pid, Some(4242));
    assert_eq!(sshd.process_executable.as_deref(), Some("/usr/sbin/sshd"));
    assert_eq!(sshd.binding_confidence.as_deref(), Some("single_owner"));
    assert_eq!(sshd.host_ref, "node-1");

    let unknown_owner = &endpoints[1];
    assert_eq!(unknown_owner.port, 9999);
    assert_eq!(unknown_owner.pid, None);
}

#[test]
fn service_endpoints_dedupe_on_normalized_protocol() {
    // 同一台机器上，tcp/tcp6 两张表可能用不同大小写报同一个 socket；
    // 去重 key 必须用归一化后的协议，否则中心侧会多出一条重复的暴露面。
    let resources = vec![
        host_resource(),
        resource(
            "machine-abc:endpoint:tcp:0:22:a",
            SERVICE_ENDPOINT_KIND,
            &[
                ("endpoint.protocol", "TCP"),
                ("endpoint.bind.ip", "0.0.0.0"),
                ("endpoint.bind.port", "22"),
                ("socket.inode", "a"),
            ],
        ),
        resource(
            "machine-abc:endpoint:tcp:0:22:b",
            SERVICE_ENDPOINT_KIND,
            &[
                ("endpoint.protocol", "tcp"),
                ("endpoint.bind.ip", "0.0.0.0"),
                ("endpoint.bind.port", "22"),
                ("socket.inode", "b"),
            ],
        ),
    ];

    let built = envelope(&resources, &[]);
    let endpoints = built.payload.service_endpoints.as_ref().expect("endpoints");
    assert_eq!(endpoints.len(), 1);
    assert_eq!(endpoints[0].protocol, "tcp");
}

#[test]
fn service_endpoints_are_reported_as_empty_when_the_probe_ran_and_found_none() {
    // 探针跑了、一个端口都没有 = “真的没有”。空数组必须上线，
    // 中心才会把开着的旧端点收口（`valid_to` 置位）。
    let built = envelope(&[host_resource()], &[]);
    assert!(
        built
            .payload
            .service_endpoints
            .as_ref()
            .is_some_and(|rows| rows.is_empty())
    );
    let value = serde_json::to_value(&built).expect("serialize");
    assert_eq!(value["payload"]["service_endpoints"], serde_json::json!([]));
}

#[test]
fn service_endpoints_are_omitted_when_the_endpoint_probe_did_not_run() {
    // 旧 agentd / 探针没跑：既没有 origin，也没有字段。
    // 中心不能拿缺席当“端口全没了”—— 那是把一次升级变成一次批量清扫。
    let origins = probes(&["host", "process"]);
    let built =
        build_envelope(&[host_resource()], &[], &origins, None, meta()).expect("build envelope");
    assert!(built.payload.service_endpoints.is_none());
    let value = serde_json::to_value(&built).expect("serialize");
    assert!(value["payload"].get("service_endpoints").is_none());
}

// ── 容器 ──────────────────────────────────────────────

#[test]
fn container_resources_become_container_rows_with_k8s_hints() {
    let resources = vec![
        host_resource(),
        resource(
            "3f2c9f3c1b8e",
            CONTAINER_KIND,
            &[
                ("container.id", "3f2c9f3c1b8e"),
                ("container.name", "nginx"),
                ("container.runtime", "containerd"),
                ("container.runtime.namespace", "k8s.io"),
                ("k8s.namespace.name", "prod"),
                ("k8s.pod.uid", "pod-uid-1"),
                ("k8s.pod.name", "nginx-abc"),
                ("k8s.container.name", "nginx"),
            ],
        ),
    ];

    let built = envelope(&resources, &[]);
    let containers = built.payload.containers.as_ref().expect("containers");
    assert_eq!(containers.len(), 1);
    let container = &containers[0];
    assert_eq!(container.id, "3f2c9f3c1b8e");
    assert_eq!(container.name.as_deref(), Some("nginx"));
    assert_eq!(container.runtime.as_deref(), Some("containerd"));
    assert_eq!(container.runtime_namespace.as_deref(), Some("k8s.io"));
    assert_eq!(container.observed_at, OBSERVED_AT);
    let k8s = container.k8s.as_ref().expect("k8s block");
    assert_eq!(k8s.namespace.as_deref(), Some("prod"));
    assert_eq!(k8s.pod_name.as_deref(), Some("nginx-abc"));
}

#[test]
fn a_container_without_k8s_hints_has_no_k8s_block() {
    // 空 `k8s: {}` 会被下游当成「这是 K8s 容器」，比不出现更糟。
    let resources = vec![
        host_resource(),
        resource(
            "7a1b2c3d4e5f",
            CONTAINER_KIND,
            &[
                ("container.id", "7a1b2c3d4e5f"),
                ("container.name", "redis"),
                ("container.runtime", "docker"),
            ],
        ),
    ];

    let built = envelope(&resources, &[]);
    let containers = built.payload.containers.as_ref().expect("containers");
    assert_eq!(containers.len(), 1);
    assert!(containers[0].k8s.is_none());
    let json = serde_json::to_string(&built).expect("serialize");
    assert!(!json.contains("\"k8s\""));
}

#[test]
fn a_container_without_an_id_is_skipped_but_the_snapshot_survives() {
    // 容器缺 id 连身份都没有，跳过它；但不能因此让整份快照失败。
    let resources = vec![
        host_resource(),
        resource("nameless", CONTAINER_KIND, &[("container.name", "ghost")]),
        resource(
            "7a1b2c3d4e5f",
            CONTAINER_KIND,
            &[
                ("container.id", "7a1b2c3d4e5f"),
                ("container.name", "redis"),
            ],
        ),
    ];

    let built = envelope(&resources, &[]);
    let containers = built.payload.containers.as_ref().expect("containers");
    assert_eq!(containers.len(), 1);
    assert_eq!(containers[0].name.as_deref(), Some("redis"));
}

#[test]
fn containers_are_reported_as_empty_when_the_probe_ran_and_found_none() {
    // 容器全停了（`docker compose down`）时行不能永远挂着：探针跑过就要发空数组，
    // 中心才会把旧容器标 retired。
    let built = envelope(&[host_resource()], &[]);
    assert!(
        built
            .payload
            .containers
            .as_ref()
            .is_some_and(|rows| rows.is_empty())
    );
    let value = serde_json::to_value(&built).expect("serialize");
    assert_eq!(value["payload"]["containers"], serde_json::json!([]));
}

#[test]
fn containers_are_omitted_when_the_container_probe_did_not_run() {
    // 旧 agentd（或探针失败）根本没接容器：没有 origin 就不能发空数组，
    // 否则一升级就把现场所有容器资产标成退役。
    let origins = probes(&["host", "process"]);
    let built =
        build_envelope(&[host_resource()], &[], &origins, None, meta()).expect("build envelope");
    assert!(built.payload.containers.is_none());
    let value = serde_json::to_value(&built).expect("serialize");
    assert!(value["payload"].get("containers").is_none());
}

#[test]
fn a_process_carries_the_container_it_runs_in() {
    // 进程探针从 cgroup 推出了容器 id：投影成 `processes[].container_id`，
    // 中心侧据此把进程挂到容器上（不监听端口的容器化进程只能靠这条路）。
    let resources = vec![
        host_resource(),
        resource(
            "machine-abc:pid:4100",
            PROCESS_KIND,
            &[
                ("process.pid", "4100"),
                ("process.executable.name", "/usr/bin/worker"),
                ("container.id", "3f2c9f3c1b8e"),
            ],
        ),
        resource(
            "machine-abc:pid:4200",
            PROCESS_KIND,
            &[
                ("process.pid", "4200"),
                ("process.executable.name", "/usr/sbin/sshd"),
            ],
        ),
    ];

    let built = envelope(&resources, &[]);
    assert_eq!(built.payload.processes.len(), 2);
    assert_eq!(
        built.payload.processes[0].container_id.as_deref(),
        Some("3f2c9f3c1b8e")
    );
    // 宿主进程没有容器线索：字段直接不出现，不能写成空串。
    assert!(built.payload.processes[1].container_id.is_none());
    let json = serde_json::to_string(&built).expect("serialize");
    assert_eq!(json.matches("\"container_id\"").count(), 1);
}

#[test]
fn service_endpoints_keep_same_port_from_different_containers() {
    // 多 netns 扫描后，两台容器可以各自监听 0.0.0.0:8080；拿不到 pid 时不能再合成一条。
    let resources = vec![
        host_resource(),
        resource(
            "machine-abc:endpoint:tcp:0:8080:c1",
            SERVICE_ENDPOINT_KIND,
            &[
                ("endpoint.protocol", "tcp"),
                ("endpoint.bind.ip", "0.0.0.0"),
                ("endpoint.bind.port", "8080"),
                ("socket.inode", "c1"),
                ("container.id", "container-1"),
            ],
        ),
        resource(
            "machine-abc:endpoint:tcp:0:8080:c2",
            SERVICE_ENDPOINT_KIND,
            &[
                ("endpoint.protocol", "tcp"),
                ("endpoint.bind.ip", "0.0.0.0"),
                ("endpoint.bind.port", "8080"),
                ("socket.inode", "c2"),
                ("container.id", "container-2"),
            ],
        ),
    ];

    let built = envelope(&resources, &[]);
    let endpoints = built.payload.service_endpoints.as_ref().expect("endpoints");
    assert_eq!(endpoints.len(), 2, "{endpoints:?}");
    let containers: Vec<_> = endpoints
        .iter()
        .filter_map(|endpoint| endpoint.container_id.clone())
        .collect();
    assert!(containers.contains(&"container-1".to_string()));
    assert!(containers.contains(&"container-2".to_string()));
}

// ── 安全相关共享库（Linux .so） ────────────────────────────

fn library_summary_resource(count: &str, digest: &str) -> SnapshotResource {
    resource(
        "machine-abc:library:summary",
        LIBRARY_KIND,
        &[
            ("library.kind", "summary"),
            ("library.summary_kind", "digest"),
            ("library.count", count),
            ("library.digest", digest),
            ("library.truncated", "false"),
            ("library.listing_cap", "256"),
            ("library.ldconfig_status", "ok"),
            ("library.proc_maps_status", "ok"),
            ("library.package_index_status", "ok"),
        ],
    )
}

fn library_detail_resource(path: &str) -> SnapshotResource {
    resource(
        "machine-abc:library:abc123",
        LIBRARY_KIND,
        &[
            ("library.name", "libssl.so.3"),
            ("library.path", path),
            (
                "library.real_path",
                "/usr/lib/x86_64-linux-gnu/libssl.so.3.0.13",
            ),
            ("library.category", "crypto"),
            ("library.arch", "x86_64"),
            ("library.size_bytes", "733184"),
            ("library.package_name", "libssl3t64"),
            ("library.version", "3.0.13-0ubuntu3.15"),
            ("library.version_source", "package"),
            ("library.loaded", "true"),
            ("library.loaded_process_count", "2"),
            ("library.loaded_by", "nginx,sshd"),
        ],
    )
}

#[test]
fn a_library_scan_without_a_digest_summary_is_not_reported() {
    // 只有明细、没有摘要 = 不是一次可信上报（比如未来的裁剪/旧版数据）：
    // 不能产出 `libraries` 字段，否则中心会拿不完整列表去清扫。
    let resources = vec![
        host_resource(),
        library_detail_resource("/usr/lib/libssl.so.3"),
    ];
    let built = envelope(&resources, &[]);
    assert!(built.payload.libraries.is_none());
    let json = serde_json::to_value(&built).unwrap();
    assert!(json["payload"].get("libraries").is_none());
}

#[test]
fn a_library_summary_and_detail_rows_are_mapped_into_the_payload() {
    let resources = vec![
        host_resource(),
        library_detail_resource("/usr/lib/libssl.so.3"),
        library_summary_resource("1", "sha256:abc"),
    ];
    let built = envelope(&resources, &[]);
    let libraries = built.payload.libraries.as_ref().expect("libraries");
    assert_eq!(libraries.count, 1);
    assert_eq!(libraries.digest, "sha256:abc");
    assert!(!libraries.truncated);
    assert_eq!(libraries.listing_cap, Some(256));
    assert_eq!(libraries.ldconfig_status, "ok");
    assert_eq!(libraries.proc_maps_status, "ok");
    assert_eq!(libraries.package_index_status, "ok");
    assert_eq!(libraries.items.len(), 1, "摘要资源本身不能进明细");
    let item = &libraries.items[0];
    assert_eq!(item.name, "libssl.so.3");
    assert_eq!(item.real_path, "/usr/lib/x86_64-linux-gnu/libssl.so.3.0.13");
    assert_eq!(item.category, "crypto");
    assert_eq!(item.arch.as_deref(), Some("x86_64"));
    assert_eq!(item.size_bytes, Some(733184));
    assert_eq!(item.package_name.as_deref(), Some("libssl3t64"));
    assert_eq!(item.version.as_deref(), Some("3.0.13-0ubuntu3.15"));
    assert_eq!(item.version_source, "package");
    assert_eq!(item.loaded, "true");
    assert_eq!(item.loaded_process_count, Some(2));
    assert_eq!(item.loaded_by, vec!["nginx", "sshd"]);
}

#[test]
fn an_explicitly_empty_library_scan_is_serialized() {
    // 摘要说 count=0 = 真的没有命中：必须出现空对象，中心才会清扫旧行。
    let resources = vec![
        host_resource(),
        library_summary_resource("0", "sha256:empty"),
    ];
    let built = envelope(&resources, &[]);
    let libraries = built.payload.libraries.as_ref().expect("libraries");
    assert!(libraries.items.is_empty());
    let json = serde_json::to_value(&built).unwrap();
    assert_eq!(json["payload"]["libraries"]["items"], serde_json::json!([]));
}

#[test]
fn library_fields_default_conservatively_when_missing() {
    let resources = vec![
        host_resource(),
        resource(
            "machine-abc:library:def456",
            LIBRARY_KIND,
            &[
                ("library.name", "libz.so.1"),
                ("library.path", "/lib/x86_64-linux-gnu/libz.so.1"),
                // 没有 library.loaded：必须是 unknown，不能猜 false。
            ],
        ),
        // 缺 name/path 的坏行跳过，不能把整帧带挂。
        resource(
            "machine-abc:library:broken",
            LIBRARY_KIND,
            &[("library.name", "x")],
        ),
        library_summary_resource("1", "sha256:def"),
    ];
    let built = envelope(&resources, &[]);
    let libraries = built.payload.libraries.as_ref().expect("libraries");
    assert_eq!(libraries.items.len(), 1);
    let item = &libraries.items[0];
    assert_eq!(item.real_path, "/lib/x86_64-linux-gnu/libz.so.1");
    assert_eq!(item.category, "unknown");
    assert_eq!(item.version_source, "unknown");
    assert_eq!(item.loaded, "unknown");
    assert!(item.loaded_by.is_empty());
}

#[test]
fn library_summary_flags_accept_booleans_while_loaded_stays_tristate() {
    let resources = vec![
        host_resource(),
        resource(
            "machine-abc:library:1",
            LIBRARY_KIND,
            &[
                ("library.name", "libz.so.1"),
                ("library.path", "/lib/libz.so.1"),
                ("library.loaded", "maybe"),
            ],
        ),
        resource(
            "machine-abc:library:summary",
            LIBRARY_KIND,
            &[
                ("library.summary_kind", "digest"),
                ("library.count", "1"),
                ("library.digest", "sha256:xyz"),
                ("library.truncated", "true"),
                ("library.listing_cap", "256"),
                ("library.ldconfig_status", "ok"),
                ("library.proc_maps_status", "partial"),
                ("library.package_index_status", "missing_tool"),
            ],
        ),
    ];
    let built = envelope(&resources, &[]);
    let libraries = built.payload.libraries.as_ref().expect("libraries");
    assert!(libraries.truncated);
    assert_eq!(libraries.proc_maps_status, "partial");
    assert_eq!(libraries.items[0].loaded, "unknown");
}

#[test]
fn library_loaded_accepts_booleans_and_uppercase_strings() {
    // 生产端把三态写成 JSON bool 或大小写不一致时，仍然只按 true/false 解释，
    // 其余一律 unknown —— 绝不能把未知读成 false。
    let resources = vec![
        host_resource(),
        resource(
            "machine-abc:library:1",
            LIBRARY_KIND,
            &[
                ("library.name", "libssl.so.3"),
                ("library.path", "/lib/libssl.so.3"),
                ("library.loaded", "TRUE"),
            ],
        ),
        library_summary_resource("1", "sha256:one"),
    ];
    let built = envelope(&resources, &[]);
    let item = &built.payload.libraries.as_ref().unwrap().items[0];
    assert_eq!(item.loaded, "true");

    let mut bool_attrs = BTreeMap::new();
    bool_attrs.insert("library.name".to_string(), serde_json::json!("libz.so.1"));
    bool_attrs.insert(
        "library.path".to_string(),
        serde_json::json!("/lib/libz.so.1"),
    );
    bool_attrs.insert("library.loaded".to_string(), serde_json::json!(false));
    let resources = vec![
        host_resource(),
        SnapshotResource {
            resource_id: "machine-abc:library:2".to_string(),
            kind: LIBRARY_KIND.to_string(),
            attributes: bool_attrs,
            discovered_at: OBSERVED_AT.to_string(),
        },
        library_summary_resource("1", "sha256:two"),
    ];
    let built = envelope(&resources, &[]);
    assert_eq!(
        built.payload.libraries.as_ref().unwrap().items[0].loaded,
        "false"
    );
}

#[test]
fn a_library_summary_with_a_negative_or_missing_count_is_not_reported() {
    for summary in [
        resource(
            "machine-abc:library:summary",
            LIBRARY_KIND,
            &[
                ("library.kind", "summary"),
                ("library.count", "-1"),
                ("library.digest", "sha256:bad"),
            ],
        ),
        resource(
            "machine-abc:library:summary",
            LIBRARY_KIND,
            &[
                ("library.kind", "summary"),
                ("library.digest", "sha256:no-count"),
            ],
        ),
    ] {
        let resources = vec![
            host_resource(),
            library_detail_resource("/usr/lib/libssl.so.3"),
            summary,
        ];
        let built = envelope(&resources, &[]);
        assert!(
            built.payload.libraries.is_none(),
            "坏摘要不能当作一次有效上报"
        );
    }
}

fn package_summary_resource(count: &str, digest: &str) -> SnapshotResource {
    resource(
        "machine-abc:package:summary",
        PACKAGE_KIND,
        &[
            ("package.kind", "summary"),
            ("package.name", "package-summary"),
            ("package.summary_kind", "digest"),
            ("package.count", count),
            ("package.scanned", "10"),
            ("package.filtered_out", "7"),
            ("package.whitelist", "server"),
            ("package.digest", digest),
            ("package.truncated", "false"),
            ("package.listing_cap", "1000"),
            ("package.manager", "dpkg"),
            ("package.manager_status", "ok"),
            ("package.appx_status", "ok"),
        ],
    )
}

fn package_detail_resource(name: &str, extra: &[(&str, &str)]) -> SnapshotResource {
    let mut pairs = vec![
        ("package.kind", "application"),
        ("package.name", name),
        ("package.source", "dpkg"),
        ("package.version", "16.4-1"),
    ];
    pairs.extend_from_slice(extra);
    resource(&format!("machine-abc:package:{name}"), PACKAGE_KIND, &pairs)
}

#[test]
fn package_summary_and_details_are_mapped_with_product_identity() {
    let resources = vec![
        host_resource(),
        package_detail_resource(
            "postgresql-16",
            &[
                ("package.product_id", "postgresql"),
                ("package.category", "database"),
                ("package.architecture", "amd64"),
            ],
        ),
        resource(
            "machine-abc:package:os",
            PACKAGE_KIND,
            &[
                ("package.kind", "os"),
                ("package.name", "Ubuntu 24.04"),
                ("package.version", "24.04"),
                ("package.source", "os_release"),
            ],
        ),
        package_summary_resource("2", "sha256:abc"),
    ];
    let built = envelope(&resources, &[]);
    let packages = built.payload.packages.as_ref().expect("packages");
    assert_eq!(packages.count, 2);
    assert_eq!(packages.scanned, 10);
    assert_eq!(packages.filtered_out, 7);
    assert_eq!(packages.whitelist.as_deref(), Some("server"));
    assert_eq!(packages.digest, "sha256:abc");
    assert!(!packages.truncated);
    assert_eq!(packages.listing_cap, Some(1000));
    assert_eq!(packages.manager.as_deref(), Some("dpkg"));
    assert_eq!(packages.manager_status.as_deref(), Some("ok"));
    assert_eq!(packages.appx_status.as_deref(), Some("ok"));
    assert_eq!(packages.items.len(), 1, "摘要和 os 行不能进软件明细");
    let item = &packages.items[0];
    assert_eq!(item.name, "postgresql-16");
    assert_eq!(item.kind, "application");
    assert_eq!(item.product_id.as_deref(), Some("postgresql"));
    assert_eq!(item.category.as_deref(), Some("database"));
    assert_eq!(item.version.as_deref(), Some("16.4-1"));
    assert_eq!(item.source.as_deref(), Some("dpkg"));
    assert_eq!(item.architecture.as_deref(), Some("amd64"));
    let os = packages.os.as_ref().expect("os");
    assert_eq!(os.name, "Ubuntu 24.04");
    assert_eq!(os.kind, "os");
    assert!(os.product_id.is_none());
}

#[test]
fn a_package_scan_without_a_digest_summary_is_not_reported() {
    let resources = vec![
        host_resource(),
        package_detail_resource("nginx-core", &[("package.product_id", "nginx")]),
    ];
    let built = envelope(&resources, &[]);
    assert!(built.payload.packages.is_none());
    let json = serde_json::to_value(&built).unwrap();
    assert!(json["payload"].get("packages").is_none());
}

#[test]
fn package_detail_rows_default_conservatively_when_old_agentd_omits_new_fields() {
    let resources = vec![
        host_resource(),
        resource(
            "machine-abc:package:legacy",
            PACKAGE_KIND,
            &[("package.kind", "application"), ("package.name", "nginx")],
        ),
        // 缺 package.name 的坏行跳过，不能把整帧带挂。
        resource(
            "machine-abc:package:broken",
            PACKAGE_KIND,
            &[("package.kind", "application")],
        ),
        package_summary_resource("1", "sha256:legacy"),
    ];
    let built = envelope(&resources, &[]);
    let packages = built.payload.packages.as_ref().expect("packages");
    assert_eq!(packages.items.len(), 1);
    let item = &packages.items[0];
    assert_eq!(item.name, "nginx");
    assert!(item.product_id.is_none(), "旧 agentd 没有产品身份");
    assert!(item.category.is_none());
    assert!(item.version.is_none());
}

#[test]
fn an_explicitly_empty_package_scan_is_serialized() {
    let resources = vec![
        host_resource(),
        package_summary_resource("0", "sha256:empty"),
    ];
    let built = envelope(&resources, &[]);
    let packages = built.payload.packages.as_ref().expect("packages");
    assert!(packages.items.is_empty());
    let json = serde_json::to_value(&built).unwrap();
    assert_eq!(json["payload"]["packages"]["items"], serde_json::json!([]));
}

#[test]
fn a_package_summary_with_a_bad_count_is_not_reported() {
    for summary in [
        resource(
            "machine-abc:package:summary",
            PACKAGE_KIND,
            &[
                ("package.kind", "summary"),
                ("package.count", "-1"),
                ("package.digest", "sha256:bad"),
            ],
        ),
        resource(
            "machine-abc:package:summary",
            PACKAGE_KIND,
            &[("package.kind", "summary"), ("package.count", "1")],
        ),
    ] {
        let resources = vec![
            host_resource(),
            package_detail_resource("nginx-core", &[]),
            summary,
        ];
        let built = envelope(&resources, &[]);
        assert!(
            built.payload.packages.is_none(),
            "坏摘要不能当作一次有效上报"
        );
    }
}

#[test]
fn duplicate_os_rows_stay_out_of_the_package_items_and_summary_kind_is_trimmed() {
    let resources = vec![
        host_resource(),
        resource(
            "machine-abc:package:os-1",
            PACKAGE_KIND,
            &[
                ("package.kind", " os "),
                ("package.name", "Ubuntu 24.04"),
                ("package.version", "24.04"),
            ],
        ),
        resource(
            "machine-abc:package:os-2",
            PACKAGE_KIND,
            &[
                ("package.kind", "os"),
                ("package.name", "Ubuntu 24.04 (dup)"),
            ],
        ),
        package_detail_resource("nginx-core", &[("package.product_id", "nginx")]),
        resource(
            "machine-abc:package:summary",
            PACKAGE_KIND,
            &[
                ("package.kind", " summary "),
                ("package.count", "2"),
                ("package.digest", "sha256:trimmed"),
            ],
        ),
    ];
    let built = envelope(&resources, &[]);
    let packages = built.payload.packages.as_ref().expect("packages");
    assert_eq!(
        packages.os.as_ref().map(|os| os.name.as_str()),
        Some("Ubuntu 24.04")
    );
    assert_eq!(packages.items.len(), 1, "重复的 os 行不能混进软件明细");
    assert_eq!(packages.items[0].name, "nginx-core");
    assert!(packages.items.iter().all(|item| item.kind != "os"));
}
