-- 现场拓扑的不变量体检（**只读**，不改任何数据）。
--
--   ssh root@<site> 'docker exec -i <pg-atlas> psql -U atlas -d wist_atlas -f -' \
--     < scripts/check-site-invariants.sql
--
-- 有违规时以非零退出码结束（RAISE EXCEPTION），可直接当发版后的验收门。
-- 这三条都是现场真实踩过的：云子网被搬进兜底域、段 CIDR 是主机地址、同域重复建段。

\set QUIET on
\pset pager off

DO $$
DECLARE
    bad_items integer := 0;
    n integer;
BEGIN
    -- 1) 云子网必须落在「CIDR 包含它」的 VPC 里，且不能掉进兜底域。
    SELECT count(*) INTO n
    FROM network_segment s
    JOIN network_domain d ON d.network_domain_id = s.network_domain_id
    WHERE s.stale_at IS NULL
      AND s.cloud_account IS NOT NULL
      AND s.cidr ~ '^\d+\.\d+\.\d+\.\d+/\d+$'
      AND (d.name = 'default' OR d.cidr IS NULL OR NOT (s.cidr::inet <<= d.cidr::inet));

    IF n > 0 THEN
        bad_items := bad_items + 1;
        RAISE WARNING '✗ [云子网归属] % 个云子网不在包含它的 VPC 里（或被搬进 default）', n;
        RAISE WARNING '%',
            (SELECT string_agg(
                        format('    %s → 域 %s (%s)', s.cidr, d.name, coalesce(d.cidr, '-')),
                        E'\n')
             FROM network_segment s
             JOIN network_domain d ON d.network_domain_id = s.network_domain_id
             WHERE s.stale_at IS NULL
               AND s.cloud_account IS NOT NULL
               AND s.cidr ~ '^\d+\.\d+\.\d+\.\d+/\d+$'
               AND (d.name = 'default' OR d.cidr IS NULL OR NOT (s.cidr::inet <<= d.cidr::inet)));
    ELSE
        RAISE NOTICE 'ok [云子网归属] 所有云子网都在包含它的 VPC 里';
    END IF;

    -- 2) 活段的 cidr 必须是网络地址（不是「主机地址/掩码」）。
    SELECT count(*) INTO n
    FROM network_segment s
    WHERE s.stale_at IS NULL
      AND s.cidr ~ '^\d+\.\d+\.\d+\.\d+/\d+$'
      AND host(s.cidr::inet) || '/' || masklen(s.cidr::inet) <> network(s.cidr::inet)::text;

    IF n > 0 THEN
        bad_items := bad_items + 1;
        RAISE WARNING '✗ [网段归一化] % 个活段的 cidr 是主机地址，不是网络地址', n;
        RAISE WARNING '%',
            (SELECT string_agg(format('    %s', s.cidr), E'\n')
             FROM network_segment s
             WHERE s.stale_at IS NULL
               AND s.cidr ~ '^\d+\.\d+\.\d+\.\d+/\d+$'
               AND host(s.cidr::inet) || '/' || masklen(s.cidr::inet) <> network(s.cidr::inet)::text);
    ELSE
        RAISE NOTICE 'ok [网段归一化] 所有活段的 cidr 都是网络地址';
    END IF;

    -- 3) 同一域内不能有两条同 CIDR 的活段（「一台机一个子网」的复发）。
    SELECT count(*) INTO n
    FROM (
        SELECT network_domain_id, cidr
        FROM network_segment
        WHERE stale_at IS NULL AND cidr IS NOT NULL
        GROUP BY 1, 2
        HAVING count(*) > 1
    ) dup;

    IF n > 0 THEN
        bad_items := bad_items + 1;
        RAISE WARNING '✗ [域内去重] % 个域存在同 CIDR 的重复活段', n;
        RAISE WARNING '%',
            (SELECT string_agg(format('    域 %s: %s ×%s', d.name, dup.cidr, dup.k), E'\n')
             FROM (
                 SELECT network_domain_id, cidr, count(*) AS k
                 FROM network_segment
                 WHERE stale_at IS NULL AND cidr IS NOT NULL
                 GROUP BY 1, 2
                 HAVING count(*) > 1
             ) dup
             JOIN network_domain d ON d.network_domain_id = dup.network_domain_id);
    ELSE
        RAISE NOTICE 'ok [域内去重] 没有同 CIDR 的重复活段';
    END IF;

    IF bad_items > 0 THEN
        RAISE EXCEPTION '拓扑不变量体检失败：% 项（详见上面的 ✗）', bad_items;
    END IF;
    RAISE NOTICE '全部通过';
END;
$$;
