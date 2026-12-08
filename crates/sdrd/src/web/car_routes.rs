//! Cars with a TPMS sensor per tyre (see `crate::cars`). Shown to whoever
//! may see sensor data (it holds TPMS IDs); admins edit it.

use axum::extract::State;
use axum::Json;

use super::sensors::can_see_ism;
use super::{AdminUser, ApiError, AppState, AuthUser};
use crate::cars::{CarsConfig, SETTINGS_KEY};

async fn load(state: &AppState) -> Result<CarsConfig, ApiError> {
    Ok(crate::db::get_setting::<CarsConfig>(&state.db, SETTINGS_KEY)
        .await
        .map_err(ApiError::internal)?
        .unwrap_or_default())
}

pub async fn get(State(state): State<AppState>, AuthUser(s): AuthUser) -> Result<Json<CarsConfig>, ApiError> {
    if !can_see_ism(&state, &s) {
        return Err(ApiError::forbidden("sensor data is limited to admins"));
    }
    Ok(Json(load(&state).await?))
}

pub async fn set(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(cfg): Json<CarsConfig>,
) -> Result<Json<CarsConfig>, ApiError> {
    let before = load(&state).await?;
    let cfg = cfg.normalise(&before).map_err(ApiError::bad_request)?;
    crate::db::set_setting(&state.db, SETTINGS_KEY, &cfg)
        .await
        .map_err(ApiError::internal)?;
    tracing::info!(by = %admin.user.username, cars = cfg.cars.len(), "cars updated");
    Ok(Json(cfg))
}
