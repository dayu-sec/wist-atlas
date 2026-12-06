-- 现场快照导出（只读）：给 scripts/export-site-fixtures.py 用。
--
--   ssh root@<site> 'docker exec -i <pg-atlas> psql -tA -U atlas -d wist_atlas -f -' \
--     < scripts/export-site-fixtures.sql > /tmp/site-dump.json
--
-- 只取现役行：退役的域/段/主机不进夹具（它们只证明历史，不参与拓扑）。

select json_build_object(
  'domains', (
    select json_agg(json_build_object(
      'id', d.network_domain_id::text, 'name', d.name, 'kind', d.kind,
      'external_ref', d.external_ref, 'cidr', d.cidr, 'cloud_account', d.cloud_account)
      order by d.name, d.network_domain_id)
    from network_domain d where d.stale_at is null
  ),
  'segments', (
    select json_agg(json_build_object(
      'id', s.network_segment_id::text, 'domain_id', s.network_domain_id::text,
      'name', s.name, 'cidr', s.cidr, 'gateway_ip', s.gateway_ip,
      'external_ref', s.external_ref, 'cloud_account', s.cloud_account)
      order by s.cidr, s.network_segment_id)
    from network_segment s where s.stale_at is null
  ),
  'hosts', (
    select json_agg(json_build_object(
      'id', h.host_id::text, 'name', h.host_name, 'machine_id', h.machine_id,
      'cloud_instance_id', h.cloud_instance_id, 'cloud_account', h.cloud_account,
      'os_name', h.os_name, 'arch', h.arch)
      order by h.host_name)
    from host_inventory h where h.stale_at is null
  ),
  'assocs', (
    select json_agg(json_build_object(
      'host_id', a.host_id::text, 'segment_id', a.network_segment_id::text,
      'ip_addr', a.ip_addr, 'iface_name', a.iface_name)
      order by a.host_id, a.ip_addr)
    from host_net_assoc a join host_inventory h on h.host_id = a.host_id
    where a.valid_to is null and h.stale_at is null
  )
)::text;
