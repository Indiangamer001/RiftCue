//! JSON config persistence compatible with the Python app's config.json.
use crate::params::Params;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub theme:String,
    pub version: u32,
    pub source_device: Option<String>,
    pub output_device: Option<String>,
    pub params: Params,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            theme:String::new(),
            version: 1,
            source_device: None,
            output_device: None,
            params: Params::default(),
        }
    }
}

pub struct ConfigStore {
    path: PathBuf,
    data: Mutex<Config>,
}

impl ConfigStore {
    pub fn new(path: PathBuf) -> Self {
        let mut data = Config::default();
        if path.exists() {
            if let Err(e) = Self::load_into(&path, &mut data) {
                eprintln!(
                    "[config] ignoring unreadable config {}: {e}",
                    path.display()
                );
            }
        }
        Self {
            path,
            data: Mutex::new(data),
        }
    }

    fn load_into(path: &Path, data: &mut Config) -> Result<(), String> {
        let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
        let raw: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        let obj = raw.as_object().ok_or_else(|| "config root is not an object".to_string())?;
        let mut params = Params::default();
        if let Some(pobj) = obj.get("params").and_then(|v| v.as_object()) {
            for (k, v) in pobj {
                if k == "preset" {
                    if let Some(s) = v.as_str() {
                        params.preset = s.to_string();
                    }
                } else {
                    params.set_from_json(k, v);
                }
            }
        }
        let source = obj
            .get("source_device")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let output = obj
            .get("output_device")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        *data = Config {
            theme:obj.get("theme").and_then(Value::as_str).unwrap_or_default().to_owned(),
            version: 1,
            source_device: source,
            output_device: output,
            params,
        };
        Ok(())
    }

    pub fn get(&self) -> Config {
        self.lock().clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Config> {
        self.data.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn write_locked(&self, data: &Config) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| format!("create config dir: {e}"))?;
            }
        }
        let mut text = serde_json::to_string_pretty(data).map_err(|e| e.to_string())?;
        text.push('\n');
        let mut tmp_os = self.path.as_os_str().to_os_string();
        tmp_os.push(".tmp");
        let tmp = PathBuf::from(tmp_os);
        fs::write(&tmp, text.as_bytes()).map_err(|e| format!("write config: {e}"))?;
        fs::rename(&tmp, &self.path).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("replace config: {e}")
        })?;
        Ok(())
    }

    pub fn set_theme(&self, name:&str)->Result<(),String>{
        let mut guard=self.lock();
        let mut next=guard.clone();
        next.theme=name.to_owned();
        self.write_locked(&next)?;
        *guard=next;
        Ok(())
    }
    pub fn set_devices(&self, source: Option<String>, output: Option<String>) -> Result<(), String> {
        let mut guard = self.lock();
        guard.source_device = source;
        guard.output_device = output;
        self.write_locked(&guard)
    }

    pub fn set_params(&self, params: Params) -> Result<(), String> {
        let mut guard = self.lock();
        guard.params = params;
        self.write_locked(&guard)
    }
}
