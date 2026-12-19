use atlas_domain::TenantId;
use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::StorageResult;
use crate::cloud_network::{CloudNetworkStore, CloudTable};
use crate::postgres::{PostgresExecutor, PostgresTopologyStore};

impl<E> CloudNetworkStore for PostgresTopologyStore<E>
where
    E: PostgresExecutor,
{
    fn upsert_cloud_document(
        &self,
        table: CloudTable,
        id: Uuid,
        tenant_id: TenantId,
        data: &str,
        created_at: DateTime<Utc>,
        updated_at: DateTime<Utc>,
    ) -> StorageResult<()> {
        self.executor.upsert_cloud_doc(
            table.table_name(),
            table.id_column(),
            &id.to_string(),
            &tenant_id.0.to_string(),
            data,
            &created_at.to_rfc3339(),
            &updated_at.to_rfc3339(),
        )
    }

    fn list_cloud_documents(
        &self,
        table: CloudTable,
        tenant_id: TenantId,
    ) -> StorageResult<Vec<String>> {
        self.executor.list_cloud_docs(
            table.table_name(),
            table.id_column(),
            &tenant_id.0.to_string(),
        )
    }

    fn get_cloud_document(
        &self,
        table: CloudTable,
        tenant_id: TenantId,
        id: Uuid,
    ) -> StorageResult<Option<String>> {
        self.executor.get_cloud_doc(
            table.table_name(),
            table.id_column(),
            &tenant_id.0.to_string(),
            &id.to_string(),
        )
    }
}
