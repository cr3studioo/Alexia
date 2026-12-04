// SPDX-License-Identifier: AGPL-3.0-only
//! The Devices page: this hub and every paired device, with what the hub last saw of each
//! (kv `_core` `devices.live` and `devices.vitals`, written by the hub's device loop) and the
//! phone's last place from `location.history`. Read-only.

use std::sync::Arc;
use std::time::Duration;

use alexia_mcp::{CallCtx, PluginState};
use alexia_store::now_ms;
use axum::extract::State;
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use serde_json::{json, Map, Value};

use crate::{json as answer, Api};

/// The hub's id in `devices.vitals` (alexia-hub `devices::HUB`).
const HUB: &str = "hub";
/// How far back the phone's last place is looked for.
const PLACE_WITHIN_MS: i64 = 24 * 3_600_000;

pub(crate) fn routes() -> Router<Arc<Api>> {
    Router::new().route("/api/devices", get(list))
}

fn kv(api: &Api, key: &str) -> Map<String, Value> {
    match api.parts.store.kv_get("_core", key) {
        Ok(Some(Value::Object(m))) => m,
        _ => Map::new(),
    }
}

async fn list(State(api): State<Arc<Api>>) -> Response {
    let rows = match api.parts.store.devices() {
        Ok(rows) => rows,
        Err(e) => return answer::said(500, &e.to_string()),
    };
    let (live, vitals) = (kv(&api, "devices.live"), kv(&api, "devices.vitals"));
    let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    let local: Vec<String> = api
        .parts
        .host
        .plugins()
        .into_iter()
        .filter(|p| p.state == PluginState::Running && !ids.contains(&p.id.0.as_str()))
        .map(|p| p.id.0)
        .collect();
    let mut devices = vec![json!({
        "id": HUB,
        "name": std::env::var("COMPUTERNAME").unwrap_or_else(|_| "This PC".into()),
        "platform": std::env::consts::OS,
        "role": "hub",
        "reach": "self",
        "lastSeen": now_ms(),
        "plugins": local,
        "vitals": vitals.get(HUB).cloned().unwrap_or(Value::Null),
    })];
    for r in rows.iter().filter(|r| r.revoked_at.is_none()) {
        let now = live.get(&r.id);
        let phone = r.platform == "ios";
        devices.push(json!({
            "id": r.id,
            "name": r.name,
            "platform": r.platform,
            "role": if phone { "phone" } else { r.role.as_str() },
            "reach": now.and_then(|n| n["reach"].as_str()).unwrap_or("offline"),
            "lastSeen": r.last_seen,
            "plugins": now.map_or(json!([]), |n| n["plugins"].clone()),
            "vitals": vitals.get(&r.id).cloned().unwrap_or(Value::Null),
        }));
    }
    answer::ok(json!({ "devices": devices, "place": last_place(&api).await }))
}

/// The newest point or visit in the last day, else null. Nothing installed: null.
async fn last_place(api: &Api) -> Value {
    let to = now_ms();
    let mut args = Map::new();
    args.insert("from".into(), json!(to - PLACE_WITHIN_MS));
    args.insert("to".into(), json!(to));
    args.insert("limit".into(), json!(500));
    let call = api
        .parts
        .host
        .call_capability("location.history", args, CallCtx::default());
    let Ok(Ok(r)) = tokio::time::timeout(Duration::from_secs(5), call).await else {
        return Value::Null;
    };
    let Some(s) = r.structured_content else {
        return Value::Null;
    };
    newest(&s)
}

/// The later of the last point and the last visit (a visit's time is when it began).
fn newest(s: &Map<String, Value>) -> Value {
    let last = |k: &str, at: &str| {
        s.get(k)
            .and_then(Value::as_array)
            .and_then(|a| a.last())
            .map(|v| (v[at].as_i64().unwrap_or(0), v.clone()))
    };
    match (last("points", "at"), last("visits", "from")) {
        (Some(p), Some(v)) if v.0 > p.0 => {
            json!({ "at": v.0, "lat": v.1["lat"], "lon": v.1["lon"], "staying": v.1.get("to").is_none() })
        }
        (Some(p), _) => {
            json!({ "at": p.0, "lat": p.1["lat"], "lon": p.1["lon"], "accuracy": p.1["accuracy"] })
        }
        (None, Some(v)) => {
            json!({ "at": v.0, "lat": v.1["lat"], "lon": v.1["lon"], "staying": v.1.get("to").is_none() })
        }
        (None, None) => Value::Null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_place_is_the_later_of_point_and_visit() {
        let s = json!({
            "points": [{ "at": 1, "lat": 1.0, "lon": 1.0 }, { "at": 30, "lat": 3.0, "lon": 3.0, "accuracy": 5 }],
            "visits": [{ "from": 20, "lat": 2.0, "lon": 2.0 }],
        });
        assert_eq!(newest(s.as_object().unwrap())["lat"], 3.0);
        let s = json!({ "points": [], "visits": [{ "from": 20, "lat": 2.0, "lon": 2.0 }] });
        let got = newest(s.as_object().unwrap());
        assert_eq!(
            (got["lat"].clone(), got["staying"].clone()),
            (json!(2.0), json!(true))
        );
        assert_eq!(newest(&Map::new()), Value::Null);
    }
}
