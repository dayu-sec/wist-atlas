use std::sync::Arc;

use tokio_postgres::{NoTls, types::ToSql};

use crate::{StorageResult, lock_failed, operation_failed};

use super::{PostgresExecutor, row_decode::row_to_strings, sql};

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
pub struct MemoryPostgresExecutor {
    state: std::sync::Arc<std::sync::Mutex<MemoryPostgresState>>,
}

#[derive(Clone)]
pub struct LivePostgresExecutor {
    client: Arc<tokio_postgres::Client>,
}

#[derive(Debug, Default)]
struct MemoryPostgresState {
    hosts: std::collections::BTreeMap<String, Vec<String>>,
    services: std::collections::BTreeMap<String, Vec<String>>,
    network_domains: std::collections::BTreeMap<String, Vec<String>>,
    network_segments: std::collections::BTreeMap<String, Vec<String>>,
    elastic_ips: std::collections::BTreeMap<String, Vec<String>>,
    host_net_assocs: std::collections::BTreeMap<String, Vec<String>>,
    host_runtime_states: std::collections::BTreeMap<String, Vec<String>>,
    process_runtime_states: std::collections::BTreeMap<String, Vec<String>>,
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
                state
                    .runtime_bindings
                    .insert(params[0].clone(), params.to_vec());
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
            _ => {}
        }

        Ok(1)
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
            value if value == sql::LIST_INSTANCE_ENDPOINTS => state
                .instance_endpoints
                .values()
                .filter(|row| row[2] == params[0] && row[8].is_empty())
                .cloned()
                .collect(),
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
            value if value == sql::LIST_RUNTIME_BINDINGS_FOR_INSTANCE => state
                .runtime_bindings
                .values()
                .filter(|row| row[1] == params[0])
                .cloned()
                .collect(),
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
        })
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
            .client
            .query(sql, &bind_params)
            .await
            .map_err(|err| operation_failed(describe_sql_error("query postgres sql", &err)))?;
        rows.into_iter().map(row_to_strings).collect()
    }

    pub(super) async fn exec_async(&self, sql: &str, params: &[String]) -> StorageResult<u64> {
        let bind_params: Vec<&(dyn ToSql + Sync)> = params
            .iter()
            .map(|value| value as &(dyn ToSql + Sync))
            .collect();
        self.client
            .execute(sql, &bind_params)
            .await
            .map_err(|err| operation_failed(describe_sql_error("execute postgres sql", &err)))
    }

    pub(super) async fn exec_batch_async(&self, sql: &str) -> StorageResult<()> {
        self.client
            .batch_execute(sql)
            .await
            .map_err(|err| operation_failed(describe_sql_error("execute postgres batch sql", &err)))
    }
}
