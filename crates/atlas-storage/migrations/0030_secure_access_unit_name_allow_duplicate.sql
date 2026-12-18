-- 0030: 安全访问单元（环境单元）名称允许重复。
--
-- 环境单元是「地址集合」的容器，允许同名（例如多个「线上」）；
-- 唯一性只保留在 `secure_access_unit.code`（业务键，见 0025）。
--
-- 迁移**每次启动全量重放**：DROP INDEX IF EXISTS 幂等。

DROP INDEX IF EXISTS idx_secure_access_unit_name_active;

INSERT INTO schema_migrations(version)
VALUES ('0030_secure_access_unit_name_allow_duplicate')
ON CONFLICT (version) DO NOTHING;
