//! HDAO 独立代理管理窗口（订阅导入、代理与测速、网络与 TUN、连接与日志）。
use crate::{
    app::App,
    clash::{Command, DelayState},
    clash_ui::{bytes, ManagerTab},
};
use eframe::egui::{self, Color32, RichText};

fn delay_badge(delay: Option<DelayState>) -> (String, Color32) {
    match delay {
        Some(DelayState::Ms(ms)) if ms < 150 => (format!("{ms} ms"), Color32::from_rgb(76, 195, 118)),
        Some(DelayState::Ms(ms)) if ms < 400 => (format!("{ms} ms"), Color32::from_rgb(245, 166, 35)),
        Some(DelayState::Ms(ms)) => (format!("{ms} ms"), Color32::from_rgb(235, 87, 87)),
        Some(DelayState::Testing) => ("测速中…".into(), Color32::from_rgb(130, 180, 255)),
        Some(DelayState::Timeout) => ("超时".into(), Color32::from_rgb(235, 87, 87)),
        _ => ("测速".into(), Color32::from_gray(150)),
    }
}

fn format_timestamp(ts: i64) -> String {
    if ts <= 0 {
        return "未知".into();
    }
    chrono::DateTime::from_timestamp(ts, 0)
        .map(|dt| dt.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|| "未知".into())
}

