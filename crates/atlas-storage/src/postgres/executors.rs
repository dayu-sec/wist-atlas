use std::sync::Arc;

use tokio_postgres::{NoTls, types::ToSql};

use crate::{StorageResult, lock_failed, operation_failed};

use super::{FrameExecutor, FrameTxError, PostgresExecutor, row_decode::row_to_strings, sql};

#[derive(Debug, Clone, Default)]
pub struct RecordingExecutor {
    calls: std::sync::Arc<std::sync::Mutex<Vec<(String, Vec<String>)>>>,
}

impl RecordingExecutor {
    pub fn calls(&self) -> Vec<(String, Vec<String>)> {
        self.calls
            .lock()
            .expect("recording executor poisoned")
            .clone()
    }
}

#[derive(Debug, Clone, Default)]
/// 真库的替身：只为单测/演示存在。
///
/// **不模拟** CHECK 约束、`GREATEST/LEAST` 等列级合并、`LIMIT/OFFSET` 与 `ORDER BY`
/// —— 依赖这些语义的用例必须走 `real_postgres_*`（`WIST_ATLAS_TEST_DATABASE_URL`）。
pub struct MemoryPostgresExecutor {
    state: std::sync::Arc<std::sync::Mutex<MemoryPostgresState>>,
    /// 故障注入（单测专用）：`exec` 的 SQL 包含该片段时返回错误。
    /// 真库靠 PG 事务验证回滚，替身靠它。
    fail_on_sql: std::sync::Arc<std::sync::Mutex<Option<String>>>,
}

impl MemoryPostgresExecutor {
    /// 之后的 `exec` 只要 SQL 包含 `fragment` 就报错。
    pub fn fail_on_sql(&self, fragment: impl Into<String>) {
        if let Ok(mut slot) = self.fail_on_sql.lock() {
            *slot = Some(fragment.into());
        }
    }
}

#[derive(Clone)]
pub struct LivePostgresExecutor {
    client: Arc<tokio_postgres::Client>,
    /// 开帧事务时要另开一条连接；连接串只在建实例时拿到，所以留一份。
    connection_string: Arc<str>,
}

tokio::task_local! {
    /// 当前帧的事务连接：`in_frame_transaction` 期间所有语句都走它。
    ///
    /// 事务绑定在连接上，复用共享连接会被并发帧交错（A 的 BEGIN 里跑 B 的写）。
    static FRAME_CLIENT: Arc<tokio_postgres::Client>;
}

#[derive(Debug, Clone, Default)]
struct MemoryPostgresState {
    hosts: std::collections::BTreeMap<String, Vec<String>>,
    services: std::collections::BTreeMap<String, Vec<String>>,
    network_domains: std::collections::BTreeMap<String, Vec<String>>,
    network_segments: std::collections::BTreeMap<String, Vec<String>>,
    elastic_ips: std::collections::BTreeMap<String, Vec<String>>,
    host_net_assocs: std::collections::BTreeMap<String, Vec<String>>,
    host_runtime_states: std::collections::BTreeMap<String, Vec<String>>,
    process_runtime_states: std::collections::BTreeMap<String, Vec<String>>,
    process_extended_facts: std::collections::BTreeMap<String, Vec<String>>,
    host_exposure_facts: std::collections::BTreeMap<String, Vec<String>>,
    container_runtimes: std::collections::BTreeMap<String, Vec<String>>,
    service_instances: std::collections::BTreeMap<String, Vec<String>>,
    instance_endpoints: std::collections::BTreeMap<String, Vec<String>>,
    runtime_bindings: std::collections::BTreeMap<String, Vec<String>>,
    subjects: std::collections::BTreeMap<String, Vec<String>>,
    responsibility_assignments: std::collections::BTreeMap<String, Vec<String>>,
    ingest_jobs: std::collections::BTreeMap<String, Vec<String>>,
    /// key = `tenant_id:cloud_account`（对齐真表的主键）。
    retirement_owners: std::collections::BTreeMap<String, Vec<String>>,
    software_artifacts: std::collections::BTreeMap<String, Vec<String>>,
    software_instances: std::collections::BTreeMap<String, Vec<String>>,
    software_fingerprints: std::collections::BTreeMap<String, Vec<String>>,
    software_instance_observations: std::collections::BTreeMap<String, Vec<String>>,
    software_artifact_paths: std::collections::BTreeMap<String, Vec<String>>,
    library_instances: std::collections::BTreeMap<String, Vec<String>>,
    library_scans: std::collections::BTreeMap<String, Vec<String>>,
    /// table -> id -> (tenant_id, data)。
    cloud_docs:
        std::collections::BTreeMap<String, std::collections::BTreeMap<String, (String, String)>>,
    /// `tenant_id:network_interface_id` -> ENI 私网 IP 子表行。
    network_interface_ips:
        std::collections::BTreeMap<String, Vec<crate::cloud_network::NetworkInterfaceIpRow>>,
}

/// 对齐 SQL 的 `LIMIT/OFFSET`：`limit_idx`/`offset_idx` 是该 SQL 里两个参数的位置。
/// 调用方会翻页取全量（见 `list_live_endpoints` / `list_bindings_for_instance`），
/// 替身若忽略分页，取满一页的循环会永远取到同一批。
fn page_rows<T>(
    rows: impl Iterator<Item = T>,
    params: &[String],
    limit_idx: usize,
    offset_idx: usize,
) -> Vec<T> {
    let limit = params
        .get(limit_idx)
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(usize::MAX);
    let offset = params
        .get(offset_idx)
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);
    rows.skip(offset).take(limit).collect()
}

