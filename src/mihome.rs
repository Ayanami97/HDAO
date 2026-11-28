//! 米家扫码登录、房间设备列表及 MIoT 电量/开关。
//!
//! Xiaomi API adaptation based on Do1e/mijia-api (GPL-3.0), commit
//! 2cc61f2e4ae21d9e3736e450c968bbe53c87ebd1. See docs/MIHOME-SOURCES.md.
//! No Python runtime is required. Credentials never enter the UI snapshots.

mod client;
mod protocol;
mod worker;

use std::sync::{atomic::{AtomicBool, Ordering}, mpsc, Arc};
use std::time::SystemTime;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    LoggedOut,
    Loading,
    WaitingForScan,
    Ready,
    Error,
}

#[derive(Clone, Debug, Default)]
pub struct Device {
    pub did: String,
    pub name: String,
    pub model: String,
    pub home: String,
    pub room: String,
    pub online: bool,
    pub battery: Option<u8>,
    pub power: Option<bool>,
    pub writable: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub phase: Phase,
    pub qr_png: Option<Vec<u8>>,
    pub devices: Vec<Device>,
    pub message: String,
    pub busy: bool,
    pub pending_did: Option<String>,
    pub updated_at: Option<SystemTime>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Login,
    CancelLogin,
    Refresh,
    Logout,
    SetPower { did: String, on: bool },
}

pub struct Service {
    pub rx: mpsc::Receiver<Snapshot>,
    pub tx: mpsc::Sender<Command>,
    stop: Arc<AtomicBool>,
    sleeping: Arc<AtomicBool>,
}

impl Service {
    pub fn start() -> Self {
        let (tx, commands) = mpsc::channel();
        let (updates, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_worker = stop.clone();
        let sleeping = Arc::new(AtomicBool::new(false));
        let worker_sleeping = sleeping.clone();
        let failed = updates.clone();
        if std::thread::Builder::new().name("mihome".into())
            .spawn(move || worker::run(commands, updates, stop_worker, worker_sleeping)).is_err() {
            let _ = failed.send(Snapshot { phase: Phase::Error,
                message: "无法启动米家后台，请稍后重新开启米家页".into(), ..Snapshot::default() });
        }
        Self { rx, tx, stop, sleeping }
    }

    pub fn set_sleeping(&self, sleeping: bool) { self.sleeping.store(sleeping, Ordering::Relaxed); }
}

impl Drop for Service {
    fn drop(&mut self) { self.stop.store(true, Ordering::Relaxed); }
}
