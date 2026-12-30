//! 只用于生成 OpenAPI schema 的「文档 DTO」。
//!
//! 为什么需要它们：响应体里直接引用 `atlas-domain` 的类型（`HostRuntimeState`、
//! `ProcessRuntimeState`…）。给 domain 加 `ToSchema` 会把「怎么对外描述」这件事漏到领域层，
//! 而让 utoipa 反射出 schema 又必须有一个类型载体 —— 于是这里放一组**与 domain 同形状**的
//! 结构体，只给 `#[schema(value_type = …)]` 用，不参与任何序列化。
//!
//! 它们必须与 domain 的真实 serde 形状一致（字段名、可选性、嵌套）。这条约束不是靠人眼
//! 守的：[`crate::http`] 里的 `schema_matches_response` 测试把**真实响应 JSON**拿去对
//! spec 校验，多一个字段 / 少一个字段都会红。
//!
//! 约定：
//! - 字段名与 domain 一致（domain 全部是 snake_case，没有 `rename_all`）；
//! - `TenantId` / `EnvironmentId`（`struct X(Uuid)`）序列化成 uuid 字符串 → 这里写 `Uuid`；
//! - `ObservedAt(DateTime<Utc>)` 序列化成 RFC3339 → 这里写 `DateTime<Utc>`；
//! - `serde(skip_serializing_if)` 的字段在 JSON 里可能缺 → 文档里标成可选（`Option`）。
#![allow(dead_code)]

use chrono::{DateTime, Utc};
use utoipa::ToSchema;
use uuid::Uuid;

#[derive(ToSchema)]
pub(crate) enum AgentHealthDoc {
    Healthy,
    Degraded,
    Protect,
    Unavailable,
}

#[derive(ToSchema)]
pub(crate) struct HostRuntimeStateDoc {
    pub host_id: Uuid,
    pub observed_at: DateTime<Utc>,
    pub boot_id: Option<String>,
    pub uptime_seconds: Option<i64>,
    pub loadavg_1m: Option<f64>,
    pub loadavg_5m: Option<f64>,
    pub loadavg_15m: Option<f64>,
    pub cpu_usage_pct: Option<f64>,
    pub memory_used_bytes: Option<i64>,
    pub memory_available_bytes: Option<i64>,
    pub process_count: Option<i64>,
    pub container_count: Option<i64>,
    pub agent_health: AgentHealthDoc,
}

#[derive(ToSchema)]
pub(crate) struct ProcessStateCountDoc {
    pub state: String,
    pub count: usize,
}

#[derive(ToSchema)]
pub(crate) struct HostProcessGroupViewDoc {
    pub executable: String,
    pub display_name: String,
    pub process_count: usize,
    pub total_memory_rss_kib: i64,
    pub dominant_state: Option<String>,
    pub state_summary: Vec<ProcessStateCountDoc>,
}

#[derive(ToSchema)]
pub(crate) struct ProcessAccountDoc {
    /// `unix-uid` 或 `windows-sid`。
    pub kind: String,
    /// uid（十进制）或 Windows SID。
    pub id: String,
    pub name: Option<String>,
}

#[derive(ToSchema)]
pub(crate) struct ProcessRuntimeStateDoc {
    pub process_id: Uuid,
    pub tenant_id: Uuid,
    pub host_id: Uuid,
    pub container_id: Option<Uuid>,
    pub external_ref: Option<String>,
    pub pid: i32,
    pub executable: String,
    /// 进程身份令牌（`linux_proc_start:...` / `ps_lstart:...` / `windows_create_time:...`）。
    pub identity: Option<String>,
    /// 命令行。当前 discovery 不上报（敏感度考虑），恒为 `null`；
    /// 按需调查（`process.list`）与调查报告（evidence）里可查，默认不合并进进程视图。
    pub command_line: Option<String>,
    /// 进程状态。来自 `process_metrics` 遥测链路（`process.state`），未接通时可为 `null`。
    pub process_state: Option<String>,
    /// 内存 RSS（KiB）。来自 `process_metrics` 遥测链路（`process.memory.rss`），未接通时可为 `null`。
    pub memory_rss_kib: Option<i64>,
    /// 历史字段：当前由 discovery 观测时间填充，不代表真实启动时间；
    /// 真实启动时间（调查扩展事实）见 `start_time`。
    pub started_at: DateTime<Utc>,
    pub observed_at: DateTime<Utc>,
    pub stale_at: Option<DateTime<Utc>>,
    pub ingest_scope: Option<String>,
    /// 父进程 pid（调查扩展事实合并；未调查过该进程时为 `null`）。
    pub ppid: Option<i32>,
    /// 执行账号（调查扩展事实合并）。
    pub account: Option<ProcessAccountDoc>,
    /// 进程真实启动时间（调查扩展事实合并；不是观测时间）。
    pub start_time: Option<DateTime<Utc>>,
    /// 扩展事实的观测时间（来源时间）。
    pub extended_fact_observed_at: Option<DateTime<Utc>>,
    /// 产出扩展事实的调查命令 id（可反查 evidence 报告）。
    pub extended_fact_command_id: Option<String>,
}