impl FrameExecutor for RecordingExecutor {}

impl FrameExecutor for MemoryPostgresExecutor {
    /// 用快照回滚模拟 `BEGIN … COMMIT`，让「半帧不能落库」在单测里可验证。
    ///
    /// 真库靠事务；替身没这个能力，就在进入时拍一份状态，出错时盖回去。
    async fn in_frame_transaction<T, E, Fut>(&self, framed: Fut) -> Result<T, FrameTxError<E>>
    where
        Fut: std::future::Future<Output = Result<T, E>>,
    {
        let snapshot = match self.state.lock() {
            Ok(state) => state.clone(),
            Err(_) => return Err(FrameTxError::Transaction(lock_failed())),
        };
        let result = framed.await;
        if result.is_err() {
            match self.state.lock() {
                Ok(mut state) => *state = snapshot,
                Err(_) => return Err(FrameTxError::Transaction(lock_failed())),
            }
        }
        result.map_err(FrameTxError::Inner)
    }
}

impl PostgresExecutor for RecordingExecutor {
    fn exec(&self, sql: &str, params: &[String]) -> StorageResult<u64> {
        self.calls
            .lock()
            .map_err(|_| lock_failed())?
            .push((sql.to_string(), params.to_vec()));
        Ok(1)
    }

    fn query_rows(&self, sql: &str, params: &[String]) -> StorageResult<Vec<Vec<String>>> {
        self.calls
            .lock()
            .map_err(|_| lock_failed())?
            .push((sql.to_string(), params.to_vec()));
        Ok(Vec::new())
    }

    fn exec_batch(&self, sql: &str) -> StorageResult<()> {
        self.calls
            .lock()
            .map_err(|err| operation_failed(err.to_string()))?
            .push((sql.to_string(), Vec::new()));
        Ok(())
    }

    fn reset_public_schema(&self) -> StorageResult<()> {
        self.calls
            .lock()
            .map_err(|err| operation_failed(err.to_string()))?
            .push((sql::RESET_PUBLIC_SCHEMA.to_string(), Vec::new()));
        Ok(())
    }
}

