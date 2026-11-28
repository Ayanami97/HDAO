//! 米家页：只渲染后台快照，网络和凭据不进入 UI 线程。
use crate::{app::{App, Cmd, MIHOME_PAGE}, mihome::{Command, Device, Phase, Snapshot}, paint::{Card, H}, theme::{self, W}};
use eframe::egui::{self, Color32};

pub(crate) const PAGE_H: f32 = 250.0;
const ROWS: usize = 3;

#[derive(Default)]
pub(crate) struct State {
    pub snapshot: Snapshot,
    qr_texture: Option<egui::TextureHandle>,
    qr_invalid: bool,
    pub group: Option<(String, String)>,
    pub offset: usize,
    confirm_logout: bool,
}

pub(crate) fn battery_color(value: u8) -> Color32 {
    if value >= 50 { theme::GREEN } else if value >= 20 { theme::ORANGE } else { theme::RED }
}

fn group_key(device: &Device) -> (String, String) {
    (if device.home.is_empty() { "我的家庭".into() } else { device.home.clone() },
     if device.room.is_empty() { "未分配房间".into() } else { device.room.clone() })
}

fn groups(devices: &[Device]) -> Vec<(String, String)> {
    devices.iter().map(group_key).collect::<std::collections::BTreeSet<_>>().into_iter().collect()
}

fn button(c: &Card, x: f32, y: f32, w: f32, label: &str, id: &str, enabled: bool) -> bool {
    let response=c.hit(x,y,w,24.0,("mihome-button",id));
    let hover=enabled && response.hovered();
    c.fill(x,y,w,24.0,7.0,Color32::from_white_alpha(if hover {30} else {15}));
    c.text(x+w/2.0,y+16.0,label,11.0,W::Semibold,if enabled {theme::WHITE} else {theme::GRAY},H::Center);
    enabled && response.clicked()
}

fn can_switch(device: &Device, snapshot: &Snapshot) -> bool {
    device.online && device.writable && device.power.is_some()
        && snapshot.phase==Phase::Ready && !snapshot.busy && snapshot.pending_did.is_none()
}

impl App {
    /// --mihome 入口也能重新打开之前隐藏的米家页。
    pub fn open_mihome(&mut self) {
        self.set_page_visible(MIHOME_PAGE,true);
        self.settings.save();
        self.settings_open=false;
        self.show_page(MIHOME_PAGE);
    }

    pub fn mihome_snapshot(&mut self, snapshot: Snapshot) {
        if !self.module_on(MIHOME_PAGE) { return; }
        if !matches!(snapshot.phase,Phase::Loading|Phase::WaitingForScan) {self.finish_mihome_login();}
        if snapshot.qr_png!=self.mihome.snapshot.qr_png {
            self.mihome.qr_texture=None;
            self.mihome.qr_invalid=false;
        }
        if snapshot.phase==Phase::LoggedOut {
            self.mihome.group=None;
            self.mihome.offset=0;
            self.mihome.confirm_logout=false;
        }
        self.mihome.snapshot=snapshot;
    }

    pub fn mihome_service_failed(&mut self) {
        self.mihome.snapshot.busy=false;
        self.mihome.snapshot.pending_did=None;
        self.mihome.snapshot.phase=Phase::Error;
        self.mihome.snapshot.message="米家后台已停止，请关闭并重新开启米家页".into();
    }

