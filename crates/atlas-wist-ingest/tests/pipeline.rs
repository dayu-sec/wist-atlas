//! 端到端：真实形状的 sink 文件 → 增量读取 → 转换 → 入库（含 stale 清扫）。

use std::fs;
use std::path::PathBuf;

use atlas_api::{TopologyIngestService, TopologyQueryService};
use atlas_domain::TenantId;
use atlas_storage::{CatalogStore, Page, RuntimeStore};
use atlas_wist_ingest::{DiscoveryLogTail, convert_sink_line};
use serde_json::json;

const HOST_NAME: &str = "mac-ingest-01";

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let suffix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("atlas-wist-ingest-e2e-{name}-{suffix}"));
        fs::create_dir_all(&dir).expect("mkdir");
        Self(dir)
    }

    fn log(&self) -> PathBuf {
        self.0.join("agent-discovery.jsonl")
    }

    fn checkpoint(&self) -> PathBuf {
        self.0.join("offset.json")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok();
    }
}

/// 造一行**真形状**的 sink 记录：`body` 是报告 JSON 的**字符串**，外面再套 wparse 的 OML 信封。
fn sink_line(snap_id: &str, observed_at: &str, pids: &[i32]) -> String {
    let mut resources = vec![json!({
        "resource_id": "machine-ingest-01",
        "kind": "host",
        "origin_idx": 0,
        "attributes": {
            "host.id": "machine-ingest-01",
            "host.name": HOST_NAME,
            "os.name": "macOS",
            "os.type": "macos",
            "os.version": "26.6.2",
            "host.arch": "aarch64"
        },
        "discovered_at": observed_at,
        "last_seen_at": observed_at,
        "health": "healthy",
        "source": "host"
    })];
    resources.extend(pids.iter().map(|pid| {
        json!({
            "resource_id": format!("machine-ingest-01:pid:{pid}:ps_lstart:{pid}"),
            "kind": "process",
            "origin_idx": 3,
            "attributes": {
                "process.pid": pid.to_string(),
                "process.executable.name": format!("/bin/proc-{pid}")
            },
            "discovered_at": observed_at,
            "last_seen_at": observed_at,
            "health": "healthy",
            "source": "process"
        })
    }));

    let targets: Vec<serde_json::Value> = pids
        .iter()
        .map(|pid| {
            json!({
                "target_id": format!("machine-ingest-01:pid:{pid}:process"),
                "kind": "process",
                "origin_idx": 3,
                "resource_ref": format!("machine-ingest-01:pid:{pid}:ps_lstart:{pid}"),
                "execution_hints": {"process.identity": format!("ps_lstart:{pid}")},
                "state": "active"
            })
        })
        .collect();

    let report = json!({
        "api_version": "v1",
        "kind": "report_discovery_snapshot",
        "report_id": format!("disc_{snap_id}"),
        "agent_id": "agent-e2e",
        "instance_id": "agent-e2e",
        "snapshot_id": snap_id,
        "revision": 1,
        "generated_at": observed_at,
        "report_attempt": 1,
        "report_mode": "full_snapshot",
        "reported_at": observed_at,
        "snapshot": {
            "schema_version": "v1",
            "snapshot_id": snap_id,
            "revision": 1,
            "generated_at": observed_at,
            "origins": [],
            "resources": resources,
            "targets": targets
        }
    });

    json!({
        "schema": "v1",
        "agent_id": "agent-e2e",
        "observed_at": observed_at,
        "seq": 1,
        "category": "agent.discovery",
        "log_desc": "Agent 发现快照",
        "body": report.to_string(),
        "biz": "agent-discovery",
        "env": "dev",
        "sink": "json",
        "wp_oml_name": "agent_discovery_snapshot"
    })
    .to_string()
}

fn append(dir: &TempDir, line: &str) {
    use std::io::Write;
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.log())
        .expect("open log");
    file.write_all(line.as_bytes()).expect("write line");
    file.write_all(b"\n").expect("newline");
}

fn drain(
    tail: &mut DiscoveryLogTail,
    service: &TopologyIngestService<atlas_storage::InMemoryTopologyStore>,
    tenant_id: TenantId,
) -> (usize, u64) {
    let mut ingested = 0;
    let mut stale = 0;
    for line in tail.poll().expect("poll") {
        let input = convert_sink_line(&line.text, "tenant-demo", None).expect("convert");
        let (_record, summary) = service
            .submit_atlas_input_and_materialize(input, tenant_id, None)
            .expect("ingest");
        stale += summary.stale_process_count;
        ingested += 1;
        tail.commit(line.next_offset).expect("commit");
    }
    (ingested, stale)
}

