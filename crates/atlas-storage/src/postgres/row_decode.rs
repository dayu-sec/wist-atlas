use atlas_domain::{
    BusinessMembership, BusinessTargetKind, BusinessUnit, ElasticIp, HostAgentIdentity,
    HostInventory, HostNetAssoc, HostRuntimeState, InstanceEndpoint, NetworkDomain, NetworkSegment,
    ObjectKind, ProcessRuntimeState, ResponsibilityAssignment, RetirementOwner, RuntimeBinding,
    RuntimeObjectType, SecureAccessMember, SecureAccessSystem, SecureAccessUnit, ServiceEntity,
    ServiceInstance, Subject, TenantId,
};
use chrono::{DateTime, Utc};
use orion_error::prelude::SourceRawErr;
use uuid::Uuid;

use crate::memory::IngestJobEntry;
use crate::{StorageReason, StorageResult, decode_failed, operation_failed};

pub(super) fn decode_host(row: &[String]) -> StorageResult<HostInventory> {
    Ok(HostInventory {
        host_id: parse_uuid(&row[0])?,
        tenant_id: TenantId(parse_uuid(&row[1])?),
        environment_id: parse_optional_uuid(&row[2])?.map(atlas_domain::EnvironmentId),
        host_name: row[3].clone(),
        machine_id: empty_to_none(&row[4]),
        os_name: empty_to_none(&row[5]),
        os_version: empty_to_none(&row[6]),
        created_at: parse_datetime(&row[7])?,
        last_inventory_at: parse_datetime(&row[8])?,
        arch: empty_to_none(&row[9]),
        stale_at: empty_to_none(&row[10])
            .map(|value| parse_datetime(&value))
            .transpose()?,
        ingest_scope: empty_to_none(&row[11]),
        miss_count: parse_optional_i64(&row[12])?.unwrap_or(0),
        // 追加在最后：不改动既有列的下标，老快照/老断言不用跟着动。
        cloud_instance_id: empty_to_none(&row[13]),
        cloud_account: empty_to_none(&row[14]),
        hardware_uuid: empty_to_none(&row[15]),
        cloud: parse_optional_json(&row[16])?,
        os_type: empty_to_none(&row[17]).filter(|value| !value.trim().is_empty()),
    })
}

pub(super) fn decode_elastic_ip(row: &[String]) -> StorageResult<ElasticIp> {
    // 绑定三件套要么都在、要么都不在：`bound_target_kind` 是判据。
    let bound_target_kind = empty_to_none(&row[9])
        .map(|value| parse_elastic_ip_target(&value))
        .transpose()?;
    let binding = match bound_target_kind {
        None => None,
        Some(target_kind) => Some(atlas_domain::ElasticIpBinding {
            target_kind,
            host_id: parse_optional_uuid(&row[10])?,
            external_target_ref: empty_to_none(&row[11]),
            bound_since: empty_to_none(&row[12])
                .map(|value| parse_datetime(&value))
                .transpose()?,
        }),
    };

    Ok(ElasticIp {
        elastic_ip_id: parse_uuid(&row[0])?,
        tenant_id: TenantId(parse_uuid(&row[1])?),
        environment_id: parse_optional_uuid(&row[2])?.map(atlas_domain::EnvironmentId),
        external_ref: row[3].clone(),
        address: row[4].clone(),
        status: parse_elastic_ip_status(&row[5])?,
        address_type: empty_to_none(&row[18])
            .map(|value| atlas_domain::ElasticIpAddressType::from_reported(&value)),
        region: empty_to_none(&row[19]),
        provider: empty_to_none(&row[20]),
        charge_type: empty_to_none(&row[6]),
        bandwidth_mbps: parse_optional_i64(&row[7])?,
        cloud_account: empty_to_none(&row[8]),
        binding,
        created_at: parse_datetime(&row[13])?,
        last_inventory_at: parse_datetime(&row[14])?,
        stale_at: empty_to_none(&row[15])
            .map(|value| parse_datetime(&value))
            .transpose()?,
        miss_count: parse_optional_i64(&row[16])?.unwrap_or(0),
        ingest_scope: empty_to_none(&row[17]),
    })
}

fn parse_elastic_ip_status(value: &str) -> StorageResult<atlas_domain::ElasticIpStatus> {
    match value {
        "bound" => Ok(atlas_domain::ElasticIpStatus::Bound),
        "unbound" => Ok(atlas_domain::ElasticIpStatus::Unbound),
        "unknown" => Ok(atlas_domain::ElasticIpStatus::Unknown),
        other => Err(operation_failed(format!(
            "unknown elastic ip status `{other}`"
        ))),
    }
}

fn parse_elastic_ip_target(value: &str) -> StorageResult<atlas_domain::ElasticIpTarget> {
    match value {
        "host" => Ok(atlas_domain::ElasticIpTarget::Host),
        "nat_gateway" => Ok(atlas_domain::ElasticIpTarget::NatGateway),
        "load_balancer" => Ok(atlas_domain::ElasticIpTarget::LoadBalancer),
        "unknown" => Ok(atlas_domain::ElasticIpTarget::Unknown),
        other => Err(operation_failed(format!(
            "unknown elastic ip target `{other}`"
        ))),
    }
}

pub(super) fn decode_network_domain(row: &[String]) -> StorageResult<NetworkDomain> {
    Ok(NetworkDomain {
        network_domain_id: parse_uuid(&row[0])?,
        tenant_id: TenantId(parse_uuid(&row[1])?),
        environment_id: parse_optional_uuid(&row[2])?.map(atlas_domain::EnvironmentId),
        external_ref: empty_to_none(&row[8]),
        name: row[3].clone(),
        kind: parse_network_domain_kind(&row[4])?,
        cidr: empty_to_none(&row[9]),
        description: empty_to_none(&row[5]),
        cloud_account: empty_to_none(&row[10]),
        stale_at: empty_to_none(&row[11])
            .map(|value| parse_datetime(&value))
            .transpose()?,
        miss_count: parse_optional_i64(&row[12])?.unwrap_or(0),
        ingest_scope: empty_to_none(&row[13]),
        region: empty_to_none(&row[14]),
        region_name: empty_to_none(&row[15]),
        tags: parse_optional_json(&row[16])?,
        created_at: parse_datetime(&row[6])?,
        updated_at: parse_datetime(&row[7])?,
    })
}

