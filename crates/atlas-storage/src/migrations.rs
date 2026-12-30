#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Migration {
    pub version: &'static str,
    pub sql: &'static str,
}

pub const INITIAL_SCHEMA_VERSION: &str = "0001_initial_schema";
pub const PRESENCE_STALE_VERSION: &str = "0002_presence_stale";
pub const HOST_ARCH_PRESENCE_VERSION: &str = "0003_host_arch_presence";
pub const INSTANCE_ENDPOINT_VERSION: &str = "0004_instance_endpoint";
pub const CONTAINER_RUNTIME_VERSION: &str = "0005_container_runtime";
pub const SOFTWARE_FINGERPRINT_VERSION: &str = "0006_software_fingerprint";
pub const TENANT_REGISTRY_VERSION: &str = "0007_tenant_registry";

pub const INITIAL_SCHEMA_SQL: &str = include_str!("../migrations/0001_initial_schema.sql");
pub const PRESENCE_STALE_SQL: &str = include_str!("../migrations/0002_presence_stale.sql");
pub const HOST_ARCH_PRESENCE_SQL: &str = include_str!("../migrations/0003_host_arch_presence.sql");
pub const INSTANCE_ENDPOINT_SQL: &str = include_str!("../migrations/0004_instance_endpoint.sql");
pub const CONTAINER_RUNTIME_SQL: &str = include_str!("../migrations/0005_container_runtime.sql");
pub const SOFTWARE_FINGERPRINT_SQL: &str =
    include_str!("../migrations/0006_software_fingerprint.sql");
pub const TENANT_REGISTRY_SQL: &str = include_str!("../migrations/0007_tenant_registry.sql");
/// 主机补 `cloud_instance_id`：双来源归并键（agentd 的元数据 vs 云 API 的 `InstanceId`）。
pub const HOST_CLOUD_INSTANCE_ID_VERSION: &str = "0008_host_cloud_instance_id";
pub const HOST_CLOUD_INSTANCE_ID_SQL: &str =
    include_str!("../migrations/0008_host_cloud_instance_id.sql");

/// 主机补 `cloud_account`：退役判定的作用域（按账号，不按最后写入者）。
pub const HOST_CLOUD_ACCOUNT_VERSION: &str = "0009_host_cloud_account";
pub const HOST_CLOUD_ACCOUNT_SQL: &str = include_str!("../migrations/0009_host_cloud_account.sql");

/// 弹性公网 IP：独立资产（生命周期不跟主机）。
pub const ELASTIC_IP_VERSION: &str = "0010_elastic_ip";
pub const ELASTIC_IP_SQL: &str = include_str!("../migrations/0010_elastic_ip.sql");

/// 网络对象身份：云侧名字不唯一、CIDR 可重叠，改按 `external_ref` 认。
pub const NETWORK_IDENTITY_VERSION: &str = "0011_network_identity";
pub const NETWORK_IDENTITY_SQL: &str = include_str!("../migrations/0011_network_identity.sql");

/// 域（VPC）自己的 CIDR：地址空间是域的核心属性。
pub const NETWORK_DOMAIN_CIDR_VERSION: &str = "0012_network_domain_cidr";
pub const NETWORK_DOMAIN_CIDR_SQL: &str =
    include_str!("../migrations/0012_network_domain_cidr.sql");

/// 网络对象的 presence（子网/VPC 也能退役）。
pub const NETWORK_PRESENCE_VERSION: &str = "0013_network_presence";
pub const NETWORK_PRESENCE_SQL: &str = include_str!("../migrations/0013_network_presence.sql");

/// 云账号的退役权归属（同一账号多个生产者时不重复推进）。
pub const RETIREMENT_OWNER_VERSION: &str = "0014_retirement_owner";
pub const RETIREMENT_OWNER_SQL: &str = include_str!("../migrations/0014_retirement_owner.sql");

/// 网络观测的层级：物理 / 容器桥 / overlay。
pub const NETWORK_LAYER_VERSION: &str = "0015_network_layer";
pub const NETWORK_LAYER_SQL: &str = include_str!("../migrations/0015_network_layer.sql");

/// 每端点网卡（veth / kube-*）的历史关联封口：它们不建模，不该进物理层。
pub const NETWORK_ENDPOINT_ASSOCS_VERSION: &str = "0016_network_endpoint_assocs";
pub const NETWORK_ENDPOINT_ASSOCS_SQL: &str =
    include_str!("../migrations/0016_network_endpoint_assocs.sql");

/// 主机补 `hardware_uuid`，并把 `machine_id` 的唯一索引降为租户内普通索引：
/// 镜像克隆会让多台机共用同一个 `/etc/machine-id`，归并要靠更强的证据拆开。
pub const HOST_HARDWARE_UUID_VERSION: &str = "0017_host_hardware_uuid";
pub const HOST_HARDWARE_UUID_SQL: &str = include_str!("../migrations/0017_host_hardware_uuid.sql");

/// 主机云侧属性（多 IP / 地域 / 规格 / 标签 …），整体存一个 JSONB 列。
pub const HOST_CLOUD_ATTRIBUTES_VERSION: &str = "0018_host_cloud_attributes";
pub const HOST_CLOUD_ATTRIBUTES_SQL: &str =
    include_str!("../migrations/0018_host_cloud_attributes.sql");

/// EIP 的云侧属性：地址类型 / 地域 / 运营商。
pub const ELASTIC_IP_CLOUD_ATTRIBUTES_VERSION: &str = "0019_elastic_ip_cloud_attributes";
pub const ELASTIC_IP_CLOUD_ATTRIBUTES_SQL: &str =
    include_str!("../migrations/0019_elastic_ip_cloud_attributes.sql");

