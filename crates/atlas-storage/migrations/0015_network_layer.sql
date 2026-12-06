-- 0015: 网络观测的层级
--
-- 现场把三层网络混进了一张拓扑：兜底域看起来有十几个「子网」，其实九个是容器运行时
-- 自己造的二层桥（`docker0` / `br-<id>`），两个是 VPN overlay（`wt0`）—— 它们都不是
-- 这台机在物理 / 云上网络里的位置。
--
-- 层记在**关联**上，不是网段上：同一个 `172.17.0.0/16`，在这台机是 `docker0`（容器层），
-- 在另一台机也可能是物理网卡。
--
-- 回填规则与 `atlas_domain::classify_interface` 一一对应；`veth*` / `cali*` / `kube-*`
-- 这类每端点噪声本来就不建段，不会出现在这张表里。

ALTER TABLE host_net_assoc
    ADD COLUMN IF NOT EXISTS layer TEXT NOT NULL DEFAULT 'physical';

UPDATE host_net_assoc
SET layer = 'container'
WHERE layer = 'physical'
  AND iface_name IS NOT NULL
  AND (
      iface_name IN ('docker0', 'cni0', 'cbr0', 'podman0')
      OR iface_name ~ '^(nerdctl|safeline-|virbr)'
      OR iface_name ~ '^br-[0-9a-fA-F]{12}$'
  );

UPDATE host_net_assoc
SET layer = 'overlay'
WHERE layer = 'physical'
  AND iface_name IS NOT NULL
  AND iface_name ~ '^(tun|tap|tunl|ip6tnl|wg|wt|tailscale|zt|vxlan|gretap)';

-- 物理拓扑的读取路径：本租户、仍敞开的关联。
CREATE INDEX IF NOT EXISTS idx_host_net_assoc_layer
    ON host_net_assoc(tenant_id, layer)
    WHERE valid_to IS NULL;

INSERT INTO schema_migrations(version)
VALUES ('0015_network_layer')
ON CONFLICT (version) DO NOTHING;
