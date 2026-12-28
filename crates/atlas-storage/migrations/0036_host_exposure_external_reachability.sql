-- 0036: 主机暴露面扩展事实补充客户外部地址可达性（`wist.extfact.exposure/v3`）。
--
-- v3 在顶层新增 `external_reachability[]`（外部 IP:端口实测 + 终止归属判定），
-- 旧 v1/v2 载荷没有该字段，统一默认空数组；迁移幂等可重放。

ALTER TABLE host_exposure_extended_fact
    ADD COLUMN IF NOT EXISTS external_reachability JSONB NOT NULL DEFAULT '[]'::jsonb;

INSERT INTO schema_migrations(version)
VALUES ('0036_host_exposure_external_reachability')
ON CONFLICT (version) DO NOTHING;
