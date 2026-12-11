-- 0020: 网络域 / 网段的云侧属性。
--
-- 来源（`DescribeVpcs` / `DescribeSubnets`）：
--   * `region` / `region_name`：域与段都有；
--   * `zone`：只有子网有（VPC 是地域级）；
--   * `route_table_id` / `network_acl_id`：子网上的**单值**关联；
--   * `tags`：云标签，JSONB 数组（`[{key,value}]`）。
--
-- 全部允许 NULL：端侧帧 / 旧快照不带这些字段，不能把云侧已有值擦掉。
-- 安全组不在这一层：它挂在实例 / ENI 上，不是子网属性。

ALTER TABLE network_domain
    ADD COLUMN IF NOT EXISTS region TEXT,
    ADD COLUMN IF NOT EXISTS region_name TEXT,
    ADD COLUMN IF NOT EXISTS tags JSONB;

ALTER TABLE network_segment
    ADD COLUMN IF NOT EXISTS region TEXT,
    ADD COLUMN IF NOT EXISTS region_name TEXT,
    ADD COLUMN IF NOT EXISTS zone TEXT,
    ADD COLUMN IF NOT EXISTS route_table_id TEXT,
    ADD COLUMN IF NOT EXISTS network_acl_id TEXT,
    ADD COLUMN IF NOT EXISTS tags JSONB;

-- 记一笔，让 `schema_migrations` 说真话。
INSERT INTO schema_migrations(version)
VALUES ('0020_network_cloud_attributes')
ON CONFLICT (version) DO NOTHING;
