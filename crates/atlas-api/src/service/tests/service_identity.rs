//! 端点服务的身份归一：容器里的可执行名（`python3.10` / `java`）不是业务服务名，
//! 优先按容器绑定的软件包名、其次按镜像仓库名归一，并合并在同一容器里的监听进程。

use atlas_domain::{IngestEnvelope, IngestMode, RuntimeObjectType, SourceKind, TenantId};
use atlas_storage::{CatalogStore, Page, RuntimeStore, SoftwareStore};
use chrono::{DateTime, Duration, Utc};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::TopologyIngestService;

fn envelope_at(
    tenant_id: TenantId,
    ingest_id: &str,
    received_at: DateTime<Utc>,
    payload: Value,
) -> IngestEnvelope {
    IngestEnvelope {
        ingest_id: ingest_id.to_string(),
        source_kind: SourceKind::EdgeDiscovery,
        source_name: "wist:agent-s".to_string(),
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

fn host_row(name: &str) -> Value {
    json!({
        "host_name": name,
        "machine_id": format!("hostname:{name}"),
        "external_ref": format!("hostname:{name}")
    })
}

fn software_row(container_id: &str, package: &str) -> Value {
    json!({
        "anchor_kind": "container",
        "anchor_value": container_id,
        "package_name": package,
        "version": "3.3-p1",
        "source": "image_tag",
        "roles": ["exposed_service", "middleware"],
        "reasons": ["listener", "governance_class"],
        "listeners": [
            {"protocol": "tcp", "address": "::", "port": 5432},
            {"protocol": "tcp", "address": "::", "port": 8008}
        ]
    })
}

fn spilo_payload() -> Value {
    json!({
        "hosts": [host_row("node-spilo")],
        "processes": [
            {"pid": 5001, "executable": "/usr/bin/python3.10", "host_ref": "node-spilo"},
            {"pid": 5002, "executable": "/usr/bin/postgres", "host_ref": "node-spilo"}
        ],
        "containers": [{
            "id": "spilo-container-1",
            "name": "postgres",
            "runtime": "docker",
            "image": "dysec.example/zalando/spilo-16:3.3-p1",
            "host_ref": "node-spilo"
        }],
        "service_endpoints": [
            {
                "protocol": "tcp", "address": "::", "port": 8008,
                "pid": 5001, "host_ref": "node-spilo",
                "process_executable": "/usr/bin/python3.10",
                "container_id": "spilo-container-1"
            },
            {
                "protocol": "tcp", "address": "::", "port": 5432,
                "pid": 5002, "host_ref": "node-spilo",
                "process_executable": "/usr/bin/postgres",
                "container_id": "spilo-container-1"
            }
        ],
        "software": [software_row("spilo-container-1", "spilo-16")]
    })
}

#[test]
fn container_software_package_names_and_merges_processes_in_one_container() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    service
        .submit_and_materialize(envelope_at(
            tenant_id,
            "ing-spilo",
            Utc::now(),
            spilo_payload(),
        ))
        .unwrap();

    let store = service.store();
    let services = CatalogStore::list_services(store, tenant_id, Page::default()).unwrap();
    assert_eq!(services.len(), 1, "{services:?}");
    let spilo = &services[0];
    assert_eq!(spilo.name, "spilo-16");
    assert_eq!(spilo.external_ref.as_deref(), Some("pkg:spilo-16"));
    assert_eq!(spilo.service_type, atlas_domain::ServiceType::Data);
    assert_eq!(spilo.provider.as_deref(), Some("wist:software"));

    // 同一容器里的两个监听进程归到同一个服务、同一个实例，两条进程绑定都活着。
    let instances =
        RuntimeStore::list_service_instances(store, spilo.service_id, Page::default()).unwrap();
    assert_eq!(instances.len(), 1, "{instances:?}");
    let instance = &instances[0];
    let endpoints =
        RuntimeStore::list_instance_endpoints(store, instance.instance_id, Page::default())
            .unwrap();
    let mut ports: Vec<i32> = endpoints.iter().map(|endpoint| endpoint.port).collect();
    ports.sort();
    assert_eq!(ports, vec![5432, 8008]);

    let bindings = RuntimeStore::list_runtime_bindings_for_instance(
        store,
        instance.instance_id,
        Page::default(),
    )
    .unwrap();
    let live_processes = bindings
        .iter()
        .filter(|binding| binding.object_type == RuntimeObjectType::Process)
        .filter(|binding| binding.validity.valid_to.is_none())
        .count();
    assert_eq!(
        live_processes, 2,
        "两个进程的绑定不能互相收尾: {bindings:?}"
    );
    let live_containers = bindings
        .iter()
        .filter(|binding| binding.object_type == RuntimeObjectType::Container)
        .filter(|binding| binding.validity.valid_to.is_none())
        .count();
    assert_eq!(live_containers, 1);

    let hosts = CatalogStore::list_hosts(store, tenant_id, Page::default()).unwrap();
    let live_instances = RuntimeStore::list_instance_ids_for_host(store, hosts[0].host_id).unwrap();
    assert_eq!(live_instances, vec![instance.instance_id]);

    // 软件包也按本帧一起落地了。
    let software =
        SoftwareStore::list_instances_for_host(store, hosts[0].host_id, Page::default()).unwrap();
    assert_eq!(software.len(), 1);
    assert_eq!(
        software[0].claimed_package_name.as_deref(),
        Some("spilo-16")
    );
}

#[test]
fn container_image_repo_names_the_service_without_software_evidence() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());

    service
        .submit_and_materialize(envelope_at(
            tenant_id,
            "ing-image",
            Utc::now(),
            json!({
                "hosts": [host_row("node-img")],
                "processes": [
                    {"pid": 6001, "executable": "/usr/bin/java", "host_ref": "node-img"}
                ],
                "containers": [{
                    "id": "img-container-1",
                    "name": "app",
                    "runtime": "containerd",
                    "image": "registry.example:5000/team/order-api:1.2.3@sha256:abc",
                    "host_ref": "node-img"
                }],
                "service_endpoints": [{
                    "protocol": "tcp", "address": "0.0.0.0", "port": 8080,
                    "pid": 6001, "host_ref": "node-img",
                    "process_executable": "/usr/bin/java",
                    "container_id": "img-container-1"
                }]
            }),
        ))
        .unwrap();

    let store = service.store();
    let services = CatalogStore::list_services(store, tenant_id, Page::default()).unwrap();
    assert_eq!(services.len(), 1, "{services:?}");
    assert_eq!(services[0].name, "order-api");
    assert_eq!(services[0].external_ref.as_deref(), Some("image:order-api"));
    assert_eq!(services[0].provider.as_deref(), Some("wist:container"));
}

