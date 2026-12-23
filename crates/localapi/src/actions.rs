//! The game's actions, and the arm-then-trigger step the hazardous ones need.

use crate::{error, json_body, Shared};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use telemetry::pb::{TriggerGameActionResponse, TriggerGameActionStatus, TriggerableAction};

/// Actions that need a token from `/v1/actions/arm` first. A fixed list,
/// not a setting.
pub const HAZARDOUS: &[&str] = &[
    "v_eject",
    "v_emergency_exit",
    "v_open_all_doors",
    "v_power_set_off",
    "v_power_toggle",
    "v_self_destruct",
    "v_toggle_all_doors",
    "v_unlock_all_doors",
    "v_unlock_all_ports",
];

/// Long enough to press and release, short enough that an old token is useless.
pub const TOKEN_TTL: Duration = Duration::from_secs(10);

const NOT_CONNECTED: &str = "not connected";
const DISABLED: &str = "hazardous actions are disabled (local_api_hazardous_actions_enabled is off)";

/// The game's action calls. [`telemetry::Client`] is the real one.
pub trait Actions: Send + Sync + 'static {
    fn list(&self) -> impl Future<Output = Result<Vec<TriggerableAction>, ()>> + Send;
    fn trigger(&self, name: &str, hold_ms: u32) -> impl Future<Output = Result<TriggerGameActionResponse, ()>> + Send;
}

impl Actions for telemetry::Client {
    async fn list(&self) -> Result<Vec<TriggerableAction>, ()> {
        self.list_actions().await.map_err(drop)
    }
    async fn trigger(&self, name: &str, hold_ms: u32) -> Result<TriggerGameActionResponse, ()> {
        self.trigger_action(name, hold_ms).await.map_err(drop)
    }
}

fn is_hazardous(name: &str) -> bool {
    HAZARDOUS.contains(&name)
}

/// Issues and spends the single-use tokens.
#[derive(Default)]
pub(crate) struct Armer {
    tokens: Mutex<HashMap<String, (String, Instant)>>,
}

impl Armer {
    fn arm(&self, action: &str) -> Result<String, String> {
        if !is_hazardous(action) {
            return Err(format!("{action:?} is not a hazardous action; arming only applies to: {}", HAZARDOUS.join(", ")));
        }
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
        let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let mut tokens = self.tokens.lock().unwrap_or_else(|p| p.into_inner());
        let now = Instant::now();
        tokens.retain(|_, (_, expires)| *expires > now);
        tokens.insert(token.clone(), (action.to_string(), now + TOKEN_TTL));
        Ok(token)
    }

    /// True only for a live token issued for this action. The token is
    /// spent either way, so a wrong guess can't be retried.
    fn spend(&self, action: &str, token: &str) -> bool {
        let mut tokens = self.tokens.lock().unwrap_or_else(|p| p.into_inner());
        tokens.remove(token).is_some_and(|(armed, expires)| armed == action && Instant::now() < expires)
    }
}

#[derive(Serialize)]
struct ActionJson {
    action_name: String,
    category: String,
    holdable: bool,
}

pub(crate) async fn list<A: Actions>(State(s): State<Arc<Shared<A>>>) -> Response {
    let Some(actions) = &s.deps.actions else { return error(StatusCode::SERVICE_UNAVAILABLE, NOT_CONNECTED) };
    match actions.list().await {
        Ok(list) => Json(
            list.into_iter()
                .map(|a| ActionJson { action_name: a.action_name, category: a.category, holdable: a.holdable })
                .collect::<Vec<_>>(),
        )
        .into_response(),
        Err(()) => error(StatusCode::SERVICE_UNAVAILABLE, NOT_CONNECTED),
    }
}

#[derive(Deserialize)]
struct ArmRequest {
    #[serde(default)]
    action_name: String,
}

pub(crate) async fn arm<A: Actions>(State(s): State<Arc<Shared<A>>>, body: Bytes) -> Response {
    if !s.cfg.hazardous_actions_enabled {
        return error(StatusCode::FORBIDDEN, DISABLED);
    }
    let req: ArmRequest = match json_body(&body) {
        Ok(r) => r,
        Err(e) => return e,
    };
    match s.armer.arm(&req.action_name) {
        Ok(token) => {
            Json(serde_json::json!({ "confirm_token": token, "expires_in_ms": TOKEN_TTL.as_millis() as u64 })).into_response()
        }
        Err(message) => error(StatusCode::BAD_REQUEST, &message),
    }
}

#[derive(Deserialize)]
struct TriggerRequest {
    #[serde(default)]
    action_name: String,
    #[serde(default)]
    hold_ms: u32,
    #[serde(default)]
    confirm_token: String,
}

pub(crate) async fn trigger<A: Actions>(State(s): State<Arc<Shared<A>>>, body: Bytes) -> Response {
    let Some(actions) = &s.deps.actions else { return error(StatusCode::SERVICE_UNAVAILABLE, NOT_CONNECTED) };
    let req: TriggerRequest = match json_body(&body) {
        Ok(r) => r,
        Err(e) => return e,
    };
    if is_hazardous(&req.action_name) {
        if !s.cfg.hazardous_actions_enabled {
            return error(StatusCode::FORBIDDEN, DISABLED);
        }
        if !s.armer.spend(&req.action_name, &req.confirm_token) {
            return error(StatusCode::PRECONDITION_REQUIRED, "confirmation required: call /v1/actions/arm first");
        }
    }
    match actions.trigger(&req.action_name, req.hold_ms).await {
        Ok(resp) => {
            let status = TriggerGameActionStatus::try_from(resp.status)
                .map(|s| s.as_str_name().to_string())
                .unwrap_or_else(|_| resp.status.to_string());
            Json(serde_json::json!({ "status": status, "message": resp.message })).into_response()
        }
        Err(()) => error(StatusCode::SERVICE_UNAVAILABLE, NOT_CONNECTED),
    }
}
