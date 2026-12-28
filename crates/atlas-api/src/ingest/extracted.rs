use atlas_domain::{
    BusinessCatalogCandidate, CloudNetworkAttachmentCandidate, CloudNetworkCandidate,
    ContainerRuntimeCandidate, ElasticIpCandidate, HostCandidate,
    HostExposureExtendedFactCandidate, HostTelemetryCandidate, LibraryCandidate,
    LibraryScanCandidate, LoadBalancerCandidate, NatGatewayCandidate, NetworkAclCandidate,
    NetworkDomainCandidate, NetworkInterfaceCandidate, NetworkSegmentCandidate,
    ProcessExtendedFactCandidate, ProcessRuntimeCandidate, ProcessTelemetryCandidate,
    PublicAddressCandidate, ResponsibilityAssignmentCandidate, SecurityGroupCandidate,
    ServiceEndpointCandidate, SoftwareCandidate, SubjectCandidate, VpcPeeringCandidate,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtractedBusinessCatalog {
    pub candidates: Vec<BusinessCatalogCandidate>,
}

/// 网络域（云侧 VPC / 机房 LAN）提取结果。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtractedNetworkDomains {
    pub candidates: Vec<NetworkDomainCandidate>,
}

/// EIP 提取结果。`reported` 决定能不能做退役比对：payload 里根本没有
/// `elastic_ips` 键时（比如采集器把 EIP 关了），「没有它」什么也不证明。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtractedElasticIps {
    pub candidates: Vec<ElasticIpCandidate>,
    pub reported: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtractedHosts {
    pub candidates: Vec<HostCandidate>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtractedNetworkSegments {
    pub candidates: Vec<NetworkSegmentCandidate>,
    /// 本帧有没有观测网络。`network_segments` / `ip_addresses` / `ips` 一个都没出现 =
    /// 不表态，不能拿缺席退役；键在但数组为空 = 「全没了」，那恰恰该退役。
    #[serde(default)]
    pub reported: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtractedProcessRuntimes {
    pub candidates: Vec<ProcessRuntimeCandidate>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtractedProcessExtendedFacts {
    pub candidates: Vec<ProcessExtendedFactCandidate>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtractedHostExposureFacts {
    pub candidates: Vec<HostExposureExtendedFactCandidate>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtractedContainerRuntimes {
    pub candidates: Vec<ContainerRuntimeCandidate>,
    /// 输入里到底有没有 `containers` 字段 —— 语义与 `ExtractedServiceEndpoints::reported`
    /// 一致：没这个字段说明采集端不支持容器，不能当作「这台机一个容器都没有」去清扫。
    pub reported: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtractedServiceEndpoints {
    pub candidates: Vec<ServiceEndpointCandidate>,
    /// 输入里到底有没有 `service_endpoints` 字段。
    ///
    /// 这个区分很关键：**没这个字段**说明采集端不支持端点（macOS 上的旧探针就是这样），
    /// 不能拿它当作「这台机器一个端口都没开」去清扫；**字段是空数组**才是真的没端口。
    pub reported: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtractedSoftware {
    pub candidates: Vec<SoftwareCandidate>,
    /// 输入里到底有没有 `software` 字段。没这个字段 = 旧 agentd / 没采，
    /// **不能**拿缺席去清扫；字段是空数组才是真的“这台机没有治理软件”。
    pub reported: bool,
    /// 这一帧对应的主机（软件行本身不带 host，快照是一台机一份）。
    pub host_name: Option<String>,
    pub machine_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtractedLibraries {
    pub candidates: Vec<LibraryCandidate>,
    /// 输入里有没有可用的 `libraries` 对象（含 `items` 数组）。
    /// 字段缺席 / null = 旧 agentd 或探针不可用，**不能**拿缺席去清扫。
    pub reported: bool,
    /// 扫描摘要（探针视角是否完整、是否截断）。`reported = true` 时才可能有值。
    pub summary: Option<LibraryScanCandidate>,
    pub host_name: Option<String>,
    pub machine_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ExtractedHostTelemetry {
    pub candidates: Vec<HostTelemetryCandidate>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ExtractedProcessTelemetry {
    pub candidates: Vec<ProcessTelemetryCandidate>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtractedSubjects {
    pub candidates: Vec<SubjectCandidate>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtractedResponsibilityAssignments {
    pub candidates: Vec<ResponsibilityAssignmentCandidate>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtractedNetworkInterfaces {
    pub candidates: Vec<NetworkInterfaceCandidate>,
    pub reported: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtractedVpcPeerings {
    pub candidates: Vec<VpcPeeringCandidate>,
    pub reported: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtractedCloudNetworks {
    pub candidates: Vec<CloudNetworkCandidate>,
    pub reported: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtractedCloudNetworkAttachments {
    pub candidates: Vec<CloudNetworkAttachmentCandidate>,
    pub reported: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtractedSecurityGroups {
    pub candidates: Vec<SecurityGroupCandidate>,
    pub reported: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtractedNatGateways {
    pub candidates: Vec<NatGatewayCandidate>,
    pub reported: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtractedNetworkAcls {
    pub candidates: Vec<NetworkAclCandidate>,
    pub reported: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtractedLoadBalancers {
    pub candidates: Vec<LoadBalancerCandidate>,
    pub reported: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtractedPublicAddresses {
    pub candidates: Vec<PublicAddressCandidate>,
    pub reported: bool,
    /// 各派生来源是否在本帧出现（决定退役是否可推进，§5.6）。
    #[serde(default)]
    pub eip_reported: bool,
    #[serde(default)]
    pub nat_reported: bool,
    #[serde(default)]
    pub eni_reported: bool,
    #[serde(default)]
    pub host_reported: bool,
    #[serde(default)]
    pub load_balancer_reported: bool,
}