#[test]
fn software_from_an_earlier_frame_is_used_by_later_endpoints() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let base = Utc::now() - Duration::seconds(5);

    // 第一帧：只上报软件清单 + 主机。
    service
        .submit_and_materialize(envelope_at(
            tenant_id,
            "ing-sw-1",
            base,
            json!({
                "hosts": [host_row("node-late")],
                "software": [software_row("late-container", "patroni")]
            }),
        ))
        .unwrap();

    // 第二帧：容器/进程/端点到了，但软件字段缺席（沿用上一帧落库的软件）。
    service
        .submit_and_materialize(envelope_at(
            tenant_id,
            "ing-sw-2",
            base + Duration::seconds(1),
            json!({
                "hosts": [host_row("node-late")],
                "processes": [
                    {"pid": 7001, "executable": "/usr/bin/python3.10", "host_ref": "node-late"}
                ],
                "containers": [{
                    "id": "late-container",
                    "name": "postgres",
                    "runtime": "docker",
                    "image": "registry.example/zalando/spilo-16:3.3-p1",
                    "host_ref": "node-late"
                }],
                "service_endpoints": [{
                    "protocol": "tcp", "address": "::", "port": 8008,
                    "pid": 7001, "host_ref": "node-late",
                    "process_executable": "/usr/bin/python3.10",
                    "container_id": "late-container"
                }]
            }),
        ))
        .unwrap();

    let store = service.store();
    let services = CatalogStore::list_services(store, tenant_id, Page::default()).unwrap();
    assert_eq!(services.len(), 1, "{services:?}");
    assert_eq!(services[0].name, "patroni");
    assert_eq!(services[0].external_ref.as_deref(), Some("pkg:patroni"));
}

