use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{TenantId, ValidityWindow};

/// 安全访问单元的来源。
///
/// `imported` 只表示“由某个业务单元导入创建”，导入后成员不随业务单元自动变化。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum SecureAccessUnitOrigin {
    Manual,
    Imported,
}

impl SecureAccessUnitOrigin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Imported => "imported",
        }
    }
}

impl std::str::FromStr for SecureAccessUnitOrigin {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim() {
            "manual" => Ok(Self::Manual),
            "imported" => Ok(Self::Imported),
            _ => Err(()),
        }
    }
}

/// 生效集合的求值模式。
///
/// `pinned`（默认）：下游消费已确认的 `pinned_snapshot`；重新解析只产生差异建议。
/// `tracking`：每次读取都实时解析（P2 才开放）。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum SecureAccessEvalMode {
    Pinned,
    Tracking,
}

impl SecureAccessEvalMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pinned => "pinned",
            Self::Tracking => "tracking",
        }
    }
}

impl Default for SecureAccessEvalMode {
    fn default() -> Self {
        Self::Pinned
    }
}

impl std::str::FromStr for SecureAccessEvalMode {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim() {
            "pinned" => Ok(Self::Pinned),
            "tracking" => Ok(Self::Tracking),
            _ => Err(()),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum SecureAccessUnitState {
    Active,
    Retired,
}

impl SecureAccessUnitState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Retired => "retired",
        }
    }
}

impl std::str::FromStr for SecureAccessUnitState {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim() {
            "active" => Ok(Self::Active),
            "retired" => Ok(Self::Retired),
            _ => Err(()),
        }
    }
}

/// 成员的锚定方式。
///
/// `host` 锚在纳管主机上，生效时解析成主机当前地址；`ip` / `cidr` 是字面地址。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum SecureAccessTargetKind {
    Host,
    Ip,
    Cidr,
}

impl SecureAccessTargetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::Ip => "ip",
            Self::Cidr => "cidr",
        }
    }
}

impl std::str::FromStr for SecureAccessTargetKind {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim() {
            "host" => Ok(Self::Host),
            "ip" => Ok(Self::Ip),
            "cidr" => Ok(Self::Cidr),
            _ => Err(()),
        }
    }
}

/// host 成员的地址类别过滤。
///
/// 默认只取 `private`；`public` / `elastic` 必须显式打开，避免顺手放大授权面。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum SecureAccessAddressClass {
    Private,
    Public,
    Elastic,
    Unknown,
}

impl SecureAccessAddressClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Private => "private",
            Self::Public => "public",
            Self::Elastic => "elastic",
            Self::Unknown => "unknown",
        }
    }

    /// host 成员的默认地址类别：只授权私网地址。
    pub fn host_defaults() -> Vec<Self> {
        vec![Self::Private]
    }
}

impl std::str::FromStr for SecureAccessAddressClass {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim() {
            "private" => Ok(Self::Private),
            "public" => Ok(Self::Public),
            "elastic" => Ok(Self::Elastic),
            "unknown" => Ok(Self::Unknown),
            _ => Err(()),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum SecureAccessAddressFamily {
    Ipv4,
    Ipv6,
}

impl SecureAccessAddressFamily {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ipv4 => "ipv4",
            Self::Ipv6 => "ipv6",
        }
    }
}

impl std::str::FromStr for SecureAccessAddressFamily {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim() {
            "ipv4" => Ok(Self::Ipv4),
            "ipv6" => Ok(Self::Ipv6),
            _ => Err(()),
        }
    }
}

/// 成员的来源。`imported` 成员必须带 `source_business_unit_id`。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum SecureAccessMemberSource {
    Manual,
    Imported,
}

impl SecureAccessMemberSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Imported => "imported",
        }
    }
}

impl std::str::FromStr for SecureAccessMemberSource {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim() {
            "manual" => Ok(Self::Manual),
            "imported" => Ok(Self::Imported),
            _ => Err(()),
        }
    }
}

/// 成员状态。`excluded` 表示被显式剔除：保留行以抑制重复导入，不参与生效集合。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum SecureAccessMemberState {
    Active,
    Excluded,
}

