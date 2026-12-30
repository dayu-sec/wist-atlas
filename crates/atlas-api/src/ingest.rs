use atlas_domain::{
    BusinessCatalogCandidate, CloudTag, ContainerRuntimeCandidate, ElasticIpCandidate,
    ExposureCoverageFact, ExposureExternalClaimFact, ExposureExternalProbeFact,
    ExposureExternalReachabilityFact, ExposureExternalTargetFact, ExposureListenerFact,
    ExposureReachabilityDirectionFact, ExposureReachabilityFact, HostCandidate,
    HostCloudAttributes, HostExposureExtendedFactCandidate, HostTelemetryCandidate, IngestEnvelope,
    LibraryCandidate, LibraryLoadState, LibraryScanCandidate, NetworkDomainCandidate, NetworkLayer,
    NetworkSegmentCandidate, ObservedAt, ProcessAccount, ProcessExtendedFactCandidate,
    ProcessRuntimeCandidate, ProcessTelemetryCandidate, ResponsibilityAssignmentCandidate,
    ServiceEndpointCandidate, SoftwareCandidate, SoftwareListener, SubjectType, classify_interface,
};
use serde_json::Value;

use crate::error::{ApiResult, invalid_field_type, invalid_field_value, missing_field};

mod record;
pub use record::{
    InMemoryIngestJobRecorder, IngestJobRecord, IngestJobRecorder, IngestJobStatus, IngestService,
};

mod extracted;
pub use extracted::*;

pub fn extract_business_catalog_candidates(
    envelope: &IngestEnvelope,
) -> ApiResult<ExtractedBusinessCatalog> {
    let payload = object_payload(envelope)?;
    let rows = first_array(payload, "business_catalog", "items")?;

    let mut candidates = Vec::with_capacity(rows.len());
    for row in rows {
        let row = row
            .as_object()
            .ok_or(invalid_field_type("business_catalog[]"))?;
        let business_name = required_string(row, "business_name")?;
        let service_name = optional_string(row, "service_name")?;

        candidates.push(BusinessCatalogCandidate {
            tenant_id: envelope.tenant_id,
            source_kind: envelope.source_kind,
            external_ref: optional_string(row, "external_ref")?,
            business_name,
            system_name: optional_string(row, "system_name")?,
            subsystem_name: optional_string(row, "subsystem_name")?,
            service_name,
            service_type: optional_service_type(row, "service_type")?,
            boundary: optional_service_boundary(row, "boundary")?,
        });
    }

    Ok(ExtractedBusinessCatalog { candidates })
}

pub fn extract_host_candidates(envelope: &IngestEnvelope) -> ApiResult<ExtractedHosts> {
    let payload = object_payload(envelope)?;
    let mut candidates = Vec::new();
    if looks_like_edge_host_fact(payload)? {
        candidates.push(host_candidate_from_row(envelope, payload)?);
    }

    let rows = if payload.contains_key("hosts") || payload.contains_key("items") {
        first_array(payload, "hosts", "items")?
    } else {
        Vec::new()
    };

    candidates.reserve(rows.len());
    for row in rows {
        let row = row.as_object().ok_or(invalid_field_type("hosts[]"))?;
        candidates.push(host_candidate_from_row(envelope, row)?);
    }

    Ok(ExtractedHosts { candidates })
}

fn looks_like_edge_host_fact(object: &serde_json::Map<String, Value>) -> ApiResult<bool> {
    let target_kind = optional_string(object, "target_kind")?;
    if let Some(target_kind) = target_kind.as_deref() {
        return Ok(target_kind == "host");
    }

    Ok(optional_string(object, "host_name")?.is_some()
        || optional_string(object, "hostname")?.is_some())
}

fn host_candidate_from_row(
    envelope: &IngestEnvelope,
    row: &serde_json::Map<String, Value>,
) -> ApiResult<HostCandidate> {
    let host_name = required_string_any(row, &["host_name", "hostname"])?;
    let os = row.get("os").and_then(Value::as_object);

    Ok(HostCandidate {
        tenant_id: envelope.tenant_id,
        environment_id: envelope.environment_id,
        source_kind: envelope.source_kind,
        external_ref: optional_string(row, "external_ref")?,
        host_name,
        machine_id: optional_string(row, "machine_id")?,
        // 硬件/虚拟化层 UUID：Linux `product_uuid` / macOS `IOPlatformUUID`。
        // 与 `machine_id` 分开存：镜像克隆不会复用硬件 UUID。
        // `host.hardware_uuid` 是 agentd 属性名的源形式（同 `host.arch`）。
        hardware_uuid: optional_string(row, "hardware_uuid")?
            .or(optional_string(row, "hardware.uuid")?)
            .or_else(|| optional_string_lossy(row, "host.hardware_uuid")),
        // 云实例 ID：写入口可能来自云 API（`external_ref` 就是它），也可能来自
        // agentd 从元数据服务读到的 `cloud.instance_id`。两个来源都落到这一个字段。
        cloud_instance_id: optional_string(row, "cloud_instance_id")?,
        // 账号归属：只有云 API 采集器会写。端侧不知道也不需要知道。
        cloud_account: optional_string(row, "cloud_account")?,
        os_name: optional_string(row, "os_name")?
            .or_else(|| os.and_then(|os| optional_string_lossy(os, "name"))),
        os_version: optional_string(row, "os_version")?
            .or_else(|| os.and_then(|os| optional_string_lossy(os, "version"))),
        // 平台标识：扁平写（`os_type`）为主；`os.type` 是 agentd 属性名的源形式。
        os_type: optional_string(row, "os_type")?
            .or_else(|| optional_string_lossy(row, "os.type"))
            .or_else(|| os.and_then(|os| optional_string_lossy(os, "type"))),
        // `arch` 扁平写（`hosts[].arch`）为主；`host.arch` 是 agentd 属性名的源形式。
        arch: optional_string(row, "arch")?.or_else(|| optional_string_lossy(row, "host.arch")),
        // 云侧私网 IP 与所属子网：拓扑里「这台机在哪个子网」靠的就是这两个。
        ip_addr: optional_string(row, "ip_addr")?.or(optional_string(row, "ip")?),
        subnet_external_ref: optional_string(row, "subnet_external_ref")?
            .or(optional_string(row, "subnet_id")?),
        cloud: host_cloud_attributes(row)?,
    })
}

/// 主机行里的云侧属性。
///
/// 只有至少一个云侧字段存在时才构造 `Some`：端侧快照（agentd）不带这些键，
/// 构造一个空结构会在 `merge_from` 里把已有云属性（尤其是 IP 列表）覆掉。
fn host_cloud_attributes(
    row: &serde_json::Map<String, Value>,
) -> ApiResult<Option<HostCloudAttributes>> {
    let cloud = HostCloudAttributes {
        private_ips: optional_string_array(row, "private_ips")?.unwrap_or_default(),
        public_ips: optional_string_array(row, "public_ips")?.unwrap_or_default(),
        ipv6_addresses: optional_string_array(row, "ipv6_addresses")?.unwrap_or_default(),
        region: optional_string(row, "region")?,
        region_name: optional_string(row, "region_name")?,
        zone: optional_string(row, "zone")?,
        vpc_external_ref: optional_string(row, "vpc_external_ref")?
            .or(optional_string(row, "vpcid")?),
        // 只认真名：`cpu` 这类猜测性别名不吃——采集侧没有这个字段，而它一旦是
        // 字符串（厂商型号）就会把整帧判成 `field_invalid`，代价远大于收益。
        // `0` 是采集侧的「读不到」（AWS 拿不到物理核 / 内存），不是真实容量。
        // 适配器已经转过一次，这里再挡一次：换一个生产者也不会把它写成 0。
        cpu_core_num: optional_i64(row, "cpu_core_num")?.filter(|value| *value > 0),
        // 单位已在采集侧归一成 MiB；`memory_capacity` 的原始单位随厂商变化，不在这里猜。
        memory_mib: optional_i64(row, "memory_mib")?.filter(|value| *value > 0),
        security_group_ids: optional_string_array(row, "security_group_ids")?.unwrap_or_default(),
        tags: optional_cloud_tags(row, "tags")?,
        charge_type: optional_string(row, "charge_type")?
            .or(optional_string(row, "ins_charge_type")?),
        project_external_ref: optional_string(row, "project_external_ref")?
            .or(optional_string(row, "project_id")?),
        project_name: optional_string(row, "project_name")?,
    };
    Ok((!cloud.is_empty()).then_some(cloud))
}

/// 字符串数组。维持「缺席 / null」与「空数组」的区别：前者返回 `None`，后者 `Some([])`。
fn optional_string_array(
    row: &serde_json::Map<String, Value>,
    field: &'static str,
) -> ApiResult<Option<Vec<String>>> {
    match row.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(items)) => {
            let mut values = Vec::with_capacity(items.len());
            for item in items {
                match item {
                    Value::String(value) if !value.trim().is_empty() => values.push(value.clone()),
                    Value::String(_) => {}
                    _ => return Err(invalid_field_type(field)),
                }
            }
            Ok(Some(values))
        }
        Some(_) => Err(invalid_field_type(field)),
    }
}

fn optional_i64(
    row: &serde_json::Map<String, Value>,
    field: &'static str,
) -> ApiResult<Option<i64>> {
    match row.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(value)) => Ok(value.as_i64()),
        Some(Value::String(value)) if !value.trim().is_empty() => Ok(value.trim().parse().ok()),
        Some(_) => Err(invalid_field_type(field)),
    }
}

