//! 主机服务简化图：只保留「主机 → 服务」两层。
//!
//! 完整的主机焦点图还带进程树 / 容器 / 网段；问「这台机开了哪些服务」时那些节点
//! 只会把画布撑大。这里复用同一套节点 id 与属性口径，只是不收进程 / 容器 / 网段。
//!
//! 去重与「主服务 TOP3」打分由 `atlas-api` 的 `host_topology_view` / `host_services_view`
//! 统一产出，本模块只负责把它投影成图上的节点属性。

use atlas_api::TopologyQueryService;
use atlas_storage::{AsyncCatalogStore, AsyncGovernanceStore, AsyncRuntimeStore};
use chrono::Utc;
use orion_error::conversion::ConvErr;
use serde_json::Value;
use uuid::Uuid;

use super::{
    HostProcessTopologyEdge, HostProcessTopologyGraph, HostProcessTopologyMetadata,
    HostProcessTopologyNode, collect_endpoints, insert_agentd_properties, insert_host_observation,
    insert_host_public_ips,
};
use crate::AppResult;

pub(crate) async fn build_host_services_graph_async<S>(
    store: S,
    host_id: Uuid,
) -> AppResult<Option<HostProcessTopologyGraph>>
where
    S: Clone + AsyncCatalogStore + AsyncRuntimeStore + AsyncGovernanceStore,
{
    let query = TopologyQueryService::new(store);
    let Some(view) = query.host_topology_view_async(host_id).await.conv_err()? else {
        return Ok(None);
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
    }
    // 简化图里没有网段节点，主机卡仍要能显示同一套规模指标。
    host_props.insert(
        "segmentCount".to_string(),
        Value::from(view.network_segments.len() as i64),
    );
    host_props.insert(
        "processCount".to_string(),
        Value::from(view.processes.len() as i64),
    );
    insert_agentd_properties(
        &mut host_props,
        view.latest_runtime.as_ref(),
        !view.processes.is_empty(),
    );
    insert_host_observation(&mut host_props, &view.host, Utc::now());
    insert_host_public_ips(&mut host_props, &view.host);

    let mut nodes = vec![HostProcessTopologyNode {
        id: host_node_id.clone(),
        object_kind: "HostInventory",
        object_id: view.host.host_id.to_string(),
        layer: "resource",
        label: view.host.host_name.clone(),
        properties: host_props,
    }];
    let mut edges = Vec::new();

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
            target: service_node_id,
            label: None,
            properties: serde_json::Map::new(),
        });
    }

    Ok(Some(HostProcessTopologyGraph {
        metadata: HostProcessTopologyMetadata {
            query_time: Utc::now().to_rfc3339(),
            host_count: 1,
            process_count: view.processes.len(),
        },
        nodes,
        edges,
    }))
}
