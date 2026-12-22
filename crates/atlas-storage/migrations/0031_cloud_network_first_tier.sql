-- 0031: 云资产拓扑第一梯队（网络对象与关联关系，规则后置）
--
-- 表结构保留设计文档中的对象/关系表名与主键；领域字段整体存于 `data JSONB`，
-- 同时冗余 tenant_id / cloud_account / region / status / external_ref / 时序列
-- 以支持退役清扫、关系开放窗口与按账号/租户检索。

CREATE TABLE IF NOT EXISTS network_interface (
    network_interface_id UUID PRIMARY KEY,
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
CREATE INDEX IF NOT EXISTS idx_network_interface_tenant ON network_interface(tenant_id);
CREATE INDEX IF NOT EXISTS idx_network_interface_account_live
    ON network_interface(tenant_id, cloud_account) WHERE cloud_account IS NOT NULL AND stale_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_network_interface_region ON network_interface(tenant_id, region);

CREATE TABLE IF NOT EXISTS network_interface_ip (
    network_interface_id UUID NOT NULL,
    address TEXT NOT NULL,
    family TEXT NOT NULL,
    is_primary BOOLEAN,
    public_ip_address TEXT,
    tenant_id UUID NOT NULL,
    PRIMARY KEY (network_interface_id, address)
);
CREATE INDEX IF NOT EXISTS idx_network_interface_ip_address ON network_interface_ip(address);

CREATE TABLE IF NOT EXISTS vpc_peering (
    vpc_peering_id UUID PRIMARY KEY,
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
CREATE INDEX IF NOT EXISTS idx_vpc_peering_tenant ON vpc_peering(tenant_id);
CREATE INDEX IF NOT EXISTS idx_vpc_peering_account_live
    ON vpc_peering(tenant_id, cloud_account) WHERE cloud_account IS NOT NULL AND stale_at IS NULL;

CREATE TABLE IF NOT EXISTS cloud_network (
    cloud_network_id UUID PRIMARY KEY,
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
CREATE INDEX IF NOT EXISTS idx_cloud_network_tenant ON cloud_network(tenant_id);
CREATE INDEX IF NOT EXISTS idx_cloud_network_account_live
    ON cloud_network(tenant_id, cloud_account) WHERE cloud_account IS NOT NULL AND stale_at IS NULL;

CREATE TABLE IF NOT EXISTS cloud_network_attachment (
    attachment_id UUID PRIMARY KEY,
    tenant_id UUID NOT NULL,
    cloud_account TEXT,
    region TEXT,
    status TEXT,
    external_ref TEXT,
    stale_at TIMESTAMPTZ,
    valid_from TIMESTAMPTZ NOT NULL,
    valid_to TIMESTAMPTZ,
    data JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL,
    last_inventory_at TIMESTAMPTZ
);
CREATE INDEX IF NOT EXISTS idx_cloud_network_attachment_tenant
    ON cloud_network_attachment(tenant_id, external_ref);
CREATE UNIQUE INDEX IF NOT EXISTS idx_cloud_network_attachment_open
    ON cloud_network_attachment(tenant_id, external_ref)
    WHERE valid_to IS NULL;

CREATE TABLE IF NOT EXISTS security_group (
    security_group_id UUID PRIMARY KEY,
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
CREATE INDEX IF NOT EXISTS idx_security_group_tenant ON security_group(tenant_id);
CREATE INDEX IF NOT EXISTS idx_security_group_account_live
    ON security_group(tenant_id, cloud_account) WHERE cloud_account IS NOT NULL AND stale_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_security_group_region ON security_group(tenant_id, region);

CREATE TABLE IF NOT EXISTS security_group_binding (
    binding_id UUID PRIMARY KEY,
    tenant_id UUID NOT NULL,
    cloud_account TEXT,
    region TEXT,
    status TEXT,
    external_ref TEXT,
    stale_at TIMESTAMPTZ,
    valid_from TIMESTAMPTZ NOT NULL,
    valid_to TIMESTAMPTZ,
    data JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL,
    last_inventory_at TIMESTAMPTZ
);
CREATE INDEX IF NOT EXISTS idx_security_group_binding_tenant ON security_group_binding(tenant_id);
DROP INDEX IF EXISTS idx_security_group_binding_open;
CREATE UNIQUE INDEX IF NOT EXISTS idx_security_group_binding_open
    ON security_group_binding(
        tenant_id,
        (data->>'security_group_id'),
        (data->>'target_resource_type'),
        (data->>'target_external_ref')
    )
    WHERE valid_to IS NULL;

CREATE TABLE IF NOT EXISTS nat_gateway (
    nat_gateway_id UUID PRIMARY KEY,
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
CREATE INDEX IF NOT EXISTS idx_nat_gateway_tenant ON nat_gateway(tenant_id);
CREATE INDEX IF NOT EXISTS idx_nat_gateway_account_live
    ON nat_gateway(tenant_id, cloud_account) WHERE cloud_account IS NOT NULL AND stale_at IS NULL;

CREATE TABLE IF NOT EXISTS public_address (
    public_address_id UUID PRIMARY KEY,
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
CREATE UNIQUE INDEX IF NOT EXISTS idx_public_address_identity
    ON public_address(tenant_id, (data->>'identity_key'));
CREATE INDEX IF NOT EXISTS idx_public_address_account
    ON public_address(tenant_id, cloud_account);
DROP INDEX IF EXISTS idx_public_address_external_ref;
CREATE UNIQUE INDEX IF NOT EXISTS idx_public_address_external_ref
    ON public_address(tenant_id, cloud_account, external_ref)
    WHERE external_ref IS NOT NULL;

CREATE TABLE IF NOT EXISTS network_acl (
    network_acl_id UUID PRIMARY KEY,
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
CREATE INDEX IF NOT EXISTS idx_network_acl_tenant ON network_acl(tenant_id);
CREATE INDEX IF NOT EXISTS idx_network_acl_account_live
    ON network_acl(tenant_id, cloud_account) WHERE cloud_account IS NOT NULL AND stale_at IS NULL;

CREATE TABLE IF NOT EXISTS public_address_binding (
    binding_id UUID PRIMARY KEY,
    tenant_id UUID NOT NULL,
    cloud_account TEXT,
    region TEXT,
    status TEXT,
    external_ref TEXT,
    stale_at TIMESTAMPTZ,
    valid_from TIMESTAMPTZ NOT NULL,
    valid_to TIMESTAMPTZ,
    data JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL,
    last_inventory_at TIMESTAMPTZ
);
CREATE INDEX IF NOT EXISTS idx_public_address_binding_tenant
    ON public_address_binding(tenant_id);
DROP INDEX IF EXISTS idx_public_address_binding_open;
CREATE UNIQUE INDEX IF NOT EXISTS idx_public_address_binding_open
    ON public_address_binding(tenant_id, (data->>'public_address_id'))
    WHERE valid_to IS NULL;
CREATE INDEX IF NOT EXISTS idx_public_address_binding_target
    ON public_address_binding(
        tenant_id,
        (data->>'target_resource_type'),
        (data->>'target_resource_id')
    );

CREATE TABLE IF NOT EXISTS network_acl_association (
    association_id UUID PRIMARY KEY,
    tenant_id UUID NOT NULL,
    cloud_account TEXT,
    region TEXT,
    status TEXT,
    external_ref TEXT,
    stale_at TIMESTAMPTZ,
    valid_from TIMESTAMPTZ NOT NULL,
    valid_to TIMESTAMPTZ,
    data JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL,
    last_inventory_at TIMESTAMPTZ
);
CREATE INDEX IF NOT EXISTS idx_network_acl_association_tenant
    ON network_acl_association(tenant_id);
DROP INDEX IF EXISTS idx_network_acl_association_open;
CREATE UNIQUE INDEX IF NOT EXISTS idx_network_acl_association_open
    ON network_acl_association(
        tenant_id,
        (data->>'network_acl_id'),
        (data->>'network_segment_id')
    )
    WHERE valid_to IS NULL;

-- 资源表按云侧 external_ref 的租户内唯一约束（设计 §5.5）。
CREATE UNIQUE INDEX IF NOT EXISTS idx_network_interface_external_ref
    ON network_interface(tenant_id, external_ref) WHERE external_ref IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS idx_vpc_peering_external_ref
    ON vpc_peering(tenant_id, external_ref) WHERE external_ref IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS idx_cloud_network_external_ref
    ON cloud_network(tenant_id, external_ref) WHERE external_ref IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS idx_security_group_external_ref
    ON security_group(tenant_id, external_ref) WHERE external_ref IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS idx_nat_gateway_external_ref
    ON nat_gateway(tenant_id, external_ref) WHERE external_ref IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS idx_network_acl_external_ref
    ON network_acl(tenant_id, external_ref) WHERE external_ref IS NOT NULL;

ALTER TABLE host_net_assoc ADD COLUMN IF NOT EXISTS network_interface_id UUID NULL;
ALTER TABLE host_net_assoc ADD COLUMN IF NOT EXISTS network_interface_external_ref TEXT NULL;
CREATE INDEX IF NOT EXISTS idx_host_net_assoc_network_interface
    ON host_net_assoc(network_interface_id) WHERE network_interface_id IS NOT NULL;

-- 来源分层预留列（§3.6）：云快照默认 source_system = 'wist-harvest', source_tier = 't0'
ALTER TABLE network_interface ADD COLUMN IF NOT EXISTS source_system TEXT;
ALTER TABLE network_interface ADD COLUMN IF NOT EXISTS source_tier TEXT;
ALTER TABLE network_interface_ip ADD COLUMN IF NOT EXISTS source_system TEXT;
ALTER TABLE network_interface_ip ADD COLUMN IF NOT EXISTS source_tier TEXT;
ALTER TABLE vpc_peering ADD COLUMN IF NOT EXISTS source_system TEXT;
ALTER TABLE vpc_peering ADD COLUMN IF NOT EXISTS source_tier TEXT;
ALTER TABLE cloud_network ADD COLUMN IF NOT EXISTS source_system TEXT;
ALTER TABLE cloud_network ADD COLUMN IF NOT EXISTS source_tier TEXT;
ALTER TABLE cloud_network_attachment ADD COLUMN IF NOT EXISTS source_system TEXT;
ALTER TABLE cloud_network_attachment ADD COLUMN IF NOT EXISTS source_tier TEXT;
ALTER TABLE security_group ADD COLUMN IF NOT EXISTS source_system TEXT;
ALTER TABLE security_group ADD COLUMN IF NOT EXISTS source_tier TEXT;
ALTER TABLE security_group_binding ADD COLUMN IF NOT EXISTS source_system TEXT;
ALTER TABLE security_group_binding ADD COLUMN IF NOT EXISTS source_tier TEXT;
ALTER TABLE nat_gateway ADD COLUMN IF NOT EXISTS source_system TEXT;
ALTER TABLE nat_gateway ADD COLUMN IF NOT EXISTS source_tier TEXT;
ALTER TABLE public_address ADD COLUMN IF NOT EXISTS source_system TEXT;
ALTER TABLE public_address ADD COLUMN IF NOT EXISTS source_tier TEXT;
ALTER TABLE network_acl ADD COLUMN IF NOT EXISTS source_system TEXT;
ALTER TABLE network_acl ADD COLUMN IF NOT EXISTS source_tier TEXT;
ALTER TABLE public_address_binding ADD COLUMN IF NOT EXISTS source_system TEXT;
ALTER TABLE public_address_binding ADD COLUMN IF NOT EXISTS source_tier TEXT;
ALTER TABLE network_acl_association ADD COLUMN IF NOT EXISTS source_system TEXT;
ALTER TABLE network_acl_association ADD COLUMN IF NOT EXISTS source_tier TEXT;

INSERT INTO schema_migrations(version)
VALUES ('0031_cloud_network_first_tier')
ON CONFLICT (version) DO NOTHING;
