//! 数据面写入端点：**两字段**（`cust_id` / `content`）。
//!
//! 与 [`atlas_wist_ingest`]（增量读网关 sink 文件）是**同一份数据、同一个转换函数**，
//! 区别只在传输：
//!
//! - **文件**：atlas 停机期间帧还在长，恢复后按偏移补投；代价是检查点与轮转。
//! - **HTTP**：一次性投递 + 回执，不需要与网关共享文件系统；代价是接收端不可用时
//!   由数据面重试（`max_retries`）兜底，耗尽后落 rescue。
//!
//! 两者可以并存：同一个 sink group 挂 `file_json_sink` + `http_sink`，HTTP 走热路径、
//! 文件留作回放。这个端点不假设网关只走其一。
//!
//! ## 为什么只有两字段
//!
//! 写入只需要说清两件事：**谁的**（`cust_id` = atlas 租户）和 **看到什么**（`content` = DSNAP 记录）。
//! 证据服务那边是三字段，多一个 `cmd_id`，因为证据是「一次命令的产物」，需要一个幂等键；
//! atlas 是**状态快照**，幂等键在快照自己身上（`snap_id` → `ingest_id`）。
//! 为了“形状一样”再加一个不参与判重的 id，只会让数据面临时编值。
//!
//! 代价是回执不报 `duplicates`：同一快照重复投递在库里就是同一次 upsert，
//! 回执上区分不了，也不应该假装能区分。
//!
//! ## 回执语义
//!
//! 回执是给**数据面**看的：非 2xx 会被重试、最终进 rescue（可见）；2xx 意味着
//! 「已收到，不必再发」。所以：
//!
//! - 全部成功（含幂等重复）→ `200`；
//! - 有**永久性**失败（不是快照、没有 `body`、JSON 坏了）→ `400`，让它在 rescue 里显形；
//! - 有**暂时性**失败（写库失败）→ `503`，让数据面下一轮重试。

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};

