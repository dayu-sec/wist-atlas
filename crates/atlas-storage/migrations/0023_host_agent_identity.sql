-- 0023: 主机 ↔ 端侧 agent id。
--
-- 为什么单独一张表：
--   * `host_inventory.ingest_scope` 是「最后谁写过」，云侧快照会把它盖掉；
--   * agent id 是**身份**，用来把 field-api 的 `business.units.agents`
--     （VictoriaMetrics 的 `agent` label）对回主机；
--   * 一台主机历史上可能换过 agent（重装 / 重注册），保留多行。
--
-- 回填只认 edge scope：`atlas.in.edge.*:...:producer:...` 的 producer 段。
-- 云侧 scope 的 producer 不是 agent，不能回填。

CREATE TABLE IF NOT EXISTS host_agent_identity (
    tenant_id UUID NOT NULL,
    host_id UUID NOT NULL REFERENCES host_inventory(host_id),
    agent_id TEXT NOT NULL,
    first_seen_at TIMESTAMPTZ NOT NULL,
    last_seen_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (tenant_id, host_id, agent_id)
);

CREATE INDEX IF NOT EXISTS idx_host_agent_identity_agent
    ON host_agent_identity (tenant_id, agent_id);

INSERT INTO host_agent_identity (tenant_id, host_id, agent_id, first_seen_at, last_seen_at)
SELECT tenant_id,
       host_id,
       split_part(ingest_scope, ':', 3),
       last_inventory_at,
       last_inventory_at
FROM host_inventory
WHERE ingest_scope LIKE 'atlas.in.edge.%'
  AND split_part(ingest_scope, ':', 3) <> ''
ON CONFLICT (tenant_id, host_id, agent_id) DO NOTHING;

INSERT INTO schema_migrations(version)
VALUES ('0023_host_agent_identity')
ON CONFLICT (version) DO NOTHING;
