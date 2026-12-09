//! Vehicles (cars, SUVs, vans, pickups, trucks) and the TPMS sensor on each
//! tyre, for the dashboard's vehicle view. Called cars in the API and storage,
//! which came first.
//!
//! Kept as one JSON value in the `settings` table. Pressures are stored in
//! kPa; the browser converts to the viewer's unit (PSI, kPa or bar). Sensors
//! are matched to rtl_433 devices by their transmitter ID (and model, when
//! picked from the list), so a sensor can be entered before it's been heard.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

pub const SETTINGS_KEY: &str = "tpms_cars";
pub const MAX_CARS: usize = 20;
/// Sensible tyre pressures: 0.5–10 bar (about 7–145 psi).
const KPA_RANGE: std::ops::RangeInclusive<f64> = 50.0..=1000.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Wheel {
    Fl,
    Fr,
    Rl,
    Rr,
    Spare,
}

/// What the vehicle is, for the outline drawn on its card.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VehicleKind {
    #[default]
    Car,
    /// SUV or 4x4.
    Suv,
    Van,
    Pickup,
    Truck,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tyre {
    /// Transmitter ID as rtl_433 reports it (e.g. `5b1d0a03`); None = no sensor.
    #[serde(default)]
    pub sensor: Option<String>,
    /// rtl_433 model, when picked from the sensors heard; narrows the match.
    #[serde(default)]
    pub model: Option<String>,
    /// Recommended pressure for this tyre (kPa), overriding the axle's.
    #[serde(default)]
    pub kpa: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Car {
    /// Assigned by the server; 0 (or absent) for a new car.
    #[serde(default)]
    pub id: u32,
    pub name: String,
    /// Absent in configs saved before vehicle types: a car.
    #[serde(default)]
    pub kind: VehicleKind,
    /// Body colour as `#rrggbb`, for its outline; None = neutral.
    #[serde(default)]
    pub colour: Option<String>,
    #[serde(default)]
    pub reg: String,
    /// Recommended pressures (kPa), from the door-pillar sticker or handbook.
    pub front_kpa: f64,
    pub rear_kpa: f64,
    #[serde(default)]
    pub tyres: BTreeMap<Wheel, Tyre>,
}

/// When a tyre's reading is flagged.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Thresholds {
    /// Amber when this many percent below the recommended pressure.
    pub amber_pct: f64,
    /// Red when this many percent below.
    pub red_pct: f64,
    /// Readings older than this many minutes are shown faded (not a warning).
    pub stale_min: u32,
}