pub(super) fn decode_network_segment(row: &[String]) -> StorageResult<NetworkSegment> {
    Ok(NetworkSegment {
        network_segment_id: parse_uuid(&row[0])?,
        tenant_id: TenantId(parse_uuid(&row[1])?),
        network_domain_id: parse_optional_uuid(&row[2])?,
        environment_id: parse_optional_uuid(&row[3])?.map(atlas_domain::EnvironmentId),
        external_ref: empty_to_none(&row[10]),
        name: row[4].clone(),
        cidr: empty_to_none(&row[5]),
        gateway_ip: empty_to_none(&row[6]),
        address_family: parse_address_family(&row[7])?,
        cloud_account: empty_to_none(&row[11]),
        stale_at: empty_to_none(&row[12])
            .map(|value| parse_datetime(&value))
            .transpose()?,
        miss_count: parse_optional_i64(&row[13])?.unwrap_or(0),
        ingest_scope: empty_to_none(&row[14]),
        region: empty_to_none(&row[15]),
        region_name: empty_to_none(&row[16]),
        zone: empty_to_none(&row[17]),
        route_table_id: empty_to_none(&row[18]),
        network_acl_id: empty_to_none(&row[19]),
        tags: parse_optional_json(&row[20])?,
        created_at: parse_datetime(&row[8])?,
        updated_at: parse_datetime(&row[9])?,
    })
}

pub(super) fn decode_retirement_owner(row: &[String]) -> StorageResult<RetirementOwner> {
    Ok(RetirementOwner {
        tenant_id: TenantId(parse_uuid(&row[0])?),
        cloud_account: row[1].clone(),
        producer: row[2].clone(),
        claimed_at: parse_datetime(&row[3])?,
    })
}

pub(super) fn decode_host_net_assoc(row: &[String]) -> StorageResult<HostNetAssoc> {
    Ok(HostNetAssoc {
        assoc_id: parse_uuid(&row[0])?,
        tenant_id: TenantId(parse_uuid(&row[1])?),
        host_id: parse_uuid(&row[2])?,
        network_segment_id: parse_uuid(&row[3])?,
        ip_addr: row[4].clone(),
        iface_name: empty_to_none(&row[5]),
        // 未知取值回退到 `physical`：老二进制读到新层时不要整行读失败。
        layer: row[6]
            .parse()
            .unwrap_or(atlas_domain::NetworkLayer::Physical),
        network_interface_id: row
            .get(11)
            .and_then(|value| empty_to_none(value))
            .map(|value| parse_uuid(&value))
            .transpose()?,
        network_interface_external_ref: row.get(12).and_then(|value| empty_to_none(value)),
        validity: atlas_domain::ValidityWindow {
            valid_from: parse_datetime(&row[7])?,
            valid_to: empty_to_none(&row[8])
                .map(|value| parse_datetime(&value))
                .transpose()?,
        },
        created_at: parse_datetime(&row[9])?,
        updated_at: parse_datetime(&row[10])?,
    })
}

pub(super) fn decode_host_runtime_state(row: &[String]) -> StorageResult<HostRuntimeState> {
    Ok(HostRuntimeState {
        host_id: parse_uuid(&row[0])?,
        observed_at: atlas_domain::ObservedAt(parse_datetime(&row[1])?),
        boot_id: empty_to_none(&row[2]),
        uptime_seconds: parse_optional_i64(&row[3])?,
        loadavg_1m: parse_optional_f64(&row[4])?,
        loadavg_5m: parse_optional_f64(&row[5])?,
        loadavg_15m: parse_optional_f64(&row[6])?,
        cpu_usage_pct: parse_optional_f64(&row[7])?,
        memory_used_bytes: parse_optional_i64(&row[8])?,
        memory_available_bytes: parse_optional_i64(&row[9])?,
        process_count: parse_optional_i64(&row[10])?,
        container_count: parse_optional_i64(&row[11])?,
        agent_health: parse_agent_health(&row[12])?,
    })
}

pub(super) fn decode_process_runtime_state(row: &[String]) -> StorageResult<ProcessRuntimeState> {
    Ok(ProcessRuntimeState {
        process_id: parse_uuid(&row[0])?,
        tenant_id: TenantId(parse_uuid(&row[1])?),
        host_id: parse_uuid(&row[2])?,
        container_id: parse_optional_uuid(&row[3])?,
        external_ref: empty_to_none(&row[4]),
        pid: row[5]
            .parse::<i32>()
            .map_err(|err| operation_failed(err.to_string()))?,
        executable: row[6].clone(),
        command_line: empty_to_none(&row[7]),
        process_state: empty_to_none(&row[8]),
        memory_rss_kib: parse_optional_i64(&row[9])?,
        started_at: parse_datetime(&row[10])?,
        observed_at: atlas_domain::ObservedAt(parse_datetime(&row[11])?),
        stale_at: empty_to_none(&row[12])
            .map(|value| parse_datetime(&value))
            .transpose()?,
        ingest_scope: empty_to_none(&row[13]),
        identity: empty_to_none(&row[14]),
        // 扩展事实字段不落 process_runtime_state：查询时从 process_extended_fact 合并。
        ppid: None,
        account: None,
        start_time: None,
        extended_fact_observed_at: None,
        extended_fact_command_id: None,
    })
}

