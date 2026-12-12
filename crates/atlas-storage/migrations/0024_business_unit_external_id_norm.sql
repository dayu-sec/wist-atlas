-- 0024: 修 business_unit.external_id 的唯一索引。
--
-- 0022 建的是 `(tenant_id, source_system, external_id)` 唯一索引，但手工单元
-- 的 `source_system` 是 NULL；Postgres 认为唯一索引里的 NULL 互不相等，
-- 于是「同一个 external_id」可以反复建出多行。
--
-- 这里改用 `COALESCE(source_system, '')` 的表达式索引。迁移每次启动都重放：
-- * 先清理历史重复（保留最早创建的一行，其余清空 external_id ——
--   外部键只用于对账，清掉不会影响归属）；
-- * 再删旧索引、建新索引。两步都幂等。

WITH ranked AS (
    SELECT business_unit_id,
           row_number() OVER (
               PARTITION BY tenant_id, COALESCE(source_system, ''), external_id
               ORDER BY created_at, business_unit_id
           ) AS rn
    FROM business_unit
    WHERE external_id IS NOT NULL
)
UPDATE business_unit AS unit
SET external_id = NULL
FROM ranked
WHERE unit.business_unit_id = ranked.business_unit_id
  AND ranked.rn > 1;

DROP INDEX IF EXISTS idx_business_unit_external_id;

CREATE UNIQUE INDEX IF NOT EXISTS idx_business_unit_external_id_norm
    ON business_unit (tenant_id, (COALESCE(source_system, '')), external_id)
    WHERE external_id IS NOT NULL;

INSERT INTO schema_migrations(version)
VALUES ('0024_business_unit_external_id_norm')
ON CONFLICT (version) DO NOTHING;