impl PostgresExecutor for MemoryPostgresExecutor {
    fn exec(&self, sql: &str, params: &[String]) -> StorageResult<u64> {
        if let Ok(slot) = self.fail_on_sql.lock() {
            if slot
                .as_deref()
                .is_some_and(|fragment| sql.contains(fragment))
            {
                return Err(operation_failed("injected failure"));
            }
        }
        let mut state = self.state.lock().map_err(|_| lock_failed())?;

        match sql {
            value if value == sql::UPSERT_HOST => {
                // 与真 PG 一致：按主键 host_id 覆盖。真库里 machine_id 撞唯一索引会报错，
                // 这里不模拟——那属于「数据错了」，测试应当用真实 PG 跑。
                state.hosts.insert(params[0].clone(), params.to_vec());
            }
            value if value == sql::UPSERT_SERVICE => {
                state.services.insert(params[0].clone(), params.to_vec());
            }
            value if value == sql::UPSERT_NETWORK_DOMAIN => {
                state
                    .network_domains
                    .insert(params[0].clone(), params.to_vec());
            }
            value if value == sql::UPSERT_NETWORK_SEGMENT => {
                state
                    .network_segments
                    .insert(params[0].clone(), params.to_vec());
            }
            value if value == sql::UPSERT_RETIREMENT_OWNER => {
                state
                    .retirement_owners
                    .insert(format!("{}:{}", params[0], params[1]), params.to_vec());
            }
            value if value == sql::UPSERT_ELASTIC_IP => {
                state.elastic_ips.insert(params[0].clone(), params.to_vec());
            }
            value if value == sql::UPSERT_HOST_NET_ASSOC => {
                state
                    .host_net_assocs
                    .insert(params[0].clone(), params.to_vec());
            }
            value if value == sql::UPSERT_HOST_RUNTIME_STATE => {
                state
                    .host_runtime_states
                    .insert(format!("{}:{}", params[0], params[1]), params.to_vec());
            }
            value if value == sql::UPSERT_PROCESS_RUNTIME_STATE => {
                state
                    .process_runtime_states
                    .insert(params[0].clone(), params.to_vec());
            }
            value if value == sql::UPSERT_PROCESS_EXTENDED_FACT => {
                // 对齐 SQL 的 `WHERE EXCLUDED.observed_at >= ...`：旧调查事实不覆盖新事实。
                match state.process_extended_facts.get(&params[0]) {
                    Some(row) if params[11] < row[11] => {}
                    _ => {
                        state
                            .process_extended_facts
                            .insert(params[0].clone(), params.to_vec());
                    }
                }
            }
            value if value == sql::UPSERT_HOST_EXPOSURE_EXTENDED_FACT => {
                // 对齐 SQL 的 `WHERE EXCLUDED.observed_at >= ...`：旧调查事实不覆盖新事实。
                match state.host_exposure_facts.get(&params[0]) {
                    Some(row) if params[6] < row[6] => {}
                    _ => {
                        state
                            .host_exposure_facts
                            .insert(params[0].clone(), params.to_vec());
                    }
                }
            }
            value if value == sql::UPSERT_CONTAINER_RUNTIME => {
                state
                    .container_runtimes
                    .insert(params[0].clone(), params.to_vec());
            }
            value if value == sql::UPSERT_SERVICE_INSTANCE => {
                state
                    .service_instances
                    .insert(params[0].clone(), params.to_vec());
            }
            value if value == sql::UPSERT_INSTANCE_ENDPOINT => {
                // 对齐 SQL 里的 CASE：窗口未关保留最早起点，关过又重开则重新计。
                match state.instance_endpoints.get(&params[0]) {
                    Some(row) if row[8].is_empty() => {
                        let mut next = params.to_vec();
                        if row[7] < next[7] {
                            next[7] = row[7].clone();
                        }
                        state.instance_endpoints.insert(params[0].clone(), next);
                    }
                    _ => {
                        state
                            .instance_endpoints
                            .insert(params[0].clone(), params.to_vec());
                    }
                }
            }
            value if value == sql::CLOSE_INSTANCE_ENDPOINT => {
                // 对齐 SQL 的 `AND valid_to IS NULL`：已关闭的行不能再被改写。
                let at = params[1].clone();
                if let Some(row) = state.instance_endpoints.get_mut(&params[0]) {
                    if row[8].is_empty() {
                        row[8] = at.clone();
                        row[10] = at;
                    }
                }
            }
            value if value == sql::UPSERT_RUNTIME_BINDING => {
                // 对齐 SQL 里的两个 CASE（列 7=valid_from、列 8=valid_to）：
                // 开放窗口与「迟到旧证据」都保留最早起点；关过的窗口只接受
                // 不早于旧终点的新一轮观测。
                match state.runtime_bindings.get(&params[0]) {
                    Some(row) => {
                        let old_from = row[7].clone();
                        let old_closed_at = if row[8].is_empty() {
                            None
                        } else {
                            Some(row[8].clone())
                        };
                        let mut next = params.to_vec();
                        let late_replay = old_closed_at
                            .as_deref()
                            .map(|closed_at| next[8].is_empty() && next[7].as_str() < closed_at)
                            .unwrap_or(false);
                        if old_closed_at.is_none() || late_replay {
                            if old_from < next[7] {
                                next[7] = old_from;
                            }
                        }
                        if late_replay {
                            next[8] = old_closed_at.expect("checked above");
                        }
                        state.runtime_bindings.insert(params[0].clone(), next);
                    }
                    None => {
                        state
                            .runtime_bindings
                            .insert(params[0].clone(), params.to_vec());
                    }
                }
            }
            value if value == sql::UPSERT_SUBJECT => {
                state.subjects.insert(params[0].clone(), params.to_vec());
            }
            value if value == sql::UPSERT_RESPONSIBILITY_ASSIGNMENT => {
                state
                    .responsibility_assignments
                    .insert(params[0].clone(), params.to_vec());
            }
            value if value == sql::UPSERT_INGEST_JOB => {
                state.ingest_jobs.insert(params[0].clone(), params.to_vec());
            }
            value if value == sql::UPSERT_SOFTWARE_ARTIFACT => {
                state
                    .software_artifacts
                    .insert(params[0].clone(), params.to_vec());
            }
            value if value == sql::UPSERT_SOFTWARE_INSTANCE => {
                // 位置寻址：(host_id, anchor_kind, anchor_value)。
                state.software_instances.insert(
                    format!("{}:{}:{}", params[2], params[3], params[4]),
                    params.to_vec(),
                );
            }
            value if value == sql::UPSERT_SOFTWARE_FINGERPRINT => {
                state.software_fingerprints.insert(
                    format!("{}:{}:{}", params[0], params[1], params[2]),
                    params.to_vec(),
                );
            }
            value if value == sql::UPSERT_SOFTWARE_INSTANCE_OBSERVATION => {
                state.software_instance_observations.insert(
                    format!("{}:{}:{}", params[0], params[1], params[2]),
                    params.to_vec(),
                );
            }
            value if value == sql::UPSERT_SOFTWARE_ARTIFACT_PATH => {
                state
                    .software_artifact_paths
                    .insert(format!("{}:{}", params[0], params[1]), params.to_vec());
            }
            value if value == sql::MARK_SOFTWARE_INSTANCE_STALE => {
                for row in state.software_instances.values_mut() {
                    if row[0] == params[0] {
                        row[16] = params[1].clone();
                    }
                }
            }
            value if value == sql::UPSERT_LIBRARY_INSTANCE => {
                // 位置寻址：(host_id, real_path)，与真库的 ON CONFLICT 同口径：
                // 保留原 library_id / first_seen_at，last_seen_at 取更晚的。
                let key = format!("{}:{}", params[2], params[5]);
                if let Some(existing) = state.library_instances.get_mut(&key) {
                    let mut next = params.to_vec();
                    next[0] = existing[0].clone();
                    next[15] = existing[15].clone();
                    if next[16] < existing[16] {
                        next[16] = existing[16].clone();
                    }
                    *existing = next;
                } else {
                    state.library_instances.insert(key, params.to_vec());
                }
            }
            value if value == sql::MARK_LIBRARY_INSTANCE_STALE => {
                for row in state.library_instances.values_mut() {
                    if row[0] == params[0] {
                        row[17] = params[1].clone();
                    }
                }
            }
            value if value == sql::UPSERT_LIBRARY_SCAN => {
                if let Some(existing) = state.library_scans.get_mut(&params[0]) {
                    // 与真库的 `WHERE EXCLUDED.observed_at >= existing` 同口径。
                    if params[9] >= existing[9] {
                        *existing = params.to_vec();
                    }
                } else {
                    state
                        .library_scans
                        .insert(params[0].clone(), params.to_vec());
                }
            }
            _ => {}
        }

        Ok(1)
    }