use atlas_api::{PipelineRunSummary, TopologyIngestService};
use atlas_domain::TenantId;
use atlas_storage::{
    AsyncCatalogStore, AsyncCloudNetworkStore, AsyncGovernanceStore, AsyncIngestStore,
    AsyncRuntimeStore, AsyncSoftwareStore,
};
use atlas_wist_ingest::convert_sink_line;
use axum::{
    Json,
    body::Bytes,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::TopologyMonolith;
use crate::http::{HttpAppState, ResolvedWrite};

/// 单请求 body 上限。
///
/// 一帧原文快照约 0.5~0.9 MB；给 16 MB 是为了容纳进程特别多的机器，同时让「贴错了东西」
/// 在 413 上显形，而不是把内存吃光。注意 axum 默认只有 2 MB，必须显式放宽。
pub(crate) const MAX_INGEST_BODY_BYTES: usize = 16 * 1024 * 1024;

/// 单请求记录数上限。
///
/// 正常单条投递时为 1；也可能收到同一批里的多行 NDJSON。
/// 限制单次请求展开后的记录数，避免一个批次处理过多快照；请求体字节数另有限制。
const MAX_RECORDS_PER_REQUEST: usize = 64;

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct EdgeIngestQuery {
    /// 覆盖记录里的部署环境，与 `atlas-wist-ingest --env` 同义。
    /// 不给就用 sink 行上的 `env`（由 wparse 的 tags 带下来）。
    env: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct IngestStatsQuery {
    /// 统计窗口（秒）；缺省 1 小时，夹到 60 秒 ~ 24 小时。`0` = 不算窗口，只回累计。
    window_seconds: Option<i64>,
    /// 客户号（与写入时的 `cust_id` 同一 ID 空间，按清单解析成内部 UUID）。
    tenant: Option<String>,
}

/// 一个租户的写入计数（看板用）。
#[derive(Debug, Default)]
struct TenantIngest {
    total: AtomicU64,
    last_at_ms: AtomicI64,
    seeded: AtomicBool,
}

/// 进程内的投递计数：看板要「累计写入条数 + 最后一次写入时间」。
///
/// 为什么不在每次请求里 `count(*)`：`ingest_job` 一直在长，秒级轮询会变成反复扫表。
/// 这里写成功就记一次（按成功入库的快照条数计），读只读两个原子量；
/// 进程重启后第一次读用一次 `count(*)` 对齐基线（只数 `accepted` 的行 ——
/// `pending` / `failed` 的 job 行是证据，不是「数据进来了」）。
#[derive(Debug, Default)]
pub(crate) struct IngestCounter {
    per_tenant: Mutex<HashMap<String, TenantIngest>>,
}

impl IngestCounter {
    fn with_tenant<T>(&self, tenant: TenantId, f: impl FnOnce(&TenantIngest) -> T) -> T {
        let mut guard = self.per_tenant.lock().expect("ingest counter poisoned");
        let slot = guard.entry(tenant.0.to_string()).or_default();
        f(slot)
    }

    /// 一次成功投递里写进库的快照条数。
    ///
    /// 重投**也计**：幂等去重发生在库里，它仍然证明这条链路是通的；
    /// 看板要的是「有没有在进」，不是「有没有新状态」。
    fn record(&self, tenant: TenantId, at: chrono::DateTime<chrono::Utc>, count: u64) {
        if count == 0 {
            return;
        }
        self.with_tenant(tenant, |slot| {
            slot.total.fetch_add(count, Ordering::Relaxed);
            slot.last_at_ms
                .fetch_max(at.timestamp_millis(), Ordering::Relaxed);
        });
    }

    fn is_seeded(&self, tenant: TenantId) -> bool {
        self.with_tenant(tenant, |slot| slot.seeded.load(Ordering::Relaxed))
    }

    /// 用库里**已成功写入**的行数做基线（取 max：计数与 count 之间那个极小窗口不能把已计过的抹掉）。
    fn seed(&self, tenant: TenantId, total: u64, last_at_ms: Option<i64>) {
        self.with_tenant(tenant, |slot| {
            slot.total.fetch_max(total, Ordering::Relaxed);
            if let Some(at_ms) = last_at_ms {
                slot.last_at_ms.fetch_max(at_ms, Ordering::Relaxed);
            }
            slot.seeded.store(true, Ordering::Relaxed);
        });
    }

    fn snapshot(&self, tenant: TenantId) -> (u64, Option<i64>) {
        self.with_tenant(tenant, |slot| {
            let last = slot.last_at_ms.load(Ordering::Relaxed);
            (
                slot.total.load(Ordering::Relaxed),
                (last > 0).then_some(last),
            )
        })
    }
}

/// `GET /internal/atlas/stats?window_seconds=&tenant=` — 窗口内**成功**投递批次 + 最后一次时间。
///
/// 一行 `ingest_job` = 数据面发来的一批（`batch_size > 1` 时一批里有多条记录），
/// 所以单位是**批**，不是条。看板要的是「有没有数据进来」，不是「进来多少条记录」。
///
/// 统计只认 `status = 'accepted'`：`pending` / `failed` 的行也落库（排障要证据），
/// 但把它们算成「收到数据」正是「库里有行、看板无数据」那种最难查的错觉。
///
/// 客户号走写入时同一条解析（`resolve_write`）：未登记一律 400，
/// 不静默汇总成“全租户”，否则多客户站点会把不同客户的数加在一起。
pub(crate) async fn ingest_stats(
    State(state): State<HttpAppState>,
    Query(query): Query<IngestStatsQuery>,
) -> Response {
    let Some(tenant_ref) = query
        .tenant
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return ingest_error(StatusCode::BAD_REQUEST, "tenant is required");
    };
    let target = match state.resolve_write(tenant_ref) {
        Ok(target) => target,
        Err(detail) => {
            return ingest_error_code(StatusCode::BAD_REQUEST, Some("tenant_unregistered"), detail);
        }
    };

    // 累计：进程内计数器（O(1)）；每个租户的第一次读用库里的一行数对齐基线。
    if !state.ingest.is_seeded(target.tenant) {
        let epoch = chrono::DateTime::<chrono::Utc>::from_timestamp(0, 0).unwrap_or_default();
        let baseline = match &target.app {
            TopologyMonolith::Memory(store) => store.ingest_stats(target.tenant, epoch).await,
            TopologyMonolith::PostgresMock(store) => store.ingest_stats(target.tenant, epoch).await,
            TopologyMonolith::PostgresLive(store) => store.ingest_stats(target.tenant, epoch).await,
        };
        if let Ok(baseline) = baseline {
            state.ingest.seed(
                target.tenant,
                baseline.received,
                baseline.last_received_at.map(|at| at.timestamp_millis()),
            );
        }
    }

    let window = query.window_seconds.unwrap_or(3_600).clamp(60, 86_400);
    let since = chrono::Utc::now() - chrono::Duration::seconds(window);
    // `window_seconds=0` = 只看累计，不算窗口（看板实时轮询走这条，不做 count）。
    let windowed = if query.window_seconds == Some(0) {
        None
    } else {
        let result = match &target.app {
            TopologyMonolith::Memory(store) => store.ingest_stats(target.tenant, since).await,
            TopologyMonolith::PostgresMock(store) => store.ingest_stats(target.tenant, since).await,
            TopologyMonolith::PostgresLive(store) => store.ingest_stats(target.tenant, since).await,
        };
        match result {
            Ok(stats) => Some(stats),
            Err(err) => return ingest_error(StatusCode::SERVICE_UNAVAILABLE, err.to_string()),
        }
    };
    let (total, total_last_ms) = state.ingest.snapshot(target.tenant);
    Json(json!({
        "window_seconds": windowed.as_ref().map(|_| window),
        "received": windowed.as_ref().map(|stats| stats.received),
        "total": total,
        "last_at_ms": windowed
            .and_then(|stats| stats.last_received_at.map(|at| at.timestamp_millis()))
            .or(total_last_ms),
    }))
    .into_response()
}

/// 写入请求：**两字段**（`cust_id` / `content`）。
///
/// 证据服务那边是三字段，多出来的 `cmd_id` 是因为它写的是「一次命令的产物」，需要一个幂等键。
/// atlas 写的是一份**状态快照**：自己的幂等键在 `content` 里（`snap_id` → `ingest_id`），
/// 再加一个不参与判重的 id 只会让数据面临时编值。所以这里不加。
///
/// `deny_unknown_fields` 不要开：数据面可能带上别的信封字段，多一个键不该让一帧合法快照进 rescue。
#[derive(Debug, Deserialize)]
struct AtlasWrite {
    /// 客户标识。
    ///
    /// - **多客户部署**（配了客户清单）：这里是**客户号**（与证据侧、网关绑定的
    ///   `tenant_id` 同一 ID 空间），atlas 按清单解析成内部 UUID；未登记 → 400。
    /// - **单库部署**（老行为）：必须本身就是内部租户 UUID。
    ///
    /// 两种形态下它同时是分区维度。
    cust_id: String,
    /// 网关的 DSNAP 记录：单个对象，或 `batch_size > 1` 时的对象数组。
    content: Value,
}

/// 接受 wparse 默认的 NDJSON，也兼容单信封和普通 JSON 信封数组。
/// 先识别完整 JSON，避免把数组误当成一条信封；连续 JSON 值交给 serde_json 的流式解析器。
fn parse_atlas_writes(body: &[u8]) -> Result<Vec<AtlasWrite>, String> {
    let values = match serde_json::from_slice::<Value>(body) {
        Ok(Value::Array(items)) => items,
        Ok(value) => vec![value],
        Err(_) => serde_json::Deserializer::from_slice(body)
            .into_iter::<Value>()
            .collect::<Result<Vec<_>, _>>()
            .map_err(|err| format!("body is not JSON: {err}"))?,
    };
    if values.is_empty() {
        return Err("empty request: at least one discovery snapshot is required".to_string());
    }
    values
        .into_iter()
        .enumerate()
        .map(|(index, value)| {
            serde_json::from_value(value)
                .map_err(|err| format!("record {index} must be {{cust_id, content}}: {err}"))
        })
        .collect()
}

/// 一条记录的失败原因。回给数据面，也会进它的日志 —— 所以要写清是哪一步。
#[derive(Debug, Clone, Serialize)]
struct IngestFailure {
    /// 记录在本次请求里的序号（单条投递时为 0）。
    index: usize,
    /// `permanent` = 改成合法数据才能过；`transient` = 下一轮可能就成。
    kind: &'static str,
    detail: String,
}

fn permanent_failure(index: usize, detail: impl Into<String>) -> IngestFailure {
    IngestFailure {
        index,
        kind: "permanent",
        detail: detail.into(),
    }
}

fn transient_failure(index: usize, detail: impl Into<String>) -> IngestFailure {
    IngestFailure {
        index,
        kind: "transient",
        detail: detail.into(),
    }
}

/// `POST /internal/atlas`：收 wparse `agent-discovery` sink 分组投来的记录。
///
/// 这里**不要求** `Content-Type`：数据面的 http 连接器默认不带它，用 415 拒掉一帧合法快照
/// 是最难排查的一类故障。
pub(crate) async fn ingest_atlas(
    State(state): State<HttpAppState>,
    Query(query): Query<EdgeIngestQuery>,
    body: Bytes,
) -> Response {
    let writes = match parse_atlas_writes(&body) {
        Ok(writes) => writes,
        Err(err) => {
            return ingest_error(StatusCode::BAD_REQUEST, err);
        }
    };

    // 解析后先按 cust_id 选库；未登记项留给逐条回执处理。
    let mut targets = HashMap::new();
    for write in &writes {
        let tenant_ref = write.cust_id.trim().to_string();
        targets
            .entry(tenant_ref.clone())
            .or_insert_with(|| state.resolve_write(&tenant_ref));
    }
    // 保留请求顺序，以便 failures[].index 对应展开后的记录位置。
    let records: Vec<(String, Value)> = writes
        .into_iter()
        .flat_map(|write| {
            let tenant_ref = write.cust_id.trim().to_string();
            let items = match write.content {
                Value::Array(items) => items,
                other => vec![other],
            };
            items
                .into_iter()
                .map(move |item| (tenant_ref.clone(), item))
        })
        .collect();
    if records.is_empty() {
        // 空数组不是「这台机器什么都没有」——那是「请求发错了」，别让它被当成一次空快照。
        return ingest_error(
            StatusCode::BAD_REQUEST,
            "empty content: a discovery snapshot request must carry at least one record",
        );
    }
    if records.len() > MAX_RECORDS_PER_REQUEST {
        return ingest_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!(
                "{} records in one request exceeds the limit of {MAX_RECORDS_PER_REQUEST}",
                records.len()
            ),
        );
    }

    let env = query
        .env
        .filter(|value| !value.trim().is_empty())
        .map(|value| value.trim().to_string());

    ingest_records(&targets, env, records, &state.ingest).await
}

