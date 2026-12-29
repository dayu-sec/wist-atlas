//! 治理软件 → `software_instance`。
//!
//! ## 只做投影，不做识别
//!
//! 软件名 / 版本 / 角色 / 理由都是**边缘（agentd）算好的**；这里只把字符串映射成
//! 领域枚举并落库，不改写结论。映射不了的行跳过并计数（不猜）。
//!
//! ## 退役语义
//!
//! `software` 字段**存在**（`reported`）才做清扫：本帧没出现的锚点标 stale。
//! 字段不存在 = 旧 agentd / 没采，**不能**拿缺席当“软件卸载了”。
//! 只要有一条候选映射失败，本轮就**不做清扫**（宁可少标，不可错标）。
//!
//! ## 身份
//!
//! 本期不采哈希，`current_artifact_id` 恒空，`identity_missing_reason` 必有值，
//! `status = identity_missing`。**不许**拿包名拼一个假 artifact_id。

use std::str::FromStr;

use atlas_domain::{
    AnchorKey, AnchorKind, ClaimedSource, FingerprintStatus, SoftwareCandidate, SoftwareInstance,
    SoftwareReason, SoftwareRole,
};
use atlas_storage::{AsyncSoftwareStore, SoftwareStore, StorageResult};
use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::pipeline::{InMemoryCatalog, frame_host, unique_host_by_machine_id};

/// 一次物化的结果。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct SoftwareSweep {
    /// 写进去的软件实例数。
    pub materialized: usize,
    /// 映射失败（锚点/枚举不认识）或找不到主机的候选数。
    pub unresolved: usize,
    /// 被标为退役的实例数。
    pub stale: u64,
}

pub(crate) fn materialize_software<S>(
    store: &S,
    catalog: &InMemoryCatalog,
    candidates: Vec<SoftwareCandidate>,
    reported: bool,
    host_name: Option<&str>,
    machine_id: Option<&str>,
    now: DateTime<Utc>,
) -> StorageResult<SoftwareSweep>
where
    S: SoftwareStore,
{
    let mut sweep = SoftwareSweep::default();
    let Some(host_id) = resolve_host_id(catalog, machine_id, host_name) else {
        sweep.unresolved = candidates.len();
        return Ok(sweep);
    };

    let mut seen = Vec::with_capacity(candidates.len());
    let mut all_planned = true;
    for candidate in &candidates {
        let Some(instance) = plan_candidate(candidate, host_id, now) else {
            sweep.unresolved += 1;
            all_planned = false;
            continue;
        };
        seen.push(AnchorKey::new(
            instance.anchor_kind,
            instance.anchor_value.clone(),
        ));
        store.upsert_instance(&instance)?;
        sweep.materialized += 1;
    }

    // 有一条映射失败就不清扫：否则那条对应的存量行会被误标为“卸载了”。
    if reported && all_planned {
        sweep.stale = store.mark_instances_stale(host_id, &seen, now)?;
    }
    Ok(sweep)
}

pub(crate) async fn materialize_software_async<S>(
    store: &S,
    catalog: &InMemoryCatalog,
    candidates: Vec<SoftwareCandidate>,
    reported: bool,
    host_name: Option<&str>,
    machine_id: Option<&str>,
    now: DateTime<Utc>,
) -> StorageResult<SoftwareSweep>
where
    S: AsyncSoftwareStore,
{
    let mut sweep = SoftwareSweep::default();
    let Some(host_id) = resolve_host_id(catalog, machine_id, host_name) else {
        sweep.unresolved = candidates.len();
        return Ok(sweep);
    };

    let mut seen = Vec::with_capacity(candidates.len());
    let mut all_planned = true;
    for candidate in &candidates {
        let Some(instance) = plan_candidate(candidate, host_id, now) else {
            sweep.unresolved += 1;
            all_planned = false;
            continue;
        };
        seen.push(AnchorKey::new(
            instance.anchor_kind,
            instance.anchor_value.clone(),
        ));
        store.upsert_instance(&instance).await?;
        sweep.materialized += 1;
    }

    if reported && all_planned {
        sweep.stale = store.mark_instances_stale(host_id, &seen, now).await?;
    }
    Ok(sweep)
}

/// 软件挂在哪台主机：帧内定位表 → `machine_id`（**唯一命中才算**）→ 主机名。
pub(super) fn resolve_host_id(
    catalog: &InMemoryCatalog,
    machine_id: Option<&str>,
    host_name: Option<&str>,
) -> Option<Uuid> {
    // 帧内定位表优先：克隆镜像会让多台机共用 machine_id。
    if let Some(host) = frame_host(catalog, machine_id, host_name) {
        return Some(host.host_id);
    }
    if let Some(machine_id) = machine_id
        && let Some(host) = unique_host_by_machine_id(catalog, machine_id)
    {
        return Some(host.host_id);
    }
    let host_name = host_name?;
    catalog
        .hosts
        .iter()
        .find(|host| host.host_name == host_name)
        .map(|host| host.host_id)
}

fn plan_candidate(
    candidate: &SoftwareCandidate,
    host_id: Uuid,
    now: DateTime<Utc>,
) -> Option<SoftwareInstance> {
    let anchor_kind = AnchorKind::from_str(candidate.anchor_kind.trim()).ok()?;
    let anchor_value = candidate.anchor_value.trim();
    if anchor_value.is_empty() {
        return None;
    }
    let role: Vec<SoftwareRole> = candidate
        .roles
        .iter()
        .filter_map(|value| SoftwareRole::from_str(value).ok())
        .collect();
    let reason: Vec<SoftwareReason> = candidate
        .reasons
        .iter()
        .filter_map(|value| SoftwareReason::from_str(value).ok())
        .collect();
    if role.is_empty() && reason.is_empty() {
        return None;
    }
    let claimed_source = candidate
        .claimed_source
        .as_deref()
        .and_then(|value| ClaimedSource::from_str(value).ok());

    Some(SoftwareInstance {
        instance_id: Uuid::new_v4(),
        tenant_id: candidate.tenant_id,
        host_id,
        anchor_kind,
        anchor_value: anchor_value.to_string(),
        current_artifact_id: None,
        identity_missing_reason: Some("hash not collected (governed_software phase 1)".to_string()),
        claimed_package_name: non_empty(candidate.package_name.as_deref()),
        claimed_product_id: non_empty(candidate.product_id.as_deref()),
        claimed_version: non_empty(candidate.version.as_deref()),
        claimed_source,
        role,
        reason,
        listeners: candidate.listeners.clone(),
        status: FingerprintStatus::IdentityMissing,
        first_seen_at: now,
        last_seen_at: now,
        stale_at: None,
    })
}

fn non_empty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}
