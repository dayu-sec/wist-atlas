use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Confidence, ObservedAt, TenantId, ValidityWindow};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum AgentHealth {
    Healthy,
    Degraded,
    Protect,
    Unavailable,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum RuntimeType {
    Containerd,
    Docker,
    CriO,
    Process,
    /// 采集侧报了一个我们不认识的运行时（podman、自定义 root、k3s 的变体…）。
    /// 归成 `Process` 会在卡片上写一个错的运行时，不如承认「不知道」。
    Unknown,
}

impl RuntimeType {
    /// 把采集侧的运行时字符串（`containerd` / `docker` / `cri-o`）归一化成枚举。
    pub fn from_reported(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "containerd" => RuntimeType::Containerd,
            "docker" => RuntimeType::Docker,
            "cri-o" | "crio" | "cri_o" => RuntimeType::CriO,
            "process" => RuntimeType::Process,
            _ => RuntimeType::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum RuntimeObjectType {
    Process,
    Container,
    Pod,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum BindingScope {
    Declared,
    Observed,
    Inferred,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum BindingEvidenceType {
    ExternalId,
    Label,
    Annotation,
    WorkloadRef,
    ProcessFingerprint,
    RuntimeMetadata,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HostRuntimeState {
    pub host_id: Uuid,
    pub observed_at: ObservedAt,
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
    pub agent_health: AgentHealth,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ServiceInstance {
    pub instance_id: Uuid,
    pub tenant_id: TenantId,
    pub service_id: Uuid,
    pub workload_id: Option<Uuid>,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    pub last_seen_at: DateTime<Utc>,
}

/// 某个服务实例的「当前监听地址」快照。
///
/// 没有归到 `ServiceInstance` 上是因为地址会随重建/重启变化，而且一个实例常有多个
/// 监听地址；用 `valid_to` 关闭旧行保存历史，才能回答「它当时监听在哪」。
/// 归属关系（主机/进程）由 `ServiceInstance` → `RuntimeBinding` 表达，这里不冗余。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InstanceEndpoint {
    pub endpoint_id: Uuid,
    pub tenant_id: TenantId,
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ContainerRuntime {
    pub container_id: Uuid,
    pub tenant_id: TenantId,
    pub pod_id: Option<Uuid>,
    pub host_id: Uuid,
    pub runtime_type: RuntimeType,
    pub runtime_namespace: Option<String>,
    pub container_name: Option<String>,
    pub image_ref: Option<String>,
    pub started_at: Option<DateTime<Utc>>,
    pub last_seen_at: DateTime<Utc>,
    /// 采集侧的容器 id 原值（`3f2c9f3c1b8e…`），排查时要能对回运行时自己的 id。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_ref: Option<String>,
    /// K8s 线索原样保留：现在还没有 pod 目录可以关联，但丢了它就再也拿不回来了。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pod_uid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pod_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub k8s_namespace: Option<String>,
    /// 第一次发现这个容器从**这个生产者**的完整快照里消失的时刻；`None` = 仍存在。
    ///
    /// 与进程同一套语义：容器被删了不删行，`stale_at` 保留首次消失时间，
    /// 否则「上周这台机跑过哪些容器」就答不了。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_at: Option<DateTime<Utc>>,
    /// 归属的快照作用域 `schema:system:producer:tenant:env`，清扫只在同作用域内比对。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ingest_scope: Option<String>,
}

/// 执行账号（调查扩展事实提供）。
///
/// `kind` 是闭集：`unix-uid`（`id` 是十进制 uid）或 `windows-sid`（`id` 是 SID）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProcessAccount {
    pub kind: String,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProcessRuntimeState {
    pub process_id: Uuid,
    pub tenant_id: TenantId,
    pub host_id: Uuid,
    pub container_id: Option<Uuid>,
    pub external_ref: Option<String>,
    pub pid: i32,
    pub executable: String,
    /// 发现通道给的进程身份令牌（`linux_proc_start:...` / `ps_lstart:...` /
    /// `windows_create_time:...`）。扩展事实按 `(tenant, host, pid, identity)` 匹配。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
    pub command_line: Option<String>,
    pub process_state: Option<String>,
    pub memory_rss_kib: Option<i64>,
    pub started_at: DateTime<Utc>,
    pub observed_at: ObservedAt,
    /// 第一次发现这个进程从**这个生产者**的完整快照里消失的时刻；`None` = 仍存活。
    ///
    /// 进程是 pid 复用 + 稳定 `process_id`（`machine:pid:identity`）+ upsert 写入的，
    /// 所以不标 stale 的话，退出的进程会永久停在目录里，状态还停在退出前的那个值。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_at: Option<DateTime<Utc>>,
    /// 归属的快照作用域 `schema:system:producer:tenant:env`。
    ///
    /// 没有它就回答不了「哪些进程属于这份快照」—— 只按 host 划会把同一台主机上
    /// 其它生产者（如容器采集器）报的进程一起标 stale。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ingest_scope: Option<String>,
    /// 以下字段是**查询时从 `process_extended_fact` 合并的投影**，不落
    /// `process_runtime_state` 表（避免被下一轮 discovery 快照覆盖）。存储层写进程
    /// 记录时保持 `None`；只在读模型响应里出现。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ppid: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<ProcessAccount>,
    /// 进程真实启动时间（扩展事实的 `start_time`，UTC）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_time: Option<DateTime<Utc>>,
    /// 扩展事实的观测时刻（来源时间）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extended_fact_observed_at: Option<DateTime<Utc>>,
    /// 产出扩展事实的调查命令 id（可反查 evidence 报告）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extended_fact_command_id: Option<String>,
}

/// 暴露面威胁等级闭集（与 `wist.extfact.exposure` 同口径）。
pub const EXPOSURE_THREAT_LEVELS: &[&str] = &["high", "medium", "low", "none", "unknown"];
/// 监听 `bind_scope` 闭集。
pub const EXPOSURE_BIND_SCOPES: &[&str] = &["all", "specific", "loopback"];
/// 可达性测量结果闭集。
pub const EXPOSURE_REACHABILITY_OUTCOMES: &[&str] =
    &["reachable", "refused", "timeout", "unreachable", "unknown"];
/// 出口归属判定闭集。
pub const EXPOSURE_EGRESS_ATTRIBUTIONS: &[&str] = &[
    "direct_interface",
    "verified_path",
    "reachable_but_unauthenticated",
    "egress_only",
];
/// 路径绑定结果闭集。
pub const EXPOSURE_BINDING_OUTCOMES: &[&str] = &[
    "verified",
    "unauthenticated",
    "unreachable",
    "timeout",
    "unsupported",
];

/// 与灯塔所在网络的方向结论闭集（与 `wist.extfact.exposure/v2` 同口径）。
pub const EXPOSURE_DIRECTION_VERDICTS: &[&str] = &[
    "bidirectional",
    "outbound_only",
    "outbound_partial_inbound",
    "outbound_inbound_unconfirmed",
    "outbound_inbound_unmeasured",
    "outbound_blocked",
    "outbound_tls_failed",
    "unknown",
];
/// 灯塔认领失败分类闭集（与报告 `class=` 同口径）。
pub const EXPOSURE_FAILURE_CLASSES: &[&str] = &[
    "config",
    "dns",
    "connect",
    "timeout",
    "tls",
    "http_rejected",
    "response",
    "other",
];

/// 外部地址类型闭集（与 `wist.extfact.exposure/v3` 同口径）。
pub const EXPOSURE_EXTERNAL_ADDRESS_KINDS: &[&str] = &[
    "eip",
    "wan_ip",
    "eni_public_ip",
    "nat_public_ip",
    "load_balancer_vip",
    "unknown",
];
/// 共享属性闭集。
pub const EXPOSURE_ADDRESS_SHARING_VALUES: &[&str] = &["dedicated", "shared", "unknown"];
/// 外部目标端口来源闭集。
pub const EXPOSURE_PORT_SOURCES: &[&str] = &["atlas_hint", "scan_cache", "scan_fresh"];
/// 外部端口扫描状态闭集。
pub const EXPOSURE_SCAN_STATES: &[&str] = &["cache_hit", "scanned", "partial", "failed", "pending"];
/// 外部目标终止归属判定闭集。
pub const EXPOSURE_TERMINATED_AT_HOST_VALUES: &[&str] =
    &["confirmed", "unconfirmed", "not_exposed"];
/// 本机入站观测固定 token（命中时用 `syn_from_<src_ip>:<src_port>` 前缀）。
pub const EXPOSURE_LOCAL_INBOUND_SYN_PREFIX: &str = "syn_from_";
pub const EXPOSURE_LOCAL_INBOUND_TOKENS: &[&str] = &["not_observed", "unavailable"];
/// 外部目标入站 SYN 的归属依据闭集（与报告 `inbound_match` 同口径）。
pub const EXPOSURE_INBOUND_MATCH_VALUES: &[&str] = &["source_tuple", "probe_marker", "legacy"];
/// 灯塔外部地址探测模式闭集（`ProbeResult.mode`）。
pub const EXPOSURE_PROBE_MODES: &[&str] = &["existing_listener", "test_listener"];
/// 外部地址实测命题判定闭集（`proof` / `disproof` / `undecided`）。
pub const EXPOSURE_CLAIM_VERDICTS: &[&str] = &["proof", "disproof", "undecided"];

/// 网关声明的网络暴露等级（0..=4）→ 威胁等级（声明映射，不是实测判定）。
pub fn exposure_threat_level(level: Option<u8>) -> &'static str {
    match level {
        Some(0) => "high",
        Some(1) => "medium",
        Some(2) | Some(3) => "low",
        Some(4) => "none",
        _ => "unknown",
    }
}

/// 主机暴露面扩展事实的一条监听记录（`wist.extfact.exposure/v1` 的 `listeners[]`）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExposureListenerFact {
    /// `tcp` / `tcp6` / `udp` / `udp6`（平台原生协议名）。
    pub proto: String,
    /// 绑定地址（`0.0.0.0` / `::` / 具体 IP）。
    pub address: String,
    pub port: u16,
    /// `all` / `specific` / `loopback`。
    pub bind_scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uid: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pids: Vec<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub process_names: Vec<String>,
}

/// 主机暴露面扩展事实的一条可达性实测（vantage × 协议/地址族/端口）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExposureReachabilityFact {
    /// 灯塔 vantage 标识（`internet` / `internal-<gateway_id>`）。
    pub vantage_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vantage_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lighthouse_id: Option<String>,
    pub proto: String,
    pub family: String,
    pub port: u16,
    /// `reachable` / `refused` / `timeout` / `unreachable` / `unknown`。
    pub outcome: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_source_ip: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub egress_attribution: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding_outcome: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding_port: Option<u16>,
    /// 灯塔侧所在网段（如 `10.168.0.0/24`）；未上报时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vantage_network: Option<String>,
    /// 与灯塔所在网络的方向结论 token。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<String>,
}

/// 逐灯塔的方向结论（含认领失败 / 无目标等无逐端口行的灯塔）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExposureReachabilityDirectionFact {
    pub vantage_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vantage_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lighthouse_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vantage_network: Option<String>,
    pub direction: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_source_ip: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding_outcome: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding_port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_class: Option<String>,
}

/// 外部地址可达性实测事实（v3 新增；vantage × 外部 IP:端口）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExposureExternalReachabilityFact {
    pub vantage_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vantage_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lighthouse_id: Option<String>,
    pub external_ip: String,
    pub family: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharing: Option<String>,
    pub proto: String,
    pub port: u16,
    pub outcome: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_port: Option<u16>,
    pub terminated_at_host: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_inbound: Option<String>,
    pub port_source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan_state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan_expires_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_source_ip: Option<String>,
    /// 本机入站 SYN 的归属依据（见 `EXPOSURE_INBOUND_MATCH_VALUES`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inbound_match: Option<String>,
    /// 探测信标基准 TTL（灯塔下发）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marker_ttl: Option<u8>,
    /// 探测信标基准 TOS 字节（DSCP 位于高 6 位）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marker_tos: Option<u8>,
    /// 命中的入站 SYN 与信标 TTL 的跳数差（1..=64）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marker_hops: Option<u8>,
    /// DSCP 被中间设备清零、退回 TTL 信标归属。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dscp_cleared: Option<bool>,
    /// 存在多条候选或与其它目标共享入站 SYN，无法唯一归属。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inbound_ambiguous: Option<bool>,
    /// 本次探测耗时（毫秒；v4 新增）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u64>,
    /// 本目标探测窗口开始（RFC3339 UTC；v4 新增）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    /// 本目标探测窗口结束（RFC3339 UTC；v4 新增）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    /// 命中的入站 SYN 的 TTL（v4 新增）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hit_ttl: Option<u8>,
    /// 命中的入站 SYN 的 TOS 字节（DSCP 位于高 6 位；v4 新增）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hit_tos: Option<u8>,
    /// 灯塔本地源 IP（NAT 前；v4 新增）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_ip: Option<String>,
    /// 灯塔本地源端口（NAT 前；v4 新增）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_port: Option<u16>,
}

/// 外部地址实测探测会话元信息（v4 新增；每台灯塔一条）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExposureExternalProbeFact {
    pub vantage_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vantage_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lighthouse_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vantage_network: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lighthouse_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_source_ip: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    pub coverage: ExposureCoverageFact,
}

/// 外部地址实测的摹盖计数（读到 / 被拒 / 跳过）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExposureCoverageFact {
    pub read: u32,
    pub rejected: u32,
    pub skipped: u32,
}

