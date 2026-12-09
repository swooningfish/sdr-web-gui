//! ISM / TPMS devices, their events, and the rtl_433 decoder settings.

use axum::extract::{Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{AdminUser, ApiError, AppState, AuthUser};
use crate::auth::{Role, Session};
use crate::decoders::rtl433::{DistanceModel, Rtl433Config, SpecError, DISTANCE_KEY};
use crate::events::{self, Device, EventRow};

/// Other people's sensor data (TPMS IDs especially) is only shown to admins
/// unless SDRD_ISM_VIEWERS is set.
pub fn can_see_ism(state: &AppState, s: &Session) -> bool {
    s.user.role == Role::Admin || state.cfg.ism_viewers
}

fn ism_user(state: &AppState, s: &Session) -> Result<(), ApiError> {
    if can_see_ism(state, s) {
        Ok(())
    } else {
        Err(ApiError::forbidden("sensor data is limited to admins"))
    }
}

fn not_found() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "no such device")
}

#[derive(Deserialize)]
pub struct ListQuery {
    limit: Option<i64>,
    before: Option<i64>,
    /// With `before`: page after this event (events sharing its time stay apart).
    before_id: Option<i64>,
    since: Option<i64>,
    decoder: Option<String>,
}

/// Viewers may list public decoders (APRS) only; sensor data needs ISM access.
fn check_decoder(state: &AppState, s: &Session, decoder: Option<&str>) -> Result<(), ApiError> {
    match decoder {
        Some(d) if events::is_public(d) => Ok(()),
        _ => ism_user(state, s),
    }
}

pub async fn list_devices(
    State(state): State<AppState>,
    AuthUser(s): AuthUser,
    Query(q): Query<ListQuery>,
) -> Result<Json<Vec<Device>>, ApiError> {
    check_decoder(&state, &s, q.decoder.as_deref())?;
    let limit = q.limit.unwrap_or(500).clamp(1, 2000);
    Ok(Json(
        events::list_devices(&state.db, q.decoder.as_deref(), limit)
            .await
            .map_err(ApiError::internal)?,
    ))
}

pub async fn device_events(
    State(state): State<AppState>,
    AuthUser(s): AuthUser,
    Path(id): Path<i64>,
    Query(q): Query<ListQuery>,
) -> Result<Json<Vec<EventRow>>, ApiError> {
    let d = events::get_device(&state.db, id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(not_found)?;
    check_decoder(&state, &s, Some(&d.decoder))?;
    // Enough for a week of a sensor that reports every couple of minutes.
    let limit = q.limit.unwrap_or(200).clamp(1, 10_000);
    Ok(Json(
        events::device_events(&state.db, id, q.since, q.before, q.before_id, limit)
            .await
            .map_err(ApiError::internal)?,
    ))
}

#[derive(Deserialize)]
pub struct SeriesQuery {
    since: i64,
    until: Option<i64>,
    /// Points per field, at most.
    buckets: Option<i64>,
    /// Comma-separated data fields, e.g. `temperature_C,humidity`.
    fields: String,
}

/// Averaged readings for charts over ranges too long to send every packet.
pub async fn device_series(
    State(state): State<AppState>,
    AuthUser(s): AuthUser,
    Path(id): Path<i64>,
    Query(q): Query<SeriesQuery>,
) -> Result<Json<Value>, ApiError> {
    device_by_id(&state, &s, id).await?;
    let until = q.until.unwrap_or_else(crate::db::now_ms);
    if until <= q.since {
        return Err(ApiError::bad_request("until must be after since"));
    }
    let fields: Vec<String> = q.fields.split(',').filter(|f| !f.is_empty()).map(str::to_string).collect();
    let plain = |f: &String| f.len() <= 64 && f.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if fields.is_empty() || fields.len() > 20 || !fields.iter().all(plain) {
        return Err(ApiError::bad_request("fields: 1–20 names of letters, digits and _"));
    }
    let buckets = q.buckets.unwrap_or(500).clamp(10, 2000);
    let step = ((until - q.since) / buckets).max(1000);
    let rows = events::device_series(&state.db, id, q.since, until, step, &fields)
        .await
        .map_err(ApiError::internal)?;
    let mut out = serde_json::Map::new();
    for (i, f) in fields.iter().enumerate() {
        let pts: Vec<Value> = rows
            .iter()
            .filter_map(|(t, v)| v[i].map(|x| json!({ "t": t + step / 2, "v": x })))
            .collect();
        if !pts.is_empty() {
            out.insert(f.clone(), pts.into());
        }
    }
    Ok(Json(json!({ "step_ms": step, "fields": out })))
}

#[derive(Deserialize)]
pub struct CsvQuery {
    since: Option<i64>,
    until: Option<i64>,
}

/// "2026-11-18 09:30:05" (UTC), which spreadsheets read as a date and time.
fn utc_text(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let (days, sod) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}", sod / 3600, sod / 60 % 60, sod % 60)
}