/// 云标签数组：接受 `{key,value}` 与采集侧原生的 `{Key,Value}` 两种写法。
fn optional_cloud_tags(
    row: &serde_json::Map<String, Value>,
    field: &'static str,
) -> ApiResult<Option<Vec<CloudTag>>> {
    match row.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(items)) => {
            let mut tags = Vec::with_capacity(items.len());
            for item in items {
                let Some(object) = item.as_object() else {
                    return Err(invalid_field_type(field));
                };
                let key = object
                    .get("key")
                    .or_else(|| object.get("Key"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|value| !value.is_empty());
                let Some(key) = key else {
                    continue;
                };
                let value = object
                    .get("value")
                    .or_else(|| object.get("Value"))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                tags.push(CloudTag {
                    key: key.to_string(),
                    value: value.to_string(),
                });
            }
            Ok(Some(tags))
        }
        Some(_) => Err(invalid_field_type(field)),
    }
}

/// 弹性公网 IP。`payload.elastic_ips[]` 是**本帧对 EIP 的完整观测**。
///
/// 没有这个键 = 这份观测不表态（采集器没开 EIP）。两者必须分清：后者不能拿去退役，
/// 否则「关掉 EIP 采集」会把账号下所有 EIP 判死。
pub fn extract_elastic_ip_candidates(envelope: &IngestEnvelope) -> ApiResult<ExtractedElasticIps> {
    let payload = object_payload(envelope)?;
    let Some(rows) = optional_array(payload, "elastic_ips")? else {
        return Ok(ExtractedElasticIps::default());
    };

    let mut candidates = Vec::with_capacity(rows.len());
    for row in rows {
        let row = row.as_object().ok_or(invalid_field_type("elastic_ips[]"))?;
        candidates.push(ElasticIpCandidate {
            tenant_id: envelope.tenant_id,
            environment_id: envelope.environment_id,
            source_kind: envelope.source_kind,
            // 地址 ID 是稳定键（重新绑定不变）；没有它就无法把「同一个地址换机器」对上。
            external_ref: required_string_any(row, &["external_ref", "address_id"])?,
            address: required_string_any(row, &["address", "ip_addr", "ip"])?,
            status: optional_string(row, "status")?,
            address_type: optional_string(row, "address_type")?,
            region: optional_string(row, "region")?,
            provider: optional_string(row, "provider")?,
            charge_type: optional_string(row, "charge_type")?,
            // 带宽是整数（Mbps）；云侧偶尔给字符串，交给 `optional_u64` 报错而不是静默丢掉。
            bandwidth_mbps: optional_u64(row, "bandwidth_mbps")?.map(|value| value as i64),
            cloud_account: optional_string(row, "cloud_account")?,
            bound_instance_ref: optional_string(row, "bound_instance_ref")?
                .or(optional_string(row, "instance_id")?),
            bound_instance_type: optional_string(row, "bound_instance_type")?
                .or(optional_string_lossy(row, "instance_type")),
        });
    }

    Ok(ExtractedElasticIps {
        candidates,
        reported: true,
    })
}

/// 网络域（VPC）。**必须比网段先物料化**：段要靠它的 ID 挂到对应的域里。
pub fn extract_network_domain_candidates(
    envelope: &IngestEnvelope,
) -> ApiResult<ExtractedNetworkDomains> {
    let payload = object_payload(envelope)?;
    let Some(rows) = optional_array(payload, "network_domains")? else {
        return Ok(ExtractedNetworkDomains::default());
    };

    let mut candidates = Vec::with_capacity(rows.len());
    for row in rows {
        let row = row
            .as_object()
            .ok_or(invalid_field_type("network_domains[]"))?;
        candidates.push(NetworkDomainCandidate {
            tenant_id: envelope.tenant_id,
            environment_id: envelope.environment_id,
            source_kind: envelope.source_kind,
            // VPC ID 是域的稳定键：改名不换身份。
            external_ref: required_string_any(row, &["external_ref", "vpc_id"])?,
            name: optional_string(row, "name")?.or(optional_string(row, "domain_name")?),
            cidr: optional_string(row, "cidr")?,
            region: optional_string(row, "region")?,
            region_name: optional_string(row, "region_name")?,
            tags: optional_cloud_tags(row, "tags")?,
            cloud_account: optional_string(row, "cloud_account")?,
        });
    }

    Ok(ExtractedNetworkDomains { candidates })
}

pub fn extract_network_segment_candidates(
    envelope: &IngestEnvelope,
) -> ApiResult<ExtractedNetworkSegments> {
    let payload = object_payload(envelope)?;
    if let Some(interface_rows) = optional_array(payload, "interfaces")? {
        return extract_network_segments_from_interfaces(envelope, interface_rows);
    }

    if looks_like_edge_network_fact(payload)? {
        // 只看显式的 `iface_name` / `interface_name`：`name` 在这一层可能已经是段名。
        let iface_name = optional_string(payload, "iface_name")?
            .or_else(|| optional_string_lossy(payload, "interface_name"));
        let iface_layer = match iface_name.as_deref() {
            Some(name) => match classify_interface(name) {
                Some(layer) => layer,
                // 每端点噪声（`veth*` / `kube-ipvs0` …）不是网段观测：
                // 报 `reported: false` 而不是「空结果」，否则同一 scope 下
                // 真实网卡的段会被当成缺席而退役。
                None => {
                    return Ok(ExtractedNetworkSegments {
                        candidates: Vec::new(),
                        reported: false,
                    });
                }
            },
            None => NetworkLayer::Physical,
        };
        return Ok(ExtractedNetworkSegments {
            candidates: vec![network_candidate_from_row(envelope, payload, iface_layer)?],
            reported: true,
        });
    }

    // `reported` 是退役的唯一闸门：三个键一个都没出现 = 采集器把网络采集关了 /
    // 换了别的口径。这时候「没看到它」什么也不证明，不能拿缺席退役。
    // 键在但数组为空是另一回事 —— 那是「这个账号的子网全没了」，恰恰该退役。
    let reported = payload.contains_key("network_segments")
        || payload.contains_key("ip_addresses")
        || payload.contains_key("ips");
    let rows = if payload.contains_key("network_segments") {
        first_array(payload, "network_segments", "items")?
    } else {
        first_array(payload, "ip_addresses", "ips")?
    };

    let mut candidates = Vec::with_capacity(rows.len());
    for row in rows {
        let row = row
            .as_object()
            .ok_or(invalid_field_type("network_segments[]"))?;

        let cidr = optional_string(row, "cidr")?;
        let ip_addr = match optional_string(row, "ip_addr")? {
            Some(value) => Some(value),
            None => optional_string(row, "ip")?,
        };

        if cidr.is_none() && ip_addr.is_none() {
            return Err(missing_field("cidr/ip_addr"));
        }

        let segment_name = match optional_string(row, "segment_name")? {
            Some(value) => Some(value),
            None => optional_string(row, "name")?,
        };
        let iface_name = optional_string(row, "iface_name")?;
        let iface_layer = match iface_name.as_deref() {
            Some(name) => match classify_interface(name) {
                Some(layer) => layer,
                // 每端点噪声：不建段（与 `interfaces[]` 同一口径）。
                None => continue,
            },
            None => NetworkLayer::Physical,
        };

        candidates.push(NetworkSegmentCandidate {
            tenant_id: envelope.tenant_id,
            environment_id: envelope.environment_id,
            source_kind: envelope.source_kind,
            segment_name,
            cidr,
            gateway_ip: optional_string(row, "gateway_ip")?,
            ip_addr,
            host_name: optional_string(row, "host_name")?,
            machine_id: optional_string(row, "machine_id")?,
            iface_name,
            iface_layer,
            // 云侧才有这两个：子网 ID 与所属 VPC ID。
            external_ref: optional_string(row, "external_ref")?
                .or(optional_string(row, "subnet_id")?),
            parent_external_ref: optional_string(row, "parent_external_ref")?
                .or(optional_string(row, "vpc_id")?),
            region: optional_string(row, "region")?,
            region_name: optional_string(row, "region_name")?,
            zone: optional_string(row, "zone")?,
            route_table_id: optional_string(row, "route_table_id")?,
            network_acl_id: optional_string(row, "network_acl_id")?,
            tags: optional_cloud_tags(row, "tags")?,
            cloud_account: optional_string(row, "cloud_account")?,
        });
    }

    Ok(ExtractedNetworkSegments {
        candidates,
        reported,
    })
}

pub fn extract_process_runtime_candidates(
    envelope: &IngestEnvelope,
) -> ApiResult<ExtractedProcessRuntimes> {
    // 扩展事实 payload 里也带 `processes[]`，但它是调查事实、不是 discovery 快照：
    // 不能走进程物化（会触发 stale 清扫并写 discovery 行）。
    if envelope.is_extfact() {
        return Ok(ExtractedProcessRuntimes {
            candidates: Vec::new(),
        });
    }
    let payload = object_payload(envelope)?;
    let mut candidates = Vec::new();

    // 目标态 `atlas.in.edge.v1` 用 `processes[]` 承载一个快照里的全部进程。
    // 有数组时只走数组，避免和下面的单对象路径重复计数。
    if let Some(rows) = optional_array(payload, "processes")? {
        candidates.reserve(rows.len());
        for row in rows {
            let row = row.as_object().ok_or(invalid_field_type("processes[]"))?;
            candidates.push(process_candidate_from_row(envelope, row)?);
        }
        return Ok(ExtractedProcessRuntimes { candidates });
    }

    if looks_like_edge_process_fact(payload)? {
        candidates.push(process_candidate_from_row(envelope, payload)?);
    }

    Ok(ExtractedProcessRuntimes { candidates })
}