    fn upsert_cloud_doc(
        &self,
        table: &str,
        _id_col: &str,
        id: &str,
        tenant: &str,
        data: &str,
        _created_at: &str,
        _updated_at: &str,
    ) -> StorageResult<()> {
        let mut state = self.state.lock().map_err(|_| lock_failed())?;
        state
            .cloud_docs
            .entry(table.to_string())
            .or_default()
            .insert(id.to_string(), (tenant.to_string(), data.to_string()));
        Ok(())
    }

    fn list_cloud_docs(
        &self,
        table: &str,
        _id_col: &str,
        tenant: &str,
    ) -> StorageResult<Vec<String>> {
        let state = self.state.lock().map_err(|_| lock_failed())?;
        Ok(state
            .cloud_docs
            .get(table)
            .map(|docs| {
                docs.iter()
                    .filter(|(_, (row_tenant, _))| row_tenant == tenant)
                    .map(|(_, (_, data))| data.clone())
                    .collect()
            })
            .unwrap_or_default())
    }

    fn get_cloud_doc(
        &self,
        table: &str,
        _id_col: &str,
        tenant: &str,
        id: &str,
    ) -> StorageResult<Option<String>> {
        let state = self.state.lock().map_err(|_| lock_failed())?;
        Ok(state
            .cloud_docs
            .get(table)
            .and_then(|docs| docs.get(id))
            .filter(|(row_tenant, _)| row_tenant == tenant)
            .map(|(_, data)| data.clone()))
    }

    fn replace_network_interface_ips(
        &self,
        tenant: &str,
        network_interface_id: &str,
        rows: &[crate::cloud_network::NetworkInterfaceIpRow],
    ) -> StorageResult<()> {
        let mut state = self.state.lock().map_err(|_| lock_failed())?;
        state
            .network_interface_ips
            .insert(format!("{tenant}:{network_interface_id}"), rows.to_vec());
        Ok(())
    }

    fn list_network_interface_ips(
        &self,
        tenant: &str,
        network_interface_id: &str,
    ) -> StorageResult<Vec<crate::cloud_network::NetworkInterfaceIpRow>> {
        let state = self.state.lock().map_err(|_| lock_failed())?;
        Ok(state
            .network_interface_ips
            .get(&format!("{tenant}:{network_interface_id}"))
            .cloned()
            .unwrap_or_default())
    }

