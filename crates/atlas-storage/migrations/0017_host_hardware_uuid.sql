-- 0017: 主机补 `hardware_uuid`，并放宽 `machine_id` 的唯一性。
--
-- 背景：`/etc/machine-id` 是**系统自证**，用同一份镜像克隆出来的机器会带着同一个值。
-- 现场三台机（lab-target-01 / dev-int-warpaxis-02 / ent-bas-waf-01）就撞在同一个
-- machine_id 上，解析层按它归并后只剩一台主机，另外两台的发现快照全被并走。
--
-- 归并需要按证据强度排序：
--   cloud_instance_id（云实例，平台分配）
--   → hardware_uuid（DMI product_uuid / IOPlatformUUID，虚拟化/硬件分配，克隆不复用）
--   → machine_id（系统自证，可能撞车）
--   → host_name（弱证据）
--
-- 因此：
--   1. 新增 `hardware_uuid` 列（旧数据为空，等下一次端侧快照补）；
--   2. `machine_id` 不再是全局唯一 —— 全局唯一会让第二台克隆机的写入直接失败，
--      而且多租户站点里不同租户的镜像也可能撞。改成租户内普通索引，由解析层配
--      冲突守卫决定「是不是同一台」。

ALTER TABLE host_inventory
    ADD COLUMN IF NOT EXISTS hardware_uuid TEXT;

-- 0001 建的是**全局唯一**索引：克隆机第二台写入就直接 23505。删掉它。
DROP INDEX IF EXISTS idx_host_inventory_machine_id;

-- 重建成租户内**普通**索引，并且**换个名字**：迁移每次启动都会重放，
-- 同名重建会让这台表每重启一次就 drop + scan 一遍。
CREATE INDEX IF NOT EXISTS idx_host_inventory_machine_id_tenant
    ON host_inventory(tenant_id, machine_id)
    WHERE machine_id IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_host_inventory_hardware_uuid
    ON host_inventory(tenant_id, hardware_uuid)
    WHERE hardware_uuid IS NOT NULL;

-- 记一笔，让 `schema_migrations` 说真话。
INSERT INTO schema_migrations(version)
VALUES ('0017_host_hardware_uuid')
ON CONFLICT (version) DO NOTHING;
