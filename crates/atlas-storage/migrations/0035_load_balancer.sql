-- 0035: 负载均衡（CLB / SLB）第一梯队对象 + ENI 私网 IP 关联地址 ID。
--
-- 与 0031 同构：对象字段整体存于 data JSONB，冗余列用于退役与检索。

CREATE TABLE IF NOT EXISTS load_balancer (
    load_balancer_id UUID PRIMARY KEY,
    tenant_id UUID NOT NULL,
    cloud_account TEXT,
    region TEXT,
    status TEXT,
    external_ref TEXT,
    stale_at TIMESTAMPTZ,
    valid_from TIMESTAMPTZ,
    valid_to TIMESTAMPTZ,
    data JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL,
    last_inventory_at TIMESTAMPTZ
);
CREATE INDEX IF NOT EXISTS idx_load_balancer_tenant ON load_balancer(tenant_id);
CREATE INDEX IF NOT EXISTS idx_load_balancer_account_live
    ON load_balancer(tenant_id, cloud_account) WHERE cloud_account IS NOT NULL AND stale_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_load_balancer_region ON load_balancer(tenant_id, region);
ALTER TABLE load_balancer ADD COLUMN IF NOT EXISTS source_system TEXT;
ALTER TABLE load_balancer ADD COLUMN IF NOT EXISTS source_tier TEXT;

CREATE UNIQUE INDEX IF NOT EXISTS idx_load_balancer_external_ref
    ON load_balancer(tenant_id, external_ref) WHERE external_ref IS NOT NULL;

ALTER TABLE network_interface_ip ADD COLUMN IF NOT EXISTS public_address_external_ref TEXT;

INSERT INTO schema_migrations(version)
VALUES ('0035_load_balancer')
ON CONFLICT (version) DO NOTHING;
