//! `atlas.in.extfact.v1`：调查任务产出的扩展事实（`wist.extfact.process/v1` /
//! `wist.extfact.exposure/v1|v2|v3|v4`）→ atlas 输入信封。
//!
//! 输入是 wparse 落下的 sink 行（与 inventory / edge 同构）：
//!
//! ```json
//! {"schema":"atlas.in.extfact.v1","agent":"agent-01","ts":"…","seq":1,
//!  "body":"{\"schema\":\"wist.extfact.process/v1\", …}"}
//! ```
//!
//! 转换做形状搬运与**结构闸门**（body schema / topic / command_id / host /
//! 对应题目的必填字段 / observed_at / sink line agent 缺一不可，坏行判永久错误）；
//! 逐字段值域校验仍在 atlas-api 的 `extract_*_extended_fact_candidates` 里做；
//! - `payload` 保留扩展事实原文；
//! - `collect.mode` 用 `snapshot`（以 `command_id` 为 `snap_id` 做幂等键），但物化层按
//!   `atlas.in.extfact.v1` 走独立分支：**不参与 discovery 的 presence / stale 清扫**。
//! - 按 body 的 `schema` 分派题目：`process` 要求 `processes` 数组，`exposure` 要求
//!   `threat_level` + `listeners` / `reachability` 数组。

use chrono::{DateTime, SecondsFormat, Utc};
use serde::Deserialize;
use serde_json::{Value, json};

