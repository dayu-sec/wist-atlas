//! 通用云网络对象文档 SQL（表名/主键列来自受控枚举，不接收外部输入）。

use atlas_domain::TenantId;
use uuid::Uuid;

use crate::StorageResult;
use crate::cloud_network::{CloudDocPageQuery, CloudDocPredicate, NetworkInterfaceIpRow};

pub(super) const DELETE_NETWORK_INTERFACE_IPS: &str = "DELETE FROM network_interface_ip WHERE tenant_id = NULLIF($1, '')::uuid \
     AND network_interface_id = NULLIF($2, '')::uuid";
pub(super) const UPSERT_NETWORK_INTERFACE_IP: &str = "INSERT INTO network_interface_ip \
     (network_interface_id, tenant_id, address, family, is_primary, public_ip_address, \
      public_address_external_ref) \
     VALUES (\
       NULLIF($1, '')::uuid, NULLIF($2, '')::uuid, $3, $4, \
       NULLIF($5, '')::boolean, NULLIF($6, ''), NULLIF($7, '')) \
     ON CONFLICT (network_interface_id, address) DO UPDATE SET \
       tenant_id = EXCLUDED.tenant_id, \
       family = EXCLUDED.family, \
       is_primary = EXCLUDED.is_primary, \
       public_ip_address = EXCLUDED.public_ip_address, \
       public_address_external_ref = EXCLUDED.public_address_external_ref";
pub(super) const LIST_NETWORK_INTERFACE_IPS: &str = "SELECT network_interface_id::text, tenant_id::text, address, family, \
            COALESCE(is_primary::text, ''), COALESCE(public_ip_address, ''), \
            COALESCE(public_address_external_ref, '') \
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
        public_address_external_ref: non_empty(6),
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

