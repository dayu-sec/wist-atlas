-- 0038: 主机暴露面扩展事实补充外部地址实测证据（`wist.extfact.exposure/v4`）。
--
-- v4 在顶层新增 `external_probes[]`（探测会话元信息 + 覆盖）、`external_targets[]`
-- （地址粒度扫描清单，含 0 开放端口被跳过的地址）与 `external_claims[]`
-- （证明/证伪/未决的命题与证据）；旧 v1/v2/v3 载荷没有这些字段，统一默认空数组；
-- 迁移幂等可重放。

ALTER TABLE host_exposure_extended_fact
    ADD COLUMN IF NOT EXISTS external_probes JSONB NOT NULL DEFAULT '[]'::jsonb;

ALTER TABLE host_exposure_extended_fact
    ADD COLUMN IF NOT EXISTS external_targets JSONB NOT NULL DEFAULT '[]'::jsonb;

ALTER TABLE host_exposure_extended_fact
    ADD COLUMN IF NOT EXISTS external_claims JSONB NOT NULL DEFAULT '[]'::jsonb;

INSERT INTO schema_migrations(version)
VALUES ('0038_host_exposure_external_evidence')
ON CONFLICT (version) DO NOTHING;
