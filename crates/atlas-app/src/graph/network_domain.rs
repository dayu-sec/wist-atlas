//! VPC 级网络/设备图：一个地址空间 → 子网 → 主机 + 公网出口。
//!
//! 与网段焦点图（`network.rs`）方向相反：
//! - `network.rs` 问「这个子网里有哪些机器」；
//! - 这里问「这个 VPC 怎么分段、每台机器落在哪一段、谁有公网入口」。
//!
//! 因此本图引入两类新节点（`NetworkDomain` / `ElasticIp`）与两类新边
//! （子网属于域、EIP 绑定主机）。主机与子网仍复用 `host_network_assoc`，
//! 与资产总览/网段视图完全一致 —— 同一台机在三个视图里长得一样。
//!
//! 几条刻意的边界：
//! - **只画现役对象**：退役的域/段/主机/EIP（`stale_at`）不上图，历史留在库里。
//! - **主机靠子网归属**：没有「这台机属于哪个 VPC」的直接字段，只有落到某个子网才上图；
//!   纯端侧发现、又对不上任何子网的主机不会出现（这是数据事实，不是丢数据）。
//! - **未绑定 EIP 不画**：EIP 没有 VPC 归属，把它塞进每个 VPC 会重复且误导；
//!   未绑定 / 全部公网地址由 `/api/public-ips` 列表负责。
//! - **WanIP 不画成 EIP 节点**：公网 IP 台账同时收 EIP 与 WanIP，但本图的
//!   `ElasticIp` 节点语义只指弹性公网 IP；普通公网 IP 属于主机属性，不当独立 EIP 节点。

use atlas_domain::{ElasticIp, ElasticIpAddressType, NetworkDomain, NetworkSegment};
use atlas_storage::{AsyncCatalogStore, AsyncRuntimeStore, Page};
use chrono::Utc;
use orion_error::conversion::ConvErr;
use serde_json::Value;
use uuid::Uuid;

use super::{
    HostProcessTopologyEdge, HostProcessTopologyGraph, HostProcessTopologyMetadata,
    HostProcessTopologyNode,
};
use crate::AppResult;

/// 目录读取的页大小。图要的是**全量**，翻页取全，不能只取第一页。
const GRAPH_PAGE_LIMIT: u32 = 500;

