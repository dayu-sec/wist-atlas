use atlas_domain::{AddressFamily, EnvironmentId, NetworkDomainKind};
use chrono::Utc;

use super::*;

#[test]
fn in_memory_store_persists_host_network_and_ingest_job() {
    let store = InMemoryTopologyStore::default();
    let tenant_id = TenantId(Uuid::new_v4());
    let host = HostInventory {
        host_id: Uuid::new_v4(),
        tenant_id,
        environment_id: Some(EnvironmentId(Uuid::new_v4())),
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
        created_at: Utc::now(),
        last_inventory_at: Utc::now(),
        stale_at: None,
        miss_count: 0,
        ingest_scope: None,
    };
    let domain = NetworkDomain {
        network_domain_id: Uuid::new_v4(),
        tenant_id,
        environment_id: None,
        external_ref: None,
        name: "default".to_string(),
        kind: NetworkDomainKind::Unknown,
        cidr: None,
        region: None,
        region_name: None,
        tags: None,
        cloud_account: None,
        stale_at: None,
        miss_count: 0,
        ingest_scope: None,
        description: None,
        created_at: Utc::now(),
        updated_at: Utc::now(),
    };
    let segment = NetworkSegment {
        network_segment_id: Uuid::new_v4(),
        tenant_id,
        network_domain_id: Some(domain.network_domain_id),
        environment_id: None,
        external_ref: None,
        name: "office".to_string(),
        cidr: Some("192.168.0.0/24".to_string()),
        gateway_ip: Some("192.168.0.1".to_string()),
        cloud_account: None,
        stale_at: None,
        miss_count: 0,
        ingest_scope: None,
        address_family: AddressFamily::Ipv4,
        region: None,
        region_name: None,
        zone: None,
        route_table_id: None,
        network_acl_id: None,
        tags: None,
        created_at: Utc::now(),
        updated_at: Utc::now(),
    };

    CatalogStore::upsert_host(&store, &host).unwrap();
    CatalogStore::upsert_network_domain(&store, &domain).unwrap();
    CatalogStore::upsert_network_segment(&store, &segment).unwrap();
    IngestStore::record_ingest_job(
        &store,
        IngestJobEntry {
            ingest_id: "ing-1".to_string(),
            tenant_id,
            source_name: "fixture".to_string(),
            source_kind: "batch_import".to_string(),
            received_at: Utc::now(),
            status: "accepted".to_string(),
            payload_ref: None,
            error: None,
        },
    )
    .unwrap();

    assert_eq!(
        CatalogStore::list_hosts(&store, tenant_id, Page::default())
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        CatalogStore::list_network_segments(&store, tenant_id, Page::default())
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
        AnchorKey, AnchorKind, ClaimedSource, FingerprintStatus, SoftwareArtifact,
        SoftwareFingerprint, SoftwareInstance, SoftwareInstanceObservation, SoftwareRole,
    };
    use chrono::{Duration, Utc};

    use crate::{Page, SoftwareStore};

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

    #[test]
    fn live_instances_exclude_rows_of_retired_hosts() {
        // 主机退役后它的软件行不会被自动标 stale（只有来了一轮新快照才会标），
        // 所以跨主机视图必须显式排除退役主机 —— 否则关机/下线的机器一直算进“机器数”。
        let store = InMemoryTopologyStore::default();
        let tenant_id = TenantId(Uuid::new_v4());
        let live = host(tenant_id, "live-01", false);
        let retired = host(tenant_id, "retired-01", true);
        crate::CatalogStore::upsert_host(&store, &live).unwrap();
        crate::CatalogStore::upsert_host(&store, &retired).unwrap();
        for host_id in [live.host_id, retired.host_id] {
            SoftwareStore::upsert_instance(&store, &instance(host_id, tenant_id, Uuid::new_v4()))
                .unwrap();
        }

        let rows = SoftwareStore::list_live_instances(&store, Page::default()).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].host_id, live.host_id);
    }

    fn instance(host_id: Uuid, tenant_id: TenantId, instance_id: Uuid) -> SoftwareInstance {
        let now = Utc::now();
        SoftwareInstance {
            instance_id,
            tenant_id,
            host_id,
            anchor_kind: AnchorKind::SystemdUnit,
            anchor_value: "nginx.service".to_string(),
            current_artifact_id: Some("sha256:aaaa".to_string()),
            identity_missing_reason: None,
            claimed_package_name: Some("nginx".to_string()),
            claimed_product_id: Some("nginx/nginx".to_string()),
            claimed_version: Some("1.24".to_string()),
            claimed_source: Some(ClaimedSource::PathPackage),
            role: vec![SoftwareRole::Middleware],
            reason: vec![atlas_domain::SoftwareReason::Listener],
            listeners: Vec::new(),
            status: FingerprintStatus::Observed,
            first_seen_at: now,
            last_seen_at: now,
            stale_at: None,
        }
    }

    #[test]
    fn upserting_by_anchor_keeps_the_first_instance_id() {
        // 中心按 anchor 归并，agentd 每轮都可能带一个新建的 id。
        // 如果归并时把 id 换掉，观测时间线与路径明细就会挂在一个不存在的实例上。
        let store = InMemoryTopologyStore::default();
        let tenant_id = TenantId(Uuid::new_v4());
        let host_id = Uuid::new_v4();
        let first_id = Uuid::new_v4();

        SoftwareStore::upsert_instance(&store, &instance(host_id, tenant_id, first_id)).unwrap();

        let mut upgraded = instance(host_id, tenant_id, Uuid::new_v4());
        upgraded.current_artifact_id = Some("sha256:bbbb".to_string());
        upgraded.claimed_version = Some("1.25".to_string());
        SoftwareStore::upsert_instance(&store, &upgraded).unwrap();

        let rows =
            SoftwareStore::list_instances_for_host(&store, host_id, Page::default()).unwrap();
        assert_eq!(rows.len(), 1, "同一个部署位只能有一行");
        assert_eq!(rows[0].instance_id, first_id, "instance_id 必须保留");
        assert_eq!(
            rows[0].current_artifact_id.as_deref(),
            Some("sha256:bbbb"),
            "内容要更新到最新一轮"
        );
    }

    #[test]
    fn listeners_survive_a_round_trip() {
        // `listeners` 是 JSONB 列：写进去的是序列化字符串，读出来必须还原成结构体。
        // 内存替身按列序解码，这里是「写参数顺序 == 读列序」的最短回路。
        let store = InMemoryTopologyStore::default();
        let tenant_id = TenantId(Uuid::new_v4());
        let host_id = Uuid::new_v4();

        let mut row = instance(host_id, tenant_id, Uuid::new_v4());
        row.listeners = vec![
            atlas_domain::SoftwareListener {
                protocol: "tcp".to_string(),
                address: "0.0.0.0".to_string(),
                port: 80,
            },
            atlas_domain::SoftwareListener {
                protocol: "udp".to_string(),
                address: "127.0.0.1".to_string(),
                port: 53,
            },
        ];
        SoftwareStore::upsert_instance(&store, &row).unwrap();

        let rows =
            SoftwareStore::list_instances_for_host(&store, host_id, Page::default()).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].listeners, row.listeners);
    }

    #[test]
    fn retiring_marks_only_the_anchors_missing_from_this_round() {
        let store = InMemoryTopologyStore::default();
        let tenant_id = TenantId(Uuid::new_v4());
        let host_id = Uuid::new_v4();

        SoftwareStore::upsert_instance(&store, &instance(host_id, tenant_id, Uuid::new_v4()))
            .unwrap();
        let mut other = instance(host_id, tenant_id, Uuid::new_v4());
        other.anchor_value = "postgresql@16-main.service".to_string();
        SoftwareStore::upsert_instance(&store, &other).unwrap();

        // 本轮只看到 nginx：postgres 该退役，nginx 不该。
        let seen = vec![AnchorKey::new(AnchorKind::SystemdUnit, "nginx.service")];
        let marked =
            SoftwareStore::mark_instances_stale(&store, host_id, &seen, Utc::now()).unwrap();
        assert_eq!(marked, 1);

        let live =
            SoftwareStore::list_instances_for_host(&store, host_id, Page::default()).unwrap();
        assert_eq!(live.len(), 1);
        assert_eq!(live[0].anchor_value, "nginx.service");

        // 退役行不删：历史要查得到。
        let retired = SoftwareStore::get_instance_by_anchor(
            &store,
            host_id,
            &AnchorKey::new(AnchorKind::SystemdUnit, "postgresql@16-main.service"),
        )
        .unwrap()
        .expect("退役行应保留");
        assert!(!retired.is_live());
    }

    #[test]
    fn seeing_an_instance_again_revives_it() {
        let store = InMemoryTopologyStore::default();
        let tenant_id = TenantId(Uuid::new_v4());
        let host_id = Uuid::new_v4();
        SoftwareStore::upsert_instance(&store, &instance(host_id, tenant_id, Uuid::new_v4()))
            .unwrap();

        SoftwareStore::mark_instances_stale(&store, host_id, &[], Utc::now()).unwrap();
        assert_eq!(
            SoftwareStore::list_instances_for_host(&store, host_id, Page::default())
                .unwrap()
                .len(),
            0
        );

        // 下一轮又出现了：复活（stale_at 由 upsert 带回来，这里是 None）。
        SoftwareStore::upsert_instance(&store, &instance(host_id, tenant_id, Uuid::new_v4()))
            .unwrap();
        assert_eq!(
            SoftwareStore::list_instances_for_host(&store, host_id, Page::default())
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn observations_are_deduped_and_returned_newest_first() {
        let store = InMemoryTopologyStore::default();
        let instance_id = Uuid::new_v4();
        let now = Utc::now();
        let older = SoftwareInstanceObservation {
            instance_id,
            artifact_id: "sha256:old".to_string(),
            observed_at: now - Duration::hours(2),
            version_running: Some("1.23".to_string()),
            version_installed: Some("1.24".to_string()),
        };
        let newer = SoftwareInstanceObservation {
            instance_id,
            artifact_id: "sha256:new".to_string(),
            observed_at: now,
            version_running: Some("1.24".to_string()),
            version_installed: Some("1.24".to_string()),
        };
        SoftwareStore::record_observation(&store, &older).unwrap();
        SoftwareStore::record_observation(&store, &newer).unwrap();
        // 重投同一帧不能多出一行。
        SoftwareStore::record_observation(&store, &newer).unwrap();

        let rows =
            SoftwareStore::list_observations_for_instance(&store, instance_id, Page::default())
                .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].artifact_id, "sha256:new");
        // 升级没重启那一轮：跑 1.23、装 1.24。
        assert_eq!(rows[1].version_running.as_deref(), Some("1.23"));
        assert_eq!(rows[1].version_installed.as_deref(), Some("1.24"));
    }

    #[test]
    fn fingerprint_keeps_the_first_seen_time() {
        let store = InMemoryTopologyStore::default();
        let tenant_id = TenantId(Uuid::new_v4());
        let host_id = Uuid::new_v4();
        let now = Utc::now();
        let mut row = SoftwareFingerprint {
            tenant_id,
            host_id,
            artifact_id: "sha256:aaaa".to_string(),
            size_bytes: 1024,
            build_id: None,
            first_seen_at: now - Duration::days(3),
            last_seen_at: now - Duration::days(3),
        };
        SoftwareStore::upsert_fingerprint(&store, &row).unwrap();

        row.last_seen_at = now;
        SoftwareStore::upsert_fingerprint(&store, &row).unwrap();

        let rows =
            SoftwareStore::list_fingerprints_for_host(&store, host_id, Page::default()).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].first_seen_at,
            now - Duration::days(3),
            "第一次见到的时间是事实，不能被后来的轮次覆盖"
        );
        assert_eq!(rows[0].last_seen_at, now);
    }

    #[test]
    fn artifacts_are_keyed_by_content_not_by_name() {
        let store = InMemoryTopologyStore::default();
        let artifact = SoftwareArtifact {
            artifact_id: SoftwareArtifact::content_id("aaaa"),
            sha256: "aaaa".to_string(),
            artifact_kind: atlas_domain::ArtifactKind::Executable,
            version_id: None,
            size_bytes: Some(1572864),
            build_id: None,
            package_manager: Some("dpkg".to_string()),
            package_name: Some("nginx".to_string()),
            purl: None,
            interpreter_artifact_id: None,
            coordinate: Some(atlas_domain::ArtifactCoordinate {
                distro_id: Some("alpine".to_string()),
                distro_version: Some("3.20".to_string()),
                ..Default::default()
            }),
            first_seen_at: None,
            last_seen_at: None,
        };
        SoftwareStore::upsert_artifact(&store, &artifact).unwrap();
        let loaded = SoftwareStore::get_artifact(&store, "sha256:aaaa")
            .unwrap()
            .expect("按内容寻址取回");
        assert_eq!(loaded.artifact_id, "sha256:aaaa");
        assert_eq!(
            loaded
                .coordinate
                .and_then(|value| value.distro_id)
                .as_deref(),
            Some("alpine")
        );
    }
}

