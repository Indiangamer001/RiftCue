//! Application state shared by the HTTP API, audio engine and PUBG watcher.
use crate::audio_engine::{
    round_to, AudioEngine, Devices,
};
use crate::config::ConfigStore;
use crate::dsp::{FootstepProcessor, DEFAULT_FS};
use crate::params::{apply_params_patch, presets_json, ranges_json, Params, PRESET_KEYS};
use crate::watcher::PubgWatcher;
use crate::winutil;
use serde_json::{json, Value};
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub const APP_VERSION: &str = "3.4.0";

#[derive(Debug, Clone)]
pub enum AppError {
    /// Validation problem: HTTP 400 with the message (Python's ValueError).
    BadRequest(String),
    /// Audio engine problem: HTTP 500 with message + full state (EngineError).
    /// (Kept for API parity; the engine currently surfaces errors via state.)
    #[allow(dead_code)]
    Engine(String),
    /// Unexpected internal failure: HTTP 500 with just the message.
    Internal(String),
}

impl AppError {
    pub fn message(&self) -> &str {
        match self {
            AppError::BadRequest(s) | AppError::Engine(s) | AppError::Internal(s) => s,
        }
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

pub struct AppState {
    pub config: ConfigStore,
    pub params: Arc<RwLock<Params>>,
    pub pubg_running: Arc<AtomicI8>,
    watcher: Mutex<PubgWatcher>,
    pub devices: RwLock<Devices>,
    last_change: Mutex<Option<String>>,
    device_lock: Mutex<()>,
    pub engine: AudioEngine,
    cpu_bits: Arc<AtomicU64>,
    update_lock: Mutex<()>,
    monitor_stop: Arc<AtomicBool>,
    monitor: Mutex<Option<JoinHandle<()>>>,
}

impl AppState {
    /// Initialise config, devices, watcher, CPU monitor and audio engine.
    /// Mirrors the Python AppState constructor.
    pub fn new(
        config_path: PathBuf,
    ) -> Result<Arc<Self>, String> {
        let config = ConfigStore::new(config_path);
        let devices = crate::audio_engine::enumerate(Some(vec![]))?;
        let cfg = config.get();
        let mut params = cfg.params.clone();
        params.auto_pubg=true;
        let out=devices.pick(cfg.output_device.as_deref());
        let src=out.as_ref().map(|_|"pubg-direct".to_string());
        config
            .set_params(params.clone())
            .map_err(|e| format!("config save failed: {e}"))?;
        config
            .set_devices(src.clone(), out.clone())
            .map_err(|e| format!("config save failed: {e}"))?;

        let params_shared = Arc::new(RwLock::new(params.clone()));
        let watcher = PubgWatcher::start(Duration::from_secs(2));
        let pubg_running = watcher.state();
        let engine = AudioEngine::new(
            FootstepProcessor::new(DEFAULT_FS),
            params_shared.clone(),
            pubg_running.clone(),
        );
        engine.configure(&params);

        let cpu_bits = Arc::new(AtomicU64::new(0.0_f64.to_bits()));
        let monitor_stop = Arc::new(AtomicBool::new(false));
        let app = Arc::new(AppState {
            config,
            params: params_shared,
            pubg_running,
            watcher: Mutex::new(watcher),
            devices: RwLock::new(devices),
            last_change: Mutex::new(None),
            device_lock: Mutex::new(()),
            engine,
            cpu_bits,
            update_lock: Mutex::new(()),
            monitor_stop,
            monitor: Mutex::new(None),
        });

        let handle = spawn_cpu_monitor(app.cpu_bits.clone(), app.monitor_stop.clone(),Arc::downgrade(&app));
        *app.monitor.lock().unwrap_or_else(|e| e.into_inner()) = handle;

        if let (Some(_),Some(o))=(src,out){app.engine.start(o);}
        Ok(app)
    }

    fn cpu_percent(&self) -> f64 {
        f64::from_bits(self.cpu_bits.load(Ordering::Relaxed))
    }

    /// True when emphasis should be active: power on and, with auto_pubg on,
    /// PUBG not known to be absent.
    pub fn is_enhance_active(&self) -> bool {
        let p = self.params.read().unwrap_or_else(|e| e.into_inner());
        if !p.power {
            return false;
        }
        if p.auto_pubg && self.pubg_running.load(Ordering::Relaxed) == 0 {
            return false;
        }
        true
    }

    pub fn refresh_devices(&self) -> Result<Devices, AppError> {
        self.scan_outputs(false)
    }
    fn scan_outputs(&self,full:bool)->Result<Devices,AppError>{
        let _guard=self.device_lock.lock().unwrap_or_else(|e|e.into_inner());
        let old=self.devices.read().unwrap_or_else(|e|e.into_inner()).clone();
        let devices=crate::audio_engine::enumerate(if full{None}else{Some(old.apps.clone())}).map_err(AppError::Internal)?;
        if let Some(change)=crate::audio_engine::output_change(&old,&devices){
            *self.last_change.lock().unwrap_or_else(|e|e.into_inner())=Some(change.clone());
            crate::tray::notify_output(&change);
        }
        *self.devices.write().unwrap_or_else(|e| e.into_inner()) = devices.clone();
        let saved=self.config.get().output_device;
        let next=devices.pick(saved.as_deref());
        if saved!=next{
            self.engine.stop();
            self.config.set_devices(next.as_ref().map(|_|"pubg-direct".to_string()),next.clone()).map_err(AppError::Internal)?;
            if let Some(id)=next{self.engine.start(id)}
        }
        Ok(devices)
    }

    /// Merge a JSON parameter patch, save it and reconfigure the DSP.
    /// Returns warning strings for unknown/invalid entries (they are ignored).
    pub fn update_params(&self, patch: &Value) -> Result<Vec<String>, AppError> {
        let _guard = self.update_lock.lock().unwrap_or_else(|e| e.into_inner());
        let current = self.config.get().params;
        let (mut newp, warnings) =
            apply_params_patch(&current, patch).map_err(AppError::BadRequest)?;
        newp.auto_pubg=true;
        self.config
            .set_params(newp.clone())
            .map_err(|e| AppError::Internal(format!("config save failed: {e}")))?;
        *self.params.write().unwrap_or_else(|e| e.into_inner()) = newp.clone();
        if !newp.power {self.engine.revoke();}
          self.engine.configure(&newp);
        Ok(warnings)
    }

    /// Persist device choices and restart the audio engine on them.
    pub fn set_devices(
        &self,
        source: Option<&Value>,
        output: Option<&Value>,
    ) -> Result<(), AppError> {
        let cfg = self.config.get();
        let pick = |value: Option<&Value>, saved: &Option<String>, bad: &str| -> Result<String, AppError> {
            match value {
                None | Some(Value::Null) => saved
                    .clone()
                    .ok_or_else(|| AppError::BadRequest(bad.to_string())),
                Some(Value::String(s)) => Ok(s.clone()),
                Some(_) => Err(AppError::BadRequest(bad.to_string())),
            }
        };
        if source.is_some(){return Err(AppError::BadRequest("This version only supports direct PUBG playback.".into()))}
        let src=String::from("pubg-direct");
        let out = pick(output, &cfg.output_device, "unknown output device")?;
        let _guard=self.device_lock.lock().unwrap_or_else(|e|e.into_inner());
        let devs=self.devices.read().unwrap().clone();
        if !devs.outputs.iter().any(|o| o.id == out) {
            return Err(AppError::BadRequest("unknown output device".to_string()));
        }
        drop(devs);
        self.config
            .set_devices(Some(src.clone()), Some(out.clone()))
            .map_err(|e| AppError::Internal(format!("config save failed: {e}")))?;
        self.engine.start(out);
        Ok(())
    }

    /// Complete state snapshot for /api/state and mutation responses.
    pub fn state_dict(&self) -> Value {
        let cfg = self.config.get();
        let p = cfg.params;
        let devs = self
            .devices
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let src_ok = cfg
            .source_device
            .as_ref()
            .map(|n| n=="pubg-direct")
            .unwrap_or(false);
        let out_ok = cfg
            .output_device
            .as_ref()
            .map(|n| devs.outputs.iter().any(|o| &o.id == n))
            .unwrap_or(false);
        let running = self.engine.running();
        let active = self.is_enhance_active();
        let error = match self.engine.error() {
            Some(e) => Value::String(e),
            None => Value::Null,
        };
        let pubg_running = match self.pubg_running.load(Ordering::Relaxed) {
            1 => Value::Bool(true),
            0 => Value::Bool(false),
            _ => Value::Null,
        };
        json!({
            "app_version": APP_VERSION,
            "running": running,
            "error": error,
            "power": p.power,
            "auto_pubg": p.auto_pubg,
            "pubg_running": pubg_running,
            "enhance_active": running && active,
            "device_ready": src_ok && out_ok,
            "source_device": cfg.source_device,
            "output_device": cfg.output_device,
            "params": p,
            "presets": presets_json(),
            "preset_keys": PRESET_KEYS,
            "ranges": ranges_json(),
            "output_change":self.last_change.lock().unwrap_or_else(|e|e.into_inner()).clone(),
            "devices": devs,
            "engine": self.engine.info_json(),
            "metrics": self.engine.snapshot_metrics().to_db_json(),
            "cpu_percent": round_to(self.cpu_percent(), 2),
        })
    }

    /// Stop monitor, watcher and audio engine cleanly.
    pub fn shutdown(&self) {
        self.monitor_stop.store(true, Ordering::SeqCst);
        if let Some(h) = self
            .monitor
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            let _ = h.join();
        }
        if let Ok(mut w) = self.watcher.lock() {
            w.stop();
        }
        self.engine.stop();
    }
}

fn spawn_cpu_monitor(cpu_bits: Arc<AtomicU64>, stop: Arc<AtomicBool>,app:std::sync::Weak<AppState>) -> Option<JoinHandle<()>> {
    thread::Builder::new()
        .name("cpu-monitor".to_string())
        .spawn(move || {
            let mut checked=Instant::now();
            let mut last_t = winutil::process_cpu_time().unwrap_or(0);
            let mut last_w = Instant::now();
            while !stop.load(Ordering::Relaxed) {
                let deadline = Instant::now() + Duration::from_secs(1);
                while !stop.load(Ordering::Relaxed) {
                    let now = Instant::now();
                    if now >= deadline {
                        break;
                    }
                    thread::sleep((deadline - now).min(Duration::from_millis(100)));
                }
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                if checked.elapsed()>=Duration::from_secs(4) {
                    if let Some(state)=app.upgrade(){
                        let changed={let d=state.devices.read().unwrap();crate::audio_engine::defaults_changed(&d)||d.outputs.is_empty()||state.engine.error().is_some()||state.config.get().output_device.is_none()};
                        if changed {let _=state.scan_outputs(false);}
                    }
                    checked=Instant::now();
                }
                let t = winutil::process_cpu_time().unwrap_or(last_t);
                let now = Instant::now();
                let wall = now.duration_since(last_w).as_secs_f64().max(1e-6);
                let cpu = ((t.saturating_sub(last_t) as f64 / 1e7) / wall * 100.0).clamp(0.0, 999.0);
                cpu_bits.store(cpu.to_bits(), Ordering::Relaxed);
                last_t = t;
                last_w = now;
            }
        })
        .ok()
}