impl App {
    pub fn clash_manager_ui(&mut self, ctx: &egui::Context) {
        if !self.clash.manager_open {
            return;
        }
        self.clash.initialize_if_needed(ctx);
        let id = egui::ViewportId::from_hash_of("hdao-clash-manager");
        let builder = egui::ViewportBuilder::default()
            .with_title("HDAO 代理管理")
            .with_inner_size([860.0, 620.0])
            .with_min_inner_size([680.0, 480.0]);

        ctx.show_viewport_immediate(id, builder, |ctx, _| {
            if ctx.input(|i| i.viewport().close_requested()) {
                self.clash.manager_open = false;
                return;
            }
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.heading("HDAO 代理中心");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let running = self.clash.snapshot.connected;
                        let status_text = if running {
                            format!("● 运行中 · {}", self.clash.snapshot.version)
                        } else {
                            "○ 内核未运行".into()
                        };
                        let color = if running {
                            Color32::from_rgb(76, 195, 118)
                        } else {
                            Color32::from_gray(150)
                        };
                        ui.label(RichText::new(status_text).color(color).strong());
                    });
                });
                ui.separator();

                ui.horizontal(|ui| {
                    for (tab, label) in [
                        (ManagerTab::Profiles, "订阅管理"),
                        (ManagerTab::Proxies, "代理与测速"),
                        (ManagerTab::Network, "网络与 TUN"),
                        (ManagerTab::Connections, "连接与日志"),
                    ] {
                        let selected = self.clash.manager_tab == tab;
                        if ui.selectable_label(selected, RichText::new(label).size(14.0)).clicked() {
                            self.clash.manager_tab = tab;
                        }
                    }
                });
                ui.separator();

                if let Some(msg) = self.clash.status_banner() {
                    let is_err = msg.contains("失败") || msg.contains("无法") || msg.contains("超时") || msg.contains("未通过");
                    let color = if is_err { Color32::from_rgb(245, 130, 80) } else { Color32::from_rgb(120, 190, 255) };
                    ui.label(RichText::new(msg).color(color));
                    ui.add_space(4.0);
                }

                match self.clash.manager_tab {
                    ManagerTab::Profiles => self.draw_profiles_tab(ui),
                    ManagerTab::Proxies => self.draw_proxies_tab(ui),
                    ManagerTab::Network => self.draw_network_tab(ui),
                    ManagerTab::Connections => self.draw_connections_tab(ui),
                }
            });
        });
    }

    fn draw_profiles_tab(&mut self, ui: &mut egui::Ui) {
        let busy = self.clash.is_op_busy();
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.label(RichText::new("导入订阅链接").strong());
            ui.horizontal(|ui| {
                ui.label("链接：");
                ui.add(
                    egui::TextEdit::singleline(&mut self.clash.url_input)
                        .hint_text("https://example.com/subscribe?token=...")
                        .desired_width(420.0),
                );
                ui.label("名称：");
                ui.add(
                    egui::TextEdit::singleline(&mut self.clash.name_input)
                        .hint_text("可选")
                        .desired_width(110.0),
                );
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(!busy && !self.clash.url_input.trim().is_empty(), egui::Button::new("导入订阅并启动"))
                    .clicked()
                {
                    let url = self.clash.url_input.trim().to_owned();
                    let name = self.clash.name_input.trim().to_owned();
                    let name_opt = (!name.is_empty()).then_some(name);
                    self.clash.spawn_import_url(ui.ctx(), url, name_opt);
                }
                if ui.add_enabled(!busy, egui::Button::new("从本地 YAML 导入…")).clicked() {
                    #[cfg(windows)]
                    match crate::system::pick_files_for("选择 Clash 配置文件（.yaml / .yml）", false) {
                        Ok(files) => {
                            if let Some(path) = files.into_iter().next() {
                                self.clash.import_local_path(ui.ctx(), path);
                            }
                        }
                        Err(_) => {
                            self.clash.set_message("打开文件选择器失败".into());
                        }
                    }
                }
            });
        });

        ui.add_space(10.0);
        ui.label(RichText::new(format!("已保存的订阅（{}）", self.clash.profiles.profiles.len())).strong());
        ui.add_space(4.0);

        let profiles = self.clash.profiles.profiles.clone();
        let active_id = self.clash.profiles.active_id.clone();

        if profiles.is_empty() {
            ui.label(RichText::new("还没有导入任何订阅。粘贴上方订阅链接或选择本地 YAML 文件即可一键启用内置 Mihomo 内核。").color(Color32::from_gray(160)));
            return;
        }

        let mut switch_to = None;
        let mut update_id = None;
        let mut delete_id = None;

        egui::ScrollArea::vertical().show(ui, |ui| {
            for profile in &profiles {
                let is_active = active_id.as_deref() == Some(profile.id.as_str());
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&profile.name).strong().size(14.0));
                        if is_active {
                            ui.label(RichText::new(" [使用中]").color(Color32::from_rgb(76, 195, 118)).strong());
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.add_enabled(!busy, egui::Button::new("删除")).clicked() {
                                delete_id = Some(profile.id.clone());
                            }
                            if profile.url.is_some() && ui.add_enabled(!busy, egui::Button::new("更新")).clicked() {
                                update_id = Some(profile.id.clone());
                            }
                            if !is_active && ui.add_enabled(!busy, egui::Button::new("启用")).clicked() {
                                switch_to = Some(profile.id.clone());
                            }
                        });
                    });
                    if let Some(url) = &profile.url {
                        ui.label(RichText::new(url).small().color(Color32::from_gray(150)));
                    } else {
                        ui.label(RichText::new("本地导入配置").small().color(Color32::from_gray(150)));
                    }
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("更新于：{}", format_timestamp(profile.updated_at))).small());
                        if let Some(usage) = &profile.usage {
                            let used = usage.upload.saturating_add(usage.download);
                            let usage_text = if usage.total > 0 {
                                format!("流量：{} / {}", bytes(used), bytes(usage.total))
                            } else {
                                format!("已用：{}", bytes(used))
                            };
                            ui.separator();
                            ui.label(RichText::new(usage_text).small());
                            if let Some(exp) = usage.expire {
                                ui.separator();
                                ui.label(RichText::new(format!("到期：{}", format_timestamp(exp))).small());
                            }
                        }
                    });
                });
                ui.add_space(4.0);
            }
        });

        if let Some(id) = switch_to {
            self.clash.switch_profile(ui.ctx(), &id);
        } else if let Some(id) = update_id {
            self.clash.spawn_update_profile(ui.ctx(), id);
        } else if let Some(id) = delete_id {
            self.clash.delete_profile(ui.ctx(), &id);
        }
    }

    fn draw_proxies_tab(&mut self, ui: &mut egui::Ui) {
        let snapshot = self.clash.snapshot.clone();
        let enabled = snapshot.connected && !snapshot.busy;

        ui.horizontal(|ui| {
            ui.label("运行模式：");
            for (mode, label) in [("rule", "规则"), ("global", "全局"), ("direct", "直连")] {
                if ui
                    .add_enabled(enabled, egui::SelectableLabel::new(snapshot.mode == mode, label))
                    .clicked()
                {
                    self.clash.set_mode(mode);
                }
            }
            ui.separator();
            ui.checkbox(&mut self.clash.sort_by_delay, "按延迟排序");
        });
        ui.add_space(6.0);

        if snapshot.groups.is_empty() {
            ui.label(RichText::new("内核尚未连接或当前订阅没有可切换的代理组。").color(Color32::from_gray(160)));
            return;
        }

        let current_idx = self
            .clash
            .selected_group_index(&snapshot.groups);
        let active_group = snapshot.groups[current_idx].clone();

        ui.horizontal_wrapped(|ui| {
            for g in &snapshot.groups {
                let selected = g.name == active_group.name;
                if ui.selectable_label(selected, &g.name).clicked() {
                    self.clash.select_group_name(g.name.clone());
                }
            }
        });
        ui.separator();

        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("当前组：{}（当前节点：{}）", active_group.name, active_group.now)).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(enabled, egui::Button::new("一键测速")).clicked() {
                    let url = self.clash.core.settings().delay_test_url.clone();
                    self.clash.send_command(Command::TestGroup {
                        group: active_group.name.clone(),
                        url,
                    });
                }
                if ui.add_enabled(enabled, egui::Button::new("刷新")).clicked() {
                    self.clash.send_command(Command::Refresh);
                }
            });
        });
        ui.add_space(6.0);

        let mut nodes = active_group.options.clone();
        if self.clash.sort_by_delay {
            nodes.sort_by_key(|name| match snapshot.delays.get(name) {
                Some(DelayState::Ms(ms)) => (0, *ms),
                Some(DelayState::Testing) => (1, u32::MAX),
                None | Some(DelayState::Untested) => (2, u32::MAX),
                Some(DelayState::Timeout) => (3, u32::MAX),
            });
        }

        egui::ScrollArea::vertical().show(ui, |ui| {
            for node in &nodes {
                let is_now = *node == active_group.now;
                let delay = snapshot.delays.get(node).copied();
                let (badge_text, badge_color) = delay_badge(delay);
                ui.horizontal(|ui| {
                    let prefix = if is_now { "● " } else { "○ " };
                    let label = format!("{prefix}{node}");
                    if ui
                        .add_enabled(
                            enabled,
                            egui::SelectableLabel::new(is_now, RichText::new(label).size(13.0)),
                        )
                        .clicked()
                    {
                        self.clash.send_command(Command::Select {
                            group: active_group.name.clone(),
                            proxy: node.clone(),
                        });
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if matches!(delay, Some(DelayState::Testing)) {
                            ui.add(egui::Spinner::new().size(14.0));
                        } else if ui
                            .add_enabled(
                                enabled,
                                egui::Button::new(RichText::new(badge_text).color(badge_color).small()),
                            )
                            .clicked()
                        {
                            let url = self.clash.core.settings().delay_test_url.clone();
                            self.clash.send_command(Command::TestProxy {
                                proxy: node.clone(),
                                url,
                            });
                        }
                    });
                });
            }
        });
    }

    fn draw_network_tab(&mut self, ui: &mut egui::Ui) {
        let busy = self.clash.is_op_busy();
        let mut settings = self.clash.core.settings().clone();
        let elevated = crate::clash_core::CoreManager::is_elevated();

        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.label(RichText::new("代理开关").strong());
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let sp_on = self.clash.system_proxy_enabled();
                let sp_label = if sp_on { "关闭系统代理" } else { "开启系统代理" };
                if ui.add_enabled(!busy, egui::Button::new(sp_label)).clicked() {
                    self.clash.toggle_system_proxy(ui.ctx());
                }
                ui.label(format!("混合端口：127.0.0.1:{}", settings.mixed_port));
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let tun_on = settings.tun_enabled;
                let tun_label = if tun_on { "关闭 TUN 虚拟网卡" } else { "开启 TUN 虚拟网卡" };
                if ui.add_enabled(!busy, egui::Button::new(tun_label)).clicked() {
                    self.clash.toggle_tun(ui.ctx());
                }
                let perm_hint = if elevated {
                    "当前已具备管理员权限"
                } else {
                    "开启 TUN 时将弹出 Windows UAC 管理员授权"
                };
                ui.label(RichText::new(perm_hint).small().color(Color32::from_gray(160)));
            });
        });

        ui.add_space(8.0);
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.label(RichText::new("内核与端口配置").strong());
            ui.add_space(4.0);
            let mut changed = false;
            ui.horizontal(|ui| {
                ui.label("混合端口（mixed-port）：");
                if ui
                    .add(egui::TextEdit::singleline(&mut self.clash.port_input).desired_width(80.0))
                    .changed()
                {
                    if let Ok(p) = self.clash.port_input.trim().parse::<u16>() {
                        if p > 0 {
                            settings.mixed_port = p;
                            changed = true;
                        }
                    }
                }
                if ui.checkbox(&mut settings.allow_lan, "允许局域网连接").changed() {
                    changed = true;
                }
            });
            ui.horizontal(|ui| {
                ui.label("TUN 协议栈：");
                for stack in ["system", "gvisor", "mixed"] {
                    if ui.selectable_label(settings.tun_stack == stack, stack).clicked() {
                        settings.tun_stack = stack.into();
                        changed = true;
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label("测速地址：");
                if ui
                    .add(egui::TextEdit::singleline(&mut settings.delay_test_url).desired_width(360.0))
                    .changed()
                {
                    changed = true;
                }
            });
            if ui.checkbox(&mut settings.auto_start_core, "启动 HDAO 时自动启动内置内核").changed() {
                changed = true;
            }
            if changed {
                let _ = self.clash.core.save_settings(settings);
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.add_enabled(!busy, egui::Button::new("应用设置并重启内核")).clicked() {
                    self.clash.restart_core(ui.ctx());
                }
                if ui.add_enabled(!busy, egui::Button::new("停止内核")).clicked() {
                    self.clash.stop_core();
                }
            });
        });
    }

    fn draw_connections_tab(&mut self, ui: &mut egui::Ui) {
        let snap = self.clash.snapshot.clone();
        ui.horizontal(|ui| {
            ui.label(format!("活跃连接：{}", snap.connections));
            ui.separator();
            ui.label(format!("实时速率：↑ {}/s  ↓ {}/s", bytes(snap.upload_rate), bytes(snap.download_rate)));
            ui.separator();
            ui.label(format!("累计流量：↑ {}  ↓ {}", bytes(snap.upload_total), bytes(snap.download_total)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(snap.connected && !snap.busy, egui::Button::new("断开全部连接"))
                    .clicked()
                {
                    self.clash.send_command(Command::CloseAllConnections);
                }
            });
        });
        ui.separator();
        ui.label(RichText::new("内置 Mihomo 运行日志").strong());
        let logs = self.clash.core.recent_logs();
        egui::ScrollArea::vertical()
            .stick_to_bottom(true)
            .show(ui, |ui| {
                if logs.is_empty() {
                    ui.label(RichText::new("暂无日志输出").color(Color32::from_gray(150)));
                } else {
                    for line in &logs {
                        ui.label(RichText::new(line).monospace().small());
                    }
                }
            });
    }
}