#[test]
fn ingest_stats_counts_only_jobs_inside_the_window() {
    let store = InMemoryTopologyStore::default();
    let tenant_id = TenantId(Uuid::new_v4());
    let other = TenantId(Uuid::new_v4());
    let now = Utc::now();

    for (id, owner, age_minutes, status) in [
        ("ing-now", tenant_id, 1, "accepted"),
        ("ing-old", tenant_id, 120, "accepted"),
        ("ing-else", other, 1, "accepted"),
        // 失败 / 未完成也落行（排障证据），但不算「收到数据」。
        ("ing-failed", tenant_id, 1, "failed"),
        ("ing-pending", tenant_id, 1, "pending"),
    ] {
        IngestStore::record_ingest_job(
            &store,
            IngestJobEntry {
                ingest_id: id.to_string(),
                tenant_id: owner,
                source_name: "fixture".to_string(),
                source_kind: "batch_import".to_string(),
                received_at: now - chrono::Duration::minutes(age_minutes),
                status: status.to_string(),
                payload_ref: None,
                error: None,
            },
        )
        .unwrap();
    }

    let stats =
        IngestStore::ingest_stats(&store, tenant_id, now - chrono::Duration::hours(1)).unwrap();
    assert_eq!(
        stats.received, 1,
        "窗口外、别的租户、以及 failed / pending 的行都不算"
    );
    assert!(
        stats.last_received_at.is_some(),
        "最后一条时间要看板用来分「没数据」和「断了」"
    );
}

#[test]
fn last_seen_fields_never_move_backwards() {
    // 乱序快照 / 补发历史时，「最后一次看到」不能倒流（对齐 SQL 的 GREATEST）。
    let store = InMemoryTopologyStore::default();
    let tenant_id = TenantId(Uuid::new_v4());
    let host_id = Uuid::new_v4();
    let later = Utc::now();
    let earlier = later - chrono::Duration::hours(2);

    let host = HostInventory {
        host_id,
        tenant_id,
        environment_id: None,
        host_name: "node-30".to_string(),
        machine_id: None,
        hardware_uuid: None,
        cloud_instance_id: None,
        cloud_account: None,
        os_name: None,
        os_type: None,
        os_version: None,
        arch: None,
        cloud: None,
        created_at: earlier,
        last_inventory_at: later,
        stale_at: None,
        miss_count: 0,
        ingest_scope: None,
    };
    CatalogStore::upsert_host(&store, &host).unwrap();
    CatalogStore::upsert_host(
        &store,
        &HostInventory {
            last_inventory_at: earlier,
            ..host.clone()
        },
    )
    .unwrap();
    let stored = CatalogStore::get_host(&store, host_id)
        .unwrap()
        .expect("host");
    assert_eq!(stored.last_inventory_at, later, "最后盘点时间不能倒流");

    let process = ProcessRuntimeState {
        process_id: Uuid::new_v4(),
        tenant_id,
        host_id,
        container_id: None,
        external_ref: None,
        pid: 42,
        executable: "/usr/sbin/sshd".to_string(),
        command_line: None,
        process_state: None,
        memory_rss_kib: None,
        started_at: earlier,
        observed_at: atlas_domain::ObservedAt(later),
        stale_at: None,
        ingest_scope: None,
        identity: None,
        ppid: None,
        account: None,
        start_time: None,
        extended_fact_observed_at: None,
        extended_fact_command_id: None,
    };
    RuntimeStore::upsert_process_runtime_state(&store, &process).unwrap();
    RuntimeStore::upsert_process_runtime_state(
        &store,
        &ProcessRuntimeState {
            observed_at: atlas_domain::ObservedAt(earlier),
            ..process.clone()
        },
    )
    .unwrap();
    let stored = RuntimeStore::list_process_runtime_states(&store, host_id, Page::default())
        .unwrap()
        .remove(0);
    assert_eq!(stored.observed_at.0, later, "最近观测时间不能倒流");

    let instance = ServiceInstance {
        instance_id: Uuid::new_v4(),
        tenant_id,
        service_id: Uuid::new_v4(),
        workload_id: None,
        started_at: earlier,
        ended_at: None,
        last_seen_at: later,
    };
    RuntimeStore::upsert_service_instance(&store, &instance).unwrap();
    RuntimeStore::upsert_service_instance(
        &store,
        &ServiceInstance {
            last_seen_at: earlier,
            ..instance.clone()
        },
    )
    .unwrap();
    let stored = RuntimeStore::get_service_instance(&store, instance.instance_id)
        .unwrap()
        .expect("instance");
    assert_eq!(stored.last_seen_at, later, "实例最后看到时间不能倒流");
}

#[test]
fn process_identity_is_preserved_when_a_later_payload_omits_it() {
    let store = InMemoryTopologyStore::default();
    let tenant_id = TenantId(Uuid::new_v4());
    let host_id = Uuid::new_v4();
    let process_id = Uuid::new_v4();
    let now = Utc::now();
    let process = |identity: Option<&str>| ProcessRuntimeState {
        process_id,
        tenant_id,
        host_id,
        container_id: None,
        external_ref: None,
        pid: 231,
        executable: "/usr/sbin/sshd".to_string(),
        command_line: None,
        process_state: None,
        memory_rss_kib: None,
        started_at: now,
        observed_at: atlas_domain::ObservedAt(now),
        stale_at: None,
        ingest_scope: None,
        identity: identity.map(str::to_string),
        ppid: None,
        account: None,
        start_time: None,
        extended_fact_observed_at: None,
        extended_fact_command_id: None,
    };
    RuntimeStore::upsert_process_runtime_state(&store, &process(Some("ps_lstart:abc"))).unwrap();
    // 对齐 SQL 的 COALESCE：新写入没带 identity 时不能把已有匹配键抹掉。
    RuntimeStore::upsert_process_runtime_state(&store, &process(None)).unwrap();
    let stored = RuntimeStore::list_process_runtime_states(&store, host_id, Page::default())
        .unwrap()
        .remove(0);
    assert_eq!(stored.identity.as_deref(), Some("ps_lstart:abc"));
}