pub(crate) async fn build_network_domain_graph_async<S>(
    store: S,
    domain_id: Uuid,
    layer: atlas_domain::NetworkLayer,
) -> AppResult<Option<HostProcessTopologyGraph>>
where
    S: Clone + AsyncCatalogStore + AsyncRuntimeStore,
{
    let Some(domain) = AsyncCatalogStore::get_network_domain(&store, domain_id)
        .await
        .conv_err()?
    else {
        return Ok(None);
    };

    // 1) 域下的子网。没有「按域查段」的接口，按租户取全再过滤 —— 与
    //    `/api/network-domains` 的做法一致，避免为此新增一个存储方法。
    let mut segments: Vec<NetworkSegment> = list_all_segments(&store, domain.tenant_id)
        .await?
        .into_iter()
        .filter(|segment| {
            segment.network_domain_id == Some(domain_id) && segment.stale_at.is_none()
        })
        .collect();
    segments.sort_by(|a, b| {
        a.name
            .cmp(&b.name)
            .then_with(|| a.network_segment_id.cmp(&b.network_segment_id))
    });
    let segment_ids: std::collections::BTreeSet<Uuid> = segments
        .iter()
        .map(|segment| segment.network_segment_id)
        .collect();

    // 2) 落在这些子网上的主机，以及它们的现役关联。
    //
    // 分两层收集：`any_assoc` 用来判断「这个子网有没有人用」，`assocs` 只收**本层**的 ——
    // 子网属于哪一层由它的关联推导，没有任何关联的（云子网）归物理层。
    let mut any_assoc_segments: std::collections::BTreeSet<Uuid> =
        std::collections::BTreeSet::new();
    let mut hosts = Vec::new();
    let mut assocs = Vec::new();
    for host in list_all_hosts(&store, domain.tenant_id).await? {
        if host.stale_at.is_some() {
            continue;
        }
        let mut matched = Vec::new();
        for assoc in list_all_assocs(&store, host.host_id).await? {
            if assoc.validity.valid_to.is_some() || !segment_ids.contains(&assoc.network_segment_id)
            {
                continue;
            }
            any_assoc_segments.insert(assoc.network_segment_id);
            if assoc.layer == layer {
                matched.push(assoc);
            }
        }
        if matched.is_empty() {
            continue;
        }
        hosts.push(host);
        assocs.extend(matched);
    }
    let kept_segments: std::collections::BTreeSet<Uuid> = assocs
        .iter()
        .map(|assoc| assoc.network_segment_id)
        .collect();
    let kept_segments: std::collections::BTreeSet<Uuid> = assocs
        .iter()
        .map(|assoc| assoc.network_segment_id)
        .collect();
    // 没有关联的子网只有**云侧子网**算物理层；端侧段没人挂着就不再是主机的位置。
    let cloud_owned: std::collections::BTreeSet<Uuid> = segments
        .iter()
        .filter(|segment| segment.cloud_account.is_some() || segment.external_ref.is_some())
        .map(|segment| segment.network_segment_id)
        .collect();
    segments.retain(|segment| {
        if any_assoc_segments.contains(&segment.network_segment_id) {
            kept_segments.contains(&segment.network_segment_id)
        } else {
            layer == atlas_domain::NetworkLayer::Physical
                && cloud_owned.contains(&segment.network_segment_id)
        }
    });
    hosts.sort_by(|a, b| {
        a.host_name
            .cmp(&b.host_name)
            .then_with(|| a.host_id.cmp(&b.host_id))
    });
    let host_ids: std::collections::BTreeSet<Uuid> =
        hosts.iter().map(|host| host.host_id).collect();

    // 3) 绑在这些主机上的 EIP。未绑定的不进来（没有 VPC 归属）；
    //    台账里同时存在的 WanIP 不是独立 EIP 资产，不画成 ElasticIp 节点。
    let mut elastic_ips: Vec<ElasticIp> = list_all_elastic_ips(&store, domain.tenant_id)
        .await?
        .into_iter()
        .filter(|ip| {
            ip.address_type != Some(ElasticIpAddressType::WanIp)
                && ip.stale_at.is_none()
                && ip
                    .binding
                    .as_ref()
                    .and_then(|binding| binding.host_id)
                    .is_some_and(|host_id| host_ids.contains(&host_id))
        })
        .collect();
    elastic_ips.sort_by(|a, b| {
        a.address
            .cmp(&b.address)
            .then_with(|| a.elastic_ip_id.cmp(&b.elastic_ip_id))
    });

    // 主机卡上的进程数与 agentd 标记要和总览/网段视图一致：同一台机换个视图
    // 显示不同的规模，最难查。计数只取一次聚合。
    let process_counts = super::host_process_counts_async(&store).await?;

    let mut nodes = Vec::new();
    let mut edges = Vec::new();

    nodes.push(domain_node(
        &domain,
        segments.len(),
        hosts.len(),
        elastic_ips.len(),
    ));

    for segment in &segments {
        let segment_node = super::overview::segment_node(segment);
        edges.push(HostProcessTopologyEdge {
            id: format!("edge:{}:{}", segment_node.id, domain_node_id(&domain)),
            edge_kind: "network_domain_assoc",
            source: segment_node.id.clone(),
            target: domain_node_id(&domain),
            label: None,
            properties: serde_json::Map::new(),
        });
        nodes.push(segment_node);
    }

    for host in &hosts {
        let latest_runtime =
            AsyncRuntimeStore::list_host_runtime_states(&store, host.host_id, Page::default())
                .await
                .conv_err()?
                .into_iter()
                .max_by_key(|state| state.observed_at.0);
        let segment_count = assocs
            .iter()
            .filter(|assoc| assoc.host_id == host.host_id)
            .count();
        nodes.push(super::overview::host_node(
            host,
            latest_runtime.as_ref(),
            process_counts.get(&host.host_id).copied(),
            segment_count,
        ));
    }
    for assoc in &assocs {
        edges.push(super::overview::assoc_edge(
            &format!("host:{}", assoc.host_id),
            assoc,
        ));
    }

    for ip in &elastic_ips {
        let Some(host_id) = ip.binding.as_ref().and_then(|binding| binding.host_id) else {
            continue;
        };
        nodes.push(elastic_ip_node(ip));
        edges.push(HostProcessTopologyEdge {
            id: format!("edge:eip:{}:{}", ip.elastic_ip_id, host_id),
            edge_kind: "eip_host_assoc",
            source: format!("eip:{}", ip.elastic_ip_id),
            target: format!("host:{host_id}"),
            label: Some(ip.address.clone()),
            properties: serde_json::Map::new(),
        });
    }

    Ok(Some(HostProcessTopologyGraph {
        nodes,
        edges,
        metadata: HostProcessTopologyMetadata {
            query_time: Utc::now().to_rfc3339(),
            host_count: hosts.len(),
            // 这张图不画进程，进程数恒为 0。
            process_count: 0,
        },
    }))
}

