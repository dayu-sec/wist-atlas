-- 0026: 原「安全访问单元名称租户内唯一」已废弃（0030 起允许同名环境单元）。
--
-- 迁移**每次启动全量重放**：这里只保留版本记录以兼容已升级库，不做重命名，
-- 也不再创建唯一索引；已存在的旧索引由 0030 删除。

INSERT INTO schema_migrations(version)
VALUES ('0026_secure_access_unit_name_unique')
ON CONFLICT (version) DO NOTHING;