#[test]
fn a_real_shaped_sink_file_drives_ingest_and_stale_sweep() {
    let dir = TempDir::new("pipeline");
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(uuid::Uuid::new_v4());

    append(
        &dir,
        &sink_line("snap-1", "2026-10-25T09:00:00Z", &[100, 200, 300]),
    );
    let mut tail = DiscoveryLogTail::open(dir.log(), dir.checkpoint()).expect("open");

    assert_eq!(drain(&mut tail, &service, tenant_id), (1, 0));

    // 200 退出了。
    append(
        &dir,
        &sink_line("snap-2", "2026-10-25T09:05:00Z", &[100, 300]),
    );
    assert_eq!(
        drain(&mut tail, &service, tenant_id),
        (1, 1),
        "第二帧应把消失的 200 标成 stale"
    );

    // 库里三行都在，但 200 是 stale。
    let host = CatalogStore::list_hosts(service.store(), tenant_id, Page::default())
        .expect("list hosts")
        .into_iter()
        .find(|host| host.host_name == HOST_NAME)
        .expect("host");
    let mut processes = RuntimeStore::list_process_runtime_states(
        service.store(),
        host.host_id,
        Page {
            limit: 500,
            offset: 0,
        },
    )
    .expect("list processes");
    processes.sort_by_key(|process| process.pid);
    assert_eq!(
        processes
            .iter()
            .map(|process| (process.pid, process.stale_at.is_some()))
            .collect::<Vec<_>>(),
        vec![(100, false), (200, true), (300, false)]
    );

    // 再轮询：没有新行，也没有重复入库。
    assert_eq!(drain(&mut tail, &service, tenant_id), (0, 0));
}

#[test]
fn extfact_sink_line_enriches_a_discovered_process() {
    let dir = TempDir::new("extfact");
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(uuid::Uuid::new_v4());

    append(&dir, &sink_line("snap-ext", "2026-10-25T09:00:00Z", &[100]));
    let mut tail = DiscoveryLogTail::open(dir.log(), dir.checkpoint()).expect("open");
    assert_eq!(drain(&mut tail, &service, tenant_id), (1, 0));

    let host = CatalogStore::list_hosts(service.store(), tenant_id, Page::default())
        .expect("list hosts")
        .into_iter()
        .find(|host| host.host_name == HOST_NAME)
        .expect("host");
    let process =
        RuntimeStore::list_process_runtime_states(service.store(), host.host_id, Page::default())
            .expect("list processes")
            .pop()
            .expect("discovered process");
    let identity = process.identity.clone().expect("discovery identity");

    let fact = json!({
        "schema": "wist.extfact.process/v1",
        "observed_at": "2026-10-25T09:06:00Z",
        "command_id": "cmd-ext-1",
        "topic": "process",
        "host": { "host_name": HOST_NAME, "machine_id": "hostname:mac-ingest-01" },
        "processes": [{
            "pid": 100,
            "identity": identity,
            "executable": "/bin/proc-100",
            "ppid": 1,
            "account": { "kind": "unix-uid", "id": "0", "name": "root" },
            "start_time": 1761390000
        }]
    });
    let line = json!({
        "schema": "atlas.in.extfact.v1",
        "agent": "agent-e2e",
        "ts": "2026-10-25T09:06:01Z",
        "seq": 2,
        "body": fact.to_string()
    })
    .to_string();
    let input = convert_sink_line(&line, "tenant-demo", None).expect("convert extfact");
    let (_record, summary) = service
        .submit_atlas_input_and_materialize(input, tenant_id, None)
        .expect("ingest extfact");
    assert_eq!(summary.extended_fact_count, 1);
    assert_eq!(summary.unresolved_extended_fact_count, 0);

    let view = TopologyQueryService::new(service.store().clone())
        .host_topology_view(host.host_id)
        .expect("query")
        .expect("host view");
    assert_eq!(view.processes.len(), 1);
    assert_eq!(view.processes[0].ppid, Some(1));
    assert_eq!(
        view.processes[0]
            .account
            .as_ref()
            .map(|a| a.name.as_deref()),
        Some(Some("root"))
    );
}