/// 提取进程调查扩展事实（`atlas.in.extfact.v1`）。
///
/// payload 形状与 `wist.extfact.process/v1` 一致：`host { host_name, machine_id? }`、
/// `processes[] { pid, identity, executable, ppid?, account?, start_time? }`。
/// `identity` 必填，匹配键是 `(tenant, host, pid, identity)`。
pub fn extract_process_extended_fact_candidates(
    envelope: &IngestEnvelope,
) -> ApiResult<ExtractedProcessExtendedFacts> {
    if !envelope.is_extfact() {
        return Err(invalid_field_value(
            "schema",
            envelope.metadata.get("schema").cloned().unwrap_or_default(),
        ));
    }
    let payload = object_payload(envelope)?;
    if let Some(schema) = optional_string(payload, "schema")?
        && schema != "wist.extfact.process/v1"
    {
        return Err(invalid_field_value("schema", schema));
    }
    let topic = required_string(payload, "topic")?;
    if topic != "process" {
        return Err(invalid_field_value("topic", topic));
    }
    let command_id = required_string(payload, "command_id")?;
    let host = payload
        .get("host")
        .ok_or_else(|| missing_field("host"))?
        .as_object()
        .ok_or_else(|| invalid_field_type("host"))?;
    let host_name = required_string(host, "host_name")?;
    let machine_id = optional_string(host, "machine_id")?;

    let observed_at = match optional_timestamp(payload, "observed_at")? {
        Some(value) => ObservedAt(value.0.min(envelope.received_at)),
        None => ObservedAt(
            envelope
                .observed_at
                .map(|value| value.0)
                .unwrap_or(envelope.received_at)
                .min(envelope.received_at),
        ),
    };

    let rows = optional_array(payload, "processes")?.ok_or_else(|| missing_field("processes"))?;
    let mut candidates = Vec::with_capacity(rows.len());
    for row in rows {
        let row = row
            .as_object()
            .ok_or_else(|| invalid_field_type("processes[]"))?;
        let pid_raw = required_string_like(row, "pid")?;
        let pid = pid_raw
            .parse::<i32>()
            .map_err(|_| invalid_field_value("pid", pid_raw.clone()))?;
        if pid <= 0 {
            return Err(invalid_field_value("pid", pid_raw));
        }
        let identity = required_string(row, "identity")?;
        let executable = required_string(row, "executable")?;
        let ppid = match optional_strict_i64(row, "ppid")? {
            Some(value) => {
                let ppid = i32::try_from(value)
                    .map_err(|_| invalid_field_value("ppid", value.to_string()))?;
                if ppid < 0 {
                    return Err(invalid_field_value("ppid", value.to_string()));
                }
                Some(ppid)
            }
            None => None,
        };
        let start_time = match optional_strict_i64(row, "start_time")? {
            Some(secs) => {
                if secs < 0 {
                    return Err(invalid_field_value("start_time", secs.to_string()));
                }
                Some(
                    chrono::DateTime::<chrono::Utc>::from_timestamp(secs, 0)
                        .ok_or_else(|| invalid_field_value("start_time", secs.to_string()))?,
                )
            }
            None => None,
        };
        let account = process_account_from_row(row)?;

        candidates.push(ProcessExtendedFactCandidate {
            tenant_id: envelope.tenant_id,
            environment_id: envelope.environment_id,
            source_kind: envelope.source_kind,
            host_name: host_name.clone(),
            machine_id: machine_id.clone(),
            pid,
            identity,
            executable,
            ppid,
            account,
            start_time,
            observed_at: observed_at.clone(),
            command_id: command_id.clone(),
            topic: topic.clone(),
            source_name: envelope.source_name.clone(),
        });
    }

    Ok(ExtractedProcessExtendedFacts { candidates })
}

/// 扩展事实载荷的题目分类（`atlas.in.extfact.v1` 里按 body schema / topic 分派）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtFactPayloadKind {
    Process,
    Exposure,
}

/// 按 body 的 `schema`（缺失时退回 `topic`）判断这一帧是哪类扩展事实。
pub fn extfact_payload_kind(envelope: &IngestEnvelope) -> ApiResult<ExtFactPayloadKind> {
    if !envelope.is_extfact() {
        return Err(invalid_field_value(
            "schema",
            envelope.metadata.get("schema").cloned().unwrap_or_default(),
        ));
    }
    let payload = object_payload(envelope)?;
    match optional_string(payload, "schema")?.as_deref() {
        Some("wist.extfact.process/v1") => return Ok(ExtFactPayloadKind::Process),
        Some("wist.extfact.exposure/v1")
        | Some("wist.extfact.exposure/v2")
        | Some("wist.extfact.exposure/v3")
        | Some("wist.extfact.exposure/v4") => {
            return Ok(ExtFactPayloadKind::Exposure);
        }
        Some(other) => return Err(invalid_field_value("schema", other.to_string())),
        None => {}
    }
    match optional_string(payload, "topic")?.as_deref() {
        Some("exposure") => Ok(ExtFactPayloadKind::Exposure),
        _ => Ok(ExtFactPayloadKind::Process),
    }
}

/// 提取主机暴露面扩展事实（`atlas.in.extfact.v1` 的 exposure 载荷）。
///
/// payload 形状与 `wist.extfact.exposure/v1|v2|v3|v4` 一致：`host { host_name, machine_id? }`、
/// `network_exposure_level?`、`threat_level`、`listeners[]`、`reachability[]`；
/// v2 另含逐行 `vantage_network` / `direction` 与顶层 `reachability_directions[]`；
/// v3 另含顶层 `external_reachability[]`；v4 另含顶层 `external_probes[]` /
/// `external_targets[]` / `external_claims[]` 与逐目标证据字段。旧版本省略也兼容。
/// 一帧只对应一台主机，所以候选至多一条；值域/闭集不合法判永久错误（不静默丢字段）。
pub fn extract_host_exposure_extended_fact_candidates(
    envelope: &IngestEnvelope,
) -> ApiResult<ExtractedHostExposureFacts> {
    if !envelope.is_extfact() {
        return Err(invalid_field_value(
            "schema",
            envelope.metadata.get("schema").cloned().unwrap_or_default(),
        ));
    }
    let payload = object_payload(envelope)?;
    if let Some(schema) = optional_string(payload, "schema")?
        && schema != "wist.extfact.exposure/v1"
        && schema != "wist.extfact.exposure/v2"
        && schema != "wist.extfact.exposure/v3"
        && schema != "wist.extfact.exposure/v4"
    {
        return Err(invalid_field_value("schema", schema));
    }
    let topic = required_string(payload, "topic")?;
    if topic != "exposure" {
        return Err(invalid_field_value("topic", topic));
    }
    let command_id = required_string(payload, "command_id")?;
    let host = payload
        .get("host")
        .ok_or_else(|| missing_field("host"))?
        .as_object()
        .ok_or_else(|| invalid_field_type("host"))?;
    let host_name = required_string(host, "host_name")?;
    let machine_id = optional_string(host, "machine_id")?;

    let observed_at = match optional_timestamp(payload, "observed_at")? {
        Some(value) => ObservedAt(value.0.min(envelope.received_at)),
        None => ObservedAt(
            envelope
                .observed_at
                .map(|value| value.0)
                .unwrap_or(envelope.received_at)
                .min(envelope.received_at),
        ),
    };

    let network_exposure_level = match optional_strict_i64(payload, "network_exposure_level")? {
        Some(level) => {
            if !(0..=4).contains(&level) {
                return Err(invalid_field_value(
                    "network_exposure_level",
                    level.to_string(),
                ));
            }
            Some(level as u8)
        }
        None => None,
    };
    let threat_level = required_string(payload, "threat_level")?;
    if !atlas_domain::EXPOSURE_THREAT_LEVELS.contains(&threat_level.as_str()) {
        return Err(invalid_field_value("threat_level", threat_level));
    }
    // 威胁等级是声明映射：与网络暴露等级不一致的事实是契约违例，不能入库。
    let expected_threat = atlas_domain::exposure_threat_level(network_exposure_level);
    if threat_level != expected_threat {
        return Err(invalid_field_value("threat_level", threat_level));
    }

    let listener_rows =
        optional_array(payload, "listeners")?.ok_or_else(|| missing_field("listeners"))?;
    let mut listeners = Vec::with_capacity(listener_rows.len());
    for row in listener_rows {
        listeners.push(exposure_listener_from_row(row)?);
    }
    let reachability_rows =
        optional_array(payload, "reachability")?.ok_or_else(|| missing_field("reachability"))?;
    let mut reachability = Vec::with_capacity(reachability_rows.len());
    for row in reachability_rows {
        reachability.push(exposure_reachability_from_row(row)?);
    }
    let direction_rows = optional_array(payload, "reachability_directions")?.unwrap_or_default();
    let mut reachability_directions = Vec::with_capacity(direction_rows.len());
    for row in direction_rows {
        reachability_directions.push(exposure_direction_from_row(row)?);
    }
    let external_rows = optional_array(payload, "external_reachability")?.unwrap_or_default();
    let mut external_reachability = Vec::with_capacity(external_rows.len());
    for row in external_rows {
        external_reachability.push(exposure_external_from_row(row)?);
    }
    let probe_rows = optional_array(payload, "external_probes")?.unwrap_or_default();
    let mut external_probes = Vec::with_capacity(probe_rows.len());
    for row in probe_rows {
        external_probes.push(exposure_probe_from_row(row)?);
    }
    let target_rows = optional_array(payload, "external_targets")?.unwrap_or_default();
    let mut external_targets = Vec::with_capacity(target_rows.len());
    for row in target_rows {
        external_targets.push(exposure_target_from_row(row)?);
    }
    let claim_rows = optional_array(payload, "external_claims")?.unwrap_or_default();
    let mut external_claims = Vec::with_capacity(claim_rows.len());
    for row in claim_rows {
        external_claims.push(exposure_claim_from_row(row)?);
    }

    Ok(ExtractedHostExposureFacts {
        candidates: vec![HostExposureExtendedFactCandidate {
            tenant_id: envelope.tenant_id,
            environment_id: envelope.environment_id,
            source_kind: envelope.source_kind,
            host_name,
            machine_id,
            network_exposure_level,
            threat_level,
            listeners,
            reachability,
            reachability_directions,
            external_reachability,
            external_probes,
            external_targets,
            external_claims,
            observed_at,
            command_id,
            topic,
            source_name: envelope.source_name.clone(),
        }],
    })
}