/// One CSV cell. Text a spreadsheet would run as a formula gets a leading '
/// (anyone can transmit a packet).
fn csv_cell(out: &mut String, v: &str) {
    let v = if v.starts_with(['=', '+', '-', '@', '\t', '\r']) { format!("'{v}") } else { v.to_string() };
    if v.contains([',', '"', '\n', '\r']) {
        out.push('"');
        out.push_str(&v.replace('"', "\"\""));
        out.push('"');
    } else {
        out.push_str(&v);
    }
}

fn csv_row(e: &EventRow, keys: &[String]) -> String {
    let num = |v: Option<String>| v.unwrap_or_default();
    let mut out = format!(
        "{},{},{},{},{}",
        utc_text(e.ts),
        e.ts,
        num(e.freq_hz.map(|f| f.to_string())),
        num(e.rssi.map(|f| f.to_string())),
        num(e.snr.map(|f| f.to_string())),
    );
    let data: serde_json::Map<String, Value> = serde_json::from_str(&e.data).unwrap_or_default();
    for k in keys {
        out.push(',');
        match data.get(k) {
            None | Some(Value::Null) => {}
            Some(Value::String(s)) => csv_cell(&mut out, s),
            Some(Value::Number(n)) => out.push_str(&n.to_string()),
            Some(Value::Bool(b)) => out.push_str(if *b { "true" } else { "false" }),
            Some(v) => csv_cell(&mut out, &v.to_string()),
        }
    }
    out.push_str("\r\n");
    out
}

/// Rows written to the CSV per database query.
const CSV_PAGE: i64 = 2000;

/// A device's readings as CSV, oldest first, streamed (years of a sensor run
/// to millions of rows).
pub async fn device_csv(
    State(state): State<AppState>,
    AuthUser(s): AuthUser,
    Path(id): Path<i64>,
    Query(q): Query<CsvQuery>,
) -> Result<Response, ApiError> {
    let d = device_by_id(&state, &s, id).await?;
    let since = q.since.unwrap_or(0);
    let until = q.until.unwrap_or(i64::MAX);
    // rssi and snr already have columns of their own.
    let mut keys = events::data_keys(&state.db, id, since, until)
        .await
        .map_err(ApiError::internal)?;
    keys.retain(|k| k != "rssi" && k != "snr");
    let keys = std::sync::Arc::new(keys);
    let mut head = String::from("time_utc,ts_ms,freq_hz,rssi,snr");
    for k in keys.iter() {
        head.push(',');
        csv_cell(&mut head, k);
    }
    head.push_str("\r\n");

    let db = state.db.clone();
    // State: (header still to send, last event sent as (ts, id), no more pages).
    let start = (Some(head), (since.saturating_sub(1), i64::MAX), false);
    let body = futures_util::stream::unfold(start, move |(head, after, done)| {
        let db = db.clone();
        let keys = keys.clone();
        async move {
            if let Some(h) = head {
                return Some((Ok(bytes::Bytes::from(h)), (None, after, false)));
            }
            if done {
                return None;
            }
            match events::events_after(&db, id, after, until, CSV_PAGE).await {
                Ok(page) => {
                    let last = page.last().map(|e| (e.ts, e.id))?;
                    let chunk: String = page.iter().map(|e| csv_row(e, &keys)).collect();
                    Some((Ok(bytes::Bytes::from(chunk)), (None, last, page.len() < CSV_PAGE as usize)))
                }
                Err(e) => {
                    tracing::warn!("CSV export of device {id}: {e:#}");
                    Some((Err(std::io::Error::other(e.to_string())), (None, after, true)))
                }
            }
        }
    });

    let name = d.name.clone().unwrap_or_else(|| format!("{} {}", d.model, d.dev_id.clone().unwrap_or_default()));
    let name: String = name
        .trim()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' })
        .collect();
    let file = format!("{}-{}.csv", name.trim_matches('_'), &utc_text(crate::db::now_ms())[..10]);
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{file}\"")),
            (header::CACHE_CONTROL, "no-store".to_string()),
        ],
        axum::body::Body::from_stream(body),
    )
        .into_response())
}

