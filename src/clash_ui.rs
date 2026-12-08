//! HDAO 内置 Mihomo 代理信息岛卡片与状态调度。
use crate::{
    app::{App, Cmd, Env, CLASH_PAGE},
    clash::{self, Command, Config, DelayState, DelayTarget, Snapshot},
    clash_core::{CoreManager, CoreSettings, RuntimeEndpoint},
    clash_profiles::{clash_home_dir, ProfileMeta, ProfileStore},
    paint::{Card, H},
    theme::{self, W},
};
use crate::clash::system_proxy::{self, Toggle};
use eframe::egui::{self, Color32};
use std::{
    path::PathBuf,
    sync::{mpsc, Arc, Mutex, atomic::{AtomicBool, Ordering}},
    time::{Duration, Instant},
};

pub(crate) const PAGE_W: f32 = 560.0;
pub(crate) const PAGE_H: f32 = 360.0;
const GRID_COLS: usize = 4;
const GRID_ROWS: usize = 3;
const NODES_PER_PAGE: usize = GRID_COLS * GRID_ROWS;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum ManagerTab {
    #[default]
    Profiles,
    Proxies,
    Network,
    Connections,
}

type ProxyReply = (Result<Toggle, String>, Option<String>);

#[derive(Default)]
struct ProxyControl {
    current: Option<Result<Toggle, String>>,
    operation_error: Option<String>,
    pending: Option<mpsc::Receiver<ProxyReply>>,
    next_refresh: Option<Instant>,
}

impl ProxyControl {
    fn request(&mut self, ctx: &egui::Context, port: u16, set_enable: Option<bool>) {
        if self.pending.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let reply = match set_enable {
                Some(enable) => match system_proxy::set_enabled(port, enable) {
                    Ok(actual) => (Ok(actual), None),
                    Err(message) => (system_proxy::read_for_port(port), Some(message)),
                },
                None => (system_proxy::read_for_port(port), None),
            };
            let _ = tx.send(reply);
            ctx.request_repaint();
        });
    }

    fn poll(&mut self, ctx: &egui::Context, port: u16) {
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok((current, error)) => {
                    if error.is_some() || self.current.as_ref() != Some(&current) {
                        self.operation_error = error;
                    }
                    self.current = Some(current);
                }
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.current = Some(Err("系统代理查询已中断".into()));
                }
            }
            self.pending = None;
            self.next_refresh = Some(Instant::now() + Duration::from_secs(3));
        }
        if let Some(wait) = self
            .next_refresh
            .and_then(|next| next.checked_duration_since(Instant::now()))
        {
            ctx.request_repaint_after(wait);
        } else {
            self.request(ctx, port, None);
        }
    }
}

enum AsyncOpOutcome {
    ProfileImported {
        store: ProfileStore,
        result: Result<ProfileMeta, String>,
        auto_activate: bool,
    },
    ProfileUpdated {
        store: ProfileStore,
        result: Result<ProfileMeta, String>,
    },
}

pub(crate) struct CoreRuntime {
    core: Mutex<CoreManager>,
    closing: AtomicBool,
}

impl CoreRuntime {
    pub(crate) fn shutdown(&self) {
        if self.closing.swap(true, Ordering::AcqRel) { return; }
        // Only the exit path waits for the lifecycle worker.
        let mut core = self.core.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ep) = core.active_endpoint() {
            system_proxy::disable_if_owned(ep.mixed_port);
        }
        core.stop();
    }
}

enum CoreAction {
    Start { path: PathBuf, tun: Option<bool>, profile: Option<String> },
    Stop,
}

struct CoreOutcome {
    result: Result<(), String>,
    endpoint: Option<RuntimeEndpoint>,
    settings: CoreSettings,
    profile: Option<String>,
}

pub(crate) struct State {
    runtime: Arc<CoreRuntime>,
    pub(crate) tray_runtime: Arc<Mutex<Arc<CoreRuntime>>>,
    settings: CoreSettings,
    active_endpoint: Option<RuntimeEndpoint>,
    pending_core: Option<mpsc::Receiver<CoreOutcome>>,
    core_message: Option<String>,
    testing: bool,
    pub(crate) profiles: ProfileStore,
    pub(crate) service: Option<clash::Service>,
    pub snapshot: Snapshot,
    initialized: bool,
    pub(crate) manager_open: bool,
    pub(crate) manager_tab: ManagerTab,
    pub(crate) url_input: String,
    pub(crate) name_input: String,
    pub(crate) port_input: String,
    pub(crate) sort_by_delay: bool,
    pub(crate) node_filter: String,
    pub focused: bool,
    group: Option<String>,
    offset: usize,
    local_message: Option<String>,
    system_proxy: ProxyControl,
    pending_op: Option<mpsc::Receiver<AsyncOpOutcome>>,
    last_auto_update_attempt: Option<Instant>,
}