#[derive(ToSchema)]
pub(crate) enum AddressFamilyDoc {
    Ipv4,
    Ipv6,
}

#[derive(ToSchema)]
pub(crate) struct NetworkSegmentDoc {
    pub network_segment_id: Uuid,
    pub tenant_id: Uuid,
    pub network_domain_id: Option<Uuid>,
    pub environment_id: Option<Uuid>,
    pub external_ref: Option<String>,
    pub name: String,
    pub cidr: Option<String>,
    pub gateway_ip: Option<String>,
    pub address_family: AddressFamilyDoc,
    pub cloud_account: Option<String>,
    pub stale_at: Option<DateTime<Utc>>,
    pub miss_count: i64,
    pub ingest_scope: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(ToSchema)]
pub(crate) struct ValidityWindowDoc {
    pub valid_from: DateTime<Utc>,
    pub valid_to: Option<DateTime<Utc>>,
}

#[derive(ToSchema)]
pub(crate) struct HostNetAssocDoc {
    pub assoc_id: Uuid,
    pub tenant_id: Uuid,
    pub host_id: Uuid,
    pub network_segment_id: Uuid,
    pub ip_addr: String,
    pub iface_name: Option<String>,
    /// `physical` / `container` / `overlay`。
    pub layer: String,
    pub validity: ValidityWindowDoc,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(ToSchema)]
pub(crate) enum ServiceTypeDoc {
    Application,
    Data,
    Platform,
    Shared,
}

#[derive(ToSchema)]
pub(crate) enum ServiceBoundaryDoc {
    Internal,
    External,
    Partner,
    Saas,
}

#[derive(ToSchema)]
pub(crate) struct ServiceEntityDoc {
    pub service_id: Uuid,
    pub tenant_id: Uuid,
    pub business_id: Option<Uuid>,
    pub system_id: Option<Uuid>,
    pub subsystem_id: Option<Uuid>,
    pub name: String,
    pub namespace: Option<String>,
    pub service_type: ServiceTypeDoc,
    pub boundary: ServiceBoundaryDoc,
    pub provider: Option<String>,
    pub external_ref: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(ToSchema)]
pub(crate) struct ServiceInstanceDoc {
    pub instance_id: Uuid,
    pub tenant_id: Uuid,
    pub service_id: Uuid,
    pub workload_id: Option<Uuid>,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    pub last_seen_at: DateTime<Utc>,
}

#[derive(ToSchema)]
pub(crate) enum RuntimeObjectTypeDoc {
    Process,
    Container,
    Pod,
}

#[derive(ToSchema)]
pub(crate) enum BindingScopeDoc {
    Declared,
    Observed,
    Inferred,
}

#[derive(ToSchema)]
pub(crate) enum ConfidenceDoc {
    High,
    Medium,
    Low,
}

#[derive(ToSchema)]
pub(crate) struct RuntimeBindingDoc {
    pub binding_id: Uuid,
    pub instance_id: Uuid,
    pub object_type: RuntimeObjectTypeDoc,
    pub object_id: Uuid,
    pub scope: BindingScopeDoc,
    pub confidence: ConfidenceDoc,
    pub source: String,
    pub validity: ValidityWindowDoc,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(ToSchema)]
pub(crate) struct InstanceEndpointDoc {
    pub endpoint_id: Uuid,
    pub tenant_id: Uuid,
    pub instance_id: Uuid,
    pub address: String,
    pub port: i32,
    pub protocol: String,
    pub source: String,
    pub valid_from: DateTime<Utc>,
    pub valid_to: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(ToSchema)]
pub(crate) struct HostServiceInstanceViewDoc {
    pub instance: ServiceInstanceDoc,
    pub bindings: Vec<RuntimeBindingDoc>,
    pub processes: Vec<ProcessRuntimeStateDoc>,
    pub endpoints: Vec<InstanceEndpointDoc>,
}

#[derive(ToSchema)]
pub(crate) struct HostServiceViewDoc {
    pub service: ServiceEntityDoc,
    pub instances: Vec<HostServiceInstanceViewDoc>,
    /// 主服务排名（1..=3）；非主服务不返回该字段。
    pub primary_rank: Option<usize>,
    /// 主服务打分（所有服务都有）。
    pub primary_score: i32,
    /// 打分依据（空数组时省略）。
    pub primary_reasons: Option<Vec<String>>,
}

