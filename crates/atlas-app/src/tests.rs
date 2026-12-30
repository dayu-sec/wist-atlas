use super::*;
use atlas_storage::{CatalogStore, Page, RuntimeStore, SoftwareStore};
use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::Value;
use tower::util::ServiceExt;

#[test]
fn monolith_demo_runs_end_to_end() {
    let app = TopologyMonolith::new_in_memory();
    let summary = app.run_demo().unwrap();

    assert_eq!(summary.ingest_id, "demo-ingest-1");
    assert_eq!(summary.host_name, "demo-node");
    assert_eq!(summary.network_name.as_deref(), Some("10.42.0.0/24"));
    assert_eq!(summary.assoc_ip.as_deref(), Some("10.42.0.12"));
    assert_eq!(summary.responsibilities, vec!["alice:Owner".to_string()]);
}

#[test]
fn parse_monolith_input_defaults_to_demo() {
    let (mode, input) = parse_monolith_input(&[]).unwrap();
    assert_eq!(mode, MonolithMode::Memory);
    assert!(matches!(input, MonolithInput::Demo));
}

#[test]
fn parse_monolith_input_supports_file_mode() {
    let (mode, input) =
        parse_monolith_input(&["file".to_string(), "/tmp/demo.json".to_string()]).unwrap();
    assert_eq!(mode, MonolithMode::Memory);
    match input {
        MonolithInput::File(path) => assert_eq!(path, PathBuf::from("/tmp/demo.json")),
        _ => panic!("expected file mode"),
    }
}

#[test]
fn parse_monolith_input_supports_replay_jsonl_mode() {
    let (mode, input) = parse_monolith_input(&[
        "replay-jsonl".to_string(),
        "/tmp/atlas-edge.jsonl".to_string(),
    ])
    .unwrap();
    assert_eq!(mode, MonolithMode::Memory);
    match input {
        MonolithInput::JsonlFiles(paths) => {
            assert_eq!(paths, vec![PathBuf::from("/tmp/atlas-edge.jsonl")])
        }
        _ => panic!("expected replay-jsonl mode"),
    }
}

#[test]
fn parse_monolith_input_supports_replay_jsonl_multi_file_mode() {
    let (mode, input) = parse_monolith_input(&[
        "replay-jsonl".to_string(),
        "/tmp/atlas-edge.jsonl".to_string(),
        "/tmp/atlas-telemetry.jsonl".to_string(),
    ])
    .unwrap();
    assert_eq!(mode, MonolithMode::Memory);
    match input {
        MonolithInput::JsonlFiles(paths) => assert_eq!(
            paths,
            vec![
                PathBuf::from("/tmp/atlas-edge.jsonl"),
                PathBuf::from("/tmp/atlas-telemetry.jsonl")
            ]
        ),
        _ => panic!("expected replay-jsonl multi-file mode"),
    }
}

#[test]
fn parse_monolith_input_supports_replay_jsonl_many_files() {
    let (mode, input) = parse_monolith_input(&[
        "replay-jsonl".to_string(),
        "/tmp/a.jsonl".to_string(),
        "/tmp/b.jsonl".to_string(),
        "/tmp/c.jsonl".to_string(),
    ])
    .unwrap();
    assert_eq!(mode, MonolithMode::Memory);
    match input {
        MonolithInput::JsonlFiles(paths) => assert_eq!(
            paths,
            vec![
                PathBuf::from("/tmp/a.jsonl"),
                PathBuf::from("/tmp/b.jsonl"),
                PathBuf::from("/tmp/c.jsonl")
            ]
        ),
        _ => panic!("expected replay-jsonl many-file mode"),
    }
}

#[test]
fn parse_monolith_input_supports_memory_serve_jsonl_mode() {
    let (mode, input) = parse_monolith_input(&[
        "memory".to_string(),
        "serve-jsonl".to_string(),
        "/tmp/atlas-edge.jsonl".to_string(),
        "--listen".to_string(),
        "127.0.0.1:8080".to_string(),
    ])
    .unwrap();
    assert_eq!(mode, MonolithMode::Memory);
    match input {
        MonolithInput::ServeJsonlFiles { listen, paths } => {
            assert_eq!(listen, "127.0.0.1:8080");
            assert_eq!(paths, vec![PathBuf::from("/tmp/atlas-edge.jsonl")]);
        }
        _ => panic!("expected serve-jsonl mode"),
    }
}

#[test]
fn parse_monolith_input_supports_postgres_mock_mode() {
    let (mode, input) = parse_monolith_input(&["postgres-mock".to_string()]).unwrap();
    assert_eq!(mode, MonolithMode::PostgresMock);
    assert!(matches!(input, MonolithInput::Demo));
}

#[test]
fn parse_monolith_input_supports_postgres_live_mode() {
    let (mode, input) = parse_monolith_input(&["postgres-live".to_string()]).unwrap();
    assert_eq!(mode, MonolithMode::PostgresLive);
    assert!(matches!(input, MonolithInput::Demo));
}

#[test]
fn parse_monolith_input_supports_postgres_live_reset_public_mode() {
    let (mode, input) =
        parse_monolith_input(&["postgres-live".to_string(), "reset-public".to_string()]).unwrap();
    assert_eq!(mode, MonolithMode::PostgresLive);
    assert!(matches!(input, MonolithInput::ResetPublic));
}

#[test]
fn parse_monolith_input_supports_postgres_live_export_visualization_mode() {
    let (mode, input) = parse_monolith_input(&[
        "postgres-live".to_string(),
        "export-visualization".to_string(),
        "/tmp/live-topology.json".to_string(),
    ])
    .unwrap();
    assert_eq!(mode, MonolithMode::PostgresLive);
    match input {
        MonolithInput::ExportVisualization(path) => {
            assert_eq!(path, PathBuf::from("/tmp/live-topology.json"))
        }
        _ => panic!("expected export-visualization mode"),
    }
}

#[test]
fn parse_monolith_input_supports_postgres_live_print_first_host_process_topology_mode() {
    let (mode, input) = parse_monolith_input(&[
        "postgres-live".to_string(),
        "print-first-host-process-topology".to_string(),
    ])
    .unwrap();
    assert_eq!(mode, MonolithMode::PostgresLive);
    assert!(matches!(
        input,
        MonolithInput::PrintFirstHostProcessTopology
    ));
}

#[test]
fn parse_monolith_input_supports_postgres_live_import_jsonl_mode() {
    let (mode, input) = parse_monolith_input(&[
        "postgres-live".to_string(),
        "import-jsonl".to_string(),
        "/tmp/atlas-edge.jsonl".to_string(),
    ])
    .unwrap();
    assert_eq!(mode, MonolithMode::PostgresLive);
    match input {
        MonolithInput::JsonlFiles(paths) => {
            assert_eq!(paths, vec![PathBuf::from("/tmp/atlas-edge.jsonl")])
        }
        _ => panic!("expected import-jsonl mode"),
    }
}

#[test]
fn parse_monolith_input_supports_postgres_live_replace_jsonl_mode() {
    let (mode, input) = parse_monolith_input(&[
        "postgres-live".to_string(),
        "replace-jsonl".to_string(),
        "/tmp/atlas-edge.jsonl".to_string(),
        "/tmp/atlas-telemetry.jsonl".to_string(),
    ])
    .unwrap();
    assert_eq!(mode, MonolithMode::PostgresLive);
    match input {
        MonolithInput::ReplaceJsonlFiles(paths) => assert_eq!(
            paths,
            vec![
                PathBuf::from("/tmp/atlas-edge.jsonl"),
                PathBuf::from("/tmp/atlas-telemetry.jsonl")
            ]
        ),
        _ => panic!("expected replace-jsonl mode"),
    }
}

#[test]
fn postgres_mock_demo_runs_end_to_end() {
    let app = TopologyAppBuilder::new()
        .with_mode(MonolithMode::PostgresMock)
        .build()
        .unwrap();
    let summary = app.run_demo().unwrap();

    assert_eq!(summary.ingest_id, "demo-ingest-1");
    assert_eq!(summary.host_name, "demo-node");
    assert_eq!(summary.network_name.as_deref(), Some("10.42.0.0/24"));
    assert_eq!(summary.assoc_ip.as_deref(), Some("10.42.0.12"));
    assert_eq!(summary.responsibilities, vec!["alice:Owner".to_string()]);
}

#[test]
fn file_mode_accepts_target_atlas_input_envelope() {
    let app = TopologyMonolith::new_in_memory();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/external-input/target/edge-discovery-snapshot.json");

    let summary = app.run_file(fixture).unwrap();

    assert_eq!(
        summary.ingest_id,
        "atlas.in.edge.v1:warp-insight:agent-office-01:tenant-demo:office:edge-snap-20260426-office-01"
    );
    assert_eq!(summary.host_name, "office-build-01");
    assert_eq!(summary.network_name.as_deref(), Some("192.168.10.0/24"));
    assert_eq!(summary.assoc_ip.as_deref(), Some("192.168.10.52"));
}

#[test]
fn file_mode_accepts_atlas_edge_host_only_payload() {
    let app = TopologyMonolith::new_in_memory();
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/atlas_edge_host_only.json");

    let summary = app.run_file(fixture).unwrap();

    assert_eq!(
        summary.ingest_id,
        "atlas.in.edge.v1:warp-insight:agent-local-01:tenant-demo:office:edge-snap-local-01"
    );
    assert_eq!(summary.host_name, "local-host");
    assert_eq!(summary.network_name, None);
    assert_eq!(summary.assoc_ip, None);
}

#[test]
fn replay_jsonl_mode_materializes_host_and_processes() {
    let app = TopologyMonolith::new_in_memory();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/atlas_edge_host_process_sample.jsonl");

    let summary = app.replay_jsonl(fixture).unwrap();

    assert_eq!(summary.total_lines, 2);
    assert_eq!(summary.success_lines, 2);
    assert_eq!(summary.failed_lines, 0);
    assert_eq!(summary.host_count, 1);
    assert_eq!(summary.network_count, 0);
    assert_eq!(summary.process_count, 1);
    assert_eq!(summary.enriched_process_count, 0);
    assert_eq!(summary.host_runtime_count, 0);
    assert!(summary.last_ingest_id.is_some());
    assert!(summary.failures.is_empty());
}

#[test]
fn print_first_host_process_topology_outputs_specialized_graph_json() {
    let app = TopologyMonolith::new_postgres_mock().unwrap();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/atlas_edge_host_process_sample.jsonl");
    app.replay_jsonl(fixture).unwrap();

    let result = app
        .run(MonolithInput::PrintFirstHostProcessTopology)
        .unwrap();
    let body = match result {
        MonolithRunResult::PrintJson(body) => body,
        other => panic!(
            "expected print json result, got {:?}",
            std::mem::discriminant(&other)
        ),
    };

    assert!(body.contains("\"objectKind\": \"HostInventory\""));
    assert!(body.contains("\"objectKind\": \"ProcessSummary\""));
    assert!(body.contains("\"objectKind\": \"ProcessGroup\""));
    assert!(body.contains("\"objectKind\": \"ProcessRuntime\""));
}

#[test]
fn print_first_host_process_topology_prints_service_endpoints() {
    let app = TopologyMonolith::new_postgres_mock().unwrap();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/atlas_edge_service_endpoint_sample.jsonl");
    app.replay_jsonl(fixture).unwrap();

    let result = app
        .run(MonolithInput::PrintFirstHostProcessTopology)
        .unwrap();
    let body = match result {
        MonolithRunResult::PrintJson(body) => body,
        other => panic!(
            "expected print json result, got {:?}",
            std::mem::discriminant(&other)
        ),
    };

    // 服务节点必须把「在哪儿听」带出去，否则前端只能显示一个服务名，
    // 看不出暴露面。实例节点的标题直接就是监听地址。
    assert!(body.contains("\"objectKind\": \"ServiceEntity\""));
    assert!(body.contains("\"objectKind\": \"ServiceInstance\""));
    assert!(body.contains("\"endpoints\""));
    assert!(body.contains("\"port\": 22"));
    assert!(body.contains("tcp/22 0.0.0.0"));
    assert!(body.contains("\"edgeKind\": \"host_service_assoc\""));
    // 没 pid 的那个端口不该凭空造一个服务出来。
    assert!(!body.contains("\"port\": 9999"));
}