/// 网络域 / 网段的云侧属性：地域 / 可用区 / 路由表 / ACL / 标签。
pub const NETWORK_CLOUD_ATTRIBUTES_VERSION: &str = "0020_network_cloud_attributes";
pub const NETWORK_CLOUD_ATTRIBUTES_SQL: &str =
    include_str!("../migrations/0020_network_cloud_attributes.sql");

/// 软件部署位自报的监听地址。
pub const SOFTWARE_LISTENERS_VERSION: &str = "0021_software_listeners";
pub const SOFTWARE_LISTENERS_SQL: &str = include_str!("../migrations/0021_software_listeners.sql");

/// 业务单元（归属维度）与归属关系。
pub const BUSINESS_UNIT_VERSION: &str = "0022_business_unit";
pub const BUSINESS_UNIT_SQL: &str = include_str!("../migrations/0022_business_unit.sql");

/// 主机 ↔ 端侧 agent id（用于 field-api business.units 导入）。
pub const HOST_AGENT_IDENTITY_VERSION: &str = "0023_host_agent_identity";
pub const HOST_AGENT_IDENTITY_SQL: &str =
    include_str!("../migrations/0023_host_agent_identity.sql");

/// external_id 的唯一索引修成 `COALESCE(source_system, '')` 表达式：
/// 手工单元的 `source_system` 是 NULL，旧索引对它们不生效。
pub const BUSINESS_UNIT_EXTERNAL_ID_NORM_VERSION: &str = "0024_business_unit_external_id_norm";
pub const BUSINESS_UNIT_EXTERNAL_ID_NORM_SQL: &str =
    include_str!("../migrations/0024_business_unit_external_id_norm.sql");

/// 安全访问单元（访问授权维度）与成员关系。
pub const SECURE_ACCESS_UNIT_VERSION: &str = "0025_secure_access_unit";
pub const SECURE_ACCESS_UNIT_SQL: &str = include_str!("../migrations/0025_secure_access_unit.sql");

/// 安全访问单元名称在租户内唯一（已废弃：0030 起允许重名，仅保留版本记录）。
pub const SECURE_ACCESS_UNIT_NAME_UNIQUE_VERSION: &str = "0026_secure_access_unit_name_unique";
pub const SECURE_ACCESS_UNIT_NAME_UNIQUE_SQL: &str =
    include_str!("../migrations/0026_secure_access_unit_name_unique.sql");

/// 业务单元名称在租户内唯一（只约束生效中的单元）。
pub const BUSINESS_UNIT_NAME_UNIQUE_VERSION: &str = "0027_business_unit_name_unique";
pub const BUSINESS_UNIT_NAME_UNIQUE_SQL: &str =
    include_str!("../migrations/0027_business_unit_name_unique.sql");

/// 安全访问「系统」层：单元的上一层分组，供 ZTNA 资产模型导出。
pub const SECURE_ACCESS_SYSTEM_VERSION: &str = "0028_secure_access_system";
pub const SECURE_ACCESS_SYSTEM_SQL: &str =
    include_str!("../migrations/0028_secure_access_system.sql");

/// 进程调查扩展事实表 + 进程身份令牌列。
pub const PROCESS_EXTENDED_FACT_VERSION: &str = "0029_process_extended_fact";
pub const PROCESS_EXTENDED_FACT_SQL: &str =
    include_str!("../migrations/0029_process_extended_fact.sql");

/// 安全访问单元名称允许重复（移除 0026 创建的旧唯一索引）。
/// 安全访问单元名称在租户内允许重复（0030）。
pub const SECURE_ACCESS_UNIT_NAME_ALLOW_DUPLICATE_VERSION: &str =
    "0030_secure_access_unit_name_allow_duplicate";
pub const SECURE_ACCESS_UNIT_NAME_ALLOW_DUPLICATE_SQL: &str =
    include_str!("../migrations/0030_secure_access_unit_name_allow_duplicate.sql");

/// 云资产拓扑第一梯队：网络对象与关联关系（规则后置）。
pub const CLOUD_NETWORK_FIRST_TIER_VERSION: &str = "0031_cloud_network_first_tier";
pub const CLOUD_NETWORK_FIRST_TIER_SQL: &str =
    include_str!("../migrations/0031_cloud_network_first_tier.sql");

/// 安全相关共享库（Linux `.so` 白名单）与扫描摘要。
pub const LIBRARY_INSTANCE_VERSION: &str = "0032_library_instance";
pub const LIBRARY_INSTANCE_SQL: &str = include_str!("../migrations/0032_library_instance.sql");

/// 主机暴露面扩展事实（`wist.extfact.exposure/v1`）。
pub const HOST_EXPOSURE_EXTENDED_FACT_VERSION: &str = "0033_host_exposure_extended_fact";
pub const HOST_EXPOSURE_EXTENDED_FACT_SQL: &str =
    include_str!("../migrations/0033_host_exposure_extended_fact.sql");

/// 主机暴露面扩展事实 v2：逐灯塔方向结论（`reachability_directions`）。
pub const HOST_EXPOSURE_REACHABILITY_DIRECTIONS_VERSION: &str =
    "0034_host_exposure_reachability_directions";
pub const HOST_EXPOSURE_REACHABILITY_DIRECTIONS_SQL: &str =
    include_str!("../migrations/0034_host_exposure_reachability_directions.sql");

/// 负载均衡（CLB / SLB）对象 + ENI 私网 IP 公网地址引用。
pub const LOAD_BALANCER_VERSION: &str = "0035_load_balancer";
pub const LOAD_BALANCER_SQL: &str = include_str!("../migrations/0035_load_balancer.sql");

/// 主机暴露面扩展事实 v3：客户外部地址可达性（`external_reachability`）。
pub const HOST_EXPOSURE_EXTERNAL_REACHABILITY_VERSION: &str =
    "0036_host_exposure_external_reachability";