pub(super) fn decode_host_exposure_extended_fact(
    row: &[String],
) -> StorageResult<atlas_domain::HostExposureExtendedFact> {
    Ok(atlas_domain::HostExposureExtendedFact {
        host_id: parse_uuid(&row[0])?,
        tenant_id: TenantId(parse_uuid(&row[1])?),
        network_exposure_level: empty_to_none(&row[2])
            .map(|value| {
                value
                    .parse::<u8>()
                    .map_err(|err| operation_failed(err.to_string()))
            })
            .transpose()?,
        threat_level: row[3].clone(),
        listeners: parse_optional_json::<Vec<atlas_domain::ExposureListenerFact>>(&row[4])?
            .unwrap_or_default(),
        reachability: parse_optional_json::<Vec<atlas_domain::ExposureReachabilityFact>>(&row[5])?
            .unwrap_or_default(),
        observed_at: atlas_domain::ObservedAt(parse_datetime(&row[6])?),
        command_id: row[7].clone(),
        topic: row[8].clone(),
        source_name: row[9].clone(),
        reachability_directions: parse_optional_json::<
            Vec<atlas_domain::ExposureReachabilityDirectionFact>,
        >(&row[10])?
        .unwrap_or_default(),
        // 旧库行（迁移 0036 之前的 11 列）缺该列时按空数组处理。
        external_reachability: match row.get(11) {
            Some(value) => {
                parse_optional_json::<Vec<atlas_domain::ExposureExternalReachabilityFact>>(value)?
                    .unwrap_or_default()
            }
            None => Vec::new(),
        },
        // 旧库行（迁移 0038 之前的 12 列）缺列时按空数组处理。
        external_probes: match row.get(12) {
            Some(value) => {
                parse_optional_json::<Vec<atlas_domain::ExposureExternalProbeFact>>(value)?
                    .unwrap_or_default()
            }
            None => Vec::new(),
        },
        external_targets: match row.get(13) {
            Some(value) => {
                parse_optional_json::<Vec<atlas_domain::ExposureExternalTargetFact>>(value)?
                    .unwrap_or_default()
            }
            None => Vec::new(),
        },
        external_claims: match row.get(14) {
            Some(value) => {
                parse_optional_json::<Vec<atlas_domain::ExposureExternalClaimFact>>(value)?
                    .unwrap_or_default()
            }
            None => Vec::new(),
        },
    })
}

pub(super) fn decode_process_extended_fact(
    row: &[String],
) -> StorageResult<atlas_domain::ProcessExtendedFact> {
    let account_kind = empty_to_none(&row[7]);
    let account_id = empty_to_none(&row[8]);
    let account = match (account_kind, account_id) {
        (Some(kind), Some(id)) => Some(atlas_domain::ProcessAccount {
            kind,
            id,
            name: empty_to_none(&row[9]),
        }),
        (None, None) => None,
        _ => {
            return Err(operation_failed(
                "process_extended_fact account kind/id must be present together".to_string(),
            ));
        }
    };
    Ok(atlas_domain::ProcessExtendedFact {
        process_id: parse_uuid(&row[0])?,
        tenant_id: TenantId(parse_uuid(&row[1])?),
        host_id: parse_uuid(&row[2])?,
        pid: row[3]
            .parse::<i32>()
            .map_err(|err| operation_failed(err.to_string()))?,
        identity: row[4].clone(),
        executable: row[5].clone(),
        ppid: parse_optional_i64(&row[6])?.map(|value| value as i32),
        account,
        start_time: empty_to_none(&row[10])
            .map(|value| parse_datetime(&value))
            .transpose()?,
        observed_at: atlas_domain::ObservedAt(parse_datetime(&row[11])?),
        command_id: row[12].clone(),
        topic: row[13].clone(),
        source_name: row[14].clone(),
    })
}

pub(super) fn decode_host_process_count(row: &[String]) -> StorageResult<(Uuid, i64)> {
    Ok((
        parse_uuid(&row[0])?,
        // COUNT(*) 在分组里不会是 NULL；空串只会来自列序错位，归 0 是可以接受的兜底。
        parse_optional_i64(&row[1])?.unwrap_or_default(),
    ))
}

pub(super) fn decode_container_runtime(
    row: &[String],
) -> StorageResult<atlas_domain::ContainerRuntime> {
    Ok(atlas_domain::ContainerRuntime {
        container_id: parse_uuid(&row[0])?,
        tenant_id: TenantId(parse_uuid(&row[1])?),
        pod_id: parse_optional_uuid(&row[2])?,
        host_id: parse_uuid(&row[3])?,
        runtime_type: parse_runtime_type(&row[4])?,
        runtime_namespace: empty_to_none(&row[5]),
        container_name: empty_to_none(&row[6]),
        image_ref: empty_to_none(&row[7]),
        external_ref: empty_to_none(&row[8]),
        started_at: empty_to_none(&row[9])
            .map(|value| parse_datetime(&value))
            .transpose()?,
        last_seen_at: parse_datetime(&row[10])?,
        stale_at: empty_to_none(&row[11])
            .map(|value| parse_datetime(&value))
            .transpose()?,
        ingest_scope: empty_to_none(&row[12]),
        pod_uid: empty_to_none(&row[13]),
        pod_name: empty_to_none(&row[14]),
        k8s_namespace: empty_to_none(&row[15]),
    })
}

/// 枚举列存的是 Rust 变体名（`Containerd` / `CriO`），不是采集侧的小写字符串。
pub(super) fn parse_runtime_type(value: &str) -> StorageResult<atlas_domain::RuntimeType> {
    match value {
        "Containerd" => Ok(atlas_domain::RuntimeType::Containerd),
        "Docker" => Ok(atlas_domain::RuntimeType::Docker),
        "CriO" => Ok(atlas_domain::RuntimeType::CriO),
        "Process" => Ok(atlas_domain::RuntimeType::Process),
        "Unknown" => Ok(atlas_domain::RuntimeType::Unknown),
        other => Err(decode_failed(format!("unsupported runtime type: {other}"))),
    }
}

pub(super) fn decode_service(row: &[String]) -> StorageResult<ServiceEntity> {
    Ok(ServiceEntity {
        service_id: parse_uuid(&row[0])?,
        tenant_id: TenantId(parse_uuid(&row[1])?),
        business_id: parse_optional_uuid(&row[2])?,
        system_id: parse_optional_uuid(&row[3])?,
        subsystem_id: parse_optional_uuid(&row[4])?,
        name: row[5].clone(),
        namespace: empty_to_none(&row[6]),
        service_type: parse_service_type(&row[7])?,
        boundary: parse_service_boundary(&row[8])?,
        provider: empty_to_none(&row[9]),
        external_ref: empty_to_none(&row[10]),
        created_at: parse_datetime(&row[11])?,
        updated_at: parse_datetime(&row[12])?,
    })
}

pub(super) fn decode_service_instance(row: &[String]) -> StorageResult<ServiceInstance> {
    Ok(ServiceInstance {
        instance_id: parse_uuid(&row[0])?,
        tenant_id: TenantId(parse_uuid(&row[1])?),
        service_id: parse_uuid(&row[2])?,
        workload_id: parse_optional_uuid(&row[3])?,
        started_at: parse_datetime(&row[4])?,
        ended_at: empty_to_none(&row[5])
            .map(|value| parse_datetime(&value))
            .transpose()?,
        last_seen_at: parse_datetime(&row[6])?,
    })
}

