//! 监听端口 → 服务 / 实例 / 绑定 / 端点 的物化。
//!
//! 这条链路是**推断**：agentd 只报「某 pid 在某地址上监听」，服务实体是中心侧
//! 按可执行文件名造出来的。所以这里既要测「能造出来」，也要测「造不出来时不要
//! 留下半个对象」。

use atlas_domain::{IngestEnvelope, IngestMode, RuntimeObjectType, SourceKind, TenantId};
use atlas_storage::{CatalogStore, InMemoryTopologyStore, Page, RuntimeStore};
use chrono::{DateTime, Duration, Utc};
use serde_json::json;
use uuid::Uuid;

use crate::TopologyIngestService;
use crate::query::TopologyQueryService;

fn envelope(tenant_id: TenantId, ingest_id: &str, payload: serde_json::Value) -> IngestEnvelope {
    envelope_at(tenant_id, ingest_id, Utc::now(), payload)
}

fn envelope_at(
    tenant_id: TenantId,
    ingest_id: &str,
    received_at: DateTime<Utc>,
    payload: serde_json::Value,
) -> IngestEnvelope {
    IngestEnvelope {
        ingest_id: ingest_id.to_string(),
        source_kind: SourceKind::EdgeDiscovery,
        source_name: "wist:agent-01".to_string(),
        ingest_mode: IngestMode::Snapshot,
        tenant_id,
        environment_id: None,
        observed_at: None,
        received_at,
        payload_ref: None,
        payload_inline: Some(payload),
        metadata: Default::default(),
    }
}

#[test]
fn endpoint_creates_service_instance_binding_and_endpoint() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    service
        .submit_and_materialize(envelope(
            tenant_id,
            "ing-endpoint-1",
            json!({
                "hosts": [{
                    "host_name": "node-07",
                    "machine_id": "hostname:node-07",
                    "external_ref": "hostname:node-07"
                }],
                "processes": [{
                    "pid": 4242,
                    "executable": "/usr/sbin/sshd",
                    "host_ref": "node-07",
                    "command_line": "/usr/sbin/sshd -D"
                }],
                "service_endpoints": [{
                    "protocol": "tcp",
                    "address": "0.0.0.0",
                    "port": 22,
                    "pid": 4242,
                    "host_ref": "node-07",
                    "process_executable": "/usr/sbin/sshd"
                }]
            }),
        ))
        .unwrap();

    let store = service.store();
    let services = CatalogStore::list_services(store, tenant_id, Page::default()).unwrap();
    assert_eq!(services.len(), 1);
    let sshd = &services[0];
    assert_eq!(sshd.name, "sshd");
    // 服务身份按可执行名跨主机归并，所以要能被下一次快照重新算出来。
    assert_eq!(sshd.external_ref.as_deref(), Some("proc:sshd"));

    let hosts = CatalogStore::list_hosts(store, tenant_id, Page::default()).unwrap();
    let host = &hosts[0];
    let processes =
        RuntimeStore::list_process_runtime_states(store, host.host_id, Page::default()).unwrap();
    assert_eq!(processes.len(), 1);

    let bindings = RuntimeStore::list_runtime_bindings_for_object(
        store,
        RuntimeObjectType::Process,
        processes[0].process_id,
        Page::default(),
    )
    .unwrap();
    assert_eq!(bindings.len(), 1);
    assert_eq!(bindings[0].instance_id, bindings[0].instance_id);

    let instances =
        RuntimeStore::list_service_instances(store, sshd.service_id, Page::default()).unwrap();
    assert_eq!(instances.len(), 1);
    let endpoints =
        RuntimeStore::list_instance_endpoints(store, instances[0].instance_id, Page::default())
            .unwrap();
    assert_eq!(endpoints.len(), 1);
    assert_eq!(endpoints[0].protocol, "tcp");
    assert_eq!(endpoints[0].address, "0.0.0.0");
    assert_eq!(endpoints[0].port, 22);
    assert!(endpoints[0].valid_to.is_none());

    // 主机视图上要能顺带看到端口，否则前端只能显示一个服务名。
    let view = TopologyQueryService::new(store.clone())
        .host_topology_view(host.host_id)
        .unwrap()
        .unwrap();
    assert_eq!(view.services.len(), 1);
    assert_eq!(view.services[0].instances[0].endpoints.len(), 1);
    assert_eq!(view.services[0].instances[0].endpoints[0].port, 22);

    // 单机服务清单与主机焦点视图同口径，只收窄到「主机 → 服务」。
    let services_view = TopologyQueryService::new(store.clone())
        .host_services_view(host.host_id)
        .unwrap()
        .unwrap();
    assert_eq!(services_view.host.host_id, host.host_id);
    assert_eq!(services_view.services.len(), 1);
    assert_eq!(services_view.services[0].service.name, "sshd");
    assert_eq!(services_view.services[0].instances[0].endpoints.len(), 1);
    assert_eq!(services_view.services[0].instances[0].endpoints[0].port, 22);
    assert!(
        services_view.services[0]
            .primary_reasons
            .iter()
            .any(|reason| reason == "基础设施组件"),
        "sshd 应被识别为基础设施组件：{:?}",
        services_view.services[0].primary_reasons
    );
    assert_eq!(services_view.services[0].primary_rank, None);
}

