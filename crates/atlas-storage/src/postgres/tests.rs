use atlas_domain::{
    BusinessUnit, BusinessUnitOrigin, BusinessUnitState, CloudTag, ElasticIp, HostCloudAttributes,
    SecureAccessAddressClass, SecureAccessEvalMode, SecureAccessMember, SecureAccessMemberSource,
    SecureAccessMemberState, SecureAccessSystem, SecureAccessSystemState, SecureAccessTargetKind,
    SecureAccessUnit, SecureAccessUnitOrigin, SecureAccessUnitState, ValidityWindow,
};
use chrono::Utc;

use super::{sql, *};

#[test]
fn core_upserts_are_idempotent() {
    for statement in [
        sql::UPSERT_HOST,
        sql::UPSERT_NETWORK_DOMAIN,
        sql::UPSERT_NETWORK_SEGMENT,
        sql::UPSERT_HOST_NET_ASSOC,
        sql::UPSERT_SUBJECT,
        sql::UPSERT_RESPONSIBILITY_ASSIGNMENT,
        sql::UPSERT_INGEST_JOB,
    ] {
        assert!(
            statement.contains("ON CONFLICT"),
            "upsert statement must be idempotent: {statement}"
        );
    }
}

#[test]
fn process_upsert_carries_the_presence_columns() {
    // 写不进去：清扫标记永远看不见。读回不包含：复活永远清不掉标记。
    assert!(sql::UPSERT_PROCESS_RUNTIME_STATE.contains("stale_at"));
    assert!(sql::UPSERT_PROCESS_RUNTIME_STATE.contains("ingest_scope"));
    // 新参数只能**追加**在末尾 —— 已有位次被所有调用方按序号依赖。
    assert!(sql::UPSERT_PROCESS_RUNTIME_STATE.contains("$13"));
    assert!(sql::UPSERT_PROCESS_RUNTIME_STATE.contains("$14"));
    assert!(sql::UPSERT_PROCESS_RUNTIME_STATE.contains("$15"));
    assert!(sql::UPSERT_PROCESS_RUNTIME_STATE.contains("identity"));

    assert!(sql::LIST_PROCESS_RUNTIME_STATES.contains("stale_at"));
    assert!(sql::LIST_PROCESS_RUNTIME_STATES.contains("ingest_scope"));
    assert!(sql::LIST_PROCESS_RUNTIME_STATES.contains("identity"));
}

#[test]
fn process_extended_fact_upsert_lists_newest_and_decodes_fields() {
    let store = PostgresTopologyStore::new(MemoryPostgresExecutor::default());
    let tenant_id = TenantId(Uuid::new_v4());
    let host_id = Uuid::new_v4();
    let process_id = Uuid::new_v4();
    let earlier = Utc::now() - chrono::Duration::minutes(10);
    let later = Utc::now();

    let fact = |observed_at, ppid| atlas_domain::ProcessExtendedFact {
        process_id,
        tenant_id,
        host_id,
        pid: 231,
        identity: "ps_lstart:abc".to_string(),
        executable: "/usr/sbin/sshd".to_string(),
        ppid: Some(ppid),
        account: Some(atlas_domain::ProcessAccount {
            kind: "unix-uid".to_string(),
            id: "0".to_string(),
            name: Some("root".to_string()),
        }),
        start_time: Some(earlier),
        observed_at: atlas_domain::ObservedAt(observed_at),
        command_id: "cmd-1".to_string(),
        topic: "process".to_string(),
        source_name: "wist:agent-01".to_string(),
    };

    RuntimeStore::upsert_process_extended_fact(&store, &fact(later, 1)).unwrap();
    // 替身对齐 SQL 的 `WHERE EXCLUDED.observed_at >= ...`：旧事实不覆盖新事实。
    RuntimeStore::upsert_process_extended_fact(&store, &fact(earlier, 2)).unwrap();

    let stored =
        RuntimeStore::list_process_extended_facts_for_host(&store, host_id, Page::default())
            .unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].process_id, process_id);
    assert_eq!(stored[0].tenant_id, tenant_id);
    assert_eq!(stored[0].ppid, Some(1));
    assert_eq!(stored[0].command_id, "cmd-1");
    assert_eq!(stored[0].observed_at.0, later);
    assert_eq!(
        stored[0].account.as_ref().map(|a| a.kind.as_str()),
        Some("unix-uid")
    );
}

#[test]
fn process_extended_fact_optional_fields_decode_and_list_pages() {
    let store = PostgresTopologyStore::new(MemoryPostgresExecutor::default());
    let tenant_id = TenantId(Uuid::new_v4());
    let host_id = Uuid::new_v4();
    let now = Utc::now();
    let fact = |process_id| atlas_domain::ProcessExtendedFact {
        process_id,
        tenant_id,
        host_id,
        pid: 10,
        identity: "ps_lstart:minimal".to_string(),
        executable: "/usr/bin/minimal".to_string(),
        ppid: None,
        account: None,
        start_time: None,
        observed_at: atlas_domain::ObservedAt(now),
        command_id: "cmd-min".to_string(),
        topic: "process".to_string(),
        source_name: "wist:agent-01".to_string(),
    };
    let mut ids = vec![Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4()];
    for process_id in &ids {
        RuntimeStore::upsert_process_extended_fact(&store, &fact(*process_id)).unwrap();
    }
    ids.sort();

    let first = RuntimeStore::list_process_extended_facts_for_host(
        &store,
        host_id,
        Page {
            limit: 2,
            offset: 0,
        },
    )
    .unwrap();
    assert_eq!(first.len(), 2);
    assert_eq!(first[0].process_id, ids[0]);
    assert_eq!(first[1].process_id, ids[1]);
    assert_eq!(first[0].ppid, None);
    assert_eq!(first[0].account, None);
    assert_eq!(first[0].start_time, None);

    let second = RuntimeStore::list_process_extended_facts_for_host(
        &store,
        host_id,
        Page {
            limit: 2,
            offset: 2,
        },
    )
    .unwrap();
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].process_id, ids[2]);
}

#[test]
fn host_exposure_extended_fact_upserts_newest_and_decodes_json_columns() {
    let store = PostgresTopologyStore::new(MemoryPostgresExecutor::default());
    let tenant_id = TenantId(Uuid::new_v4());
    let host_id = Uuid::new_v4();
    let earlier = Utc::now() - chrono::Duration::minutes(10);
    let later = Utc::now();

    let fact = |observed_at, level: Option<u8>, threat: &str, port: u16| {
        atlas_domain::HostExposureExtendedFact {
            host_id,
            tenant_id,
            network_exposure_level: level,
            threat_level: threat.to_string(),
            listeners: vec![atlas_domain::ExposureListenerFact {
                proto: "tcp".to_string(),
                address: "0.0.0.0".to_string(),
                port,
                bind_scope: "all".to_string(),
                uid: Some(0),
                pids: vec![1234],
                process_names: vec!["nginx".to_string()],
            }],
            reachability: vec![atlas_domain::ExposureReachabilityFact {
                vantage_id: "internal-X4".to_string(),
                vantage_kind: Some("internal".to_string()),
                lighthouse_id: Some("internal-X4".to_string()),
                proto: "tcp".to_string(),
                family: "v4".to_string(),
                port,
                outcome: "reachable".to_string(),
                observed_source_ip: Some("192.168.97.1".to_string()),
                egress_attribution: Some("direct_interface".to_string()),
                binding_outcome: Some("verified".to_string()),
                binding_port: Some(18443),
                vantage_network: Some("10.168.0.0/24".to_string()),
                direction: Some("bidirectional".to_string()),
            }],
            reachability_directions: vec![atlas_domain::ExposureReachabilityDirectionFact {
                vantage_id: "internal-X4".to_string(),
                vantage_kind: Some("internal".to_string()),
                lighthouse_id: Some("internal-X4".to_string()),
                vantage_network: Some("10.168.0.0/24".to_string()),
                direction: "bidirectional".to_string(),
                observed_source_ip: Some("192.168.97.1".to_string()),
                binding_outcome: Some("verified".to_string()),
                binding_port: Some(18443),
                failure_class: None,
            }],
            external_reachability: vec![atlas_domain::ExposureExternalReachabilityFact {
                vantage_id: "internet-lh1".to_string(),
                vantage_kind: Some("internet".to_string()),
                lighthouse_id: Some("internet-lh1".to_string()),
                external_ip: "203.0.113.10".to_string(),
                family: "v4".to_string(),
                kind: "eip".to_string(),
                sharing: Some("dedicated".to_string()),
                proto: "tcp".to_string(),
                port,
                outcome: "reachable".to_string(),
                local_port: Some(port),
                terminated_at_host: "confirmed".to_string(),
                local_inbound: Some("syn_from_198.51.100.7:51234".to_string()),
                port_source: "scan_fresh".to_string(),
                scan_state: Some("scanned".to_string()),
                scan_expires_at: Some("2026-12-28T08:40:00Z".to_string()),
                observed_source_ip: Some("198.51.100.7".to_string()),
                inbound_match: Some("probe_marker".to_string()),
                marker_ttl: Some(195),
                marker_tos: Some(28),
                marker_hops: Some(6),
                dscp_cleared: Some(false),
                inbound_ambiguous: None,
                latency_ms: Some(3),
                started_at: Some("2026-12-28T07:44:59Z".to_string()),
                finished_at: Some("2026-12-28T07:45:00Z".to_string()),
                hit_ttl: Some(189),
                hit_tos: Some(28),
                source_ip: Some("198.51.100.7".to_string()),
                source_port: Some(51234),
            }],
            external_probes: vec![atlas_domain::ExposureExternalProbeFact {
                vantage_id: "internet-lh1".to_string(),
                vantage_kind: Some("internet".to_string()),
                lighthouse_id: Some("internet-lh1".to_string()),
                vantage_network: None,
                lighthouse_label: Some("light.example:2034".to_string()),
                observed_source_ip: Some("198.51.100.7".to_string()),
                probe_id: Some("prb_fixture".to_string()),
                mode: Some("existing_listener".to_string()),
                started_at: Some("2026-12-28T07:44:59Z".to_string()),
                finished_at: Some("2026-12-28T07:45:00Z".to_string()),
                coverage: atlas_domain::ExposureCoverageFact {
                    read: 1,
                    rejected: 0,
                    skipped: 0,
                },
            }],
            external_targets: vec![atlas_domain::ExposureExternalTargetFact {
                external_ip: "203.0.113.10".to_string(),
                family: "v4".to_string(),
                kind: "eip".to_string(),
                sharing: Some("dedicated".to_string()),
                port_source: "scan_fresh".to_string(),
                scan_state: Some("scanned".to_string()),
                scan_scanned_at: Some("2026-12-28T07:40:00Z".to_string()),
                scan_expires_at: Some("2026-12-28T08:40:00Z".to_string()),
                scan_open_ports_count: Some(1),
                scan_truncated: Some(false),
            }],
            external_claims: vec![atlas_domain::ExposureExternalClaimFact {
                verdict: "proof".to_string(),
                claim: "tcp/v4/203.0.113.10:443 经 NAT/转发终止在本机".to_string(),
                evidence: "入站 SYN 匹配探测信标".to_string(),
            }],
            observed_at: atlas_domain::ObservedAt(observed_at),
            command_id: "cmd-exposure-1".to_string(),
            topic: "exposure".to_string(),
            source_name: "wist:agent-01".to_string(),
        }
    };

    RuntimeStore::upsert_host_exposure_extended_fact(&store, &fact(later, Some(1), "medium", 443))
        .unwrap();
    // 替身对齐 SQL 的 `WHERE EXCLUDED.observed_at >= ...`：旧事实不覆盖新事实。
    RuntimeStore::upsert_host_exposure_extended_fact(&store, &fact(earlier, None, "unknown", 80))
        .unwrap();

    let stored = RuntimeStore::get_host_exposure_extended_fact(&store, host_id)
        .unwrap()
        .expect("stored exposure fact");
    assert_eq!(stored.tenant_id, tenant_id);
    assert_eq!(stored.network_exposure_level, Some(1));
    assert_eq!(stored.threat_level, "medium");
    assert_eq!(stored.observed_at.0, later);
    assert_eq!(stored.listeners.len(), 1);
    assert_eq!(stored.listeners[0].port, 443);
    assert_eq!(stored.listeners[0].uid, Some(0));
    assert_eq!(stored.reachability.len(), 1);
    assert_eq!(stored.reachability[0].binding_port, Some(18443));
    assert_eq!(
        stored.reachability[0].egress_attribution.as_deref(),
        Some("direct_interface")
    );
    assert_eq!(
        stored.reachability[0].vantage_network.as_deref(),
        Some("10.168.0.0/24")
    );
    assert_eq!(
        stored.reachability[0].direction.as_deref(),
        Some("bidirectional")
    );
    assert_eq!(stored.reachability_directions.len(), 1);
    assert_eq!(stored.reachability_directions[0].direction, "bidirectional");
    assert_eq!(stored.external_reachability.len(), 1);
    assert_eq!(stored.external_reachability[0].external_ip, "203.0.113.10");
    assert_eq!(
        stored.external_reachability[0].terminated_at_host,
        "confirmed"
    );
    assert_eq!(stored.external_reachability[0].local_port, Some(443));
    assert_eq!(stored.external_reachability[0].hit_ttl, Some(189));
    assert_eq!(stored.external_reachability[0].source_port, Some(51234));
    assert_eq!(stored.external_probes.len(), 1);
    assert_eq!(
        stored.external_probes[0].lighthouse_label.as_deref(),
        Some("light.example:2034")
    );
    assert_eq!(stored.external_probes[0].coverage.read, 1);
    assert_eq!(stored.external_targets.len(), 1);
    assert_eq!(stored.external_targets[0].scan_open_ports_count, Some(1));
    assert_eq!(stored.external_claims.len(), 1);
    assert_eq!(stored.external_claims[0].verdict, "proof");
    assert_eq!(stored.command_id, "cmd-exposure-1");
}

#[test]
fn legacy_exposure_fact_row_without_external_reachability_decodes_empty() {
    let host_id = Uuid::new_v4().to_string();
    let tenant_id = Uuid::new_v4().to_string();
    let row: Vec<String> = vec![
        host_id.clone(),
        tenant_id.clone(),
        "1".to_string(),
        "medium".to_string(),
        "[]".to_string(),
        "[]".to_string(),
        "2026-12-27T15:39:31Z".to_string(),
        "cmd-exposure-old".to_string(),
        "exposure".to_string(),
        "wist:agent-01".to_string(),
        "[]".to_string(),
    ];
    let fact = decode_host_exposure_extended_fact(&row).expect("legacy row decodes");
    assert_eq!(fact.host_id.to_string(), host_id);
    assert_eq!(fact.tenant_id.0.to_string(), tenant_id);
    assert!(fact.external_reachability.is_empty());
    assert!(fact.external_probes.is_empty());
    assert!(fact.external_targets.is_empty());
    assert!(fact.external_claims.is_empty());
    assert!(fact.reachability_directions.is_empty());
}

#[test]
fn legacy_exposure_fact_row_without_v4_columns_decodes_empty() {
    let host_id = Uuid::new_v4().to_string();
    let tenant_id = Uuid::new_v4().to_string();
    // 迁移 0038 之前的 12 列行：有 external_reachability，没有 v4 三列。
    let row: Vec<String> = vec![
        host_id,
        tenant_id,
        "1".to_string(),
        "medium".to_string(),
        "[]".to_string(),
        "[]".to_string(),
        "2026-12-28T15:39:31Z".to_string(),
        "cmd-exposure-v3".to_string(),
        "exposure".to_string(),
        "wist:agent-01".to_string(),
        "[]".to_string(),
        "[]".to_string(),
    ];
    let fact = decode_host_exposure_extended_fact(&row).expect("v3 row decodes");
    assert!(fact.external_reachability.is_empty());
    assert!(fact.external_probes.is_empty());
    assert!(fact.external_targets.is_empty());
    assert!(fact.external_claims.is_empty());
}

#[test]
fn host_exposure_extended_facts_list_filters_tenant_and_orders_by_observed_at() {
    let store = PostgresTopologyStore::new(MemoryPostgresExecutor::default());
    let tenant_a = TenantId(Uuid::new_v4());
    let tenant_b = TenantId(Uuid::new_v4());
    let base = Utc::now() - chrono::Duration::hours(3);
    let fact = |tenant_id: TenantId, observed_at: chrono::DateTime<Utc>| {
        atlas_domain::HostExposureExtendedFact {
            host_id: Uuid::new_v4(),
            tenant_id,
            network_exposure_level: None,
            threat_level: "unknown".to_string(),
            listeners: Vec::new(),
            reachability: Vec::new(),
            reachability_directions: Vec::new(),
            external_reachability: Vec::new(),
            external_probes: Vec::new(),
            external_targets: Vec::new(),
            external_claims: Vec::new(),
            observed_at: atlas_domain::ObservedAt(observed_at),
            command_id: "cmd-exposure".to_string(),
            topic: "exposure".to_string(),
            source_name: "wist:agent-01".to_string(),
        }
    };
    let older = fact(tenant_a, base);
    let newer = fact(tenant_a, base + chrono::Duration::minutes(10));
    let other_tenant = fact(tenant_b, base + chrono::Duration::minutes(20));
    for fact in [&older, &newer, &other_tenant] {
        RuntimeStore::upsert_host_exposure_extended_fact(&store, fact).unwrap();
    }

    let rows = RuntimeStore::list_host_exposure_extended_facts(
        &store,
        tenant_a,
        Page {
            limit: 10,
            offset: 0,
        },
    )
    .unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].host_id, newer.host_id, "按 observed_at 降序");
    assert_eq!(rows[1].host_id, older.host_id);
    assert!(rows.iter().all(|row| row.tenant_id == tenant_a));

    let page = RuntimeStore::list_host_exposure_extended_facts(
        &store,
        tenant_a,
        Page {
            limit: 1,
            offset: 1,
        },
    )
    .unwrap();
    assert_eq!(page.len(), 1);
    assert_eq!(page[0].host_id, older.host_id);

    let only_other = RuntimeStore::list_host_exposure_extended_facts(
        &store,
        tenant_b,
        Page {
            limit: 10,
            offset: 0,
        },
    )
    .unwrap();
    assert_eq!(only_other.len(), 1);
    assert_eq!(only_other[0].host_id, other_tenant.host_id);
}

