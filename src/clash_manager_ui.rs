//! HDAO 设置窗口内嵌的代理管理页（订阅管理、代理与测速、网络与 TUN、连接与日志）。
use crate::{
    app::App,
    clash::{Command, DelayState, DelayTarget},
    clash_ui::{bytes, ManagerTab},
    extras::{settings_card, settings_label, settings_segmented},
};
use eframe::egui::{self, Color32, RichText};

fn delay_badge(delay: Option<DelayState>, weak: Color32) -> (String, Color32) {
    match delay {
        Some(DelayState::Ms(ms)) if ms < 150 => (format!("{ms} ms"), Color32::from_rgb(34, 158, 84)),
        Some(DelayState::Ms(ms)) if ms < 400 => (format!("{ms} ms"), Color32::from_rgb(217, 119, 6)),
        Some(DelayState::Ms(ms)) => (format!("{ms} ms"), Color32::from_rgb(220, 53, 69)),
        Some(DelayState::Testing) => ("测速中…".into(), Color32::from_rgb(59, 130, 246)),
        Some(DelayState::Timeout) => ("超时".into(), Color32::from_rgb(220, 53, 69)),
        _ => ("测速".into(), weak),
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
    /// 保留空入口以兼容 main.rs 调用；代理管理已原生集成到「HDAO 设置 → 代理」页。
    pub fn clash_manager_ui(&mut self, _ctx: &egui::Context) {}

    pub(crate) fn clash_settings_ui(&mut self, ui: &mut egui::Ui) {
        self.clash.initialize_if_needed(ui.ctx());
        let weak = ui.visuals().weak_text_color();

        // 顶部状态栏 + 分段页签
        settings_card(ui, |ui| {
            ui.horizontal(|ui| {
                let running = self.clash.snapshot.connected;
                let (dot, status_text, color) = if running {
                    (
                        "●",
                        format!("运行中 · {} · {} 个连接", self.clash.snapshot.version, self.clash.snapshot.connections),
                        Color32::from_rgb(34, 158, 84),
                    )
                } else {
                    ("○", "内核未运行".into(), weak)
                };
                ui.label(RichText::new(dot).color(color).strong());
                ui.label(RichText::new(status_text).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let rates = format!(
                        "↑ {}/s  ↓ {}/s",
                        bytes(self.clash.snapshot.upload_rate),
                        bytes(self.clash.snapshot.download_rate)
                    );
                    ui.label(RichText::new(rates).small().color(weak));
                });
            });
            ui.add_space(8.0);
            settings_segmented(
                ui,
                &mut self.clash.manager_tab,
                &[
                    (ManagerTab::Profiles, "订阅管理"),
                    (ManagerTab::Proxies, "代理与测速"),
                    (ManagerTab::Network, "网络与 TUN"),
                    (ManagerTab::Connections, "连接与日志"),
                ],
                96.0,
            );
        });

        if let Some(msg) = self.clash.status_banner() {
            let is_err = msg.contains("失败") || msg.contains("无法") || msg.contains("超时") || msg.contains("未通过");
            let color = if is_err {
                Color32::from_rgb(220, 53, 69)
            } else {
                Color32::from_rgb(37, 99, 235)
            };
            ui.add_space(6.0);
            ui.label(RichText::new(msg).color(color));
        }

        ui.add_space(6.0);
        match self.clash.manager_tab {
            ManagerTab::Profiles => self.draw_profiles_tab(ui),
            ManagerTab::Proxies => self.draw_proxies_tab(ui),
            ManagerTab::Network => self.draw_network_tab(ui),
            ManagerTab::Connections => self.draw_connections_tab(ui),
        }
    }

    fn draw_profiles_tab(&mut self, ui: &mut egui::Ui) {
        let busy = self.clash.is_op_busy();
        let weak = ui.visuals().weak_text_color();

        settings_label(ui, "导入订阅");
        settings_card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("订阅链接");
                ui.add(
                    egui::TextEdit::singleline(&mut self.clash.url_input)
                        .hint_text("https://example.com/subscribe?token=...")
                        .desired_width((ui.available_width() - 150.0).max(180.0)),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut self.clash.name_input)
                        .hint_text("名称（可选）")
                        .desired_width(110.0),
                );
            });
            ui.add_space(8.0);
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

        settings_label(ui, &format!("已保存的订阅（{}）", self.clash.profiles.profiles.len()));
        let profiles = self.clash.profiles.profiles.clone();
        let active_id = self.clash.profiles.active_id.clone();

        if profiles.is_empty() {
            settings_card(ui, |ui| {
                ui.label(
                    RichText::new("还没有导入任何订阅。粘贴上方订阅链接或选择本地 YAML 文件即可一键启用内置 Mihomo 内核。")
                        .color(weak),
                );
            });
            return;
        }

        let mut switch_to = None;
        let mut update_id = None;
        let mut delete_id = None;

        for profile in &profiles {
            let is_active = active_id.as_deref() == Some(profile.id.as_str());
            settings_card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&profile.name).strong().size(14.0));
                    if is_active {
                        ui.label(RichText::new("使用中").color(Color32::from_rgb(34, 158, 84)).strong());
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
                    ui.label(RichText::new(url).small().color(weak));
                } else {
                    ui.label(RichText::new("本地导入配置").small().color(weak));
                }
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("更新于：{}", format_timestamp(profile.updated_at))).small().color(weak));
                    if let Some(usage) = &profile.usage {
                        let used = usage.upload.saturating_add(usage.download);
                        let usage_text = if usage.total > 0 {
                            format!("流量：{} / {}", bytes(used), bytes(usage.total))
                        } else {
                            format!("已用：{}", bytes(used))
                        };
                        ui.separator();
                        ui.label(RichText::new(usage_text).small().color(weak));
                        if let Some(exp) = usage.expire {
                            ui.separator();
                            ui.label(RichText::new(format!("到期：{}", format_timestamp(exp))).small().color(weak));
                        }
                    }
                });
            });
            ui.add_space(6.0);
        }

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
        let enabled = snapshot.connected && !snapshot.busy && !self.clash.core_busy();
        let can_test = snapshot.connected && !self.clash.core_busy() && !self.clash.is_testing();
        let weak = ui.visuals().weak_text_color();

        settings_card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("运行模式");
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

            if snapshot.groups.is_empty() {
                ui.add_space(6.0);
                ui.label(RichText::new("内核尚未连接或当前订阅没有可切换的代理组。").color(weak));
                return;
            }

            ui.separator();
            let current_idx = self.clash.selected_group_index(&snapshot.groups);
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
                ui.label(RichText::new(format!("{} · 当前：{}", active_group.name, active_group.now)).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add_enabled(can_test, egui::Button::new("一键测速")).clicked() {
                        self.clash.test_delay(DelayTarget::Group(active_group.name.clone()), active_group.options.clone());
                    }
                    let can_refresh = enabled || (!self.clash.is_op_busy() && self.clash.has_active_remote_profile());
                    if ui.add_enabled(can_refresh, egui::Button::new("刷新")).clicked() {
                        self.clash.refresh_and_update(ui.ctx());
                    }
                });
            });
            ui.add_space(6.0);

            ui.add(egui::TextEdit::singleline(&mut self.clash.node_filter).hint_text("搜索节点"));
            let needle = self.clash.node_filter.trim().to_lowercase();
            let mut nodes: Vec<_> = active_group.options.iter()
                .filter(|name| needle.is_empty() || name.to_lowercase().contains(&needle))
                .cloned()
                .collect();
            if self.clash.sort_by_delay {
                nodes.sort_by_key(|name| match snapshot.delays.get(name) {
                    Some(DelayState::Ms(ms)) => (0, *ms),
                    Some(DelayState::Testing) => (1, u32::MAX),
                    None | Some(DelayState::Untested) => (2, u32::MAX),
                    Some(DelayState::Timeout) => (3, u32::MAX),
                });
            }

            if nodes.is_empty() {
                ui.label("没有匹配的节点");
            }
            egui::ScrollArea::vertical().id_salt(("proxy-nodes", &active_group.name, &needle))
                .max_height(360.0).show_rows(ui, 20.0, nodes.len(), |ui, range| {
                for node in &nodes[range] {
                    let is_now = *node == active_group.now;
                    let delay = snapshot.delays.get(node).copied();
                    let (badge_text, badge_color) = delay_badge(delay, weak);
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
                                    can_test,
                                    egui::Button::new(RichText::new(badge_text).color(badge_color).small()),
                                )
                                .clicked()
                            {
                                self.clash.test_delay(DelayTarget::Proxy(node.clone()), vec![node.clone()]);
                            }
                        });
                    });
                }
            });
        });
    }

    fn draw_network_tab(&mut self, ui: &mut egui::Ui) {
        let busy = self.clash.is_op_busy();
        let weak = ui.visuals().weak_text_color();
        let mut settings = self.clash.settings().clone();
        let elevated = crate::clash_core::CoreManager::is_elevated();

        settings_label(ui, "代理开关");
        settings_card(ui, |ui| {
            ui.horizontal(|ui| {
                let sp_on = self.clash.system_proxy_enabled();
                let sp_label = if sp_on { "关闭系统代理" } else { "开启系统代理" };
                if ui.add_enabled(!busy, egui::Button::new(sp_label)).clicked() {
                    self.clash.toggle_system_proxy(ui.ctx());
                }
                ui.label(RichText::new(format!("混合端口：127.0.0.1:{}", settings.mixed_port)).color(weak));
            });
            ui.add_space(6.0);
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
                ui.label(RichText::new(perm_hint).small().color(weak));
            });
        });

        settings_label(ui, "内核与端口配置");
        settings_card(ui, |ui| {
            ui.add_enabled_ui(!busy, |ui| {
                let mut changed = false;
                ui.horizontal(|ui| {
                    ui.label("混合端口（mixed-port）");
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
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("TUN 协议栈");
                for stack in ["system", "gvisor", "mixed"] {
                    if ui.selectable_label(settings.tun_stack == stack, stack).clicked() {
                        settings.tun_stack = stack.into();
                        changed = true;
                    }
                }
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("测速地址");
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut settings.delay_test_url)
                            .desired_width((ui.available_width() - 16.0).max(200.0)),
                    )
                    .changed()
                {
                    changed = true;
                }
            });
            ui.add_space(4.0);
            if ui.checkbox(&mut settings.auto_start_core, "启动 HDAO 时自动启动内置内核").changed() {
                changed = true;
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("自动更新订阅");
                for (hours, label) in [(0, "关闭"), (6, "6 小时"), (12, "12 小时"), (24, "24 小时"), (72, "3 天")] {
                    if ui.selectable_label(settings.auto_update_interval_hours == hours, label).clicked() {
                        settings.auto_update_interval_hours = hours;
                        changed = true;
                    }
                }
            });
            if changed {
                if let Err(error) = self.clash.save_settings(settings) { self.clash.set_message(error); }
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add_enabled(!busy, egui::Button::new("应用设置并重启内核")).clicked() {
                    self.clash.restart_core(ui.ctx());
                }
                if ui.add_enabled(!busy, egui::Button::new("停止内核")).clicked() {
                    self.clash.stop_core(ui.ctx());
                }
            });
            });
        });
    }

    fn draw_connections_tab(&mut self, ui: &mut egui::Ui) {
        let snap = self.clash.snapshot.clone();
        let weak = ui.visuals().weak_text_color();

        settings_card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(format!("活跃连接：{}", snap.connections));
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
        });

        settings_label(ui, "内置 Mihomo 运行日志");
        settings_card(ui, |ui| {
            let logs = self.clash.recent_logs();
            if logs.is_empty() {
                ui.label(RichText::new("暂无日志输出").color(weak));
            } else {
                egui::ScrollArea::vertical()
                    .max_height(260.0)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for line in &logs {
                            ui.label(RichText::new(line).monospace().small());
                        }
                    });
            }
        });
    }
}