/// 一行 sink 记录的失败分级：`permanent` 重试无用（进 rescue 让人看），
/// `transient` 下一轮可能就好（让数据面按 `max_retries` 重试）。
#[derive(Debug)]
pub(crate) enum LineError {
    Permanent(String),
    Transient(String),
}

/// 把一行 sink 记录转成 atlas 输入并物化 —— HTTP 端点与写探针共用的**唯一**入口。
pub(crate) async fn submit_line_for_monolith(
    app: &TopologyMonolith,
    tenant_id: TenantId,
    tenant_ref: &str,
    line: &str,
    env: Option<&str>,
) -> Result<PipelineRunSummary, LineError> {
    match app {
        TopologyMonolith::Memory(store) => {
            submit_line(store.clone(), tenant_id, tenant_ref, line, env).await
        }
        TopologyMonolith::PostgresMock(store) => {
            submit_line(store.clone(), tenant_id, tenant_ref, line, env).await
        }
        TopologyMonolith::PostgresLive(store) => {
            submit_line(store.clone(), tenant_id, tenant_ref, line, env).await
        }
    }
}

async fn submit_line<S>(
    store: S,
    tenant_id: TenantId,
    tenant_ref: &str,
    line: &str,
    env: Option<&str>,
) -> Result<PipelineRunSummary, LineError>
where
    S: Clone
        + AsyncCatalogStore
        + AsyncRuntimeStore
        + AsyncIngestStore
        + AsyncGovernanceStore
        + AsyncSoftwareStore
        + AsyncCloudNetworkStore
        + atlas_storage::FrameTransaction,
{
    let input = convert_sink_line(line, tenant_ref, env).map_err(LineError::Permanent)?;
    match TopologyIngestService::new(store)
        .submit_atlas_input_and_materialize_async(input, tenant_id, None)
        .await
    {
        Ok((_record, summary)) => Ok(summary),
        Err(err) => Err(classify_ingest_error(err)),
    }
}