#[derive(ToSchema)]
pub(crate) enum RuntimeTypeDoc {
    Containerd,
    Docker,
    CriO,
    Process,
    Unknown,
}

/// 主机暴露面扩展事实的一条监听记录。
#[derive(ToSchema)]
pub(crate) struct ExposureListenerDoc {
    /// `tcp` / `tcp6` / `udp` / `udp6`。
    pub proto: String,
    /// 绑定地址（`0.0.0.0` / `::` / 具体 IP）。
    pub address: String,
    pub port: u16,
    /// `all` / `specific` / `loopback`。
    pub bind_scope: String,
    pub uid: Option<u32>,
    pub pids: Vec<u32>,
    pub process_names: Vec<String>,
}

/// 主机暴露面扩展事实的一条可达性实测。
#[derive(ToSchema)]
pub(crate) struct ExposureReachabilityDoc {
    pub vantage_id: String,
    pub vantage_kind: Option<String>,
    pub lighthouse_id: Option<String>,
    pub proto: String,
    pub family: String,
    pub port: u16,
    /// `reachable` / `refused` / `timeout` / `unreachable` / `unknown`。
    pub outcome: String,
    pub observed_source_ip: Option<String>,
    pub egress_attribution: Option<String>,
    pub binding_outcome: Option<String>,
    pub binding_port: Option<u16>,
    pub vantage_network: Option<String>,
    pub direction: Option<String>,
}

/// 逐灯塔方向结论（`exposureFact.reachability_directions[]`）。
#[derive(ToSchema)]
pub(crate) struct ExposureReachabilityDirectionDoc {
    pub vantage_id: String,
    pub vantage_kind: Option<String>,
    pub lighthouse_id: Option<String>,
    pub vantage_network: Option<String>,
    pub direction: String,
    pub observed_source_ip: Option<String>,
    pub binding_outcome: Option<String>,
    pub binding_port: Option<u16>,
    pub failure_class: Option<String>,
}

/// 外部地址可达性实测（`exposureFact.external_reachability[]`）。
#[derive(ToSchema)]
pub(crate) struct ExposureExternalReachabilityDoc {
    pub vantage_id: String,
    pub vantage_kind: Option<String>,
    pub lighthouse_id: Option<String>,
    pub external_ip: String,
    pub family: String,
    pub kind: String,
    pub sharing: Option<String>,
    pub proto: String,
    pub port: u16,
    pub outcome: String,
    pub local_port: Option<u16>,
    pub terminated_at_host: String,
    pub local_inbound: Option<String>,
    pub port_source: String,
    pub scan_state: Option<String>,
    pub scan_expires_at: Option<String>,
    pub observed_source_ip: Option<String>,
    /// 本机入站 SYN 的归属依据（`source_tuple` / `probe_marker` / `legacy`）。
    pub inbound_match: Option<String>,
    /// 探测信标基准 TTL（灯塔下发）。
    pub marker_ttl: Option<u8>,
    /// 探测信标基准 TOS 字节（DSCP 位于高 6 位）。
    pub marker_tos: Option<u8>,
    /// 命中的入站 SYN 与信标 TTL 的跳数差（1..=64）。
    pub marker_hops: Option<u8>,
    /// DSCP 被中间设备清零、退回 TTL 信标归属。
    pub dscp_cleared: Option<bool>,
    /// 存在多条候选或与其它目标共享入站 SYN，无法唯一归属。
    pub inbound_ambiguous: Option<bool>,
    /// 本次探测耗时（毫秒；v4 新增）。
    pub latency_ms: Option<u64>,
    /// 本目标探测窗口开始（RFC3339 UTC；v4 新增）。
    pub started_at: Option<String>,
    /// 本目标探测窗口结束（RFC3339 UTC；v4 新增）。
    pub finished_at: Option<String>,
    /// 命中的入站 SYN 的 TTL（v4 新增）。
    pub hit_ttl: Option<u8>,
    /// 命中的入站 SYN 的 TOS 字节（v4 新增）。
    pub hit_tos: Option<u8>,
    /// 灯塔本地源 IP（NAT 前；v4 新增）。
    pub source_ip: Option<String>,
    /// 灯塔本地源端口（NAT 前；v4 新增）。
    pub source_port: Option<u16>,
}

/// 外部地址实测探测会话元信息（`exposureFact.external_probes[]`，v4）。
#[derive(ToSchema)]
pub(crate) struct ExposureExternalProbeDoc {
    pub vantage_id: String,
    pub vantage_kind: Option<String>,
    pub lighthouse_id: Option<String>,
    pub vantage_network: Option<String>,
    pub lighthouse_label: Option<String>,
    pub observed_source_ip: Option<String>,
    pub probe_id: Option<String>,
    pub mode: Option<String>,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub coverage: ExposureCoverageDoc,
}