impl SecureAccessMemberState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Excluded => "excluded",
        }
    }
}

impl std::str::FromStr for SecureAccessMemberState {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim() {
            "active" => Ok(Self::Active),
            "excluded" => Ok(Self::Excluded),
            _ => Err(()),
        }
    }
}

/// 生效 IP 的来源，用于快照溯源。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum SecureAccessIpOrigin {
    /// 主机观测地址（物理层 `HostNetAssoc`）。
    Observed,
    /// 云侧声明地址（`HostCloudAttributes`）。
    Cloud,
    /// 绑定到主机的弹性公网 IP。
    Elastic,
    /// 手工写入的字面地址。
    Manual,
}

impl SecureAccessIpOrigin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Observed => "observed",
            Self::Cloud => "cloud",
            Self::Elastic => "elastic",
            Self::Manual => "manual",
        }
    }
}

/// 安全访问单元：一组命名地址集合，作为一个整体被授权。
///
/// 与 `BusinessUnit`（归属 / 记账）、`NetworkSegment`（网络事实）正交；
/// 默认 `eval_mode = pinned`，下游消费已确认的生效快照。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SecureAccessUnit {
    pub unit_id: Uuid,
    pub tenant_id: TenantId,
    pub name: String,
    /// 授权用途，给人看，不参与计算。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purpose: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_system: Option<String>,
    /// 单元编码：人类可读的业务键，作用域 `(tenant_id, source_system, code)`。
    ///
    /// 导出 ZTNA 资产模型时作为节点 id（`sau:<code>`）；创建后不可改，
    /// 所以改名不影响已开通的访问。没设置时退回内部 UUID。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    pub origin: SecureAccessUnitOrigin,
    /// 导入种子来源。弱引用：业务单元退役不级联删除本单元。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_business_unit_id: Option<Uuid>,
    /// 所属安全访问系统（资产视角的上一层）。空 = 未归系统，导出时按顶层资产。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_id: Option<Uuid>,
    #[serde(default)]
    pub eval_mode: SecureAccessEvalMode,
    pub state: SecureAccessUnitState,
    /// pinned 模式下已确认的生效集合快照；tracking 模式可为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_snapshot: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl SecureAccessUnit {
    pub fn is_active(&self) -> bool {
        self.state == SecureAccessUnitState::Active
    }
}

/// 安全访问系统：一组环境的上一层分组，对应 ZTNA 资产模型的业务系统。
///
/// 它不携带地址（地址在单元/主机上），只提供「整系统授权」的聚合点。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SecureAccessSystem {
    pub system_id: Uuid,
    pub tenant_id: TenantId,
    pub name: String,
    pub state: SecureAccessSystemState,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl SecureAccessSystem {
    pub fn is_active(&self) -> bool {
        self.state == SecureAccessSystemState::Active
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum SecureAccessSystemState {
    Active,
    Retired,
}

impl SecureAccessSystemState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Retired => "retired",
        }
    }
}

impl std::str::FromStr for SecureAccessSystemState {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim() {
            "active" => Ok(Self::Active),
            "retired" => Ok(Self::Retired),
            _ => Err(()),
        }
    }
}

