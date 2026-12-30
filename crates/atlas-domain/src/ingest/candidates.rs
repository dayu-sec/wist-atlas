use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{
    CloudTag, Confidence, EnvironmentId, ExposureExternalClaimFact, ExposureExternalProbeFact,
    ExposureExternalReachabilityFact, ExposureExternalTargetFact, ExposureListenerFact,
    ExposureReachabilityDirectionFact, ExposureReachabilityFact, HostCloudAttributes,
    LibraryLoadState, NetworkLayer, ObservedAt, ProcessAccount, ResponsibilityRole,
    ServiceBoundary, ServiceType, SoftwareListener, SourceKind, SubjectType, TenantId,
    ValidityWindow, WorkloadKind,
};
use chrono::{DateTime, Utc};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BusinessCatalogCandidate {
    pub tenant_id: TenantId,
    pub source_kind: SourceKind,
    pub external_ref: Option<String>,
    pub business_name: String,
    pub system_name: Option<String>,
    pub subsystem_name: Option<String>,
    pub service_name: Option<String>,
    pub service_type: Option<ServiceType>,
    pub boundary: Option<ServiceBoundary>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ElasticIpCandidate {
    pub tenant_id: TenantId,
    pub environment_id: Option<EnvironmentId>,
    pub source_kind: SourceKind,
    /// 云侧地址 ID（腾讯云 `AddressId`）。**重新绑定时不变**，是稳定键。
    pub external_ref: String,
    /// 地址本身。
    pub address: String,
    /// 云侧原始状态（`BIND` / `UNBIND` …），归一化在物料化层做。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// 云侧地址类型（`EIP` / `WanIP`），归一化在物料化层做。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address_type: Option<String>,
    /// 资源地域。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    /// 运营商 / 线路。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charge_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bandwidth_mbps: Option<i64>,
    /// 账号归属（与主机同一个键）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_account: Option<String>,
    /// 当前绑定的目标（`InstanceId`）。没绑就是 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bound_instance_ref: Option<String>,
    /// 目标类型（`CVM` / `NAT` / `CLB` …）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bound_instance_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostCandidate {
    pub tenant_id: TenantId,
    pub environment_id: Option<EnvironmentId>,
    pub source_kind: SourceKind,
    pub external_ref: Option<String>,
    pub host_name: String,
    pub machine_id: Option<String>,
    /// 硬件 / 虚拟化层的机器 UUID（DMI `product_uuid` / macOS `IOPlatformUUID`）。
    ///
    /// 与 `machine_id` 并列存：机器自证可能被镜像克隆，硬件 UUID 不会。
    /// 归并顺序是 `cloud_instance_id → hardware_uuid → machine_id → host_name`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hardware_uuid: Option<String>,
    /// 云实例 ID。与 `machine_id` 并列：前者是云平台给的，后者是机器自证的。
    /// resolver 用它把"云 API 报的主机"和"agentd 报的同一台主机"并成一个对象。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_instance_id: Option<String>,
    /// 云端账号归属。云 API 采集器负责给；agentd 不知道也不需要知道。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_account: Option<String>,
    pub os_name: Option<String>,
    pub os_version: Option<String>,
    /// 平台标识（agentd `os.type`：`linux` / `macos` / `windows`）；云侧候选为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os_type: Option<String>,
    pub arch: Option<String>,
    /// 主网卡的私网地址（云 API 的 `PrivateIpAddresses[0]`）。
    /// 有了它才能在拓扑里回答「这台机在哪个子网、私网 IP 是多少」。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ip_addr: Option<String>,
    /// 云侧所属子网 ID。给了就优先用它定位子网，否则按 CIDR 包含匹配。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subnet_external_ref: Option<String>,
    /// 云侧观测属性（多 IP / 地域 / 规格 / 标签 …）。端侧候选为 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud: Option<HostCloudAttributes>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProcessRuntimeCandidate {
    pub tenant_id: TenantId,
    pub environment_id: Option<EnvironmentId>,
    pub source_kind: SourceKind,
    pub host_name: Option<String>,
    pub machine_id: Option<String>,
    pub pid: i32,
    pub executable: String,
    pub command_line: Option<String>,
    pub identity: Option<String>,
    /// 采集侧直接报的容器 id（`/proc/<pid>/cgroup` 推出来的）。
    /// 没有时仍可由端口证据反推，但那对不监听端口的进程不成立。
    pub container_ref: Option<String>,
    pub service_ref: Option<String>,
    pub instance_key: Option<String>,
    pub observed_at: Option<ObservedAt>,
}

/// 一条进程调查扩展事实候选（`atlas.in.extfact.v1` 的 `processes[]`）。
///
/// 只用于 enrich 已有 discovery 进程：`identity` 必填，匹配键是
/// `(tenant, host, pid, identity)`，不匹配不新建进程行。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProcessExtendedFactCandidate {
    pub tenant_id: TenantId,
    pub environment_id: Option<EnvironmentId>,
    pub source_kind: SourceKind,
    pub host_name: String,
    pub machine_id: Option<String>,
    pub pid: i32,
    pub identity: String,
    pub executable: String,
    pub ppid: Option<i32>,
    pub account: Option<ProcessAccount>,
    pub start_time: Option<DateTime<Utc>>,
    pub observed_at: ObservedAt,
    pub command_id: String,
    pub topic: String,
    pub source_name: String,
}