#[test]
fn exposure_extfact_sink_line_reaches_the_host_topology_view() {
    let dir = TempDir::new("exposure-extfact");
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(uuid::Uuid::new_v4());

    append(&dir, &sink_line("snap-exp", "2026-12-26T06:00:00Z", &[100]));
    let mut tail = DiscoveryLogTail::open(dir.log(), dir.checkpoint()).expect("open");
    assert_eq!(drain(&mut tail, &service, tenant_id), (1, 0));

    let host = CatalogStore::list_hosts(service.store(), tenant_id, Page::default())
        .expect("list hosts")
        .into_iter()
        .find(|host| host.host_name == HOST_NAME)
        .expect("host");

    let fact = json!({
        "schema": "wist.extfact.exposure/v1",
        "observed_at": "2026-12-26T06:13:37Z",
        "command_id": "cmd-exposure-1",
        "topic": "exposure",
        "host": { "host_name": HOST_NAME, "machine_id": "machine-ingest-01" },
        "network_exposure_level": 1,
        "threat_level": "medium",
        "listeners": [{
            "proto": "tcp",
            "address": "0.0.0.0",
            "port": 443,
            "bind_scope": "all",
            "uid": 0,
            "pids": [100],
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
            "egress_attribution": "direct_interface",
            "binding_outcome": "verified",
            "binding_port": 18443
        }]
    });
    let line = json!({
        "schema": "atlas.in.extfact.v1",
        "agent": "agent-e2e",
        "ts": "2026-12-26T06:13:38Z",
        "seq": 2,
        "body": fact.to_string()
    })
    .to_string();
    let input = convert_sink_line(&line, "tenant-demo", None).expect("convert exposure extfact");
    let (_record, summary) = service
        .submit_atlas_input_and_materialize(input, tenant_id, None)
        .expect("ingest exposure extfact");
    assert_eq!(summary.extended_fact_count, 1);
    assert_eq!(summary.unresolved_extended_fact_count, 0);

    let view = TopologyQueryService::new(service.store().clone())
        .host_topology_view(host.host_id)
        .expect("query")
        .expect("host view");
    let exposure = view.exposure_fact.expect("exposure fact");
    assert_eq!(exposure.network_exposure_level, Some(1));
    assert_eq!(exposure.threat_level, "medium");
    assert_eq!(exposure.listeners.len(), 1);
    assert_eq!(exposure.listeners[0].port, 443);
    assert_eq!(exposure.reachability.len(), 1);
    assert_eq!(exposure.reachability[0].outcome, "reachable");
    assert_eq!(exposure.reachability[0].binding_port, Some(18443));
    // 主机与进程不受影响。
    assert_eq!(view.processes.len(), 1);

    // 重放同一帧：幂等，不产生第二条。
    let input = convert_sink_line(&line, "tenant-demo", None).expect("convert replay");
    let (_record, summary) = service
        .submit_atlas_input_and_materialize(input, tenant_id, None)
        .expect("replay exposure extfact");
    assert_eq!(summary.extended_fact_count, 1);
}

#[test]
fn a_partial_trailing_line_waits_for_the_newline() {
    // 网关正在写一帧时不能解析半行 —— 否则一次半写就能把半张快照塞进库。
    let dir = TempDir::new("partial");
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(uuid::Uuid::new_v4());

    let line = sink_line("snap-partial", "2026-10-25T09:00:00Z", &[100]);
    let (head, rest) = line.split_at(line.len() / 2);
    fs::write(dir.log(), head).expect("write partial");

    let mut tail = DiscoveryLogTail::open(dir.log(), dir.checkpoint()).expect("open");
    assert_eq!(drain(&mut tail, &service, tenant_id), (0, 0), "半行不算");

    use std::io::Write;
    let mut file = fs::OpenOptions::new()
        .append(true)
        .open(dir.log())
        .expect("open");
    file.write_all(rest.as_bytes()).expect("rest");
    file.write_all(b"\n").expect("newline");

    assert_eq!(drain(&mut tail, &service, tenant_id), (1, 0));
}