fn domain_node_id(domain: &NetworkDomain) -> String {
    format!("domain:{}", domain.network_domain_id)
}

fn domain_node(
    domain: &NetworkDomain,
    segment_count: usize,
    host_count: usize,
    elastic_ip_count: usize,
) -> HostProcessTopologyNode {
    let mut properties = serde_json::Map::new();
    properties.insert("domainName".to_string(), Value::String(domain.name.clone()));
    if let Some(external_ref) = &domain.external_ref {
        properties.insert(
            "externalRef".to_string(),
            Value::String(external_ref.clone()),
        );
    }
    if let Some(cidr) = &domain.cidr {
        properties.insert("cidr".to_string(), Value::String(cidr.clone()));
    }
    if let Some(cloud_account) = &domain.cloud_account {
        properties.insert(
            "cloudAccount".to_string(),
            Value::String(cloud_account.clone()),
        );
    }
    properties.insert(
        "domainKind".to_string(),
        Value::String(format!("{:?}", domain.kind)),
    );
    properties.insert(
        "segmentCount".to_string(),
        Value::from(segment_count as i64),
    );
    properties.insert("hostCount".to_string(), Value::from(host_count as i64));
    properties.insert(
        "elasticIpCount".to_string(),
        Value::from(elastic_ip_count as i64),
    );

    HostProcessTopologyNode {
        id: domain_node_id(domain),
        object_kind: "NetworkDomain",
        object_id: domain.network_domain_id.to_string(),
        layer: "resource",
        // 名字是用户自定义的，可能为空；退回 CIDR / VpcId 比显示空串强。
        label: if !domain.name.trim().is_empty() {
            domain.name.clone()
        } else {
            domain
                .cidr
                .clone()
                .or_else(|| domain.external_ref.clone())
                .unwrap_or_else(|| domain.network_domain_id.to_string())
        },
        properties,
    }
}

