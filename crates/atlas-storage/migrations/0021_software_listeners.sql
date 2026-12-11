-- 0021: 软件部署位自报的监听地址。
--
-- 来源：agentd `governed_software[].listeners[]`（`{protocol, bind_ip, port}`），
-- 适配器透传到 `atlas.in.edge.v1` 的 `software[].listeners`。
--
-- 这是**部署位自己报告的端口**，与 `instance_endpoint` 不同：
--   * `software_instance.listeners` 回答「这个软件开了哪些端口」；
--   * `instance_endpoint` 回答「哪个服务实例在听、绑定到哪个进程」。
-- 两者暂时不强行合并：容器/进程归属与 service binding 是不同的推断链路。
--
-- 存 JSONB 而不是单开表：一个部署位的监听通常 0~3 个，读也是跟着部署位整行取；
-- 真需要按端口反查时再加表达式索引。

ALTER TABLE software_instance
    ADD COLUMN IF NOT EXISTS listeners JSONB;

-- 记一笔，让 `schema_migrations` 说真话。
INSERT INTO schema_migrations(version)
VALUES ('0021_software_listeners')
ON CONFLICT (version) DO NOTHING;
