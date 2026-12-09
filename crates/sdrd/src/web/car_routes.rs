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

/// The DVLA Vehicle Enquiry Service (UK): free, with a key from the DVLA.
const DVLA_URL: &str = "https://driver-vehicle-licensing.api.gov.uk/vehicle-enquiry/v1/vehicles";

#[derive(serde::Deserialize)]
pub struct LookupReq {
    reg: String,
}

/// What the DVLA holds about a vehicle that's worth showing here.
#[derive(serde::Serialize, Default, Debug, PartialEq)]
pub struct VehicleInfo {
    pub reg: String,
    pub make: Option<String>,
    /// As the DVLA names it, e.g. `BLUE`, `SILVER`.
    pub colour: Option<String>,
    pub year: Option<u32>,
    pub fuel: Option<String>,
}

/// Whether registration lookup is set up (the editor only offers it then).
pub async fn lookup_status(State(state): State<AppState>, _admin: AdminUser) -> Json<serde_json::Value> {
    Json(serde_json::json!({ "enabled": state.cfg.dvla_api_key.is_some() }))
}

/// Look up a UK registration with the DVLA. Admins only: it spends the
/// server's key and sends the registration to the DVLA.
pub async fn lookup(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Json(req): Json<LookupReq>,
) -> Result<Json<VehicleInfo>, ApiError> {
    let Some(key) = state.cfg.dvla_api_key.clone() else {
        return Err(ApiError::bad_request("registration lookup isn't set up (SDRD_DVLA_API_KEY)"));
    };
    let reg = normalise_reg(&req.reg).ok_or_else(|| ApiError::bad_request("enter a UK registration, e.g. AB12 CDE"))?;
    let res = tokio::task::spawn_blocking(move || dvla_fetch(&key, &reg))
        .await
        .map_err(ApiError::internal)?;
    res.map(Json).map_err(|(status, m)| ApiError::new(status, m))
}

/// Letters and digits only, upper case, 2–8 of them.
fn normalise_reg(s: &str) -> Option<String> {
    let r: String = s.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_uppercase();
    (2..=8).contains(&r.len()).then_some(()).filter(|_| r.bytes().all(|b| b.is_ascii_alphanumeric())).map(|_| r)
}

fn dvla_fetch(key: &str, reg: &str) -> Result<VehicleInfo, (axum::http::StatusCode, String)> {
    use axum::http::StatusCode;
    let agent = ureq::AgentBuilder::new().redirects(0).timeout(std::time::Duration::from_secs(15)).build();
    let resp = agent
        .post(DVLA_URL)
        .set("x-api-key", key)
        .set("Accept", "application/json")
        .set("Content-Type", "application/json")
        .send_string(&serde_json::json!({ "registrationNumber": reg }).to_string());
    let body: serde_json::Value = match resp {
        Ok(r) => r
            .into_string()
            .ok()
            .and_then(|b| serde_json::from_str(&b).ok())
            .ok_or_else(|| (StatusCode::BAD_GATEWAY, "DVLA answer unreadable".to_string()))?,
        Err(ureq::Error::Status(404, _)) => return Err((StatusCode::NOT_FOUND, format!("the DVLA has no vehicle {reg}"))),
        Err(ureq::Error::Status(400, _)) => {
            return Err((StatusCode::BAD_REQUEST, format!("the DVLA says {reg} isn't a valid registration")))
        }
        Err(ureq::Error::Status(code @ (401 | 403), _)) => {
            tracing::warn!(code, "DVLA refused the API key");
            return Err((StatusCode::BAD_GATEWAY, "the DVLA refused the API key (SDRD_DVLA_API_KEY)".into()));
        }
        Err(ureq::Error::Status(429, _)) => {
            return Err((StatusCode::TOO_MANY_REQUESTS, "DVLA rate limit, try again shortly".into()))
        }
        Err(ureq::Error::Status(code, _)) => return Err((StatusCode::BAD_GATEWAY, format!("the DVLA answered {code}"))),
        Err(e) => return Err((StatusCode::BAD_GATEWAY, format!("couldn't reach the DVLA: {e}"))),
    };
    Ok(parse_dvla(reg, &body))
}

fn parse_dvla(reg: &str, v: &serde_json::Value) -> VehicleInfo {
    let text = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    VehicleInfo {
        reg: text("registrationNumber").unwrap_or_else(|| reg.to_string()),
        make: text("make"),
        colour: text("colour"),
        year: v.get("yearOfManufacture").and_then(|x| x.as_u64()).and_then(|y| u32::try_from(y).ok()),
        fuel: text("fuelType"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regs_are_tidied() {
        assert_eq!(normalise_reg(" ab12 cde ").as_deref(), Some("AB12CDE"));
        assert_eq!(normalise_reg("A"), None);
        assert_eq!(normalise_reg("AB12-CDE"), None);
        assert_eq!(normalise_reg("AB12CDEFG"), None);
    }

    #[test]
    fn reads_the_dvla_answer() {
        let v = serde_json::json!({
            "registrationNumber": "AB12CDE", "make": "FORD", "colour": "BLUE",
            "yearOfManufacture": 2019, "fuelType": "PETROL", "taxStatus": "Taxed"
        });
        let i = parse_dvla("AB12CDE", &v);
        assert_eq!(i.make.as_deref(), Some("FORD"));
        assert_eq!(i.colour.as_deref(), Some("BLUE"));
        assert_eq!(i.year, Some(2019));
        assert_eq!(parse_dvla("X1", &serde_json::json!({})), VehicleInfo { reg: "X1".into(), ..Default::default() });
    }
}
