-- 0032: 安全相关共享库（Linux `.so` 白名单）。
--
-- 来源：agentd `package` 探针在 Linux 上产出的 `kind = "library"` 资源。
-- 与 `software_instance` 分开建表：共享库没有部署位锚点，身份是
-- `(host_id, real_path)`；版本来自包归属或 OpenSSL 横幅，不采 hash。
--
-- 身份规则：
--   * 隐藏身份的不是库名（soname 会随双源命名抖动），而是规范化后的文件路径；
--   * 退役沿用 `stale_at`（NULL = 现役），与其余资产同一口径。

CREATE TABLE IF NOT EXISTS library_instance (
    library_id UUID PRIMARY KEY,
    tenant_id UUID NOT NULL,
    host_id UUID NOT NULL REFERENCES host_inventory(host_id),
    -- soname（如 libssl.so.3）；只在 /proc/maps 命中时是 basename。
    name TEXT NOT NULL,
    -- 发现路径（ldconfig 或 /proc/maps 给出的路径）。
    path TEXT NOT NULL,
    -- 规范路径；主机内唯一身份的一部分。
    real_path TEXT NOT NULL,
    category TEXT NOT NULL,
    arch TEXT,
    size_bytes BIGINT,
    package_name TEXT,
    version TEXT,
    version_source TEXT NOT NULL DEFAULT 'unknown',
    -- 'true' / 'false' / 'unknown'（/proc 视图不完整时不能写成 false）。
    loaded TEXT NOT NULL DEFAULT 'unknown',
    loaded_process_count BIGINT,
    -- 最多 8 个加载该库的进程名（完整数量在 loaded_process_count）。
    loaded_by JSONB NOT NULL DEFAULT '[]'::jsonb,
    first_seen_at TIMESTAMPTZ NOT NULL,
    last_seen_at TIMESTAMPTZ NOT NULL,
    -- 退役时刻；NULL = 现役。行保留以备回溯。
    stale_at TIMESTAMPTZ,
    CONSTRAINT library_instance_identity_unique UNIQUE (host_id, real_path)
);

CREATE INDEX IF NOT EXISTS idx_library_instance_host_id
    ON library_instance(host_id);
CREATE INDEX IF NOT EXISTS idx_library_instance_host_name
    ON library_instance(host_id, name);
CREATE INDEX IF NOT EXISTS idx_library_instance_package
    ON library_instance(package_name)
    WHERE package_name IS NOT NULL;

-- 一次共享库扫描的摘要：存在即证明「这帧确实采过」，两个来源都不可用时不会写。
CREATE TABLE IF NOT EXISTS library_scan (
    host_id UUID PRIMARY KEY REFERENCES host_inventory(host_id),
    tenant_id UUID NOT NULL,
    count BIGINT NOT NULL,
    digest TEXT,
    truncated BOOLEAN NOT NULL DEFAULT FALSE,
    listing_cap BIGINT,
    ldconfig_status TEXT NOT NULL,
    proc_maps_status TEXT NOT NULL,
    package_index_status TEXT NOT NULL,
    observed_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL
);

-- 记一笔，让 `schema_migrations` 说真话。
INSERT INTO schema_migrations(version)
VALUES ('0032_library_instance')
ON CONFLICT (version) DO NOTHING;