/// 安全访问成员：单元里的一条授权意图。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SecureAccessMember {
    pub member_id: Uuid,
    pub tenant_id: TenantId,
    pub unit_id: Uuid,
    pub target_kind: SecureAccessTargetKind,
    /// `target_kind = host` 时必填；`ip` / `cidr` 为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_id: Option<Uuid>,
    /// `target_kind = ip` / `cidr` 时必填；host 成员为空（解析时再定）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub addr: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address_family: Option<SecureAccessAddressFamily>,
    /// host 成员的地址类别过滤；空表示按 `host_defaults()`（只取私网）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub address_classes: Vec<SecureAccessAddressClass>,
    /// host 成员：只取某张网卡。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iface_name: Option<String>,
    /// host 成员：只取某个网段。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub segment_id: Option<Uuid>,
    pub source: SecureAccessMemberSource,
    /// imported 成员的种子来源，用于溯源。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_business_unit_id: Option<Uuid>,
    pub state: SecureAccessMemberState,
    pub validity: ValidityWindow,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl SecureAccessMember {
    /// 是否仍在有效期（未被关闭）。
    pub fn is_open(&self) -> bool {
        self.validity.valid_to.is_none()
    }

    /// 是否参与生效集合：在有效期内且未被剔除。
    pub fn is_effective(&self) -> bool {
        self.is_open() && self.state == SecureAccessMemberState::Active
    }

    /// 实际生效的地址类别；未显式配置时按“只取私网”处理。
    pub fn effective_address_classes(&self) -> Vec<SecureAccessAddressClass> {
        if self.address_classes.is_empty() {
            SecureAccessAddressClass::host_defaults()
        } else {
            self.address_classes.clone()
        }
    }
}

/// 生效 IP 集合里的一条地址，带来源与主机溯源。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EffectiveSecureAccessIp {
    pub addr: String,
    pub family: SecureAccessAddressFamily,
    pub address_class: SecureAccessAddressClass,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_id: Option<Uuid>,
    pub origin: SecureAccessIpOrigin,
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use uuid::Uuid;

    fn open_member() -> SecureAccessMember {
        let now = Utc::now();
        SecureAccessMember {
            member_id: Uuid::nil(),
            tenant_id: TenantId(Uuid::nil()),
            unit_id: Uuid::nil(),
            target_kind: SecureAccessTargetKind::Host,
            host_id: Some(Uuid::nil()),
            addr: None,
            address_family: None,
            address_classes: Vec::new(),
            iface_name: None,
            segment_id: None,
            source: SecureAccessMemberSource::Imported,
            source_business_unit_id: Some(Uuid::nil()),
            state: SecureAccessMemberState::Active,
            validity: ValidityWindow {
                valid_from: now,
                valid_to: None,
            },
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn host_member_defaults_to_private_only() {
        let member = open_member();
        assert_eq!(
            member.effective_address_classes(),
            vec![SecureAccessAddressClass::Private]
        );
    }

    #[test]
    fn excluded_member_is_not_effective() {
        let mut member = open_member();
        assert!(member.is_effective());

        member.state = SecureAccessMemberState::Excluded;
        assert!(member.is_open());
        assert!(!member.is_effective());
    }

    #[test]
    fn closed_member_is_not_effective() {
        let mut member = open_member();
        member.validity.valid_to = Some(Utc::now());
        assert!(!member.is_open());
        assert!(!member.is_effective());
    }

    #[test]
    fn enums_serialize_as_snake_case() {
        assert_eq!(
            serde_json::to_value(SecureAccessAddressClass::Elastic).unwrap(),
            serde_json::json!("elastic")
        );
        assert_eq!(
            serde_json::to_value(SecureAccessTargetKind::Cidr).unwrap(),
            serde_json::json!("cidr")
        );
        assert_eq!(
            serde_json::to_value(SecureAccessAddressFamily::Ipv4).unwrap(),
            serde_json::json!("ipv4")
        );
        assert_eq!(
            serde_json::to_value(SecureAccessEvalMode::Pinned).unwrap(),
            serde_json::json!("pinned")
        );
    }

    #[test]
    fn enum_text_round_trips() {
        use std::str::FromStr;
        for value in ["manual", "imported"] {
            let parsed = SecureAccessUnitOrigin::from_str(value).unwrap();
            assert_eq!(parsed.as_str(), value);
        }
        for value in ["pinned", "tracking"] {
            let parsed = SecureAccessEvalMode::from_str(value).unwrap();
            assert_eq!(parsed.as_str(), value);
        }
        for value in ["host", "ip", "cidr"] {
            let parsed = SecureAccessTargetKind::from_str(value).unwrap();
            assert_eq!(parsed.as_str(), value);
        }
        for value in ["private", "public", "elastic", "unknown"] {
            let parsed = SecureAccessAddressClass::from_str(value).unwrap();
            assert_eq!(parsed.as_str(), value);
        }
    }
}