#[test]
fn process_extended_fact_keeps_the_newest_observation_and_lists_by_host() {
    let store = InMemoryTopologyStore::default();
    let tenant_id = TenantId(Uuid::new_v4());
    let host_id = Uuid::new_v4();
    let process_id = Uuid::new_v4();
    let earlier = Utc::now() - chrono::Duration::minutes(10);
    let later = Utc::now();

    let fact = |observed_at| atlas_domain::ProcessExtendedFact {
        process_id,
        tenant_id,
        host_id,
        pid: 231,
        identity: "ps_lstart:abc".to_string(),
        executable: "/usr/sbin/sshd".to_string(),
        ppid: Some(1),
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

    RuntimeStore::upsert_process_extended_fact(&store, &fact(later)).unwrap();
    // 迟到的旧调查事实不能覆盖新事实。
    let mut old = fact(earlier);
    old.ppid = Some(2);
    RuntimeStore::upsert_process_extended_fact(&store, &old).unwrap();

    let stored =
        RuntimeStore::list_process_extended_facts_for_host(&store, host_id, Page::default())
            .unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].ppid, Some(1));
    assert_eq!(stored[0].observed_at.0, later);
    assert_eq!(
        stored[0].account.as_ref().and_then(|a| a.name.as_deref()),
        Some("root")
    );

    // 更新的事实可以覆盖旧的（>= 才生效）。
    let newest = later + chrono::Duration::minutes(1);
    let mut newer = fact(newest);
    newer.ppid = Some(3);
    RuntimeStore::upsert_process_extended_fact(&store, &newer).unwrap();
    let stored =
        RuntimeStore::list_process_extended_facts_for_host(&store, host_id, Page::default())
            .unwrap();
    assert_eq!(stored[0].ppid, Some(3));
    assert_eq!(stored[0].observed_at.0, newest);

    // 换一台主机取不到它。
    let other =
        RuntimeStore::list_process_extended_facts_for_host(&store, Uuid::new_v4(), Page::default())
            .unwrap();
    assert!(other.is_empty());
}

#[test]
fn a_closed_binding_keeps_its_window_when_old_evidence_replays() {
    let store = InMemoryTopologyStore::default();
    let instance_id = Uuid::new_v4();
    let process_id = Uuid::new_v4();
    let binding_id = Uuid::new_v4();
    let first = Utc::now();
    let closed_at = first + chrono::Duration::hours(1);

    let binding = |valid_from, valid_to| RuntimeBinding {
        binding_id,
        instance_id,
        object_type: atlas_domain::RuntimeObjectType::Process,
        object_id: process_id,
        scope: atlas_domain::BindingScope::Observed,
        confidence: atlas_domain::Confidence::High,
        source: "runtime_probe".to_string(),
        validity: atlas_domain::ValidityWindow {
            valid_from,
            valid_to,
        },
        created_at: first,
        updated_at: first,
    };

    // [first, closed_at) 这一段已经收尾。
    RuntimeStore::upsert_runtime_binding(&store, &binding(first, None)).unwrap();
    RuntimeStore::upsert_runtime_binding(&store, &binding(first, Some(closed_at))).unwrap();

    // 迟到的旧证据（观测时刻落在窗口内）：不能把已收尾的窗口重新打开。
    let replayed = first + chrono::Duration::minutes(30);
    RuntimeStore::upsert_runtime_binding(&store, &binding(replayed, None)).unwrap();
    let kept = RuntimeStore::get_runtime_binding(&store, binding_id)
        .unwrap()
        .expect("binding row");
    assert_eq!(
        kept.validity.valid_to,
        Some(closed_at),
        "迟到的旧证据不能重开已收尾的窗口"
    );
    assert_eq!(kept.validity.valid_from, first, "同一段历史保留最早起点");

    // 更早的旧证据只能把起点往前补，不能让窗口变短。
    let earlier = first - chrono::Duration::minutes(10);
    RuntimeStore::upsert_runtime_binding(&store, &binding(earlier, None)).unwrap();
    let kept = RuntimeStore::get_runtime_binding(&store, binding_id)
        .unwrap()
        .expect("binding row");
    assert_eq!(kept.validity.valid_to, Some(closed_at));
    assert_eq!(kept.validity.valid_from, earlier);

    // 真正的新一轮（不早于旧终点）：重开，起点重新计。
    let reopened_at = closed_at + chrono::Duration::minutes(5);
    RuntimeStore::upsert_runtime_binding(&store, &binding(reopened_at, None)).unwrap();
    let reopened = RuntimeStore::get_runtime_binding(&store, binding_id)
        .unwrap()
        .expect("binding row");
    assert_eq!(reopened.validity.valid_from, reopened_at);
    assert!(reopened.validity.valid_to.is_none());
}

/// 养一条完整的端点台账链路：主机 → 进程 → 服务 → 实例 → 绑定 → 端点。
struct SeededEndpoint {
    host_id: Uuid,
    service_id: Uuid,
    instance_id: Uuid,
    /// 只在 `in_container` 时存在，留给测试把它封口。
    container_binding: Option<RuntimeBinding>,
}

fn seed_endpoint(
    store: &InMemoryTopologyStore,
    tenant_id: TenantId,
    host_name: &str,
    service_name: &str,
    port: i32,
    in_container: bool,
    now: chrono::DateTime<Utc>,
) -> SeededEndpoint {
    let host_id = Uuid::new_v4();
    CatalogStore::upsert_host(
        store,
        &HostInventory {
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
        },
    )
    .unwrap();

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
    let process_binding = binding(atlas_domain::RuntimeObjectType::Process, process_id);
    RuntimeStore::upsert_runtime_binding(store, &process_binding).unwrap();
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

    SeededEndpoint {
        host_id,
        service_id,
        instance_id,
        container_binding,
    }
}

#[test]
fn endpoint_ledger_resolves_service_and_host_and_filters() {
    let store = InMemoryTopologyStore::default();
    let tenant_id = TenantId(Uuid::new_v4());
    let now = Utc::now();
    let web = seed_endpoint(&store, tenant_id, "web-01", "sshd", 22, false, now);
    let db = seed_endpoint(&store, tenant_id, "db-01", "mysqld", 3306, true, now);
    let mysql_service = db.service_id;
    let (web, db) = (web.host_id, db.host_id);

    let all = RuntimeStore::list_endpoints(
        &store,
        tenant_id,
        &atlas_domain::EndpointFilter::default(),
        Page::default(),
    )
    .unwrap();
    assert_eq!(all.len(), 2, "{all:?}");
    // 与 SQL 的 ORDER BY host_id 对齐：web/db 的 uuid 顺序决定谁在前。
    let mysqld = all
        .iter()
        .find(|entry| entry.service_name == "mysqld")
        .expect("mysqld endpoint");
    assert_eq!(mysqld.host_id, Some(db));
    assert!(mysqld.in_container);
    let sshd = all
        .iter()
        .find(|entry| entry.service_name == "sshd")
        .expect("sshd endpoint");
    assert_eq!(sshd.host_id, Some(web));
    assert!(!sshd.in_container);

    let by_host = RuntimeStore::list_endpoints(
        &store,
        tenant_id,
        &atlas_domain::EndpointFilter {
            host_id: Some(web),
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
            service_id: Some(mysql_service),
            ..Default::default()
        },
        Page::default(),
    )
    .unwrap();
    assert_eq!(by_service.len(), 1);
    assert_eq!(by_service[0].host_id, Some(db));

    // 端点关掉后不再进台账（历史行仍在库里）。
    RuntimeStore::close_instance_endpoint(&store, by_host[0].endpoint.endpoint_id, now).unwrap();
    let after_close = RuntimeStore::list_endpoints(
        &store,
        tenant_id,
        &atlas_domain::EndpointFilter::default(),
        Page::default(),
    )
    .unwrap();
    assert_eq!(after_close.len(), 1);
    assert_eq!(after_close[0].service_name, "mysqld");

    // 租户隔离：别的租户看不到。
    let other = RuntimeStore::list_endpoints(
        &store,
        TenantId(Uuid::new_v4()),
        &atlas_domain::EndpointFilter::default(),
        Page::default(),
    )
    .unwrap();
    assert!(other.is_empty());
}

