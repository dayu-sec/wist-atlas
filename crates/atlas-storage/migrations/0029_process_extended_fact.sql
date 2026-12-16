-- 0029: 进程扩展事实（调查任务产出）+ 进程身份令牌列。
--
-- 背景：`wist.extfact.process/v1` 由 agentd 调查任务产出，经数据面（`atlas.in.extfact.v1`）
-- 进来，只 enrich 已有的 discovery 进程。不能写进 `process_runtime_state` 的 discovery 列：
-- 下一轮 discovery 快照的 upsert 会把字段覆盖回 NULL。
--
-- 匹配键是 `(tenant_id, host_id, pid, identity)`；`identity` 是 discovery 身份令牌
-- （Linux `linux_proc_start:<ticks>` / macOS `ps_lstart:...` / Windows `windows_create_time:<n>`），
-- 不允许只按 `(host, pid)` 匹配（PID 复用会误合并）。
--
-- 迁移每次启动全量重放，所以全部使用 IF NOT EXISTS / ON CONFLICT。

ALTER TABLE process_runtime_state
    ADD COLUMN IF NOT EXISTS identity TEXT;

-- 老进程行没有 identity 列：从 external_ref（`<machine>:pid:<pid>:<identity>`）回填，
-- 否则升级后第一轮调查匹配不到已有进程（直到下一轮 discovery 快照补上 identity）。
UPDATE process_runtime_state
SET identity = NULLIF(
    split_part(external_ref, ':pid:' || pid::text || ':', 2),
    ''
)
WHERE identity IS NULL
  AND external_ref IS NOT NULL
  AND split_part(external_ref, ':pid:' || pid::text || ':', 2) <> '';

CREATE INDEX IF NOT EXISTS idx_process_runtime_state_host_pid_identity
    ON process_runtime_state (host_id, pid, identity)
    WHERE identity IS NOT NULL;

CREATE TABLE IF NOT EXISTS process_extended_fact (
    process_id UUID PRIMARY KEY REFERENCES process_runtime_state(process_id),
    tenant_id UUID NOT NULL,
    host_id UUID NOT NULL,
    pid INTEGER NOT NULL,
    identity TEXT NOT NULL,
    executable TEXT NOT NULL,
    ppid INTEGER,
    account_kind TEXT,
    account_id TEXT,
    account_name TEXT,
    start_time TIMESTAMPTZ,
    observed_at TIMESTAMPTZ NOT NULL,
    command_id TEXT NOT NULL,
    topic TEXT NOT NULL,
    source_name TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_process_extended_fact_host_id
    ON process_extended_fact(host_id);

INSERT INTO schema_migrations(version)
VALUES ('0029_process_extended_fact')
ON CONFLICT (version) DO NOTHING;
