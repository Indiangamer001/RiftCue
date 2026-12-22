//! PUBG process watcher using a cheap Toolhelp32 snapshot every 2 seconds.
//!
//! State is exposed as an atomic: -1 = unknown, 0 = not running, 1 = running.
use crate::winutil;
use std::sync::atomic::{AtomicBool, AtomicI8, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub const PUBG_EXES: [&str; 1] = ["tslgame.exe"];

pub struct PubgWatcher {
    state: Arc<AtomicI8>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl PubgWatcher {
    pub fn start(interval: Duration) -> Self {
        let state = Arc::new(AtomicI8::new(-1));
        let stop = Arc::new(AtomicBool::new(false));
        let state_t = state.clone();
        let stop_t = stop.clone();
        let handle = thread::Builder::new()
            .name("pubg-watcher".to_string())
            .spawn(move || {
                while !stop_t.load(Ordering::Relaxed) {
                    state_t.store(check_pubg(), Ordering::Relaxed);
                    let deadline = Instant::now() + interval;
                    while !stop_t.load(Ordering::Relaxed) {
                        let now = Instant::now();
                        if now >= deadline {
                            break;
                        }
                        thread::sleep((deadline - now).min(Duration::from_millis(100)));
                    }
                }
            })
            .ok();
        Self {
            state,
            stop,
            handle,
        }
    }

    /// Shared PUBG state (-1 unknown, 0 not running, 1 running).
    pub fn state(&self) -> Arc<AtomicI8> {
        self.state.clone()
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for PubgWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

fn check_pubg() -> i8 {
    match winutil::running_process_names() {
        Some(names) => {
            if PUBG_EXES.iter().any(|exe| names.contains(*exe)) {
                1
            } else {
                0
            }
        }
        None => -1,
    }
}