#[test]
fn a_corrupt_line_is_skippable_and_does_not_block_the_next_frame() {
    let dir = TempDir::new("corrupt");
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(uuid::Uuid::new_v4());

    append(&dir, "{ this is not json");
    append(&dir, &sink_line("snap-ok", "2026-10-25T09:00:00Z", &[100]));

    let mut tail = DiscoveryLogTail::open(dir.log(), dir.checkpoint()).expect("open");
    let lines = tail.poll().expect("poll");
    assert_eq!(lines.len(), 2);

    assert!(
        convert_sink_line(&lines[0].text, "tenant-demo", None).is_err(),
        "坏行必须被判定为不可转换"
    );
    tail.commit(lines[0].next_offset).expect("skip bad line");

    let input = convert_sink_line(&lines[1].text, "tenant-demo", None).expect("good line");
    service
        .submit_atlas_input_and_materialize(input, tenant_id, None)
        .expect("ingest");
    tail.commit(lines[1].next_offset).expect("commit");

    let hosts =
        CatalogStore::list_hosts(service.store(), tenant_id, Page::default()).expect("list");
    assert_eq!(hosts.len(), 1, "坏行不应影响后面的正常帧");
}

#[test]
fn the_os_attributes_reach_the_host_inventory() {
    // 链路最末端：`os.*` 从快照 → 适配器 → 入库 → `HostInventory.os_name/os_version`。
    // 中间任何一环漏了，资产卡片的系统信息就是空的。
    let dir = TempDir::new("os");
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(uuid::Uuid::new_v4());
    append(&dir, &sink_line("snap-os", "2026-10-25T09:00:00Z", &[100]));

    let mut tail = DiscoveryLogTail::open(dir.log(), dir.checkpoint()).expect("open");
    assert_eq!(drain(&mut tail, &service, tenant_id), (1, 0));

    let host = CatalogStore::list_hosts(service.store(), tenant_id, Page::default())
        .expect("list hosts")
        .into_iter()
        .find(|host| host.host_name == HOST_NAME)
        .expect("host materialized");
    assert_eq!(host.os_name.as_deref(), Some("macOS"));
    assert_eq!(host.os_version.as_deref(), Some("26.6.2"));
    assert_eq!(host.arch.as_deref(), Some("aarch64"));
}

#[test]
fn exposure_v2_extfact_carries_directions_into_the_host_topology_view() {
    let dir = TempDir::new("exposure-v2");
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(uuid::Uuid::new_v4());
    append(&dir, &sink_line("snap-v2", "2026-12-27T15:00:00Z", &[100]));
    let mut tail = DiscoveryLogTail::open(dir.log(), dir.checkpoint()).expect("open");
    assert_eq!(drain(&mut tail, &service, tenant_id), (1, 0));
    let host = CatalogStore::list_hosts(service.store(), tenant_id, Page::default())
        .expect("list hosts")
        .into_iter()
        .find(|host| host.host_name == HOST_NAME)
        .expect("host");

    let fact = json!({
        "schema": "wist.extfact.exposure/v2",
        "observed_at": "2026-12-27T15:39:31Z",
        "command_id": "cmd-exposure-v2",
        "topic": "exposure",
        "host": { "host_name": HOST_NAME },
        "network_exposure_level": 2,
        "threat_level": "low",
        "listeners": [{ "proto": "tcp", "address": "0.0.0.0", "port": 22, "bind_scope": "all" }],
        "reachability": [{
            "vantage_id": "internal-DAYU01",
            "vantage_kind": "internal",
            "lighthouse_id": "internal-DAYU01",
            "proto": "tcp", "family": "v4", "port": 22, "outcome": "timeout",
            "observed_source_ip": "10.158.0.10",
            "egress_attribution": "direct_interface",
            "binding_outcome": "timeout", "binding_port": 8443,
            "vantage_network": "10.168.0.0/24", "direction": "outbound_only"
        }],
        "reachability_directions": [{
            "vantage_id": "internal-DAYU01",
            "vantage_kind": "internal",
            "lighthouse_id": "internal-DAYU01",
            "vantage_network": "10.168.0.0/24",
            "direction": "outbound_only",
            "observed_source_ip": "10.158.0.10",
            "binding_outcome": "timeout", "binding_port": 8443
        }, {
            "vantage_id": "internal-dysec-hk",
            "direction": "outbound_blocked",
            "failure_class": "timeout"
        }]
    });
    let line = json!({
        "schema": "atlas.in.extfact.v1",
        "agent": "agent-e2e",
        "ts": "2026-12-27T15:39:32Z",
        "seq": 3,
        "body": fact.to_string()
    })
    .to_string();
    let input = convert_sink_line(&line, "tenant-demo", None).expect("convert v2 extfact");
    let (_record, summary) = service
        .submit_atlas_input_and_materialize(input, tenant_id, None)
        .expect("ingest v2 extfact");
    assert_eq!(summary.extended_fact_count, 1);
    let view = TopologyQueryService::new(service.store().clone())
        .host_topology_view(host.host_id)
        .expect("query")
        .expect("host view");
    let exposure = view.exposure_fact.expect("exposure fact");
    assert_eq!(
        exposure.reachability[0].vantage_network.as_deref(),
        Some("10.168.0.0/24")
    );
    assert_eq!(
        exposure.reachability[0].direction.as_deref(),
        Some("outbound_only")
    );
    assert_eq!(exposure.reachability_directions.len(), 2);
    assert_eq!(
        exposure.reachability_directions[1].direction,
        "outbound_blocked"
    );
    assert_eq!(
        exposure.reachability_directions[1].failure_class.as_deref(),
        Some("timeout")
    );
}

