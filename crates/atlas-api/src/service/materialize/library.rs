//! 安全相关共享库 → `library_instance` / `library_scan`。
//!
//! ## 只做投影
//!
//! 名称 / 路径 / 类别 / 版本 / 加载状态都是边缘（agentd）算好的；这里只做字符串
//! 归一与落库，不重新判断白名单，也不把 `unknown` 改写成 `false`。
//!
//! ## 退役语义
//!
//! 与治理软件同一条规则：`reported`（帧里真的带了 `libraries.items`）才清扫；
//! 只要有一条候选映射不了，本轮就**不做清扫**（宁可少标，不可错标）。
//! 此外明细必须**完整**：摘要 `truncated = true` 或 `count > items 数` 时
//! 中心只拿到了子集，同样不做清扫。摘要缺席时（两个来源都不可用）adapter 根本不会
//! 产出 `libraries` 字段，因此不会误清扫。

use atlas_domain::{LibraryCandidate, LibraryInstance, LibraryScanCandidate, LibraryScanSummary};
use atlas_storage::{AsyncSoftwareStore, SoftwareStore, StorageResult};
use chrono::{DateTime, Utc};
use uuid::Uuid;

use super::software::resolve_host_id;
use crate::pipeline::InMemoryCatalog;

/// 一次共享库物化的结果。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct LibrarySweep {
    pub materialized: usize,
    pub unresolved: usize,
    pub stale: u64,
}

pub(crate) fn materialize_libraries<S>(
    store: &S,
    catalog: &InMemoryCatalog,
    candidates: Vec<LibraryCandidate>,
    summary: Option<LibraryScanCandidate>,
    reported: bool,
    host_name: Option<&str>,
    machine_id: Option<&str>,
    now: DateTime<Utc>,
) -> StorageResult<LibrarySweep>
where
    S: SoftwareStore,
{
    let mut sweep = LibrarySweep::default();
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
        seen.push(instance.real_path.clone());
        store.upsert_library(&instance)?;
        sweep.materialized += 1;
    }

    let complete = summary_complete(summary.as_ref(), reported, candidates.len());
    if reported && all_planned && complete {
        sweep.stale = store.mark_libraries_stale(host_id, &seen, now)?;
    }
    if reported {
        if let Some(summary) = summary {
            if let Some(scan) = plan_summary(&summary, host_id, now) {
                store.upsert_library_scan(&scan)?;
            }
        }
    }
    Ok(sweep)
}

/// 这一帧的共享库明细是**完整**的吗？
///
/// `truncated = true` 或 `count > items 数` 都说明中心只拿到了子集：
/// 拿它去清扫会把没列出来的存量行误标为「卸载了」。
fn summary_complete(
    summary: Option<&LibraryScanCandidate>,
    reported: bool,
    item_count: usize,
) -> bool {
    if !reported {
        return false;
    }
    match summary {
        Some(summary) => {
            !summary.truncated && summary.count >= 0 && summary.count <= item_count as i64
        }
        // 没有摘要就无法确认完整性（adapter 正常路径总会带摘要）。
        None => false,
    }
}

pub(crate) async fn materialize_libraries_async<S>(
    store: &S,
    catalog: &InMemoryCatalog,
    candidates: Vec<LibraryCandidate>,
    summary: Option<LibraryScanCandidate>,
    reported: bool,
    host_name: Option<&str>,
    machine_id: Option<&str>,
    now: DateTime<Utc>,
) -> StorageResult<LibrarySweep>
where
    S: AsyncSoftwareStore,
{
    let mut sweep = LibrarySweep::default();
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
        seen.push(instance.real_path.clone());
        store.upsert_library(&instance).await?;
        sweep.materialized += 1;
    }

    let complete = summary_complete(summary.as_ref(), reported, candidates.len());
    if reported && all_planned && complete {
        sweep.stale = store.mark_libraries_stale(host_id, &seen, now).await?;
    }
    if reported {
        if let Some(summary) = summary {
            if let Some(scan) = plan_summary(&summary, host_id, now) {
                store.upsert_library_scan(&scan).await?;
            }
        }
    }
    Ok(sweep)
}

fn plan_candidate(
    candidate: &LibraryCandidate,
    host_id: Uuid,
    now: DateTime<Utc>,
) -> Option<LibraryInstance> {
    let name = candidate.name.trim();
    let path = candidate.path.trim();
    if name.is_empty() || path.is_empty() {
        return None;
    }
    let real_path = candidate
        .real_path
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(path);
    let category =
        non_empty(Some(candidate.category.as_str())).unwrap_or_else(|| "unknown".to_string());
    let version_source =
        non_empty(Some(candidate.version_source.as_str())).unwrap_or_else(|| "unknown".to_string());
    let loaded_by: Vec<String> = candidate
        .loaded_by
        .iter()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .take(8)
        .collect();

    Some(LibraryInstance {
        library_id: Uuid::new_v4(),
        tenant_id: candidate.tenant_id,
        host_id,
        name: name.to_string(),
        path: path.to_string(),
        real_path: real_path.to_string(),
        category,
        arch: non_empty(candidate.arch.as_deref()),
        size_bytes: candidate.size_bytes.filter(|value| *value >= 0),
        package_name: non_empty(candidate.package_name.as_deref()),
        version: non_empty(candidate.version.as_deref()),
        version_source,
        loaded: candidate.loaded,
        loaded_process_count: candidate.loaded_process_count.filter(|value| *value >= 0),
        loaded_by,
        first_seen_at: now,
        last_seen_at: now,
        stale_at: None,
    })
}

fn plan_summary(
    candidate: &LibraryScanCandidate,
    host_id: Uuid,
    now: DateTime<Utc>,
) -> Option<LibraryScanSummary> {
    if candidate.count < 0 {
        return None;
    }
    Some(LibraryScanSummary {
        host_id,
        tenant_id: candidate.tenant_id,
        count: candidate.count,
        digest: non_empty(candidate.digest.as_deref()),
        truncated: candidate.truncated,
        listing_cap: candidate.listing_cap.filter(|value| *value >= 0),
        ldconfig_status: non_empty(Some(candidate.ldconfig_status.as_str()))
            .unwrap_or_else(|| "unknown".to_string()),
        proc_maps_status: non_empty(Some(candidate.proc_maps_status.as_str()))
            .unwrap_or_else(|| "unknown".to_string()),
        package_index_status: non_empty(Some(candidate.package_index_status.as_str()))
            .unwrap_or_else(|| "unknown".to_string()),
        observed_at: now,
        updated_at: now,
    })
}

fn non_empty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}
