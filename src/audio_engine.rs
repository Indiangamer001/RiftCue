//! Windows application loopback for PUBG and physical stereo rendering.
use crate::dsp::{lin_to_db, Enhancer, FootstepProcessor, RawMetrics};
use crate::params::Params;
use serde::Serialize;
use serde_json::{json, Value};

use std::sync::atomic::{AtomicBool, AtomicI8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use wasapi::{
    initialize_mta, AudioClient, DeviceCollection,
    Direction, SampleType, ShareMode, WaveFormat,
};

pub const WASAPI_BUFFER_HNS: i64 = 100 * 10_000;
#[inline]
pub fn round_to(v: f64, decimals: i32) -> f64 {
    let m = 10f64.powi(decimals);
    (v * m).round() / m
}

// ---------------------------------------------------------------------------
// Device enumeration (WASAPI render endpoints; loopback source names gain
// the " [Loopback]" suffix, matching the Python implementation).
// ---------------------------------------------------------------------------
#[derive(Clone, Debug, Serialize)]
pub struct Endpoint {
    pub id:String, pub name:String, pub rate:u32, pub channels:u32,
    pub kind:String, pub default:bool,
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct Devices {
    pub outputs:Vec<Endpoint>,
    pub suggested:Option<String>,
    pub windows_default:Option<OutputDefault>,
    pub media_default:Option<OutputDefault>,
    pub excluded:Vec<String>, pub apps:Vec<String>,
}
#[derive(Clone,Debug,Serialize,PartialEq)]
pub struct OutputDefault {pub id:String,pub name:String}

fn default_for(role:wasapi::Role)->Option<OutputDefault>{
    let d=wasapi::get_default_device_for_role(&Direction::Render,&role).ok()?;
    Some(OutputDefault{id:d.get_id().ok()?,name:d.get_friendlyname().ok()?})
}

impl Devices {
    pub fn pick(&self,saved:Option<&str>)->Option<String>{
        if let Some(o)=self.outputs.iter().find(|o|Some(o.id.as_str())==saved){return Some(o.id.clone())}
        self.recommend().filter(|id|self.outputs.iter().any(|o|o.kind=="phones" && &o.id==id))
    }
    fn recommend(&self)->Option<String>{
        let phones:Vec<_>=self.outputs.iter().filter(|o|o.kind=="phones").collect();
        // Never infer the listening device from a vendor, model or app.
        for role in [&self.windows_default,&self.media_default].into_iter().flatten(){
            if phones.iter().any(|o|o.id==role.id){return Some(role.id.clone())}
        }
        if phones.len()==1 {return Some(phones[0].id.clone())}
        if phones.is_empty() && self.outputs.len()==1 {return Some(self.outputs[0].id.clone())}
        None
    }
    pub fn setup_report(&self)->Vec<String>{
        let mut lines=vec![];
        for (role,endpoint) in [("Windows",&self.windows_default),("Multimedia",&self.media_default)]{
            if role=="Multimedia" && endpoint.as_ref().map(|v|&v.id)==self.windows_default.as_ref().map(|v|&v.id){continue}
            match endpoint {
                None=>lines.push(format!("{role} default unavailable. Connect a stereo device and check Sound settings.")),
                Some(d)=>{
                    lines.push(format!("{role} default: {}",d.name));
                    let label=d.name.to_ascii_lowercase();
                    if label.contains("sonar") && (label.contains("gaming") || label.contains(" - game")){
                        lines.push("Sonar Gaming routes default audio through SteelSeries. If it returns, check automatic device switching in SteelSeries GG.".into());
                    }
                    match self.outputs.iter().find(|o|o.id==d.id).map(|o|o.kind.as_str()){
                        Some("phones")=>lines.push("Physical headphones detected. Use the same device for PUBG.".into()),
                        Some("jack")=>lines.push("Confirm your headphones are connected to this speaker jack.".into()),
                        _=>lines.push("This output cannot be selected in RiftCue. In Settings > System > Sound, choose physical headphones or set a direct PUBG override in Volume mixer.".into())
                    }
                }
            }
        }
        if let Some(o)=self.outputs.iter().find(|o|Some(&o.id)==self.suggested.as_ref()){
            lines.push(format!("Detected hardware: {}. Left/right testing is available in the app.",o.name));
        } else if !self.outputs.is_empty(){
            lines.push("Several hardware outputs found. Choose and test your headphones in RiftCue.".into());
        }
        lines
    }
}
thread_local! {static AUDIO_COM:bool=initialize_mta().is_ok();}
pub fn defaults_changed(d:&Devices)->bool{
    AUDIO_COM.with(|_|{});
    default_for(wasapi::Role::Console)!=d.windows_default || default_for(wasapi::Role::Multimedia)!=d.media_default
}
pub fn list_devices()->Result<Devices,String>{enumerate(None)}
pub fn enumerate(previous_apps:Option<Vec<String>>)->Result<Devices,String>{
    AUDIO_COM.with(|_|{});
    let mut result=Devices::default();
    result.windows_default=default_for(wasapi::Role::Console);
    result.media_default=default_for(wasapi::Role::Multimedia);
    let default=result.windows_default.as_ref().map(|d|d.id.clone());
    let coll=DeviceCollection::new(&Direction::Render).map_err(|e|e.to_string())?;
    let mut inventory=String::new();
    for dev in (&coll).into_iter().flatten(){
        let (Ok(id),Ok(name))=(dev.get_id(),dev.get_friendlyname()) else {continue};
        let extra=dev.get_interface_friendlyname().unwrap_or_default();
        let full=format!("{name} {extra}");
        inventory.push_str(&full);inventory.push('\n');
        let (bus,form)=crate::scan::hardware(&id);
        let kind=crate::scan::classify(&full,&bus,&form);
        let Ok(mix)=dev.get_iaudioclient().and_then(|a|a.get_mixformat()) else {result.excluded.push(name);continue};
        let e=Endpoint{default:default.as_ref()==Some(&id),id,name,kind:kind.into(),rate:mix.get_samplespersec(),channels:mix.get_nchannels() as u32};
        match kind{
            "phones"|"jack" if e.channels>=2 && e.rate>=44100=>result.outputs.push(e),

            _=>result.excluded.push(e.name)
        }
    }
    result.outputs.sort_by_key(|e|(e.kind!="phones",!e.default));
    result.suggested=result.recommend();
    result.apps=previous_apps.unwrap_or_else(||crate::scan::scan(&inventory.to_lowercase()));
    Ok(result)
}
// ---------------------------------------------------------------------------
// Engine metrics / info
// ---------------------------------------------------------------------------
#[derive(Clone, Debug)]
pub struct EngineMetrics {
    pub active: bool,
    pub in_rms: f64,
    pub in_peak: f64,
    pub out_rms: f64,
    pub out_peak: f64,
    pub low_db: f64,
    pub duck: f64,
    pub eff: f64,
    pub boost_db: f64,
    pub cue: f64,
    last_signal: Option<Instant>,
    last_change: Option<Instant>,
    maximum_db: f64,
    lift_db: f64,
}

impl Default for EngineMetrics {
    fn default() -> Self {
        Self {
            active: false,
            in_rms: 0.0,
            in_peak: 0.0,
            out_rms: 0.0,
            out_peak: 0.0,
            low_db: -100.0,
            duck: 0.0,
            eff: 0.0,
            boost_db: 0.0,
            cue: 0.,
            last_signal: None,
            last_change: None,
            maximum_db: 0.,
            lift_db: 0.,
        }
    }
}

impl EngineMetrics {
    /// JSON shape returned by the Python `metrics_to_db()` helper.
    pub fn to_db_json(&self) -> Value {
        let db = |v: f64| -> f64 { round_to(lin_to_db(v).clamp(-90.0, 6.0), 1) };
        json!({
            "active": self.active,
            "signal_recent": self.last_signal.is_some_and(|t|t.elapsed().as_secs_f64()<2.),
            "last_change_s": self.last_change.map(|t|t.elapsed().as_secs()),
            "maximum_db": round_to(self.maximum_db,1),
            "lift_db": round_to(self.lift_db,1),
            "in_rms": self.in_rms,
            "in_peak": self.in_peak,
            "out_rms": self.out_rms,
            "out_peak": self.out_peak,
            "low_db": round_to(self.low_db, 1),
            "duck": round_to(self.duck, 3),
            "eff": round_to(self.eff, 3),
            "cue": round_to(self.cue, 2),
            "boost_db": round_to(self.boost_db, 1),
            "in_rms_db": db(self.in_rms),
            "in_peak_db": db(self.in_peak),
            "out_rms_db": db(self.out_rms),
            "out_peak_db": db(self.out_peak),
        })
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct EngineInfo {
    pub source: String,
    pub output: String,
    pub cap_rate: u32,
    pub cap_channels: u32,
    pub out_rate: u32,
    pub out_channels: u32,
    pub block_ms: f64,
    pub buffer_ms: f64,
    pub resample: String,
}

// ---------------------------------------------------------------------------
// Engine
// ---------------------------------------------------------------------------
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Route {
    source:String, pub name:String, output:String, pid:u32
}
#[derive(Default)]
struct Approval { pending:Option<Route>, approved:Option<Route> }
impl Approval {
    fn permits(&mut self, r:&Route)->bool {
        if self.approved.as_ref()==Some(r){return true}
        self.approved=None;self.pending=Some(r.clone());false
    }
    fn confirm(&mut self,r:&Route)->bool{
        if self.pending.as_ref()!=Some(r){return false}
        self.approved=self.pending.take();true
    }
}
#[test]
fn approval_is_bound_to_source_output_and_process(){
 let r=Route{source:"a".into(),name:"HDMI".into(),output:"b".into(),pid:42};
 for other in [Route{source:"x".into(),..r.clone()},Route{output:"x".into(),..r.clone()},Route{pid:43,..r.clone()}]{
    let mut a=Approval::default();assert!(!a.permits(&r));assert!(a.confirm(&r));assert!(a.permits(&r));
    assert!(!a.permits(&other));assert!(!a.confirm(&r));
 }
}
struct EngineCore {
    approval:Mutex<Approval>,
    processor: Mutex<FootstepProcessor>,
    params: Arc<RwLock<Params>>,
    pubg_state: Arc<AtomicI8>,
    stop_flag: Mutex<Arc<AtomicBool>>,
    running: AtomicBool,
    error: Mutex<Option<String>>,
    info: Mutex<Option<EngineInfo>>,
    dropped: AtomicU64,
    xruns: AtomicU64,
    metrics: Mutex<EngineMetrics>,
}

impl EngineCore {
    fn stop_flag(&self) -> Arc<AtomicBool> {
        self.stop_flag
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn set_error(&self, msg: String) {
        *self.error.lock().unwrap_or_else(|e| e.into_inner()) = Some(msg);
    }

    /// True when emphasis should be active (power on and, with auto_pubg on,
    /// PUBG not known to be absent).
    fn is_active(&self) -> bool {
        let p = self.params.read().unwrap_or_else(|e| e.into_inner());
        if !p.power {
            return false;
        }
        if p.auto_pubg && self.pubg_state.load(Ordering::Relaxed) == 0 {
            return false;
        }
        true
    }

    /// Smoothed meter publication, identical to the Python `_publish`.
    fn publish(&self, raw: &RawMetrics, active: bool, verified: bool) {
        let mut m = self.metrics.lock().unwrap_or_else(|e| e.into_inner());
        let in_peak = raw.in_peak.max(m.in_peak * 0.80);
        let out_peak = raw.out_peak.max(m.out_peak * 0.80);
        let in_rms = m.in_rms * 0.65 + raw.in_rms * 0.35;
        let out_rms = m.out_rms * 0.65 + raw.out_rms * 0.35;
        if raw.in_peak>0.0001 { m.last_signal=Some(Instant::now()); }
        if verified && raw.boost_db>=0.1 {
            m.last_change=Some(Instant::now());
            m.maximum_db=m.maximum_db.max(raw.boost_db);
        }
        m.active = active;
        m.in_peak = in_peak;
        m.out_peak = out_peak;
        m.in_rms = in_rms;
        m.out_rms = out_rms;
        m.low_db = raw.low_db;
        m.duck = raw.duck;
        m.eff = raw.eff;
        m.boost_db = raw.boost_db;
        m.cue = raw.cue.max(m.cue * 0.965);
    }

    /// Let the meters fall toward zero while the capture endpoint is idle.
    fn decay_metrics(&self) {
        let mut m = self.metrics.lock().unwrap_or_else(|e| e.into_inner());
        m.cue = 0.;
        m.boost_db = 0.;
        if m.in_rms.max(m.out_rms).max(m.in_peak).max(m.out_peak) < 1e-6 {
            return;
        }
        m.in_rms *= 0.5;
        m.out_rms *= 0.5;
        m.in_peak *= 0.5;
        m.out_peak *= 0.5;
        m.eff = 0.0;
        m.boost_db = 0.0;
    }
}

pub struct AudioEngine {
    core: Arc<EngineCore>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl AudioEngine {
    pub fn pending(&self)->Option<Route>{self.core.approval.lock().unwrap().pending.clone()}
    pub fn approve(&self,r:&Route)->bool{self.core.approval.lock().unwrap().confirm(r)}
    pub fn revoke(&self){*self.core.approval.lock().unwrap()=Approval::default();}

    pub fn new(
        processor: FootstepProcessor,
        params: Arc<RwLock<Params>>,
        pubg_state: Arc<AtomicI8>,
    ) -> Self {
        Self {
            core: Arc::new(EngineCore {
                approval:Mutex::new(Approval::default()),
                processor: Mutex::new(processor),
                params,
                pubg_state,
                stop_flag: Mutex::new(Arc::new(AtomicBool::new(false))),
                running: AtomicBool::new(false),
                error: Mutex::new(None),
                info: Mutex::new(None),
                dropped: AtomicU64::new(0),
                xruns: AtomicU64::new(0),
                metrics: Mutex::new(EngineMetrics::default()),
            }),
            thread: Mutex::new(None),
        }
    }

    /// Apply parameters to the running processor (glides gains, rebuilds HPF
    /// coefficients when the cutoff changed).
    pub fn configure(&self, params: &Params) {
        let mut proc = self
            .core
            .processor
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        proc.configure(params);
    }

    pub fn running(&self) -> bool {
        self.core.running.load(Ordering::SeqCst)
    }

    pub fn error(&self) -> Option<String> {
        self.core
            .error
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn info_json(&self) -> Value {
        let info = self
            .core
            .info
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let mut v = match info {
            Some(i) => serde_json::to_value(&i).unwrap_or_else(|_| json!({})),
            None => json!({}),
        };
        if let Value::Object(map) = &mut v {
            map.insert(
                "dropped".to_string(),
                json!(self.core.dropped.load(Ordering::Relaxed)),
            );
            map.insert(
                "xruns".to_string(),
                json!(self.core.xruns.load(Ordering::Relaxed)),
            );
        }
        v
    }

    pub fn snapshot_metrics(&self) -> EngineMetrics {
        self.core
            .metrics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Start (or restart) the engine thread for the given device names.
    /// Errors are reported asynchronously through `error()`.
    pub fn start(&self, output: String) {
        self.stop();
        self.core
            .error
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        self.core.dropped.store(0, Ordering::SeqCst);
        self.core.xruns.store(0, Ordering::SeqCst);
        let stop = Arc::new(AtomicBool::new(false));
        *self.core.stop_flag.lock().unwrap_or_else(|e| e.into_inner()) = stop.clone();
        {
            let mut p = self
                .core
                .processor
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            p.reset();
        }
        let core = self.core.clone();
        let handle = thread::Builder::new()
            .name("riftcue-engine".to_string())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let _=initialize_mta();
                    while !stop.load(Ordering::Relaxed){
                        let enabled=core.params.read().unwrap().power;
                        let pids=if enabled && core.pubg_state.load(Ordering::Relaxed)!=0 {crate::winutil::game_pids()}else{vec![]};
                        if !pids.is_empty(){
                            match run_engine(&core,&stop,&output,&pids){
                                Ok(())=>{},
                                Err(e)=>core.set_error(e)
                            }
                            core.running.store(false,Ordering::SeqCst);
                            *core.info.lock().unwrap()=None;
                            *core.metrics.lock().unwrap()=EngineMetrics::default();
                        }
                        else{*core.error.lock().unwrap()=None;*core.approval.lock().unwrap()=Approval::default();}
                        for _ in 0..10{if stop.load(Ordering::Relaxed){break} thread::sleep(Duration::from_millis(100));}
                    }
                    Ok::<(),String>(())
                }));
                match result {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => core.set_error(e),
                    Err(_) => core.set_error("engine thread panicked".to_string()),
                }
                core.running.store(false, Ordering::SeqCst);
                core.metrics
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .active = false;
            });
        match handle {
            Ok(h) => {
                *self.thread.lock().unwrap_or_else(|e| e.into_inner()) = Some(h);
            }
            Err(e) => self
                .core
                .set_error(format!("failed to start engine thread: {e}")),
        }
    }

    /// Stop the engine thread and wait up to 2 s for it to exit.
    pub fn stop(&self) {
        self.revoke();
        let stop = self.core.stop_flag();
        stop.store(true, Ordering::SeqCst);
        let handle = self
            .thread
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(h) = handle {
            let deadline = Instant::now() + Duration::from_secs(2);
            while !h.is_finished() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(2));
            }
            if h.is_finished() {
                let _ = h.join();
            } else {
                self.core
                    .set_error("engine thread did not stop in time".to_string());
            }
        }
        self.core.running.store(false, Ordering::SeqCst);
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.stop();
    }
}

// ---------------------------------------------------------------------------
// Engine thread
// ---------------------------------------------------------------------------
// This short, user-triggered check works even before a game route exists.
pub fn test_headphones(id:&str)->Result<(),String>{
    let devices=enumerate(Some(vec![]))?;
    if !devices.outputs.iter().any(|e|e.id==id){return Err("Choose a connected physical headset first.".into())}
    let coll=DeviceCollection::new(&Direction::Render).map_err(|e|e.to_string())?;
    let dev=(&coll).into_iter().flatten().find(|d|d.get_id().ok().as_deref()==Some(id)).ok_or("Headphones disconnected")?;
    let mut client=dev.get_iaudioclient().map_err(|e|e.to_string())?;
    let rate=client.get_mixformat().map_err(|e|e.to_string())?.get_samplespersec() as usize;
    let fmt=WaveFormat::new(32,32,&SampleType::Float,rate,2,None);
    client.initialize_client(&fmt,WASAPI_BUFFER_HNS,&Direction::Render,&ShareMode::Shared,true).map_err(|e|e.to_string())?;
    let _event=client.set_get_eventhandle().map_err(|e|e.to_string())?;
    let render=client.get_audiorenderclient().map_err(|e|e.to_string())?;
    client.start_stream().map_err(|e|e.to_string())?;
    let deadline=Instant::now()+Duration::from_secs(2);
    let mut frame=0;
    while frame<rate {
        if Instant::now()>deadline{return Err("Output did not respond".into())}
        let count=(client.get_available_space_in_frames().map_err(|e|e.to_string())? as usize).min(rate-frame);
        if count==0{thread::sleep(Duration::from_millis(3));continue}
        let mut samples=Vec::with_capacity(count*8);
        for i in frame..frame+count{
            let t=i as f32/rate as f32;
            let phase=(t%0.5)/0.35;
            let v=if phase<1. {0.018*(std::f32::consts::PI*phase).sin().powi(2)*(std::f32::consts::TAU*520.*t).sin()}else{0.};
            for sample in if t<0.5{[v,0.]}else{[0.,v]}{samples.extend_from_slice(&sample.to_le_bytes());}
        }
        render.write_to_device(count,&samples,None).map_err(|e|e.to_string())?;
        frame+=count;
    }
    thread::sleep(Duration::from_millis(110));
    client.stop_stream().map_err(|e|e.to_string())
}


use windows::{core::{Interface,PCWSTR},Win32::{Media::Audio::*,System::Com::*}};

struct GameSession {
    control:IAudioSessionControl2,
    volume:IChannelAudioVolume,
    initial:Vec<f32>,
    last:Vec<f32>,
    factor:f32,
}
impl GameSession {
    fn open(id:&str,pids:&[u32])->Result<(u32,Self),String>{
        let err=|e:windows::core::Error|format!("Windows session access failed ({e}). Direct game sound is unchanged.");
        unsafe {
            let en:IMMDeviceEnumerator=CoCreateInstance(&MMDeviceEnumerator,None,CLSCTX_ALL).map_err(err)?;
            let dev=en.GetDevice(PCWSTR(crate::winutil::to_wide(id).as_ptr())).map_err(err)?;
            let m:IAudioSessionManager2=dev.Activate(CLSCTX_ALL,None).map_err(err)?;
            let ss=m.GetSessionEnumerator().map_err(err)?;
            for i in 0..ss.GetCount().map_err(err)? {
                let Ok(s)=ss.GetSession(i) else {continue};
                let Ok(control)=s.cast::<IAudioSessionControl2>() else {continue};
                let Ok(pid)=control.GetProcessId() else {continue};
                if !matches_game(pids,pid,control.GetState().ok()==Some(AudioSessionStateActive)){continue}
                let volume:IChannelAudioVolume=s.cast().map_err(err)?;
                let n=volume.GetChannelCount().map_err(err)?;
                if !(1..=32).contains(&n){return Err("Unsupported PUBG channel layout".into())}
                let mut initial=vec![0.;n as usize];
                volume.GetAllVolumes(&mut initial).map_err(err)?;
                if initial.iter().all(|v| *v<=0.) {return Err("PUBG channels are silent. Check Volume mixer.".into())}
                return Ok((pid,Self{control,volume,last:initial.clone(),initial,factor:1.}));
            }
        }
        let mut status=String::new();
        if let Ok(coll)=DeviceCollection::new(&Direction::Render){
            for d in (&coll).into_iter().flatten(){
                let Ok(key)=d.get_id() else {continue};
                let active=||->windows::core::Result<Option<bool>>{unsafe{
                    let en:IMMDeviceEnumerator=CoCreateInstance(&MMDeviceEnumerator,None,CLSCTX_ALL)?;
                    let dev=en.GetDevice(PCWSTR(crate::winutil::to_wide(&key).as_ptr()))?;
                    let manager:IAudioSessionManager2=dev.Activate(CLSCTX_ALL,None)?;
                    let all=manager.GetSessionEnumerator()?;
                    let mut found=None;
                    for i in 0..all.GetCount()?{
                        let ctl:IAudioSessionControl2=all.GetSession(i)?.cast()?;
                        if ctl.GetProcessId().ok().is_some_and(|id|pids.contains(&id)){
                            if ctl.GetState()?==AudioSessionStateActive{return Ok(Some(true))}
                            found=Some(false);
                        }
                    }
                    Ok(found)
                }};
                if let Ok(Some(on))=active(){
                    if on{status=format!("PUBG is still playing on {}. Restart the game if you already changed its output.",d.get_friendlyname().unwrap_or_default());break}
                    if key==id{status="PUBG has an inactive session here. Resume game audio to activate it.".into()}
                }
            }
        }
        if status.is_empty(){status="No PUBG playback session found. Resume audio or restart PUBG if Windows has not applied its output.".into()}
        Err(format!("{} {} Checking {} game process(es).",status,crate::winutil::mixer_hint(pids[0]),pids.len()))
    }
    fn set(&mut self,f:f32)->Result<(),String>{
        let f=f.clamp(0.35,1.);
        if (f-self.factor).abs()<0.002 && f!=1. {return Ok(())}
        if f==self.factor{return Ok(())}
        let mut storage=[0f32;32];
        let now=&mut storage[..self.last.len()];
        unsafe{self.volume.GetAllVolumes(now).map_err(|e|e.to_string())?;}
        if now.iter().zip(&self.last).any(|(a,b)|(a-b).abs()>0.0001){
            self.initial.copy_from_slice(now);self.last.copy_from_slice(now);self.factor=1.;
            return Ok(())
        }
        for (x,base) in now.iter_mut().zip(&self.initial){*x=base*f;}
        unsafe{self.volume.SetAllVolumes(now,std::ptr::null()).map_err(|e|e.to_string())?;}
        self.last.copy_from_slice(now);
        self.factor=f;
        // Windows may accept the call while another mixer resets the channels.
        // Only publish gain after the session reports the requested levels.
        unsafe{self.volume.GetAllVolumes(now).map_err(|e|e.to_string())?;}
        if now.iter().zip(&self.last).any(|(a,b)|(a-b).abs()>0.0001) {
            self.factor=1.;
            return Err("PUBG levels changed during verification. Check other audio tools.".into());
        }
        Ok(())
    }
}
impl Drop for GameSession{fn drop(&mut self){let _=self.set(1.);}}

fn reduction(p:&Params,rms:f64,peak:f64,low:f64,transient:f64)->f64{
    if !p.power || p.intensity<=0. {return 0.}
    // Use a softer knee for moderate game levels. Preserve Natural's lighter touch.
    let sensitivity=((p.band1_gain_db-2.)/3.).clamp(0.,1.);
    let loud=((lin_to_db(rms)+31.+4.*sensitivity)/16.).clamp(0.,1.);
    let sharp=((lin_to_db(peak)+21.+7.*sensitivity)/16.).clamp(0.,1.);
    let rumble=if p.duck_enabled {low*(-p.duck_reduction_db)}else{0.};
    let preserve=(1.-(transient/10.).clamp(0.,0.5))*(1.-sharp);
    (p.intensity*((loud*p.band1_gain_db*1.2).max(sharp*p.band2_gain_db*1.35).max(rumble))*(1.-0.35*preserve)).clamp(0.,9.)
}
// Measure timing in frames, independent of WASAPI packet size.
#[derive(Default)]
struct Dynamics { db:f64, hold:f64, cue:f64, floor:f64, history:f64 }
impl Dynamics {
    fn advance(&mut self,p:&Params,m:&RawMetrics,dt:f64)->f64 {
        if !p.power || p.intensity<=0. { *self=Self::default(); return 0.; }
        // Track typical non-silent levels. Silence must not gradually turn
        // ordinary quiet movement into a loud event. Follow rising peaks slowly.
        let level=lin_to_db(m.in_peak);
        let contrast=if self.history>=0.25 {level-self.floor} else {0.};
        let impact=level >= -17. || (contrast>=10. && level> -33.);
        if level > -65. {
            if self.history==0. { self.floor=level.clamp(-48.,-20.); }
            let tau=if level>self.floor {1.5} else {0.35};
            self.floor+=(level.clamp(-48.,-20.)-self.floor)*(1.-(-dt/tau).exp());
            self.history+=dt;
        }
        self.cue=if impact {0.} else {m.cue.max(self.cue*(-dt/0.055).exp())};
        let relative=((contrast-8.)/12.).clamp(0.,1.)*((level+33.)/8.).clamp(0.,1.);
        let target=reduction(p,m.in_rms,m.in_peak,m.duck,m.boost_db)
            .max((relative*p.intensity*p.band2_gain_db*1.4).clamp(0.,9.));
        if impact { self.hold=0.025; } else { self.hold=(self.hold-dt).max(0.); }
        // Avoid chasing the gaps between successive impacts. Let quieter
        // onsets recover faster, without overriding sustained vehicle control.
        let tau=if target>self.db {
            if impact {0.012} else {0.032}
        } else if self.hold>0. && self.cue<0.4 {0.45}
          else if p.duck_enabled && m.duck>0.3 {0.24}
          else {0.125-0.070*self.cue.clamp(0.,1.)};
        self.db+=(target-self.db)*(1.-(-dt/tau).exp());
        self.db
    }
}
fn matches_game(pids:&[u32],id:u32,active:bool)->bool{active && id!=0 && pids.contains(&id)}
#[test]
fn match_active_game_instead_of_first_process(){
    assert!(matches_game(&[17,32],32,true));
    assert!(!matches_game(&[17,32],17,false));
    assert!(!matches_game(&[17,32],24,true));
}
/// Active PUBG playback sessions as (endpoint id, endpoint name, process id).
fn game_sessions(pids:&[u32])->Vec<(String,String,u32)>{
    let mut found=vec![];
    let Ok(coll)=DeviceCollection::new(&Direction::Render) else {return found};
    for d in (&coll).into_iter().flatten(){
        let Ok(key)=d.get_id() else {continue};
        let pid=||->windows::core::Result<Option<u32>>{unsafe{
            let en:IMMDeviceEnumerator=CoCreateInstance(&MMDeviceEnumerator,None,CLSCTX_ALL)?;
            let dev=en.GetDevice(PCWSTR(crate::winutil::to_wide(&key).as_ptr()))?;
            let manager:IAudioSessionManager2=dev.Activate(CLSCTX_ALL,None)?;
            let all=manager.GetSessionEnumerator()?;
            for i in 0..all.GetCount()?{
                let ctl:IAudioSessionControl2=all.GetSession(i)?.cast()?;
                let id=ctl.GetProcessId().unwrap_or(0);
                if matches_game(pids,id,ctl.GetState()?==AudioSessionStateActive){return Ok(Some(id))}
            }
            Ok(None)
        }};
        if let Ok(Some(id))=pid(){found.push((key,d.get_friendlyname().unwrap_or_default(),id))}
    }
    found
}

/// PUBG plays on a second output: capture it, process it, play it on the headphones.
/// The game's own levels are never changed, so there is one audible copy.
fn run_enhanced(core:&Arc<EngineCore>,stop:&Arc<AtomicBool>,output:&str,pid:u32,route:Route)->Result<(),String>{
    let source=route.name.clone();
    let text=|e:Box<dyn std::error::Error>|e.to_string();
    let coll=DeviceCollection::new(&Direction::Render).map_err(text)?;
    let dev=(&coll).into_iter().flatten().find(|d|d.get_id().ok().as_deref()==Some(output)).ok_or("Headphones disconnected")?;
    let fmt=WaveFormat::new(32,32,&SampleType::Float,48000,2,None);
    let mut out=dev.get_iaudioclient().map_err(text)?;
    // `true` lets Windows convert to the headphone's own sample rate.
    out.initialize_client(&fmt,WASAPI_BUFFER_HNS,&Direction::Render,&ShareMode::Shared,true).map_err(text)?;
    let _out_event=out.set_get_eventhandle().map_err(text)?;
    let render=out.get_audiorenderclient().map_err(text)?;
    let mut cap=AudioClient::new_application_loopback_client(pid,true).map_err(|e|format!("Windows PUBG capture unavailable. {e}"))?;
    cap.initialize_client(&fmt,0,&Direction::Capture,&ShareMode::Shared,true).map_err(text)?;
    let event=cap.set_get_eventhandle().map_err(text)?;
    let capture=cap.get_audiocaptureclient().map_err(text)?;
    cap.start_stream().map_err(text)?;
    out.start_stream().map_err(text)?;

    *core.info.lock().unwrap()=Some(EngineInfo{source,output:output.to_string(),cap_rate:48000,cap_channels:2,out_rate:48000,out_channels:2,block_ms:10.,buffer_ms:10.,resample:"Enhanced".into()});
    *core.error.lock().unwrap()=None;
    core.running.store(true,Ordering::SeqCst);
    let mut enhancer=Enhancer::new(48000.);
    let mut bytes=vec![0u8;65536];
    let mut samples=Vec::with_capacity(4096);
    let mut processed=Vec::with_capacity(4096);
    let mut packet=Vec::with_capacity(32768);
    let mut check=Instant::now();
    while !stop.load(Ordering::Relaxed){
        if !core.params.read().unwrap().power || core.approval.lock().unwrap().approved.as_ref()!=Some(&route){break}
        if check.elapsed()>Duration::from_millis(500){
            let pids=crate::winutil::game_pids();
            // Leave this route when the game closes or moves to the headphones.
            let live=game_sessions(&pids);
            if live.len()!=1 || live[0].0!=route.source || live[0].2!=pid {break}
            check=Instant::now();
        }
        let _=event.wait_for_event(50);
        loop{
            let count=capture.get_next_nbr_frames().map_err(text)?.unwrap_or(0) as usize;
            if count==0{break}
            if count>48000{return Err("Unexpected capture packet size".into())}
            bytes.resize(count*8,0);
            let (n,flags)=capture.read_from_device(&mut bytes).map_err(text)?;
            if flags.data_discontinuity{core.xruns.fetch_add(1,Ordering::Relaxed);}
            samples.clear();
            if flags.silent{samples.resize(n as usize*2,0f32)}else{
                for x in bytes[..n as usize*8].chunks_exact(4){samples.push(f32::from_le_bytes(x.try_into().unwrap()));}
            }
            let p=core.params.read().unwrap().clone();
            if !p.power || stop.load(Ordering::Relaxed){break}
            let m=enhancer.process(&samples,&p,&mut processed);

            let queued=out.get_current_padding().map_err(text)? as usize;
            let room=out.get_available_space_in_frames().map_err(text)? as usize;
            // Keep delay short: drop a packet if more than 50 ms is waiting.
            if queued>2400{core.dropped.fetch_add(1,Ordering::Relaxed);continue}
            packet.clear();
            // 10 ms cushion after an underrun.
            let cushion=if queued==0{480.min(room.saturating_sub(processed.len()/2))}else{0};
            packet.resize(cushion*8,0u8);
            for v in &processed{packet.extend_from_slice(&v.to_le_bytes());}
            if packet.len()/8>room{core.dropped.fetch_add(1,Ordering::Relaxed);}
            let frames=(packet.len()/8).min(room);
            if frames>0{render.write_to_device(frames,&packet[..frames*8],None).map_err(text)?;}

            let mut meter=core.metrics.lock().unwrap();
            meter.active=p.power && p.intensity>0.;
            meter.in_peak=m.in_peak.max(meter.in_peak*0.8);
            meter.out_peak=m.out_peak.max(meter.out_peak*0.8);
            meter.in_rms=meter.in_rms*0.65+m.in_rms*0.35;
            meter.out_rms=meter.out_rms*0.65+m.out_rms*0.35;
            meter.boost_db=m.cut_db;
            meter.lift_db=m.lift_db.max(meter.lift_db*0.95);
            meter.maximum_db=meter.maximum_db.max(m.cut_db);
            if m.in_peak>0.0001{meter.last_signal=Some(Instant::now());}
        }
    }
    let _=cap.stop_stream();
    let _=out.stop_stream();
    Ok(())
}

fn run_engine(core:&Arc<EngineCore>,stop:&Arc<AtomicBool>,output:&str,pids:&[u32])->Result<(),String>{
    if !core.params.read().unwrap().power{return Ok(())}
    let sessions=game_sessions(pids);
    if sessions.len()!=1 {
        *core.approval.lock().unwrap()=Approval::default();
        if sessions.is_empty(){*core.error.lock().unwrap()=None;return Ok(())}
        return Err("Multiple PUBG outputs. Select one device in PUBG mixer.".into())
    }
    let (key,name,pid)=sessions.into_iter().next().unwrap();
    if key!=output {
        let (bus,form)=crate::scan::hardware(&key);
        if !crate::scan::allowed_source(&name,&bus,&form) {
            *core.approval.lock().unwrap()=Approval::default();
            return Err("Unsupported PUBG route. Select your headphones, a silent HDMI display or an unused speaker jack.".into())
        }
        let route=Route{source:key,name,output:output.to_owned(),pid};
        if !core.approval.lock().unwrap().permits(&route){
            *core.error.lock().unwrap()=None;
            return Ok(())
        }
        let result=run_enhanced(core,stop,output,pid,route);
        *core.approval.lock().unwrap()=Approval::default();
        return result
    }
    *core.approval.lock().unwrap()=Approval::default();
    // PUBG is on the headphones: only its volume can be changed.
    let enabled={let p=core.params.read().unwrap();p.power && p.intensity>0.};
    if !enabled{*core.error.lock().unwrap()=None;return Ok(())}
    let (pid,mut game)=GameSession::open(output,pids)?;
    let devs=enumerate(Some(vec![]))?;
    let d=devs.outputs.iter().find(|d|d.id==output).ok_or("Headphones disconnected. Reconnect them or scan again.")?;
    let mut cap=AudioClient::new_application_loopback_client(pid,true).map_err(|e|format!("Windows PUBG meter unavailable. {e}"))?;
    cap.initialize_client(&WaveFormat::new(32,32,&SampleType::Float,48000,2,None),0,&Direction::Capture,&ShareMode::Shared,true).map_err(|e|e.to_string())?;
    let event=cap.set_get_eventhandle().map_err(|e|e.to_string())?;
    let capture=cap.get_audiocaptureclient().map_err(|e|e.to_string())?;
    cap.start_stream().map_err(|e|e.to_string())?;
    core.processor.lock().unwrap().reset();
    *core.info.lock().unwrap()=Some(EngineInfo{source:"PUBG".into(),output:d.name.clone(),cap_rate:48000,cap_channels:2,out_rate:d.rate,out_channels:d.channels,block_ms:10.,buffer_ms:0.,resample:"Direct".into()});
    *core.error.lock().unwrap()=None;
    core.running.store(true,Ordering::SeqCst);
    let mut bytes=vec![0u8;65536];
    let mut samples=Vec::with_capacity(4096);
    let mut check=Instant::now();
    let mut idle=Instant::now();
    let mut last_write=Instant::now();
    let mut dynamics=Dynamics::default();
    while !stop.load(Ordering::Relaxed){
        if check.elapsed()>Duration::from_millis(400){
            if unsafe{game.control.GetState().ok()}!=Some(AudioSessionStateActive){break}
            check=Instant::now();
        }
        let _=event.wait_for_event(50);
        if !core.is_active() || core.params.read().unwrap().intensity==0. {break}
        if idle.elapsed()>Duration::from_millis(250){game.set(1.)?;dynamics=Dynamics::default();core.decay_metrics();}
        let count=capture.get_next_nbr_frames().map_err(|e|e.to_string())?.unwrap_or(0) as usize;
        if count==0{continue}
        if count>48000{return Err("Unexpected capture packet size".into())}
        bytes.resize(count*8,0);
        let (n,flags)=capture.read_from_device(&mut bytes).map_err(|e|e.to_string())?;
        if flags.data_discontinuity{core.xruns.fetch_add(1,Ordering::Relaxed);}
        samples.clear();
        if flags.silent{samples.resize(n as usize*2,0f32)}else{
            for x in bytes[..n as usize*8].chunks_exact(4){samples.push(f32::from_le_bytes(x.try_into().unwrap()));}
        }
        idle=Instant::now();
        let active=core.is_active();
        // Analysis only. No game samples are submitted to a second output.
        let mut m=core.processor.lock().unwrap().analyze(&samples);
        let p=core.params.read().unwrap();
        let db=if active {dynamics.advance(&p,&m,n as f64/48000.)} else {0.};
        let mut verified=false;
        if last_write.elapsed()>=Duration::from_millis(8){
            let factor=if active && p.intensity>0. && db>0.05{10f32.powf(-db as f32/20.)}else{1.};
            let before=game.factor;
            game.set(factor)?;
            verified=before!=game.factor;
            last_write=Instant::now();
        }
        m.boost_db= -20.*(game.factor as f64).log10();
        m.out_peak=m.in_peak;m.out_rms=m.in_rms;
        core.publish(&m,active,verified);
    }
    game.set(1.)?;
    let _=cap.stop_stream();
    Ok(())
}
#[cfg(test)]
mod direct_tests{
 use super::*;
 #[test]fn quiet_and_bypass(){
 let mut p=Params::default();
 assert_eq!(reduction(&p,0.012,0.03,0.,2.),0.);
 assert!(reduction(&p,0.45,0.98,0.,0.)>1.);
 p.power=false;assert_eq!(reduction(&p,1.,1.,1.,0.),0.);
 }
 #[test]fn all_presets_are_bounded(){
 for preset in crate::params::PRESETS{
 let mut p=Params::default();p.apply_preset(preset.key).unwrap();
 for i in 0..101{let f=i as f64/100.;assert!((0.0..=9.).contains(&reduction(&p,f,f,f,0.)));}
 }}
}