pub const HOST_EXPOSURE_EXTERNAL_REACHABILITY_SQL: &str =
    include_str!("../migrations/0036_host_exposure_external_reachability.sql");

/// 主机补 `os_type`（agentd `os.type`：`linux` / `macos` / `windows`）。
/// 软件资产与共享库分平台呈现/过滤的数据源。
pub const HOST_OS_TYPE_VERSION: &str = "0037_host_os_type";
pub const HOST_OS_TYPE_SQL: &str = include_str!("../migrations/0037_host_os_type.sql");

/// 主机暴露面扩展事实 v4：外部地址实测探测会话/地址清单/命题（`external_probes` /
/// `external_targets` / `external_claims`）。
pub const HOST_EXPOSURE_EXTERNAL_EVIDENCE_VERSION: &str = "0038_host_exposure_external_evidence";
pub const HOST_EXPOSURE_EXTERNAL_EVIDENCE_SQL: &str =
    include_str!("../migrations/0038_host_exposure_external_evidence.sql");

pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: INITIAL_SCHEMA_VERSION,
        sql: INITIAL_SCHEMA_SQL,
    },
    Migration {
        version: PRESENCE_STALE_VERSION,
        sql: PRESENCE_STALE_SQL,
    },
    Migration {
        version: HOST_ARCH_PRESENCE_VERSION,
        sql: HOST_ARCH_PRESENCE_SQL,
    },
    Migration {
        version: INSTANCE_ENDPOINT_VERSION,
        sql: INSTANCE_ENDPOINT_SQL,
    },
    Migration {
        version: CONTAINER_RUNTIME_VERSION,
        sql: CONTAINER_RUNTIME_SQL,
    },
    Migration {
        version: SOFTWARE_FINGERPRINT_VERSION,
        sql: SOFTWARE_FINGERPRINT_SQL,
    },
    Migration {
        version: TENANT_REGISTRY_VERSION,
        sql: TENANT_REGISTRY_SQL,
    },
    Migration {
        version: HOST_CLOUD_INSTANCE_ID_VERSION,
        sql: HOST_CLOUD_INSTANCE_ID_SQL,
    },
    Migration {
        version: HOST_CLOUD_ACCOUNT_VERSION,
        sql: HOST_CLOUD_ACCOUNT_SQL,
    },
    Migration {
        version: ELASTIC_IP_VERSION,
        sql: ELASTIC_IP_SQL,
    },
    Migration {
        version: NETWORK_IDENTITY_VERSION,
        sql: NETWORK_IDENTITY_SQL,
    },
    Migration {
        version: NETWORK_DOMAIN_CIDR_VERSION,
        sql: NETWORK_DOMAIN_CIDR_SQL,
    },
    Migration {
        version: NETWORK_PRESENCE_VERSION,
        sql: NETWORK_PRESENCE_SQL,
    },
    Migration {
        version: RETIREMENT_OWNER_VERSION,
        sql: RETIREMENT_OWNER_SQL,
    },
    Migration {
        version: NETWORK_LAYER_VERSION,
        sql: NETWORK_LAYER_SQL,
    },
    Migration {
        version: NETWORK_ENDPOINT_ASSOCS_VERSION,
        sql: NETWORK_ENDPOINT_ASSOCS_SQL,
    },
    Migration {
        version: HOST_HARDWARE_UUID_VERSION,
        sql: HOST_HARDWARE_UUID_SQL,
    },
    Migration {
        version: HOST_CLOUD_ATTRIBUTES_VERSION,
        sql: HOST_CLOUD_ATTRIBUTES_SQL,
    },
    Migration {
        version: ELASTIC_IP_CLOUD_ATTRIBUTES_VERSION,
        sql: ELASTIC_IP_CLOUD_ATTRIBUTES_SQL,
    },
    Migration {
        version: NETWORK_CLOUD_ATTRIBUTES_VERSION,
        sql: NETWORK_CLOUD_ATTRIBUTES_SQL,
    },
    Migration {
        version: SOFTWARE_LISTENERS_VERSION,
        sql: SOFTWARE_LISTENERS_SQL,
    },
    Migration {
        version: BUSINESS_UNIT_VERSION,
        sql: BUSINESS_UNIT_SQL,
    },
    Migration {
        version: HOST_AGENT_IDENTITY_VERSION,
        sql: HOST_AGENT_IDENTITY_SQL,
    },
    Migration {
        version: BUSINESS_UNIT_EXTERNAL_ID_NORM_VERSION,
        sql: BUSINESS_UNIT_EXTERNAL_ID_NORM_SQL,
    },
    Migration {
        version: SECURE_ACCESS_UNIT_VERSION,
        sql: SECURE_ACCESS_UNIT_SQL,
    },
    Migration {
        version: SECURE_ACCESS_UNIT_NAME_UNIQUE_VERSION,
        sql: SECURE_ACCESS_UNIT_NAME_UNIQUE_SQL,
    },
    Migration {
        version: BUSINESS_UNIT_NAME_UNIQUE_VERSION,
        sql: BUSINESS_UNIT_NAME_UNIQUE_SQL,
    },
    Migration {
        version: SECURE_ACCESS_SYSTEM_VERSION,
        sql: SECURE_ACCESS_SYSTEM_SQL,
    },
    Migration {
        version: PROCESS_EXTENDED_FACT_VERSION,
        sql: PROCESS_EXTENDED_FACT_SQL,
    },
    Migration {
        version: SECURE_ACCESS_UNIT_NAME_ALLOW_DUPLICATE_VERSION,
        sql: SECURE_ACCESS_UNIT_NAME_ALLOW_DUPLICATE_SQL,
    },
    Migration {
        version: CLOUD_NETWORK_FIRST_TIER_VERSION,
        sql: CLOUD_NETWORK_FIRST_TIER_SQL,
    },
    Migration {
        version: LIBRARY_INSTANCE_VERSION,
        sql: LIBRARY_INSTANCE_SQL,
    },
    Migration {
        version: HOST_EXPOSURE_EXTENDED_FACT_VERSION,
        sql: HOST_EXPOSURE_EXTENDED_FACT_SQL,
    },
    Migration {
        version: HOST_EXPOSURE_REACHABILITY_DIRECTIONS_VERSION,
        sql: HOST_EXPOSURE_REACHABILITY_DIRECTIONS_SQL,
    },
    Migration {
        version: LOAD_BALANCER_VERSION,
        sql: LOAD_BALANCER_SQL,
    },
    Migration {
        version: HOST_EXPOSURE_EXTERNAL_REACHABILITY_VERSION,
        sql: HOST_EXPOSURE_EXTERNAL_REACHABILITY_SQL,
    },
    Migration {
        version: HOST_OS_TYPE_VERSION,
        sql: HOST_OS_TYPE_SQL,
    },
    Migration {
        version: HOST_EXPOSURE_EXTERNAL_EVIDENCE_VERSION,
        sql: HOST_EXPOSURE_EXTERNAL_EVIDENCE_SQL,
    },
];

