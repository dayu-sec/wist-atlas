use atlas_domain::TenantId;
use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::StorageResult;
use crate::cloud_network::{
    AsyncCloudNetworkStore, CloudNetworkStore, CloudTable, NetworkInterfaceIpRow,
};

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

    fn replace_network_interface_ips(
        &self,
        tenant_id: TenantId,
        network_interface_id: Uuid,
        rows: &[NetworkInterfaceIpRow],
    ) -> StorageResult<()> {
        self.with_state(|state| {
            let key = format!("{}:{}", tenant_id.0, network_interface_id);
            if rows.is_empty() {
                state.network_interface_ips.remove(&key);
            } else {
                state.network_interface_ips.insert(key, rows.to_vec());
            }
        })
    }

    fn list_network_interface_ips(
        &self,
        tenant_id: TenantId,
        network_interface_id: Uuid,
    ) -> StorageResult<Vec<NetworkInterfaceIpRow>> {
        self.with_state(|state| {
            state
                .network_interface_ips
                .get(&format!("{}:{}", tenant_id.0, network_interface_id))
                .cloned()
                .unwrap_or_default()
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
