-- 0033: 主机暴露面扩展事实（调查任务 `exposure` 产出）。
--
-- 来源：agentd 暴露面调查完成时发出的 `wist.extfact.exposure/v1`，经数据面映射为
-- `atlas.in.extfact.v1` 进来。它是**观测快照**（主机级，按 `observed_at` 新者生效），
-- 不是 discovery 输入：
--   * 只有一台主机一份最新事实，主键即 `host_id`；
--   * 不新建主机、不参与 presence / `stale_at` 清扫（主机退役由 discovery 决定）；
--   * 列出的监听 / 可达性结果与 discovery 的 `service_endpoint` 分开存，
--     免被下一轮 discovery 快照覆盖。
--
-- 迁移每次启动全量重放，所以全部使用 IF NOT EXISTS / ON CONFLICT。

CREATE TABLE IF NOT EXISTS host_exposure_extended_fact (
    host_id UUID PRIMARY KEY REFERENCES host_inventory(host_id),
    tenant_id UUID NOT NULL,
    -- 网关管理面声明的网络暴露等级（0 互联网 / 1 办公网 / 2 受限内网 / 3 隔离）；
    -- 未设置时 NULL。
    network_exposure_level INTEGER,
    -- 声明映射的威胁等级：high / medium / low / none / unknown。
    threat_level TEXT NOT NULL,
    -- 主机暴露：本次扫描的完整监听集合（不受报告 top 截断影响）。
    listeners JSONB NOT NULL DEFAULT '[]'::jsonb,
    -- 网络暴露：灯塔 vantage 逐端口回连实测结果。
    reachability JSONB NOT NULL DEFAULT '[]'::jsonb,
    -- 调查观测时刻（来源时间）；新的调查事实覆盖旧的，乱序重投不倒退。
    observed_at TIMESTAMPTZ NOT NULL,
    command_id TEXT NOT NULL,
    topic TEXT NOT NULL,
    source_name TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_host_exposure_extended_fact_tenant_id
    ON host_exposure_extended_fact(tenant_id);

INSERT INTO schema_migrations(version)
VALUES ('0033_host_exposure_extended_fact')
ON CONFLICT (version) DO NOTHING;