pub(super) fn decode_instance_endpoint(row: &[String]) -> StorageResult<InstanceEndpoint> {
    Ok(InstanceEndpoint {
        endpoint_id: parse_uuid(&row[0])?,
        tenant_id: TenantId(parse_uuid(&row[1])?),
        instance_id: parse_uuid(&row[2])?,
        address: row[3].clone(),
        // port 是 NOT NULL 列。解析失败只可能是列序错位，落成 0 会让排查静默失真。
        port: row[4]
            .parse::<i32>()
            .map_err(|err| operation_failed(err.to_string()))?,
        protocol: row[5].clone(),
        source: row[6].clone(),
        valid_from: parse_datetime(&row[7])?,
        valid_to: empty_to_none(&row[8])
            .map(|value| parse_datetime(&value))
            .transpose()?,
        created_at: parse_datetime(&row[9])?,
        updated_at: parse_datetime(&row[10])?,
    })
}

pub(super) fn decode_runtime_binding(row: &[String]) -> StorageResult<RuntimeBinding> {
    Ok(RuntimeBinding {
        binding_id: parse_uuid(&row[0])?,
        instance_id: parse_uuid(&row[1])?,
        object_type: parse_runtime_object_type(&row[2])?,
        object_id: parse_uuid(&row[3])?,
        scope: parse_binding_scope(&row[4])?,
        confidence: parse_confidence(&row[5])?,
        source: row[6].clone(),
        validity: atlas_domain::ValidityWindow {
            valid_from: parse_datetime(&row[7])?,
            valid_to: empty_to_none(&row[8])
                .map(|value| parse_datetime(&value))
                .transpose()?,
        },
        created_at: parse_datetime(&row[9])?,
        updated_at: parse_datetime(&row[10])?,
    })
}

pub(super) fn decode_subject(row: &[String]) -> StorageResult<Subject> {
    Ok(Subject {
        subject_id: parse_uuid(&row[0])?,
        tenant_id: TenantId(parse_uuid(&row[1])?),
        subject_type: parse_subject_type(&row[2])?,
        display_name: row[3].clone(),
        external_ref: empty_to_none(&row[4]),
        email: empty_to_none(&row[5]),
        is_active: row[6] == "true",
        created_at: parse_datetime(&row[7])?,
        updated_at: parse_datetime(&row[8])?,
    })
}

pub(super) fn decode_responsibility_assignment(
    row: &[String],
) -> StorageResult<ResponsibilityAssignment> {
    Ok(ResponsibilityAssignment {
        assignment_id: parse_uuid(&row[0])?,
        tenant_id: TenantId(parse_uuid(&row[1])?),
        subject_id: parse_uuid(&row[2])?,
        target_kind: parse_object_kind(&row[3])?,
        target_id: parse_uuid(&row[4])?,
        role: parse_responsibility_role(&row[5])?,
        source: row[6].clone(),
        validity: atlas_domain::ValidityWindow {
            valid_from: parse_datetime(&row[7])?,
            valid_to: empty_to_none(&row[8])
                .map(|value| parse_datetime(&value))
                .transpose()?,
        },
        created_at: parse_datetime(&row[9])?,
        updated_at: parse_datetime(&row[10])?,
    })
}

pub(super) fn decode_ingest_job(row: &[String]) -> StorageResult<IngestJobEntry> {
    Ok(IngestJobEntry {
        ingest_id: row[0].clone(),
        tenant_id: TenantId(parse_uuid(&row[1])?),
        source_kind: row[2].clone(),
        source_name: row[3].clone(),
        received_at: parse_datetime(&row[4])?,
        status: row[5].clone(),
        payload_ref: empty_to_none(&row[6]),
        error: empty_to_none(&row[7]),
    })
}

pub(super) fn parse_uuid(value: &str) -> StorageResult<Uuid> {
    Uuid::parse_str(value).source_raw_err(StorageReason::DecodeFailed, "parse uuid")
}

pub(super) fn parse_optional_uuid(value: &str) -> StorageResult<Option<Uuid>> {
    if value.is_empty() {
        Ok(None)
    } else {
        parse_uuid(value).map(Some)
    }
}

pub(super) fn parse_datetime(value: &str) -> StorageResult<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .map(|value| value.with_timezone(&Utc))
        .source_raw_err(StorageReason::DecodeFailed, "parse rfc3339 datetime")
}

pub(super) fn parse_optional_i64(value: &str) -> StorageResult<Option<i64>> {
    if value.is_empty() {
        Ok(None)
    } else {
        value
            .parse::<i64>()
            .map(Some)
            .map_err(|err| operation_failed(err.to_string()))
    }
}

pub(super) fn parse_optional_f64(value: &str) -> StorageResult<Option<f64>> {
    if value.is_empty() {
        Ok(None)
    } else {
        value
            .parse::<f64>()
            .map(Some)
            .map_err(|err| operation_failed(err.to_string()))
    }
}