#[test]
fn endpoint_without_owning_process_is_skipped() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    service
        .submit_and_materialize(envelope(
            tenant_id,
            "ing-endpoint-orphan",
            json!({
                "hosts": [{
                    "host_name": "node-08",
                    "machine_id": "hostname:node-08",
                    "external_ref": "hostname:node-08"
                }],
                "processes": [{
                    "pid": 111,
                    "executable": "/usr/sbin/cron",
                    "host_ref": "node-08"
                }],
                "service_endpoints": [{
                    "protocol": "tcp",
                    "address": "0.0.0.0",
                    "port": 9999,
                    "pid": 9999,
                    "host_ref": "node-08",
                    "process_executable": "/opt/who-knows"
                }]
            }),
        ))
        .unwrap();

    let store = service.store();
    // pid 9999 在本快照里不存在 → 造不出「服务-实例-端点」这条链，
    // 那就一个对象都不要写，别在目录里留个没有宿主的端口。
    assert!(
        CatalogStore::list_services(store, tenant_id, Page::default())
            .unwrap()
            .is_empty()
    );
}

#[test]
fn endpoint_closes_when_the_port_is_no_longer_reported() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    let snapshot = |ingest_id: &str, endpoints: Option<serde_json::Value>| {
        let mut payload = json!({
            "hosts": [{
                "host_name": "node-09",
                "machine_id": "hostname:node-09",
                "external_ref": "hostname:node-09"
            }],
            "processes": [{
                "pid": 222,
                "executable": "/usr/sbin/sshd",
                "host_ref": "node-09"
            }]
        });
        if let Some(endpoints) = endpoints {
            payload["service_endpoints"] = endpoints;
        }
        envelope(tenant_id, ingest_id, payload)
    };

    let live_endpoints = |service: &TopologyIngestService<_>| {
        let store = service.store();
        let services = CatalogStore::list_services(store, tenant_id, Page::default()).unwrap();
        let instances =
            RuntimeStore::list_service_instances(store, services[0].service_id, Page::default())
                .unwrap();
        RuntimeStore::list_instance_endpoints(store, instances[0].instance_id, Page::default())
            .unwrap()
    };

    service
        .submit_and_materialize(snapshot(
            "ing-ep-on",
            Some(json!([{
                "protocol": "tcp",
                "address": "0.0.0.0",
                "port": 22,
                "pid": 222,
                "host_ref": "node-09"
            }])),
        ))
        .unwrap();
    assert_eq!(live_endpoints(&service).len(), 1);

    // 进程还在、端口全部关掉：采集端会报一个空数组。
    service
        .submit_and_materialize(snapshot("ing-ep-off", Some(json!([]))))
        .unwrap();
    assert!(
        live_endpoints(&service).is_empty(),
        "关掉的端口不该再出现在活端点里"
    );
}

#[test]
fn endpoint_is_kept_when_the_source_does_not_report_the_field_at_all() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    let payload = |endpoints: bool| {
        let mut value = json!({
            "hosts": [{
                "host_name": "node-10",
                "machine_id": "hostname:node-10",
                "external_ref": "hostname:node-10"
            }],
            "processes": [{
                "pid": 333,
                "executable": "/usr/sbin/sshd",
                "host_ref": "node-10"
            }]
        });
        if endpoints {
            value["service_endpoints"] = json!([{
                "protocol": "tcp",
                "address": "0.0.0.0",
                "port": 22,
                "pid": 333,
                "host_ref": "node-10"
            }]);
        }
        value
    };

    service
        .submit_and_materialize(envelope(tenant_id, "ing-ep-1", payload(true)))
        .unwrap();
    // 第二份快照里连 `service_endpoints` 字段都没有（旧采集器 / 不支持端点的平台）。
    // 这种情况不能当成「一个端口都没开」，否则 macOS 上一上报就会被清空。
    service
        .submit_and_materialize(envelope(tenant_id, "ing-ep-2", payload(false)))
        .unwrap();

    let store = service.store();
    let services = CatalogStore::list_services(store, tenant_id, Page::default()).unwrap();
    let instances =
        RuntimeStore::list_service_instances(store, services[0].service_id, Page::default())
            .unwrap();
    assert_eq!(
        RuntimeStore::list_instance_endpoints(store, instances[0].instance_id, Page::default())
            .unwrap()
            .len(),
        1,
        "没上报不等于没端口"
    );
}

// ── 窗口语义 ──────────────────────────────────────────