#[test]
fn exposure_v3_extfact_carries_external_reachability_into_the_host_topology_view() {
    let dir = TempDir::new("exposure-v3");
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(uuid::Uuid::new_v4());
    append(&dir, &sink_line("snap-v3", "2026-12-28T07:40:00Z", &[100]));
    let mut tail = DiscoveryLogTail::open(dir.log(), dir.checkpoint()).expect("open");
    assert_eq!(drain(&mut tail, &service, tenant_id), (1, 0));
    let host = CatalogStore::list_hosts(service.store(), tenant_id, Page::default())
        .expect("list hosts")
        .into_iter()
        .find(|host| host.host_name == HOST_NAME)
        .expect("host");

    let fact = json!({
        "schema": "wist.extfact.exposure/v3",
        "observed_at": "2026-12-28T07:45:00Z",
        "command_id": "cmd-exposure-v3",
        "topic": "exposure",
        "host": { "host_name": HOST_NAME },
        "threat_level": "unknown",
        "listeners": [{ "proto": "tcp", "address": "0.0.0.0", "port": 443, "bind_scope": "all" }],
        "reachability": [],
        "external_reachability": [{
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
            "observed_source_ip": "198.51.100.7"
        }]
    });
    let line = json!({
        "schema": "atlas.in.extfact.v1",
        "agent": "agent-e2e",
        "ts": "2026-12-28T07:45:01Z",
        "seq": 4,
        "body": fact.to_string()
    })
    .to_string();
    let input = convert_sink_line(&line, "tenant-demo", None).expect("convert v3 extfact");
    let (_record, summary) = service
        .submit_atlas_input_and_materialize(input, tenant_id, None)
        .expect("ingest v3 extfact");
    assert_eq!(summary.extended_fact_count, 1);
    let view = TopologyQueryService::new(service.store().clone())
        .host_topology_view(host.host_id)
        .expect("query")
        .expect("host view");
    let exposure = view.exposure_fact.expect("exposure fact");
    assert_eq!(exposure.external_reachability.len(), 1);
    let external = &exposure.external_reachability[0];
    assert_eq!(external.external_ip, "203.0.113.10");
    assert_eq!(external.terminated_at_host, "confirmed");
    assert_eq!(
        external.local_inbound.as_deref(),
        Some("syn_from_198.51.100.7:51234")
    );
    assert_eq!(external.scan_state.as_deref(), Some("scanned"));
}