    fn query_rows(&self, sql: &str, params: &[String]) -> StorageResult<Vec<Vec<String>>> {
        let state = self.state.lock().map_err(|_| lock_failed())?;

        let rows = match sql {
            value if value == sql::GET_HOST => {
                state.hosts.get(&params[0]).into_iter().cloned().collect()
            }
            value if value == sql::GET_SERVICE => state
                .services
                .get(&params[0])
                .into_iter()
                .cloned()
                .collect(),
            value if value == sql::LIST_HOSTS => state
                .hosts
                .values()
                .filter(|row| row[1] == params[0])
                .cloned()
                .collect(),
            value if value == sql::LIST_SERVICES => state
                .services
                .values()
                .filter(|row| row[1] == params[0])
                .cloned()
                .collect(),
            value if value == sql::LIST_ALL_HOSTS => state.hosts.values().cloned().collect(),
            value if value == sql::GET_NETWORK_SEGMENT => state
                .network_segments
                .get(&params[0])
                .into_iter()
                .cloned()
                .collect(),
            value if value == sql::LIST_ELASTIC_IPS => state
                .elastic_ips
                .values()
                .filter(|row| row[1] == params[0])
                .cloned()
                .collect(),
            value if value == sql::LIST_ALL_ELASTIC_IPS => {
                state.elastic_ips.values().cloned().collect()
            }
            value if value == sql::LIST_NETWORK_SEGMENTS => state
                .network_segments
                .values()
                .filter(|row| row[1] == params[0])
                .cloned()
                .collect(),
            value if value == sql::LIST_HOST_NET_ASSOCS => state
                .host_net_assocs
                .values()
                .filter(|row| row[2] == params[0])
                .cloned()
                .collect(),
            value if value == sql::LIST_HOST_RUNTIME_STATES => state
                .host_runtime_states
                .values()
                .filter(|row| row[0] == params[0])
                .cloned()
                .collect(),
            value if value == sql::LIST_PROCESS_RUNTIME_STATES => state
                .process_runtime_states
                .values()
                .filter(|row| row[2] == params[0])
                .cloned()
                .collect(),
            value if value == sql::LIST_PROCESS_EXTENDED_FACTS_FOR_HOST => {
                let rows = state
                    .process_extended_facts
                    .values()
                    .filter(|row| row[2] == params[0])
                    .cloned();
                page_rows(rows, params, 1, 2)
            }
            value if value == sql::GET_HOST_EXPOSURE_EXTENDED_FACT => state
                .host_exposure_facts
                .get(&params[0])
                .into_iter()
                .cloned()
                .collect(),
            value if value == sql::LIST_HOST_EXPOSURE_EXTENDED_FACTS => {
                // 列序：0=host_id 1=tenant_id 6=observed_at；对齐 SQL 的 ORDER BY
                // observed_at DESC, host_id ASC，再分页。
                let mut rows: Vec<Vec<String>> = state
                    .host_exposure_facts
                    .values()
                    .filter(|row| row[1] == params[0])
                    .cloned()
                    .collect();
                rows.sort_by(|left, right| right[6].cmp(&left[6]).then(left[0].cmp(&right[0])));
                page_rows(rows.into_iter(), params, 1, 2)
            }
            value if value == sql::LIST_CONTAINER_RUNTIMES_FOR_HOST => {
                // 内存替身自己做 WHERE host_id = ? AND stale_at IS NULL；
                // 列序：0=container_id 3=host_id 11=stale_at。
                state
                    .container_runtimes
                    .values()
                    .filter(|row| row[3] == params[0] && row[11].is_empty())
                    .cloned()
                    .collect()
            }
            value if value == sql::LIST_HOST_PROCESS_COUNTS => {
                // 内存替身自己算 GROUP BY：只数 stale_at（第 12 列）为空的存活进程。
                let mut counts: std::collections::BTreeMap<&str, i64> =
                    std::collections::BTreeMap::new();
                for row in state.process_runtime_states.values() {
                    if row[12].is_empty() {
                        *counts.entry(row[2].as_str()).or_insert(0) += 1;
                    }
                }
                // BTreeMap 已按 host_id 有序，与 SQL 的 ORDER BY host_id 对齐；分页在排序后。
                let limit = params[0].parse::<usize>().unwrap_or(usize::MAX);
                let offset = params[1].parse::<usize>().unwrap_or(0);
                counts
                    .into_iter()
                    .skip(offset)
                    .take(limit)
                    .map(|(host_id, count)| vec![host_id.to_string(), count.to_string()])
                    .collect()
            }
            value if value == sql::GET_SERVICE_INSTANCE => state
                .service_instances
                .get(&params[0])
                .into_iter()
                .cloned()
                .collect(),
            value if value == sql::LIST_SERVICE_INSTANCES => state
                .service_instances
                .values()
                .filter(|row| row[2] == params[0])
                .cloned()
                .collect(),
            value if value == sql::LIST_INSTANCE_ENDPOINTS => page_rows(
                state
                    .instance_endpoints
                    .values()
                    .filter(|row| row[2] == params[0] && row[8].is_empty())
                    .cloned(),
                params,
                1,
                2,
            ),
            value if value == sql::LIST_ENDPOINTS => {
                // 替身没有 JOIN：手动拼出 `端点 + 服务 + 主机 + 是否在容器` 四段。
                // 列序必须跟 `LIST_ENDPOINTS` 的 SELECT 一致（见 row_decode）。
                let wanted_host = params[1].as_str();
                let wanted_service = params[2].as_str();
                let wanted_port = params[3].as_str();
                let wanted_protocol = params[4].as_str();
                let mut rows: Vec<Vec<String>> = state
                    .instance_endpoints
                    .values()
                    .filter(|row| row[1] == params[0] && row[8].is_empty())
                    .filter(|row| wanted_port.is_empty() || row[4] == wanted_port)
                    .filter(|row| wanted_protocol.is_empty() || row[5] == wanted_protocol)
                    .filter_map(|row| {
                        let instance = state.service_instances.get(&row[2])?;
                        let service_id = instance[2].clone();
                        if !wanted_service.is_empty() && service_id != wanted_service {
                            return None;
                        }
                        let name = state.services.get(&service_id)?[5].clone();
                        // `LATERAL ... LIMIT 1`：多个活进程时取一个确定值（最小主机）。
                        let host_id = state
                            .runtime_bindings
                            .values()
                            .filter(|binding| {
                                binding[1] == row[2]
                                    && binding[2] == "Process"
                                    // 绑定带有效期（列 8 = valid_to）：封过口的是历史。
                                    && binding[8].is_empty()
                            })
                            .filter_map(|binding| {
                                state
                                    .process_runtime_states
                                    .get(&binding[3])
                                    .filter(|process| process[12].is_empty())
                                    .map(|process| process[2].clone())
                            })
                            .min()
                            .unwrap_or_default();
                        if !wanted_host.is_empty() && host_id != wanted_host {
                            return None;
                        }
                        let in_container = state.runtime_bindings.values().any(|binding| {
                            binding[1] == row[2]
                                && binding[2] == "Container"
                                && binding[8].is_empty()
                        });
                        let mut out = row.clone();
                        out.push(service_id);
                        out.push(name);
                        out.push(host_id);
                        out.push(in_container.to_string());
                        Some(out)
                    })
                    .collect();
                // `ORDER BY host_id, port, ...`：PG 的 ASC 默认 NULLS LAST。
                rows.sort_by(|left, right| {
                    left[13]
                        .is_empty()
                        .cmp(&right[13].is_empty())
                        .then(left[13].cmp(&right[13]))
                        .then(
                            left[4]
                                .parse::<i32>()
                                .ok()
                                .cmp(&right[4].parse::<i32>().ok()),
                        )
                        .then(left[5].cmp(&right[5]))
                        .then(left[3].cmp(&right[3]))
                        .then(left[0].cmp(&right[0]))
                });
                page_rows(rows.into_iter(), params, 5, 6)
            }
            value if value == sql::LIST_INSTANCE_IDS_FOR_HOST => {
                // 内存替身没有 JOIN：先按 host 找出存活进程，再筛出指向它们的 Process binding。
                let live_process_ids: std::collections::BTreeSet<&str> = state
                    .process_runtime_states
                    .values()
                    .filter(|row| row[2] == params[0] && row[12].is_empty())
                    .map(|row| row[0].as_str())
                    .collect();
                let mut instance_ids: Vec<String> = state
                    .runtime_bindings
                    .values()
                    .filter(|row| row[2] == "Process" && live_process_ids.contains(row[3].as_str()))
                    .map(|row| row[1].clone())
                    .collect();
                // DISTINCT 的语义：一个实例可能有多个进程绑定。
                instance_ids.sort();
                instance_ids.dedup();
                instance_ids.into_iter().map(|id| vec![id]).collect()
            }
            value if value == sql::GET_RUNTIME_BINDING => state
                .runtime_bindings
                .get(&params[0])
                .into_iter()
                .cloned()
                .collect(),
            value if value == sql::LIST_RUNTIME_BINDINGS_FOR_INSTANCE => page_rows(
                state
                    .runtime_bindings
                    .values()
                    .filter(|row| row[1] == params[0])
                    .cloned(),
                params,
                1,
                2,
            ),
            value if value == sql::LIST_RUNTIME_BINDINGS_FOR_OBJECT => state
                .runtime_bindings
                .values()
                .filter(|row| row[2] == params[0] && row[3] == params[1])
                .cloned()
                .collect(),
            value if value == sql::GET_SUBJECT => state
                .subjects
                .get(&params[0])
                .into_iter()
                .cloned()
                .collect(),
            value if value == sql::GET_INGEST_JOB => state
                .ingest_jobs
                .get(&params[0])
                .into_iter()
                .cloned()
                .collect(),
            value if value == sql::LIST_RESPONSIBILITY_ASSIGNMENTS_FOR_TARGET => state
                .responsibility_assignments
                .values()
                .filter(|row| row[3] == params[0] && row[4] == params[1])
                .cloned()
                .collect(),
            value if value == sql::LIST_NETWORK_DOMAINS => state
                .network_domains
                .values()
                .filter(|row| row[1] == params[0])
                .cloned()
                .collect(),
            // 只匹配前半段：后面是 `= NULLIF($1, '')::uuid` 还是 `= $1` 都该命中。
            // （真库那边必须写 `NULLIF($1,'')::uuid`，否则 `&str` 参数会被当成 uuid 序列化失败。）
            value if value == sql::GET_RETIREMENT_OWNER => state
                .retirement_owners
                .get(&format!("{}:{}", params[0], params[1]))
                .into_iter()
                .cloned()
                .collect(),
            value if value.contains("FROM network_domain WHERE network_domain_id") => state
                .network_domains
                .get(&params[0])
                .into_iter()
                .cloned()
                .collect(),
            value if value.contains("FROM subject WHERE tenant_id") => state
                .subjects
                .values()
                .filter(|row| row[1] == params[0])
                .cloned()
                .collect(),
            value if value.contains("FROM responsibility_assignment WHERE assignment_id") => state
                .responsibility_assignments
                .get(&params[0])
                .into_iter()
                .cloned()
                .collect(),
            value if value == sql::GET_SOFTWARE_ARTIFACT => state
                .software_artifacts
                .get(&params[0])
                .into_iter()
                .cloned()
                .collect(),
            value if value == sql::GET_SOFTWARE_INSTANCE => state
                .software_instances
                .values()
                .filter(|row| row[0] == params[0])
                .cloned()
                .collect(),
            value if value == sql::GET_SOFTWARE_INSTANCE_BY_ANCHOR => state
                .software_instances
                .values()
                .filter(|row| row[2] == params[0] && row[3] == params[1] && row[4] == params[2])
                .cloned()
                .collect(),
            value if value == sql::LIST_SOFTWARE_INSTANCES_FOR_HOST => state
                .software_instances
                .values()
                // 现役视图：stale_at（第 17 列）为空。
                .filter(|row| row[2] == params[0] && row[16].is_empty())
                .cloned()
                .collect(),
            value if value == sql::LIST_LIVE_SOFTWARE_INSTANCES => {
                // 跨主机视图要排除退役主机（它们的软件行不一定被标 stale）。
                let live_hosts: std::collections::BTreeSet<&str> = state
                    .hosts
                    .values()
                    .filter(|row| row[10].is_empty())
                    .map(|row| row[0].as_str())
                    .collect();
                let mut rows: Vec<Vec<String>> = state
                    .software_instances
                    .values()
                    .filter(|row| row[16].is_empty() && live_hosts.contains(row[2].as_str()))
                    .cloned()
                    .collect();
                // 与 SQL 的 `ORDER BY host_id, anchor_kind, anchor_value` 同口径：
                // 分页需要一个确定的顺序。
                rows.sort_by(|left, right| {
                    left[2]
                        .cmp(&right[2])
                        .then(left[3].cmp(&right[3]))
                        .then(left[4].cmp(&right[4]))
                });
                let limit: usize = params[0].parse().unwrap_or(0);
                let offset: usize = params[1].parse().unwrap_or(0);
                rows.into_iter().skip(offset).take(limit).collect()
            }
            value if value == sql::LIST_LIVE_SOFTWARE_INSTANCE_ANCHORS => state
                .software_instances
                .values()
                .filter(|row| row[2] == params[0] && row[16].is_empty())
                .map(|row| vec![row[0].clone(), row[3].clone(), row[4].clone()])
                .collect(),
            value if value == sql::LIST_SOFTWARE_FINGERPRINTS_FOR_HOST => state
                .software_fingerprints
                .values()
                .filter(|row| row[1] == params[0])
                .cloned()
                .collect(),
            value if value == sql::LIST_SOFTWARE_INSTANCE_OBSERVATIONS => state
                .software_instance_observations
                .values()
                .filter(|row| row[0] == params[0])
                .cloned()
                .collect(),
            value if value == sql::LIST_SOFTWARE_ARTIFACT_PATHS => state
                .software_artifact_paths
                .values()
                .filter(|row| row[0] == params[0])
                .cloned()
                .collect(),
            value if value == sql::GET_LIBRARY_INSTANCE => state
                .library_instances
                .values()
                .filter(|row| row[0] == params[0])
                .cloned()
                .collect(),
            value if value == sql::LIST_LIBRARIES_FOR_HOST => {
                let mut rows: Vec<Vec<String>> = state
                    .library_instances
                    .values()
                    .filter(|row| row[2] == params[0] && row[17].is_empty())
                    .cloned()
                    .collect();
                rows.sort_by(|left, right| left[3].cmp(&right[3]).then(left[5].cmp(&right[5])));
                page_rows(rows.into_iter(), params, 1, 2)
            }
            value if value == sql::LIST_LIVE_LIBRARIES => {
                let live_hosts: std::collections::BTreeSet<&str> = state
                    .hosts
                    .values()
                    .filter(|row| row[10].is_empty())
                    .map(|row| row[0].as_str())
                    .collect();
                let mut rows: Vec<Vec<String>> = state
                    .library_instances
                    .values()
                    .filter(|row| row[17].is_empty() && live_hosts.contains(row[2].as_str()))
                    .cloned()
                    .collect();
                rows.sort_by(|left, right| {
                    left[2]
                        .cmp(&right[2])
                        .then(left[3].cmp(&right[3]))
                        .then(left[5].cmp(&right[5]))
                });
                page_rows(rows.into_iter(), params, 0, 1)
            }
            value if value == sql::LIST_LIVE_LIBRARY_PATHS => state
                .library_instances
                .values()
                .filter(|row| row[2] == params[0] && row[17].is_empty())
                .map(|row| vec![row[0].clone(), row[5].clone()])
                .collect(),
            value if value == sql::GET_LIBRARY_SCAN => state
                .library_scans
                .get(&params[0])
                .into_iter()
                .cloned()
                .collect(),
            _ => Vec::new(),
        };

        Ok(rows)
    }

