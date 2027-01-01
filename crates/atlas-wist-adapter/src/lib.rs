//! `wist-agentd` 发现快照 → `atlas.in.edge.v1` 信封。
//!
//! 两个输入口：
//!
//! 1. [`envelope_from_report_json`]：读一帧 `DSNAP:` 的正文（`ReportDiscoverySnapshot` 对象）。
//!    线上路径 —— 网关的 `agent-discovery` sink 落的就是这玩意的字符串形态。
//! 2. [`envelope_from_state_dir`]：直接读 agentd 配置目录下的
//!    `state/discovery/{resources,targets,meta}.json`。离线 P0 路径，不依赖 agentd 发包。
//!
//! # 为什么不用 `wist-contracts` 的类型直接反序列化
//!
//! `wist-contracts` 的 `DiscoverySnapshot` 带 `#[serde(deny_unknown_fields)]`。这对**生产端**
//! 是对的（两侧共用的字节必须严格），对**消费端**是反的：新版 agentd 加一个字段，旧版 atlas
//! 的适配器就会把**整帧**打回，资产目录直接停更 —— 而没被消费的字段本来也不该影响结果。
//!
//! 所以这里用本地容错结构体：只声明我们真正读的字段，其余忽略。
//! 契约改了名字也不会“静默产出空结果”——每个字段都有 fixture 测试钉住。
//!
//! # 身份的两条线
//!
//! `host.id` 在 agentd 读不到 `/etc/machine-id` 时退化成 `hostname:<name>`。这种值**不是**
//! 机器强标识，只进 `external_ref`；当 `machine_id` 用会让同名不同机在中心侧合并成一台。

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 输出信封的 schema 标识。
pub const EDGE_SCHEMA: &str = "atlas.in.edge.v1";

const HOST_KIND: &str = "host";
const IFACE_KIND: &str = "network_interface";
const ADDR_KIND: &str = "ip_address";
const PROCESS_KIND: &str = "process";
const SERVICE_ENDPOINT_KIND: &str = "service_endpoint";
const CONTAINER_KIND: &str = "container";
const LIBRARY_KIND: &str = "library";
const PACKAGE_KIND: &str = "package";

/// agentd 没有真实机器标识时的 `host.id` 前缀。
const HOSTNAME_PREFIX: &str = "hostname:";

/// 当前 UTC 时间，RFC3339 微秒精度 + `Z`（与 agentd 的 `now_rfc3339()` 同形）。
pub fn now_rfc3339() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
}

// ── 错误 ────────────────────────────────────────────────────

#[derive(Debug)]
pub enum AdapterError {
    /// 读输入失败。
    Read { path: PathBuf, source: io::Error },
    /// 解析 JSON 失败。
    Parse {
        path: PathBuf,
        source: serde_json::Error,
    },
    /// 快照里没有 host 资源 —— 整份资产没有锚点，继续只会产出一堆无主的进程。
    MissingHost,
    /// report 文档里没有 `snapshot` 对象。
    MissingReportSnapshot,
    /// 两条来源都没有给出 producer（`source.producer` 是必填）。
    MissingProducer,
    /// sink 行里没有可用的 `body`（解析层就没有东西可转，不是“快照不完整”）。
    MissingSinkBody { agent_id: String },
    /// `process.pid` / `net.if.prefix` 不是数字。
    NotNumeric {
        resource_id: String,
        field: &'static str,
        value: String,
    },
    /// 写输出失败。
    Write { path: PathBuf, source: io::Error },
}

impl fmt::Display for AdapterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read { path, source } => write!(f, "read {}: {source}", path.display()),
            Self::Parse { path, source } => write!(f, "parse {}: {source}", path.display()),
            Self::MissingHost => write!(f, "snapshot has no host resource"),
            Self::MissingReportSnapshot => write!(f, "report has no snapshot object"),
            Self::MissingProducer => {
                write!(f, "report has no agent_id; pass --agent-id")
            }
            Self::MissingSinkBody { agent_id } => {
                write!(f, "sink line has no `body` field (agent_id=`{agent_id}`)")
            }
            Self::NotNumeric {
                resource_id,
                field,
                value,
            } => write!(
                f,
                "resource `{resource_id}`: `{field}` is not numeric: `{value}`"
            ),
            Self::Write { path, source } => write!(f, "write {}: {source}", path.display()),
        }
    }
}

impl std::error::Error for AdapterError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Read { source, .. } => Some(source),
            Self::Parse { source, .. } => Some(source),
            Self::Write { source, .. } => Some(source),
            _ => None,
        }
    }
}

