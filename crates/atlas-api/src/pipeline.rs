use std::collections::{BTreeMap, BTreeSet};

use atlas_domain::{
    Confidence, HostCandidate, HostInventory, HostNetAssoc, IdentifierMatch, NetworkDomain,
    NetworkDomainKind, NetworkSegment, NetworkSegmentCandidate, ObjectKind, ResolutionResult,
    ResolutionStatus, TenantId, ValidityWindow,
};
use chrono::{DateTime, Utc};
use uuid::Uuid;

#[derive(Debug, Clone, Default)]
pub struct InMemoryCatalog {
    pub hosts: Vec<HostInventory>,
    pub network_domains: Vec<NetworkDomain>,
    pub network_segments: Vec<NetworkSegment>,
    pub host_net_assocs: Vec<HostNetAssoc>,
    /// 本帧的 host 定位表：快照定位键（`external_ref` / `machine_id` / `host_name`）
    /// → 已解析的 `host_id`。
    ///
    /// 为什么需要它：进程 / 软件 / 容器 / 端点只带 `machine_id`，而克隆镜像会让多台机
    /// 共用同一个值；按全局 machine_id 反查会把它们挂到第一台机上。`catalog` 每次 ingest
    /// 重新 hydrate，所以这份表天然是帧作用域。
    pub frame_hosts: BTreeMap<String, Uuid>,
    /// 本帧内**指向多台主机**的定位键（克隆机共用 `machine_id` / `host.id`）。
    ///
    /// 命中这里的键一律当查不到：静默选一台正是本次要修的故障类型。
    pub frame_hosts_ambiguous: BTreeSet<String>,
}

#[derive(Debug, Clone)]
pub struct HostResolution {
    pub host: HostInventory,
    pub resolution: ResolutionResult,
}

#[derive(Debug, Clone)]
pub struct NetworkResolution {
    pub segment: NetworkSegment,
    pub resolution: ResolutionResult,
}

#[derive(Debug, Clone)]
pub struct HostNetworkMaterialization {
    pub host: HostInventory,
    pub segment: NetworkSegment,
    pub assoc: Option<HostNetAssoc>,
    pub host_resolution: ResolutionResult,
    pub segment_resolution: ResolutionResult,
}

/// 命中已有对象时，把候选里**有值、而对象里为空**的字段补上。
///
/// 为什么只补空位、不覆盖：两个来源对同一字段常常各有说法（云报镜像名
/// `Ubuntu Server 24.04 LTS 64bit`，agent 报真实发行版 `Ubuntu`），覆盖会让结果
/// **随到达顺序漂移** —— 同一份数据重放两次得到不同拓扑，这是最不该有的不确定性。
/// 冲突仲裁属于来源置信度评估那一层，不在这里做。
///
/// `host_name` 刻意不在回填范围内：它是身份的一部分（同名不同机的误合并代价最大），
/// 而且云侧改名与本地改名的语义本来就不同，两个值都应该保留（后续拆 `cloud_name`）。
fn backfill_host(target: &mut HostInventory, candidate: &HostCandidate) {
    if target.machine_id.is_none() {
        target.machine_id = candidate.machine_id.clone();
    }
    if target.hardware_uuid.is_none() {
        target.hardware_uuid = candidate.hardware_uuid.clone();
    }
    if target.cloud_instance_id.is_none() {
        target.cloud_instance_id = candidate.cloud_instance_id.clone();
    }
    if target.cloud_account.is_none() {
        target.cloud_account = candidate.cloud_account.clone();
    }
    if target.os_name.is_none() {
        target.os_name = candidate.os_name.clone();
    }
    if target.os_version.is_none() {
        target.os_version = candidate.os_version.clone();
    }
    if target.os_type.is_none() {
        target.os_type = candidate.os_type.clone();
    }
    if target.arch.is_none() {
        target.arch = candidate.arch.clone();
    }
    // 云侧属性是「一份独立观测」：已有就按字段合并（本帧没带的项不清空），
    // 没有就把候选整份接进来。端侧候选通常不带，不会覆盖云侧数据。
    if let Some(observed) = candidate.cloud.as_ref() {
        match target.cloud.as_mut() {
            Some(current) => current.merge_from(observed),
            None => target.cloud = Some(observed.clone()),
        }
    }
    if target.environment_id.is_none() {
        target.environment_id = candidate.environment_id;
    }
}

/// 已有主机与候选是否在**更强的身份证据**上冲突。
///
/// `machine_id` 是系统自证，克隆镜像会把同一个值带到多台机上；当两边都能给出
/// 云实例 / 硬件 UUID 且不相同时，就不该按 machine_id 合并 —— 那会把两台机器合成一台。
/// 按 `machine_id` 找主机，**只有唯一命中时才算数**。
///
/// 克隆镜像会让多台机共用同一个 machine_id；这种时候反查结果是“第一台”，
/// 静默挂上去比查不到更糟。
pub(crate) fn unique_host_by_machine_id(
    catalog: &InMemoryCatalog,
    machine_id: &str,
) -> Option<HostInventory> {
    let mut found: Option<&HostInventory> = None;
    for host in catalog
        .hosts
        .iter()
        .filter(|host| host.machine_id.as_deref() == Some(machine_id))
    {
        if found.is_some() {
            return None;
        }
        found = Some(host);
    }
    found.cloned()
}

/// 本帧里某个定位键对应的主机（先 `machine_id`、再 `host_name`）。
///
/// 指向多台主机的键（见 [`InMemoryCatalog::frame_hosts_ambiguous`]）当查不到。
/// 返回克隆而不是引用：调用方随后还要写库 / 改 catalog，不能一直握着不可变借用。
pub(crate) fn frame_host(
    catalog: &InMemoryCatalog,
    machine_id: Option<&str>,
    host_name: Option<&str>,
) -> Option<HostInventory> {
    let lookup = |key: &str| {
        (!catalog.frame_hosts_ambiguous.contains(key))
            .then(|| catalog.frame_hosts.get(key).copied())
            .flatten()
    };
    let host_id = machine_id
        .and_then(lookup)
        .or_else(|| host_name.and_then(lookup))?;
    catalog
        .hosts
        .iter()
        .find(|host| host.host_id == host_id)
        .cloned()
}

/// 把一帧内的主机候选登记进定位表。
///
/// 只在本次 ingest 内有效：进程/软件/容器/端点的 machine_id 可能被多台克隆机共用，
/// 必须按「本帧解析出的主机」挂，而不是拿全局 machine_id 反查。
///
/// `external_ref` 也要登记：资源行把主机 id 写在 `host_name` / `host_ref` 里时
/// （agentd 的进程、容器载荷常这么干），查到的就是这一条。
///
/// 同一个键在帧内被两台主机抢（克隆机共用 `machine_id` / `host.id`）时**删除该键**，
/// 而不是让后一台悄悄盖掉前一台。
pub(crate) fn remember_frame_host(
    catalog: &mut InMemoryCatalog,
    candidate: &HostCandidate,
    host_id: Uuid,
) {
    for key in [
        candidate.external_ref.as_deref(),
        candidate.machine_id.as_deref(),
    ] {
        if let Some(key) = key.map(str::trim).filter(|key| !key.is_empty()) {
            remember_frame_key(catalog, key, host_id);
        }
    }
    let host_name = candidate.host_name.trim();
    if !host_name.is_empty() {
        remember_frame_key(catalog, host_name, host_id);
    }
}

