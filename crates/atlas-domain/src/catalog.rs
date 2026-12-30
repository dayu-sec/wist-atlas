use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{EnvironmentId, TenantId, ValidityWindow};

/// 网卡的「层级」：它表达的是哪一层网络的连接关系。
///
/// 现场把三层网络混在一张拓扑里：兜底域看起来有十几个「子网」，其实九个是容器运行时
/// 自己造的二层桥（`docker0` / `br-*`），两个是 VPN overlay（`wt0`）—— 它们都不是
/// 这台机在物理 / 云上网络里的位置。
#[derive(
    Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash,
)]
#[serde(rename_all = "snake_case")]
pub enum NetworkLayer {
    /// 主机在物理 / 云上网络里的位置（`eth0` / `en0` / `bond0` …）。
    #[default]
    Physical,
    /// 容器 / 虚机运行时造的二层桥（`docker0` / `br-<id>` / `cni0` / `nerdctl0` /
    /// `safeline-*` / `virbr*` …）。
    Container,
    /// 隧道 / VPN（`wt0` / `wg0` / `tun*` / `tailscale*` / `vxlan*` …）。
    Overlay,
}

impl NetworkLayer {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Physical => "physical",
            Self::Container => "container",
            Self::Overlay => "overlay",
        }
    }
}

impl std::str::FromStr for NetworkLayer {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "physical" => Ok(Self::Physical),
            "container" => Ok(Self::Container),
            "overlay" => Ok(Self::Overlay),
            _ => Err(()),
        }
    }
}