#[cfg(test)]
mod hardware_tests {
    use super::*;
    #[test]
    #[ignore = "requires connected Windows headphones"]
    fn channel_release(){
        let device=list_devices().unwrap().outputs.into_iter().find(|e|e.kind=="phones").unwrap();
        unsafe {
            let en:IMMDeviceEnumerator=CoCreateInstance(&MMDeviceEnumerator,None,CLSCTX_ALL).unwrap();
            let d=en.GetDevice(PCWSTR(crate::winutil::to_wide(&device.id).as_ptr())).unwrap();
            let m:IAudioClient=d.Activate(CLSCTX_ALL,None).unwrap();
            let fmt=m.GetMixFormat().unwrap();
            let group=windows::core::GUID::new().unwrap();
            m.Initialize(AUDCLNT_SHAREMODE_SHARED,0,1000000,0,fmt,Some(&group)).unwrap();
            CoTaskMemFree(Some(fmt.cast()));
            let control:IAudioSessionControl=m.GetService().unwrap();
            let volume:IChannelAudioVolume=m.GetService().unwrap();
            let mut initial=vec![0.;volume.GetChannelCount().unwrap() as usize];
            volume.GetAllVolumes(&mut initial).unwrap();
            let mut v=initial.clone();
            {
                let mut game=GameSession{control:control.cast().unwrap(),volume:volume.clone(),last:initial.clone(),initial:initial.clone(),factor:1.};
                game.set(0.65).unwrap();
                volume.GetAllVolumes(&mut v).unwrap();
                for (a,b) in initial.iter().zip(&v){assert!((a*0.65-b).abs()<0.0001)}
                game.set(1.).unwrap();
                volume.GetAllVolumes(&mut v).unwrap();
                assert_eq!(v,initial);
                game.set(0.5).unwrap();
            }
            volume.GetAllVolumes(&mut v).unwrap();
            assert_eq!(v,initial);
        }
    }
}

