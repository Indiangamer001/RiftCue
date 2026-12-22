#![windows_subsystem="windows"]
mod panel;
mod app;
mod scan;
mod audio_engine;
mod config;
mod dsp;

mod params;
#[cfg(test)]
mod resample;
mod tray;
mod watcher;
mod winutil;

use app::{AppState, APP_VERSION};
use std::path::PathBuf;
fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Default config location: next to the exe in portable mode (marker file
/// `portable.txt` present), otherwise `%APPDATA%\RiftCue\config.json`.
fn default_config_path() -> (PathBuf, bool) {
    let dir = exe_dir();
    if dir.join("portable.txt").is_file() {
        return (dir.join("config.json"), true);
    }
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| dir.clone());
    (base.join("RiftCue").join("config.json"), false)
}

/// Paths for the tray's "Open config folder" and for messages.
fn config_dir_of(path: &std::path::Path) -> PathBuf {
    match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    }
}

fn run() -> i32 {
    if std::env::args().nth(1).as_deref()==Some("--scan"){
        let devices=match audio_engine::list_devices(){Ok(v)=>v,Err(e)=>{eprintln!("{e}");return 1}};
        println!("RiftCue 3.4   /   PUBG audio setup");
        for line in devices.setup_report(){println!("{line}");}
        println!("\nPhysical outputs (speaker jacks require confirmation)");
        if devices.outputs.is_empty(){println!("Connect a stereo headset.")}
        for d in devices.outputs{println!("  {}   {} Hz   {}",d.name,d.rate,if d.kind=="jack"{"confirm jack"}else{"headphones"});}
        println!("\nIn Volume mixer, check PUBG (sometimes D3DProxyWindow). Default works when it follows your headphones. Disable virtual mixers, EQ and surround for the game.");
        println!("\nReview before starting PUBG");
        if devices.apps.is_empty(){println!("No known apps found. Check for additional effects manually.")}
        for a in devices.apps{println!("  {}",a)}
        println!("\nDisable competing effects and monitoring for PUBG. Remove unwanted apps only if you choose. No system settings will change.");
        return 0;
    }

    if std::env::args().nth(1).as_deref()==Some("--version"){println!("{APP_VERSION}");return 0;}
    if tray::existing(){return 0;}
    let (path,portable)=default_config_path();
    let first=portable && !path.exists();
    let state=match AppState::new(path.clone()){
        Ok(app)=>app,
        Err(e)=>{winutil::message_box("RiftCue",&e,true);return 1}
    };
    if first {winutil::message_box("RiftCue | Direct playback",
        "Use physical headphones for PUBG. Disable Sonar, virtual mixers, spatial sound and headphone EQ for the game. Enhanced EQ requires a confirmed silent hardware output. Switch PUBG back before stopping capture. RiftCue leaves other apps and Windows settings unchanged.",false);}
    let result=tray::run(state.clone(),config_dir_of(&path));
    state.shutdown();
    if let Err(e)=result {winutil::message_box("RiftCue",&e,true);return 1}
    0
}
fn main(){std::process::exit(run())}