#[cfg(test)]
mod tests {
    use super::INITIAL_SCHEMA_SQL;

    #[test]
    fn cloud_instance_id_migration_is_idempotent_and_tenant_scoped() {
        let sql = super::HOST_CLOUD_INSTANCE_ID_SQL;
        assert!(sql.contains("ADD COLUMN IF NOT EXISTS cloud_instance_id"));
        // 唯一索引必须按租户限定：不同租户各自的云账号下，实例 ID 可能撞。
        assert!(
            sql.contains("ON host_inventory(tenant_id, cloud_instance_id)"),
            "cloud_instance_id 的唯一索引必须带 tenant_id"
        );
        // 迁移要能被重复执行。
        assert!(sql.contains("ON CONFLICT (version) DO NOTHING"));
        // 注册进了迁移表，否则新库建好也没有这一列。
        assert!(
            super::MIGRATIONS
                .iter()
                .any(|migration| migration.version == super::HOST_CLOUD_INSTANCE_ID_VERSION)
        );
    }

    #[test]
    fn cloud_account_migration_is_idempotent_and_scoped_by_tenant() {
        let sql = super::HOST_CLOUD_ACCOUNT_SQL;
        assert!(sql.contains("ADD COLUMN IF NOT EXISTS cloud_account"));
        // 退役清扫按 (tenant, account) 取候选集。
        assert!(
            sql.contains("ON host_inventory(tenant_id, cloud_account)"),
            "cloud_account 的索引必须带 tenant_id"
        );
        // 不加唯一索引：账号键天然是一对多。
        assert!(!sql.contains("UNIQUE"));
        assert!(sql.contains("ON CONFLICT (version) DO NOTHING"));
        assert!(
            super::MIGRATIONS
                .iter()
                .any(|migration| migration.version == super::HOST_CLOUD_ACCOUNT_VERSION)
        );
    }

    #[test]
    fn elastic_ip_migration_is_idempotent_and_tenant_scoped() {
        let sql = super::ELASTIC_IP_SQL;
        assert!(sql.contains("CREATE TABLE IF NOT EXISTS elastic_ip"));
        // 同一个账号下 AddressId 唯一；不同租户各自的云账号可能撞号。
        assert!(
            sql.contains("UNIQUE (tenant_id, external_ref)"),
            "地址 ID 的唯一约束必须带 tenant_id"
        );
        assert!(sql.contains("ON CONFLICT (version) DO NOTHING"));
        assert!(
            super::MIGRATIONS
                .iter()
                .any(|migration| migration.version == super::ELASTIC_IP_VERSION)
        );
    }

    #[test]
    fn hardware_uuid_migration_lets_cloned_machine_ids_coexist() {
        let sql = super::HOST_HARDWARE_UUID_SQL;
        assert!(sql.contains("ADD COLUMN IF NOT EXISTS hardware_uuid"));
        // 关键：0001 的**全局唯一**索引必须先删，否则第二台克隆机写入直接 23505。
        assert!(
            sql.contains("DROP INDEX IF EXISTS idx_host_inventory_machine_id"),
            "旧的全局唯一 machine_id 索引必须被删掉"
        );
        // 重建不能再带 UNIQUE —— 唯一性由解析层的冲突守卫决定，不归 DB 管。
        assert!(
            !sql.contains("CREATE UNIQUE INDEX"),
            "machine_id 在克隆镜像下会重复，不能留唯一索引"
        );
        // 两个索引都必须带 tenant_id，且都不该用 UNIQUE。
        assert!(sql.contains("ON host_inventory(tenant_id, machine_id)"));
        assert!(sql.contains("ON host_inventory(tenant_id, hardware_uuid)"));
        assert!(sql.contains("ON CONFLICT (version) DO NOTHING"));
        assert!(
            super::MIGRATIONS
                .iter()
                .any(|migration| migration.version == super::HOST_HARDWARE_UUID_VERSION)
        );
    }

