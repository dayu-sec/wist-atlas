-- 0026: 安全访问单元名称在租户内唯一（只约束生效中的单元）。
--
-- 名称是给人看的「分组名」；两个**生效**单元同名，列表里就出现无法区分的项。
-- 退役单元保留原名作为历史记录，不占名字：否则名字被永久占用，而退役单元在
-- 页面上不可编辑，用户无法释放它。
--
-- 迁移**每次启动全量重放**，所以分两步且都可重复执行：
--   1) 历史重名确定性重命名：保留最早的一条，其余追加 ` (2)` / ` (3)` …；
--   2) 建表达式部分唯一索引（trim + lower，`WHERE state = 'active'`），
--      空白 / 大小写差异不能绕过。

DO $$
DECLARE
    dup RECORD;
    candidate TEXT;
    suffix INT;
BEGIN
    FOR dup IN
        SELECT unit_id, tenant_id, btrim(name) AS base
        FROM (
            SELECT unit_id, tenant_id, name, created_at,
                   row_number() OVER (
                       PARTITION BY tenant_id, lower(btrim(name))
                       ORDER BY created_at, unit_id
                   ) AS rn
            FROM secure_access_unit
            WHERE state = 'active'
        ) ranked
        WHERE rn > 1
    LOOP
        suffix := 2;
        LOOP
            candidate := dup.base || ' (' || suffix || ')';
            EXIT WHEN NOT EXISTS (
                SELECT 1
                FROM secure_access_unit
                WHERE tenant_id = dup.tenant_id
                  AND lower(btrim(name)) = lower(btrim(candidate))
            );
            suffix := suffix + 1;
        END LOOP;
        UPDATE secure_access_unit
        SET name = candidate, updated_at = now()
        WHERE unit_id = dup.unit_id;
    END LOOP;
END $$;

-- 早期未发布的整表唯一索引（会连退役单元一起占名）；改名后按 active 重建。
DROP INDEX IF EXISTS idx_secure_access_unit_name_norm;

CREATE UNIQUE INDEX IF NOT EXISTS idx_secure_access_unit_name_active
    ON secure_access_unit (tenant_id, lower(btrim(name)))
    WHERE state = 'active';

INSERT INTO schema_migrations(version)
VALUES ('0026_secure_access_unit_name_unique')
ON CONFLICT (version) DO NOTHING;
