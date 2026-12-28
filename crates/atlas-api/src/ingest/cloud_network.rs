use std::collections::BTreeMap;

use atlas_domain::{
    CloudNetworkAttachmentCandidate, CloudNetworkCandidate, IngestEnvelope, LoadBalancerCandidate,
    NatGatewayCandidate, NatGatewayPublicIp, NetworkAclCandidate, NetworkInterfaceCandidate,
    NetworkInterfacePrivateIp, PublicAddressCandidate, PublicAddressKind, ResourceType,
    RuleCollectionState, RulesState, SecurityGroupCandidate, VpcPeeringCandidate,
};
use chrono::{DateTime, Utc};
use serde_json::Value;

use super::extracted::*;
use super::json_fields::*;
use super::{optional_cloud_tags, optional_i64};
use crate::error::{ApiResult, invalid_field_type, invalid_field_value};

fn parse_rule_state(value: &str) -> RuleCollectionState {
    match value.trim() {
        "not_applicable" => RuleCollectionState::NotApplicable,
        "not_collected" => RuleCollectionState::NotCollected,
        "collected_empty" => RuleCollectionState::CollectedEmpty,
        "collected" => RuleCollectionState::Collected,
        "partial" => RuleCollectionState::Partial,
        "failed" => RuleCollectionState::Failed,
        "permission_denied" => RuleCollectionState::PermissionDenied,
        _ => RuleCollectionState::Unknown,
    }
}

fn parse_rules_state(row: &serde_json::Map<String, Value>, default: RulesState) -> RulesState {
    let Some(object) = row.get("rules_state").and_then(Value::as_object) else {
        return default;
    };
    let state = parse_rule_state(
        object
            .get("state")
            .and_then(Value::as_str)
            .unwrap_or("unknown"),
    );
    let mut parts = BTreeMap::new();
    if let Some(parts_object) = object.get("parts").and_then(Value::as_object) {
        for (key, value) in parts_object {
            parts.insert(
                key.clone(),
                parse_rule_state(value.as_str().unwrap_or("unknown")),
            );
        }
    }
    RulesState { state, parts }
}

fn optional_datetime(
    row: &serde_json::Map<String, Value>,
    field: &'static str,
) -> ApiResult<Option<DateTime<Utc>>> {
    Ok(optional_timestamp(row, field)?.map(|value| value.0))
}

fn optional_bool_field(
    row: &serde_json::Map<String, Value>,
    field: &'static str,
) -> ApiResult<Option<bool>> {
    match row.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(Value::String(value)) if value == "true" => Ok(Some(true)),
        Some(Value::String(value)) if value == "false" => Ok(Some(false)),
        Some(_) => Err(invalid_field_type(field)),
    }
}

fn parse_private_ips(
    row: &serde_json::Map<String, Value>,
) -> ApiResult<Option<Vec<NetworkInterfacePrivateIp>>> {
    let Some(value) = row.get("private_ips") else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let items = value.as_array().ok_or(invalid_field_type("private_ips"))?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let item = item
            .as_object()
            .ok_or(invalid_field_type("private_ips[]"))?;
        let address = optional_string(item, "address")?
            .or_else(|| optional_string_lossy(item, "private_ip_address"))
            .unwrap_or_default();
        if address.is_empty() {
            continue;
        }
        out.push(NetworkInterfacePrivateIp {
            address,
            is_primary: optional_bool_field(item, "is_primary")?,
            public_ip_address: optional_string(item, "public_ip_address")?,
            public_address_external_ref: optional_string(item, "public_address_external_ref")?
                .or(optional_string(item, "address_id")?),
        });
    }
    Ok(Some(out))
}

fn string_vec(row: &serde_json::Map<String, Value>, field: &'static str) -> Vec<String> {
    row.get(field)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn optional_string_vec(
    row: &serde_json::Map<String, Value>,
    field: &'static str,
) -> ApiResult<Option<Vec<String>>> {
    match row.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(items)) => Ok(Some(
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .collect(),
        )),
        Some(_) => Err(invalid_field_type(field)),
    }
}