/// 外部地址实测的覆盖计数（读到 / 被拒 / 跳过）。
#[derive(ToSchema)]
pub(crate) struct ExposureCoverageDoc {
    pub read: u32,
    pub rejected: u32,
    pub skipped: u32,
}

/// 外部地址扫描清单的一项（`exposureFact.external_targets[]`，v4）。
#[derive(ToSchema)]
pub(crate) struct ExposureExternalTargetDoc {
    pub external_ip: String,
    pub family: String,
    pub kind: String,
    pub sharing: Option<String>,
    pub port_source: String,
    pub scan_state: Option<String>,
    pub scan_scanned_at: Option<String>,
    pub scan_expires_at: Option<String>,
    pub scan_open_ports_count: Option<u32>,
    pub scan_truncated: Option<bool>,
}

/// 外部地址实测的一条命题（`exposureFact.external_claims[]`，v4）。
#[derive(ToSchema)]
pub(crate) struct ExposureExternalClaimDoc {
    /// `proof` / `disproof` / `undecided`。
    pub verdict: String,
    pub claim: String,
    pub evidence: String,
}

/// 主机暴露面扩展事实（`wist.extfact.exposure` 入库后的最新快照）。
///
/// 只在做过 `exposure` 调查的主机上出现；未调查过时主机拓扑响应里省略该字段。
#[derive(ToSchema)]
pub(crate) struct HostExposureFactDoc {
    pub host_id: Uuid,
    pub tenant_id: Uuid,
    /// 网关管理面声明的网络暴露等级（0 互联网 / 1 办公网 / 2 开发网 / 3 生产网 / 4 机密网）；未设置时 `null`。
    pub network_exposure_level: Option<u8>,
    /// 声明映射的威胁等级：`high` / `medium` / `low` / `none` / `unknown`。
    pub threat_level: String,
    /// 主机暴露：最近一次扫描的完整监听集合。
    pub listeners: Vec<ExposureListenerDoc>,
    /// 网络暴露：灯塔 vantage 逐端口回连实测结果。
    pub reachability: Vec<ExposureReachabilityDoc>,
    /// 逐灯塔方向结论（含认领失败 / 无目标的灯塔）。
    pub reachability_directions: Vec<ExposureReachabilityDirectionDoc>,
    /// 客户外部地址可达性（v3 新增；旧事实省略）。
    pub external_reachability: Vec<ExposureExternalReachabilityDoc>,
    /// 外部地址实测探测会话元信息（v4 新增；旧事实省略）。
    pub external_probes: Vec<ExposureExternalProbeDoc>,
    /// 外部地址扫描清单（v4 新增；旧事实省略）。
    pub external_targets: Vec<ExposureExternalTargetDoc>,
    /// 外部地址实测命题（v4 新增；旧事实省略）。
    pub external_claims: Vec<ExposureExternalClaimDoc>,
    /// 调查观测时间（来源时间）。
    pub observed_at: DateTime<Utc>,
    /// 产出扩展事实的调查命令 id。
    pub command_id: String,
    pub topic: String,
    pub source_name: String,
}

#[derive(ToSchema)]
pub(crate) struct ContainerRuntimeDoc {
    pub container_id: Uuid,
    pub tenant_id: Uuid,
    pub pod_id: Option<Uuid>,
    pub host_id: Uuid,
    pub runtime_type: RuntimeTypeDoc,
    pub runtime_namespace: Option<String>,
    pub container_name: Option<String>,
    pub image_ref: Option<String>,
    pub started_at: Option<DateTime<Utc>>,
    pub last_seen_at: DateTime<Utc>,
    pub external_ref: Option<String>,
    pub pod_uid: Option<String>,
    pub pod_name: Option<String>,
    pub k8s_namespace: Option<String>,
    pub stale_at: Option<DateTime<Utc>>,
    pub ingest_scope: Option<String>,
}

#[derive(ToSchema)]
pub(crate) enum ObjectKindDoc {
    Business,
    System,
    Subsystem,
    Service,
    NetworkDomain,
    NetworkSegment,
    HostNetAssoc,
    Cluster,
    Namespace,
    Workload,
    Pod,
    Host,
    Subject,
    ServiceInstance,
    RuntimeBinding,
}

#[derive(ToSchema)]
pub(crate) enum ResponsibilityRoleDoc {
    Owner,
    Maintainer,
    Oncall,
    Security,
}

#[derive(ToSchema)]
pub(crate) struct ResponsibilityAssignmentDoc {
    pub assignment_id: Uuid,
    pub tenant_id: Uuid,
    pub subject_id: Uuid,
    pub target_kind: ObjectKindDoc,
    pub target_id: Uuid,
    pub role: ResponsibilityRoleDoc,
    pub source: String,
    pub validity: ValidityWindowDoc,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}