pub async fn recent_events(
    State(state): State<AppState>,
    AuthUser(s): AuthUser,
    Query(q): Query<ListQuery>,
) -> Result<Json<Vec<EventRow>>, ApiError> {
    check_decoder(&state, &s, q.decoder.as_deref())?;
    let limit = q.limit.unwrap_or(100).clamp(1, 500);
    Ok(Json(
        events::recent_events(&state.db, q.decoder.as_deref(), limit)
            .await
            .map_err(ApiError::internal)?,
    ))
}

/// The latest packet's radio signal for a device (rtl_433 only; kept in memory).
async fn raw_signal(
    state: &AppState,
    s: &Session,
    id: i64,
) -> Result<std::sync::Arc<crate::decoders::burst::RawSignal>, ApiError> {
    let d = events::get_device(&state.db, id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(not_found)?;
    check_decoder(state, s, Some(&d.decoder))?;
    state
        .rtl433
        .raw_signal(&d.key)
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "no signal captured for this device since sdrd started"))
}

pub async fn device_raw(
    State(state): State<AppState>,
    AuthUser(s): AuthUser,
    Path(id): Path<i64>,
) -> Result<Json<Value>, ApiError> {
    let sig = raw_signal(&state, &s, id).await?;
    let mut v = serde_json::to_value(&*sig).map_err(ApiError::internal)?;
    v["file_name"] = sig.file_name().into();
    Ok(Json(v))
}

/// The burst as signed 8-bit IQ, named so `rtl_433 -r <file>` picks up the
/// frequency and sample rate.
pub async fn device_raw_iq(
    State(state): State<AppState>,
    AuthUser(s): AuthUser,
    Path(id): Path<i64>,
) -> Result<Response, ApiError> {
    let sig = raw_signal(&state, &s, id).await?;
    let bytes: Vec<u8> = sig.iq.iter().map(|b| *b as u8).collect();
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_string()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{}\"", sig.file_name())),
            (header::CACHE_CONTROL, "no-store".to_string()),
        ],
        bytes,
    )
        .into_response())
}

async fn device_by_id(state: &AppState, s: &Session, id: i64) -> Result<Device, ApiError> {
    let d = events::get_device(&state.db, id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(not_found)?;
    check_decoder(state, s, Some(&d.decoder))?;
    Ok(d)
}

/// Whether the device's next burst will be saved with its event.
pub async fn get_burst_log(
    State(state): State<AppState>,
    AuthUser(s): AuthUser,
    Path(id): Path<i64>,
) -> Result<Json<Value>, ApiError> {
    let d = device_by_id(&state, &s, id).await?;
    Ok(Json(json!({ "armed": state.rtl433.raw_store().is_armed(&d.key) })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BurstLogReq {
    armed: bool,
}

pub async fn set_burst_log(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<i64>,
    Json(req): Json<BurstLogReq>,
) -> Result<Json<Value>, ApiError> {
    let d = device_by_id(&state, &admin, id).await?;
    if d.decoder != crate::decoders::rtl433::NAME {
        return Err(ApiError::bad_request("only rtl_433 devices have bursts to log"));
    }
    state.rtl433.raw_store().arm(&d.key, req.armed);
    tracing::info!(by = %admin.user.username, device = %d.key, armed = req.armed, "log next burst");
    Ok(Json(json!({ "armed": req.armed })))
}

async fn saved_burst(state: &AppState, s: &Session, event_id: i64) -> Result<(String, Vec<u8>), ApiError> {
    let (_, decoder) = events::get_event(&state.db, event_id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "no such event"))?;
    check_decoder(state, s, Some(&decoder))?;
    events::get_burst(&state.db, event_id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "no burst saved with this event"))
}

pub async fn event_burst(
    State(state): State<AppState>,
    AuthUser(s): AuthUser,
    Path(id): Path<i64>,
) -> Result<Json<Value>, ApiError> {
    let (meta, _) = saved_burst(&state, &s, id).await?;
    Ok(Json(serde_json::from_str(&meta).map_err(ApiError::internal)?))
}

pub async fn event_burst_iq(
    State(state): State<AppState>,
    AuthUser(s): AuthUser,
    Path(id): Path<i64>,
) -> Result<Response, ApiError> {
    let (meta, iq) = saved_burst(&state, &s, id).await?;
    let name = serde_json::from_str::<Value>(&meta)
        .ok()
        .and_then(|m| m["file_name"].as_str().map(str::to_string))
        .unwrap_or_else(|| "burst.cs8".into());
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_string()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\"")),
            (header::CACHE_CONTROL, "private, max-age=604800, immutable".to_string()),
        ],
        iq,
    )
        .into_response())
}