#[test]
fn identity_change_closes_old_discovered_bindings_and_endpoints() {
    let service = TopologyIngestService::new_in_memory();
    let tenant_id = TenantId(Uuid::new_v4());
    let base = Utc::now() - Duration::seconds(10);

    // 旧数据：容器还没有镜像 / 软件线索，只能按可执行名建成 proc:python3.10。
    service
        .submit_and_materialize(envelope_at(
            tenant_id,
            "ing-old",
            base,
            json!({
                "hosts": [host_row("node-mig")],
                "processes": [
                    {"pid": 8001, "executable": "/usr/bin/python3.10", "host_ref": "node-mig"}
                ],
                "containers": [{
                    "id": "mig-container",
                    "name": "postgres",
                    "runtime": "docker",
                    "host_ref": "node-mig"
                }],
                "service_endpoints": [{
                    "protocol": "tcp", "address": "::", "port": 8008,
                    "pid": 8001, "host_ref": "node-mig",
                    "process_executable": "/usr/bin/python3.10",
                    "container_id": "mig-container"
                }]
            }),
        ))
        .unwrap();

    let store = service.store();
    let old_services = CatalogStore::list_services(store, tenant_id, Page::default()).unwrap();
    assert_eq!(old_services.len(), 1);
    assert_eq!(
        old_services[0].external_ref.as_deref(),
        Some("proc:python3.10")
    );
    let old_instances =
        RuntimeStore::list_service_instances(store, old_services[0].service_id, Page::default())
            .unwrap();
    let old_instance_id = old_instances[0].instance_id;

    // 新帧：同一个容器 / 进程，现在能按软件包归一。
    service
        .submit_and_materialize(envelope_at(
            tenant_id,
            "ing-new",
            base + Duration::seconds(1),
            json!({
                "hosts": [host_row("node-mig")],
                "processes": [
                    {"pid": 8001, "executable": "/usr/bin/python3.10", "host_ref": "node-mig"}
                ],
                "containers": [{
                    "id": "mig-container",
                    "name": "postgres",
                    "runtime": "docker",
                    "image": "registry.example/zalando/spilo-16:3.3-p1",
                    "host_ref": "node-mig"
                }],
                "service_endpoints": [{
                    "protocol": "tcp", "address": "::", "port": 8008,
                    "pid": 8001, "host_ref": "node-mig",
                    "process_executable": "/usr/bin/python3.10",
                    "container_id": "mig-container"
                }],
                "software": [software_row("mig-container", "spilo-16")]
            }),
        ))
        .unwrap();

    let services = CatalogStore::list_services(store, tenant_id, Page::default()).unwrap();
    let spilo = services
        .iter()
        .find(|item| item.external_ref.as_deref() == Some("pkg:spilo-16"))
        .expect("normalized service created");
    let new_instances =
        RuntimeStore::list_service_instances(store, spilo.service_id, Page::default()).unwrap();
    assert_eq!(new_instances.len(), 1);

    // 旧实例的绑定与端点都该收尾，旧服务不再出现在主机活实例里。
    let hosts = CatalogStore::list_hosts(store, tenant_id, Page::default()).unwrap();
    let live = RuntimeStore::list_instance_ids_for_host(store, hosts[0].host_id).unwrap();
    assert_eq!(live, vec![new_instances[0].instance_id]);
    let old_endpoints =
        RuntimeStore::list_instance_endpoints(store, old_instance_id, Page::default()).unwrap();
    assert!(
        old_endpoints
            .iter()
            .all(|endpoint| endpoint.valid_to.is_some()),
        "旧实例的端点必须关闭: {old_endpoints:?}"
    );
    let old_bindings =
        RuntimeStore::list_runtime_bindings_for_instance(store, old_instance_id, Page::default())
            .unwrap();
    assert!(
        old_bindings
            .iter()
            .all(|binding| binding.validity.valid_to.is_some()),
        "旧实例的绑定必须关闭: {old_bindings:?}"
    );
}