    #[test]
    fn secure_access_unit_migration_is_idempotent_and_tenant_scoped() {
        let sql = super::SECURE_ACCESS_UNIT_SQL;
        assert!(sql.contains("CREATE TABLE IF NOT EXISTS secure_access_unit"));
        assert!(sql.contains("CREATE TABLE IF NOT EXISTS secure_access_member"));
        // code 唯一索引必须把 NULL 归一，并在租户内生效；旧列名要能原地改名。
        assert!(sql.contains("COALESCE(source_system, '')"));
        assert!(sql.contains("idx_secure_access_unit_code_norm"));
        assert!(sql.contains("RENAME COLUMN external_id TO code"));
        // 成员身份只有一个 active 行，excluded 与 active 共用一行。
        assert!(sql.contains("idx_secure_access_member_identity"));
        assert!(sql.contains("WHERE valid_to IS NULL"));
        // 迁移要能被重复执行。
        assert!(sql.contains("ON CONFLICT (version) DO NOTHING"));
        assert!(
            super::MIGRATIONS
                .iter()
                .any(|migration| migration.version == super::SECURE_ACCESS_UNIT_VERSION)
        );
    }

    #[test]
    fn initial_schema_does_not_resurrect_the_unique_machine_id_index() {
        // 迁移**每次启动全量重放**（`run_migrations` 不按版本跳过）：0001 一旦再建这条
        // 唯一索引，0017 把它删掉之后，下一次启动又建回来 —— 库里只要有克隆机（多台共用
        // 一个 `/etc/machine-id`），重放就撞 23505，整个 0001 batch 回滚，服务锁死在启动。
        //
        // 现场故障（2026-12-07）：97 上三台克隆机共用 `fd410411…`，atlas 无限重启。
        assert!(
            !INITIAL_SCHEMA_SQL
                .contains("UNIQUE INDEX IF NOT EXISTS idx_host_inventory_machine_id"),
            "machine_id 索引归 0017 管（租户内普通索引），0001 不能再建唯一索引"
        );
    }

    #[test]
    fn initial_schema_contains_p0_tables() {
        for table in [
            "host_inventory",
            "network_domain",
            "network_segment",
            "host_net_assoc",
            "host_runtime_state",
            "process_runtime_state",
            "service_instance",
            "runtime_binding",
            "subject",
            "responsibility_assignment",
            "ingest_job",
        ] {
            assert!(
                INITIAL_SCHEMA_SQL.contains(table),
                "initial schema should contain {table}"
            );
        }
    }

    #[test]
    fn initial_schema_records_migration_version() {
        assert!(INITIAL_SCHEMA_SQL.contains("0001_initial_schema"));
    }

    #[test]
    fn presence_migration_adds_both_columns_idempotently() {
        let sql = super::PRESENCE_STALE_SQL;
        for column in ["stale_at", "ingest_scope"] {
            assert!(
                sql.contains(column),
                "presence migration should add {column}"
            );
        }
        // 幂等：迁移可能被重复执行（`schema_migrations` 没写入就跑了一半）。
        assert_eq!(sql.matches("ADD COLUMN IF NOT EXISTS").count(), 2);
    }

    #[test]
    fn presence_migration_stays_off_the_host_tables() {
        // 主机/网段的退役需要单独的策略（一轮探针失败不等于主机没了），
        // 这一版只动 process_runtime_state。
        let sql = super::PRESENCE_STALE_SQL;
        assert!(!sql.contains("ALTER TABLE host_inventory"));
        assert!(!sql.contains("ALTER TABLE network_segment"));
    }

    #[test]
    fn host_presence_migration_adds_arch_and_the_miss_counter() {
        let sql = super::HOST_ARCH_PRESENCE_SQL;
        for column in ["arch", "stale_at", "ingest_scope", "miss_count"] {
            assert!(
                sql.contains(column),
                "host presence migration should add {column}"
            );
        }
        assert_eq!(sql.matches("ADD COLUMN IF NOT EXISTS").count(), 4);
    }

    #[test]
    fn host_cloud_attributes_migration_is_additive_and_idempotent() {
        let sql = super::HOST_CLOUD_ATTRIBUTES_SQL;
        assert!(sql.contains("ADD COLUMN IF NOT EXISTS cloud_attributes JSONB"));
        // 这一列是可选观测：旧行 / 端侧主机允许 NULL。
        assert!(!sql.contains("NOT NULL"));
        assert!(sql.contains(super::HOST_CLOUD_ATTRIBUTES_VERSION));
    }

    #[test]
    fn elastic_ip_cloud_attributes_migration_is_additive_and_idempotent() {
        let sql = super::ELASTIC_IP_CLOUD_ATTRIBUTES_SQL;
        for column in ["address_type", "region", "provider"] {
            assert!(
                sql.contains(&format!("ADD COLUMN IF NOT EXISTS {column} TEXT")),
                "EIP 迁移少了 {column}"
            );
        }
        assert!(!sql.contains("NOT NULL"));
        // 明确不在这一版带 tags：采集侧还没有把 EIP 标签带过来。
        assert!(!sql.contains("tags TEXT"));
        assert!(sql.contains(super::ELASTIC_IP_CLOUD_ATTRIBUTES_VERSION));
    }

    #[test]
    fn network_cloud_attributes_migration_is_additive_and_idempotent() {
        let sql = super::NETWORK_CLOUD_ATTRIBUTES_SQL;
        for column in ["region", "region_name", "tags"] {
            assert!(
                sql.contains(&format!("ADD COLUMN IF NOT EXISTS {column}")),
                "网络域迁移少了 {column}"
            );
        }
        for column in ["zone", "route_table_id", "network_acl_id", "tags"] {
            assert!(
                sql.contains(&format!("ADD COLUMN IF NOT EXISTS {column}")),
                "子网迁移少了 {column}"
            );
        }
        // 安全组不在这一层；子网的 SG 是实例/ENI 的属性。
        assert!(!sql.contains("security_group"));
        assert!(sql.contains(super::NETWORK_CLOUD_ATTRIBUTES_VERSION));
    }

    #[test]
    fn software_listeners_migration_is_additive() {
        let sql = super::SOFTWARE_LISTENERS_SQL;
        assert!(sql.contains("ADD COLUMN IF NOT EXISTS listeners JSONB"));
        assert!(!sql.contains("NOT NULL"));
        assert!(sql.contains(super::SOFTWARE_LISTENERS_VERSION));
    }