    fn mihome_command(&mut self, command: Command, cmds: &mut Vec<Cmd>) {
        match &command {
            Command::Login=>{
                self.mihome.confirm_logout=false;
                self.mihome.snapshot.devices.clear();
                self.mihome.snapshot.qr_png=None;
                self.mihome.qr_texture=None;
                self.mihome.qr_invalid=false;
                self.mihome.snapshot.phase=Phase::Loading;
                self.mihome.snapshot.message="正在获取登录二维码…".into();
                // 给扫码留出时间；之后仍由图钉和鼠标位置决定是否展开。
                self.keep_mihome_visible();
            }
            Command::SetPower{did,..}=>{
                self.mihome.snapshot.pending_did=Some(did.clone());
                self.mihome.snapshot.message="正在设置设备，等待米家确认…".into();
            }
            Command::Refresh=>self.mihome.snapshot.message="正在刷新设备…".into(),
            Command::CancelLogin=>self.mihome.snapshot.message="正在取消登录…".into(),
            Command::Logout=>{
                self.mihome.confirm_logout=false;
                self.mihome.snapshot.message="正在退出并删除本机登录凭据…".into();
            }
        }
        self.mihome.snapshot.busy=true;
        cmds.push(Cmd::MiHome(command));
    }

    pub(crate) fn page_mihome(&mut self,c:&Card,header:&Card,cmds:&mut Vec<Cmd>) {
        let ready=self.mihome.snapshot.phase==Phase::Ready || !self.mihome.snapshot.devices.is_empty();
        let busy=self.mihome.snapshot.busy;
        if ready {
            // 共享日期/时钟到 x=300，右侧还要给图钉和音乐入口留位。
            if button(header,307.0,6.0,40.0,"刷新","refresh",!busy) {
                self.mihome_command(Command::Refresh,cmds);
            }
            let failed=self.mihome.snapshot.phase==Phase::Error;
            let label=if self.mihome.confirm_logout {"确认退出"} else {"退出"};
            if button(c,208.0,198.0,66.0,label,"logout",!busy) {
                if self.mihome.confirm_logout {self.mihome_command(Command::Logout,cmds);}
                else {self.mihome.confirm_logout=true;}
            }
            self.mihome_devices(c,cmds);
            if failed && button(c,44.0,198.0,80.0,"重新登录","relogin",!busy) {
                self.mihome_command(Command::Login,cmds);
            }
        } else {
            self.mihome_login(c,cmds);
        }
        let snapshot=&self.mihome.snapshot;
        let message=if !snapshot.message.is_empty(){snapshot.message.clone()}
            else if let Some(at)=snapshot.updated_at {
                format!("上次更新 {} 秒前",at.elapsed().map_or(0,|elapsed|elapsed.as_secs()))
            } else {"只显示设备实际上报的电量；不支持时显示 —".into()};
        let color=if snapshot.phase==Phase::Error {theme::ORANGE} else {theme::DIM};
        c.text(44.0,238.0,&c.fit(&message,10.0,W::Regular,331.0),10.0,W::Regular,color,H::Left);
        c.hit(44.0,222.0,331.0,22.0,"mihome-message").on_hover_text(message);
    }