pub fn extract_network_interface_candidates(
    envelope: &IngestEnvelope,
) -> ApiResult<ExtractedNetworkInterfaces> {
    let payload = object_payload(envelope)?;
    let Some(rows) = optional_array(payload, "network_interfaces")? else {
        return Ok(ExtractedNetworkInterfaces::default());
    };
    let mut candidates = Vec::with_capacity(rows.len());
    for row in rows {
        let row = row
            .as_object()
            .ok_or(invalid_field_type("network_interfaces[]"))?;
        let external_ref = required_string_any(row, &["external_ref", "src_resource_id"])?;
        candidates.push(NetworkInterfaceCandidate {
            tenant_id: envelope.tenant_id,
            environment_id: envelope.environment_id,
            source_kind: envelope.source_kind,
            external_ref: Some(external_ref),
            name: optional_string(row, "name")?.or(optional_string(row, "resource_name")?),
            cloud_account: optional_string(row, "cloud_account")?,
            vpc_external_ref: optional_string(row, "vpc_external_ref")?,
            subnet_external_ref: optional_string(row, "subnet_external_ref")?,
            attached_instance_external_ref: optional_string(row, "attached_instance_external_ref")?,
            mac_address: optional_string(row, "mac_address")?,
            is_primary: optional_bool_field(row, "is_primary")?,
            status: optional_string(row, "status")?,
            network_state: optional_string(row, "network_state")?,
            region: optional_string(row, "region")?,
            region_name: optional_string(row, "region_name")?,
            zone: optional_string(row, "zone")?,
            attachment_business: optional_string(row, "attachment_business")?,
            device_index: optional_i64(row, "device_index")?,
            attached_at: optional_datetime(row, "attached_at")?,
            description: optional_string(row, "description")?,
            created_time: optional_datetime(row, "created_time")?,
            tags: optional_cloud_tags(row, "tags")?,
            private_ips: parse_private_ips(row)?,
            ipv6_addresses: optional_string_vec(row, "ipv6_addresses")?,
            security_group_external_refs: optional_string_vec(row, "security_group_external_refs")?
                .or(optional_string_vec(row, "security_group_ids")?),
            rules_state: parse_rules_state(row, RulesState::not_applicable()),
        });
    }
    Ok(ExtractedNetworkInterfaces {
        candidates,
        reported: true,
    })
}

pub fn extract_vpc_peering_candidates(
    envelope: &IngestEnvelope,
) -> ApiResult<ExtractedVpcPeerings> {
    let payload = object_payload(envelope)?;
    let Some(rows) = optional_array(payload, "vpc_peerings")? else {
        return Ok(ExtractedVpcPeerings::default());
    };
    let mut candidates = Vec::with_capacity(rows.len());
    for row in rows {
        let row = row
            .as_object()
            .ok_or(invalid_field_type("vpc_peerings[]"))?;
        let external_ref = required_string_any(row, &["external_ref", "src_resource_id"])?;
        candidates.push(VpcPeeringCandidate {
            tenant_id: envelope.tenant_id,
            environment_id: envelope.environment_id,
            source_kind: envelope.source_kind,
            external_ref: Some(external_ref),
            name: optional_string(row, "name")?.or(optional_string(row, "resource_name")?),
            cloud_account: optional_string(row, "cloud_account")?,
            vpc_external_ref: optional_string(row, "vpc_external_ref")?,
            vpc_account_external_id: optional_string(row, "vpc_account_external_id")?,
            vpc_region: optional_string(row, "vpc_region")?,
            peer_vpc_external_ref: optional_string(row, "peer_vpc_external_ref")?,
            peer_account_external_id: optional_string(row, "peer_account_external_id")?,
            peer_region: optional_string(row, "peer_region")?,
            status: optional_string(row, "status")?,
            bandwidth_mbps: optional_i64(row, "bandwidth_mbps")?,
            charge_type: optional_string(row, "charge_type")?,
            qos_level: optional_string(row, "qos_level")?,
            description: optional_string(row, "description")?,
            created_time: optional_datetime(row, "created_time")?,
            tags: optional_cloud_tags(row, "tags")?,
            rules_state: parse_rules_state(row, RulesState::not_applicable()),
        });
    }
    Ok(ExtractedVpcPeerings {
        candidates,
        reported: true,
    })
}