// ── 输出：atlas.in.edge.v1 ──────────────────────────────────
//
// 字段**声明顺序即序列化顺序**。这不是洁癖：同一份快照的两次转换应该产出逐字节相同的
// JSON（可 diff、可做 golden 测试），所以顺序是契约的一部分，改动要同步改 fixture。

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeEnvelope {
    pub schema: String,
    pub source: Source,
    pub collect: Collect,
    pub payload: Payload,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub system: String,
    pub producer: String,
    pub tenant: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Collect {
    pub mode: String,
    pub snap_id: String,
    /// 快照**自己**说它是什么时候生成的。
    pub observed_at: String,
    /// **我们**收到它的时刻。两者不同：回放昨天的快照时 `observed_at` 是昨天。
    pub collected_at: String,
    pub res_ver: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Payload {
    pub hosts: Vec<Host>,
    pub interfaces: Vec<Interface>,
    pub processes: Vec<Process>,
    /// 监听端口（模型里的 `InstEp`）。
    ///
    /// **`None` 与 `Some([])` 语义不同**：前者 = 这一帧没采（旧 agentd / 探针没跑），
    /// 不能拿缺席去清扫；后者 = 采了，但这台机一个监听都没有。
    /// 判据是快照的 `origins[]` 里有没有 `probe = "endpoint"`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_endpoints: Option<Vec<ServiceEndpoint>>,
    /// 容器事实。语义与 `service_endpoints` 相同，判据是 `probe = "container"`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub containers: Option<Vec<Container>>,
    /// 治理软件（agent 侧筛过的子集）。
    ///
    /// **`None` 与 `Some([])` 语义不同**：前者 = 旧 agentd / 没采（不能清扫），
    /// 后者 = 真的一份没有（要清扫）。所以这里必须是 `Option`，不能靠空列表省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub software: Option<Vec<Software>>,
    /// 安全相关共享库（Linux `.so` 白名单）。
    ///
    /// 与 `software` 同一条语义：`None` = 这帧没采（旧 agentd / 探针不可用，不能清扫）；
    /// `Some` = 摘要明确表态采到了（`items` 可以为空，表示真的没有命中）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub libraries: Option<Libraries>,
    /// 已安装软件清单（agentd 的 `kind = "package"` 资源）。
    ///
    /// 与 `libraries` 同一条语义：`None` = 这帧没采（旧 agentd / 探针没跑，不能清扫）；
    /// `Some` = 摘要明确表态采到了（`items` 可为空）。`os` 行单独放，不当软件条目。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub packages: Option<Packages>,
}

/// 已安装软件清单：明细 + 摘要（`package.kind = "summary"`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Packages {
    pub items: Vec<InstalledPackage>,
    /// 系统版本 / 补丁水平（`package.kind = "os"`），不属于第三方产品。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os: Option<InstalledPackage>,
    /// 命中总数（含被 `listing_cap` 截断掉的部分）。
    pub count: i64,
    pub digest: String,
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listing_cap: Option<i64>,
    pub scanned: i64,
    pub filtered_out: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub whitelist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manager: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manager_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appx_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hotfix_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_status: Option<String>,
}

/// 一条已安装软件明细。字段与 agentd 的 `package.*` 属性对齐。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledPackage {
    pub name: String,
    pub kind: String,
    /// 知识库产品 id（`server-software.toml` 的 `[[products]].id`）；旧 agentd 没有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publisher: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub architecture: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_location: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature_kind: Option<String>,
}

/// 共享库扫描结果：明细 + 摘要（`library.kind = "summary"`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Libraries {
    pub items: Vec<Library>,
    /// 命中总数（含被 `listing_cap` 截断掉的部分）。
    pub count: i64,
    pub digest: String,
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listing_cap: Option<i64>,
    /// `ok` / `missing_tool` / `run_failed`。
    pub ldconfig_status: String,
    /// `ok` / `partial` / `unavailable`。
    pub proc_maps_status: String,
    /// `ok` / `missing_tool` / `unsupported` / `not_run`。
    pub package_index_status: String,
}

/// 一条共享库明细。字段与 agentd 的 `kind = "library"` 资源属性对齐。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Library {
    pub name: String,
    pub path: String,
    pub real_path: String,
    pub category: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub version_source: String,
    /// `true` / `false` / `unknown`（三态，归一化后写入）。
    pub loaded: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loaded_process_count: Option<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loaded_by: Vec<String>,
}

