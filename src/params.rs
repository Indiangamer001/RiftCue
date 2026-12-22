//! Parameter model, presets and validation shared by config, API and DSP.
//!
//! Key names, defaults, presets, ranges and clamping follow the tested
//! RiftCue behavior so existing config files and UI code work as-is.
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const PRESET_KEYS: [&str; 5] = [
    "hpf_hz",
    "band1_gain_db",
    "band2_gain_db",
    "transient_gain_db",
    "duck_reduction_db",
];

pub const BOOL_PARAMS: [&str; 4] = ["power", "duck_enabled", "auto_pubg", "limiter_enabled"];

#[derive(Clone, Copy, Debug)]
pub struct Preset {
    pub key: &'static str,
    pub label: &'static str,
    pub hpf_hz: f64,
    pub band1_gain_db: f64,
    pub band2_gain_db: f64,
    pub transient_gain_db: f64,
    pub duck_reduction_db: f64,
}

pub const PRESETS: [Preset; 4] = [
    Preset {
        key: "natural",
        label: "Natural",
        hpf_hz: 70.0,
        band1_gain_db: 2.0,
        band2_gain_db: 1.5,
        transient_gain_db: 2.2,
        duck_reduction_db: -2.0,
    },
    Preset {
        key: "subtle",
        label: "Subtle",
        hpf_hz: 120.0,
        band1_gain_db: 3.0,
        band2_gain_db: 2.5,
        transient_gain_db: 2.5,
        duck_reduction_db: -5.0,
    },
    Preset {
        key: "balanced",
        label: "Balanced",
        hpf_hz: 140.0,
        band1_gain_db: 5.0,
        band2_gain_db: 4.5,
        transient_gain_db: 5.0,
        duck_reduction_db: -6.0,
    },
    Preset {
        key: "aggressive",
        label: "Aggressive",
        hpf_hz: 160.0,
        band1_gain_db: 7.5,
        band2_gain_db: 7.0,
        transient_gain_db: 7.5,
        duck_reduction_db: -9.0,
    },
];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Params {
    pub power: bool,
    pub preset: String,
    pub intensity: f64,
    pub volume: f64,
    pub hpf_hz: f64,
    pub band1_gain_db: f64,
    pub band2_gain_db: f64,
    pub transient_gain_db: f64,
    pub duck_reduction_db: f64,
    pub duck_enabled: bool,
    pub duck_threshold_db: f64,
    pub auto_pubg: bool,
    pub limiter_enabled: bool,
}

impl Default for Params {
    fn default() -> Self {
        let b = preset("natural").expect("balanced preset");
        Self {
            power: true,
            preset: "natural".to_string(),
            intensity: 1.0,
            volume: 1.0,
            hpf_hz: b.hpf_hz,
            band1_gain_db: b.band1_gain_db,
            band2_gain_db: b.band2_gain_db,
            transient_gain_db: b.transient_gain_db,
            duck_reduction_db: b.duck_reduction_db,
            duck_enabled: true,
            duck_threshold_db: -32.0,
            auto_pubg: true,
            limiter_enabled: true,
        }
    }
}

pub fn preset(name: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.key == name)
}

pub fn param_range(key: &str) -> Option<(f64, f64)> {
    match key {
        "intensity" => Some((0.0, 1.0)),
        "volume" => Some((0.0, 1.5)),
        "hpf_hz" => Some((60.0, 300.0)),
        "band1_gain_db" => Some((0.0, 9.0)),
        "band2_gain_db" => Some((0.0, 9.0)),
        "transient_gain_db" => Some((0.0, 9.0)),
        "duck_threshold_db" => Some((-50.0, -15.0)),
        "duck_reduction_db" => Some((-12.0, 0.0)),
        _ => None,
    }
}

