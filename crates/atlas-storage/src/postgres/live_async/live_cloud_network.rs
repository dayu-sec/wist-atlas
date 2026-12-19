use atlas_domain::TenantId;
use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::StorageResult;
use crate::cloud_network::{AsyncCloudNetworkStore, CloudNetworkStore, CloudTable};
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
}