#[cfg(test)]
mod setup_tests {
    use super::*;
    fn endpoint(id:&str)->OutputDefault{OutputDefault{id:id.into(),name:id.into()}}
    fn devices()->Devices{Devices{outputs:vec![Endpoint{id:"phones".into(),name:"Headphones".into(),rate:48000,channels:2,kind:"phones".into(),default:false}],..Default::default()}}
    #[test]fn hardware_selection_ignores_installed_apps_and_mixer_defaults(){
        let mut d=devices();
        d.apps=vec!["Audio software".into()];
        d.windows_default=Some(endpoint("mixer"));
        let mut jack=d.outputs[0].clone();
        jack.id="jack".into();jack.kind="jack".into();d.outputs.push(jack);
        assert_eq!(d.recommend().as_deref(),Some("phones"));
        let mut other=d.outputs[0].clone();other.id="wireless".into();d.outputs.push(other);
        assert!(d.recommend().is_none());
        d.media_default=Some(endpoint("wireless"));
        assert_eq!(d.recommend().as_deref(),Some("wireless"));
        d.windows_default=Some(endpoint("phones"));
        assert_eq!(d.recommend().as_deref(),Some("phones"));
        assert_eq!(d.pick(Some("wireless")).as_deref(),Some("wireless"));
        assert_eq!(d.pick(Some("mixer")).as_deref(),Some("phones"));
        d.outputs.retain(|o|o.kind=="jack");
        assert_eq!(d.pick(None),None);
        assert_eq!(d.recommend().as_deref(),Some("jack"));
        d.outputs.clear();assert!(d.recommend().is_none());
    }
    #[test]fn virtual_default_is_visible_but_unselectable(){
        let mut d=devices();d.windows_default=Some(endpoint("Sonar"));
        let msg=d.setup_report().join(" ");
        assert!(msg.contains("Sonar")&&msg.contains("cannot be selected"));
        assert!(!d.outputs.iter().any(|o|o.id=="Sonar"));
    }
    #[test]fn different_multimedia_route_is_disclosed(){
        let mut d=devices();d.windows_default=Some(endpoint("phones"));d.media_default=Some(endpoint("mixer"));
        let msg=d.setup_report().join(" ");
        assert!(msg.contains("Physical headphones")&&msg.contains("Multimedia default: mixer"));
    }
    #[test]fn no_default_has_recovery(){assert!(Devices::default().setup_report()[0].contains("unavailable"))}
    #[test]fn analog_output_needs_confirmation(){
        let mut d=devices();d.outputs[0].kind="jack".into();d.windows_default=Some(endpoint("phones"));
        assert!(d.setup_report().join(" ").contains("speaker jack"));
    }
}