fn exposure_listener_from_row(row: &Value) -> ApiResult<ExposureListenerFact> {
    let row = row
        .as_object()
        .ok_or_else(|| invalid_field_type("listeners[]"))?;
    let proto = required_string(row, "proto")?;
    let address = required_string(row, "address")?;
    let port = required_u16(row, "port")?;
    if port == 0 {
        return Err(invalid_field_value("port", port.to_string()));
    }
    let bind_scope = required_string(row, "bind_scope")?;
    if !atlas_domain::EXPOSURE_BIND_SCOPES.contains(&bind_scope.as_str()) {
        return Err(invalid_field_value("bind_scope", bind_scope));
    }
    let uid = match optional_strict_i64(row, "uid")? {
        Some(value) => {
            Some(u32::try_from(value).map_err(|_| invalid_field_value("uid", value.to_string()))?)
        }
        None => None,
    };
    Ok(ExposureListenerFact {
        proto,
        address,
        port,
        bind_scope,
        uid,
        pids: optional_u32_list(row, "pids")?,
        process_names: optional_string_list(row, "process_names")?,
    })
}

fn exposure_reachability_from_row(row: &Value) -> ApiResult<ExposureReachabilityFact> {
    let row = row
        .as_object()
        .ok_or_else(|| invalid_field_type("reachability[]"))?;
    let vantage_id = required_string(row, "vantage_id")?;
    let vantage_kind = optional_string(row, "vantage_kind")?;
    let lighthouse_id = optional_string(row, "lighthouse_id")?;
    let proto = required_string(row, "proto")?;
    let family = required_string(row, "family")?;
    let port = required_u16(row, "port")?;
    if port == 0 {
        return Err(invalid_field_value("port", port.to_string()));
    }
    let outcome = required_string(row, "outcome")?;
    if !atlas_domain::EXPOSURE_REACHABILITY_OUTCOMES.contains(&outcome.as_str()) {
        return Err(invalid_field_value("outcome", outcome));
    }
    let observed_source_ip = optional_string(row, "observed_source_ip")?;
    let egress_attribution = optional_string(row, "egress_attribution")?;
    if let Some(attribution) = egress_attribution.as_deref()
        && !atlas_domain::EXPOSURE_EGRESS_ATTRIBUTIONS.contains(&attribution)
    {
        return Err(invalid_field_value(
            "egress_attribution",
            attribution.to_string(),
        ));
    }
    let binding_outcome = optional_string(row, "binding_outcome")?;
    if let Some(outcome) = binding_outcome.as_deref()
        && !atlas_domain::EXPOSURE_BINDING_OUTCOMES.contains(&outcome)
    {
        return Err(invalid_field_value("binding_outcome", outcome.to_string()));
    }
    let vantage_network = optional_string(row, "vantage_network")?;
    let direction = optional_string(row, "direction")?;
    if let Some(direction) = direction.as_deref()
        && !atlas_domain::EXPOSURE_DIRECTION_VERDICTS.contains(&direction)
    {
        return Err(invalid_field_value("direction", direction.to_string()));
    }
    Ok(ExposureReachabilityFact {
        vantage_id,
        vantage_kind,
        lighthouse_id,
        proto,
        family,
        port,
        outcome,
        observed_source_ip,
        egress_attribution,
        binding_outcome,
        binding_port: optional_u16(row, "binding_port")?,
        vantage_network,
        direction,
    })
}

fn exposure_direction_from_row(row: &Value) -> ApiResult<ExposureReachabilityDirectionFact> {
    let row = row
        .as_object()
        .ok_or_else(|| invalid_field_type("reachability_directions[]"))?;
    let vantage_id = required_string(row, "vantage_id")?;
    let vantage_kind = optional_string(row, "vantage_kind")?;
    let lighthouse_id = optional_string(row, "lighthouse_id")?;
    let vantage_network = optional_string(row, "vantage_network")?;
    let direction = required_string(row, "direction")?;
    if !atlas_domain::EXPOSURE_DIRECTION_VERDICTS.contains(&direction.as_str()) {
        return Err(invalid_field_value("direction", direction));
    }
    let observed_source_ip = optional_string(row, "observed_source_ip")?;
    let binding_outcome = optional_string(row, "binding_outcome")?;
    if let Some(outcome) = binding_outcome.as_deref()
        && !atlas_domain::EXPOSURE_BINDING_OUTCOMES.contains(&outcome)
    {
        return Err(invalid_field_value("binding_outcome", outcome.to_string()));
    }
    let binding_port = optional_u16(row, "binding_port")?;
    if binding_port == Some(0) {
        return Err(invalid_field_value("binding_port", "0".to_string()));
    }
    let failure_class = optional_string(row, "failure_class")?;
    if let Some(failure_class) = failure_class.as_deref()
        && !atlas_domain::EXPOSURE_FAILURE_CLASSES.contains(&failure_class)
    {
        return Err(invalid_field_value(
            "failure_class",
            failure_class.to_string(),
        ));
    }
    Ok(ExposureReachabilityDirectionFact {
        vantage_id,
        vantage_kind,
        lighthouse_id,
        vantage_network,
        direction,
        observed_source_ip,
        binding_outcome,
        binding_port,
        failure_class,
    })
}

fn exposure_external_from_row(row: &Value) -> ApiResult<ExposureExternalReachabilityFact> {
    let row = row
        .as_object()
        .ok_or_else(|| invalid_field_type("external_reachability[]"))?;
    let vantage_id = required_string(row, "vantage_id")?;
    let vantage_kind = optional_string(row, "vantage_kind")?;
    let lighthouse_id = optional_string(row, "lighthouse_id")?;
    let external_ip = required_string(row, "external_ip")?;
    if external_ip.parse::<std::net::Ipv4Addr>().is_err() {
        return Err(invalid_field_value("external_ip", external_ip));
    }
    let family = required_string(row, "family")?;
    if family != "v4" {
        return Err(invalid_field_value("family", family));
    }
    let kind = required_string(row, "kind")?;
    if !atlas_domain::EXPOSURE_EXTERNAL_ADDRESS_KINDS.contains(&kind.as_str()) {
        return Err(invalid_field_value("kind", kind));
    }
    let sharing = optional_string(row, "sharing")?;
    if let Some(sharing) = sharing.as_deref()
        && !atlas_domain::EXPOSURE_ADDRESS_SHARING_VALUES.contains(&sharing)
    {
        return Err(invalid_field_value("sharing", sharing.to_string()));
    }
    let proto = required_string(row, "proto")?;
    let port = required_u16(row, "port")?;
    if port == 0 {
        return Err(invalid_field_value("port", port.to_string()));
    }
    let outcome = required_string(row, "outcome")?;
    if !atlas_domain::EXPOSURE_REACHABILITY_OUTCOMES.contains(&outcome.as_str()) {
        return Err(invalid_field_value("outcome", outcome));
    }
    let local_port = optional_u16(row, "local_port")?;
    if local_port == Some(0) {
        return Err(invalid_field_value("local_port", "0".to_string()));
    }
    let terminated_at_host = required_string(row, "terminated_at_host")?;
    if !atlas_domain::EXPOSURE_TERMINATED_AT_HOST_VALUES.contains(&terminated_at_host.as_str()) {
        return Err(invalid_field_value(
            "terminated_at_host",
            terminated_at_host,
        ));
    }
    let local_inbound = optional_string(row, "local_inbound")?;
    if let Some(local_inbound) = local_inbound.as_deref() {
        let syn_hit = local_inbound
            .strip_prefix(atlas_domain::EXPOSURE_LOCAL_INBOUND_SYN_PREFIX)
            .is_some_and(|rest| !rest.trim().is_empty());
        if !syn_hit && !atlas_domain::EXPOSURE_LOCAL_INBOUND_TOKENS.contains(&local_inbound) {
            return Err(invalid_field_value(
                "local_inbound",
                local_inbound.to_string(),
            ));
        }
    }
    let port_source = required_string(row, "port_source")?;
    if !atlas_domain::EXPOSURE_PORT_SOURCES.contains(&port_source.as_str()) {
        return Err(invalid_field_value("port_source", port_source));
    }
    let scan_state = optional_string(row, "scan_state")?;
    if let Some(scan_state) = scan_state.as_deref()
        && !atlas_domain::EXPOSURE_SCAN_STATES.contains(&scan_state)
    {
        return Err(invalid_field_value("scan_state", scan_state.to_string()));
    }
    let scan_expires_at = optional_string(row, "scan_expires_at")?;
    let observed_source_ip = optional_string(row, "observed_source_ip")?;
    let inbound_match = optional_string(row, "inbound_match")?;
    if let Some(inbound_match) = inbound_match.as_deref()
        && !atlas_domain::EXPOSURE_INBOUND_MATCH_VALUES.contains(&inbound_match)
    {
        return Err(invalid_field_value(
            "inbound_match",
            inbound_match.to_string(),
        ));
    }
    let marker_ttl = optional_u8(row, "marker_ttl")?;
    let marker_tos = optional_u8(row, "marker_tos")?;
    let marker_hops = optional_u8(row, "marker_hops")?;
    if let Some(hops) = marker_hops
        && !(1..=64).contains(&hops)
    {
        return Err(invalid_field_value("marker_hops", hops.to_string()));
    }
    let dscp_cleared = optional_bool(row, "dscp_cleared")?;
    let inbound_ambiguous = optional_bool(row, "inbound_ambiguous")?;
    let latency_ms = match optional_strict_i64(row, "latency_ms")? {
        Some(value) => Some(
            u64::try_from(value)
                .map_err(|_| invalid_field_value("latency_ms", value.to_string()))?,
        ),
        None => None,
    };
    let started_at = optional_string(row, "started_at")?;
    let finished_at = optional_string(row, "finished_at")?;
    let hit_ttl = optional_u8(row, "hit_ttl")?;
    if hit_ttl == Some(0) {
        return Err(invalid_field_value("hit_ttl", "0".to_string()));
    }
    let hit_tos = optional_u8(row, "hit_tos")?;
    let source_ip = optional_string(row, "source_ip")?;
    if let Some(source_ip) = source_ip.as_deref()
        && source_ip.parse::<std::net::IpAddr>().is_err()
    {
        return Err(invalid_field_value("source_ip", source_ip.to_string()));
    }
    let source_port = optional_u16(row, "source_port")?;
    if source_port == Some(0) {
        return Err(invalid_field_value("source_port", "0".to_string()));
    }
    Ok(ExposureExternalReachabilityFact {
        vantage_id,
        vantage_kind,
        lighthouse_id,
        external_ip,
        family,
        kind,
        sharing,
        proto,
        port,
        outcome,
        local_port,
        terminated_at_host,
        local_inbound,
        port_source,
        scan_state,
        scan_expires_at,
        observed_source_ip,
        inbound_match,
        marker_ttl,
        marker_tos,
        marker_hops,
        dscp_cleared,
        inbound_ambiguous,
        latency_ms,
        started_at,
        finished_at,
        hit_ttl,
        hit_tos,
        source_ip,
        source_port,
    })
}

