//! `atlas.in.extfact.v1`：调查任务产出的进程扩展事实（`wist.extfact.process/v1`）→ atlas 输入信封。
//!
//! 输入是 wparse 落下的 sink 行（与 inventory / edge 同构）：
//!
//! ```json
//! {"schema":"atlas.in.extfact.v1","agent":"agent-01","ts":"…","seq":1,
//!  "body":"{\"schema\":\"wist.extfact.process/v1\", …}"}
//! ```
//!
//! 转换做形状搬运与**结构闸门**（body schema / topic / command_id / host / processes /
//! observed_at / sink line agent 缺一不可，坏行判永久错误）；逐进程值域校验仍在
//! atlas-api 的 `extract_process_extended_fact_candidates` 里做；
//! - `payload` 保留扩展事实原文（`host` / `processes` / `topic` / `command_id` / `observed_at`）；
//! - `collect.mode` 用 `snapshot`（以 `command_id` 为 `snap_id` 做幂等键），但物化层按
//!   `atlas.in.extfact.v1` 走独立分支：**不参与 discovery 的 presence / stale 清扫**。

use chrono::{DateTime, SecondsFormat, Utc};
use serde::Deserialize;
use serde_json::{Value, json};

/// 本适配器负责的 Atlas schema。
pub const EXTFACT_SCHEMA: &str = "atlas.in.extfact.v1";
/// 上行 native schema（agentd 产出）。
pub const EXTFACT_NATIVE_SCHEMA: &str = "wist.extfact.process/v1";
/// 信封里的 `source.system`：与 edge 一致。
const SOURCE_SYSTEM: &str = "wist";

#[derive(Debug, Default, Deserialize)]
struct SinkLine {
    #[serde(default, alias = "agent_id")]
    agent: Option<String>,
    #[serde(default)]
    env: Option<String>,
    #[serde(default)]
    body: Option<String>,
}

pub fn envelope_from_sink_line(
    line: &str,
    tenant: &str,
    env_override: Option<&str>,
) -> Result<Value, String> {
    let row: SinkLine = serde_json::from_str(line)
        .map_err(|err| format!("extfact sink line is not JSON: {err}"))?;
    let body = row
        .body
        .as_deref()
        .map(str::trim)
        .filter(|body| !body.is_empty())
        .ok_or_else(|| "extfact sink line has no `body`".to_string())?;
    let fact: Value =
        serde_json::from_str(body).map_err(|err| format!("extfact body is not JSON: {err}"))?;
    let object = fact
        .as_object()
        .ok_or_else(|| "extfact body must be a JSON object".to_string())?;

    let schema = object
        .get("schema")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    if schema != EXTFACT_NATIVE_SCHEMA {
        return Err(format!(
            "extfact body schema must be {EXTFACT_NATIVE_SCHEMA}, got `{schema}`"
        ));
    }
    let topic = object
        .get("topic")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    if topic != "process" {
        return Err(format!("extfact body topic must be process, got `{topic}`"));
    }
    let command_id = object
        .get("command_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "extfact body has no command_id".to_string())?;
    object
        .get("host")
        .and_then(Value::as_object)
        .and_then(|host| host.get("host_name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "extfact body has no host.host_name".to_string())?;
    if !object.get("processes").is_some_and(Value::is_array) {
        return Err("extfact body has no processes array".to_string());
    }

    let observed_at_raw = object
        .get("observed_at")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "extfact body has no observed_at".to_string())?;
    let observed_at = parse_rfc3339(observed_at_raw)
        .ok_or_else(|| format!("extfact body observed_at is not RFC3339: `{observed_at_raw}`"))?;

    let producer = row
        .agent
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "extfact sink line has no `agent`".to_string())?;
    let env = env_override
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| {
            row.env
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        });

    Ok(json!({
        "schema": EXTFACT_SCHEMA,
        "source": {
            "system": SOURCE_SYSTEM,
            "producer": producer,
            "tenant": tenant,
            "env": env,
        },
        "collect": {
            "mode": "snapshot",
            "snap_id": format!("extfact:{command_id}"),
            "observed_at": observed_at,
            "collected_at": observed_at,
        },
        "payload": fact,
    }))
}

