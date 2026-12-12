use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Confidence, TenantId, ValidityWindow};

/// 业务单元归属的目标类型。
///
/// **不要复用 `ObjectKind`**：`ObjectKind` 没有 `SoftwareInstance` / `ServiceInstance`
/// 的完整语义，且包含 `Business` 这类非资产对象。归属目标是一套独立的枚举。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum BusinessTargetKind {
    Host,
    Service,
    Cluster,
    NetworkSegment,
    /// P1：主机上的软件部署位。稳定键是 `(host, anchor_kind, anchor_value)`。
    SoftwareInstance,
    /// P1：服务运行实例。
    ServiceInstance,
}

impl BusinessTargetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::Service => "service",
            Self::Cluster => "cluster",
            Self::NetworkSegment => "network_segment",
            Self::SoftwareInstance => "software_instance",
            Self::ServiceInstance => "service_instance",
        }
    }
}

impl std::str::FromStr for BusinessTargetKind {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim() {
            "host" => Ok(Self::Host),
            "service" => Ok(Self::Service),
            "cluster" => Ok(Self::Cluster),
            "network_segment" => Ok(Self::NetworkSegment),
            "software_instance" => Ok(Self::SoftwareInstance),
            "service_instance" => Ok(Self::ServiceInstance),
            _ => Err(()),
        }
    }
}

/// 归属来源。优先级 `manual > declared > inferred`。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum MembershipSource {
    Declared,
    Manual,
    Inferred,
}

impl MembershipSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Declared => "declared",
            Self::Manual => "manual",
            Self::Inferred => "inferred",
        }
    }

    /// 数值越小优先级越高。
    pub fn precedence(self) -> u8 {
        match self {
            Self::Manual => 0,
            Self::Declared => 1,
            Self::Inferred => 2,
        }
    }
}

impl std::str::FromStr for MembershipSource {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim() {
            "declared" => Ok(Self::Declared),
            "manual" => Ok(Self::Manual),
            "inferred" => Ok(Self::Inferred),
            _ => Err(()),
        }
    }
}

/// 业务单元本身的来源。声明同步只更新 `declared` 行。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum BusinessUnitOrigin {
    Manual,
    Declared,
}

impl BusinessUnitOrigin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Declared => "declared",
        }
    }
}

impl std::str::FromStr for BusinessUnitOrigin {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim() {
            "manual" => Ok(Self::Manual),
            "declared" => Ok(Self::Declared),
            _ => Err(()),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum BusinessUnitState {
    Active,
    Retired,
}

impl BusinessUnitState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Retired => "retired",
        }
    }
}

impl std::str::FromStr for BusinessUnitState {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim() {
            "active" => Ok(Self::Active),
            "retired" => Ok(Self::Retired),
            _ => Err(()),
        }
    }
}

/// 推断依据的对象类型。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum BusinessDerivationKind {
    Host,
    Service,
    Membership,
}

impl BusinessDerivationKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::Service => "service",
            Self::Membership => "membership",
        }
    }
}

impl std::str::FromStr for BusinessDerivationKind {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim() {
            "host" => Ok(Self::Host),
            "service" => Ok(Self::Service),
            "membership" => Ok(Self::Membership),
            _ => Err(()),
        }
    }
}

/// 业务单元：资产归属与记账维度，与 `BusinessDomain`（架构树）正交。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BusinessUnit {
    pub business_unit_id: Uuid,
    pub tenant_id: TenantId,
    /// 声明来源；手工单元可为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_system: Option<String>,
    /// 来源内稳定键，作用域 `(tenant, source_system, external_id)`；创建后不可改。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    pub origin: BusinessUnitOrigin,
    /// 可选层级；只用于汇总展示，不产生隐式归属。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<Uuid>,
    pub name: String,
    pub state: BusinessUnitState,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// 资产 → 业务单元的归属关系。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BusinessMembership {
    pub membership_id: Uuid,
    pub tenant_id: TenantId,
    pub business_unit_id: Uuid,
    pub target_kind: BusinessTargetKind,
    /// 解析后的内部 UUID。
    pub target_id: Uuid,
    pub source: MembershipSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_system: Option<String>,
    pub confidence: Confidence,
    pub is_primary: bool,
    /// 分摊权重；只有 `target_kind = host` 参与成本。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allocation_weight: Option<f64>,
    /// 推断依据；`source = inferred` 时必填。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub derived_from_kind: Option<BusinessDerivationKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub derived_from_id: Option<Uuid>,
    /// 推断规则名；`source = inferred` 时必填。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
    pub validity: ValidityWindow,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl BusinessMembership {
    pub fn is_active(&self) -> bool {
        self.validity.valid_to.is_none()
    }

    /// 成本只读 host 归属；其他类型不参与分摊。
    pub fn is_cost_bearing(&self) -> bool {
        self.target_kind == BusinessTargetKind::Host && self.is_active()
    }
}