impl Default for State {
    fn default() -> Self {
        let core = CoreManager::default();
        let settings = core.settings().clone();
        let runtime = Arc::new(CoreRuntime { core: Mutex::new(core), closing: AtomicBool::new(false) });
        Self {
            tray_runtime: Arc::new(Mutex::new(Arc::clone(&runtime))),
            runtime,
            settings,
            active_endpoint: None,
            pending_core: None,
            core_message: None,
            testing: false,
            profiles: ProfileStore::default(),
            service: None,
            snapshot: Snapshot::default(),
            initialized: false,
            manager_open: false,
            manager_tab: ManagerTab::Profiles,
            url_input: String::new(),
            name_input: String::new(),
            port_input: "7890".into(),
            sort_by_delay: false,
            node_filter: String::new(),
            focused: false,
            group: None,
            offset: 0,
            local_message: None,
            system_proxy: ProxyControl::default(),
            pending_op: None,
            last_auto_update_attempt: None,
        }
    }
}

fn button(
    c: &Card,
    x: f32,
    y: f32,
    w: f32,
    label: &str,
    id: impl std::hash::Hash,
    enabled: bool,
    selected: bool,
) -> bool {
    let response = c.hit(x, y, w, 25.0, ("clash", id));
    let fill = if selected {
        Color32::from_rgb(31, 80, 110)
    } else {
        Color32::from_white_alpha(if enabled && response.hovered() { 30 } else { 15 })
    };
    c.fill(x, y, w, 25.0, 7.0, fill);
    c.text(
        x + w / 2.0,
        y + 16.5,
        label,
        11.0,
        W::Semibold,
        if enabled { theme::WHITE } else { theme::GRAY },
        H::Center,
    );
    enabled && response.clicked()
}

fn draw_spinner(c: &Card, cx: f32, cy: f32, radius: f32, time: f64) {
    let center = c.rect(cx, cy, 0.0, 0.0).min;
    let r = radius * c.s;
    let base_angle = (time * 6.0) as f32;
    let segments = 10usize;
    let arc_span = std::f32::consts::TAU * 0.72;
    for i in 0..segments {
        let t0 = i as f32 / segments as f32;
        let t1 = (i + 1) as f32 / segments as f32;
        let a0 = base_angle + t0 * arc_span;
        let a1 = base_angle + t1 * arc_span;
        let p0 = egui::pos2(center.x + a0.cos() * r, center.y + a0.sin() * r);
        let p1 = egui::pos2(center.x + a1.cos() * r, center.y + a1.sin() * r);
        let alpha = ((0.22 + 0.78 * t1) * 255.0) as u8;
        let color = Color32::from_rgba_unmultiplied(125, 200, 255, alpha);
        c.painter
            .line_segment([p0, p1], egui::Stroke::new((1.5 * c.s).max(1.0), color));
    }
}

pub(crate) fn bytes(value: u64) -> String {
    if value >= 1024 * 1024 * 1024 {
        format!("{:.1} GB", value as f64 / (1024.0 * 1024.0 * 1024.0))
    } else if value >= 1024 * 1024 {
        format!("{:.1} MB", value as f64 / (1024.0 * 1024.0))
    } else if value >= 1024 {
        format!("{:.1} KB", value as f64 / 1024.0)
    } else {
        format!("{value} B")
    }
}

impl State {
    pub(crate) fn reset_module(&mut self) {
        // The tray keeps this slot for the entire app lifetime. Module
        // re-enable must replace the runtime in the slot, not the slot itself.
        let slot = Arc::clone(&self.tray_runtime);
        let mut current = slot.lock().unwrap_or_else(|e| e.into_inner());
        self.service = None;
        self.runtime.shutdown();
        let mut next = Self::default();
        next.tray_runtime = Arc::clone(&slot);
        *current = Arc::clone(&next.runtime);
        *self = next;
    }

    #[cfg(test)]
    pub(crate) fn preview(snapshot: Snapshot, _config_open: bool) -> Self {
        let mut s = Self::default();
        s.snapshot = snapshot;
        s.initialized = true;
        s
    }

    pub(crate) fn initialize_if_needed(&mut self, ctx: &egui::Context) {
        if self.initialized {
            return;
        }
        self.initialized = true;
        let home = clash_home_dir();
        self.settings = self.runtime.core.lock().unwrap_or_else(|e| e.into_inner()).settings().clone();
        self.port_input = self.settings.mixed_port.to_string();
        self.profiles = ProfileStore::load_in(&home);
        if self.settings.auto_start_core && self.profiles.active_yaml_path(&home).is_some() {
            self.restart_core(ctx);
        }
    }

    pub(crate) fn is_op_busy(&self) -> bool {
        self.pending_op.is_some() || self.pending_core.is_some()
    }