    fn exec_batch(&self, _sql: &str) -> StorageResult<()> {
        Ok(())
    }

    fn reset_public_schema(&self) -> StorageResult<()> {
        let mut state = self
            .state
            .lock()
            .map_err(|err| operation_failed(err.to_string()))?;
        *state = MemoryPostgresState::default();
        Ok(())
    }
}

/// 把 `tokio_postgres::Error` 摊平成可诊断的文案。
///
/// `Display` 只有 `db error` —— SQLSTATE、约束名、detail 全在 `as_db_error()` 里。
/// 没有这段，唯一约束冲突在日志里长得跟网络抖动一模一样（这条是 P2-11）。
fn describe_sql_error_with_sql(context: &str, sql: &str, err: &tokio_postgres::Error) -> String {
    let detail = describe_sql_error(context, err);
    if err.as_db_error().is_some() {
        return detail;
    }
    // 客户端参数序列化失败时服务端看不到语句，把归一后的 SQL 片段带上，
    // 否则只剩 `error serializing parameter N`，排查只能靠猜。
    let compact = sql.split_whitespace().collect::<Vec<_>>().join(" ");
    let snippet: String = compact.chars().take(240).collect();
    if compact.chars().count() > 240 {
        format!("{detail}; sql={snippet}...")
    } else {
        format!("{detail}; sql={snippet}")
    }
}

