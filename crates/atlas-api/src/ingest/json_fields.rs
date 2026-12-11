use std::collections::BTreeMap;

use atlas_domain::{
    IngestEnvelope, NetworkLayer, NetworkSegmentCandidate, ServiceBoundary, ServiceType,
    SubjectCandidate, SubjectType, classify_interface,
};
use chrono::Utc;
use serde_json::Value;

use super::{ExtractedNetworkSegments, extract_machine_id_prefix};
use crate::error::{
    ApiResult, invalid_field_type, invalid_field_value, missing_field, missing_payload,
    payload_must_be_object,
};

pub(super) fn object_payload(
    envelope: &IngestEnvelope,
) -> ApiResult<&serde_json::Map<String, Value>> {
    envelope
        .payload_inline
        .as_ref()
        .ok_or(missing_payload())?
        .as_object()
        .ok_or(payload_must_be_object())
}

pub(super) fn optional_array<'a>(
    object: &'a serde_json::Map<String, Value>,
    field: &'static str,
) -> ApiResult<Option<Vec<&'a Value>>> {
    match object.get(field) {
        Some(Value::Array(values)) => Ok(Some(values.iter().collect())),
        // `null` 与缺席同义：与 `optional_string` 同一口径。生产端把可选列表序列化成
        // `null` 是常态（含 Go/Rust 的 `Option<Vec<_>>`），一个 `null` 不该让**整个**
        // 信封报 `invalid_field_type` 被打回。
        Some(Value::Null) | None => Ok(None),
        Some(_) => Err(invalid_field_type(field)),
    }
}

pub(super) fn first_array<'a>(
    object: &'a serde_json::Map<String, Value>,
    preferred: &'static str,
    fallback: &'static str,
) -> ApiResult<Vec<&'a Value>> {
    if let Some(values) = optional_array(object, preferred)? {
        return Ok(values);
    }

    Ok(optional_array(object, fallback)?.unwrap_or_default())
}

pub(super) fn required_string(
    object: &serde_json::Map<String, Value>,
    field: &'static str,
) -> ApiResult<String> {
    optional_string(object, field)?.ok_or(missing_field(field))
}

/// 接受 JSON 字符串或数字并转成字符串。
///
/// `pid` 在目标态输入里是数字（`"pid": 210`），而旧样例用字符串；两者都应收。
pub(super) fn required_string_like(
    object: &serde_json::Map<String, Value>,
    field: &'static str,
) -> ApiResult<String> {
    match object.get(field) {
        Some(Value::String(value)) if !value.trim().is_empty() => Ok(value.clone()),
        Some(Value::Number(value)) => Ok(value.to_string()),
        Some(Value::Null) | None => Err(missing_field(field)),
        Some(_) => Err(invalid_field_type(field)),
    }
}

pub(super) fn required_string_any(
    object: &serde_json::Map<String, Value>,
    fields: &'static [&'static str],
) -> ApiResult<String> {
    for field in fields {
        if let Some(value) = optional_string(object, field)? {
            return Ok(value);
        }
    }

    Err(missing_field(fields[0]))
}

pub(super) fn optional_string(
    object: &serde_json::Map<String, Value>,
    field: &'static str,
) -> ApiResult<Option<String>> {
    match object.get(field) {
        Some(Value::String(value)) if !value.trim().is_empty() => Ok(Some(value.clone())),
        Some(Value::String(_)) => Ok(None),
        Some(Value::Null) | None => Ok(None),
        Some(_) => Err(invalid_field_type(field)),
    }
}

pub(super) fn optional_string_lossy(
    object: &serde_json::Map<String, Value>,
    field: &str,
) -> Option<String> {
    match object.get(field) {
        Some(Value::String(value)) if !value.trim().is_empty() => Some(value.clone()),
        _ => None,
    }
}

pub(super) fn metric_value_i64(object: &serde_json::Map<String, Value>) -> Option<i64> {
    match object.get("value") {
        Some(Value::Number(value)) => value.as_i64(),
        _ => None,
    }
}

pub(super) fn metric_value_f64(object: &serde_json::Map<String, Value>) -> Option<f64> {
    match object.get("value") {
        Some(Value::Number(value)) => value.as_f64(),
        _ => None,
    }
}

