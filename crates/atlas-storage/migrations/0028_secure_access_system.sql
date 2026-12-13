-- 0028: 安全访问「系统」层（单元的上一层分组）。
--
-- 目的：给 ZTNA 资产模型提供「系统 → 环境 → 主机」三层。
-- 环境 = `secure_access_unit`（它已经承载了一组主机 / 地址）；这里是新增的一层
-- 分组，只做聚合，不携带地址。
--
-- 迁移**每次启动全量重放**，所以全部使用 IF NOT EXISTS / ON CONFLICT。

CREATE TABLE IF NOT EXISTS secure_access_system (
    system_id UUID PRIMARY KEY,
    tenant_id UUID NOT NULL,
    name TEXT NOT NULL,
    -- active | retired
    state TEXT NOT NULL DEFAULT 'active',
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL
);

-- 与单元一致：同租户内**生效**系统名 trim + 小写后唯一；退役系统不占名字。
CREATE UNIQUE INDEX IF NOT EXISTS idx_secure_access_system_name_active
    ON secure_access_system (tenant_id, lower(btrim(name)))
    WHERE state = 'active';

CREATE INDEX IF NOT EXISTS idx_secure_access_system_tenant
    ON secure_access_system (tenant_id, state);

-- 单元属于哪个系统；空 = 未归系统（导出时按顶层资产处理）。
ALTER TABLE secure_access_unit
    ADD COLUMN IF NOT EXISTS system_id UUID REFERENCES secure_access_system(system_id);

CREATE INDEX IF NOT EXISTS idx_secure_access_unit_system
    ON secure_access_unit (tenant_id, system_id)
    WHERE system_id IS NOT NULL;

INSERT INTO schema_migrations(version)
VALUES ('0028_secure_access_system')
ON CONFLICT (version) DO NOTHING;