pub(super) fn empty_to_none(value: &str) -> Option<String> {
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

pub(super) fn parse_network_domain_kind(
    value: &str,
) -> StorageResult<atlas_domain::NetworkDomainKind> {
    match value {
        "Lan" => Ok(atlas_domain::NetworkDomainKind::Lan),
        "Wan" => Ok(atlas_domain::NetworkDomainKind::Wan),
        "Vpc" => Ok(atlas_domain::NetworkDomainKind::Vpc),
        "Vnet" => Ok(atlas_domain::NetworkDomainKind::Vnet),
        "Vlan" => Ok(atlas_domain::NetworkDomainKind::Vlan),
        "Overlay" => Ok(atlas_domain::NetworkDomainKind::Overlay),
        "Unknown" => Ok(atlas_domain::NetworkDomainKind::Unknown),
        other => Err(decode_failed(format!(
            "unsupported network domain kind: {other}"
        ))),
    }
}

pub(super) fn parse_address_family(value: &str) -> StorageResult<atlas_domain::AddressFamily> {
    match value {
        "Ipv4" => Ok(atlas_domain::AddressFamily::Ipv4),
        "Ipv6" => Ok(atlas_domain::AddressFamily::Ipv6),
        other => Err(decode_failed(format!(
            "unsupported address family: {other}"
        ))),
    }
}

pub(super) fn parse_subject_type(value: &str) -> StorageResult<atlas_domain::SubjectType> {
    match value {
        "User" => Ok(atlas_domain::SubjectType::User),
        "Team" => Ok(atlas_domain::SubjectType::Team),
        "Rotation" => Ok(atlas_domain::SubjectType::Rotation),
        "ServiceAccount" => Ok(atlas_domain::SubjectType::ServiceAccount),
        other => Err(decode_failed(format!("unsupported subject type: {other}"))),
    }
}

pub(super) fn parse_service_type(value: &str) -> StorageResult<atlas_domain::ServiceType> {
    match value {
        "Application" => Ok(atlas_domain::ServiceType::Application),
        "Data" => Ok(atlas_domain::ServiceType::Data),
        "Platform" => Ok(atlas_domain::ServiceType::Platform),
        "Shared" => Ok(atlas_domain::ServiceType::Shared),
        other => Err(operation_failed(format!(
            "unsupported service type: {other}"
        ))),
    }
}

pub(super) fn parse_service_boundary(value: &str) -> StorageResult<atlas_domain::ServiceBoundary> {
    match value {
        "Internal" => Ok(atlas_domain::ServiceBoundary::Internal),
        "External" => Ok(atlas_domain::ServiceBoundary::External),
        "Partner" => Ok(atlas_domain::ServiceBoundary::Partner),
        "Saas" => Ok(atlas_domain::ServiceBoundary::Saas),
        other => Err(operation_failed(format!(
            "unsupported service boundary: {other}"
        ))),
    }
}

pub(super) fn parse_agent_health(value: &str) -> StorageResult<atlas_domain::AgentHealth> {
    match value {
        "Healthy" => Ok(atlas_domain::AgentHealth::Healthy),
        "Degraded" => Ok(atlas_domain::AgentHealth::Degraded),
        "Protect" => Ok(atlas_domain::AgentHealth::Protect),
        "Unavailable" => Ok(atlas_domain::AgentHealth::Unavailable),
        other => Err(operation_failed(format!(
            "unsupported agent health: {other}"
        ))),
    }
}

pub(super) fn parse_runtime_object_type(value: &str) -> StorageResult<RuntimeObjectType> {
    match value {
        "Process" => Ok(RuntimeObjectType::Process),
        "Container" => Ok(RuntimeObjectType::Container),
        "Pod" => Ok(RuntimeObjectType::Pod),
        other => Err(operation_failed(format!(
            "unsupported runtime object type: {other}"
        ))),
    }
}

pub(super) fn parse_binding_scope(value: &str) -> StorageResult<atlas_domain::BindingScope> {
    match value {
        "Declared" => Ok(atlas_domain::BindingScope::Declared),
        "Observed" => Ok(atlas_domain::BindingScope::Observed),
        "Inferred" => Ok(atlas_domain::BindingScope::Inferred),
        other => Err(operation_failed(format!(
            "unsupported binding scope: {other}"
        ))),
    }
}

pub(super) fn parse_confidence(value: &str) -> StorageResult<atlas_domain::Confidence> {
    match value {
        "Low" => Ok(atlas_domain::Confidence::Low),
        "Medium" => Ok(atlas_domain::Confidence::Medium),
        "High" => Ok(atlas_domain::Confidence::High),
        other => Err(operation_failed(format!("unsupported confidence: {other}"))),
    }
}

pub(super) fn parse_object_kind(value: &str) -> StorageResult<ObjectKind> {
    match value {
        "Host" => Ok(ObjectKind::Host),
        "NetworkSegment" => Ok(ObjectKind::NetworkSegment),
        "Subject" => Ok(ObjectKind::Subject),
        other => Err(decode_failed(format!("unsupported object kind: {other}"))),
    }
}

pub(super) fn parse_responsibility_role(
    value: &str,
) -> StorageResult<atlas_domain::ResponsibilityRole> {
    match value {
        "Owner" => Ok(atlas_domain::ResponsibilityRole::Owner),
        "Maintainer" => Ok(atlas_domain::ResponsibilityRole::Maintainer),
        "Oncall" => Ok(atlas_domain::ResponsibilityRole::Oncall),
        "Security" => Ok(atlas_domain::ResponsibilityRole::Security),
        other => Err(decode_failed(format!(
            "unsupported responsibility role: {other}"
        ))),
    }
}

pub(super) fn row_to_strings(row: tokio_postgres::Row) -> StorageResult<Vec<String>> {
    row.columns()
        .iter()
        .enumerate()
        .map(|(index, column)| {
            let type_name = column.type_().name();
            let value = match type_name {
                "uuid" => row
                    .try_get::<usize, Option<Uuid>>(index)
                    .map(|value| value.map(|item| item.to_string()).unwrap_or_default()),
                "text" | "varchar" => row
                    .try_get::<usize, Option<String>>(index)
                    .map(|value| value.unwrap_or_default()),
                "timestamptz" => row
                    .try_get::<usize, Option<DateTime<Utc>>>(index)
                    .map(|value| value.map(|item| item.to_rfc3339()).unwrap_or_default()),
                "bool" => row
                    .try_get::<usize, Option<bool>>(index)
                    .map(|value| value.map(|item| item.to_string()).unwrap_or_default()),
                "int4" => row
                    .try_get::<usize, Option<i32>>(index)
                    .map(|value| value.map(|item| item.to_string()).unwrap_or_default()),
                "int8" => row
                    .try_get::<usize, Option<i64>>(index)
                    .map(|value| value.map(|item| item.to_string()).unwrap_or_default()),
                // `jsonb` 列（主机云属性 / 网络标签 / 软件监听地址）要转回紧凑 JSON，
                // 下游统一用 `parse_optional_json` 解成结构体。
                "json" | "jsonb" => row
                    .try_get::<usize, Option<serde_json::Value>>(index)
                    .map(|value| value.map(|item| item.to_string()).unwrap_or_default()),
                "float8" => row
                    .try_get::<usize, Option<f64>>(index)
                    .map(|value| value.map(|item| item.to_string()).unwrap_or_default()),
                // `text[]` 列（安全访问成员的 `address_classes`）转回 Postgres 的
                // `{a,b}` 文本形式，下游用 `parse_text_array` 解；直接 `try_get::<String>`
                // 会报 `unsupported postgres column type: _text`。
                "_text" => row
                    .try_get::<usize, Option<Vec<String>>>(index)
                    .map(|value| {
                        value
                            .map(|items| format!("{{{}}}", items.join(",")))
                            .unwrap_or_default()
                    }),
                other => {
                    return Err(operation_failed(format!(
                        "unsupported postgres column type: {other}"
                    )));
                }
            }
            .map_err(|err| operation_failed(err.to_string()))?;
            Ok(value)
        })
        .collect()
}

/// 端点台账行（`LIST_ENDPOINTS`）：端点本身 + 服务 / 主机 / 是否在容器里。
pub(super) fn decode_endpoint_entry(row: &[String]) -> StorageResult<atlas_domain::EndpointEntry> {
    Ok(atlas_domain::EndpointEntry {
        // 前 11 列与 `LIST_INSTANCE_ENDPOINTS` 同形，直接复用同一套解码。
        endpoint: decode_instance_endpoint(row)?,
        service_id: parse_uuid(&row[11])?,
        service_name: row[12].clone(),
        host_id: parse_optional_uuid(&row[13])?,
        // EXISTS 回来的是 bool 列（`row_to_strings` 转成 `"true"`），空串按 false 处理。
        in_container: row[14].eq_ignore_ascii_case("true"),
    })
}

// ── 软件指纹与实例（0006） ──────────────────────────────────

pub(super) fn decode_software_artifact(
    row: &[String],
) -> StorageResult<atlas_domain::SoftwareArtifact> {
    Ok(atlas_domain::SoftwareArtifact {
        artifact_id: row[0].clone(),
        version_id: empty_to_none(&row[1]),
        artifact_kind: parse_software_enum::<atlas_domain::ArtifactKind>(&row[2])?,
        sha256: row[3].clone(),
        size_bytes: parse_optional_i64(&row[4])?,
        build_id: empty_to_none(&row[5]),
        package_manager: empty_to_none(&row[6]),
        package_name: empty_to_none(&row[7]),
        purl: empty_to_none(&row[8]),
        interpreter_artifact_id: empty_to_none(&row[9]),
        coordinate: parse_optional_json(&row[10])?,
        first_seen_at: parse_optional_datetime(&row[11])?,
        last_seen_at: parse_optional_datetime(&row[12])?,
    })
}

pub(super) fn decode_software_instance(
    row: &[String],
) -> StorageResult<atlas_domain::SoftwareInstance> {
    Ok(atlas_domain::SoftwareInstance {
        instance_id: parse_uuid(&row[0])?,
        tenant_id: TenantId(parse_uuid(&row[1])?),
        host_id: parse_uuid(&row[2])?,
        anchor_kind: parse_software_enum::<atlas_domain::AnchorKind>(&row[3])?,
        anchor_value: row[4].clone(),
        current_artifact_id: empty_to_none(&row[5]),
        identity_missing_reason: empty_to_none(&row[6]),
        claimed_package_name: empty_to_none(&row[7]),
        claimed_product_id: empty_to_none(&row[8]),
        claimed_version: empty_to_none(&row[9]),
        claimed_source: parse_optional_software_enum::<atlas_domain::ClaimedSource>(&row[10])?,
        role: parse_software_enum_list::<atlas_domain::SoftwareRole>(&row[11])?,
        reason: parse_software_enum_list::<atlas_domain::SoftwareReason>(&row[12])?,
        status: parse_software_enum::<atlas_domain::FingerprintStatus>(&row[13])?,
        first_seen_at: parse_datetime(&row[14])?,
        last_seen_at: parse_datetime(&row[15])?,
        stale_at: parse_optional_datetime(&row[16])?,
        listeners: parse_optional_json::<Vec<atlas_domain::SoftwareListener>>(&row[17])?
            .unwrap_or_default(),
    })
}

pub(super) fn decode_software_fingerprint(
    row: &[String],
) -> StorageResult<atlas_domain::SoftwareFingerprint> {
    Ok(atlas_domain::SoftwareFingerprint {
        tenant_id: TenantId(parse_uuid(&row[0])?),
        host_id: parse_uuid(&row[1])?,
        artifact_id: row[2].clone(),
        size_bytes: parse_optional_i64(&row[3])?.unwrap_or(0),
        build_id: empty_to_none(&row[4]),
        first_seen_at: parse_datetime(&row[5])?,
        last_seen_at: parse_datetime(&row[6])?,
    })
}

pub(super) fn decode_software_observation(
    row: &[String],
) -> StorageResult<atlas_domain::SoftwareInstanceObservation> {
    Ok(atlas_domain::SoftwareInstanceObservation {
        instance_id: parse_uuid(&row[0])?,
        artifact_id: row[1].clone(),
        observed_at: parse_datetime(&row[2])?,
        version_running: empty_to_none(&row[3]),
        version_installed: empty_to_none(&row[4]),
    })
}

pub(super) fn decode_software_artifact_path(
    row: &[String],
) -> StorageResult<atlas_domain::SoftwareArtifactPath> {
    Ok(atlas_domain::SoftwareArtifactPath {
        instance_id: parse_uuid(&row[0])?,
        path: row[1].clone(),
        role: row[2].clone(),
        size_bytes: parse_optional_i64(&row[3])?.unwrap_or(0),
        mtime: parse_datetime(&row[4])?,
        inode: parse_optional_i64(&row[5])?.unwrap_or(0),
    })
}

pub(super) fn decode_library_instance(
    row: &[String],
) -> StorageResult<atlas_domain::LibraryInstance> {
    Ok(atlas_domain::LibraryInstance {
        library_id: parse_uuid(&row[0])?,
        tenant_id: TenantId(parse_uuid(&row[1])?),
        host_id: parse_uuid(&row[2])?,
        name: row[3].clone(),
        path: row[4].clone(),
        real_path: row[5].clone(),
        category: row[6].clone(),
        arch: empty_to_none(&row[7]),
        size_bytes: parse_optional_i64(&row[8])?,
        package_name: empty_to_none(&row[9]),
        version: empty_to_none(&row[10]),
        version_source: row[11].clone(),
        loaded: parse_software_enum::<atlas_domain::LibraryLoadState>(&row[12])?,
        loaded_process_count: parse_optional_i64(&row[13])?,
        loaded_by: parse_optional_json::<Vec<String>>(&row[14])?.unwrap_or_default(),
        first_seen_at: parse_datetime(&row[15])?,
        last_seen_at: parse_datetime(&row[16])?,
        stale_at: parse_optional_datetime(&row[17])?,
    })
}

pub(super) fn decode_library_scan(
    row: &[String],
) -> StorageResult<atlas_domain::LibraryScanSummary> {
    Ok(atlas_domain::LibraryScanSummary {
        host_id: parse_uuid(&row[0])?,
        tenant_id: TenantId(parse_uuid(&row[1])?),
        count: parse_optional_i64(&row[2])?.unwrap_or(0),
        digest: empty_to_none(&row[3]),
        truncated: parse_bool(&row[4]),
        listing_cap: parse_optional_i64(&row[5])?,
        ldconfig_status: row[6].clone(),
        proc_maps_status: row[7].clone(),
        package_index_status: row[8].clone(),
        observed_at: parse_datetime(&row[9])?,
        updated_at: parse_datetime(&row[10])?,
    })
}

pub(super) fn parse_optional_datetime(value: &str) -> StorageResult<Option<DateTime<Utc>>> {
    match empty_to_none(value) {
        Some(value) => parse_datetime(&value).map(Some),
        None => Ok(None),
    }
}

/// 闭集的库内形态是 snake_case（`systemd_unit` / `claimed_mismatch`），
/// 而不是 `Debug` 的 `SystemdUnit` —— 前者是契约文档写的形状，后者是实现细节。
pub(super) fn parse_software_enum<T>(value: &str) -> StorageResult<T>
where
    T: std::str::FromStr<Err = ()>,
{
    value
        .parse::<T>()
        .map_err(|_| crate::decode_failed(format!("unsupported enum value: {value}")))
}

pub(super) fn parse_optional_software_enum<T>(value: &str) -> StorageResult<Option<T>>
where
    T: std::str::FromStr<Err = ()>,
{
    match empty_to_none(value) {
        Some(value) => parse_software_enum::<T>(&value).map(Some),
        None => Ok(None),
    }
}

/// JSON 数组 → 闭集列表。空串与 `[]` 都当空列表。
pub(super) fn parse_software_enum_list<T>(value: &str) -> StorageResult<Vec<T>>
where
    T: std::str::FromStr<Err = ()>,
{
    let raw: Vec<String> = parse_optional_json(value)?.unwrap_or_default();
    raw.iter()
        .map(|item| parse_software_enum::<T>(item))
        .collect()
}

pub(super) fn decode_host_agent_identity(row: &[String]) -> StorageResult<HostAgentIdentity> {
    Ok(HostAgentIdentity {
        tenant_id: TenantId(parse_uuid(&row[0])?),
        host_id: parse_uuid(&row[1])?,
        agent_id: row[2].clone(),
        first_seen_at: parse_datetime(&row[3])?,
        last_seen_at: parse_datetime(&row[4])?,
    })
}

pub(super) fn decode_business_unit(row: &[String]) -> StorageResult<BusinessUnit> {
    Ok(BusinessUnit {
        business_unit_id: parse_uuid(&row[0])?,
        tenant_id: TenantId(parse_uuid(&row[1])?),
        source_system: empty_to_none(&row[2]),
        external_id: empty_to_none(&row[3]),
        origin: parse_business_unit_origin(&row[4])?,
        parent_id: parse_optional_uuid(&row[5])?,
        name: row[6].clone(),
        state: parse_business_unit_state(&row[7])?,
        created_at: parse_datetime(&row[8])?,
        updated_at: parse_datetime(&row[9])?,
    })
}

pub(super) fn decode_business_membership(row: &[String]) -> StorageResult<BusinessMembership> {
    Ok(BusinessMembership {
        membership_id: parse_uuid(&row[0])?,
        tenant_id: TenantId(parse_uuid(&row[1])?),
        business_unit_id: parse_uuid(&row[2])?,
        target_kind: parse_business_target_kind(&row[3])?,
        target_id: parse_uuid(&row[4])?,
        source: parse_membership_source(&row[5])?,
        source_system: empty_to_none(&row[6]),
        confidence: parse_confidence(&row[7])?,
        is_primary: parse_bool(&row[8]),
        allocation_weight: parse_optional_f64(&row[9])?,
        derived_from_kind: empty_to_none(&row[10])
            .map(|value| parse_business_derivation_kind(&value))
            .transpose()?,
        derived_from_id: parse_optional_uuid(&row[11])?,
        rule: empty_to_none(&row[12]),
        validity: atlas_domain::ValidityWindow {
            valid_from: parse_datetime(&row[13])?,
            valid_to: empty_to_none(&row[14])
                .map(|value| parse_datetime(&value))
                .transpose()?,
        },
        created_at: parse_datetime(&row[15])?,
        updated_at: parse_datetime(&row[16])?,
    })
}

pub(super) fn decode_secure_access_unit(row: &[String]) -> StorageResult<SecureAccessUnit> {
    Ok(SecureAccessUnit {
        unit_id: parse_uuid(&row[0])?,
        tenant_id: TenantId(parse_uuid(&row[1])?),
        name: row[2].clone(),
        purpose: empty_to_none(&row[3]),
        source_system: empty_to_none(&row[4]),
        code: empty_to_none(&row[5]),
        origin: parse_secure_access_unit_origin(&row[6])?,
        source_business_unit_id: parse_optional_uuid(&row[7])?,
        system_id: parse_optional_uuid(&row[8])?,
        eval_mode: parse_secure_access_eval_mode(&row[9])?,
        state: parse_secure_access_unit_state(&row[10])?,
        pinned_snapshot: parse_optional_json(&row[11])?,
        pinned_at: empty_to_none(&row[12])
            .map(|value| parse_datetime(&value))
            .transpose()?,
        created_at: parse_datetime(&row[13])?,
        updated_at: parse_datetime(&row[14])?,
    })
}

pub(super) fn decode_secure_access_system(row: &[String]) -> StorageResult<SecureAccessSystem> {
    Ok(SecureAccessSystem {
        system_id: parse_uuid(&row[0])?,
        tenant_id: TenantId(parse_uuid(&row[1])?),
        name: row[2].clone(),
        state: parse_secure_access_system_state(&row[3])?,
        created_at: parse_datetime(&row[4])?,
        updated_at: parse_datetime(&row[5])?,
    })
}

pub(super) fn decode_secure_access_member(row: &[String]) -> StorageResult<SecureAccessMember> {
    Ok(SecureAccessMember {
        member_id: parse_uuid(&row[0])?,
        tenant_id: TenantId(parse_uuid(&row[1])?),
        unit_id: parse_uuid(&row[2])?,
        target_kind: parse_secure_access_target_kind(&row[3])?,
        host_id: parse_optional_uuid(&row[4])?,
        addr: empty_to_none(&row[5]),
        address_family: empty_to_none(&row[6])
            .map(|value| parse_secure_access_address_family(&value))
            .transpose()?,
        address_classes: parse_text_array(&row[7])
            .iter()
            .map(|value| parse_secure_access_address_class(value))
            .collect::<StorageResult<Vec<_>>>()?,
        iface_name: empty_to_none(&row[8]),
        segment_id: parse_optional_uuid(&row[9])?,
        source: parse_secure_access_member_source(&row[10])?,
        source_business_unit_id: parse_optional_uuid(&row[11])?,
        state: parse_secure_access_member_state(&row[12])?,
        validity: atlas_domain::ValidityWindow {
            valid_from: parse_datetime(&row[13])?,
            valid_to: empty_to_none(&row[14])
                .map(|value| parse_datetime(&value))
                .transpose()?,
        },
        created_at: parse_datetime(&row[15])?,
        updated_at: parse_datetime(&row[16])?,
    })
}

/// 解析 Postgres `text[]` 的文本形式（`{a,b}` / `{}` / NULL）。
fn parse_text_array(value: &str) -> Vec<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed == "{}" || trimmed.eq_ignore_ascii_case("null") {
        return Vec::new();
    }
    let inner = trimmed
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
        .unwrap_or(trimmed);
    inner
        .split(',')
        .map(|item| item.trim().trim_matches('"').to_string())
        .filter(|item| !item.is_empty())
        .collect()
}