pub(super) fn metric_value_string(object: &serde_json::Map<String, Value>) -> Option<String> {
    match object.get("value") {
        Some(Value::String(value)) if !value.trim().is_empty() => Some(value.clone()),
        _ => None,
    }
}

pub(super) struct ProcessRefParts {
    pub(super) machine_id: String,
    pub(super) pid: i32,
}

pub(super) fn extract_process_ref_parts(value: &str) -> Option<ProcessRefParts> {
    let machine_id = extract_machine_id_prefix(value)?;
    let pid_part = value.split(":pid:").nth(1)?;
    let pid_raw = pid_part.split(':').next()?;
    let pid = pid_raw.parse::<i32>().ok()?;

    Some(ProcessRefParts { machine_id, pid })
}

pub(super) fn extract_network_segments_from_interfaces(
    envelope: &IngestEnvelope,
    interface_rows: Vec<&Value>,
) -> ApiResult<ExtractedNetworkSegments> {
    let payload = object_payload(envelope)?;
    let host = payload.get("host").and_then(Value::as_object);
    let host_from_hosts = payload
        .get("hosts")
        .and_then(Value::as_array)
        .and_then(|hosts| hosts.first())
        .and_then(Value::as_object);
    let host_name = host
        .and_then(|host| optional_string_lossy(host, "host_name"))
        .or_else(|| host.and_then(|host| optional_string_lossy(host, "hostname")))
        .or_else(|| host_from_hosts.and_then(|host| optional_string_lossy(host, "host_name")))
        .or_else(|| host_from_hosts.and_then(|host| optional_string_lossy(host, "hostname")));
    let machine_id = host
        .and_then(|host| optional_string_lossy(host, "machine_id"))
        .or_else(|| host_from_hosts.and_then(|host| optional_string_lossy(host, "machine_id")));

    let mut candidates = Vec::new();
    for row in interface_rows {
        let row = row.as_object().ok_or(invalid_field_type("interfaces[]"))?;
        let iface_name = optional_string(row, "name")?;
        // 网卡先分层。`None` = 不是这台机的网络位置（`veth*` / `kube-ipvs0` /
        // `cali*` 这类每端点噪声，一台机几十上百条），直接不建段；
        // `docker0` / `br-*` 是容器层、`wt0` 是 overlay 层，要建段、只是不进物理拓扑。
        let iface_layer = match iface_name.as_deref() {
            Some(name) => match classify_interface(name) {
                Some(layer) => layer,
                None => continue,
            },
            // 没报网卡名的地址（旧采集路径）：当物理层，不猜。
            None => NetworkLayer::Physical,
        };
        let row_host_ref = optional_string(row, "host_ref")?;
        let row_machine_id = optional_string(row, "machine_id")?;
        let addresses = optional_array(row, "addresses")?.unwrap_or_default();
        for address in addresses {
            let address = address
                .as_object()
                .ok_or(invalid_field_type("interfaces[].addresses[]"))?;
            let ip_addr = optional_string(address, "ip")?;
            let prefix = optional_u64(address, "prefix")?;
            // **归一化优先**：上报的 `cidr` 是「主机地址/掩码」（`10.168.0.12/24`），
            // 不是网段（`10.168.0.0/24`）。按地址建段，同一个 /24 里每台机都会各成一段
            // （现场 21 台机的 10.168.0.0/24 被拆成了 6 个「子网」）。
            let cidr = match (ip_addr.as_ref(), prefix) {
                (Some(ip), Some(prefix)) => Some(network_cidr(ip, prefix)),
                // 只有 `cidr` 时同样要归一化：它就是「主机地址/掩码」，不归一化
                // 等于把归一化留了个后门（一台机一个子网的老问题会原地复活）。
                _ => optional_string(address, "cidr")?.map(|cidr| normalize_cidr(&cidr)),
            };
            candidates.push(NetworkSegmentCandidate {
                tenant_id: envelope.tenant_id,
                environment_id: envelope.environment_id,
                source_kind: envelope.source_kind,
                segment_name: cidr.clone().or_else(|| ip_addr.clone()),
                cidr,
                gateway_ip: optional_string(address, "gateway")?,
                ip_addr,
                host_name: row_host_ref.clone().or_else(|| host_name.clone()),
                machine_id: row_machine_id.clone().or_else(|| machine_id.clone()),
                iface_name: iface_name.clone(),
                iface_layer,
                // 端侧不认识云侧的 VPC/Subnet ID。
                external_ref: None,
                parent_external_ref: None,
                region: None,
                region_name: None,
                zone: None,
                route_table_id: None,
                network_acl_id: None,
                tags: None,
                cloud_account: None,
            });
        }
    }

    Ok(ExtractedNetworkSegments {
        candidates,
        reported: true,
    })
}