#[test]
fn endpoint_window_start_is_stable_across_snapshots() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let first = Utc::now();
    let later = first + Duration::hours(6);

    let snapshot = |ingest_id: &str, at: DateTime<Utc>| {
        envelope_at(
            tenant_id,
            ingest_id,
            at,
            json!({
                "hosts": [{
                    "host_name": "node-12",
                    "machine_id": "hostname:node-12",
                    "external_ref": "hostname:node-12"
                }],
                "processes": [{
                    "pid": 600,
                    "executable": "/usr/sbin/sshd",
                    "machine_id": "hostname:node-12",
                    "host_ref": "node-12"
                }],
                "service_endpoints": [{
                    "protocol": "tcp",
                    "address": "0.0.0.0",
                    "port": 22,
                    "pid": 600,
                    "host_ref": "node-12"
                }]
            }),
        )
    };

    service
        .submit_and_materialize(snapshot("win-1", first))
        .unwrap();
    service
        .submit_and_materialize(snapshot("win-2", later))
        .unwrap();

    let store = service.store();
    let services = CatalogStore::list_services(store, tenant_id, Page::default()).unwrap();
    let instances =
        RuntimeStore::list_service_instances(store, services[0].service_id, Page::default())
            .unwrap();
    let endpoints =
        RuntimeStore::list_instance_endpoints(store, instances[0].instance_id, Page::default())
            .unwrap();
    assert_eq!(endpoints.len(), 1, "重复上报不该多出一个端点");
    // 端口一直开着：窗口起点不能被每份快照推后，否则 valid_from 就是「上次上报」。
    assert_eq!(endpoints[0].valid_from, first);
    assert!(endpoints[0].valid_to.is_none());
    // 而「最近一次看到」由实例的 last_seen_at 承担。
    assert_eq!(instances[0].last_seen_at, later);
}

#[test]
fn reopened_endpoint_starts_a_new_window() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let first = Utc::now();
    let closed_at = first + Duration::hours(1);
    let reopened_at = first + Duration::hours(2);

    let snapshot = |ingest_id: &str, at: DateTime<Utc>, endpoints: serde_json::Value| {
        envelope_at(
            tenant_id,
            ingest_id,
            at,
            json!({
                "hosts": [{
                    "host_name": "node-13",
                    "machine_id": "hostname:node-13",
                    "external_ref": "hostname:node-13"
                }],
                "processes": [{
                    "pid": 700,
                    "executable": "/usr/sbin/sshd",
                    "machine_id": "hostname:node-13",
                    "host_ref": "node-13"
                }],
                "service_endpoints": endpoints
            }),
        )
    };
    let open = json!([{
        "protocol": "tcp",
        "address": "0.0.0.0",
        "port": 22,
        "pid": 700,
        "host_ref": "node-13"
    }]);

    service
        .submit_and_materialize(snapshot("re-1", first, open.clone()))
        .unwrap();
    service
        .submit_and_materialize(snapshot("re-2", closed_at, json!([])))
        .unwrap();
    service
        .submit_and_materialize(snapshot("re-3", reopened_at, open))
        .unwrap();

    let store = service.store();
    let services = CatalogStore::list_services(store, tenant_id, Page::default()).unwrap();
    let instances =
        RuntimeStore::list_service_instances(store, services[0].service_id, Page::default())
            .unwrap();
    let endpoints =
        RuntimeStore::list_instance_endpoints(store, instances[0].instance_id, Page::default())
            .unwrap();
    assert_eq!(endpoints.len(), 1);
    // 重新打开是一段新窗口，起点必须重置 —— 拿 LEAST 会把上次的开窗时间当成这次的。
    assert_eq!(endpoints[0].valid_from, reopened_at);
}

// ── 服务聚合 ──────────────────────────────────────────

#[test]
fn two_ports_on_one_executable_share_service_and_instance() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    service
        .submit_and_materialize(envelope(
            tenant_id,
            "multi-port",
            json!({
                "hosts": [{
                    "host_name": "node-14",
                    "machine_id": "hostname:node-14",
                    "external_ref": "hostname:node-14"
                }],
                "processes": [{
                    "pid": 800,
                    "executable": "/usr/sbin/nginx",
                    "machine_id": "hostname:node-14",
                    "host_ref": "node-14"
                }],
                "service_endpoints": [
                    {"protocol": "tcp", "address": "0.0.0.0", "port": 80, "pid": 800, "host_ref": "node-14"},
                    {"protocol": "tcp", "address": "0.0.0.0", "port": 443, "pid": 800, "host_ref": "node-14"}
                ]
            }),
        ))
        .unwrap();

    let store = service.store();
    let services = CatalogStore::list_services(store, tenant_id, Page::default()).unwrap();
    assert_eq!(services.len(), 1, "同一个可执行名只能有一个服务");
    assert_eq!(services[0].name, "nginx");

    let instances =
        RuntimeStore::list_service_instances(store, services[0].service_id, Page::default())
            .unwrap();
    assert_eq!(instances.len(), 1, "一台主机上一个服务只该有一个实例");

    let endpoints =
        RuntimeStore::list_instance_endpoints(store, instances[0].instance_id, Page::default())
            .unwrap();
    let ports: Vec<i32> = endpoints.iter().map(|endpoint| endpoint.port).collect();
    assert_eq!(ports, vec![80, 443]);
}

