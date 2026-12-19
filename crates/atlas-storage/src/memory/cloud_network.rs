use atlas_domain::TenantId;
use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::StorageResult;
use crate::cloud_network::{AsyncCloudNetworkStore, CloudNetworkStore, CloudTable};

use super::InMemoryTopologyStore;

impl CloudNetworkStore for InMemoryTopologyStore {
    fn upsert_cloud_document(
        &self,
        table: CloudTable,
        id: Uuid,
        tenant_id: TenantId,
        data: &str,
        _created_at: DateTime<Utc>,
        _updated_at: DateTime<Utc>,
    ) -> StorageResult<()> {
        self.with_state(|state| {
            state
                .cloud_documents
                .entry(table.table_name().to_string())
                .or_default()
                .insert(id.to_string(), (tenant_id.0.to_string(), data.to_string()));
        })
    }

    fn list_cloud_documents(
        &self,
        table: CloudTable,
        tenant_id: TenantId,
    ) -> StorageResult<Vec<String>> {
        self.with_state(|state| {
            let rows: Vec<String> = state
                .cloud_documents
                .get(table.table_name())
                .map(|docs| {
                    docs.iter()
                        .filter(|(_, (tenant, _))| tenant == &tenant_id.0.to_string())
                        .map(|(_, (_, data))| data.clone())
                        .collect()
                })
                .unwrap_or_default();
            rows
        })
    }

    fn get_cloud_document(
        &self,
        table: CloudTable,
        tenant_id: TenantId,
        id: Uuid,
    ) -> StorageResult<Option<String>> {
        self.with_state(|state| {
            state
                .cloud_documents
                .get(table.table_name())
                .and_then(|docs| docs.get(&id.to_string()))
                .filter(|(tenant, _)| tenant == &tenant_id.0.to_string())
                .map(|(_, data)| data.clone())
        })
    }
}

impl AsyncCloudNetworkStore for InMemoryTopologyStore {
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
