-- 0025: 安全访问单元（访问授权维度）与成员关系。
--
-- `secure_access_unit` 是一组「命名地址集合」，作为一个策略整体被授权；
-- 它与 `business_unit`（归属 / 记账）、`network_segment`（网络事实）正交。
--
-- 成员以 host 为锚（解析成主机当前 IP）或字面 ip / cidr；
-- 生效 IP 集合由成员解析得到，默认 `pinned` 快照，需显式确认才更新。
--
-- 迁移**每次启动全量重放**，所以全部使用 IF NOT EXISTS / ON CONFLICT。

CREATE TABLE IF NOT EXISTS secure_access_unit (
    unit_id UUID PRIMARY KEY,
    tenant_id UUID NOT NULL,
    name TEXT NOT NULL,
    -- 授权用途，给人看，不参与计算。
    purpose TEXT,
    -- 声明来源；手工单元可为空。
    source_system TEXT,
    -- 来源内稳定键；作用域 (tenant_id, source_system, external_id)。
    external_id TEXT,
    -- manual | imported
    origin TEXT NOT NULL,
    -- 导入种子来源；弱引用，业务单元退役不级联删除本单元。
    source_business_unit_id UUID,
    -- pinned | tracking
    eval_mode TEXT NOT NULL DEFAULT 'pinned',
    -- active | retired
    state TEXT NOT NULL,
    -- pinned 模式下已确认的生效集合快照；tracking 模式可为空。
    pinned_snapshot JSONB,
    pinned_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL
);

-- 手工单元的 source_system 为 NULL，唯一索引里的 NULL 互不相等，
-- 用 COALESCE 归一成空串，保证同一个 external_id 只建一行。
CREATE UNIQUE INDEX IF NOT EXISTS idx_secure_access_unit_external_id_norm
    ON secure_access_unit (tenant_id, (COALESCE(source_system, '')), external_id)
    WHERE external_id IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_secure_access_unit_tenant
    ON secure_access_unit (tenant_id, state);

CREATE TABLE IF NOT EXISTS secure_access_member (
    member_id UUID PRIMARY KEY,
    tenant_id UUID NOT NULL,
    unit_id UUID NOT NULL REFERENCES secure_access_unit(unit_id),
    -- host | ip | cidr
    target_kind TEXT NOT NULL,
    -- target_kind = host 时必填；ip / cidr 为 NULL。
    host_id UUID,
    -- target_kind = ip / cidr 时必填；host 成员为 NULL（解析时再定）。
    addr TEXT,
    -- ipv4 | ipv6；host 成员可为空。
    address_family TEXT,
    -- host 成员的地址类别过滤；默认 {private}，显式打开 public / elastic。
    address_classes TEXT[],
    -- host 成员：只取某张网卡 / 某个网段。
    iface_name TEXT,
    segment_id UUID,
    -- manual | imported
    source TEXT NOT NULL,
    -- imported 成员的种子来源，用于溯源。
    source_business_unit_id UUID,
    -- active | excluded
    state TEXT NOT NULL,
    valid_from TIMESTAMPTZ NOT NULL,
    -- 为空表示当前有效；关闭写 valid_to，不物理删除。
    valid_to TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL
);

-- 同一身份在一个单元里只有一行：active 与 excluded 共用一行，靠 state 切换。
CREATE UNIQUE INDEX IF NOT EXISTS idx_secure_access_member_identity
    ON secure_access_member (
        tenant_id,
        unit_id,
        target_kind,
        (COALESCE(host_id, '00000000-0000-0000-0000-000000000000'::uuid)),
        (COALESCE(addr, '')),
        (COALESCE(iface_name, '')),
        (COALESCE(segment_id, '00000000-0000-0000-0000-000000000000'::uuid))
    )
    WHERE valid_to IS NULL;

CREATE INDEX IF NOT EXISTS idx_secure_access_member_unit
    ON secure_access_member (tenant_id, unit_id)
    WHERE valid_to IS NULL;

CREATE INDEX IF NOT EXISTS idx_secure_access_member_host
    ON secure_access_member (tenant_id, host_id)
    WHERE host_id IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_secure_access_member_source_bu
    ON secure_access_member (tenant_id, source_business_unit_id)
    WHERE source_business_unit_id IS NOT NULL;

INSERT INTO schema_migrations(version)
VALUES ('0025_secure_access_unit')
ON CONFLICT (version) DO NOTHING;