    pub(crate) fn core_busy(&self) -> bool { self.pending_core.is_some() }
    pub(crate) fn is_testing(&self) -> bool { self.testing }
    pub(crate) fn settings(&self) -> &CoreSettings { &self.settings }
    fn current_port(&self) -> u16 { self.active_endpoint.as_ref().map_or(self.settings.mixed_port, |ep| ep.mixed_port) }
    fn tun_running(&self) -> bool { self.active_endpoint.as_ref().is_some_and(|ep| ep.tun_enabled) }

    pub(crate) fn recent_logs(&self) -> Vec<String> {
        self.runtime.core.try_lock().map(|core| core.recent_logs()).unwrap_or_default()
    }

    pub(crate) fn save_settings(&mut self, settings: CoreSettings) -> Result<(), String> {
        let mut core = self.runtime.core.try_lock().map_err(|_| "内核正在切换，请稍候")?;
        core.save_settings(settings.clone())?;
        self.settings = settings;
        Ok(())
    }

    pub(crate) fn set_message(&mut self, msg: String) {
        self.local_message = Some(msg);
    }

    pub(crate) fn status_banner(&self) -> Option<&str> {
        self.core_message.as_deref()
            .or(self.local_message.as_deref())
            .filter(|s| !s.is_empty())
            .or_else(|| (!self.snapshot.message.is_empty()).then_some(self.snapshot.message.as_str()))
    }

    pub(crate) fn system_proxy_enabled(&self) -> bool {
        self.system_proxy
            .current
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .is_some_and(|t| t.enabled)
    }

    pub(crate) fn toggle_system_proxy(&mut self, ctx: &egui::Context) {
        if self.core_busy() { return; }
        let port = self.active_endpoint.as_ref().map_or(self.settings.mixed_port, |ep| ep.mixed_port);
        let target = !self.system_proxy_enabled();
        self.system_proxy.operation_error = None;
        self.system_proxy.request(ctx, port, Some(target));
        let mut settings = self.settings.clone();
        settings.system_proxy_enabled = target;
        let _ = self.save_settings(settings);
    }

    pub(crate) fn toggle_tun(&mut self, ctx: &egui::Context) {
        let tun = !self.active_endpoint.as_ref().map_or(self.settings.tun_enabled, |ep| ep.tun_enabled);
        self.start_active(ctx, Some(tun));
    }

    pub(crate) fn set_mode(&mut self, mode: &str) {
        if self.core_busy() { return; }
        let mut settings = self.settings.clone();
        settings.mode = mode.to_owned();
        let _ = self.save_settings(settings);
        self.send_command(Command::SetMode(mode.to_owned()));
    }

    pub(crate) fn selected_group_index(&mut self, groups: &[clash::Group]) -> usize {
        let idx = self
            .group
            .as_ref()
            .and_then(|name| groups.iter().position(|g| &g.name == name))
            .unwrap_or(0);
        if let Some(g) = groups.get(idx) {
            self.group = Some(g.name.clone());
        }
        idx
    }

    pub(crate) fn select_group_name(&mut self, name: String) {
        self.group = Some(name);
        self.offset = 0;
    }

    pub(crate) fn send_command(&mut self, command: Command) {
        if self.core_busy() { return; }
        if let Some(service) = &self.service {
            if service.tx.send(command).is_ok() {
                self.snapshot.busy = true;
                self.local_message = Some("正在等待内核响应…".into());
            } else {
                self.snapshot.busy = false;
                self.snapshot.connected = false;
                self.local_message = Some("内置内核后台已停止，请重启内核".into());
            }
        }
    }

    pub(crate) fn test_delay(&mut self, target: DelayTarget, nodes: Vec<String>) {
        if self.testing || self.core_busy() || nodes.is_empty() { return; }
        if let Some(service) = &self.service {
            if service.try_test(target, self.settings.delay_test_url.clone(), nodes.clone()) {
                self.testing = true;
                for node in nodes { self.snapshot.delays.insert(node, DelayState::Testing); }
            }
        }
    }

    pub(crate) fn restart_core(&mut self, ctx: &egui::Context) {
        self.start_active(ctx, None);
    }

    fn start_active(&mut self, ctx: &egui::Context, tun: Option<bool>) {
        let Some(path) = self.profiles.active_yaml_path(&clash_home_dir()) else {
            self.local_message = Some("请先导入订阅或本地 YAML 配置".into());
            return;
        };
        self.start_core_action(ctx, CoreAction::Start { path, tun, profile: None });
    }

    pub(crate) fn stop_core(&mut self, ctx: &egui::Context) {
        self.start_core_action(ctx, CoreAction::Stop);
    }