fn exposure_probe_from_row(row: &Value) -> ApiResult<ExposureExternalProbeFact> {
    let row = row
        .as_object()
        .ok_or_else(|| invalid_field_type("external_probes[]"))?;
    let vantage_id = required_string(row, "vantage_id")?;
    let vantage_kind = optional_string(row, "vantage_kind")?;
    let lighthouse_id = optional_string(row, "lighthouse_id")?;
    let vantage_network = optional_string(row, "vantage_network")?;
    let lighthouse_label = optional_string(row, "lighthouse_label")?;
    let observed_source_ip = optional_string(row, "observed_source_ip")?;
    let probe_id = optional_string(row, "probe_id")?;
    let mode = optional_string(row, "mode")?;
    if let Some(mode) = mode.as_deref()
        && !atlas_domain::EXPOSURE_PROBE_MODES.contains(&mode)
    {
        return Err(invalid_field_value("mode", mode.to_string()));
    }
    let started_at = optional_string(row, "started_at")?;
    let finished_at = optional_string(row, "finished_at")?;
    let coverage_row = row
        .get("coverage")
        .ok_or_else(|| missing_field("coverage"))?
        .as_object()
        .ok_or_else(|| invalid_field_type("coverage"))?;
    let coverage = ExposureCoverageFact {
        read: optional_nonneg_u32(coverage_row, "read")?
            .ok_or_else(|| missing_field("coverage.read"))?,
        rejected: optional_nonneg_u32(coverage_row, "rejected")?
            .ok_or_else(|| missing_field("coverage.rejected"))?,
        skipped: optional_nonneg_u32(coverage_row, "skipped")?
            .ok_or_else(|| missing_field("coverage.skipped"))?,
    };
    Ok(ExposureExternalProbeFact {
        vantage_id,
        vantage_kind,
        lighthouse_id,
        vantage_network,
        lighthouse_label,
        observed_source_ip,
        probe_id,
        mode,
        started_at,
        finished_at,
        coverage,
    })
}

fn exposure_target_from_row(row: &Value) -> ApiResult<ExposureExternalTargetFact> {
    let row = row
        .as_object()
        .ok_or_else(|| invalid_field_type("external_targets[]"))?;
    let external_ip = required_string(row, "external_ip")?;
    if external_ip.parse::<std::net::Ipv4Addr>().is_err() {
        return Err(invalid_field_value("external_ip", external_ip));
    }
    let family = required_string(row, "family")?;
    if family != "v4" {
        return Err(invalid_field_value("family", family));
    }
    let kind = required_string(row, "kind")?;
    if !atlas_domain::EXPOSURE_EXTERNAL_ADDRESS_KINDS.contains(&kind.as_str()) {
        return Err(invalid_field_value("kind", kind));
    }
    let sharing = optional_string(row, "sharing")?;
    if let Some(sharing) = sharing.as_deref()
        && !atlas_domain::EXPOSURE_ADDRESS_SHARING_VALUES.contains(&sharing)
    {
        return Err(invalid_field_value("sharing", sharing.to_string()));
    }
    let port_source = required_string(row, "port_source")?;
    if !atlas_domain::EXPOSURE_PORT_SOURCES.contains(&port_source.as_str()) {
        return Err(invalid_field_value("port_source", port_source));
    }
    let scan_state = optional_string(row, "scan_state")?;
    if let Some(scan_state) = scan_state.as_deref()
        && !atlas_domain::EXPOSURE_SCAN_STATES.contains(&scan_state)
    {
        return Err(invalid_field_value("scan_state", scan_state.to_string()));
    }
    let scan_scanned_at = optional_string(row, "scan_scanned_at")?;
    let scan_expires_at = optional_string(row, "scan_expires_at")?;
    let scan_open_ports_count = optional_nonneg_u32(row, "scan_open_ports_count")?;
    let scan_truncated = optional_bool(row, "scan_truncated")?;
    Ok(ExposureExternalTargetFact {
        external_ip,
        family,
        kind,
        sharing,
        port_source,
        scan_state,
        scan_scanned_at,
        scan_expires_at,
        scan_open_ports_count,
        scan_truncated,
    })
}

fn exposure_claim_from_row(row: &Value) -> ApiResult<ExposureExternalClaimFact> {
    let row = row
        .as_object()
        .ok_or_else(|| invalid_field_type("external_claims[]"))?;
    let verdict = required_string(row, "verdict")?;
    if !atlas_domain::EXPOSURE_CLAIM_VERDICTS.contains(&verdict.as_str()) {
        return Err(invalid_field_value("verdict", verdict));
    }
    let claim = required_string(row, "claim")?;
    let evidence = required_string(row, "evidence")?;
    Ok(ExposureExternalClaimFact {
        verdict,
        claim,
        evidence,
    })
}

fn optional_u8(
    object: &serde_json::Map<String, Value>,
    field: &'static str,
) -> ApiResult<Option<u8>> {
    match optional_strict_i64(object, field)? {
        Some(value) => u8::try_from(value)
            .map(Some)
            .map_err(|_| invalid_field_value(field, value.to_string())),
        None => Ok(None),
    }
}

fn optional_nonneg_u32(
    object: &serde_json::Map<String, Value>,
    field: &'static str,
) -> ApiResult<Option<u32>> {
    match optional_strict_i64(object, field)? {
        Some(value) => u32::try_from(value)
            .map(Some)
            .map_err(|_| invalid_field_value(field, value.to_string())),
        None => Ok(None),
    }
}

fn optional_bool(
    object: &serde_json::Map<String, Value>,
    field: &'static str,
) -> ApiResult<Option<bool>> {
    match object.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err(invalid_field_type(field)),
    }
}

fn required_u16(object: &serde_json::Map<String, Value>, field: &'static str) -> ApiResult<u16> {
    let raw = required_string_like(object, field)?;
    raw.parse::<u16>()
        .map_err(|_| invalid_field_value(field, raw))
}

fn optional_u16(
    object: &serde_json::Map<String, Value>,
    field: &'static str,
) -> ApiResult<Option<u16>> {
    match optional_strict_i64(object, field)? {
        Some(value) => u16::try_from(value)
            .map(Some)
            .map_err(|_| invalid_field_value(field, value.to_string())),
        None => Ok(None),
    }
}

fn optional_u32_list(
    object: &serde_json::Map<String, Value>,
    field: &'static str,
) -> ApiResult<Vec<u32>> {
    let Some(rows) = optional_array(object, field)? else {
        return Ok(Vec::new());
    };
    let mut values = Vec::with_capacity(rows.len());
    for row in rows {
        match row {
            Value::Number(value) => {
                let parsed = value
                    .as_u64()
                    .and_then(|value| u32::try_from(value).ok())
                    .ok_or_else(|| invalid_field_value(field, value.to_string()))?;
                values.push(parsed);
            }
            Value::String(value) => {
                let parsed = value
                    .trim()
                    .parse::<u32>()
                    .map_err(|_| invalid_field_value(field, value.clone()))?;
                values.push(parsed);
            }
            _ => return Err(invalid_field_type(field)),
        }
    }
    Ok(values)
}