#[test]
fn core_queries_include_pagination_where_expected() {
    for statement in [
        sql::LIST_HOSTS,
        sql::LIST_NETWORK_SEGMENTS,
        sql::LIST_HOST_NET_ASSOCS,
        sql::LIST_RESPONSIBILITY_ASSIGNMENTS_FOR_TARGET,
    ] {
        assert!(statement.contains("LIMIT"));
    }
}

#[test]
fn process_presence_columns_round_trip_and_revive() {
    let store = PostgresTopologyStore::new(MemoryPostgresExecutor::default());
    let tenant_id = TenantId(Uuid::new_v4());
    let now = Utc::now();
    let host_id = Uuid::new_v4();
    let host = HostInventory {
        host_id,
        tenant_id,
        environment_id: None,
        host_name: "node-presence".to_string(),
        machine_id: Some("machine-presence".to_string()),
        hardware_uuid: None,
        cloud_instance_id: None,
        cloud_account: None,
        os_name: None,
        os_type: None,
        os_version: None,
        arch: None,
        cloud: None,
        created_at: now,
        last_inventory_at: now,
        stale_at: None,
        miss_count: 0,
        ingest_scope: None,
    };
    CatalogStore::upsert_host(&store, &host).unwrap();

    let mut process = ProcessRuntimeState {
        process_id: Uuid::new_v4(),
        tenant_id,
        host_id,
        container_id: None,
        external_ref: Some("machine-presence:pid:1:a".to_string()),
        pid: 1,
        executable: "/sbin/init".to_string(),
        command_line: None,
        process_state: None,
        memory_rss_kib: None,
        started_at: now,
        observed_at: atlas_domain::ObservedAt(now),
        stale_at: Some(now),
        ingest_scope: Some("atlas.in.edge.v1:wist:agent-1:tenant:".to_string()),
        identity: Some("ps_lstart:presence".to_string()),
        ppid: None,
        account: None,
        start_time: None,
        extended_fact_observed_at: None,
        extended_fact_command_id: None,
    };
    RuntimeStore::upsert_process_runtime_state(&store, &process).unwrap();

    let stored = RuntimeStore::list_process_runtime_states(&store, host_id, Page::default())
        .unwrap()
        .pop()
        .expect("process row");
    assert_eq!(stored.stale_at, Some(now));
    assert_eq!(
        stored.ingest_scope.as_deref(),
        Some("atlas.in.edge.v1:wist:agent-1:tenant:")
    );
    assert_eq!(stored.identity.as_deref(), Some("ps_lstart:presence"));

    // 重新出现：同一 process_id + stale_at = None ⇒ 标记被清掉。
    process.stale_at = None;
    RuntimeStore::upsert_process_runtime_state(&store, &process).unwrap();
    let revived = RuntimeStore::list_process_runtime_states(&store, host_id, Page::default())
        .unwrap()
        .pop()
        .expect("process row");
    assert_eq!(revived.stale_at, None, "复活必须清掉 stale 标记");
}

#[test]
fn instance_endpoint_upsert_list_and_close() {
    let store = PostgresTopologyStore::new(MemoryPostgresExecutor::default());
    let tenant_id = TenantId(Uuid::new_v4());
    let instance_id = Uuid::new_v4();
    let valid_from = Utc::now();
    let endpoint = InstanceEndpoint {
        endpoint_id: Uuid::new_v4(),
        tenant_id,
        instance_id,
        address: "10.20.1.11".to_string(),
        port: 8080,
        protocol: "http".to_string(),
        source: "runtime_probe".to_string(),
        valid_from,
        valid_to: None,
        created_at: valid_from,
        updated_at: valid_from,
    };

    RuntimeStore::upsert_instance_endpoint(&store, &endpoint).unwrap();
    // 同一个 endpoint_id 再写一次是覆盖，不是新增。
    RuntimeStore::upsert_instance_endpoint(&store, &endpoint).unwrap();
    assert_eq!(
        RuntimeStore::list_instance_endpoints(&store, instance_id, Page::default()).unwrap(),
        vec![endpoint.clone()]
    );

    let closed_at = valid_from + chrono::Duration::seconds(60);
    RuntimeStore::close_instance_endpoint(&store, endpoint.endpoint_id, closed_at).unwrap();

    // 关闭后不再出现在「当前地址」里；历史行仍在库里（不删行）。
    assert!(
        RuntimeStore::list_instance_endpoints(&store, instance_id, Page::default())
            .unwrap()
            .is_empty(),
        "closed endpoint must not be listed as live"
    );
    RuntimeStore::close_instance_endpoint(&store, endpoint.endpoint_id, closed_at).unwrap();
}

#[test]
fn instance_endpoint_upsert_keeps_the_window_start_until_it_is_closed() {
    let store = PostgresTopologyStore::new(MemoryPostgresExecutor::default());
    let tenant_id = TenantId(Uuid::new_v4());
    let instance_id = Uuid::new_v4();
    let started = Utc::now();
    let endpoint = InstanceEndpoint {
        endpoint_id: Uuid::new_v4(),
        tenant_id,
        instance_id,
        address: "10.20.1.12".to_string(),
        port: 9090,
        protocol: "tcp".to_string(),
        source: "runtime_probe".to_string(),
        valid_from: started,
        valid_to: None,
        created_at: started,
        updated_at: started,
    };
    RuntimeStore::upsert_instance_endpoint(&store, &endpoint).unwrap();

    // 每份快照都会重写同一行。窗口还开着时，起点必须留在第一次看到的那一刻，
    // 否则 `valid_from` 就退化成「上次上报时间」，`last_seen_at` 才是那个语义。
    let later = endpoint.clone();
    let later = InstanceEndpoint {
        valid_from: started + chrono::Duration::hours(3),
        updated_at: started + chrono::Duration::hours(3),
        ..later
    };
    RuntimeStore::upsert_instance_endpoint(&store, &later).unwrap();
    let live = RuntimeStore::list_instance_endpoints(&store, instance_id, Page::default()).unwrap();
    assert_eq!(live[0].valid_from, started);
    assert_eq!(live[0].updated_at, started + chrono::Duration::hours(3));

    // 关掉再打开属于**新**一段窗口，起点要重新计。
    let closed_at = started + chrono::Duration::hours(4);
    RuntimeStore::close_instance_endpoint(&store, endpoint.endpoint_id, closed_at).unwrap();
    let reopened_at = started + chrono::Duration::hours(5);
    let reopened = InstanceEndpoint {
        valid_from: reopened_at,
        valid_to: None,
        updated_at: reopened_at,
        ..endpoint.clone()
    };
    RuntimeStore::upsert_instance_endpoint(&store, &reopened).unwrap();
    let live = RuntimeStore::list_instance_endpoints(&store, instance_id, Page::default()).unwrap();
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].valid_from, reopened_at);
}

/// 养一条「端点台账」的完整链路：主机 → 进程 → 服务 → 实例 → 绑定 → 端点。
///
/// `in_container` 控制是否额外挂一条容器绑定（`scope = container` 的判据）。
#[allow(clippy::too_many_arguments)]
fn seed_endpoint_ledger(
    store: &PostgresTopologyStore<MemoryPostgresExecutor>,
    tenant_id: TenantId,
    host_name: &str,
    service_name: &str,
    port: i32,
    in_container: bool,
    now: chrono::DateTime<Utc>,
) -> (Uuid, Option<atlas_domain::RuntimeBinding>) {
    let host_id = Uuid::new_v4();
    let host = HostInventory {
        host_id,
        tenant_id,
        environment_id: None,
        host_name: host_name.to_string(),
        machine_id: None,
        hardware_uuid: None,
        cloud_instance_id: None,
        cloud_account: None,
        os_name: None,
        os_type: None,
        os_version: None,
        arch: None,
        cloud: None,
        created_at: now,
        last_inventory_at: now,
        stale_at: None,
        miss_count: 0,
        ingest_scope: None,
    };
    CatalogStore::upsert_host(store, &host).unwrap();

    let process_id = Uuid::new_v4();
    RuntimeStore::upsert_process_runtime_state(
        store,
        &ProcessRuntimeState {
            process_id,
            tenant_id,
            host_id,
            container_id: None,
            external_ref: None,
            pid: 1000,
            executable: format!("/usr/sbin/{service_name}"),
            command_line: None,
            process_state: None,
            memory_rss_kib: None,
            started_at: now,
            observed_at: atlas_domain::ObservedAt(now),
            stale_at: None,
            ingest_scope: None,
            identity: None,
            ppid: None,
            account: None,
            start_time: None,
            extended_fact_observed_at: None,
            extended_fact_command_id: None,
        },
    )
    .unwrap();

    let service_id = Uuid::new_v4();
    CatalogStore::upsert_service(
        store,
        &ServiceEntity {
            service_id,
            tenant_id,
            business_id: None,
            system_id: None,
            subsystem_id: None,
            name: service_name.to_string(),
            namespace: None,
            service_type: atlas_domain::ServiceType::Platform,
            boundary: atlas_domain::ServiceBoundary::Internal,
            provider: None,
            external_ref: None,
            created_at: now,
            updated_at: now,
        },
    )
    .unwrap();

    let instance_id = Uuid::new_v4();
    RuntimeStore::upsert_service_instance(
        store,
        &ServiceInstance {
            instance_id,
            tenant_id,
            service_id,
            workload_id: None,
            started_at: now,
            ended_at: None,
            last_seen_at: now,
        },
    )
    .unwrap();

    let binding = |object_type, object_id| RuntimeBinding {
        binding_id: Uuid::new_v4(),
        instance_id,
        object_type,
        object_id,
        scope: atlas_domain::BindingScope::Observed,
        confidence: atlas_domain::Confidence::High,
        source: "runtime_probe".to_string(),
        validity: atlas_domain::ValidityWindow {
            valid_from: now,
            valid_to: None,
        },
        created_at: now,
        updated_at: now,
    };
    RuntimeStore::upsert_runtime_binding(
        store,
        &binding(atlas_domain::RuntimeObjectType::Process, process_id),
    )
    .unwrap();
    let container_binding = in_container.then(|| {
        let container_binding = binding(atlas_domain::RuntimeObjectType::Container, Uuid::new_v4());
        RuntimeStore::upsert_runtime_binding(store, &container_binding).unwrap();
        container_binding
    });

    RuntimeStore::upsert_instance_endpoint(
        store,
        &InstanceEndpoint {
            endpoint_id: Uuid::new_v4(),
            tenant_id,
            instance_id,
            address: "0.0.0.0".to_string(),
            port,
            protocol: "tcp".to_string(),
            source: "runtime_probe".to_string(),
            valid_from: now,
            valid_to: None,
            created_at: now,
            updated_at: now,
        },
    )
    .unwrap();

    (host_id, container_binding)
}

#[test]
fn endpoint_ledger_resolves_service_and_host_and_filters() {
    let store = PostgresTopologyStore::new(MemoryPostgresExecutor::default());
    let tenant_id = TenantId(Uuid::new_v4());
    let now = Utc::now();
    let web = seed_endpoint_ledger(&store, tenant_id, "web-01", "sshd", 22, false, now);
    let db = seed_endpoint_ledger(&store, tenant_id, "db-01", "mysqld", 3306, true, now);
    let (web_host, db_host) = (web.0, db.0);

    let all = RuntimeStore::list_endpoints(
        &store,
        tenant_id,
        &atlas_domain::EndpointFilter::default(),
        Page::default(),
    )
    .unwrap();
    assert_eq!(all.len(), 2, "{all:?}");
    // 服务名与主机都来自 JOIN，而不是调用方另查。
    let mysqld = all
        .iter()
        .find(|entry| entry.service_name == "mysqld")
        .expect("mysqld endpoint");
    assert_eq!(mysqld.host_id, Some(db_host));
    assert!(mysqld.in_container, "有容器绑定的实例 scope 是 container");
    let sshd = all
        .iter()
        .find(|entry| entry.service_name == "sshd")
        .expect("sshd endpoint");
    assert_eq!(sshd.host_id, Some(web_host));
    assert!(!sshd.in_container);

    let by_host = RuntimeStore::list_endpoints(
        &store,
        tenant_id,
        &atlas_domain::EndpointFilter {
            host_id: Some(web_host),
            ..Default::default()
        },
        Page::default(),
    )
    .unwrap();
    assert_eq!(by_host.len(), 1);
    assert_eq!(by_host[0].endpoint.port, 22);

    let by_service = RuntimeStore::list_endpoints(
        &store,
        tenant_id,
        &atlas_domain::EndpointFilter {
            service_id: Some(mysqld.service_id),
            ..Default::default()
        },
        Page::default(),
    )
    .unwrap();
    assert_eq!(by_service.len(), 1, "服务维度也必须能拿到主机");
    assert_eq!(by_service[0].host_id, Some(db_host));

    let by_port = RuntimeStore::list_endpoints(
        &store,
        tenant_id,
        &atlas_domain::EndpointFilter {
            port: Some(3306),
            ..Default::default()
        },
        Page::default(),
    )
    .unwrap();
    assert_eq!(by_port.len(), 1);

    let by_protocol = RuntimeStore::list_endpoints(
        &store,
        tenant_id,
        &atlas_domain::EndpointFilter {
            protocol: Some("udp".to_string()),
            ..Default::default()
        },
        Page::default(),
    )
    .unwrap();
    assert!(by_protocol.is_empty());

    // 容器绑定封口后 scope 必须回到 host：绑定行不删，但它已经不是当前归属。
    let mut closed = db.1.expect("container binding");
    closed.validity.valid_to = Some(now + chrono::Duration::minutes(1));
    RuntimeStore::upsert_runtime_binding(&store, &closed).unwrap();
    let after_close = RuntimeStore::list_endpoints(
        &store,
        tenant_id,
        &atlas_domain::EndpointFilter {
            service_id: Some(mysqld.service_id),
            ..Default::default()
        },
        Page::default(),
    )
    .unwrap();
    assert_eq!(after_close.len(), 1);
    assert!(
        !after_close[0].in_container,
        "已封口的容器绑定不算 container"
    );
    assert_eq!(after_close[0].host_id, Some(db_host), "进程绑定还开着");

    // 别的租户看不到这两行。
    let other_tenant = RuntimeStore::list_endpoints(
        &store,
        TenantId(Uuid::new_v4()),
        &atlas_domain::EndpointFilter::default(),
        Page::default(),
    )
    .unwrap();
    assert!(other_tenant.is_empty());
}

#[test]
fn runtime_binding_upsert_keeps_the_window_start_until_it_is_closed() {
    let store = PostgresTopologyStore::new(MemoryPostgresExecutor::default());
    let instance_id = Uuid::new_v4();
    let process_id = Uuid::new_v4();
    let binding_id = Uuid::new_v4();
    let first = Utc::now();

    let binding = |valid_from, valid_to| RuntimeBinding {
        binding_id,
        instance_id,
        object_type: RuntimeObjectType::Process,
        object_id: process_id,
        scope: atlas_domain::BindingScope::Observed,
        confidence: atlas_domain::Confidence::High,
        source: "runtime_probe".to_string(),
        validity: atlas_domain::ValidityWindow {
            valid_from,
            valid_to,
        },
        created_at: first,
        updated_at: valid_from,
    };

    RuntimeStore::upsert_runtime_binding(&store, &binding(first, None)).unwrap();

    // 每份快照都重写同一行。窗口还开着时起点必须留在第一次看到的那一刻；
    // 推后之后再用较早的观测时间收尾，就写出 `valid_to <= valid_from`，
    // `runtime_binding_check` 会拒掉整份快照。
    let refreshed = first + chrono::Duration::hours(3);
    RuntimeStore::upsert_runtime_binding(&store, &binding(refreshed, None)).unwrap();
    let live = RuntimeStore::get_runtime_binding(&store, binding_id)
        .unwrap()
        .expect("binding row");
    assert_eq!(live.validity.valid_from, first);
    assert!(live.validity.valid_to.is_none());

    // 正常收尾：起点不变，起点之后的时刻原样写到 `valid_to`。
    let closed_at = first + chrono::Duration::hours(4);
    RuntimeStore::upsert_runtime_binding(&store, &binding(first, Some(closed_at))).unwrap();
    let closed = RuntimeStore::get_runtime_binding(&store, binding_id)
        .unwrap()
        .expect("binding row");
    assert_eq!(closed.validity.valid_from, first);
    assert_eq!(closed.validity.valid_to, Some(closed_at));

    // 迟到的旧证据（观测时刻落在已收尾窗口内）不能把窗口重新打开，
    // 也不能让起点往后跑（否则那段历史就少了一截）。
    let replayed = first + chrono::Duration::hours(2);
    RuntimeStore::upsert_runtime_binding(&store, &binding(replayed, None)).unwrap();
    let kept = RuntimeStore::get_runtime_binding(&store, binding_id)
        .unwrap()
        .expect("binding row");
    assert_eq!(kept.validity.valid_to, Some(closed_at));
    assert_eq!(kept.validity.valid_from, first);

    // 真正的新一轮（不早于旧终点）才算重新绑定：起点重新计。
    let reopened_at = closed_at + chrono::Duration::hours(1);
    RuntimeStore::upsert_runtime_binding(&store, &binding(reopened_at, None)).unwrap();
    let reopened = RuntimeStore::get_runtime_binding(&store, binding_id)
        .unwrap()
        .expect("binding row");
    assert_eq!(reopened.validity.valid_from, reopened_at);
    assert!(reopened.validity.valid_to.is_none());
}

