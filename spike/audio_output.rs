//! Audio device snapshots are host input, never script-provided authority.
use super::*;
#[cfg(test)]
pub(super) use crate::audio_outputs::OutputDevice as Device;
pub(super) use crate::audio_outputs::Snapshot;

pub(super) const PERMISSION: &str = "audio.output";
pub(super) const PERMISSION_TEXT: &str = "读取此电脑可用的扬声器、耳机名称和默认输出；只有你点击插件显示的设备按钮时，才切换 Windows 默认播放设备。不会读取麦克风或录音，通信设备保持原样。";

impl Snapshot {
    pub(super) fn valid(&self) -> bool {
        let mut ids = std::collections::BTreeSet::new();
        self.devices.len() <= 128
            && self.error.as_ref().is_none_or(|error| {
                crate::plugin_status::valid_text(error, 512)
            })
            && self.devices.iter().all(|device| {
                valid_token(&device.id)
                    && ids.insert(&device.id)
                    && crate::plugin_status::valid_text(&device.name, 256)
            })
    }

    pub(super) fn contains(&self, id: &str) -> bool {
        self.error.is_none() && valid_token(id) && self.devices.iter().any(|device| device.id == id)
    }

    fn failed(error: String) -> Self {
        Self { devices: Vec::new(), error: Some(error) }
    }
}

pub(super) fn valid_token(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub(super) fn read() -> Snapshot {
    #[cfg(windows)]
    {
        match crate::audio_outputs::snapshot() {
            Ok(snapshot) if snapshot.valid() => snapshot,
            Ok(_) => Snapshot::failed("音频输出设备信息无效，请刷新重试".into()),
            Err(error) => Snapshot::failed(error),
        }
    }
    #[cfg(not(windows))]
    {
        Snapshot::failed("此系统不支持 Windows 音频输出设备".into())
    }
}

pub(super) fn select(id: &str) -> Snapshot {
    if !valid_token(id) {
        return Snapshot::failed("音频设备标识无效，请刷新后重试".into());
    }
    #[cfg(windows)]
    {
        match crate::audio_outputs::select(id) {
            Ok(snapshot) if snapshot.valid() => snapshot,
            Ok(_) => Snapshot::failed("音频设备回读信息无效，请刷新确认".into()),
            Err(error) => {
                let mut snapshot = read();
                snapshot.error = Some(error);
                snapshot
            }
        }
    }
    #[cfg(not(windows))]
    {
        Snapshot::failed("此系统不支持 Windows 音频输出设备".into())
    }
}

impl Manifest {
    pub(super) fn requests_audio_output(&self) -> bool {
        self.runtime == "js"
            && self.has_capability(PERMISSION)
            && self.has_capability("status.page")
            && self.has_capability("action")
            && self.permissions.get(PERMISSION) == Some(&Value::Bool(true))
    }
}

impl Record {
    pub(super) fn audio_output_authorized(&self) -> bool {
        self.audio_output_granted
            && self.package.as_ref().is_some_and(|package| package.manifest.requests_audio_output())
    }
}

impl LocalPlugins {
    pub(super) fn request_audio_output_permission(&self, ui: &eframe::egui::Ui, id: &str) {
        ui.data_mut(|data| {
            data.insert_temp(eframe::egui::Id::new("plugin-audio-output-permission"), id.to_owned());
        });
    }

    pub(super) fn audio_output_permission_dialog(&mut self, ui: &eframe::egui::Ui) {
        use eframe::egui;
        use crate::extras::{
            settings_apply_style, settings_hint, settings_modal_frame, settings_modal_title,
        };
        let key = egui::Id::new("plugin-audio-output-permission");
        let Some(id) = ui.data(|data| data.get_temp::<String>(key)) else {
            return;
        };
        let Some(package) = self.records.get(&id)
            .and_then(|record| record.package.as_ref())
            .filter(|package| package.manifest.requests_audio_output())
        else {
            ui.data_mut(|data| data.remove::<String>(key));
            return;
        };
        let granted = self.audio_output_permission_granted(&id);
        let mut close = false;
        let mut allow = false;
        let mut revoke = false;
        let modal = egui::Modal::new(key.with("modal"))
            .frame(settings_modal_frame(ui.ctx()))
            .backdrop_color(egui::Color32::from_black_alpha(110))
            .show(ui.ctx(), |ui| {
                ui.set_width(380.0);
                settings_apply_style(ui);
                close = settings_modal_title(ui, "音频输出权限");
                ui.add(egui::Label::new(egui::RichText::new(&package.manifest.name).strong()).wrap());
                settings_hint(ui, PERMISSION_TEXT);
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    close |= ui.button("取消").clicked();
                    if granted {
                        revoke = ui.button("撤销音频权限").clicked();
                    } else {
                        allow = ui.button("允许并启用").clicked();
                    }
                });
            });
        if allow || revoke || close || modal.should_close() {
            ui.data_mut(|data| data.remove::<String>(key));
        }
        if allow || revoke {
            let result = self.set_audio_output_permission(&id, allow)
                .and_then(|_| if allow { self.enable(&id, true) } else { Ok(()) });
            self.notice = result.err().map(|error| error.to_string()).unwrap_or_default();
            ui.ctx().request_repaint_of(egui::ViewportId::ROOT);
        }
    }

    pub(crate) fn audio_output_permission_granted(&self, id: &str) -> bool {
        self.records.get(id).is_some_and(Record::audio_output_authorized)
    }

    pub(crate) fn set_audio_output_permission(&mut self, id: &str, grant: bool) -> Result<()> {
        let mut record = self.installed(id)?;
        if !record.package.as_ref().unwrap().manifest.requests_audio_output() {
            return Err(fail("此插件未声明音频输出权限"));
        }
        #[cfg(windows)]
        if grant && record.market_revoked {
            return Err(fail("当前插件版本已撤回"));
        }
        record.audio_output_granted = grant;
        self.put(id, record)?;
        self.forget_view(id);
        Ok(())
    }

    /// Only the snapshot attached to the currently accepted plugin rendering
    /// can authorize a token. JSON returned by JavaScript cannot populate it.
    pub(crate) fn audio_output_token_authorized(&self, id: &str, token: &str) -> bool {
        self.records.get(id).is_some_and(|record| {
            #[cfg(windows)]
            if record.market_revoked {
                return false;
            }
            record.enabled
                && !record.status_page_disabled
                && record.audio_output_authorized()
                && self.audio_outputs.get(id).is_some_and(|snapshot| snapshot.contains(token))
        })
    }
}

#[cfg(test)]
#[path = "audio_output_tests.rs"]
mod tests;