#[test]
fn endpoint_ledger_ignores_closed_bindings() {
    // 绑定是带有效期的历史：容器换掉以后旧行不删、只封口。台账若不过滤
    // `valid_to`，`scope` 会永远停在 container，而主机也会从「已失效的归属」里取。
    let store = InMemoryTopologyStore::default();
    let tenant_id = TenantId(Uuid::new_v4());
    let now = Utc::now();
    let seeded = seed_endpoint(&store, tenant_id, "db-01", "mysqld", 3306, true, now);
    let mut container = seeded.container_binding.clone().expect("container binding");
    container.validity.valid_to = Some(now + chrono::Duration::minutes(1));
    RuntimeStore::upsert_runtime_binding(&store, &container).unwrap();

    let rows = RuntimeStore::list_endpoints(
        &store,
        tenant_id,
        &atlas_domain::EndpointFilter::default(),
        Page::default(),
    )
    .unwrap();
    assert_eq!(rows.len(), 1);
    assert!(!rows[0].in_container, "已封口的容器绑定不算 container");
    assert_eq!(
        rows[0].host_id,
        Some(seeded.host_id),
        "进程绑定还开着，主机归属照旧"
    );
    // 端点本身没关：它仍是一个在听的端口。
    assert_eq!(rows[0].endpoint.instance_id, seeded.instance_id);
}

#[test]
fn endpoint_ledger_pages_over_a_stable_order() {
    // 分页错位在列表上看起来就像「少了一条 / 重复一条」。顺序必须对同一批数据稳定，
    // 且 `limit/offset` 是同一个顺序上的窗口，不是各自排一次。
    let store = InMemoryTopologyStore::default();
    let tenant_id = TenantId(Uuid::new_v4());
    let now = Utc::now();
    for (service, port) in [("sshd", 22), ("httpd", 80), ("httpsd", 443)] {
        seed_endpoint(&store, tenant_id, "host-01", service, port, false, now);
    }

    let all = RuntimeStore::list_endpoints(
        &store,
        tenant_id,
        &atlas_domain::EndpointFilter::default(),
        Page {
            limit: 10,
            offset: 0,
        },
    )
    .unwrap();
    assert_eq!(all.len(), 3);
    let ids: Vec<Uuid> = all.iter().map(|entry| entry.endpoint.endpoint_id).collect();

    let page = RuntimeStore::list_endpoints(
        &store,
        tenant_id,
        &atlas_domain::EndpointFilter::default(),
        Page {
            limit: 2,
            offset: 1,
        },
    )
    .unwrap();
    let page_ids: Vec<Uuid> = page
        .iter()
        .map(|entry| entry.endpoint.endpoint_id)
        .collect();
    assert_eq!(
        page_ids,
        ids[1..3].to_vec(),
        "offset 必须是同一顺序上的窗口"
    );
}

#[test]
fn in_memory_store_keeps_business_units_and_active_memberships() {
    use atlas_domain::{
        BusinessMembership, BusinessTargetKind, BusinessUnit, BusinessUnitOrigin,
        BusinessUnitState, Confidence, MembershipSource, ValidityWindow,
    };

    let store = InMemoryTopologyStore::default();
    let tenant_id = TenantId(Uuid::new_v4());
    let now = Utc::now();
    let unit = BusinessUnit {
        business_unit_id: Uuid::new_v4(),
        tenant_id,
        source_system: None,
        external_id: Some("bu-1".to_string()),
        origin: BusinessUnitOrigin::Manual,
        parent_id: None,
        name: "电商事业部".to_string(),
        state: BusinessUnitState::Active,
        created_at: now,
        updated_at: now,
    };
    CatalogStore::upsert_business_unit(&store, &unit).unwrap();

    let target_id = Uuid::new_v4();
    let membership = BusinessMembership {
        membership_id: Uuid::new_v4(),
        tenant_id,
        business_unit_id: unit.business_unit_id,
        target_kind: BusinessTargetKind::Host,
        target_id,
        source: MembershipSource::Manual,
        source_system: None,
        confidence: Confidence::High,
        is_primary: true,
        allocation_weight: None,
        derived_from_kind: None,
        derived_from_id: None,
        rule: None,
        validity: ValidityWindow {
            valid_from: now,
            valid_to: None,
        },
        created_at: now,
        updated_at: now,
    };
    CatalogStore::upsert_business_membership(&store, &membership).unwrap();

    let units = CatalogStore::list_business_units(&store, tenant_id, Page::default()).unwrap();
    assert_eq!(units.len(), 1);
    assert_eq!(units[0].external_id.as_deref(), Some("bu-1"));

    let active = CatalogStore::list_active_business_memberships_for_target(
        &store,
        tenant_id,
        BusinessTargetKind::Host,
        target_id,
    )
    .unwrap();
    assert_eq!(active.len(), 1);
    assert!(active[0].is_cost_bearing());

    // 关闭后不再出现在 active 列表，但历史行还在。
    let mut closed = membership.clone();
    closed.validity.valid_to = Some(now);
    CatalogStore::upsert_business_membership(&store, &closed).unwrap();
    assert!(
        CatalogStore::list_active_business_memberships_for_target(
            &store,
            tenant_id,
            BusinessTargetKind::Host,
            target_id,
        )
        .unwrap()
        .is_empty()
    );
    // 列表只返回当前生效的；关闭后不在列表里，但按 id 还能取到历史行。
    assert!(
        CatalogStore::list_business_memberships(&store, tenant_id, Page::default())
            .unwrap()
            .is_empty()
    );
    assert!(
        CatalogStore::get_business_membership(&store, membership.membership_id)
            .unwrap()
            .is_some()
    );
}

