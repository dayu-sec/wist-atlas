use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    BusinessDomain, ContainerRuntime, HostExposureExtendedFact, HostInventory, HostNetAssoc,
    HostRuntimeState, InstanceEndpoint, NetworkSegment, ProcessRuntimeState,
    ResponsibilityAssignment, RuntimeBinding, ServiceEntity, ServiceInstance, Subject,
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CatalogSummary {
    pub businesses: usize,
    pub systems: usize,
    pub services: usize,
    pub hosts: usize,
    pub subjects: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BusinessOverviewView {
    pub business: BusinessDomain,
    pub services: Vec<ServiceEntity>,
    pub hosts: Vec<HostInventory>,
    pub generated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HostTopologyView {
    pub host: HostInventory,
    pub latest_runtime: Option<HostRuntimeState>,
    pub processes: Vec<ProcessRuntimeState>,
    pub process_groups: Vec<HostProcessGroupView>,
    pub network_segments: Vec<NetworkSegment>,
    pub network_assocs: Vec<HostNetAssoc>,
    pub services: Vec<HostServiceView>,
    /// 这台主机上跑着的容器（已退役的不算）。
    ///
    /// 容器不进画布：一台开发机常见的容器数是 0~2，为它单独开一层节点类型、
    /// 一套卡片和一条版式车道不划算；先在主机详情里列清楚。
    #[serde(default)]
    pub containers: Vec<ContainerRuntime>,
    /// 最近一次暴露面调查的扩展事实（`wist.extfact.exposure/v1|v2|v3|v4`）；没调查过为 `None`。
    ///
    /// 它不是 discovery 数据：只回答问题“上次暴露面调查看到了什么”，不参与清扫。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exposure_fact: Option<HostExposureExtendedFact>,
    pub assignments: Vec<ResponsibilityAssignment>,
    pub generated_at: DateTime<Utc>,
}

/// 主机列表条目。
///
/// 只放「选主机 / 判断这台机值不值得看」需要的东西：进程数与网段数都是规模指标，
/// 不放进程明细 —— 列表里每台机都带全量数据会把首页变成几 MB。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostSummaryView {
    pub host: HostInventory,
    /// 未退役的进程数（`stale_at IS NULL`）。
    pub process_count: i64,
    /// 关联网段数。进程多不等于暴露面大，两个数一起看才能选主机。
    pub segment_count: usize,
    /// 主机所在云侧子网的外部 ID（`SubnetId`）。端侧 / 未挂云子网的主机为 `None`。
    pub subnet_external_ref: Option<String>,
    /// 主机所在云侧子网的名称。
    pub subnet_name: Option<String>,
    /// 端侧观测到的物理层私网地址（未封口、`Physical` 层），去重且按字典序。
    ///
    /// 云端未采集的主机（IDC 或别的云账号）只有这一份地址；
    /// 与云侧 `HostCloudAttributes.private_ips` 合并时端侧优先、云侧补齐。
    pub observed_private_ips: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostProcessOverviewView {
    pub host: HostInventory,
    pub total_processes: usize,
    pub total_groups: usize,
    pub top_groups: Vec<HostProcessGroupView>,
    pub truncated_group_count: usize,
    pub generated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostProcessGroupsPageView {
    pub host: HostInventory,
    pub total_processes: usize,
    pub total_groups: usize,
    pub groups: Vec<HostProcessGroupView>,
    pub limit: usize,
    pub offset: usize,
    pub has_more: bool,
    pub generated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostServiceView {
    pub service: ServiceEntity,
    pub instances: Vec<HostServiceInstanceView>,
    /// 主服务排名（1..=3）；非主服务不输出该字段。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_rank: Option<usize>,
    /// 主服务打分（排序用，所有服务都有）。
    #[serde(default)]
    pub primary_score: i32,
    /// 打分依据（界面 tooltip 解释用）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub primary_reasons: Vec<String>,
}

/// 单机服务清单：这台主机上跑着哪些服务、各有哪些实例与监听端点。
///
/// 与 [`HostTopologyView`] 的区别是只回答「主机 → 服务」这一问，
/// 不带进程树 / 容器 / 网段，避免为了看服务把整台机器的明细都取一遍。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HostServicesView {
    pub host: HostInventory,
    pub services: Vec<HostServiceView>,
    pub generated_at: DateTime<Utc>,
}

/// 服务列表条目。
///
/// 与主机列表同一取舍：只放「选服务」需要的规模指标，不放端点明细 ——
/// 端点属于服务焦点视图，塞进列表会把首页变成几十份端口清单。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ServiceSummaryView {
    pub service: ServiceEntity,
    /// 仍有存活进程绑定的实例数。采集侧停掉服务后这里会归零，而不是留着旧实例。
    pub instance_count: usize,
    /// 这些实例分布在几台主机上。这是「这套服务铺得多广」的唯一直接读数。
    pub host_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostServiceInstanceView {
    pub instance: ServiceInstance,
    pub bindings: Vec<RuntimeBinding>,
    pub processes: Vec<ProcessRuntimeState>,
    /// 这个实例当前实际监听的地址（`InstEp`）。空表示实例在跑但没开端口。
    #[serde(default)]
    pub endpoints: Vec<InstanceEndpoint>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostProcessGroupView {
    pub executable: String,
    pub display_name: String,
    pub process_count: usize,
    pub total_memory_rss_kib: i64,
    pub dominant_state: Option<String>,
    pub state_summary: Vec<ProcessStateCount>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProcessStateCount {
    pub state: String,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NetworkTopologyView {
    pub segment: NetworkSegment,
    pub hosts: Vec<HostInventory>,
    pub host_assocs: Vec<HostNetAssoc>,
    pub assignments: Vec<ResponsibilityAssignment>,
    pub generated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ServiceTopologyView {
    pub service: ServiceEntity,
    pub instances: Vec<ServiceInstance>,
    pub hosts: Vec<HostInventory>,
    pub assignments: Vec<ResponsibilityAssignment>,
    pub generated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EffectiveResponsibilityView {
    pub subject: Subject,
    pub assignment: ResponsibilityAssignment,
    pub generated_at: DateTime<Utc>,
}

/// 端点台账的筛选项。
///
/// 全部可选：只给租户 = 「这个租户的端口台账」，给 `host_id` = 「这台机开了哪些口」，
/// 给 `service_id` = 「这套服务在哪儿听」。`port` / `protocol` 是附加收窄条件。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EndpointFilter {
    pub host_id: Option<Uuid>,
    pub service_id: Option<Uuid>,
    pub port: Option<i32>,
    pub protocol: Option<String>,
}

/// 一条扁平化的服务端点：端点 + 它属于哪个实例 / 服务 / 主机。
///
/// 与 `HostServiceInstanceView.endpoints` 的区别是**查询维度**：那边是「一台主机的
/// 服务树」，这里是「按端口/服务/主机直接筛出来的平表」。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndpointEntry {
    pub endpoint: InstanceEndpoint,
    pub service_id: Uuid,
    pub service_name: String,
    /// 端点所在主机。实例身份就是 `(租户, 服务, 主机)`，所以正常行一定有值；
    /// 只有进程绑定已被清掉的残留行会是 `None`。
    pub host_id: Option<Uuid>,
    /// 这个实例是否有容器绑定 —— 读模型据此派生 `scope = container | host`。
    pub in_container: bool,
}