/// 本适配器负责的 Atlas schema。
pub const EXTFACT_SCHEMA: &str = "atlas.in.extfact.v1";
/// 上行 native schema（agentd 产出）。
pub const EXTFACT_NATIVE_SCHEMA: &str = "wist.extfact.process/v1";
/// 暴露面扩展事实的上行 native schema（旧版，保留兼容）。
pub const EXTFACT_EXPOSURE_NATIVE_SCHEMA: &str = "wist.extfact.exposure/v1";
/// 暴露面扩展事实的上行 native schema v2（agentd 产出：带灯塔侧网段/方向结论）。
pub const EXTFACT_EXPOSURE_NATIVE_SCHEMA_V2: &str = "wist.extfact.exposure/v2";
/// 暴露面扩展事实的上行 native schema v3（新增客户外部地址可达性）。
pub const EXTFACT_EXPOSURE_NATIVE_SCHEMA_V3: &str = "wist.extfact.exposure/v3";
/// 暴露面扩展事实的上行 native schema v4（新增探测会话元信息/地址清单/命题）。
pub const EXTFACT_EXPOSURE_NATIVE_SCHEMA_V4: &str = "wist.extfact.exposure/v4";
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
    let expected_topic = match schema {
        EXTFACT_NATIVE_SCHEMA => "process",
        EXTFACT_EXPOSURE_NATIVE_SCHEMA
        | EXTFACT_EXPOSURE_NATIVE_SCHEMA_V2
        | EXTFACT_EXPOSURE_NATIVE_SCHEMA_V3
        | EXTFACT_EXPOSURE_NATIVE_SCHEMA_V4 => "exposure",
        _ => {
            return Err(format!(
                "extfact body schema must be {EXTFACT_NATIVE_SCHEMA}, {EXTFACT_EXPOSURE_NATIVE_SCHEMA}, {EXTFACT_EXPOSURE_NATIVE_SCHEMA_V2}, {EXTFACT_EXPOSURE_NATIVE_SCHEMA_V3} or {EXTFACT_EXPOSURE_NATIVE_SCHEMA_V4}, got `{schema}`"
            ));
        }
    };
    let topic = object
        .get("topic")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    if topic != expected_topic {
        return Err(format!(
            "extfact body topic must be {expected_topic}, got `{topic}`"
        ));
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
    match schema {
        EXTFACT_NATIVE_SCHEMA => {
            if !object.get("processes").is_some_and(Value::is_array) {
                return Err("extfact body has no processes array".to_string());
            }
        }
        EXTFACT_EXPOSURE_NATIVE_SCHEMA
        | EXTFACT_EXPOSURE_NATIVE_SCHEMA_V2
        | EXTFACT_EXPOSURE_NATIVE_SCHEMA_V3
        | EXTFACT_EXPOSURE_NATIVE_SCHEMA_V4 => {
            if !object.get("listeners").is_some_and(Value::is_array) {
                return Err("extfact body has no listeners array".to_string());
            }
            if !object.get("reachability").is_some_and(Value::is_array) {
                return Err("extfact body has no reachability array".to_string());
            }
            for field in [
                "external_reachability",
                "external_probes",
                "external_targets",
                "external_claims",
            ] {
                if let Some(value) = object.get(field)
                    && !value.is_array()
                {
                    return Err(format!("extfact body {field} must be an array"));
                }
            }
            let threat_level = object
                .get("threat_level")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default();
            if threat_level.is_empty() {
                return Err("extfact body has no threat_level".to_string());
            }
        }
        _ => unreachable!("schema checked above"),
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
        .unwrap_or("unknown")
        .to_string();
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

    fn exposure_fact_body() -> String {
        include_str!("../fixtures/extended-fact-exposure-v1.json").to_string()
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
    fn exposure_v2_native_schema_also_routes_to_the_extfact_adapter() {
        let body = include_str!("../fixtures/extended-fact-exposure-v2.json");
        let envelope = envelope_from_sink_line(&sink_line(body), "tenant-demo", None)
            .expect("exposure v2 行应被接受");
        assert_eq!(envelope["schema"], EXTFACT_SCHEMA);
        assert_eq!(
            envelope["payload"]["schema"],
            EXTFACT_EXPOSURE_NATIVE_SCHEMA_V2
        );
        assert_eq!(envelope["payload"]["topic"], "exposure");
        assert_eq!(
            envelope["payload"]["reachability_directions"]
                .as_array()
                .map(Vec::len),
            Some(3)
        );
    }

    #[test]
    fn exposure_v3_native_schema_accepts_external_reachability() {
        let body = include_str!("../fixtures/extended-fact-exposure-v3.json");
        let envelope = envelope_from_sink_line(&sink_line(body), "tenant-demo", None)
            .expect("exposure v3 行应被接受");
        assert_eq!(
            envelope["payload"]["schema"],
            EXTFACT_EXPOSURE_NATIVE_SCHEMA_V3
        );
        assert_eq!(
            envelope["payload"]["external_reachability"]
                .as_array()
                .map(Vec::len),
            Some(2)
        );
    }

    #[test]
    fn exposure_v4_native_schema_accepts_evidence_arrays() {
        let body = include_str!("../fixtures/extended-fact-exposure-v3.json");
        let mut fact: Value = serde_json::from_str(body).unwrap();
        fact["schema"] = json!(EXTFACT_EXPOSURE_NATIVE_SCHEMA_V4);
        fact["external_probes"] = json!([]);
        fact["external_targets"] = json!([]);
        fact["external_claims"] = json!([]);
        let envelope = envelope_from_sink_line(&sink_line(&fact.to_string()), "tenant-demo", None)
            .expect("exposure v4 行应被接受");
        assert_eq!(
            envelope["payload"]["schema"],
            EXTFACT_EXPOSURE_NATIVE_SCHEMA_V4
        );
        fact["external_targets"] = json!({});
        let err = envelope_from_sink_line(&sink_line(&fact.to_string()), "t", None).unwrap_err();
        assert!(err.contains("external_targets"), "{err}");
    }

    #[test]
    fn exposure_v3_external_reachability_must_be_an_array_when_present() {
        let body = include_str!("../fixtures/extended-fact-exposure-v3.json");
        let mut fact: Value = serde_json::from_str(body).unwrap();
        fact["external_reachability"] = json!({});
        let err = envelope_from_sink_line(&sink_line(&fact.to_string()), "t", None).unwrap_err();
        assert!(err.contains("external_reachability"), "{err}");
    }

    #[test]
    fn extfact_line_without_agent_uses_unknown_producer() {
        // 数据面 HTTP 入口的 `content` 只保 `body`（或 `schema` + `body`），
        // 行上的发布者 `agent` 可能不在 content 里；生产者未知时必须能入库而不是整帧丢掉。
        let line = json!({
            "schema": EXTFACT_SCHEMA,
            "body": fact_body(),
        })
        .to_string();
        let envelope = envelope_from_sink_line(&line, "t", None).expect("无 agent 也应可归档");
        assert_eq!(envelope["source"]["system"], "wist");
        assert_eq!(envelope["source"]["producer"], "unknown");
    }

    #[test]
    fn extfact_line_with_only_a_body_still_converts() {
        let line = json!({ "body": fact_body() }).to_string();
        let envelope = envelope_from_sink_line(&line, "t", None).expect("只有 body 的行也应可归档");
        assert_eq!(envelope["payload"]["topic"], "process");
        assert_eq!(envelope["source"]["producer"], "unknown");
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
    fn exposure_extfact_sink_line_becomes_an_atlas_envelope() {
        let envelope =
            envelope_from_sink_line(&sink_line(&exposure_fact_body()), "tenant-demo", None)
                .expect("暴露面扩展事实行应被接受");
        assert_eq!(envelope["schema"], EXTFACT_SCHEMA);
        assert_eq!(envelope["collect"]["mode"], "snapshot");
        assert_eq!(envelope["collect"]["snap_id"], "extfact:cmd-exposure-1");
        assert_eq!(envelope["payload"]["topic"], "exposure");
        assert_eq!(envelope["payload"]["threat_level"], "medium");
        assert_eq!(
            envelope["payload"]["listeners"].as_array().map(Vec::len),
            Some(2)
        );
    }

    #[test]
    fn exposure_extfact_with_wrong_topic_is_rejected() {
        let mut fact: Value = serde_json::from_str(&exposure_fact_body()).unwrap();
        fact["topic"] = json!("process");
        let err = envelope_from_sink_line(&sink_line(&fact.to_string()), "t", None).unwrap_err();
        assert!(err.contains("topic"), "{err}");
    }

    #[test]
    fn exposure_extfact_body_without_listeners_or_reachability_is_rejected() {
        let mut missing_listeners: Value = serde_json::from_str(&exposure_fact_body()).unwrap();
        missing_listeners
            .as_object_mut()
            .unwrap()
            .remove("listeners");
        let err = envelope_from_sink_line(&sink_line(&missing_listeners.to_string()), "t", None)
            .unwrap_err();
        assert!(err.contains("listeners"), "{err}");

        let mut missing_reachability: Value = serde_json::from_str(&exposure_fact_body()).unwrap();
        missing_reachability
            .as_object_mut()
            .unwrap()
            .remove("reachability");
        let err = envelope_from_sink_line(&sink_line(&missing_reachability.to_string()), "t", None)
            .unwrap_err();
        assert!(err.contains("reachability"), "{err}");
    }

    #[test]
    fn exposure_extfact_body_without_threat_level_is_rejected() {
        let mut fact: Value = serde_json::from_str(&exposure_fact_body()).unwrap();
        fact.as_object_mut().unwrap().remove("threat_level");
        let err = envelope_from_sink_line(&sink_line(&fact.to_string()), "t", None).unwrap_err();
        assert!(err.contains("threat_level"), "{err}");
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