fn optional_string_list(
    object: &serde_json::Map<String, Value>,
    field: &'static str,
) -> ApiResult<Vec<String>> {
    let Some(rows) = optional_array(object, field)? else {
        return Ok(Vec::new());
    };
    let mut values = Vec::with_capacity(rows.len());
    for row in rows {
        let value = row.as_str().ok_or_else(|| invalid_field_type(field))?;
        if value.trim().is_empty() {
            continue;
        }
        values.push(value.to_string());
    }
    Ok(values)
}

/// 与通用 `optional_i64` 不同：数字/字符串解析不了时报错，不静默当缺失。
///
/// 扩展事实的 `ppid` / `start_time` 是结构化事实，写成 `"abc"` / `1.5` 是契约违例，
/// 静默忽略会让调查结果看起来合法但少字段。
fn optional_strict_i64(
    object: &serde_json::Map<String, Value>,
    field: &'static str,
) -> ApiResult<Option<i64>> {
    match object.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(value)) => value
            .as_i64()
            .map(Some)
            .ok_or_else(|| invalid_field_value(field, value.to_string())),
        Some(Value::String(value)) if value.trim().is_empty() => Ok(None),
        Some(Value::String(value)) => value
            .trim()
            .parse::<i64>()
            .map(Some)
            .map_err(|_| invalid_field_value(field, value.clone())),
        Some(_) => Err(invalid_field_type(field)),
    }
}

fn process_account_from_row(
    row: &serde_json::Map<String, Value>,
) -> ApiResult<Option<ProcessAccount>> {
    let Some(value) = row.get("account") else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let object = value
        .as_object()
        .ok_or_else(|| invalid_field_type("account"))?;
    let kind = required_string(object, "kind")?;
    if !["unix-uid", "windows-sid"].contains(&kind.as_str()) {
        return Err(invalid_field_value("account.kind", kind));
    }
    let id = required_string(object, "id")?;
    let name = optional_string(object, "name")?;
    Ok(Some(ProcessAccount { kind, id, name }))
}

/// 提取监听地址。
///
/// 只认 `service_endpoints[]` 数组 —— 不像 host/network 那样还要兼容存量单对象输入，
/// 因为这是新开的契约字段，没有历史数据要兼容。
pub fn extract_service_endpoint_candidates(
    envelope: &IngestEnvelope,
) -> ApiResult<ExtractedServiceEndpoints> {
    let payload = object_payload(envelope)?;
    let mut candidates = Vec::new();

    let rows = optional_array(payload, "service_endpoints")?;
    let reported = rows.is_some();
    if let Some(rows) = rows {
        candidates.reserve(rows.len());
        for row in rows {
            let row = row
                .as_object()
                .ok_or(invalid_field_type("service_endpoints[]"))?;
            candidates.push(service_endpoint_candidate_from_row(envelope, row)?);
        }
    }

    Ok(ExtractedServiceEndpoints {
        candidates,
        reported,
    })
}

/// 提取治理软件（agent 侧筛过的子集）。
///
/// 只认 `software[]` 数组；`reported` 区分「没这个字段」与「空数组」——
/// 前者不能触发清扫（旧 agentd 不带这个字段）。主机从 `hosts[0]` 取：
/// 一份快照就是一台机器。
pub fn extract_software_candidates(envelope: &IngestEnvelope) -> ApiResult<ExtractedSoftware> {
    let payload = object_payload(envelope)?;
    let rows = optional_array(payload, "software")?;
    let reported = rows.is_some();

    let (host_name, machine_id) = payload_host_locator(payload);

    let mut candidates = Vec::new();
    if let Some(rows) = rows {
        candidates.reserve(rows.len());
        for row in rows {
            let row = row.as_object().ok_or(invalid_field_type("software[]"))?;
            candidates.push(software_candidate_from_row(
                envelope,
                row,
                host_name.clone(),
                machine_id.clone(),
            )?);
        }
    }

    Ok(ExtractedSoftware {
        candidates,
        reported,
        host_name,
        machine_id,
    })
}

/// 快照里的主机定位：`host_name` 是正名，`hostname` 只是兼容别名。
/// 只读别名会让「没有 machine_id 的帧」整批解析不到主机（行全丢、清扫永久关）。
fn payload_host_locator(
    payload: &serde_json::Map<String, Value>,
) -> (Option<String>, Option<String>) {
    payload
        .get("hosts")
        .and_then(Value::as_array)
        .and_then(|hosts| hosts.first())
        .and_then(Value::as_object)
        .map(|host| {
            (
                optional_string_lossy(host, "host_name")
                    .or_else(|| optional_string_lossy(host, "hostname")),
                optional_string_lossy(host, "machine_id"),
            )
        })
        .unwrap_or((None, None))
}

/// 提取安全相关共享库（agentd `package` 探针的 `kind = "library"` 投影）。
///
/// `libraries` 是一个对象：`items[]` 是明细，其余字段是扫描摘要。
/// 只有 `items` 数组存在才视为 `reported`；缺席 / null 不能触发清扫。
pub fn extract_library_candidates(envelope: &IngestEnvelope) -> ApiResult<ExtractedLibraries> {
    let payload = object_payload(envelope)?;
    let (host_name, machine_id) = payload_host_locator(payload);

    let Some(raw) = payload.get("libraries") else {
        return Ok(ExtractedLibraries {
            candidates: Vec::new(),
            reported: false,
            summary: None,
            host_name,
            machine_id,
        });
    };
    if raw.is_null() {
        return Ok(ExtractedLibraries {
            candidates: Vec::new(),
            reported: false,
            summary: None,
            host_name,
            machine_id,
        });
    }
    let object = raw.as_object().ok_or(invalid_field_type("libraries"))?;
    let rows = optional_array(object, "items")?;
    // 没有 `items` 数组就不算一次有效上报：拿空结果去清扫会把存量库全标退役。
    let reported = rows.is_some();
    let rows = rows.unwrap_or_default();

    let mut candidates = Vec::with_capacity(rows.len());
    for row in rows {
        let row = row
            .as_object()
            .ok_or(invalid_field_type("libraries.items[]"))?;
        candidates.push(library_candidate_from_row(
            envelope,
            row,
            host_name.clone(),
            machine_id.clone(),
        )?);
    }

    let summary = reported.then(|| LibraryScanCandidate {
        tenant_id: envelope.tenant_id,
        host_name: host_name.clone(),
        machine_id: machine_id.clone(),
        count: optional_i64(object, "count")
            .ok()
            .flatten()
            .unwrap_or(candidates.len() as i64),
        digest: optional_string(object, "digest").ok().flatten(),
        truncated: flag_value(object, "truncated"),
        listing_cap: optional_i64(object, "listing_cap").ok().flatten(),
        ldconfig_status: optional_string(object, "ldconfig_status")
            .ok()
            .flatten()
            .unwrap_or_else(|| "unknown".to_string()),
        proc_maps_status: optional_string(object, "proc_maps_status")
            .ok()
            .flatten()
            .unwrap_or_else(|| "unknown".to_string()),
        package_index_status: optional_string(object, "package_index_status")
            .ok()
            .flatten()
            .unwrap_or_else(|| "unknown".to_string()),
    });

    Ok(ExtractedLibraries {
        candidates,
        reported,
        summary,
        host_name,
        machine_id,
    })
}

fn library_candidate_from_row(
    envelope: &IngestEnvelope,
    row: &serde_json::Map<String, Value>,
    host_name: Option<String>,
    machine_id: Option<String>,
) -> ApiResult<LibraryCandidate> {
    Ok(LibraryCandidate {
        tenant_id: envelope.tenant_id,
        source_kind: envelope.source_kind,
        host_name,
        machine_id,
        name: required_string(row, "name")?,
        path: required_string(row, "path")?,
        real_path: optional_string(row, "real_path")?,
        category: optional_string(row, "category")?.unwrap_or_else(|| "unknown".to_string()),
        arch: optional_string(row, "arch")?,
        size_bytes: optional_i64(row, "size_bytes")?,
        package_name: optional_string(row, "package_name")?,
        version: optional_string(row, "version")?,
        version_source: optional_string(row, "version_source")?
            .unwrap_or_else(|| "unknown".to_string()),
        loaded: library_loaded_state(row),
        loaded_process_count: optional_i64(row, "loaded_process_count")?,
        loaded_by: library_loaded_by(row),
    })
}

fn library_loaded_state(row: &serde_json::Map<String, Value>) -> LibraryLoadState {
    match row.get("loaded") {
        Some(Value::Bool(true)) => LibraryLoadState::Loaded,
        Some(Value::Bool(false)) => LibraryLoadState::NotLoaded,
        Some(Value::String(value)) => value.trim().parse().unwrap_or(LibraryLoadState::Unknown),
        _ => LibraryLoadState::Unknown,
    }
}