fn describe_sql_error(context: &str, err: &tokio_postgres::Error) -> String {
    let Some(db) = err.as_db_error() else {
        return format!("{context}: {err}");
    };

    let mut text = format!("{context}: [{}] {}", db.code().code(), db.message());
    if let Some(constraint) = db.constraint() {
        text.push_str(&format!("; constraint={constraint}"));
    }
    if let Some(detail) = db.detail() {
        text.push_str(&format!("; detail={detail}"));
    }
    if let Some(hint) = db.hint() {
        text.push_str(&format!("; hint={hint}"));
    }
    if let Some(table) = db.table() {
        text.push_str(&format!("; table={table}"));
    }
    text
}

impl LivePostgresExecutor {
    pub async fn new(connection_string: impl Into<String>) -> StorageResult<Self> {
        let connection_string = connection_string.into();
        let (client, connection) = tokio_postgres::connect(connection_string.as_str(), NoTls)
            .await
            .map_err(|err| operation_failed(format!("connect postgres: {err}")))?;

        tokio::spawn(async move {
            let _ = connection.await;
        });

        Ok(Self {
            client: Arc::new(client),
            connection_string: Arc::from(connection_string),
        })
    }

    /// 帧事务期间走事务连接，否则走共享连接。
    fn current_client(&self) -> Arc<tokio_postgres::Client> {
        FRAME_CLIENT
            .try_with(Arc::clone)
            .unwrap_or_else(|_| Arc::clone(&self.client))
    }