    #[test]
    fn every_migration_records_its_own_version() {
        // `schema_migrations` 是「库里到底应用了哪些」的唯一凭据。0001 是在自己的 SQL 里
        // 插的，后来的迁移漏掉过一次 —— 查库会以为只应用了第一版。
        for migration in super::MIGRATIONS {
            assert!(
                migration.sql.contains(migration.version),
                "{} 没有把自己记进 schema_migrations",
                migration.version
            );
            assert!(
                migration.sql.contains("ON CONFLICT"),
                "{} 的版本插入必须幂等（迁移每次启动都会重放）",
                migration.version
            );
        }
    }

    #[test]
    fn instance_endpoint_migration_keeps_history_and_indexes_the_live_path() {
        let sql = super::INSTANCE_ENDPOINT_SQL;
        assert!(sql.contains("CREATE TABLE IF NOT EXISTS instance_endpoint"));
        // 关闭地址只写 valid_to，不删行：历史地址要查得到。
        assert!(sql.contains("valid_to"));
        assert!(sql.contains("WHERE valid_to IS NULL"));
        // 不冗余归属列：查询侧走 service_instance → runtime_binding。
        assert!(!sql.contains("host_id UUID"));
        assert!(!sql.contains("process_id UUID"));
    }

    #[test]
    fn the_miss_counter_defaults_to_zero_so_legacy_rows_are_live() {
        // 升级前的存量主机没有计数：默认 0 = 存活，不能因为缺失列就把老资产全标退役。
        let sql = super::HOST_ARCH_PRESENCE_SQL;
        assert!(sql.contains("miss_count BIGINT NOT NULL DEFAULT 0"));
    }

    #[test]
    fn software_migration_lands_the_customer_domain_and_the_artifact_dictionary() {
        let sql = super::SOFTWARE_FINGERPRINT_SQL;
        for table in [
            "software_artifact",
            "software_instance",
            "software_fingerprint",
            "software_instance_observation",
            "software_artifact_path",
        ] {
            assert!(
                sql.contains(&format!("CREATE TABLE IF NOT EXISTS {table}")),
                "software migration should create {table}"
            );
        }
    }

    #[test]
    fn software_migration_keeps_identity_rules_in_the_schema() {
        let sql = super::SOFTWARE_FINGERPRINT_SQL;
        // 一个部署位只能有一行：否则同一份软件每轮采样都可能给不同身份。
        assert!(sql.contains("UNIQUE (host_id, anchor_kind, anchor_value)"));
        // 允许「没有 ID」，不允许「假装有 ID」。
        assert!(sql.contains("software_instance_identity_or_reason"));
        assert!(
            sql.contains("current_artifact_id IS NOT NULL OR identity_missing_reason IS NOT NULL")
        );
    }

    #[test]
    fn software_migration_does_not_resurrect_the_package_view() {
        // `software_installation` 已并入 `software_instance`（2026-11-08）。
        // 它一旦回流，就会出现两套客户域模型、两条 join、两份会漂的事实。
        let sql = super::SOFTWARE_FINGERPRINT_SQL;
        assert!(!sql.contains("CREATE TABLE IF NOT EXISTS software_installation"));
    }

    #[test]
    fn library_migration_lands_instances_and_scan_summary() {
        let sql = super::LIBRARY_INSTANCE_SQL;
        assert!(sql.contains("CREATE TABLE IF NOT EXISTS library_instance"));
        assert!(sql.contains("CREATE TABLE IF NOT EXISTS library_scan"));
        // 身份是主机 + 规范路径，不是 soname（双源命名会抖动）。
        assert!(sql.contains("UNIQUE (host_id, real_path)"));
        // 三态加载状态落成文本，默认 unknown 而不是 false。
        assert!(sql.contains("loaded TEXT NOT NULL DEFAULT 'unknown'"));
        assert!(sql.contains(super::LIBRARY_INSTANCE_VERSION));
        assert!(sql.contains("ON CONFLICT (version) DO NOTHING"));
    }

    #[test]
    fn host_exposure_extended_fact_migration_is_registered_and_idempotent() {
        let sql = super::HOST_EXPOSURE_EXTENDED_FACT_SQL;
        assert!(sql.contains("CREATE TABLE IF NOT EXISTS host_exposure_extended_fact"));
        assert!(sql.contains("host_id UUID PRIMARY KEY REFERENCES host_inventory(host_id)"));
        for column in [
            "network_exposure_level INTEGER",
            "threat_level TEXT NOT NULL",
            "listeners JSONB NOT NULL DEFAULT '[]'::jsonb",
            "reachability JSONB NOT NULL DEFAULT '[]'::jsonb",
            "observed_at TIMESTAMPTZ NOT NULL",
        ] {
            assert!(sql.contains(column), "缺列定义 {column}");
        }
        assert!(sql.contains(super::HOST_EXPOSURE_EXTENDED_FACT_VERSION));
        assert!(sql.contains("ON CONFLICT (version) DO NOTHING"));
        assert!(
            super::MIGRATIONS
                .iter()
                .any(|migration| migration.version == super::HOST_EXPOSURE_EXTENDED_FACT_VERSION)
        );
    }