#[test]
fn runtime_binding_upsert_does_not_push_the_window_start_forward() {
    // 起点每份快照都推后 + 用较早的端点观测时间收尾 = 整份快照被 23514 拒收。
    assert!(
        sql::UPSERT_RUNTIME_BINDING.contains("LEAST(runtime_binding.valid_from"),
        "开放窗口必须保留最早起点"
    );
    assert!(
        !sql::UPSERT_RUNTIME_BINDING.contains("valid_from = EXCLUDED.valid_from"),
        "无条件跟随写入值会把起点推后"
    );
    assert!(
        sql::UPSERT_RUNTIME_BINDING.contains("AND EXCLUDED.valid_from < runtime_binding.valid_to"),
        "迟到的旧证据不能把已收尾窗口重新打开"
    );
}

#[test]
fn last_seen_updates_never_move_backwards() {
    // 乱序快照 / 补发历史时，旧的 `observed_at` 不能把「最后一次看到」拨回去。
    for (statement, table) in [
        (sql::UPSERT_HOST, "host_inventory"),
        (sql::UPSERT_ELASTIC_IP, "elastic_ip"),
        (sql::UPSERT_PROCESS_RUNTIME_STATE, "process_runtime_state"),
        (sql::UPSERT_CONTAINER_RUNTIME, "container_runtime"),
        (sql::UPSERT_SERVICE_INSTANCE, "service_instance"),
    ] {
        assert!(
            statement.contains(&format!("GREATEST({table}.")),
            "{table} 的最后看到时间必须用 GREATEST 收口"
        );
    }
    assert!(sql::UPSERT_SOFTWARE_INSTANCE.contains("GREATEST(software_instance."));
}

#[test]
fn list_instance_ids_for_host_skips_stale_processes_and_dedups() {
    let store = PostgresTopologyStore::new(MemoryPostgresExecutor::default());
    let tenant_id = TenantId(Uuid::new_v4());
    let host_id = Uuid::new_v4();
    let now = Utc::now();

    let process = |stale_at: Option<chrono::DateTime<Utc>>| ProcessRuntimeState {
        process_id: Uuid::new_v4(),
        tenant_id,
        host_id,
        container_id: None,
        external_ref: None,
        pid: 1,
        executable: "/usr/sbin/sshd".to_string(),
        command_line: None,
        process_state: None,
        memory_rss_kib: None,
        started_at: now,
        observed_at: atlas_domain::ObservedAt(now),
        stale_at,
        ingest_scope: None,
        identity: None,
        ppid: None,
        account: None,
        start_time: None,
        extended_fact_observed_at: None,
        extended_fact_command_id: None,
    };
    let live = process(None);
    let stale = process(Some(now));

    let binding =
        |instance_id: Uuid, object_type: RuntimeObjectType, object_id: Uuid| RuntimeBinding {
            binding_id: Uuid::new_v4(),
            instance_id,
            object_type,
            object_id,
            scope: atlas_domain::BindingScope::Observed,
            confidence: atlas_domain::Confidence::Medium,
            source: "edge".to_string(),
            validity: atlas_domain::ValidityWindow {
                valid_from: now,
                valid_to: None,
            },
            created_at: now,
            updated_at: now,
        };

    let live_instance_id = Uuid::new_v4();
    let stale_instance_id = Uuid::new_v4();
    let container_instance_id = Uuid::new_v4();

    RuntimeStore::upsert_process_runtime_state(&store, &live).unwrap();
    RuntimeStore::upsert_process_runtime_state(&store, &stale).unwrap();
    // 同一实例两个 binding：结果必须去重。
    RuntimeStore::upsert_runtime_binding(
        &store,
        &binding(
            live_instance_id,
            RuntimeObjectType::Process,
            live.process_id,
        ),
    )
    .unwrap();
    RuntimeStore::upsert_runtime_binding(
        &store,
        &binding(
            live_instance_id,
            RuntimeObjectType::Process,
            live.process_id,
        ),
    )
    .unwrap();
    // 进程已 stale：它的实例不算活着。
    RuntimeStore::upsert_runtime_binding(
        &store,
        &binding(
            stale_instance_id,
            RuntimeObjectType::Process,
            stale.process_id,
        ),
    )
    .unwrap();
    // 只认 Process 绑定，容器绑定不参与。
    RuntimeStore::upsert_runtime_binding(
        &store,
        &binding(
            container_instance_id,
            RuntimeObjectType::Container,
            live.process_id,
        ),
    )
    .unwrap();

    assert_eq!(
        RuntimeStore::list_instance_ids_for_host(&store, host_id).unwrap(),
        vec![live_instance_id]
    );
    assert!(
        RuntimeStore::list_instance_ids_for_host(&store, Uuid::new_v4())
            .unwrap()
            .is_empty()
    );
}

#[test]
fn list_host_process_counts_only_counts_live_processes() {
    let store = PostgresTopologyStore::new(MemoryPostgresExecutor::default());
    let tenant_id = TenantId(Uuid::new_v4());
    let now = Utc::now();
    let busy_host = Uuid::new_v4();
    let quiet_host = Uuid::new_v4();
    let retired_host = Uuid::new_v4();
    let empty_host = Uuid::new_v4();

    let process = |host_id: Uuid, stale_at: Option<chrono::DateTime<Utc>>| ProcessRuntimeState {
        process_id: Uuid::new_v4(),
        tenant_id,
        host_id,
        container_id: None,
        external_ref: None,
        pid: 1,
        executable: "/usr/sbin/sshd".to_string(),
        command_line: None,
        process_state: None,
        memory_rss_kib: None,
        started_at: now,
        observed_at: atlas_domain::ObservedAt(now),
        stale_at,
        ingest_scope: None,
        identity: None,
        ppid: None,
        account: None,
        start_time: None,
        extended_fact_observed_at: None,
        extended_fact_command_id: None,
    };

    for stale_at in [None, None, Some(now)] {
        RuntimeStore::upsert_process_runtime_state(&store, &process(busy_host, stale_at)).unwrap();
    }
    RuntimeStore::upsert_process_runtime_state(&store, &process(quiet_host, None)).unwrap();
    // 进程已全部退役的主机不该出现。
    RuntimeStore::upsert_process_runtime_state(&store, &process(retired_host, Some(now))).unwrap();

    let mut expected = vec![(busy_host, 2), (quiet_host, 1)];
    expected.sort();
    let counts = RuntimeStore::list_host_process_counts(&store, Page::default()).unwrap();
    assert_eq!(counts, expected);
    // 从未见过进程的主机也不该出现。
    assert!(!counts.iter().any(|(host_id, _)| *host_id == empty_host));

    // 分页跟在 ORDER BY host_id 之后，与 SQL 的 LIMIT/OFFSET 对齐。
    assert_eq!(
        RuntimeStore::list_host_process_counts(
            &store,
            Page {
                limit: 1,
                offset: 1
            }
        )
        .unwrap(),
        vec![expected[1]]
    );
}

#[test]
fn postgres_store_runs_migrations_and_records_exec_calls() {
    let executor = RecordingExecutor::default();
    let store = PostgresTopologyStore::new(executor.clone());

    store.run_migrations().unwrap();

    let calls = executor.calls();
    assert!(!calls.is_empty());
    assert!(
        calls[0]
            .0
            .contains("CREATE TABLE IF NOT EXISTS schema_migrations")
    );
}

#[test]
fn postgres_store_uses_ingest_job_upsert_sql() {
    let executor = RecordingExecutor::default();
    let store = PostgresTopologyStore::new(executor.clone());

    store
        .record_ingest_job(IngestJobEntry {
            ingest_id: "ing-1".to_string(),
            tenant_id: TenantId(Uuid::new_v4()),
            source_name: "demo".to_string(),
            source_kind: "batch_import".to_string(),
            received_at: Utc::now(),
            status: "accepted".to_string(),
            payload_ref: None,
            error: None,
        })
        .unwrap();

    let calls = executor.calls();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].0.contains("INSERT INTO ingest_job"));
}

#[test]
fn memory_postgres_executor_round_trips_minimal_p0_records() {
    let executor = MemoryPostgresExecutor::default();
    let store = PostgresTopologyStore::new(executor);
    let tenant_id = TenantId(Uuid::new_v4());
    let now = Utc::now();
    let host = HostInventory {
        host_id: Uuid::new_v4(),
        tenant_id,
        environment_id: None,
        host_name: "node-01".to_string(),
        machine_id: Some("machine-01".to_string()),
        hardware_uuid: None,
        cloud_instance_id: None,
        cloud_account: None,
        os_name: Some("linux".to_string()),
        os_type: None,
        os_version: Some("6.8".to_string()),
        arch: Some("x86_64".to_string()),
        cloud: None,
        created_at: now,
        last_inventory_at: now,
        stale_at: None,
        miss_count: 0,
        ingest_scope: None,
    };
    let service = ServiceEntity {
        service_id: Uuid::new_v4(),
        tenant_id,
        business_id: None,
        system_id: None,
        subsystem_id: None,
        name: "sshd".to_string(),
        namespace: None,
        service_type: atlas_domain::ServiceType::Platform,
        boundary: atlas_domain::ServiceBoundary::Internal,
        provider: None,
        external_ref: Some("svc:sshd".to_string()),
        created_at: now,
        updated_at: now,
    };
    let domain = NetworkDomain {
        network_domain_id: Uuid::new_v4(),
        tenant_id,
        environment_id: None,
        external_ref: None,
        name: "default".to_string(),
        kind: atlas_domain::NetworkDomainKind::Unknown,
        cidr: None,
        region: None,
        region_name: None,
        tags: None,
        description: None,
        cloud_account: None,
        stale_at: None,
        miss_count: 0,
        ingest_scope: None,
        created_at: now,
        updated_at: now,
    };
    let segment = NetworkSegment {
        network_segment_id: Uuid::new_v4(),
        tenant_id,
        network_domain_id: Some(domain.network_domain_id),
        environment_id: None,
        external_ref: None,
        name: "10.0.0.0/24".to_string(),
        cidr: Some("10.0.0.0/24".to_string()),
        gateway_ip: Some("10.0.0.1".to_string()),
        address_family: atlas_domain::AddressFamily::Ipv4,
        region: None,
        region_name: None,
        zone: None,
        route_table_id: None,
        network_acl_id: None,
        tags: None,
        cloud_account: None,
        stale_at: None,
        miss_count: 0,
        ingest_scope: None,
        created_at: now,
        updated_at: now,
    };
    let subject = Subject {
        subject_id: Uuid::new_v4(),
        tenant_id,
        subject_type: atlas_domain::SubjectType::User,
        display_name: "alice".to_string(),
        external_ref: None,
        email: Some("alice@example.com".to_string()),
        is_active: true,
        created_at: now,
        updated_at: now,
    };
    let assignment = ResponsibilityAssignment {
        assignment_id: Uuid::new_v4(),
        tenant_id,
        subject_id: subject.subject_id,
        target_kind: ObjectKind::Host,
        target_id: host.host_id,
        role: atlas_domain::ResponsibilityRole::Owner,
        source: "batch_import".to_string(),
        validity: atlas_domain::ValidityWindow {
            valid_from: now,
            valid_to: None,
        },
        created_at: now,
        updated_at: now,
    };
    let host_runtime = HostRuntimeState {
        host_id: host.host_id,
        observed_at: atlas_domain::ObservedAt(now),
        boot_id: Some("boot-1".to_string()),
        uptime_seconds: Some(42),
        loadavg_1m: Some(0.25),
        loadavg_5m: None,
        loadavg_15m: None,
        cpu_usage_pct: None,
        memory_used_bytes: Some(1024),
        memory_available_bytes: Some(2048),
        process_count: Some(3),
        container_count: Some(0),
        agent_health: atlas_domain::AgentHealth::Healthy,
    };
    let process = ProcessRuntimeState {
        process_id: Uuid::new_v4(),
        tenant_id,
        host_id: host.host_id,
        container_id: None,
        external_ref: Some("hostname:node-01:pid:123:start:abc".to_string()),
        pid: 123,
        executable: "/usr/sbin/sshd".to_string(),
        command_line: Some("/usr/sbin/sshd -D".to_string()),
        process_state: Some("S".to_string()),
        memory_rss_kib: Some(7456),
        started_at: now,
        observed_at: atlas_domain::ObservedAt(now),
        stale_at: None,
        ingest_scope: Some("atlas.in.edge.v1:wist:agent-1:tenant:env".to_string()),
        identity: None,
        ppid: None,
        account: None,
        start_time: None,
        extended_fact_observed_at: None,
        extended_fact_command_id: None,
    };
    let instance = ServiceInstance {
        instance_id: Uuid::new_v4(),
        tenant_id,
        service_id: Uuid::new_v4(),
        workload_id: None,
        started_at: now,
        ended_at: None,
        last_seen_at: now,
    };
    let binding = RuntimeBinding {
        binding_id: Uuid::new_v4(),
        instance_id: instance.instance_id,
        object_type: RuntimeObjectType::Process,
        object_id: process.process_id,
        scope: atlas_domain::BindingScope::Observed,
        confidence: atlas_domain::Confidence::Medium,
        source: "edge".to_string(),
        validity: atlas_domain::ValidityWindow {
            valid_from: now,
            valid_to: None,
        },
        created_at: now,
        updated_at: now,
    };

    CatalogStore::upsert_host(&store, &host).unwrap();
    CatalogStore::upsert_service(&store, &service).unwrap();
    CatalogStore::upsert_network_domain(&store, &domain).unwrap();
    CatalogStore::upsert_network_segment(&store, &segment).unwrap();
    RuntimeStore::insert_host_runtime_state(&store, &host_runtime).unwrap();
    RuntimeStore::upsert_process_runtime_state(&store, &process).unwrap();
    RuntimeStore::upsert_service_instance(&store, &instance).unwrap();
    RuntimeStore::upsert_runtime_binding(&store, &binding).unwrap();
    CatalogStore::upsert_subject(&store, &subject).unwrap();
    GovernanceStore::upsert_responsibility_assignment(&store, &assignment).unwrap();
    IngestStore::record_ingest_job(
        &store,
        IngestJobEntry {
            ingest_id: "ing-1".to_string(),
            tenant_id,
            source_name: "demo".to_string(),
            source_kind: "batch_import".to_string(),
            received_at: now,
            status: "accepted".to_string(),
            payload_ref: None,
            error: None,
        },
    )
    .unwrap();

    assert!(
        CatalogStore::get_host(&store, host.host_id)
            .unwrap()
            .is_some()
    );
    assert_eq!(
        CatalogStore::list_hosts(&store, tenant_id, Page::default())
            .unwrap()
            .len(),
        1
    );
    assert!(
        CatalogStore::get_service(&store, service.service_id)
            .unwrap()
            .is_some()
    );
    assert_eq!(
        CatalogStore::list_services(&store, tenant_id, Page::default())
            .unwrap()
            .len(),
        1
    );
    assert!(
        CatalogStore::get_network_domain(&store, domain.network_domain_id)
            .unwrap()
            .is_some()
    );
    assert!(
        CatalogStore::get_network_segment(&store, segment.network_segment_id)
            .unwrap()
            .is_some()
    );
    assert_eq!(
        RuntimeStore::list_host_runtime_states(&store, host.host_id, Page::default())
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        RuntimeStore::list_process_runtime_states(&store, host.host_id, Page::default())
            .unwrap()
            .len(),
        1
    );
    assert!(
        RuntimeStore::get_service_instance(&store, instance.instance_id)
            .unwrap()
            .is_some()
    );
    assert!(
        RuntimeStore::get_runtime_binding(&store, binding.binding_id)
            .unwrap()
            .is_some()
    );
    assert!(
        CatalogStore::get_subject(&store, subject.subject_id)
            .unwrap()
            .is_some()
    );
    assert_eq!(
        GovernanceStore::list_responsibility_assignments_for_target(
            &store,
            ObjectKind::Host,
            host.host_id,
            Page::default(),
        )
        .unwrap()
        .len(),
        1
    );
    assert!(
        IngestStore::get_ingest_job(&store, "ing-1")
            .unwrap()
            .is_some()
    );
}