fn remember_frame_key(catalog: &mut InMemoryCatalog, key: &str, host_id: Uuid) {
    if catalog.frame_hosts_ambiguous.contains(key) {
        return;
    }
    match catalog.frame_hosts.get(key) {
        Some(existing) if *existing != host_id => {
            catalog.frame_hosts.remove(key);
            catalog.frame_hosts_ambiguous.insert(key.to_string());
        }
        Some(_) => {}
        None => {
            catalog.frame_hosts.insert(key.to_string(), host_id);
        }
    }
}

fn host_identity_conflicts(host: &HostInventory, candidate: &HostCandidate) -> bool {
    let cloud_conflict = host.cloud_instance_id.is_some()
        && candidate.cloud_instance_id.is_some()
        && host.cloud_instance_id != candidate.cloud_instance_id;
    let hardware_conflict = host.hardware_uuid.is_some()
        && candidate.hardware_uuid.is_some()
        && host.hardware_uuid != candidate.hardware_uuid;
    cloud_conflict || hardware_conflict
}

pub fn resolve_host_candidate(
    catalog: &InMemoryCatalog,
    candidate: &HostCandidate,
    now: DateTime<Utc>,
) -> HostResolution {
    // 云实例 ID：agentd（读元数据服务）与云 API（`InstanceId`）共有的**确定性**键，
    // 用来把两路报到的同一台云主机并成一个对象。
    //
    // 它排第一：云实例是平台分配的身份，不受镜像克隆 / 系统重装影响。
    if let Some(cloud_id) = candidate.cloud_instance_id.as_deref()
        && let Some(host) = catalog.hosts.iter().find(|host| {
            host.tenant_id == candidate.tenant_id
                && host.cloud_instance_id.as_deref() == Some(cloud_id)
        })
    {
        // 回填空位（含把这次看到的实例 ID 补进去）：先由 agentd 建的对象当时可能
        // 还没读到元数据，不补的话下一次匹配又会退回 host_name。
        let mut matched = host.clone();
        backfill_host(&mut matched, candidate);
        return HostResolution {
            host: matched,
            resolution: ResolutionResult {
                object_kind: ObjectKind::Host,
                status: ResolutionStatus::Matched,
                matched_id: Some(host.host_id),
                confidence: Confidence::High,
                rule_name: "host.cloud_instance_id".to_string(),
                matched_identifiers: vec![IdentifierMatch {
                    key: "cloud_instance_id".to_string(),
                    value: cloud_id.to_string(),
                }],
                conflicting_ids: Vec::new(),
            },
        };
    }

    // 硬件 / 虚拟化层的 UUID：虚拟化或硬件分配，**镜像克隆不会复用**。
    // 放在 `machine_id` 之前 —— 后者是系统自证，克隆镜像会让多台机带同一个值。
    if let Some(hardware_uuid) = candidate.hardware_uuid.as_deref()
        && let Some(host) = catalog.hosts.iter().find(|host| {
            host.tenant_id == candidate.tenant_id
                && host.hardware_uuid.as_deref() == Some(hardware_uuid)
        })
    {
        let mut matched = host.clone();
        backfill_host(&mut matched, candidate);
        return HostResolution {
            host: matched,
            resolution: ResolutionResult {
                object_kind: ObjectKind::Host,
                status: ResolutionStatus::Matched,
                matched_id: Some(host.host_id),
                confidence: Confidence::High,
                rule_name: "host.hardware_uuid".to_string(),
                matched_identifiers: vec![IdentifierMatch {
                    key: "hardware_uuid".to_string(),
                    value: hardware_uuid.to_string(),
                }],
                conflicting_ids: Vec::new(),
            },
        };
    }

    // 机器自证（`/etc/machine-id`）：克隆镜像会让多台机器带同一个值，所以命中时
    // 还要看更强的证据有没有冲突 ——
    //   候选与已有行的 cloud_instance_id / hardware_uuid 都存在且不同 → 不是同一台。
    // 不挡的后果（现场）：三台克隆机共用 machine_id，第二、三台的发现快照被静默
    // 并到第一台上，页面表现是「装了 agentd 却显示无 Agent」。
    if let Some(machine_id) = candidate.machine_id.as_deref()
        && let Some(host) = catalog.hosts.iter().find(|host| {
            host.machine_id.as_deref() == Some(machine_id)
                && !host_identity_conflicts(host, candidate)
        })
    {
        let mut matched = host.clone();
        backfill_host(&mut matched, candidate);
        return HostResolution {
            host: matched,
            resolution: ResolutionResult {
                object_kind: ObjectKind::Host,
                status: ResolutionStatus::Matched,
                matched_id: Some(host.host_id),
                confidence: Confidence::High,
                rule_name: "host.machine_id".to_string(),
                matched_identifiers: vec![IdentifierMatch {
                    key: "machine_id".to_string(),
                    value: host.machine_id.clone().unwrap_or_default(),
                }],
                conflicting_ids: Vec::new(),
            },
        };
    }

    if let Some(host) = catalog
        .hosts
        .iter()
        .find(|host| host.tenant_id == candidate.tenant_id && host.host_name == candidate.host_name)
    {
        // 按名字命中也要回填：这条路径恰恰是"agent 先建、云侧后到"的常见形态。
        let mut matched = host.clone();
        backfill_host(&mut matched, candidate);
        return HostResolution {
            host: matched,
            resolution: ResolutionResult {
                object_kind: ObjectKind::Host,
                status: ResolutionStatus::Matched,
                matched_id: Some(host.host_id),
                confidence: Confidence::Medium,
                rule_name: "host.host_name".to_string(),
                matched_identifiers: vec![IdentifierMatch {
                    key: "host_name".to_string(),
                    value: host.host_name.clone(),
                }],
                conflicting_ids: Vec::new(),
            },
        };
    }

    // 稳定 key 的优先级与匹配顺序一致：云平台给的 > 硬件 > 机器自证 > 名字。
    // 取**更强**的证据做 key：克隆机即使 machine_id 撞车，cloud/hardware 也能拆开。
    let host_key = candidate
        .cloud_instance_id
        .clone()
        .or_else(|| candidate.hardware_uuid.clone())
        .or_else(|| candidate.machine_id.clone())
        .unwrap_or_else(|| candidate.host_name.clone());
    let host = HostInventory {
        host_id: stable_uuid("host", &host_key),
        tenant_id: candidate.tenant_id,
        environment_id: candidate.environment_id,
        host_name: candidate.host_name.clone(),
        machine_id: candidate.machine_id.clone(),
        hardware_uuid: candidate.hardware_uuid.clone(),
        cloud_instance_id: candidate.cloud_instance_id.clone(),
        cloud_account: candidate.cloud_account.clone(),
        os_name: candidate.os_name.clone(),
        os_version: candidate.os_version.clone(),
        os_type: candidate.os_type.clone(),
        arch: candidate.arch.clone(),
        cloud: candidate.cloud.clone(),
        created_at: now,
        last_inventory_at: now,
        // 这里只是「新建一个候选」，存活/作用域由 `materialize_candidates` 在落地前统一填。
        stale_at: None,
        miss_count: 0,
        ingest_scope: None,
    };

    HostResolution {
        host: host.clone(),
        resolution: ResolutionResult {
            object_kind: ObjectKind::Host,
            status: ResolutionStatus::Created,
            matched_id: Some(host.host_id),
            confidence: Confidence::High,
            rule_name: "host.create".to_string(),
            matched_identifiers: collect_identifiers([
                ("host_name", Some(host.host_name.clone())),
                ("machine_id", host.machine_id.clone()),
                ("cloud_instance_id", host.cloud_instance_id.clone()),
            ]),
            conflicting_ids: Vec::new(),
        },
    }
}