#[test]
fn same_executable_on_two_hosts_shares_service_but_not_instance() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    service
        .submit_and_materialize(envelope(
            tenant_id,
            "cross-host",
            json!({
                "hosts": [
                    {"host_name": "node-15", "machine_id": "hostname:node-15", "external_ref": "hostname:node-15"},
                    {"host_name": "node-16", "machine_id": "hostname:node-16", "external_ref": "hostname:node-16"}
                ],
                "processes": [
                    {"pid": 900, "executable": "/usr/sbin/sshd", "machine_id": "hostname:node-15", "host_ref": "node-15"},
                    {"pid": 901, "executable": "/usr/sbin/sshd", "machine_id": "hostname:node-16", "host_ref": "node-16"}
                ],
                "service_endpoints": [
                    {"protocol": "tcp", "address": "0.0.0.0", "port": 22, "pid": 900, "host_ref": "node-15"},
                    {"protocol": "tcp", "address": "0.0.0.0", "port": 22, "pid": 901, "host_ref": "node-16"}
                ]
            }),
        ))
        .unwrap();

    let store = service.store();
    let services = CatalogStore::list_services(store, tenant_id, Page::default()).unwrap();
    // 「sshd 跑在 2 台机器上」是一个服务两个实例，不是一个叫 node-15:sshd 的服务。
    assert_eq!(services.len(), 1);
    let instances =
        RuntimeStore::list_service_instances(store, services[0].service_id, Page::default())
            .unwrap();
    assert_eq!(instances.len(), 2);
    for instance in &instances {
        let endpoints =
            RuntimeStore::list_instance_endpoints(store, instance.instance_id, Page::default())
                .unwrap();
        assert_eq!(endpoints.len(), 1, "每个实例各自只看到自己主机的端口");
    }
}

#[test]
fn restarted_process_takes_over_the_port_and_the_old_binding_is_closed() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let first = Utc::now();
    let second = first + Duration::minutes(10);

    let host = json!([{
        "host_name": "node-18",
        "machine_id": "hostname:node-18",
        "external_ref": "hostname:node-18"
    }]);
    let snapshot = |ingest_id: &str, at: DateTime<Utc>, identity: &str| {
        envelope_at(
            tenant_id,
            ingest_id,
            at,
            json!({
                "hosts": host,
                "processes": [{
                    "pid": 1100,
                    "executable": "/usr/sbin/nginx",
                    "machine_id": "hostname:node-18",
                    "host_ref": "node-18",
                    "identity": identity
                }],
                // 同一个端口：进程重启后由新进程接管。
                "service_endpoints": [{
                    "protocol": "tcp",
                    "address": "0.0.0.0",
                    "port": 80,
                    "pid": 1100,
                    "host_ref": "node-18",
                    "process_identity": identity
                }]
            }),
        )
    };

    service
        .submit_and_materialize(snapshot("takeover-1", first, "start:before"))
        .unwrap();
    service
        .submit_and_materialize(snapshot("takeover-2", second, "start:after"))
        .unwrap();

    let store = service.store();
    let services = CatalogStore::list_services(store, tenant_id, Page::default()).unwrap();
    assert_eq!(services.len(), 1, "重启后服务还是那个服务");
    let instances =
        RuntimeStore::list_service_instances(store, services[0].service_id, Page::default())
            .unwrap();
    assert_eq!(instances.len(), 1, "也不该多出一个实例");

    let bindings = RuntimeStore::list_runtime_bindings_for_instance(
        store,
        instances[0].instance_id,
        Page::default(),
    )
    .unwrap();
    assert_eq!(bindings.len(), 2, "两个进程各一条绑定");
    assert_eq!(
        bindings
            .iter()
            .filter(|binding| binding.validity.valid_to.is_none())
            .count(),
        1,
        "旧进程的绑定必须收尾，否则‘谁在跑’同时有两个答案"
    );

    let endpoints =
        RuntimeStore::list_instance_endpoints(store, instances[0].instance_id, Page::default())
            .unwrap();
    assert_eq!(endpoints.len(), 1);
    // 端口没断过，窗口起点保留第一次看到的时间。
    assert_eq!(endpoints[0].valid_from, first);
}

// ── 绑定窗口（runtime_binding_check） ────────────────────

#[test]
fn process_binding_window_start_is_stable_across_snapshots() {
    // 窗口起点若被每份快照推后，再用较早的端点观测时间收尾就会写出
    // `valid_to <= valid_from`，PG 的 `runtime_binding_check` 会拒掉整份快照。
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let first = Utc::now();
    let later = first + Duration::hours(2);

    let snapshot = |ingest_id: &str, at: DateTime<Utc>| {
        envelope_at(
            tenant_id,
            ingest_id,
            at,
            json!({
                "hosts": [{
                    "host_name": "node-22",
                    "machine_id": "hostname:node-22",
                    "external_ref": "hostname:node-22"
                }],
                "processes": [{
                    "pid": 4300,
                    "executable": "/usr/sbin/sshd",
                    "machine_id": "hostname:node-22",
                    "host_ref": "node-22"
                }],
                "service_endpoints": [{
                    "protocol": "tcp",
                    "address": "0.0.0.0",
                    "port": 22,
                    "pid": 4300,
                    "host_ref": "node-22"
                }]
            }),
        )
    };

    service
        .submit_and_materialize(snapshot("bind-window-1", first))
        .unwrap();
    service
        .submit_and_materialize(snapshot("bind-window-2", later))
        .unwrap();

    let store = service.store();
    let services = CatalogStore::list_services(store, tenant_id, Page::default()).unwrap();
    let instances =
        RuntimeStore::list_service_instances(store, services[0].service_id, Page::default())
            .unwrap();
    let bindings = RuntimeStore::list_runtime_bindings_for_instance(
        store,
        instances[0].instance_id,
        Page::default(),
    )
    .unwrap();
    assert_eq!(bindings.len(), 1, "同一个进程重复上报不该多出一条绑定");
    // 进程一直跑着：窗口起点不能被推后，否则下次收尾就会倒挂。
    assert_eq!(bindings[0].validity.valid_from, first);
    // 第二帧确实重写了这一行（否则上面的断言只是第一帧的残留）。
    assert_eq!(bindings[0].updated_at, later);
    assert!(bindings[0].validity.valid_to.is_none());
}