#[tokio::test]
async fn http_router_returns_network_topology_for_a_segment() {
    let app = TopologyMonolith::new_in_memory();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/atlas_edge_network_hosts_sample.jsonl");
    app.replay_jsonl(fixture).unwrap();

    // 同一网段上的两台主机：网段视图应该把两台都带出来。
    let store = app.store().unwrap();
    let tenant_id = store
        .list_all_hosts(Page::default())
        .unwrap()
        .into_iter()
        .next()
        .unwrap()
        .tenant_id;
    let segment_id = store
        .list_network_segments(tenant_id, Page::default())
        .unwrap()
        .into_iter()
        .next()
        .unwrap()
        .network_segment_id;

    let router = build_http_router(HttpAppState::new(app));
    let response = router
        .oneshot(
            Request::builder()
                .uri(format!("/api/topology/network/{segment_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(payload["status"], "ok");
    assert_eq!(payload["data"]["metadata"]["hostCount"], 2);
    let nodes = payload["data"]["nodes"].as_array().unwrap();
    assert_eq!(
        nodes
            .iter()
            .filter(|node| node["objectKind"] == "NetworkSegment")
            .count(),
        1
    );
    assert_eq!(
        nodes
            .iter()
            .filter(|node| node["objectKind"] == "HostInventory")
            .count(),
        2
    );
    // 每个主机到网段一条关联边，边上带接口名（界面靠它显示 eth0 而不是 CIDR）。
    let edges = payload["data"]["edges"].as_array().unwrap();
    assert_eq!(edges.len(), 2);
    assert!(
        edges
            .iter()
            .all(|edge| edge["edgeKind"] == "host_network_assoc")
    );
    assert!(
        edges
            .iter()
            .all(|edge| edge["properties"]["ifaceName"] == "eth0")
    );
}

#[tokio::test]
async fn service_topology_includes_the_container_holding_the_instance() {
    let app = TopologyMonolith::new_in_memory();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/atlas_edge_container_sample.jsonl");
    app.replay_jsonl(fixture).unwrap();

    let store = app.store().unwrap();
    let service_id = store
        .list_all_hosts(Page::default())
        .unwrap()
        .into_iter()
        .next()
        .map(|host| host.tenant_id)
        .map(|tenant_id| {
            store
                .list_services(tenant_id, Page::default())
                .unwrap()
                .into_iter()
                // 容器带 k8s 线索后，服务按工作负载识别（external_ref = k8s:…），
                // 不再是可执行名 `nginx`；这里只关心「服务能不能找到它的容器」。
                .find(|service| {
                    service
                        .external_ref
                        .as_deref()
                        .is_some_and(|value| value.starts_with("k8s:"))
                })
                .unwrap()
                .service_id
        })
        .unwrap();

    let router = build_http_router(HttpAppState::new(app));
    let response = router
        .oneshot(
            Request::builder()
                .uri(format!("/api/topology/service/{service_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();
    let nodes = payload["data"]["nodes"].as_array().unwrap();
    let edges = payload["data"]["edges"].as_array().unwrap();

    let container_nodes: Vec<&Value> = nodes
        .iter()
        .filter(|node| node["objectKind"] == "ContainerRuntime")
        .collect();
    assert_eq!(container_nodes.len(), 1);
    assert_eq!(container_nodes[0]["label"], "nginx");

    let container_edges: Vec<&Value> = edges
        .iter()
        .filter(|edge| edge["edgeKind"] == "container_service_assoc")
        .collect();
    assert_eq!(container_edges.len(), 1);
    let instance_node = nodes
        .iter()
        .find(|node| node["id"] == container_edges[0]["target"])
        .unwrap();
    assert_eq!(instance_node["objectKind"], "ServiceInstance");
}

#[tokio::test]
async fn http_router_draws_the_container_layer_with_service_edges() {
    let app = TopologyMonolith::new_in_memory();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/atlas_edge_container_sample.jsonl");
    app.replay_jsonl(fixture).unwrap();

    let host_id = app
        .store()
        .unwrap()
        .list_all_hosts(Page::default())
        .unwrap()
        .into_iter()
        .next()
        .unwrap()
        .host_id;

    let router = build_http_router(HttpAppState::new(app));
    let response = router
        .oneshot(
            Request::builder()
                .uri(format!("/api/topology/host/{host_id}/processes"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();
    let nodes = payload["data"]["nodes"].as_array().unwrap();
    let edges = payload["data"]["edges"].as_array().unwrap();

    let container_nodes: Vec<&Value> = nodes
        .iter()
        .filter(|node| node["objectKind"] == "ContainerRuntime")
        .collect();
    assert_eq!(container_nodes.len(), 2);
    assert_eq!(container_nodes[0]["label"], "nginx");
    assert_eq!(
        container_nodes[0]["properties"]["runtimeType"],
        "Containerd"
    );
    assert_eq!(container_nodes[0]["properties"]["imageRef"], "nginx:1.27");

    // 容器挂在主机下
    assert_eq!(
        edges
            .iter()
            .filter(|edge| edge["edgeKind"] == "host_container_assoc")
            .count(),
        2
    );

    // nginx 实例落在 nginx 容器里：端口证据写的 Container 绑定被画成一条边
    let container_edges: Vec<&Value> = edges
        .iter()
        .filter(|edge| edge["edgeKind"] == "container_service_assoc")
        .collect();
    assert_eq!(container_edges.len(), 1);
    assert!(
        container_edges[0]["source"]
            .as_str()
            .unwrap()
            .starts_with("container:")
    );
    let instance_node = nodes
        .iter()
        .find(|node| node["id"] == container_edges[0]["target"])
        .unwrap();
    assert_eq!(instance_node["objectKind"], "ServiceInstance");
}

#[tokio::test]
async fn http_router_exposes_containers_on_the_host_view() {
    let app = TopologyMonolith::new_in_memory();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/atlas_edge_container_sample.jsonl");
    app.replay_jsonl(fixture).unwrap();

    let host_id = app
        .store()
        .unwrap()
        .list_all_hosts(Page::default())
        .unwrap()
        .into_iter()
        .next()
        .unwrap()
        .host_id;

    let router = build_http_router(HttpAppState::new(app));
    let response = router
        .oneshot(
            Request::builder()
                .uri(format!("/api/topology/host/{host_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();

    let containers = payload["data"]["containers"].as_array().unwrap();
    assert_eq!(containers.len(), 2);
    // 嵌套的 domain 对象保持 snake_case（与 services / processGroups 一致），
    // 只有 HTTP 自己的 DTO 字段是 camelCase。
    assert_eq!(containers[0]["container_name"], "nginx");
    assert_eq!(containers[0]["runtime_type"], "Containerd");
    assert_eq!(containers[0]["image_ref"], "nginx:1.27");
    assert_eq!(containers[0]["pod_name"], "nginx-abc");
    assert_eq!(containers[1]["container_name"], "redis");
    assert!(containers[1]["pod_name"].is_null());
}

#[tokio::test]
async fn http_router_lists_services_by_spread() {
    let app = TopologyMonolith::new_in_memory();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/atlas_edge_service_shared_sample.jsonl");
    app.replay_jsonl(fixture).unwrap();

    let router = build_http_router(HttpAppState::new(app));
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/services")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();

    let services = payload["data"]["services"].as_array().unwrap();
    assert_eq!(services.len(), 2);
    // 铺得广的排前面：sshd 两台机都在跑，nginx 只在一台上。
    assert_eq!(services[0]["name"], "sshd");
    assert_eq!(services[0]["instanceCount"], 2);
    assert_eq!(services[0]["hostCount"], 2);
    assert_eq!(services[1]["name"], "nginx");
    assert_eq!(services[1]["hostCount"], 1);
}

#[tokio::test]
async fn http_router_lists_no_services_for_an_empty_catalog() {
    let app = TopologyMonolith::new_in_memory();
    let router = build_http_router(HttpAppState::new(app));
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/services")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(payload["data"]["services"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn http_router_returns_404_for_unknown_network() {
    let app = TopologyMonolith::new_in_memory();
    let router = build_http_router(HttpAppState::new(app));
    let response = router
        .oneshot(
            Request::builder()
                .uri(format!("/api/topology/network/{}", uuid::Uuid::new_v4()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn http_router_returns_service_topology_across_hosts() {
    let app = TopologyMonolith::new_in_memory();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/atlas_edge_service_shared_sample.jsonl");
    app.replay_jsonl(fixture).unwrap();

    // 同一套 sshd 跑在两台主机上：服务视图要把两台主机、两个实例、两个监听进程都带出来。
    let store = app.store().unwrap();
    let tenant_id = store
        .list_all_hosts(Page::default())
        .unwrap()
        .into_iter()
        .next()
        .unwrap()
        .tenant_id;
    let service_id = store
        .list_services(tenant_id, Page::default())
        .unwrap()
        .into_iter()
        .find(|service| service.name == "sshd")
        .unwrap()
        .service_id;

    let router = build_http_router(HttpAppState::new(app));
    let response = router
        .oneshot(
            Request::builder()
                .uri(format!("/api/topology/service/{service_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(payload["status"], "ok");
    assert_eq!(payload["data"]["metadata"]["hostCount"], 2);
    let nodes = payload["data"]["nodes"].as_array().unwrap();
    assert_eq!(
        nodes
            .iter()
            .filter(|node| node["objectKind"] == "ServiceEntity")
            .count(),
        1
    );
    assert_eq!(
        nodes
            .iter()
            .filter(|node| node["objectKind"] == "ServiceInstance")
            .count(),
        2
    );
    assert_eq!(
        nodes
            .iter()
            .filter(|node| node["objectKind"] == "HostInventory")
            .count(),
        2
    );
    assert_eq!(
        nodes
            .iter()
            .filter(|node| node["objectKind"] == "ProcessRuntime")
            .count(),
        2
    );

    let edges = payload["data"]["edges"].as_array().unwrap();
    for edge_kind in [
        "host_service_assoc",
        "service_instance_assoc",
        "process_service_assoc",
    ] {
        assert_eq!(
            edges
                .iter()
                .filter(|edge| edge["edgeKind"] == edge_kind)
                .count(),
            2,
            "{edge_kind} should appear once per host/instance"
        );
    }

    // 服务节点上的端点取所有实例的并集并去重：0.0.0.0:22 两台各一份合成一个。
    let service_node = nodes
        .iter()
        .find(|node| node["objectKind"] == "ServiceEntity")
        .unwrap();
    let endpoints = service_node["properties"]["endpoints"].as_array().unwrap();
    assert_eq!(endpoints.len(), 2);
    assert!(
        endpoints
            .iter()
            .any(|endpoint| endpoint["port"] == 22 && endpoint["address"] == "10.30.0.11")
    );
    // nginx 是另一个服务，不该被卷进 sshd 的视图。
    assert!(!endpoints.iter().any(|endpoint| endpoint["port"] == 8080));
}

#[tokio::test]
async fn http_router_returns_404_for_unknown_service() {
    let app = TopologyMonolith::new_in_memory();
    let router = build_http_router(HttpAppState::new(app));
    let response = router
        .oneshot(
            Request::builder()
                .uri(format!("/api/topology/service/{}", uuid::Uuid::new_v4()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn http_router_lists_hosts_with_scale_metrics() {
    let app = TopologyMonolith::new_in_memory();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/atlas_edge_service_endpoint_sample.jsonl");
    app.replay_jsonl(fixture).unwrap();

    let router = build_http_router(HttpAppState::new(app));
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/hosts")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(payload["status"], "ok");
    let hosts = payload["data"]["hosts"].as_array().unwrap();
    assert_eq!(hosts.len(), 1);
    assert_eq!(hosts[0]["hostName"], "local-host");
    // 两个进程都是活的；退役进程不计数。
    assert_eq!(hosts[0]["processCount"], 2);
    assert_eq!(hosts[0]["segmentCount"], 0);
    assert_eq!(hosts[0]["stale"], false);
    assert!(hosts[0]["lastInventoryAt"].as_str().is_some());
    // 可达性是独立的一个轴。这份回放数据的采集时间固定在过去，所以它是 silent，
    // 而 `stale` 依然是 false —— 「很久没上报」不等于「不存在」。
    let observation = hosts[0]["observationState"].as_str().unwrap_or_default();
    assert!(
        ["live", "quiet", "silent"].contains(&observation),
        "unexpected observationState: {observation}"
    );
    assert_eq!(hosts[0]["stale"], false, "可达性标签不能影响存在性判定");
}

#[tokio::test]
async fn http_router_hides_stale_hosts_unless_asked() {
    let app = TopologyMonolith::new_in_memory();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/atlas_edge_host_process_sample.jsonl");
    app.replay_jsonl(fixture).unwrap();

    let router = build_http_router(HttpAppState::new(app));
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/hosts?lifecycle=all")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();
    // 默认会滤掉退役主机；显式带上 lifecycle=all 时至少要包含现役那一台。
    let hosts = payload["data"]["hosts"].as_array().unwrap();
    assert!(!hosts.is_empty());
    assert!(hosts.iter().any(|host| host["stale"] == false));
}

/// 一台主机的生命周期测试数据：`age_days` 天前最后一次被观测。
fn lifecycle_host(
    tenant: atlas_domain::TenantId,
    name: &str,
    age_days: i64,
    stale: bool,
) -> atlas_domain::HostInventory {
    let now = chrono::Utc::now();
    atlas_domain::HostInventory {
        host_id: Uuid::new_v4(),
        tenant_id: tenant,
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
        created_at: now - chrono::Duration::days(age_days + 1),
        last_inventory_at: now - chrono::Duration::days(age_days),
        stale_at: stale.then_some(now),
        miss_count: if stale { 3 } else { 0 },
        ingest_scope: None,
    }
}

async fn host_names(router: &axum::Router, uri: &str) -> (StatusCode, Vec<String>) {
    let response = router
        .clone()
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let names = payload["data"]["hosts"]
        .as_array()
        .map(|hosts| {
            hosts
                .iter()
                .filter_map(|host| host["hostName"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    (status, names)
}

#[tokio::test]
async fn host_lifecycle_separates_active_retired_and_unobserved() {
    let app = TopologyMonolith::new_in_memory();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let active = lifecycle_host(tenant, "active-host", 0, false);
    // 8 天无任何来源刷新：既没有 agent 上报，也没有云采集。
    let unobserved = lifecycle_host(tenant, "gone-host", 8, false);
    let retired = lifecycle_host(tenant, "retired-host", 30, true);
    {
        let store = app.store().unwrap();
        store.upsert_host(&active).unwrap();
        store.upsert_host(&unobserved).unwrap();
        store.upsert_host(&retired).unwrap();
    }

    let router = build_http_router(HttpAppState::new(app));

    // 缺省 = active：已退役的不出现；「长期无观测」但尚未退役的仍是现役资产，
    // 只是会同时出现在 unobserved 候选里（退役是人的决定，不是自动隐藏）。
    let (status, names) = host_names(&router, "/api/hosts").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        names,
        vec!["active-host".to_string(), "gone-host".to_string()]
    );

    let (status, names) = host_names(&router, "/api/hosts?lifecycle=unobserved").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(names, vec!["gone-host".to_string()]);

    let (status, names) = host_names(&router, "/api/hosts?lifecycle=retired").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(names, vec!["retired-host".to_string()]);

    let (status, _) = host_names(&router, "/api/hosts?lifecycle=bogus").await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "未知 lifecycle 不能被当成 all"
    );
}

#[tokio::test]
async fn topology_canvas_hides_retired_hosts() {
    // 退役是人的决定：退役之后这台机就不该再出现在资产总览里，
    // 否则「已退役」和「还在跑」会同时挂在画布上。
    let app = TopologyMonolith::new_in_memory();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let active_a = lifecycle_host(tenant, "active-a", 0, false);
    let active_b = lifecycle_host(tenant, "active-b", 0, false);
    let retired = lifecycle_host(tenant, "retired-host", 30, true);
    {
        let store = app.store().unwrap();
        store.upsert_host(&active_a).unwrap();
        store.upsert_host(&active_b).unwrap();
        store.upsert_host(&retired).unwrap();
    }

    let router = build_http_router(HttpAppState::new(app));
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/topology/host/first/processes")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();

    let mut labels: Vec<&str> = payload["data"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|node| node["objectKind"] == "HostInventory")
        .filter_map(|node| node["label"].as_str())
        .collect();
    labels.sort_unstable();
    assert_eq!(labels, vec!["active-a", "active-b"]);
    assert_eq!(payload["data"]["metadata"]["hostCount"], 2);
    assert!(
        !payload["data"].to_string().contains("retired-host"),
        "退役主机连属性都不该出现在画布图里: {payload}"
    );
}

#[tokio::test]
async fn retiring_a_host_is_idempotent_and_moves_it_out_of_the_candidate_list() {
    let app = TopologyMonolith::new_in_memory();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let unobserved = lifecycle_host(tenant, "gone-host", 8, false);
    let host_id = unobserved.host_id;
    app.store().unwrap().upsert_host(&unobserved).unwrap();

    let router = build_http_router(HttpAppState::new(app));
    let retire = |router: &axum::Router| {
        router.clone().oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/hosts/{host_id}/retire"))
                .body(Body::empty())
                .unwrap(),
        )
    };

    let response = retire(&router).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(payload["data"]["retired"], true);
    assert!(payload["data"]["retiredAt"].as_str().is_some());

    // 幂等：再退一次仍然 200，不报冲突。
    let response = retire(&router).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    // 退役后不再出现在候选里。
    let (status, names) = host_names(&router, "/api/hosts?lifecycle=unobserved").await;
    assert_eq!(status, StatusCode::OK);
    assert!(names.is_empty(), "已退役的主机不该还在候选里");

    // 不存在的主机 → 404。
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/hosts/{}/retire", Uuid::new_v4()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn host_list_exposes_the_unobserved_flag_from_the_server() {
    let app = TopologyMonolith::new_in_memory();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let active = lifecycle_host(tenant, "active-host", 0, false);
    let gone = lifecycle_host(tenant, "gone-host", 8, false);
    let retired = lifecycle_host(tenant, "retired-host", 30, true);
    {
        let store = app.store().unwrap();
        store.upsert_host(&active).unwrap();
        store.upsert_host(&gone).unwrap();
        store.upsert_host(&retired).unwrap();
    }

    let router = build_http_router(HttpAppState::new(app));
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/hosts?lifecycle=all&limit=50")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();
    let hosts = payload["data"]["hosts"].as_array().unwrap();
    let flag = |name: &str| {
        hosts
            .iter()
            .find(|host| host["hostName"] == name)
            .unwrap_or_else(|| panic!("missing host {name}"))["unobserved"]
            .as_bool()
            .unwrap()
    };

    assert!(!flag("active-host"));
    assert!(flag("gone-host"), "长期无观测的主机要带 unobserved=true");
    assert!(!flag("retired-host"), "已退役的不再是候选");
}

#[tokio::test]
async fn unobserved_candidates_are_filtered_before_paging() {
    // 回归：如果先按 page 取主机再过滤，前面几页的现役行会把候选整页挤掉。
    let app = TopologyMonolith::new_in_memory();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    {
        let store = app.store().unwrap();
        for index in 0..3 {
            let host = lifecycle_host(tenant, &format!("a-active-{index}"), 0, false);
            store.upsert_host(&host).unwrap();
        }
        // 按 host_name 排序，候选排在现役之后。
        let gone = lifecycle_host(tenant, "z-gone", 8, false);
        store.upsert_host(&gone).unwrap();
    }

    let router = build_http_router(HttpAppState::new(app));
    let (status, names) = host_names(&router, "/api/hosts?lifecycle=unobserved&limit=1").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(names, vec!["z-gone".to_string()], "候选不能被分页挤掉");
}

#[tokio::test]
async fn retiring_a_host_that_is_still_observed_is_rejected() {
    let app = TopologyMonolith::new_in_memory();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    // 刚被观测：不是候选，接口必须拒绝（否则下一轮采集就把它复活，等于静默失败）。
    let active = lifecycle_host(tenant, "active-host", 0, false);
    let host_id = active.host_id;
    app.store().unwrap().upsert_host(&active).unwrap();

    let router = build_http_router(HttpAppState::new(app));
    let response = router
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/hosts/{host_id}/retire"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn http_router_overview_graph_is_asset_overview_only() {
    // 多主机 = 资产总览：画布只画主机卡与共享网段。
    // 后端也就不该把进程树塞进响应（一个 12 台机 / 2800 进程的站点是 ~2.8 MB，
    // 浏览器下载完会把它们全丢掉）。
    let app = TopologyMonolith::new_in_memory();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/atlas_edge_network_hosts_sample.jsonl");
    app.replay_jsonl(fixture).unwrap();

    let router = build_http_router(HttpAppState::new(app));
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/topology/host/first/processes")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(payload["status"], "ok");
    // 规模仍然要对：总览页的「N 台机 / N 个进程」读的是 metadata。
    assert_eq!(payload["data"]["metadata"]["hostCount"], 2);
    assert_eq!(payload["data"]["metadata"]["processCount"], 2);

    let nodes = payload["data"]["nodes"].as_array().unwrap();
    assert_eq!(
        nodes
            .iter()
            .filter(|node| node["objectKind"] == "HostInventory")
            .count(),
        2
    );
    assert_eq!(
        nodes
            .iter()
            .filter(|node| node["objectKind"] == "NetworkSegment")
            .count(),
        1
    );
    // 主机内部细节一个都不带。
    assert!(
        nodes.iter().all(|node| matches!(
            node["objectKind"].as_str(),
            Some("HostInventory") | Some("NetworkSegment")
        )),
        "总览图只该有主机与网段节点: {nodes:?}"
    );
    assert!(
        payload["data"]["edges"]
            .as_array()
            .unwrap()
            .iter()
            .all(|edge| edge["edgeKind"] == "host_network_assoc")
    );
}

#[test]
fn export_visualization_keeps_the_full_fleet_graph() {
    // 首屏为了体积只给资产总览，但**导出是给人翻的**：无论几台主机都导完整图
    // （`FleetShape::Detailed`）。这条用例守住“导出不被首屏的优化顺手抽掉”。
    let app = TopologyMonolith::new_in_memory();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/atlas_edge_network_hosts_sample.jsonl");
    app.replay_jsonl(fixture).unwrap();

    let path = std::env::temp_dir().join("wist-atlas-export-full-graph.json");
    app.run(MonolithInput::ExportVisualization(path.clone()))
        .unwrap();

    let payload: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let _ = std::fs::remove_file(&path);

    let kinds: Vec<&str> = payload["data"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|node| node["objectKind"].as_str())
        .collect();
    assert!(kinds.contains(&"HostInventory"));
    assert!(
        kinds.contains(&"ProcessSummary") && kinds.contains(&"ProcessRuntime"),
        "导出必须是完整图: {kinds:?}"
    );
}

#[tokio::test]
async fn http_router_returns_first_host_process_topology_in_memory() {
    let app = TopologyMonolith::new_in_memory();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/atlas_edge_host_process_sample.jsonl");
    app.replay_jsonl(fixture).unwrap();

    let router = build_http_router(HttpAppState::new(app));
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/topology/host/first/processes")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn http_router_returns_structured_host_topology_with_services_and_processes() {
    let app = TopologyMonolith::new_in_memory();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/atlas_edge_service_binding_sample.jsonl");
    app.replay_jsonl(fixture).unwrap();

    let host_id = app
        .store()
        .and_then(|store| CatalogStore::list_all_hosts(store, Page::default()).ok())
        .unwrap()
        .into_iter()
        .next()
        .unwrap()
        .host_id;

    let router = build_http_router(HttpAppState::new(app));
    let response = router
        .oneshot(
            Request::builder()
                .uri(format!("/api/topology/host/{host_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);

    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(payload["status"], "ok");
    assert_eq!(payload["data"]["host"]["hostName"], "local-host");
    assert_eq!(
        payload["data"]["processGroups"].as_array().unwrap().len(),
        1
    );
    assert_eq!(payload["data"]["processes"].as_array().unwrap().len(), 1);
    assert_eq!(payload["data"]["services"].as_array().unwrap().len(), 1);
    assert_eq!(payload["data"]["services"][0]["service"]["name"], "sshd");
    assert!(payload["data"]["services"][0]["primary_score"].is_number());
    assert_eq!(
        payload["data"]["services"][0]["instances"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        payload["data"]["services"][0]["instances"][0]["processes"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn http_router_returns_simplified_host_services_topology() {
    let app = TopologyMonolith::new_in_memory();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/atlas_edge_service_binding_sample.jsonl");
    app.replay_jsonl(fixture).unwrap();

    let host_id = app
        .store()
        .and_then(|store| CatalogStore::list_all_hosts(store, Page::default()).ok())
        .unwrap()
        .into_iter()
        .next()
        .unwrap()
        .host_id;

    let router = build_http_router(HttpAppState::new(app));
    let response = router
        .oneshot(
            Request::builder()
                .uri(format!("/api/topology/host/{host_id}/services"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(payload["status"], "ok");
    let nodes = payload["data"]["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), 2);
    let host = nodes
        .iter()
        .find(|node| node["objectKind"] == "HostInventory")
        .expect("host node");
    assert_eq!(host["label"], "local-host");
    assert_eq!(host["properties"]["processCount"], 1);
    assert!(
        host["properties"]["segmentCount"].is_number(),
        "简化图没有网段节点，主机卡靠属性拿规模指标"
    );
    let service = nodes
        .iter()
        .find(|node| node["objectKind"] == "ServiceEntity")
        .expect("service node");
    assert_eq!(service["label"], "sshd");
    assert_eq!(service["properties"]["instanceCount"], 1);
    assert!(service["properties"]["primaryScore"].is_number());
    let edges = payload["data"]["edges"].as_array().unwrap();
    assert_eq!(edges.len(), 1);
    assert_eq!(edges[0]["edgeKind"], "host_service_assoc");
}

#[tokio::test]
async fn http_router_returns_host_services_view() {
    let app = TopologyMonolith::new_in_memory();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/atlas_edge_service_binding_sample.jsonl");
    app.replay_jsonl(fixture).unwrap();

    let host_id = app
        .store()
        .and_then(|store| CatalogStore::list_all_hosts(store, Page::default()).ok())
        .unwrap()
        .into_iter()
        .next()
        .unwrap()
        .host_id;

    let router = build_http_router(HttpAppState::new(app));
    let response = router
        .oneshot(
            Request::builder()
                .uri(format!("/api/hosts/{host_id}/services"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);

    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(payload["status"], "ok");
    assert_eq!(payload["data"]["host"]["id"], host_id.to_string());
    assert_eq!(payload["data"]["host"]["hostName"], "local-host");
    let services = payload["data"]["services"].as_array().unwrap();
    assert_eq!(services.len(), 1);
    assert_eq!(services[0]["service"]["name"], "sshd");
    assert_eq!(services[0]["instances"].as_array().unwrap().len(), 1);
    assert!(services[0]["instances"][0]["endpoints"].is_array());
    assert!(services[0]["primary_score"].is_number());
    assert!(services[0]["primary_reasons"].is_array());
    // sshd 是基础设施组件，不标主服务，primary_rank 应省略。
    assert!(services[0].get("primary_rank").is_none());
}

#[tokio::test]
async fn http_router_host_services_rejects_invalid_and_unknown_hosts() {
    let router = build_http_router(HttpAppState::new(TopologyMonolith::new_in_memory()));
    for (uri, expected) in [
        ("/api/hosts/not-a-uuid/services", StatusCode::BAD_REQUEST),
        (
            "/api/topology/host/not-a-uuid/services",
            StatusCode::BAD_REQUEST,
        ),
        (
            "/api/hosts/00000000-0000-0000-0000-000000000000/services",
            StatusCode::NOT_FOUND,
        ),
        (
            "/api/topology/host/00000000-0000-0000-0000-000000000000/services",
            StatusCode::NOT_FOUND,
        ),
    ] {
        let response = router
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), expected, "{uri}");
    }
}

/// 简化图直接投影服务清单：不再带进程 / 容器 / 网段，但节点属性要带全
/// （端点、实例数、主服务排名与依据）。
#[tokio::test]
async fn host_services_graph_projects_primary_services_attribute() {
    use atlas_api::TopologyIngestService;
    use atlas_domain::{IngestEnvelope, IngestMode, SourceKind, TenantId};

    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(uuid::Uuid::new_v4());
    let payload = serde_json::json!({
        "hosts": [{
            "host_name": "node-a",
            "machine_id": "hostname:node-a",
            "external_ref": "hostname:node-a"
        }],
        "processes": [
            {"pid": 100, "executable": "/opt/app/server", "host_ref": "node-a"},
            {"pid": 200, "executable": "/usr/sbin/sshd", "host_ref": "node-a"}
        ],
        "service_endpoints": [
            {"protocol": "tcp", "address": "0.0.0.0", "port": 8080, "pid": 100,
             "host_ref": "node-a", "process_executable": "/opt/app/server"},
            {"protocol": "tcp", "address": "0.0.0.0", "port": 22, "pid": 200,
             "host_ref": "node-a", "process_executable": "/usr/sbin/sshd"}
        ]
    });
    service
        .submit_and_materialize_async(IngestEnvelope {
            ingest_id: "ing-host-services-graph".to_string(),
            source_kind: SourceKind::EdgeDiscovery,
            source_name: "wist:agent-01".to_string(),
            ingest_mode: IngestMode::Snapshot,
            tenant_id,
            environment_id: None,
            observed_at: None,
            received_at: chrono::Utc::now(),
            payload_ref: None,
            payload_inline: Some(payload),
            metadata: Default::default(),
        })
        .await
        .expect("ingest");

    let host_id = CatalogStore::list_hosts(service.store(), tenant_id, Page::default())
        .expect("list hosts")
        .into_iter()
        .next()
        .expect("host")
        .host_id;
    let graph = crate::graph::build_host_services_graph_async(service.store().clone(), host_id)
        .await
        .expect("build graph")
        .expect("host exists");
    let value = serde_json::to_value(&graph).expect("graph to json");

    assert_eq!(value["metadata"]["hostCount"], 1);
    assert_eq!(value["metadata"]["processCount"], 2);
    let nodes = value["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), 3, "1 主机 + 2 个去重服务，没有进程 / 网段节点");
    assert!(nodes.iter().all(|node| matches!(
        node["objectKind"].as_str(),
        Some("HostInventory" | "ServiceEntity")
    )));
    let host = nodes
        .iter()
        .find(|node| node["objectKind"] == "HostInventory")
        .expect("host node");
    assert_eq!(host["properties"]["processCount"], 2);
    assert_eq!(host["properties"]["segmentCount"], 0);

    let server = nodes
        .iter()
        .find(|node| node["label"] == "server")
        .expect("server node");
    assert_eq!(server["properties"]["instanceCount"], 1);
    assert_eq!(server["properties"]["primaryRank"], 1);
    assert!(server["properties"]["primaryScore"].as_i64().unwrap() >= 20);
    assert!(
        server["properties"]["primaryReasons"]
            .as_array()
            .is_some_and(|reasons| !reasons.is_empty())
    );
    assert_eq!(server["properties"]["endpoints"][0]["port"], 8080);

    let sshd = nodes
        .iter()
        .find(|node| node["label"] == "sshd")
        .expect("sshd node");
    assert!(sshd["properties"].get("primaryRank").is_none());
    assert!(
        sshd["properties"]["primaryReasons"]
            .as_array()
            .unwrap()
            .iter()
            .any(|reason| reason == "基础设施组件")
    );

    let edges = value["edges"].as_array().unwrap();
    assert_eq!(edges.len(), 2);
    assert!(
        edges
            .iter()
            .all(|edge| edge["edgeKind"] == "host_service_assoc")
    );
}

#[tokio::test]
async fn http_router_returns_first_host_topology() {
    let app = TopologyMonolith::new_in_memory();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/atlas_edge_service_binding_sample.jsonl");
    app.replay_jsonl(fixture).unwrap();

    let router = build_http_router(HttpAppState::new(app));
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/topology/host/first")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);

    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(payload["status"], "ok");
    assert_eq!(payload["data"]["host"]["hostName"], "local-host");
    assert_eq!(payload["data"]["services"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn http_router_returns_host_process_overview() {
    let app = TopologyMonolith::new_in_memory();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/atlas_edge_host_process_sample.jsonl");
    app.replay_jsonl(fixture).unwrap();

    let host_id = app
        .store()
        .and_then(|store| CatalogStore::list_all_hosts(store, Page::default()).ok())
        .unwrap()
        .into_iter()
        .next()
        .unwrap()
        .host_id;

    let router = build_http_router(HttpAppState::new(app));
    let response = router
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/api/topology/host/{host_id}/process-overview?top_n=5"
                ))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);

    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(payload["status"], "ok");
    assert_eq!(payload["data"]["host"]["hostName"], "local-host");
    assert_eq!(payload["data"]["totalProcesses"], 1);
    assert_eq!(payload["data"]["totalGroups"], 1);
    assert_eq!(payload["data"]["topGroups"].as_array().unwrap().len(), 1);
    assert_eq!(payload["data"]["truncatedGroupCount"], 0);
}

#[tokio::test]
async fn http_router_returns_host_process_groups_page() {
    let app = TopologyMonolith::new_in_memory();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/atlas_edge_host_process_sample.jsonl");
    app.replay_jsonl(fixture).unwrap();

    let host_id = app
        .store()
        .and_then(|store| CatalogStore::list_all_hosts(store, Page::default()).ok())
        .unwrap()
        .into_iter()
        .next()
        .unwrap()
        .host_id;

    let router = build_http_router(HttpAppState::new(app));
    let response = router
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/api/topology/host/{host_id}/process-groups?limit=10&offset=0"
                ))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);

    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(payload["status"], "ok");
    assert_eq!(payload["data"]["host"]["hostName"], "local-host");
    assert_eq!(payload["data"]["totalProcesses"], 1);
    assert_eq!(payload["data"]["totalGroups"], 1);
    assert_eq!(payload["data"]["groups"].as_array().unwrap().len(), 1);
    assert_eq!(payload["data"]["limit"], 10);
    assert_eq!(payload["data"]["offset"], 0);
    assert_eq!(payload["data"]["hasMore"], false);
}

// ── HTTP 接收（DSNAP → atlas）────────────────────────────────

const INGEST_TENANT: &str = "4d3c2b1a-0000-4000-8000-000000000001";

/// 造一行**真形状**的 sink 记录：`body` 是 `ReportDiscoverySnapshot` 的 JSON 字符串，
/// 外面再套 wparse 的 OML 信封。与网关 `agent-discovery.jsonl` 的一行同构。
fn dsnap_sink_line(host_name: &str) -> String {
    let observed_at = "2026-10-26T02:20:30Z";
    let report = serde_json::json!({
        "api_version": "v1",
        "kind": "report_discovery_snapshot",
        "report_id": format!("disc_{host_name}"),
        "agent_id": format!("agent-{host_name}"),
        "instance_id": format!("agent-{host_name}"),
        "snapshot_id": format!("snap-{host_name}"),
        "revision": 1,
        "generated_at": observed_at,
        "report_attempt": 1,
        "report_mode": "full_snapshot",
        "reported_at": observed_at,
        "snapshot": {
            "schema_version": "v1",
            "snapshot_id": format!("snap-{host_name}"),
            "revision": 1,
            "generated_at": observed_at,
            "origins": [],
            "resources": [
                {
                    "resource_id": format!("machine-{host_name}"),
                    "kind": "host",
                    "origin_idx": 0,
                    "attributes": {
                        "host.id": format!("machine-{host_name}"),
                        "host.name": host_name,
                        "os.name": "Ubuntu",
                        "os.type": "linux",
                        "os.version": "6.8.0",
                        "host.arch": "x86_64"
                    },
                    "discovered_at": observed_at,
                    "last_seen_at": observed_at,
                    "health": "healthy",
                    "source": "host"
                }
            ],
            "targets": []
        }
    });

    serde_json::json!({
        "schema": "v1",
        "agent_id": format!("agent-{host_name}"),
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

/// 两字段信封：`{cust_id, content}`。
fn ingest_request(cust_id: &str, content: Value) -> Request<Body> {
    let body = serde_json::json!({
        "cust_id": cust_id,
        "content": content,
    });
    Request::builder()
        .method("POST")
        .uri("/internal/atlas")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

/// 模拟 HTTP sink 的原始请求体，可覆盖 NDJSON 与 JSON 信封数组。
fn ingest_raw_request(body: String) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri("/internal/atlas")
        .header("content-type", "application/json")
        .body(Body::from(body))
        .unwrap()
}

#[tokio::test]
async fn http_ingest_accepts_ndjson_and_json_envelope_array() {
    for as_array in [false, true] {
        let router = build_http_router(HttpAppState::new(TopologyMonolith::new_in_memory()));
        let writes = [
            serde_json::json!({"cust_id": INGEST_TENANT, "content": dsnap_content("build-01")}),
            serde_json::json!({"cust_id": INGEST_TENANT, "content": dsnap_content("build-02")}),
        ];
        let body = if as_array {
            serde_json::to_string(&writes).unwrap()
        } else {
            format!("{}\n{}", writes[0], writes[1])
        };
        let response = router.oneshot(ingest_raw_request(body)).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let payload = json_body(response).await;
        assert_eq!(payload["ingested"], 2);
        assert_eq!(payload["hosts"], 2);
    }
}

#[tokio::test]
async fn http_ingest_rejects_only_unregistered_records_in_ndjson() {
    let router = build_http_router(cells_state(vec![memory_cell(
        "c-a",
        Uuid::new_v4(),
        "existing-a",
    )]));
    let first = serde_json::json!({"cust_id": "c-a", "content": dsnap_content("build-01")});
    let second = serde_json::json!({"cust_id": "other", "content": dsnap_content("build-02")});
    let response = router
        .clone()
        .oneshot(ingest_raw_request(format!("{first}\n{second}")))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let payload = json_body(response).await;
    assert_eq!(payload["count"], 2);
    assert_eq!(payload["ingested"], 1);
    assert_eq!(payload["rejected"], 1);
    assert_eq!(payload["failures"][0]["index"], 1);
    assert!(
        payload["failures"][0]["detail"]
            .as_str()
            .unwrap()
            .contains("not registered")
    );
    let (status, body) = get_json(&router, "/api/hosts?tenant=c-a").await;
    assert_eq!(status, StatusCode::OK);
    let hosts = body["data"]["hosts"].as_array().unwrap();
    assert_eq!(hosts.len(), 2);
    assert!(hosts.iter().any(|host| host["hostName"] == "build-01"));
}

#[tokio::test]
async fn http_ingest_routes_mixed_registered_tenants_in_ndjson() {
    let router = build_http_router(cells_state(vec![
        memory_cell("c-a", Uuid::new_v4(), "existing-a"),
        memory_cell("c-b", Uuid::new_v4(), "existing-b"),
    ]));
    let first = serde_json::json!({"cust_id": "c-a", "content": dsnap_content("build-a")});
    let second = serde_json::json!({"cust_id": "c-b", "content": dsnap_content("build-b")});
    let response = router
        .clone()
        .oneshot(ingest_raw_request(format!("{first}\n{second}")))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    assert_eq!(payload["ingested"], 2);
    let (_, hosts_a) = get_json(&router, "/api/hosts?tenant=c-a").await;
    let (_, hosts_b) = get_json(&router, "/api/hosts?tenant=c-b").await;
    let names_a: Vec<&str> = hosts_a["data"]["hosts"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|host| host["hostName"].as_str())
        .collect();
    let names_b: Vec<&str> = hosts_b["data"]["hosts"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|host| host["hostName"].as_str())
        .collect();
    assert!(names_a.contains(&"build-a"));
    assert!(!names_a.contains(&"build-b"));
    assert!(names_b.contains(&"build-b"));
    assert!(!names_b.contains(&"build-a"));
}

#[tokio::test]
async fn http_ingest_rejects_malformed_ndjson_before_writing() {
    let router = build_http_router(HttpAppState::new(TopologyMonolith::new_in_memory()));
    let first = serde_json::json!({"cust_id": INGEST_TENANT, "content": dsnap_content("build-01")});
    let response = router
        .clone()
        .oneshot(ingest_raw_request(format!("{first}\n{{invalid")))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let (status, hosts) = host_names(&router, "/api/hosts").await;
    assert_eq!(status, StatusCode::OK);
    assert!(hosts.is_empty());
}

/// 把 sink 行字符串转回 JSON 对象（`content` 里放一个对象）。
fn dsnap_content(host_name: &str) -> Value {
    serde_json::from_str(&dsnap_sink_line(host_name)).unwrap()
}

/// 同 `dsnap_content`，但换一次 revision，并（可选）注入 `governed_software`。
///
/// `software = None` 模拟**旧 agentd**（字段不存在）；`Some([])` 模拟“真的没有治理软件”。
fn dsnap_content_at(host_name: &str, revision: i64, software: Option<Value>) -> Value {
    let mut content = dsnap_content(host_name);
    let report_text = content["body"].as_str().expect("body").to_string();
    let mut report: Value = serde_json::from_str(&report_text).expect("report");
    let snapshot_id = format!("snap-{host_name}-{revision}");
    report["revision"] = serde_json::json!(revision);
    report["snapshot_id"] = serde_json::json!(snapshot_id);
    report["snapshot"]["revision"] = serde_json::json!(revision);
    report["snapshot"]["snapshot_id"] = serde_json::json!(snapshot_id);
    if let Some(software) = software {
        report["snapshot"]["governed_software"] = software;
    }
    content["body"] = serde_json::json!(report.to_string());
    content
}

async fn json_body(response: axum::response::Response) -> Value {
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn http_ingest_accepts_a_dsnap_content_and_writes_the_host() {
    let router = build_http_router(HttpAppState::new(TopologyMonolith::new_in_memory()));

    let response = router
        .clone()
        .oneshot(ingest_request(INGEST_TENANT, dsnap_content("build-01")))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    assert_eq!(payload["status"], "accepted");
    assert_eq!(payload["count"], 1);
    assert_eq!(payload["ingested"], 1);
    assert_eq!(payload["rejected"], 0);
    assert_eq!(payload["hosts"], 1);

    // 走同一个 router 的读接口确认真的落库了（不是只回了个 200）。
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/hosts")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let payload = json_body(response).await;
    let hosts = payload["data"]["hosts"].as_array().unwrap();
    assert_eq!(hosts.len(), 1);
    assert_eq!(hosts[0]["hostName"], "build-01");
    assert_eq!(hosts[0]["osName"], "Ubuntu");
}

#[tokio::test]
async fn software_groups_by_product_id_across_package_names() {
    // 同一个软件在不同平台/发行版下的包名不同（`postgresql-16` / `PostgreSQL 16`），
    // 但产品 id 一样 → 按软件看只算一条，版本列分开。
    let router = build_http_router(HttpAppState::new(TopologyMonolith::new_in_memory()));

    let software = serde_json::json!([
        {
            "anchor_kind": "systemd_unit",
            "anchor_value": "postgresql@16",
            "executable": "/usr/lib/postgresql/16/bin/postgres",
            "package_name": "postgresql-16",
            "product_id": "postgresql",
            "version": "16.4",
            "source": "path_package",
            "roles": ["middleware"],
            "reasons": ["governance_class"]
        },
        {
            "anchor_kind": "windows_service",
            "anchor_value": "postgresql-x64-16",
            "executable": "C:\\Program Files\\PostgreSQL\\16\\bin\\postgres.exe",
            "package_name": "PostgreSQL 16",
            "product_id": "postgresql",
            "version": "16.4-1",
            "source": "registry_uninstall",
            "roles": ["middleware"],
            "reasons": ["governance_class"]
        }
    ]);

    let response = router
        .clone()
        .oneshot(ingest_request(
            INGEST_TENANT,
            dsnap_content_at("build-01", 1, Some(software)),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/software")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let payload = json_body(response).await;
    let groups = payload["data"]["software"].as_array().unwrap();
    assert_eq!(groups.len(), 1, "同一个产品 id 应聚成一条：{groups:?}");
    assert_eq!(groups[0]["key"], "postgresql");
    assert_eq!(groups[0]["productId"], "postgresql");
    assert_eq!(groups[0]["hostCount"], 1);
    assert_eq!(groups[0]["versions"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn dsnap_software_lands_and_sweeps_only_when_the_field_is_reported() {
    let router = build_http_router(HttpAppState::new(TopologyMonolith::new_in_memory()));

    let software = serde_json::json!([{
        "anchor_kind": "systemd_unit",
        "anchor_value": "nginx",
        "executable": "/usr/sbin/nginx",
        "package_name": "nginx",
        "version": "1.24",
        "source": "path_package",
        "roles": ["exposed_service", "middleware"],
        "reasons": ["listener", "governance_class"]
    }]);

    let response = router
        .clone()
        .oneshot(ingest_request(
            INGEST_TENANT,
            dsnap_content_at("build-01", 1, Some(software)),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    // 按软件看：1 个软件、1 台机器、1 个版本。
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/software")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let payload = json_body(response).await;
    let groups = payload["data"]["software"].as_array().unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0]["key"], "nginx");
    assert_eq!(groups[0]["hostCount"], 1);
    assert_eq!(groups[0]["versions"][0]["version"], "1.24");

    // 按主机看：同一个实例。
    let host_id = {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/hosts")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let payload = json_body(response).await;
        payload["data"]["hosts"][0]["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/hosts/{host_id}/software"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let payload = json_body(response).await;
    assert_eq!(payload["data"]["software"].as_array().unwrap().len(), 1);

    // 旧 agentd：字段不存在 → **不能**清扫。
    let response = router
        .clone()
        .oneshot(ingest_request(
            INGEST_TENANT,
            dsnap_content_at("build-01", 2, None),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/software")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let payload = json_body(response).await;
    assert_eq!(
        payload["data"]["software"].as_array().unwrap().len(),
        1,
        "缺字段不能触发清扫"
    );

    // 字段存在但是空数组 → 真的没有治理软件，清扫。
    let response = router
        .clone()
        .oneshot(ingest_request(
            INGEST_TENANT,
            dsnap_content_at("build-01", 3, Some(serde_json::json!([]))),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/software")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let payload = json_body(response).await;
    assert!(
        payload["data"]["software"].as_array().unwrap().is_empty(),
        "空数组要清扫"
    );
}

#[tokio::test]
async fn dsnap_software_accepts_the_macos_app_bundle_anchor() {
    // macOS 的部署位是 `.app` bundle：agentd 发 `app_bundle`，atlas 的 `AnchorKind` 必须认得。
    // 认不得的后果不是“跳过一行”：`materialize_software` 只要有一条映射失败就关掉整台主机的
    // 清扫（`all_planned`），存量行以后永远不会退役。
    let router = build_http_router(HttpAppState::new(TopologyMonolith::new_in_memory()));

    let software = serde_json::json!([{
        "anchor_kind": "app_bundle",
        "anchor_value": "/Applications/SomeDB.app",
        "executable": "/Applications/SomeDB.app/Contents/MacOS/postgres",
        "package_name": "SomeDB",
        "version": "4.2",
        "source": "probe",
        "roles": ["middleware"],
        "reasons": ["governance_class"]
    }]);

    let response = router
        .clone()
        .oneshot(ingest_request(
            INGEST_TENANT,
            dsnap_content_at("mac-01", 1, Some(software)),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let host_id = {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/hosts")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let payload = json_body(response).await;
        payload["data"]["hosts"][0]["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let response = router
        .oneshot(
            Request::builder()
                .uri(format!("/api/hosts/{host_id}/software"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let payload = json_body(response).await;
    let rows = payload["data"]["software"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "app_bundle 必须落库，不能默默地被丢掉");
    assert_eq!(rows[0]["anchorKind"], "app_bundle");
    assert_eq!(rows[0]["packageName"], "SomeDB");
    assert_eq!(rows[0]["version"], "4.2");
    assert_eq!(rows[0]["status"], "identity_missing");
    assert!(rows[0]["identityMissingReason"].is_string());
}

#[tokio::test]
async fn http_ingest_accepts_an_array_in_content() {
    let router = build_http_router(HttpAppState::new(TopologyMonolith::new_in_memory()));
    let content = Value::Array(vec![dsnap_content("build-01"), dsnap_content("build-02")]);

    let response = router
        .oneshot(ingest_request(INGEST_TENANT, content))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    assert_eq!(payload["count"], 2);
    assert_eq!(payload["ingested"], 2);
    assert_eq!(payload["hosts"], 2);
}

#[tokio::test]
async fn http_ingest_rejects_a_non_uuid_cust_id() {
    let router = build_http_router(HttpAppState::new(TopologyMonolith::new_in_memory()));

    let response = router
        .oneshot(ingest_request("tenant-demo", dsnap_content("build-01")))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let payload = json_body(response).await;
    assert_eq!(payload["status"], "rejected");
    assert_eq!(payload["failures"][0]["index"], 0);
    assert!(
        payload["failures"][0]["detail"]
            .as_str()
            .unwrap()
            .contains("UUID"),
        "{payload}"
    );
}

#[tokio::test]
async fn http_ingest_rejects_a_body_that_is_not_the_contract() {
    let router = build_http_router(HttpAppState::new(TopologyMonolith::new_in_memory()));
    // 旧信封（sink 行直接当 body）不再是契约：缺 cust_id / content 就 400。
    let response = router
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/internal/atlas")
                .header("content-type", "application/json")
                .body(Body::from(dsnap_sink_line("build-01")))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let payload = json_body(response).await;
    assert!(
        payload["message"]
            .as_str()
            .unwrap()
            .contains("cust_id, content"),
        "{payload}"
    );
}

#[tokio::test]
async fn http_ingest_rejects_an_empty_cust_id() {
    let router = build_http_router(HttpAppState::new(TopologyMonolith::new_in_memory()));
    let body = serde_json::json!({
        "cust_id": "   ",
        "content": dsnap_content("build-01"),
    });

    let response = router
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/internal/atlas")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(
        json_body(response).await["failures"][0]["detail"]
            .as_str()
            .unwrap()
            .contains("UUID"),
        "空 cust_id 应该按「不是 UUID」报错"
    );
}

#[tokio::test]
async fn http_ingest_reports_a_record_without_body_as_permanent() {
    let router = build_http_router(HttpAppState::new(TopologyMonolith::new_in_memory()));
    // 少了 `body`：数据面这一帧永远修不好，回 400 让它进 rescue 而不是无限重试。
    let record = serde_json::json!({
        "schema": "v1",
        "agent_id": "agent-x",
        "env": "dev"
    });

    let response = router
        .oneshot(ingest_request(INGEST_TENANT, record))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let payload = json_body(response).await;
    assert_eq!(payload["status"], "rejected");
    assert_eq!(payload["ingested"], 0);
    assert_eq!(payload["rejected"], 1);
    assert_eq!(payload["failures"][0]["kind"], "permanent");
    assert_eq!(payload["failures"][0]["index"], 0);
}

#[tokio::test]
async fn http_ingest_rejects_an_invalid_extfact_payload_as_permanent() {
    let router = build_http_router(HttpAppState::new(TopologyMonolith::new_in_memory()));
    // 扩展事实的进程条目缺 `identity`：契约违例，重试无用，应判 permanent（400）而不是 503。
    let fact = serde_json::json!({
        "schema": "wist.extfact.process/v1",
        "observed_at": "2026-12-16T15:40:00Z",
        "command_id": "cmd-bad",
        "topic": "process",
        "host": { "host_name": "node-ext" },
        "processes": [{ "pid": 123, "executable": "/usr/bin/x" }]
    });
    let content = serde_json::json!({
        "schema": "atlas.in.extfact.v1",
        "agent": "agent-ext",
        "env": "dev",
        "body": fact.to_string()
    });

    let response = router
        .oneshot(ingest_request(INGEST_TENANT, content))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let payload = json_body(response).await;
    assert_eq!(payload["ingested"], 0);
    assert_eq!(payload["failures"][0]["kind"], "permanent", "{payload}");
    assert!(
        payload["failures"][0]["detail"]
            .as_str()
            .unwrap()
            .contains("identity"),
        "{payload}"
    );
}

#[tokio::test]
async fn http_router_serves_extended_fact_fields_in_process_view_and_graph() {
    use atlas_api::TopologyIngestService;
    use atlas_domain::{IngestEnvelope, IngestMode, ObservedAt, SourceKind, TenantId};

    let app = TopologyMonolith::new_in_memory();
    let store = app.store().expect("memory store").clone();
    let tenant_id = TenantId(Uuid::parse_str(INGEST_TENANT).unwrap());
    let service = TopologyIngestService::new(store.clone());
    let received_at = chrono::DateTime::parse_from_rfc3339("2026-12-16T16:00:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);

    let host_envelope = IngestEnvelope {
        ingest_id: "http-ext-host".to_string(),
        source_kind: SourceKind::EdgeDiscovery,
        source_name: "wist:agent-http".to_string(),
        ingest_mode: IngestMode::Snapshot,
        tenant_id,
        environment_id: None,
        observed_at: None,
        received_at,
        payload_ref: None,
        payload_inline: Some(serde_json::json!({
            "target_kind": "host",
            "host_name": "node-http",
            "machine_id": "hostname:node-http"
        })),
        metadata: Default::default(),
    };
    service.submit_and_materialize(host_envelope).unwrap();
    let process_envelope = IngestEnvelope {
        ingest_id: "http-ext-discovery".to_string(),
        source_kind: SourceKind::EdgeDiscovery,
        source_name: "wist:agent-http".to_string(),
        ingest_mode: IngestMode::Snapshot,
        tenant_id,
        environment_id: None,
        observed_at: Some(ObservedAt(received_at)),
        received_at,
        payload_ref: None,
        payload_inline: Some(serde_json::json!({
            "processes": [{
                "pid": 231,
                "identity": "ps_lstart:http",
                "executable": "/usr/sbin/sshd",
                "host_name": "node-http",
                "machine_id": "hostname:node-http",
                "observed_at": "2026-01-01T00:00:00Z"
            }]
        })),
        metadata: Default::default(),
    };
    service.submit_and_materialize(process_envelope).unwrap();

    let host = CatalogStore::list_hosts(&store, tenant_id, Page::default())
        .unwrap()
        .into_iter()
        .find(|host| host.host_name == "node-http")
        .expect("host");
    let router = build_http_router(HttpAppState::new(app));
    // 通过 HTTP 写入扩展事实（走 sink 转换 + 分类 + 物化全链路）。
    let fact = serde_json::json!({
        "schema": "wist.extfact.process/v1",
        "observed_at": "2026-01-01T01:00:00Z",
        "command_id": "cmd-http",
        "topic": "process",
        "host": { "host_name": "node-http", "machine_id": "hostname:node-http" },
        "processes": [{
            "pid": 231,
            "identity": "ps_lstart:http",
            "executable": "/usr/sbin/openssh-daemon",
            "ppid": 1,
            "account": { "kind": "unix-uid", "id": "0", "name": "root" },
            "start_time": 1765790000
        }]
    });
    let content = serde_json::json!({
        "schema": "atlas.in.extfact.v1",
        "agent": "agent-http",
        "env": "dev",
        "body": fact.to_string()
    });
    let response = router
        .clone()
        .oneshot(ingest_request(INGEST_TENANT, content))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    assert_eq!(payload["extended_facts"], 1, "{payload}");
    assert_eq!(payload["unresolved_extended_facts"], 0, "{payload}");

    // 同一 command_id 重放一次：仍是 200，不产生第二条扩展事实。
    let replay_content = serde_json::json!({
        "schema": "atlas.in.extfact.v1",
        "agent": "agent-http",
        "env": "dev",
        "body": fact.to_string()
    });
    let response = router
        .clone()
        .oneshot(ingest_request(INGEST_TENANT, replay_content))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    assert_eq!(payload["extended_facts"], 1, "{payload}");
    let facts =
        RuntimeStore::list_process_extended_facts_for_host(&store, host.host_id, Page::default())
            .unwrap();
    assert_eq!(facts.len(), 1, "重放不能产生第二条扩展事实");

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/topology/host/{}", host.host_id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    let process = &payload["data"]["processes"][0];
    assert_eq!(process["pid"], 231);
    assert_eq!(process["identity"], "ps_lstart:http");
    assert_eq!(process["executable"], "/usr/sbin/openssh-daemon");
    assert_eq!(process["ppid"], 1);
    assert_eq!(process["account"]["kind"], "unix-uid");
    assert_eq!(process["account"]["name"], "root");
    assert!(process["start_time"].is_string(), "{payload}");
    assert_eq!(process["extended_fact_command_id"], "cmd-http");
    assert!(
        process["extended_fact_observed_at"].is_string(),
        "{payload}"
    );

    let response = router
        .oneshot(
            Request::builder()
                .uri(format!("/api/topology/host/{}/processes", host.host_id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    let node = payload["data"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["objectKind"] == "ProcessRuntime")
        .expect("process node");
    assert_eq!(node["properties"]["ppid"], 1);
    assert_eq!(node["properties"]["identity"], "ps_lstart:http");
    assert_eq!(node["properties"]["account"]["name"], "root");
    assert!(node["properties"]["startTime"].is_string(), "{payload}");
    assert_eq!(node["properties"]["extendedFactCommandId"], "cmd-http");
    assert!(
        node["properties"]["extendedFactObservedAt"].is_string(),
        "{payload}"
    );
}

#[tokio::test]
async fn http_router_serves_exposure_extended_fact_in_host_topology() {
    use atlas_api::TopologyIngestService;
    use atlas_domain::{IngestEnvelope, IngestMode, SourceKind, TenantId};

    let app = TopologyMonolith::new_in_memory();
    let store = app.store().expect("memory store").clone();
    let tenant_id = TenantId(Uuid::parse_str(INGEST_TENANT).unwrap());
    let service = TopologyIngestService::new(store.clone());
    let received_at = chrono::DateTime::parse_from_rfc3339("2026-12-26T06:20:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);

    let host_envelope = IngestEnvelope {
        ingest_id: "http-exposure-host".to_string(),
        source_kind: SourceKind::EdgeDiscovery,
        source_name: "wist:agent-http".to_string(),
        ingest_mode: IngestMode::Snapshot,
        tenant_id,
        environment_id: None,
        observed_at: None,
        received_at,
        payload_ref: None,
        payload_inline: Some(serde_json::json!({
            "target_kind": "host",
            "host_name": "node-exposure",
            "machine_id": "hostname:node-exposure"
        })),
        metadata: Default::default(),
    };
    service.submit_and_materialize(host_envelope).unwrap();
    let host = CatalogStore::list_hosts(&store, tenant_id, Page::default())
        .unwrap()
        .into_iter()
        .find(|host| host.host_name == "node-exposure")
        .expect("host");

    let router = build_http_router(HttpAppState::new(app));
    let fact = serde_json::json!({
        "schema": "wist.extfact.exposure/v3",
        "observed_at": "2026-12-26T06:13:37Z",
        "command_id": "cmd-exposure-http",
        "topic": "exposure",
        "host": { "host_name": "node-exposure", "machine_id": "hostname:node-exposure" },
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
            "proto": "tcp",
            "family": "v4",
            "port": 443,
            "outcome": "reachable",
            "egress_attribution": "direct_interface",
            "binding_outcome": "verified",
            "binding_port": 18443
        }],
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
            "scan_expires_at": "2026-12-26T07:13:37Z",
            "observed_source_ip": "198.51.100.7"
        }]
    });
    let content = serde_json::json!({
        "schema": "atlas.in.extfact.v1",
        "agent": "agent-http",
        "env": "dev",
        "body": fact.to_string()
    });
    let response = router
        .clone()
        .oneshot(ingest_request(INGEST_TENANT, content))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    assert_eq!(payload["extended_facts"], 1, "{payload}");
    assert_eq!(payload["unresolved_extended_facts"], 0, "{payload}");

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/topology/host/{}", host.host_id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    let exposure = &payload["data"]["exposureFact"];
    assert_eq!(exposure["command_id"], "cmd-exposure-http", "{payload}");
    assert_eq!(exposure["network_exposure_level"], 1);
    assert_eq!(exposure["threat_level"], "medium");
    assert_eq!(exposure["observed_at"], "2026-12-26T06:13:37Z");
    assert_eq!(exposure["listeners"].as_array().unwrap().len(), 1);
    assert_eq!(exposure["listeners"][0]["port"], 443);
    assert_eq!(exposure["listeners"][0]["bind_scope"], "all");
    assert_eq!(exposure["reachability"][0]["outcome"], "reachable");
    assert_eq!(exposure["reachability"][0]["binding_port"], 18443);
    assert_eq!(
        exposure["external_reachability"].as_array().unwrap().len(),
        1
    );
    assert_eq!(
        exposure["external_reachability"][0]["external_ip"],
        "203.0.113.10"
    );
    assert_eq!(
        exposure["external_reachability"][0]["terminated_at_host"],
        "confirmed"
    );

    // 更旧的观测不能覆盖更新的事实。
    let stale_fact = serde_json::json!({
        "schema": "wist.extfact.exposure/v1",
        "observed_at": "2026-12-25T00:00:00Z",
        "command_id": "cmd-exposure-old",
        "topic": "exposure",
        "host": { "host_name": "node-exposure", "machine_id": "hostname:node-exposure" },
        "threat_level": "unknown",
        "listeners": [],
        "reachability": []
    });
    let content = serde_json::json!({
        "schema": "atlas.in.extfact.v1",
        "agent": "agent-http",
        "env": "dev",
        "body": stale_fact.to_string()
    });
    let response = router
        .clone()
        .oneshot(ingest_request(INGEST_TENANT, content))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    assert_eq!(payload["extended_facts"], 1, "{payload}");
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/topology/host/{}", host.host_id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let payload = json_body(response).await;
    assert_eq!(
        payload["data"]["exposureFact"]["command_id"], "cmd-exposure-http",
        "旧事实不覆盖新事实: {payload}"
    );

    // 未知主机：计 unresolved，不新建主机。
    let unknown_fact = serde_json::json!({
        "schema": "wist.extfact.exposure/v1",
        "observed_at": "2026-12-26T06:30:00Z",
        "command_id": "cmd-exposure-unknown",
        "topic": "exposure",
        "host": { "host_name": "node-unknown", "machine_id": "hostname:node-unknown" },
        "threat_level": "unknown",
        "listeners": [],
        "reachability": []
    });
    let content = serde_json::json!({
        "schema": "atlas.in.extfact.v1",
        "agent": "agent-http",
        "env": "dev",
        "body": unknown_fact.to_string()
    });
    let response = router
        .oneshot(ingest_request(INGEST_TENANT, content))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    assert_eq!(payload["extended_facts"], 0, "{payload}");
    assert_eq!(payload["unresolved_extended_facts"], 1, "{payload}");
    let hosts = CatalogStore::list_hosts(&store, tenant_id, Page::default()).unwrap();
    assert!(
        hosts.iter().all(|host| host.host_name != "node-unknown"),
        "扩展事实不能新建主机"
    );
}

#[tokio::test]
async fn http_router_serves_exposure_list_and_host_detail() {
    use atlas_api::TopologyIngestService;
    use atlas_domain::{IngestEnvelope, IngestMode, SourceKind, TenantId};

    let app = TopologyMonolith::new_in_memory();
    let store = app.store().expect("memory store").clone();
    let tenant_id = TenantId(Uuid::parse_str(INGEST_TENANT).unwrap());
    let service = TopologyIngestService::new(store.clone());
    let received_at = chrono::DateTime::parse_from_rfc3339("2026-12-30T07:54:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);

    let seed_host = |name: &str| {
        let envelope = IngestEnvelope {
            ingest_id: format!("http-exposure-{name}"),
            source_kind: SourceKind::EdgeDiscovery,
            source_name: "wist:agent-http".to_string(),
            ingest_mode: IngestMode::Snapshot,
            tenant_id,
            environment_id: None,
            observed_at: None,
            received_at,
            payload_ref: None,
            payload_inline: Some(serde_json::json!({
                "target_kind": "host",
                "host_name": name,
                "machine_id": format!("hostname:{name}"),
                "os_type": "linux"
            })),
            metadata: Default::default(),
        };
        service.submit_and_materialize(envelope).unwrap();
        CatalogStore::list_hosts(&store, tenant_id, Page::default())
            .unwrap()
            .into_iter()
            .find(|host| host.host_name == name)
            .expect("host")
    };
    let host = seed_host("node-exposure");
    let quiet_host = seed_host("node-no-exposure");

    let fact = serde_json::json!({
        "schema": "wist.extfact.exposure/v4",
        "observed_at": "2026-12-30T07:53:46Z",
        "command_id": "cmd-exposure-v4-http",
        "topic": "exposure",
        "host": { "host_name": "node-exposure", "machine_id": "hostname:node-exposure" },
        "network_exposure_level": 2,
        "threat_level": "low",
        "listeners": [
            { "proto": "tcp", "address": "0.0.0.0", "port": 80, "bind_scope": "all" },
            { "proto": "tcp", "address": "::", "port": 443, "bind_scope": "all" }
        ],
        "reachability": [
            { "vantage_id": "internal-X4", "vantage_kind": "internal", "proto": "tcp",
              "family": "v4", "port": 443, "outcome": "reachable" },
            { "vantage_id": "internal-X4", "vantage_kind": "internal", "proto": "tcp",
              "family": "v4", "port": 22, "outcome": "timeout" }
        ],
        "external_reachability": [
            {
                "vantage_id": "internet", "vantage_kind": "internet", "lighthouse_id": "internet",
                "external_ip": "114.132.225.16", "family": "v4", "kind": "wan_ip",
                "sharing": "dedicated", "proto": "tcp", "port": 80, "outcome": "reachable",
                "local_port": 80, "terminated_at_host": "confirmed",
                "local_inbound": "syn_from_1.14.157.44:39533", "port_source": "scan_cache",
                "scan_state": "cache_hit", "latency_ms": 4, "source_ip": "172.19.0.3",
                "source_port": 42767
            },
            {
                "vantage_id": "internet", "vantage_kind": "internet", "lighthouse_id": "internet",
                "external_ip": "1.14.157.44", "family": "v4", "kind": "eip",
                "proto": "tcp", "port": 80, "outcome": "reachable",
                "terminated_at_host": "not_exposed", "local_inbound": "not_observed",
                "port_source": "scan_cache"
            }
        ],
        "external_probes": [{
            "vantage_id": "internet", "probe_id": "prb_fixture", "mode": "existing_listener",
            "coverage": { "read": 2, "rejected": 0, "skipped": 1 }
        }],
        "external_targets": [
            { "external_ip": "114.132.225.16", "family": "v4", "kind": "wan_ip",
              "port_source": "scan_cache", "scan_state": "cache_hit",
              "scan_open_ports_count": 2, "scan_truncated": false },
            { "external_ip": "1.12.70.187", "family": "v4", "kind": "eip",
              "port_source": "scan_cache", "scan_state": "cache_hit",
              "scan_open_ports_count": 0, "scan_truncated": false }
        ],
        "external_claims": [{
            "verdict": "proof", "claim": "tcp/v4/114.132.225.16:80 终止在本机",
            "evidence": "探测信标匹配"
        }]
    });
    let content = serde_json::json!({
        "schema": "atlas.in.extfact.v1",
        "agent": "agent-http",
        "env": "dev",
        "body": fact.to_string()
    });
    let router = build_http_router(HttpAppState::new(app));
    let response = router
        .clone()
        .oneshot(ingest_request(INGEST_TENANT, content))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    // 列表：只含已入库过暴露面调查的主机，带摘要计数与确认端口。
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/exposure/hosts?tenant={INGEST_TENANT}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    let hosts = payload["data"]["hosts"].as_array().expect("hosts array");
    assert_eq!(hosts.len(), 1, "node-no-exposure 不应出现: {payload}");
    let item = hosts
        .iter()
        .find(|item| item["hostId"] == host.host_id.to_string())
        .expect("exposure host item");
    assert_eq!(item["hostName"], "node-exposure");
    assert_eq!(item["platform"], "linux");
    assert_eq!(item["networkExposureLevel"], 2);
    assert_eq!(item["threatLevel"], "low");
    assert!(
        item["observedAt"]
            .as_str()
            .unwrap_or_default()
            .starts_with("2026-12-30T07:53:46"),
        "{payload}"
    );
    assert_eq!(item["commandId"], "cmd-exposure-v4-http");
    assert_eq!(item["listenerCount"], 2);
    assert_eq!(item["reachabilityCount"], 2);
    assert_eq!(item["reachablePortCount"], 1);
    assert_eq!(item["externalAddressCount"], 2);
    assert_eq!(item["externalResultCount"], 2);
    assert_eq!(item["reachableExternalCount"], 2);
    assert_eq!(item["confirmedExposedCount"], 1);
    assert_eq!(item["notExposedCount"], 1);
    assert_eq!(item["unconfirmedCount"], 0);
    let ports = item["confirmedExposedPorts"].as_array().unwrap();
    assert_eq!(ports.len(), 1);
    assert_eq!(ports[0]["externalIp"], "114.132.225.16");
    assert_eq!(ports[0]["port"], 80);
    assert_eq!(ports[0]["localPort"], 80);

    // 详情：完整 v4 事实（含 probes/targets/claims 与逐目标证据）。
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/hosts/{}/exposure", host.host_id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    assert_eq!(payload["data"]["hostId"], host.host_id.to_string());
    assert_eq!(payload["data"]["hostName"], "node-exposure");
    assert_eq!(payload["data"]["platform"], "linux");
    let exposure = &payload["data"]["exposureFact"];
    assert_eq!(exposure["command_id"], "cmd-exposure-v4-http");
    assert_eq!(exposure["external_probes"][0]["probe_id"], "prb_fixture");
    assert_eq!(exposure["external_targets"].as_array().unwrap().len(), 2);
    assert_eq!(exposure["external_claims"][0]["verdict"], "proof");
    assert_eq!(exposure["external_reachability"][0]["source_port"], 42767);

    // 有主机但没有调查事实：200 + exposureFact=null（不是 404）。
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/hosts/{}/exposure", quiet_host.host_id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    assert_eq!(payload["data"]["hostId"], quiet_host.host_id.to_string());
    assert!(payload["data"]["exposureFact"].is_null());

    // 未知主机 → 404；非法 UUID → 400。
    let unknown = Uuid::new_v4();
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/hosts/{unknown}/exposure"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/hosts/not-a-uuid/exposure")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn http_ingest_rejects_an_empty_content_array() {
    let router = build_http_router(HttpAppState::new(TopologyMonolith::new_in_memory()));

    let response = router
        .oneshot(ingest_request(INGEST_TENANT, Value::Array(Vec::new())))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(
        json_body(response).await["message"]
            .as_str()
            .unwrap()
            .contains("empty content")
    );
}

#[tokio::test]
async fn http_ingest_is_idempotent_for_the_same_snapshot() {
    let router = build_http_router(HttpAppState::new(TopologyMonolith::new_in_memory()));
    let content = dsnap_content("build-01");

    for _ in 0..2 {
        let response = router
            .clone()
            .oneshot(ingest_request(INGEST_TENANT, content.clone()))
            .await
            .unwrap();
        // 重复投递也是「已收到」：判重在库里（`ingest_id` 含 `snap_id`），不在回执上。
        assert_eq!(response.status(), StatusCode::OK);
    }

    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/hosts")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let payload = json_body(response).await;
    assert_eq!(payload["data"]["hosts"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn healthz_reports_the_write_probe_block_when_enabled() {
    let probe = crate::probe::new_shared();
    let router =
        build_http_router(HttpAppState::new(TopologyMonolith::new_in_memory()).with_probe(probe));

    let response = router
        .oneshot(
            Request::builder()
                .uri("/healthz")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    assert_eq!(payload["status"], "ok");
    // 还没跑过探针：`last_ok` 是 null，而不是假装成功。
    assert!(payload["probe"].is_object(), "{payload}");
    assert_eq!(payload["probe"]["last_ok"], Value::Null);
}

#[tokio::test]
async fn healthz_has_no_probe_block_when_disabled() {
    let router = build_http_router(HttpAppState::new(TopologyMonolith::new_in_memory()));

    let response = router
        .oneshot(
            Request::builder()
                .uri("/healthz")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let payload = json_body(response).await;
    assert!(payload.get("probe").is_none(), "{payload}");
}

#[tokio::test]
async fn host_list_hides_the_probe_host() {
    let router = build_http_router(HttpAppState::new(TopologyMonolith::new_in_memory()));
    let content = Value::Array(vec![
        dsnap_content("build-01"),
        dsnap_content(crate::probe::PROBE_HOST),
    ]);
    let response = router
        .clone()
        .oneshot(ingest_request(INGEST_TENANT, content))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/hosts")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let payload = json_body(response).await;
    let names: Vec<&str> = payload["data"]["hosts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|host| host["hostName"].as_str().unwrap_or_default())
        .collect();
    // 探针主机是「写入能跑通」的证据，不是资产：不出现在列表里，但数据仍在库里。
    assert_eq!(names, vec!["build-01"], "{payload}");
}

// ── 多客户（M1.7）：cells 选库、租户校验、写入口白名单 ──────────────────

/// 一个内存 cell：一个客户库，里面一台主机。
fn memory_cell(
    cust_id: &str,
    tenant: Uuid,
    host_name: &str,
) -> (String, TopologyMonolith, atlas_domain::TenantId, Uuid) {
    let app = TopologyMonolith::new_in_memory();
    let host_id = Uuid::new_v4();
    let now = chrono::Utc::now();
    app.store()
        .unwrap()
        .upsert_host(&atlas_domain::HostInventory {
            host_id,
            tenant_id: atlas_domain::TenantId(tenant),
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
        })
        .unwrap();
    (
        cust_id.to_string(),
        app,
        atlas_domain::TenantId(tenant),
        host_id,
    )
}

fn cells_router(
    items: Vec<(String, TopologyMonolith, atlas_domain::TenantId, Uuid)>,
) -> crate::cells::CellRouter {
    let order: Vec<String> = items.iter().map(|(cust, ..)| cust.clone()).collect();
    let cells = items
        .into_iter()
        .map(|(cust, app, tenant, _)| {
            let cust_id = cust.clone();
            (
                cust,
                crate::cells::RoutedCell {
                    app,
                    tenant,
                    cust_id,
                },
            )
        })
        .collect();
    crate::cells::CellRouter::from_parts(None, order, cells)
}

fn cells_state(
    items: Vec<(String, TopologyMonolith, atlas_domain::TenantId, Uuid)>,
) -> HttpAppState {
    // 与 `serve` 一样用 `cells_only`：没有默认 store。多客户测试全都跑在这条形状上，
    // 一旦 `resolve` / `resolve_write` 落到“默认库”那一行就会 `expect` 炸掉。
    HttpAppState::cells_only(cells_router(items))
}

async fn get_json(router: &axum::Router, uri: &str) -> (StatusCode, Value) {
    let response = router
        .clone()
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    (status, json_body(response).await)
}

#[tokio::test]
async fn serve_does_not_need_a_default_database() {
    // 0.5.0 的现场故障：`postgres-live serve` 在客户清单装配之前先连 `DATABASE_URL`
    // 指向的默认库，栈里删掉它之后就是无限重启。`Serve` 必须拿到一个不连库的占位。
    let (mode, input) = parse_monolith_input(&[
        "postgres-live".to_string(),
        "serve".to_string(),
        "--listen".to_string(),
        "0.0.0.0:8080".to_string(),
    ])
    .unwrap();
    assert_eq!(mode, MonolithMode::PostgresLive);

    let app = TopologyAppBuilder::new()
        .with_mode(mode)
        .build_for_input(&input)
        .await
        .expect("serve must not require a default database");
    assert!(
        matches!(app, TopologyMonolith::Memory(_)),
        "serve must get the in-memory placeholder, not a database connection"
    );
}

#[test]
fn a_cells_only_state_resolves_per_customer_and_never_falls_back_to_a_default_store() {
    // 生产入口只有「客户库」这一形状（`app: None`）。这里钉住：
    // - 解析走 router 分支（能拿到客户自己的租户）；
    // - 未知客户 / 多客户下不传 tenant 都是错误，不会回落到某个默认 app。
    let tenant_a = Uuid::new_v4();
    let tenant_b = Uuid::new_v4();
    let state = cells_state(vec![
        memory_cell("c-a", tenant_a, "host-a"),
        memory_cell("c-b", tenant_b, "host-b"),
    ]);

    let resolved = state.resolve(Some("c-a")).unwrap();
    assert_eq!(resolved.tenant, Some(atlas_domain::TenantId(tenant_a)));
    let written = state.resolve_write("c-b").unwrap();
    assert_eq!(written.tenant, atlas_domain::TenantId(tenant_b));

    assert!(state.resolve(Some("c-zzz")).is_err());
    assert!(state.resolve(None).is_err());
    assert!(state.resolve_write("c-zzz").is_err());
    assert_eq!(state.cells_summary().len(), 2);
}

#[tokio::test]
async fn multi_customer_reads_only_see_the_requested_cell() {
    let router = build_http_router(cells_state(vec![
        memory_cell("c-a", Uuid::new_v4(), "host-a"),
        memory_cell("c-b", Uuid::new_v4(), "host-b"),
    ]));

    let (status, body) = get_json(&router, "/api/hosts?tenant=c-a").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let hosts = body["data"]["hosts"].as_array().unwrap();
    assert_eq!(hosts.len(), 1, "{body}");
    assert_eq!(hosts[0]["hostName"], "host-a");

    let (status, body) = get_json(&router, "/api/hosts?tenant=c-b").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let hosts = body["data"]["hosts"].as_array().unwrap();
    assert_eq!(hosts.len(), 1, "{body}");
    assert_eq!(hosts[0]["hostName"], "host-b");
}

#[tokio::test]
async fn multi_customer_site_requires_an_explicit_tenant() {
    let router = build_http_router(cells_state(vec![
        memory_cell("c-a", Uuid::new_v4(), "host-a"),
        memory_cell("c-b", Uuid::new_v4(), "host-b"),
    ]));

    let (status, body) = get_json(&router, "/api/hosts").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["code"], "tenant_required", "{body}");
}

#[tokio::test]
async fn an_unknown_tenant_is_rejected_without_leaking_the_customer_list() {
    let router = build_http_router(cells_state(vec![
        memory_cell("c-a", Uuid::new_v4(), "host-a"),
        memory_cell("c-b", Uuid::new_v4(), "host-b"),
    ]));

    let (status, body) = get_json(&router, "/api/hosts?tenant=secret-customer").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["code"], "tenant_not_allowed", "{body}");
    let text = body.to_string();
    assert!(!text.contains("c-a") && !text.contains("c-b"), "{text}");
}

#[tokio::test]
async fn a_single_cell_site_is_selected_automatically() {
    let router = build_http_router(cells_state(vec![memory_cell(
        "c-only",
        Uuid::new_v4(),
        "host-only",
    )]));

    let (status, body) = get_json(&router, "/api/hosts").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["hosts"][0]["hostName"], "host-only");
}

#[tokio::test]
async fn another_customers_object_id_is_not_found_not_forbidden() {
    let router = build_http_router(cells_state(vec![
        memory_cell("c-a", Uuid::new_v4(), "host-a"),
        memory_cell("c-b", Uuid::new_v4(), "host-b"),
    ]));
    // 取 c-b 的那台机，但声明自己是 c-a：应当 404（403 会变成枚举 oracle）。
    let (_, body_a) = get_json(&router, "/api/hosts?tenant=c-a").await;
    let host_a = body_a["data"]["hosts"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (_, body_b) = get_json(&router, "/api/hosts?tenant=c-b").await;
    let host_b = body_b["data"]["hosts"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let (status, body) =
        get_json(&router, &format!("/api/topology/host/{host_b}?tenant=c-a")).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert!(!body.to_string().contains("host-b"), "{body}");

    let (status, _) = get_json(&router, &format!("/api/topology/host/{host_b}?tenant=c-b")).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = get_json(&router, &format!("/api/topology/host/{host_a}?tenant=c-a")).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn writes_go_to_the_cell_of_the_cust_id_and_unregistered_ones_are_rejected() {
    let router = build_http_router(cells_state(vec![
        memory_cell("c-a", Uuid::new_v4(), "old-a"),
        memory_cell("c-b", Uuid::new_v4(), "old-b"),
    ]));

    // 未登记 → 400，失败记录进入 failures[]，与多信封请求使用同一回执。
    let response = router
        .clone()
        .oneshot(ingest_request("c-zzz", dsnap_content("nobody")))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body = json_body(response).await;
    assert_eq!(body["ingested"], 0, "{body}");
    assert_eq!(body["failures"][0]["index"], 0, "{body}");
    assert_eq!(body["failures"][0]["kind"], "permanent", "{body}");

    // 已登记 → 写进那个客户的库，不串到别人家。
    let response = router
        .clone()
        .oneshot(ingest_request("c-a", dsnap_content("fresh-a")))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    assert_eq!(body["ingested"], 1, "{body}");

    let (_, body) = get_json(&router, "/api/hosts?tenant=c-a").await;
    let names: Vec<&str> = body["data"]["hosts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|host| host["hostName"].as_str().unwrap_or_default())
        .collect();
    assert!(names.contains(&"fresh-a"), "{body}");

    let (_, body) = get_json(&router, "/api/hosts?tenant=c-b").await;
    let names: Vec<&str> = body["data"]["hosts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|host| host["hostName"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(names, vec!["old-b"], "{body}");
}

#[tokio::test]
async fn healthz_lists_the_registered_cells_without_connection_strings() {
    let tenant_a = Uuid::new_v4();
    let state = cells_state(vec![
        memory_cell("c-a", tenant_a, "host-a"),
        memory_cell("c-b", Uuid::new_v4(), "host-b"),
    ]);
    let router = build_http_router(state);

    let (status, body) = get_json(&router, "/healthz").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let cells = body["cells"].as_array().unwrap();
    assert_eq!(cells.len(), 2, "{body}");
    assert_eq!(cells[0]["cust_id"], "c-a");
    assert_eq!(cells[0]["tenant_id"], tenant_a.to_string());
    assert!(!body.to_string().contains("postgres://"), "{body}");
}

#[tokio::test]
async fn a_legacy_single_database_still_accepts_a_uuid_cust_id() {
    // 没配 cells = 单库老行为：`cust_id` 必须本身是 UUID（历史约定）。
    let router = build_http_router(HttpAppState::new(TopologyMonolith::new_in_memory()));

    let response = router
        .clone()
        .oneshot(ingest_request(INGEST_TENANT, dsnap_content("legacy-host")))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let response = router
        .oneshot(ingest_request("c-a", dsnap_content("legacy-host")))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body = json_body(response).await;
    assert!(
        body["failures"][0]["detail"]
            .as_str()
            .unwrap_or_default()
            .contains("UUID"),
        "{body}"
    );
}

#[tokio::test]
async fn legacy_single_database_ignores_the_tenant_parameter() {
    // 单库部署没有租户维度：`?tenant=` 一律忽略（隔离闸门在 BFF，见 multi-customer.md §5.7）。
    let router = build_http_router(HttpAppState::new(TopologyMonolith::new_in_memory()));
    let (status, body) = get_json(&router, "/api/hosts?tenant=whatever").await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn a_multi_customer_site_rejects_an_empty_cust_id_instead_of_guessing() {
    // 单 cell 站点会「自动选中唯一客户」；写入口若不拦空值，
    // 数据面漏传 cust_id 就会被静默记到那一个客户头上。
    let router = build_http_router(cells_state(vec![memory_cell(
        "c-only",
        Uuid::new_v4(),
        "host-only",
    )]));

    let response = router
        .clone()
        .oneshot(ingest_request("", dsnap_content("nobody")))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body = json_body(response).await;
    assert!(
        body["failures"][0]["detail"]
            .as_str()
            .unwrap_or_default()
            .contains("empty"),
        "{body}"
    );

    let (_, body) = get_json(&router, "/api/hosts").await;
    let names: Vec<&str> = body["data"]["hosts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|host| host["hostName"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(names, vec!["host-only"], "{body}");
}

/// wparse `cloud-inventory` sink 落下的一行（云账号资产快照）。
fn inventory_sink_line() -> String {
    let snapshot = serde_json::json!({
        "schema_native": "wist.harvest.snapshot.v1",
        "snap_id": "tencent-cloud-prod-inventory-t1-20261112T103513Z",
        "collected_at": "2026-11-12T10:35:13Z",
        "source_code": "tencent-cloud-prod",
        "assets": {
            "CLOUD_HOST": [
                {"source_asset_id": "ins-1", "asset_name": "order-api-01", "os_name": "Ubuntu 22.04 LTS"},
                {"source_asset_id": "ins-2", "asset_name": "order-api-02"}
            ],
            "VPC": [{"source_asset_id": "vpc-1", "asset_name": "prod-vpc", "cidr": "10.0.0.0/16"}],
            "SUB_NET": [{"source_asset_id": "subnet-1", "asset_name": "prod-a", "cidr": "10.0.1.0/24"}],
            "EIP": []
        }
    });
    serde_json::json!({
        "schema": "atlas.in.inventory.v1",
        "agent": "tencent-cloud-prod",
        "ts": "2026-11-12T10:35:14Z",
        "seq": 1,
        "body": snapshot.to_string(),
        "biz": "cloud-inventory",
        "env": "prod",
        "sink": "json"
    })
    .to_string()
}

/// 云账号资产走的是**同一条入口**，靠 `schema` 分发到 inventory 适配器。
#[tokio::test]
async fn http_ingest_accepts_an_inventory_snapshot_and_writes_hosts() {
    let router = build_http_router(HttpAppState::new(TopologyMonolith::new_in_memory()));

    let content: Value = serde_json::from_str(&inventory_sink_line()).unwrap();
    let response = router
        .clone()
        .oneshot(ingest_request(INGEST_TENANT, content))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    assert_eq!(payload["status"], "accepted");
    assert_eq!(payload["rejected"], 0, "不应有拒收：{payload}");
    assert_eq!(payload["hosts"], 2, "两台云主机都要落库");

    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/hosts")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let payload = json_body(response).await;
    let hosts = payload["data"]["hosts"].as_array().unwrap();
    // 读接口是 camelCase（`hostName`），与写入侧 snake_case 不同 —— 两处都别写混。
    let names: Vec<&str> = hosts
        .iter()
        .filter_map(|host| host["hostName"].as_str())
        .collect();
    assert!(names.contains(&"order-api-01"), "实际: {names:?}");
    assert!(names.contains(&"order-api-02"), "实际: {names:?}");
}

fn eip(
    ref_id: &str,
    address: &str,
    tenant: atlas_domain::TenantId,
    stale: bool,
) -> atlas_domain::ElasticIp {
    let now = chrono::Utc::now();
    atlas_domain::ElasticIp {
        elastic_ip_id: Uuid::new_v4(),
        tenant_id: tenant,
        environment_id: None,
        external_ref: ref_id.to_string(),
        address: address.to_string(),
        status: if stale {
            atlas_domain::ElasticIpStatus::Unbound
        } else {
            atlas_domain::ElasticIpStatus::Bound
        },
        address_type: Some(atlas_domain::ElasticIpAddressType::Eip),
        region: Some("ap-guangzhou".to_string()),
        provider: Some("BGP".to_string()),
        charge_type: Some("TRAFFIC_POSTPAID_BY_HOUR".to_string()),
        bandwidth_mbps: Some(200),
        cloud_account: Some("tencent:100041355715".to_string()),
        binding: if stale {
            None
        } else {
            Some(atlas_domain::ElasticIpBinding {
                target_kind: atlas_domain::ElasticIpTarget::Host,
                host_id: None,
                external_target_ref: Some("ins-78qkipv0".to_string()),
                bound_since: Some(now),
            })
        },
        created_at: now,
        last_inventory_at: now,
        stale_at: stale.then_some(now),
        miss_count: if stale { 3 } else { 0 },
        ingest_scope: Some(
            "atlas.in.inventory.v1:wist-harvest:tencent-cloud-prod:t:dev".to_string(),
        ),
    }
}

fn wan_ip(ref_id: &str, address: &str, tenant: atlas_domain::TenantId) -> atlas_domain::ElasticIp {
    atlas_domain::ElasticIp {
        address_type: Some(atlas_domain::ElasticIpAddressType::WanIp),
        ..eip(ref_id, address, tenant, false)
    }
}

/// 公网 IP 列表同时覆盖 EIP 与 WanIP；云上释放了行还留着，但默认不该出现。
#[tokio::test]
async fn http_router_lists_public_ips_and_hides_released_ones() {
    let store = InMemoryTopologyStore::default();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    CatalogStore::upsert_elastic_ip(&store, &eip("eip-live", "114.132.225.16", tenant, false))
        .unwrap();
    CatalogStore::upsert_elastic_ip(&store, &eip("eip-gone", "114.132.225.99", tenant, true))
        .unwrap();
    CatalogStore::upsert_elastic_ip(&store, &wan_ip("wan-live", "43.132.180.165", tenant)).unwrap();

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store.clone())));
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/public-ips")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(payload["status"], "ok");
    let ips = payload["data"]["publicIps"].as_array().unwrap();
    assert_eq!(ips.len(), 2, "EIP + WanIP，已释放的默认不出现：{payload}");
    assert!(
        payload["data"].get("elasticIps").is_none(),
        "旧键已改名，不能同时存在"
    );
    let eip = ips
        .iter()
        .find(|ip| ip["externalRef"] == "eip-live")
        .unwrap();
    assert_eq!(eip["address"], "114.132.225.16");
    assert_eq!(eip["status"], "bound");
    assert_eq!(eip["addressType"], "eip");
    assert_eq!(eip["bandwidthMbps"], 200);
    assert_eq!(eip["cloudAccount"], "tencent:100041355715");
    assert_eq!(eip["boundTargetKind"], "host");
    // 认不出主机时至少要知道云上绑了谁 —— 不能只剩一个空对象。
    assert_eq!(eip["boundExternalTargetRef"], "ins-78qkipv0");
    assert_eq!(eip["provider"], "BGP");
    assert_eq!(eip["stale"], false);
    let wan = ips
        .iter()
        .find(|ip| ip["externalRef"] == "wan-live")
        .unwrap();
    assert_eq!(wan["addressType"], "wan_ip");

    // 想看历史就把 include_stale 打开。
    let all = router
        .oneshot(
            Request::builder()
                .uri("/api/public-ips?include_stale=true")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = axum::body::to_bytes(all.into_body(), usize::MAX)
        .await
        .unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(payload["data"]["publicIps"].as_array().unwrap().len(), 3);

    // 旧路径不再保留：语义冲突的接口不能同时存在。
    let old = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store)))
        .oneshot(
            Request::builder()
                .uri("/api/elastic-ips")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(old.status(), StatusCode::NOT_FOUND);
}

/// 主机列表要能看出「这台是云上归并来的、属于哪个账号」——
/// 否则云资产和 agentd 发现的机器在页面上长得一模一样。
#[tokio::test]
async fn http_router_hosts_expose_the_cloud_identity() {
    let store = InMemoryTopologyStore::default();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let now = chrono::Utc::now();
    CatalogStore::upsert_host(
        &store,
        &atlas_domain::HostInventory {
            host_id: Uuid::new_v4(),
            tenant_id: tenant,
            environment_id: None,
            host_name: "CADDY-TEST-01".to_string(),
            machine_id: None,
            hardware_uuid: None,
            cloud_instance_id: Some("ins-1js1pvns".to_string()),
            cloud_account: Some("tencent:100041355715".to_string()),
            os_name: Some("Ubuntu Server 24.04 LTS 64bit".to_string()),
            os_type: None,
            os_version: None,
            arch: None,
            cloud: None,
            created_at: now,
            last_inventory_at: now,
            stale_at: None,
            miss_count: 0,
            ingest_scope: Some(
                "atlas.in.inventory.v1:wist-harvest:tencent-cloud-prod:t:dev".to_string(),
            ),
        },
    )
    .unwrap();

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store)));
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/hosts")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();
    let host = &payload["data"]["hosts"][0];
    assert_eq!(host["cloudInstanceId"], "ins-1js1pvns");
    assert_eq!(host["cloudAccount"], "tencent:100041355715");
    // 端侧发现的主机没这两个字段：它们必须是 null 而不是空串。
    assert_eq!(host["observationState"], "live");
}

/// 云侧属性要真的到页面上：字段名走 camelCase，单位已归一（MiB），
/// 未知值给 `null` 而不是 `0`。
#[tokio::test]
async fn http_router_hosts_expose_cloud_attributes() {
    let store = InMemoryTopologyStore::default();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let now = chrono::Utc::now();
    CatalogStore::upsert_host(
        &store,
        &atlas_domain::HostInventory {
            host_id: Uuid::new_v4(),
            tenant_id: tenant,
            environment_id: None,
            host_name: "web-01".to_string(),
            machine_id: None,
            hardware_uuid: None,
            cloud_instance_id: Some("ins-1".to_string()),
            cloud_account: Some("tencent:100041355715".to_string()),
            os_name: None,
            os_type: None,
            os_version: None,
            arch: None,
            cloud: Some(atlas_domain::HostCloudAttributes {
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
                tags: Some(vec![atlas_domain::CloudTag {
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
        },
    )
    .unwrap();

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store)));
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/hosts")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    let host = &payload["data"]["hosts"][0];

    assert_eq!(host["ip"], "10.0.1.10");
    assert_eq!(host["publicIp"], "203.0.113.10");
    assert_eq!(
        host["privateIps"],
        serde_json::json!(["10.0.1.10", "10.0.1.11"])
    );
    assert_eq!(host["publicIps"], serde_json::json!(["203.0.113.10"]));
    assert_eq!(host["ipv6Addresses"], serde_json::json!(["2001:db8::1"]));
    assert_eq!(host["region"], "ap-guangzhou");
    assert_eq!(host["regionName"], "华南地区(广州)");
    assert_eq!(host["zone"], "ap-guangzhou-6");
    assert_eq!(host["vpcExternalRef"], "vpc-1");
    assert_eq!(host["cpuCoreNum"], 4);
    // 单位是 MiB，不是 GiB —— 换算在采集适配层做完了。
    assert_eq!(host["memoryMib"], 8192);
    assert_eq!(host["securityGroupIds"], serde_json::json!(["sg-1"]));
    assert_eq!(
        host["tags"],
        serde_json::json!([{ "key": "env", "value": "prod" }])
    );
    assert_eq!(host["chargeType"], "POSTPAID_BY_HOUR");
    assert_eq!(host["projectExternalRef"], "0");
    assert_eq!(host["projectName"], "默认项目");
}

/// 单值 `ip` / `publicIp` 跟随数组首项；没有云地址（端侧 IDC 主机）时是 `null`，
/// 不能凭空返回空串或伪造地址。
#[tokio::test]
async fn http_router_hosts_single_ip_fields_are_null_without_cloud_addresses() {
    let store = InMemoryTopologyStore::default();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let now = chrono::Utc::now();
    CatalogStore::upsert_host(
        &store,
        &atlas_domain::HostInventory {
            host_id: Uuid::new_v4(),
            tenant_id: tenant,
            environment_id: None,
            host_name: "idc-01".to_string(),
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

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store)));
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/hosts")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    let host = &payload["data"]["hosts"][0];
    assert!(host["ip"].is_null(), "没有私网地址时 ip 必须是 null");
    assert!(
        host["privateIps"]
            .as_array()
            .is_some_and(|items| items.is_empty()),
        "既没有云侧也没有端侧观测时 privateIps 必须是空数组"
    );
    assert!(
        host["publicIp"].is_null(),
        "没有公网地址时 publicIp 必须是 null"
    );
}

/// 端侧观测到的物理层地址**优先**，云侧 `private_ips` 只补齐没出现过的地址；
/// 容器桥 / 隧道地址与已封口关联不算主机私网地址。
#[tokio::test]
async fn http_router_hosts_prefer_observed_physical_ips_over_cloud() {
    let store = InMemoryTopologyStore::default();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let now = chrono::Utc::now();
    let host_id = Uuid::new_v4();
    CatalogStore::upsert_host(
        &store,
        &atlas_domain::HostInventory {
            host_id,
            tenant_id: tenant,
            environment_id: None,
            host_name: "idc-02".to_string(),
            machine_id: None,
            hardware_uuid: None,
            cloud_instance_id: None,
            cloud_account: None,
            os_name: None,
            os_type: None,
            os_version: None,
            arch: None,
            cloud: Some(atlas_domain::HostCloudAttributes {
                private_ips: vec!["10.0.1.10".to_string(), "10.0.1.11".to_string()],
                ..Default::default()
            }),
            created_at: now,
            last_inventory_at: now,
            stale_at: None,
            miss_count: 0,
            ingest_scope: None,
        },
    )
    .unwrap();
    let assoc = |ip: &str,
                 layer: atlas_domain::NetworkLayer,
                 valid_to: Option<chrono::DateTime<chrono::Utc>>| {
        RuntimeStore::upsert_host_net_assoc(
            &store,
            &atlas_domain::HostNetAssoc {
                assoc_id: Uuid::new_v4(),
                tenant_id: tenant,
                host_id,
                network_segment_id: Uuid::new_v4(),
                ip_addr: ip.to_string(),
                iface_name: None,
                layer,
                network_interface_id: None,
                network_interface_external_ref: None,
                validity: atlas_domain::ValidityWindow {
                    valid_from: now,
                    valid_to,
                },
                created_at: now,
                updated_at: now,
            },
        )
        .unwrap();
    };
    assoc("10.0.1.11", atlas_domain::NetworkLayer::Physical, None);
    assoc("10.0.1.20", atlas_domain::NetworkLayer::Physical, None);
    assoc("172.17.0.1", atlas_domain::NetworkLayer::Container, None);
    assoc("100.74.1.1", atlas_domain::NetworkLayer::Overlay, None);
    assoc("10.0.1.99", atlas_domain::NetworkLayer::Physical, Some(now));

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store)));
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/hosts")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    let host = &payload["data"]["hosts"][0];
    assert_eq!(
        host["privateIps"],
        serde_json::json!(["10.0.1.11", "10.0.1.20", "10.0.1.10"])
    );
    assert_eq!(host["ip"], "10.0.1.11");

    // 所有带 host DTO 的接口走同一口径。
    for uri in [
        format!("/api/topology/host/{host_id}"),
        format!("/api/topology/host/{host_id}/process-overview"),
        format!("/api/topology/host/{host_id}/process-groups"),
        format!("/api/hosts/{host_id}/services"),
    ] {
        let response = router
            .clone()
            .oneshot(Request::builder().uri(&uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{uri}");
        let payload = json_body(response).await;
        assert_eq!(
            payload["data"]["host"]["privateIps"],
            serde_json::json!(["10.0.1.11", "10.0.1.20", "10.0.1.10"]),
            "{uri}"
        );
        assert_eq!(payload["data"]["host"]["ip"], "10.0.1.11", "{uri}");
    }
}

/// 云端未采集的主机（IDC / 别的云账号）也能从端侧观测关联里拿到私网地址。
#[tokio::test]
async fn http_router_hosts_fill_private_ips_from_observed_without_cloud() {
    let store = InMemoryTopologyStore::default();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let now = chrono::Utc::now();
    let host_id = Uuid::new_v4();
    CatalogStore::upsert_host(
        &store,
        &atlas_domain::HostInventory {
            host_id,
            tenant_id: tenant,
            environment_id: None,
            host_name: "idc-03".to_string(),
            machine_id: None,
            hardware_uuid: None,
            cloud_instance_id: Some("ins-3k4gxz1q".to_string()),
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
    RuntimeStore::upsert_host_net_assoc(
        &store,
        &atlas_domain::HostNetAssoc {
            assoc_id: Uuid::new_v4(),
            tenant_id: tenant,
            host_id,
            network_segment_id: Uuid::new_v4(),
            ip_addr: "10.98.1.4".to_string(),
            iface_name: Some("eth0".to_string()),
            layer: atlas_domain::NetworkLayer::Physical,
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
    .unwrap();

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store)));
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/hosts")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    let host = &payload["data"]["hosts"][0];
    assert_eq!(host["privateIps"], serde_json::json!(["10.98.1.4"]));
    assert_eq!(host["ip"], "10.98.1.4");
}

/// 主机列表要带云侧子网信息：客户端拿 `/api/hosts` 就能知道主机落在哪个子网，
/// 不用再翻 `/api/network-domains` 反查。
#[tokio::test]
async fn http_router_hosts_expose_subnet_ref_and_name() {
    let store = InMemoryTopologyStore::default();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let now = chrono::Utc::now();
    let domain_id = Uuid::new_v4();
    CatalogStore::upsert_network_domain(
        &store,
        &atlas_domain::NetworkDomain {
            network_domain_id: domain_id,
            tenant_id: tenant,
            environment_id: None,
            external_ref: Some("vpc-1".to_string()),
            name: "prod-vpc".to_string(),
            kind: atlas_domain::NetworkDomainKind::Vpc,
            cidr: Some("10.0.0.0/16".to_string()),
            region: None,
            region_name: None,
            tags: None,
            description: None,
            cloud_account: Some("tencent:a".to_string()),
            stale_at: None,
            miss_count: 0,
            ingest_scope: None,
            created_at: now,
            updated_at: now,
        },
    )
    .unwrap();
    let segment_id = Uuid::new_v4();
    CatalogStore::upsert_network_segment(
        &store,
        &atlas_domain::NetworkSegment {
            network_segment_id: segment_id,
            tenant_id: tenant,
            network_domain_id: Some(domain_id),
            environment_id: None,
            external_ref: Some("subnet-1".to_string()),
            name: "prod-a".to_string(),
            cidr: Some("10.0.1.0/24".to_string()),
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
    .unwrap();
    let host_id = Uuid::new_v4();
    CatalogStore::upsert_host(
        &store,
        &atlas_domain::HostInventory {
            host_id,
            tenant_id: tenant,
            environment_id: None,
            host_name: "node-a".to_string(),
            machine_id: None,
            hardware_uuid: None,
            cloud_instance_id: Some("ins-1".to_string()),
            cloud_account: Some("tencent:a".to_string()),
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
    RuntimeStore::upsert_host_net_assoc(
        &store,
        &atlas_domain::HostNetAssoc {
            assoc_id: Uuid::new_v4(),
            tenant_id: tenant,
            host_id,
            network_segment_id: segment_id,
            ip_addr: "10.0.1.10".to_string(),
            iface_name: None,
            layer: atlas_domain::NetworkLayer::Physical,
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
    .unwrap();

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store)));
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/hosts")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    let host = &payload["data"]["hosts"][0];
    assert_eq!(host["subnetExternalRef"], "subnet-1");
    assert_eq!(host["subnetName"], "prod-a");
}

/// 网络域 / 网段的云属性：地域、可用区、路由表、ACL、标签要能到页面上，
/// 且 `kind` 要显式输出（模型里早就有，接口之前没给）。
#[tokio::test]
async fn http_router_network_domains_expose_cloud_attributes() {
    let store = InMemoryTopologyStore::default();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let now = chrono::Utc::now();
    let domain_id = Uuid::new_v4();
    CatalogStore::upsert_network_domain(
        &store,
        &atlas_domain::NetworkDomain {
            network_domain_id: domain_id,
            tenant_id: tenant,
            environment_id: None,
            external_ref: Some("vpc-1".to_string()),
            name: "prod-vpc".to_string(),
            kind: atlas_domain::NetworkDomainKind::Vpc,
            cidr: Some("10.0.0.0/16".to_string()),
            region: Some("ap-guangzhou".to_string()),
            region_name: Some("华南地区(广州)".to_string()),
            tags: Some(vec![atlas_domain::CloudTag {
                key: "env".to_string(),
                value: "prod".to_string(),
            }]),
            description: None,
            cloud_account: Some("tencent:100041355715".to_string()),
            stale_at: None,
            miss_count: 0,
            ingest_scope: None,
            created_at: now,
            updated_at: now,
        },
    )
    .unwrap();
    let segment_id = Uuid::new_v4();
    CatalogStore::upsert_network_segment(
        &store,
        &atlas_domain::NetworkSegment {
            network_segment_id: segment_id,
            tenant_id: tenant,
            network_domain_id: Some(domain_id),
            environment_id: None,
            external_ref: Some("subnet-1".to_string()),
            name: "subnet-1".to_string(),
            cidr: Some("10.0.1.0/24".to_string()),
            gateway_ip: Some("10.0.1.1".to_string()),
            address_family: atlas_domain::AddressFamily::Ipv4,
            region: Some("ap-guangzhou".to_string()),
            region_name: Some("华南地区(广州)".to_string()),
            zone: Some("ap-guangzhou-6".to_string()),
            route_table_id: Some("rtb-1".to_string()),
            network_acl_id: Some("acl-1".to_string()),
            tags: Some(vec![atlas_domain::CloudTag {
                key: "tier".to_string(),
                value: "app".to_string(),
            }]),
            cloud_account: Some("tencent:100041355715".to_string()),
            stale_at: None,
            miss_count: 0,
            ingest_scope: None,
            created_at: now,
            updated_at: now,
        },
    )
    .unwrap();

    // 列表要按主机反查默认租户；没有主机时 `/api/network-domains` 是空列表。
    // 顺手把一台主机挂上去，`hostCount` 才有值。
    let host = atlas_domain::HostInventory {
        host_id: Uuid::new_v4(),
        tenant_id: tenant,
        environment_id: None,
        host_name: "node-a".to_string(),
        machine_id: None,
        hardware_uuid: None,
        cloud_instance_id: Some("ins-a".to_string()),
        cloud_account: Some("tencent:100041355715".to_string()),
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
    RuntimeStore::upsert_host_net_assoc(
        &store,
        &atlas_domain::HostNetAssoc {
            assoc_id: Uuid::new_v4(),
            tenant_id: tenant,
            host_id: host.host_id,
            network_segment_id: segment_id,
            ip_addr: "10.0.1.10".to_string(),
            iface_name: None,
            layer: atlas_domain::NetworkLayer::Physical,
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
    .unwrap();

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store)));
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/network-domains")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    let domain = &payload["data"]["networkDomains"][0];

    // 域没有 `zone`，只有地域；`kind` 是模型里就有的信息，之前接口没输出。
    assert_eq!(domain["kind"], "Vpc");
    assert_eq!(domain["region"], "ap-guangzhou");
    assert_eq!(domain["regionName"], "华南地区(广州)");
    assert_eq!(
        domain["tags"],
        serde_json::json!([{ "key": "env", "value": "prod" }])
    );
    assert!(domain["zone"].is_null(), "域没有可用区维度");

    let segment = &domain["segments"][0];
    assert_eq!(segment["externalRef"], "subnet-1");
    assert_eq!(segment["region"], "ap-guangzhou");
    assert_eq!(segment["zone"], "ap-guangzhou-6");
    // 云侧是单值，不是数组。
    assert_eq!(segment["routeTableId"], "rtb-1");
    assert_eq!(segment["networkAclId"], "acl-1");
    assert_eq!(
        segment["tags"],
        serde_json::json!([{ "key": "tier", "value": "app" }])
    );
}

/// VPC 面板的数据来源：域 → 子网分组、每段主机数、已退役默认隐藏。
///
/// 这三件事各自都能悄悄错：分组按错键会得出「一个 VPC 下面挂全部子网」；
/// 主机数不筛 `valid_to` 会把换过子网的机器算两次；退役不隐藏会让面板显示已删的网络。
#[tokio::test]
async fn http_router_groups_subnets_under_their_vpc() {
    let store = InMemoryTopologyStore::default();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let now = chrono::Utc::now();
    let domain = |id: Uuid, external: &str, name: &str, cidr: &str, stale: bool| {
        atlas_domain::NetworkDomain {
            network_domain_id: id,
            tenant_id: tenant,
            environment_id: None,
            external_ref: Some(external.to_string()),
            name: name.to_string(),
            kind: atlas_domain::NetworkDomainKind::Vpc,
            cidr: Some(cidr.to_string()),
            region: None,
            region_name: None,
            tags: None,
            description: None,
            cloud_account: Some("tencent:100041355715".to_string()),
            stale_at: stale.then_some(now),
            miss_count: 0,
            ingest_scope: None,
            created_at: now,
            updated_at: now,
        }
    };
    let prod = Uuid::new_v4();
    let gone = Uuid::new_v4();
    CatalogStore::upsert_network_domain(
        &store,
        &domain(prod, "vpc-prod", "prod-vpc", "10.0.0.0/16", false),
    )
    .unwrap();
    CatalogStore::upsert_network_domain(
        &store,
        &domain(gone, "vpc-gone", "old-vpc", "172.16.0.0/16", true),
    )
    .unwrap();

    let segment =
        |id: Uuid, external: &str, cidr: &str, domain_id: Uuid| atlas_domain::NetworkSegment {
            network_segment_id: id,
            tenant_id: tenant,
            network_domain_id: Some(domain_id),
            environment_id: None,
            external_ref: Some(external.to_string()),
            name: format!("subnet-{external}"),
            cidr: Some(cidr.to_string()),
            gateway_ip: Some("10.0.1.1".to_string()),
            address_family: atlas_domain::AddressFamily::Ipv4,
            region: None,
            region_name: None,
            zone: None,
            route_table_id: None,
            network_acl_id: None,
            tags: None,
            cloud_account: Some("tencent:100041355715".to_string()),
            stale_at: None,
            miss_count: 0,
            ingest_scope: None,
            created_at: now,
            updated_at: now,
        };
    let seg_a = Uuid::new_v4();
    let seg_b = Uuid::new_v4();
    let seg_old = Uuid::new_v4();
    let seg_retired = Uuid::new_v4();
    CatalogStore::upsert_network_segment(&store, &segment(seg_a, "subnet-a", "10.0.1.0/24", prod))
        .unwrap();
    CatalogStore::upsert_network_segment(&store, &segment(seg_b, "subnet-b", "10.0.2.0/24", prod))
        .unwrap();
    CatalogStore::upsert_network_segment(
        &store,
        &segment(seg_old, "subnet-old", "172.16.1.0/24", gone),
    )
    .unwrap();
    // 同一域里一个已退役的子网：列表默认不列它，但它上面的主机也不能算进域的主机数。
    let mut retired = segment(seg_retired, "subnet-retired", "10.0.9.0/24", prod);
    retired.stale_at = Some(now);
    CatalogStore::upsert_network_segment(&store, &retired).unwrap();

    // 两台主机落在 seg_a；第三台从 seg_a 搬到 seg_b（旧关联封口）。
    let host = |name: &str| atlas_domain::HostInventory {
        host_id: Uuid::new_v4(),
        tenant_id: tenant,
        environment_id: None,
        host_name: name.to_string(),
        machine_id: None,
        hardware_uuid: None,
        cloud_instance_id: Some(format!("ins-{name}")),
        cloud_account: Some("tencent:100041355715".to_string()),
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
    let host_a = host("node-a");
    let host_b = host("node-b");
    let host_c = host("node-c");
    // node-d：两张网卡分别落在两个子网。按子网相加会算两次，按域去重只能算一次。
    let host_d = host("node-d");
    // node-e：只剩一个已退役的子网（云快照退役了子网，但主机还在挂着）。
    let host_e = host("node-e");
    for item in [&host_a, &host_b, &host_c, &host_d, &host_e] {
        CatalogStore::upsert_host(&store, item).unwrap();
    }
    let assoc = |host_id: Uuid, segment_id: Uuid, closed: bool| atlas_domain::HostNetAssoc {
        assoc_id: Uuid::new_v4(),
        tenant_id: tenant,
        host_id,
        network_segment_id: segment_id,
        ip_addr: "10.0.1.10".to_string(),
        iface_name: None,
        layer: atlas_domain::NetworkLayer::Physical,
        network_interface_id: None,
        network_interface_external_ref: None,
        validity: atlas_domain::ValidityWindow {
            valid_from: now,
            valid_to: closed.then_some(now),
        },
        created_at: now,
        updated_at: now,
    };
    RuntimeStore::upsert_host_net_assoc(&store, &assoc(host_a.host_id, seg_a, false)).unwrap();
    RuntimeStore::upsert_host_net_assoc(&store, &assoc(host_b.host_id, seg_a, false)).unwrap();
    // host_e 只挂在已退役的子网上。
    RuntimeStore::upsert_host_net_assoc(&store, &assoc(host_e.host_id, seg_retired, false))
        .unwrap();
    // host_c 的旧关联指向 seg_a 已封口，新关联指向 seg_b。
    RuntimeStore::upsert_host_net_assoc(&store, &assoc(host_c.host_id, seg_a, true)).unwrap();
    RuntimeStore::upsert_host_net_assoc(&store, &assoc(host_c.host_id, seg_b, false)).unwrap();
    RuntimeStore::upsert_host_net_assoc(&store, &assoc(host_d.host_id, seg_a, false)).unwrap();
    RuntimeStore::upsert_host_net_assoc(&store, &assoc(host_d.host_id, seg_b, false)).unwrap();
    // node-d 在 seg_a 里还有第二块物理网卡（eth0 + eth1 同网段）：两条敞开关联，
    // 但子网里的主机数仍然只能算一台。
    RuntimeStore::upsert_host_net_assoc(
        &store,
        &atlas_domain::HostNetAssoc {
            assoc_id: Uuid::new_v4(),
            tenant_id: tenant,
            host_id: host_d.host_id,
            network_segment_id: seg_a,
            ip_addr: "10.0.1.11".to_string(),
            iface_name: Some("eth1".to_string()),
            layer: atlas_domain::NetworkLayer::Physical,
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
    .unwrap();

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store.clone())));
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/network-domains")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();
    let domains = payload["data"]["networkDomains"].as_array().unwrap();
    assert_eq!(domains.len(), 1, "已退役的 VPC 默认不出现：{payload}");
    let vpc = &domains[0];
    assert_eq!(vpc["externalRef"], "vpc-prod");
    assert_eq!(vpc["cidr"], "10.0.0.0/16", "VPC 的地址空间必须能给出来");
    assert_eq!(vpc["cloudAccount"], "tencent:100041355715");

    let segments = vpc["segments"].as_array().unwrap();
    assert_eq!(segments.len(), 2, "子网只挂在它自己的域下");
    let by_ref = |external: &str| {
        segments
            .iter()
            .find(|segment| segment["externalRef"] == external)
            .unwrap_or_else(|| panic!("缺少子网 {external}"))
    };
    assert_eq!(
        by_ref("subnet-a")["hostCount"],
        3,
        "封口的历史关联不算主机；同一台机在同一个子网里的两个地址也只算一台"
    );
    assert_eq!(by_ref("subnet-b")["hostCount"], 2);
    // 域级主机数按**不同主机**算：子网相加是 5，去重后是 4（node-d 只算一台）。
    // node-e 只挂着已退役的子网，默认视图里不算。
    assert_eq!(vpc["hostCount"], 4, "多网卡主机在域里只能算一次：{payload}");

    // include_stale 打开就把退役的也带上。
    let all = router
        .oneshot(
            Request::builder()
                .uri("/api/network-domains?include_stale=true")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = axum::body::to_bytes(all.into_body(), usize::MAX)
        .await
        .unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        payload["data"]["networkDomains"].as_array().unwrap().len(),
        2
    );
    // 打开 include_stale：退役的子网与挂在它上面的主机都要算回来。
    let prod = payload["data"]["networkDomains"]
        .as_array()
        .unwrap()
        .iter()
        .find(|domain| domain["externalRef"] == "vpc-prod")
        .expect("vpc-prod");
    assert_eq!(
        prod["hostCount"], 5,
        "include_stale=true 时退役子网上的主机要算进域：{payload}"
    );
    let retired = prod["segments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|segment| segment["externalRef"] == "subnet-retired")
        .expect("退役子网要列出来");
    assert_eq!(retired["stale"], true);
    assert_eq!(retired["hostCount"], 1);
}

/// 网络分层：拓扑默认只看**物理层**，容器桥与 overlay 各自成层。
///
/// 现场把三层网络画进一张图，兜底域看起来「13 个子网」，其实 11 个是 docker0/br-*/
/// wt0。层记在关联上：同一个 CIDR 可能在这台机是物理、在那台机是容器。
#[tokio::test]
async fn network_views_default_to_the_physical_layer() {
    let store = InMemoryTopologyStore::default();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let now = chrono::Utc::now();
    let domain_id = Uuid::new_v4();
    CatalogStore::upsert_network_domain(
        &store,
        &atlas_domain::NetworkDomain {
            network_domain_id: domain_id,
            tenant_id: tenant,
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
        },
    )
    .unwrap();

    let segment = |cidr: &str, account: Option<&str>| atlas_domain::NetworkSegment {
        network_segment_id: Uuid::new_v4(),
        tenant_id: tenant,
        network_domain_id: Some(domain_id),
        environment_id: None,
        external_ref: None,
        name: cidr.to_string(),
        cidr: Some(cidr.to_string()),
        gateway_ip: None,
        address_family: atlas_domain::AddressFamily::Ipv4,
        region: None,
        region_name: None,
        zone: None,
        route_table_id: None,
        network_acl_id: None,
        tags: None,
        cloud_account: account.map(str::to_string),
        stale_at: None,
        miss_count: 0,
        ingest_scope: None,
        created_at: now,
        updated_at: now,
    };
    let physical = segment("10.0.0.0/24", None);
    let container = segment("172.17.0.0/16", None);
    let overlay = segment("100.74.0.0/16", None);
    // 没有关联的云子网：只属于物理层。
    let cloud = segment("10.9.0.0/24", Some("tencent:a"));
    // 没有关联的端侧段（刚被认领、旧的兜底副本）：任何层都不该显示。
    let orphan = segment("10.77.0.0/24", None);
    for item in [&physical, &container, &overlay, &cloud, &orphan] {
        CatalogStore::upsert_network_segment(&store, item).unwrap();
    }

    let host = atlas_domain::HostInventory {
        host_id: Uuid::new_v4(),
        tenant_id: tenant,
        environment_id: None,
        host_name: "node-a".to_string(),
        machine_id: Some("machine-a".to_string()),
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
    let assoc = |segment_id: Uuid, iface: &str, layer: atlas_domain::NetworkLayer| {
        atlas_domain::HostNetAssoc {
            assoc_id: Uuid::new_v4(),
            tenant_id: tenant,
            host_id: host.host_id,
            network_segment_id: segment_id,
            ip_addr: "10.0.0.10".to_string(),
            iface_name: Some(iface.to_string()),
            layer,
            network_interface_id: None,
            network_interface_external_ref: None,
            validity: atlas_domain::ValidityWindow {
                valid_from: now,
                valid_to: None,
            },
            created_at: now,
            updated_at: now,
        }
    };
    for item in [
        assoc(
            physical.network_segment_id,
            "eth0",
            atlas_domain::NetworkLayer::Physical,
        ),
        assoc(
            container.network_segment_id,
            "docker0",
            atlas_domain::NetworkLayer::Container,
        ),
        assoc(
            overlay.network_segment_id,
            "wt0",
            atlas_domain::NetworkLayer::Overlay,
        ),
    ] {
        RuntimeStore::upsert_host_net_assoc(&store, &item).unwrap();
    }

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store.clone())));
    let fetch = |uri: String| {
        let router = router.clone();
        async move {
            let response = router
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            let status = response.status();
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let payload: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            (status, payload)
        }
    };

    let cidrs = |payload: &Value| -> Vec<String> {
        payload["data"]["networkDomains"][0]["segments"]
            .as_array()
            .unwrap()
            .iter()
            .map(|segment| segment["cidr"].as_str().unwrap().to_string())
            .collect()
    };
    let host_count = |payload: &Value| -> i64 {
        payload["data"]["networkDomains"][0]["hostCount"]
            .as_i64()
            .unwrap()
    };

    // 默认 = 物理层：只有 eth0 的段 + 没有关联的云子网。
    let (status, payload) = fetch("/api/network-domains".to_string()).await;
    assert_eq!(status, StatusCode::OK);
    let mut seen = cidrs(&payload);
    seen.sort();
    assert_eq!(seen, vec!["10.0.0.0/24", "10.9.0.0/24"]);
    assert!(
        !seen.contains(&"10.77.0.0/24".to_string()),
        "没人挂着的端侧段不该以空框形式留在物理图里"
    );
    assert_eq!(host_count(&payload), 1);

    // 容器层：只有 docker0 的段。
    let (status, payload) = fetch("/api/network-domains?layer=container".to_string()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cidrs(&payload), vec!["172.17.0.0/16"]);
    assert_eq!(host_count(&payload), 1, "容器层也算这台主机");

    // overlay 层：只有 wt0 的段。
    let (status, payload) = fetch("/api/network-domains?layer=overlay".to_string()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cidrs(&payload), vec!["100.74.0.0/16"]);

    // 非法层不静默降级。
    let (status, _) = fetch("/api/network-domains?layer=wan".to_string()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 图画的是同一套：物理层不画容器桥。
    let (status, payload) = fetch(format!("/api/topology/network-domain/{domain_id}")).await;
    assert_eq!(status, StatusCode::OK);
    let labels: Vec<&str> = payload["data"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|node| node["objectKind"] == "NetworkSegment")
        .filter_map(|node| node["label"].as_str())
        .collect();
    assert!(labels.contains(&"10.0.0.0/24"));
    assert!(labels.contains(&"10.9.0.0/24"));
    assert!(!labels.contains(&"172.17.0.0/16"), "物理图不该画 docker0");
    assert!(!labels.contains(&"100.74.0.0/16"), "物理图不该画 wt0");

    let (_, payload) = fetch(format!(
        "/api/topology/network-domain/{domain_id}?layer=container"
    ))
    .await;
    let labels: Vec<&str> = payload["data"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|node| node["objectKind"] == "NetworkSegment")
        .filter_map(|node| node["label"].as_str())
        .collect();
    assert_eq!(labels, vec!["172.17.0.0/16"]);
}

/// 主机节点要能表达「这台机上有 agentd」。
///
/// 判据是运行时报文：启动时间 / 负载 / 内存只有 agent 采，云 API 只给静态资产。
/// 这条断言同时守着三件事：
/// 1. 有运行时的机器 `agentd=true`，并带上健康与观测时刻；
/// 2. 纯云采集的机器 `agentd=false`（不是缺席 —— 缺席会让前端猜）；
/// 3. 五个视图口径一致：同一台机在总览 / 网段 / 服务视图里标出来的是同一件事。
#[tokio::test]
async fn http_router_marks_hosts_that_have_an_agentd() {
    let store = InMemoryTopologyStore::default();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let now = chrono::Utc::now();
    let host = |name: &str, cloud: bool| atlas_domain::HostInventory {
        host_id: Uuid::new_v4(),
        tenant_id: tenant,
        environment_id: None,
        host_name: name.to_string(),
        machine_id: None,
        hardware_uuid: None,
        cloud_instance_id: cloud.then(|| format!("ins-{name}")),
        cloud_account: cloud.then(|| "tencent:100041355715".to_string()),
        os_name: Some("linux".to_string()),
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
    // 一台装了 agentd（有运行时报文），一台只有云采集。
    let edge_host = host("edge-host", true);
    let cloud_only = host("cloud-only", true);
    for item in [&edge_host, &cloud_only] {
        CatalogStore::upsert_host(&store, item).unwrap();
    }
    RuntimeStore::insert_host_runtime_state(
        &store,
        &atlas_domain::HostRuntimeState {
            host_id: edge_host.host_id,
            observed_at: atlas_domain::ObservedAt(now),
            boot_id: Some("boot-1".to_string()),
            uptime_seconds: Some(3600),
            loadavg_1m: Some(0.4),
            loadavg_5m: None,
            loadavg_15m: None,
            cpu_usage_pct: None,
            memory_used_bytes: Some(2048),
            memory_available_bytes: Some(4096),
            process_count: Some(12),
            container_count: Some(0),
            agent_health: atlas_domain::AgentHealth::Healthy,
        },
    )
    .unwrap();

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store)));
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/topology/host/first/processes")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();
    let nodes = payload["data"]["nodes"].as_array().unwrap();
    let host_node = |name: &str| {
        nodes
            .iter()
            .find(|node| node["objectKind"] == "HostInventory" && node["label"] == name)
            .unwrap_or_else(|| panic!("缺少主机节点 {name}：{payload}"))
    };

    let edge = host_node("edge-host");
    assert_eq!(
        edge["properties"]["agentd"], true,
        "有运行时就必须标出 agentd"
    );
    assert_eq!(edge["properties"]["agentdHealth"], "healthy");
    assert!(
        edge["properties"]["agentdObservedAt"].is_string(),
        "要能看出是「正在报」还是「装过早就不报了」"
    );

    let plain = host_node("cloud-only");
    assert_eq!(
        plain["properties"]["agentd"], false,
        "纯云采集的机器要明确 false，而不是不写这个字段"
    );
    assert!(plain["properties"].get("agentdHealth").is_none());
}

/// 单主机视图（`/api/topology/host/{id}`）走的是另一条构建路径，
/// 标记不能只在总览里有 —— 同一台机换个视图就变样是最难查的一类 bug。
#[tokio::test]
async fn single_host_view_also_marks_agentd() {
    let store = InMemoryTopologyStore::default();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let now = chrono::Utc::now();
    let host = atlas_domain::HostInventory {
        host_id: Uuid::new_v4(),
        tenant_id: tenant,
        environment_id: None,
        host_name: "edge-host".to_string(),
        machine_id: None,
        hardware_uuid: None,
        cloud_instance_id: Some("ins-edge".to_string()),
        cloud_account: Some("tencent:100041355715".to_string()),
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
    RuntimeStore::insert_host_runtime_state(
        &store,
        &atlas_domain::HostRuntimeState {
            host_id: host.host_id,
            observed_at: atlas_domain::ObservedAt(now),
            boot_id: None,
            uptime_seconds: None,
            loadavg_1m: None,
            loadavg_5m: None,
            loadavg_15m: None,
            cpu_usage_pct: None,
            memory_used_bytes: None,
            memory_available_bytes: None,
            process_count: None,
            container_count: None,
            agent_health: atlas_domain::AgentHealth::Degraded,
        },
    )
    .unwrap();

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store)));
    let response = router
        .oneshot(
            Request::builder()
                .uri(format!("/api/topology/host/{}/processes", host.host_id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();
    let node = payload["data"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["objectKind"] == "HostInventory")
        .expect("主机节点");
    assert_eq!(node["properties"]["agentd"], true);
    assert_eq!(node["properties"]["agentdHealth"], "degraded");
}

// ── 软件资产（按主机 / 按软件）────────────────────────────────────

fn software_host(tenant: atlas_domain::TenantId, name: &str) -> atlas_domain::HostInventory {
    let now = chrono::Utc::now();
    atlas_domain::HostInventory {
        host_id: Uuid::new_v4(),
        tenant_id: tenant,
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

fn software_instance(
    tenant: atlas_domain::TenantId,
    host_id: Uuid,
    anchor: &str,
    package: Option<&str>,
    version: Option<&str>,
    exposed: bool,
) -> atlas_domain::SoftwareInstance {
    let now = chrono::Utc::now();
    atlas_domain::SoftwareInstance {
        instance_id: Uuid::new_v4(),
        tenant_id: tenant,
        host_id,
        anchor_kind: atlas_domain::AnchorKind::SystemdUnit,
        anchor_value: anchor.to_string(),
        current_artifact_id: None,
        identity_missing_reason: Some("test fixture".to_string()),
        claimed_package_name: package.map(str::to_string),
        claimed_product_id: None,
        claimed_version: version.map(str::to_string),
        claimed_source: Some(atlas_domain::ClaimedSource::PathPackage),
        role: if exposed {
            vec![atlas_domain::SoftwareRole::ExposedService]
        } else {
            vec![atlas_domain::SoftwareRole::Middleware]
        },
        reason: vec![atlas_domain::SoftwareReason::Listener],
        listeners: Vec::new(),
        status: atlas_domain::FingerprintStatus::IdentityMissing,
        first_seen_at: now,
        last_seen_at: now,
        stale_at: None,
    }
}

#[tokio::test]
async fn http_router_lists_software_for_a_host() {
    let store = InMemoryTopologyStore::default();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let host = software_host(tenant, "db-01");
    CatalogStore::upsert_host(&store, &host).unwrap();
    SoftwareStore::upsert_instance(
        &store,
        &software_instance(
            tenant,
            host.host_id,
            "postgresql@16.service",
            Some("postgresql-16"),
            Some("16.4"),
            true,
        ),
    )
    .unwrap();
    SoftwareStore::upsert_instance(
        &store,
        &software_instance(
            tenant,
            host.host_id,
            "redis.service",
            Some("redis-server"),
            Some("7.2"),
            false,
        ),
    )
    .unwrap();

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store)));
    let response = router
        .oneshot(
            Request::builder()
                .uri(format!("/api/hosts/{}/software", host.host_id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    assert_eq!(payload["data"]["hostName"], "db-01");
    let software = payload["data"]["software"].as_array().unwrap();
    assert_eq!(software.len(), 2);
    let postgres = software
        .iter()
        .find(|item| item["packageName"] == "postgresql-16")
        .expect("postgres 条目");
    assert_eq!(postgres["version"], "16.4");
    assert_eq!(postgres["role"][0], "exposed_service");
    assert_eq!(postgres["status"], "identity_missing");
}

#[tokio::test]
async fn http_router_404s_software_for_an_unknown_host() {
    let router = build_http_router(HttpAppState::new(TopologyMonolith::new_in_memory()));
    let response = router
        .oneshot(
            Request::builder()
                .uri(format!("/api/hosts/{}/software", Uuid::new_v4()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn http_router_groups_software_across_hosts() {
    let store = InMemoryTopologyStore::default();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let db01 = software_host(tenant, "db-01");
    let db02 = software_host(tenant, "db-02");
    CatalogStore::upsert_host(&store, &db01).unwrap();
    CatalogStore::upsert_host(&store, &db02).unwrap();
    for instance in [
        software_instance(
            tenant,
            db01.host_id,
            "postgresql@16.service",
            Some("postgresql-16"),
            Some("16.4"),
            true,
        ),
        software_instance(
            tenant,
            db02.host_id,
            "postgresql@16.service",
            Some("PostgreSQL-16"),
            Some("16.3"),
            false,
        ),
        software_instance(
            tenant,
            db01.host_id,
            "redis.service",
            Some("redis-server"),
            Some("7.2"),
            false,
        ),
        // 没有包名也没有产品 id：不进列表，只计数。
        software_instance(tenant, db01.host_id, "internal-agent", None, None, false),
    ] {
        SoftwareStore::upsert_instance(&store, &instance).unwrap();
    }

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store)));
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/software")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    let software = payload["data"]["software"].as_array().unwrap();
    assert_eq!(software.len(), 2, "无包名的实例不能变成一个组");
    assert_eq!(payload["data"]["unnamedHostCount"], 1);
    assert_eq!(payload["data"]["truncated"], false);
    assert_eq!(payload["data"]["total"], 2);

    // 机器多的在前。
    assert_eq!(software[0]["key"], "postgresql-16");
    assert_eq!(software[0]["hostCount"], 2);
    assert_eq!(software[0]["exposedHostCount"], 1);
    let versions = software[0]["versions"].as_array().unwrap();
    assert_eq!(versions.len(), 2);
    assert_eq!(versions[0]["hostCount"], 1);

    // 大小写不敏感：`PostgreSQL-16` 与 `postgresql-16` 是同一个键。
    assert_eq!(software[1]["key"], "redis-server");
    assert_eq!(software[1]["hostCount"], 1);
}

#[tokio::test]
async fn http_router_filters_software_groups_by_query_role_and_exposure() {
    let store = InMemoryTopologyStore::default();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let db01 = software_host(tenant, "db-01");
    let db02 = software_host(tenant, "db-02");
    let ca01 = software_host(tenant, "ca-01");
    for host in [&db01, &db02, &ca01] {
        CatalogStore::upsert_host(&store, host).unwrap();
    }
    for row in [
        software_instance(
            tenant,
            db01.host_id,
            "postgresql@16.service",
            Some("postgresql-16"),
            Some("16.4"),
            true,
        ),
        software_instance(
            tenant,
            db02.host_id,
            "postgresql@16.service",
            Some("postgresql-16"),
            Some("16.3"),
            false,
        ),
        software_instance(
            tenant,
            ca01.host_id,
            "redis.service",
            Some("redis-server"),
            Some("7.2"),
            false,
        ),
        // 认不出包名的条目：受 role/exposed 过滤，但不受 q 影响。
        software_instance(tenant, db02.host_id, "internal-agent", None, None, false),
    ] {
        SoftwareStore::upsert_instance(&store, &row).unwrap();
    }

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store)));
    let get = |uri: &str| {
        let router = router.clone();
        let uri = uri.to_string();
        async move {
            let response = router
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            json_body(response).await
        }
    };

    // q：大小写不敏感的子串，只留命中软件（聚合后的 hostCount 不变）。
    let payload = get("/api/software?q=POSTGRES").await;
    let software = payload["data"]["software"].as_array().unwrap();
    assert_eq!(software.len(), 1);
    assert_eq!(software[0]["key"], "postgresql-16");
    assert_eq!(software[0]["hostCount"], 2);
    // `unnamedHostCount` 刻意不受 `q` 影响（搜索是找包名；无名的条目在 UI 里不展示），
    // 所以它仍是 1。这不是 bug —— 改它会变成“搜一下就把告警数字吃掉”。
    assert_eq!(payload["data"]["unnamedHostCount"], 1);

    // exposed：按**实例**过滤后再聚合，所以 postgres 只剩对外的那台。
    let payload = get("/api/software?exposed=true").await;
    let software = payload["data"]["software"].as_array().unwrap();
    assert_eq!(software.len(), 1);
    assert_eq!(software[0]["key"], "postgresql-16");
    assert_eq!(software[0]["hostCount"], 1);
    assert_eq!(software[0]["exposedHostCount"], 1);
    assert_eq!(
        payload["data"]["unnamedHostCount"], 0,
        "无名的非对外实例不该计入"
    );

    // role：middleware 命中 redis 与 db-02 上的 postgres。
    let payload = get("/api/software?role=middleware").await;
    let software = payload["data"]["software"].as_array().unwrap();
    let keys: Vec<&str> = software
        .iter()
        .filter_map(|item| item["key"].as_str())
        .collect();
    assert!(keys.contains(&"postgresql-16") && keys.contains(&"redis-server"));
    let postgres = software
        .iter()
        .find(|item| item["key"] == "postgresql-16")
        .unwrap();
    assert_eq!(postgres["hostCount"], 1, "只算 middleware 的那一台");
    assert_eq!(postgres["exposedHostCount"], 0);
    // 不带过滤时无名主机要计数，否则页面少一块告警。
    assert_eq!(payload["data"]["unnamedHostCount"], 1);
}

#[tokio::test]
async fn http_router_excludes_software_of_retired_hosts() {
    let store = InMemoryTopologyStore::default();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let live = software_host(tenant, "live-01");
    let mut retired = software_host(tenant, "retired-01");
    // 退役主机的软件行没有被标 stale（真实链路就是如此：只有来了一轮新快照才会标）。
    retired.stale_at = Some(chrono::Utc::now());
    CatalogStore::upsert_host(&store, &live).unwrap();
    CatalogStore::upsert_host(&store, &retired).unwrap();
    for (host, version) in [(&live, "1.24"), (&retired, "1.22")] {
        SoftwareStore::upsert_instance(
            &store,
            &software_instance(
                tenant,
                host.host_id,
                "nginx.service",
                Some("nginx"),
                Some(version),
                true,
            ),
        )
        .unwrap();
    }

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store)));
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/software")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    let software = payload["data"]["software"].as_array().unwrap();
    assert_eq!(software.len(), 1);
    assert_eq!(software[0]["hostCount"], 1, "退役主机不计入机器数");
    let versions = software[0]["versions"].as_array().unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0]["version"], "1.24");

    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/software/hosts?key=nginx")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let payload = json_body(response).await;
    let hosts = payload["data"]["hosts"].as_array().unwrap();
    assert_eq!(hosts.len(), 1);
    assert_eq!(hosts[0]["hostName"], "live-01");
}

#[tokio::test]
async fn http_router_presents_software_and_libraries_by_platform() {
    let store = InMemoryTopologyStore::default();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let mut linux = software_host(tenant, "linux-01");
    linux.os_name = Some("Ubuntu".to_string());
    linux.os_type = Some("linux".to_string());
    let mut windows = software_host(tenant, "win-01");
    windows.os_name = Some("Windows Server 2022".to_string());
    windows.os_type = Some("windows".to_string());
    // 老快照没有 `os.type`：平台未知，不能被猜成 linux。
    let legacy = software_host(tenant, "legacy-01");
    for host in [&linux, &windows, &legacy] {
        CatalogStore::upsert_host(&store, host).unwrap();
    }
    for row in [
        software_instance(
            tenant,
            linux.host_id,
            "postgresql@16.service",
            Some("postgresql-16"),
            Some("16.4"),
            true,
        ),
        software_instance(
            tenant,
            windows.host_id,
            "MSSQLSERVER",
            Some("postgresql-16"),
            Some("16.5"),
            false,
        ),
        software_instance(
            tenant,
            legacy.host_id,
            "redis.service",
            Some("redis-server"),
            Some("7.2"),
            false,
        ),
    ] {
        SoftwareStore::upsert_instance(&store, &row).unwrap();
    }
    for library in [
        library_instance(
            tenant,
            linux.host_id,
            "libssl.so.3",
            "/lib/libssl.so.3",
            Some("libssl3t64"),
            Some("3.0.13"),
            atlas_domain::LibraryLoadState::Loaded,
        ),
        library_instance(
            tenant,
            legacy.host_id,
            "libssl.so.3",
            "/lib/libssl.so.3",
            Some("libssl3t64"),
            Some("3.0.13"),
            atlas_domain::LibraryLoadState::Loaded,
        ),
    ] {
        SoftwareStore::upsert_library(&store, &library).unwrap();
    }

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store)));
    let get = |uri: &str| {
        let router = router.clone();
        let uri = uri.to_string();
        async move {
            let response = router
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            (response.status(), json_body(response).await)
        }
    };

    // `/api/software`：组里带平台分布；未知平台的机器不进 platforms。
    let (status, payload) = get("/api/software").await;
    assert_eq!(status, StatusCode::OK);
    let software = payload["data"]["software"].as_array().unwrap();
    assert_eq!(software.len(), 2);
    let postgres = software
        .iter()
        .find(|item| item["key"] == "postgresql-16")
        .unwrap();
    assert_eq!(postgres["hostCount"], 2);
    assert_eq!(
        postgres["platforms"],
        serde_json::json!(["linux", "windows"])
    );
    let redis = software
        .iter()
        .find(|item| item["key"] == "redis-server")
        .unwrap();
    assert_eq!(
        redis["platforms"],
        serde_json::json!([]),
        "没有 os.type 的主机不猜平台"
    );

    // `?platform=` 按主机平台过滤后再聚合：Linux 上只有 postgres 一台。
    let (status, payload) = get("/api/software?platform=LINUX").await;
    assert_eq!(status, StatusCode::OK);
    let software = payload["data"]["software"].as_array().unwrap();
    assert_eq!(software.len(), 1);
    assert_eq!(software[0]["key"], "postgresql-16");
    assert_eq!(software[0]["hostCount"], 1);
    assert_eq!(software[0]["platforms"], serde_json::json!(["linux"]));

    // 认不出的平台 → 400（不静默当成「不过滤」）。
    let (status, _) = get("/api/software?platform=solaris").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 按软件看主机：每条带 platform，且能被 `?platform=` 筛。
    let (status, payload) = get("/api/software/hosts?key=postgresql-16").await;
    assert_eq!(status, StatusCode::OK);
    let hosts = payload["data"]["hosts"].as_array().unwrap();
    assert_eq!(hosts.len(), 2);
    let linux_host = hosts
        .iter()
        .find(|item| item["hostName"] == "linux-01")
        .unwrap();
    assert_eq!(linux_host["platform"], "linux");
    let win_host = hosts
        .iter()
        .find(|item| item["hostName"] == "win-01")
        .unwrap();
    assert_eq!(win_host["platform"], "windows");

    let (_, payload) = get("/api/software/hosts?key=postgresql-16&platform=windows").await;
    let hosts = payload["data"]["hosts"].as_array().unwrap();
    assert_eq!(hosts.len(), 1);
    assert_eq!(hosts[0]["hostName"], "win-01");

    let (status, _) = get("/api/software/hosts?key=postgresql-16&platform=solaris").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 动态库同样分平台：`/api/libraries` 带 platforms 并支持 `?platform=`。
    let (status, payload) = get("/api/libraries").await;
    assert_eq!(status, StatusCode::OK);
    let groups = payload["data"]["libraries"].as_array().unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0]["hostCount"], 2);
    assert_eq!(groups[0]["platforms"], serde_json::json!(["linux"]));

    let (_, payload) = get("/api/libraries?platform=linux").await;
    let groups = payload["data"]["libraries"].as_array().unwrap();
    assert_eq!(groups[0]["hostCount"], 1, "只算 linux 平台的主机");

    let (_, payload) = get("/api/libraries/hosts?key=libssl.so.3").await;
    let hosts = payload["data"]["hosts"].as_array().unwrap();
    assert_eq!(hosts.len(), 2);
    assert_eq!(
        hosts
            .iter()
            .filter(|item| item["platform"] == "linux")
            .count(),
        1
    );
    let legacy_host = hosts
        .iter()
        .find(|item| item["hostName"] == "legacy-01")
        .unwrap();
    assert_eq!(legacy_host["platform"], Value::Null);

    let (status, _) = get("/api/libraries?platform=solaris").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 主机视图带平台。
    let (status, payload) = get(&format!("/api/hosts/{}/software", linux.host_id)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(payload["data"]["platform"], "linux");
    let (status, payload) = get(&format!("/api/hosts/{}/libraries", linux.host_id)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(payload["data"]["platform"], "linux");

    // 主机列表也带 platform（老数据为 null，不猜）。
    let (status, payload) = get("/api/hosts").await;
    assert_eq!(status, StatusCode::OK);
    let hosts = payload["data"]["hosts"].as_array().unwrap();
    let linux_host = hosts
        .iter()
        .find(|host| host["hostName"] == "linux-01")
        .unwrap();
    assert_eq!(linux_host["platform"], "linux");
    let win_host = hosts
        .iter()
        .find(|host| host["hostName"] == "win-01")
        .unwrap();
    assert_eq!(win_host["platform"], "windows");
    let legacy_host = hosts
        .iter()
        .find(|host| host["hostName"] == "legacy-01")
        .unwrap();
    assert_eq!(legacy_host["platform"], Value::Null);
}

#[tokio::test]
async fn http_router_lists_hosts_for_a_software_key() {
    let store = InMemoryTopologyStore::default();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let db01 = software_host(tenant, "db-01");
    let db02 = software_host(tenant, "db-02");
    CatalogStore::upsert_host(&store, &db01).unwrap();
    CatalogStore::upsert_host(&store, &db02).unwrap();
    for instance in [
        software_instance(
            tenant,
            db01.host_id,
            "postgresql@16.service",
            Some("postgresql-16"),
            Some("16.4"),
            true,
        ),
        software_instance(
            tenant,
            db02.host_id,
            "postgresql@16.service",
            Some("postgresql-16"),
            Some("16.3"),
            false,
        ),
    ] {
        SoftwareStore::upsert_instance(&store, &instance).unwrap();
    }

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store)));
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/software/hosts?key=postgresql-16")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    assert_eq!(payload["data"]["key"], "postgresql-16");
    assert_eq!(payload["data"]["total"], 2);
    let hosts = payload["data"]["hosts"].as_array().unwrap();
    assert_eq!(hosts.len(), 2);
    let names: Vec<&str> = hosts
        .iter()
        .filter_map(|host| host["hostName"].as_str())
        .collect();
    assert!(
        names.contains(&"db-01") && names.contains(&"db-02"),
        "{names:?}"
    );
}

#[tokio::test]
async fn http_router_lists_software_deployments_with_listeners() {
    let store = InMemoryTopologyStore::default();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let web = software_host(tenant, "web-01");
    CatalogStore::upsert_host(&store, &web).unwrap();

    let mut nginx = software_instance(
        tenant,
        web.host_id,
        "nginx.service",
        Some("nginx"),
        Some("1.24"),
        true,
    );
    nginx.listeners = vec![atlas_domain::SoftwareListener {
        protocol: "tcp".to_string(),
        address: "0.0.0.0".to_string(),
        port: 80,
    }];
    SoftwareStore::upsert_instance(&store, &nginx).unwrap();

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store)));
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/software/deployments")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    assert_eq!(payload["data"]["total"], 1);
    let deployments = payload["data"]["deployments"].as_array().unwrap();
    assert_eq!(deployments.len(), 1);
    let deployment = &deployments[0];
    assert_eq!(deployment["softwareKey"], "nginx");
    assert_eq!(deployment["hostName"], "web-01");
    assert_eq!(deployment["anchorValue"], "nginx.service");
    let listeners = deployment["listeners"].as_array().unwrap();
    assert_eq!(listeners.len(), 1);
    assert_eq!(listeners[0]["protocol"], "tcp");
    assert_eq!(listeners[0]["address"], "0.0.0.0");
    assert_eq!(listeners[0]["port"], 80);
}

#[tokio::test]
async fn http_router_rejects_a_non_uuid_host_id_on_deployments() {
    // `host_id` 过滤器坏了会静默退化成「全量」—— 宁可 400，不要多给别的机器的数据。
    let router = build_http_router(HttpAppState::new(TopologyMonolith::new_in_memory()));
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/software/deployments?host_id=not-a-uuid")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn http_router_lists_endpoints_with_derived_scopes() {
    let store = InMemoryTopologyStore::default();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let web = software_host(tenant, "web-01");
    CatalogStore::upsert_host(&store, &web).unwrap();
    let (sshd, _) = seed_endpoint_ledger(&store, tenant, &web, "sshd", 22, "0.0.0.0", false);
    let db = software_host(tenant, "db-01");
    CatalogStore::upsert_host(&store, &db).unwrap();
    let (_, mysql) = seed_endpoint_ledger(&store, tenant, &db, "mysqld", 3306, "127.0.0.1", true);

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store)));

    // 不限主机 = 这个租户的端口台账。
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/endpoints")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    let endpoints = payload["data"]["endpoints"].as_array().unwrap();
    assert_eq!(endpoints.len(), 2, "{payload}");
    let mysql_row = endpoints
        .iter()
        .find(|row| row["serviceName"] == "mysqld")
        .expect("mysqld row");
    assert_eq!(mysql_row["hostName"], "db-01");
    assert_eq!(mysql_row["port"], 3306);
    assert_eq!(mysql_row["protocol"], "tcp");
    // 地址派生，不落库：127.0.0.1 是回环；有容器绑定的实例 scope = container。
    assert_eq!(mysql_row["addressScope"], "loopback");
    assert_eq!(mysql_row["scope"], "container");
    assert_eq!(mysql_row["serviceId"], mysql.to_string());
    assert!(mysql_row["instanceId"].is_string());
    assert!(mysql_row["endpointId"].is_string());

    // 主机维度：只拿这一台的端口。
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/endpoints?host_id={}", web.host_id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    let endpoints = payload["data"]["endpoints"].as_array().unwrap();
    assert_eq!(endpoints.len(), 1);
    assert_eq!(endpoints[0]["serviceName"], "sshd");
    assert_eq!(endpoints[0]["hostName"], "web-01");
    // `0.0.0.0` 是通配监听，不是「公网 IP」。
    assert_eq!(endpoints[0]["addressScope"], "wildcard");
    assert_eq!(endpoints[0]["scope"], "host");
    assert_eq!(endpoints[0]["instanceId"], sshd.to_string());

    // 协议大小写不参与匹配：库里的值统一小写，调用方习惯写 `TCP`。
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/endpoints?protocol=TCP&port=3306")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    let endpoints = payload["data"]["endpoints"].as_array().unwrap();
    assert_eq!(endpoints.len(), 1, "{payload}");
    assert_eq!(endpoints[0]["serviceName"], "mysqld");
}

#[tokio::test]
async fn http_router_rejects_a_non_uuid_endpoint_filter() {
    // 静默当成「没筛」会让调用方以为拿到的是单台主机的端口，实际是整个租户的。
    let router = build_http_router(HttpAppState::new(TopologyMonolith::new_in_memory()));
    for uri in [
        "/api/endpoints?host_id=not-a-uuid",
        "/api/endpoints?service_id=not-a-uuid",
        // 端口不是数字时由 Query 提取器拒掉，不能默认为「不筛」。
        "/api/endpoints?port=not-a-port",
    ] {
        let response = router
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{uri}");
    }
}

#[test]
fn address_scope_distinguishes_wildcard_loopback_private_and_public() {
    use crate::http::address_scope;
    for (address, expected) in [
        ("0.0.0.0", "wildcard"),
        ("::", "wildcard"),
        ("*", "wildcard"),
        ("127.0.0.1", "loopback"),
        ("[::1]", "loopback"),
        ("::ffff:127.0.0.1", "loopback"),
        ("::ffff:10.1.2.3", "private"),
        ("10.1.2.3", "private"),
        ("172.16.31.9", "private"),
        ("192.168.1.10", "private"),
        ("169.254.1.1", "private"),
        ("fd00::1", "private"),
        ("fe80::1%eth0", "private"),
        ("203.0.113.7", "public"),
        ("2001:db8::1", "public"),
        // 主机名 / 占位串：不猜，直接说不知道。
        ("localhost", "unknown"),
        ("", "unknown"),
    ] {
        assert_eq!(address_scope(address), expected, "{address}");
    }
}

/// 养一条端点台账链路，返回 (实例 id, 服务 id)。
fn seed_endpoint_ledger(
    store: &InMemoryTopologyStore,
    tenant: atlas_domain::TenantId,
    host: &atlas_domain::HostInventory,
    service_name: &str,
    port: i32,
    address: &str,
    in_container: bool,
) -> (Uuid, Uuid) {
    let now = chrono::Utc::now();
    let process_id = Uuid::new_v4();
    RuntimeStore::upsert_process_runtime_state(
        store,
        &atlas_domain::ProcessRuntimeState {
            process_id,
            tenant_id: tenant,
            host_id: host.host_id,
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
        &atlas_domain::ServiceEntity {
            service_id,
            tenant_id: tenant,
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
        &atlas_domain::ServiceInstance {
            instance_id,
            tenant_id: tenant,
            service_id,
            workload_id: None,
            started_at: now,
            ended_at: None,
            last_seen_at: now,
        },
    )
    .unwrap();

    let binding = |object_type, object_id| atlas_domain::RuntimeBinding {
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
    if in_container {
        RuntimeStore::upsert_runtime_binding(
            store,
            &binding(atlas_domain::RuntimeObjectType::Container, Uuid::new_v4()),
        )
        .unwrap();
    }

    RuntimeStore::upsert_instance_endpoint(
        store,
        &atlas_domain::InstanceEndpoint {
            endpoint_id: Uuid::new_v4(),
            tenant_id: tenant,
            instance_id,
            address: address.to_string(),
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

    (instance_id, service_id)
}

#[tokio::test]
async fn business_unit_topology_carries_service_ports() {
    // 拓扑节点带上监听端口：前端据此分层（80/443 接入、5432 数据），
    // 不必再单独拉一次 /api/endpoints 做关联。
    let app = TopologyMonolith::new_in_memory();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let unit_id;
    {
        let store = app.store().expect("memory store");
        let host = lifecycle_host(tenant, "host-ports", 0, false);
        CatalogStore::upsert_host(store, &host).unwrap();
        let postgres = seed_service(store, tenant, "postgres");
        let nginx = seed_service(store, tenant, "nginx");
        attach_endpoint(store, tenant, &host, postgres, 5432, "127.0.0.1", None);
        attach_endpoint(store, tenant, &host, nginx, 8080, "0.0.0.0", None);
        unit_id = assign_unit(store, tenant, "ports-unit", &host);
    }

    let payload = fetch_unit_topology(app, unit_id, tenant).await;
    assert_eq!(
        service_ports_of(&payload, "postgres"),
        serde_json::json!([5432])
    );
    assert_eq!(
        service_ports_of(&payload, "nginx"),
        serde_json::json!([8080])
    );
}

/// 建一个服务并返回 service_id（不建实例）。
fn seed_service(store: &InMemoryTopologyStore, tenant: atlas_domain::TenantId, name: &str) -> Uuid {
    let now = chrono::Utc::now();
    let service_id = Uuid::new_v4();
    CatalogStore::upsert_service(
        store,
        &atlas_domain::ServiceEntity {
            service_id,
            tenant_id: tenant,
            business_id: None,
            system_id: None,
            subsystem_id: None,
            name: name.to_string(),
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
    service_id
}

/// 在指定主机上挂一个服务实例并登记一个端点。返回端点 id。
fn attach_endpoint(
    store: &InMemoryTopologyStore,
    tenant: atlas_domain::TenantId,
    host: &atlas_domain::HostInventory,
    service_id: Uuid,
    port: i32,
    address: &str,
    valid_to: Option<chrono::DateTime<chrono::Utc>>,
) -> Uuid {
    let now = chrono::Utc::now();
    let process_id = Uuid::new_v4();
    RuntimeStore::upsert_process_runtime_state(
        store,
        &atlas_domain::ProcessRuntimeState {
            process_id,
            tenant_id: tenant,
            host_id: host.host_id,
            container_id: None,
            external_ref: None,
            pid: 2000,
            executable: "/usr/bin/demo".to_string(),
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
    let instance_id = Uuid::new_v4();
    RuntimeStore::upsert_service_instance(
        store,
        &atlas_domain::ServiceInstance {
            instance_id,
            tenant_id: tenant,
            service_id,
            workload_id: None,
            started_at: now,
            ended_at: None,
            last_seen_at: now,
        },
    )
    .unwrap();
    RuntimeStore::upsert_runtime_binding(
        store,
        &atlas_domain::RuntimeBinding {
            binding_id: Uuid::new_v4(),
            instance_id,
            object_type: atlas_domain::RuntimeObjectType::Process,
            object_id: process_id,
            scope: atlas_domain::BindingScope::Observed,
            confidence: atlas_domain::Confidence::High,
            source: "runtime_probe".to_string(),
            validity: atlas_domain::ValidityWindow {
                valid_from: now,
                valid_to: None,
            },
            created_at: now,
            updated_at: now,
        },
    )
    .unwrap();
    let endpoint_id = Uuid::new_v4();
    RuntimeStore::upsert_instance_endpoint(
        store,
        &atlas_domain::InstanceEndpoint {
            endpoint_id,
            tenant_id: tenant,
            instance_id,
            address: address.to_string(),
            port,
            protocol: "tcp".to_string(),
            source: "runtime_probe".to_string(),
            valid_from: now,
            valid_to,
            created_at: now,
            updated_at: now,
        },
    )
    .unwrap();
    endpoint_id
}

/// 建业务单元并把主机挂进去。
fn assign_unit(
    store: &InMemoryTopologyStore,
    tenant: atlas_domain::TenantId,
    name: &str,
    host: &atlas_domain::HostInventory,
) -> Uuid {
    let now = chrono::Utc::now();
    let unit_id = Uuid::new_v4();
    CatalogStore::upsert_business_unit(
        store,
        &atlas_domain::BusinessUnit {
            business_unit_id: unit_id,
            tenant_id: tenant,
            source_system: None,
            external_id: None,
            origin: atlas_domain::BusinessUnitOrigin::Manual,
            parent_id: None,
            name: name.to_string(),
            state: atlas_domain::BusinessUnitState::Active,
            created_at: now,
            updated_at: now,
        },
    )
    .unwrap();
    CatalogStore::upsert_business_membership(
        store,
        &atlas_domain::BusinessMembership {
            membership_id: Uuid::new_v4(),
            tenant_id: tenant,
            business_unit_id: unit_id,
            target_kind: atlas_domain::BusinessTargetKind::Host,
            target_id: host.host_id,
            source: atlas_domain::MembershipSource::Manual,
            source_system: None,
            confidence: atlas_domain::Confidence::High,
            is_primary: true,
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
        },
    )
    .unwrap();
    unit_id
}

async fn fetch_unit_topology(
    app: TopologyMonolith,
    unit_id: Uuid,
    tenant: atlas_domain::TenantId,
) -> Value {
    let router = build_http_router(HttpAppState::new(app));
    let response = router
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/api/business-units/{unit_id}/topology?tenant={}",
                    tenant.0
                ))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    json_body(response).await
}

fn service_ports_of(payload: &Value, name: &str) -> Value {
    payload["data"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["kind"] == "service" && node["label"] == name)
        .unwrap_or_else(|| panic!("missing service node {name}: {payload}"))["properties"]["ports"]
        .clone()
}

fn network_domain(
    tenant: atlas_domain::TenantId,
    domain_id: Uuid,
    name: &str,
    stale_at: Option<chrono::DateTime<chrono::Utc>>,
    now: chrono::DateTime<chrono::Utc>,
) -> atlas_domain::NetworkDomain {
    atlas_domain::NetworkDomain {
        network_domain_id: domain_id,
        tenant_id: tenant,
        environment_id: None,
        external_ref: None,
        name: name.to_string(),
        kind: atlas_domain::NetworkDomainKind::Unknown,
        cidr: None,
        region: None,
        region_name: None,
        tags: None,
        description: None,
        cloud_account: None,
        stale_at,
        miss_count: 0,
        ingest_scope: None,
        created_at: now,
        updated_at: now,
    }
}

fn network_segment(
    tenant: atlas_domain::TenantId,
    segment_id: Uuid,
    domain_id: Option<Uuid>,
    name: &str,
    cidr: &str,
    stale_at: Option<chrono::DateTime<chrono::Utc>>,
    now: chrono::DateTime<chrono::Utc>,
) -> atlas_domain::NetworkSegment {
    atlas_domain::NetworkSegment {
        network_segment_id: segment_id,
        tenant_id: tenant,
        network_domain_id: domain_id,
        environment_id: None,
        external_ref: None,
        name: name.to_string(),
        cidr: Some(cidr.to_string()),
        gateway_ip: None,
        address_family: atlas_domain::AddressFamily::Ipv4,
        region: None,
        region_name: None,
        zone: None,
        route_table_id: None,
        network_acl_id: None,
        tags: None,
        cloud_account: None,
        stale_at,
        miss_count: 0,
        ingest_scope: None,
        created_at: now,
        updated_at: now,
    }
}

fn host_net_assoc(
    tenant: atlas_domain::TenantId,
    host_id: Uuid,
    segment_id: Uuid,
    valid_to: Option<chrono::DateTime<chrono::Utc>>,
    now: chrono::DateTime<chrono::Utc>,
) -> atlas_domain::HostNetAssoc {
    atlas_domain::HostNetAssoc {
        assoc_id: Uuid::new_v4(),
        tenant_id: tenant,
        host_id,
        network_segment_id: segment_id,
        ip_addr: "10.168.0.10".to_string(),
        iface_name: None,
        layer: atlas_domain::NetworkLayer::Physical,
        network_interface_id: None,
        network_interface_external_ref: None,
        validity: atlas_domain::ValidityWindow {
            valid_from: now,
            valid_to,
        },
        created_at: now,
        updated_at: now,
    }
}

#[tokio::test]
async fn business_unit_topology_only_draws_live_network_objects() {
    // 端侧先报了 10.168.0.0/24（挂在兜底域 default 下），云侧台账接手后改按
    // `sn-dev-gz06-a` 登记，旧段退役、旧关联封口。结构图只画现在，
    // 否则一台机看起来同时挂在两张同名 CIDR 的网里。
    let app = TopologyMonolith::new_in_memory();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let now = chrono::Utc::now();
    let live_domain_id = Uuid::new_v4();
    let live_segment_id = Uuid::new_v4();
    let stale_domain_id = Uuid::new_v4();
    let stale_segment_id = Uuid::new_v4();
    let unit_id;
    {
        let store = app.store().expect("memory store");
        let host = lifecycle_host(tenant, "host-net", 0, false);
        CatalogStore::upsert_host(store, &host).unwrap();

        CatalogStore::upsert_network_domain(
            store,
            &network_domain(tenant, live_domain_id, "vpc-dev", None, now),
        )
        .unwrap();
        CatalogStore::upsert_network_segment(
            store,
            &network_segment(
                tenant,
                live_segment_id,
                Some(live_domain_id),
                "sn-dev-gz06-a",
                "10.168.0.0/24",
                None,
                now,
            ),
        )
        .unwrap();
        CatalogStore::upsert_network_domain(
            store,
            &network_domain(tenant, stale_domain_id, "default", None, now),
        )
        .unwrap();
        CatalogStore::upsert_network_segment(
            store,
            &network_segment(
                tenant,
                stale_segment_id,
                Some(stale_domain_id),
                "10.168.0.0/24",
                "10.168.0.0/24",
                Some(now),
                now,
            ),
        )
        .unwrap();

        RuntimeStore::upsert_host_net_assoc(
            store,
            &host_net_assoc(tenant, host.host_id, live_segment_id, None, now),
        )
        .unwrap();
        RuntimeStore::upsert_host_net_assoc(
            store,
            &host_net_assoc(tenant, host.host_id, stale_segment_id, Some(now), now),
        )
        .unwrap();

        unit_id = assign_unit(store, tenant, "unit-net", &host);
    }

    let payload = fetch_unit_topology(app, unit_id, tenant).await;
    let labels = |kind: &str| -> Vec<String> {
        payload["data"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|node| node["kind"] == kind)
            .map(|node| node["label"].as_str().unwrap().to_string())
            .collect()
    };

    assert_eq!(
        labels("network_segment"),
        vec!["sn-dev-gz06-a".to_string()],
        "退役的端侧网段不该再画：{payload}"
    );
    assert_eq!(
        labels("network_domain"),
        vec!["vpc-dev".to_string()],
        "只剩现网段，兜底域也不该出现：{payload}"
    );
    assert_eq!(payload["data"]["metadata"]["segmentCount"], 1);
    assert_eq!(payload["data"]["metadata"]["domainCount"], 1);

    let edges = payload["data"]["edges"].as_array().unwrap();
    assert_eq!(
        edges.len(),
        2,
        "只该有 host→现网段、域→现网段两条边：{payload}"
    );
    assert!(
        edges
            .iter()
            .all(|edge| edge["target"] == format!("network_segment:{live_segment_id}"))
    );
}

#[tokio::test]
async fn business_unit_topology_aggregates_ports_across_hosts_and_dedupes() {
    // 同一个服务跑在两台主机上：端口取并集、去重、升序；非法端口丢掉。
    let app = TopologyMonolith::new_in_memory();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    {
        let store = app.store().expect("memory store");
        let host_a = lifecycle_host(tenant, "host-a", 0, false);
        let host_b = lifecycle_host(tenant, "host-b", 0, false);
        CatalogStore::upsert_host(store, &host_a).unwrap();
        CatalogStore::upsert_host(store, &host_b).unwrap();

        let service_id = seed_service(store, tenant, "postgres");
        attach_endpoint(store, tenant, &host_a, service_id, 5432, "127.0.0.1", None);
        // 同一主机上重复监听同端口（多地址）不应产生重复值。
        attach_endpoint(store, tenant, &host_a, service_id, 5432, "::", None);
        attach_endpoint(store, tenant, &host_a, service_id, 8080, "0.0.0.0", None);
        // 非法端口：0 / 越界都不进结果。
        attach_endpoint(store, tenant, &host_a, service_id, 0, "0.0.0.0", None);
        attach_endpoint(store, tenant, &host_a, service_id, 99999, "0.0.0.0", None);
        // 已关闭的端点不算。
        attach_endpoint(store, tenant, &host_b, service_id, 5433, "0.0.0.0", None);
        attach_endpoint(
            store,
            tenant,
            &host_b,
            service_id,
            9999,
            "0.0.0.0",
            Some(chrono::Utc::now()),
        );

        let first = assign_unit(store, tenant, "unit-a", &host_a);
        // 第二台主机挂进同一个单元：再补一条归属。
        let now = chrono::Utc::now();
        CatalogStore::upsert_business_membership(
            store,
            &atlas_domain::BusinessMembership {
                membership_id: Uuid::new_v4(),
                tenant_id: tenant,
                business_unit_id: first,
                target_kind: atlas_domain::BusinessTargetKind::Host,
                target_id: host_b.host_id,
                source: atlas_domain::MembershipSource::Manual,
                source_system: None,
                confidence: atlas_domain::Confidence::High,
                is_primary: false,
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
            },
        )
        .unwrap();

        let payload = fetch_unit_topology(app, first, tenant).await;
        assert_eq!(
            service_ports_of(&payload, "postgres"),
            serde_json::json!([5432, 5433, 8080]),
            "应取并集、去重、升序，并丢掉 0 / 99999 / 已关闭的 9999：{payload}"
        );
    }
}

#[tokio::test]
async fn business_unit_topology_ignores_endpoints_from_other_tenants() {
    let app = TopologyMonolith::new_in_memory();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let other = atlas_domain::TenantId(Uuid::new_v4());
    let store = app.store().expect("memory store");
    let host = lifecycle_host(tenant, "host-tenant", 0, false);
    CatalogStore::upsert_host(store, &host).unwrap();

    let service_id = seed_service(store, tenant, "nginx");
    attach_endpoint(store, tenant, &host, service_id, 80, "0.0.0.0", None);
    // 同一个实例上混进另一租户的端点行：聚合必须按租户隔离。
    attach_endpoint(store, other, &host, service_id, 7777, "0.0.0.0", None);
    let unit_id = assign_unit(store, tenant, "unit-tenant", &host);

    let payload = fetch_unit_topology(app, unit_id, tenant).await;
    assert_eq!(service_ports_of(&payload, "nginx"), serde_json::json!([80]));
}

#[tokio::test]
async fn business_unit_topology_keeps_ports_empty_when_all_endpoints_are_closed() {
    let app = TopologyMonolith::new_in_memory();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let store = app.store().expect("memory store");
    let host = lifecycle_host(tenant, "host-closed", 0, false);
    CatalogStore::upsert_host(store, &host).unwrap();

    let service_id = seed_service(store, tenant, "redis");
    attach_endpoint(
        store,
        tenant,
        &host,
        service_id,
        6379,
        "0.0.0.0",
        Some(chrono::Utc::now()),
    );
    let unit_id = assign_unit(store, tenant, "unit-closed", &host);

    let payload = fetch_unit_topology(app, unit_id, tenant).await;
    assert_eq!(
        service_ports_of(&payload, "redis"),
        serde_json::json!([]),
        "端点关闭后端口不能还在"
    );
}

#[tokio::test]
async fn business_unit_topology_scans_past_the_first_endpoint_page() {
    // 端口台账按页拉（一页 500 条）：一台主机上的临时端口很容易超过一页，
    // 停在第一页就会悄悄少掉一部分端口。
    let app = TopologyMonolith::new_in_memory();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let first_port = 5000i32;
    let endpoint_count = 505usize;
    let unit_id;
    {
        let store = app.store().expect("memory store");
        let host = lifecycle_host(tenant, "host-pages", 0, false);
        CatalogStore::upsert_host(store, &host).unwrap();
        let service_id = seed_service(store, tenant, "busy");
        for index in 0..endpoint_count {
            attach_endpoint(
                store,
                tenant,
                &host,
                service_id,
                first_port + index as i32,
                "0.0.0.0",
                None,
            );
        }
        unit_id = assign_unit(store, tenant, "unit-pages", &host);
    }

    let payload = fetch_unit_topology(app, unit_id, tenant).await;
    let ports = service_ports_of(&payload, "busy");
    let ports = ports.as_array().expect("ports 必须是数组");
    assert_eq!(ports.len(), endpoint_count, "第二页的端口也要在：{payload}");
    assert_eq!(ports.first(), Some(&serde_json::json!(first_port)));
    assert_eq!(
        ports.last(),
        Some(&serde_json::json!(first_port + endpoint_count as i32 - 1))
    );
}

#[tokio::test]
async fn http_router_lists_endpoints_from_the_edge_endpoint_fixture() {
    // 端到端：边侧快照 → 物化 → 端点台账。之前只验了服务拓扑里的端点，
    // 平表读模型没有走过真实采集数据。
    let app = TopologyMonolith::new_in_memory();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/atlas_edge_service_endpoint_sample.jsonl");
    app.replay_jsonl(fixture).unwrap();

    let router = build_http_router(HttpAppState::new(app));
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/endpoints")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    let endpoints = payload["data"]["endpoints"].as_array().unwrap();
    assert_eq!(endpoints.len(), 2, "{payload}");

    let sshd = endpoints
        .iter()
        .find(|row| row["port"] == 22)
        .expect("sshd:22");
    assert_eq!(sshd["serviceName"], "sshd");
    assert_eq!(sshd["hostName"], "local-host");
    assert_eq!(sshd["addressScope"], "wildcard");
    assert_eq!(sshd["scope"], "host");
    // 没有主人（pid 9999 不在进程表里）的端口不该进台账。
    assert!(!endpoints.iter().any(|row| row["port"] == 9999));

    let cron = endpoints
        .iter()
        .find(|row| row["port"] == 9100)
        .expect("cron:9100");
    assert_eq!(cron["addressScope"], "loopback", "127.0.0.1 是回环");
}

#[tokio::test]
async fn http_router_software_hosts_include_listeners() {
    // `/api/software/hosts` 和 `/api/software/deployments` 是两个 DTO，构造逻辑各一份：
    // 只验其中一个，另一个漏字段时仍然看着全绿。
    let store = InMemoryTopologyStore::default();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let host = software_host(tenant, "web-01");
    CatalogStore::upsert_host(&store, &host).unwrap();
    let mut instance = software_instance(
        tenant,
        host.host_id,
        "nginx.service",
        Some("nginx"),
        Some("1.24"),
        true,
    );
    instance.listeners = vec![atlas_domain::SoftwareListener {
        protocol: "tcp".to_string(),
        address: "0.0.0.0".to_string(),
        port: 80,
    }];
    SoftwareStore::upsert_instance(&store, &instance).unwrap();

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store)));
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/software/hosts?key=nginx")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    let hosts = payload["data"]["hosts"].as_array().unwrap();
    assert_eq!(hosts.len(), 1);
    let listeners = hosts[0]["listeners"].as_array().unwrap();
    assert_eq!(listeners.len(), 1);
    assert_eq!(listeners[0]["protocol"], "tcp");
    assert_eq!(listeners[0]["address"], "0.0.0.0");
    assert_eq!(listeners[0]["port"], 80);
}

#[tokio::test]
async fn http_router_paginates_software_groups_after_sorting() {
    let store = InMemoryTopologyStore::default();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let host_a = software_host(tenant, "host-a");
    let host_b = software_host(tenant, "host-b");
    CatalogStore::upsert_host(&store, &host_a).unwrap();
    CatalogStore::upsert_host(&store, &host_b).unwrap();
    for instance in [
        // a-software 在 2 台机上；b / c 各 1 台。
        software_instance(
            tenant,
            host_a.host_id,
            "a.service",
            Some("a-software"),
            Some("1"),
            false,
        ),
        software_instance(
            tenant,
            host_b.host_id,
            "a.service",
            Some("a-software"),
            Some("1"),
            false,
        ),
        software_instance(
            tenant,
            host_a.host_id,
            "b.service",
            Some("b-software"),
            Some("1"),
            false,
        ),
        software_instance(
            tenant,
            host_a.host_id,
            "c.service",
            Some("c-software"),
            Some("1"),
            false,
        ),
    ] {
        SoftwareStore::upsert_instance(&store, &instance).unwrap();
    }

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store)));
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/software?limit=1&offset=1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    // 排序是“机器数降序，同数按键字典序”：a(2) → b(1) → c(1)。offset=1 拿到 b。
    assert_eq!(payload["data"]["total"], 3);
    let software = payload["data"]["software"].as_array().unwrap();
    assert_eq!(software.len(), 1);
    assert_eq!(software[0]["key"], "b-software");
}

#[tokio::test]
async fn http_router_rejects_a_blank_software_key() {
    let router = build_http_router(HttpAppState::new(TopologyMonolith::new_in_memory()));
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/software/hosts?key=%20")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

/// VPC 网络/设备图：域 → 子网 → 主机 + 绑在主机上的 EIP。
///
/// 走真实 ingest 管线造数（与生产同一条路），只断言图的结构 —— 身份/归属在
/// `atlas-api` 的 network 测试里已经钉过，这里守的是「图有没有把这些对象连起来」。
#[tokio::test]
async fn network_domain_graph_joins_vpc_subnets_hosts_and_elastic_ips() {
    use atlas_api::TopologyIngestService;
    use atlas_domain::{IngestEnvelope, IngestMode, SourceKind, TenantId};

    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(uuid::Uuid::new_v4());
    let payload = serde_json::json!({
        "network_domains": [
            { "external_ref": "vpc-1", "name": "prod-vpc", "cidr": "10.0.0.0/16" }
        ],
        "network_segments": [
            { "segment_name": "prod-a", "cidr": "10.0.1.0/24",
              "external_ref": "subnet-a", "parent_external_ref": "vpc-1" },
            { "segment_name": "prod-b", "cidr": "10.0.2.0/24",
              "external_ref": "subnet-b", "parent_external_ref": "vpc-1" }
        ],
        "hosts": [
            { "hostname": "node-a", "cloud_instance_id": "ins-1",
              "ip_addr": "10.0.1.10", "subnet_external_ref": "subnet-a" },
            { "hostname": "node-b", "cloud_instance_id": "ins-2",
              "ip_addr": "10.0.2.11", "subnet_external_ref": "subnet-b",
              "public_ips": ["198.51.100.20", "198.51.100.21"] }
        ],
        "elastic_ips": [
            { "external_ref": "eip-1", "address": "203.0.113.10", "status": "BIND",
              "address_type": "EIP",
              "bound_instance_ref": "ins-1", "bound_instance_type": "CVM",
              "charge_type": "TRAFFIC_POSTPAID_BY_HOUR", "bandwidth_mbps": 10 },
            { "external_ref": "wan-1", "address": "198.51.100.20", "status": "BIND",
              "address_type": "WanIP",
              "bound_instance_ref": "ins-2", "bound_instance_type": "CVM" }
        ]
    });
    service
        .submit_and_materialize_async(IngestEnvelope {
            ingest_id: "ing-vpc-graph".to_string(),
            source_kind: SourceKind::ExternalSync,
            source_name: "wist-harvest:tencent-cloud-prod".to_string(),
            ingest_mode: IngestMode::Snapshot,
            tenant_id,
            environment_id: None,
            observed_at: None,
            received_at: chrono::Utc::now(),
            payload_ref: None,
            payload_inline: Some(payload),
            metadata: Default::default(),
        })
        .await
        .expect("ingest");

    let domains = CatalogStore::list_network_domains(service.store(), tenant_id, Page::default())
        .expect("list domains");
    assert_eq!(domains.len(), 1, "一个 VPC");
    let domain_id = domains[0].network_domain_id;

    let graph = crate::graph::build_network_domain_graph_async(
        service.store().clone(),
        domain_id,
        atlas_domain::NetworkLayer::Physical,
    )
    .await
    .expect("build graph")
    .expect("domain exists");
    let value = serde_json::to_value(&graph).expect("graph to json");

    assert_eq!(value["metadata"]["hostCount"], 2);
    assert_eq!(value["metadata"]["processCount"], 0, "这张图不画进程");

    let nodes = value["nodes"].as_array().unwrap();
    let count = |kind: &str| {
        nodes
            .iter()
            .filter(|node| node["objectKind"] == kind)
            .count()
    };
    assert_eq!(count("NetworkDomain"), 1);
    assert_eq!(count("NetworkSegment"), 2);
    assert_eq!(count("HostInventory"), 2);
    assert_eq!(count("ElasticIp"), 1, "WanIP 不画成 ElasticIp 节点");

    let domain = nodes
        .iter()
        .find(|node| node["objectKind"] == "NetworkDomain")
        .unwrap();
    assert_eq!(domain["label"], "prod-vpc");
    assert_eq!(domain["properties"]["cidr"], "10.0.0.0/16");
    assert_eq!(domain["properties"]["externalRef"], "vpc-1");
    assert_eq!(domain["properties"]["domainKind"], "Vpc");
    assert_eq!(domain["properties"]["segmentCount"], 2);
    assert_eq!(domain["properties"]["hostCount"], 2);
    assert_eq!(domain["properties"]["elasticIpCount"], 1);

    // 每段都能自己说出属于哪个 VPC：客户端不必反查。
    for segment in nodes
        .iter()
        .filter(|node| node["objectKind"] == "NetworkSegment")
    {
        assert_eq!(
            segment["properties"]["networkDomainId"],
            domain_id.to_string()
        );
    }

    let eip = nodes
        .iter()
        .find(|node| node["objectKind"] == "ElasticIp")
        .unwrap();
    assert_eq!(eip["label"], "203.0.113.10");
    assert_eq!(eip["properties"]["externalRef"], "eip-1");
    assert_eq!(eip["properties"]["status"], "bound");
    assert_eq!(eip["properties"]["bandwidthMbps"], 10);

    let edges = value["edges"].as_array().unwrap();
    let edge_count = |kind: &str| edges.iter().filter(|edge| edge["edgeKind"] == kind).count();
    assert_eq!(edge_count("network_domain_assoc"), 2, "每段挂到 VPC");
    assert_eq!(edge_count("host_network_assoc"), 2, "每台机挂到子网");
    assert_eq!(edge_count("eip_host_assoc"), 1, "EIP 挂到主机");

    // EIP 的边必须落到 node-a 上（按 cloud_instance_id 解析绑定目标）。
    let host_a = nodes
        .iter()
        .find(|node| node["objectKind"] == "HostInventory" && node["label"] == "node-a")
        .expect("node-a");
    let eip_edge = edges
        .iter()
        .find(|edge| edge["edgeKind"] == "eip_host_assoc")
        .unwrap();
    assert_eq!(eip_edge["target"], host_a["id"]);

    // WanIP 不画成 ElasticIp 节点，但作为主机属性挂在节点上，由主机卡片展示。
    let host_b = nodes
        .iter()
        .find(|node| node["objectKind"] == "HostInventory" && node["label"] == "node-b")
        .expect("node-b");
    assert_eq!(
        host_b["properties"]["publicIps"],
        serde_json::json!(["198.51.100.20", "198.51.100.21"])
    );
    assert!(
        host_a["properties"].get("publicIps").is_none(),
        "没有公网地址的主机不下发空数组"
    );
}

/// 总览图的主机节点同样挂 `publicIps`（WanIP），且没有公网地址的主机不下发空数组。
#[tokio::test]
async fn overview_graph_exposes_host_wan_ips_without_empty_arrays() {
    let store = InMemoryTopologyStore::default();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let now = chrono::Utc::now();
    let make_host = |name: &str, public_ips: Vec<String>| atlas_domain::HostInventory {
        host_id: Uuid::new_v4(),
        tenant_id: tenant,
        environment_id: None,
        host_name: name.to_string(),
        machine_id: None,
        hardware_uuid: None,
        cloud_instance_id: Some(format!("ins-{name}")),
        cloud_account: Some("tencent:100041355715".to_string()),
        os_name: None,
        os_type: None,
        os_version: None,
        arch: None,
        cloud: Some(atlas_domain::HostCloudAttributes {
            public_ips,
            ..Default::default()
        }),
        created_at: now,
        last_inventory_at: now,
        stale_at: None,
        miss_count: 0,
        ingest_scope: None,
    };
    let with_public = make_host("web-01", vec!["198.51.100.20".to_string()]);
    let without_public = make_host("db-01", Vec::new());
    CatalogStore::upsert_host(&store, &with_public).unwrap();
    CatalogStore::upsert_host(&store, &without_public).unwrap();

    let graph =
        crate::graph::build_asset_overview_graph_async(&store, vec![with_public, without_public])
            .await
            .expect("overview graph");
    let value = serde_json::to_value(&graph).unwrap();
    let nodes = value["nodes"].as_array().unwrap();
    let web = nodes
        .iter()
        .find(|node| node["label"] == "web-01")
        .expect("web-01 node");
    assert_eq!(
        web["properties"]["publicIps"],
        serde_json::json!(["198.51.100.20"])
    );
    let db = nodes
        .iter()
        .find(|node| node["label"] == "db-01")
        .expect("db-01 node");
    assert!(
        db["properties"].get("publicIps").is_none(),
        "没有公网地址的主机不下发空数组"
    );
}

/// 未知 VPC 走 HTTP 时是 404，不是空图。
#[tokio::test]
async fn http_router_returns_404_for_unknown_network_domain() {
    let router = build_http_router(HttpAppState::new(TopologyMonolith::new_in_memory()));
    let response = router
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/api/topology/network-domain/{}",
                    uuid::Uuid::new_v4()
                ))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

/// V2 响应的 `tenant_id` 用对外的客户号（与 `?tenant=` 同一 ID 空间），
/// Atlas 内部注册的租户 UUID 放到 `atlas_tenant_id`，两者不混用同一名字。
#[tokio::test]
async fn v2_response_tenant_id_is_external_customer_id_in_cells_mode() {
    let cust_id = "1000000000000000001";
    let tenant = uuid::Uuid::new_v4();
    let store = atlas_storage::InMemoryTopologyStore::default();
    let service = atlas_api::TopologyIngestService::new(store.clone());
    let payload = serde_json::json!({
        "vpc_peerings": [{
            "external_ref": "pcx-1",
            "name": "peer-a",
            "cloud_account": "tencent:1300000000",
            "vpc_external_ref": "vpc-1",
            "vpc_region": "ap-guangzhou",
            "peer_vpc_external_ref": "vpc-2",
            "peer_region": "ap-shanghai",
            "status": "ACTIVE",
            "rules_state": {"state": "not_applicable"}
        }]
    });
    service
        .submit_and_materialize(first_tier_envelope(tenant, payload))
        .expect("ingest vpc peering");
    let app = TopologyMonolith::Memory(store);
    let router = build_http_router(cells_state(vec![(
        cust_id.to_string(),
        app,
        atlas_domain::TenantId(tenant),
        uuid::Uuid::new_v4(),
    )]));
    let (status, body) = get_json(&router, &format!("/api/v2/vpc-peerings?tenant={cust_id}")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let item = &body["data"]["items"][0];
    assert_eq!(item["tenant_id"], cust_id, "{body}");
    assert_eq!(item["atlas_tenant_id"], tenant.to_string(), "{body}");
}

#[tokio::test]
async fn v2_endpoints_expose_first_tier_network_objects_and_topology() {
    let tenant = uuid::Uuid::new_v4();
    let store = atlas_storage::InMemoryTopologyStore::default();
    let service = atlas_api::TopologyIngestService::new(store.clone());
    let account = "tencent:1300000000";
    let envelope = atlas_domain::IngestEnvelope {
        ingest_id: "ing-v2".to_string(),
        source_kind: atlas_domain::SourceKind::ExternalSync,
        source_name: "wist-harvest:tencent-cloud-prod".to_string(),
        ingest_mode: atlas_domain::IngestMode::Snapshot,
        tenant_id: atlas_domain::TenantId(tenant),
        environment_id: None,
        observed_at: None,
        received_at: chrono::Utc::now(),
        payload_ref: None,
        payload_inline: Some(serde_json::json!({
            "network_domains": [{
                "external_ref": "vpc-1",
                "name": "prod-vpc",
                "cidr": "10.0.0.0/16",
                "cloud_account": account
            }],
            "network_segments": [{
                "segment_name": "prod-a",
                "cidr": "10.0.1.0/24",
                "external_ref": "subnet-1",
                "parent_external_ref": "vpc-1",
                "cloud_account": account
            }],
            "hosts": [{
                "host_name": "node-a",
                "cloud_instance_id": "ins-1",
                "ip_addr": "10.0.1.10",
                "subnet_external_ref": "subnet-1",
                "cloud_account": account
            }],
            "network_interfaces": [{
                "external_ref": "eni-1",
                "name": "primary-nic",
                "cloud_account": account,
                "vpc_external_ref": "vpc-1",
                "subnet_external_ref": "subnet-1",
                "attached_instance_external_ref": "ins-1",
                "mac_address": "00:11:22:33:44:55",
                "is_primary": true,
                "status": "AVAILABLE",
                "private_ips": [
                    {"address": "10.0.1.10", "is_primary": true, "public_ip_address": "203.0.113.10"}
                ],
                "security_group_external_refs": ["sg-1"],
                "rules_state": {"state": "not_applicable"}
            }],
            "security_groups": [{
                "external_ref": "sg-1",
                "name": "web-sg",
                "cloud_account": account,
                "region": "ap-guangzhou"
            }]
        })),
        metadata: Default::default(),
    };
    service
        .submit_and_materialize(envelope)
        .expect("ingest first tier");

    let app = TopologyMonolith::Memory(store.clone());
    let router = build_http_router(HttpAppState::new(app));
    let get_json = |uri: String| {
        let router = router.clone();
        async move {
            let response = router
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            (status, body)
        }
    };

    let (status, list) = get_json(format!(
        "/api/v2/network-interfaces?tenant={tenant}&limit=10"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["status"], "ok");
    let items = list["data"]["items"].as_array().expect("items");
    assert_eq!(items.len(), 1, "{list}");
    let item = &items[0];
    assert_eq!(item["resource_type"], "network_interface");
    assert_eq!(item["src_resource_id"], "eni-1");
    assert_eq!(item["resource_name"], "primary-nic");
    assert_eq!(item["cloud_account"], "tencent:1300000000");
    assert_eq!(item["deleted"], false);
    assert_eq!(item["rules_state"]["state"], "not_applicable");
    let resource_id = item["resource_id"].as_str().unwrap().to_string();
    assert!(list["data"]["next_cursor"].is_null());

    let (status, detail) = get_json(format!(
        "/api/v2/network-interfaces/{resource_id}?tenant={tenant}"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["data"]["src_resource_id"], "eni-1");
    assert_eq!(
        detail["data"]["security_group_ids"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(detail["data"]["attached_host_id"].is_string());

    // 列表过滤 + 游标分页参数可用。
    let (status, filtered) = get_json(format!(
        "/api/v2/network-interfaces?tenant={tenant}&cloud_account=tencent%3A1300000000"
    ))
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(filtered["data"]["items"].as_array().unwrap().len(), 1);

    let (status, addresses) = get_json(format!(
        "/api/v2/public-addresses?tenant={tenant}&address_kind=eni_public_ip"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{addresses}");
    let address_items = addresses["data"]["items"].as_array().unwrap();
    assert_eq!(address_items.len(), 1);
    assert_eq!(address_items[0]["address"], "203.0.113.10");
    assert_eq!(address_items[0]["address_kind"], "eni_public_ip");
    assert_eq!(address_items[0]["status"], "bound");
    let address_id = address_items[0]["resource_id"].as_str().unwrap();
    let (status, address_detail) = get_json(format!(
        "/api/v2/public-addresses/{address_id}?tenant={tenant}"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{address_detail}");
    assert_eq!(
        address_detail["data"]["binding"]["target_resource_type"],
        "network_interface"
    );
    let (status, bound_addresses) = get_json(format!(
        "/api/v2/public-addresses?tenant={tenant}&status=bound"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{bound_addresses}");
    assert_eq!(
        bound_addresses["data"]["items"].as_array().unwrap().len(),
        1
    );

    let (status, security_groups) =
        get_json(format!("/api/v2/security-groups?tenant={tenant}")).await;
    assert_eq!(status, StatusCode::OK, "{security_groups}");
    let sg_items = security_groups["data"]["items"].as_array().unwrap();
    assert_eq!(sg_items.len(), 1);
    let sg_id = sg_items[0]["resource_id"].as_str().unwrap();
    let (status, sg_detail) =
        get_json(format!("/api/v2/security-groups/{sg_id}?tenant={tenant}")).await;
    assert_eq!(status, StatusCode::OK, "{sg_detail}");
    assert_eq!(sg_detail["data"]["bindings"].as_array().unwrap().len(), 1);

    let domain_id =
        CatalogStore::list_network_domains(&store, atlas_domain::TenantId(tenant), Page::default())
            .expect("domains")
            .into_iter()
            .next()
            .expect("domain")
            .network_domain_id;
    let (status, topology) = get_json(format!(
        "/api/v2/topology/network-domain/{domain_id}?tenant={tenant}"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{topology}");
    let nodes = topology["data"]["nodes"].as_array().unwrap();
    let node_types: Vec<&str> = nodes
        .iter()
        .filter_map(|node| node["resource_type"].as_str())
        .collect();
    assert!(node_types.contains(&"network_interface"), "{topology}");
    assert!(node_types.contains(&"security_group"), "{topology}");
    assert!(node_types.contains(&"public_address"), "{topology}");
    let edges = topology["data"]["edges"].as_array().unwrap();
    let edge_types: Vec<&str> = edges
        .iter()
        .filter_map(|edge| edge["edge_type"].as_str())
        .collect();
    assert!(
        edge_types.contains(&"subnet_to_network_interface"),
        "{topology}"
    );
    assert!(
        edge_types.contains(&"network_interface_to_host"),
        "{topology}"
    );
    assert!(edge_types.contains(&"security_group_binding"), "{topology}");
    assert!(edge_types.contains(&"public_address_binding"), "{topology}");

    let (status, cloud_topology) =
        get_json(format!("/api/v2/topology/cloud-network?tenant={tenant}")).await;
    assert_eq!(status, StatusCode::OK, "{cloud_topology}");
    let cloud_nodes = cloud_topology["data"]["nodes"].as_array().unwrap();
    assert!(
        cloud_nodes
            .iter()
            .any(|node| node["resource_type"] == "network_domain"),
        "{cloud_topology}"
    );
}

#[tokio::test]
async fn v2_network_interface_and_public_address_filters_are_exact() {
    let tenant = uuid::Uuid::new_v4();
    let account = "tencent:1300000000";
    let store = atlas_storage::InMemoryTopologyStore::default();
    let service = atlas_api::TopologyIngestService::new(store.clone());
    let payload = serde_json::json!({
        "network_domains": [
            {"external_ref": "vpc-1", "name": "prod-vpc", "cidr": "10.0.0.0/16", "cloud_account": account},
            {"external_ref": "vpc-2", "name": "test-vpc", "cidr": "10.1.0.0/16", "cloud_account": account}
        ],
        "network_segments": [
            {"segment_name": "prod-a", "cidr": "10.0.1.0/24", "external_ref": "subnet-1", "parent_external_ref": "vpc-1", "cloud_account": account},
            {"segment_name": "test-a", "cidr": "10.1.1.0/24", "external_ref": "subnet-2", "parent_external_ref": "vpc-2", "cloud_account": account}
        ],
        "hosts": [
            {"host_name": "node-a", "cloud_instance_id": "ins-1", "ip_addr": "10.0.1.10", "subnet_external_ref": "subnet-1", "cloud_account": account},
            {"host_name": "node-b", "cloud_instance_id": "ins-2", "ip_addr": "10.1.1.20", "subnet_external_ref": "subnet-2", "cloud_account": account}
        ],
        "network_interfaces": [
            {
                "external_ref": "eni-1", "name": "eni-1", "cloud_account": account,
                "vpc_external_ref": "vpc-1", "subnet_external_ref": "subnet-1", "attached_instance_external_ref": "ins-1",
                "private_ips": [{"address": "10.0.1.10", "is_primary": true, "public_ip_address": "203.0.113.10"}]
            },
            {
                "external_ref": "eni-2", "name": "eni-2", "cloud_account": account,
                "vpc_external_ref": "vpc-2", "subnet_external_ref": "subnet-2", "attached_instance_external_ref": "ins-2",
                "private_ips": [{"address": "10.1.1.20", "is_primary": true, "public_ip_address": "203.0.113.20"}]
            },
            {
                "external_ref": "eni-3", "name": "eni-3", "cloud_account": account,
                "vpc_external_ref": "vpc-1", "subnet_external_ref": "subnet-1", "attached_instance_external_ref": "ins-1",
                "private_ips": [
                    {"address": "10.0.1.11", "is_primary": false},
                    {"address": "10.0.1.12", "is_primary": false, "public_ip_address": "203.0.113.12"}
                ]
            }
        ]
    });
    service
        .submit_and_materialize(first_tier_envelope(tenant, payload))
        .expect("ingest first tier");

    let app = TopologyMonolith::Memory(store.clone());
    let router = build_http_router(HttpAppState::new(app));
    let get_json = |uri: String| {
        let router = router.clone();
        async move {
            let response = router
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            (status, body)
        }
    };

    let (status, all) = get_json(format!(
        "/api/v2/network-interfaces?tenant={tenant}&limit=50"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{all}");
    let items = all["data"]["items"].as_array().expect("items");
    assert_eq!(items.len(), 3, "{all}");
    let by_ref = |name: &str| {
        items
            .iter()
            .find(|item| item["src_resource_id"] == name)
            .unwrap_or_else(|| panic!("missing {name}"))
    };
    let eni1 = by_ref("eni-1");
    let eni2 = by_ref("eni-2");
    let vpc1_id = eni1["network_domain_id"].as_str().unwrap().to_string();
    let vpc2_id = eni2["network_domain_id"].as_str().unwrap().to_string();
    let seg1_id = eni1["network_segment_id"].as_str().unwrap().to_string();
    let seg2_id = eni2["network_segment_id"].as_str().unwrap().to_string();
    let host1_id = eni1["attached_host_id"].as_str().unwrap().to_string();
    assert_ne!(vpc1_id, vpc2_id);
    assert_ne!(seg1_id, seg2_id);

    let src_ids = |value: &Value| -> Vec<String> {
        let mut ids: Vec<String> = value["data"]["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|item| item["src_resource_id"].as_str().unwrap().to_string())
            .collect();
        ids.sort();
        ids
    };

    for (query, expected) in [
        (
            format!("network_domain_id={vpc1_id}"),
            vec!["eni-1", "eni-3"],
        ),
        (
            format!("network_segment_id={seg1_id}"),
            vec!["eni-1", "eni-3"],
        ),
        (
            format!("attached_host_id={host1_id}"),
            vec!["eni-1", "eni-3"],
        ),
        ("private_ip=10.0.1.11".to_string(), vec!["eni-3"]),
        (
            "private_ip=10.0.1.11,10.1.1.20".to_string(),
            vec!["eni-2", "eni-3"],
        ),
        ("subnet_external_ref=subnet-2".to_string(), vec!["eni-2"]),
        ("vpc_external_ref=vpc-2".to_string(), vec!["eni-2"]),
        (
            format!("network_domain_id={vpc1_id}&private_ip=10.1.1.20"),
            vec![],
        ),
    ] {
        let (status, filtered) = get_json(format!(
            "/api/v2/network-interfaces?tenant={tenant}&{query}"
        ))
        .await;
        assert_eq!(status, StatusCode::OK, "{query}: {filtered}");
        assert_eq!(src_ids(&filtered), expected, "{query}: {filtered}");
    }

    for invalid in [
        "network_domain_id=not-a-uuid",
        "network_segment_id=not-a-uuid",
        "attached_host_id=not-a-uuid",
        "private_ip=not-an-ip",
        "private_ip=10.0.1.11,",
        "private_ip=10.0.1.11,not-an-ip",
        "subnet_external_ref=",
        "vpc_external_ref=",
    ] {
        let (status, body) = get_json(format!(
            "/api/v2/network-interfaces?tenant={tenant}&{invalid}"
        ))
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid}: {body}");
    }

    let (status, all_addresses) =
        get_json(format!("/api/v2/public-addresses?tenant={tenant}&limit=50")).await;
    assert_eq!(status, StatusCode::OK, "{all_addresses}");
    assert_eq!(
        all_addresses["data"]["items"].as_array().unwrap().len(),
        3,
        "{all_addresses}"
    );

    let (status, filtered) = get_json(format!(
        "/api/v2/public-addresses?tenant={tenant}&address=203.0.113.20"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{filtered}");
    let address_items = filtered["data"]["items"].as_array().unwrap();
    assert_eq!(address_items.len(), 1, "{filtered}");
    assert_eq!(address_items[0]["address"], "203.0.113.20");
    let address_id = address_items[0]["resource_id"].as_str().unwrap();
    let (status, address_detail) = get_json(format!(
        "/api/v2/public-addresses/{address_id}?tenant={tenant}"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{address_detail}");
    assert_eq!(
        address_detail["data"]["binding"]["target_external_ref"],
        "eni-2"
    );

    let (status, batch) = get_json(format!(
        "/api/v2/public-addresses?tenant={tenant}&address=203.0.113.20,203.0.113.10"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{batch}");
    let mut batch_addresses: Vec<String> = batch["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["address"].as_str().unwrap().to_string())
        .collect();
    batch_addresses.sort();
    assert_eq!(batch_addresses, vec!["203.0.113.10", "203.0.113.20"]);

    let (status, none) = get_json(format!(
        "/api/v2/public-addresses?tenant={tenant}&address=203.0.113.99"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{none}");
    assert!(none["data"]["items"].as_array().unwrap().is_empty());

    // 多条件 AND：地址命中但 address_kind 不匹配 → 空。
    let (status, none) = get_json(format!(
        "/api/v2/public-addresses?tenant={tenant}&address_kind=eip&address=203.0.113.20"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{none}");
    assert!(none["data"]["items"].as_array().unwrap().is_empty());

    for invalid in [
        "address=not-an-ip",
        "address=",
        "address=203.0.113.20,",
        "address=203.0.113.20,not-an-ip",
    ] {
        let (status, body) = get_json(format!(
            "/api/v2/public-addresses?tenant={tenant}&{invalid}"
        ))
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid}: {body}");
    }

    // 集合上限：最多 200 个地址；多一个直接 400，不静默截断。
    let too_many = (0..201)
        .map(|index| format!("10.99.{}.{}", index / 250, index % 250 + 1))
        .collect::<Vec<_>>()
        .join(",");
    for (path, query) in [
        ("network-interfaces", format!("private_ip={too_many}")),
        ("public-addresses", format!("address={too_many}")),
    ] {
        let (status, body) = get_json(format!("/api/v2/{path}?tenant={tenant}&{query}")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    }
}

#[tokio::test]
async fn v2_load_balancers_surface_new_fields_and_link_to_vpc_and_vip() {
    let tenant = uuid::Uuid::new_v4();
    let account = "tencent:1300000000";
    let store = atlas_storage::InMemoryTopologyStore::default();
    let service = atlas_api::TopologyIngestService::new(store.clone());
    let payload = serde_json::json!({
        "network_domains": [{
            "external_ref": "vpc-1", "name": "prod-vpc", "cidr": "10.0.0.0/16", "cloud_account": account
        }],
        "network_segments": [{
            "segment_name": "prod-a", "cidr": "10.0.1.0/24",
            "external_ref": "subnet-1", "parent_external_ref": "vpc-1", "cloud_account": account
        }],
        "hosts": [{
            "host_name": "node-a", "cloud_instance_id": "ins-1", "ip_addr": "10.0.1.10",
            "subnet_external_ref": "subnet-1", "cloud_account": account
        }],
        "network_interfaces": [{
            "external_ref": "eni-1", "name": "primary-nic", "cloud_account": account,
            "vpc_external_ref": "vpc-1", "subnet_external_ref": "subnet-1",
            "attached_instance_external_ref": "ins-1", "mac_address": "00:11:22:33:44:55",
            "is_primary": true, "status": "AVAILABLE", "network_state": "ATTACHED",
            "attachment_business": "CVM", "device_index": 1,
            "attached_at": "2026-10-01T10:00:00Z",
            "private_ips": [{
                "address": "10.0.1.10", "is_primary": true,
                "public_ip_address": "203.0.113.10", "public_address_external_ref": "eip-1"
            }],
            "security_group_external_refs": ["sg-1"],
            "rules_state": {"state": "not_applicable"}
        }],
        "vpc_peerings": [{
            "external_ref": "pcx-1", "name": "peer-a", "cloud_account": account,
            "vpc_external_ref": "vpc-1", "vpc_account_external_id": "1300000000",
            "vpc_region": "ap-guangzhou", "peer_vpc_external_ref": "vpc-2",
            "peer_account_external_id": "1300000001", "peer_region": "ap-shanghai",
            "status": "ACTIVE", "bandwidth_mbps": 100,
            "charge_type": "POSTPAID_BY_HOUR", "qos_level": "BGP",
            "tags": [{"key": "env", "value": "prod"}],
            "rules_state": {"state": "not_applicable"}
        }],
        "cloud_networks": [{
            "external_ref": "ccn-1", "name": "global-ccn", "cloud_account": account,
            "region": "ap-guangzhou", "region_name": "华南地区(广州)", "status": "AVAILABLE",
            "instance_count": 3, "qos_level": "BGP", "charge_type": "POSTPAID_BY_HOUR",
            "metering_type": "MONTHLY", "bandwidth_limit_type": "ALL",
            "route_table_count": 2,
            "rules_state": {"state": "not_collected", "parts": {"routes": "not_collected"}}
        }],
        "cloud_network_attachments": [{
            "cloud_network_external_ref": "ccn-1", "external_ref": "ccn-1:vpc:vpc-1",
            "instance_type": "vpc", "instance_external_ref": "vpc-1",
            "instance_account_external_id": "1300000000", "cidrs": ["10.0.0.0/16"],
            "owner_account_external_id": "1300000000", "cloud_account": account
        }],
        "nat_gateways": [{
            "external_ref": "nat-1", "name": "egress-nat", "cloud_account": account,
            "vpc_external_ref": "vpc-1", "subnet_external_ref": "subnet-1",
            "region": "ap-guangzhou", "zone": "ap-guangzhou-6", "nat_type": "NORMAL",
            "status": "AVAILABLE", "network_state": "NORMAL",
            "internet_max_bandwidth_out": 100, "max_concurrent_connection": 1000000,
            "public_ip_addresses": ["203.0.113.30"],
            "public_ip_address_set": [{"address": "203.0.113.30", "address_external_ref": "eip-2"}],
            "security_group_external_refs": ["sg-1"],
            "rules_state": {"state": "not_collected", "parts": {"snat": "not_collected", "dnat": "not_collected"}}
        }],
        "security_groups": [{
            "external_ref": "sg-1", "name": "web-sg", "cloud_account": account,
            "region": "ap-guangzhou"
        }],
        "load_balancers": [{
            "external_ref": "lb-1", "name": "web-clb", "cloud_account": account,
            "vpc_external_ref": "vpc-1", "subnet_external_ref": "subnet-1",
            "region": "ap-guangzhou", "region_name": "华南地区(广州)", "zone": "ap-guangzhou-6",
            "load_balancer_type": "OPEN", "forward": 1, "domain": "lb.example.com",
            "status": "OPEN", "status_time": "2026-10-01T10:00:00Z",
            "resource_group_external_ref": "0",
            "security_group_external_refs": ["sg-1"],
            "load_balancer_vips": ["203.0.113.40"], "vip_isp": "BGP",
            "charge_type": "POSTPAID_BY_HOUR", "created_time": "2026-10-01T10:00:00Z",
            "tags": [{"key": "env", "value": "prod"}],
            "rules_state": {"state": "not_collected", "parts": {"listeners": "not_collected", "rules": "not_collected"}}
        }]
    });
    service
        .submit_and_materialize(first_tier_envelope(tenant, payload))
        .expect("ingest first tier");

    let app = TopologyMonolith::Memory(store.clone());
    let router = build_http_router(HttpAppState::new(app));
    let get_json = |uri: String| {
        let router = router.clone();
        async move {
            let response = router
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            (status, body)
        }
    };

    let (status, list) = get_json(format!("/api/v2/load-balancers?tenant={tenant}")).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let items = list["data"]["items"].as_array().expect("items");
    assert_eq!(items.len(), 1, "{list}");
    let lb = &items[0];
    assert_eq!(lb["resource_type"], "load_balancer");
    assert_eq!(lb["src_resource_id"], "lb-1");
    assert_eq!(lb["resource_name"], "web-clb");
    assert_eq!(
        lb["load_balancer_vips"],
        serde_json::json!(["203.0.113.40"])
    );
    assert_eq!(lb["load_balancer_type"], "OPEN");
    assert_eq!(lb["vip_isp"], "BGP");
    assert!(lb["network_domain_id"].is_string());
    let lb_id = lb["resource_id"].as_str().unwrap().to_string();

    let (status, detail) =
        get_json(format!("/api/v2/load-balancers/{lb_id}?tenant={tenant}")).await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["data"]["src_resource_id"], "lb-1");
    assert_eq!(detail["data"]["domain"], "lb.example.com");
    assert_eq!(detail["data"]["resource_group_external_ref"], "0");
    assert_eq!(
        detail["data"]["security_group_external_refs"],
        serde_json::json!(["sg-1"])
    );

    let (status, addresses) = get_json(format!(
        "/api/v2/public-addresses?tenant={tenant}&address_kind=load_balancer_vip"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{addresses}");
    let address_items = addresses["data"]["items"].as_array().unwrap();
    assert_eq!(address_items.len(), 1, "{addresses}");
    assert_eq!(address_items[0]["address"], "203.0.113.40");
    let address_id = address_items[0]["resource_id"].as_str().unwrap();
    let (status, address_detail) = get_json(format!(
        "/api/v2/public-addresses/{address_id}?tenant={tenant}"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{address_detail}");
    assert_eq!(
        address_detail["data"]["binding"]["target_resource_type"],
        "load_balancer"
    );
    assert_eq!(
        address_detail["data"]["binding"]["target_resource_id"],
        lb_id
    );

    let (status, nat) = get_json(format!("/api/v2/nat-gateways?tenant={tenant}")).await;
    assert_eq!(status, StatusCode::OK, "{nat}");
    let nat = &nat["data"]["items"][0];
    assert_eq!(nat["subnet_external_ref"], "subnet-1");
    assert_eq!(nat["network_state"], "NORMAL");
    assert_eq!(nat["internet_max_bandwidth_out"], 100);
    let nat_id = nat["resource_id"].as_str().unwrap();
    let (status, nat_detail) =
        get_json(format!("/api/v2/nat-gateways/{nat_id}?tenant={tenant}")).await;
    assert_eq!(status, StatusCode::OK, "{nat_detail}");
    assert_eq!(
        nat_detail["data"]["public_ip_address_set"][0]["address_external_ref"],
        "eip-2"
    );
    assert!(nat_detail["data"].get("public_ip_addresses").is_none());

    let (status, peerings) = get_json(format!("/api/v2/vpc-peerings?tenant={tenant}")).await;
    assert_eq!(status, StatusCode::OK, "{peerings}");
    let peering_id = peerings["data"]["items"][0]["resource_id"]
        .as_str()
        .unwrap();
    let (status, peering_detail) =
        get_json(format!("/api/v2/vpc-peerings/{peering_id}?tenant={tenant}")).await;
    assert_eq!(status, StatusCode::OK, "{peering_detail}");
    assert_eq!(peering_detail["data"]["charge_type"], "POSTPAID_BY_HOUR");
    assert_eq!(peering_detail["data"]["qos_level"], "BGP");
    assert_eq!(peering_detail["data"]["tags"][0]["key"], "env");

    let (status, networks) = get_json(format!("/api/v2/cloud-networks?tenant={tenant}")).await;
    assert_eq!(status, StatusCode::OK, "{networks}");
    let network = &networks["data"]["items"][0];
    assert_eq!(network["instance_count"], 3);
    assert_eq!(network["route_table_count"], 2);
    let network_id = network["resource_id"].as_str().unwrap();
    let (status, network_detail) = get_json(format!(
        "/api/v2/cloud-networks/{network_id}?tenant={tenant}"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{network_detail}");
    assert_eq!(
        network_detail["data"]["attachments"][0]["cidrs"],
        serde_json::json!(["10.0.0.0/16"])
    );
    assert_eq!(
        network_detail["data"]["attachments"][0]["owner_account_external_id"],
        "1300000000"
    );

    let (status, enis) = get_json(format!("/api/v2/network-interfaces?tenant={tenant}")).await;
    assert_eq!(status, StatusCode::OK, "{enis}");
    let eni = &enis["data"]["items"][0];
    assert_eq!(eni["network_state"], "ATTACHED");
    let eni_id = eni["resource_id"].as_str().unwrap();
    let (status, eni_detail) = get_json(format!(
        "/api/v2/network-interfaces/{eni_id}?tenant={tenant}"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{eni_detail}");
    assert_eq!(eni_detail["data"]["attachment_business"], "CVM");
    assert_eq!(eni_detail["data"]["device_index"], 1);
    assert!(
        eni_detail["data"]["private_ips"][0]["public_address_external_ref"]
            == serde_json::json!("eip-1")
    );

    let (status, security_groups) =
        get_json(format!("/api/v2/security-groups?tenant={tenant}")).await;
    assert_eq!(status, StatusCode::OK, "{security_groups}");
    let sg_id = security_groups["data"]["items"][0]["resource_id"]
        .as_str()
        .unwrap();
    let (status, sg_detail) =
        get_json(format!("/api/v2/security-groups/{sg_id}?tenant={tenant}")).await;
    assert_eq!(status, StatusCode::OK, "{sg_detail}");
    let bindings = sg_detail["data"]["bindings"].as_array().expect("bindings");
    assert!(
        bindings
            .iter()
            .any(|binding| binding["target_resource_type"] == "load_balancer"),
        "{sg_detail}"
    );

    let domain_id =
        CatalogStore::list_network_domains(&store, atlas_domain::TenantId(tenant), Page::default())
            .expect("domains")
            .into_iter()
            .next()
            .expect("domain")
            .network_domain_id;
    let (status, topology) = get_json(format!(
        "/api/v2/topology/network-domain/{domain_id}?tenant={tenant}"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{topology}");
    let nodes = topology["data"]["nodes"].as_array().unwrap();
    assert!(
        nodes
            .iter()
            .any(|node| node["resource_type"] == "load_balancer"),
        "{topology}"
    );
    assert!(
        nodes
            .iter()
            .any(|node| node["resource_type"] == "public_address"),
        "{topology}"
    );
    let edges = topology["data"]["edges"].as_array().unwrap();
    let edge_types: Vec<&str> = edges
        .iter()
        .filter_map(|edge| edge["edge_type"].as_str())
        .collect();
    assert!(
        edge_types.contains(&"network_domain_load_balancer"),
        "{topology}"
    );
    assert!(edge_types.contains(&"public_address_binding"), "{topology}");
}

fn first_tier_envelope(tenant: uuid::Uuid, payload: Value) -> atlas_domain::IngestEnvelope {
    atlas_domain::IngestEnvelope {
        ingest_id: format!("ing-{tenant}"),
        source_kind: atlas_domain::SourceKind::ExternalSync,
        source_name: "wist-harvest:tencent-cloud-prod".to_string(),
        ingest_mode: atlas_domain::IngestMode::Snapshot,
        tenant_id: atlas_domain::TenantId(tenant),
        environment_id: None,
        observed_at: None,
        received_at: chrono::Utc::now(),
        payload_ref: None,
        payload_inline: Some(payload),
        metadata: Default::default(),
    }
}

#[tokio::test]
async fn v2_list_cursors_paginate_and_exclude_deleted_but_detail_includes_it() {
    let tenant = uuid::Uuid::new_v4();
    let account = "tencent:1300000000";
    let store = atlas_storage::InMemoryTopologyStore::default();
    let service = atlas_api::TopologyIngestService::new(store.clone());
    let payload = serde_json::json!({
        "network_interfaces": [
            {"external_ref": "eni-1", "name": "eni-1", "cloud_account": account},
            {"external_ref": "eni-2", "name": "eni-2", "cloud_account": account},
            {"external_ref": "eni-3", "name": "eni-3", "cloud_account": account}
        ]
    });
    service
        .submit_and_materialize(first_tier_envelope(tenant, payload))
        .expect("ingest");

    // 把 eni-3 直接标成 deleted（stale_at 非空），模拟已退役行。
    let docs = atlas_storage::CloudNetworkStore::list_cloud_documents(
        service.store(),
        atlas_storage::CloudTable::NetworkInterface,
        atlas_domain::TenantId(tenant),
    )
    .expect("list docs");
    let mut deleted_id = None;
    for text in docs {
        let mut doc: atlas_domain::NetworkInterface = serde_json::from_str(&text).unwrap();
        if doc.external_ref == "eni-3" {
            doc.stale_at = Some(chrono::Utc::now());
            deleted_id = Some(doc.network_interface_id);
            let data = serde_json::to_string(&doc).unwrap();
            atlas_storage::CloudNetworkStore::upsert_cloud_document(
                service.store(),
                atlas_storage::CloudTable::NetworkInterface,
                doc.network_interface_id,
                atlas_domain::TenantId(tenant),
                &data,
                doc.created_at,
                doc.updated_at,
            )
            .expect("mark deleted");
        }
    }
    let deleted_id = deleted_id.expect("eni-3 doc");

    let app = TopologyMonolith::Memory(store);
    let router = build_http_router(HttpAppState::new(app));
    let get_json = |uri: String| {
        let router = router.clone();
        async move {
            let response = router
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            (status, serde_json::from_slice::<Value>(&bytes).unwrap())
        }
    };

    let (status, first) = get_json(format!(
        "/api/v2/network-interfaces?tenant={tenant}&limit=1"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{first}");
    let first_items = first["data"]["items"].as_array().unwrap();
    assert_eq!(first_items.len(), 1);
    let first_id = first_items[0]["resource_id"].as_str().unwrap().to_string();
    let cursor = first["data"]["next_cursor"]
        .as_str()
        .expect("第一页应有 next_cursor")
        .to_string();

    let (status, second) = get_json(format!(
        "/api/v2/network-interfaces?tenant={tenant}&limit=1&cursor={cursor}"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{second}");
    let second_items = second["data"]["items"].as_array().unwrap();
    assert_eq!(second_items.len(), 1);
    let second_id = second_items[0]["resource_id"].as_str().unwrap().to_string();
    assert_ne!(first_id, second_id);
    assert!(second["data"]["next_cursor"].is_null());
    assert!(
        first_items[0]["src_resource_id"] != "eni-3"
            && second_items[0]["src_resource_id"] != "eni-3",
        "已删除行不能出现在默认列表"
    );

    let (status, detail) = get_json(format!(
        "/api/v2/network-interfaces/{deleted_id}?tenant={tenant}"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["data"]["deleted"], true);
    assert!(detail["data"]["deleted_at"].is_string());
}

#[tokio::test]
async fn v2_cloud_network_topology_links_peering_and_ccn_to_vpcs() {
    let tenant = uuid::Uuid::new_v4();
    let account = "tencent:1300000000";
    let store = atlas_storage::InMemoryTopologyStore::default();
    let service = atlas_api::TopologyIngestService::new(store.clone());
    let payload = serde_json::json!({
        "network_domains": [{
            "external_ref": "vpc-1",
            "name": "prod-vpc",
            "cidr": "10.0.0.0/16",
            "region": "ap-guangzhou",
            "cloud_account": account
        }],
        "vpc_peerings": [{
            "external_ref": "pcx-1",
            "name": "peer-to-prod",
            "cloud_account": account,
            "vpc_external_ref": "vpc-1",
            "vpc_account_external_id": "1300000000",
            "vpc_region": "ap-guangzhou",
            "peer_vpc_external_ref": "vpc-2",
            "peer_account_external_id": "1300000001",
            "peer_region": "ap-shanghai",
            "status": "ACTIVE"
        }],
        "cloud_networks": [{
            "external_ref": "ccn-1",
            "name": "global-ccn",
            "cloud_account": account,
            "owner_account_external_id": "1300000000"
        }],
        "cloud_network_attachments": [{
            "cloud_network_external_ref": "ccn-1",
            "external_ref": "ccn-1:vpc:vpc-1",
            "instance_type": "vpc",
            "instance_external_ref": "vpc-1",
            "instance_name": "prod-vpc",
            "instance_region": "ap-guangzhou",
            "instance_account_external_id": "1300000000",
            "cloud_account": account
        }]
    });
    service
        .submit_and_materialize(first_tier_envelope(tenant, payload))
        .expect("ingest");

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store)));
    let response = router
        .oneshot(
            Request::builder()
                .uri(format!("/api/v2/topology/cloud-network?tenant={tenant}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    let nodes = body["data"]["nodes"].as_array().unwrap();
    let node_types: Vec<&str> = nodes
        .iter()
        .filter_map(|node| node["resource_type"].as_str())
        .collect();
    assert!(node_types.contains(&"cloud_account"), "{body}");
    assert!(node_types.contains(&"cloud_region"), "{body}");
    assert!(node_types.contains(&"vpc_peering"), "{body}");
    assert!(node_types.contains(&"cloud_network"), "{body}");
    assert!(
        nodes
            .iter()
            .any(|node| node["properties"]["external_ref"] == "vpc-2"
                && node["resource_type"] == "network_domain"),
        "未入库的对端 VPC 也要作为占位节点出现在边上: {body}"
    );
    let edges = body["data"]["edges"].as_array().unwrap();
    let edge_types: Vec<&str> = edges
        .iter()
        .filter_map(|edge| edge["edge_type"].as_str())
        .collect();
    assert!(edge_types.contains(&"vpc_peering_local_domain"), "{body}");
    assert!(edge_types.contains(&"vpc_peering_peer_domain"), "{body}");
    assert!(edge_types.contains(&"cloud_network_attachment"), "{body}");
    assert!(edge_types.contains(&"region_contains_domain"), "{body}");
}

// ── 安全相关共享库（Linux .so）──────────────────────────────

fn library_instance(
    tenant: atlas_domain::TenantId,
    host_id: Uuid,
    name: &str,
    path: &str,
    package: Option<&str>,
    version: Option<&str>,
    loaded: atlas_domain::LibraryLoadState,
) -> atlas_domain::LibraryInstance {
    let now = chrono::Utc::now();
    atlas_domain::LibraryInstance {
        library_id: Uuid::new_v4(),
        tenant_id: tenant,
        host_id,
        name: name.to_string(),
        path: path.to_string(),
        real_path: path.to_string(),
        category: if name.contains("ssl") {
            "crypto"
        } else {
            "compression"
        }
        .to_string(),
        arch: Some("x86_64".to_string()),
        size_bytes: Some(733184),
        package_name: package.map(str::to_string),
        version: version.map(str::to_string),
        version_source: version.map(|_| "package").unwrap_or("unknown").to_string(),
        loaded,
        loaded_process_count: (loaded == atlas_domain::LibraryLoadState::Loaded).then_some(1),
        loaded_by: if loaded == atlas_domain::LibraryLoadState::Loaded {
            vec!["nginx".to_string()]
        } else {
            Vec::new()
        },
        first_seen_at: now,
        last_seen_at: now,
        stale_at: None,
    }
}

fn library_scan(
    tenant: atlas_domain::TenantId,
    host_id: Uuid,
    count: i64,
) -> atlas_domain::LibraryScanSummary {
    let now = chrono::Utc::now();
    atlas_domain::LibraryScanSummary {
        host_id,
        tenant_id: tenant,
        count,
        digest: Some("sha256:abc".to_string()),
        truncated: false,
        listing_cap: Some(256),
        ldconfig_status: "ok".to_string(),
        proc_maps_status: "partial".to_string(),
        package_index_status: "ok".to_string(),
        observed_at: now,
        updated_at: now,
    }
}

#[tokio::test]
async fn http_router_lists_libraries_for_a_host_with_scans() {
    let store = InMemoryTopologyStore::default();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let host = software_host(tenant, "db-01");
    CatalogStore::upsert_host(&store, &host).unwrap();
    SoftwareStore::upsert_library(
        &store,
        &library_instance(
            tenant,
            host.host_id,
            "libssl.so.3",
            "/usr/lib/x86_64-linux-gnu/libssl.so.3",
            Some("libssl3t64"),
            Some("3.0.13-0ubuntu3.15"),
            atlas_domain::LibraryLoadState::Loaded,
        ),
    )
    .unwrap();
    SoftwareStore::upsert_library(
        &store,
        &library_instance(
            tenant,
            host.host_id,
            "libz.so.1",
            "/lib/x86_64-linux-gnu/libz.so.1",
            None,
            None,
            atlas_domain::LibraryLoadState::Unknown,
        ),
    )
    .unwrap();
    SoftwareStore::upsert_library_scan(&store, &library_scan(tenant, host.host_id, 2)).unwrap();

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store)));
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/hosts/{}/libraries", host.host_id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    assert_eq!(payload["data"]["hostName"], "db-01");
    let libraries = payload["data"]["libraries"].as_array().unwrap();
    assert_eq!(libraries.len(), 2);
    let ssl = libraries
        .iter()
        .find(|item| item["name"] == "libssl.so.3")
        .expect("libssl");
    assert_eq!(ssl["path"], "/usr/lib/x86_64-linux-gnu/libssl.so.3");
    assert_eq!(ssl["realPath"], "/usr/lib/x86_64-linux-gnu/libssl.so.3");
    assert_eq!(ssl["category"], "crypto");
    assert_eq!(ssl["packageName"], "libssl3t64");
    assert_eq!(ssl["version"], "3.0.13-0ubuntu3.15");
    assert_eq!(ssl["versionSource"], "package");
    assert_eq!(ssl["loaded"], "true");
    assert_eq!(ssl["loadedProcessCount"], 1);
    assert_eq!(ssl["loadedBy"][0], "nginx");
    let z = libraries
        .iter()
        .find(|item| item["name"] == "libz.so.1")
        .expect("libz");
    assert_eq!(z["loaded"], "unknown", "unknown 不能变成 false");
    assert!(z["version"].is_null());
    let scan = &payload["data"]["scan"];
    assert_eq!(scan["count"], 2);
    assert_eq!(scan["digest"], "sha256:abc");
    assert_eq!(scan["procMapsStatus"], "partial");
    assert_eq!(scan["listingCap"], 256);

    let response = router
        .oneshot(
            Request::builder()
                .uri(format!("/api/hosts/{}/libraries", Uuid::new_v4()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn http_router_groups_and_filters_libraries_across_hosts() {
    let store = InMemoryTopologyStore::default();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let host_a = software_host(tenant, "a-01");
    let host_b = software_host(tenant, "b-01");
    CatalogStore::upsert_host(&store, &host_a).unwrap();
    CatalogStore::upsert_host(&store, &host_b).unwrap();
    let retired = software_host(tenant, "retired-01");
    let mut retired_host = retired.clone();
    retired_host.stale_at = Some(chrono::Utc::now());
    CatalogStore::upsert_host(&store, &retired_host).unwrap();
    for library in [
        library_instance(
            tenant,
            host_a.host_id,
            "libssl.so.3",
            "/lib/libssl.so.3",
            Some("libssl3t64"),
            Some("3.0.13"),
            atlas_domain::LibraryLoadState::Loaded,
        ),
        library_instance(
            tenant,
            host_b.host_id,
            "libssl.so.3",
            "/lib/libssl.so.3",
            Some("libssl3t64"),
            Some("3.0.14"),
            atlas_domain::LibraryLoadState::NotLoaded,
        ),
        library_instance(
            tenant,
            host_a.host_id,
            "libz.so.1",
            "/lib/libz.so.1",
            Some("zlib1g"),
            Some("1.3"),
            atlas_domain::LibraryLoadState::Unknown,
        ),
        // 退役主机上的库不能进跨主机视图。
        library_instance(
            tenant,
            retired_host.host_id,
            "libssl.so.3",
            "/lib/libssl.so.3",
            Some("libssl3t64"),
            Some("3.0.13"),
            atlas_domain::LibraryLoadState::Loaded,
        ),
    ] {
        SoftwareStore::upsert_library(&store, &library).unwrap();
    }

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store)));
    let get = |uri: &str| {
        let router = router.clone();
        let uri = uri.to_string();
        async move {
            let response = router
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            (response.status(), json_body(response).await)
        }
    };

    let (status, payload) = get("/api/libraries").await;
    assert_eq!(status, StatusCode::OK);
    let groups = payload["data"]["libraries"].as_array().unwrap();
    assert_eq!(groups.len(), 2);
    assert_eq!(payload["data"]["total"], 2);
    assert_eq!(groups[0]["key"], "libssl.so.3");
    assert_eq!(groups[0]["hostCount"], 2, "退役主机不算");
    assert_eq!(groups[0]["loadedHostCount"], 1);
    assert_eq!(groups[0]["packageName"], "libssl3t64");
    assert_eq!(groups[0]["categories"][0], "crypto");
    assert_eq!(groups[0]["versions"].as_array().unwrap().len(), 2);
    assert_eq!(groups[1]["key"], "libz.so.1");

    let (_, payload) = get("/api/libraries?q=ZLIB").await;
    let groups = payload["data"]["libraries"].as_array().unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0]["key"], "libz.so.1");

    let (_, payload) = get("/api/libraries?category=compression").await;
    assert_eq!(payload["data"]["libraries"].as_array().unwrap().len(), 1);

    let (_, payload) = get("/api/libraries?loaded=true").await;
    let groups = payload["data"]["libraries"].as_array().unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0]["key"], "libssl.so.3");
    assert_eq!(groups[0]["hostCount"], 1, "只算 loaded=true 的那台");

    let (_, payload) = get("/api/libraries?loaded=unknown").await;
    let groups = payload["data"]["libraries"].as_array().unwrap();
    assert_eq!(groups[0]["key"], "libz.so.1");

    let (status, _) = get("/api/libraries?loaded=maybe").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 分页在排序后：libssl(2) → libz(1)。
    let (_, payload) = get("/api/libraries?limit=1&offset=1").await;
    let groups = payload["data"]["libraries"].as_array().unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0]["key"], "libz.so.1");
    assert_eq!(payload["data"]["total"], 2);
}

#[tokio::test]
async fn http_router_library_hosts_and_deployments_share_the_same_facts() {
    let store = InMemoryTopologyStore::default();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let host = software_host(tenant, "web-01");
    CatalogStore::upsert_host(&store, &host).unwrap();
    SoftwareStore::upsert_library(
        &store,
        &library_instance(
            tenant,
            host.host_id,
            "libssl.so.3",
            "/usr/lib/libssl.so.3",
            Some("libssl3t64"),
            Some("3.0.13"),
            atlas_domain::LibraryLoadState::Loaded,
        ),
    )
    .unwrap();

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store)));
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/libraries/hosts?key=LIBSSL.SO.3")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    assert_eq!(payload["data"]["key"], "libssl.so.3");
    assert_eq!(payload["data"]["name"], "libssl.so.3");
    let hosts = payload["data"]["hosts"].as_array().unwrap();
    assert_eq!(hosts.len(), 1);
    assert_eq!(hosts[0]["hostName"], "web-01");
    assert_eq!(hosts[0]["loaded"], "true");
    assert_eq!(hosts[0]["version"], "3.0.13");

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/libraries/hosts?key=%20")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/api/libraries/deployments?host_id={}&loaded=true",
                    host.host_id
                ))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    let deployments = payload["data"]["deployments"].as_array().unwrap();
    assert_eq!(deployments.len(), 1);
    assert_eq!(deployments[0]["hostName"], "web-01");
    assert_eq!(deployments[0]["realPath"], "/usr/lib/libssl.so.3");
    assert_eq!(deployments[0]["packageName"], "libssl3t64");
    assert_eq!(deployments[0]["loadedBy"][0], "nginx");

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/libraries/deployments?host_id=not-a-uuid")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);

    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/libraries/deployments?loaded=bogus")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

fn dsnap_with_library_resources(host_name: &str, revision: i64, resources: Vec<Value>) -> Value {
    let mut content = dsnap_content(host_name);
    let report_text = content["body"].as_str().expect("body").to_string();
    let mut report: Value = serde_json::from_str(&report_text).expect("report");
    let snapshot_id = format!("snap-{host_name}-{revision}");
    report["revision"] = serde_json::json!(revision);
    report["snapshot_id"] = serde_json::json!(snapshot_id);
    report["snapshot"]["revision"] = serde_json::json!(revision);
    report["snapshot"]["snapshot_id"] = serde_json::json!(snapshot_id);
    let existing = report["snapshot"]["resources"].as_array_mut().unwrap();
    existing.extend(resources);
    content["body"] = serde_json::json!(report.to_string());
    content
}

#[tokio::test]
async fn dsnap_libraries_land_and_only_a_digest_summary_can_sweep_them() {
    let router = build_http_router(HttpAppState::new(TopologyMonolith::new_in_memory()));
    let detail = serde_json::json!({
        "resource_id": "machine-build-01:library:abc",
        "kind": "library",
        "attributes": {
            "library.name": "libssl.so.3",
            "library.path": "/usr/lib/x86_64-linux-gnu/libssl.so.3",
            "library.real_path": "/usr/lib/x86_64-linux-gnu/libssl.so.3.0.13",
            "library.category": "crypto",
            "library.arch": "x86_64",
            "library.size_bytes": "733184",
            "library.package_name": "libssl3t64",
            "library.version": "3.0.13-0ubuntu3.15",
            "library.version_source": "package",
            "library.loaded": "true",
            "library.loaded_process_count": "1",
            "library.loaded_by": "sshd"
        },
        "discovered_at": "2026-10-25T07:56:36.488195Z"
    });
    let summary = serde_json::json!({
        "resource_id": "machine-build-01:library:summary",
        "kind": "library",
        "attributes": {
            "library.kind": "summary",
            "library.name": "library-summary",
            "library.summary_kind": "digest",
            "library.count": "1",
            "library.digest": "sha256:abc",
            "library.truncated": "false",
            "library.listing_cap": "256",
            "library.ldconfig_status": "ok",
            "library.proc_maps_status": "ok",
            "library.package_index_status": "ok"
        },
        "discovered_at": "2026-10-25T07:56:36.488195Z"
    });

    let response = router
        .clone()
        .oneshot(ingest_request(
            INGEST_TENANT,
            dsnap_with_library_resources("build-01", 1, vec![detail, summary]),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let host_id = {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/hosts")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let payload = json_body(response).await;
        payload["data"]["hosts"][0]["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let get_libraries = || {
        let router = router.clone();
        let host_id = host_id.clone();
        async move {
            let response = router
                .oneshot(
                    Request::builder()
                        .uri(format!("/api/hosts/{host_id}/libraries"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            json_body(response).await
        }
    };

    let payload = get_libraries().await;
    let libraries = payload["data"]["libraries"].as_array().unwrap();
    assert_eq!(libraries.len(), 1);
    assert_eq!(libraries[0]["name"], "libssl.so.3");
    assert_eq!(libraries[0]["loaded"], "true");
    assert_eq!(libraries[0]["loadedBy"][0], "sshd");
    assert_eq!(payload["data"]["scan"]["count"], 1);
    assert_eq!(payload["data"]["scan"]["digest"], "sha256:abc");

    // 下一帧没有 library 资源（旧 agentd / 探针不可用）：不能清扫。
    let response = router
        .clone()
        .oneshot(ingest_request(
            INGEST_TENANT,
            dsnap_with_library_resources("build-01", 2, Vec::new()),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = get_libraries().await;
    assert_eq!(
        payload["data"]["libraries"].as_array().unwrap().len(),
        1,
        "摘要缺席不能触发清扫"
    );

    // 摘要明确报 count=0（items 空）：清扫。
    let empty_summary = serde_json::json!({
        "resource_id": "machine-build-01:library:summary",
        "kind": "library",
        "attributes": {
            "library.kind": "summary",
            "library.name": "library-summary",
            "library.summary_kind": "digest",
            "library.count": "0",
            "library.digest": "sha256:empty",
            "library.truncated": "false",
            "library.listing_cap": "256",
            "library.ldconfig_status": "ok",
            "library.proc_maps_status": "ok",
            "library.package_index_status": "ok"
        },
        "discovered_at": "2026-10-25T07:56:36.488195Z"
    });
    let response = router
        .clone()
        .oneshot(ingest_request(
            INGEST_TENANT,
            dsnap_with_library_resources("build-01", 3, vec![empty_summary]),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = get_libraries().await;
    assert!(
        payload["data"]["libraries"].as_array().unwrap().is_empty(),
        "明确报空要清扫"
    );
    assert_eq!(payload["data"]["scan"]["count"], 0);
    assert_eq!(payload["data"]["scan"]["digest"], "sha256:empty");
}

#[tokio::test]
async fn http_router_library_api_works_on_the_postgres_mock_backend() {
    use atlas_storage::{MemoryPostgresExecutor, PostgresTopologyStore};

    let store = PostgresTopologyStore::new(MemoryPostgresExecutor::default());
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let host = software_host(tenant, "pg-mock-01");
    CatalogStore::upsert_host(&store, &host).unwrap();
    SoftwareStore::upsert_library(
        &store,
        &library_instance(
            tenant,
            host.host_id,
            "libssl.so.3",
            "/usr/lib/x86_64-linux-gnu/libssl.so.3",
            Some("libssl3t64"),
            Some("3.0.13-0ubuntu3.15"),
            atlas_domain::LibraryLoadState::Loaded,
        ),
    )
    .unwrap();
    SoftwareStore::upsert_library_scan(&store, &library_scan(tenant, host.host_id, 1)).unwrap();

    let router = build_http_router(HttpAppState::new(TopologyMonolith::PostgresMock(store)));
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/hosts/{}/libraries", host.host_id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    assert_eq!(payload["data"]["hostName"], "pg-mock-01");
    assert_eq!(payload["data"]["libraries"].as_array().unwrap().len(), 1);
    assert_eq!(payload["data"]["scan"]["count"], 1);

    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/libraries")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    assert_eq!(payload["data"]["libraries"][0]["key"], "libssl.so.3");
}

#[tokio::test]
async fn http_router_openapi_documents_library_endpoints_and_schemas() {
    let router = build_http_router(HttpAppState::new(TopologyMonolith::new_in_memory()));
    let (status, spec) = get_json(&router, "/api/openapi.json").await;
    assert_eq!(status, StatusCode::OK);
    for path in [
        "/api/hosts/{id}/libraries",
        "/api/libraries",
        "/api/libraries/hosts",
        "/api/libraries/deployments",
    ] {
        assert!(
            spec["paths"].get(path).is_some(),
            "OpenAPI 缺少共享库接口 {path}"
        );
    }
    let schemas = &spec["components"]["schemas"];
    let instance = &schemas["LibraryInstanceHttpItem"]["properties"];
    for field in [
        "libraryId",
        "name",
        "path",
        "realPath",
        "category",
        "packageName",
        "version",
        "versionSource",
        "loaded",
        "loadedProcessCount",
        "loadedBy",
    ] {
        assert!(
            instance.get(field).is_some(),
            "LibraryInstanceHttpItem 缺 {field}: {instance}"
        );
    }
    let scan = &schemas["LibraryScanHttpItem"]["properties"];
    for field in [
        "count",
        "digest",
        "truncated",
        "listingCap",
        "ldconfigStatus",
        "procMapsStatus",
        "packageIndexStatus",
    ] {
        assert!(scan.get(field).is_some(), "LibraryScanHttpItem 缺 {field}");
    }
}

#[tokio::test]
async fn http_router_paginates_host_libraries_and_returns_null_scan_when_never_collected() {
    let store = InMemoryTopologyStore::default();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let host = software_host(tenant, "host-a");
    CatalogStore::upsert_host(&store, &host).unwrap();
    for (name, path) in [
        ("libssl.so.3", "/lib/libssl.so.3"),
        ("libz.so.1", "/lib/libz.so.1"),
    ] {
        SoftwareStore::upsert_library(
            &store,
            &library_instance(
                tenant,
                host.host_id,
                name,
                path,
                None,
                None,
                atlas_domain::LibraryLoadState::Unknown,
            ),
        )
        .unwrap();
    }

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store)));
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/api/hosts/{}/libraries?limit=1&offset=1",
                    host.host_id
                ))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let payload = json_body(response).await;
    let libraries = payload["data"]["libraries"].as_array().unwrap();
    assert_eq!(libraries.len(), 1);
    assert_eq!(libraries[0]["name"], "libz.so.1", "按 name 排序后 offset=1");
    assert_eq!(payload["data"]["limit"], 1);
    assert_eq!(payload["data"]["offset"], 1);
    assert!(
        payload["data"]["scan"].is_null(),
        "没采过共享库时摘要必须是 null，不能伪造一条空摘要"
    );

    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/hosts/not-a-uuid/libraries")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn http_router_library_deployments_support_q_category_pagination() {
    let store = InMemoryTopologyStore::default();
    let tenant = atlas_domain::TenantId(Uuid::new_v4());
    let host = software_host(tenant, "host-a");
    CatalogStore::upsert_host(&store, &host).unwrap();
    let mut ssl = library_instance(
        tenant,
        host.host_id,
        "libssl.so.3",
        "/lib/libssl.so.3",
        Some("libssl3t64"),
        Some("3.0.13"),
        atlas_domain::LibraryLoadState::Loaded,
    );
    ssl.real_path = "/usr/lib/libssl.so.3.0.13".to_string();
    let mut z = library_instance(
        tenant,
        host.host_id,
        "libz.so.1",
        "/lib/libz.so.1",
        Some("zlib1g"),
        Some("1.3"),
        atlas_domain::LibraryLoadState::Unknown,
    );
    z.category = "compression".to_string();
    SoftwareStore::upsert_library(&store, &ssl).unwrap();
    SoftwareStore::upsert_library(&store, &z).unwrap();

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store)));
    let get = |uri: &str| {
        let router = router.clone();
        let uri = uri.to_string();
        async move {
            let response = router
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            (response.status(), json_body(response).await)
        }
    };

    let (status, payload) = get("/api/libraries/deployments?q=libssl").await;
    assert_eq!(status, StatusCode::OK);
    let rows = payload["data"]["deployments"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["name"], "libssl.so.3");
    assert_eq!(rows[0]["realPath"], "/usr/lib/libssl.so.3.0.13");

    let (_, payload) = get("/api/libraries/deployments?category=COMPRESSION").await;
    let rows = payload["data"]["deployments"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["name"], "libz.so.1");

    let (_, payload) = get("/api/libraries/deployments?q=1.3").await;
    let rows = payload["data"]["deployments"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "版本也参与子串过滤");

    let (_, payload) = get("/api/libraries/deployments?limit=1&offset=1").await;
    let rows = payload["data"]["deployments"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["name"], "libz.so.1");
    assert_eq!(payload["data"]["total"], 2);
}

#[tokio::test]
async fn http_router_library_lists_are_tenant_isolated_in_cells() {
    let tenant_a = Uuid::new_v4();
    let tenant_b = Uuid::new_v4();
    let (cust_a, app_a, tenant_a, host_a) = memory_cell("c-a", tenant_a, "host-a");
    let (cust_b, app_b, tenant_b, host_b) = memory_cell("c-b", tenant_b, "host-b");
    for (app, tenant, host_id, name) in [
        (&app_a, tenant_a, host_a, "libssl.so.3"),
        (&app_b, tenant_b, host_b, "libssl.so.3"),
    ] {
        SoftwareStore::upsert_library(
            app.store().unwrap(),
            &library_instance(
                tenant,
                host_id,
                name,
                "/lib/libssl.so.3",
                Some("libssl3t64"),
                Some("3.0.13"),
                atlas_domain::LibraryLoadState::Loaded,
            ),
        )
        .unwrap();
    }

    let router = build_http_router(cells_state(vec![
        (cust_a, app_a, tenant_a, host_a),
        (cust_b, app_b, tenant_b, host_b),
    ]));
    let (status, payload) = get_json(&router, "/api/libraries?tenant=c-a").await;
    assert_eq!(status, StatusCode::OK);
    let groups = payload["data"]["libraries"].as_array().unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0]["hostCount"], 1);

    let (status, payload) = get_json(
        &router,
        &format!("/api/hosts/{}/libraries?tenant=c-a", host_b),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "跨客户取主机共享库必须是 404，不能泄露存在性"
    );
    assert_eq!(payload["status"], "error");
    assert_eq!(payload["code"], "404");
}

#[tokio::test]
async fn v2_query_validation_rejects_unknown_or_unsupported_parameters_as_json_400() {
    let tenant = Uuid::new_v4();
    let store = atlas_storage::InMemoryTopologyStore::default();
    let service = atlas_api::TopologyIngestService::new(store.clone());
    service
        .submit_and_materialize(first_tier_envelope(
            tenant,
            serde_json::json!({
                "network_interfaces": [{
                    "external_ref": "eni-1",
                    "name": "eni-1",
                    "cloud_account": "tencent:1300000000"
                }]
            }),
        ))
        .expect("ingest");

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store)));
    let get = |uri: String| {
        let router = router.clone();
        async move {
            let response = router
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            (status, body)
        }
    };

    for (uri, label) in [
        ("/api/v2/network-interfaces".to_string(), "missing tenant"),
        (
            "/api/v2/network-interfaces?tenant=not-a-uuid".to_string(),
            "non-uuid tenant",
        ),
        (
            format!("/api/v2/network-interfaces?tenant={tenant}&unknown_param=1"),
            "unknown query field",
        ),
        (
            format!("/api/v2/network-interfaces?tenant={tenant}&limit=0"),
            "limit below range",
        ),
        (
            format!("/api/v2/network-interfaces?tenant={tenant}&limit=1000"),
            "limit above range",
        ),
        (
            format!("/api/v2/network-interfaces?tenant={tenant}&cursor=not-a-uuid"),
            "bad cursor",
        ),
        (
            format!("/api/v2/network-interfaces?tenant={tenant}&include_history=true"),
            "include_history on unsupported kind",
        ),
        (
            format!("/api/v2/cloud-networks?tenant={tenant}&include_history=true"),
            "include_history on list endpoint",
        ),
        (
            format!("/api/v2/public-addresses?tenant={tenant}&address_kind=%20eip"),
            "address_kind with whitespace",
        ),
        (
            format!("/api/v2/vpc-peerings?tenant={tenant}&address_kind=eip"),
            "address_kind on vpc-peerings",
        ),
        (
            format!("/api/v2/nat-gateways?tenant={tenant}&network_domain_id={tenant}"),
            "network_domain_id on nat-gateways",
        ),
        (
            format!("/api/v2/cloud-networks?tenant={tenant}&region=ap-guangzhou"),
            "region on global cloud-networks",
        ),
        (
            format!("/api/v2/network-interfaces/not-a-uuid?tenant={tenant}"),
            "bad detail id",
        ),
        (
            format!(
                "/api/v2/network-interfaces/{}?tenant={tenant}&limit=1",
                Uuid::new_v4()
            ),
            "list-only param on detail",
        ),
        (
            format!(
                "/api/v2/vpc-peerings/{}?tenant={tenant}&include_history=true",
                Uuid::new_v4()
            ),
            "include_history on detail unsupported kind",
        ),
        (
            format!(
                "/api/v2/topology/network-domain/{}?tenant={tenant}&cloud_account=tencent%3A1300000000",
                Uuid::new_v4()
            ),
            "cloud_account on network-domain topology",
        ),
        (
            format!(
                "/api/v2/topology/network-domain/{}?tenant={tenant}&region=ap-guangzhou",
                Uuid::new_v4()
            ),
            "region on network-domain topology",
        ),
        (
            format!("/api/v2/topology/cloud-network?tenant={tenant}&unknown=1"),
            "unknown topology query field",
        ),
    ] {
        let (status, body) = get(uri.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{label}: {uri} -> {body}");
        assert_eq!(body["status"], "error", "{label}: {body}");
        assert!(
            body["message"]
                .as_str()
                .is_some_and(|message| !message.is_empty()),
            "{label}: {body}"
        );
    }
}

#[tokio::test]
async fn v2_include_deleted_lists_retired_resources() {
    let tenant = Uuid::new_v4();
    let account = "tencent:1300000000";
    let store = atlas_storage::InMemoryTopologyStore::default();
    let service = atlas_api::TopologyIngestService::new(store.clone());
    service
        .submit_and_materialize(first_tier_envelope(
            tenant,
            serde_json::json!({
                "network_interfaces": [
                    {"external_ref": "eni-1", "name": "eni-1", "cloud_account": account},
                    {"external_ref": "eni-2", "name": "eni-2", "cloud_account": account}
                ]
            }),
        ))
        .expect("ingest");
    let docs = atlas_storage::CloudNetworkStore::list_cloud_documents(
        service.store(),
        atlas_storage::CloudTable::NetworkInterface,
        atlas_domain::TenantId(tenant),
    )
    .expect("list docs");
    for text in docs {
        let mut doc: atlas_domain::NetworkInterface = serde_json::from_str(&text).unwrap();
        if doc.external_ref == "eni-2" {
            doc.stale_at = Some(chrono::Utc::now());
            let data = serde_json::to_string(&doc).unwrap();
            atlas_storage::CloudNetworkStore::upsert_cloud_document(
                service.store(),
                atlas_storage::CloudTable::NetworkInterface,
                doc.network_interface_id,
                atlas_domain::TenantId(tenant),
                &data,
                doc.created_at,
                doc.updated_at,
            )
            .expect("mark deleted");
        }
    }

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store)));
    let get = |uri: String| {
        let router = router.clone();
        async move {
            let response = router
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            (status, serde_json::from_slice::<Value>(&bytes).unwrap())
        }
    };

    let (status, default_list) = get(format!("/api/v2/network-interfaces?tenant={tenant}")).await;
    assert_eq!(status, StatusCode::OK, "{default_list}");
    assert_eq!(
        default_list["data"]["items"].as_array().unwrap().len(),
        1,
        "{default_list}"
    );

    let (status, with_deleted) = get(format!(
        "/api/v2/network-interfaces?tenant={tenant}&include_deleted=true"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{with_deleted}");
    let items = with_deleted["data"]["items"].as_array().unwrap();
    assert_eq!(items.len(), 2, "{with_deleted}");
    let deleted = items
        .iter()
        .find(|item| item["src_resource_id"] == "eni-2")
        .expect("deleted item");
    assert_eq!(deleted["deleted"], true);
}

#[tokio::test]
async fn v2_include_history_exposes_closed_relations_with_valid_to() {
    let tenant = Uuid::new_v4();
    let account = "tencent:1300000000";
    let store = atlas_storage::InMemoryTopologyStore::default();
    let service = atlas_api::TopologyIngestService::new(store.clone());
    service
        .submit_and_materialize(first_tier_envelope(
            tenant,
            serde_json::json!({
                "cloud_networks": [{
                    "external_ref": "ccn-1",
                    "name": "ccn-1",
                    "cloud_account": account
                }],
                "cloud_network_attachments": [{
                    "cloud_network_external_ref": "ccn-1",
                    "instance_type": "vpc",
                    "instance_external_ref": "vpc-1",
                    "cloud_account": account
                }]
            }),
        ))
        .expect("ingest");
    let attachments = atlas_storage::CloudNetworkStore::list_cloud_documents(
        service.store(),
        atlas_storage::CloudTable::CloudNetworkAttachment,
        atlas_domain::TenantId(tenant),
    )
    .expect("list attachments");
    assert_eq!(attachments.len(), 1);
    let mut attachment: atlas_domain::CloudNetworkAttachment =
        serde_json::from_str(&attachments[0]).unwrap();
    attachment.validity.valid_to = Some(chrono::Utc::now());
    let data = serde_json::to_string(&attachment).unwrap();
    atlas_storage::CloudNetworkStore::upsert_cloud_document(
        service.store(),
        atlas_storage::CloudTable::CloudNetworkAttachment,
        attachment.attachment_id,
        atlas_domain::TenantId(tenant),
        &data,
        attachment.created_at,
        attachment.updated_at,
    )
    .expect("close attachment");

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store)));
    let get = |uri: String| {
        let router = router.clone();
        async move {
            let response = router
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            (status, serde_json::from_slice::<Value>(&bytes).unwrap())
        }
    };

    let (status, current) = get(format!(
        "/api/v2/cloud-networks?tenant={tenant}&include_deleted=true"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{current}");
    let network_id = current["data"]["items"][0]["resource_id"].as_str().unwrap();
    let (status, current_detail) = get(format!(
        "/api/v2/cloud-networks/{network_id}?tenant={tenant}"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{current_detail}");
    assert_eq!(
        current_detail["data"]["attachments"]
            .as_array()
            .unwrap()
            .len(),
        0
    );

    let (status, history) = get(format!(
        "/api/v2/cloud-networks/{network_id}?tenant={tenant}&include_history=true"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{history}");
    let attachments = history["data"]["attachments"].as_array().unwrap();
    assert_eq!(attachments.len(), 1, "{history}");
    assert!(attachments[0]["valid_to"].is_string(), "{history}");
}

#[tokio::test]
async fn v2_relation_arrays_preserve_missing_vs_empty_and_issue_7_aliases() {
    let tenant = Uuid::new_v4();
    let account = "tencent:1300000000";
    let store = atlas_storage::InMemoryTopologyStore::default();
    let service = atlas_api::TopologyIngestService::new(store.clone());
    service
        .submit_and_materialize(first_tier_envelope(
            tenant,
            serde_json::json!({
                "network_interfaces": [
                    {
                        "external_ref": "eni-missing",
                        "name": "eni-missing",
                        "cloud_account": account,
                        "created_time": "2026-10-01T10:00:00Z"
                    },
                    {
                        "external_ref": "eni-empty",
                        "name": "eni-empty",
                        "cloud_account": account,
                        "private_ips": [],
                        "ipv6_addresses": [],
                        "security_group_ids": []
                    }
                ]
            }),
        ))
        .expect("ingest");

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store)));
    let get = |uri: String| {
        let router = router.clone();
        async move {
            let response = router
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            (status, serde_json::from_slice::<Value>(&bytes).unwrap())
        }
    };
    let (status, body) = get(format!("/api/v2/network-interfaces?tenant={tenant}")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let items = body["data"]["items"].as_array().unwrap();
    let missing = items
        .iter()
        .find(|item| item["src_resource_id"] == "eni-missing")
        .expect("eni-missing");
    let empty = items
        .iter()
        .find(|item| item["src_resource_id"] == "eni-empty")
        .expect("eni-empty");
    for field in [
        "private_ips",
        "ipv6_addresses",
        "security_group_external_refs",
    ] {
        assert!(
            missing.get(field).is_none(),
            "列表摘要不应携带 {field}: {missing}"
        );
    }

    assert_eq!(missing["source_id"], missing["resource_id"]);
    assert_eq!(missing["source_asset_id"], "eni-missing");
    assert_eq!(missing["asset_code"], "eni-missing");
    assert_eq!(missing["asset_name"], "eni-missing");
    assert_eq!(missing["asset_type"], "ENI");
    assert_eq!(missing["cloud_vendor"], "TENCENT_CLOUD");
    assert_eq!(missing["cloud_account_id"], "1300000000");
    assert!(missing["cloud_create_time"].is_string());
    assert!(missing["cloud_update_time"].is_string());

    let missing_id = missing["resource_id"].as_str().unwrap();
    let empty_id = empty["resource_id"].as_str().unwrap();
    let (status, missing_detail) = get(format!(
        "/api/v2/network-interfaces/{missing_id}?tenant={tenant}"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{missing_detail}");
    let (status, empty_detail) = get(format!(
        "/api/v2/network-interfaces/{empty_id}?tenant={tenant}"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{empty_detail}");
    let missing = &missing_detail["data"];
    let empty = &empty_detail["data"];
    for field in [
        "private_ips",
        "ipv6_addresses",
        "security_group_external_refs",
    ] {
        assert!(missing[field].is_null(), "{field}: {missing}");
        assert_eq!(empty[field], serde_json::json!([]), "{field}: {empty}");
    }
}

#[tokio::test]
async fn v2_detail_include_history_covers_security_group_acl_and_public_address() {
    let tenant = Uuid::new_v4();
    let account = "tencent:1300000000";
    let store = atlas_storage::InMemoryTopologyStore::default();
    let service = atlas_api::TopologyIngestService::new(store.clone());
    service
        .submit_and_materialize(first_tier_envelope(
            tenant,
            serde_json::json!({
                "network_domains": [{
                    "external_ref": "vpc-1",
                    "name": "vpc-1",
                    "cidr": "10.0.0.0/16",
                    "cloud_account": account
                }],
                "network_segments": [{
                    "segment_name": "subnet-1",
                    "cidr": "10.0.1.0/24",
                    "external_ref": "subnet-1",
                    "parent_external_ref": "vpc-1",
                    "cloud_account": account
                }],
                "network_interfaces": [{
                    "external_ref": "eni-1",
                    "name": "eni-1",
                    "cloud_account": account,
                    "vpc_external_ref": "vpc-1",
                    "subnet_external_ref": "subnet-1",
                    "private_ips": [{
                        "address": "10.0.1.10",
                        "is_primary": true,
                        "public_ip_address": "203.0.113.10"
                    }],
                    "security_group_external_refs": ["sg-1"]
                }],
                "security_groups": [{
                    "external_ref": "sg-1",
                    "name": "sg-1",
                    "cloud_account": account,
                    "region": "ap-guangzhou"
                }],
                "network_acls": [{
                    "external_ref": "acl-1",
                    "name": "acl-1",
                    "cloud_account": account,
                    "vpc_external_ref": "vpc-1",
                    "reported_subnet_external_refs": ["subnet-1"]
                }]
            }),
        ))
        .expect("ingest");

    let now = chrono::Utc::now();
    for table in [
        atlas_domain::ResourceType::SecurityGroup,
        atlas_domain::ResourceType::NetworkAcl,
        atlas_domain::ResourceType::PublicAddress,
    ] {
        let cloud_table = match table {
            atlas_domain::ResourceType::SecurityGroup => {
                atlas_storage::CloudTable::SecurityGroupBinding
            }
            atlas_domain::ResourceType::NetworkAcl => {
                atlas_storage::CloudTable::NetworkAclAssociation
            }
            atlas_domain::ResourceType::PublicAddress => {
                atlas_storage::CloudTable::PublicAddressBinding
            }
            _ => unreachable!(),
        };
        let docs = atlas_storage::CloudNetworkStore::list_cloud_documents(
            service.store(),
            cloud_table,
            atlas_domain::TenantId(tenant),
        )
        .expect("list relation docs");
        assert!(!docs.is_empty(), "{table:?} relation docs");
        for text in docs {
            let mut doc: Value = serde_json::from_str(&text).unwrap();
            if doc["validity"]["valid_to"].is_null() {
                doc["validity"]["valid_to"] = serde_json::json!(now.to_rfc3339());
                let id = Uuid::parse_str(doc[cloud_table.id_column()].as_str().unwrap()).unwrap();
                atlas_storage::CloudNetworkStore::upsert_cloud_document(
                    service.store(),
                    cloud_table,
                    id,
                    atlas_domain::TenantId(tenant),
                    &doc.to_string(),
                    now,
                    now,
                )
                .expect("close relation");
            }
        }
    }

    let router = build_http_router(HttpAppState::new(TopologyMonolith::Memory(store)));
    let get = |uri: String| {
        let router = router.clone();
        async move {
            let response = router
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            (status, serde_json::from_slice::<Value>(&bytes).unwrap())
        }
    };

    let (status, sgs) = get(format!("/api/v2/security-groups?tenant={tenant}")).await;
    assert_eq!(status, StatusCode::OK, "{sgs}");
    let sg_id = sgs["data"]["items"][0]["resource_id"].as_str().unwrap();
    let (status, sg_default) =
        get(format!("/api/v2/security-groups/{sg_id}?tenant={tenant}")).await;
    assert_eq!(status, StatusCode::OK, "{sg_default}");
    assert!(
        sg_default["data"]["bindings"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let (status, sg_history) = get(format!(
        "/api/v2/security-groups/{sg_id}?tenant={tenant}&include_history=true"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{sg_history}");
    let bindings = sg_history["data"]["bindings"].as_array().unwrap();
    assert_eq!(bindings.len(), 1, "{sg_history}");
    assert!(bindings[0]["valid_to"].is_string(), "{sg_history}");

    let (status, acls) = get(format!("/api/v2/network-acls?tenant={tenant}")).await;
    assert_eq!(status, StatusCode::OK, "{acls}");
    let acl_id = acls["data"]["items"][0]["resource_id"].as_str().unwrap();
    let (status, acl_default) = get(format!("/api/v2/network-acls/{acl_id}?tenant={tenant}")).await;
    assert_eq!(status, StatusCode::OK, "{acl_default}");
    assert!(
        acl_default["data"]["associations"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let (status, acl_history) = get(format!(
        "/api/v2/network-acls/{acl_id}?tenant={tenant}&include_history=true"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{acl_history}");
    let associations = acl_history["data"]["associations"].as_array().unwrap();
    assert_eq!(associations.len(), 1, "{acl_history}");
    assert!(associations[0]["valid_to"].is_string(), "{acl_history}");

    let (status, addresses) = get(format!(
        "/api/v2/public-addresses?tenant={tenant}&address_kind=eni_public_ip"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{addresses}");
    let address_id = addresses["data"]["items"][0]["resource_id"]
        .as_str()
        .unwrap();
    let (status, addr_default) = get(format!(
        "/api/v2/public-addresses/{address_id}?tenant={tenant}"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{addr_default}");
    assert!(addr_default["data"]["binding"].is_null(), "{addr_default}");
    let (status, addr_history) = get(format!(
        "/api/v2/public-addresses/{address_id}?tenant={tenant}&include_history=true"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{addr_history}");
    assert!(
        addr_history["data"]["binding"].is_object(),
        "{addr_history}"
    );
    assert!(
        addr_history["data"]["binding"]["valid_to"].is_string(),
        "{addr_history}"
    );
}