/// 归一化上报的 `cidr` 字符串（`ip/前缀`）。拿不到合法前缀时原样返回，不猜。
pub(super) fn normalize_cidr(value: &str) -> String {
    let value = value.trim();
    let Some((ip, prefix)) = value.split_once('/') else {
        return value.to_string();
    };
    match prefix.trim().parse::<u64>() {
        Ok(prefix) => network_cidr(ip.trim(), prefix),
        Err(_) => value.to_string(),
    }
}

pub(super) fn network_cidr(ip: &str, prefix: u64) -> String {
    if prefix <= 32 {
        if let Ok(ipv4) = ip.parse::<std::net::Ipv4Addr>() {
            let ip_num = u32::from(ipv4);
            let mask = if prefix == 0 {
                0
            } else {
                u32::MAX << (32 - prefix)
            };
            return format!("{}/{}", std::net::Ipv4Addr::from(ip_num & mask), prefix);
        }
    }

    if prefix <= 128 {
        if let Ok(ipv6) = ip.parse::<std::net::Ipv6Addr>() {
            let mask = if prefix == 0 {
                0
            } else {
                u128::MAX << (128 - prefix)
            };
            return format!(
                "{}/{}",
                std::net::Ipv6Addr::from(u128::from(ipv6) & mask),
                prefix
            );
        }
    }

    format!("{ip}/{prefix}")
}

/// 「不是主机所在网段」的网卡：容器 veth / overlay / 隧道 / 虚拟端点。
///
/// 这些网卡上的地址是**服务地址或容器内部地址**，不是这台机在物理网络上的位置。
/// `docker0` / `cni0` / `br-*` 这类网桥**不算**：它们是主机真实接上的共享网段，
/// 多网卡主机的关联也不靠它们判断。
///
/// 具体分层见 [`atlas_domain::classify_interface`]：`docker0` / `br-*` 是容器层，
/// `wt0` / `wg0` 是 overlay 层，`veth*` / `kube-ipvs0` 这类每端点噪声不建段。
pub(super) fn is_virtual_interface(name: &str) -> bool {
    let name = name.trim();
    if matches!(name, "lo" | "kube-ipvs0") {
        return true;
    }
    const PREFIXES: &[&str] = &[
        "veth", "virbr", "tunl", "ip6tnl", "flannel", "cali", "vxlan", "dummy", "vnet", "tap",
        "kube-",
    ];
    PREFIXES.iter().any(|prefix| name.starts_with(prefix))
}

pub(super) fn subject_candidate_from_row(
    envelope: &IngestEnvelope,
    row: &Value,
    field: &'static str,
    default_type: SubjectType,
) -> ApiResult<SubjectCandidate> {
    let row = row.as_object().ok_or(invalid_field_type(field))?;
    let display_name = required_string_any(row, &["display_name", "name"])?;
    let subject_type = match optional_subject_type(row, "subject_type")? {
        Some(subject_type) => Some(subject_type),
        None => optional_subject_type(row, "group_type")?,
    }
    .unwrap_or(default_type);

    Ok(SubjectCandidate {
        tenant_id: envelope.tenant_id,
        source_kind: envelope.source_kind,
        subject_type,
        external_ref: optional_string(row, "external_ref")?
            .or_else(|| optional_string_lossy(row, "external_id")),
        display_name,
        email: optional_string(row, "email")?,
        is_active: optional_bool(row, "is_active")?.unwrap_or(true),
    })
}