pub fn extract_cloud_network_candidates(
    envelope: &IngestEnvelope,
) -> ApiResult<ExtractedCloudNetworks> {
    let payload = object_payload(envelope)?;
    let Some(rows) = optional_array(payload, "cloud_networks")? else {
        return Ok(ExtractedCloudNetworks::default());
    };
    let mut candidates = Vec::with_capacity(rows.len());
    for row in rows {
        let row = row
            .as_object()
            .ok_or(invalid_field_type("cloud_networks[]"))?;
        let external_ref = required_string_any(row, &["external_ref", "src_resource_id"])?;
        candidates.push(CloudNetworkCandidate {
            tenant_id: envelope.tenant_id,
            environment_id: envelope.environment_id,
            source_kind: envelope.source_kind,
            external_ref: Some(external_ref),
            name: optional_string(row, "name")?.or(optional_string(row, "resource_name")?),
            cloud_account: optional_string(row, "cloud_account")?,
            owner_account_external_id: optional_string(row, "owner_account_external_id")?
                .or(optional_string(row, "account_id")?),
            status: optional_string(row, "status")?,
            bandwidth_mode: optional_string(row, "bandwidth_mode")?,
            route_mode: optional_string(row, "route_mode")?,
            instance_count: optional_i64(row, "instance_count")?,
            qos_level: optional_string(row, "qos_level")?,
            charge_type: optional_string(row, "charge_type")?,
            metering_type: optional_string(row, "metering_type")?,
            bandwidth_limit_type: optional_string(row, "bandwidth_limit_type")?,
            route_table_count: optional_i64(row, "route_table_count")?,
            description: optional_string(row, "description")?,
            created_time: optional_datetime(row, "created_time")?,
            tags: optional_cloud_tags(row, "tags")?,
            rules_state: parse_rules_state(
                row,
                RulesState::not_collected_with_parts(&["route_tables", "routes"]),
            ),
        });
    }
    Ok(ExtractedCloudNetworks {
        candidates,
        reported: true,
    })
}

pub fn extract_cloud_network_attachment_candidates(
    envelope: &IngestEnvelope,
) -> ApiResult<ExtractedCloudNetworkAttachments> {
    let payload = object_payload(envelope)?;
    let Some(rows) = optional_array(payload, "cloud_network_attachments")? else {
        return Ok(ExtractedCloudNetworkAttachments::default());
    };
    let mut candidates = Vec::with_capacity(rows.len());
    for row in rows {
        let row = row
            .as_object()
            .ok_or(invalid_field_type("cloud_network_attachments[]"))?;
        let cloud_network_external_ref =
            required_string_any(row, &["cloud_network_external_ref", "cloud_network_id"])?;
        let external_ref = optional_string(row, "external_ref")?;
        let instance_external_ref = required_string(row, "instance_external_ref")?;
        candidates.push(CloudNetworkAttachmentCandidate {
            tenant_id: envelope.tenant_id,
            environment_id: envelope.environment_id,
            source_kind: envelope.source_kind,
            cloud_network_external_ref: Some(cloud_network_external_ref),
            external_ref,
            instance_type: optional_string(row, "instance_type")?
                .unwrap_or_else(|| "unknown".to_string()),
            reported_instance_type: optional_string(row, "reported_instance_type")?,
            instance_external_ref,
            instance_name: optional_string(row, "instance_name")?,
            instance_region: optional_string(row, "instance_region")?,
            instance_account_external_id: optional_string(row, "instance_account_external_id")?,
            status: optional_string(row, "status")?,
            attached_at: optional_datetime(row, "attached_at")?,
            route_table_external_ref: optional_string(row, "route_table_external_ref")?,
            cidrs: optional_string_vec(row, "cidrs")?,
            owner_account_external_id: optional_string(row, "owner_account_external_id")?,
            cloud_account: optional_string(row, "cloud_account")?,
        });
    }
    Ok(ExtractedCloudNetworkAttachments {
        candidates,
        reported: true,
    })
}