fn elastic_ip_node(ip: &ElasticIp) -> HostProcessTopologyNode {
    let mut properties = serde_json::Map::new();
    properties.insert(
        "externalRef".to_string(),
        Value::String(ip.external_ref.clone()),
    );
    properties.insert(
        "status".to_string(),
        Value::String(ip.status.as_str().to_string()),
    );
    if let Some(charge_type) = &ip.charge_type {
        properties.insert("chargeType".to_string(), Value::String(charge_type.clone()));
    }
    if let Some(bandwidth_mbps) = ip.bandwidth_mbps {
        properties.insert("bandwidthMbps".to_string(), Value::from(bandwidth_mbps));
    }
    if let Some(cloud_account) = &ip.cloud_account {
        properties.insert(
            "cloudAccount".to_string(),
            Value::String(cloud_account.clone()),
        );
    }
    if let Some(binding) = &ip.binding {
        properties.insert(
            "boundTargetKind".to_string(),
            Value::String(binding.target_kind.as_str().to_string()),
        );
        if let Some(external_target_ref) = &binding.external_target_ref {
            properties.insert(
                "boundExternalTargetRef".to_string(),
                Value::String(external_target_ref.clone()),
            );
        }
        if let Some(bound_since) = binding.bound_since {
            properties.insert(
                "boundSince".to_string(),
                Value::String(bound_since.to_rfc3339()),
            );
        }
    }

    HostProcessTopologyNode {
        id: format!("eip:{}", ip.elastic_ip_id),
        object_kind: "ElasticIp",
        object_id: ip.elastic_ip_id.to_string(),
        layer: "resource",
        label: ip.address.clone(),
        properties,
    }
}

async fn list_all_segments<S>(
    store: &S,
    tenant_id: atlas_domain::TenantId,
) -> AppResult<Vec<NetworkSegment>>
where
    S: AsyncCatalogStore,
{
    let mut items = Vec::new();
    let mut offset = 0;
    loop {
        let batch = AsyncCatalogStore::list_network_segments(
            store,
            tenant_id,
            Page {
                limit: GRAPH_PAGE_LIMIT,
                offset,
            },
        )
        .await
        .conv_err()?;
        let len = batch.len();
        items.extend(batch);
        if len < GRAPH_PAGE_LIMIT as usize {
            break;
        }
        offset += len as u32;
    }
    Ok(items)
}

async fn list_all_hosts<S>(
    store: &S,
    tenant_id: atlas_domain::TenantId,
) -> AppResult<Vec<atlas_domain::HostInventory>>
where
    S: AsyncCatalogStore,
{
    let mut items = Vec::new();
    let mut offset = 0;
    loop {
        let batch = AsyncCatalogStore::list_hosts(
            store,
            tenant_id,
            Page {
                limit: GRAPH_PAGE_LIMIT,
                offset,
            },
        )
        .await
        .conv_err()?;
        let len = batch.len();
        items.extend(batch);
        if len < GRAPH_PAGE_LIMIT as usize {
            break;
        }
        offset += len as u32;
    }
    Ok(items)
}

async fn list_all_assocs<S>(store: &S, host_id: Uuid) -> AppResult<Vec<atlas_domain::HostNetAssoc>>
where
    S: AsyncRuntimeStore,
{
    let mut items = Vec::new();
    let mut offset = 0;
    loop {
        let batch = AsyncRuntimeStore::list_host_net_assocs(
            store,
            host_id,
            Page {
                limit: GRAPH_PAGE_LIMIT,
                offset,
            },
        )
        .await
        .conv_err()?;
        let len = batch.len();
        items.extend(batch);
        if len < GRAPH_PAGE_LIMIT as usize {
            break;
        }
        offset += len as u32;
    }
    Ok(items)
}

async fn list_all_elastic_ips<S>(
    store: &S,
    tenant_id: atlas_domain::TenantId,
) -> AppResult<Vec<ElasticIp>>
where
    S: AsyncCatalogStore,
{
    let mut items = Vec::new();
    let mut offset = 0;
    loop {
        let batch = AsyncCatalogStore::list_elastic_ips(
            store,
            tenant_id,
            Page {
                limit: GRAPH_PAGE_LIMIT,
                offset,
            },
        )
        .await
        .conv_err()?;
        let len = batch.len();
        items.extend(batch);
        if len < GRAPH_PAGE_LIMIT as usize {
            break;
        }
        offset += len as u32;
    }
    Ok(items)
}
