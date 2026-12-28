//! 第一梯队网络对象的通用文档存储接口。
//!
//! 领域字段以 JSON 文档形式存放在按对象类型命名的表中（`data JSONB`）；
//! 这样 JSONB 字段可以无损往返，同时 Memory / Postgres 双实现保持同一套语义。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::StorageResult;

/// 第一梯队涉及的表（对象表与关系表）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CloudTable {
    NetworkInterface,
    VpcPeering,
    CloudNetwork,
    CloudNetworkAttachment,
    SecurityGroup,
    SecurityGroupBinding,
    NatGateway,
    NetworkAcl,
    PublicAddress,
    PublicAddressBinding,
    NetworkAclAssociation,
    LoadBalancer,
}

impl CloudTable {
    pub const ALL: [CloudTable; 12] = [
        CloudTable::NetworkInterface,
        CloudTable::VpcPeering,
        CloudTable::CloudNetwork,
        CloudTable::CloudNetworkAttachment,
        CloudTable::SecurityGroup,
        CloudTable::SecurityGroupBinding,
        CloudTable::NatGateway,
        CloudTable::NetworkAcl,
        CloudTable::PublicAddress,
        CloudTable::PublicAddressBinding,
        CloudTable::NetworkAclAssociation,
        CloudTable::LoadBalancer,
    ];

    pub fn table_name(self) -> &'static str {
        match self {
            Self::NetworkInterface => "network_interface",
            Self::VpcPeering => "vpc_peering",
            Self::CloudNetwork => "cloud_network",
            Self::CloudNetworkAttachment => "cloud_network_attachment",
            Self::SecurityGroup => "security_group",
            Self::SecurityGroupBinding => "security_group_binding",
            Self::NatGateway => "nat_gateway",
            Self::NetworkAcl => "network_acl",
            Self::PublicAddress => "public_address",
            Self::PublicAddressBinding => "public_address_binding",
            Self::NetworkAclAssociation => "network_acl_association",
            Self::LoadBalancer => "load_balancer",
        }
    }

    pub fn id_column(self) -> &'static str {
        match self {
            Self::NetworkInterface => "network_interface_id",
            Self::VpcPeering => "vpc_peering_id",
            Self::CloudNetwork => "cloud_network_id",
            Self::CloudNetworkAttachment => "attachment_id",
            Self::SecurityGroup => "security_group_id",
            Self::SecurityGroupBinding => "binding_id",
            Self::NatGateway => "nat_gateway_id",
            Self::NetworkAcl => "network_acl_id",
            Self::PublicAddress => "public_address_id",
            Self::PublicAddressBinding => "binding_id",
            Self::NetworkAclAssociation => "association_id",
            Self::LoadBalancer => "load_balancer_id",
        }
    }
}

/// `network_interface_ip` 子表行（owned child，随 ENI 物化替换）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkInterfaceIpRow {
    pub network_interface_id: Uuid,
    pub tenant_id: atlas_domain::TenantId,
    pub address: String,
    pub family: String,
    pub is_primary: Option<bool>,
    pub public_ip_address: Option<String>,
    pub public_address_external_ref: Option<String>,
}

/// 云网络文档分页查询谓词。
///
/// 只暴露受控的 JSONB 字段比较形式，值一律参数化；表名/列名/字段名由调用方从代码常量传入。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloudDocPredicate {
    /// `data->>'field' = value`
    JsonTextEq { field: &'static str, value: String },
    /// `data->>'f1' = value OR data->>'f2' = value`
    JsonTextEqOr {
        fields: &'static [&'static str],
        value: String,
    },
    /// `data->>'field' IN (values...)`（values 不得含逗号）
    JsonTextAny {
        field: &'static str,
        values: Vec<String>,
    },
    /// JSON 数组字段中任一元素的 `elem_field` 命中 values 之一（values 不得含逗号）
    JsonArrayElemTextAny {
        array_field: &'static str,
        elem_field: &'static str,
        values: Vec<String>,
    },
}

/// 云网络文档分页查询。
#[derive(Debug, Clone)]
pub struct CloudDocPageQuery {
    pub include_deleted: bool,
    pub after: Option<Uuid>,
    pub limit: usize,
    pub predicates: Vec<CloudDocPredicate>,
}