pub fn resolve_network_candidate(
    catalog: &mut InMemoryCatalog,
    candidate: &NetworkSegmentCandidate,
    now: DateTime<Utc>,
) -> NetworkResolution {
    // 端侧发现的网段如果**全局恰好对应一个云子网**，就直接认领它：不新建段、不改归属。
    // 一台机在 `10.118.0.0/24` 上，云上该 /24 就在 vpc-lab 里 —— 这是事实，不是猜测。
    // 候选有 0 个或多个（两个 VPC 用同一个 /24）就不合并，回落到兜底域。
    // 只认物理层：容器桥 / overlay 的网段不是「这台机在 VPC 里的位置」。
    if candidate.external_ref.is_none()
        && candidate.parent_external_ref.is_none()
        && candidate.iface_layer == atlas_domain::NetworkLayer::Physical
        && let Some(segment) = unique_cloud_segment_for_edge(&catalog.network_segments, candidate)
    {
        return NetworkResolution {
            segment: segment.clone(),
            resolution: ResolutionResult {
                object_kind: ObjectKind::NetworkSegment,
                status: ResolutionStatus::Matched,
                matched_id: Some(segment.network_segment_id),
                confidence: Confidence::High,
                rule_name: "network_segment.adopt_cloud_subnet".to_string(),
                matched_identifiers: collect_identifiers([("cidr", candidate.cidr.clone())]),
                conflicting_ids: Vec::new(),
            },
        };
    }

    // 归属先算：命中已有段时也要把归属刷新（VPC 换了就是换了）。
    let domain_id = match candidate.parent_external_ref.as_deref() {
        Some(vpc_ref) => {
            ensure_cloud_network_domain(catalog, candidate.tenant_id, vpc_ref, None, None, now)
        }
        None => ensure_default_network_domain(catalog, candidate.tenant_id, now),
    };

    let segment_name = candidate
        .segment_name
        .clone()
        .or_else(|| candidate.cidr.clone())
        .or_else(|| {
            candidate
                .ip_addr
                .as_ref()
                .map(|ip| format!("unresolved:{ip}"))
        })
        .unwrap_or_else(|| "unresolved".to_string());

    // 先按云侧 SubnetId 找（改名 / 改 CIDR 都不该分裂成两个段），再退回同域内按 CIDR 合并。
    // **不能跨域按 CIDR 合并**：端侧的 `10.118.0.0/24` 与云上 vpc-lab 的子网字符串相等，
    // 跨域匹配会把云子网搬进兜底域（VPC 变空，主机全落到 default）。
    let stable_id = candidate
        .external_ref
        .as_deref()
        .map(|external_ref| segment_uuid(candidate.tenant_id, Some(external_ref), "", ""));
    let matched = stable_id
        .and_then(|id| {
            catalog
                .network_segments
                .iter()
                .find(|segment| segment.network_segment_id == id)
        })
        .map(|segment| (segment.clone(), "network_segment.external_ref"))
        .or_else(|| {
            catalog
                .network_segments
                .iter()
                .find(|segment| {
                    // 只在**同一个域**里按 CIDR 合并。反例（现场真实事故）：端侧把
                    // `10.118.0.13/24` 归一化成 `10.118.0.0/24` 后，它就与云上 vpc-lab
                    // 的子网字符串相等 —— 端侧帧命中后把段的归属改成兜底域，VPC 变成
                    // 「0 子网 0 台主机」，主机全跑到了 default 里。
                    segment.network_domain_id == Some(domain_id)
                        && candidate
                            .cidr
                            .as_ref()
                            .zip(segment.cidr.as_ref())
                            .is_some_and(|(candidate_cidr, segment_cidr)| {
                                candidate_cidr == segment_cidr
                            })
                })
                .map(|segment| (segment.clone(), "network_segment.cidr"))
        });

    if let Some((existing, rule_name)) = matched {
        // 命中不等于什么都不做：云侧对名称 / CIDR / 网关 / 归属是权威，
        // 不刷新的话段会永远停在第一次被看到时的样子（改名、换 VPC 都进不来）。
        let mut refreshed = existing.clone();
        if let Some(name) = candidate
            .segment_name
            .as_ref()
            .filter(|name| !name.trim().is_empty())
        {
            refreshed.name = name.clone();
        }
        if candidate.cidr.is_some() {
            refreshed.cidr = candidate.cidr.clone();
        }
        if candidate.gateway_ip.is_some() {
            refreshed.gateway_ip = candidate.gateway_ip.clone();
        }
        refreshed.network_domain_id = Some(domain_id);
        if candidate.external_ref.is_some() {
            refreshed.external_ref = candidate.external_ref.clone();
        }
        // 云侧属性只在本帧真的带了的时候覆盖：端侧帧不能把云上已有的地域/标签擦掉。
        if candidate.region.is_some() {
            refreshed.region = candidate.region.clone();
        }
        if candidate.region_name.is_some() {
            refreshed.region_name = candidate.region_name.clone();
        }
        if candidate.zone.is_some() {
            refreshed.zone = candidate.zone.clone();
        }
        if candidate.route_table_id.is_some() {
            refreshed.route_table_id = candidate.route_table_id.clone();
        }
        if candidate.network_acl_id.is_some() {
            refreshed.network_acl_id = candidate.network_acl_id.clone();
        }
        if candidate.tags.is_some() {
            refreshed.tags = candidate.tags.clone();
        }
        refreshed.updated_at = now;
        upsert_segment(catalog, refreshed.clone());

        let matched_id = refreshed.network_segment_id;
        return NetworkResolution {
            segment: refreshed,
            resolution: ResolutionResult {
                object_kind: ObjectKind::NetworkSegment,
                status: ResolutionStatus::Matched,
                matched_id: Some(matched_id),
                confidence: Confidence::High,
                rule_name: rule_name.to_string(),
                matched_identifiers: collect_identifiers([
                    ("cidr", existing.cidr.clone()),
                    ("external_ref", candidate.external_ref.clone()),
                ]),
                conflicting_ids: Vec::new(),
            },
        };
    }

    let segment = NetworkSegment {
        network_segment_id: segment_uuid(
            candidate.tenant_id,
            candidate.external_ref.as_deref(),
            &candidate
                .cidr
                .clone()
                .or_else(|| candidate.segment_name.clone())
                .or_else(|| candidate.ip_addr.clone())
                .unwrap_or_else(|| "unresolved".to_string()),
            &segment_name,
        ),
        tenant_id: candidate.tenant_id,
        network_domain_id: Some(domain_id),
        environment_id: candidate.environment_id,
        external_ref: candidate.external_ref.clone(),
        name: segment_name,
        cidr: candidate.cidr.clone(),
        gateway_ip: candidate.gateway_ip.clone(),
        address_family: if candidate
            .cidr
            .as_deref()
            .or(candidate.ip_addr.as_deref())
            .is_some_and(|value| value.contains(':'))
        {
            atlas_domain::AddressFamily::Ipv6
        } else {
            atlas_domain::AddressFamily::Ipv4
        },
        region: candidate.region.clone(),
        region_name: candidate.region_name.clone(),
        zone: candidate.zone.clone(),
        route_table_id: candidate.route_table_id.clone(),
        network_acl_id: candidate.network_acl_id.clone(),
        tags: candidate.tags.clone(),
        cloud_account: None,
        stale_at: None,
        miss_count: 0,
        ingest_scope: None,
        created_at: now,
        updated_at: now,
    };

    NetworkResolution {
        segment: segment.clone(),
        resolution: ResolutionResult {
            object_kind: ObjectKind::NetworkSegment,
            status: ResolutionStatus::Created,
            matched_id: Some(segment.network_segment_id),
            confidence: Confidence::Medium,
            rule_name: "network_segment.create".to_string(),
            matched_identifiers: collect_identifiers([
                ("segment_name", Some(segment.name.clone())),
                ("cidr", segment.cidr.clone()),
                ("ip_addr", candidate.ip_addr.clone()),
            ]),
            conflicting_ids: Vec::new(),
        },
    }
}