impl Default for Thresholds {
    fn default() -> Self {
        Thresholds { amber_pct: 10.0, red_pct: 20.0, stale_min: 30 }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CarsConfig {
    #[serde(default)]
    pub cars: Vec<Car>,
    #[serde(default)]
    pub thresholds: Thresholds,
}

fn check_kpa(what: &str, v: f64) -> Result<(), String> {
    if v.is_finite() && KPA_RANGE.contains(&v) {
        Ok(())
    } else {
        Err(format!("{what}: pressure must be between 50 and 1000 kPa (7–145 psi)"))
    }
}

fn clean_text(what: &str, s: &str, max: usize) -> Result<String, String> {
    let s = s.trim();
    if s.chars().count() > max || s.chars().any(char::is_control) {
        return Err(format!("{what} must be at most {max} characters"));
    }
    Ok(s.to_string())
}

impl CarsConfig {
    /// Tidy and check a config from the browser; give new cars ids.
    pub fn normalise(mut self, before: &CarsConfig) -> Result<CarsConfig, String> {
        let t = &self.thresholds;
        if !(t.amber_pct.is_finite() && t.red_pct.is_finite())
            || t.amber_pct < 1.0
            || t.red_pct > 90.0
            || t.amber_pct >= t.red_pct
        {
            return Err("thresholds: amber must be at least 1 % and below red, red at most 90 %".into());
        }
        if !(1..=10_080).contains(&t.stale_min) {
            return Err("thresholds: stale time must be 1 minute to 7 days".into());
        }
        if self.cars.len() > MAX_CARS {
            return Err(format!("at most {MAX_CARS} vehicles"));
        }
        let mut next_id = self.cars.iter().chain(&before.cars).map(|c| c.id).max().unwrap_or(0) + 1;
        let mut ids = HashSet::new();
        let mut sensors: HashSet<String> = HashSet::new();
        for car in &mut self.cars {
            car.name = clean_text("name", &car.name, 40)?;
            if car.name.is_empty() {
                return Err("every vehicle needs a name".into());
            }
            car.reg = clean_text("registration", &car.reg, 12)?.to_uppercase();
            car.colour = match car.colour.as_deref().map(str::trim) {
                None | Some("") => None,
                Some(c) if c.len() == 7 && c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_hexdigit()) => {
                    Some(c.to_lowercase())
                }
                Some(_) => return Err(format!("{}: colour must be #rrggbb", car.name)),
            };
            check_kpa(&car.name, car.front_kpa)?;
            check_kpa(&car.name, car.rear_kpa)?;
            if car.id == 0 || !ids.insert(car.id) {
                car.id = next_id;
                next_id += 1;
                ids.insert(car.id);
            }
            for (wheel, tyre) in &mut car.tyres {
                if let Some(k) = tyre.kpa {
                    check_kpa(&car.name, k)?;
                }
                tyre.sensor = match tyre.sensor.as_deref().map(str::trim) {
                    None | Some("") => None,
                    Some(s) => {
                        let s = s.to_lowercase();
                        if s.len() > 24 || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
                            return Err(format!("{}: sensor ID must be up to 24 letters or digits", car.name));
                        }
                        Some(s)
                    }
                };
                tyre.model = match tyre.model.as_deref().map(str::trim) {
                    None | Some("") => None,
                    Some(m) => Some(clean_text("model", m, 64)?),
                };
                if tyre.sensor.is_none() {
                    tyre.model = None;
                }
                if let Some(s) = &tyre.sensor {
                    if !sensors.insert(s.clone()) {
                        return Err(format!(
                            "sensor {s} is on more than one tyre ({} {}); each sensor belongs to one tyre",
                            car.name,
                            format!("{wheel:?}").to_uppercase()
                        ));
                    }
                }
            }
            car.tyres.retain(|_, t| *t != Tyre::default());
        }
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn car(name: &str) -> Car {
        Car { id: 0, name: name.into(), kind: VehicleKind::Car, colour: None, reg: " ab12 cde ".into(), front_kpa: 230.0, rear_kpa: 250.0, tyres: BTreeMap::new() }
    }

    fn with_sensor(mut c: Car, w: Wheel, id: &str) -> Car {
        c.tyres.insert(w, Tyre { sensor: Some(id.into()), model: Some("Ford".into()), kpa: None });
        c
    }

    #[test]
    fn assigns_ids_and_tidies() {
        let cfg = CarsConfig { cars: vec![car("Fiesta"), car("Van")], thresholds: Thresholds::default() };
        let out = cfg.normalise(&CarsConfig::default()).unwrap();
        assert_eq!(out.cars[0].id, 1);
        assert_eq!(out.cars[1].id, 2);
        assert_eq!(out.cars[0].reg, "AB12 CDE");
        // Existing ids are kept; new ones don't reuse a removed car's.
        let mut again = out.clone();
        again.cars.remove(0);
        again.cars.push(car("New"));
        let out2 = again.normalise(&out).unwrap();
        assert_eq!(out2.cars.iter().map(|c| c.id).collect::<Vec<_>>(), vec![2, 3]);
    }

    #[test]
    fn a_sensor_belongs_to_one_tyre() {
        let a = with_sensor(car("A"), Wheel::Fl, "5B1D0A01");
        let b = with_sensor(car("B"), Wheel::Rr, "5b1d0a01");
        let cfg = CarsConfig { cars: vec![a.clone(), b], thresholds: Thresholds::default() };
        assert!(cfg.normalise(&CarsConfig::default()).unwrap_err().contains("more than one tyre"));
        let ok = CarsConfig { cars: vec![a], thresholds: Thresholds::default() }.normalise(&CarsConfig::default()).unwrap();
        assert_eq!(ok.cars[0].tyres[&Wheel::Fl].sensor.as_deref(), Some("5b1d0a01"));
    }

    #[test]
    fn rejects_bad_values() {
        let none = CarsConfig::default();
        let mut c = car("A");
        c.front_kpa = 5.0;
        assert!(CarsConfig { cars: vec![c], ..Default::default() }.normalise(&none).is_err());
        assert!(CarsConfig { cars: vec![car("  ")], ..Default::default() }.normalise(&none).is_err());
        let t = Thresholds { amber_pct: 20.0, red_pct: 10.0, stale_min: 30 };
        assert!(CarsConfig { cars: vec![], thresholds: t }.normalise(&none).is_err());
        let t = Thresholds { stale_min: 0, ..Default::default() };
        assert!(CarsConfig { cars: vec![], thresholds: t }.normalise(&none).is_err());
        let mut c = car("A");
        c.colour = Some("blue".into());
        assert!(CarsConfig { cars: vec![c], ..Default::default() }.normalise(&none).is_err());
        let mut c = car("A");
        c.colour = Some("#1A2B3C".into());
        let out = CarsConfig { cars: vec![c], ..Default::default() }.normalise(&none).unwrap();
        assert_eq!(out.cars[0].colour.as_deref(), Some("#1a2b3c"));
        let bad = with_sensor(car("A"), Wheel::Spare, "12 34");
        assert!(CarsConfig { cars: vec![bad], ..Default::default() }.normalise(&none).is_err());
    }

    #[test]
    fn empty_tyres_are_dropped() {
        let mut c = car("A");
        c.tyres.insert(Wheel::Fl, Tyre { sensor: Some(" ".into()), model: Some("x".into()), kpa: None });
        let out = CarsConfig { cars: vec![c], ..Default::default() }.normalise(&CarsConfig::default()).unwrap();
        assert!(out.cars[0].tyres.is_empty());
    }

    #[test]
    fn parses_browser_json() {
        let v: CarsConfig = serde_json::from_str(
            r#"{"cars":[{"name":"Fiesta","reg":"","front_kpa":220,"rear_kpa":220,
                "tyres":{"fl":{"sensor":"5b1d0a01","model":"Ford"},"spare":{"kpa":420}}}],
                "thresholds":{"amber_pct":10,"red_pct":20,"stale_min":30}}"#,
        )
        .unwrap();
        assert_eq!(v.cars[0].tyres[&Wheel::Spare].kpa, Some(420.0));
        // Saved before vehicle types: a car.
        assert_eq!(v.cars[0].kind, VehicleKind::Car);
        let van: Car =
            serde_json::from_str(r#"{"name":"Van","kind":"van","front_kpa":300,"rear_kpa":350}"#).unwrap();
        assert_eq!(van.kind, VehicleKind::Van);
        assert!(serde_json::from_str::<Car>(r#"{"name":"X","kind":"boat","front_kpa":300,"rear_kpa":350}"#).is_err());
    }
}
