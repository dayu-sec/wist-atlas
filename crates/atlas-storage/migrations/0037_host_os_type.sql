-- 0037: 主机补 `os_type`（agentd 快照里的 `os.type`：`linux` / `macos` / `windows`）。
--
-- 背景：软件资产与安全相关共享库要**分平台呈现**（Windows / Linux / macOS 筛选与徽标），
-- 但 `host_inventory` 之前只存了 `os_name`（产品名，如 `Ubuntu` / `macOS`）与 `os_version`
-- （Linux 上还是内核版本），没有机器可读的平台标识。按 `os_name` 猜平台在发行版命名、
-- 本地化 Windows 名称下都不可靠。
--
-- `os.type` 本来就是 agentd 快照的编译期常量（`std::env::consts::OS`），只是适配器此前
-- 没有投影。这里落库后，API 层派生 `platform` 并支持 `?platform=` 过滤。
--
-- 旧数据为空：下一轮端侧快照会自动补上；云侧（harvest）候选不带这个键。

ALTER TABLE host_inventory
    ADD COLUMN IF NOT EXISTS os_type TEXT;

-- 记一笔，让 `schema_migrations` 说真话。
INSERT INTO schema_migrations(version)
VALUES ('0037_host_os_type')
ON CONFLICT (version) DO NOTHING;
