use atlas_api::TopologyQueryService;
use atlas_domain::RuntimeObjectType;
use atlas_storage::{AsyncCatalogStore, AsyncGovernanceStore, AsyncRuntimeStore, Page};
use chrono::Utc;
use orion_error::conversion::ConvErr;
use serde_json::Value;
use uuid::Uuid;

use super::{
    HostProcessTopologyEdge, HostProcessTopologyGraph, HostProcessTopologyMetadata,
    HostProcessTopologyNode, append_container_graph, append_network_graph, basename,
    collect_endpoints, list_all_hosts_page_async,
};
use crate::{AppResult, materialization_missing};

pub(crate) async fn build_host_process_topology_graph_async<S>(
    store: S,
    focus_host_id: Option<Uuid>,
) -> AppResult<HostProcessTopologyGraph>
where
    S: Clone + AsyncCatalogStore + AsyncRuntimeStore + AsyncGovernanceStore,
{
    build_graph_async(store, focus_host_id, super::FleetShape::Canvas).await
}

/// 导出用：始终完整图（与同步侧 `build_visualization_graph` 对齐）。
pub(crate) async fn build_detailed_fleet_graph_async<S>(
    store: S,
) -> AppResult<HostProcessTopologyGraph>
where
    S: Clone + AsyncCatalogStore + AsyncRuntimeStore + AsyncGovernanceStore,
{
    build_graph_async(store, None, super::FleetShape::Detailed).await
}

