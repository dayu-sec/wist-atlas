//! 通用云网络对象文档 SQL（表名/主键列来自受控枚举，不接收外部输入）。

use atlas_domain::TenantId;
use uuid::Uuid;

use crate::StorageResult;
use crate::cloud_network::NetworkInterfaceIpRow;

pub(super) const DELETE_NETWORK_INTERFACE_IPS: &str = "DELETE FROM network_interface_ip WHERE tenant_id = NULLIF($1, '')::uuid \
     AND network_interface_id = NULLIF($2, '')::uuid";
pub(super) const UPSERT_NETWORK_INTERFACE_IP: &str = "INSERT INTO network_interface_ip \
     (network_interface_id, tenant_id, address, family, is_primary, public_ip_address) \
     VALUES (\
       NULLIF($1, '')::uuid, NULLIF($2, '')::uuid, $3, $4, \
       NULLIF($5, '')::boolean, NULLIF($6, '')) \
     ON CONFLICT (network_interface_id, address) DO UPDATE SET \
       tenant_id = EXCLUDED.tenant_id, \
       family = EXCLUDED.family, \
       is_primary = EXCLUDED.is_primary, \
       public_ip_address = EXCLUDED.public_ip_address";
pub(super) const LIST_NETWORK_INTERFACE_IPS: &str = "SELECT network_interface_id::text, tenant_id::text, address, family, \
            COALESCE(is_primary::text, ''), COALESCE(public_ip_address, '') \
     FROM network_interface_ip \
     WHERE tenant_id = NULLIF($1, '')::uuid AND network_interface_id = NULLIF($2, '')::uuid \
     ORDER BY address ASC";

pub(super) fn parse_network_interface_ip_row(
    row: Vec<String>,
) -> StorageResult<NetworkInterfaceIpRow> {
    let field = |index: usize| row.get(index).cloned().unwrap_or_default();
    let network_interface_id = Uuid::parse_str(field(0).trim())
        .map_err(|err| crate::operation_failed(format!("invalid network_interface_id: {err}")))?;
    let tenant_id = Uuid::parse_str(field(1).trim())
        .map_err(|err| crate::operation_failed(format!("invalid tenant_id: {err}")))?;
    let is_primary = match field(4).trim() {
        "" => None,
        "t" | "true" | "1" => Some(true),
        "f" | "false" | "0" => Some(false),
        other => {
            return Err(crate::operation_failed(format!(
                "invalid is_primary boolean: {other}"
            )));
        }
    };
    let non_empty = |index: usize| {
        let value = field(index);
        (!value.is_empty()).then_some(value)
    };
    Ok(NetworkInterfaceIpRow {
        network_interface_id,
        tenant_id: TenantId(tenant_id),
        address: field(2),
        family: field(3),
        is_primary,
        public_ip_address: non_empty(5),
    })
}

pub(super) fn upsert_sql(table: &str, id_col: &str) -> String {
    format!(
        "INSERT INTO {table} ({id_col}, tenant_id, cloud_account, region, status, external_ref, \
         stale_at, valid_from, valid_to, source_system, source_tier, data, created_at, \
         updated_at, last_inventory_at) \
         VALUES (\
           NULLIF($1, '')::uuid, \
           NULLIF($2, '')::uuid, \
           NULLIF(NULLIF($3, '')::jsonb->>'cloud_account', ''), \
           NULLIF(NULLIF($3, '')::jsonb->>'region', ''), \
           NULLIF(NULLIF($3, '')::jsonb->>'status', ''), \
           NULLIF(NULLIF($3, '')::jsonb->>'external_ref', ''), \
           NULLIF(NULLIF($3, '')::jsonb->>'stale_at', '')::timestamptz, \
           COALESCE(NULLIF(NULLIF($3, '')::jsonb->'validity'->>'valid_from', ''), \
                    NULLIF($4, ''))::timestamptz, \
           NULLIF(NULLIF($3, '')::jsonb->'validity'->>'valid_to', '')::timestamptz, \
           NULLIF(NULLIF($3, '')::jsonb->>'source_system', ''), \
           NULLIF(NULLIF($3, '')::jsonb->>'source_tier', ''), \
           NULLIF($3, '')::jsonb, \
           NULLIF($4, '')::timestamptz, \
           NULLIF($5, '')::timestamptz, \
           COALESCE(NULLIF(NULLIF($3, '')::jsonb->>'last_inventory_at', ''), NULLIF($5, ''))::timestamptz\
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upsert_sql_binds_json_payload_as_text() {
        // 参数统一按 String 绑定；裸 `$3::jsonb` 会让 PG 把参数推断成 jsonb，
        // tokio-postgres 序列化字符串时直接报 `error serializing parameter 2`。
        let sql = upsert_sql("network_interface", "network_interface_id");
        assert!(sql.contains("NULLIF($3, '')::jsonb"), "{sql}");
        assert!(!sql.contains("$3::jsonb"), "{sql}");
    }
}