impl Params {
    /// Apply a named preset (or "custom") to the preset-controlled fields.
    /// Returns Err for unknown preset names.
    pub fn apply_preset(&mut self, name: &str) -> Result<(), String> {
        if let Some(p) = preset(name) {
            self.hpf_hz = p.hpf_hz;
            self.band1_gain_db = p.band1_gain_db;
            self.band2_gain_db = p.band2_gain_db;
            self.transient_gain_db = p.transient_gain_db;
            self.duck_reduction_db = p.duck_reduction_db;
            self.preset = name.to_string();
            Ok(())
        } else if name == "custom" {
            self.preset = "custom".to_string();
            Ok(())
        } else {
            Err(format!("unknown preset: {name}"))
        }
    }

    #[allow(dead_code)]
    pub fn get_number(&self, key: &str) -> Option<f64> {
        match key {
            "intensity" => Some(self.intensity),
            "volume" => Some(self.volume),
            "hpf_hz" => Some(self.hpf_hz),
            "band1_gain_db" => Some(self.band1_gain_db),
            "band2_gain_db" => Some(self.band2_gain_db),
            "transient_gain_db" => Some(self.transient_gain_db),
            "duck_threshold_db" => Some(self.duck_threshold_db),
            "duck_reduction_db" => Some(self.duck_reduction_db),
            _ => None,
        }
    }

    pub fn set_number(&mut self, key: &str, value: f64) {
        match key {
            "intensity" => self.intensity = value,
            "volume" => self.volume = value,
            "hpf_hz" => self.hpf_hz = value,
            "band1_gain_db" => self.band1_gain_db = value,
            "band2_gain_db" => self.band2_gain_db = value,
            "transient_gain_db" => self.transient_gain_db = value,
            "duck_threshold_db" => self.duck_threshold_db = value,
            "duck_reduction_db" => self.duck_reduction_db = value,
            _ => {}
        }
    }

    /// Set a known parameter from a raw config JSON value. Returns true when applied.
    pub fn set_from_json(&mut self, key: &str, v: &Value) -> bool {
        for b in BOOL_PARAMS {
            if b == key {
                if let Some(bv) = v.as_bool() {
                    self.set_bool(key, bv);
                    return true;
                }
                return false;
            }
        }
        if param_range(key).is_some() {
            if let Some(n) = v.as_f64() {
                if n.is_finite() {
                    self.set_number(key, n);
                    return true;
                }
            }
        }
        false
    }

    pub fn set_bool(&mut self, key: &str, value: bool) {
        match key {
            "power" => self.power = value,
            "duck_enabled" => self.duck_enabled = value,
            "auto_pubg" => self.auto_pubg = value,
            "limiter_enabled" => self.limiter_enabled = value,
            _ => {}
        }
    }
}

fn python_truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|x| x != 0.0).unwrap_or(true),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