/// 每次调用给一个唯一名称：名称在同租户内唯一（0027），旧用例会一次建多行。
fn next_business_unit_name() -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(1);
    format!("单元-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

fn business_unit_row(tenant_id: TenantId, external_id: Option<&str>) -> atlas_domain::BusinessUnit {
    let now = Utc::now();
    atlas_domain::BusinessUnit {
        business_unit_id: Uuid::new_v4(),
        tenant_id,
        source_system: None,
        external_id: external_id.map(str::to_string),
        origin: atlas_domain::BusinessUnitOrigin::Manual,
        parent_id: None,
        name: next_business_unit_name(),
        state: atlas_domain::BusinessUnitState::Active,
        created_at: now,
        updated_at: now,
    }
}

fn membership_row(
    tenant_id: TenantId,
    business_unit_id: Uuid,
    target_id: Uuid,
    primary: bool,
) -> atlas_domain::BusinessMembership {
    let now = Utc::now();
    atlas_domain::BusinessMembership {
        membership_id: Uuid::new_v4(),
        tenant_id,
        business_unit_id,
        target_kind: atlas_domain::BusinessTargetKind::Host,
        target_id,
        source: atlas_domain::MembershipSource::Manual,
        source_system: None,
        confidence: atlas_domain::Confidence::High,
        is_primary: primary,
        allocation_weight: None,
        derived_from_kind: None,
        derived_from_id: None,
        rule: None,
        validity: atlas_domain::ValidityWindow {
            valid_from: now,
            valid_to: None,
        },
        created_at: now,
        updated_at: now,
    }
}

/// 内存存储也要遵守 Postgres 的唯一索引，否则 API 测试在两种后端上语义不同。
#[test]
fn external_id_is_unique_per_tenant_in_memory_store() {
    let store = InMemoryTopologyStore::default();
    let tenant_id = TenantId(Uuid::new_v4());

    let first = business_unit_row(tenant_id, Some("bu-1"));
    CatalogStore::upsert_business_unit(&store, &first).unwrap();

    let duplicate = business_unit_row(tenant_id, Some("bu-1"));
    let err = CatalogStore::upsert_business_unit(&store, &duplicate).unwrap_err();
    assert!(crate::is_conflict(&err), "{err}");

    // 另一个租户可以用同一个 external_id（作用域是 tenant + source_system）。
    let other_tenant = business_unit_row(TenantId(Uuid::new_v4()), Some("bu-1"));
    CatalogStore::upsert_business_unit(&store, &other_tenant).unwrap();

    // 没有 external_id 的手工单元不限 external_id（名称仍由 0027 约束）。
    CatalogStore::upsert_business_unit(&store, &business_unit_row(tenant_id, None)).unwrap();
    CatalogStore::upsert_business_unit(&store, &business_unit_row(tenant_id, None)).unwrap();
}

#[test]
fn memory_store_rejects_two_active_primaries_for_one_target() {
    let store = InMemoryTopologyStore::default();
    let tenant_id = TenantId(Uuid::new_v4());
    let unit_a = business_unit_row(tenant_id, None);
    let unit_b = business_unit_row(tenant_id, None);
    CatalogStore::upsert_business_unit(&store, &unit_a).unwrap();
    CatalogStore::upsert_business_unit(&store, &unit_b).unwrap();
    let target_id = Uuid::new_v4();

    CatalogStore::upsert_business_membership(
        &store,
        &membership_row(tenant_id, unit_a.business_unit_id, target_id, true),
    )
    .unwrap();
    let err = CatalogStore::upsert_business_membership(
        &store,
        &membership_row(tenant_id, unit_b.business_unit_id, target_id, true),
    )
    .unwrap_err();
    assert!(crate::is_conflict(&err), "{err}");

    // 非 primary 的第二个归属是允许的（N:N + 单 primary）。
    CatalogStore::upsert_business_membership(
        &store,
        &membership_row(tenant_id, unit_b.business_unit_id, target_id, false),
    )
    .unwrap();
}

#[test]
fn memory_store_rejects_a_second_open_membership_for_the_same_unit() {
    let store = InMemoryTopologyStore::default();
    let tenant_id = TenantId(Uuid::new_v4());
    let unit = business_unit_row(tenant_id, None);
    CatalogStore::upsert_business_unit(&store, &unit).unwrap();
    let target_id = Uuid::new_v4();

    let open = membership_row(tenant_id, unit.business_unit_id, target_id, false);
    CatalogStore::upsert_business_membership(&store, &open).unwrap();
    let err = CatalogStore::upsert_business_membership(
        &store,
        &membership_row(tenant_id, unit.business_unit_id, target_id, false),
    )
    .unwrap_err();
    assert!(crate::is_conflict(&err), "{err}");

    // 关掉后再建新的 active 行是允许的（历史保留）：关闭必须复用原 membership_id。
    let mut closed = open.clone();
    closed.validity.valid_to = Some(closed.updated_at);
    CatalogStore::upsert_business_membership(&store, &closed).unwrap();
    CatalogStore::upsert_business_membership(
        &store,
        &membership_row(tenant_id, unit.business_unit_id, target_id, false),
    )
    .unwrap();
}

/// 主机 → 服务实例的回查必须覆盖容器绑定：容器里跑的服务（k8s 工作负载）
/// 只挂在 Container 上，只认 Process 会让它们在主机视图里整片消失。
#[test]
fn host_instance_lookup_includes_container_bindings() {
    use atlas_domain::{
        Confidence, ContainerRuntime, RuntimeBinding, RuntimeObjectType, RuntimeType,
        ValidityWindow,
    };

    let store = InMemoryTopologyStore::default();
    let tenant_id = TenantId(Uuid::new_v4());
    let now = Utc::now();
    let host_id = Uuid::new_v4();
    CatalogStore::upsert_host(
        &store,
        &atlas_domain::HostInventory {
            host_id,
            tenant_id,
            environment_id: None,
            host_name: "node-k8s".to_string(),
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
    .unwrap();

    let container_id = Uuid::new_v4();
    RuntimeStore::upsert_container_runtime(
        &store,
        &ContainerRuntime {
            container_id,
            tenant_id,
            pod_id: None,
            host_id,
            runtime_type: RuntimeType::Containerd,
            runtime_namespace: Some("k8s.io".to_string()),
            container_name: Some("nginx".to_string()),
            image_ref: Some("nginx:1.27".to_string()),
            started_at: None,
            last_seen_at: now,
            external_ref: Some("3f2c9f3c1b8e".to_string()),
            pod_uid: Some("pod-uid-nginx".to_string()),
            pod_name: Some("nginx-7d8f9c-abc".to_string()),
            k8s_namespace: Some("prod".to_string()),
            stale_at: None,
            ingest_scope: None,
        },
    )
    .unwrap();

    let instance_id = Uuid::new_v4();
    let binding = RuntimeBinding {
        binding_id: Uuid::new_v4(),
        instance_id,
        object_type: RuntimeObjectType::Container,
        object_id: container_id,
        scope: atlas_domain::BindingScope::Observed,
        confidence: Confidence::High,
        source: "runtime_probe".to_string(),
        validity: ValidityWindow {
            valid_from: now,
            valid_to: None,
        },
        created_at: now,
        updated_at: now,
    };
    RuntimeStore::upsert_runtime_binding(&store, &binding).unwrap();

    assert_eq!(
        RuntimeStore::list_instance_ids_for_host(&store, host_id).unwrap(),
        vec![instance_id]
    );

    // 关闭后的绑定不再算「这台主机上活着的实例」。
    let mut closed = binding.clone();
    closed.validity.valid_to = Some(now);
    RuntimeStore::upsert_runtime_binding(&store, &closed).unwrap();
    assert!(
        RuntimeStore::list_instance_ids_for_host(&store, host_id)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn in_memory_store_keeps_secure_access_units_and_members() {
    use atlas_domain::{
        SecureAccessAddressClass, SecureAccessEvalMode, SecureAccessMember,
        SecureAccessMemberSource, SecureAccessMemberState, SecureAccessTargetKind,
        SecureAccessUnit, SecureAccessUnitOrigin, SecureAccessUnitState, ValidityWindow,
    };

    let store = InMemoryTopologyStore::default();
    let tenant_id = TenantId(Uuid::new_v4());
    let now = Utc::now();
    let unit = SecureAccessUnit {
        unit_id: Uuid::new_v4(),
        tenant_id,
        name: "授权组".to_string(),
        purpose: None,
        source_system: None,
        code: Some("sau-1".to_string()),
        origin: SecureAccessUnitOrigin::Manual,
        source_business_unit_id: None,
        system_id: None,
        eval_mode: SecureAccessEvalMode::Pinned,
        state: SecureAccessUnitState::Active,
        pinned_snapshot: None,
        pinned_at: None,
        created_at: now,
        updated_at: now,
    };
    CatalogStore::upsert_secure_access_unit(&store, &unit).unwrap();
    let units = CatalogStore::list_secure_access_units(&store, tenant_id, Page::default()).unwrap();
    assert_eq!(units.len(), 1);

    let host_id = Uuid::new_v4();
    let member = SecureAccessMember {
        member_id: Uuid::new_v4(),
        tenant_id,
        unit_id: unit.unit_id,
        target_kind: SecureAccessTargetKind::Host,
        host_id: Some(host_id),
        addr: None,
        address_family: None,
        address_classes: Vec::new(),
        iface_name: None,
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
    };
    CatalogStore::upsert_secure_access_member(&store, &member).unwrap();
    let members = CatalogStore::list_secure_access_members_for_unit(
        &store,
        tenant_id,
        unit.unit_id,
        Page::default(),
    )
    .unwrap();
    assert_eq!(members.len(), 1);
    assert_eq!(
        members[0].effective_address_classes(),
        vec![SecureAccessAddressClass::Private]
    );

    // 同一身份再插一行（不同 member_id）就是冲突。
    let duplicate = SecureAccessMember {
        member_id: Uuid::new_v4(),
        ..member.clone()
    };
    assert!(CatalogStore::upsert_secure_access_member(&store, &duplicate).is_err());

    // 关闭后不再出现在 active 列表。
    let mut closed = member.clone();
    closed.validity.valid_to = Some(now);
    CatalogStore::upsert_secure_access_member(&store, &closed).unwrap();
    assert!(
        CatalogStore::list_secure_access_members_for_unit(
            &store,
            tenant_id,
            unit.unit_id,
            Page::default()
        )
        .unwrap()
        .is_empty()
    );
}

#[test]
fn in_memory_store_allows_duplicate_secure_access_unit_names() {
    use atlas_domain::{
        SecureAccessEvalMode, SecureAccessUnit, SecureAccessUnitOrigin, SecureAccessUnitState,
    };

    let store = InMemoryTopologyStore::default();
    let tenant_id = TenantId(Uuid::new_v4());
    let now = Utc::now();
    let unit = |name: &str| SecureAccessUnit {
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
    };

    let first = unit("线上");
    CatalogStore::upsert_secure_access_unit(&store, &first).unwrap();

    // 与 Postgres 一致：名称允许重复（含 trim / 大小写变体）。
    for name in ["线上", " 线上 ", " 线上"] {
        CatalogStore::upsert_secure_access_unit(&store, &unit(name))
            .expect("同名安全访问单元应当允许");
    }

    let other = unit("开发环境");
    CatalogStore::upsert_secure_access_unit(&store, &other).unwrap();
    let mut renamed = other.clone();
    renamed.name = "线上".to_string();
    CatalogStore::upsert_secure_access_unit(&store, &renamed).expect("编辑成同名应当允许");

    let units = CatalogStore::list_secure_access_units(
        &store,
        tenant_id,
        Page {
            limit: 50,
            offset: 0,
        },
    )
    .unwrap();
    assert_eq!(units.len(), 5);
}

#[test]
fn in_memory_store_rejects_duplicate_business_unit_names() {
    let store = InMemoryTopologyStore::default();
    let tenant_id = TenantId(Uuid::new_v4());

    let mut first = business_unit_row(tenant_id, None);
    first.name = "基础设施".to_string();
    CatalogStore::upsert_business_unit(&store, &first).unwrap();

    // 与 Postgres 的表达式唯一索引一致：trim + 小写后不能重名。
    for name in ["基础设施", " 基础设施 "] {
        let mut duplicate = business_unit_row(tenant_id, None);
        duplicate.name = name.to_string();
        let err = CatalogStore::upsert_business_unit(&store, &duplicate).unwrap_err();
        assert!(
            err.to_string().contains("duplicate business unit name"),
            "{err}"
        );
    }

    let mut prod = business_unit_row(tenant_id, None);
    prod.name = "Prod".to_string();
    CatalogStore::upsert_business_unit(&store, &prod).unwrap();
    let mut lower = business_unit_row(tenant_id, None);
    lower.name = "prod".to_string();
    assert!(CatalogStore::upsert_business_unit(&store, &lower).is_err());

    // 唯一性只在租户内。
    let mut other_tenant = business_unit_row(TenantId(Uuid::new_v4()), None);
    other_tenant.name = "基础设施".to_string();
    CatalogStore::upsert_business_unit(&store, &other_tenant).unwrap();

    // 退役单元不占名字（与 0027 的部分唯一索引一致）。
    let mut retired = first.clone();
    retired.state = atlas_domain::BusinessUnitState::Retired;
    CatalogStore::upsert_business_unit(&store, &retired).unwrap();
    let mut reuse = business_unit_row(tenant_id, None);
    reuse.name = "基础设施".to_string();
    CatalogStore::upsert_business_unit(&store, &reuse).expect("退役后的单元不占名字");
}

#[test]
fn cloud_document_store_round_trips_and_memory_postgres_parity() {
    use crate::{CloudNetworkStore, CloudTable, MemoryPostgresExecutor, PostgresTopologyStore};

    let memory = InMemoryTopologyStore::default();
    let postgres = PostgresTopologyStore::new(MemoryPostgresExecutor::default());
    let tenant_id = TenantId(Uuid::new_v4());
    let other_tenant = TenantId(Uuid::new_v4());
    let now = Utc::now();

    let mut ids = vec![Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4()];
    ids.sort();
    for (table, id) in CloudTable::ALL.iter().zip(ids.iter().cycle()) {
        let data = serde_json::json!({
            "id": id,
            "table": table.table_name(),
            "tenant": tenant_id.0,
        })
        .to_string();
        CloudNetworkStore::upsert_cloud_document(&memory, *table, *id, tenant_id, &data, now, now)
            .unwrap();
        CloudNetworkStore::upsert_cloud_document(
            &postgres, *table, *id, tenant_id, &data, now, now,
        )
        .unwrap();
    }

    for table in CloudTable::ALL {
        let from_memory =
            CloudNetworkStore::list_cloud_documents(&memory, table, tenant_id).unwrap();
        let from_postgres =
            CloudNetworkStore::list_cloud_documents(&postgres, table, tenant_id).unwrap();
        assert_eq!(from_memory, from_postgres, "{table:?} list parity");
        assert!(
            from_memory
                .iter()
                .all(|data| data.contains(&tenant_id.0.to_string())),
            "{table:?} 必须按租户隔离"
        );
        assert!(
            CloudNetworkStore::list_cloud_documents(&memory, table, other_tenant)
                .unwrap()
                .is_empty()
        );
    }

    let table = CloudTable::NetworkInterface;
    let id = ids[0];
    let updated = serde_json::json!({"id": id, "updated": true}).to_string();
    CloudNetworkStore::upsert_cloud_document(&memory, table, id, tenant_id, &updated, now, now)
        .unwrap();
    CloudNetworkStore::upsert_cloud_document(&postgres, table, id, tenant_id, &updated, now, now)
        .unwrap();
    assert_eq!(
        CloudNetworkStore::get_cloud_document(&memory, table, tenant_id, id).unwrap(),
        Some(updated.clone())
    );
    assert_eq!(
        CloudNetworkStore::get_cloud_document(&postgres, table, tenant_id, id).unwrap(),
        Some(updated.clone())
    );
    assert_eq!(
        CloudNetworkStore::get_cloud_document(&memory, table, other_tenant, id).unwrap(),
        None
    );
    assert_eq!(
        CloudNetworkStore::get_cloud_document(&postgres, table, other_tenant, id).unwrap(),
        None
    );
}

#[test]
fn async_cloud_document_store_matches_sync_store() {
    use crate::{
        AsyncCloudNetworkStore, CloudNetworkStore, CloudTable, MemoryPostgresExecutor,
        PostgresTopologyStore,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    runtime.block_on(async {
        let memory = InMemoryTopologyStore::default();
        let postgres = PostgresTopologyStore::new(MemoryPostgresExecutor::default());
        let tenant_id = TenantId(Uuid::new_v4());
        let id = Uuid::new_v4();
        let now = Utc::now();
        let data = serde_json::json!({"network_interface_id": id}).to_string();

        AsyncCloudNetworkStore::upsert_cloud_document(
            &memory,
            CloudTable::NetworkInterface,
            id,
            tenant_id,
            &data,
            now,
            now,
        )
        .await
        .unwrap();
        AsyncCloudNetworkStore::upsert_cloud_document(
            &postgres,
            CloudTable::NetworkInterface,
            id,
            tenant_id,
            &data,
            now,
            now,
        )
        .await
        .unwrap();

        let memory_rows = AsyncCloudNetworkStore::list_cloud_documents(
            &memory,
            CloudTable::NetworkInterface,
            tenant_id,
        )
        .await
        .unwrap();
        let pg_rows = AsyncCloudNetworkStore::list_cloud_documents(
            &postgres,
            CloudTable::NetworkInterface,
            tenant_id,
        )
        .await
        .unwrap();
        assert_eq!(memory_rows, vec![data.clone()]);
        assert_eq!(pg_rows, memory_rows);
        assert_eq!(
            CloudNetworkStore::get_cloud_document(
                &postgres,
                CloudTable::NetworkInterface,
                tenant_id,
                id
            )
            .unwrap(),
            Some(data)
        );
    });
}

fn sample_eni_ip_rows(tenant_id: TenantId, eni_id: Uuid) -> Vec<crate::NetworkInterfaceIpRow> {
    vec![
        crate::NetworkInterfaceIpRow {
            network_interface_id: eni_id,
            tenant_id,
            address: "10.0.1.10".to_string(),
            family: "ipv4".to_string(),
            is_primary: Some(true),
            public_ip_address: Some("203.0.113.10".to_string()),
            public_address_external_ref: None,
        },
        crate::NetworkInterfaceIpRow {
            network_interface_id: eni_id,
            tenant_id,
            address: "10.0.1.11".to_string(),
            family: "ipv4".to_string(),
            is_primary: Some(false),
            public_ip_address: None,
            public_address_external_ref: None,
        },
    ]
}

#[test]
fn network_interface_ip_store_replaces_and_matches_memory_postgres() {
    use crate::{CloudNetworkStore, MemoryPostgresExecutor, PostgresTopologyStore};

    fn exercise<S: CloudNetworkStore>(
        store: &S,
        tenant_id: TenantId,
        other_tenant: TenantId,
        eni_id: Uuid,
    ) {
        let rows = sample_eni_ip_rows(tenant_id, eni_id);
        CloudNetworkStore::replace_network_interface_ips(store, tenant_id, eni_id, &rows).unwrap();
        assert_eq!(
            CloudNetworkStore::list_network_interface_ips(store, tenant_id, eni_id).unwrap(),
            rows
        );
        assert!(
            CloudNetworkStore::list_network_interface_ips(store, other_tenant, eni_id)
                .unwrap()
                .is_empty(),
            "子表必须按租户隔离"
        );

        // 整组替换：旧行不残留。
        let replaced = vec![rows[0].clone()];
        CloudNetworkStore::replace_network_interface_ips(store, tenant_id, eni_id, &replaced)
            .unwrap();
        assert_eq!(
            CloudNetworkStore::list_network_interface_ips(store, tenant_id, eni_id).unwrap(),
            replaced
        );

        // 空集：父对象退役时清空子表。
        CloudNetworkStore::replace_network_interface_ips(store, tenant_id, eni_id, &[]).unwrap();
        assert!(
            CloudNetworkStore::list_network_interface_ips(store, tenant_id, eni_id)
                .unwrap()
                .is_empty()
        );
    }

    let memory = InMemoryTopologyStore::default();
    let postgres = PostgresTopologyStore::new(MemoryPostgresExecutor::default());
    let tenant_id = TenantId(Uuid::new_v4());
    let other_tenant = TenantId(Uuid::new_v4());
    let eni_id = Uuid::new_v4();
    exercise(&memory, tenant_id, other_tenant, eni_id);
    exercise(&postgres, tenant_id, other_tenant, eni_id);
    assert_eq!(
        CloudNetworkStore::list_network_interface_ips(&memory, tenant_id, eni_id).unwrap(),
        CloudNetworkStore::list_network_interface_ips(&postgres, tenant_id, eni_id).unwrap()
    );
}

#[test]
fn async_network_interface_ip_store_matches_sync_store() {
    use crate::{AsyncCloudNetworkStore, MemoryPostgresExecutor, PostgresTopologyStore};
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    runtime.block_on(async {
        async fn exercise<S: AsyncCloudNetworkStore>(
            store: &S,
            tenant_id: TenantId,
            eni_id: Uuid,
            rows: &[crate::NetworkInterfaceIpRow],
        ) {
            AsyncCloudNetworkStore::replace_network_interface_ips(store, tenant_id, eni_id, rows)
                .await
                .unwrap();
            assert_eq!(
                AsyncCloudNetworkStore::list_network_interface_ips(store, tenant_id, eni_id)
                    .await
                    .unwrap(),
                rows
            );
            AsyncCloudNetworkStore::replace_network_interface_ips(store, tenant_id, eni_id, &[])
                .await
                .unwrap();
            assert!(
                AsyncCloudNetworkStore::list_network_interface_ips(store, tenant_id, eni_id)
                    .await
                    .unwrap()
                    .is_empty()
            );
        }

        let memory = InMemoryTopologyStore::default();
        let postgres = PostgresTopologyStore::new(MemoryPostgresExecutor::default());
        let tenant_id = TenantId(Uuid::new_v4());
        let eni_id = Uuid::new_v4();
        let rows = sample_eni_ip_rows(tenant_id, eni_id);
        exercise(&memory, tenant_id, eni_id, &rows).await;
        exercise(&postgres, tenant_id, eni_id, &rows).await;
    });
}

mod library {
    use atlas_domain::{LibraryInstance, LibraryLoadState, LibraryScanSummary};
    use chrono::{Duration, Utc};

    use crate::{Page, SoftwareStore};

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
        path: &str,
        now: chrono::DateTime<Utc>,
    ) -> LibraryInstance {
        LibraryInstance {
            library_id: Uuid::new_v4(),
            tenant_id,
            host_id,
            name: "libssl.so.3".to_string(),
            path: path.to_string(),
            real_path: path.to_string(),
            category: "crypto".to_string(),
            arch: Some("x86_64".to_string()),
            size_bytes: Some(733184),
            package_name: Some("libssl3t64".to_string()),
            version: Some("3.0.13".to_string()),
            version_source: "package".to_string(),
            loaded: LibraryLoadState::Loaded,
            loaded_process_count: Some(1),
            loaded_by: vec!["nginx".to_string()],
            first_seen_at: now,
            last_seen_at: now,
            stale_at: None,
        }
    }

    #[test]
    fn upsert_merges_by_host_and_real_path_and_preserves_id() {
        let store = InMemoryTopologyStore::default();
        let tenant_id = TenantId(Uuid::new_v4());
        let host = host(tenant_id, "node-a", false);
        crate::CatalogStore::upsert_host(&store, &host).unwrap();
        let now = Utc::now();
        let first = library(host.host_id, tenant_id, "/lib/libssl.so.3", now);
        let library_id = first.library_id;
        SoftwareStore::upsert_library(&store, &first).unwrap();

        let mut second = library(
            host.host_id,
            tenant_id,
            "/lib/libssl.so.3",
            now + Duration::seconds(5),
        )
        .with_new_version("3.0.14");
        second.first_seen_at = now + Duration::seconds(1);
        SoftwareStore::upsert_library(&store, &second).unwrap();

        let rows =
            SoftwareStore::list_libraries_for_host(&store, host.host_id, Page::default()).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].library_id, library_id, "归并保留原 ID");
        assert_eq!(rows[0].first_seen_at, now, "first_seen 保留第一次");
        assert_eq!(
            rows[0].last_seen_at,
            now + Duration::seconds(5),
            "last_seen 取更晚的"
        );
        assert_eq!(rows[0].version.as_deref(), Some("3.0.14"));
    }

    trait WithNewVersion {
        fn with_new_version(self, version: &str) -> Self;
    }

    impl WithNewVersion for LibraryInstance {
        fn with_new_version(mut self, version: &str) -> Self {
            self.version = Some(version.to_string());
            self
        }
    }

    #[test]
    fn live_libraries_exclude_rows_of_retired_hosts() {
        let store = InMemoryTopologyStore::default();
        let tenant_id = TenantId(Uuid::new_v4());
        let live = host(tenant_id, "live-01", false);
        let retired = host(tenant_id, "retired-01", true);
        crate::CatalogStore::upsert_host(&store, &live).unwrap();
        crate::CatalogStore::upsert_host(&store, &retired).unwrap();
        let now = Utc::now();
        SoftwareStore::upsert_library(
            &store,
            &library(live.host_id, tenant_id, "/lib/libssl.so.3", now),
        )
        .unwrap();
        SoftwareStore::upsert_library(
            &store,
            &library(retired.host_id, tenant_id, "/lib/libssl.so.3", now),
        )
        .unwrap();

        let rows = SoftwareStore::list_live_libraries(&store, Page::default()).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].host_id, live.host_id);
    }

    #[test]
    fn mark_libraries_stale_only_touches_this_host_and_unseen_paths() {
        let store = InMemoryTopologyStore::default();
        let tenant_id = TenantId(Uuid::new_v4());
        let host_a = host(tenant_id, "a", false);
        let host_b = host(tenant_id, "b", false);
        crate::CatalogStore::upsert_host(&store, &host_a).unwrap();
        crate::CatalogStore::upsert_host(&store, &host_b).unwrap();
        let now = Utc::now();
        for (host_id, path) in [
            (host_a.host_id, "/lib/libssl.so.3"),
            (host_a.host_id, "/lib/libz.so.1"),
            (host_b.host_id, "/lib/libssl.so.3"),
        ] {
            SoftwareStore::upsert_library(&store, &library(host_id, tenant_id, path, now)).unwrap();
        }

        let seen: Vec<String> = vec!["/lib/libssl.so.3".to_string()];
        let marked =
            SoftwareStore::mark_libraries_stale(&store, host_a.host_id, &seen, now).unwrap();
        assert_eq!(marked, 1);
        let a = SoftwareStore::list_libraries_for_host(&store, host_a.host_id, Page::default())
            .unwrap();
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].real_path, "/lib/libssl.so.3");
        let b = SoftwareStore::list_libraries_for_host(&store, host_b.host_id, Page::default())
            .unwrap();
        assert_eq!(b.len(), 1, "别的机器不能被清扫");
    }

    #[test]
    fn library_scan_round_trips_and_updates_by_host() {
        let store = InMemoryTopologyStore::default();
        let tenant_id = TenantId(Uuid::new_v4());
        let host = host(tenant_id, "node-a", false);
        crate::CatalogStore::upsert_host(&store, &host).unwrap();
        let now = Utc::now();
        let scan = LibraryScanSummary {
            host_id: host.host_id,
            tenant_id,
            count: 53,
            digest: Some("sha256:abc".to_string()),
            truncated: false,
            listing_cap: Some(256),
            ldconfig_status: "ok".to_string(),
            proc_maps_status: "partial".to_string(),
            package_index_status: "ok".to_string(),
            observed_at: now,
            updated_at: now,
        };
        SoftwareStore::upsert_library_scan(&store, &scan).unwrap();
        let loaded = SoftwareStore::get_library_scan(&store, host.host_id)
            .unwrap()
            .expect("scan");
        assert_eq!(loaded, scan);

        let mut next = scan.clone();
        next.count = 54;
        next.observed_at = now + Duration::seconds(5);
        next.updated_at = now + Duration::seconds(5);
        SoftwareStore::upsert_library_scan(&store, &next).unwrap();
        let loaded = SoftwareStore::get_library_scan(&store, host.host_id)
            .unwrap()
            .expect("scan");
        assert_eq!(loaded.count, 54);
        assert_eq!(
            SoftwareStore::list_live_libraries(&store, Page::default())
                .unwrap()
                .len(),
            0
        );
    }
}

