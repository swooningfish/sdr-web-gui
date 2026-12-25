//! FT8 bands and status (amateur traffic is public: any signed-in user).

use axum::extract::State;
use axum::Json;
use serde_json::{json, Value};

use super::{AdminUser, ApiError, AppState, AuthUser};
use crate::decoders::ft8::Ft8Config;

pub async fn get_config(State(state): State<AppState>, _user: AuthUser) -> Json<Value> {
    let rx = &state.receivers.ft8;
    let in_use = rx.in_use().borrow().clone();
    Json(json!({
        "config": state.ft8.config(),
        "status": state.ft8.status(),
        // The receiver FT8 is decoded from: its own dongle, else the main one.
        "own_receiver": rx.is_dedicated(),
        "receiver": in_use,
        "map_tiles": state.cfg.map_tile_url,
    }))
}

pub async fn set_config(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(cfg): Json<Ft8Config>,
) -> Result<Json<Value>, ApiError> {
    cfg.validate().map_err(ApiError::bad_request)?;
    state.ft8.set_config(&state.db, cfg.clone()).await.map_err(ApiError::internal)?;
    tracing::info!(by = %admin.user.username, bands = cfg.bands.len(), "FT8 configured");
    Ok(Json(json!({ "config": cfg })))
}