pub fn extract_security_group_candidates(
    envelope: &IngestEnvelope,
) -> ApiResult<ExtractedSecurityGroups> {
    let payload = object_payload(envelope)?;
    let Some(rows) = optional_array(payload, "security_groups")? else {
        return Ok(ExtractedSecurityGroups::default());
    };
    let mut candidates = Vec::with_capacity(rows.len());
    for row in rows {
        let row = row
            .as_object()
            .ok_or(invalid_field_type("security_groups[]"))?;
        let external_ref = required_string_any(row, &["external_ref", "src_resource_id"])?;
        candidates.push(SecurityGroupCandidate {
            tenant_id: envelope.tenant_id,
            environment_id: envelope.environment_id,
            source_kind: envelope.source_kind,
            external_ref: Some(external_ref),
            name: optional_string(row, "name")?.or(optional_string(row, "resource_name")?),
            cloud_account: optional_string(row, "cloud_account")?,
            description: optional_string(row, "description")?,
            region: optional_string(row, "region")?,
            region_name: optional_string(row, "region_name")?,
            resource_group_external_ref: optional_string(row, "resource_group_external_ref")?,
            created_time: optional_datetime(row, "created_time")?,
            tags: optional_cloud_tags(row, "tags")?,
            rules_state: parse_rules_state(
                row,
                RulesState::not_collected_with_parts(&["ingress", "egress"]),
            ),
        });
    }
    Ok(ExtractedSecurityGroups {
        candidates,
        reported: true,
    })
}

fn parse_nat_public_ip_set(
    row: &serde_json::Map<String, Value>,
) -> ApiResult<Option<Vec<NatGatewayPublicIp>>> {
    let Some(value) = row.get("public_ip_address_set") else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let items = value
        .as_array()
        .ok_or(invalid_field_type("public_ip_address_set"))?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let item = item
            .as_object()
            .ok_or(invalid_field_type("public_ip_address_set[]"))?;
        let address = optional_string(item, "address")?
            .or(optional_string(item, "public_ip_address")?)
            .unwrap_or_default();
        if address.trim().is_empty() {
            continue;
        }
        out.push(NatGatewayPublicIp {
            address,
            address_external_ref: optional_string(item, "address_external_ref")?
                .or(optional_string(item, "address_id")?),
        });
    }
    Ok(Some(out))
}

pub fn extract_nat_gateway_candidates(
    envelope: &IngestEnvelope,
) -> ApiResult<ExtractedNatGateways> {
    let payload = object_payload(envelope)?;
    let Some(rows) = optional_array(payload, "nat_gateways")? else {
        return Ok(ExtractedNatGateways::default());
    };
    let mut candidates = Vec::with_capacity(rows.len());
    for row in rows {
        let row = row
            .as_object()
            .ok_or(invalid_field_type("nat_gateways[]"))?;
        let external_ref = required_string_any(row, &["external_ref", "src_resource_id"])?;
        let public_ip_address_set = parse_nat_public_ip_set(row)?;
        let public_ip_addresses = match optional_string_vec(row, "public_ip_addresses")? {
            Some(addresses) => Some(addresses),
            None => public_ip_address_set
                .as_ref()
                .map(|items| items.iter().map(|item| item.address.clone()).collect()),
        };
        candidates.push(NatGatewayCandidate {
            tenant_id: envelope.tenant_id,
            environment_id: envelope.environment_id,
            source_kind: envelope.source_kind,
            external_ref: Some(external_ref),
            name: optional_string(row, "name")?.or(optional_string(row, "resource_name")?),
            cloud_account: optional_string(row, "cloud_account")?,
            vpc_external_ref: optional_string(row, "vpc_external_ref")?,
            subnet_external_ref: optional_string(row, "subnet_external_ref")?,
            region: optional_string(row, "region")?,
            region_name: optional_string(row, "region_name")?,
            zone: optional_string(row, "zone")?,
            nat_type: optional_string(row, "nat_type")?,
            status: optional_string(row, "status")?,
            network_state: optional_string(row, "network_state")?,
            spec: optional_string(row, "spec")?,
            bandwidth_mbps: optional_i64(row, "bandwidth_mbps")?,
            internet_max_bandwidth_out: optional_i64(row, "internet_max_bandwidth_out")?,
            max_concurrent_connection: optional_i64(row, "max_concurrent_connection")?,
            public_ip_addresses,
            public_ip_address_set,
            security_group_external_refs: optional_string_vec(row, "security_group_external_refs")?
                .or(optional_string_vec(row, "security_group_ids")?),
            description: optional_string(row, "description")?,
            created_time: optional_datetime(row, "created_time")?,
            tags: optional_cloud_tags(row, "tags")?,
            rules_state: parse_rules_state(
                row,
                RulesState::not_collected_with_parts(&["snat", "dnat"]),
            ),
        });
    }
    Ok(ExtractedNatGateways {
        candidates,
        reported: true,
    })
}