/// 按网卡名判断它属于哪一层。`None` = **不是这台机的网络位置**，连段都不该建。
///
/// 为什么 `None` 只留给「每端点噪声」：`veth*` / `cali*` / `kube-ipvs0` 这类一台机
/// 几十上百条，进了任何一层都是噪声；而 `docker0` / `br-*` / `wt0` 是真实的网络，
/// 只是不属于物理层 —— 要存下来、分层看。
///
/// `lo` / `lo0` 也返回 `None`：回环不是网络位置。
pub fn classify_interface(name: &str) -> Option<NetworkLayer> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    if matches!(name, "lo" | "lo0") {
        return None;
    }
    // 每端点噪声：不进任何层。
    const PER_ENDPOINT: &[&str] = &["veth", "cali", "flannel", "kube-", "dummy", "vnet"];
    if PER_ENDPOINT.iter().any(|prefix| name.starts_with(prefix)) {
        return None;
    }
    // 容器 / 虚机网桥。`br-<12 位 hex>` 是 docker-compose 建的网络；`br0` 不一样，
    // 它是宿主机桥接物理网的网桥，算物理层。
    if name == "docker0" || name == "cni0" || name == "cbr0" || name == "podman0" {
        return Some(NetworkLayer::Container);
    }
    if name.starts_with("nerdctl") || name.starts_with("safeline-") || name.starts_with("virbr") {
        return Some(NetworkLayer::Container);
    }
    if let Some(suffix) = name.strip_prefix("br-") {
        if suffix.len() == 12 && suffix.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some(NetworkLayer::Container);
        }
        // `br-` 但不是 docker 的命名（`br-eth0` 这种）：当物理桥处理。
        return Some(NetworkLayer::Physical);
    }
    // 隧道 / VPN。
    const OVERLAY: &[&str] = &[
        "tun",
        "tap",
        "tunl",
        "ip6tnl",
        "wg",
        "wt",
        "tailscale",
        "zt",
        "vxlan",
        "gretap",
    ];
    if OVERLAY.iter().any(|prefix| name.starts_with(prefix)) {
        return Some(NetworkLayer::Overlay);
    }
    Some(NetworkLayer::Physical)
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum ServiceBoundary {
    Internal,
    External,
    Partner,
    Saas,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum ServiceType {
    Application,
    Data,
    Platform,
    Shared,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum WorkloadKind {
    Deployment,
    StatefulSet,
    DaemonSet,
    Job,
    CronJob,
    BareProcess,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum SubjectType {
    User,
    Team,
    Rotation,
    ServiceAccount,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum NetworkDomainKind {
    Lan,
    Wan,
    Vpc,
    Vnet,
    Vlan,
    Overlay,
    Unknown,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum AddressFamily {
    Ipv4,
    Ipv6,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BusinessDomain {
    pub business_id: Uuid,
    pub tenant_id: TenantId,
    pub name: String,
    pub description: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SystemBoundary {
    pub system_id: Uuid,
    pub tenant_id: TenantId,
    pub business_id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Subsystem {
    pub subsystem_id: Uuid,
    pub tenant_id: TenantId,
    pub system_id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ServiceEntity {
    pub service_id: Uuid,
    pub tenant_id: TenantId,
    pub business_id: Option<Uuid>,
    pub system_id: Option<Uuid>,
    pub subsystem_id: Option<Uuid>,
    pub name: String,
    pub namespace: Option<String>,
    pub service_type: ServiceType,
    pub boundary: ServiceBoundary,
    pub provider: Option<String>,
    pub external_ref: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClusterInventory {
    pub cluster_id: Uuid,
    pub tenant_id: TenantId,
    pub environment_id: Option<EnvironmentId>,
    pub name: String,
    pub provider: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NamespaceInventory {
    pub namespace_id: Uuid,
    pub tenant_id: TenantId,
    pub cluster_id: Uuid,
    pub name: String,
    pub environment_id: Option<EnvironmentId>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkloadEntity {
    pub workload_id: Uuid,
    pub tenant_id: TenantId,
    pub cluster_id: Uuid,
    pub namespace_id: Uuid,
    pub service_id: Option<Uuid>,
    pub kind: WorkloadKind,
    pub name: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PodInventory {
    pub pod_id: Uuid,
    pub tenant_id: TenantId,
    pub cluster_id: Uuid,
    pub namespace_id: Uuid,
    pub workload_id: Option<Uuid>,
    pub pod_uid: String,
    pub pod_name: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostInventory {
    pub host_id: Uuid,
    pub tenant_id: TenantId,
    pub environment_id: Option<EnvironmentId>,
    pub host_name: String,
    pub machine_id: Option<String>,
    /// 云实例 ID（`InstanceId`）：**跨来源归并键**。
    ///
    /// agentd 从云元数据服务读到自己的 `instance-id`，云 API（wist-harvest）直接给
    /// `InstanceId`。两者相等即同一台机器 —— 这是双来源合并里唯一确定性的证据。
    ///
    /// 与 `machine_id` 分开存：`machine_id` 是**机器自证**（`/etc/machine-id`），
    /// 一台云主机两个都有，用哪个都能对上；混成一个字段会让"云上改了实例"与
    /// "机器重装系统"看起来是同一件事。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_instance_id: Option<String>,
    /// 硬件 / 虚拟化层的机器 UUID（Linux `/sys/class/dmi/id/product_uuid`，
    /// macOS `IOPlatformUUID`）。
    ///
    /// 与 `machine_id` 的区别：`machine_id` 是**系统自证**（`/etc/machine-id`），
    /// 用镜像克隆出来的机器会带着同一份；`hardware_uuid` 由虚拟化 / 硬件分配，
    /// 克隆不会复用。三个身份一起存（`cloud_instance_id` / `hardware_uuid` / `machine_id`），
    /// 归并按「云实例 → 硬件 → 系统 → 主机名」的强度顺序，任何一层撞车都能被更强的证据拆开。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hardware_uuid: Option<String>,
    /// 云端权威来源对该资产的**账号归属**（`vendor:account`，过渡期用采集器声明的账号键）。
    ///
    /// 这是退役判定的作用域：只有本账号的完整快照里没它，才说明它在这个账号下不存在。
    ///
    /// 与 `ingest_scope` 的区别：后者是「最后谁写过」，会随 agentd / 云侧来回翻转；
    /// 这个是**资产属性**，不随采集顺序变化 —— 一台装了 agent 的云主机靠它才能被云侧判死。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_account: Option<String>,
    pub os_name: Option<String>,
    pub os_version: Option<String>,
    /// 平台标识（agentd 快照 `os.type`：`linux` / `macos` / `windows`）。
    ///
    /// 软件资产与安全相关共享库“分平台呈现”的维度：`os_name` 是产品名
    /// （`Ubuntu` / `macOS`），云侧给的还可能是带版本的营销名，不能当平台判据。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os_type: Option<String>,
    /// CPU 架构（`aarch64` / `x86_64`）。与事实摘要的 `arch` 同一取值（`std::env::consts::ARCH`）。
    ///
    /// 包/二进制匹配、漏洞影响面都靠它：只知道「一台 macOS 26.6.2 的机器」分不出
    /// 该发 arm64 还是 x86_64 的东西。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arch: Option<String>,
    /// 云侧观测到的属性（多 IP / 地域 / 规格 / 标签 …）。
    ///
    /// `None` = 这一行从没被云资产快照观测过（纯端侧 IDC 主机）。云侧属性
    /// 只由云快照写，端侧快照不会把它擦掉；字段清单见 [`HostCloudAttributes`]。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud: Option<HostCloudAttributes>,
    pub created_at: DateTime<Utc>,
    /// 最近一次被**任一来源**看到的时刻。每次出现都刷新。
    ///
    /// 这是「可达性」的唯一事实来源。注意它**不表达存在性**：这个值停在三天前
    /// 只说明三天没有观测，机器可能是关机、agent 停了、网不通 —— 三者在这里是同一件事。
    pub last_inventory_at: DateTime<Utc>,
    /// 首次判定**退役**（云上确认销毁）的时刻；`None` = 仍存在。
    ///
    /// 与进程的 stale **不是同一个判据**，而且比它严得多：进程是「某来源报的这份列表里
    /// 没有它」，主机是「账号级完整快照连续多轮都没有它」。**端侧缺席永远不写这个字段** ——
    /// 采集不到只说明观测不到，不说明机器不存在。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_at: Option<DateTime<Utc>>,
    /// 连续多少份**声明账号级完整**的快照里没出现它。出现即清零；达到阈值才写 `stale_at`。
    ///
    /// 不完整的轮次既不加也不清零：它不被当作一份快照。
    #[serde(default)]
    pub miss_count: i64,
    /// 归属的快照作用域 `schema:system:producer:tenant:env`（见 `ProcessRuntimeState::ingest_scope`）。
    ///
    /// 主机退役**已经不看它了**（那是「最后谁写过」，会被 agentd 每 5 分钟覆盖一次，
    /// 真正的判据是 `cloud_account`）。保留它只为诊断：能回答「这一行最后一次是谁写的」。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ingest_scope: Option<String>,
}

/// 主机 ↔ 端侧 agent id 的对应关系。
///
/// 单独一张表而不是挂在 `HostInventory` 上：`ingest_scope` 是「最后谁写过」，
/// 云侧快照会把它盖掉；agent id 是**身份**，不能被云侧写入清空。
/// 一台主机历史上可能换过 agent（重装 / 重注册），所以保留多行。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostAgentIdentity {
    pub tenant_id: TenantId,
    pub host_id: Uuid,
    pub agent_id: String,
    pub first_seen_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
}

/// 云侧观测到的主机属性。
///
/// 这一组字段只由云资产快照（`wist-harvest` → `atlas.in.inventory.v1`）写：
/// 端侧 agentd 不知道 `InstanceId` 之外的地域 / 规格 / 计费信息，也不该替它猜。
/// 因此挂在 `HostInventory.cloud` 上、允许整体缺席，而不是和身份字段混在一起。
///
/// 单位约定：
/// - `memory_mib` 是 **MiB**（腾讯云 `Memory` 是 GiB，适配层负责 ×1024）；
/// - `cpu_core_num` 是云侧 `CPU` / `CoreCount` 原值；拿不到就是 `None`，**不用 0 表示未知**。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostCloudAttributes {
    /// 全部内网地址（多网卡）。空 = 本帧确认没有 / 没观测到。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub private_ips: Vec<String>,
    /// 实例的普通公网地址（WanIP）。
    ///
    /// 口径：可独立申请 / 解绑的 EIP 由 `ElasticIp` 资产行表达，适配层会从
    /// `PublicIpAddresses` 里剔除同快照的 EIP 地址；这里只保留 WanIP。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub public_ips: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ipv6_addresses: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone: Option<String>,
    /// 主机主网卡的 VPC 外部 ID（`VpcId`）。子网已经由 `HostNetAssoc` 表达。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vpc_external_ref: Option<String>,
    /// 云侧 CPU 原值。**不可跨云比较**：腾讯云 `CPU` 是 vCPU 数，AWS
    /// `CpuOptions.CoreCount` 是物理核数；两者单位不同，跨云汇总前必须由消费侧先归一。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_core_num: Option<i64>,
    /// 内存容量（MiB）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_mib: Option<i64>,
    /// 云安全组 ID。只有 ID，没有规则，也没有 ENI 维度。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub security_group_ids: Vec<String>,
    /// 云标签。`None` = 本帧没观测；`Some([])` = 确认没有标签。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<CloudTag>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charge_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_external_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
}

impl HostCloudAttributes {
    /// 这份观测有没有任何值。空结构不覆盖已有数据（端侧候选走这条）。
    pub fn is_empty(&self) -> bool {
        self.private_ips.is_empty()
            && self.public_ips.is_empty()
            && self.ipv6_addresses.is_empty()
            && self.region.is_none()
            && self.region_name.is_none()
            && self.zone.is_none()
            && self.vpc_external_ref.is_none()
            && self.cpu_core_num.is_none()
            && self.memory_mib.is_none()
            && self.security_group_ids.is_empty()
            && self.tags.is_none()
            && self.charge_type.is_none()
            && self.project_external_ref.is_none()
            && self.project_name.is_none()
    }

    /// 用本帧的云观测合并旧值。
    ///
    /// 列表按「本帧为准」替换（云主机行总是带 `private_ips` / `public_ips` / `ipv6` /
    /// `security_group_ids`）；`tags` 只有本帧真的观测了（`Some`）才替换，避免采集器
    /// 某轮没带 tags 就把已有标签擦掉。
    pub fn merge_from(&mut self, observed: &Self) {
        self.private_ips = observed.private_ips.clone();
        self.public_ips = observed.public_ips.clone();
        self.ipv6_addresses = observed.ipv6_addresses.clone();
        self.security_group_ids = observed.security_group_ids.clone();
        if observed.region.is_some() {
            self.region = observed.region.clone();
        }
        if observed.region_name.is_some() {
            self.region_name = observed.region_name.clone();
        }
        if observed.zone.is_some() {
            self.zone = observed.zone.clone();
        }
        if observed.vpc_external_ref.is_some() {
            self.vpc_external_ref = observed.vpc_external_ref.clone();
        }
        if observed.cpu_core_num.is_some() {
            self.cpu_core_num = observed.cpu_core_num;
        }
        if observed.memory_mib.is_some() {
            self.memory_mib = observed.memory_mib;
        }
        if observed.tags.is_some() {
            self.tags = observed.tags.clone();
        }
        if observed.charge_type.is_some() {
            self.charge_type = observed.charge_type.clone();
        }
        if observed.project_external_ref.is_some() {
            self.project_external_ref = observed.project_external_ref.clone();
        }
        if observed.project_name.is_some() {
            self.project_name = observed.project_name.clone();
        }
    }
}

/// 云标签（`Key` / `Value` 的归一形态）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CloudTag {
    pub key: String,
    #[serde(default)]
    pub value: String,
}

/// 主机「最近还有没有被任何来源看到」的派生状态。
///
/// **与存在性正交**：关机、agent 停止上报、网络不通在 atlas 侧是同一件事 —— 没有新观测。
/// 三者都不说明机器不存在，所以 `Silent` 不能让主机从资产目录里消失，只能让界面显示
/// 「最近没有上报」。要判断它还在不在，得看权威来源（云账号完整快照）有没有它。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObservationState {
    /// 最近一个上报周期内见过。
    Live,
    /// 超过一个上报周期，但还在一天之内。
    Quiet,
    /// 超过一天没有新观测。**不代表不存在**，只是没有证据说明它还在。
    Silent,
}

impl ObservationState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Quiet => "quiet",
            Self::Silent => "silent",
        }
    }
}

/// `Live` 的窗口：要容得下最快来源的一个上报周期（agentd 默认 5 分钟）。
///
/// 注意：只由云 API 采集的主机（没有装 agent）每 6 小时才刷新一次 `last_inventory_at`，
/// 所以它们几乎总会落在 `Quiet` —— 这是**预期**，不是告警。要判断这类机器在不在，
/// 看的是云侧完整快照有没有它（见 `stale_at`），而不是可达性标签。
pub const OBSERVATION_LIVE_SECONDS: i64 = 10 * 60;
/// `Quiet` 的窗口：一天。超过它就只剩历史观测，不能再声称「现在还看得到」。
pub const OBSERVATION_QUIET_SECONDS: i64 = 24 * 60 * 60;

/// 判定「长期无任何来源观测」的宽限，用于列出**退役候选**。
///
/// 取 3 天是为了和云侧自动退役的轮次对齐（`HOST_RETIRE_AFTER_COMPLETE_SNAPSHOTS = 3`）：
/// 云采集每天一轮，3 天就是「连续三份完整快照都没看到它」—— 自动退役与人工候选
/// 用同一把尺子，不会出现「系统认为没了、页面还觉得正常」的分叉。
///
/// 判据仍然是「有没有新观测」：agent 和云采集谁活着都会刷新 `last_inventory_at`，
/// 所以这个值长期不动 == 两个来源都没有。它只用于**列出候选**，是否退役仍由人确认。
pub const UNOBSERVED_RETIRE_AFTER_SECONDS: i64 = 3 * 24 * 60 * 60;

impl HostInventory {
    /// 按 `last_inventory_at` 算可达性。未来时间戳（时钟偏差）按 `Live` 处理 ——
    /// 宁可说「刚看到」也不要因为时钟把一台正常上报的机器标成 `Silent`。
    pub fn observation_state(&self, now: DateTime<Utc>) -> ObservationState {
        let age = (now - self.last_inventory_at).num_seconds();
        if age <= OBSERVATION_LIVE_SECONDS {
            ObservationState::Live
        } else if age <= OBSERVATION_QUIET_SECONDS {
            ObservationState::Quiet
        } else {
            ObservationState::Silent
        }
    }

    /// 既不在 agent 上报的数据里、也不在云资产数据里 —— 退役候选。
    ///
    /// 只要求「未退役 + 很久没被任何来源刷新」。不在这里判断「有没有 agent」：
    /// 两个来源任一生效都会推 `last_inventory_at`，长期不动就已经涵盖了两者都缺席；
    /// 反过来，纯云采集的主机没有 agent 但每天都会被刷新，不应该被列进来。
    pub fn is_unobserved(&self, now: DateTime<Utc>) -> bool {
        self.stale_at.is_none()
            && (now - self.last_inventory_at).num_seconds() >= UNOBSERVED_RETIRE_AFTER_SECONDS
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NetworkDomain {
    pub network_domain_id: Uuid,
    pub tenant_id: TenantId,
    pub environment_id: Option<EnvironmentId>,
    /// 云侧 ID（`VpcId`）。**名字不是身份**：腾讯云每个地域都送建 `Default-VPC`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_ref: Option<String>,
    pub name: String,
    pub kind: NetworkDomainKind,
    /// 地址空间（`10.0.0.0/16`）。VPC 的核心属性：不做目录就回答不了「谁和谁同一个地址空间」。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cidr: Option<String>,
    /// 云侧地域（VPC 是地域级资源）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_name: Option<String>,
    /// 云标签。`None` = 本帧未观测；`Some([])` = 确认没有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<CloudTag>>,
    pub description: Option<String>,
    /// 云端账号归属（退役判定的作用域）。端侧来源没有它。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_account: Option<String>,
    /// 首次判定云上已删除的时刻。**缺席永不写它**。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub miss_count: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ingest_scope: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NetworkSegment {
    pub network_segment_id: Uuid,
    pub tenant_id: TenantId,
    pub network_domain_id: Option<Uuid>,
    pub environment_id: Option<EnvironmentId>,
    /// 云侧 ID（`SubnetId`）。子网名在不同 VPC 之间可以重复。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_ref: Option<String>,
    pub name: String,
    pub cidr: Option<String>,
    pub gateway_ip: Option<String>,
    pub address_family: AddressFamily,
    /// 子网所在云地域 / 可用区。VPC 没有 `zone`，子网才有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone: Option<String>,
    /// 云侧路由表 ID（单值）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_table_id: Option<String>,
    /// 云侧网络 ACL ID（单值）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_acl_id: Option<String>,
    /// 云标签。`None` = 本帧未观测；`Some([])` = 确认没有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<CloudTag>>,
    /// 云端账号归属（退役判定的作用域）。端侧来源没有它。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_account: Option<String>,
    /// 首次判定云上已删除的时刻。**缺席永不写它**。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub miss_count: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ingest_scope: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostNetAssoc {
    pub assoc_id: Uuid,
    pub tenant_id: TenantId,
    pub host_id: Uuid,
    pub network_segment_id: Uuid,
    pub ip_addr: String,
    pub iface_name: Option<String>,
    /// 这条关联属于哪一层网络（见 [`NetworkLayer`]）。拓扑图默认只画物理层。
    #[serde(default)]
    pub layer: NetworkLayer,
    /// 云 ENI 来源（§5.4.1）；`HostNetAssoc` 仍是主机接入关系的唯一权威。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_interface_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_interface_external_ref: Option<String>,
    pub validity: ValidityWindow,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl HostNetAssoc {
    pub fn network_interface_id(&self) -> Option<Uuid> {
        self.network_interface_id
    }
}

/// 公网 IP（`ElasticIp` 台账）：**EIP 与普通公网 IP（WanIP）都在这张台账里**，
/// 用 `address_type` 区分；公网 IP 列表接口一起返回，不停过滤 WanIP。
///
/// **它是一类资产，不是主机的一个字段**：云上可以先申请、后绑定、解绑后仍保留，
/// 甚至换一台机器绑同一个地址；反过来机器下线了 EIP 还在。所以它有独立的生命周期、
/// 独立的计费（闲置也计费）和独立的归集（属于账号/项目，不属于某台机）。
/// WanIP 虽然跟实例生命周期走，但采集侧同样能拿到地址 ID 与绑定实例，
/// 因此也按同一张台账落行；生命周期差异靠 `address_type` 表达。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ElasticIp {
    pub elastic_ip_id: Uuid,
    pub tenant_id: TenantId,
    pub environment_id: Option<EnvironmentId>,
    /// 云侧地址 ID（腾讯云 `AddressId`）：重新绑定/换机器都不变，是稳定键。
    pub external_ref: String,
    /// 地址本身（IPv4 字符串）。
    pub address: String,
    pub status: ElasticIpStatus,
    /// 公网地址类型：`EIP` / `WanIP`。
    ///
    /// 台账同时收两种公网 IP（靠 `address_type` 区分），不再过滤 WanIP。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address_type: Option<ElasticIpAddressType>,
    /// 资源地域（EIP 是地域级，没有可用区）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    /// 运营商 / 线路（如 `BGP`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// 计费方式（`TRAFFIC_POSTPAID_BY_HOUR` 等）。闲置也计费，成本域要用。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charge_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bandwidth_mbps: Option<i64>,
    /// 云端账号归属（与主机同一个键）：退役判定的作用域。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_account: Option<String>,
    /// 当前绑定（没绑 = `None`）。
    ///
    /// 只存**当前**绑定：主机下线了 EIP 还在（所以要独立对象），但“上个月绑在谁身上”
    /// 这类历史要单独建绑定表才能回答 —— 现在没消费方，不提前拆。
    /// 真要做时：`ElasticIpBinding` 加 `valid_from/valid_to`，这张表变“当前态”。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding: Option<ElasticIpBinding>,
    pub created_at: DateTime<Utc>,
    /// 最近一次被看到的时刻（可达性，与存在性无关）。
    pub last_inventory_at: DateTime<Utc>,
    /// 首次判定释放（云上确认不存在）的时刻。**端侧缺席永不写它**。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub miss_count: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ingest_scope: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ElasticIpStatus {
    /// 已绑定到某个目标（实例 / NAT / 负载均衡）。
    Bound,
    /// 已申请但没绑（照样计费，成本治理最关心这个状态）。
    Unbound,
    Unknown,
}

impl ElasticIpStatus {
    /// 从云侧 `AddressStatus`（`BIND` / `UNBIND` …）归一化。认不出来就 `Unknown`，
    /// 不要猜成 `Unbound` —— 那会让「闲置 IP」这件事凭空多出几个假信号。
    pub fn from_reported(value: &str) -> Self {
        match value.trim().to_ascii_uppercase().as_str() {
            "BIND" | "BOUND" => Self::Bound,
            "UNBIND" | "UNBOUND" => Self::Unbound,
            _ => Self::Unknown,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bound => "bound",
            Self::Unbound => "unbound",
            Self::Unknown => "unknown",
        }
    }
}

/// 公网地址类型。
///
/// 采集侧同时收 EIP 和 WanIP（普通公网 IP）：两者生命周期不同，
/// 台账里必须能区分，不能混成一个「公网地址」。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ElasticIpAddressType {
    /// 弹性公网 IP：可独立申请 / 解绑 / 换绑。
    Eip,
    /// 普通公网 IP：随实例生命周期。
    WanIp,
    /// 云侧报了类型但认不出来。
    Unknown,
}

impl ElasticIpAddressType {
    pub fn from_reported(value: &str) -> Self {
        match value.trim().to_ascii_uppercase().as_str() {
            "EIP" | "ELASTIC_IP" => Self::Eip,
            "WANIP" | "WAN_IP" | "WAN" => Self::WanIp,
            _ => Self::Unknown,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Eip => "eip",
            Self::WanIp => "wan_ip",
            Self::Unknown => "unknown",
        }
    }
}

/// EIP 当前绑在哪。
///
/// 为什么把目标 ID 也留着：目标不一定是主机（NAT / CLB 还不是本仓的对象），
/// 认不出来时至少能说“它绑在 `nat-xxxx` 上”，而不是丢掉这个事实。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ElasticIpBinding {
    pub target_kind: ElasticIpTarget,
    /// 目标是主机、且解析得到时才有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_id: Option<Uuid>,
    /// 云的原始目标 ID（`InstanceId`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_target_ref: Option<String>,
    /// 这个绑定是什么时候开始的（首次看到它绑在这个目标上）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bound_since: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ElasticIpTarget {
    Host,
    NatGateway,
    LoadBalancer,
    /// 云侧报了目标但类型认不出来（新资源、或字段缺失）。
    Unknown,
}

impl ElasticIpTarget {
    /// 从云侧 `InstanceType` 归一化（`CVM` / `NAT` / `CLB` …）。
    pub fn from_reported(value: &str) -> Self {
        match value.trim().to_ascii_uppercase().as_str() {
            "CVM" | "HOST" | "INSTANCE" => Self::Host,
            "NAT" | "NAT_GATEWAY" | "NATINSTANCE" => Self::NatGateway,
            "CLB" | "LOADBALANCER" | "LB" => Self::LoadBalancer,
            _ => Self::Unknown,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::NatGateway => "nat_gateway",
            Self::LoadBalancer => "load_balancer",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Subject {
    pub subject_id: Uuid,
    pub tenant_id: TenantId,
    pub subject_type: SubjectType,
    pub display_name: String,
    pub external_ref: Option<String>,
    pub email: Option<String>,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// 谁有权替一个云账号判定「云上已不存在」。
///
/// 一个云账号只该由一个采集器声称账号级完整覆盖。两个生产者同时报同一账号时，
/// 每一帧都会给缺行 `miss_count + 1`，退役速度直接翻倍（3 轮变 1.5 轮）—— 方向是错的。
/// 所以退役权要显式登记：谁先声明谁持有，其他人照常写数据，但不推进退役。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RetirementOwner {
    pub tenant_id: TenantId,
    /// 云账号键（`vendor:AccountId`）。
    pub cloud_account: String,
    /// 生产者标识，与 `IngestEnvelope::source_name`（`system:producer`）同源。
    pub producer: String,
    /// 持有者最近一次行使退役权的时刻（心跳，用于判断能不能接管）。
    pub claimed_at: DateTime<Utc>,
}

/// 持有者多久不出声就不再拦着别人接管。
///
/// 太长：换采集器之后退役会冻结很久（安全但没用）。太短：两套采集器轮番上线会互相
/// 抢退役权，又回到「双倍推进」。
pub const RETIREMENT_OWNER_TTL_HOURS: i64 = 24 * 7;

impl RetirementOwner {
    /// 这个持有者是不是已经不该再拦着别人了。
    pub fn is_expired(&self, now: DateTime<Utc>) -> bool {
        now.signed_duration_since(self.claimed_at).num_hours() >= RETIREMENT_OWNER_TTL_HOURS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(seen_ago_seconds: i64) -> (HostInventory, DateTime<Utc>) {
        let now = Utc::now();
        let host = HostInventory {
            host_id: Uuid::new_v4(),
            tenant_id: TenantId(Uuid::new_v4()),
            environment_id: None,
            host_name: "node-1".to_string(),
            machine_id: Some("machine-1".to_string()),
            hardware_uuid: None,
            cloud_instance_id: None,
            cloud_account: None,
            os_name: None,
            os_type: None,
            os_version: None,
            arch: None,
            cloud: None,
            created_at: now,
            last_inventory_at: now - chrono::Duration::seconds(seen_ago_seconds),
            stale_at: None,
            miss_count: 0,
            ingest_scope: None,
        };
        (host, now)
    }

    #[test]
    fn observation_state_splits_live_quiet_and_silent() {
        // 「最近有没有观测」是一条独立的轴：silent ≠ 不存在，所以它只影响展示。
        let (live, now) = host(60);
        assert_eq!(live.observation_state(now), ObservationState::Live);

        let (quiet, now) = host(OBSERVATION_LIVE_SECONDS + 60);
        assert_eq!(quiet.observation_state(now), ObservationState::Quiet);

        let (silent, now) = host(OBSERVATION_QUIET_SECONDS + 60);
        assert_eq!(silent.observation_state(now), ObservationState::Silent);
        assert!(silent.stale_at.is_none(), "silent 不写 stale_at");
    }

    #[test]
    fn unobserved_needs_the_whole_grace_window_and_an_active_host() {
        // 候选退役的窗口比「silent」宽得多：每天一轮的云采集不能因为边界抖动被列进来。
        let (recent, now) = host(UNOBSERVED_RETIRE_AFTER_SECONDS - 1);
        assert!(!recent.is_unobserved(now));

        let (borderline, now) = host(UNOBSERVED_RETIRE_AFTER_SECONDS);
        assert!(borderline.is_unobserved(now), "到窗口就算候选");

        // 已退役的不该再被当成候选（它已经没有「再退役」这个动作）。
        let (mut retired, now) = host(UNOBSERVED_RETIRE_AFTER_SECONDS * 2);
        retired.stale_at = Some(now);
        assert!(!retired.is_unobserved(now));
    }

    #[test]
    fn observation_state_boundaries_are_inclusive() {
        // 边界必须钉住：改成 `age < 600` 之类的差一错误没人看得出来。
        let (exactly_live, now) = host(OBSERVATION_LIVE_SECONDS);
        assert_eq!(exactly_live.observation_state(now), ObservationState::Live);
        let (just_quiet, now) = host(OBSERVATION_LIVE_SECONDS + 1);
        assert_eq!(just_quiet.observation_state(now), ObservationState::Quiet);

        let (exactly_quiet, now) = host(OBSERVATION_QUIET_SECONDS);
        assert_eq!(
            exactly_quiet.observation_state(now),
            ObservationState::Quiet
        );
        let (just_silent, now) = host(OBSERVATION_QUIET_SECONDS + 1);
        assert_eq!(just_silent.observation_state(now), ObservationState::Silent);
    }

    #[test]
    fn observation_state_treats_future_timestamps_as_live() {
        // 时钟偏差下宁可说「刚看到」，也别把正常上报的机器标成 silent。
        let (host, now) = host(-3600);
        assert_eq!(host.observation_state(now), ObservationState::Live);
    }

    #[test]
    fn observation_state_serializes_as_snake_case() {
        assert_eq!(ObservationState::Live.as_str(), "live");
        assert_eq!(
            serde_json::to_value(ObservationState::Silent).unwrap(),
            serde_json::json!("silent")
        );
    }

    #[test]
    fn interface_layers_follow_the_interface_family() {
        // 物理：主机在物理 / 云上网络里的位置。
        for name in ["eth0", "ens5", "en0", "wlan0", "bond0", "br0", "br-eth0"] {
            assert_eq!(
                classify_interface(name),
                Some(NetworkLayer::Physical),
                "{name} 应该是物理层"
            );
        }
        // 容器：运行时造的二层桥。
        for name in [
            "docker0",
            "br-afa95e6833a2",
            "br-406d2e2fc3c9",
            "cni0",
            "cbr0",
            "podman0",
            "nerdctl0",
            "safeline-ce",
            "virbr0",
        ] {
            assert_eq!(
                classify_interface(name),
                Some(NetworkLayer::Container),
                "{name} 应该是容器层"
            );
        }
        // overlay：隧道 / VPN。
        for name in [
            "wt0",
            "wg0",
            "tun0",
            "tap0",
            "tunl0",
            "ip6tnl0",
            "tailscale0",
            "vxlan0",
        ] {
            assert_eq!(
                classify_interface(name),
                Some(NetworkLayer::Overlay),
                "{name} 应该是 overlay 层"
            );
        }
        // 每端点噪声 / 回环：连段都不该建。
        for name in [
            "lo",
            "lo0",
            "veth1a2b3c4",
            "cali1234",
            "kube-ipvs0",
            "flannel.1",
            "dummy0",
        ] {
            assert_eq!(classify_interface(name), None, "{name} 不该建段");
        }
        // 空名不应该被当成物理网卡。
        assert_eq!(classify_interface("  "), None);
    }

    #[test]
    fn network_layer_round_trips_through_text() {
        for layer in [
            NetworkLayer::Physical,
            NetworkLayer::Container,
            NetworkLayer::Overlay,
        ] {
            assert_eq!(layer.as_str().parse::<NetworkLayer>(), Ok(layer));
        }
        assert!("unknown".parse::<NetworkLayer>().is_err());
        assert_eq!(NetworkLayer::default(), NetworkLayer::Physical);
        assert_eq!(
            serde_json::to_value(NetworkLayer::Container).unwrap(),
            serde_json::json!("container")
        );
    }
}
