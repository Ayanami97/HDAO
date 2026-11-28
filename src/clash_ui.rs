//! 本地 Clash 控制页。只有用户连接或已有保存配置时才启动服务。
use crate::{app::{App,Cmd,Env,CLASH_PAGE},clash::{self,Command,Config,Snapshot},paint::{Card,H},theme::{self,W}};
use eframe::egui::{self,Color32};
use crate::clash::system_proxy::{self, Toggle};
use std::{sync::mpsc, time::{Duration, Instant}};

pub(crate) const PAGE_H:f32=304.0;

type ProxyReply = (Result<Toggle, String>, Option<String>);

#[derive(Default)]
struct ProxyControl {
    current: Option<Result<Toggle, String>>,
    operation_error: Option<String>,
    pending: Option<mpsc::Receiver<ProxyReply>>,
    next_refresh: Option<Instant>,
}

impl ProxyControl {
    fn request(&mut self, ctx: &egui::Context, click: Option<Toggle>) {
        if self.pending.is_some() { return; }
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let reply = match click {
                Some(expected) => match system_proxy::switch(expected) {
                    Ok(actual) => (Ok(actual), None),
                    Err(message) => (system_proxy::read(), Some(message)),
                },
                None => (system_proxy::read(), None),
            };
            let _ = tx.send(reply);
            ctx.request_repaint();
        });
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok((current, error)) => {
                    if error.is_some() || self.current.as_ref() != Some(&current) { self.operation_error = error; }
                    self.current = Some(current);
                }
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => self.current = Some(Err("系统代理查询已中断".into())),
            }
            self.pending = None;
            self.next_refresh = Some(Instant::now() + Duration::from_secs(3));
        }
        if let Some(wait) = self.next_refresh.and_then(|next| next.checked_duration_since(Instant::now())) {
            ctx.request_repaint_after(wait);
        } else {
            self.request(ctx, None);
        }
    }
}

pub(crate) struct State {
    config:Config,
    service:Option<clash::Service>,
    pub snapshot:Snapshot,
    initialized:bool,
    config_open:bool,
    pub focused:bool,
    group:Option<String>,
    offset:usize,
    local_message:Option<String>,
    system_proxy:ProxyControl,
}

impl Default for State {
    fn default()->Self {
        Self{config:Config::default(),service:None,snapshot:Snapshot::default(),initialized:false,
            config_open:true,focused:false,group:None,offset:0,local_message:None,system_proxy:ProxyControl::default()}
    }
}

fn button(c:&Card,x:f32,y:f32,w:f32,label:&str,id:impl std::hash::Hash,enabled:bool,selected:bool)->bool {
    let response=c.hit(x,y,w,25.0,("clash",id));
    // 深底选中态随皮肤映射为浅蓝底和深色文字，避免被当作保留白字的亮色按钮。
    let fill=if selected {Color32::from_rgb(31,80,110)} else {Color32::from_white_alpha(if enabled&&response.hovered(){30}else{15})};
    c.fill(x,y,w,25.0,7.0,fill);
    c.text(x+w/2.0,y+16.5,label,11.0,W::Semibold,if enabled{theme::WHITE}else{theme::GRAY},H::Center);
    enabled&&response.clicked()
}

fn bytes(value:u64)->String {
    if value>=1024*1024*1024 {format!("{:.1} GB",value as f64/(1024.0*1024.0*1024.0))}
    else if value>=1024*1024 {format!("{:.1} MB",value as f64/(1024.0*1024.0))}
    else if value>=1024 {format!("{:.1} KB",value as f64/1024.0)}
    else {format!("{value} B")}
}

fn field(c:&Card,text:&mut String,id:&str,y:f32,password:bool)->egui::Response {
    let rect=c.rect(44.0,y,331.0,26.0);
    c.fill(44.0,y,331.0,26.0,6.0,Color32::from_white_alpha(15));
    let mut ui=egui::Ui::new(c.ui.ctx().clone(),egui::Id::new(("clash-input",id,c.live)),
        egui::UiBuilder::new().max_rect(rect).layer_id(c.painter.layer_id()).style(c.ui.style().clone()));
    ui.set_clip_rect(rect.intersect(c.painter.clip_rect()));
    ui.multiply_opacity(c.painter.opacity());
    ui.put(rect,egui::TextEdit::singleline(text).id(egui::Id::new(("clash-field",id,c.live)))
        .password(password).interactive(c.live).frame(false).margin(egui::Margin::symmetric(6,4))
        .text_color(theme::WHITE).font(theme::font(11.0*c.s,W::Regular)))
}

impl State {
    #[cfg(test)]
    pub(crate) fn preview(snapshot:Snapshot,config_open:bool)->Self {
        Self{snapshot,initialized:true,config_open,..Default::default()}
    }
    fn initialize(&mut self) {
        if self.initialized {return;}
        self.initialized=true;
        if Config::exists() {
            match Config::load() {
                Ok(config)=>{
                    self.config=config;
                    self.service=Some(clash::Service::start(self.config.clone()));
                    self.config_open=false;
                    self.snapshot.busy=true;
                }
                Err(error)=>self.local_message=Some(error),
            }
        }
    }
    fn send(&mut self,command:Command) {
        if let Some(service)=&self.service {
            if service.tx.send(command).is_ok() {
                self.snapshot.busy=true;
                self.local_message=Some("正在等待 Clash 确认…".into());
            } else {
                self.snapshot.busy=false;
                self.snapshot.connected=false;
                self.local_message=Some("Clash 后台已停止，请重新连接".into());
            }
        }
    }
}