fn parse_secure_access_unit_origin(
    value: &str,
) -> StorageResult<atlas_domain::SecureAccessUnitOrigin> {
    value
        .parse()
        .map_err(|_| decode_failed(format!("unsupported secure access unit origin: {value}")))
}

fn parse_secure_access_eval_mode(value: &str) -> StorageResult<atlas_domain::SecureAccessEvalMode> {
    value
        .parse()
        .map_err(|_| decode_failed(format!("unsupported secure access eval mode: {value}")))
}

fn parse_secure_access_unit_state(
    value: &str,
) -> StorageResult<atlas_domain::SecureAccessUnitState> {
    value
        .parse()
        .map_err(|_| decode_failed(format!("unsupported secure access unit state: {value}")))
}

fn parse_secure_access_system_state(
    value: &str,
) -> StorageResult<atlas_domain::SecureAccessSystemState> {
    value
        .parse()
        .map_err(|_| decode_failed(format!("unsupported secure access system state: {value}")))
}

fn parse_secure_access_target_kind(
    value: &str,
) -> StorageResult<atlas_domain::SecureAccessTargetKind> {
    value
        .parse()
        .map_err(|_| decode_failed(format!("unsupported secure access target kind: {value}")))
}

fn parse_secure_access_address_class(
    value: &str,
) -> StorageResult<atlas_domain::SecureAccessAddressClass> {
    value
        .parse()
        .map_err(|_| decode_failed(format!("unsupported secure access address class: {value}")))
}

