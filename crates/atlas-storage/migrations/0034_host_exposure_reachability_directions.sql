-- 0034: 主机暴露面扩展事实补充逐灯塔方向结论与灯塔侧网段（`wist.extfact.exposure/v2`）。
--
-- v1 的 reachability[] 只逐端口记录；认领失败 / 无目标的灯塔没有行，方向结论会丢。
-- v2 在顶层新增 `reachability_directions[]`（含 direction / vantage_network / failure_class），
-- 旧 v1 载荷没有该字段，统一默认空数组；迁移幂等可重放。

ALTER TABLE host_exposure_extended_fact
    ADD COLUMN IF NOT EXISTS reachability_directions JSONB NOT NULL DEFAULT '[]'::jsonb;

INSERT INTO schema_migrations(version)
VALUES ('0034_host_exposure_reachability_directions')
ON CONFLICT (version) DO NOTHING;