#[test]
fn older_evidence_does_not_supersede_the_current_binding() {
    // 乱序快照：后到的那帧带着更早的观测时间（时钟偏差 / 并发入库）。
    // 拿它收尾会写出 valid_to < valid_from，整帧被约束拒收；
    // 它也不够新，没有资格宣布「旧绑定到此为止」——那一帧先不动，
    // 等真正更新的证据到了再收尾。
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let earlier = Utc::now();
    let later = earlier + Duration::minutes(10);
    let newest = later + Duration::minutes(5);

    let snapshot = |ingest_id: &str, at: DateTime<Utc>, identity: &str| {
        envelope_at(
            tenant_id,
            ingest_id,
            at,
            json!({
                "hosts": [{
                    "host_name": "node-23",
                    "machine_id": "hostname:node-23",
                    "external_ref": "hostname:node-23"
                }],
                "processes": [{
                    "pid": 4400,
                    "executable": "/usr/sbin/nginx",
                    "machine_id": "hostname:node-23",
                    "host_ref": "node-23",
                    "identity": identity
                }],
                "service_endpoints": [{
                    "protocol": "tcp",
                    "address": "0.0.0.0",
                    "port": 80,
                    "pid": 4400,
                    "host_ref": "node-23",
                    "process_identity": identity,
                    "observed_at": at.to_rfc3339()
                }]
            }),
        )
    };

    let bindings = |service: &TopologyIngestService<InMemoryTopologyStore>| {
        let store = service.store();
        let services = CatalogStore::list_services(store, tenant_id, Page::default()).unwrap();
        let instances =
            RuntimeStore::list_service_instances(store, services[0].service_id, Page::default())
                .unwrap();
        RuntimeStore::list_runtime_bindings_for_instance(
            store,
            instances[0].instance_id,
            Page::default(),
        )
        .unwrap()
    };

    service
        .submit_and_materialize(snapshot("bind-skew-1", later, "start:before"))
        .unwrap();
    service
        .submit_and_materialize(snapshot("bind-skew-2", earlier, "start:after"))
        .unwrap();

    // 旧进程的绑定还没收尾，但没写出倒挂窗口（收尾时刻不能早于起点）。
    let skewed = bindings(&service);
    assert_eq!(skewed.len(), 2, "两个进程各一条绑定");
    for binding in &skewed {
        if let Some(valid_to) = binding.validity.valid_to {
            assert!(
                valid_to > binding.validity.valid_from,
                "任何情况下都不能写出 valid_to <= valid_from"
            );
        }
    }

    // 更新的证据到了：旧绑定正常收尾，新绑定仍是唯一活的那条。
    service
        .submit_and_materialize(snapshot("bind-skew-3", newest, "start:after"))
        .unwrap();
    let settled = bindings(&service);
    assert_eq!(
        settled
            .iter()
            .filter(|binding| binding.validity.valid_to.is_none())
            .count(),
        1,
        "谁在跑只能有一个答案"
    );
    assert_eq!(
        settled
            .iter()
            .filter(|binding| binding.validity.valid_to == Some(newest))
            .count(),
        1,
        "旧绑定在更新的证据到达时收尾"
    );
}

#[tokio::test]
async fn async_path_also_refuses_to_close_on_older_evidence() {
    // 生产走的是异步物化（`/internal/atlas` → `submit_and_materialize_async`），
    // 同步版覆盖不到 `close_previous_bindings_async` 的守卫。
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let earlier = Utc::now();
    let later = earlier + Duration::minutes(10);

    let snapshot = |ingest_id: &str, at: DateTime<Utc>, identity: &str| {
        envelope_at(
            tenant_id,
            ingest_id,
            at,
            json!({
                "hosts": [{
                    "host_name": "node-24",
                    "machine_id": "hostname:node-24",
                    "external_ref": "hostname:node-24"
                }],
                "processes": [{
                    "pid": 4500,
                    "executable": "/usr/sbin/nginx",
                    "machine_id": "hostname:node-24",
                    "host_ref": "node-24",
                    "identity": identity
                }],
                "service_endpoints": [{
                    "protocol": "tcp",
                    "address": "0.0.0.0",
                    "port": 80,
                    "pid": 4500,
                    "host_ref": "node-24",
                    "process_identity": identity,
                    "observed_at": at.to_rfc3339()
                }]
            }),
        )
    };

    service
        .submit_and_materialize_async(snapshot("async-skew-1", later, "start:before"))
        .await
        .unwrap();
    service
        .submit_and_materialize_async(snapshot("async-skew-2", earlier, "start:after"))
        .await
        .unwrap();

    let store = service.store();
    let services = CatalogStore::list_services(store, tenant_id, Page::default()).unwrap();
    let instances =
        RuntimeStore::list_service_instances(store, services[0].service_id, Page::default())
            .unwrap();
    let bindings = RuntimeStore::list_runtime_bindings_for_instance(
        store,
        instances[0].instance_id,
        Page::default(),
    )
    .unwrap();
    assert_eq!(bindings.len(), 2);
    for binding in &bindings {
        if let Some(valid_to) = binding.validity.valid_to {
            assert!(
                valid_to > binding.validity.valid_from,
                "异步路径同样不能写出 valid_to <= valid_from"
            );
        }
    }
    assert_eq!(
        bindings
            .iter()
            .filter(|binding| binding.validity.valid_to.is_none())
            .count(),
        2,
        "更旧的证据不构成接管，两个绑定都还在"
    );
}

