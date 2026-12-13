-- 0027: 业务单元名称在租户内唯一（只约束生效中的单元）。
--
-- 与 0026（安全访问单元）同一条规则：两个**生效**分组同名，列表里就出现无法
-- 区分的项。退役单元保留原名作为历史记录，不占名字 —— 名字若被退役单元永久
-- 占用，而退役单元在页面上不可编辑，用户就再也用不了这个名字。
--
-- 迁移**每次启动全量重放**，所以分两步且都可重复执行：
--   1) 历史重名确定性重命名：保留最早的一条，其余追加 ` (2)` / ` (3)` …；
--   2) 建表达式部分唯一索引（trim + lower，`WHERE state = 'active'`）。

DO $$
DECLARE
    dup RECORD;
    candidate TEXT;
    suffix INT;
BEGIN
    FOR dup IN
        SELECT business_unit_id, tenant_id, btrim(name) AS base
        FROM (
            SELECT business_unit_id, tenant_id, name, created_at,
                   row_number() OVER (
                       PARTITION BY tenant_id, lower(btrim(name))
                       ORDER BY created_at, business_unit_id
                   ) AS rn
            FROM business_unit
            WHERE state = 'active'
        ) ranked
        WHERE rn > 1
    LOOP
        suffix := 2;
        LOOP
            candidate := dup.base || ' (' || suffix || ')';
            EXIT WHEN NOT EXISTS (
                SELECT 1
                FROM business_unit
                WHERE tenant_id = dup.tenant_id
                  AND lower(btrim(name)) = lower(btrim(candidate))
            );
            suffix := suffix + 1;
        END LOOP;
        UPDATE business_unit
        SET name = candidate, updated_at = now()
        WHERE business_unit_id = dup.business_unit_id;
    END LOOP;
END $$;

CREATE UNIQUE INDEX IF NOT EXISTS idx_business_unit_name_active
    ON business_unit (tenant_id, lower(btrim(name)))
    WHERE state = 'active';

INSERT INTO schema_migrations(version)
VALUES ('0027_business_unit_name_unique')
ON CONFLICT (version) DO NOTHING;
