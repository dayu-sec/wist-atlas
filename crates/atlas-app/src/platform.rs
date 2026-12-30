//! 主机平台（软件资产 / 安全相关共享库**分平台呈现**用的维度）。
//!
//! 数据源是 `HostInventory.os_type` —— agentd 快照的 `os.type`（编译期常量
//! `std::env::consts::OS`：`linux` / `macos` / `windows`）。它是**机器可读**的平台标识；
//! `os_name`（`Ubuntu` / `macOS` / 本地化 Windows 名称）是产品名，不能当判据。

use atlas_domain::HostInventory;

/// 接口接受的平台取值（`?platform=` 的错误提示按这个顺序列出）。
pub(crate) const PLATFORMS: [&str; 3] = ["linux", "macos", "windows"];

/// 把 `os_type` 归一成 `linux` / `macos` / `windows`。
///
/// 认不出的值 / 老快照没有该键 → `None`：接口出 `null`，页面显示「未知平台」，**不猜**。
pub(crate) fn host_platform(os_type: Option<&str>) -> Option<&'static str> {
    let normalized = os_type?.trim().to_ascii_lowercase();
    match normalized.as_str() {
        "linux" => Some("linux"),
        // `darwin` / `osx` 是 macOS 的其它写法（历史数据 / 手写导入）。
        "macos" | "darwin" | "osx" => Some("macos"),
        "windows" | "win32" => Some("windows"),
        _ => None,
    }
}

/// 主机记录 → 平台。
pub(crate) fn platform_of_host(host: &HostInventory) -> Option<&'static str> {
    host_platform(host.os_type.as_deref())
}

/// 解析 `?platform=` 过滤参数：空串 = 不过滤；认不出 → 400 文案。
pub(crate) fn parse_platform_filter(raw: Option<&str>) -> Result<Option<&'static str>, String> {
    let Some(raw) = raw.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    host_platform(Some(raw)).map(Some).ok_or_else(|| {
        format!(
            "unknown platform `{raw}` (expected one of: {})",
            PLATFORMS.join(" / ")
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_type_normalizes_to_the_three_platforms() {
        assert_eq!(host_platform(Some("linux")), Some("linux"));
        assert_eq!(host_platform(Some(" Linux ")), Some("linux"));
        assert_eq!(host_platform(Some("macos")), Some("macos"));
        assert_eq!(host_platform(Some("darwin")), Some("macos"));
        assert_eq!(host_platform(Some("windows")), Some("windows"));
        assert_eq!(host_platform(Some("WIN32")), Some("windows"));
        // 认不出 / 缺值 → 不猜
        assert_eq!(host_platform(None), None);
        assert_eq!(host_platform(Some("")), None);
        assert_eq!(host_platform(Some("freebsd")), None);
    }

    #[test]
    fn platform_filter_accepts_three_and_rejects_the_rest() {
        assert_eq!(parse_platform_filter(None).unwrap(), None);
        assert_eq!(parse_platform_filter(Some("  ")).unwrap(), None);
        assert_eq!(parse_platform_filter(Some("Linux")).unwrap(), Some("linux"));
        let err = parse_platform_filter(Some("solaris")).unwrap_err();
        assert!(err.contains("solaris"), "{err}");
        assert!(err.contains("linux"), "{err}");
    }
}