pub fn materialize_host_network(
    catalog: &mut InMemoryCatalog,
    host_candidate: &HostCandidate,
    network_candidate: &NetworkSegmentCandidate,
    now: DateTime<Utc>,
) -> HostNetworkMaterialization {
    let host_resolution = resolve_host_candidate(catalog, host_candidate, now);
    let network_resolution = resolve_network_candidate(catalog, network_candidate, now);

    upsert_host(catalog, host_resolution.host.clone());
    upsert_segment(catalog, network_resolution.segment.clone());

    let assoc = network_candidate.ip_addr.as_ref().map(|ip_addr| {
        if let Some(existing) = catalog.host_net_assocs.iter().find(|assoc| {
            assoc.host_id == host_resolution.host.host_id
                && assoc.network_segment_id == network_resolution.segment.network_segment_id
                && assoc.ip_addr == *ip_addr
                && assoc.validity.valid_to.is_none()
        }) {
            // 关联身份是 (主机, 段, 地址)，窗口起点保留最早一次；但网卡名与层级以
            // **最新一次观测**为准（网卡换了、层的判定改了都要能跟过来）。
            let mut refreshed = existing.clone();
            refreshed.iface_name = network_candidate.iface_name.clone();
            refreshed.layer = network_candidate.iface_layer;
            refreshed.updated_at = now;
            refreshed
        } else {
            let assoc = HostNetAssoc {
                assoc_id: stable_uuid(
                    "host_net_assoc",
                    &format!(
                        "{}:{}:{}",
                        host_resolution.host.host_id,
                        network_resolution.segment.network_segment_id,
                        ip_addr
                    ),
                ),
                tenant_id: host_candidate.tenant_id,
                host_id: host_resolution.host.host_id,
                network_segment_id: network_resolution.segment.network_segment_id,
                ip_addr: ip_addr.clone(),
                iface_name: network_candidate.iface_name.clone(),
                layer: network_candidate.iface_layer,
                network_interface_id: None,
                network_interface_external_ref: None,
                validity: ValidityWindow {
                    valid_from: now,
                    valid_to: None,
                },
                created_at: now,
                updated_at: now,
            };
            catalog.host_net_assocs.push(assoc.clone());
            assoc
        }
    });

    HostNetworkMaterialization {
        host: host_resolution.host,
        segment: network_resolution.segment,
        assoc,
        host_resolution: host_resolution.resolution,
        segment_resolution: network_resolution.resolution,
    }
}

/// 端侧 CIDR 对应的**唯一**云子网。0 个或多个 → `None`（不猜）。
///
/// 只认活着的、带 `SubnetId` 的段：已退役的子网不应被 agent 的帧复活，
/// 没有 `SubnetId` 的段也不能证明自己是云侧子网。
fn unique_cloud_segment_for_edge<'a>(
    segments: &'a [NetworkSegment],
    candidate: &NetworkSegmentCandidate,
) -> Option<&'a NetworkSegment> {
    let cidr = candidate.cidr.as_deref()?;
    let mut matched = segments.iter().filter(|segment| {
        segment.external_ref.is_some()
            && segment.stale_at.is_none()
            && segment.cidr.as_deref() == Some(cidr)
    });
    let first = matched.next()?;
    matched.next().is_none().then_some(first)
}

/// 云侧 VPC → `NetworkDomain`。身份是 **VpcId**（改名不换域）。
///
/// 为什么 VPC 不挂在 `default` 域下：域是「地址空间」，VPC 就是它的定义；
/// 全塞进 default 会让「这台机在哪个网络里」这个问题永远只剩一个答案。
pub(crate) fn ensure_cloud_network_domain(
    catalog: &mut InMemoryCatalog,
    tenant_id: TenantId,
    external_ref: &str,
    name: Option<&str>,
    cidr: Option<&str>,
    now: DateTime<Utc>,
) -> Uuid {
    let id = stable_uuid("network_domain", &format!("{}:{external_ref}", tenant_id.0));
    // 名字与 CIDR 以云侧为准：VPC 改名 / 扩段都要能进来，否则域会永远停在第一次被看到时的样子。
    let refreshed_name = name
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string);
    if let Some(domain) = catalog
        .network_domains
        .iter_mut()
        .find(|domain| domain.network_domain_id == id)
    {
        if let Some(name) = refreshed_name {
            domain.name = name;
        }
        if cidr.is_some() {
            domain.cidr = cidr.map(str::to_string);
        }
        domain.updated_at = now;
        return domain.network_domain_id;
    }

    catalog.network_domains.push(NetworkDomain {
        network_domain_id: id,
        tenant_id,
        environment_id: None,
        external_ref: Some(external_ref.to_string()),
        name: refreshed_name.unwrap_or_else(|| external_ref.to_string()),
        kind: NetworkDomainKind::Vpc,
        cidr: cidr.map(str::to_string),
        region: None,
        region_name: None,
        tags: None,
        description: Some(format!("cloud vpc {external_ref}")),
        cloud_account: None,
        stale_at: None,
        miss_count: 0,
        ingest_scope: None,
        created_at: now,
        updated_at: now,
    });
    id
}