#[test]
fn endpoint_with_a_future_start_is_not_closed_by_an_earlier_frame() {
    // 乱序处理：后处理的帧可能带着更早的接收时刻（并发 ingest）。
    // 这时「本帧没上报它」不构成关闭证据：硬封会写出 valid_to <= valid_from，
    // `instance_endpoint_check` 会拒掉整份快照。
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let earlier = Utc::now();
    let later = earlier + Duration::minutes(30);

    let live_endpoints = |service: &TopologyIngestService<InMemoryTopologyStore>| {
        let store = service.store();
        let services = CatalogStore::list_services(store, tenant_id, Page::default()).unwrap();
        let mut items = Vec::new();
        for service_row in services {
            let instances = RuntimeStore::list_service_instances(
                store,
                service_row.service_id,
                Page::default(),
            )
            .unwrap();
            for instance in instances {
                items.extend(
                    RuntimeStore::list_instance_endpoints(
                        store,
                        instance.instance_id,
                        Page::default(),
                    )
                    .unwrap(),
                );
            }
        }
        items
    };

    let snapshot = |ingest_id: &str, at: DateTime<Utc>, endpoints: serde_json::Value| {
        envelope_at(
            tenant_id,
            ingest_id,
            at,
            json!({
                "hosts": [{
                    "host_name": "node-25",
                    "machine_id": "hostname:node-25",
                    "external_ref": "hostname:node-25"
                }],
                "processes": [{
                    "pid": 4600,
                    "executable": "/usr/sbin/nginx",
                    "machine_id": "hostname:node-25",
                    "host_ref": "node-25",
                    "identity": "start:one",
                    "observed_at": at.to_rfc3339()
                }],
                "service_endpoints": endpoints
            }),
        )
    };

    let open = json!([{
        "protocol": "tcp",
        "address": "0.0.0.0",
        "port": 80,
        "pid": 4600,
        "host_ref": "node-25",
        "observed_at": later.to_rfc3339()
    }]);

    service
        .submit_and_materialize(snapshot("skew-1", later, open))
        .unwrap();
    assert_eq!(live_endpoints(&service).len(), 1);

    // 这一帧是先收到、后处理的：它的帧时间早于端点起点。
    service
        .submit_and_materialize(snapshot("skew-2", earlier, json!([])))
        .unwrap();
    assert_eq!(
        live_endpoints(&service).len(),
        1,
        "比端点起点更早的帧不能拿它收尾"
    );

    // 帧时间追上端点起点后，正常清扫（不是永远不封）。
    service
        .submit_and_materialize(snapshot("skew-3", later + Duration::minutes(1), json!([])))
        .unwrap();
    assert!(live_endpoints(&service).is_empty());
}

// ── pid 复用 ──────────────────────────────────────────

#[test]
fn endpoint_binds_the_live_process_when_a_pid_was_recycled() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let first = Utc::now();

    let host = json!([{
        "host_name": "node-17",
        "machine_id": "hostname:node-17",
        "external_ref": "hostname:node-17"
    }]);

    // 同 pid 两行（启动身份不同 = 不同进程），这在 pid 被复用时会真实出现。
    service
        .submit_and_materialize(envelope_at(
            tenant_id,
            "pid-1",
            first,
            json!({
                "hosts": host,
                "processes": [
                    {"pid": 1000, "executable": "/usr/bin/app", "machine_id": "hostname:node-17", "host_ref": "node-17", "identity": "start:old"},
                    {"pid": 1000, "executable": "/usr/bin/app", "machine_id": "hostname:node-17", "host_ref": "node-17", "identity": "start:live"}
                ]
            }),
        ))
        .unwrap();

    // 第二份快照里只剩 start:live —— start:old 被快照清扫标 stale。
    // 端点故意**不带** identity：这时只能靠「优先活着的」来选。
    service
        .submit_and_materialize(envelope_at(
            tenant_id,
            "pid-2",
            first + Duration::minutes(5),
            json!({
                "hosts": host,
                "processes": [
                    {"pid": 1000, "executable": "/usr/bin/app", "machine_id": "hostname:node-17", "host_ref": "node-17", "identity": "start:live"}
                ],
                "service_endpoints": [
                    {"protocol": "tcp", "address": "0.0.0.0", "port": 7000, "pid": 1000, "host_ref": "node-17"}
                ]
            }),
        ))
        .unwrap();

    let store = service.store();
    let hosts = CatalogStore::list_hosts(store, tenant_id, Page::default()).unwrap();
    let processes =
        RuntimeStore::list_process_runtime_states(store, hosts[0].host_id, Page::default())
            .unwrap();
    assert_eq!(processes.len(), 2, "两行都还在，只是其中一行 stale");

    let live = processes
        .iter()
        .find(|process| {
            process
                .external_ref
                .as_deref()
                .map(|reference| reference.ends_with("start:live"))
                .unwrap_or(false)
        })
        .expect("live process");
    let stale = processes
        .iter()
        .find(|process| {
            process
                .external_ref
                .as_deref()
                .map(|reference| reference.ends_with("start:old"))
                .unwrap_or(false)
        })
        .expect("stale process");
    assert!(stale.stale_at.is_some());

    let live_bindings = RuntimeStore::list_runtime_bindings_for_object(
        store,
        RuntimeObjectType::Process,
        live.process_id,
        Page::default(),
    )
    .unwrap();
    let stale_bindings = RuntimeStore::list_runtime_bindings_for_object(
        store,
        RuntimeObjectType::Process,
        stale.process_id,
        Page::default(),
    )
    .unwrap();
    assert_eq!(live_bindings.len(), 1, "端点要绑到活着的那个进程");
    assert!(stale_bindings.is_empty(), "不能绑到被复用的旧 pid 行上");
}

