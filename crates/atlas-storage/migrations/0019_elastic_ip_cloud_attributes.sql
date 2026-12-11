-- 0019: 弹性公网 IP 的云侧属性。
--
-- 三个字段都来自 `DescribeAddresses`：
--   * `AddressType`：EIP / WanIP（采集侧两路拉取会同时带回普通公网 IP）；
--   * `Region`：EIP 是地域级资源，没有可用区；
--   * `InternetServiceProvider`：运营商 / 线路（BGP 等）。
--
-- 全部允许 NULL：旧采集器 / 旧快照不带这些字段，不能把已有值擦掉。
-- 不加 tags —— 采集侧当前没有把 EIP 标签带过来。

ALTER TABLE elastic_ip
    ADD COLUMN IF NOT EXISTS address_type TEXT,
    ADD COLUMN IF NOT EXISTS region TEXT,
    ADD COLUMN IF NOT EXISTS provider TEXT;

-- 记一笔，让 `schema_migrations` 说真话。
INSERT INTO schema_migrations(version)
VALUES ('0019_elastic_ip_cloud_attributes')
ON CONFLICT (version) DO NOTHING;