pub fn output_change(old:&Devices,new:&Devices)->Option<String>{
    fn label(d:&Option<OutputDefault>)->&str{d.as_ref().map(|v|v.name.as_str()).unwrap_or("unavailable")}
    if old.windows_default!=new.windows_default{
        Some(format!("Windows output changed from {} to {}.",label(&old.windows_default),label(&new.windows_default)))
    } else if old.media_default!=new.media_default{
        Some(format!("Multimedia output changed from {} to {}.",label(&old.media_default),label(&new.media_default)))
    } else {None}
}
#[test]
fn detects_takeover_and_recovery_by_id(){
    let mut d=Devices::default();
    d.windows_default=Some(OutputDefault{id:"A".into(),name:"USB headset".into()});
    let mut virtual_device=d.clone();
    virtual_device.windows_default=Some(OutputDefault{id:"B".into(),name:"Sonar".into()});
    assert!(output_change(&d,&virtual_device).unwrap().ends_with("to Sonar."));
    assert!(output_change(&virtual_device,&d).unwrap().ends_with("to USB headset."));
    assert_eq!(output_change(&d,&d),None);
    assert!(output_change(&d,&Devices::default()).is_some());
    let mut media=d.clone();media.media_default=virtual_device.windows_default;
    assert!(output_change(&d,&media).unwrap().starts_with("Multimedia"));
}

