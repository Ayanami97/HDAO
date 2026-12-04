//! HDAO 内置 Mihomo 代理信息岛卡片与状态调度。
use crate::{
    app::{App, Cmd, Env, CLASH_PAGE},
    clash::{self, Command, Config, DelayState, Snapshot},
    clash_core::CoreManager,
    clash_profiles::{clash_home_dir, ProfileMeta, ProfileStore},
    paint::{Card, H},
    theme::{self, W},
};
use crate::clash::system_proxy::{self, Toggle};
use eframe::egui::{self, Color32};
use std::{
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant},
};

pub(crate) const PAGE_H: f32 = 304.0;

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

pub(crate) struct State {
    pub(crate) core: CoreManager,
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
    pub focused: bool,
    group: Option<String>,
    offset: usize,
    local_message: Option<String>,
    system_proxy: ProxyControl,
    pending_op: Option<mpsc::Receiver<AsyncOpOutcome>>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            core: CoreManager::default(),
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
            focused: false,
            group: None,
            offset: 0,
            local_message: None,
            system_proxy: ProxyControl::default(),
            pending_op: None,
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
        self.core = CoreManager::new();
        self.port_input = self.core.settings().mixed_port.to_string();
        self.profiles = ProfileStore::load_in(&home);
        if self.core.settings().auto_start_core && self.profiles.active_yaml_path(&home).is_some() {
            self.restart_core(ctx);
        }
    }

    pub(crate) fn is_op_busy(&self) -> bool {
        self.pending_op.is_some()
    }

    pub(crate) fn set_message(&mut self, msg: String) {
        self.local_message = Some(msg);
    }

    pub(crate) fn status_banner(&self) -> Option<&str> {
        self.local_message
            .as_deref()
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
        let port = self.core.settings().mixed_port;
        let target = !self.system_proxy_enabled();
        self.system_proxy.operation_error = None;
        self.system_proxy.request(ctx, port, Some(target));
        let mut settings = self.core.settings().clone();
        settings.system_proxy_enabled = target;
        let _ = self.core.save_settings(settings);
    }

    pub(crate) fn toggle_tun(&mut self, ctx: &egui::Context) {
        let mut settings = self.core.settings().clone();
        settings.tun_enabled = !settings.tun_enabled;
        if let Err(e) = self.core.save_settings(settings) {
            self.local_message = Some(e);
            return;
        }
        self.restart_core(ctx);
    }

    pub(crate) fn set_mode(&mut self, mode: &str) {
        let mut settings = self.core.settings().clone();
        settings.mode = mode.to_owned();
        let _ = self.core.save_settings(settings);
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

    pub(crate) fn restart_core(&mut self, ctx: &egui::Context) {
        let home = clash_home_dir();
        let Some(yaml_path) = self.profiles.active_yaml_path(&home) else {
            self.local_message = Some("请先导入订阅或本地 YAML 配置".into());
            return;
        };
        match self.core.start_or_reload(&yaml_path) {
            Ok(ep) => {
                self.service = Some(clash::Service::start(Config {
                    endpoint: ep.endpoint,
                    secret: ep.secret,
                }));
                self.snapshot = Snapshot {
                    busy: true,
                    tun_enabled: ep.tun_enabled,
                    ..Default::default()
                };
                self.local_message = Some("内置 Mihomo 内核已启动".into());
                self.system_proxy.request(ctx, ep.mixed_port, None);
            }
            Err(e) => {
                self.service = None;
                self.snapshot.connected = false;
                self.snapshot.busy = false;
                self.local_message = Some(e);
            }
        }
    }

    pub(crate) fn stop_core(&mut self) {
        let port = self.core.settings().mixed_port;
        system_proxy::disable_if_owned(port);
        self.service = None;
        self.core.stop();
        self.snapshot = Snapshot::default();
        self.local_message = Some("内置 Mihomo 内核已停止".into());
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
        match self.profiles.set_active(&home, id) {
            Ok(()) => self.restart_core(ctx),
            Err(e) => self.local_message = Some(e),
        }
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
                        self.stop_core();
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
        if self.initialized {
            let port = self.core.settings().mixed_port;
            system_proxy::disable_if_owned(port);
            self.service = None;
            self.core.stop();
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
        let port = self.clash.core.settings().mixed_port;
        system_proxy::disable_if_owned(port);
        self.clash.service = None;
        self.clash.core.stop();
    }

    pub fn poll_clash(&mut self, ctx: &egui::Context, sleeping: bool) {
        self.clash.poll_async_ops(ctx);
        if let Some(service) = &self.clash.service {
            service.set_sleeping(sleeping);
            while let Ok(snapshot) = service.rx.try_recv() {
                self.clash.snapshot = snapshot;
                self.clash.local_message = None;
            }
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }

    pub(crate) fn page_clash(&mut self, c: &Card, _env: &Env, _cmds: &mut Vec<Cmd>) {
        if c.live {
            self.clash.initialize_if_needed(c.ui.ctx());
            self.poll_clash(c.ui.ctx(), false);
            self.clash.focused = false;
        }

        let header = c.shifted(-self.header_music_shift(), 0.0);
        if button(&header, 309.0, 6.0, 38.0, "管理", "settings", true, self.clash.manager_open) {
            self.clash.manager_open = !self.clash.manager_open;
        }

        // 顶部双快捷开关：系统代理 + TUN 虚拟网卡
        let port = self.clash.core.settings().mixed_port;
        if c.live {
            self.clash.system_proxy.poll(c.ui.ctx(), port);
        }
        let sp_on = self.clash.system_proxy_enabled();
        let tun_on = self.clash.core.settings().tun_enabled;
        let sp_label = if sp_on {
            format!("系统代理: 开 (:{port})")
        } else {
            "系统代理: 关".into()
        };
        let tun_label = if tun_on { "虚拟网卡: 开" } else { "虚拟网卡: 关" };
        if button(
            c,
            44.0,
            35.0,
            162.0,
            &sp_label,
            "system-proxy",
            c.live && self.clash.system_proxy.pending.is_none(),
            sp_on,
        ) {
            self.clash.toggle_system_proxy(c.ui.ctx());
        }
        if button(
            c,
            213.0,
            35.0,
            162.0,
            tun_label,
            "tun-toggle",
            c.live && !self.clash.is_op_busy(),
            tun_on,
        ) {
            self.clash.toggle_tun(c.ui.ctx());
        }

        let body = c.shifted(0.0, 32.0);
        let c = &body;
        if button(
            c,
            224.0,
            221.0,
            50.0,
            "刷新",
            "refresh",
            !self.clash.snapshot.busy && self.clash.service.is_some(),
            false,
        ) {
            self.clash.send_command(Command::Refresh);
        }

        self.clash_controls(c);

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
            44.0,
            260.0,
            &c.fit(&message, 10.0, W::Regular, 331.0),
            10.0,
            W::Regular,
            if self.clash.snapshot.connected {
                theme::DIM
            } else {
                theme::ORANGE
            },
            H::Left,
        );
        c.hit(44.0, 245.0, 331.0, 24.0, "clash-status").on_hover_text(message);
    }

    fn clash_controls(&mut self, c: &Card) {
        let snapshot = self.clash.snapshot.clone();
        c.circle(
            48.0,
            48.0,
            3.0,
            if snapshot.connected { theme::GREEN } else { theme::GRAY },
        );
        c.text(
            58.0,
            52.0,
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
                160.0,
            ),
            10.5,
            W::Semibold,
            theme::WHITE,
            H::Left,
        );
        let rates = format!("↑ {}/s  ↓ {}/s", bytes(snapshot.upload_rate), bytes(snapshot.download_rate));
        c.text(
            375.0,
            52.0,
            &c.fit(&rates, 10.0, W::Regular, 173.0),
            10.0,
            W::Regular,
            theme::DIM,
            H::Right,
        );

        let enabled = snapshot.connected && !snapshot.busy;
        for (i, (mode, label)) in [("rule", "规则"), ("global", "全局"), ("direct", "直连")]
            .into_iter()
            .enumerate()
        {
            if button(c, 44.0 + i as f32 * 112.0, 67.0, 107.0, label, mode, enabled, snapshot.mode == mode) {
                self.clash.set_mode(mode);
            }
        }

        if snapshot.groups.is_empty() {
            c.text(209.5, 134.0, "内置 Mihomo 就绪", 13.0, W::Semibold, theme::WHITE, H::Center);
            if self.clash.profiles.profiles.is_empty() {
                if button(c, 134.0, 154.0, 150.0, "导入订阅", "open-import", true, true) {
                    self.clash.manager_tab = ManagerTab::Profiles;
                    self.clash.manager_open = true;
                }
            } else if button(c, 134.0, 154.0, 150.0, "启动内置内核", "start-core", true, true) {
                self.clash.restart_core(c.ui.ctx());
            }
            return;
        }

        let current = self.clash.selected_group_index(&snapshot.groups);
        let group = &snapshot.groups[current];
        c.text(
            188.0,
            119.0,
            &c.fit(&group.name, 11.5, W::Semibold, 185.0),
            11.5,
            W::Semibold,
            theme::WHITE,
            H::Center,
        );
        for (x, next, label) in [(44.0, false, "‹"), (292.0, true, "›")] {
            if button(c, x, 101.0, 26.0, label, ("group", next), snapshot.groups.len() > 1, false) {
                let next_idx = (current + if next { 1 } else { snapshot.groups.len() - 1 }) % snapshot.groups.len();
                self.clash.select_group_name(snapshot.groups[next_idx].name.clone());
            }
        }
        if button(c, 323.0, 101.0, 52.0, "测速", "test-group", enabled, false) {
            let url = self.clash.core.settings().delay_test_url.clone();
            self.clash.send_command(Command::TestGroup {
                group: group.name.clone(),
                url,
            });
        }

        let pages = group.options.len().div_ceil(3).max(1);
        self.clash.offset = self.clash.offset.min(pages - 1);
        for (i, node) in group.options.iter().skip(self.clash.offset * 3).take(3).enumerate() {
            let selected = *node == group.now;
            let label = c.fit(node, 11.0, W::Semibold, 235.0);
            let y = 132.0 + i as f32 * 31.0;
            if button(c, 44.0, y, 331.0, &label, ("node", &group.name, node), enabled, selected) {
                self.clash.send_command(Command::Select {
                    group: group.name.clone(),
                    proxy: node.clone(),
                });
            }
            if selected {
                c.circle(59.0, y + 12.5, 3.0, theme::WHITE);
            } else {
                c.ring(59.0, y + 12.5, 3.0, 1.0, theme::DIM);
            }
            if let Some(delay) = snapshot.delays.get(node) {
                let (text, color) = match delay {
                    DelayState::Ms(ms) if *ms < 150 => (format!("{ms}ms"), theme::GREEN),
                    DelayState::Ms(ms) if *ms < 400 => (format!("{ms}ms"), theme::ORANGE),
                    DelayState::Ms(ms) => (format!("{ms}ms"), Color32::from_rgb(235, 87, 87)),
                    DelayState::Testing => ("…".into(), theme::DIM),
                    DelayState::Timeout => ("超时".into(), Color32::from_rgb(235, 87, 87)),
                    DelayState::Untested => (String::new(), theme::DIM),
                };
                if !text.is_empty() {
                    c.text(367.0, y + 16.5, &text, 9.5, W::Semibold, color, H::Right);
                }
            }
        }

        c.text(
            44.0,
            239.0,
            &c.fit(
                &format!("累计 ↑ {}  ↓ {}", bytes(snapshot.upload_total), bytes(snapshot.download_total)),
                9.5,
                W::Regular,
                172.0,
            ),
            9.5,
            W::Regular,
            theme::DIM,
            H::Left,
        );
        c.text(
            322.0,
            239.0,
            &format!("{} / {pages}", self.clash.offset + 1),
            10.0,
            W::Regular,
            theme::DIM,
            H::Center,
        );
        for (x, next, label) in [(284.0, false, "‹"), (349.0, true, "›")] {
            if button(c, x, 221.0, 26.0, label, ("nodes-page", next), pages > 1, false) {
                self.clash.offset = (self.clash.offset + if next { 1 } else { pages - 1 }) % pages;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clash_default_does_not_connect_or_read_configuration() {
        let state = State::default();
        assert!(state.service.is_none());
        assert!(!state.initialized);
        assert!(!state.manager_open);
    }

    #[test]
    fn clash_traffic_units_are_readable() {
        assert_eq!(bytes(0), "0 B");
        assert_eq!(bytes(1024), "1.0 KB");
        assert_eq!(bytes(1024 * 1024), "1.0 MB");
    }
}