async fn build_graph_async<S>(
    store: S,
    focus_host_id: Option<Uuid>,
    shape: super::FleetShape,
) -> AppResult<HostProcessTopologyGraph>
where
    S: Clone + AsyncCatalogStore + AsyncRuntimeStore + AsyncGovernanceStore,
{
    let mut hosts = Vec::new();
    if let Some(host_id) = focus_host_id {
        let host = AsyncCatalogStore::get_host(&store, host_id)
            .await
            .conv_err()?
            .ok_or_else(|| materialization_missing(format!("host {host_id} was not found")))?;
        hosts.push(host);
    } else {
        let mut offset = 0;
        let page_limit = 200;
        loop {
            let page = Page {
                limit: page_limit,
                offset,
            };
            let batch = list_all_hosts_page_async(&store, page).await?;
            if batch.is_empty() {
                break;
            }
            offset += batch.len() as u32;
            hosts.extend(batch);
            if hosts.len() % page_limit as usize != 0 {
                break;
            }
        }
    }

    // 与同步侧同口径：画布不画退役主机（详见 `graph.rs` 的同名判断）。
    if shape == super::FleetShape::Canvas && focus_host_id.is_none() {
        hosts.retain(|host| host.stale_at.is_none());
    }

    if shape == super::FleetShape::Canvas && focus_host_id.is_none() && hosts.len() > 1 {
        return super::build_asset_overview_graph_async(&store, hosts).await;
    }

    let query = TopologyQueryService::new(store.clone());
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    let mut process_count = 0usize;

    for host in hosts {
        let Some(view) = query
            .host_topology_view_async(host.host_id)
            .await
            .conv_err()?
        else {
            continue;
        };

        let host_node_id = format!("host:{}", view.host.host_id);
        let mut host_props = serde_json::Map::new();
        host_props.insert(
            "hostName".to_string(),
            Value::String(view.host.host_name.clone()),
        );
        if let Some(machine_id) = &view.host.machine_id {
            host_props.insert("machineId".to_string(), Value::String(machine_id.clone()));
        }
        if let Some(os_name) = &view.host.os_name {
            host_props.insert("osName".to_string(), Value::String(os_name.clone()));
        }
        if let Some(os_version) = &view.host.os_version {
            host_props.insert("osVersion".to_string(), Value::String(os_version.clone()));
        }
        if let Some(runtime) = &view.latest_runtime {
            host_props.insert(
                "observedAt".to_string(),
                Value::String(runtime.observed_at.0.to_rfc3339()),
            );
            if let Some(loadavg) = runtime.loadavg_1m {
                host_props.insert("loadavg1m".to_string(), Value::from(loadavg));
            }
            if let Some(memory_used_bytes) = runtime.memory_used_bytes {
                host_props.insert(
                    "memoryUsedBytes".to_string(),
                    Value::from(memory_used_bytes),
                );
            }
            if let Some(processes) = runtime.process_count {
                host_props.insert("processCount".to_string(), Value::from(processes));
            }
        }
        super::insert_agentd_properties(
            &mut host_props,
            view.latest_runtime.as_ref(),
            !view.processes.is_empty(),
        );
        super::insert_host_observation(&mut host_props, &view.host, Utc::now());
        super::insert_host_public_ips(&mut host_props, &view.host);
        nodes.push(HostProcessTopologyNode {
            id: host_node_id.clone(),
            object_kind: "HostInventory",
            object_id: view.host.host_id.to_string(),
            layer: "resource",
            label: view.host.host_name.clone(),
            properties: host_props,
        });

        let summary_node_id = format!("process-summary:{}", host_node_id);
        let mut summary_props = serde_json::Map::new();
        summary_props.insert(
            "totalProcesses".to_string(),
            Value::from(view.processes.len() as i64),
        );
        summary_props.insert(
            "totalPrograms".to_string(),
            Value::from(view.process_groups.len() as i64),
        );
        summary_props.insert(
            "topPrograms".to_string(),
            Value::String(
                view.process_groups
                    .iter()
                    .take(5)
                    .map(|group| format!("{} x{}", group.display_name, group.process_count))
                    .collect::<Vec<_>>()
                    .join(", "),
            ),
        );
        nodes.push(HostProcessTopologyNode {
            id: summary_node_id.clone(),
            object_kind: "ProcessSummary",
            object_id: view.host.host_id.to_string(),
            layer: "resource",
            label: format!("processes: {}", view.processes.len()),
            properties: summary_props,
        });
        edges.push(HostProcessTopologyEdge {
            id: format!("edge:{}:process-summary", view.host.host_id),
            edge_kind: "host_process_assoc",
            source: host_node_id.clone(),
            target: summary_node_id.clone(),
            label: None,
            properties: serde_json::Map::new(),
        });

        append_network_graph(&mut nodes, &mut edges, &host_node_id, &view);

        for group in &view.process_groups {
            let group_node_id = format!("process-group:{}:{}", host_node_id, group.executable);
            let mut group_props = serde_json::Map::new();
            group_props.insert(
                "executable".to_string(),
                Value::String(group.executable.clone()),
            );
            group_props.insert(
                "processCount".to_string(),
                Value::from(group.process_count as i64),
            );
            group_props.insert(
                "totalMemoryRssKiB".to_string(),
                Value::from(group.total_memory_rss_kib),
            );
            group_props.insert(
                "totalMemoryRssMiB".to_string(),
                Value::from(((group.total_memory_rss_kib as f64) / 1024.0 * 10.0).round() / 10.0),
            );
            if let Some(state) = &group.dominant_state {
                group_props.insert("dominantState".to_string(), Value::String(state.clone()));
            }
            group_props.insert(
                "states".to_string(),
                Value::String(
                    group
                        .state_summary
                        .iter()
                        .take(3)
                        .map(|item| format!("{}:{}", item.state, item.count))
                        .collect::<Vec<_>>()
                        .join(", "),
                ),
            );
            nodes.push(HostProcessTopologyNode {
                id: group_node_id.clone(),
                object_kind: "ProcessGroup",
                object_id: view.host.host_id.to_string(),
                layer: "resource",
                label: format!("{} x{}", group.display_name, group.process_count),
                properties: group_props,
            });
            edges.push(HostProcessTopologyEdge {
                id: format!("edge:{}:{}", summary_node_id, group.executable),
                edge_kind: "host_process_assoc",
                source: summary_node_id.clone(),
                target: group_node_id.clone(),
                label: None,
                properties: serde_json::Map::new(),
            });
        }

        for process in view.processes {
            process_count += 1;
            let process_node_id = format!("process:{}", process.process_id);
            let mut process_props = serde_json::Map::new();
            process_props.insert("pid".to_string(), Value::from(process.pid));
            process_props.insert(
                "executable".to_string(),
                Value::String(process.executable.clone()),
            );
            if let Some(command_line) = &process.command_line {
                process_props.insert(
                    "commandLine".to_string(),
                    Value::String(command_line.clone()),
                );
            }
            if let Some(state) = &process.process_state {
                process_props.insert("processState".to_string(), Value::String(state.clone()));
            }
            if let Some(memory_rss_kib) = process.memory_rss_kib {
                process_props.insert("memoryRssKiB".to_string(), Value::from(memory_rss_kib));
            }
            process_props.insert(
                "observedAt".to_string(),
                Value::String(process.observed_at.0.to_rfc3339()),
            );
            if let Some(identity) = &process.identity {
                process_props.insert("identity".to_string(), Value::String(identity.clone()));
            }
            if let Some(ppid) = process.ppid {
                process_props.insert("ppid".to_string(), Value::from(ppid));
            }
            if let Some(account) = &process.account {
                let mut account_props = serde_json::Map::new();
                account_props.insert("kind".to_string(), Value::String(account.kind.clone()));
                account_props.insert("id".to_string(), Value::String(account.id.clone()));
                if let Some(name) = &account.name {
                    account_props.insert("name".to_string(), Value::String(name.clone()));
                }
                process_props.insert("account".to_string(), Value::Object(account_props));
            }
            if let Some(start_time) = process.start_time {
                process_props.insert(
                    "startTime".to_string(),
                    Value::String(start_time.to_rfc3339()),
                );
            }
            if let Some(at) = process.extended_fact_observed_at {
                process_props.insert(
                    "extendedFactObservedAt".to_string(),
                    Value::String(at.to_rfc3339()),
                );
            }
            if let Some(command_id) = &process.extended_fact_command_id {
                process_props.insert(
                    "extendedFactCommandId".to_string(),
                    Value::String(command_id.clone()),
                );
            }
            nodes.push(HostProcessTopologyNode {
                id: process_node_id.clone(),
                object_kind: "ProcessRuntime",
                object_id: process.process_id.to_string(),
                layer: "resource",
                label: format!("{} ({})", basename(&process.executable), process.pid),
                properties: process_props,
            });
            let group_node_id = format!("process-group:{}:{}", host_node_id, process.executable);
            edges.push(HostProcessTopologyEdge {
                id: format!("edge:{}:{}", group_node_id, process.process_id),
                edge_kind: "host_process_assoc",
                source: group_node_id,
                target: process_node_id,
                label: None,
                properties: serde_json::Map::new(),
            });
        }

        // 容器层：主机上跑着哪些容器；实例落在哪个容器里，靠端口证据写的 Container 绑定。
        let mut instances_by_container: std::collections::BTreeMap<Uuid, Vec<String>> =
            std::collections::BTreeMap::new();

        for service_view in &view.services {
            let service_node_id = format!("service:{}", service_view.service.service_id);
            let mut service_props = serde_json::Map::new();
            service_props.insert(
                "serviceName".to_string(),
                Value::String(service_view.service.name.clone()),
            );
            if let Some(external_ref) = &service_view.service.external_ref {
                service_props.insert(
                    "externalRef".to_string(),
                    Value::String(external_ref.clone()),
                );
            }
            service_props.insert(
                "serviceType".to_string(),
                Value::String(format!("{:?}", service_view.service.service_type)),
            );
            service_props.insert(
                "boundary".to_string(),
                Value::String(format!("{:?}", service_view.service.boundary)),
            );
            service_props.insert(
                "instanceCount".to_string(),
                Value::from(service_view.instances.len() as i64),
            );
            service_props.insert(
                "primaryScore".to_string(),
                Value::from(service_view.primary_score),
            );
            if let Some(rank) = service_view.primary_rank {
                service_props.insert("primaryRank".to_string(), Value::from(rank as i64));
            }
            if !service_view.primary_reasons.is_empty() {
                service_props.insert(
                    "primaryReasons".to_string(),
                    Value::Array(
                        service_view
                            .primary_reasons
                            .iter()
                            .map(|reason| Value::String(reason.clone()))
                            .collect(),
                    ),
                );
            }
            // 服务卡上直接给出「在哪儿听」：一个服务可能多个实例、每个实例多个端点。
            let service_endpoints = collect_endpoints(&service_view.instances);
            if !service_endpoints.is_empty() {
                service_props.insert(
                    "endpoints".to_string(),
                    Value::Array(
                        service_endpoints
                            .iter()
                            .map(|(protocol, address, port)| {
                                serde_json::json!({
                                    "protocol": protocol,
                                    "address": address,
                                    "port": port,
                                })
                            })
                            .collect(),
                    ),
                );
            }
            nodes.push(HostProcessTopologyNode {
                id: service_node_id.clone(),
                object_kind: "ServiceEntity",
                object_id: service_view.service.service_id.to_string(),
                layer: "resource",
                label: service_view.service.name.clone(),
                properties: service_props,
            });
            edges.push(HostProcessTopologyEdge {
                id: format!("edge:{}:{}", host_node_id, service_view.service.service_id),
                edge_kind: "host_service_assoc",
                source: host_node_id.clone(),
                target: service_node_id.clone(),
                label: None,
                properties: serde_json::Map::new(),
            });

            for instance_view in &service_view.instances {
                let instance_node_id =
                    format!("service-instance:{}", instance_view.instance.instance_id);
                for binding in &instance_view.bindings {
                    if binding.object_type == RuntimeObjectType::Container
                        && binding.validity.valid_to.is_none()
                    {
                        instances_by_container
                            .entry(binding.object_id)
                            .or_default()
                            .push(instance_node_id.clone());
                    }
                }
                let mut instance_props = serde_json::Map::new();
                let instance_endpoints: Vec<String> = instance_view
                    .endpoints
                    .iter()
                    .map(|endpoint| {
                        format!(
                            "{}/{} {}",
                            endpoint.protocol, endpoint.port, endpoint.address
                        )
                    })
                    .collect();
                if !instance_endpoints.is_empty() {
                    instance_props.insert(
                        "endpoints".to_string(),
                        Value::Array(
                            instance_view
                                .endpoints
                                .iter()
                                .map(|endpoint| {
                                    serde_json::json!({
                                        "protocol": endpoint.protocol,
                                        "address": endpoint.address,
                                        "port": endpoint.port,
                                    })
                                })
                                .collect(),
                        ),
                    );
                }
                instance_props.insert(
                    "lastSeenAt".to_string(),
                    Value::String(instance_view.instance.last_seen_at.to_rfc3339()),
                );
                instance_props.insert(
                    "startedAt".to_string(),
                    Value::String(instance_view.instance.started_at.to_rfc3339()),
                );
                nodes.push(HostProcessTopologyNode {
                    id: instance_node_id.clone(),
                    object_kind: "ServiceInstance",
                    object_id: instance_view.instance.instance_id.to_string(),
                    layer: "resource",
                    label: if instance_endpoints.is_empty() {
                        format!(
                            "instance {}",
                            &instance_view.instance.instance_id.to_string()[..8]
                        )
                    } else {
                        instance_endpoints.join(" · ")
                    },
                    properties: instance_props,
                });
                edges.push(HostProcessTopologyEdge {
                    id: format!(
                        "edge:{}:{}",
                        instance_view.instance.instance_id, service_view.service.service_id
                    ),
                    edge_kind: "service_instance_assoc",
                    source: instance_node_id.clone(),
                    target: service_node_id.clone(),
                    label: None,
                    properties: serde_json::Map::new(),
                });

                for process in &instance_view.processes {
                    edges.push(HostProcessTopologyEdge {
                        id: format!(
                            "edge:{}:{}",
                            process.process_id, instance_view.instance.instance_id
                        ),
                        edge_kind: "process_service_assoc",
                        source: format!("process:{}", process.process_id),
                        target: instance_node_id.clone(),
                        label: None,
                        properties: serde_json::Map::new(),
                    });
                }
            }
        }

        append_container_graph(
            &mut nodes,
            &mut edges,
            &host_node_id,
            &view.containers,
            &instances_by_container,
        );
    }

    Ok(HostProcessTopologyGraph {
        metadata: HostProcessTopologyMetadata {
            query_time: Utc::now().to_rfc3339(),
            host_count: nodes
                .iter()
                .filter(|node| node.object_kind == "HostInventory")
                .count(),
            process_count,
        },
        nodes,
        edges,
    })
}