    fn start_core_action(&mut self, ctx: &egui::Context, action: CoreAction) {
        if self.is_op_busy() || self.runtime.closing.load(Ordering::Acquire) { return; }
        let (tx, rx) = mpsc::channel();
        self.pending_core = Some(rx);
        self.core_message = Some(match &action {
            CoreAction::Start { .. } => "正在切换代理内核…",
            CoreAction::Stop => "正在停止代理内核…",
        }.into());
        ctx.request_repaint();
        let ctx = ctx.clone();
        let runtime = Arc::clone(&self.runtime);
        std::thread::spawn(move || {
            let mut core = runtime.core.lock().unwrap_or_else(|e| e.into_inner());
            if runtime.closing.load(Ordering::Acquire) { return; }
            let (result, profile) = match action {
                CoreAction::Start { path, tun, profile } => {
                    let old = core.settings().clone();
                    let result = (|| {
                        if let Some(tun) = tun {
                            let mut desired = old.clone();
                            desired.tun_enabled = tun;
                            core.save_settings(desired)?;
                        }
                        core.start_or_reload(&path)?;
                        Ok(())
                    })();
                    let result = if result.is_err() && tun.is_some() && core.settings() != &old {
                        match core.save_settings(old) {
                            Ok(()) => result,
                            Err(error) => result.map_err(|original| format!("{original}；恢复设置失败：{error}")),
                        }
                    } else { result };
                    (result, profile)
                }
                CoreAction::Stop => {
                    if let Some(ep) = core.active_endpoint() {
                        system_proxy::disable_if_owned(ep.mixed_port);
                    }
                    core.stop();
                    (Ok(()), None)
                }
            };
            let outcome = CoreOutcome {
                result, profile,
                endpoint: core.active_endpoint().cloned(),
                settings: core.settings().clone(),
            };
            drop(core);
            let _ = tx.send(outcome);
            ctx.request_repaint();
        });
    }