/// 一条主机暴露面扩展事实候选（`atlas.in.extfact.v1` 的 exposure 载荷）。
///
/// 只 enrich 已存在的 discovery 主机：主机按 `machine_id` / `host_name` 定位，
/// 定位不到计 `unresolved`，不新建主机、不参与清扫。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostExposureExtendedFactCandidate {
    pub tenant_id: TenantId,
    pub environment_id: Option<EnvironmentId>,
    pub source_kind: SourceKind,
    pub host_name: String,
    pub machine_id: Option<String>,
    pub network_exposure_level: Option<u8>,
    pub threat_level: String,
    pub listeners: Vec<ExposureListenerFact>,
    pub reachability: Vec<ExposureReachabilityFact>,
    pub reachability_directions: Vec<ExposureReachabilityDirectionFact>,
    #[serde(default)]
    pub external_reachability: Vec<ExposureExternalReachabilityFact>,
    #[serde(default)]
    pub external_probes: Vec<ExposureExternalProbeFact>,
    #[serde(default)]
    pub external_targets: Vec<ExposureExternalTargetFact>,
    #[serde(default)]
    pub external_claims: Vec<ExposureExternalClaimFact>,
    pub observed_at: ObservedAt,
    pub command_id: String,
    pub topic: String,
    pub source_name: String,
}

/// 一个网络域候选（云侧 VPC / 机房的 LAN）。
///
/// 为什么要有它：VPC 是**域名空间**，不是网段。以前把 VPC 也塞进
/// `network_segments[]`，只能靠 CIDR 猜归属；有了显式的域，子网才能稳定挂进去。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NetworkDomainCandidate {
    pub tenant_id: TenantId,
    pub environment_id: Option<EnvironmentId>,
    pub source_kind: SourceKind,
    /// 云侧 VPC ID：域的**稳定键**（改名不换身份）。
    pub external_ref: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// 地址空间（VPC 的 CIDR）。域的核心属性。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cidr: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<CloudTag>>,
    /// 账号归属（退役判定作用域）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_account: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NetworkSegmentCandidate {
    pub tenant_id: TenantId,
    pub environment_id: Option<EnvironmentId>,
    pub source_kind: SourceKind,
    pub segment_name: Option<String>,
    pub cidr: Option<String>,
    pub gateway_ip: Option<String>,
    pub ip_addr: Option<String>,
    pub host_name: Option<String>,
    pub machine_id: Option<String>,
    pub iface_name: Option<String>,
    /// 这条观测属于哪一层网络；网段覆盖所属关联的层。
    #[serde(default)]
    pub iface_layer: NetworkLayer,
    /// 云侧子网 ID：段的**稳定键**（`SubnetId`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_ref: Option<String>,
    /// 所属域的云侧 ID（`VpcId`）。有它就能稳定挂进对应的 `NetworkDomain`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_external_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone: Option<String>,
    /// 云侧路由表 / 网络 ACL（都是单值）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_table_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_acl_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<CloudTag>>,
    /// 账号归属（退役判定作用域）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_account: Option<String>,
}