    #[test]
    fn host_exposure_reachability_directions_migration_is_registered_and_idempotent() {
        let sql = super::HOST_EXPOSURE_REACHABILITY_DIRECTIONS_SQL;
        assert!(
            sql.contains(
                "ALTER TABLE host_exposure_extended_fact ADD COLUMN IF NOT EXISTS reachability_directions JSONB NOT NULL DEFAULT '[]'::jsonb"
            ) || sql.contains("ADD COLUMN IF NOT EXISTS reachability_directions JSONB NOT NULL DEFAULT '[]'::jsonb")
        );
        assert!(sql.contains(super::HOST_EXPOSURE_REACHABILITY_DIRECTIONS_VERSION));
        assert!(sql.contains("ON CONFLICT (version) DO NOTHING"));
        assert!(super::MIGRATIONS.iter().any(|migration| {
            migration.version == super::HOST_EXPOSURE_REACHABILITY_DIRECTIONS_VERSION
        }));
    }

    #[test]
    fn host_agent_identity_migration_is_idempotent_and_edge_only() {
        let sql = super::HOST_AGENT_IDENTITY_SQL;
        assert!(sql.contains("CREATE TABLE IF NOT EXISTS host_agent_identity"));
        // 只回填 edge scope：云侧 producer 不是 agent，不能写进身份表。
        assert!(sql.contains("ingest_scope LIKE 'atlas.in.edge.%'"));
        assert!(sql.contains("ON CONFLICT (version) DO NOTHING"));
        assert!(
            super::MIGRATIONS
                .iter()
                .any(|migration| migration.version == super::HOST_AGENT_IDENTITY_VERSION)
        );
    }

    #[test]
    fn business_unit_migration_is_idempotent_and_scoped() {
        let sql = super::BUSINESS_UNIT_SQL;
        assert!(sql.contains("CREATE TABLE IF NOT EXISTS business_unit"));
        assert!(sql.contains("CREATE TABLE IF NOT EXISTS business_membership"));
        // external_id 只在来源内唯一：不同 CMDB 的 `bu-commerce` 不能撞。
        assert!(
            sql.contains("ON business_unit (tenant_id, source_system, external_id)"),
            "external_id 的唯一索引必须带 source_system"
        );
        // 同一资产对同一单元只有一个 active 行；同一资产最多一个 active primary。
        assert!(sql.contains("idx_business_membership_open"));
        assert!(sql.contains("idx_business_membership_primary"));
        // 推断抑制表随模型一起建，避免 P1 再改一次 schema。
        assert!(sql.contains("CREATE TABLE IF NOT EXISTS business_membership_suppression"));
        // 迁移全量重放，必须幂等。
        assert!(sql.contains("ON CONFLICT (version) DO NOTHING"));
        assert!(
            super::MIGRATIONS
                .iter()
                .any(|migration| migration.version == super::BUSINESS_UNIT_VERSION)
        );
    }

    #[test]
    fn external_id_uniqueness_survives_a_null_source_system() {
        let sql = super::BUSINESS_UNIT_EXTERNAL_ID_NORM_SQL;
        // 手工单元没有 source_system：唯一索引必须把 NULL 归一成空串。
        assert!(sql.contains("COALESCE(source_system, '')"));
        assert!(sql.contains("idx_business_unit_external_id_norm"));
        // 历史重复要清掉，否则建唯一索引会直接把启动打挂。
        let cleanup = sql.find("row_number()").expect("dedupe step");
        let create = sql.find("CREATE UNIQUE INDEX").expect("create index");
        assert!(cleanup < create, "先清重复再建唯一索引");
        assert!(sql.contains("ON CONFLICT (version) DO NOTHING"));
        assert!(super::MIGRATIONS.iter().any(|migration| {
            migration.version == super::BUSINESS_UNIT_EXTERNAL_ID_NORM_VERSION
        }));
    }

    #[test]
    fn business_unit_name_uniqueness_migration_is_registered() {
        let sql = super::BUSINESS_UNIT_NAME_UNIQUE_SQL;
        let cleanup = sql.find("row_number()").expect("dedupe step");
        let create = sql.find("CREATE UNIQUE INDEX").expect("create index");
        assert!(cleanup < create, "先清重复再建唯一索引");
        assert!(sql.contains("lower(btrim(name))"), "空白 / 大小写不能绕过");
        assert!(
            sql.contains("WHERE state = 'active'"),
            "只约束生效中的单元：退役单元保留原名，不占名字"
        );
        assert!(sql.contains("UPDATE business_unit"), "真库重名要落成 (2)");
        assert!(sql.contains("ON CONFLICT (version) DO NOTHING"));
        assert!(
            super::MIGRATIONS
                .iter()
                .any(|migration| { migration.version == super::BUSINESS_UNIT_NAME_UNIQUE_VERSION })
        );
    }

    #[test]
    fn process_extended_fact_migration_is_registered_and_idempotent() {
        let sql = super::PROCESS_EXTENDED_FACT_SQL;
        assert!(
            sql.contains("ADD COLUMN IF NOT EXISTS identity"),
            "进程表补身份令牌列"
        );
        assert!(
            sql.contains("UPDATE process_runtime_state"),
            "老进程行要从 external_ref 回填 identity"
        );
        assert!(
            sql.contains("split_part(external_ref, ':pid:' || pid::text || ':'"),
            "回填按 external_ref 的 :pid:<pid>: 分隔取 identity"
        );
        assert!(sql.contains("CREATE TABLE IF NOT EXISTS process_extended_fact"));
        assert!(sql.contains("process_id UUID PRIMARY KEY REFERENCES process_runtime_state"));
        assert!(sql.contains("ON CONFLICT (version) DO NOTHING"));
        assert!(
            super::MIGRATIONS
                .iter()
                .any(|migration| migration.version == super::PROCESS_EXTENDED_FACT_VERSION)
        );
    }

