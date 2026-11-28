use super::*;
use crate::{app::{Cmd,MIHOME_PAGE},mihome::{Command,Device,Phase,Snapshot}};

fn ready(device:Device)->Snapshot {Snapshot{phase:Phase::Ready,devices:vec![device],..Default::default()}}
fn device()->Device {Device{did:"test-lamp".into(),name:"客厅台灯".into(),home:"测试家庭".into(),room:"客厅".into(),online:true,power:Some(false),writable:true,battery:Some(49),..Default::default()}}
fn text(h:&H,label:&str)->bool {h.shapes.iter().any(|shape|matches!(&shape.shape,egui::Shape::Text(text) if text.galley.text()==label))}
fn open(h:&mut H) {h.app.show_page(MIHOME_PAGE);h.hover(H::local(220.0,100.0),0.9);h.cmds.clear();}

#[test]
fn mihome_login_dispatches_background_command_and_keeps_qr_page_open() {
    let _guard=ENV_LOCK.lock().unwrap_or_else(|error|error.into_inner());
    let mut h=H::new();open(&mut h);
    assert!(text(&h,"扫码登录米家"));
    h.click_text("扫码登录米家");
    assert!(h.cmds.contains(&Cmd::MiHome(Command::Login)));
    assert!(h.app.mihome.snapshot.busy);
    assert_eq!(h.app.mihome.snapshot.phase,Phase::Loading);
    h.cursor=None;for _ in 0..120 {h.frame(vec![]);}
    assert!(h.app.open,"获取二维码后应给用户时间在手机上扫码");
}

#[test]
fn mihome_switch_waits_for_backend_and_never_fabricates_battery_or_power() {
    let _guard=ENV_LOCK.lock().unwrap_or_else(|error|error.into_inner());
    let mut h=H::new();h.app.mihome_snapshot(ready(device()));open(&mut h);
    assert!(text(&h,"49%"));assert!(text(&h,"测试家庭 · 客厅"));
    h.click_text("已关闭");
    assert!(h.cmds.contains(&Cmd::MiHome(Command::SetPower{did:"test-lamp".into(),on:true})));
    assert_eq!(h.app.mihome.snapshot.devices[0].power,Some(false));
    assert_eq!(h.app.mihome.snapshot.pending_did.as_deref(),Some("test-lamp"));
    h.cmds.clear();h.click(H::local(330.0,86.0));assert!(h.cmds.is_empty());
    let mut updated=device();updated.power=Some(true);updated.battery=None;
    h.app.mihome_snapshot(ready(updated));h.frame(vec![]);
    assert!(text(&h,"已开启"));assert!(text(&h,"—"));
}

#[test]
fn mihome_offline_or_readonly_devices_cannot_be_switched() {
    let _guard=ENV_LOCK.lock().unwrap_or_else(|error|error.into_inner());
    for (online,writable,power) in [(false,true,Some(false)),(true,false,Some(false)),(true,true,None)] {
        let mut h=H::new();let mut d=device();d.online=online;d.writable=writable;d.power=power;
        h.app.mihome_snapshot(ready(d));open(&mut h);h.click(H::local(330.0,86.0));
        assert!(!h.cmds.iter().any(|command|matches!(command,Cmd::MiHome(Command::SetPower{..}))));
    }
}

#[test]
fn mihome_error_keeps_logout_available_and_failed_credential_removal_can_be_retried() {
    let _guard=ENV_LOCK.lock().unwrap_or_else(|error|error.into_inner());
    for retain_devices in [false,true] {
        let mut h=H::new();
        let failed=Snapshot{phase:Phase::Error,message:"删除登录凭据失败，请重试".into(),
            devices:if retain_devices {vec![device()]}else{vec![]},..Default::default()};
        h.app.mihome_snapshot(failed.clone());open(&mut h);
        for _ in 0..2 {
            assert!(text(&h,if retain_devices {"重新登录"}else{"扫码登录米家"}));
            h.cmds.clear();
            h.click_text(if retain_devices {"退出"}else{"清除登录"});
            assert!(!h.cmds.contains(&Cmd::MiHome(Command::Logout)),"清除凭据需要第二次确认");
            h.frame(vec![]);
            h.click_text(if retain_devices {"确认退出"}else{"确认清除"});
            assert!(h.cmds.contains(&Cmd::MiHome(Command::Logout)));
            assert!(h.app.mihome.snapshot.busy);
            h.app.mihome_snapshot(failed.clone());h.frame(vec![]);
        }
    }
}

#[test]
fn mihome_module_disable_clears_qr_and_queued_commands_and_ignores_late_snapshots() {
    let _guard=ENV_LOCK.lock().unwrap_or_else(|error|error.into_inner());
    let mut h=H::new();h.app.mihome_snapshot(ready(device()));open(&mut h);
    h.app.pending.push(Cmd::MiHome(Command::Refresh));
    h.app.set_page_visible(MIHOME_PAGE,false);
    assert!(!h.app.module_on(MIHOME_PAGE));assert!(h.app.mihome.snapshot.devices.is_empty());
    assert!(!h.app.pending.iter().any(|command|matches!(command,Cmd::MiHome(_))));
    h.app.mihome_snapshot(ready(device()));assert!(h.app.mihome.snapshot.devices.is_empty());
    h.app.open_mihome();assert!(h.app.module_on(MIHOME_PAGE));assert_eq!(h.app.page,MIHOME_PAGE);
}