mod software {
    use atlas_domain::{
        AnchorKind, ClaimedSource, FingerprintStatus, SoftwareArtifact, SoftwareFingerprint,
        SoftwareInstance, SoftwareInstanceObservation, SoftwareReason, SoftwareRole,
    };
    use chrono::{Duration, Utc};

    use crate::{Page, SoftwareStore};

    use super::*;

    fn sample_instance(
        host_id: Uuid,
        tenant_id: TenantId,
        now: chrono::DateTime<Utc>,
    ) -> SoftwareInstance {
        SoftwareInstance {
            instance_id: Uuid::new_v4(),
            tenant_id,
            host_id,
            anchor_kind: AnchorKind::SystemdUnit,
            anchor_value: "nginx.service".to_string(),
            current_artifact_id: Some("sha256:aaaa".to_string()),
            identity_missing_reason: None,
            claimed_package_name: Some("nginx".to_string()),
            claimed_product_id: None,
            claimed_version: Some("1.27.5-r1".to_string()),
            claimed_source: Some(ClaimedSource::PathPackage),
            role: vec![SoftwareRole::Middleware, SoftwareRole::ExposedService],
            reason: vec![SoftwareReason::Listener],
            listeners: Vec::new(),
            status: FingerprintStatus::Observed,
            first_seen_at: now,
            last_seen_at: now,
            stale_at: None,
        }
    }

    /// 一条真回归：**UPSERT 的参数顺序必须与 SELECT 的列顺序一致**。
    ///
    /// 内存替身按参数向量存行、按列下标解码，所以顺序一错这里立刻炸；
    /// 而真 PG 会默默把值写到错的列上。
    #[test]
    fn software_rows_round_trip_through_the_sql_shape() {
        let store = PostgresTopologyStore::new(MemoryPostgresExecutor::default());
        let tenant_id = TenantId(Uuid::new_v4());
        let host_id = Uuid::new_v4();
        let now = Utc::now();

        let instance = sample_instance(host_id, tenant_id, now);
        SoftwareStore::upsert_instance(&store, &instance).unwrap();

        let loaded = SoftwareStore::get_instance(&store, instance.instance_id)
            .unwrap()
            .expect("按 id 取回");
        assert_eq!(loaded.anchor_kind, AnchorKind::SystemdUnit);
        assert_eq!(loaded.anchor_value, "nginx.service");
        assert_eq!(loaded.claimed_package_name.as_deref(), Some("nginx"));
        assert_eq!(loaded.claimed_version.as_deref(), Some("1.27.5-r1"));
        assert_eq!(loaded.claimed_source, Some(ClaimedSource::PathPackage));
        assert_eq!(loaded.status, FingerprintStatus::Observed);
        // 闭集列表往返：这两个列存的是 JSON 数组。
        assert_eq!(
            loaded.role,
            vec![SoftwareRole::Middleware, SoftwareRole::ExposedService]
        );
        assert_eq!(loaded.reason, vec![SoftwareReason::Listener]);
        assert!(loaded.stale_at.is_none());
    }

    #[test]
    fn retiring_through_sql_only_touches_this_host() {
        let store = PostgresTopologyStore::new(MemoryPostgresExecutor::default());
        let tenant_id = TenantId(Uuid::new_v4());
        let now = Utc::now();
        let host_a = Uuid::new_v4();
        let host_b = Uuid::new_v4();

        SoftwareStore::upsert_instance(&store, &sample_instance(host_a, tenant_id, now)).unwrap();
        SoftwareStore::upsert_instance(&store, &sample_instance(host_b, tenant_id, now)).unwrap();

        // 本轮 host_a 什么都没看到。
        let retired = SoftwareStore::mark_instances_stale(&store, host_a, &[], now).unwrap();
        assert_eq!(retired, 1);

        assert_eq!(
            SoftwareStore::list_instances_for_host(&store, host_a, Page::default())
                .unwrap()
                .len(),
            0
        );
        assert_eq!(
            SoftwareStore::list_instances_for_host(&store, host_b, Page::default())
                .unwrap()
                .len(),
            1,
            "别的机器的实例不能被一起清掉"
        );
    }

    #[test]
    fn artifact_coordinate_round_trips_as_json() {
        let store = PostgresTopologyStore::new(MemoryPostgresExecutor::default());
        let artifact = SoftwareArtifact {
            artifact_id: SoftwareArtifact::content_id("d3f1c9e2"),
            sha256: "d3f1c9e2".to_string(),
            artifact_kind: atlas_domain::ArtifactKind::Executable,
            version_id: Some("postgresql@16.15".to_string()),
            size_bytes: Some(7340032),
            build_id: None,
            package_manager: Some("dpkg".to_string()),
            package_name: Some("postgresql-16".to_string()),
            purl: None,
            interpreter_artifact_id: None,
            coordinate: Some(atlas_domain::ArtifactCoordinate {
                distro_id: Some("debian".to_string()),
                distro_version: Some("12".to_string()),
                component: Some("main".to_string()),
                arch: Some("amd64".to_string()),
                libc: Some("glibc".to_string()),
            }),
            first_seen_at: Some(Utc::now()),
            last_seen_at: None,
        };
        SoftwareStore::upsert_artifact(&store, &artifact).unwrap();
        let loaded = SoftwareStore::get_artifact(&store, "sha256:d3f1c9e2")
            .unwrap()
            .expect("按内容寻址取回");
        let coordinate = loaded.coordinate.expect("coordinate 应往返");
        assert_eq!(coordinate.distro_id.as_deref(), Some("debian"));
        assert_eq!(coordinate.arch.as_deref(), Some("amd64"));
        // 只有 first_seen 有值、last_seen 为空也要能解码。
        assert!(loaded.first_seen_at.is_some());
        assert!(loaded.last_seen_at.is_none());
    }

    #[test]
    fn observation_and_fingerprint_round_trip() {
        let store = PostgresTopologyStore::new(MemoryPostgresExecutor::default());
        let tenant_id = TenantId(Uuid::new_v4());
        let host_id = Uuid::new_v4();
        let instance_id = Uuid::new_v4();
        let now = Utc::now();

        SoftwareStore::record_observation(
            &store,
            &SoftwareInstanceObservation {
                instance_id,
                artifact_id: "sha256:aaaa".to_string(),
                observed_at: now,
                // 升级没重启：跑 1.23、装 1.24。
                version_running: Some("1.23".to_string()),
                version_installed: Some("1.24".to_string()),
            },
        )
        .unwrap();
        let observations =
            SoftwareStore::list_observations_for_instance(&store, instance_id, Page::default())
                .unwrap();
        assert_eq!(observations.len(), 1);
        assert_eq!(observations[0].version_running.as_deref(), Some("1.23"));

        SoftwareStore::upsert_fingerprint(
            &store,
            &SoftwareFingerprint {
                tenant_id,
                host_id,
                artifact_id: "sha256:aaaa".to_string(),
                size_bytes: 1024,
                build_id: None,
                first_seen_at: now - Duration::days(1),
                last_seen_at: now,
            },
        )
        .unwrap();
        let fingerprints =
            SoftwareStore::list_fingerprints_for_host(&store, host_id, Page::default()).unwrap();
        assert_eq!(fingerprints.len(), 1);
        assert_eq!(fingerprints[0].size_bytes, 1024);
    }
}

#[test]
fn host_upsert_preserves_the_identity_of_a_cloud_created_row() {
    // 云侧先建行（没有 machine_id），端侧后到把 machine_id 补上。
    // 这类「同一个 host_id、后补身份字段」的写入一旦按 machine_id 仲裁，真 PG 会撞主键
    // —— 插入时的 PK 冲突不在 ON CONFLICT 的仲裁范围内。内存替身按 host_id 覆盖，
    // 所以这条用例守的是「语句的仲裁列必须是 host_id」。
    let store = PostgresTopologyStore::new(MemoryPostgresExecutor::default());
    let tenant_id = TenantId(Uuid::new_v4());
    let now = Utc::now();
    let host_id = Uuid::new_v4();

    let mut host = HostInventory {
        host_id,
        tenant_id,
        environment_id: None,
        host_name: "node-cloud".to_string(),
        machine_id: None,
        hardware_uuid: None,
        cloud_instance_id: Some("ins-1".to_string()),
        cloud_account: Some("tencent:1300000000".to_string()),
        os_name: None,
        os_type: None,
        os_version: None,
        arch: None,
        cloud: None,
        created_at: now,
        last_inventory_at: now,
        stale_at: None,
        miss_count: 0,
        ingest_scope: Some("atlas.in.inventory.v1:wist-harvest:harvest-1::".to_string()),
    };
    CatalogStore::upsert_host(&store, &host).unwrap();

    // 端侧看到同一台机：同一个 host_id，多了 machine_id / os。
    host.machine_id = Some("machine-1".to_string());
    host.os_name = Some("Ubuntu".to_string());
    CatalogStore::upsert_host(&store, &host).unwrap();

    let stored = CatalogStore::get_host(&store, host_id)
        .unwrap()
        .expect("host");
    assert_eq!(stored.machine_id.as_deref(), Some("machine-1"));
    assert_eq!(stored.os_name.as_deref(), Some("Ubuntu"));
    assert_eq!(
        stored.cloud_account.as_deref(),
        Some("tencent:1300000000"),
        "端侧不报账号，账号归属不能被抹掉"
    );
    assert_eq!(
        stored.cloud_instance_id.as_deref(),
        Some("ins-1"),
        "云实例 ID 同样不能被抹掉"
    );
    assert_eq!(
        CatalogStore::list_hosts(&store, tenant_id, Page::default())
            .unwrap()
            .len(),
        1,
        "同一个 host_id 不能变成两行"
    );
}

#[test]
fn host_cloud_attributes_round_trip_through_the_json_column() {
    let store = PostgresTopologyStore::new(MemoryPostgresExecutor::default());
    let tenant_id = TenantId(Uuid::new_v4());
    let now = Utc::now();
    let host = HostInventory {
        host_id: Uuid::new_v4(),
        tenant_id,
        environment_id: None,
        host_name: "node-cloud-attr".to_string(),
        machine_id: None,
        hardware_uuid: None,
        cloud_instance_id: Some("ins-attr".to_string()),
        cloud_account: Some("tencent:1300000000".to_string()),
        os_name: None,
        os_type: None,
        os_version: None,
        arch: None,
        cloud: Some(HostCloudAttributes {
            private_ips: vec!["10.0.1.10".to_string(), "10.0.1.11".to_string()],
            public_ips: vec!["203.0.113.10".to_string()],
            ipv6_addresses: vec!["2001:db8::1".to_string()],
            region: Some("ap-guangzhou".to_string()),
            region_name: Some("华南地区(广州)".to_string()),
            zone: Some("ap-guangzhou-6".to_string()),
            vpc_external_ref: Some("vpc-1".to_string()),
            cpu_core_num: Some(4),
            memory_mib: Some(8192),
            security_group_ids: vec!["sg-1".to_string()],
            tags: Some(vec![CloudTag {
                key: "env".to_string(),
                value: "prod".to_string(),
            }]),
            charge_type: Some("POSTPAID_BY_HOUR".to_string()),
            project_external_ref: Some("0".to_string()),
            project_name: Some("默认项目".to_string()),
        }),
        created_at: now,
        last_inventory_at: now,
        stale_at: None,
        miss_count: 0,
        ingest_scope: None,
    };

    CatalogStore::upsert_host(&store, &host).unwrap();
    let stored = CatalogStore::get_host(&store, host.host_id)
        .unwrap()
        .expect("host");
    assert_eq!(stored.cloud, host.cloud, "云属性要能原样读回");

    // 没有云观测的主机（端侧 IDC）读回是 None，不是空结构。
    let edge = HostInventory {
        host_id: Uuid::new_v4(),
        host_name: "node-edge".to_string(),
        cloud: None,
        ..host.clone()
    };
    CatalogStore::upsert_host(&store, &edge).unwrap();
    let stored = CatalogStore::get_host(&store, edge.host_id)
        .unwrap()
        .expect("edge host");
    assert!(stored.cloud.is_none());
}

#[test]
fn host_upsert_is_arbitered_on_the_primary_key() {
    // 仲裁列必须是主键 `host_id`：云侧先建行（machine_id 为空）、端侧后补 machine_id 时，
    // 插入会撞 PK，而按 machine_id 仲裁覆盖不到这个冲突 —— 真 PG 会直接报错。
    assert!(sql::UPSERT_HOST.contains("ON CONFLICT (host_id) DO UPDATE"));
    assert!(
        !sql::UPSERT_HOST.contains("ON CONFLICT (machine_id)"),
        "按 machine_id 仲裁会在「同 host_id、后补身份字段」时撞主键"
    );

    // 账号归属：能写进去，也能读回来。写不进去 => 退役永远匹配不上账号。
    assert!(sql::UPSERT_HOST.contains("cloud_account"));
    assert!(sql::UPSERT_HOST.contains("$15"));
    assert!(sql::UPSERT_HOST.contains("COALESCE(EXCLUDED.cloud_account"));
    for statement in [sql::LIST_HOSTS, sql::LIST_ALL_HOSTS, sql::GET_HOST] {
        assert!(
            statement.contains("cloud_account"),
            "读路径少了 cloud_account，退役目标就永远是空的"
        );
    }
}

/// `cloud_attributes` / `os_type` 追加在参数列表末尾：老编号不动，sync / async 两条写入路径只需末尾多传值。
#[test]
fn host_upsert_appends_cloud_attributes_and_os_type_as_trailing_parameters() {
    assert_eq!(
        sql::UPSERT_HOST.matches('$').count(),
        18,
        "参数位数变了，sync / async 两条写入路径要一起改"
    );
    assert!(sql::UPSERT_HOST.contains("cloud_account, hardware_uuid, cloud_attributes, os_type"));
    assert!(sql::UPSERT_HOST.contains("NULLIF($16, '')"));
    assert!(sql::UPSERT_HOST.contains("NULLIF($17, '')::jsonb"));
    assert!(sql::UPSERT_HOST.contains("NULLIF($18, '')"));
    // 老采集器 / 改名帧不带这个字段：空值不能把已采到的硬件 UUID 抹掉。
    assert!(sql::UPSERT_HOST.contains(
        "hardware_uuid = COALESCE(EXCLUDED.hardware_uuid, host_inventory.hardware_uuid)"
    ));
    // 端侧帧不带云属性：NULL 保留旧值，不能用空串把它擦成空对象。
    assert!(sql::UPSERT_HOST.contains(
        "cloud_attributes = COALESCE(EXCLUDED.cloud_attributes, host_inventory.cloud_attributes)"
    ));
    // 云侧帧不带 os_type：NULL 保留已有的平台，不能把它擦成未知。
    assert!(
        sql::UPSERT_HOST.contains("os_type = COALESCE(EXCLUDED.os_type, host_inventory.os_type)")
    );
    for statement in [sql::LIST_HOSTS, sql::LIST_ALL_HOSTS, sql::GET_HOST] {
        assert!(
            statement.contains("cloud_account, hardware_uuid"),
            "读路径少了 hardware_uuid"
        );
        assert!(
            statement.contains("hardware_uuid, cloud_attributes"),
            "读路径少了 cloud_attributes"
        );
        assert!(
            statement.contains("cloud_attributes, os_type"),
            "读路径少了 os_type"
        );
    }
}