/// 段的稳定键：有云侧 `SubnetId` 就用它，没有就退回老的口径（端侧没有云 ID）。
fn segment_uuid(
    tenant_id: TenantId,
    external_ref: Option<&str>,
    fallback_key: &str,
    segment_name: &str,
) -> Uuid {
    match external_ref {
        Some(external_ref) => stable_uuid(
            "network_segment",
            &format!("{}:{external_ref}", tenant_id.0),
        ),
        None => stable_uuid(
            "network_segment",
            &format!("{}:{}:{}", tenant_id.0, fallback_key, segment_name),
        ),
    }
}

fn ensure_default_network_domain(
    catalog: &mut InMemoryCatalog,
    tenant_id: TenantId,
    now: DateTime<Utc>,
) -> Uuid {
    if let Some(domain) = catalog
        .network_domains
        .iter()
        .find(|domain| domain.tenant_id == tenant_id && domain.name == "default")
    {
        return domain.network_domain_id;
    }

    let domain = NetworkDomain {
        network_domain_id: stable_uuid("network_domain", &format!("{}:default", tenant_id.0)),
        tenant_id,
        environment_id: None,
        external_ref: None,
        name: "default".to_string(),
        kind: NetworkDomainKind::Unknown,
        cidr: None,
        region: None,
        region_name: None,
        tags: None,
        description: Some("auto-created default network domain".to_string()),
        cloud_account: None,
        stale_at: None,
        miss_count: 0,
        ingest_scope: None,
        created_at: now,
        updated_at: now,
    };
    let id = domain.network_domain_id;
    catalog.network_domains.push(domain);
    id
}

/// `cidr` 是否包含 `ip`；是则返回前缀长度（最长前缀匹配用）。只处理 IPv4。
///
/// 为什么要它：云侧不一定给主机的 `SubnetId`（`subvpcid` 为空或没采），
/// 但私网 IP 一定在某个子网的 CIDR 里。用包含关系兜底，比「主机没地址」强得多。
pub(crate) fn cidr_contains(cidr: &str, ip: &str) -> Option<u8> {
    use std::net::Ipv4Addr;
    let (network, prefix) = cidr.trim().split_once('/')?;
    let prefix: u8 = prefix.trim().parse().ok()?;
    if prefix > 32 {
        return None;
    }
    let network: Ipv4Addr = network.trim().parse().ok()?;
    let ip: Ipv4Addr = ip.trim().parse().ok()?;
    let mask = if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix)
    };
    (u32::from(network) & mask == u32::from(ip) & mask).then_some(prefix)
}

/// 这台主机属于哪个网段：优先云侧的 `SubnetId`，否则按 CIDR 包含（最长前缀）兜底。
pub(crate) fn find_segment_for_host(
    catalog: &InMemoryCatalog,
    candidate: &HostCandidate,
) -> Option<Uuid> {
    if let Some(subnet_ref) = candidate.subnet_external_ref.as_deref() {
        let id = segment_uuid(candidate.tenant_id, Some(subnet_ref), "", "");
        if catalog
            .network_segments
            .iter()
            .any(|segment| segment.network_segment_id == id)
        {
            return Some(id);
        }
    }

    let ip = candidate.ip_addr.as_deref()?;
    catalog
        .network_segments
        .iter()
        .filter(|segment| segment.tenant_id == candidate.tenant_id)
        .filter_map(|segment| {
            let cidr = segment.cidr.as_deref()?;
            cidr_contains(cidr, ip).map(|prefix| (prefix, segment.network_segment_id))
        })
        // 最长前缀胜出：10.0.0.0/8 与 10.1.0.0/16 同时命中时，选后者。
        .max_by_key(|(prefix, _)| *prefix)
        .map(|(_, id)| id)
}

/// 关联 ID：同 `(host, segment, ip)` 已有敞开关联则复用；若历史行已封口，
/// 重现时生成新 ID 开新 interval（设计 §5.4.2 规则 8）。
pub(crate) fn host_net_assoc_id(
    catalog: &InMemoryCatalog,
    host_id: Uuid,
    segment_id: Uuid,
    ip_addr: &str,
    now: DateTime<Utc>,
) -> Uuid {
    if let Some(open) = catalog.host_net_assocs.iter().find(|assoc| {
        assoc.validity.valid_to.is_none()
            && assoc.host_id == host_id
            && assoc.network_segment_id == segment_id
            && assoc.ip_addr == ip_addr
    }) {
        return open.assoc_id;
    }
    let base = stable_uuid(
        "host_net_assoc",
        &format!("{host_id}:{segment_id}:{ip_addr}"),
    );
    let has_history = catalog.host_net_assocs.iter().any(|assoc| {
        assoc.host_id == host_id
            && assoc.network_segment_id == segment_id
            && assoc.ip_addr == ip_addr
    });
    if !has_history
        && !catalog
            .host_net_assocs
            .iter()
            .any(|assoc| assoc.assoc_id == base)
    {
        return base;
    }
    let seed = format!(
        "{host_id}:{segment_id}:{ip_addr}:{}",
        now.timestamp_nanos_opt().unwrap_or_default()
    );
    let mut candidate = stable_uuid("host_net_assoc", &seed);
    let mut counter = 0u32;
    while catalog
        .host_net_assocs
        .iter()
        .any(|assoc| assoc.assoc_id == candidate)
    {
        counter += 1;
        candidate = stable_uuid("host_net_assoc", &format!("{seed}:{counter}"));
    }
    candidate
}

/// 主机 ↔ 网段的关联（带地址）。没有 `ip_addr` 就没有关联。
pub(crate) fn host_net_assoc_for(
    catalog: &InMemoryCatalog,
    candidate: &HostCandidate,
    host_id: Uuid,
    now: DateTime<Utc>,
) -> Option<HostNetAssoc> {
    let ip_addr = candidate.ip_addr.as_deref()?;
    let segment_id = find_segment_for_host(catalog, candidate)?;
    let assoc_id = host_net_assoc_id(catalog, host_id, segment_id, ip_addr, now);
    // 与已有敞开关联合并：主机摘要只是兜底来源，不能覆盖 ENI 补全的链路字段、
    // 也不能把最早 valid_from / agent iface_name 丢掉（设计 §5.4.1）。
    let existing = catalog.host_net_assocs.iter().find(|assoc| {
        assoc.host_id == host_id
            && assoc.network_segment_id == segment_id
            && assoc.ip_addr == ip_addr
            && assoc.validity.valid_to.is_none()
    });
    let (valid_from, iface_name, network_interface_id, network_interface_external_ref, created_at) =
        match existing {
            Some(assoc) => (
                assoc.validity.valid_from,
                assoc.iface_name.clone(),
                assoc.network_interface_id,
                assoc.network_interface_external_ref.clone(),
                assoc.created_at,
            ),
            None => (now, None, None, None, now),
        };
    Some(HostNetAssoc {
        assoc_id,
        tenant_id: candidate.tenant_id,
        host_id,
        network_segment_id: segment_id,
        ip_addr: ip_addr.to_string(),
        iface_name,
        // 云侧主机只靠子网归属：那是它的物理位置。
        layer: atlas_domain::NetworkLayer::Physical,
        network_interface_id,
        network_interface_external_ref,
        validity: ValidityWindow {
            valid_from,
            valid_to: None,
        },
        created_at,
        updated_at: now,
    })
}