fn parse_rfc3339(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let parsed = DateTime::parse_from_rfc3339(raw).ok()?;
    Some(
        parsed
            .with_timezone(&Utc)
            .to_rfc3339_opts(SecondsFormat::Micros, true),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sink_line(body: &str) -> String {
        json!({
            "schema": EXTFACT_SCHEMA,
            "agent": "agent-01",
            "ts": "2026-12-16T15:40:01Z",
            "seq": 1,
            "body": body,
        })
        .to_string()
    }

    fn fact_body() -> String {
        include_str!("../fixtures/extended-fact-process-v1.json").to_string()
    }

    #[test]
    fn extfact_sink_line_becomes_an_atlas_envelope() {
        let envelope = envelope_from_sink_line(&sink_line(&fact_body()), "tenant-demo", None)
            .expect("extfact 行应被接受");
        assert_eq!(envelope["schema"], EXTFACT_SCHEMA);
        assert_eq!(envelope["source"]["system"], "wist");
        assert_eq!(envelope["source"]["producer"], "agent-01");
        assert_eq!(envelope["source"]["tenant"], "tenant-demo");
        assert_eq!(envelope["collect"]["mode"], "snapshot");
        assert_eq!(envelope["collect"]["snap_id"], "extfact:cmd-process-1");
        assert_eq!(envelope["payload"]["topic"], "process");
        assert_eq!(envelope["payload"]["host"]["host_name"], "node-02");
        assert_eq!(
            envelope["payload"]["processes"].as_array().map(Vec::len),
            Some(2)
        );
    }

    #[test]
    fn env_override_wins_over_the_line_env() {
        let mut line: Value = serde_json::from_str(&sink_line(&fact_body())).unwrap();
        line["env"] = json!("line-env");
        let envelope =
            envelope_from_sink_line(&line.to_string(), "tenant-demo", Some("override-env"))
                .expect("extfact 行应被接受");
        assert_eq!(envelope["source"]["env"], "override-env");
    }

    #[test]
    fn extfact_line_without_body_is_rejected() {
        let line = json!({"schema": EXTFACT_SCHEMA, "agent": "agent-01"}).to_string();
        let err = envelope_from_sink_line(&line, "t", None).unwrap_err();
        assert!(err.contains("body"), "{err}");
    }

    #[test]
    fn mismatched_native_schema_is_rejected() {
        let mut fact: Value = serde_json::from_str(&fact_body()).unwrap();
        fact["schema"] = json!("wist.extfact.process/v2");
        let err = envelope_from_sink_line(&sink_line(&fact.to_string()), "t", None).unwrap_err();
        assert!(err.contains("schema"), "{err}");
    }

    #[test]
    fn extfact_line_without_agent_is_rejected() {
        let line = json!({
            "schema": EXTFACT_SCHEMA,
            "body": fact_body(),
        })
        .to_string();
        let err = envelope_from_sink_line(&line, "t", None).unwrap_err();
        assert!(err.contains("agent"), "{err}");
    }

    #[test]
    fn extfact_body_with_wrong_topic_is_rejected() {
        let mut fact: Value = serde_json::from_str(&fact_body()).unwrap();
        fact["topic"] = json!("network");
        let err = envelope_from_sink_line(&sink_line(&fact.to_string()), "t", None).unwrap_err();
        assert!(err.contains("topic"), "{err}");
    }

    #[test]
    fn extfact_body_without_processes_array_is_rejected() {
        let mut fact: Value = serde_json::from_str(&fact_body()).unwrap();
        fact.as_object_mut().unwrap().remove("processes");
        let err = envelope_from_sink_line(&sink_line(&fact.to_string()), "t", None).unwrap_err();
        assert!(err.contains("processes"), "{err}");
    }

    #[test]
    fn extfact_body_without_a_valid_observed_at_is_rejected() {
        let mut missing: Value = serde_json::from_str(&fact_body()).unwrap();
        missing.as_object_mut().unwrap().remove("observed_at");
        let err = envelope_from_sink_line(&sink_line(&missing.to_string()), "t", None).unwrap_err();
        assert!(err.contains("observed_at"), "{err}");

        let mut invalid: Value = serde_json::from_str(&fact_body()).unwrap();
        invalid["observed_at"] = json!("not-a-timestamp");
        let err = envelope_from_sink_line(&sink_line(&invalid.to_string()), "t", None).unwrap_err();
        assert!(err.contains("observed_at"), "{err}");
    }
}