/// 外部地址清单的一项（v4 新增；地址粒度，含 0 开放端口被跳过的地址）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExposureExternalTargetFact {
    pub external_ip: String,
    pub family: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharing: Option<String>,
    pub port_source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan_state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan_scanned_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan_expires_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan_open_ports_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan_truncated: Option<bool>,
}

/// 外部地址实测的一条命题（v4 新增；证明 / 证伪 / 未决）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExposureExternalClaimFact {
    pub verdict: String,
    pub claim: String,
    pub evidence: String,
}

/// 主机暴露面扩展事实（存 `host_exposure_extended_fact` 表）。
///
/// 与 `wist.extfact.exposure/v4` 一一对应：暴露面调查完成时产出，按 `(tenant, host)`
/// 只保留最新一份；不新建主机、不参与 presence / `stale_at` 清扫。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostExposureExtendedFact {
    pub host_id: Uuid,
    pub tenant_id: TenantId,
    /// 网关管理面声明的网络暴露等级（0..=3）；未设置时为 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_exposure_level: Option<u8>,
    /// 声明映射的威胁等级（`high` / `medium` / `low` / `none` / `unknown`）。
    pub threat_level: String,
    /// 主机暴露：本次扫描的完整监听集合。
    pub listeners: Vec<ExposureListenerFact>,
    /// 网络暴露：灯塔 vantage 逐端口回连实测结果。
    pub reachability: Vec<ExposureReachabilityFact>,
    /// 逐灯塔方向结论（含认领失败等无逐端口行的灯塔）；空时省略。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reachability_directions: Vec<ExposureReachabilityDirectionFact>,
    /// 客户外部地址可达性（v3）；空时省略。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub external_reachability: Vec<ExposureExternalReachabilityFact>,
    /// 外部地址实测探测会话元信息（v4）；空时省略。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub external_probes: Vec<ExposureExternalProbeFact>,
    /// 外部地址清单（v4）；空时省略。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub external_targets: Vec<ExposureExternalTargetFact>,
    /// 外部地址实测命题（v4）；空时省略。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub external_claims: Vec<ExposureExternalClaimFact>,
    pub observed_at: ObservedAt,
    pub command_id: String,
    pub topic: String,
    /// 数据面来源（envelope 的 `source.system:source.producer`）。
    pub source_name: String,
}