/// 真 PostgreSQL 上的主机身份用例。
///
/// 默认 `#[ignore]`：常规 CI 的 PG 用例走内存替身，而「按 machine_id 仲裁会撞主键」
/// 正是内存替身看不出来的那一类问题。要跑真库：
///
/// ```bash
/// WIST_ATLAS_TEST_DATABASE_URL='postgres://atlas:atlas@127.0.0.1:55432/wist_atlas' \
///   cargo test -p atlas-storage -- --ignored real_postgres
/// ```
///
/// 在**独立 schema** 里跑完整迁移与写入，结束时删掉；不动库里既有的表。
#[test]
#[ignore = "需要真 PostgreSQL；设 WIST_ATLAS_TEST_DATABASE_URL 后加 --ignored"]
fn real_postgres_host_upsert_keeps_one_row_per_identity() {
    let Ok(url) =
        std::env::var("WIST_ATLAS_TEST_DATABASE_URL").or_else(|_| std::env::var("DATABASE_URL"))
    else {
        eprintln!("skip: WIST_ATLAS_TEST_DATABASE_URL / DATABASE_URL 未设置");
        return;
    };

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");

    runtime.block_on(async move {
        let executor = LivePostgresExecutor::new(url)
            .await
            .expect("connect postgres");
        let schema = format!(
            "atlas_probe_{}",
            Uuid::new_v4().to_string().replace('-', "")
        );
        executor
            .exec_batch_async(&format!("CREATE SCHEMA {schema}"))
            .await
            .expect("create schema");
        executor
            .exec_batch_async(&format!("SET search_path TO {schema}"))
            .await
            .expect("set search_path");

        let store = PostgresTopologyStore::new(executor.clone());
        store.run_migrations_async().await.expect("migrations");

        let tenant_id = TenantId(Uuid::new_v4());
        let now = Utc::now();
        let host_id = Uuid::new_v4();
        let mut host = HostInventory {
            host_id,
            tenant_id,
            environment_id: None,
            host_name: "node-cloud".to_string(),
            machine_id: None,
            hardware_uuid: None,
            cloud_instance_id: Some("ins-1".to_string()),
            cloud_account: Some("tencent:1300000000".to_string()),
            os_name: None,
            os_type: None,
            os_version: None,
            arch: None,
            cloud: None,
            created_at: now,
            last_inventory_at: now,
            stale_at: None,
            miss_count: 0,
            ingest_scope: Some("atlas.in.inventory.v1:wist-harvest:harvest-1::".to_string()),
        };
        // 云侧先建行（machine_id 为空）。
        AsyncCatalogStore::upsert_host(&store, &host)
            .await
            .expect("cloud-first upsert");

        // 端侧后到：同一个 host_id，补上 machine_id / os / arch。
        host.machine_id = Some("machine-1".to_string());
        host.os_name = Some("Ubuntu 24.04".to_string());
        host.arch = Some("x86_64".to_string());
        host.last_inventory_at = now;
        AsyncCatalogStore::upsert_host(&store, &host)
            .await
            .expect("agent upsert must not violate the primary key");

        let stored = AsyncCatalogStore::get_host(&store, host_id)
            .await
            .expect("get host")
            .expect("host row");
        assert_eq!(stored.machine_id.as_deref(), Some("machine-1"));
        assert_eq!(stored.os_name.as_deref(), Some("Ubuntu 24.04"));
        assert_eq!(stored.arch.as_deref(), Some("x86_64"));
        assert_eq!(
            stored.cloud_account.as_deref(),
            Some("tencent:1300000000"),
            "COALESCE：端侧不报账号，账号归属不能被抹掉"
        );
        assert_eq!(stored.cloud_instance_id.as_deref(), Some("ins-1"));

        let rows = AsyncCatalogStore::list_hosts(&store, tenant_id, Page::default())
            .await
            .expect("list hosts");
        assert_eq!(rows.len(), 1, "同一次身份不能变成两行");

        // P2-11：唯一约束冲突必须能看出是哪条约束（以前只有「db error」）。
        let mut duplicate = host.clone();
        duplicate.host_id = Uuid::new_v4();
        duplicate.machine_id = None;
        duplicate.cloud_instance_id = None;
        let err = AsyncCatalogStore::upsert_host(&store, &duplicate)
            .await
            .expect_err("同名主机应当撞唯一约束");
        let text = err.to_string();
        assert!(
            text.contains("23505") || text.contains("duplicate key"),
            "错误里要有 SQLSTATE 或原文: {text}"
        );
        assert!(
            text.contains("constraint=") || text.contains("host_name"),
            "错误里要能看出是哪条约束: {text}"
        );

        executor
            .exec_batch_async(&format!("DROP SCHEMA {schema} CASCADE"))
            .await
            .ok();
    });
}

/// 真库上的克隆机用例：同一个 `machine_id` 必须能落**两行**。
///
/// 这条只有真 PG 看得见：旧版把 `machine_id` 建成**全局唯一索引**，第二台克隆机写入
/// 直接撞 23505，整份发现快照被丢掉；内存替身没有索引，测不出来。迁移 0017 把它降成
/// `(tenant_id, machine_id)` 普通索引，并新增 `hardware_uuid`。
#[test]
#[ignore = "需要真 PostgreSQL；设 WIST_ATLAS_TEST_DATABASE_URL 后加 --ignored"]
fn real_postgres_cloned_machine_ids_coexist() {
    let Ok(url) =
        std::env::var("WIST_ATLAS_TEST_DATABASE_URL").or_else(|_| std::env::var("DATABASE_URL"))
    else {
        eprintln!("skip: WIST_ATLAS_TEST_DATABASE_URL / DATABASE_URL 未设置");
        return;
    };

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");

    runtime.block_on(async move {
        let executor = LivePostgresExecutor::new(url)
            .await
            .expect("connect postgres");
        let schema = format!(
            "atlas_probe_{}",
            Uuid::new_v4().to_string().replace('-', "")
        );
        executor
            .exec_batch_async(&format!("CREATE SCHEMA {schema}"))
            .await
            .expect("create schema");
        executor
            .exec_batch_async(&format!("SET search_path TO {schema}"))
            .await
            .expect("set search_path");

        let store = PostgresTopologyStore::new(executor.clone());
        store.run_migrations_async().await.expect("migrations");
        // 迁移每次启动都会重放：再来一遍不能炸（0017 里有 `DROP INDEX`）。
        store
            .run_migrations_async()
            .await
            .expect("migrations must be replayable");

        let tenant_id = TenantId(Uuid::new_v4());
        let now = Utc::now();
        // 现场值：三台克隆机共用这一个 machine_id。
        const CLONED: &str = "fd410411419d40079742fdbc36dec028";

        for (name, hardware_uuid) in [
            ("lab-target-01", "aaaa1111-2222-3333-4444-555566667777"),
            (
                "dev-int-warpaxis-02",
                "bbbb1111-2222-3333-4444-555566667777",
            ),
        ] {
            let host = HostInventory {
                host_id: Uuid::new_v4(),
                tenant_id,
                environment_id: None,
                host_name: name.to_string(),
                machine_id: Some(CLONED.to_string()),
                hardware_uuid: Some(hardware_uuid.to_string()),
                cloud_instance_id: None,
                cloud_account: None,
                os_name: Some("Ubuntu 24.04".to_string()),
                os_type: None,
                os_version: None,
                arch: Some("x86_64".to_string()),
                cloud: None,
                created_at: now,
                last_inventory_at: now,
                stale_at: None,
                miss_count: 0,
                ingest_scope: None,
            };
            AsyncCatalogStore::upsert_host(&store, &host)
                .await
                .unwrap_or_else(|err| {
                    panic!("{name} 写入失败（machine_id 是否还是全局唯一？）: {err}")
                });
        }

        let rows = AsyncCatalogStore::list_hosts(&store, tenant_id, Page::default())
            .await
            .expect("list hosts");
        assert_eq!(rows.len(), 2, "共用 machine_id 的两台机必须各占一行");
        let mut uuids: Vec<&str> = rows
            .iter()
            .filter_map(|host| host.hardware_uuid.as_deref())
            .collect();
        uuids.sort_unstable();
        assert_eq!(
            uuids,
            [
                "aaaa1111-2222-3333-4444-555566667777",
                "bbbb1111-2222-3333-4444-555566667777"
            ],
            "hardware_uuid 必须落库并读得回来"
        );

        // 后到的帧不一定带 hardware_uuid（老采集器 / 主机改名）：`COALESCE` 不能把它抹掉。
        let mut refreshed = rows
            .iter()
            .find(|host| host.host_name == "lab-target-01")
            .expect("lab row")
            .clone();
        refreshed.hardware_uuid = None;
        refreshed.last_inventory_at = now;
        AsyncCatalogStore::upsert_host(&store, &refreshed)
            .await
            .expect("refresh without hardware uuid");
        let stored = AsyncCatalogStore::get_host(&store, refreshed.host_id)
            .await
            .expect("get host")
            .expect("host row");
        assert_eq!(
            stored.hardware_uuid.as_deref(),
            Some("aaaa1111-2222-3333-4444-555566667777"),
            "空值不能把已经采到的硬件 UUID 抹掉"
        );

        executor
            .exec_batch_async(&format!("DROP SCHEMA {schema} CASCADE"))
            .await
            .ok();
    });
}

#[test]
fn elastic_ip_round_trips_with_its_binding() {
    // EIP 是独立资产：地址 ID 是身份，绑定是快照态（解绑必须能把绑定额清空）。
    let store = PostgresTopologyStore::new(MemoryPostgresExecutor::default());
    let tenant_id = TenantId(Uuid::new_v4());
    let now = Utc::now();
    let host_id = Uuid::new_v4();
    let mut ip = ElasticIp {
        elastic_ip_id: Uuid::new_v4(),
        tenant_id,
        environment_id: None,
        external_ref: "eip-1".to_string(),
        address: "203.0.113.10".to_string(),
        status: atlas_domain::ElasticIpStatus::Bound,
        address_type: Some(atlas_domain::ElasticIpAddressType::Eip),
        region: Some("ap-guangzhou".to_string()),
        provider: Some("BGP".to_string()),
        charge_type: Some("TRAFFIC_POSTPAID_BY_HOUR".to_string()),
        bandwidth_mbps: Some(10),
        cloud_account: Some("tencent:1300000000".to_string()),
        binding: Some(atlas_domain::ElasticIpBinding {
            target_kind: atlas_domain::ElasticIpTarget::Host,
            host_id: Some(host_id),
            external_target_ref: Some("ins-1".to_string()),
            bound_since: Some(now),
        }),
        created_at: now,
        last_inventory_at: now,
        stale_at: None,
        miss_count: 0,
        ingest_scope: Some("atlas.in.inventory.v1:wist-harvest:harvest-1::".to_string()),
    };
    CatalogStore::upsert_elastic_ip(&store, &ip).unwrap();

    let stored = CatalogStore::list_elastic_ips(&store, tenant_id, Page::default())
        .unwrap()
        .pop()
        .expect("eip row");
    assert_eq!(stored.address, "203.0.113.10");
    assert_eq!(stored.status, atlas_domain::ElasticIpStatus::Bound);
    assert_eq!(
        stored.address_type,
        Some(atlas_domain::ElasticIpAddressType::Eip)
    );
    assert_eq!(stored.region.as_deref(), Some("ap-guangzhou"));
    assert_eq!(stored.provider.as_deref(), Some("BGP"));
    assert_eq!(stored.bandwidth_mbps, Some(10));
    assert_eq!(
        stored.cloud_account.as_deref(),
        Some("tencent:1300000000"),
        "读路径必须带回账号键，否则退役目标永远是空的"
    );
    let binding = stored.binding.expect("binding");
    assert_eq!(binding.host_id, Some(host_id));
    assert_eq!(binding.external_target_ref.as_deref(), Some("ins-1"));

    // 解绑：绑定额要能被清空（SQL 里这几个字段刻意不用 COALESCE）。
    ip.status = atlas_domain::ElasticIpStatus::Unbound;
    ip.binding = None;
    CatalogStore::upsert_elastic_ip(&store, &ip).unwrap();
    let stored = CatalogStore::list_elastic_ips(&store, tenant_id, Page::default())
        .unwrap()
        .pop()
        .expect("eip row");
    assert_eq!(stored.status, atlas_domain::ElasticIpStatus::Unbound);
    assert!(stored.binding.is_none());
}

/// 真库上的 EIP 往返：验证 0010 迁移、18 个参数位次、绑定清空、唯一约束。
#[test]
#[ignore = "需要真 PostgreSQL；设 WIST_ATLAS_TEST_DATABASE_URL 后加 --ignored"]
fn real_postgres_elastic_ip_round_trip() {
    let Ok(url) =
        std::env::var("WIST_ATLAS_TEST_DATABASE_URL").or_else(|_| std::env::var("DATABASE_URL"))
    else {
        eprintln!("skip: WIST_ATLAS_TEST_DATABASE_URL / DATABASE_URL 未设置");
        return;
    };

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");

    runtime.block_on(async move {
        let executor = LivePostgresExecutor::new(url)
            .await
            .expect("connect postgres");
        let schema = format!(
            "atlas_probe_{}",
            Uuid::new_v4().to_string().replace('-', "")
        );
        executor
            .exec_batch_async(&format!("CREATE SCHEMA {schema}"))
            .await
            .expect("create schema");
        executor
            .exec_batch_async(&format!("SET search_path TO {schema}"))
            .await
            .expect("set search_path");

        let store = PostgresTopologyStore::new(executor.clone());
        store.run_migrations_async().await.expect("migrations");

        let tenant_id = TenantId(Uuid::new_v4());
        let now = Utc::now();
        let host_id = Uuid::new_v4();
        let ip = ElasticIp {
            elastic_ip_id: Uuid::new_v4(),
            tenant_id,
            environment_id: None,
            external_ref: "eip-1".to_string(),
            address: "203.0.113.10".to_string(),
            status: atlas_domain::ElasticIpStatus::Bound,
            address_type: Some(atlas_domain::ElasticIpAddressType::Eip),
            region: Some("ap-guangzhou".to_string()),
            provider: Some("BGP".to_string()),
            charge_type: Some("TRAFFIC_POSTPAID_BY_HOUR".to_string()),
            bandwidth_mbps: Some(10),
            cloud_account: Some("tencent:1300000000".to_string()),
            binding: Some(atlas_domain::ElasticIpBinding {
                target_kind: atlas_domain::ElasticIpTarget::Host,
                host_id: Some(host_id),
                external_target_ref: Some("ins-1".to_string()),
                bound_since: Some(now),
            }),
            created_at: now,
            last_inventory_at: now,
            stale_at: None,
            miss_count: 0,
            ingest_scope: Some("atlas.in.inventory.v1:wist-harvest:harvest-1::".to_string()),
        };
        AsyncCatalogStore::upsert_elastic_ip(&store, &ip)
            .await
            .expect("insert eip");

        let stored = AsyncCatalogStore::list_elastic_ips(&store, tenant_id, Page::default())
            .await
            .expect("list eips")
            .pop()
            .expect("eip row");
        assert_eq!(stored.address, "203.0.113.10");
        assert_eq!(stored.status, atlas_domain::ElasticIpStatus::Bound);
        assert_eq!(stored.bandwidth_mbps, Some(10));
        assert_eq!(stored.cloud_account.as_deref(), Some("tencent:1300000000"));
        let binding = stored.binding.as_ref().expect("binding");
        assert_eq!(binding.host_id, Some(host_id));
        assert_eq!(binding.external_target_ref.as_deref(), Some("ins-1"));

        // 解绑：`bound_*` 刻意不用 COALESCE，必须能被清空。
        let mut unbound = stored;
        unbound.status = atlas_domain::ElasticIpStatus::Unbound;
        unbound.binding = None;
        AsyncCatalogStore::upsert_elastic_ip(&store, &unbound)
            .await
            .expect("update eip");
        let stored = AsyncCatalogStore::list_elastic_ips(&store, tenant_id, Page::default())
            .await
            .expect("list eips")
            .pop()
            .expect("eip row");
        assert!(stored.binding.is_none(), "解绑后绑定额必须清空");
        assert_eq!(
            stored.charge_type.as_deref(),
            Some("TRAFFIC_POSTPAID_BY_HOUR")
        );

        executor
            .exec_batch_async(&format!("DROP SCHEMA {schema} CASCADE"))
            .await
            .ok();
    });
}

