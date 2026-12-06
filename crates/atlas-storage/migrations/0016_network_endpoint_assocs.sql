-- 0016: 清掉「不建模的每端点网卡」的历史关联
--
-- 0.9.3 之前会把 `veth*` / `cali*` / `flannel*` / `kube-*` 也建成段（一台 k8s 节点
-- 几十上百条 ClusterIP / 容器端点）。现在这些网卡不建段了，但历史关联还敞开着；
-- 0.9.9 的分层回填会把它们一律算成 `physical`，污染物理层。
--
-- 它们不表达「这台机在哪个网络」，所以直接封口（保留行作为历史，不删）。
-- 只封**敞开的**行，重复执行无副作用。

UPDATE host_net_assoc
SET valid_to = GREATEST(now(), valid_from + interval '1 microsecond')
WHERE valid_to IS NULL
  AND iface_name IS NOT NULL
  AND (
      iface_name IN ('lo', 'lo0')
      OR iface_name ~ '^(veth|cali|flannel|kube-|dummy|vnet)'
  );

INSERT INTO schema_migrations(version)
VALUES ('0016_network_endpoint_assocs')
ON CONFLICT (version) DO NOTHING;