    fn poll_core(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.pending_core else { return };
        let outcome = match rx.try_recv() {
            Ok(outcome) => outcome,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.pending_core = None;
                self.core_message = Some("内核后台操作中断".into());
                return;
            }
        };
        self.pending_core = None;
        self.settings = outcome.settings;
        let changed = self.active_endpoint != outcome.endpoint;
        let was_running = self.active_endpoint.is_some();
        self.active_endpoint = outcome.endpoint;
        if changed || outcome.result.is_ok() {
            self.testing = false;
            self.snapshot = Snapshot::default();
            self.service = self.active_endpoint.as_ref().map(|ep| {
                self.snapshot = Snapshot { busy: true, tun_enabled: ep.tun_enabled, ..Default::default() };
                self.system_proxy.request(ctx, ep.mixed_port, None);
                clash::Service::start(Config { endpoint: ep.endpoint.clone(), secret: ep.secret.clone() })
            });
            if self.service.is_none() && was_running {
                self.system_proxy.request(ctx, self.settings.mixed_port, None);
            }
        }
        if outcome.result.is_err() && self.active_endpoint.is_some() {
            if let Some(service) = &self.service { let _ = service.tx.send(Command::Refresh); }
        }
        self.core_message = match outcome.result {
            Ok(()) => {
                if let Some(id) = outcome.profile {
                    if let Err(error) = self.profiles.set_active(&clash_home_dir(), &id) {
                        self.local_message = Some(format!("内核已切换，但保存订阅选择失败：{error}"));
                    }
                }
                None
            }
            Err(error) => Some(error),
        };
    }

    pub(crate) fn spawn_import_url(
        &mut self,
        ctx: &egui::Context,
        url: String,
        name: Option<String>,
    ) {
        if self.pending_op.is_some() {
            return;
        }
        let mut store = self.profiles.clone();
        let home = clash_home_dir();
        let (tx, rx) = mpsc::channel();
        self.pending_op = Some(rx);
        self.local_message = Some("正在拉取并校验订阅…".into());
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = store.import_url(&home, &url, name.as_deref());
            let _ = tx.send(AsyncOpOutcome::ProfileImported {
                store,
                result,
                auto_activate: true,
            });
            ctx.request_repaint();
        });
    }

    pub(crate) fn import_local_path(&mut self, ctx: &egui::Context, path: PathBuf) {
        let home = clash_home_dir();
        match self.profiles.import_local_file(&home, &path, None) {
            Ok(meta) => {
                let _ = self.profiles.set_active(&home, &meta.id);
                self.local_message = Some(format!("已导入配置「{}」", meta.name));
                self.restart_core(ctx);
            }
            Err(e) => self.local_message = Some(e),
        }
    }

    pub(crate) fn has_active_remote_profile(&self) -> bool {
        self.profiles
            .active_meta()
            .is_some_and(|meta| meta.url.is_some())
    }

    pub(crate) fn refresh_and_update(&mut self, ctx: &egui::Context) {
        if let Some(meta) = self.profiles.active_meta().cloned() {
            if meta.url.is_some() && !self.is_op_busy() {
                self.last_auto_update_attempt = Some(Instant::now());
                self.spawn_update_profile(ctx, meta.id);
            }
        }
        if self.service.is_some() && !self.snapshot.busy {
            self.send_command(Command::Refresh);
        }
    }

    fn maybe_auto_update(&mut self, ctx: &egui::Context) {
        if !self.initialized || self.is_op_busy() {
            return;
        }
        let interval_hours = self.settings.auto_update_interval_hours;
        if interval_hours == 0 {
            return;
        }
        if self
            .last_auto_update_attempt
            .is_some_and(|t| t.elapsed() < Duration::from_secs(15 * 60))
        {
            return;
        }
        let now_unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let Some(meta) = self.profiles.active_meta().cloned() else {
            return;
        };
        if profile_auto_update_due(&meta, interval_hours, now_unix) {
            self.last_auto_update_attempt = Some(Instant::now());
            self.spawn_update_profile(ctx, meta.id);
        }
    }

    pub(crate) fn spawn_update_profile(&mut self, ctx: &egui::Context, id: String) {
        if self.pending_op.is_some() {
            return;
        }
        let mut store = self.profiles.clone();
        let home = clash_home_dir();
        let (tx, rx) = mpsc::channel();
        self.pending_op = Some(rx);
        self.local_message = Some("正在更新订阅…".into());
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = store.update_profile(&home, &id);
            let _ = tx.send(AsyncOpOutcome::ProfileUpdated { store, result });
            ctx.request_repaint();
        });
    }

    pub(crate) fn switch_profile(&mut self, ctx: &egui::Context, id: &str) {
        let home = clash_home_dir();
        if !self.profiles.profiles.iter().any(|profile| profile.id == id) { return; }
        let path = ProfileStore::profile_yaml_path(&home, id);
        self.start_core_action(ctx, CoreAction::Start { path, tun: None, profile: Some(id.into()) });
    }

    pub(crate) fn delete_profile(&mut self, ctx: &egui::Context, id: &str) {
        let home = clash_home_dir();
        let was_active = self.profiles.active_id.as_deref() == Some(id);
        match self.profiles.delete_profile(&home, id) {
            Ok(()) => {
                if was_active {
                    if self.profiles.active_yaml_path(&home).is_some() {
                        self.restart_core(ctx);
                    } else {
                        self.stop_core(ctx);
                    }
                }
                self.local_message = Some("已删除订阅".into());
            }
            Err(e) => self.local_message = Some(e),
        }
    }

    fn poll_async_ops(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.pending_op else { return };
        match rx.try_recv() {
            Ok(AsyncOpOutcome::ProfileImported {
                store,
                result,
                auto_activate,
            }) => {
                self.pending_op = None;
                match result {
                    Ok(meta) => {
                        self.profiles = store;
                        self.url_input.clear();
                        self.name_input.clear();
                        if auto_activate {
                            let _ = self.profiles.set_active(&clash_home_dir(), &meta.id);
                        }
                        self.local_message = Some(format!("已导入订阅「{}」，正在启动内核…", meta.name));
                        self.restart_core(ctx);
                    }
                    Err(e) => self.local_message = Some(e),
                }
            }
            Ok(AsyncOpOutcome::ProfileUpdated { store, result }) => {
                self.pending_op = None;
                match result {
                    Ok(meta) => {
                        let is_active = store.active_id.as_deref() == Some(meta.id.as_str());
                        self.profiles = store;
                        self.local_message = Some(format!("已更新订阅「{}」", meta.name));
                        if is_active {
                            self.restart_core(ctx);
                        }
                    }
                    Err(e) => self.local_message = Some(e),
                }
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                self.pending_op = None;
                self.local_message = Some("后台订阅任务中断".into());
            }
        }
    }
}

impl Drop for State {
    fn drop(&mut self) {
        if self.initialized && !self.runtime.closing.load(Ordering::Acquire) {
            self.service = None;
            self.runtime.shutdown();
        }
    }
}

impl App {
    pub fn open_clash(&mut self) {
        self.set_page_visible(CLASH_PAGE, true);
        self.settings.save();
        self.settings_open = false;
        self.show_page(CLASH_PAGE);
    }

    pub fn shutdown_clash(&mut self) {
        self.clash.service = None;
        self.clash.runtime.shutdown();
    }

