use atlas_domain::TenantId;
use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::StorageResult;
use crate::cloud_network::{
    CloudDocPage, CloudDocPageQuery, CloudNetworkStore, CloudTable, NetworkInterfaceIpRow,
};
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

    fn list_cloud_documents_page(
        &self,
        table: CloudTable,
        tenant_id: TenantId,
        query: &CloudDocPageQuery,
    ) -> StorageResult<CloudDocPage> {
        self.executor.list_cloud_docs_page(
            table.table_name(),
            table.id_column(),
            &tenant_id.0.to_string(),
            query,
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

    fn replace_network_interface_ips(
        &self,
        tenant_id: TenantId,
        network_interface_id: Uuid,
        rows: &[NetworkInterfaceIpRow],
    ) -> StorageResult<()> {
        self.executor.replace_network_interface_ips(
            &tenant_id.0.to_string(),
            &network_interface_id.to_string(),
            rows,
        )
    }

    fn list_network_interface_ips(
        &self,
        tenant_id: TenantId,
        network_interface_id: Uuid,
    ) -> StorageResult<Vec<NetworkInterfaceIpRow>> {
        self.executor
            .list_network_interface_ips(&tenant_id.0.to_string(), &network_interface_id.to_string())
    }
}