fn is_identifier(value: &str) -> bool {
    !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn json_array_values_param(values: &[String]) -> StorageResult<String> {
    if values.is_empty() {
        return Err(crate::operation_failed(
            "cloud doc predicate values must not be empty",
        ));
    }
    if values.iter().any(|value| value.contains(',')) {
        return Err(crate::operation_failed(
            "cloud doc predicate values must not contain commas",
        ));
    }
    Ok(values.join(","))
}

/// 生成 keyset 分页查询 SQL 与参数。
///
/// 排序与游标在数据库内完成，过滤条件直接下推到 JSONB / 冗余列，
/// 不再把租户全部文档读进内存。
pub(super) fn page_sql(
    table: &str,
    id_col: &str,
    tenant: &str,
    query: &CloudDocPageQuery,
) -> StorageResult<(String, Vec<String>)> {
    if !is_identifier(table) || !is_identifier(id_col) {
        return Err(crate::operation_failed(
            "invalid table or id column identifier",
        ));
    }
    let mut params = vec![tenant.to_string()];
    let mut sql = format!("SELECT data::text FROM {table} WHERE tenant_id = NULLIF($1, '')::uuid");
    if !query.include_deleted {
        sql.push_str(" AND stale_at IS NULL");
    }
    if let Some(after) = query.after {
        params.push(after.to_string());
        sql.push_str(&format!(
            " AND {id_col} > NULLIF(${}, '')::uuid",
            params.len()
        ));
    }
    for predicate in &query.predicates {
        match predicate {
            CloudDocPredicate::JsonTextEq { field, value } => {
                if !is_identifier(field) {
                    return Err(crate::operation_failed("invalid json field identifier"));
                }
                params.push(value.clone());
                sql.push_str(&format!(" AND data->>'{field}' = ${}", params.len()));
            }
            CloudDocPredicate::JsonTextEqOr { fields, value } => {
                if fields.is_empty() || fields.iter().any(|field| !is_identifier(field)) {
                    return Err(crate::operation_failed("invalid json field identifier"));
                }
                params.push(value.clone());
                let placeholder = params.len();
                let ors: Vec<String> = fields
                    .iter()
                    .map(|field| format!("data->>'{field}' = ${placeholder}"))
                    .collect();
                sql.push_str(&format!(" AND ({})", ors.join(" OR ")));
            }
            CloudDocPredicate::JsonTextAny { field, values } => {
                if !is_identifier(field) {
                    return Err(crate::operation_failed("invalid json field identifier"));
                }
                let joined = json_array_values_param(values)?;
                params.push(joined);
                sql.push_str(&format!(
                    " AND data->>'{field}' = ANY(string_to_array(${}, ','))",
                    params.len()
                ));
            }
            CloudDocPredicate::JsonArrayElemTextAny {
                array_field,
                elem_field,
                values,
            } => {
                if !is_identifier(array_field) || !is_identifier(elem_field) {
                    return Err(crate::operation_failed("invalid json field identifier"));
                }
                let joined = json_array_values_param(values)?;
                params.push(joined);
                sql.push_str(&format!(
                    " AND EXISTS (SELECT 1 FROM jsonb_array_elements(COALESCE(data->'{array_field}', '[]'::jsonb)) AS elem WHERE elem->>'{elem_field}' = ANY(string_to_array(${}, ',')))",
                    params.len()
                ));
            }
        }
    }
    params.push((query.limit + 1).to_string());
    sql.push_str(&format!(
        " ORDER BY {id_col} ASC LIMIT NULLIF(${}, '')::bigint",
        params.len()
    ));
    Ok((sql, params))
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

    #[test]
    fn page_sql_pushes_filters_cursor_and_limit() {
        let after = Uuid::new_v4();
        let query = CloudDocPageQuery {
            include_deleted: false,
            after: Some(after),
            limit: 20,
            predicates: vec![
                CloudDocPredicate::JsonTextEq {
                    field: "cloud_account",
                    value: "tencent:1300000000".to_string(),
                },
                CloudDocPredicate::JsonTextEqOr {
                    fields: &["external_ref", "identity_key"],
                    value: "203.0.113.1".to_string(),
                },
                CloudDocPredicate::JsonTextAny {
                    field: "address",
                    values: vec!["203.0.113.1".to_string(), "203.0.113.2".to_string()],
                },
                CloudDocPredicate::JsonArrayElemTextAny {
                    array_field: "private_ips",
                    elem_field: "address",
                    values: vec!["10.0.0.1".to_string()],
                },
            ],
        };
        let (sql, params) = page_sql(
            "network_interface",
            "network_interface_id",
            "tenant-1",
            &query,
        )
        .unwrap();
        assert!(sql.contains("tenant_id = NULLIF($1, '')::uuid"), "{sql}");
        assert!(sql.contains("stale_at IS NULL"), "{sql}");
        assert!(
            sql.contains("network_interface_id > NULLIF($2, '')::uuid"),
            "{sql}"
        );
        assert!(sql.contains("data->>'cloud_account' = $3"), "{sql}");
        assert!(
            sql.contains("data->>'external_ref' = $4 OR data->>'identity_key' = $4"),
            "{sql}"
        );
        assert!(
            sql.contains("data->>'address' = ANY(string_to_array($5, ','))"),
            "{sql}"
        );
        assert!(sql.contains("jsonb_array_elements"), "{sql}");
        assert!(sql.contains("ORDER BY network_interface_id ASC"), "{sql}");
        assert!(sql.contains("LIMIT NULLIF($7, '')::bigint"), "{sql}");
        assert_eq!(params.len(), 7);
        assert_eq!(params[0], "tenant-1");
        assert_eq!(params[1], after.to_string());
        assert_eq!(params[3], "203.0.113.1");
        assert_eq!(params[4], "203.0.113.1,203.0.113.2");
        assert_eq!(params[6], "21");

        let deleted = CloudDocPageQuery {
            include_deleted: true,
            after: None,
            limit: 5,
            predicates: Vec::new(),
        };
        let (sql, params) = page_sql("nat_gateway", "nat_gateway_id", "t", &deleted).unwrap();
        assert!(!sql.contains("stale_at IS NULL"), "{sql}");
        assert_eq!(params, vec!["t".to_string(), "6".to_string()]);
        assert!(page_sql("bad table", "id", "t", &deleted).is_err());
    }
}