#[cfg(test)]
mod recovery_tests {
    use super::*;
    fn balanced() -> Params {
        let mut p = Params::default();
        p.apply_preset("balanced").unwrap();
        p
    }
    fn burst(freq: f64, amplitude: f64) -> RawMetrics {
        let mut processor = FootstepProcessor::new(48000.);
        processor.configure(&balanced());
        packet(&mut processor, freq, amplitude)
    }
    fn packet(processor: &mut FootstepProcessor, freq:f64, amplitude:f64) -> RawMetrics {
        let samples: Vec<f32> = (0..480).flat_map(|i| {
            let x = (amplitude * (std::f64::consts::TAU * freq * i as f64 / 48000.).sin()) as f32;
            [x, -x]
        }).collect();
        processor.analyze(&samples)
    }
    #[test]
    fn detects_quiet_bands_without_mono_cancellation() {
        for freq in [950., 2450.] {
            let cue = burst(freq, 0.04).cue;
            println!("{freq} Hz cue {cue:.2}");
            assert!(cue > 0.5);
        }
        assert!(burst(60., 0.04).cue < 0.1);
        assert_eq!(burst(950., 0.8).cue, 0.);
        assert_eq!(burst(950., 0.).cue, 0.);
    }
    #[test]
    fn recent_impact_releases_faster_on_quiet_movement() {
        let p=balanced();
        let mut d=Dynamics::default();
        let loud=burst(2450.,0.9);
        let first=d.advance(&p,&loud,0.01);
        assert!(first>2. && first<=9.);
        for _ in 0..5 { d.advance(&p,&loud,0.01); }
        let initial=d.db;
        let mut plain=Dynamics{..d};
        let quiet=burst(950.,0.04);
        for _ in 0..12 {
            d.advance(&p,&quiet,0.01);
            plain.advance(&p,&RawMetrics::default(),0.01);
        }
        let old=initial*(-0.12_f64/0.32).exp();
        println!("Start {initial:.2} dB, residual after 120 ms: old {old:.2}, plain {:.2}, cue {:.2}",plain.db,d.db);
        assert!(d.db<plain.db && plain.db<old);
    }
    #[test]
    fn vehicle_and_bypass_take_priority() {
        let mut p=balanced();
        let mut d=Dynamics::default();
        let mut m=burst(950.,0.04);
        m.duck=1.;
        for _ in 0..60 { d.advance(&p,&m,0.01); }
        assert!(d.db>3.);
        p.power=false;
        assert_eq!(d.advance(&p,&m,0.01),0.);
        p.power=true;
        p.intensity=0.;
        assert_eq!(d.advance(&p,&m,0.01),0.);
    }
    #[test]
    fn continuous_impact_then_step() {
        let mut processor=FootstepProcessor::new(48000.);
        let p=balanced();
        processor.configure(&p);
        let mut d=Dynamics::default();
        for _ in 0..6 { d.advance(&p,&packet(&mut processor,2450.,0.9),0.01); }
        let start=d.db;
        for i in 0..12 {
            let amp=if i<5 {0.} else {0.035};
            d.advance(&p,&packet(&mut processor,950.,amp),0.01);
        }
        let old=start*(-0.12_f64/0.32).exp();
        println!("Continuous test {start:.2} dB to {:.2} dB vs old {old:.2} dB",d.db);
        assert!(d.db < old*0.75);
    }
    #[test]
    fn balanced_moderate_peak_triggers() {
        let p=balanced();
        let mut d=Dynamics::default();
        let m=RawMetrics{in_peak:0.1221,in_rms:0.018,..Default::default()};
        let first=d.advance(&p,&m,0.01);
        for _ in 0..5 { d.advance(&p,&m,0.01); }
        println!("Moderate peak first packet {first:.2} dB, after 60 ms {:.2} dB",d.db);
        assert!(first>0.5 && d.db>2.);
    }
    #[test]
    fn relative_level_reacts_without_chasing_silence() {
        let mut d=Dynamics::default();
        let p=balanced();
        let bed=RawMetrics{in_peak:0.006,in_rms:0.002,..Default::default()};
        for _ in 0..100 {assert_eq!(d.advance(&p,&bed,0.01),0.);}
        let floor=d.floor;
        for _ in 0..100 {d.advance(&p,&RawMetrics::default(),0.01);}
        assert_eq!(floor,d.floor);
        let event=RawMetrics{in_peak:0.036,in_rms:0.009,..Default::default()};
        assert!(d.advance(&p,&event,0.01)>0.5);
    }
    #[test]
    fn quiet_sound_is_unchanged_at_rest() {
        let p=balanced();
        let mut d=Dynamics::default();
        let m=burst(2450.,0.025);
        for _ in 0..50 { assert_eq!(d.advance(&p,&m,0.01),0.); }
    }
}
