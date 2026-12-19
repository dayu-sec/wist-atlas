//! 通用云网络对象文档 SQL（表名/主键列来自受控枚举，不接收外部输入）。

pub(super) fn upsert_sql(table: &str, id_col: &str) -> String {
    format!(
        "INSERT INTO {table} ({id_col}, tenant_id, cloud_account, region, status, external_ref, \
         stale_at, valid_from, valid_to, source_system, source_tier, data, created_at, \
         updated_at, last_inventory_at) \
         VALUES (\
           NULLIF($1, '')::uuid, \
           NULLIF($2, '')::uuid, \
           NULLIF($3::jsonb->>'cloud_account', ''), \
           NULLIF($3::jsonb->>'region', ''), \
           NULLIF($3::jsonb->>'status', ''), \
           NULLIF($3::jsonb->>'external_ref', ''), \
           NULLIF($3::jsonb->>'stale_at', '')::timestamptz, \
           COALESCE(NULLIF($3::jsonb->'validity'->>'valid_from', ''), \
                    NULLIF($4, ''))::timestamptz, \
           NULLIF($3::jsonb->'validity'->>'valid_to', '')::timestamptz, \
           NULLIF($3::jsonb->>'source_system', ''), \
           NULLIF($3::jsonb->>'source_tier', ''), \
           $3::jsonb, \
           NULLIF($4, '')::timestamptz, \
           NULLIF($5, '')::timestamptz, \
           COALESCE(NULLIF($3::jsonb->>'last_inventory_at', ''), NULLIF($5, ''))::timestamptz\
         ) \
         ON CONFLICT ({id_col}) DO UPDATE SET \
           cloud_account = EXCLUDED.cloud_account, \
           region = EXCLUDED.region, \
           status = EXCLUDED.status, \
           external_ref = EXCLUDED.external_ref, \
           stale_at = EXCLUDED.stale_at, \
           valid_from = EXCLUDED.valid_from, \
           valid_to = EXCLUDED.valid_to, \
           source_system = EXCLUDED.source_system, \
           source_tier = EXCLUDED.source_tier, \
           data = EXCLUDED.data, \
           created_at = EXCLUDED.created_at, \
           updated_at = EXCLUDED.updated_at, \
           last_inventory_at = EXCLUDED.last_inventory_at"
    )
}

pub(super) fn list_sql(table: &str, id_col: &str) -> String {
    format!(
        "SELECT data::text FROM {table} WHERE tenant_id = NULLIF($1, '')::uuid ORDER BY {id_col} ASC"
    )
}

pub(super) fn get_sql(table: &str, id_col: &str) -> String {
    format!(
        "SELECT data::text FROM {table} WHERE tenant_id = NULLIF($1, '')::uuid \
         AND {id_col} = NULLIF($2, '')::uuid"
    )
}