pub fn extract_network_acl_candidates(
    envelope: &IngestEnvelope,
) -> ApiResult<ExtractedNetworkAcls> {
    let payload = object_payload(envelope)?;
    let Some(rows) = optional_array(payload, "network_acls")? else {
        return Ok(ExtractedNetworkAcls::default());
    };
    let mut candidates = Vec::with_capacity(rows.len());
    for row in rows {
        let row = row
            .as_object()
            .ok_or(invalid_field_type("network_acls[]"))?;
        let external_ref = required_string_any(row, &["external_ref", "src_resource_id"])?;
        candidates.push(NetworkAclCandidate {
            tenant_id: envelope.tenant_id,
            environment_id: envelope.environment_id,
            source_kind: envelope.source_kind,
            external_ref: Some(external_ref),
            name: optional_string(row, "name")?.or(optional_string(row, "resource_name")?),
            cloud_account: optional_string(row, "cloud_account")?,
            vpc_external_ref: optional_string(row, "vpc_external_ref")?,
            region: optional_string(row, "region")?,
            region_name: optional_string(row, "region_name")?,
            reported_subnet_external_refs: optional_string_vec(
                row,
                "reported_subnet_external_refs",
            )?
            .or(optional_string_vec(row, "subnet_ids")?),
            description: optional_string(row, "description")?,
            created_time: optional_datetime(row, "created_time")?,
            tags: optional_cloud_tags(row, "tags")?,
            rules_state: parse_rules_state(
                row,
                RulesState::not_collected_with_parts(&["ingress", "egress"]),
            ),
        });
    }
    Ok(ExtractedNetworkAcls {
        candidates,
        reported: true,
    })
}

pub fn extract_load_balancer_candidates(
    envelope: &IngestEnvelope,
) -> ApiResult<ExtractedLoadBalancers> {
    let payload = object_payload(envelope)?;
    let Some(rows) = optional_array(payload, "load_balancers")? else {
        return Ok(ExtractedLoadBalancers::default());
    };
    let mut candidates = Vec::with_capacity(rows.len());
    for row in rows {
        let row = row
            .as_object()
            .ok_or(invalid_field_type("load_balancers[]"))?;
        let external_ref = required_string_any(row, &["external_ref", "src_resource_id"])?;
        candidates.push(LoadBalancerCandidate {
            tenant_id: envelope.tenant_id,
            environment_id: envelope.environment_id,
            source_kind: envelope.source_kind,
            external_ref: Some(external_ref),
            name: optional_string(row, "name")?.or(optional_string(row, "resource_name")?),
            cloud_account: optional_string(row, "cloud_account")?,
            vpc_external_ref: optional_string(row, "vpc_external_ref")?,
            subnet_external_ref: optional_string(row, "subnet_external_ref")?,
            region: optional_string(row, "region")?,
            region_name: optional_string(row, "region_name")?,
            zone: optional_string(row, "zone")?,
            load_balancer_type: optional_string(row, "load_balancer_type")?,
            forward: optional_i64(row, "forward")?,
            domain: optional_string(row, "domain")?,
            status: optional_string(row, "status")?,
            status_time: optional_datetime(row, "status_time")?,
            resource_group_external_ref: optional_string(row, "resource_group_external_ref")?
                .or(optional_string(row, "project_id")?),
            security_group_external_refs: optional_string_vec(row, "security_group_external_refs")?
                .or(optional_string_vec(row, "security_group_ids")?),
            load_balancer_vips: optional_string_vec(row, "load_balancer_vips")?,
            vip_isp: optional_string(row, "vip_isp")?,
            charge_type: optional_string(row, "charge_type")?,
            created_time: optional_datetime(row, "created_time")?,
            tags: optional_cloud_tags(row, "tags")?,
            rules_state: parse_rules_state(
                row,
                RulesState::not_collected_with_parts(&["listeners", "rules"]),
            ),
        });
    }
    Ok(ExtractedLoadBalancers {
        candidates,
        reported: true,
    })
}