/// 一个观测到的监听地址（模型里的 `InstEp` 候选）。
///
/// 这是「运行时事实」，不是业务服务定义：`executable` 只是用来给中心侧推断一个
/// 可读的服务名，不表达「这就是某个业务服务」。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ServiceEndpointCandidate {
    pub tenant_id: TenantId,
    pub environment_id: Option<EnvironmentId>,
    pub source_kind: SourceKind,
    pub host_name: Option<String>,
    pub machine_id: Option<String>,
    pub protocol: String,
    pub address: String,
    pub port: i32,
    /// 持有 socket 的进程。拿不到时只记地址。
    pub pid: Option<i32>,
    pub process_executable: Option<String>,
    pub process_identity: Option<String>,
    pub container_id: Option<String>,
    pub binding_confidence: Option<String>,
    pub observed_at: Option<ObservedAt>,
}

/// 一个观测到的容器（模型里的 `ContainerRuntime` 候选）。
///
/// `container_key` 是采集侧的容器 id 原值（`3f2c9f3c1b8e…`）。资产 id 由它派生出稳定
/// UUID，所以这里必须保留：丢了它就只能靠（主机 + 容器名）猜身份，同名重建会被当成同一个容器。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ContainerRuntimeCandidate {
    pub tenant_id: TenantId,
    pub environment_id: Option<EnvironmentId>,
    pub source_kind: SourceKind,
    pub host_name: Option<String>,
    pub machine_id: Option<String>,
    pub container_key: String,
    /// `docker` / `containerd` / `cri-o`。解析不了的类型当 `process` 处理不如直接丢弃。
    pub runtime_type: String,
    pub runtime_namespace: Option<String>,
    pub container_name: Option<String>,
    pub image_ref: Option<String>,
    /// K8s 线索（平铺后）：`k8s.namespace` / `k8s.pod_uid` / `k8s.pod_name` / `k8s.container_name`。
    pub k8s_namespace: Option<String>,
    pub k8s_pod_uid: Option<String>,
    pub k8s_pod_name: Option<String>,
    pub k8s_container_name: Option<String>,
    pub started_at: Option<ObservedAt>,
    pub observed_at: Option<ObservedAt>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HostTelemetryCandidate {
    pub tenant_id: TenantId,
    pub environment_id: Option<EnvironmentId>,
    pub source_kind: SourceKind,
    pub host_name: Option<String>,
    pub machine_id: Option<String>,
    pub observed_at: ObservedAt,
    pub metric_name: String,
    pub value_i64: Option<i64>,
    pub value_f64: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProcessTelemetryCandidate {
    pub tenant_id: TenantId,
    pub environment_id: Option<EnvironmentId>,
    pub source_kind: SourceKind,
    pub host_name: Option<String>,
    pub machine_id: Option<String>,
    pub process_ref: String,
    pub pid: i32,
    pub observed_at: ObservedAt,
    pub metric_name: String,
    pub value_i64: Option<i64>,
    pub value_string: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SubjectCandidate {
    pub tenant_id: TenantId,
    pub source_kind: SourceKind,
    pub subject_type: SubjectType,
    pub external_ref: Option<String>,
    pub display_name: String,
    pub email: Option<String>,
    pub is_active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkloadCandidate {
    pub tenant_id: TenantId,
    pub environment_id: Option<EnvironmentId>,
    pub source_kind: SourceKind,
    pub cluster_name: String,
    pub namespace_name: String,
    pub workload_kind: WorkloadKind,
    pub workload_name: String,
    pub service_ref: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ResponsibilityAssignmentCandidate {
    pub tenant_id: TenantId,
    pub source_kind: SourceKind,
    pub subject_display_name: Option<String>,
    pub subject_external_ref: Option<String>,
    pub subject_email: Option<String>,
    pub target_kind: crate::ObjectKind,
    pub target_external_ref: Option<String>,
    pub role: ResponsibilityRole,
    pub validity: ValidityWindow,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ResolutionCandidate {
    pub source_kind: SourceKind,
    pub rule_hints: Vec<String>,
    pub matched_identifiers: BTreeMap<String, String>,
    pub confidence: Confidence,
}

/// 安全相关共享库候选（`kind = "library"` 的明细行）。
///
/// 主机归属与 `SoftwareCandidate` 同一套口径：快照是一台机一份，从 `hosts[0]` 解析。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LibraryCandidate {
    pub tenant_id: TenantId,
    pub source_kind: SourceKind,
    pub host_name: Option<String>,
    pub machine_id: Option<String>,
    /// soname（`libssl.so.3`）。
    pub name: String,
    /// 发现路径。
    pub path: String,
    /// 规范路径；缺省时物化层回退到 `path`。
    pub real_path: Option<String>,
    pub category: String,
    pub arch: Option<String>,
    pub size_bytes: Option<i64>,
    pub package_name: Option<String>,
    pub version: Option<String>,
    pub version_source: String,
    pub loaded: LibraryLoadState,
    pub loaded_process_count: Option<i64>,
    pub loaded_by: Vec<String>,
}

/// 一次共享库扫描的摘要候选（来自 `library.kind = "summary"` 资源）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LibraryScanCandidate {
    pub tenant_id: TenantId,
    pub host_name: Option<String>,
    pub machine_id: Option<String>,
    pub count: i64,
    pub digest: Option<String>,
    pub truncated: bool,
    pub listing_cap: Option<i64>,
    pub ldconfig_status: String,
    pub proc_maps_status: String,
    pub package_index_status: String,
}

/// 一个部署位上的软件（模型里的 `SoftwareInstance` 候选）。
///
/// 只带“是什么、什么版本、为什么进名单”；哈希身份（`artifact_id`）本期不采，
/// 所以物化时 `identity_missing_reason` 必有值 —— 不允许伪造一个 ID。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SoftwareCandidate {
    pub tenant_id: TenantId,
    pub environment_id: Option<EnvironmentId>,
    pub source_kind: SourceKind,
    /// 快照里的主机（与 `ServiceEndpointCandidate` 同一套解析口径）。
    pub host_name: Option<String>,
    pub machine_id: Option<String>,
    /// `systemd_unit` / `container` / `app_bundle` / `argv0` / `install_root` / `socket`。
    pub anchor_kind: String,
    pub anchor_value: String,
    pub executable: Option<String>,
    pub package_name: Option<String>,
    /// 规范产品 id（跨平台归一用的键，如 `postgresql`）；旧 agentd 不带时为空。
    pub product_id: Option<String>,
    /// 声称版本（原样）。
    pub version: Option<String>,
    /// `path_package` / `probe` / `image_tag` / `registry_uninstall` / `appx`。
    pub claimed_source: Option<String>,
    /// `exposed_service` / `business_runtime` / `middleware` / `runtime` / `agent`。
    pub roles: Vec<String>,
    /// `listener` / `service_binding` / `governance_class` / `fingerprint_candidate`。
    pub reasons: Vec<String>,
    /// 部署位自己报告的监听地址。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub listeners: Vec<SoftwareListener>,
}
