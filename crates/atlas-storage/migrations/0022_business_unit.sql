-- 0022: 业务单元（归属维度）与归属关系。
--
-- `business_domain` 是架构树根（Business → System → Subsystem → Service）；
-- `business_unit` 是与其正交的归属 / 记账维度。两者不互相建外键。
--
-- 归属来源优先级：manual > declared > inferred。
-- 推断行必须带 derived_from_* + rule；错误推断用 suppression 表拦住。
--
-- 迁移**每次启动全量重放**，所以全部使用 IF NOT EXISTS / ON CONFLICT。

CREATE TABLE IF NOT EXISTS business_unit (
    business_unit_id UUID PRIMARY KEY,
    tenant_id UUID NOT NULL,
    -- 声明来源；手工单元可为空。
    source_system TEXT,
    -- 来源内稳定键；作用域 (tenant_id, source_system, external_id)。
    external_id TEXT,
    -- manual | declared
    origin TEXT NOT NULL,
    -- 可选层级；只用于汇总，不产生隐式归属。
    parent_id UUID REFERENCES business_unit(business_unit_id),
    name TEXT NOT NULL,
    -- active | retired
    state TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL
);

-- 注意：手工单元的 source_system 为 NULL，而唯一索引里的 NULL 互不相等，
-- 这个索引对「无来源」的单元不生效。0024 用 COALESCE(source_system, '') 取代它。
CREATE UNIQUE INDEX IF NOT EXISTS idx_business_unit_external_id
    ON business_unit (tenant_id, source_system, external_id)
    WHERE external_id IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_business_unit_tenant
    ON business_unit (tenant_id, state);

CREATE TABLE IF NOT EXISTS business_membership (
    membership_id UUID PRIMARY KEY,
    tenant_id UUID NOT NULL,
    business_unit_id UUID NOT NULL REFERENCES business_unit(business_unit_id),
    -- host | service | cluster | network_segment（P1: software_instance | service_instance）
    target_kind TEXT NOT NULL,
    target_id UUID NOT NULL,
    -- declared | manual | inferred
    source TEXT NOT NULL,
    source_system TEXT,
    -- high | medium | low
    confidence TEXT NOT NULL,
    is_primary BOOLEAN NOT NULL DEFAULT FALSE,
    -- 只有 target_kind = host 参与成本；其余类型仅用于视图 / 责任。
    allocation_weight NUMERIC(6, 3),
    -- 推断依据；source = inferred 时必填。
    derived_from_kind TEXT,
    derived_from_id UUID,
    rule TEXT,
    valid_from TIMESTAMPTZ NOT NULL,
    -- 为空表示当前生效；关闭写 valid_to，不物理删除。
    valid_to TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL
);

-- 同一个资产对同一个业务单元只有一个 active 归属。
CREATE UNIQUE INDEX IF NOT EXISTS idx_business_membership_open
    ON business_membership (tenant_id, business_unit_id, target_kind, target_id)
    WHERE valid_to IS NULL;

-- 一个资产最多一个 active primary。
CREATE UNIQUE INDEX IF NOT EXISTS idx_business_membership_primary
    ON business_membership (tenant_id, target_kind, target_id)
    WHERE valid_to IS NULL AND is_primary;

CREATE INDEX IF NOT EXISTS idx_business_membership_target
    ON business_membership (tenant_id, target_kind, target_id);

CREATE INDEX IF NOT EXISTS idx_business_membership_source
    ON business_membership (tenant_id, source, business_unit_id);

-- 被用户否定的推断：推断任务写入前先查这张表，命中就跳过。
CREATE TABLE IF NOT EXISTS business_membership_suppression (
    tenant_id UUID NOT NULL,
    business_unit_id UUID NOT NULL REFERENCES business_unit(business_unit_id),
    target_kind TEXT NOT NULL,
    target_id UUID NOT NULL,
    rule TEXT NOT NULL,
    suppressed_by TEXT NOT NULL,
    suppressed_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (tenant_id, business_unit_id, target_kind, target_id, rule)
);

INSERT INTO schema_migrations(version)
VALUES ('0022_business_unit')
ON CONFLICT (version) DO NOTHING;