/// 真库上的网段/域 presence 往返：验证 0013 迁移、15 个参数位次、解码列序、
/// 以及退役标记写入 / 复活清空。
#[test]
#[ignore = "需要真 PostgreSQL；设 WIST_ATLAS_TEST_DATABASE_URL 后加 --ignored"]
fn real_postgres_network_presence_round_trip() {
    let Ok(url) =
        std::env::var("WIST_ATLAS_TEST_DATABASE_URL").or_else(|_| std::env::var("DATABASE_URL"))
    else {
        eprintln!("skip: WIST_ATLAS_TEST_DATABASE_URL / DATABASE_URL 未设置");
        return;
    };

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");

    runtime.block_on(async move {
        let executor = LivePostgresExecutor::new(url)
            .await
            .expect("connect postgres");
        let schema = format!(
            "atlas_probe_{}",
            Uuid::new_v4().to_string().replace('-', "")
        );
        executor
            .exec_batch_async(&format!("CREATE SCHEMA {schema}"))
            .await
            .expect("create schema");
        executor
            .exec_batch_async(&format!("SET search_path TO {schema}"))
            .await
            .expect("set search_path");

        let store = PostgresTopologyStore::new(executor.clone());
        store.run_migrations_async().await.expect("migrations");

        let tenant_id = TenantId(Uuid::new_v4());
        let now = Utc::now();
        let account = "tencent:1300000000";
        let scope = "atlas.in.inventory.v1:wist-harvest:harvest-1::";
        // 与 atlas-api 的退役阈值保持一致（那个常量是下游 crate 内的，这里复制一份只作探针值）。
        const RETIRE_AFTER: i64 = 3;

        // 0012/0013：域的 CIDR 与域 presence 列必须落得下去、读得回来。
        let domain = NetworkDomain {
            network_domain_id: Uuid::new_v4(),
            tenant_id,
            environment_id: None,
            external_ref: Some("vpc-1".to_string()),
            name: "Default-VPC".to_string(),
            kind: atlas_domain::NetworkDomainKind::Vpc,
            cidr: Some("10.0.0.0/16".to_string()),
            region: Some("ap-guangzhou".to_string()),
            region_name: Some("华南地区(广州)".to_string()),
            tags: Some(vec![CloudTag {
                key: "env".to_string(),
                value: "prod".to_string(),
            }]),
            description: None,
            cloud_account: Some(account.to_string()),
            stale_at: None,
            miss_count: 0,
            ingest_scope: Some(scope.to_string()),
            created_at: now,
            updated_at: now,
        };
        AsyncCatalogStore::upsert_network_domain(&store, &domain)
            .await
            .expect("insert domain");

        let stored_domain =
            AsyncCatalogStore::list_network_domains(&store, tenant_id, Page::default())
                .await
                .expect("list domains")
                .pop()
                .expect("domain row");
        assert_eq!(stored_domain.external_ref.as_deref(), Some("vpc-1"));
        assert_eq!(stored_domain.cidr.as_deref(), Some("10.0.0.0/16"));
        assert_eq!(stored_domain.region.as_deref(), Some("ap-guangzhou"));
        assert_eq!(stored_domain.region_name.as_deref(), Some("华南地区(广州)"));
        assert_eq!(stored_domain.tags.as_ref().map(Vec::len), Some(1));
        assert_eq!(stored_domain.cloud_account.as_deref(), Some(account));
        assert_eq!(stored_domain.ingest_scope.as_deref(), Some(scope));
        assert_eq!(stored_domain.miss_count, 0);
        assert!(stored_domain.stale_at.is_none());

        // `get_network_domain` 也要能读 —— 域退役清扫靠它，且参数是 `&str`，
        // SQL 必须 `NULLIF($1,'')::uuid`，否则 tokio-postgres 会报
        // 「error serializing parameter 0」。（真账号 smoke 踩过：域退役整轮失败。）
        let fetched = AsyncCatalogStore::get_network_domain(&store, domain.network_domain_id)
            .await
            .expect("get domain")
            .expect("domain row");
        assert_eq!(fetched.cidr.as_deref(), Some("10.0.0.0/16"));
        assert_eq!(fetched.region.as_deref(), Some("ap-guangzhou"));
        assert_eq!(fetched.cloud_account.as_deref(), Some(account));

        // 段：15 个参数位次 + 解码列序（10=external_ref，11..14 是 presence）。
        let segment = NetworkSegment {
            network_segment_id: Uuid::new_v4(),
            tenant_id,
            network_domain_id: Some(domain.network_domain_id),
            environment_id: None,
            external_ref: Some("subnet-1".to_string()),
            name: "prod-a".to_string(),
            cidr: Some("10.0.1.0/24".to_string()),
            gateway_ip: Some("10.0.1.1".to_string()),
            address_family: atlas_domain::AddressFamily::Ipv4,
            region: Some("ap-guangzhou".to_string()),
            region_name: Some("华南地区(广州)".to_string()),
            zone: Some("ap-guangzhou-6".to_string()),
            route_table_id: Some("rtb-1".to_string()),
            network_acl_id: Some("acl-1".to_string()),
            tags: Some(vec![CloudTag {
                key: "env".to_string(),
                value: "prod".to_string(),
            }]),
            cloud_account: Some(account.to_string()),
            stale_at: None,
            miss_count: 0,
            ingest_scope: Some(scope.to_string()),
            created_at: now,
            updated_at: now,
        };
        AsyncCatalogStore::upsert_network_segment(&store, &segment)
            .await
            .expect("insert segment");

        let stored = AsyncCatalogStore::list_network_segments(&store, tenant_id, Page::default())
            .await
            .expect("list segments")
            .pop()
            .expect("segment row");
        assert_eq!(stored.external_ref.as_deref(), Some("subnet-1"));
        assert_eq!(stored.cidr.as_deref(), Some("10.0.1.0/24"));
        assert_eq!(stored.region.as_deref(), Some("ap-guangzhou"));
        assert_eq!(stored.region_name.as_deref(), Some("华南地区(广州)"));
        assert_eq!(stored.zone.as_deref(), Some("ap-guangzhou-6"));
        assert_eq!(stored.route_table_id.as_deref(), Some("rtb-1"));
        assert_eq!(stored.network_acl_id.as_deref(), Some("acl-1"));
        assert_eq!(stored.tags.as_ref().map(Vec::len), Some(1));
        assert_eq!(
            stored.network_domain_id,
            Some(domain.network_domain_id),
            "段必须挂在域下，否则域退役推导永远看不到它"
        );
        assert_eq!(stored.address_family, atlas_domain::AddressFamily::Ipv4);
        assert_eq!(
            stored.cloud_account.as_deref(),
            Some(account),
            "读路径必须带回账号键，否则退役目标永远是空的"
        );
        assert_eq!(stored.ingest_scope.as_deref(), Some(scope));

        // 清扫标记必须能写进去，也必须能被复活清掉。
        let mut retired = stored.clone();
        retired.miss_count = RETIRE_AFTER;
        retired.stale_at = Some(now);
        AsyncCatalogStore::upsert_network_segment(&store, &retired)
            .await
            .expect("mark stale");
        let stored = AsyncCatalogStore::get_network_segment(&store, segment.network_segment_id)
            .await
            .expect("get segment")
            .expect("segment row");
        assert_eq!(stored.miss_count, RETIRE_AFTER);
        assert!(stored.stale_at.is_some(), "退役标记必须落库");

        let mut revived = stored.clone();
        revived.miss_count = 0;
        revived.stale_at = None;
        AsyncCatalogStore::upsert_network_segment(&store, &revived)
            .await
            .expect("revive");
        let stored = AsyncCatalogStore::get_network_segment(&store, segment.network_segment_id)
            .await
            .expect("get segment")
            .expect("segment row");
        assert!(stored.stale_at.is_none(), "复活必须清掉 stale_at");
        assert_eq!(stored.miss_count, 0);

        // 0014：退役权归属。参数都是 `&str`，SQL 必须写 `NULLIF($1,'')::uuid`，
        // 否则 tokio-postgres 按列类型推成 uuid 会拒掉 `&str`。
        assert!(
            AsyncCatalogStore::get_retirement_owner(&store, tenant_id, account)
                .await
                .expect("get owner")
                .is_none(),
            "没登记过就该是 None"
        );
        let owner = atlas_domain::RetirementOwner {
            tenant_id,
            cloud_account: account.to_string(),
            producer: "wist-harvest:harvest-1".to_string(),
            claimed_at: now,
        };
        AsyncCatalogStore::upsert_retirement_owner(&store, &owner)
            .await
            .expect("claim owner");
        let stored_owner = AsyncCatalogStore::get_retirement_owner(&store, tenant_id, account)
            .await
            .expect("get owner")
            .expect("owner row");
        assert_eq!(stored_owner.producer, "wist-harvest:harvest-1");

        // 换持有者：按 (tenant, account) 冲突更新，不能插出第二行。
        let taken_over = atlas_domain::RetirementOwner {
            producer: "wist-harvest:harvest-2".to_string(),
            ..owner.clone()
        };
        AsyncCatalogStore::upsert_retirement_owner(&store, &taken_over)
            .await
            .expect("takeover");
        let stored_owner = AsyncCatalogStore::get_retirement_owner(&store, tenant_id, account)
            .await
            .expect("get owner")
            .expect("owner row");
        assert_eq!(stored_owner.producer, "wist-harvest:harvest-2");

        executor
            .exec_batch_async(&format!("DROP SCHEMA {schema} CASCADE"))
            .await
            .ok();
    });
}

#[test]
fn network_domain_keeps_its_cidr() {
    // VPC 的地址空间是域的核心属性：写不进去 / 读不回来，就只剩下一个名字。
    let store = PostgresTopologyStore::new(MemoryPostgresExecutor::default());
    let tenant_id = TenantId(Uuid::new_v4());
    let now = Utc::now();
    let domain_id = Uuid::new_v4();
    let domain = NetworkDomain {
        network_domain_id: domain_id,
        tenant_id,
        environment_id: None,
        external_ref: Some("vpc-1".to_string()),
        name: "prod-vpc".to_string(),
        kind: atlas_domain::NetworkDomainKind::Vpc,
        cidr: Some("10.0.0.0/16".to_string()),
        region: None,
        region_name: None,
        tags: None,
        description: None,
        cloud_account: None,
        stale_at: None,
        miss_count: 0,
        ingest_scope: None,
        created_at: now,
        updated_at: now,
    };
    CatalogStore::upsert_network_domain(&store, &domain).unwrap();

    let stored = CatalogStore::get_network_domain(&store, domain_id)
        .unwrap()
        .expect("domain row");
    assert_eq!(stored.cidr.as_deref(), Some("10.0.0.0/16"));
    assert_eq!(stored.external_ref.as_deref(), Some("vpc-1"));
}

#[test]
fn network_cloud_attributes_round_trip_through_the_columns() {
    let store = PostgresTopologyStore::new(MemoryPostgresExecutor::default());
    let tenant_id = TenantId(Uuid::new_v4());
    let now = Utc::now();
    let tags = Some(vec![CloudTag {
        key: "env".to_string(),
        value: "prod".to_string(),
    }]);
    let domain = NetworkDomain {
        network_domain_id: Uuid::new_v4(),
        tenant_id,
        environment_id: None,
        external_ref: Some("vpc-1".to_string()),
        name: "prod-vpc".to_string(),
        kind: atlas_domain::NetworkDomainKind::Vpc,
        cidr: Some("10.0.0.0/16".to_string()),
        region: Some("ap-guangzhou".to_string()),
        region_name: Some("华南地区(广州)".to_string()),
        tags: tags.clone(),
        description: None,
        cloud_account: Some("tencent:1300000000".to_string()),
        stale_at: None,
        miss_count: 0,
        ingest_scope: None,
        created_at: now,
        updated_at: now,
    };
    let segment = NetworkSegment {
        network_segment_id: Uuid::new_v4(),
        tenant_id,
        network_domain_id: Some(domain.network_domain_id),
        environment_id: None,
        external_ref: Some("subnet-1".to_string()),
        name: "prod-a".to_string(),
        cidr: Some("10.0.1.0/24".to_string()),
        gateway_ip: Some("10.0.1.1".to_string()),
        address_family: atlas_domain::AddressFamily::Ipv4,
        region: Some("ap-guangzhou".to_string()),
        region_name: Some("华南地区(广州)".to_string()),
        zone: Some("ap-guangzhou-6".to_string()),
        route_table_id: Some("rtb-1".to_string()),
        network_acl_id: Some("acl-1".to_string()),
        tags,
        cloud_account: Some("tencent:1300000000".to_string()),
        stale_at: None,
        miss_count: 0,
        ingest_scope: None,
        created_at: now,
        updated_at: now,
    };

    CatalogStore::upsert_network_domain(&store, &domain).unwrap();
    CatalogStore::upsert_network_segment(&store, &segment).unwrap();

    let stored_domain = CatalogStore::get_network_domain(&store, domain.network_domain_id)
        .unwrap()
        .expect("domain");
    assert_eq!(stored_domain.region.as_deref(), Some("ap-guangzhou"));
    assert_eq!(stored_domain.region_name.as_deref(), Some("华南地区(广州)"));
    assert_eq!(stored_domain.tags.as_ref().map(Vec::len), Some(1));

    let stored_segment = CatalogStore::get_network_segment(&store, segment.network_segment_id)
        .unwrap()
        .expect("segment");
    assert_eq!(stored_segment.region.as_deref(), Some("ap-guangzhou"));
    assert_eq!(stored_segment.zone.as_deref(), Some("ap-guangzhou-6"));
    assert_eq!(stored_segment.route_table_id.as_deref(), Some("rtb-1"));
    assert_eq!(stored_segment.network_acl_id.as_deref(), Some("acl-1"));
    assert_eq!(stored_segment.tags.as_ref().map(Vec::len), Some(1));
}

/// 真库上的「按 ID 查」：这三条语句原来写的是 `= $1`（uuid 列直接拿字符串比），
/// 在 tokio-postgres 上必报 `error serializing parameter 0`。
///
/// 静态守卫（`sql_guard`）守着「格式」，这条守着「行为」—— 两者都要，因为守卫只能
/// 证明 SQL 长得对，证明不了它能跑。`get_network_domain` 就是只靠静态格式活到了线上的。
#[test]
#[ignore = "需要真 PostgreSQL；设 WIST_ATLAS_TEST_DATABASE_URL 后加 --ignored"]
fn real_postgres_text_bound_id_lookups_work() {
    let Ok(url) =
        std::env::var("WIST_ATLAS_TEST_DATABASE_URL").or_else(|_| std::env::var("DATABASE_URL"))
    else {
        eprintln!("skip: WIST_ATLAS_TEST_DATABASE_URL / DATABASE_URL 未设置");
        return;
    };

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");

    runtime.block_on(async move {
        let executor = LivePostgresExecutor::new(url)
            .await
            .expect("connect postgres");
        let schema = format!(
            "atlas_probe_{}",
            Uuid::new_v4().to_string().replace('-', "")
        );
        executor
            .exec_batch_async(&format!("CREATE SCHEMA {schema}"))
            .await
            .expect("create schema");
        executor
            .exec_batch_async(&format!("SET search_path TO {schema}"))
            .await
            .expect("set search_path");

        let store = PostgresTopologyStore::new(executor.clone());
        store.run_migrations_async().await.expect("migrations");

        let tenant_id = TenantId(Uuid::new_v4());
        let now = Utc::now();

        // 1) `subject WHERE tenant_id = $1 ... LIMIT $2 OFFSET $3`
        //    租户是 uuid、limit/offset 是 int4，三个参数都按字符串绑定。
        let subject = atlas_domain::Subject {
            subject_id: Uuid::new_v4(),
            tenant_id,
            subject_type: atlas_domain::SubjectType::User,
            display_name: "alice".to_string(),
            external_ref: None,
            email: Some("alice@example.com".to_string()),
            is_active: true,
            created_at: now,
            updated_at: now,
        };
        AsyncCatalogStore::upsert_subject(&store, &subject)
            .await
            .expect("insert subject");
        let listed = AsyncCatalogStore::list_subjects(
            &store,
            tenant_id,
            Page {
                limit: 10,
                offset: 0,
            },
        )
        .await
        .expect("list subjects（uuid + int4 三个参数）");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].display_name, "alice");

        // 2) `responsibility_assignment WHERE assignment_id = $1`
        let assignment = atlas_domain::ResponsibilityAssignment {
            assignment_id: Uuid::new_v4(),
            tenant_id,
            subject_id: subject.subject_id,
            target_kind: atlas_domain::ObjectKind::Host,
            target_id: Uuid::new_v4(),
            role: atlas_domain::ResponsibilityRole::Owner,
            source: "batch_import".to_string(),
            validity: atlas_domain::ValidityWindow {
                valid_from: now,
                valid_to: None,
            },
            created_at: now,
            updated_at: now,
        };
        AsyncGovernanceStore::upsert_responsibility_assignment(&store, &assignment)
            .await
            .expect("insert assignment");
        let fetched =
            AsyncGovernanceStore::get_responsibility_assignment(&store, assignment.assignment_id)
                .await
                .expect("按 id 查责任归属")
                .expect("assignment row");
        assert_eq!(fetched.subject_id, subject.subject_id);

        executor
            .exec_batch_async(&format!("DROP SCHEMA {schema} CASCADE"))
            .await
            .ok();
    });
}

