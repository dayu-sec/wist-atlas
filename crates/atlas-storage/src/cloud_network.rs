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
}

impl CloudTable {
    pub const ALL: [CloudTable; 11] = [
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