pub async fn delete_event_burst(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<i64>,
) -> Result<Json<Value>, ApiError> {
    if !events::delete_burst(&state.db, id).await.map_err(ApiError::internal)? {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "no burst saved with this event"));
    }
    tracing::info!(by = %admin.user.username, event = id, "saved burst deleted");
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DevicePatch {
    /// Empty string clears the name.
    name: Option<String>,
    tracked: Option<bool>,
    /// Show on the sensor dashboard (also tracks the device).
    dashboard: Option<bool>,
    /// true: show the high and low from now on; false: over the whole chart again.
    reset_range: Option<bool>,
}

pub async fn update_device(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<i64>,
    Json(p): Json<DevicePatch>,
) -> Result<Json<Device>, ApiError> {
    let before = events::get_device(&state.db, id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(not_found)?;
    let name = match p.name {
        None => None,
        Some(n) => {
            let n = n.trim().to_string();
            if n.chars().count() > 64 || n.chars().any(char::is_control) {
                return Err(ApiError::bad_request("name must be at most 64 characters"));
            }
            Some(if n.is_empty() { None } else { Some(n) })
        }
    };
    events::update_device(&state.db, id, name, p.tracked)
        .await
        .map_err(ApiError::internal)?;
    if let Some(reset) = p.reset_range {
        events::set_range_from(&state.db, id, reset.then(crate::db::now_ms))
            .await
            .map_err(ApiError::internal)?;
    }
    // An untracked device gets purged once it goes quiet, so it can't stay on
    // the dashboard; pinning one tracks it.
    let dashboard = if p.tracked == Some(false) { Some(false) } else { p.dashboard };
    if let Some(on) = dashboard {
        events::set_on_dashboard(&state.db, id, on)
            .await
            .map_err(ApiError::internal)?;
    }
    let after = events::get_device(&state.db, id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(not_found)?;
    if let Some(m) = &state.mqtt {
        if after.tracked {
            m.announce(&after);
        } else if before.tracked {
            m.retract(&before);
        }
    }
    tracing::info!(
        by = %admin.user.username,
        device = %after.key,
        tracked = after.tracked,
        dashboard = after.dash_pos.is_some(),
        "device updated"
    );
    Ok(Json(after))
}

/// Devices pinned to the sensor dashboard, in order.
pub async fn dashboard(State(state): State<AppState>, AuthUser(s): AuthUser) -> Result<Json<Vec<Device>>, ApiError> {
    ism_user(&state, &s)?;
    Ok(Json(events::dashboard_devices(&state.db).await.map_err(ApiError::internal)?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DashboardOrder {
    ids: Vec<i64>,
}

pub async fn set_dashboard_order(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(o): Json<DashboardOrder>,
) -> Result<Json<Vec<Device>>, ApiError> {
    let mut ids = o.ids;
    if ids.len() > 1000 {
        return Err(ApiError::bad_request("too many devices"));
    }
    let mut seen = std::collections::HashSet::new();
    ids.retain(|id| seen.insert(*id));
    events::reorder_dashboard(&state.db, &ids).await.map_err(ApiError::internal)?;
    tracing::info!(by = %admin.user.username, "dashboard reordered");
    Ok(Json(events::dashboard_devices(&state.db).await.map_err(ApiError::internal)?))
}

pub async fn delete_device(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<i64>,
) -> Result<Json<Value>, ApiError> {
    let d = events::get_device(&state.db, id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(not_found)?;
    events::delete_device(&state.db, id).await.map_err(ApiError::internal)?;
    if let (Some(m), true) = (&state.mqtt, d.tracked) {
        m.retract(&d);
    }
    tracing::info!(by = %admin.user.username, device = %d.key, "device deleted");
    Ok(Json(json!({ "ok": true })))
}

/// Delete a sensor's stored readings but keep the sensor (its name, dashboard
/// place and car tyre). SSTV channels and pass logs are managed from their
/// own pages.
pub async fn clear_history(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<i64>,
) -> Result<Json<Device>, ApiError> {
    let d = events::get_device(&state.db, id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(not_found)?;
    if d.decoder == crate::decoders::sstv::NAME || d.decoder == crate::scheduler::PASSES {
        return Err(ApiError::bad_request("delete images and recordings from their own page"));
    }
    let cleared = events::clear_history(&state.db, id).await.map_err(ApiError::internal)?;
    tracing::info!(by = %admin.user.username, device = %d.key, cleared, "device history cleared");
    let after = events::get_device(&state.db, id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(not_found)?;
    Ok(Json(after))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdList {
    pub ids: Vec<i64>,
}

/// Most items one bulk request may touch.
pub const MAX_BULK: usize = 1000;

/// Delete several sensors / APRS stations (and their history) at once.
/// SSTV channels and pass logs are skipped: their images and recordings are
/// managed from their own pages.
pub async fn delete_devices(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(req): Json<IdList>,
) -> Result<Json<Value>, ApiError> {
    if req.ids.is_empty() || req.ids.len() > MAX_BULK {
        return Err(ApiError::bad_request(format!("give 1–{MAX_BULK} ids")));
    }
    let mut deleted = 0;
    for id in req.ids {
        let Some(d) = events::get_device(&state.db, id).await.map_err(ApiError::internal)? else {
            continue;
        };
        if d.decoder == crate::decoders::sstv::NAME || d.decoder == crate::scheduler::PASSES {
            continue;
        }
        events::delete_device(&state.db, id).await.map_err(ApiError::internal)?;
        if let (Some(m), true) = (&state.mqtt, d.tracked) {
            m.retract(&d);
        }
        deleted += 1;
    }
    tracing::info!(by = %admin.user.username, deleted, "devices deleted in bulk");
    Ok(Json(json!({ "deleted": deleted })))
}

pub async fn get_rtl433(State(state): State<AppState>, AuthUser(s): AuthUser) -> Result<Json<Value>, ApiError> {
    ism_user(&state, &s)?;
    let distance = crate::db::get_setting::<DistanceModel>(&state.db, DISTANCE_KEY)
        .await
        .unwrap_or_else(|e| {
            tracing::warn!("distance model: {e:#}");
            None
        })
        .unwrap_or_default();
    Ok(Json(json!({
        "config": state.rtl433.config(),
        "status": state.rtl433.status(),
        "mqtt": state.mqtt.as_ref().map(|m| m.status()),
        "record_all_bursts": state.rtl433.raw_store().record_all(),
        "distance": distance,
    })))
}

/// Calibration for the distance shown next to each sensor's signal level.
pub async fn set_distance(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(m): Json<DistanceModel>,
) -> Result<Json<DistanceModel>, ApiError> {
    m.validate().map_err(ApiError::bad_request)?;
    crate::db::set_setting(&state.db, DISTANCE_KEY, &m)
        .await
        .map_err(ApiError::internal)?;
    tracing::info!(by = %admin.user.username, ref_db = m.ref_db, exponent = m.exponent, "sensor distance model");
    Ok(Json(m))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordAllReq {
    on: bool,
}

/// Save every sensor's bursts with their packets (kept across restarts).
pub async fn set_record_all(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(req): Json<RecordAllReq>,
) -> Result<Json<Value>, ApiError> {
    crate::db::set_setting(&state.db, crate::decoders::rtl433::RECORD_ALL_KEY, &req.on)
        .await
        .map_err(ApiError::internal)?;
    state.rtl433.raw_store().set_record_all(req.on);
    tracing::info!(by = %admin.user.username, on = req.on, "record all bursts");
    Ok(Json(json!({ "on": req.on })))
}

pub async fn set_rtl433(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(cfg): Json<Rtl433Config>,
) -> Result<Json<Value>, ApiError> {
    cfg.validate().map_err(ApiError::bad_request)?;
    for f in cfg.flex.iter().filter(|f| f.enabled) {
        match state.rtl433.check_spec(&f.spec).await {
            Ok(()) => {}
            Err(SpecError::Invalid(m)) => return Err(ApiError::bad_request(format!("{}: {m}", f.spec))),
            // Can't verify without the binary; the decoder status will show the problem.
            Err(SpecError::Unavailable(m)) => tracing::warn!("{m}"),
        }
    }
    state
        .rtl433
        .set_config(&state.db, cfg.clone())
        .await
        .map_err(ApiError::internal)?;
    tracing::info!(by = %admin.user.username, enabled = cfg.enabled, freq = cfg.frequency_hz, "rtl_433 configured");
    Ok(Json(json!({ "config": cfg })))
}

#[derive(Deserialize)]
pub struct CheckReq {
    spec: String,
}

pub async fn check_spec(
    State(state): State<AppState>,
    _admin: AdminUser,
    Json(req): Json<CheckReq>,
) -> Json<Value> {
    Json(match state.rtl433.check_spec(&req.spec).await {
        Ok(()) => json!({ "ok": true }),
        Err(SpecError::Invalid(m)) | Err(SpecError::Unavailable(m)) => json!({ "ok": false, "message": m }),
    })
}