/// 把物化前的输入校验错误分成 permanent（重试无用，进 rescue）与 transient（可重试）。
///
/// 以前这里一律当 transient：payload 里缺 `identity` / `topic` 写错会被当成
/// “数据库暂时不可用”反复重试，数据面耗尽重试后仍进 rescue，但错误信号被拖偏了。
fn classify_ingest_error(err: atlas_api::ApiError) -> LineError {
    if atlas_api::is_permanent_ingest_error(&err) {
        LineError::Permanent(err.to_string())
    } else {
        // 写库失败通常是数据库暂时不可用：让数据面重试，而不是静默吞掉。
        LineError::Transient(err.to_string())
    }
}

async fn ingest_records(
    targets: &HashMap<String, Result<ResolvedWrite, String>>,
    env: Option<String>,
    records: Vec<(String, Value)>,
    counter: &IngestCounter,
) -> Response {
    let mut ingested = 0usize;
    let mut hosts = 0usize;
    let mut processes_marked_stale = 0u64;
    let mut extended_facts = 0usize;
    let mut unresolved_extended_facts = 0usize;
    let mut failures: Vec<IngestFailure> = Vec::new();
    let mut ingested_by_tenant: HashMap<TenantId, u64> = HashMap::new();

    for (index, (tenant_ref, record)) in records.iter().enumerate() {
        let target = match &targets[tenant_ref] {
            Ok(target) => target,
            Err(detail) => {
                failures.push(permanent_failure(index, detail.clone()));
                continue;
            }
        };
        // 端点收的就是 sink 行；转回字符串再走与文件路径**同一条**转换，
        // 两条入口的形状差异（多套一层 / 少套一层）会在这里显形，而不是各写一份解析。
        let line = match serde_json::to_string(record) {
            Ok(line) => line,
            Err(err) => {
                failures.push(permanent_failure(index, format!("encode record: {err}")));
                continue;
            }
        };

        match submit_line_for_monolith(
            &target.app,
            target.tenant,
            tenant_ref,
            &line,
            env.as_deref(),
        )
        .await
        {
            Ok(summary) => {
                ingested += 1;
                *ingested_by_tenant.entry(target.tenant).or_default() += 1;
                hosts += summary.host_count;
                processes_marked_stale += summary.stale_process_count;
                extended_facts += summary.extended_fact_count;
                unresolved_extended_facts += summary.unresolved_extended_fact_count;
            }
            Err(LineError::Permanent(detail)) => failures.push(permanent_failure(index, detail)),
            Err(LineError::Transient(detail)) => failures.push(transient_failure(index, detail)),
        }
    }

    let status = if failures.is_empty() {
        StatusCode::OK
    } else if failures.iter().any(|failure| failure.kind == "transient") {
        StatusCode::SERVICE_UNAVAILABLE
    } else {
        StatusCode::BAD_REQUEST
    };

    // 看板计数器：只算真的写进去的快照（失败的不记）。
    let now = chrono::Utc::now();
    for (tenant_id, count) in ingested_by_tenant {
        counter.record(tenant_id, now, count);
    }

    (
        status,
        Json(json!({
            "status": if failures.is_empty() { "accepted" } else { "rejected" },
            "count": ingested + failures.len(),
            "ingested": ingested,
            "rejected": failures.len(),
            "hosts": hosts,
            "processes_marked_stale": processes_marked_stale,
            "extended_facts": extended_facts,
            "unresolved_extended_facts": unresolved_extended_facts,
            "failures": failures,
        })),
    )
        .into_response()
}