/// 端点行只带 `machine_id` 且两台克隆机共存时：宁可不入目录，也不能猜一台。
///
/// 帧内定位表只在帧带 `hosts[]` 时才有条目；只有 `service_endpoints` 的帧会走全局反查，
/// 那里必须要求唯一命中。
#[test]
fn an_endpoint_does_not_guess_when_the_machine_id_is_ambiguous() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    // 两台克隆机 + host-b 上的进程（端点要把实例挂到这个进程上）。
    service
        .submit_and_materialize(envelope(
            tenant_id,
            "ing-clones",
            json!({
                "hosts": [
                    {"host_name": "host-a", "machine_id": "clone-mid",
                     "cloud_instance_id": "ins-a", "external_ref": "clone-mid"},
                    {"host_name": "host-b", "machine_id": "clone-mid",
                     "cloud_instance_id": "ins-b", "external_ref": "clone-mid"}
                ],
                "processes": [{
                    "pid": 4100,
                    "executable": "/usr/bin/nginx",
                    "host_ref": "host-b",
                    "identity": "ps_lstart:Mon May 12 06:00:00 2026"
                }]
            }),
        ))
        .unwrap();

    let store = service.store();
    let hosts = CatalogStore::list_hosts(store, tenant_id, Page::default()).unwrap();
    let host_a = hosts
        .iter()
        .find(|host| host.host_name == "host-a")
        .unwrap();
    let host_b = hosts
        .iter()
        .find(|host| host.host_name == "host-b")
        .unwrap();

    let endpoint = json!({
        "protocol": "tcp",
        "address": "0.0.0.0",
        "port": 80,
        "pid": 4100,
        "machine_id": "clone-mid",
        "process_executable": "/usr/bin/nginx"
    });
    let (_record, summary) = service
        .submit_and_materialize(envelope(
            tenant_id,
            "ing-ambiguous-endpoint",
            json!({ "service_endpoints": [endpoint.clone()] }),
        ))
        .unwrap();
    assert_eq!(
        summary.service_endpoint_count, 0,
        "machine_id 撞车时不能猜主机"
    );
    assert_eq!(summary.unresolved_endpoint_count, 1);
    for host in [host_a, host_b] {
        let instances = RuntimeStore::list_instance_ids_for_host(store, host.host_id).unwrap();
        assert!(instances.is_empty(), "不能把端点挂到 {} 上", host.host_name);
    }

    // 正向对照：同一行带上主机名就能落地。
    let mut named = endpoint.clone();
    named["host_ref"] = json!("host-b");
    let (_record, summary) = service
        .submit_and_materialize(envelope(
            tenant_id,
            "ing-named-endpoint",
            json!({ "service_endpoints": [named] }),
        ))
        .unwrap();
    assert_eq!(summary.service_endpoint_count, 1);
    assert_eq!(
        RuntimeStore::list_instance_ids_for_host(store, host_b.host_id)
            .unwrap()
            .len(),
        1
    );
    assert!(
        RuntimeStore::list_instance_ids_for_host(store, host_a.host_id)
            .unwrap()
            .is_empty()
    );
}