#[test]
fn mihome_old_page_preferences_migrate_without_reordering_existing_pages() {
    let _guard=ENV_LOCK.lock().unwrap_or_else(|error|error.into_inner());
    let _h=H::new();
    std::fs::write(crate::model::config_dir().join("settings.txt"),
        "visible_pages=10111111101\npage_order=5,2,0,1,3,4,6,7,8,9,10\nplugin_page_order=[[\"custom.page\",11]]\n").unwrap();
    let settings=crate::model::Settings::load();
    assert_eq!(settings.page_order,[5,2,0,1,3,4,6,7,8,9,10,11,12]);
    assert!(!settings.visible_pages[1]);assert!(!settings.visible_pages[9]);
    assert!(settings.visible_pages[MIHOME_PAGE]);
    assert_eq!(settings.plugin_page_order,vec![("custom.page".into(),11)]);
    settings.save();let loaded=crate::model::Settings::load();
    assert_eq!(loaded.page_order,settings.page_order);assert_eq!(loaded.visible_pages,settings.visible_pages);
}

#[test]
fn clash_form_focus_keeps_island_open_and_module_disable_clears_state() {
    let _guard=ENV_LOCK.lock().unwrap_or_else(|error|error.into_inner());
    let mut h=H::new();h.app.show_page(crate::app::CLASH_PAGE);h.hover(H::local(220.0,100.0),0.9);
    assert!(text(&h,"保存并连接"));
    let endpoint = h.ctx.read_response(egui::Id::new(("clash-field", "endpoint", true)))
        .expect("配置页应显示控制器地址输入框").rect;
    h.click(endpoint.center());
    assert!(h.app.is_editing());
    assert!(h.cmds.contains(&Cmd::Focus));
    h.app.clash.snapshot.connected=true;
    h.app.set_page_visible(crate::app::CLASH_PAGE,false);
    assert!(!h.app.clash.snapshot.connected);assert!(!h.app.is_editing());
}

#[test]
fn integration_page_actions_leave_shared_clock_and_music_header_clear() {
    let _guard=ENV_LOCK.lock().unwrap_or_else(|error|error.into_inner());
    for music in [false,true] {
        for page in [MIHOME_PAGE,crate::app::CLASH_PAGE] {
            let mut h=H::new();
            if music {h.media=crate::smtc::NowPlaying{source:"cloudmusic.exe".into(),title:"测试音乐".into(),artist:"测试歌手".into(),playing:true,..Default::default()};}
            h.app.settings.clock_seconds=true;h.app.settings.clock_period=1;
            h.app.mihome_snapshot(ready(device()));
            h.app.clash=crate::clash_ui::State::preview(crate::clash::Snapshot::default(),false);
            h.app.show_page(page);h.hover(H::local(390.0,220.0),1.0);
            let id=if page==MIHOME_PAGE {egui::Id::new(("card",true,("mihome-button","refresh")))}
                else {egui::Id::new(("card",true,("clash","settings")))};
            let action=h.ctx.read_response(id).expect("页头应有一个独立操作入口").rect;
            let clock_right=H::local(300.0-h.app.header_music_shift(),0.0).x;
            assert!(action.left()>=clock_right+5.0,"{page}: 页头按钮不能覆盖日期或时钟");
            assert!(action.right()<=H::local(348.0-h.app.header_music_shift(),0.0).x,"{page}: 页头按钮不能占用音乐或图钉");
            let id=if page==MIHOME_PAGE {egui::Id::new(("card",true,("mihome-button","logout")))}
                else {egui::Id::new(("card",true,("clash","refresh")))};
            let secondary=h.ctx.read_response(id).expect("次要操作应放在内容区").rect;
            assert!(secondary.top()>=H::local(0.0,198.0).y);
        }
    }
}

#[test]
fn wisland_motion_preference_is_optional_and_roundtrips_without_changing_layout() {
    let _guard=ENV_LOCK.lock().unwrap_or_else(|error|error.into_inner());
    let _h=H::new();
    assert!(!crate::model::Settings::default().wisland_motion);
    let path=crate::model::config_dir().join("settings.txt");
    std::fs::write(&path,"skin=glass_light\nisland_shape=pill\ndock=left\nwisland_motion=1\n").unwrap();
    let mut settings=crate::model::Settings::load();
    assert!(settings.wisland_motion);assert_eq!(settings.dock,crate::model::Dock::Left);
    settings.save();assert!(crate::model::Settings::load().wisland_motion);
    settings.wisland_motion=false;settings.save();
    let loaded=crate::model::Settings::load();assert!(!loaded.wisland_motion);
    assert_eq!(loaded.skin,crate::model::Skin::GlassLight);assert_eq!(loaded.island_shape,crate::model::IslandShape::Pill);
    assert_eq!(loaded.dock,crate::model::Dock::Left);
    std::fs::write(&path,"skin=glass_light\n").unwrap();
    assert!(!crate::model::Settings::load().wisland_motion,"旧版配置应保留原动效");
}