#[test]
fn exposure_v4_extfact_carries_probe_targets_and_claims_into_the_host_topology_view() {
    let dir = TempDir::new("exposure-v4");
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(uuid::Uuid::new_v4());
    append(&dir, &sink_line("snap-v4", "2026-12-30T07:40:00Z", &[100]));
    let mut tail = DiscoveryLogTail::open(dir.log(), dir.checkpoint()).expect("open");
    assert_eq!(drain(&mut tail, &service, tenant_id), (1, 0));
    let host = CatalogStore::list_hosts(service.store(), tenant_id, Page::default())
        .expect("list hosts")
        .into_iter()
        .find(|host| host.host_name == HOST_NAME)
        .expect("host");

    let fact = json!({
        "schema": "wist.extfact.exposure/v4",
        "observed_at": "2026-12-30T07:53:46Z",
        "command_id": "cmd-exposure-v4",
        "topic": "exposure",
        "host": { "host_name": HOST_NAME },
        "threat_level": "unknown",
        "listeners": [{ "proto": "tcp", "address": "0.0.0.0", "port": 443, "bind_scope": "all" }],
        "reachability": [],
        "external_reachability": [{
            "vantage_id": "internet",
            "vantage_kind": "internet",
            "lighthouse_id": "internet",
            "external_ip": "114.132.225.16",
            "family": "v4",
            "kind": "wan_ip",
            "sharing": "dedicated",
            "proto": "tcp",
            "port": 80,
            "outcome": "reachable",
            "local_port": 80,
            "terminated_at_host": "confirmed",
            "local_inbound": "syn_from_1.14.157.44:39533",
            "port_source": "scan_cache",
            "scan_state": "cache_hit",
            "scan_expires_at": "2026-12-30T07:58:42Z",
            "observed_source_ip": "114.132.225.16",
            "inbound_match": "probe_marker",
            "marker_ttl": 202,
            "marker_tos": 52,
            "marker_hops": 6,
            "latency_ms": 4,
            "started_at": "2026-12-30T07:53:44.004045Z",
            "finished_at": "2026-12-30T07:53:44.008337Z",
            "hit_ttl": 196,
            "hit_tos": 52,
            "source_ip": "172.19.0.3",
            "source_port": 42767
        }],
        "external_probes": [{
            "vantage_id": "internet",
            "vantage_kind": "internet",
            "lighthouse_id": "internet",
            "lighthouse_label": "light.alpha.jingang.cloud:2034",
            "observed_source_ip": "114.132.225.16",
            "probe_id": "prb_fixture",
            "mode": "existing_listener",
            "started_at": "2026-12-30T07:53:44.003661Z",
            "finished_at": "2026-12-30T07:53:46.005239Z",
            "coverage": { "read": 11, "rejected": 0, "skipped": 10 }
        }],
        "external_targets": [{
            "external_ip": "114.132.225.16",
            "family": "v4",
            "kind": "wan_ip",
            "sharing": "dedicated",
            "port_source": "scan_cache",
            "scan_state": "cache_hit",
            "scan_scanned_at": "2026-12-30T06:58:42Z",
            "scan_expires_at": "2026-12-30T07:58:42Z",
            "scan_open_ports_count": 2,
            "scan_truncated": false
        }, {
            "external_ip": "1.12.70.187",
            "family": "v4",
            "kind": "eip",
            "port_source": "scan_cache",
            "scan_state": "cache_hit",
            "scan_open_ports_count": 0,
            "scan_truncated": false
        }],
        "external_claims": [{
            "verdict": "proof",
            "claim": "tcp/v4/114.132.225.16:80 经 NAT/转发终止在本机（terminated_at_host=confirmed）",
            "evidence": "入站 TTL=196（跳数 6 = 202 − 196）、TOS=52（DSCP 13）；探测信标匹配"
        }, {
            "verdict": "disproof",
            "claim": "10 个扫描无开放端口的外部地址存在暴露",
            "evidence": "1.12.70.187 等 10 个扫描状态 open_ports_count=0、truncated=false，未提交端口探测"
        }]
    });
    let line = json!({
        "schema": "atlas.in.extfact.v1",
        "agent": "agent-e2e",
        "ts": "2026-12-30T07:53:47Z",
        "seq": 5,
        "body": fact.to_string()
    })
    .to_string();
    let input = convert_sink_line(&line, "tenant-demo", None).expect("convert v4 extfact");
    let (_record, summary) = service
        .submit_atlas_input_and_materialize(input, tenant_id, None)
        .expect("ingest v4 extfact");
    assert_eq!(summary.extended_fact_count, 1);
    let view = TopologyQueryService::new(service.store().clone())
        .host_topology_view(host.host_id)
        .expect("query")
        .expect("host view");
    let exposure = view.exposure_fact.expect("exposure fact");
    assert_eq!(exposure.external_reachability.len(), 1);
    let external = &exposure.external_reachability[0];
    assert_eq!(external.latency_ms, Some(4));
    assert_eq!(external.hit_ttl, Some(196));
    assert_eq!(external.hit_tos, Some(52));
    assert_eq!(external.source_ip.as_deref(), Some("172.19.0.3"));
    assert_eq!(external.source_port, Some(42767));
    assert_eq!(exposure.external_probes.len(), 1);
    assert_eq!(
        exposure.external_probes[0].lighthouse_label.as_deref(),
        Some("light.alpha.jingang.cloud:2034")
    );
    assert_eq!(exposure.external_probes[0].coverage.read, 11);
    assert_eq!(exposure.external_probes[0].coverage.skipped, 10);
    assert_eq!(exposure.external_targets.len(), 2);
    assert_eq!(exposure.external_targets[1].scan_open_ports_count, Some(0));
    assert_eq!(exposure.external_claims.len(), 2);
    assert_eq!(exposure.external_claims[0].verdict, "proof");
    assert_eq!(exposure.external_claims[1].verdict, "disproof");
}