    fn mihome_login(&mut self,c:&Card,cmds:&mut Vec<Cmd>) {
        let waiting=self.mihome.snapshot.phase==Phase::WaitingForScan;
        if waiting {
            if self.mihome.qr_texture.is_none() && !self.mihome.qr_invalid {
                let decoded=self.mihome.snapshot.qr_png.as_ref().and_then(|bytes| {
                    if bytes.len()>1024*1024 {return None;}
                    let dimensions=image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?.into_dimensions().ok()?;
                    if dimensions.0>1024 || dimensions.1>1024 || dimensions.0==0 || dimensions.1==0 {return None;}
                    image::load_from_memory(bytes).ok().map(|image|image.to_rgba8())
                });
                if let Some(image)=decoded {
                    let size=[image.width() as usize,image.height() as usize];
                    self.mihome.qr_texture=Some(c.ui.ctx().load_texture("mihome-login-qr",
                        egui::ColorImage::from_rgba_unmultiplied(size,image.as_raw()),egui::TextureOptions::NEAREST));
                } else {self.mihome.qr_invalid=true;}
            }
            if let Some(texture)=&self.mihome.qr_texture {
                c.painter.image(texture.id(),c.rect(44.0,49.0,160.0,160.0),
                    egui::Rect::from_min_max(egui::Pos2::ZERO,egui::pos2(1.0,1.0)),Color32::WHITE);
            } else {
                c.text(124.0,125.0,"二维码加载失败",12.0,W::Semibold,theme::ORANGE,H::Center);
            }
            c.text(222.0,73.0,"用米家 APP 扫一扫",13.0,W::Semibold,theme::WHITE,H::Left);
            c.text(222.0,97.0,"扫码后在手机上确认登录",10.5,W::Regular,theme::DIM,H::Left);
            c.text(222.0,117.0,"凭据加密保存在此电脑",10.5,W::Regular,theme::DIM,H::Left);
            c.text(222.0,137.0,"点顶部图钉可保持展开",10.5,W::Regular,theme::DIM,H::Left);
            if button(c,222.0,158.0,72.0,"刷新二维码","qr-refresh",true) {self.mihome_command(Command::Login,cmds);}
            if button(c,302.0,158.0,65.0,"取消","qr-cancel",true) {self.mihome_command(Command::CancelLogin,cmds);}
        } else {
            c.text(209.5,81.0,"把家里的设备放到小岛上",16.0,W::Bold,theme::WHITE,H::Center);
            c.text(209.5,108.0,"按家庭和房间查看设备，随手开关，查看电量",11.0,W::Regular,theme::DIM,H::Center);
            c.text(209.5,130.0,"首次使用需用米家 APP 扫码登录",11.0,W::Regular,theme::DIM,H::Center);
            let busy=self.mihome.snapshot.busy;
            if button(c,145.5,157.0,128.0,if busy {"正在连接…"} else {"扫码登录米家"},"login",!busy) {
                self.mihome_command(Command::Login,cmds);
            }
            // 凭据读取或删除失败时仍能主动清理，且清理失败后可以再次尝试。
            if self.mihome.snapshot.phase==Phase::Error {
                let label=if self.mihome.confirm_logout {"确认清除"} else {"清除登录"};
                if button(c,145.5,192.0,128.0,label,"logout",!busy) {
                    if self.mihome.confirm_logout {self.mihome_command(Command::Logout,cmds);}
                    else {self.mihome.confirm_logout=true;}
                }
            }
        }
    }

