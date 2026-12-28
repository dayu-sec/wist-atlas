use atlas_domain::TenantId;
use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::StorageResult;
use crate::cloud_network::{
    AsyncCloudNetworkStore, CloudDocPage, CloudDocPageQuery, CloudNetworkStore, CloudTable,
    NetworkInterfaceIpRow,
};
use crate::postgres::{LivePostgresExecutor, MemoryPostgresExecutor, PostgresTopologyStore};

impl AsyncCloudNetworkStore for PostgresTopologyStore<MemoryPostgresExecutor> {
    async fn upsert_cloud_document(
        &self,
        table: CloudTable,
        id: Uuid,
        tenant_id: TenantId,
        data: &str,
        created_at: DateTime<Utc>,
        updated_at: DateTime<Utc>,
    ) -> StorageResult<()> {
        CloudNetworkStore::upsert_cloud_document(
            self, table, id, tenant_id, data, created_at, updated_at,
        )
    }

    async fn list_cloud_documents(
        &self,
        table: CloudTable,
        tenant_id: TenantId,
    ) -> StorageResult<Vec<String>> {
        CloudNetworkStore::list_cloud_documents(self, table, tenant_id)
    }

    async fn get_cloud_document(
        &self,
        table: CloudTable,
        tenant_id: TenantId,
        id: Uuid,
    ) -> StorageResult<Option<String>> {
        CloudNetworkStore::get_cloud_document(self, table, tenant_id, id)
    }

    async fn replace_network_interface_ips(
        &self,
        tenant_id: TenantId,
        network_interface_id: Uuid,
        rows: &[NetworkInterfaceIpRow],
    ) -> StorageResult<()> {
        CloudNetworkStore::replace_network_interface_ips(
            self,
            tenant_id,
            network_interface_id,
            rows,
        )
    }

    async fn list_network_interface_ips(
        &self,
        tenant_id: TenantId,
        network_interface_id: Uuid,
    ) -> StorageResult<Vec<NetworkInterfaceIpRow>> {
        CloudNetworkStore::list_network_interface_ips(self, tenant_id, network_interface_id)
    }
}

impl AsyncCloudNetworkStore for PostgresTopologyStore<LivePostgresExecutor> {
    async fn upsert_cloud_document(
        &self,
        table: CloudTable,
        id: Uuid,
        tenant_id: TenantId,
        data: &str,
        created_at: DateTime<Utc>,
        updated_at: DateTime<Utc>,
    ) -> StorageResult<()> {
        self.executor
            .upsert_cloud_doc_async(
                table.table_name(),
                table.id_column(),
                &id.to_string(),
                &tenant_id.0.to_string(),
                data,
                &created_at.to_rfc3339(),
                &updated_at.to_rfc3339(),
            )
            .await
    }

    async fn list_cloud_documents(
        &self,
        table: CloudTable,
        tenant_id: TenantId,
    ) -> StorageResult<Vec<String>> {
        self.executor
            .list_cloud_docs_async(
                table.table_name(),
                table.id_column(),
                &tenant_id.0.to_string(),
            )
            .await
    }

    async fn list_cloud_documents_page(
        &self,
        table: CloudTable,
        tenant_id: TenantId,
        query: &CloudDocPageQuery,
    ) -> StorageResult<CloudDocPage> {
        self.executor
            .list_cloud_docs_page_async(
                table.table_name(),
                table.id_column(),
                &tenant_id.0.to_string(),
                query,
            )
            .await
    }

    async fn get_cloud_document(
        &self,
        table: CloudTable,
        tenant_id: TenantId,
        id: Uuid,
    ) -> StorageResult<Option<String>> {
        self.executor
            .get_cloud_doc_async(
                table.table_name(),
                table.id_column(),
                &tenant_id.0.to_string(),
                &id.to_string(),
            )
            .await
    }

    async fn replace_network_interface_ips(
        &self,
        tenant_id: TenantId,
        network_interface_id: Uuid,
        rows: &[NetworkInterfaceIpRow],
    ) -> StorageResult<()> {
        self.executor
            .exec_async(
                super::super::cloud_doc::DELETE_NETWORK_INTERFACE_IPS,
                &[tenant_id.0.to_string(), network_interface_id.to_string()],
            )
            .await?;
        for row in rows {
            self.executor
                .exec_async(
                    super::super::cloud_doc::UPSERT_NETWORK_INTERFACE_IP,
                    &[
                        network_interface_id.to_string(),
                        tenant_id.0.to_string(),
                        row.address.clone(),
                        row.family.clone(),
                        row.is_primary.map(|v| v.to_string()).unwrap_or_default(),
                        row.public_ip_address.clone().unwrap_or_default(),
                    ],
                )
                .await?;
        }
        Ok(())
    }

    async fn list_network_interface_ips(
        &self,
        tenant_id: TenantId,
        network_interface_id: Uuid,
    ) -> StorageResult<Vec<NetworkInterfaceIpRow>> {
        let rows = self
            .executor
            .query_rows_async(
                super::super::cloud_doc::LIST_NETWORK_INTERFACE_IPS,
                &[tenant_id.0.to_string(), network_interface_id.to_string()],
            )
            .await?;
        rows.into_iter()
            .map(super::super::cloud_doc::parse_network_interface_ip_row)
            .collect()
    }
}