/// 真库上的端点台账：`LIST_ENDPOINTS` 是全仓唯一带 `LATERAL` + `EXISTS` 的查询。
///
/// 静态守卫只能证明占位符带了类型转换，证明不了 JOIN 写对、列序对得上、
/// `NULLIF($n,'')::uuid IS NULL` 这种「可选筛选」在 PG 里真的成立。
#[test]
#[ignore = "需要真 PostgreSQL；设 WIST_ATLAS_TEST_DATABASE_URL 后加 --ignored"]
fn real_postgres_endpoint_ledger_query_works() {
    let Ok(url) =
        std::env::var("WIST_ATLAS_TEST_DATABASE_URL").or_else(|_| std::env::var("DATABASE_URL"))
    else {
        eprintln!("skip: WIST_ATLAS_TEST_DATABASE_URL / DATABASE_URL 未设置");
        return;
    };

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");

    runtime.block_on(async move {
        let executor = LivePostgresExecutor::new(url)
            .await
            .expect("connect postgres");
        let schema = format!(
            "atlas_probe_{}",
            Uuid::new_v4().to_string().replace('-', "")
        );
        executor
            .exec_batch_async(&format!("CREATE SCHEMA {schema}"))
            .await
            .expect("create schema");
        executor
            .exec_batch_async(&format!("SET search_path TO {schema}"))
            .await
            .expect("set search_path");

        let store = PostgresTopologyStore::new(executor.clone());
        store.run_migrations_async().await.expect("migrations");

        let tenant_id = TenantId(Uuid::new_v4());
        let now = Utc::now();
        let host_id = Uuid::new_v4();
        let process_id = Uuid::new_v4();
        let service_id = Uuid::new_v4();
        let instance_id = Uuid::new_v4();

        AsyncCatalogStore::upsert_host(
            &store,
            &HostInventory {
                host_id,
                tenant_id,
                environment_id: None,
                host_name: "db-01".to_string(),
                machine_id: None,
                hardware_uuid: None,
                cloud_instance_id: None,
                cloud_account: None,
                os_name: None,
                os_type: None,
                os_version: None,
                arch: None,
                cloud: None,
                created_at: now,
                last_inventory_at: now,
                stale_at: None,
                miss_count: 0,
                ingest_scope: None,
            },
        )
        .await
        .expect("insert host");

        AsyncRuntimeStore::upsert_process_runtime_state(
            &store,
            &ProcessRuntimeState {
                process_id,
                tenant_id,
                host_id,
                container_id: None,
                external_ref: None,
                pid: 1000,
                executable: "/usr/sbin/mysqld".to_string(),
                command_line: None,
                process_state: None,
                memory_rss_kib: None,
                started_at: now,
                observed_at: atlas_domain::ObservedAt(now),
                stale_at: None,
                ingest_scope: None,
                identity: None,
                ppid: None,
                account: None,
                start_time: None,
                extended_fact_observed_at: None,
                extended_fact_command_id: None,
            },
        )
        .await
        .expect("insert process");

        AsyncCatalogStore::upsert_service(
            &store,
            &ServiceEntity {
                service_id,
                tenant_id,
                business_id: None,
                system_id: None,
                subsystem_id: None,
                name: "mysqld".to_string(),
                namespace: None,
                service_type: atlas_domain::ServiceType::Platform,
                boundary: atlas_domain::ServiceBoundary::Internal,
                provider: None,
                external_ref: None,
                created_at: now,
                updated_at: now,
            },
        )
        .await
        .expect("insert service");

        AsyncRuntimeStore::upsert_service_instance(
            &store,
            &ServiceInstance {
                instance_id,
                tenant_id,
                service_id,
                workload_id: None,
                started_at: now,
                ended_at: None,
                last_seen_at: now,
            },
        )
        .await
        .expect("insert instance");

        let binding = |object_type, object_id| RuntimeBinding {
            binding_id: Uuid::new_v4(),
            instance_id,
            object_type,
            object_id,
            scope: atlas_domain::BindingScope::Observed,
            confidence: atlas_domain::Confidence::High,
            source: "runtime_probe".to_string(),
            validity: atlas_domain::ValidityWindow {
                valid_from: now,
                valid_to: None,
            },
            created_at: now,
            updated_at: now,
        };
        AsyncRuntimeStore::upsert_runtime_binding(
            &store,
            &binding(atlas_domain::RuntimeObjectType::Process, process_id),
        )
        .await
        .expect("insert process binding");
        let container_binding = binding(atlas_domain::RuntimeObjectType::Container, Uuid::new_v4());
        AsyncRuntimeStore::upsert_runtime_binding(&store, &container_binding)
            .await
            .expect("insert container binding");

        AsyncRuntimeStore::upsert_instance_endpoint(
            &store,
            &InstanceEndpoint {
                endpoint_id: Uuid::new_v4(),
                tenant_id,
                instance_id,
                address: "0.0.0.0".to_string(),
                port: 3306,
                protocol: "tcp".to_string(),
                source: "runtime_probe".to_string(),
                valid_from: now,
                valid_to: None,
                created_at: now,
                updated_at: now,
            },
        )
        .await
        .expect("insert endpoint");

        // 不带筛选：LATERAL 取到主机，EXISTS 取到容器绑定。
        let all = AsyncRuntimeStore::list_endpoints(
            &store,
            tenant_id,
            &atlas_domain::EndpointFilter::default(),
            Page {
                limit: 10,
                offset: 0,
            },
        )
        .await
        .expect("list endpoints（LATERAL + EXISTS）");
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].service_name, "mysqld");
        assert_eq!(all[0].host_id, Some(host_id));
        assert!(all[0].in_container);

        // 可选筛选项是 `NULLIF($n,'')::uuid IS NULL OR ...`：空串要等价于「不筛」，
        // 非空要真的筛掉。两项都验，否则写漏一个空串判断就是「筛了等于没筛」。
        let by_port = AsyncRuntimeStore::list_endpoints(
            &store,
            tenant_id,
            &atlas_domain::EndpointFilter {
                port: Some(3306),
                protocol: Some("tcp".to_string()),
                ..Default::default()
            },
            Page {
                limit: 10,
                offset: 0,
            },
        )
        .await
        .expect("filter by port + protocol");
        assert_eq!(by_port.len(), 1);

        let by_wrong_port = AsyncRuntimeStore::list_endpoints(
            &store,
            tenant_id,
            &atlas_domain::EndpointFilter {
                port: Some(22),
                ..Default::default()
            },
            Page {
                limit: 10,
                offset: 0,
            },
        )
        .await
        .expect("filter by wrong port");
        assert!(by_wrong_port.is_empty());

        // 封口的容器绑定不能算「在容器里」：`EXISTS` 必须带 `valid_to IS NULL`，
        // 否则容器换掉以后 scope 会永远停在 container。
        let mut closed = container_binding.clone();
        closed.validity.valid_to = Some(now + chrono::Duration::minutes(1));
        AsyncRuntimeStore::upsert_runtime_binding(&store, &closed)
            .await
            .expect("close container binding");
        let after_close = AsyncRuntimeStore::list_endpoints(
            &store,
            tenant_id,
            &atlas_domain::EndpointFilter::default(),
            Page {
                limit: 10,
                offset: 0,
            },
        )
        .await
        .expect("list endpoints after closing the container binding");
        assert_eq!(after_close.len(), 1);
        assert!(
            !after_close[0].in_container,
            "已封口的容器绑定不算 container"
        );
        assert_eq!(
            after_close[0].host_id,
            Some(host_id),
            "进程绑定还开着，主机照旧"
        );

        // 0021 的 `listeners` 也是 jsonb：写进去的是 JSON，读回必须是结构体。
        let software = atlas_domain::SoftwareInstance {
            instance_id: Uuid::new_v4(),
            tenant_id,
            host_id,
            anchor_kind: atlas_domain::AnchorKind::SystemdUnit,
            anchor_value: "mysqld.service".to_string(),
            current_artifact_id: None,
            identity_missing_reason: Some("probe".to_string()),
            claimed_package_name: Some("mysqld".to_string()),
            claimed_product_id: None,
            claimed_version: Some("8.0.32".to_string()),
            claimed_source: Some(atlas_domain::ClaimedSource::PathPackage),
            role: vec![atlas_domain::SoftwareRole::Middleware],
            reason: vec![atlas_domain::SoftwareReason::Listener],
            listeners: vec![atlas_domain::SoftwareListener {
                protocol: "tcp".to_string(),
                address: "0.0.0.0".to_string(),
                port: 3306,
            }],
            status: atlas_domain::FingerprintStatus::Observed,
            first_seen_at: now,
            last_seen_at: now,
            stale_at: None,
        };
        AsyncSoftwareStore::upsert_instance(&store, &software)
            .await
            .expect("insert software instance（jsonb listeners）");
        let software_rows = AsyncSoftwareStore::list_instances_for_host(
            &store,
            host_id,
            Page {
                limit: 10,
                offset: 0,
            },
        )
        .await
        .expect("list software instances");
        assert_eq!(software_rows.len(), 1);
        assert_eq!(software_rows[0].listeners, software.listeners);

        executor
            .exec_batch_async(&format!("DROP SCHEMA {schema} CASCADE"))
            .await
            .ok();
    });
}

/// 真库上的安全访问成员往返：`address_classes` 是 `text[]`。
///
/// 内存替身把值直接放结构体里，看不出 `row_to_strings` 不认 `_text` 的解码缺口。
/// 2026-12-13 的现场回归就是“手工 IP 能写、一旦有成员读就 500”，这条在真 PG 上跑
/// “写 → 读”，盯住那个解码分支。
#[test]
#[ignore = "需要真 PostgreSQL；设 WIST_ATLAS_TEST_DATABASE_URL 后加 --ignored"]
fn real_postgres_secure_access_member_round_trip() {
    let Ok(url) =
        std::env::var("WIST_ATLAS_TEST_DATABASE_URL").or_else(|_| std::env::var("DATABASE_URL"))
    else {
        eprintln!("skip: WIST_ATLAS_TEST_DATABASE_URL / DATABASE_URL 未设置");
        return;
    };

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");

    runtime.block_on(async move {
        let executor = LivePostgresExecutor::new(url)
            .await
            .expect("connect postgres");
        let schema = format!(
            "atlas_probe_{}",
            Uuid::new_v4().to_string().replace('-', "")
        );
        executor
            .exec_batch_async(&format!("CREATE SCHEMA {schema}"))
            .await
            .expect("create schema");
        executor
            .exec_batch_async(&format!("SET search_path TO {schema}"))
            .await
            .expect("set search_path");

        let store = PostgresTopologyStore::new(executor.clone());
        store.run_migrations_async().await.expect("migrations");

        let tenant_id = TenantId(Uuid::new_v4());
        let now = Utc::now();
        let unit_id = Uuid::new_v4();
        AsyncCatalogStore::upsert_secure_access_unit(
            &store,
            &SecureAccessUnit {
                unit_id,
                tenant_id,
                name: "prod-egress".to_string(),
                purpose: Some("smoke".to_string()),
                source_system: None,
                code: None,
                origin: SecureAccessUnitOrigin::Manual,
                source_business_unit_id: None,
                system_id: None,
                eval_mode: SecureAccessEvalMode::Pinned,
                state: SecureAccessUnitState::Active,
                pinned_snapshot: Some(serde_json::json!( [{
                    "addr": "192.0.2.55",
                    "family": "ipv4",
                    "address_class": "private",
                    "origin": "manual"
                }] )),
                pinned_at: Some(now),
                created_at: now,
                updated_at: now,
            },
        )
        .await
        .expect("upsert secure access unit");

        let member_id = Uuid::new_v4();
        AsyncCatalogStore::upsert_secure_access_member(
            &store,
            &SecureAccessMember {
                member_id,
                tenant_id,
                unit_id,
                target_kind: SecureAccessTargetKind::Host,
                host_id: Some(Uuid::new_v4()),
                addr: None,
                address_family: None,
                address_classes: vec![
                    SecureAccessAddressClass::Private,
                    SecureAccessAddressClass::Public,
                ],
                iface_name: Some("eth0".to_string()),
                segment_id: None,
                source: SecureAccessMemberSource::Manual,
                source_business_unit_id: None,
                state: SecureAccessMemberState::Active,
                validity: ValidityWindow {
                    valid_from: now,
                    valid_to: None,
                },
                created_at: now,
                updated_at: now,
            },
        )
        .await
        .expect("upsert secure access member");

        let members = AsyncCatalogStore::list_secure_access_members_for_unit(
            &store,
            tenant_id,
            unit_id,
            Page::default(),
        )
        .await
        .expect("list secure access members");
        assert_eq!(members.len(), 1, "开放成员应当能读回");
        assert_eq!(
            members[0].address_classes,
            vec![
                SecureAccessAddressClass::Private,
                SecureAccessAddressClass::Public
            ],
            "text[] 必须解码回枚举（row_to_strings 的 _text 分支）"
        );
        assert_eq!(members[0].iface_name.as_deref(), Some("eth0"));

        let unit = AsyncCatalogStore::get_secure_access_unit(&store, unit_id)
            .await
            .expect("get secure access unit")
            .expect("unit row");
        assert_eq!(unit.name, "prod-egress");
        assert!(unit.is_active());
        assert!(
            unit.pinned_snapshot.is_some(),
            "jsonb 快照必须能往返（写进 postgres 再读回来）"
        );
        assert!(unit.pinned_at.is_some());

        executor
            .exec_batch_async(&format!("DROP SCHEMA {schema} CASCADE"))
            .await
            .ok();
    });
}

/// 真库上的安全访问单元名称允许重复：`0030` 重放删除旧唯一索引，`0026` 不再重建。
#[test]
#[ignore = "需要真 PostgreSQL；设 WIST_ATLAS_TEST_DATABASE_URL 后加 --ignored"]
fn real_postgres_secure_access_unit_names_allow_duplicates() {
    let Ok(url) =
        std::env::var("WIST_ATLAS_TEST_DATABASE_URL").or_else(|_| std::env::var("DATABASE_URL"))
    else {
        eprintln!("skip: WIST_ATLAS_TEST_DATABASE_URL / DATABASE_URL 未设置");
        return;
    };

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");

    runtime.block_on(async move {
        let executor = LivePostgresExecutor::new(url)
            .await
            .expect("connect postgres");
        let schema = format!(
            "atlas_probe_{}",
            Uuid::new_v4().to_string().replace('-', "")
        );
        executor
            .exec_batch_async(&format!("CREATE SCHEMA {schema}"))
            .await
            .expect("create schema");
        executor
            .exec_batch_async(&format!("SET search_path TO {schema}"))
            .await
            .expect("set search_path");

        let store = PostgresTopologyStore::new(executor.clone());
        store.run_migrations_async().await.expect("migrations");

        let tenant_id = TenantId(Uuid::new_v4());
        let tenant = tenant_id.0;
        let now = Utc::now();

        // 模拟已升级的老库：手工建回旧唯一索引，再重放 0030 应当把它删掉。
        executor
            .exec_batch_async(
                "CREATE UNIQUE INDEX IF NOT EXISTS idx_secure_access_unit_name_active \
                 ON secure_access_unit (tenant_id, lower(btrim(name))) \
                 WHERE state = 'active'",
            )
            .await
            .expect("create legacy unique index");
        executor
            .exec_batch_async(crate::migrations::SECURE_ACCESS_UNIT_NAME_ALLOW_DUPLICATE_SQL)
            .await
            .expect("replay 0030");

        // 同一租户的多个同名（含空白 / 大小写变体）单元都应创建成功。
        for name in ["线上", " 线上 ", "线上"] {
            AsyncCatalogStore::upsert_secure_access_unit(
                &store,
                &SecureAccessUnit {
                    unit_id: Uuid::new_v4(),
                    tenant_id,
                    name: name.to_string(),
                    purpose: None,
                    source_system: None,
                    code: None,
                    origin: SecureAccessUnitOrigin::Manual,
                    source_business_unit_id: None,
                    system_id: None,
                    eval_mode: SecureAccessEvalMode::Pinned,
                    state: SecureAccessUnitState::Active,
                    pinned_snapshot: None,
                    pinned_at: None,
                    created_at: now,
                    updated_at: now,
                },
            )
            .await
            .expect("同名安全访问单元应当允许");
        }
        let units = AsyncCatalogStore::list_secure_access_units(
            &store,
            tenant_id,
            Page {
                limit: 50,
                offset: 0,
            },
        )
        .await
        .expect("list units");
        assert_eq!(units.len(), 3, "三个同名单元都应保留");

        // 再次重放迁移（每次启动路径）不会重建索引，也不会把重名改名。
        store
            .run_migrations_async()
            .await
            .expect("migrations replay");
        let units = AsyncCatalogStore::list_secure_access_units(
            &store,
            tenant_id,
            Page {
                limit: 50,
                offset: 0,
            },
        )
        .await
        .expect("list units after replay");
        let names: Vec<String> = units.into_iter().map(|unit| unit.name).collect();
        assert!(
            names.iter().filter(|name| name.trim() == "线上").count() == 3,
            "重放后不允许改写重名: {names:?}"
        );

        executor
            .exec_batch_async(&format!("DROP SCHEMA {schema} CASCADE"))
            .await
            .ok();
    });
}