fn upsert_host(catalog: &mut InMemoryCatalog, host: HostInventory) {
    if let Some(existing) = catalog
        .hosts
        .iter_mut()
        .find(|existing| existing.host_id == host.host_id)
    {
        *existing = host;
    } else {
        catalog.hosts.push(host);
    }
}

pub(crate) fn upsert_segment(catalog: &mut InMemoryCatalog, segment: NetworkSegment) {
    if let Some(existing) = catalog
        .network_segments
        .iter_mut()
        .find(|existing| existing.network_segment_id == segment.network_segment_id)
    {
        *existing = segment;
    } else {
        catalog.network_segments.push(segment);
    }
}

fn collect_identifiers<const N: usize>(
    values: [(&'static str, Option<String>); N],
) -> Vec<IdentifierMatch> {
    values
        .into_iter()
        .filter_map(|(key, value)| value.map(|value| (key, value)))
        .map(|(key, value)| IdentifierMatch {
            key: key.to_string(),
            value,
        })
        .collect()
}

fn stable_uuid(namespace: &str, key: &str) -> Uuid {
    let mut bytes = [0u8; 16];
    let left = fxhash(namespace, key, "a").to_be_bytes();
    let right = fxhash(namespace, key, "b").to_be_bytes();
    bytes[..8].copy_from_slice(&left);
    bytes[8..].copy_from_slice(&right);
    Uuid::from_bytes(bytes)
}

fn fxhash(namespace: &str, key: &str, salt: &str) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    let mut hasher = DefaultHasher::new();
    ("wist-atlas", namespace, key, salt).hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use atlas_domain::{EnvironmentId, IngestEnvelope, IngestMode, SourceKind};
    use chrono::Utc;

    use super::*;

    fn tenant_id() -> TenantId {
        TenantId(Uuid::new_v4())
    }

    fn host_candidate(tenant_id: TenantId) -> HostCandidate {
        HostCandidate {
            tenant_id,
            environment_id: Some(EnvironmentId(Uuid::new_v4())),
            source_kind: SourceKind::BatchImport,
            external_ref: None,
            host_name: "laptop-01".to_string(),
            machine_id: Some("machine-01".to_string()),
            hardware_uuid: None,
            cloud_instance_id: None,
            cloud_account: None,
            os_name: Some("linux".to_string()),
            os_version: Some("6.8".to_string()),
            os_type: Some("linux".to_string()),
            arch: Some("x86_64".to_string()),
            ip_addr: None,
            subnet_external_ref: None,
            cloud: None,
        }
    }

    fn network_candidate(tenant_id: TenantId) -> NetworkSegmentCandidate {
        NetworkSegmentCandidate {
            tenant_id,
            environment_id: None,
            source_kind: SourceKind::BatchImport,
            segment_name: None,
            cidr: Some("192.168.0.0/24".to_string()),
            gateway_ip: Some("192.168.0.1".to_string()),
            ip_addr: Some("192.168.0.10".to_string()),
            host_name: Some("laptop-01".to_string()),
            machine_id: Some("machine-01".to_string()),
            iface_name: Some("wlan0".to_string()),
            iface_layer: atlas_domain::NetworkLayer::Physical,
            external_ref: None,
            parent_external_ref: None,
            region: None,
            region_name: None,
            zone: None,
            route_table_id: None,
            network_acl_id: None,
            tags: None,
            cloud_account: None,
        }
    }

    /// 回填要真的落进 catalog（否则下一轮又回到空值）。
    #[test]
    fn materialize_persists_backfilled_attributes() {
        let tenant_id = tenant_id();
        let mut catalog = InMemoryCatalog::default();
        let now = Utc::now();

        let mut from_agent = host_candidate(tenant_id);
        from_agent.machine_id = Some("machine-abc".to_string());
        from_agent.cloud_instance_id = Some("ins-123".to_string());
        from_agent.os_name = None;
        from_agent.arch = None;
        materialize_host_network(
            &mut catalog,
            &from_agent,
            &network_candidate(tenant_id),
            now,
        );
        assert!(catalog.hosts[0].os_name.is_none(), "起点应为空");

        let mut cloud_only = host_candidate(tenant_id);
        cloud_only.machine_id = None;
        cloud_only.cloud_instance_id = Some("ins-123".to_string());
        cloud_only.os_name = Some("Ubuntu Server 24.04 LTS 64bit".to_string());
        cloud_only.arch = Some("x86_64".to_string());
        materialize_host_network(
            &mut catalog,
            &cloud_only,
            &network_candidate(tenant_id),
            now,
        );

        assert_eq!(catalog.hosts.len(), 1, "不能多出一个节点");
        assert_eq!(
            catalog.hosts[0].os_name.as_deref(),
            Some("Ubuntu Server 24.04 LTS 64bit")
        );
        assert_eq!(catalog.hosts[0].arch.as_deref(), Some("x86_64"));
    }

    /// 命中时只补空位：云侧带来 os/arch，agentd 先建的对象里这些是空的。
    #[test]
    fn matched_host_backfills_empty_attributes() {
        let tenant_id = tenant_id();
        let mut catalog = InMemoryCatalog::default();
        let now = Utc::now();

        let mut from_agent = host_candidate(tenant_id);
        from_agent.machine_id = Some("machine-abc".to_string());
        from_agent.cloud_instance_id = Some("ins-123".to_string());
        from_agent.os_name = None;
        from_agent.arch = None;
        let first = resolve_host_candidate(&catalog, &from_agent, now);
        catalog.hosts.push(first.host.clone());

        let mut cloud_only = host_candidate(tenant_id);
        cloud_only.host_name = "order-api-01".to_string();
        cloud_only.machine_id = None;
        cloud_only.cloud_instance_id = Some("ins-123".to_string());
        cloud_only.os_name = Some("Ubuntu Server 24.04 LTS 64bit".to_string());
        cloud_only.arch = Some("x86_64".to_string());
        let second = resolve_host_candidate(&catalog, &cloud_only, now);

        assert!(matches!(
            second.resolution.status,
            ResolutionStatus::Matched
        ));
        assert_eq!(
            second.host.os_name.as_deref(),
            Some("Ubuntu Server 24.04 LTS 64bit"),
            "空位要补上"
        );
        assert_eq!(second.host.arch.as_deref(), Some("x86_64"));
        assert_eq!(
            second.host.machine_id.as_deref(),
            Some("machine-abc"),
            "已有值不能被覆盖"
        );
        assert_eq!(
            second.host.host_name, "laptop-01",
            "host_name 不回填 —— 改名不是补空位"
        );
    }

    /// 两个来源都给了值时**不覆盖**：否则结果随到达顺序漂移。
    #[test]
    fn matched_host_never_overwrites_an_existing_value() {
        let tenant_id = tenant_id();
        let mut catalog = InMemoryCatalog::default();
        let now = Utc::now();

        let mut from_agent = host_candidate(tenant_id);
        from_agent.machine_id = Some("machine-abc".to_string());
        from_agent.cloud_instance_id = Some("ins-123".to_string());
        from_agent.os_name = Some("Ubuntu".to_string());
        let first = resolve_host_candidate(&catalog, &from_agent, now);
        catalog.hosts.push(first.host.clone());

        let mut cloud_only = host_candidate(tenant_id);
        cloud_only.machine_id = None;
        cloud_only.cloud_instance_id = Some("ins-123".to_string());
        cloud_only.os_name = Some("Ubuntu Server 24.04 LTS 64bit".to_string());
        let second = resolve_host_candidate(&catalog, &cloud_only, now);

        assert_eq!(
            second.host.os_name.as_deref(),
            Some("Ubuntu"),
            "冲突留给置信度评估，这一层不覆盖"
        );
    }

    /// 云实例 ID 是双来源归并的确定性键：云 API 先到、agentd 后到，必须并成一台。
    #[test]
    fn cloud_instance_id_merges_the_two_sources_into_one_host() {
        let tenant_id = tenant_id();
        let mut catalog = InMemoryCatalog::default();
        let now = Utc::now();

        // 云 API 先到：只有实例 ID，没有 machine_id（云平台不知道 /etc/machine-id）。
        let mut cloud_only = host_candidate(tenant_id);
        cloud_only.host_name = "order-api-01".to_string();
        cloud_only.machine_id = None;
        cloud_only.cloud_instance_id = Some("ins-123".to_string());
        let first = resolve_host_candidate(&mut catalog, &cloud_only, now);
        assert!(matches!(first.resolution.status, ResolutionStatus::Created));
        catalog.hosts.push(first.host.clone());

        // agentd 后到：自证 machine_id + 元数据读到同一个实例 ID，主机名却不同
        // （云上改过名）。按名字匹配会分裂成两个节点，必须按实例 ID 合并。
        let mut from_agent = host_candidate(tenant_id);
        from_agent.host_name = "CADDY-TEST-01".to_string();
        from_agent.machine_id = Some("machine-abc".to_string());
        from_agent.cloud_instance_id = Some("ins-123".to_string());
        let second = resolve_host_candidate(&mut catalog, &from_agent, now);

        assert!(
            matches!(second.resolution.status, ResolutionStatus::Matched),
            "应按实例 ID 命中已有对象，实际: {:?}",
            second.resolution
        );
        assert_eq!(second.resolution.rule_name, "host.cloud_instance_id");
        assert_eq!(second.host.host_id, first.host.host_id, "必须并成同一台");
        assert_eq!(catalog.hosts.len(), 1);
    }

    /// 另一条路径：agentd 先建（当时还没读到元数据），云 API 后到，也要并上。
    #[test]
    fn cloud_candidate_merges_into_a_host_created_by_agentd() {
        let tenant_id = tenant_id();
        let mut catalog = InMemoryCatalog::default();
        let now = Utc::now();

        let mut from_agent = host_candidate(tenant_id);
        from_agent.host_name = "caddy-test-01".to_string();
        from_agent.machine_id = Some("machine-abc".to_string());
        from_agent.cloud_instance_id = Some("ins-123".to_string());
        let first = resolve_host_candidate(&mut catalog, &from_agent, now);
        catalog.hosts.push(first.host.clone());

        let mut cloud_only = host_candidate(tenant_id);
        cloud_only.host_name = "order-api-01".to_string();
        cloud_only.machine_id = None;
        cloud_only.cloud_instance_id = Some("ins-123".to_string());
        let second = resolve_host_candidate(&mut catalog, &cloud_only, now);

        assert!(matches!(
            second.resolution.status,
            ResolutionStatus::Matched
        ));
        assert_eq!(second.host.host_id, first.host.host_id);
    }

    #[test]
    fn materialize_host_and_network_creates_all_core_objects() {
        let tenant_id = tenant_id();
        let mut catalog = InMemoryCatalog::default();
        let now = Utc::now();

        let materialized = materialize_host_network(
            &mut catalog,
            &host_candidate(tenant_id),
            &network_candidate(tenant_id),
            now,
        );

        assert_eq!(catalog.hosts.len(), 1);
        assert_eq!(catalog.network_domains.len(), 1);
        assert_eq!(catalog.network_segments.len(), 1);
        assert_eq!(catalog.host_net_assocs.len(), 1);
        assert!(matches!(
            materialized.host_resolution.status,
            ResolutionStatus::Created
        ));
        assert!(matches!(
            materialized.segment_resolution.status,
            ResolutionStatus::Created
        ));
        assert_eq!(
            materialized
                .assoc
                .as_ref()
                .map(|assoc| assoc.ip_addr.as_str()),
            Some("192.168.0.10")
        );
    }

    #[test]
    fn materialize_reuses_existing_host_and_segment() {
        let tenant_id = tenant_id();
        let mut catalog = InMemoryCatalog::default();
        let now = Utc::now();

        let first = materialize_host_network(
            &mut catalog,
            &host_candidate(tenant_id),
            &network_candidate(tenant_id),
            now,
        );
        let second = materialize_host_network(
            &mut catalog,
            &host_candidate(tenant_id),
            &network_candidate(tenant_id),
            now,
        );

        assert_eq!(catalog.hosts.len(), 1);
        assert_eq!(catalog.network_segments.len(), 1);
        assert_eq!(catalog.host_net_assocs.len(), 1);
        assert!(matches!(
            second.host_resolution.status,
            ResolutionStatus::Matched
        ));
        assert!(matches!(
            second.segment_resolution.status,
            ResolutionStatus::Matched
        ));
        assert_eq!(first.host.host_id, second.host.host_id);
        assert_eq!(
            first.segment.network_segment_id,
            second.segment.network_segment_id
        );
    }

    #[test]
    fn ingest_envelope_mode_is_available_to_pipeline_callers() {
        let envelope = IngestEnvelope {
            ingest_id: "ing-1".to_string(),
            source_kind: SourceKind::BatchImport,
            source_name: "fixture".to_string(),
            ingest_mode: IngestMode::BatchUpsert,
            tenant_id: tenant_id(),
            environment_id: None,
            observed_at: None,
            received_at: Utc::now(),
            payload_ref: None,
            payload_inline: None,
            metadata: BTreeMap::new(),
        };

        assert_eq!(envelope.ingest_mode, IngestMode::BatchUpsert);
    }

    /// 克隆镜像会让多台机共用同一个 `machine_id`；云实例不同就不能合并。
    #[test]
    fn cloned_machine_id_with_different_cloud_instance_stays_two_hosts() {
        let tenant_id = tenant_id();
        let mut catalog = InMemoryCatalog::default();
        let now = Utc::now();

        let mut first = host_candidate(tenant_id);
        first.host_name = "host-a".to_string();
        first.machine_id = Some("clone-mid".to_string());
        first.cloud_instance_id = Some("ins-a".to_string());
        first.hardware_uuid = Some("hw-a".to_string());
        let first = resolve_host_candidate(&catalog, &first, now);
        assert_eq!(first.resolution.status, ResolutionStatus::Created);
        catalog.hosts.push(first.host.clone());

        let mut second = host_candidate(tenant_id);
        second.host_name = "host-b".to_string();
        second.machine_id = Some("clone-mid".to_string());
        second.cloud_instance_id = Some("ins-b".to_string());
        second.hardware_uuid = Some("hw-b".to_string());
        let second = resolve_host_candidate(&catalog, &second, now);

        assert_eq!(
            second.resolution.status,
            ResolutionStatus::Created,
            "相同 machine_id、不同云实例不能合并"
        );
        assert_ne!(first.host.host_id, second.host.host_id);
    }

    /// 云实例相同就还是同一台（哪怕 machine_id 撞车）。
    #[test]
    fn same_cloud_instance_wins_over_cloned_machine_id() {
        let tenant_id = tenant_id();
        let mut catalog = InMemoryCatalog::default();
        let now = Utc::now();

        let mut first = host_candidate(tenant_id);
        first.machine_id = Some("clone-mid".to_string());
        first.cloud_instance_id = Some("ins-a".to_string());
        let first = resolve_host_candidate(&catalog, &first, now);
        catalog.hosts.push(first.host.clone());

        let mut again = host_candidate(tenant_id);
        again.host_name = "renamed".to_string();
        again.machine_id = Some("clone-mid".to_string());
        again.cloud_instance_id = Some("ins-a".to_string());
        let again = resolve_host_candidate(&catalog, &again, now);

        assert_eq!(again.resolution.status, ResolutionStatus::Matched);
        assert_eq!(again.resolution.rule_name, "host.cloud_instance_id");
        assert_eq!(again.host.host_id, first.host.host_id);
    }

    /// 没有云实例时，硬件 UUID 用来拆开同 machine_id 的克隆机。
    #[test]
    fn hardware_uuid_splits_cloned_machine_ids() {
        let tenant_id = tenant_id();
        let mut catalog = InMemoryCatalog::default();
        let now = Utc::now();

        let mut first = host_candidate(tenant_id);
        first.host_name = "host-a".to_string();
        first.machine_id = Some("clone-mid".to_string());
        first.hardware_uuid = Some("hw-a".to_string());
        let first = resolve_host_candidate(&catalog, &first, now);
        catalog.hosts.push(first.host.clone());

        let mut same_hw = host_candidate(tenant_id);
        same_hw.machine_id = Some("clone-mid".to_string());
        same_hw.hardware_uuid = Some("hw-a".to_string());
        let same_hw = resolve_host_candidate(&catalog, &same_hw, now);
        assert_eq!(same_hw.resolution.rule_name, "host.hardware_uuid");
        assert_eq!(same_hw.host.host_id, first.host.host_id);

        let mut other_hw = host_candidate(tenant_id);
        other_hw.host_name = "host-b".to_string();
        other_hw.machine_id = Some("clone-mid".to_string());
        other_hw.hardware_uuid = Some("hw-b".to_string());
        let other_hw = resolve_host_candidate(&catalog, &other_hw, now);
        assert_eq!(other_hw.resolution.status, ResolutionStatus::Created);
        assert_ne!(other_hw.host.host_id, first.host.host_id);
    }

    /// 两台主机抢同一个定位键（克隆机共用 `machine_id` / `host.id`）时，
    /// 这个键在本帧内必须作废 —— 让后一台盖掉前一台，就是把资源静默挂错机。
    #[test]
    fn a_locator_key_claimed_by_two_hosts_is_not_usable() {
        let tenant_id = tenant_id();
        let mut catalog = InMemoryCatalog::default();
        let now = Utc::now();

        let mut first = host_candidate(tenant_id);
        first.host_name = "host-a".to_string();
        first.machine_id = Some("clone-mid".to_string());
        first.external_ref = Some("clone-mid".to_string());
        first.cloud_instance_id = Some("ins-a".to_string());
        let mut second = host_candidate(tenant_id);
        second.host_name = "host-b".to_string();
        second.machine_id = Some("clone-mid".to_string());
        second.external_ref = Some("clone-mid".to_string());
        second.cloud_instance_id = Some("ins-b".to_string());

        for candidate in [&first, &second] {
            let resolved = resolve_host_candidate(&catalog, candidate, now);
            let host = resolved.host.clone();
            catalog.hosts.push(host.clone());
            remember_frame_host(&mut catalog, candidate, host.host_id);
        }

        assert_eq!(
            frame_host(&catalog, Some("clone-mid"), None),
            None,
            "machine_id 指向两台机时不能选一台"
        );
        // 主机名仍是唯一键（DB 里有 `UNIQUE (tenant_id, host_name)`），照旧可用。
        let by_name =
            frame_host(&catalog, Some("clone-mid"), Some("host-b")).expect("主机名应当能定位");
        assert_eq!(by_name.host_name, "host-b");
        // 不同的 machine_id 互不影响。
        let mut other = host_candidate(tenant_id);
        other.host_name = "host-c".to_string();
        other.machine_id = Some("other-mid".to_string());
        other.cloud_instance_id = Some("ins-c".to_string());
        let resolved = resolve_host_candidate(&catalog, &other, now);
        let host_c = resolved.host.clone();
        catalog.hosts.push(host_c.clone());
        remember_frame_host(&mut catalog, &other, host_c.host_id);
        assert_eq!(
            frame_host(&catalog, Some("other-mid"), None).map(|host| host.host_name),
            Some("host-c".to_string())
        );
    }

    /// 资源行把主机 id 写在 `host_name` / `host_ref` 里（agentd 就是这么写的），
    /// 定位表也得能按 `external_ref` 命中去。
    #[test]
    fn frame_host_also_resolves_the_host_id_used_as_host_ref() {
        let tenant_id = tenant_id();
        let mut catalog = InMemoryCatalog::default();

        let mut candidate = host_candidate(tenant_id);
        candidate.host_name = "node-c".to_string();
        candidate.machine_id = Some("mid-c".to_string());
        candidate.external_ref = Some("mid-c".to_string());
        let resolved = resolve_host_candidate(&catalog, &candidate, Utc::now());
        let host_id = resolved.host.host_id;
        catalog.hosts.push(resolved.host);
        remember_frame_host(&mut catalog, &candidate, host_id);

        // `host_ref` 被抽取成 `host_name`，值是主机 id 而不是主机名。
        let resolved = frame_host(&catalog, None, Some("mid-c")).expect("host.id 也要能定位");
        assert_eq!(resolved.host_id, host_id);
    }
}
