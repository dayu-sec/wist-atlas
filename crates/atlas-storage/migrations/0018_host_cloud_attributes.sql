-- 0018: 主机云侧属性。
--
-- 这一组字段只由云资产快照（`wist-harvest` → `atlas.in.inventory.v1`）写：
-- 多 IP、地域 / 可用区、规格、标签、计费方式、云项目。端侧 agentd 不报这些，
-- 也不该拿端侧的 `None` 把它们擦掉 —— 所以整体存在一个 JSONB 列里，
-- 由 `HostInventory.cloud: Option<HostCloudAttributes>` 承载（类型仍是 Rust 结构体，
-- 不是无约束的键值袋）。
--
-- 为什么用 JSONB 而不是逐列：
--   1. 这一组字段的消费方是台账 / 暴露面分析，读多写少，按 host 整行取；
--   2. 云厂商字段还会继续长（下一刀是 EIP / 网络域），逐列迁移的成本与噪音都更高；
--   3. 需要按字段过滤时 JSONB 仍可 `cloud_attributes->>'region'` + 表达式索引，
--      真要高频查询再单独提列，不在 P0 提前拆。
--
-- `NULL` 表示「这一行从没被云快照观测过」（纯端侧 IDC 主机），
-- 不是「云上这些字段为空」。

ALTER TABLE host_inventory
    ADD COLUMN IF NOT EXISTS cloud_attributes JSONB;

-- 记一笔，让 `schema_migrations` 说真话。
INSERT INTO schema_migrations(version)
VALUES ('0018_host_cloud_attributes')
ON CONFLICT (version) DO NOTHING;