    fn mihome_devices(&mut self,c:&Card,cmds:&mut Vec<Cmd>) {
        let rooms=groups(&self.mihome.snapshot.devices);
        if rooms.is_empty() {
            c.text(209.5,112.0,"当前账号没有可显示的设备",13.0,W::Semibold,theme::WHITE,H::Center);
            c.text(209.5,139.0,"确认米家账号和家庭后，点击刷新",11.0,W::Regular,theme::DIM,H::Center);
            return;
        }
        let current=self.mihome.group.as_ref().and_then(|key|rooms.iter().position(|room|room==key)).unwrap_or(0);
        self.mihome.group=Some(rooms[current].clone());
        let label=format!("{} · {}",rooms[current].0,rooms[current].1);
        c.text(209.5,53.0,&c.fit(&label,11.5,W::Semibold,240.0),11.5,W::Semibold,theme::WHITE,H::Center);
        c.hit(83.0,34.0,253.0,26.0,"mihome-room-label").on_hover_text(format!("{label}\n房间 {} / {}",current+1,rooms.len()));
        if rooms.len()>1 {
            for (x,next,label) in [(44.0,false,"‹"),(349.0,true,"›")] {
                if button(c,x,34.0,26.0,label,if next {"room-next"} else {"room-previous"},true) {
                    self.mihome.group=Some(rooms[(current+if next {1} else {rooms.len()-1})%rooms.len()].clone());
                    self.mihome.offset=0;
                }
            }
        }
        let selected=self.mihome.group.as_ref().unwrap();
        let mut devices:Vec<_>=self.mihome.snapshot.devices.iter().filter(|device|&group_key(device)==selected).cloned().collect();
        devices.sort_by(|a,b|a.name.cmp(&b.name).then_with(||a.did.cmp(&b.did)));
        let pages=devices.len().div_ceil(ROWS).max(1);
        self.mihome.offset=self.mihome.offset.min(pages-1);
        for (index,device) in devices.iter().skip(self.mihome.offset*ROWS).take(ROWS).enumerate() {
            let y=67.0+index as f32*44.0;
            c.fill(44.0,y,331.0,39.0,8.0,Color32::from_white_alpha(13));
            c.circle(55.0,y+13.0,3.0,if device.online {theme::GREEN} else {theme::GRAY});
            c.text(65.0,y+17.0,&c.fit(&device.name,12.0,W::Semibold,172.0),12.0,W::Semibold,theme::WHITE,H::Left);
            c.text(65.0,y+31.0,if device.online {"在线"} else {"离线"},9.5,W::Regular,theme::DIM,H::Left);
            c.hit(44.0,y,196.0,39.0,("mihome-device",&device.did))
                .on_hover_text(format!("{}\n{}\n{}",device.name,device.model,if device.battery.is_some(){"电量由设备上报"}else{"设备未上报电量或不支持读取"}));
            let battery=device.battery.filter(|value|*value<=100);
            let battery_label=battery.map_or_else(||"—".into(),|value|format!("{value}%"));
            c.text(281.0,y+24.0,&battery_label,13.0,W::Semibold,battery.map_or(theme::DIM,battery_color),H::Right);
            let pending=self.mihome.snapshot.pending_did.as_deref()==Some(device.did.as_str());
            let label=if pending {"设置中"} else {match device.power {Some(true)=>"已开启",Some(false)=>"已关闭",None=>"无开关"}};
            let enabled=can_switch(device,&self.mihome.snapshot);
            if button(c,299.0,y+7.0,66.0,label,&format!("power-{}",device.did),enabled) {
                self.mihome_command(Command::SetPower{did:device.did.clone(),on:!device.power.unwrap()},cmds);
            }
        }
        if self.mihome.snapshot.phase!=Phase::Error {
            c.text(44.0,216.0,&c.fit(&format!("{} 台设备 · 房间 {}/{}",devices.len(),current+1,rooms.len()),10.0,W::Regular,154.0),10.0,W::Regular,theme::DIM,H::Left);
        }
        c.text(322.0,216.0,&format!("{} / {}",self.mihome.offset+1,pages),10.0,W::Regular,theme::DIM,H::Center);
        for (x,next,label) in [(284.0,false,"‹"),(349.0,true,"›")] {
            if button(c,x,198.0,26.0,label,if next {"devices-next"} else {"devices-previous"},pages>1) {
                self.mihome.offset=(self.mihome.offset+if next {1} else {pages-1})%pages;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mihome_battery_thresholds_and_unknown_control_are_exact() {
        assert_eq!(battery_color(50),theme::GREEN);
        assert_eq!(battery_color(49),theme::ORANGE);
        assert_eq!(battery_color(20),theme::ORANGE);
        assert_eq!(battery_color(19),theme::RED);
        let mut snapshot=Snapshot{phase:Phase::Ready,..Default::default()};
        let mut device=Device{online:true,writable:true,power:Some(false),..Default::default()};
        assert!(can_switch(&device,&snapshot));
        device.online=false;assert!(!can_switch(&device,&snapshot));
        device.online=true;device.power=None;assert!(!can_switch(&device,&snapshot));
        device.power=Some(false);snapshot.busy=true;assert!(!can_switch(&device,&snapshot));
    }
    #[test]
    fn mihome_groups_keep_same_room_names_in_different_homes_separate() {
        let devices=[Device{home:"家庭甲".into(),room:"客厅".into(),..Default::default()},
            Device{home:"家庭乙".into(),room:"客厅".into(),..Default::default()},Device::default()];
        assert_eq!(groups(&devices).len(),3);
        assert!(groups(&devices).contains(&("我的家庭".into(),"未分配房间".into())));
    }
}