impl App {
    pub fn open_clash(&mut self) {
        self.set_page_visible(CLASH_PAGE,true);
        self.settings.save();self.settings_open=false;self.show_page(CLASH_PAGE);
    }
    /// 即使切到其他页面，也及时消费快照，避免后台更新堆积。
    pub fn poll_clash(&mut self,ctx:&egui::Context,sleeping:bool) {
        if let Some(service)=&self.clash.service {
            service.set_sleeping(sleeping);
            while let Ok(snapshot)=service.rx.try_recv(){
                self.clash.snapshot=snapshot;
                self.clash.local_message=None;
            }
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }
    }
    pub(crate) fn page_clash(&mut self,c:&Card,_env:&Env,cmds:&mut Vec<Cmd>) {
        if c.live {self.clash.initialize();self.poll_clash(c.ui.ctx(),false);self.clash.focused=false;}
        let header=c.shifted(-self.header_music_shift(),0.0);
        if button(&header,309.0,6.0,38.0,if self.clash.config_open {"返回"} else {"连接"},"settings",true,false) {
            self.clash.config_open=!self.clash.config_open;
        }
        self.clash_system_proxy(c);
        let body=c.shifted(0.0,32.0);
        let c=&body;
        if !self.clash.config_open && button(c,224.0,221.0,50.0,"刷新","refresh",!self.clash.snapshot.busy&&self.clash.service.is_some(),false) {
            self.clash.send(Command::Refresh);
        }
        if self.clash.config_open {self.clash_config(c,cmds);} else {self.clash_controls(c);}
        let message=self.clash.local_message.as_deref().unwrap_or(&self.clash.snapshot.message);
        let message=if message.is_empty(){if self.clash.snapshot.connected {"已连接本机 Clash 控制器"}else{"请先启动 Clash，并在连接设置中填写控制器地址"}}else{message};
        c.text(44.0,260.0,&c.fit(message,10.0,W::Regular,331.0),10.0,W::Regular,if self.clash.snapshot.connected{theme::DIM}else{theme::ORANGE},H::Left);
        c.hit(44.0,245.0,331.0,24.0,"clash-status").on_hover_text(message);
    }
    fn clash_system_proxy(&mut self, c: &Card) {
        let proxy = &mut self.clash.system_proxy;
        if c.live { proxy.poll(c.ui.ctx()); }
        let toggle = proxy.current.as_ref().and_then(|v| v.as_ref().ok()).copied();
        let enabled = toggle.is_some_and(|v| v.enabled);
        let status = match &proxy.current {
            Some(Ok(v)) => format!("127.0.0.1:{}", v.port),
            Some(Err(message)) => message.clone(),
            None => "正在读取…".into(),
        };
        let hint = proxy.operation_error.as_deref().unwrap_or(&status);
        let failure = proxy.operation_error.is_some() || matches!(&proxy.current, Some(Err(_)));
        c.text(44.0,52.0,"系统代理",11.5,W::Semibold,theme::WHITE,H::Left);
        c.text(110.0,52.0,&c.fit(hint,10.0,W::Regular,179.0),10.0,W::Regular,
            if failure {theme::ORANGE} else {theme::DIM},H::Left);
        c.hit(107.0,36.0,182.0,25.0,"system-proxy-detail").on_hover_text(hint);
        let label = match toggle { Some(_) if enabled => "已开启", Some(_) => "已关闭", None => "不可用" };
        if button(c,300.0,35.0,75.0,label,"system-proxy",c.live && toggle.is_some() && proxy.pending.is_none(),enabled) {
            proxy.operation_error=None;
            proxy.request(c.ui.ctx(),toggle);
        }
    }
    fn clash_config(&mut self,c:&Card,cmds:&mut Vec<Cmd>) {
        c.text(44.0,50.0,"控制器地址",11.0,W::Semibold,theme::WHITE,H::Left);
        let endpoint=field(c,&mut self.clash.config.endpoint,"endpoint",58.0,false);
        c.text(44.0,104.0,"Secret（未设置时留空）",11.0,W::Semibold,theme::WHITE,H::Left);
        let secret=field(c,&mut self.clash.config.secret,"secret",112.0,true);
        if c.live {
            self.clash.focused=endpoint.has_focus()||secret.has_focus();
            if endpoint.gained_focus()||secret.gained_focus(){cmds.push(Cmd::Focus);}
        }
        if button(c,44.0,153.0,120.0,"保存并连接","connect",true,false) {
            match self.clash.config.save() {
                Ok(())=>{
                    self.clash.service=Some(clash::Service::start(self.clash.config.clone()));
                    self.clash.snapshot=Snapshot{busy:true,..Default::default()};
                    self.clash.config_open=false;self.clash.focused=false;
                    self.clash.local_message=Some("正在连接 Clash…".into());
                }
                Err(error)=>self.clash.local_message=Some(error),
            }
        }
        if button(c,176.0,153.0,130.0,"导入本机配置","import-local",true,false) {
            match Config::import_local() {
                Ok(config)=>{
                    self.clash.config=config;
                    self.clash.local_message=Some("已填入本机配置；点击「保存并连接」后生效".into());
                }
                Err(error)=>self.clash.local_message=Some(error),
            }
        }
        c.text(44.0,202.0,"在 Clash 中启用 External Controller，并填写相同的地址。",10.0,W::Regular,theme::DIM,H::Left);
        c.text(44.0,221.0,"系统代理使用 Clash 的混合或 HTTP 端口。",10.0,W::Regular,theme::DIM,H::Left);
    }
    fn clash_controls(&mut self,c:&Card) {
        let snapshot=self.clash.snapshot.clone();
        c.circle(48.0,48.0,3.0,if snapshot.connected{theme::GREEN}else{theme::GRAY});
        c.text(58.0,52.0,&c.fit(&format!("{} · {} 个连接",if snapshot.connected{snapshot.version.as_str()}else{"未连接"},snapshot.connections),10.5,W::Semibold,160.0),10.5,W::Semibold,theme::WHITE,H::Left);
        let rates=format!("↑ {}/s  ↓ {}/s",bytes(snapshot.upload_rate),bytes(snapshot.download_rate));
        c.text(375.0,52.0,&c.fit(&rates,10.0,W::Regular,173.0),10.0,W::Regular,theme::DIM,H::Right);
        let enabled=snapshot.connected&&!snapshot.busy;
        for (i,(mode,label)) in [("rule","规则"),("global","全局"),("direct","直连")].into_iter().enumerate() {
            if button(c,44.0+i as f32*112.0,67.0,107.0,label,mode,enabled,snapshot.mode==mode) {
                self.clash.send(Command::SetMode(mode.into()));
            }
        }
        if snapshot.groups.is_empty() {
            c.text(209.5,145.0,"暂无可切换的代理组",13.0,W::Semibold,theme::WHITE,H::Center);
            c.text(209.5,170.0,"确认 Clash 正在运行并加载了配置",10.5,W::Regular,theme::DIM,H::Center);
            return;
        }
        let current=self.clash.group.as_ref().and_then(|name|snapshot.groups.iter().position(|group|&group.name==name)).unwrap_or(0);
        let group=&snapshot.groups[current];self.clash.group=Some(group.name.clone());
        c.text(209.5,119.0,&c.fit(&group.name,11.5,W::Semibold,240.0),11.5,W::Semibold,theme::WHITE,H::Center);
        for (x,next,label) in [(44.0,false,"‹"),(349.0,true,"›")] {
            if button(c,x,101.0,26.0,label,("group",next),snapshot.groups.len()>1,false) {
                self.clash.group=Some(snapshot.groups[(current+if next{1}else{snapshot.groups.len()-1})%snapshot.groups.len()].name.clone());self.clash.offset=0;
            }
        }
        let pages=group.options.len().div_ceil(3).max(1);self.clash.offset=self.clash.offset.min(pages-1);
        for (i,node) in group.options.iter().skip(self.clash.offset*3).take(3).enumerate() {
            let selected=*node==group.now;
            let label=c.fit(node,11.0,W::Semibold,285.0);
            let y=132.0+i as f32*31.0;
            if button(c,44.0,y,331.0,&label,("node",&group.name,node),enabled,selected) {
                self.clash.send(Command::Select{group:group.name.clone(),proxy:node.clone()});
            }
            // 用矢量状态点，避免 Windows 中文字体缺少勾号字形。
            if selected {c.circle(59.0,y+12.5,3.0,theme::WHITE);}
            else {c.ring(59.0,y+12.5,3.0,1.0,theme::DIM);}
        }
        c.text(44.0,239.0,&c.fit(&format!("累计 ↑ {}  ↓ {}",bytes(snapshot.upload_total),bytes(snapshot.download_total)),9.5,W::Regular,172.0),9.5,W::Regular,theme::DIM,H::Left);
        c.text(322.0,239.0,&format!("{} / {pages}",self.clash.offset+1),10.0,W::Regular,theme::DIM,H::Center);
        for (x,next,label) in [(284.0,false,"‹"),(349.0,true,"›")] {
            if button(c,x,221.0,26.0,label,("nodes-page",next),pages>1,false) {
                self.clash.offset=(self.clash.offset+if next{1}else{pages-1})%pages;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clash_default_does_not_connect_or_read_configuration() {
        let state=State::default();assert!(state.service.is_none());assert!(!state.initialized);assert!(state.config_open);
    }
    #[test]
    fn clash_traffic_units_are_readable() {
        assert_eq!(bytes(0),"0 B");assert_eq!(bytes(1024),"1.0 KB");assert_eq!(bytes(1024*1024),"1.0 MB");
    }
}