impl Default for CloudDocPageQuery {
    fn default() -> Self {
        Self {
            include_deleted: false,
            after: None,
            limit: 50,
            predicates: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct CloudDocPage {
    pub docs: Vec<String>,
    pub has_more: bool,
}

fn json_text_eq(doc: &serde_json::Value, field: &str, value: &str) -> bool {
    doc.get(field).and_then(serde_json::Value::as_str) == Some(value)
}

pub(crate) fn predicate_matches(doc: &serde_json::Value, predicate: &CloudDocPredicate) -> bool {
    match predicate {
        CloudDocPredicate::JsonTextEq { field, value } => json_text_eq(doc, field, value),
        CloudDocPredicate::JsonTextEqOr { fields, value } => {
            fields.iter().any(|field| json_text_eq(doc, field, value))
        }
        CloudDocPredicate::JsonTextAny { field, values } => doc
            .get(*field)
            .and_then(serde_json::Value::as_str)
            .is_some_and(|value| values.iter().any(|item| item == value)),
        CloudDocPredicate::JsonArrayElemTextAny {
            array_field,
            elem_field,
            values,
        } => doc
            .get(*array_field)
            .and_then(serde_json::Value::as_array)
            .is_some_and(|items| {
                items.iter().any(|item| {
                    item.get(*elem_field)
                        .and_then(serde_json::Value::as_str)
                        .is_some_and(|value| values.iter().any(|wanted| wanted == value))
                })
            }),
    }
}

/// 内存/替身 store 使用的通用分页过滤（与 PostgreSQL 下推语义一致）。
pub fn filter_cloud_doc_page(
    table_name: &str,
    id_field: &str,
    docs: Vec<String>,
    query: &CloudDocPageQuery,
) -> StorageResult<CloudDocPage> {
    let mut rows: Vec<(Uuid, String)> = Vec::with_capacity(docs.len());
    for text in docs {
        let value: serde_json::Value = serde_json::from_str(&text).map_err(|err| {
            crate::operation_failed(format!("invalid {table_name} document json: {err}"))
        })?;
        let Some(id) = value
            .get(id_field)
            .and_then(serde_json::Value::as_str)
            .and_then(|raw| Uuid::parse_str(raw).ok())
        else {
            return Err(crate::operation_failed(format!(
                "{table_name} document missing valid {id_field}"
            )));
        };
        let deleted = value.get("stale_at").is_some_and(|stale| !stale.is_null());
        if !query.include_deleted && deleted {
            continue;
        }
        if query.after.is_some_and(|cursor| id <= cursor) {
            continue;
        }
        if !query
            .predicates
            .iter()
            .all(|predicate| predicate_matches(&value, predicate))
        {
            continue;
        }
        rows.push((id, text));
    }
    rows.sort_by_key(|(id, _)| *id);
    let has_more = rows.len() > query.limit;
    rows.truncate(query.limit);
    Ok(CloudDocPage {
        docs: rows.into_iter().map(|(_, text)| text).collect(),
        has_more,
    })
}

pub trait CloudNetworkStore {
    fn upsert_cloud_document(
        &self,
        table: CloudTable,
        id: Uuid,
        tenant_id: atlas_domain::TenantId,
        data: &str,
        created_at: DateTime<Utc>,
        updated_at: DateTime<Utc>,
    ) -> StorageResult<()>;

    fn list_cloud_documents(
        &self,
        table: CloudTable,
        tenant_id: atlas_domain::TenantId,
    ) -> StorageResult<Vec<String>>;

    fn list_cloud_documents_page(
        &self,
        table: CloudTable,
        tenant_id: atlas_domain::TenantId,
        query: &CloudDocPageQuery,
    ) -> StorageResult<CloudDocPage> {
        let docs = self.list_cloud_documents(table, tenant_id)?;
        filter_cloud_doc_page(table.table_name(), table.id_column(), docs, query)
    }

    fn get_cloud_document(
        &self,
        table: CloudTable,
        tenant_id: atlas_domain::TenantId,
        id: Uuid,
    ) -> StorageResult<Option<String>>;

    fn replace_network_interface_ips(
        &self,
        tenant_id: atlas_domain::TenantId,
        network_interface_id: Uuid,
        rows: &[NetworkInterfaceIpRow],
    ) -> StorageResult<()>;

    fn list_network_interface_ips(
        &self,
        tenant_id: atlas_domain::TenantId,
        network_interface_id: Uuid,
    ) -> StorageResult<Vec<NetworkInterfaceIpRow>>;
}

#[allow(async_fn_in_trait)]
pub trait AsyncCloudNetworkStore: Sync {
    async fn upsert_cloud_document(
        &self,
        table: CloudTable,
        id: Uuid,
        tenant_id: atlas_domain::TenantId,
        data: &str,
        created_at: DateTime<Utc>,
        updated_at: DateTime<Utc>,
    ) -> StorageResult<()>;

    async fn list_cloud_documents(
        &self,
        table: CloudTable,
        tenant_id: atlas_domain::TenantId,
    ) -> StorageResult<Vec<String>>;

    async fn list_cloud_documents_page(
        &self,
        table: CloudTable,
        tenant_id: atlas_domain::TenantId,
        query: &CloudDocPageQuery,
    ) -> StorageResult<CloudDocPage> {
        let docs = self.list_cloud_documents(table, tenant_id).await?;
        filter_cloud_doc_page(table.table_name(), table.id_column(), docs, query)
    }

    async fn get_cloud_document(
        &self,
        table: CloudTable,
        tenant_id: atlas_domain::TenantId,
        id: Uuid,
    ) -> StorageResult<Option<String>>;

    async fn replace_network_interface_ips(
        &self,
        tenant_id: atlas_domain::TenantId,
        network_interface_id: Uuid,
        rows: &[NetworkInterfaceIpRow],
    ) -> StorageResult<()>;

    async fn list_network_interface_ips(
        &self,
        tenant_id: atlas_domain::TenantId,
        network_interface_id: Uuid,
    ) -> StorageResult<Vec<NetworkInterfaceIpRow>>;
}