fn parse_secure_access_address_family(
    value: &str,
) -> StorageResult<atlas_domain::SecureAccessAddressFamily> {
    value
        .parse()
        .map_err(|_| decode_failed(format!("unsupported secure access address family: {value}")))
}

fn parse_secure_access_member_source(
    value: &str,
) -> StorageResult<atlas_domain::SecureAccessMemberSource> {
    value
        .parse()
        .map_err(|_| decode_failed(format!("unsupported secure access member source: {value}")))
}

fn parse_secure_access_member_state(
    value: &str,
) -> StorageResult<atlas_domain::SecureAccessMemberState> {
    value
        .parse()
        .map_err(|_| decode_failed(format!("unsupported secure access member state: {value}")))
}

fn parse_bool(value: &str) -> bool {
    // `row_to_strings` 对 bool 列输出 "true"；direct executor 可能给 "t"。
    value.eq_ignore_ascii_case("true") || value.eq_ignore_ascii_case("t")
}

fn parse_business_target_kind(value: &str) -> StorageResult<BusinessTargetKind> {
    value
        .parse()
        .map_err(|_| decode_failed(format!("unsupported business target kind: {value}")))
}

fn parse_membership_source(value: &str) -> StorageResult<atlas_domain::MembershipSource> {
    value
        .parse()
        .map_err(|_| decode_failed(format!("unsupported membership source: {value}")))
}

fn parse_business_unit_origin(value: &str) -> StorageResult<atlas_domain::BusinessUnitOrigin> {
    value
        .parse()
        .map_err(|_| decode_failed(format!("unsupported business unit origin: {value}")))
}

fn parse_business_unit_state(value: &str) -> StorageResult<atlas_domain::BusinessUnitState> {
    value
        .parse()
        .map_err(|_| decode_failed(format!("unsupported business unit state: {value}")))
}

fn parse_business_derivation_kind(
    value: &str,
) -> StorageResult<atlas_domain::BusinessDerivationKind> {
    value
        .parse()
        .map_err(|_| decode_failed(format!("unsupported business derivation kind: {value}")))
}

pub(super) fn parse_optional_json<T>(value: &str) -> StorageResult<Option<T>>
where
    T: serde::de::DeserializeOwned,
{
    match empty_to_none(value) {
        Some(value) => serde_json::from_str::<T>(&value)
            .map(Some)
            .map_err(|err| crate::decode_failed(format!("parse json column: {err}"))),
        None => Ok(None),
    }
}