fn library_loaded_by(row: &serde_json::Map<String, Value>) -> Vec<String> {
    match row.get("loaded_by") {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .collect(),
        Some(Value::String(value)) => value
            .split(',')
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

fn flag_value(row: &serde_json::Map<String, Value>, field: &str) -> bool {
    match row.get(field) {
        Some(Value::Bool(value)) => *value,
        Some(Value::String(value)) => value.trim().eq_ignore_ascii_case("true"),
        _ => false,
    }
}

fn software_candidate_from_row(
    envelope: &IngestEnvelope,
    row: &serde_json::Map<String, Value>,
    host_name: Option<String>,
    machine_id: Option<String>,
) -> ApiResult<SoftwareCandidate> {
    Ok(SoftwareCandidate {
        tenant_id: envelope.tenant_id,
        environment_id: envelope.environment_id,
        source_kind: envelope.source_kind,
        host_name,
        machine_id,
        anchor_kind: required_string_like(row, "anchor_kind")?,
        anchor_value: required_string_like(row, "anchor_value")?,
        executable: optional_string(row, "executable")?,
        package_name: optional_string(row, "package_name")?,
        product_id: optional_string(row, "product_id")?,
        version: optional_string(row, "version")?,
        claimed_source: optional_string(row, "source")?,
        roles: string_list(row, "roles"),
        reasons: string_list(row, "reasons"),
        listeners: software_listeners(row),
    })
}

/// 部署位自报的监听地址。
///
/// 缺字段 / 形状不对的条目直接跳过：一条坏端口不该让整帧软件被拒；
/// 端口 `0` 不是监听（采集侧也按 `> 0` 过滤）。
fn software_listeners(row: &serde_json::Map<String, Value>) -> Vec<SoftwareListener> {
    row.get("listeners")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let object = item.as_object()?;
                    let protocol = object
                        .get("protocol")
                        .and_then(Value::as_str)?
                        .trim()
                        .to_ascii_lowercase();
                    let address = object
                        .get("address")
                        .or_else(|| object.get("bind_ip"))
                        .and_then(Value::as_str)?
                        .trim()
                        .to_string();
                    let port = match object.get("port")? {
                        Value::Number(value) => value.as_i64()?,
                        Value::String(value) => value.trim().parse().ok()?,
                        _ => return None,
                    };
                    if protocol.is_empty() || address.is_empty() || !(1..=65535).contains(&port) {
                        return None;
                    }
                    Some(SoftwareListener {
                        protocol,
                        address,
                        port: port as i32,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn string_list(row: &serde_json::Map<String, Value>, key: &str) -> Vec<String> {
    row.get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// 提取容器。
///
/// 只认 `containers[]` 数组：这是新开的契约字段，没有存量单对象输入要兼容。
/// `reported` 区分「没这个字段」与「空数组」—— 前者不能触发清扫。
pub fn extract_container_runtime_candidates(
    envelope: &IngestEnvelope,
) -> ApiResult<ExtractedContainerRuntimes> {
    let payload = object_payload(envelope)?;
    let mut candidates = Vec::new();

    let rows = optional_array(payload, "containers")?;
    let reported = rows.is_some();
    if let Some(rows) = rows {
        candidates.reserve(rows.len());
        for row in rows {
            let row = row.as_object().ok_or(invalid_field_type("containers[]"))?;
            candidates.push(container_candidate_from_row(envelope, row)?);
        }
    }

    Ok(ExtractedContainerRuntimes {
        candidates,
        reported,
    })
}

/// 采集端的 `observed_at` 不能晚于这一帧的接收时刻。
///
/// 时钟偏快的 agent 会把 `valid_from` 写成未来时刻：之后每一次收尾只能靠
/// 1µs 门限兜底，`last_seen_at` 也会显示未来时间。push 协议下「观测先于送达」
/// 恒成立，所以用接收时刻封顶。缺字段仍然返回 `None`，由物化层用帧时间兜底。
fn observed_at_capped(
    envelope: &IngestEnvelope,
    row: &serde_json::Map<String, Value>,
) -> ApiResult<Option<ObservedAt>> {
    Ok(
        optional_timestamp(row, "observed_at")?
            .map(|at| ObservedAt(at.0.min(envelope.received_at))),
    )
}

fn container_candidate_from_row(
    envelope: &IngestEnvelope,
    row: &serde_json::Map<String, Value>,
) -> ApiResult<ContainerRuntimeCandidate> {
    // 容器 id 是身份的唯一依据：没有它就派生不出稳定资产 id。
    let container_key = required_string_like(row, "id")?;
    let k8s = row.get("k8s").and_then(Value::as_object);

    Ok(ContainerRuntimeCandidate {
        tenant_id: envelope.tenant_id,
        environment_id: envelope.environment_id,
        source_kind: envelope.source_kind,
        host_name: optional_string(row, "host_name")?
            .or_else(|| optional_string_lossy(row, "host_ref"))
            .or_else(|| optional_string_lossy(row, "hostname")),
        machine_id: optional_string(row, "machine_id")?,
        container_key,
        // 拿不到运行时就不猜：猜成 docker 会在卡片上写一个错的运行时。
        runtime_type: optional_string(row, "runtime")?.unwrap_or_else(|| "unknown".to_string()),
        runtime_namespace: optional_string(row, "runtime_namespace")?,
        container_name: optional_string(row, "name")?,
        image_ref: match optional_string(row, "image")? {
            Some(image) => Some(image),
            None => optional_string(row, "image_ref")?,
        },
        k8s_namespace: k8s.and_then(|k8s| optional_string_lossy(k8s, "namespace")),
        k8s_pod_uid: k8s.and_then(|k8s| optional_string_lossy(k8s, "pod_uid")),
        k8s_pod_name: k8s.and_then(|k8s| optional_string_lossy(k8s, "pod_name")),
        k8s_container_name: k8s.and_then(|k8s| optional_string_lossy(k8s, "container_name")),
        started_at: optional_timestamp(row, "started_at")?,
        observed_at: observed_at_capped(envelope, row)?,
    })
}

fn service_endpoint_candidate_from_row(
    envelope: &IngestEnvelope,
    row: &serde_json::Map<String, Value>,
) -> ApiResult<ServiceEndpointCandidate> {
    let protocol = optional_string(row, "protocol")?.unwrap_or_else(|| "tcp".to_string());
    let address = required_string_like(row, "address")?;
    let port_raw = required_string_like(row, "port")?;
    let port = port_raw
        .parse::<i32>()
        .map_err(|_| invalid_field_value("port", port_raw.clone()))?;
    // 端口 0 是内核的「随便给一个」占位，监听表里出现它说明采集读错了行；
    // 超出 65535 是同一种错误。两种都不能当资产写进库里。
    if !(1..=65535).contains(&port) {
        return Err(invalid_field_value("port", port.to_string()));
    }

    // pid 拿不到不是错误：只知道「某个地址在听」仍然值得入库。
    let pid = optional_u64(row, "pid")?
        .map(|value| {
            i32::try_from(value).map_err(|_| invalid_field_value("pid", value.to_string()))
        })
        .transpose()?;

    let host_name = optional_string(row, "host_name")?
        .or_else(|| optional_string_lossy(row, "host_ref"))
        .or_else(|| optional_string_lossy(row, "hostname"));
    let machine_id = optional_string(row, "machine_id")?;

    Ok(ServiceEndpointCandidate {
        tenant_id: envelope.tenant_id,
        environment_id: envelope.environment_id,
        source_kind: envelope.source_kind,
        host_name,
        machine_id,
        protocol: protocol.to_ascii_lowercase(),
        address,
        port,
        pid,
        process_executable: optional_string(row, "process_executable")?
            .or_else(|| optional_string_lossy(row, "executable")),
        process_identity: optional_string(row, "process_identity")?,
        container_id: optional_string(row, "container_id")?,
        binding_confidence: optional_string(row, "binding_confidence")?,
        observed_at: observed_at_capped(envelope, row)?,
    })
}

fn looks_like_edge_network_fact(object: &serde_json::Map<String, Value>) -> ApiResult<bool> {
    let target_kind = optional_string(object, "target_kind")?;
    if let Some(target_kind) = target_kind.as_deref() {
        if matches!(target_kind, "host" | "process" | "container") {
            return Ok(false);
        }
        if matches!(
            target_kind,
            "network_interface" | "host_network" | "network" | "ip" | "ip_address"
        ) {
            return Ok(true);
        }
    }

    Ok(optional_string(object, "ip")?.is_some()
        || optional_string(object, "ip_addr")?.is_some()
        || optional_string(object, "cidr")?.is_some())
}

fn network_candidate_from_row(
    envelope: &IngestEnvelope,
    row: &serde_json::Map<String, Value>,
    iface_layer: atlas_domain::NetworkLayer,
) -> ApiResult<NetworkSegmentCandidate> {
    let ip_addr = match optional_string(row, "ip_addr")? {
        Some(value) => Some(value),
        None => optional_string(row, "ip")?,
    };
    let prefix = optional_u64(row, "prefix")?;
    // 与 `interfaces` 那条路径同一口径：上报的 `cidr` 可能是「主机地址/掩码」，
    // 有 `ip` + `prefix` 就归一化成网络地址，不拿它当中段身份。
    let cidr = match (ip_addr.as_ref(), prefix) {
        (Some(ip), Some(prefix)) => Some(network_cidr(ip, prefix)),
        _ => optional_string(row, "cidr")?.map(|cidr| normalize_cidr(&cidr)),
    };

    if cidr.is_none() && ip_addr.is_none() {
        return Err(missing_field("cidr/ip_addr"));
    }

    let segment_name = match optional_string(row, "segment_name")? {
        Some(value) => Some(value),
        None => optional_string(row, "name")?,
    }
    .or_else(|| cidr.clone())
    .or_else(|| ip_addr.clone());

    Ok(NetworkSegmentCandidate {
        tenant_id: envelope.tenant_id,
        environment_id: envelope.environment_id,
        source_kind: envelope.source_kind,
        segment_name,
        cidr,
        gateway_ip: optional_string(row, "gateway_ip")?
            .or_else(|| optional_string_lossy(row, "gateway")),
        ip_addr,
        host_name: optional_string(row, "host_name")?
            .or_else(|| optional_string_lossy(row, "hostname")),
        machine_id: optional_string(row, "machine_id")?,
        iface_name: optional_string(row, "iface_name")?
            .or_else(|| optional_string_lossy(row, "interface_name"))
            .or_else(|| optional_string_lossy(row, "name")),
        iface_layer,
        external_ref: None,
        parent_external_ref: None,
        region: None,
        region_name: None,
        zone: None,
        route_table_id: None,
        network_acl_id: None,
        tags: None,
        cloud_account: None,
    })
}

fn looks_like_edge_process_fact(object: &serde_json::Map<String, Value>) -> ApiResult<bool> {
    let target_kind = optional_string(object, "target_kind")?;
    if let Some(target_kind) = target_kind.as_deref() {
        return Ok(target_kind == "process");
    }

    Ok(object.get("pid").is_some_and(|value| {
        value.is_number() || value.as_str().is_some_and(|v| !v.trim().is_empty())
    }) && optional_string_lossy(object, "process_key").is_some())
}

fn process_candidate_from_row(
    envelope: &IngestEnvelope,
    row: &serde_json::Map<String, Value>,
) -> ApiResult<ProcessRuntimeCandidate> {
    let pid_raw = required_string_like(row, "pid")?;
    let pid = pid_raw
        .parse::<i32>()
        .map_err(|_| invalid_field_value("pid", pid_raw.clone()))?;
    let executable = optional_string(row, "executable")?
        .or_else(|| optional_string_lossy(row, "executable_name"))
        .or_else(|| optional_string_lossy(row, "process_key"))
        .ok_or_else(|| missing_field("executable_name"))?;
    let observed_at = observed_at_capped(envelope, row)?;
    let host_name = optional_string(row, "host_name")?
        .or_else(|| optional_string_lossy(row, "host_ref"))
        .or_else(|| optional_string_lossy(row, "hostname"))
        .or_else(|| process_host_locator(row).and_then(|locator| locator.1));
    let machine_id = optional_string(row, "machine_id")?
        .or_else(|| process_host_locator(row).and_then(|locator| Some(locator.0)));

    Ok(ProcessRuntimeCandidate {
        tenant_id: envelope.tenant_id,
        environment_id: envelope.environment_id,
        source_kind: envelope.source_kind,
        host_name,
        machine_id,
        pid,
        executable,
        command_line: optional_string(row, "command_line")?,
        identity: optional_string(row, "identity")?,
        // 容器归属：`container_id` 与 `containers[].id` 是同一个采集侧 id。
        container_ref: optional_string(row, "container_id")?
            .or_else(|| optional_string_lossy(row, "container_ref")),
        service_ref: optional_string(row, "service_ref")?,
        instance_key: optional_string(row, "instance_key")?,
        observed_at,
    })
}

fn process_host_locator(row: &serde_json::Map<String, Value>) -> Option<(String, Option<String>)> {
    for key in ["machine_id", "target_ref", "process_key", "external_ref"] {
        let Some(value) = optional_string_lossy(row, key) else {
            continue;
        };
        if let Some(machine_id) = extract_machine_id_prefix(&value) {
            let host_name = machine_id.strip_prefix("hostname:").map(str::to_string);
            return Some((machine_id, host_name));
        }
    }

    None
}

fn extract_machine_id_prefix(value: &str) -> Option<String> {
    if let Some(prefix) = value.strip_suffix(":host") {
        if prefix.starts_with("hostname:") && prefix.len() > "hostname:".len() {
            return Some(prefix.to_string());
        }
    }

    if let Some(prefix) = value.strip_suffix(":process") {
        if prefix.starts_with("hostname:") && prefix.len() > "hostname:".len() {
            return Some(prefix.to_string());
        }
    }

    let prefix = value.split(":pid:").next()?;
    if prefix.starts_with("hostname:") && prefix.len() > "hostname:".len() {
        return Some(prefix.to_string());
    }
    None
}

pub fn extract_subject_candidates(envelope: &IngestEnvelope) -> ApiResult<ExtractedSubjects> {
    let payload = object_payload(envelope)?;
    let mut candidates = Vec::new();

    for row in first_array(payload, "subjects", "items")? {
        candidates.push(subject_candidate_from_row(
            envelope,
            row,
            "subjects[]",
            SubjectType::User,
        )?);
    }

    if let Some(rows) = optional_array(payload, "users")? {
        for row in rows {
            candidates.push(subject_candidate_from_row(
                envelope,
                row,
                "users[]",
                SubjectType::User,
            )?);
        }
    }

    if let Some(rows) = optional_array(payload, "groups")? {
        for row in rows {
            candidates.push(subject_candidate_from_row(
                envelope,
                row,
                "groups[]",
                SubjectType::Team,
            )?);
        }
    }

    Ok(ExtractedSubjects { candidates })
}

pub fn extract_host_telemetry_candidates(
    envelope: &IngestEnvelope,
) -> ApiResult<ExtractedHostTelemetry> {
    let payload = object_payload(envelope)?;
    let metric_name = optional_string(payload, "metric_name")?;
    let collection_kind = optional_string(payload, "collection_kind")?;
    let target_ref = optional_string(payload, "resource_ref")?
        .or_else(|| optional_string_lossy(payload, "target_ref"));

    if collection_kind.as_deref() != Some("host_metrics") || metric_name.is_none() {
        return Ok(ExtractedHostTelemetry {
            candidates: Vec::new(),
        });
    }

    let observed_at = ObservedAt(
        envelope
            .observed_at
            .ok_or_else(|| missing_field("collect.observed_at"))?
            .0
            .min(envelope.received_at),
    );
    let metric_name = metric_name.expect("checked above");
    let locator = target_ref.as_deref().and_then(extract_machine_id_prefix);
    let machine_id = optional_string(payload, "machine_id")?.or(locator.clone());
    let host_name = optional_string(payload, "host_name")?
        .or_else(|| optional_string_lossy(payload, "hostname"))
        .or_else(|| locator.and_then(|item| item.strip_prefix("hostname:").map(str::to_string)));

    Ok(ExtractedHostTelemetry {
        candidates: vec![HostTelemetryCandidate {
            tenant_id: envelope.tenant_id,
            environment_id: envelope.environment_id,
            source_kind: envelope.source_kind,
            host_name,
            machine_id,
            observed_at,
            metric_name,
            value_i64: metric_value_i64(payload),
            value_f64: metric_value_f64(payload),
        }],
    })
}

pub fn extract_process_telemetry_candidates(
    envelope: &IngestEnvelope,
) -> ApiResult<ExtractedProcessTelemetry> {
    let payload = object_payload(envelope)?;
    let metric_name = optional_string(payload, "metric_name")?;
    let collection_kind = optional_string(payload, "collection_kind")?;
    let process_ref = optional_string(payload, "resource_ref")?
        .or_else(|| optional_string_lossy(payload, "target_ref"));

    if collection_kind.as_deref() != Some("process_metrics")
        || metric_name.is_none()
        || process_ref.is_none()
    {
        return Ok(ExtractedProcessTelemetry {
            candidates: Vec::new(),
        });
    }

    let observed_at = ObservedAt(
        envelope
            .observed_at
            .ok_or_else(|| missing_field("collect.observed_at"))?
            .0
            .min(envelope.received_at),
    );
    let process_ref = process_ref.expect("checked above");
    let process_locator = extract_process_ref_parts(&process_ref)
        .ok_or_else(|| invalid_field_value("payload.resource_ref", process_ref.clone()))?;

    Ok(ExtractedProcessTelemetry {
        candidates: vec![ProcessTelemetryCandidate {
            tenant_id: envelope.tenant_id,
            environment_id: envelope.environment_id,
            source_kind: envelope.source_kind,
            host_name: process_locator
                .machine_id
                .strip_prefix("hostname:")
                .map(str::to_string),
            machine_id: Some(process_locator.machine_id),
            process_ref,
            pid: process_locator.pid,
            observed_at,
            metric_name: metric_name.expect("checked above"),
            value_i64: metric_value_i64(payload),
            value_string: metric_value_string(payload),
        }],
    })
}

pub fn extract_responsibility_assignment_candidates(
    envelope: &IngestEnvelope,
) -> ApiResult<ExtractedResponsibilityAssignments> {
    let payload = object_payload(envelope)?;
    let rows = first_array(payload, "responsibility_assignments", "items")?;

    let mut candidates = Vec::with_capacity(rows.len());
    for row in rows {
        let row = row
            .as_object()
            .ok_or(invalid_field_type("responsibility_assignments[]"))?;

        candidates.push(ResponsibilityAssignmentCandidate {
            tenant_id: envelope.tenant_id,
            source_kind: envelope.source_kind,
            subject_display_name: optional_string(row, "subject_display_name")?,
            subject_external_ref: optional_string(row, "subject_external_ref")?,
            subject_email: optional_string(row, "subject_email")?,
            target_kind: optional_object_kind(row, "target_kind")?
                .unwrap_or(atlas_domain::ObjectKind::Host),
            target_external_ref: optional_string(row, "target_external_ref")?,
            role: optional_responsibility_role(row, "role")?
                .unwrap_or(atlas_domain::ResponsibilityRole::Owner),
            validity: atlas_domain::ValidityWindow {
                valid_from: envelope.received_at,
                valid_to: None,
            },
        });
    }

    Ok(ExtractedResponsibilityAssignments { candidates })
}

mod cloud_network;
mod json_fields;
pub use cloud_network::*;
use json_fields::*;

#[cfg(test)]
mod tests;