    pub(super) async fn query_rows_async(
        &self,
        sql: &str,
        params: &[String],
    ) -> StorageResult<Vec<Vec<String>>> {
        let bind_params: Vec<&(dyn ToSql + Sync)> = params
            .iter()
            .map(|value| value as &(dyn ToSql + Sync))
            .collect();
        let rows = self
            .current_client()
            .query(sql, &bind_params)
            .await
            .map_err(|err| {
                operation_failed(describe_sql_error_with_sql("query postgres sql", sql, &err))
            })?;
        rows.into_iter().map(row_to_strings).collect()
    }

    pub(super) async fn exec_async(&self, sql: &str, params: &[String]) -> StorageResult<u64> {
        let bind_params: Vec<&(dyn ToSql + Sync)> = params
            .iter()
            .map(|value| value as &(dyn ToSql + Sync))
            .collect();
        self.current_client()
            .execute(sql, &bind_params)
            .await
            .map_err(|err| {
                operation_failed(describe_sql_error_with_sql(
                    "execute postgres sql",
                    sql,
                    &err,
                ))
            })
    }

    pub(super) async fn exec_batch_async(&self, sql: &str) -> StorageResult<()> {
        self.current_client()
            .batch_execute(sql)
            .await
            .map_err(|err| operation_failed(describe_sql_error("execute postgres batch sql", &err)))
    }

    pub(super) async fn upsert_cloud_doc_async(
        &self,
        table: &str,
        id_col: &str,
        id: &str,
        tenant: &str,
        data: &str,
        created_at: &str,
        updated_at: &str,
    ) -> StorageResult<()> {
        let sql = super::cloud_doc::upsert_sql(table, id_col);
        self.exec_async(
            &sql,
            &[
                id.to_string(),
                tenant.to_string(),
                data.to_string(),
                created_at.to_string(),
                updated_at.to_string(),
            ],
        )
        .await?;
        Ok(())
    }

    pub(super) async fn list_cloud_docs_async(
        &self,
        table: &str,
        id_col: &str,
        tenant: &str,
    ) -> StorageResult<Vec<String>> {
        let sql = super::cloud_doc::list_sql(table, id_col);
        let rows = self.query_rows_async(&sql, &[tenant.to_string()]).await?;
        Ok(rows
            .into_iter()
            .filter_map(|row| row.into_iter().next())
            .collect())
    }

    pub(super) async fn list_cloud_docs_page_async(
        &self,
        table: &str,
        id_col: &str,
        tenant: &str,
        query: &crate::cloud_network::CloudDocPageQuery,
    ) -> StorageResult<crate::cloud_network::CloudDocPage> {
        let (sql, params) = super::cloud_doc::page_sql(table, id_col, tenant, query)?;
        let rows = self.query_rows_async(&sql, &params).await?;
        let mut docs: Vec<String> = rows
            .into_iter()
            .filter_map(|row| row.into_iter().next())
            .collect();
        let has_more = docs.len() > query.limit;
        docs.truncate(query.limit);
        Ok(crate::cloud_network::CloudDocPage { docs, has_more })
    }

    pub(super) async fn get_cloud_doc_async(
        &self,
        table: &str,
        id_col: &str,
        tenant: &str,
        id: &str,
    ) -> StorageResult<Option<String>> {
        let sql = super::cloud_doc::get_sql(table, id_col);
        let rows = self
            .query_rows_async(&sql, &[tenant.to_string(), id.to_string()])
            .await?;
        Ok(rows
            .into_iter()
            .next()
            .and_then(|row| row.into_iter().next()))
    }
}

impl FrameExecutor for LivePostgresExecutor {
    /// 一帧一个事务、一条独立连接。
    ///
    /// 返回 `Ok` 才 `COMMIT`，`Err` 时 `ROLLBACK`：半帧落库会让
    /// 「谁在跑」「哪些端口开着」同时出现两个答案（issue #3 的事故现场）。
    ///
    /// 独立连接是必须的：共享连接上的事务会把并发请求的写一起卷进来。
    async fn in_frame_transaction<T, E, Fut>(&self, framed: Fut) -> Result<T, FrameTxError<E>>
    where
        Fut: std::future::Future<Output = Result<T, E>>,
    {
        let (client, connection) = tokio_postgres::connect(self.connection_string.as_ref(), NoTls)
            .await
            .map_err(|err| {
                FrameTxError::Transaction(operation_failed(format!(
                    "connect postgres for frame transaction: {err}"
                )))
            })?;
        tokio::spawn(async move {
            let _ = connection.await;
        });
        let client = Arc::new(client);
        client.batch_execute("BEGIN").await.map_err(|err| {
            FrameTxError::Transaction(operation_failed(describe_sql_error(
                "begin frame transaction",
                &err,
            )))
        })?;

        let result = FRAME_CLIENT.scope(Arc::clone(&client), framed).await;

        match &result {
            Ok(_) => {
                client.batch_execute("COMMIT").await.map_err(|err| {
                    FrameTxError::Transaction(operation_failed(describe_sql_error(
                        "commit frame transaction",
                        &err,
                    )))
                })?;
            }
            Err(_) => {
                // 连接随后被 drop 时 PG 也会回滚；显式 ROLLBACK 是为了尽快释放行锁。
                let _ = client.batch_execute("ROLLBACK").await;
            }
        }
        result.map_err(FrameTxError::Inner)
    }
}