    pub fn poll_clash(&mut self, ctx: &egui::Context, sleeping: bool) {
        self.clash.poll_core(ctx);
        self.clash.poll_async_ops(ctx);
        if !sleeping {
            self.clash.maybe_auto_update(ctx);
        }
        if self.clash.core_busy() { ctx.request_repaint_after(Duration::from_millis(120)); }
        if let Some(service) = &self.clash.service {
            service.set_sleeping(sleeping);
            while let Ok(mut snapshot) = service.rx.try_recv() {
                snapshot.delays = std::mem::take(&mut self.clash.snapshot.delays);
                self.clash.snapshot = snapshot;
                if !self.clash.core_busy() { self.clash.local_message = None; }
            }
            if let Ok(result) = service.delay_rx.try_recv() {
                self.clash.testing = false;
                self.clash.snapshot.delays.extend(result.states);
                if let Some(error) = result.error { self.clash.local_message = Some(error); }
            }
            ctx.request_repaint_after(if self.clash.testing { Duration::from_millis(120) } else { Duration::from_secs(1) });
        }
    }

    pub(crate) fn page_clash(&mut self, c: &Card, _env: &Env, _cmds: &mut Vec<Cmd>) {
        if c.live {
            self.clash.initialize_if_needed(c.ui.ctx());
            self.poll_clash(c.ui.ctx(), false);
            self.clash.focused = false;
        }

        let header = c.shifted(-self.header_music_shift(), 0.0);
        let in_clash_settings = self.settings_open && self.settings_tab == crate::extras::SETTINGS_TAB_CLASH;
        if button(&header, 309.0, 6.0, 38.0, "管理", "settings", true, in_clash_settings) {
            self.settings_tab = crate::extras::SETTINGS_TAB_CLASH;
            self.open_settings();
        }

        // 展开宽度为 PAGE_W (560px)，围绕标准 PW (419px) 居中对称扩展。
        let content_x = -(PAGE_W - crate::app::PW) * 0.5 + 24.0;
        let content_w = PAGE_W - 48.0;

        // 顶部双快捷开关：系统代理 + TUN 虚拟网卡
        let port = self.clash.current_port();
        if c.live {
            self.clash.system_proxy.poll(c.ui.ctx(), port);
        }
        let sp_on = self.clash.system_proxy_enabled();
        let tun_on = self.clash.tun_running();
        let sp_label = if sp_on {
            format!("系统代理: 开 (:{port})")
        } else {
            "系统代理: 关".into()
        };
        let tun_label = if tun_on { "虚拟网卡: 开" } else { "虚拟网卡: 关" };
        let half_w = (content_w - 8.0) * 0.5;
        if button(
            c,
            content_x,
            35.0,
            half_w,
            &sp_label,
            "system-proxy",
            c.live && !self.clash.core_busy() && self.clash.system_proxy.pending.is_none(),
            sp_on,
        ) {
            self.clash.toggle_system_proxy(c.ui.ctx());
        }
        if button(
            c,
            content_x + half_w + 8.0,
            35.0,
            half_w,
            tun_label,
            "tun-toggle",
            c.live && !self.clash.is_op_busy(),
            tun_on,
        ) {
            self.clash.toggle_tun(c.ui.ctx());
        }

        let body = c.shifted(0.0, 32.0);
        let c = &body;
        let can_refresh = (!self.clash.is_op_busy() && self.clash.has_active_remote_profile())
            || (!self.clash.snapshot.busy && self.clash.service.is_some());
        if button(
            c,
            content_x + content_w - 166.0,
            262.0,
            50.0,
            "刷新",
            "refresh",
            can_refresh,
            false,
        ) {
            self.clash.refresh_and_update(c.ui.ctx());
        }

        self.clash_controls(c, content_x, content_w);

        let fallback = if self.clash.snapshot.connected {
            self.clash
                .profiles
                .active_meta()
                .map(|m| format!("当前订阅：{}", m.name))
                .unwrap_or_else(|| "内置 Mihomo 运行中".into())
        } else {
            "点击右上角「管理」导入订阅即可启用内置内核".into()
        };
        let message = self.clash.status_banner().unwrap_or(&fallback).to_owned();
        c.text(
            content_x,
            306.0,
            &c.fit(&message, 10.0, W::Regular, content_w),
            10.0,
            W::Regular,
            if self.clash.snapshot.connected {
                theme::DIM
            } else {
                theme::ORANGE
            },
            H::Left,
        );
        c.hit(content_x, 291.0, content_w, 24.0, "clash-status").on_hover_text(message);
    }