fn public_address_kind_from_reported(value: &str) -> PublicAddressKind {
    match value.trim().to_ascii_uppercase().as_str() {
        "EIP" | "ELASTIC_IP" => PublicAddressKind::Eip,
        "WANIP" | "WAN_IP" | "WAN" => PublicAddressKind::WanIp,
        _ => PublicAddressKind::Unknown,
    }
}

/// 从 EIP / NAT / ENI / host 行派生统一公网地址候选（§3.7）。
pub fn extract_public_address_candidates(
    envelope: &IngestEnvelope,
) -> ApiResult<ExtractedPublicAddresses> {
    let payload = object_payload(envelope)?;
    let mut candidates = Vec::new();
    let mut eip_reported = false;
    let mut nat_reported = false;
    let mut eni_reported = false;
    let mut host_reported = false;
    let mut load_balancer_reported = false;

    if let Some(rows) = optional_array(payload, "elastic_ips")? {
        eip_reported = true;
        for row in rows {
            let row = row.as_object().ok_or(invalid_field_type("elastic_ips[]"))?;
            let external_ref = required_string_any(row, &["external_ref", "address_id"])?;
            let address = required_string_any(row, &["address", "ip_addr", "ip"])?;
            let kind = row
                .get("address_type")
                .and_then(Value::as_str)
                .map(public_address_kind_from_reported)
                .unwrap_or(PublicAddressKind::Unknown);
            let identity_key = format!("{}:{}", kind.as_str(), external_ref);
            let (target_type, target_external_ref) =
                match optional_string(row, "bound_instance_ref")?
                    .or(optional_string(row, "instance_id")?)
                {
                    Some(target) if !target.trim().is_empty() => {
                        let instance_type = optional_string(row, "bound_instance_type")?
                            .or(optional_string_lossy(row, "instance_type"))
                            .unwrap_or_default();
                        (Some(public_target_type(&instance_type)), Some(target))
                    }
                    _ => (None, None),
                };
            candidates.push(PublicAddressCandidate {
                tenant_id: envelope.tenant_id,
                environment_id: envelope.environment_id,
                source_kind: envelope.source_kind,
                identity_key,
                external_ref: Some(external_ref),
                address,
                address_kind: kind,
                reported_status: optional_string(row, "status")?,
                provider: optional_string(row, "provider")?,
                charge_type: optional_string(row, "charge_type")?,
                bandwidth_mbps: optional_u64(row, "bandwidth_mbps")?.map(|value| value as i64),
                region: optional_string(row, "region")?,
                zone: None,
                tags: optional_cloud_tags(row, "tags")?,
                cloud_account: optional_string(row, "cloud_account")?,
                target_resource_type: target_type,
                target_resource_id: None,
                target_external_ref,
                target_private_address: None,
            });
        }
    }

    if let Some(rows) = optional_array(payload, "nat_gateways")? {
        nat_reported = true;
        for row in rows {
            let row = row
                .as_object()
                .ok_or(invalid_field_type("nat_gateways[]"))?;
            let nat_ref = required_string_any(row, &["external_ref", "src_resource_id"])?;
            let details = parse_nat_public_ip_set(row)?;
            let addresses: Vec<(String, Option<String>)> = match details {
                Some(items) if !items.is_empty() => items
                    .into_iter()
                    .map(|item| (item.address, item.address_external_ref))
                    .collect(),
                _ => string_vec(row, "public_ip_addresses")
                    .into_iter()
                    .map(|address| (address, None))
                    .collect(),
            };
            let cloud_account = optional_string(row, "cloud_account")?;
            let region = optional_string(row, "region")?;
            for (address, address_external_ref) in addresses {
                candidates.push(PublicAddressCandidate {
                    tenant_id: envelope.tenant_id,
                    environment_id: envelope.environment_id,
                    source_kind: envelope.source_kind,
                    identity_key: format!("nat:{nat_ref}:{address}"),
                    external_ref: address_external_ref,
                    address,
                    address_kind: PublicAddressKind::NatPublicIp,
                    // NAT 行上的 status 是 NAT 网关自身状态，不是公网地址状态；
                    // PublicAddress 由绑定目标推导为 bound（保留 true metadata 不混淆）。
                    reported_status: None,
                    provider: None,
                    charge_type: None,
                    bandwidth_mbps: optional_i64(row, "bandwidth_mbps")?,
                    region: region.clone(),
                    zone: optional_string(row, "zone")?,
                    tags: optional_cloud_tags(row, "tags")?,
                    cloud_account: cloud_account.clone(),
                    target_resource_type: Some(ResourceType::NatGateway),
                    target_resource_id: None,
                    target_external_ref: Some(nat_ref.clone()),
                    target_private_address: None,
                });
            }
        }
    }

    if let Some(rows) = optional_array(payload, "network_interfaces")? {
        eni_reported = true;
        for row in rows {
            let row = row
                .as_object()
                .ok_or(invalid_field_type("network_interfaces[]"))?;
            let eni_ref = required_string_any(row, &["external_ref", "src_resource_id"])?;
            let cloud_account = optional_string(row, "cloud_account")?;
            let region = optional_string(row, "region")?;
            let zone = optional_string(row, "zone")?;
            for private_ip in parse_private_ips(row)?.into_iter().flatten() {
                let Some(public_ip) = private_ip.public_ip_address.clone() else {
                    continue;
                };
                if public_ip.trim().is_empty() {
                    continue;
                }
                let address = public_ip.clone();
                candidates.push(PublicAddressCandidate {
                    tenant_id: envelope.tenant_id,
                    environment_id: envelope.environment_id,
                    source_kind: envelope.source_kind,
                    identity_key: format!("eni:{eni_ref}:{}:{address}", private_ip.address),
                    external_ref: private_ip.public_address_external_ref.clone(),
                    address,
                    address_kind: PublicAddressKind::EniPublicIp,
                    reported_status: None,
                    provider: None,
                    charge_type: None,
                    bandwidth_mbps: None,
                    region: region.clone(),
                    zone: zone.clone(),
                    tags: optional_cloud_tags(row, "tags")?,
                    cloud_account: cloud_account.clone(),
                    target_resource_type: Some(ResourceType::NetworkInterface),
                    target_resource_id: None,
                    target_external_ref: Some(eni_ref.clone()),
                    target_private_address: Some(private_ip.address),
                });
            }
        }
    }

    if let Some(rows) = optional_array(payload, "hosts")? {
        host_reported = true;
        for row in rows {
            let row = row.as_object().ok_or(invalid_field_type("hosts[]"))?;
            let Some(host_ref) = optional_string(row, "external_ref")?
                .or(optional_string(row, "cloud_instance_id")?)
            else {
                continue;
            };
            let cloud_account = optional_string(row, "cloud_account")?;
            let region = optional_string(row, "region")?;
            let zone = optional_string(row, "zone")?;
            for address in string_vec(row, "public_ips") {
                candidates.push(PublicAddressCandidate {
                    tenant_id: envelope.tenant_id,
                    environment_id: envelope.environment_id,
                    source_kind: envelope.source_kind,
                    identity_key: format!("wan_ip:host:{host_ref}:{address}"),
                    external_ref: None,
                    address,
                    address_kind: PublicAddressKind::WanIp,
                    reported_status: None,
                    provider: None,
                    charge_type: None,
                    bandwidth_mbps: None,
                    region: region.clone(),
                    zone: zone.clone(),
                    tags: None,
                    cloud_account: cloud_account.clone(),
                    target_resource_type: Some(ResourceType::Host),
                    target_resource_id: None,
                    target_external_ref: Some(host_ref.clone()),
                    target_private_address: None,
                });
            }
        }
    }

    if let Some(rows) = optional_array(payload, "load_balancers")? {
        load_balancer_reported = true;
        for row in rows {
            let row = row
                .as_object()
                .ok_or(invalid_field_type("load_balancers[]"))?;
            let lb_ref = required_string_any(row, &["external_ref", "src_resource_id"])?;
            let cloud_account = optional_string(row, "cloud_account")?;
            let region = optional_string(row, "region")?;
            let zone = optional_string(row, "zone")?;
            let lb_type = optional_string(row, "load_balancer_type")?;
            let vip_isp = optional_string(row, "vip_isp")?;
            let charge_type = optional_string(row, "charge_type")?;
            let tags = optional_cloud_tags(row, "tags")?;
            for address in string_vec(row, "load_balancer_vips") {
                if !load_balancer_vip_is_public(lb_type.as_deref(), &address) {
                    continue;
                }
                candidates.push(PublicAddressCandidate {
                    tenant_id: envelope.tenant_id,
                    environment_id: envelope.environment_id,
                    source_kind: envelope.source_kind,
                    identity_key: format!("lb_vip:{lb_ref}:{address}"),
                    external_ref: None,
                    address,
                    address_kind: PublicAddressKind::LoadBalancerVip,
                    reported_status: None,
                    provider: vip_isp.clone(),
                    charge_type: charge_type.clone(),
                    bandwidth_mbps: None,
                    region: region.clone(),
                    zone: zone.clone(),
                    tags: tags.clone(),
                    cloud_account: cloud_account.clone(),
                    target_resource_type: Some(ResourceType::LoadBalancer),
                    target_resource_id: None,
                    target_external_ref: Some(lb_ref.clone()),
                    target_private_address: None,
                });
            }
        }
    }

    Ok(ExtractedPublicAddresses {
        candidates,
        reported: eip_reported
            || nat_reported
            || eni_reported
            || host_reported
            || load_balancer_reported,
        eip_reported,
        nat_reported,
        eni_reported,
        host_reported,
        load_balancer_reported,
    })
}

