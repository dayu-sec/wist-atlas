//! 安全相关共享库（Linux `.so`）资产模型。
//!
//! 来源：`wist-agentd` 的 `package` 探针在 Linux 上产出的 `kind = "library"` 资源
//! （白名单 + `ldconfig -p` + `/proc/<pid>/maps`，见 agentd 的
//! `docs/design/security-shared-library-collection.md`）。
//!
//! 与 `SoftwareInstance` 分开建模，原因：
//!
//! - 共享库没有 systemd unit / 容器 / argv0 这类部署位锚点，身份是
//!   **主机 + 规范路径**（`real_path`）；版本来自包归属或 OpenSSL 横幅，不采 hash。
//! - 「是否被加载」是三态（`true` / `false` / `unknown`），不能用 `bool` 吞掉
//!   「`/proc` 视图不完整」这个事实。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::str::FromStr;
use uuid::Uuid;

use crate::TenantId;

/// 共享库是否被运行中的进程加载。
///
/// `unknown` 表示 `/proc/<pid>/maps` 没跑全（权限不足 / 部分 PID 不可读），
/// **不能**当成「确实没加载」。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LibraryLoadState {
    #[serde(rename = "true")]
    Loaded,
    #[serde(rename = "false")]
    NotLoaded,
    #[serde(rename = "unknown")]
    Unknown,
}

impl LibraryLoadState {
    /// 落库里用的字符串，与 agentd 的 `library.loaded` 同形。
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Loaded => "true",
            Self::NotLoaded => "false",
            Self::Unknown => "unknown",
        }
    }
}

impl FromStr for LibraryLoadState {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "true" => Ok(Self::Loaded),
            "false" => Ok(Self::NotLoaded),
            "unknown" => Ok(Self::Unknown),
            _ => Err(()),
        }
    }
}

/// 一台主机上命中的一条共享库。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryInstance {
    pub library_id: Uuid,
    pub tenant_id: TenantId,
    pub host_id: Uuid,
    /// soname（如 `libssl.so.3`）；只在 `/proc/maps` 命中时是 basename。
    pub name: String,
    /// 发现路径（`ldconfig` 或 `/proc/maps` 给出的路径）。
    pub path: String,
    /// 规范路径；身份的一部分，跨轮次按 `(host_id, real_path)` 归并。
    pub real_path: String,
    /// 白名单类别：`crypto` / `ssh` / `network` / `compression` / `xml` /
    /// `auth` / `image` / `database` / `regex`。
    pub category: String,
    pub arch: Option<String>,
    pub size_bytes: Option<i64>,
    pub package_name: Option<String>,
    pub version: Option<String>,
    /// `package` / `embedded_banner` / `unknown`。
    pub version_source: String,
    pub loaded: LibraryLoadState,
    /// 加载该库的进程名去重数量（仅 `loaded = true` 时有值）。
    pub loaded_process_count: Option<i64>,
    /// 最多 8 个加载进程名（完整数量看 `loaded_process_count`）。
    pub loaded_by: Vec<String>,
    pub first_seen_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
    pub stale_at: Option<DateTime<Utc>>,
}

impl LibraryInstance {
    /// 主机内的稳定身份键（规范路径）。
    pub fn key(&self) -> &str {
        &self.real_path
    }

    pub fn is_live(&self) -> bool {
        self.stale_at.is_none()
    }
}

/// 一次共享库扫描的摘要（每个主机一行，记录探针视角是否完整）。
///
/// 摘要的存在本身就是「这帧真的采过共享库」的证据：两个来源都不可用时
/// agentd 不产摘要，中心不会拿它去清扫存量行。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryScanSummary {
    pub host_id: Uuid,
    pub tenant_id: TenantId,
    pub count: i64,
    pub digest: Option<String>,
    pub truncated: bool,
    pub listing_cap: Option<i64>,
    /// `ok` / `missing_tool` / `run_failed`。
    pub ldconfig_status: String,
    /// `ok` / `partial` / `unavailable`。
    pub proc_maps_status: String,
    /// `ok` / `missing_tool` / `unsupported` / `not_run`。
    pub package_index_status: String,
    pub observed_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_state_round_trips_its_db_form() {
        for (state, raw) in [
            (LibraryLoadState::Loaded, "true"),
            (LibraryLoadState::NotLoaded, "false"),
            (LibraryLoadState::Unknown, "unknown"),
        ] {
            assert_eq!(state.as_str(), raw);
            assert_eq!(LibraryLoadState::from_str(raw).unwrap(), state);
            assert_eq!(serde_json::to_string(&state).unwrap(), format!("\"{raw}\""));
            assert_eq!(
                serde_json::from_str::<LibraryLoadState>(&format!("\"{raw}\"")).unwrap(),
                state
            );
        }
        assert!(LibraryLoadState::from_str("maybe").is_err());
    }
}