/// 一个部署位上的软件。字段与 `wist-contracts::discovery::GovernedSoftware` 逐字对齐。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Software {
    pub anchor_kind: String,
    pub anchor_value: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub executable: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub listeners: Vec<SoftwareListener>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub package_name: String,
    /// 规范产品 id（跨平台归一用的键；边缘的软件身份解析器给出）。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub product_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub version: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SoftwareListener {
    pub protocol: String,
    pub bind_ip: String,
    pub port: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Host {
    pub hostname: String,
    /// agentd 的 `host.id` 原值（可能是 `hostname:<name>`）。
    pub external_ref: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_id: Option<String>,
    /// 硬件 / 虚拟化层的机器 UUID：Linux `/sys/class/dmi/id/product_uuid`，
    /// macOS `IOPlatformUUID`。镜像克隆不会复制它，用来补 `machine_id` 撞车的盲区。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hardware_uuid: Option<String>,
    /// 云实例 ID：来自 agentd 从**云元数据服务**读到的 `cloud.instance_id`。
    ///
    /// 双来源归并的确定性键 —— 云 API（harvest）报的 `InstanceId` 与它相等即同一台机器。
    /// 注意属性名是点分的 `cloud.instance_id`，而 atlas 输入里叫 `cloud_instance_id`，
    /// **映射就在这一层**；两边写混不会报错，只会让归并静默失效。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_instance_id: Option<String>,
    /// 产品名（`macOS` / `Ubuntu`）。来自快照的 `os.name`。
    ///
    /// agentd 在 macOS 上特意发产品名而不是 sysinfo 的内核名（`Darwin`）—— 资产卡片
    /// 显示 `Darwin / 26.6.2` 没人看得懂。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os_name: Option<String>,
    /// 来自快照的 `os.version`。Linux 上这是**内核**版本（sysinfo 语义）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os_version: Option<String>,
    /// 来自快照的 `os.type`（`linux` / `macos` / `windows`）：机器可读的平台标识。
    ///
    /// 软件资产与共享库分平台呈现要用它；`os.name` 是产品名，不能当平台判据。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os_type: Option<String>,
    /// 来自快照的 `host.arch`（`aarch64` / `x86_64`）。包与二进制匹配靠它。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arch: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Interface {
    pub host_ref: String,
    pub name: String,
    pub addresses: Vec<Address>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mac: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Address {
    pub family: String,
    pub ip: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cidr: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gateway: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Process {
    pub pid: i64,
    pub executable_name: String,
    pub host_ref: String,
    pub observed_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
    /// 进程所属容器（采集侧 `/proc/<pid>/cgroup` 推出来的），与 `containers[].id` 同一个 id。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_id: Option<String>,
}

/// 一个正在监听的地址。
///
/// 这是**观测事实**（「这个地址上有人在听」），不是业务服务定义：进程名到服务的映射
/// 由中心侧做推断，适配器只做逐字段投影。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceEndpoint {
    pub protocol: String,
    pub address: String,
    pub port: i64,
    pub host_ref: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_id: Option<String>,
    /// 持有该 socket 的进程。Linux 上由 `/proc` 的 inode 反查，缺失时只记地址。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_executable: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_identity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding_confidence: Option<String>,
}

/// 一个观测到的容器。
///
/// 与进程一样只表达观测事实：`image` / `k8s` 都是采集侧的原文，中心侧据此建资产，
/// 不在这里做「这算哪个业务服务」的推断。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Container {
    /// 运行时自己的容器 id（`3f2c9f3c1b8e…`）。中心侧用它派生稳定资产 id。
    pub id: String,
    pub host_ref: String,
    pub observed_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `containerd` / `docker` / …，采集侧原值。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_namespace: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub k8s: Option<ContainerK8s>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerK8s {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pod_uid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pod_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_name: Option<String>,
}

// ── 输入：agentd 的快照形状（容错） ───────────────────────────────────

/// `ReportDiscoverySnapshot`（`DSNAP:` 帧正文）。
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ReportDocument {
    #[serde(default)]
    pub agent_id: Option<String>,
    #[serde(default)]
    pub snapshot_id: Option<String>,
    #[serde(default)]
    pub revision: Option<i64>,
    #[serde(default)]
    pub generated_at: Option<String>,
    #[serde(default)]
    pub reported_at: Option<String>,
    #[serde(default)]
    pub snapshot: Option<SnapshotDocument>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SnapshotDocument {
    #[serde(default)]
    pub snapshot_id: Option<String>,
    #[serde(default)]
    pub revision: Option<i64>,
    #[serde(default)]
    pub generated_at: Option<String>,
    /// 这一帧跑过的探针。中心靠它分辨「没采」与「采到了空的」。
    #[serde(default)]
    pub origins: Vec<SnapshotOrigin>,
    #[serde(default)]
    pub resources: Vec<SnapshotResource>,
    #[serde(default)]
    pub targets: Vec<SnapshotTarget>,
    /// 治理软件。旧 agentd 不带它 —— `None` = 没采，不触发清扫；`Some([])` = 真的没有。
    #[serde(default)]
    pub governed_software: Option<Vec<SnapshotGovernedSoftware>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SnapshotOrigin {
    #[serde(default)]
    pub probe: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SnapshotGovernedSoftware {
    #[serde(default)]
    pub anchor_kind: String,
    #[serde(default)]
    pub anchor_value: String,
    #[serde(default)]
    pub executable: String,
    #[serde(default)]
    pub listeners: Vec<SnapshotSoftwareListener>,
    #[serde(default)]
    pub package_name: String,
    #[serde(default)]
    pub product_id: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub roles: Vec<String>,
    #[serde(default)]
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SnapshotSoftwareListener {
    #[serde(default)]
    pub protocol: String,
    #[serde(default)]
    pub bind_ip: String,
    #[serde(default)]
    pub port: u16,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SnapshotResource {
    #[serde(default)]
    pub resource_id: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub attributes: BTreeMap<String, Value>,
    #[serde(default)]
    pub discovered_at: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SnapshotTarget {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub resource_ref: String,
    #[serde(default)]
    pub execution_hints: BTreeMap<String, Value>,
}

/// `state/discovery/meta.json`（`DiscoveryCacheMeta` 的容错投影）。
#[derive(Debug, Clone, Default, Deserialize)]
struct CacheMeta {
    #[serde(default)]
    snapshot_id: Option<String>,
    #[serde(default)]
    revision: Option<i64>,
    #[serde(default)]
    generated_at: Option<String>,
    #[serde(default)]
    origins: Vec<SnapshotOrigin>,
}

/// 信封里与「这份快照是谁、什么时候」有关的输入。
#[derive(Debug, Clone, Copy)]
pub struct SnapshotMeta<'a> {
    pub producer: &'a str,
    pub tenant: &'a str,
    pub env: Option<&'a str>,
    pub snapshot_id: &'a str,
    pub revision: i64,
    pub generated_at: &'a str,
    pub collected_at: &'a str,
}

// ── 转换 ────────────────────────────────────────────────────

/// 这一帧跑过某个探针吗？`origins[]` 只记**成功产出**的探针，所以它是能力信号。
fn probe_ran(origins: &[SnapshotOrigin], probe: &str) -> bool {
    origins.iter().any(|origin| origin.probe == probe)
}

/// 治理软件 → 适配器输出行。只做形状搬运：**不在这里二次筛选**（筛选已经在边缘完成）。
fn build_software(rows: &[SnapshotGovernedSoftware]) -> Vec<Software> {
    rows.iter()
        .filter(|row| !row.anchor_kind.trim().is_empty() && !row.anchor_value.trim().is_empty())
        .map(|row| Software {
            anchor_kind: row.anchor_kind.clone(),
            anchor_value: row.anchor_value.clone(),
            executable: row.executable.clone(),
            listeners: row
                .listeners
                .iter()
                .filter(|listener| listener.port > 0)
                .map(|listener| SoftwareListener {
                    protocol: listener.protocol.clone(),
                    bind_ip: listener.bind_ip.clone(),
                    port: listener.port,
                })
                .collect(),
            package_name: row.package_name.clone(),
            product_id: row.product_id.clone(),
            version: row.version.clone(),
            source: row.source.clone(),
            roles: row.roles.clone(),
            reasons: row.reasons.clone(),
        })
        .collect()
}

/// 共享库资源 → 适配器输出。
///
/// 只有在快照里看到**摘要**（`library.kind = "summary"` 且带 count/digest）时才返回
/// `Some`：两个来源都没成时 agentd 不产摘要，这时任何“空列表”都不能触发清扫。
/// 摘要资源本身不进 `items`（否则中心会把它当成一条库）。
fn build_libraries(resources: &[SnapshotResource]) -> Option<Libraries> {
    let mut items = Vec::new();
    let mut summary: Option<Libraries> = None;

    for resource in resources
        .iter()
        .filter(|resource| resource.kind == LIBRARY_KIND)
    {
        let attrs = &resource.attributes;
        let is_summary = attr(attrs, "library.kind").as_deref() == Some("summary")
            || attr(attrs, "library.summary_kind").is_some();
        if is_summary {
            let Some(count) = attr(attrs, "library.count")
                .and_then(|value| value.trim().parse::<i64>().ok())
                .filter(|count| *count >= 0)
            else {
                continue;
            };
            let Some(digest) = attr(attrs, "library.digest") else {
                continue;
            };
            summary = Some(Libraries {
                items: Vec::new(),
                count,
                digest,
                truncated: attr_flag(attrs, "library.truncated").unwrap_or(false),
                listing_cap: attr_opt_i64(attrs, "library.listing_cap"),
                ldconfig_status: attr(attrs, "library.ldconfig_status")
                    .unwrap_or_else(|| "unknown".to_string()),
                proc_maps_status: attr(attrs, "library.proc_maps_status")
                    .unwrap_or_else(|| "unknown".to_string()),
                package_index_status: attr(attrs, "library.package_index_status")
                    .unwrap_or_else(|| "unknown".to_string()),
            });
            continue;
        }

        let Some(name) = attr(attrs, "library.name") else {
            continue;
        };
        let Some(path) = attr(attrs, "library.path") else {
            continue;
        };
        let real_path = attr(attrs, "library.real_path").unwrap_or_else(|| path.clone());
        let category = attr(attrs, "library.category").unwrap_or_else(|| "unknown".to_string());
        let version_source =
            attr(attrs, "library.version_source").unwrap_or_else(|| "unknown".to_string());
        // 三态：只有明确写 true/false（含 JSON bool，大小写不敏感）才认；
        // 缺省或别的值一律 unknown，不猜 false。
        let loaded = match attrs.get("library.loaded") {
            Some(Value::Bool(true)) => "true",
            Some(Value::Bool(false)) => "false",
            Some(Value::String(value)) => match value.trim().to_ascii_lowercase().as_str() {
                "true" => "true",
                "false" => "false",
                _ => "unknown",
            },
            _ => "unknown",
        }
        .to_string();
        let loaded_by = attr(attrs, "library.loaded_by")
            .map(|raw| {
                raw.split(',')
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        items.push(Library {
            name: name.trim().to_string(),
            path: path.trim().to_string(),
            real_path: real_path.trim().to_string(),
            category: category.trim().to_string(),
            arch: attr(attrs, "library.arch"),
            size_bytes: attr_opt_i64(attrs, "library.size_bytes"),
            package_name: attr(attrs, "library.package_name"),
            version: attr(attrs, "library.version"),
            version_source: version_source.trim().to_string(),
            loaded,
            loaded_process_count: attr_opt_i64(attrs, "library.loaded_process_count"),
            loaded_by,
        });
    }

    let mut summary = summary?;
    summary.items = items;
    Some(summary)
}

/// 已安装软件清单资源 → 适配器输出。
///
/// 与 [`build_libraries`] 同一条语义：只有看到摘要（`package.kind = "summary"` 且带
/// count/digest）才返回 `Some`，否则不能拿空列表去清扫。摘要不是软件条目；
/// `package.kind = "os"` 单独放 `os`，其余进 `items`。
fn build_packages(resources: &[SnapshotResource]) -> Option<Packages> {
    let mut items = Vec::new();
    let mut os: Option<InstalledPackage> = None;
    let mut summary: Option<Packages> = None;

    for resource in resources
        .iter()
        .filter(|resource| resource.kind == PACKAGE_KIND)
    {
        let attrs = &resource.attributes;
        let raw_kind = attr(attrs, "package.kind").unwrap_or_default();
        let kind = raw_kind.trim();
        let is_summary = kind == "summary" || attr(attrs, "package.summary_kind").is_some();
        if is_summary {
            let Some(count) = attr(attrs, "package.count")
                .and_then(|value| value.trim().parse::<i64>().ok())
                .filter(|count| *count >= 0)
            else {
                continue;
            };
            let Some(digest) = attr(attrs, "package.digest") else {
                continue;
            };
            summary = Some(Packages {
                items: Vec::new(),
                os: None,
                count,
                digest,
                truncated: attr_flag(attrs, "package.truncated").unwrap_or(false),
                listing_cap: attr_opt_i64(attrs, "package.listing_cap"),
                scanned: attr_opt_i64(attrs, "package.scanned").unwrap_or(count),
                filtered_out: attr_opt_i64(attrs, "package.filtered_out").unwrap_or(0),
                whitelist: attr(attrs, "package.whitelist"),
                manager: attr(attrs, "package.manager"),
                manager_status: attr(attrs, "package.manager_status"),
                appx_status: attr(attrs, "package.appx_status"),
                hotfix_status: attr(attrs, "package.hotfix_status"),
                service_status: attr(attrs, "package.service_status"),
                process_status: attr(attrs, "package.process_status"),
            });
            continue;
        }

        let Some(name) = attr(attrs, "package.name") else {
            continue;
        };
        let package = InstalledPackage {
            name: name.trim().to_string(),
            kind: if kind.is_empty() {
                "unknown".to_string()
            } else {
                kind.to_string()
            },
            product_id: attr(attrs, "package.product_id"),
            category: attr(attrs, "package.category"),
            version: attr(attrs, "package.version"),
            source: attr(attrs, "package.source"),
            publisher: attr(attrs, "package.publisher"),
            architecture: attr(attrs, "package.architecture"),
            install_date: attr(attrs, "package.install_date"),
            install_location: attr(attrs, "package.install_location"),
            signature_kind: attr(attrs, "package.signature_kind"),
        };
        if package.kind == "os" {
            // 系统行只放 `os`，重复的 os 资源不能漏进第三方软件明细。
            if os.is_none() {
                os = Some(package);
            }
            continue;
        }
        items.push(package);
    }

    let mut summary = summary?;
    summary.items = items;
    summary.os = os;
    Some(summary)
}

fn attr_flag(map: &BTreeMap<String, Value>, key: &str) -> Option<bool> {
    match map.get(key)? {
        Value::Bool(value) => Some(*value),
        Value::String(value) => match value.trim().to_ascii_lowercase().as_str() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

fn attr_opt_i64(map: &BTreeMap<String, Value>, key: &str) -> Option<i64> {
    attr(map, key).and_then(|value| value.trim().parse::<i64>().ok())
}

/// 把一份快照的资源与目标列表转成 `atlas.in.edge.v1` 信封。
pub fn build_envelope(
    resources: &[SnapshotResource],
    targets: &[SnapshotTarget],
    origins: &[SnapshotOrigin],
    governed_software: Option<&[SnapshotGovernedSoftware]>,
    meta: SnapshotMeta<'_>,
) -> Result<EdgeEnvelope, AdapterError> {
    let (host, host_name, machine_id) = build_host(resources)?;
    let interfaces = build_interfaces(resources, &host_name, machine_id.as_deref())?;
    let processes = build_processes(
        resources,
        targets,
        &host_name,
        machine_id.as_deref(),
        meta.generated_at,
    )?;
    // 「采到了空的」与「没采」必须能在 wire 上分开：前者要触发中心清洗，后者不能。
    // 判据是这一帧的探针清单（`origins[].probe`）—— 探针没跑时连 origin 都不会有。
    let service_endpoints = if probe_ran(origins, "endpoint") {
        Some(build_service_endpoints(
            resources,
            &host_name,
            machine_id.as_deref(),
            meta.generated_at,
        )?)
    } else {
        None
    };
    let containers = probe_ran(origins, "container").then(|| {
        build_containers(
            resources,
            &host_name,
            machine_id.as_deref(),
            meta.generated_at,
        )
    });
    let software = governed_software.map(build_software);
    let libraries = build_libraries(resources);
    let packages = build_packages(resources);

    Ok(EdgeEnvelope {
        schema: EDGE_SCHEMA.to_string(),
        source: Source {
            system: "wist".to_string(),
            producer: meta.producer.to_string(),
            tenant: meta.tenant.to_string(),
            env: meta.env.map(str::to_string),
        },
        collect: Collect {
            mode: "snapshot".to_string(),
            snap_id: meta.snapshot_id.to_string(),
            observed_at: meta.generated_at.to_string(),
            collected_at: meta.collected_at.to_string(),
            res_ver: meta.revision.to_string(),
        },
        payload: Payload {
            hosts: vec![host],
            interfaces,
            processes,
            service_endpoints,
            containers,
            software,
            libraries,
            packages,
        },
    })
}

/// 解析一帧 `DSNAP:` 正文并转换。`agent_id` 为空时用快照自带的。
pub fn envelope_from_report_json(
    json: &str,
    agent_id: Option<&str>,
    tenant: &str,
    env: Option<&str>,
) -> Result<EdgeEnvelope, AdapterError> {
    let path = PathBuf::from("<report>");
    let report: ReportDocument =
        serde_json::from_str(json).map_err(|source| AdapterError::Parse {
            path: path.clone(),
            source,
        })?;
    envelope_from_report(&report, agent_id, tenant, env)
}

/// 网关 `agent-discovery` sink 落下的一行（wparse 的 OML 信封）→ `atlas.in.edge.v1`。
///
/// 和 [`envelope_from_report_json`] 的区别只在一层：那里的输入是 `DSNAP:` 帧的**裸正文**，
/// 而 sink 行把正文又套了一层 JSON 字符串（`body` 字段）。多出来的信封字段
/// （`category` / `biz` / `sink` / `wp_oml_name`）是给网关排查用的，转换不需要。
///
/// 字段取舍：
/// - `producer` 优先用正文里的 `agent_id`，缺失时才用行上的（两者本应一致）；
/// - `env` 优先用调用方给的 `env`，否则用行上的 —— CLI 的显式配置比部署默认值可信。
pub fn envelope_from_sink_line(
    line: &str,
    tenant: &str,
    env_override: Option<&str>,
) -> Result<EdgeEnvelope, AdapterError> {
    let path = PathBuf::from("<sink-line>");
    let row: SinkLine = serde_json::from_str(line).map_err(|source| AdapterError::Parse {
        path: path.clone(),
        source,
    })?;

    let body = row
        .body
        .as_deref()
        .filter(|body| !body.trim().is_empty())
        .ok_or(AdapterError::MissingSinkBody {
            agent_id: row.agent_id.clone().unwrap_or_default(),
        })?;

    let env = env_override
        .map(str::to_string)
        .or_else(|| row.env.filter(|value| !value.trim().is_empty()));

    envelope_from_report_json(body, row.agent_id.as_deref(), tenant, env.as_deref())
}

/// `agent-discovery.jsonl` 的一行。只声明我们看的字段，其余忽略。
#[derive(Debug, Clone, Default, Deserialize)]
struct SinkLine {
    #[serde(default)]
    agent_id: Option<String>,
    /// `ReportDiscoverySnapshot` 的 JSON，**以字符串形式**嵌在行里。
    #[serde(default)]
    body: Option<String>,
    /// wparse 的部署环境（如 `dev`）。
    #[serde(default)]
    env: Option<String>,
}

/// 同 [`envelope_from_report_json`]，但输入是已解析的文档。
pub fn envelope_from_report(
    report: &ReportDocument,
    agent_id: Option<&str>,
    tenant: &str,
    env: Option<&str>,
) -> Result<EdgeEnvelope, AdapterError> {
    let snapshot = report
        .snapshot
        .as_ref()
        .ok_or(AdapterError::MissingReportSnapshot)?;

    let producer = agent_id
        .map(str::to_string)
        .or_else(|| report.agent_id.clone())
        .filter(|value| !value.trim().is_empty())
        .ok_or(AdapterError::MissingProducer)?;

    let fallback_now = now_rfc3339();
    let collected_at = non_empty(&report.reported_at).unwrap_or(&fallback_now);

    build_envelope(
        &snapshot.resources,
        &snapshot.targets,
        &snapshot.origins,
        snapshot.governed_software.as_deref(),
        SnapshotMeta {
            producer: &producer,
            tenant,
            env,
            snapshot_id: snapshot
                .snapshot_id
                .as_deref()
                .or(report.snapshot_id.as_deref())
                .unwrap_or_default(),
            revision: snapshot.revision.or(report.revision).unwrap_or(0),
            generated_at: snapshot
                .generated_at
                .as_deref()
                .or(report.generated_at.as_deref())
                .unwrap_or(&fallback_now),
            collected_at,
        },
    )
}

/// 读 agentd 配置目录下的 `state/discovery/`。
///
/// `state_dir` 传 agentd 的 **state 根**（即包含 `discovery/` 的那一层）。
pub fn envelope_from_state_dir(
    state_dir: &Path,
    agent_id: &str,
    tenant: &str,
    env: Option<&str>,
) -> Result<EdgeEnvelope, AdapterError> {
    let discovery = state_dir.join("discovery");
    let resources: Vec<SnapshotResource> = read_json(&discovery.join("resources.json"))?;
    let targets: Vec<SnapshotTarget> = read_json(&discovery.join("targets.json"))?;
    let meta: CacheMeta = read_json(&discovery.join("meta.json"))?;

    let fallback_now = now_rfc3339();
    build_envelope(
        &resources,
        &targets,
        &meta.origins,
        None,
        SnapshotMeta {
            producer: agent_id,
            tenant,
            env,
            snapshot_id: meta.snapshot_id.as_deref().unwrap_or_default(),
            revision: meta.revision.unwrap_or(0),
            generated_at: meta.generated_at.as_deref().unwrap_or(&fallback_now),
            collected_at: &fallback_now,
        },
    )
}

// ── 各部分 ─────────────────────────────────────────────────

fn build_host(
    resources: &[SnapshotResource],
) -> Result<(Host, String, Option<String>), AdapterError> {
    let resource = resources
        .iter()
        .find(|resource| resource.kind == HOST_KIND)
        .ok_or(AdapterError::MissingHost)?;

    let host_id =
        attr(&resource.attributes, "host.id").unwrap_or_else(|| resource.resource_id.clone());
    let host_name = attr(&resource.attributes, "host.name").unwrap_or_else(|| {
        host_id
            .strip_prefix(HOSTNAME_PREFIX)
            .unwrap_or(&host_id)
            .to_string()
    });
    let machine_id = is_real_machine_id(&host_id).then(|| host_id.clone());
    let hardware_uuid = attr(&resource.attributes, "host.hardware_uuid");

    // `os.*` 是后加的：老快照没有这几个键，所以是可选的，不能因为缺失就判坏。
    let os_name = attr(&resource.attributes, "os.name");
    let os_version = attr(&resource.attributes, "os.version");
    let os_type = attr(&resource.attributes, "os.type");
    let arch = attr(&resource.attributes, "host.arch");
    // 只有装了新版本 agentd 且在云上才有；老快照/IDC 机器是 None。
    let cloud_instance_id = attr(&resource.attributes, "cloud.instance_id");

    let host = Host {
        hostname: host_name.clone(),
        external_ref: host_id,
        machine_id: machine_id.clone(),
        hardware_uuid,
        cloud_instance_id,
        os_name,
        os_version,
        os_type,
        arch,
    };
    Ok((host, host_name, machine_id))
}

fn build_interfaces(
    resources: &[SnapshotResource],
    host_name: &str,
    machine_id: Option<&str>,
) -> Result<Vec<Interface>, AdapterError> {
    // 有序去重：同名网卡后者覆盖前者，但位置保持首次出现的位置
    // （与 Python dict 的语义一致；网卡数是个位到十位数，线性扫描够用，不值得引入 IndexMap）。
    let mut interfaces: Vec<(String, Interface)> = Vec::new();

    for resource in resources
        .iter()
        .filter(|resource| resource.kind == IFACE_KIND)
    {
        let Some(name) = attr(&resource.attributes, "net.if.name") else {
            continue;
        };
        let interface = Interface {
            host_ref: host_name.to_string(),
            name: name.clone(),
            addresses: Vec::new(),
            machine_id: machine_id.map(str::to_string),
            mac: attr(&resource.attributes, "net.if.mac"),
        };
        upsert(&mut interfaces, name, interface);
    }

    for resource in resources
        .iter()
        .filter(|resource| resource.kind == ADDR_KIND)
    {
        let Some(name) = attr(&resource.attributes, "net.if.name") else {
            continue;
        };
        if !meaningful_address(&resource.attributes) {
            continue;
        }
        let ip = attr(&resource.attributes, "net.if.addr").unwrap_or_default();

        let position = match interfaces
            .iter()
            .position(|(existing, _)| *existing == name)
        {
            Some(position) => position,
            None => {
                // 探针可能只产出 ip_address（没有单独的 network_interface 资源）。
                interfaces.push((
                    name.clone(),
                    Interface {
                        host_ref: host_name.to_string(),
                        name: name.clone(),
                        addresses: Vec::new(),
                        machine_id: machine_id.map(str::to_string),
                        mac: None,
                    },
                ));
                interfaces.len() - 1
            }
        };

        let prefix = match attr(&resource.attributes, "net.if.prefix") {
            Some(raw) => Some(
                raw.trim()
                    .parse::<i64>()
                    .map_err(|_| AdapterError::NotNumeric {
                        resource_id: resource.resource_id.clone(),
                        field: "net.if.prefix",
                        value: raw,
                    })?,
            ),
            None => None,
        };
        let address = Address {
            family: if ip.contains(':') { "ipv6" } else { "ipv4" }.to_string(),
            ip,
            prefix,
            cidr: attr(&resource.attributes, "net.if.cidr"),
            gateway: attr(&resource.attributes, "net.if.gateway"),
        };
        interfaces[position].1.addresses.push(address);
    }

    Ok(interfaces
        .into_iter()
        .map(|(_, interface)| interface)
        .filter(|interface| !interface.addresses.is_empty())
        .collect())
}

fn build_processes(
    resources: &[SnapshotResource],
    targets: &[SnapshotTarget],
    host_name: &str,
    machine_id: Option<&str>,
    generated_at: &str,
) -> Result<Vec<Process>, AdapterError> {
    // `process.identity` **不在** resource attributes 里 —— 它在 `targets[].execution_hints`。
    // 只读 resource 会让同 pid 的复用进程互相覆盖。
    let identity_by_ref: BTreeMap<&str, String> = targets
        .iter()
        .filter(|target| target.kind == PROCESS_KIND)
        .filter_map(|target| {
            let identity = attr(&target.execution_hints, "process.identity")?;
            Some((target.resource_ref.as_str(), identity))
        })
        .collect();

    let mut processes: Vec<((i64, String), Process)> = Vec::new();

    for resource in resources
        .iter()
        .filter(|resource| resource.kind == PROCESS_KIND)
    {
        let (Some(pid_raw), Some(executable)) = (
            attr(&resource.attributes, "process.pid"),
            attr(&resource.attributes, "process.executable.name"),
        ) else {
            continue;
        };
        let pid = pid_raw
            .trim()
            .parse::<i64>()
            .map_err(|_| AdapterError::NotNumeric {
                resource_id: resource.resource_id.clone(),
                field: "process.pid",
                value: pid_raw.clone(),
            })?;

        let identity = identity_by_ref.get(resource.resource_id.as_str()).cloned();
        // 没写 discovered_at 时退回快照的 generated_at：进程的观测时刻不能是空串，
        // 否则中心侧按 `observed_at` 排序时这条会排到最前。
        let observed_at = if resource.discovered_at.trim().is_empty() {
            generated_at.to_string()
        } else {
            resource.discovered_at.clone()
        };

        let key = (pid, identity.clone().unwrap_or_default());
        let process = Process {
            pid,
            executable_name: executable,
            host_ref: host_name.to_string(),
            observed_at,
            machine_id: machine_id.map(str::to_string),
            identity,
            container_id: attr(&resource.attributes, "container.id"),
        };
        upsert(&mut processes, key, process);
    }

    let mut processes: Vec<Process> = processes.into_iter().map(|(_, p)| p).collect();
    processes.sort_by(|left, right| {
        left.pid
            .cmp(&right.pid)
            .then_with(|| left.executable_name.cmp(&right.executable_name))
    });
    Ok(processes)
}

/// 把 `service_endpoint` 资源投影成 payload 里的 `service_endpoints[]`。
///
/// 不做「端口值不值得收」的过滤：`127.0.0.1:5432` 和 `0.0.0.0:22` 是两件完全不同的事
/// （只对本机开放 vs 对外暴露），保留下来才能区分「暴露面」与「内部依赖」。
fn build_service_endpoints(
    resources: &[SnapshotResource],
    host_name: &str,
    machine_id: Option<&str>,
    generated_at: &str,
) -> Result<Vec<ServiceEndpoint>, AdapterError> {
    // 去重键带上容器 id：多 netns 扫描后，两台容器可以监听同一个 (addr, port)，
    // 拿不到 pid 时不能再按「同主机同端口」合成一条。
    let mut endpoints: Vec<((String, String, i64, i64, String), ServiceEndpoint)> = Vec::new();

    for resource in resources
        .iter()
        .filter(|resource| resource.kind == SERVICE_ENDPOINT_KIND)
    {
        let (Some(protocol), Some(address), Some(port_raw)) = (
            attr(&resource.attributes, "endpoint.protocol"),
            attr(&resource.attributes, "endpoint.bind.ip"),
            attr(&resource.attributes, "endpoint.bind.port"),
        ) else {
            continue;
        };
        let port = port_raw
            .trim()
            .parse::<i64>()
            .map_err(|_| AdapterError::NotNumeric {
                resource_id: resource.resource_id.clone(),
                field: "endpoint.bind.port",
                value: port_raw.clone(),
            })?;

        // pid 解析不出来就当没拿到：监听地址本身仍是有用的事实，
        // 不值得为一个坏 pid 把整个端口丢掉。
        let pid = attr(&resource.attributes, "process.pid")
            .and_then(|raw| raw.trim().parse::<i64>().ok());

        let observed_at = if resource.discovered_at.trim().is_empty() {
            generated_at.to_string()
        } else {
            resource.discovered_at.clone()
        };

        let protocol = protocol.to_ascii_lowercase();
        let container_id = attr(&resource.attributes, "container.id");
        let endpoint = ServiceEndpoint {
            protocol: protocol.clone(),
            address: address.clone(),
            port,
            host_ref: host_name.to_string(),
            observed_at: Some(observed_at),
            machine_id: machine_id.map(str::to_string),
            pid,
            process_executable: attr(&resource.attributes, "process.executable.name"),
            process_identity: attr(&resource.attributes, "process.identity"),
            container_id: container_id.clone(),
            binding_confidence: attr(&resource.attributes, "runtime.binding.confidence"),
        };

        // 同一个 (proto, addr, port, pid) 在快照里可能重复（tcp/tcp6 两表都能看到），
        // 去重后再写库，否则中心侧的 stable uuid 会一直撞同一行。
        // key 用已归一化的 protocol：`TCP` 与 `tcp` 是同一个 socket。
        // 容器 id 也进 key：不同 netns 里同端口的两条记录不是同一个 socket。
        let key = (
            protocol,
            address,
            port,
            pid.unwrap_or(-1),
            container_id.unwrap_or_default(),
        );
        upsert(&mut endpoints, key, endpoint);
    }

    let mut endpoints: Vec<ServiceEndpoint> = endpoints.into_iter().map(|(_, e)| e).collect();
    endpoints.sort_by(|left, right| {
        left.port
            .cmp(&right.port)
            .then_with(|| left.protocol.cmp(&right.protocol))
            .then_with(|| left.address.cmp(&right.address))
    });
    Ok(endpoints)
}

/// 把 `container` 资源投影成 payload 里的 `containers[]`。
///
/// 不返回 `Result`：容器缺字段最多是少一条资产，不值得让整份快照失败；
/// 没 id 的容器连身份都没有，直接跳过。
fn build_containers(
    resources: &[SnapshotResource],
    host_name: &str,
    machine_id: Option<&str>,
    generated_at: &str,
) -> Vec<Container> {
    let mut containers: Vec<Container> = Vec::new();

    for resource in resources
        .iter()
        .filter(|resource| resource.kind == CONTAINER_KIND)
    {
        let Some(id) = attr(&resource.attributes, "container.id") else {
            continue;
        };
        // 顺序与 payload 字段对齐（id 唯一，不需要额外的去重 key）。
        if containers.iter().any(|item| item.id == id) {
            continue;
        }

        let observed_at = if resource.discovered_at.trim().is_empty() {
            generated_at.to_string()
        } else {
            resource.discovered_at.clone()
        };

        // K8s 线索只在真拿到时才输出：全空的 `k8s: {}` 会让下游以为这是 K8s 容器。
        let k8s = ContainerK8s {
            namespace: attr(&resource.attributes, "k8s.namespace.name"),
            pod_uid: attr(&resource.attributes, "k8s.pod.uid"),
            pod_name: attr(&resource.attributes, "k8s.pod.name"),
            container_name: attr(&resource.attributes, "k8s.container.name"),
        };
        let has_k8s = k8s.namespace.is_some()
            || k8s.pod_uid.is_some()
            || k8s.pod_name.is_some()
            || k8s.container_name.is_some();

        containers.push(Container {
            id,
            host_ref: host_name.to_string(),
            observed_at,
            machine_id: machine_id.map(str::to_string),
            name: attr(&resource.attributes, "container.name"),
            runtime: attr(&resource.attributes, "container.runtime"),
            runtime_namespace: attr(&resource.attributes, "container.runtime.namespace"),
            image: attr(&resource.attributes, "container.image"),
            k8s: has_k8s.then_some(k8s),
        });
    }

    containers.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then_with(|| left.id.cmp(&right.id))
    });
    containers
}

/// 这个地址值不值得进资产目录。
///
/// 回环、链路本地、`169.254/16` 都不表达拓扑关系：留着只会让中心侧多出一堆
/// 「每台机都有一个 127.0.0.1」的噪声边。前缀比较统一转小写 —— IPv6 十六进制
/// 在不同探针上大小写不一致，`FE80:` 和 `fe80:` 是同一个东西。
fn meaningful_address(attributes: &BTreeMap<String, Value>) -> bool {
    let Some(ip) = attr(attributes, "net.if.addr") else {
        return false;
    };
    if matches!(
        attr(attributes, "net.if.addr.scope").as_deref(),
        Some("link_local") | Some("host")
    ) {
        return false;
    }
    let lowered = ip.to_ascii_lowercase();
    !(lowered.starts_with("127.")
        || lowered == "::1"
        || lowered.starts_with("fe80:")
        || lowered.starts_with("169.254."))
}

fn is_real_machine_id(host_id: &str) -> bool {
    !host_id.is_empty() && !host_id.starts_with(HOSTNAME_PREFIX)
}

/// 读一个属性值。契约里 attributes 是 `String -> String`，但数字也收 ——
/// 生产端把 pid 写成 `1` 而不是 `"1"` 是常见手误，为这个把整帧打回不值得。
fn attr(map: &BTreeMap<String, Value>, key: &str) -> Option<String> {
    match map.get(key)? {
        Value::String(value) if !value.trim().is_empty() => Some(value.clone()),
        Value::Number(value) => Some(value.to_string()),
        _ => None,
    }
}

fn non_empty(value: &Option<String>) -> Option<&str> {
    value.as_deref().map(str::trim).filter(|v| !v.is_empty())
}

fn upsert<K: PartialEq, V>(items: &mut Vec<(K, V)>, key: K, value: V) {
    match items.iter_mut().find(|(existing, _)| *existing == key) {
        Some(slot) => slot.1 = value,
        None => items.push((key, value)),
    }
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T, AdapterError> {
    let raw = fs::read_to_string(path).map_err(|source| AdapterError::Read {
        path: path.to_path_buf(),
        source,
    })?;
    serde_json::from_str(&raw).map_err(|source| AdapterError::Parse {
        path: path.to_path_buf(),
        source,
    })
}

#[cfg(test)]
mod tests;