/// 进程调查扩展事实（存 `process_extended_fact` 表）。
///
/// 与 `wist.extfact.process/v1` 一一对应：调查任务完成时产出，只 enrich 已存在的
/// discovery 进程，不参与 presence / `stale_at` 清扫。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProcessExtendedFact {
    /// 被 enrich 的 discovery 进程（稳定 id）。
    pub process_id: Uuid,
    pub tenant_id: TenantId,
    pub host_id: Uuid,
    pub pid: i32,
    pub identity: String,
    pub executable: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ppid: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<ProcessAccount>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_time: Option<DateTime<Utc>>,
    pub observed_at: ObservedAt,
    pub command_id: String,
    pub topic: String,
    /// 数据面来源（envelope 的 `source.system:source.producer`）。
    pub source_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RuntimeBinding {
    pub binding_id: Uuid,
    pub instance_id: Uuid,
    pub object_type: RuntimeObjectType,
    pub object_id: Uuid,
    pub scope: BindingScope,
    pub confidence: Confidence,
    pub source: String,
    pub validity: ValidityWindow,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RuntimeBindingEvidence {
    pub evidence_id: Uuid,
    pub binding_id: Uuid,
    pub evidence_type: BindingEvidenceType,
    pub evidence_value: String,
    pub score: Option<i32>,
    pub observed_at: Option<ObservedAt>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkloadPodMembership {
    pub membership_id: Uuid,
    pub workload_id: Uuid,
    pub pod_id: Uuid,
    pub validity: ValidityWindow,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PodPlacement {
    pub placement_id: Uuid,
    pub pod_id: Uuid,
    pub host_id: Uuid,
    pub validity: ValidityWindow,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exposure_threat_level_mapping_matches_contract_levels() {
        assert_eq!(exposure_threat_level(Some(0)), "high");
        assert_eq!(exposure_threat_level(Some(1)), "medium");
        assert_eq!(exposure_threat_level(Some(2)), "low");
        assert_eq!(exposure_threat_level(Some(3)), "low");
        assert_eq!(exposure_threat_level(Some(4)), "none");
        assert_eq!(exposure_threat_level(None), "unknown");
        assert_eq!(exposure_threat_level(Some(5)), "unknown");
    }

    #[test]
    fn exposure_direction_and_failure_closed_sets_match_wire_vocabulary() {
        assert_eq!(
            EXPOSURE_DIRECTION_VERDICTS,
            &[
                "bidirectional",
                "outbound_only",
                "outbound_partial_inbound",
                "outbound_inbound_unconfirmed",
                "outbound_inbound_unmeasured",
                "outbound_blocked",
                "outbound_tls_failed",
                "unknown",
            ]
        );
        assert_eq!(
            EXPOSURE_FAILURE_CLASSES,
            &[
                "config",
                "dns",
                "connect",
                "timeout",
                "tls",
                "http_rejected",
                "response",
                "other",
            ]
        );
    }
}