mod library_boundaries {
    use atlas_domain::{LibraryInstance, LibraryLoadState, LibraryScanSummary};
    use chrono::{Duration, Utc};

    use crate::{Page, SoftwareStore};

    use super::*;

    fn host(tenant_id: TenantId, name: &str) -> atlas_domain::HostInventory {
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
            stale_at: None,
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
    fn listing_is_sorted_and_paginated() {
        let store = InMemoryTopologyStore::default();
        let tenant_id = TenantId(Uuid::new_v4());
        let host = host(tenant_id, "node-a");
        crate::CatalogStore::upsert_host(&store, &host).unwrap();
        let now = Utc::now();
        for (name, path) in [
            ("libz.so.1", "/lib/z.so.1"),
            ("libssl.so.3", "/lib/ssl-b.so.3"),
            ("libssl.so.3", "/lib/ssl-a.so.3"),
        ] {
            SoftwareStore::upsert_library(
                &store,
                &library(host.host_id, tenant_id, name, path, now),
            )
            .unwrap();
        }

        let all =
            SoftwareStore::list_libraries_for_host(&store, host.host_id, Page::default()).unwrap();
        let ordered: Vec<(&str, &str)> = all
            .iter()
            .map(|item| (item.name.as_str(), item.real_path.as_str()))
            .collect();
        assert_eq!(
            ordered,
            vec![
                ("libssl.so.3", "/lib/ssl-a.so.3"),
                ("libssl.so.3", "/lib/ssl-b.so.3"),
                ("libz.so.1", "/lib/z.so.1"),
            ],
            "与 SQL 的 ORDER BY name, real_path 同口径"
        );

        let page = SoftwareStore::list_libraries_for_host(
            &store,
            host.host_id,
            Page {
                limit: 1,
                offset: 1,
            },
        )
        .unwrap();
        assert_eq!(page.len(), 1);
        assert_eq!(page[0].real_path, "/lib/ssl-b.so.3");
    }

    #[test]
    fn live_listing_excludes_stale_instances_and_unknown_lookups_are_none() {
        let store = InMemoryTopologyStore::default();
        let tenant_id = TenantId(Uuid::new_v4());
        let host = host(tenant_id, "node-a");
        crate::CatalogStore::upsert_host(&store, &host).unwrap();
        let now = Utc::now();
        SoftwareStore::upsert_library(
            &store,
            &library(host.host_id, tenant_id, "libssl.so.3", "/lib/ssl.so.3", now),
        )
        .unwrap();
        SoftwareStore::upsert_library(
            &store,
            &library(host.host_id, tenant_id, "libz.so.1", "/lib/z.so.1", now),
        )
        .unwrap();

        assert_eq!(
            SoftwareStore::get_library(&store, Uuid::new_v4()).unwrap(),
            None
        );
        assert_eq!(
            SoftwareStore::get_library_scan(&store, host.host_id).unwrap(),
            None
        );

        let marked = SoftwareStore::mark_libraries_stale(
            &store,
            host.host_id,
            &["/lib/ssl.so.3".to_string()],
            now,
        )
        .unwrap();
        assert_eq!(marked, 1);
        let marked = SoftwareStore::mark_libraries_stale(
            &store,
            host.host_id,
            &["/lib/ssl.so.3".to_string()],
            now + Duration::seconds(1),
        )
        .unwrap();
        assert_eq!(marked, 0, "已退役的行不重复计数");

        let live = SoftwareStore::list_live_libraries(&store, Page::default()).unwrap();
        assert_eq!(live.len(), 1);
        assert_eq!(live[0].real_path, "/lib/ssl.so.3");
    }

    #[test]
    fn an_out_of_order_scan_summary_does_not_overwrite_a_newer_one() {
        let store = InMemoryTopologyStore::default();
        let tenant_id = TenantId(Uuid::new_v4());
        let host = host(tenant_id, "node-a");
        crate::CatalogStore::upsert_host(&store, &host).unwrap();
        let newer = Utc::now();
        let older = newer - Duration::seconds(30);
        let make_scan = |observed_at, count, proc_maps_status: &str| LibraryScanSummary {
            host_id: host.host_id,
            tenant_id,
            count,
            digest: Some(format!("sha256:{count}")),
            truncated: false,
            listing_cap: Some(256),
            ldconfig_status: "ok".to_string(),
            proc_maps_status: proc_maps_status.to_string(),
            package_index_status: "ok".to_string(),
            observed_at,
            updated_at: observed_at,
        };

        SoftwareStore::upsert_library_scan(&store, &make_scan(newer, 54, "ok")).unwrap();
        SoftwareStore::upsert_library_scan(&store, &make_scan(older, 53, "partial")).unwrap();
        let loaded = SoftwareStore::get_library_scan(&store, host.host_id)
            .unwrap()
            .expect("scan");
        assert_eq!(loaded.count, 54, "旧帧不能回滚新摘要");
        assert_eq!(loaded.proc_maps_status, "ok");
        assert_eq!(loaded.observed_at, newer);

        // 相同/更新的时间戳可以覆盖。
        SoftwareStore::upsert_library_scan(
            &store,
            &make_scan(newer + Duration::seconds(5), 55, "partial"),
        )
        .unwrap();
        let loaded = SoftwareStore::get_library_scan(&store, host.host_id)
            .unwrap()
            .expect("scan");
        assert_eq!(loaded.count, 55);
        assert_eq!(loaded.proc_maps_status, "partial");
    }

    #[test]
    fn cloud_document_page_filters_and_cursors_match_across_stores() {
        use crate::cloud_network::{
            AsyncCloudNetworkStore, CloudDocPageQuery, CloudDocPredicate, CloudNetworkStore,
            CloudTable,
        };
        use crate::postgres::{MemoryPostgresExecutor, PostgresTopologyStore};

        let memory = InMemoryTopologyStore::default();
        let postgres = PostgresTopologyStore::new(MemoryPostgresExecutor::default());
        let tenant_id = TenantId(Uuid::new_v4());
        let now = Utc::now();
        let mut ids = vec![
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4(),
        ];
        ids.sort();
        let table = CloudTable::NetworkInterface;
        let docs = [
            serde_json::json!({
                "network_interface_id": ids[0],
                "cloud_account": "tencent:1",
                "external_ref": "eni-a",
                "private_ips": [{"address": "10.0.0.1"}]
            }),
            serde_json::json!({
                "network_interface_id": ids[1],
                "cloud_account": "aliyun:2",
                "external_ref": "eni-b",
                "private_ips": [{"address": "10.0.0.2"}]
            }),
            serde_json::json!({
                "network_interface_id": ids[2],
                "cloud_account": "tencent:1",
                "external_ref": "eni-c",
                "private_ips": [{"address": "10.0.0.3"}],
                "stale_at": now
            }),
            serde_json::json!({
                "network_interface_id": ids[3],
                "cloud_account": "tencent:1",
                "external_ref": "eni-d",
                "private_ips": [{"address": "10.0.0.4"}]
            }),
        ];
        for doc in &docs {
            let id = Uuid::parse_str(doc["network_interface_id"].as_str().unwrap()).unwrap();
            let data = doc.to_string();
            CloudNetworkStore::upsert_cloud_document(
                &memory, table, id, tenant_id, &data, now, now,
            )
            .unwrap();
            CloudNetworkStore::upsert_cloud_document(
                &postgres, table, id, tenant_id, &data, now, now,
            )
            .unwrap();
        }

        let result_ids = |page: &crate::cloud_network::CloudDocPage| -> Vec<Uuid> {
            page.docs
                .iter()
                .map(|text| {
                    let value: serde_json::Value = serde_json::from_str(text).unwrap();
                    Uuid::parse_str(value["network_interface_id"].as_str().unwrap()).unwrap()
                })
                .collect()
        };

        let account = CloudDocPageQuery {
            include_deleted: false,
            after: None,
            limit: 1,
            predicates: vec![CloudDocPredicate::JsonTextEq {
                field: "cloud_account",
                value: "tencent:1".to_string(),
            }],
        };
        let memory_page =
            CloudNetworkStore::list_cloud_documents_page(&memory, table, tenant_id, &account)
                .unwrap();
        let postgres_page =
            CloudNetworkStore::list_cloud_documents_page(&postgres, table, tenant_id, &account)
                .unwrap();
        assert_eq!(result_ids(&memory_page), vec![ids[0]]);
        assert!(memory_page.has_more);
        assert_eq!(memory_page.docs, postgres_page.docs);
        assert_eq!(memory_page.has_more, postgres_page.has_more);

        let next = CloudDocPageQuery {
            after: Some(ids[0]),
            ..account.clone()
        };
        let memory_page =
            CloudNetworkStore::list_cloud_documents_page(&memory, table, tenant_id, &next).unwrap();
        let postgres_page =
            CloudNetworkStore::list_cloud_documents_page(&postgres, table, tenant_id, &next)
                .unwrap();
        assert_eq!(result_ids(&memory_page), vec![ids[3]]);
        assert!(!memory_page.has_more);
        assert_eq!(memory_page.docs, postgres_page.docs);

        let deleted = CloudDocPageQuery {
            include_deleted: true,
            after: None,
            limit: 10,
            predicates: vec![CloudDocPredicate::JsonTextEq {
                field: "cloud_account",
                value: "tencent:1".to_string(),
            }],
        };
        let memory_page =
            CloudNetworkStore::list_cloud_documents_page(&memory, table, tenant_id, &deleted)
                .unwrap();
        let postgres_page =
            CloudNetworkStore::list_cloud_documents_page(&postgres, table, tenant_id, &deleted)
                .unwrap();
        assert_eq!(result_ids(&memory_page), vec![ids[0], ids[2], ids[3]]);
        assert!(!memory_page.has_more);
        assert_eq!(memory_page.docs, postgres_page.docs);

        let by_ip = CloudDocPageQuery {
            include_deleted: true,
            after: None,
            limit: 10,
            predicates: vec![CloudDocPredicate::JsonArrayElemTextAny {
                array_field: "private_ips",
                elem_field: "address",
                values: vec!["10.0.0.3".to_string()],
            }],
        };
        let memory_page =
            CloudNetworkStore::list_cloud_documents_page(&memory, table, tenant_id, &by_ip)
                .unwrap();
        let postgres_page =
            CloudNetworkStore::list_cloud_documents_page(&postgres, table, tenant_id, &by_ip)
                .unwrap();
        assert_eq!(result_ids(&memory_page), vec![ids[2]]);
        assert_eq!(memory_page.docs, postgres_page.docs);

        let by_or = CloudDocPageQuery {
            include_deleted: false,
            after: None,
            limit: 10,
            predicates: vec![CloudDocPredicate::JsonTextEqOr {
                fields: &["external_ref", "identity_key"],
                value: "eni-a".to_string(),
            }],
        };
        let memory_page =
            CloudNetworkStore::list_cloud_documents_page(&memory, table, tenant_id, &by_or)
                .unwrap();
        assert_eq!(result_ids(&memory_page), vec![ids[0]]);

        let by_any = CloudDocPageQuery {
            include_deleted: false,
            after: None,
            limit: 10,
            predicates: vec![CloudDocPredicate::JsonTextAny {
                field: "external_ref",
                values: vec!["eni-b".to_string(), "eni-d".to_string()],
            }],
        };
        let memory_page =
            CloudNetworkStore::list_cloud_documents_page(&memory, table, tenant_id, &by_any)
                .unwrap();
        let postgres_page =
            CloudNetworkStore::list_cloud_documents_page(&postgres, table, tenant_id, &by_any)
                .unwrap();
        assert_eq!(result_ids(&memory_page), vec![ids[1], ids[3]]);
        assert_eq!(memory_page.docs, postgres_page.docs);

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        runtime.block_on(async {
            let memory_page = AsyncCloudNetworkStore::list_cloud_documents_page(
                &memory, table, tenant_id, &deleted,
            )
            .await
            .unwrap();
            let postgres_page = AsyncCloudNetworkStore::list_cloud_documents_page(
                &postgres, table, tenant_id, &deleted,
            )
            .await
            .unwrap();
            assert_eq!(result_ids(&memory_page), vec![ids[0], ids[2], ids[3]]);
            assert_eq!(memory_page.docs, postgres_page.docs);
        });
    }
}