/// 真库上的业务单元名称唯一：`0027` 的部分唯一索引继续生效。
#[test]
#[ignore = "需要真 PostgreSQL；设 WIST_ATLAS_TEST_DATABASE_URL 后加 --ignored"]
fn real_postgres_business_unit_names_are_unique() {
    let Ok(url) =
        std::env::var("WIST_ATLAS_TEST_DATABASE_URL").or_else(|_| std::env::var("DATABASE_URL"))
    else {
        eprintln!("skip: WIST_ATLAS_TEST_DATABASE_URL / DATABASE_URL 未设置");
        return;
    };

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");

    runtime.block_on(async move {
        let executor = LivePostgresExecutor::new(url)
            .await
            .expect("connect postgres");
        let schema = format!(
            "atlas_probe_{}",
            Uuid::new_v4().to_string().replace('-', "")
        );
        executor
            .exec_batch_async(&format!("CREATE SCHEMA {schema}"))
            .await
            .expect("create schema");
        executor
            .exec_batch_async(&format!("SET search_path TO {schema}"))
            .await
            .expect("set search_path");

        let store = PostgresTopologyStore::new(executor.clone());
        store.run_migrations_async().await.expect("migrations");

        let tenant_id = TenantId(Uuid::new_v4());
        let tenant = tenant_id.0;
        let early_id = Uuid::new_v4();
        let late_id = Uuid::new_v4();

        // 模拟升级前的库：同租户里已经躺着两个重名单元（只差前后空白与大小写）。
        executor
            .exec_batch_async("DROP INDEX IF EXISTS idx_business_unit_name_active")
            .await
            .expect("drop name index");
        executor
            .exec_batch_async(&format!(
                "INSERT INTO business_unit \
                 (business_unit_id, tenant_id, origin, name, state, created_at, updated_at) \
                 VALUES \
                 ('{early_id}', '{tenant}', 'manual', 'infra', 'active', \
                  '2020-01-01T00:00:00Z', '2020-01-01T00:00:00Z'), \
                 ('{late_id}', '{tenant}', 'manual', ' Infra ', 'active', \
                  '2020-01-02T00:00:00Z', '2020-01-02T00:00:00Z')"
            ))
            .await
            .expect("seed duplicate names");

        executor
            .exec_batch_async(crate::migrations::BUSINESS_UNIT_NAME_UNIQUE_SQL)
            .await
            .expect("replay 0027");

        let units = AsyncCatalogStore::list_business_units(
            &store,
            tenant_id,
            Page {
                limit: 50,
                offset: 0,
            },
        )
        .await
        .expect("list units");
        let mut names: Vec<String> = units.into_iter().map(|unit| unit.name).collect();
        names.sort();
        assert_eq!(
            names,
            vec!["Infra (2)".to_string(), "infra".to_string()],
            "保留最早的一条，其余确定性追加 (2)"
        );

        let now = Utc::now();
        let unit = |name: &str, state: BusinessUnitState| BusinessUnit {
            business_unit_id: Uuid::new_v4(),
            tenant_id,
            source_system: None,
            external_id: None,
            origin: BusinessUnitOrigin::Manual,
            parent_id: None,
            name: name.to_string(),
            state,
            created_at: now,
            updated_at: now,
        };

        let err = AsyncCatalogStore::upsert_business_unit(
            &store,
            &unit("  INFRA ", BusinessUnitState::Active),
        )
        .await
        .expect_err("重名写入应当被唯一索引拒绝");
        let text = err.to_string();
        assert!(
            text.contains("23505") || text.contains("duplicate key"),
            "错误里要有 SQLSTATE 或原文: {text}"
        );
        assert!(
            text.contains("idx_business_unit_name_active"),
            "错误里要能看出撞的是名称唯一索引: {text}"
        );

        // 退役状态不参与索引：同名退役单元可以存在。
        AsyncCatalogStore::upsert_business_unit(&store, &unit("infra", BusinessUnitState::Retired))
            .await
            .expect("退役单元不占名字");

        executor
            .exec_batch_async(&format!("DROP SCHEMA {schema} CASCADE"))
            .await
            .ok();
    });
}

/// 真库上的安全访问系统：名称唯一索引 + 单元 system_id 往返。
#[test]
#[ignore = "需要真 PostgreSQL；设 WIST_ATLAS_TEST_DATABASE_URL 后加 --ignored"]
fn real_postgres_secure_access_system_round_trip() {
    let Ok(url) =
        std::env::var("WIST_ATLAS_TEST_DATABASE_URL").or_else(|_| std::env::var("DATABASE_URL"))
    else {
        eprintln!("skip: WIST_ATLAS_TEST_DATABASE_URL / DATABASE_URL 未设置");
        return;
    };

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");

    runtime.block_on(async move {
        let executor = LivePostgresExecutor::new(url)
            .await
            .expect("connect postgres");
        let schema = format!(
            "atlas_probe_{}",
            Uuid::new_v4().to_string().replace('-', "")
        );
        executor
            .exec_batch_async(&format!("CREATE SCHEMA {schema}"))
            .await
            .expect("create schema");
        executor
            .exec_batch_async(&format!("SET search_path TO {schema}"))
            .await
            .expect("set search_path");

        let store = PostgresTopologyStore::new(executor.clone());
        store.run_migrations_async().await.expect("migrations");

        let tenant_id = TenantId(Uuid::new_v4());
        let now = Utc::now();
        let system = SecureAccessSystem {
            system_id: Uuid::new_v4(),
            tenant_id,
            name: "订单系统".to_string(),
            state: SecureAccessSystemState::Active,
            created_at: now,
            updated_at: now,
        };
        AsyncCatalogStore::upsert_secure_access_system(&store, &system)
            .await
            .expect("insert system");

        let loaded = AsyncCatalogStore::get_secure_access_system(&store, system.system_id)
            .await
            .expect("get system")
            .expect("system row");
        assert_eq!(loaded.name, "订单系统");
        assert!(loaded.is_active());
        let listed = AsyncCatalogStore::list_secure_access_systems(
            &store,
            tenant_id,
            Page {
                limit: 10,
                offset: 0,
            },
        )
        .await
        .expect("list systems");
        assert_eq!(listed.len(), 1);

        // 生效系统同名 → 23505。
        let duplicate = SecureAccessSystem {
            system_id: Uuid::new_v4(),
            ..system.clone()
        };
        let err = AsyncCatalogStore::upsert_secure_access_system(&store, &duplicate)
            .await
            .expect_err("重名系统应被唯一索引拒绝");
        let text = err.to_string();
        assert!(
            text.contains("23505") || text.contains("duplicate key"),
            "错误里要有 SQLSTATE 或原文: {text}"
        );
        assert!(
            text.contains("idx_secure_access_system_name_active"),
            "错误里要能看出撞的是系统名索引: {text}"
        );

        // 单元 system_id 往返（含空值）。
        let unit = |unit_id: Uuid, name: &str, system_id: Option<Uuid>| SecureAccessUnit {
            unit_id,
            tenant_id,
            name: name.to_string(),
            purpose: None,
            source_system: None,
            code: None,
            origin: SecureAccessUnitOrigin::Manual,
            source_business_unit_id: None,
            system_id,
            eval_mode: SecureAccessEvalMode::Pinned,
            state: SecureAccessUnitState::Active,
            pinned_snapshot: None,
            pinned_at: None,
            created_at: now,
            updated_at: now,
        };
        let attached_id = Uuid::new_v4();
        AsyncCatalogStore::upsert_secure_access_unit(
            &store,
            &unit(attached_id, "生产环境", Some(system.system_id)),
        )
        .await
        .expect("insert attached unit");
        let loose_id = Uuid::new_v4();
        AsyncCatalogStore::upsert_secure_access_unit(&store, &unit(loose_id, "临时出口", None))
            .await
            .expect("insert loose unit");
        let attached = AsyncCatalogStore::get_secure_access_unit(&store, attached_id)
            .await
            .expect("get unit")
            .expect("unit row");
        assert_eq!(attached.system_id, Some(system.system_id));
        let loose = AsyncCatalogStore::get_secure_access_unit(&store, loose_id)
            .await
            .expect("get unit")
            .expect("unit row");
        assert_eq!(loose.system_id, None);

        // 退役系统不占名字。
        let mut retired = system.clone();
        retired.state = SecureAccessSystemState::Retired;
        retired.updated_at = Utc::now();
        AsyncCatalogStore::upsert_secure_access_system(&store, &retired)
            .await
            .expect("retire system");
        AsyncCatalogStore::upsert_secure_access_system(
            &store,
            &SecureAccessSystem {
                system_id: Uuid::new_v4(),
                created_at: now,
                updated_at: now,
                ..system.clone()
            },
        )
        .await
        .expect("退役系统不占名字");

        executor
            .exec_batch_async(&format!("DROP SCHEMA {schema} CASCADE"))
            .await
            .ok();
    });
}

mod library {
    use atlas_domain::{LibraryInstance, LibraryLoadState, LibraryScanSummary};
    use chrono::Utc;

    use crate::{Page, SoftwareStore};

    use super::*;

    fn sample_library(
        host_id: Uuid,
        tenant_id: TenantId,
        now: chrono::DateTime<Utc>,
    ) -> LibraryInstance {
        LibraryInstance {
            library_id: Uuid::new_v4(),
            tenant_id,
            host_id,
            name: "libssl.so.3".to_string(),
            path: "/usr/lib/x86_64-linux-gnu/libssl.so.3".to_string(),
            real_path: "/usr/lib/x86_64-linux-gnu/libssl.so.3.0.13".to_string(),
            category: "crypto".to_string(),
            arch: Some("x86_64".to_string()),
            size_bytes: Some(733184),
            package_name: Some("libssl3t64".to_string()),
            version: Some("3.0.13-0ubuntu3.15".to_string()),
            version_source: "package".to_string(),
            loaded: LibraryLoadState::Loaded,
            loaded_process_count: Some(2),
            loaded_by: vec!["nginx".to_string(), "sshd".to_string()],
            first_seen_at: now,
            last_seen_at: now,
            stale_at: None,
        }
    }

    #[test]
    fn library_rows_round_trip_through_the_sql_shape() {
        let store = PostgresTopologyStore::new(MemoryPostgresExecutor::default());
        let tenant_id = TenantId(Uuid::new_v4());
        let host_id = Uuid::new_v4();
        let now = Utc::now();
        let library = sample_library(host_id, tenant_id, now);
        SoftwareStore::upsert_library(&store, &library).unwrap();

        let loaded = SoftwareStore::get_library(&store, library.library_id)
            .unwrap()
            .expect("按 id 取回");
        assert_eq!(loaded.name, "libssl.so.3");
        assert_eq!(
            loaded.real_path,
            "/usr/lib/x86_64-linux-gnu/libssl.so.3.0.13"
        );
        assert_eq!(loaded.category, "crypto");
        assert_eq!(loaded.loaded, LibraryLoadState::Loaded);
        assert_eq!(loaded.loaded_by, vec!["nginx", "sshd"]);
        assert_eq!(loaded.loaded_process_count, Some(2));
        assert!(loaded.stale_at.is_none());
    }

    #[test]
    fn library_scan_rows_round_trip_through_the_sql_shape() {
        let store = PostgresTopologyStore::new(MemoryPostgresExecutor::default());
        let tenant_id = TenantId(Uuid::new_v4());
        let host_id = Uuid::new_v4();
        let now = Utc::now();
        let scan = LibraryScanSummary {
            host_id,
            tenant_id,
            count: 53,
            digest: Some("sha256:abc".to_string()),
            truncated: true,
            listing_cap: Some(256),
            ldconfig_status: "ok".to_string(),
            proc_maps_status: "partial".to_string(),
            package_index_status: "missing_tool".to_string(),
            observed_at: now,
            updated_at: now,
        };
        SoftwareStore::upsert_library_scan(&store, &scan).unwrap();
        let loaded = SoftwareStore::get_library_scan(&store, host_id)
            .unwrap()
            .expect("scan");
        assert_eq!(loaded, scan);
    }

    #[test]
    fn retiring_libraries_through_sql_only_touches_this_host() {
        let store = PostgresTopologyStore::new(MemoryPostgresExecutor::default());
        let tenant_id = TenantId(Uuid::new_v4());
        let now = Utc::now();
        let host_a = Uuid::new_v4();
        let host_b = Uuid::new_v4();
        SoftwareStore::upsert_library(&store, &sample_library(host_a, tenant_id, now)).unwrap();
        SoftwareStore::upsert_library(&store, &sample_library(host_b, tenant_id, now)).unwrap();

        let seen = vec!["/usr/lib/x86_64-linux-gnu/libssl.so.3.0.13".to_string()];
        let marked = SoftwareStore::mark_libraries_stale(&store, host_a, &seen, now).unwrap();
        assert_eq!(marked, 0, "路径仍在 seen 里，不标退役");

        let marked = SoftwareStore::mark_libraries_stale(&store, host_a, &[], now).unwrap();
        assert_eq!(marked, 1);
        let a = SoftwareStore::list_libraries_for_host(&store, host_a, Page::default()).unwrap();
        assert!(a.is_empty(), "现役视图不含退役行");
        let b = SoftwareStore::list_libraries_for_host(&store, host_b, Page::default()).unwrap();
        assert_eq!(b.len(), 1);
    }
}

mod library_boundaries {
    use atlas_domain::{LibraryInstance, LibraryLoadState, LibraryScanSummary};
    use chrono::{Duration, Utc};

    use crate::{CatalogStore, Page, SoftwareStore};

    use super::*;

    fn host(tenant_id: TenantId, name: &str, stale: bool) -> atlas_domain::HostInventory {
        let now = Utc::now();
        atlas_domain::HostInventory {
            host_id: Uuid::new_v4(),
            tenant_id,
            environment_id: None,
            host_name: name.to_string(),
            machine_id: None,
            hardware_uuid: None,
            cloud_instance_id: None,
            cloud_account: None,
            os_name: None,
            os_type: None,
            os_version: None,
            arch: None,
            cloud: None,
            created_at: now,
            last_inventory_at: now,
            stale_at: stale.then_some(now),
            miss_count: 0,
            ingest_scope: None,
        }
    }

    fn library(
        host_id: Uuid,
        tenant_id: TenantId,
        name: &str,
        real_path: &str,
        now: chrono::DateTime<Utc>,
    ) -> LibraryInstance {
        LibraryInstance {
            library_id: Uuid::new_v4(),
            tenant_id,
            host_id,
            name: name.to_string(),
            path: real_path.to_string(),
            real_path: real_path.to_string(),
            category: "crypto".to_string(),
            arch: None,
            size_bytes: None,
            package_name: None,
            version: None,
            version_source: "unknown".to_string(),
            loaded: LibraryLoadState::Unknown,
            loaded_process_count: None,
            loaded_by: Vec::new(),
            first_seen_at: now,
            last_seen_at: now,
            stale_at: None,
        }
    }

    #[test]
    fn live_and_host_listings_match_sql_ordering_and_pagination() {
        let store = PostgresTopologyStore::new(MemoryPostgresExecutor::default());
        let tenant_id = TenantId(Uuid::new_v4());
        let live = host(tenant_id, "live", false);
        let retired = host(tenant_id, "retired", true);
        CatalogStore::upsert_host(&store, &live).unwrap();
        CatalogStore::upsert_host(&store, &retired).unwrap();
        let now = Utc::now();
        for (host_id, name, path) in [
            (live.host_id, "libz.so.1", "/lib/z.so.1"),
            (live.host_id, "libssl.so.3", "/lib/ssl-b.so.3"),
            (live.host_id, "libssl.so.3", "/lib/ssl-a.so.3"),
            (retired.host_id, "libssl.so.3", "/lib/ssl-a.so.3"),
        ] {
            SoftwareStore::upsert_library(&store, &library(host_id, tenant_id, name, path, now))
                .unwrap();
        }

        let host_rows =
            SoftwareStore::list_libraries_for_host(&store, live.host_id, Page::default()).unwrap();
        let ordered: Vec<(&str, &str)> = host_rows
            .iter()
            .map(|item| (item.name.as_str(), item.real_path.as_str()))
            .collect();
        assert_eq!(
            ordered,
            vec![
                ("libssl.so.3", "/lib/ssl-a.so.3"),
                ("libssl.so.3", "/lib/ssl-b.so.3"),
                ("libz.so.1", "/lib/z.so.1"),
            ]
        );
        let page = SoftwareStore::list_libraries_for_host(
            &store,
            live.host_id,
            Page {
                limit: 1,
                offset: 1,
            },
        )
        .unwrap();
        assert_eq!(page.len(), 1);
        assert_eq!(page[0].real_path, "/lib/ssl-b.so.3");

        // 跨主机视图排除退役主机。
        let all = SoftwareStore::list_live_libraries(&store, Page::default()).unwrap();
        assert_eq!(all.len(), 3);
        assert!(all.iter().all(|item| item.host_id == live.host_id));

        // 本轮只看到 z：另外两条标退役，live 列表只剩一条。
        let marked = SoftwareStore::mark_libraries_stale(
            &store,
            live.host_id,
            &["/lib/z.so.1".to_string()],
            now,
        )
        .unwrap();
        assert_eq!(marked, 2);
        let all = SoftwareStore::list_live_libraries(&store, Page::default()).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].real_path, "/lib/z.so.1");
    }

    #[test]
    fn an_out_of_order_scan_summary_is_ignored_by_the_mock_pg_store() {
        let store = PostgresTopologyStore::new(MemoryPostgresExecutor::default());
        let tenant_id = TenantId(Uuid::new_v4());
        let host_id = Uuid::new_v4();
        let newer = Utc::now();
        let older = newer - Duration::seconds(30);
        let scan = |observed_at, count, status: &str| LibraryScanSummary {
            host_id,
            tenant_id,
            count,
            digest: Some(format!("sha256:{count}")),
            truncated: false,
            listing_cap: Some(256),
            ldconfig_status: "ok".to_string(),
            proc_maps_status: status.to_string(),
            package_index_status: "ok".to_string(),
            observed_at,
            updated_at: observed_at,
        };
        SoftwareStore::upsert_library_scan(&store, &scan(newer, 54, "ok")).unwrap();
        SoftwareStore::upsert_library_scan(&store, &scan(older, 53, "partial")).unwrap();
        let loaded = SoftwareStore::get_library_scan(&store, host_id)
            .unwrap()
            .expect("scan");
        assert_eq!(loaded.count, 54);
        assert_eq!(loaded.proc_maps_status, "ok");
    }
}

#[test]
fn library_scan_upsert_guards_against_out_of_order_frames() {
    let statement = sql::UPSERT_LIBRARY_SCAN;
    assert!(statement.contains("ON CONFLICT (host_id)"));
    assert!(
        statement.contains("WHERE EXCLUDED.observed_at >= library_scan.observed_at"),
        "旧帧不能覆盖较新的扫描状态: {statement}"
    );
    assert!(sql::UPSERT_LIBRARY_INSTANCE.contains("ON CONFLICT (host_id, real_path)"));
    assert!(sql::UPSERT_LIBRARY_INSTANCE.contains("GREATEST(library_instance.last_seen_at"));
}