fn python_float(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn round4(v: f64) -> f64 {
    (v * 10_000.0).round() / 10_000.0
}

/// Validate and merge a JSON patch into the current params.
///
/// Mirrors the Python implementation:
/// - non-object patch -> Err
/// - unknown preset -> Err
/// - unknown keys are ignored and reported in warnings
/// - numbers are clamped to PARAM_RANGES and rounded to 4 decimals
/// - editing a preset-controlled key without an explicit "preset" switches to custom
pub fn apply_params_patch(
    current: &Params,
    patch: &Value,
) -> Result<(Params, Vec<String>), String> {
    let obj: &Map<String, Value> = match patch {
        Value::Object(m) => m,
        _ => return Err("expected a JSON object of parameters".to_string()),
    };
    let mut out = current.clone();
    let mut errors: Vec<String> = Vec::new();

    if let Some(pv) = obj.get("preset") {
        if !pv.is_null() {
            let preset_name = match pv {
                Value::String(s) => s.clone(),
                Value::Bool(b) => {
                    if *b {
                        "True".to_string()
                    } else {
                        "False".to_string()
                    }
                }
                Value::Number(n) => n.to_string(),
                other => other.to_string(),
            };
            out.apply_preset(&preset_name)?;
        }
    }

    for (k, v) in obj {
        if k == "preset" {
            continue;
        }
        if BOOL_PARAMS.contains(&k.as_str()) {
            let b = match v {
                Value::String(s) => matches!(
                    s.trim().to_ascii_lowercase().as_str(),
                    "1" | "true" | "on" | "yes"
                ),
                other => python_truthy(other),
            };
            out.set_bool(k, b);
        } else if let Some((lo, hi)) = param_range(k) {
            if v.is_boolean() {
                errors.push(format!("{k}: number expected"));
                continue;
            }
            let Some(f) = python_float(v) else {
                errors.push(format!("{k}: number expected"));
                continue;
            };
            if !f.is_finite() {
                errors.push(format!("{k}: finite number expected"));
                continue;
            }
            out.set_number(k, round4(f.clamp(lo, hi)));
        } else {
            errors.push(format!("unknown parameter: {k}"));
        }
    }

    if !obj.contains_key("preset") && obj.keys().any(|k| PRESET_KEYS.contains(&k.as_str())) {
        out.preset = "custom".to_string();
    }
    Ok((out, errors))
}

/// Presets object embedded in /api/state.
pub fn presets_json() -> Value {
    let mut map = Map::new();
    for p in PRESETS {
        map.insert(
            p.key.to_string(),
            serde_json::json!({
                "label": p.label,
                "hpf_hz": p.hpf_hz,
                "band1_gain_db": p.band1_gain_db,
                "band2_gain_db": p.band2_gain_db,
                "transient_gain_db": p.transient_gain_db,
                "duck_reduction_db": p.duck_reduction_db,
            }),
        );
    }
    Value::Object(map)
}

/// Parameter ranges object embedded in /api/state, in the original key order.
pub fn ranges_json() -> Value {
    let mut map = Map::new();
    for k in [
        "intensity",
        "volume",
        "hpf_hz",
        "band1_gain_db",
        "band2_gain_db",
        "transient_gain_db",
        "duck_threshold_db",
        "duck_reduction_db",
    ] {
        let (lo, hi) = param_range(k).unwrap();
        map.insert(k.to_string(), serde_json::json!([lo, hi]));
    }
    Value::Object(map)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn patch_keeps_preset_for_non_tone_params() {
        let cur = Params::default();
        let (p, w) = apply_params_patch(&cur, &json!({"intensity": 0.6})).unwrap();
        assert!(w.is_empty());
        assert_eq!(p.preset, "natural");
        assert!((p.intensity - 0.6).abs() < 1e-9);
    }

    #[test]
    fn patch_tone_switches_to_custom() {
        let cur = Params::default();
        let (p, _) = apply_params_patch(&cur, &json!({"band1_gain_db": 6.0})).unwrap();
        assert_eq!(p.preset, "custom");
        assert!((p.band1_gain_db - 6.0).abs() < 1e-9);
    }

    #[test]
    fn patch_explicit_preset_applies_values() {
        let cur = Params::default();
        let (p, _) = apply_params_patch(&cur, &json!({"preset": "aggressive"})).unwrap();
        assert_eq!(p.preset, "aggressive");
        assert!((p.band1_gain_db - 7.5).abs() < 1e-9);
        assert!((p.hpf_hz - 160.0).abs() < 1e-9);
        assert!((p.duck_reduction_db - -9.0).abs() < 1e-9);
    }

    #[test]
    fn unknown_preset_is_error() {
        let cur = Params::default();
        let err = apply_params_patch(&cur, &json!({"preset": "nope"})).unwrap_err();
        assert!(err.contains("unknown preset"));
    }

    #[test]
    fn unknown_keys_are_warnings_and_clamp_works() {
        let cur = Params::default();
        let (p, w) =
            apply_params_patch(&cur, &json!({"bogus": 1, "intensity": 9.0, "volume": "1.25"}))
                .unwrap();
        assert!(w.iter().any(|x| x.contains("unknown parameter")));
        assert!((p.intensity - 1.0).abs() < 1e-9);
        assert!((p.volume - 1.25).abs() < 1e-9);
    }

    #[test]
    fn preset_null_does_not_fail() {
        let cur = Params::default();
        let (p, w) = apply_params_patch(&cur, &json!({"preset": null})).unwrap();
        assert!(w.is_empty());
        assert_eq!(p.preset, "natural");
    }
}