    fn clash_controls(&mut self, c: &Card, content_x: f32, content_w: f32) {
        let snapshot = self.clash.snapshot.clone();
        c.circle(
            content_x + 4.0,
            46.0,
            3.0,
            if snapshot.connected { theme::GREEN } else { theme::GRAY },
        );
        c.text(
            content_x + 14.0,
            50.0,
            &c.fit(
                &format!(
                    "{} · {} 个连接",
                    if snapshot.connected {
                        snapshot.version.as_str()
                    } else {
                        "内核未启动"
                    },
                    snapshot.connections
                ),
                10.5,
                W::Semibold,
                250.0,
            ),
            10.5,
            W::Semibold,
            theme::WHITE,
            H::Left,
        );
        let rates = format!("↑ {}/s  ↓ {}/s", bytes(snapshot.upload_rate), bytes(snapshot.download_rate));
        c.text(
            content_x + content_w,
            50.0,
            &c.fit(&rates, 10.0, W::Regular, 220.0),
            10.0,
            W::Regular,
            theme::DIM,
            H::Right,
        );

        let enabled = snapshot.connected && !snapshot.busy && !self.clash.core_busy();
        let mode_w = (content_w - 16.0) / 3.0;
        for (i, (mode, label)) in [("rule", "规则"), ("global", "全局"), ("direct", "直连")]
            .into_iter()
            .enumerate()
        {
            if button(
                c,
                content_x + i as f32 * (mode_w + 8.0),
                62.0,
                mode_w,
                label,
                mode,
                enabled,
                snapshot.mode == mode,
            ) {
                self.clash.set_mode(mode);
            }
        }

        if snapshot.groups.is_empty() {
            let mid = content_x + content_w * 0.5;
            c.text(mid, 152.0, "内置 Mihomo 就绪", 13.5, W::Semibold, theme::WHITE, H::Center);
            if self.clash.profiles.profiles.is_empty() {
                if button(c, mid - 75.0, 174.0, 150.0, "导入订阅", "open-import", true, true) {
                    self.clash.manager_tab = ManagerTab::Profiles;
                    self.settings_tab = crate::extras::SETTINGS_TAB_CLASH;
                    self.open_settings();
                }
            } else if button(c, mid - 75.0, 174.0, 150.0, "启动内置内核", "start-core", !self.clash.is_op_busy(), true) {
                self.clash.restart_core(c.ui.ctx());
            }
            return;
        }

        let current = self.clash.selected_group_index(&snapshot.groups);
        let group = &snapshot.groups[current];
        let test_btn_w = 56.0;
        let right_arrow_x = content_x + content_w - test_btn_w - 6.0 - 26.0;
        let group_center = (content_x + 26.0 + right_arrow_x) * 0.5;
        c.text(
            group_center,
            112.0,
            &c.fit(&format!("{} · {}", group.name, group.now), 11.5, W::Semibold, (right_arrow_x - content_x - 36.0).max(120.0)),
            11.5,
            W::Semibold,
            theme::WHITE,
            H::Center,
        );
        for (x, next, label) in [(content_x, false, "‹"), (right_arrow_x, true, "›")] {
            if button(c, x, 94.0, 26.0, label, ("group", next), snapshot.groups.len() > 1, false) {
                let next_idx = (current + if next { 1 } else { snapshot.groups.len() - 1 }) % snapshot.groups.len();
                self.clash.select_group_name(snapshot.groups[next_idx].name.clone());
            }
        }
        if button(
            c,
            content_x + content_w - test_btn_w,
            94.0,
            test_btn_w,
            "测速",
            "test-group",
            snapshot.connected && !self.clash.core_busy() && !self.clash.is_testing(),
            false,
        ) {
            self.clash.test_delay(DelayTarget::Group(group.name.clone()), group.options.clone());
        }

        // 4 列 × 3 行 节点网格（每页 12 个节点）
        let pages = group.options.len().div_ceil(NODES_PER_PAGE).max(1);
        self.clash.offset = self.clash.offset.min(pages - 1);
        let gap_x = 6.0;
        let gap_y = 6.0;
        let cell_w = (content_w - gap_x * (GRID_COLS as f32 - 1.0)) / GRID_COLS as f32;
        let cell_h = 38.0;
        let grid_top = 126.0;
        let now_t = c.ui.ctx().input(|i| i.time);
        let mut any_testing = false;

        for (i, node) in group
            .options
            .iter()
            .skip(self.clash.offset * NODES_PER_PAGE)
            .take(NODES_PER_PAGE)
            .enumerate()
        {
            let col = i % GRID_COLS;
            let row = i / GRID_COLS;
            let x = content_x + col as f32 * (cell_w + gap_x);
            let y = grid_top + row as f32 * (cell_h + gap_y);
            let selected = *node == group.now;

            let resp = c.hit(x, y, cell_w, cell_h, ("clash", "node", &group.name, node));
            let fill = if selected {
                Color32::from_rgb(31, 80, 110)
            } else {
                Color32::from_white_alpha(if enabled && resp.hovered() { 30 } else { 15 })
            };
            c.fill(x, y, cell_w, cell_h, 7.0, fill);
            if enabled && resp.clicked() {
                self.clash.send_command(Command::Select {
                    group: group.name.clone(),
                    proxy: node.clone(),
                });
            }
            resp.on_hover_text(node);

            if selected {
                c.circle(x + 9.5, y + 13.0, 2.8, theme::WHITE);
            } else {
                c.ring(x + 9.5, y + 13.0, 2.8, 1.0, theme::DIM);
            }
            let name_label = c.fit(node, 10.5, W::Semibold, cell_w - 22.0);
            c.text(
                x + 17.0,
                y + 16.5,
                &name_label,
                10.5,
                W::Semibold,
                if enabled { theme::WHITE } else { theme::GRAY },
                H::Left,
            );

            match snapshot.delays.get(node) {
                Some(DelayState::Testing) => {
                    any_testing = true;
                    draw_spinner(c, x + cell_w - 13.0, y + 29.0, 4.5, now_t);
                    c.text(x + 17.0, y + 32.0, "测速中", 9.0, W::Regular, Color32::from_rgb(130, 200, 255), H::Left);
                }
                Some(DelayState::Ms(ms)) => {
                    let color = if *ms < 150 {
                        theme::GREEN
                    } else if *ms < 400 {
                        theme::ORANGE
                    } else {
                        Color32::from_rgb(235, 87, 87)
                    };
                    c.text(x + cell_w - 7.0, y + 32.0, &format!("{ms} ms"), 9.0, W::Semibold, color, H::Right);
                }
                Some(DelayState::Timeout) => {
                    c.text(x + cell_w - 7.0, y + 32.0, "超时", 9.0, W::Semibold, Color32::from_rgb(235, 87, 87), H::Right);
                }
                _ => {
                    c.text(x + cell_w - 7.0, y + 32.0, "--", 9.0, W::Regular, theme::DIM, H::Right);
                }
            }
        }

        if any_testing && c.live {
            c.ui.ctx().request_repaint();
        }

        c.text(
            content_x,
            280.0,
            &c.fit(
                &format!("累计 ↑ {}  ↓ {}", bytes(snapshot.upload_total), bytes(snapshot.download_total)),
                9.5,
                W::Regular,
                260.0,
            ),
            9.5,
            W::Regular,
            theme::DIM,
            H::Left,
        );
        let prev_x = content_x + content_w - 108.0;
        let next_x = content_x + content_w - 26.0;
        c.text(
            (prev_x + 26.0 + next_x) * 0.5,
            280.0,
            &format!("{} / {pages}", self.clash.offset + 1),
            10.0,
            W::Regular,
            theme::DIM,
            H::Center,
        );
        for (x, next, label) in [(prev_x, false, "‹"), (next_x, true, "›")] {
            if button(c, x, 262.0, 26.0, label, ("nodes-page", next), pages > 1, false) {
                self.clash.offset = (self.clash.offset + if next { 1 } else { pages - 1 }) % pages;
            }
        }
    }
}