#[test]
fn wisland_motion_hover_grace_and_original_timing_work_on_every_dock() {
    fn frame(h:&mut H,cursor:Option<Pos2>,fps:u32)->crate::app::FrameOut {
        let size=if h.app.settings.dock.is_side(){egui::vec2(crate::side_dock::SIDE_W,crate::side_dock::SIDE_H)}else{egui::vec2(WIN_W,WIN_H)};
        let win=Rect::from_min_size(Pos2::ZERO,size);h.t+=1.0/fps as f64;
        let env=Env{t:h.t,clock:"09:41:00".into(),today:"2026-11-27".into(),cursor,..Default::default()};
        let raw=egui::RawInput{screen_rect:Some(win),time:Some(h.t),events:cursor.map(|pos|vec![egui::Event::PointerMoved(pos)]).unwrap_or_default(),..Default::default()};
        let mut result=None;
        let _=h.ctx.run(raw,|ctx|{egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx,|ui|{result=Some(h.app.frame(ui,win,&env));});});
        result.unwrap()
    }
    let _guard=ENV_LOCK.lock().unwrap_or_else(|error|error.into_inner());
    for fps in [30,60] {
        for dock in crate::model::Dock::ALL {
            let mut h=H::new();h.app.settings.dock=dock;h.app.settings.wisland_motion=true;h.app.settings.pet=false;
            // 切换停靠边会迁移原来的几何状态；先等待收起态落在新边，再固定鼠标位置。
            for _ in 0..fps {frame(&mut h,None,fps);}
            let point=frame(&mut h,None,fps).hit.center();
            for _ in 0..fps {frame(&mut h,Some(point),fps);}
            assert!(h.app.open,"{dock:?} {fps}Hz：悬停应展开");
            for _ in 0..fps*3/10 {frame(&mut h,None,fps);}
            assert!(h.app.open,"{dock:?} {fps}Hz：短暂移开小于450ms应保持展开");
            for _ in 0..fps*3/10 {frame(&mut h,None,fps);}
            assert!(!h.app.open,"{dock:?} {fps}Hz：移开超过450ms应收起");
            for _ in 0..fps {frame(&mut h,Some(point),fps);}
            assert!(h.app.open);
            h.app.settings.wisland_motion=false;
            for _ in 0..fps*3/10 {frame(&mut h,None,fps);}
            assert!(!h.app.open,"{dock:?} {fps}Hz：关闭开关应恢复原来的收起延迟");
        }
    }
}

#[test]
#[ignore="按需导出米家和 Clash 的纯 UI 测试样例，不连接任何真实账号或设备"]
fn integration_pages_gallery() {
    let _guard=ENV_LOCK.lock().unwrap_or_else(|error|error.into_inner());
    let dest=std::path::PathBuf::from(std::env::var_os("DAOZAI_INTEGRATION_PREVIEW_DIR").expect("set preview output directory"));
    std::fs::create_dir_all(&dest).unwrap();
    for skin in [crate::model::Skin::GlassLight,crate::model::Skin::GlassDark] {
        for scene in ["mihome-login","mihome-devices","clash-connect","clash-controls"] {
            let mut h=H::new();h.app.settings.skin=skin;h.app.settings.island_shape=crate::model::IslandShape::Pill;
            h.app.settings.pet=false;
            if scene=="mihome-devices" {
                let mut snapshot=ready(device());
                snapshot.devices[0].battery=None;snapshot.devices[0].power=Some(true);
                snapshot.devices.push(Device{did:"test-lock".into(),name:"智能门锁（测试样例）".into(),home:"测试家庭".into(),room:"客厅".into(),online:true,battery:Some(65),..Default::default()});
                snapshot.devices.push(Device{did:"test-sensor".into(),name:"温湿度计（测试样例）".into(),home:"测试家庭".into(),room:"客厅".into(),online:false,battery:Some(18),..Default::default()});
                snapshot.message="测试数据 · 未连接任何真实设备".into();h.app.mihome_snapshot(snapshot);
            }
            let page=if scene.starts_with("clash") {
                let snapshot=crate::clash::Snapshot{connected:true,version:"测试控制器".into(),mode:"rule".into(),
                    upload_rate:12400,download_rate:2233445,upload_total:2434000,download_total:802220000,connections:12,
                    groups:vec![crate::clash::Group{name:"代理选择（测试样例）".into(),now:"香港 01".into(),options:vec!["香港 01".into(),"日本 02".into(),"DIRECT".into()]}],
                    message:"测试数据 · 未连接本机代理".into(),..Default::default()};
                h.app.clash=crate::clash_ui::State::preview(snapshot,scene=="clash-connect");crate::app::CLASH_PAGE
            } else {MIHOME_PAGE};
            h.app.show_page(page);let mut raster=feature_raster();
            shoot_feature(&mut h,&mut raster,&dest,&format!("{}-{scene}",skin.key()),75,Some(H::local(390.0,220.0)),"2026-11-27");
        }
    }
}