    #[test]
    fn secure_access_system_migration_is_registered() {
        let sql = super::SECURE_ACCESS_SYSTEM_SQL;
        assert!(sql.contains("CREATE TABLE IF NOT EXISTS secure_access_system"));
        assert!(
            sql.contains("ADD COLUMN IF NOT EXISTS system_id"),
            "单元要能挂到系统上，且重放幂等"
        );
        assert!(sql.contains("WHERE state = 'active'"), "系统名只约束生效行");
        assert!(sql.contains("ON CONFLICT (version) DO NOTHING"));
        assert!(
            super::MIGRATIONS
                .iter()
                .any(|migration| { migration.version == super::SECURE_ACCESS_SYSTEM_VERSION })
        );
    }

    #[test]
    fn load_balancer_migration_is_registered_and_idempotent() {
        let sql = super::LOAD_BALANCER_SQL;
        assert!(sql.contains("CREATE TABLE IF NOT EXISTS load_balancer"));
        assert!(sql.contains("ADD COLUMN IF NOT EXISTS source_system"));
        assert!(sql.contains("ADD COLUMN IF NOT EXISTS source_tier"));
        assert!(sql.contains("UNIQUE INDEX IF NOT EXISTS idx_load_balancer_external_ref"));
        assert!(sql.contains(
            "ALTER TABLE network_interface_ip ADD COLUMN IF NOT EXISTS public_address_external_ref"
        ));
        assert!(sql.contains("ON CONFLICT (version) DO NOTHING"));
        assert!(
            super::MIGRATIONS
                .iter()
                .any(|migration| migration.version == super::LOAD_BALANCER_VERSION)
        );
    }

    #[test]
    fn host_exposure_external_evidence_migration_is_registered_and_idempotent() {
        let sql = super::HOST_EXPOSURE_EXTERNAL_EVIDENCE_SQL;
        for column in ["external_probes", "external_targets", "external_claims"] {
            assert!(
                sql.contains(&format!(
                    "ADD COLUMN IF NOT EXISTS {column} JSONB NOT NULL DEFAULT '[]'::jsonb"
                )),
                "missing column {column}"
            );
        }
        assert!(sql.contains(super::HOST_EXPOSURE_EXTERNAL_EVIDENCE_VERSION));
        assert!(sql.contains("ON CONFLICT (version) DO NOTHING"));
        assert!(super::MIGRATIONS.iter().any(|migration| {
            migration.version == super::HOST_EXPOSURE_EXTERNAL_EVIDENCE_VERSION
        }));
    }

    #[test]
    fn host_exposure_external_reachability_migration_is_registered_and_idempotent() {
        let sql = super::HOST_EXPOSURE_EXTERNAL_REACHABILITY_SQL;
        assert!(sql.contains(
            "ADD COLUMN IF NOT EXISTS external_reachability JSONB NOT NULL DEFAULT '[]'::jsonb"
        ));
        assert!(sql.contains(super::HOST_EXPOSURE_EXTERNAL_REACHABILITY_VERSION));
        assert!(sql.contains("ON CONFLICT (version) DO NOTHING"));
        assert!(super::MIGRATIONS.iter().any(|migration| {
            migration.version == super::HOST_EXPOSURE_EXTERNAL_REACHABILITY_VERSION
        }));
    }

    #[test]
    fn cloud_network_first_tier_migration_is_registered_and_complete() {
        let sql = super::CLOUD_NETWORK_FIRST_TIER_SQL;
        for table in [
            "network_interface",
            "network_interface_ip",
            "vpc_peering",
            "cloud_network",
            "cloud_network_attachment",
            "security_group",
            "security_group_binding",
            "nat_gateway",
            "public_address",
            "network_acl",
            "public_address_binding",
            "network_acl_association",
        ] {
            assert!(
                sql.contains(&format!("CREATE TABLE IF NOT EXISTS {table}")),
                "缺表 {table}"
            );
            assert!(
                sql.contains(&format!(
                    "ALTER TABLE {table} ADD COLUMN IF NOT EXISTS source_system"
                )),
                "{table} 缺 source_system 预留列"
            );
            assert!(
                sql.contains(&format!(
                    "ALTER TABLE {table} ADD COLUMN IF NOT EXISTS source_tier"
                )),
                "{table} 缺 source_tier 预留列"
            );
        }
        assert!(
            sql.contains(
                "ALTER TABLE host_net_assoc ADD COLUMN IF NOT EXISTS network_interface_id"
            )
        );
        assert!(sql.contains("ADD COLUMN IF NOT EXISTS network_interface_external_ref"));
        assert!(sql.contains("UNIQUE INDEX IF NOT EXISTS idx_public_address_identity"));
        assert!(
            sql.contains("UNIQUE INDEX IF NOT EXISTS idx_public_address_external_ref"),
            "有地址 ID 的 PublicAddress 要在账号内唯一"
        );
        for table in [
            "network_interface",
            "vpc_peering",
            "cloud_network",
            "security_group",
            "nat_gateway",
            "network_acl",
        ] {
            assert!(
                sql.contains(&format!(
                    "UNIQUE INDEX IF NOT EXISTS idx_{table}_external_ref"
                )),
                "{table} 缺 (tenant_id, external_ref) 唯一索引"
            );
        }
        assert!(sql.contains("WHERE valid_to IS NULL"));
        assert!(sql.contains("ON CONFLICT (version) DO NOTHING"));
        assert!(
            super::MIGRATIONS
                .iter()
                .any(|migration| migration.version == super::CLOUD_NETWORK_FIRST_TIER_VERSION)
        );
    }

    #[test]
    fn host_os_type_migration_is_idempotent_and_registered() {
        let sql = super::HOST_OS_TYPE_SQL;
        assert!(sql.contains("ADD COLUMN IF NOT EXISTS os_type"));
        assert!(sql.contains("ON CONFLICT (version) DO NOTHING"));
        assert!(
            super::MIGRATIONS
                .iter()
                .any(|migration| migration.version == super::HOST_OS_TYPE_VERSION)
        );
    }
}