#[test]
fn conversion_rejects_a_line_without_a_body() {
    let line = json!({"agent_id": "a", "category": "agent.discovery"}).to_string();
    let err = convert_sink_line(&line, "tenant-demo", None).expect_err("must fail");
    assert!(err.contains("body"), "{err}");
}

#[test]
fn the_line_env_is_used_unless_overridden() {
    let dir = TempDir::new("env");
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(uuid::Uuid::new_v4());
    append(&dir, &sink_line("snap-env", "2026-10-25T09:00:00Z", &[100]));

    let mut tail = DiscoveryLogTail::open(dir.log(), dir.checkpoint()).expect("open");
    let lines = tail.poll().expect("poll");

    let input = convert_sink_line(&lines[0].text, "tenant-demo", None).expect("convert");
    assert_eq!(input.source.env.as_deref(), Some("dev"), "行上的部署环境");

    let overridden =
        convert_sink_line(&lines[0].text, "tenant-demo", Some("prod")).expect("convert");
    assert_eq!(
        overridden.source.env.as_deref(),
        Some("prod"),
        "CLI 覆盖优先"
    );

    service
        .submit_atlas_input_and_materialize(input, tenant_id, None)
        .expect("ingest");
}

#[test]
fn package_resources_survive_conversion_into_the_atlas_payload() {
    let observed_at = "2026-10-25T09:00:00Z";
    let report = json!({
        "agent_id": "agent-e2e",
        "snapshot_id": "snap-pkg",
        "revision": 1,
        "generated_at": observed_at,
        "reported_at": observed_at,
        "snapshot": {
            "snapshot_id": "snap-pkg",
            "revision": 1,
            "generated_at": observed_at,
            "origins": [{"probe": "package"}],
            "resources": [
                {
                    "resource_id": "machine-ingest-01",
                    "kind": "host",
                    "attributes": {"host.id": "machine-ingest-01", "host.name": HOST_NAME},
                    "discovered_at": observed_at
                },
                {
                    "resource_id": "machine-ingest-01:package:postgresql-16",
                    "kind": "package",
                    "attributes": {
                        "package.kind": "application",
                        "package.name": "postgresql-16",
                        "package.version": "16.4-1",
                        "package.source": "dpkg",
                        "package.product_id": "postgresql",
                        "package.category": "database"
                    },
                    "discovered_at": observed_at
                },
                {
                    "resource_id": "machine-ingest-01:package:os",
                    "kind": "package",
                    "attributes": {
                        "package.kind": "os",
                        "package.name": "Ubuntu 24.04",
                        "package.version": "24.04",
                        "package.source": "os_release"
                    },
                    "discovered_at": observed_at
                },
                {
                    "resource_id": "machine-ingest-01:package:summary",
                    "kind": "package",
                    "attributes": {
                        "package.kind": "summary",
                        "package.name": "package-summary",
                        "package.summary_kind": "digest",
                        "package.count": "2",
                        "package.scanned": "9",
                        "package.filtered_out": "7",
                        "package.whitelist": "server",
                        "package.digest": "sha256:pkg",
                        "package.truncated": "false",
                        "package.listing_cap": "1000",
                        "package.manager": "dpkg",
                        "package.manager_status": "ok"
                    },
                    "discovered_at": observed_at
                }
            ],
            "targets": []
        }
    });
    let line = json!({"body": report.to_string()}).to_string();
    let input = convert_sink_line(&line, "tenant-demo", None).expect("convert");
    let packages = &input.payload["packages"];
    assert_eq!(packages["count"], 2);
    assert_eq!(packages["digest"], "sha256:pkg");
    assert_eq!(packages["items"][0]["name"], "postgresql-16");
    assert_eq!(packages["items"][0]["product_id"], "postgresql");
    assert_eq!(packages["items"][0]["category"], "database");
    assert_eq!(packages["os"]["name"], "Ubuntu 24.04");
    assert!(
        packages["items"]
            .as_array()
            .expect("items")
            .iter()
            .all(|item| item["kind"] != "summary"),
        "摘要不能进软件明细"
    );
}