pub(super) fn optional_u64(
    object: &serde_json::Map<String, Value>,
    field: &'static str,
) -> ApiResult<Option<u64>> {
    match object.get(field) {
        Some(Value::Number(value)) => value
            .as_u64()
            .map(Some)
            .ok_or_else(|| invalid_field_type(field)),
        Some(Value::Null) | None => Ok(None),
        Some(_) => Err(invalid_field_type(field)),
    }
}

pub(super) fn optional_timestamp(
    object: &serde_json::Map<String, Value>,
    field: &'static str,
) -> ApiResult<Option<atlas_domain::ObservedAt>> {
    match object.get(field) {
        Some(Value::String(value)) => {
            let parsed = chrono::DateTime::parse_from_rfc3339(value)
                .map_err(|_| invalid_field_value(field, value.clone()))?
                .with_timezone(&Utc);
            Ok(Some(atlas_domain::ObservedAt(parsed)))
        }
        Some(Value::Null) | None => Ok(None),
        Some(_) => Err(invalid_field_type(field)),
    }
}

pub(super) fn optional_bool(
    object: &serde_json::Map<String, Value>,
    field: &'static str,
) -> ApiResult<Option<bool>> {
    match object.get(field) {
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(Value::Null) | None => Ok(None),
        Some(_) => Err(invalid_field_type(field)),
    }
}

pub(super) fn optional_service_type(
    object: &serde_json::Map<String, Value>,
    field: &'static str,
) -> ApiResult<Option<ServiceType>> {
    optional_string(object, field)?
        .map(|value| match value.as_str() {
            "application" => Ok(ServiceType::Application),
            "data" => Ok(ServiceType::Data),
            "platform" => Ok(ServiceType::Platform),
            "shared" => Ok(ServiceType::Shared),
            _ => Err(invalid_field_value(field, value)),
        })
        .transpose()
}

pub(super) fn optional_service_boundary(
    object: &serde_json::Map<String, Value>,
    field: &'static str,
) -> ApiResult<Option<ServiceBoundary>> {
    optional_string(object, field)?
        .map(|value| match value.as_str() {
            "internal" => Ok(ServiceBoundary::Internal),
            "external" => Ok(ServiceBoundary::External),
            "partner" => Ok(ServiceBoundary::Partner),
            "saas" => Ok(ServiceBoundary::Saas),
            _ => Err(invalid_field_value(field, value)),
        })
        .transpose()
}

pub(super) fn optional_subject_type(
    object: &serde_json::Map<String, Value>,
    field: &'static str,
) -> ApiResult<Option<SubjectType>> {
    optional_string(object, field)?
        .map(|value| match value.as_str() {
            "user" => Ok(SubjectType::User),
            "team" => Ok(SubjectType::Team),
            "rotation" => Ok(SubjectType::Rotation),
            "service_account" => Ok(SubjectType::ServiceAccount),
            _ => Err(invalid_field_value(field, value)),
        })
        .transpose()
}

pub(super) fn optional_responsibility_role(
    object: &serde_json::Map<String, Value>,
    field: &'static str,
) -> ApiResult<Option<atlas_domain::ResponsibilityRole>> {
    optional_string(object, field)?
        .map(|value| match value.as_str() {
            "owner" => Ok(atlas_domain::ResponsibilityRole::Owner),
            "maintainer" => Ok(atlas_domain::ResponsibilityRole::Maintainer),
            "oncall" => Ok(atlas_domain::ResponsibilityRole::Oncall),
            "security" => Ok(atlas_domain::ResponsibilityRole::Security),
            _ => Err(invalid_field_value(field, value)),
        })
        .transpose()
}

pub(super) fn optional_object_kind(
    object: &serde_json::Map<String, Value>,
    field: &'static str,
) -> ApiResult<Option<atlas_domain::ObjectKind>> {
    optional_string(object, field)?
        .map(|value| match value.as_str() {
            "host" => Ok(atlas_domain::ObjectKind::Host),
            "network_segment" => Ok(atlas_domain::ObjectKind::NetworkSegment),
            "subject" => Ok(atlas_domain::ObjectKind::Subject),
            _ => Err(invalid_field_value(field, value)),
        })
        .transpose()
}

#[allow(dead_code)]
pub(super) fn empty_metadata() -> BTreeMap<String, String> {
    BTreeMap::new()
}