pub(crate) fn profile_auto_update_due(meta: &ProfileMeta, interval_hours: u32, now_unix: i64) -> bool {
    if interval_hours == 0 || meta.url.is_none() {
        return false;
    }
    now_unix.saturating_sub(meta.updated_at) >= i64::from(interval_hours) * 3600
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_auto_update_due_respects_interval_and_remote_url() {
        let local = ProfileMeta {
            id: "local".into(),
            name: "Local".into(),
            url: None,
            updated_at: 0,
            usage: None,
        };
        assert!(!profile_auto_update_due(&local, 24, 100_000));

        let remote = ProfileMeta {
            id: "remote".into(),
            name: "Remote".into(),
            url: Some("https://example.com/sub".into()),
            updated_at: 10_000,
            usage: None,
        };
        assert!(!profile_auto_update_due(&remote, 0, 10_000 + 24 * 3600));
        assert!(!profile_auto_update_due(&remote, 24, 10_000 + 24 * 3600 - 1));
        assert!(profile_auto_update_due(&remote, 24, 10_000 + 24 * 3600));
    }

    #[test]
    fn clash_default_does_not_connect_or_read_configuration() {
        let state = State::default();
        assert!(state.service.is_none());
        assert!(!state.initialized);
        assert!(!state.manager_open);
    }

    #[test]
    fn clash_module_reset_keeps_tray_pointed_at_new_runtime() {
        let mut state = State::default();
        let tray = Arc::clone(&state.tray_runtime);
        let old = Arc::clone(&state.runtime);
        state.reset_module();
        assert!(old.closing.load(Ordering::Acquire));
        assert!(!state.runtime.closing.load(Ordering::Acquire));
        assert!(!Arc::ptr_eq(&old, &state.runtime));
        assert!(Arc::ptr_eq(&tray.lock().unwrap(), &state.runtime));
    }

    #[test]
    fn clash_traffic_units_are_readable() {
        assert_eq!(bytes(0), "0 B");
        assert_eq!(bytes(1024), "1.0 KB");
        assert_eq!(bytes(1024 * 1024), "1.0 MB");
    }
}