/// k8s 容器里的监听端口：服务按「命名空间 + 工作负载」识别，而不是按可执行名
/// 记成 Platform；同一工作负载的多个副本（同一台机上）是两个实例，不是一个。
#[test]
fn k8s_container_endpoint_becomes_a_workload_service() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    service
        .submit_and_materialize(envelope(
            tenant_id,
            "ing-endpoint-k8s",
            json!({
                "hosts": [{
                    "host_name": "node-k8s",
                    "machine_id": "hostname:node-k8s",
                    "external_ref": "hostname:node-k8s"
                }],
                "processes": [
                    { "pid": 7000, "executable": "/usr/bin/java", "host_ref": "node-k8s" },
                    { "pid": 7001, "executable": "/usr/bin/java", "host_ref": "node-k8s" }
                ],
                "containers": [
                    {
                        "id": "c1aaaa",
                        "name": "gateway",
                        "runtime": "containerd",
                        "runtime_namespace": "k8s.io",
                        "image": "wist/gateway:1",
                        "host_ref": "node-k8s",
                        "k8s": {
                            "namespace": "prod",
                            "pod_uid": "pod-uid-1",
                            "pod_name": "wist-gateway-7d8f9c7b5-x2k9p",
                            "container_name": "gateway"
                        }
                    },
                    {
                        "id": "c2bbbb",
                        "name": "gateway",
                        "runtime": "containerd",
                        "runtime_namespace": "k8s.io",
                        "image": "wist/gateway:1",
                        "host_ref": "node-k8s",
                        "k8s": {
                            "namespace": "prod",
                            "pod_uid": "pod-uid-2",
                            "pod_name": "wist-gateway-7d8f9c7b5-q8w7e",
                            "container_name": "gateway"
                        }
                    }
                ],
                "service_endpoints": [
                    {
                        "protocol": "tcp", "address": "0.0.0.0", "port": 8080,
                        "pid": 7000, "host_ref": "node-k8s",
                        "container_id": "c1aaaa", "process_executable": "/usr/bin/java"
                    },
                    {
                        "protocol": "tcp", "address": "0.0.0.0", "port": 8081,
                        "pid": 7001, "host_ref": "node-k8s",
                        "container_id": "c2bbbb", "process_executable": "/usr/bin/java"
                    }
                ]
            }),
        ))
        .unwrap();

    let store = service.store();
    let services = CatalogStore::list_services(store, tenant_id, Page::default()).unwrap();
    assert_eq!(services.len(), 1, "{services:?}");
    let gateway = &services[0];
    assert_eq!(gateway.name, "wist-gateway");
    assert_eq!(
        gateway.external_ref.as_deref(),
        Some("k8s:prod:wist-gateway")
    );
    assert_eq!(gateway.namespace.as_deref(), Some("prod"));
    assert_eq!(gateway.service_type, atlas_domain::ServiceType::Application);
    assert_eq!(gateway.provider.as_deref(), Some("wist:k8s"));

    // 两个副本 = 两个实例（按 pod 区分），都挂在这台主机上。
    let instances =
        RuntimeStore::list_service_instances(store, gateway.service_id, Page::default()).unwrap();
    assert_eq!(instances.len(), 2);

    let hosts = CatalogStore::list_hosts(store, tenant_id, Page::default()).unwrap();
    let live = RuntimeStore::list_instance_ids_for_host(store, hosts[0].host_id).unwrap();
    assert_eq!(live.len(), 2);
    assert!(
        live.iter()
            .all(|id| instances.iter().any(|item| item.instance_id == *id))
    );
}

/// 同一台主机上的两个普通容器监听同一个端口：实例必须按容器分开，
/// 否则 stable uuid 会撞在一起，端点只剩一条。
#[test]
fn same_port_in_two_containers_yields_two_instances() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    service
        .submit_and_materialize(envelope(
            tenant_id,
            "ing-endpoint-two-containers",
            json!({
                "hosts": [{
                    "host_name": "node-docker",
                    "machine_id": "hostname:node-docker",
                    "external_ref": "hostname:node-docker"
                }],
                "processes": [
                    { "pid": 8000, "executable": "/usr/bin/nginx", "host_ref": "node-docker" },
                    { "pid": 8001, "executable": "/usr/bin/nginx", "host_ref": "node-docker" }
                ],
                "containers": [
                    {
                        "id": "d1aaaa", "name": "web-a", "runtime": "docker",
                        "image": "nginx:1.27", "host_ref": "node-docker"
                    },
                    {
                        "id": "d2bbbb", "name": "web-b", "runtime": "docker",
                        "image": "nginx:1.27", "host_ref": "node-docker"
                    }
                ],
                "service_endpoints": [
                    {
                        "protocol": "tcp", "address": "0.0.0.0", "port": 8080,
                        "pid": 8000, "host_ref": "node-docker",
                        "container_id": "d1aaaa", "process_executable": "/usr/bin/nginx"
                    },
                    {
                        "protocol": "tcp", "address": "0.0.0.0", "port": 8080,
                        "pid": 8001, "host_ref": "node-docker",
                        "container_id": "d2bbbb", "process_executable": "/usr/bin/nginx"
                    }
                ]
            }),
        ))
        .unwrap();

    let store = service.store();
    let services = CatalogStore::list_services(store, tenant_id, Page::default()).unwrap();
    assert_eq!(services.len(), 1);
    let instances =
        RuntimeStore::list_service_instances(store, services[0].service_id, Page::default())
            .unwrap();
    assert_eq!(instances.len(), 2, "{instances:?}");
    for instance in &instances {
        let endpoints =
            RuntimeStore::list_instance_endpoints(store, instance.instance_id, Page::default())
                .unwrap();
        assert_eq!(endpoints.len(), 1);
        assert_eq!(endpoints[0].port, 8080);
    }
}