fn load_balancer_vip_is_public(lb_type: Option<&str>, address: &str) -> bool {
    if let Some(raw) = lb_type {
        let upper = raw.trim().to_ascii_uppercase();
        if !upper.is_empty() {
            if upper.contains("INTERNAL")
                || upper.contains("INTRANET")
                || upper.contains("PRIVATE")
                || upper.contains("内网")
            {
                return false;
            }
            if upper.contains("OPEN")
                || upper.contains("INTERNET")
                || upper.contains("PUBLIC")
                || upper.contains("EXTERNAL")
                || upper.contains("公网")
            {
                return true;
            }
        }
    }
    looks_like_public_ip(address)
}

fn looks_like_public_ip(address: &str) -> bool {
    let address = address.trim();
    if address.contains(':') {
        let lower = address.to_ascii_lowercase();
        return !lower.starts_with("fe80:")
            && !lower.starts_with("fc")
            && !lower.starts_with("fd")
            && lower != "::1";
    }
    let Some(first) = address
        .split('.')
        .next()
        .and_then(|part| part.parse::<u8>().ok())
    else {
        return false;
    };
    let Some(second) = address
        .split('.')
        .nth(1)
        .and_then(|part| part.parse::<u8>().ok())
    else {
        return false;
    };
    !(first == 10
        || first == 127
        || (first == 172 && (16..=31).contains(&second))
        || (first == 192 && second == 168)
        || (first == 169 && second == 254)
        || (first == 100 && (64..=127).contains(&second)))
}

fn public_target_type(reported: &str) -> ResourceType {
    match reported.trim().to_ascii_uppercase().as_str() {
        "CVM" | "HOST" | "INSTANCE" | "ECS" | "ECSINSTANCE" => ResourceType::Host,
        "NAT" | "NAT_GATEWAY" | "NATINSTANCE" => ResourceType::NatGateway,
        "ENI" | "NETWORK_INTERFACE" | "NETWORKINTERFACE" => ResourceType::NetworkInterface,
        "CLB" | "LB" | "LOAD_BALANCER" | "SLB" | "LOADBALANCER" => ResourceType::LoadBalancer,
        _ => ResourceType::Unknown,
    }
}

#[allow(dead_code)]
fn _invalid_field_value_used(value: &str) -> crate::error::ApiError {
    invalid_field_value("field", value)
}