fn ingest_error(status: StatusCode, message: impl Into<String>) -> Response {
    ingest_error_code(status, None, message)
}

/// 带业务错误码的失败：数据面靠码区分「永久 / 暂时」，运维靠码查文档。
fn ingest_error_code(
    status: StatusCode,
    code: Option<&str>,
    message: impl Into<String>,
) -> Response {
    (
        status,
        Json(json!({
            "status": "error",
            "code": code.map(str::to_string).unwrap_or_else(|| status.as_u16().to_string()),
            "message": message.into(),
        })),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 计数器只往上走：按快照条数累加、最后一次时间取最大值、基线只抬不降。
    #[test]
    fn ingest_counter_accumulates_snapshots_and_never_drops_the_baseline() {
        let counter = IngestCounter::default();
        let tenant = TenantId(uuid::Uuid::nil());
        assert_eq!(counter.snapshot(tenant), (0, None));

        let first =
            chrono::DateTime::<chrono::Utc>::from_timestamp(1_700_000_000, 0).expect("valid");
        let later =
            chrono::DateTime::<chrono::Utc>::from_timestamp(1_700_000_042, 0).expect("valid");
        counter.record(tenant, later, 3);
        counter.record(tenant, first, 2);
        assert_eq!(counter.snapshot(tenant), (5, Some(1_700_000_042_000)));

        // 重启后的基线：库里已经有 40 条，计数不能被抹回 5。
        counter.seed(tenant, 40, Some(1_600_000_000_000));
        assert!(counter.is_seeded(tenant));
        assert_eq!(counter.snapshot(tenant), (40, Some(1_700_000_042_000)));

        // 空投递不记账（它什么都没写）。
        counter.record(tenant, later, 0);
        assert_eq!(counter.snapshot(tenant).0, 40);
    }
}
