use super::{client::{self,Client,LoginStart},Command,Device,Phase,Snapshot};
use std::{sync::{atomic::{AtomicBool,Ordering},mpsc,Arc},time::{Duration,Instant,SystemTime}};

#[derive(Clone)]
enum Job { Login, Refresh, Power { device:Device,on:bool } }

enum Outcome {
    LoggedIn,
    Devices { devices:Vec<Device>,failures:usize,message:String },
}

fn power_outcome(sent:Result<String,String>,readback:Result<(Vec<Device>,usize),String>,did:&str,on:bool)->Result<Outcome,String> {
    let (devices,failures)=readback.map_err(|error|match &sent {
        Ok(_)=>format!("开关指令已提交，但状态回读失败：{error}；请刷新确认"),
        Err(send_error)=>format!("开关请求未确认：{send_error}；状态回读也失败：{error}；请刷新确认"),
    })?;
    let actual=devices.iter().find(|device|device.did==did).and_then(|device|device.power);
    let message=match sent {
        Ok(_) if actual==Some(on)=>format!("设备已{}（已回读确认）",if on{"开启"}else{"关闭"}),
        Ok(accepted)=>format!("{accepted}；设备尚未返回目标状态，请稍后刷新确认"),
        Err(error)=>format!("开关请求未确认：{error}；{}",match actual {
            Some(true)=>"已回读当前状态为开启",
            Some(false)=>"已回读当前状态为关闭",
            None=>"设备当前状态未知，请稍后刷新确认",
        }),
    };
    Ok(Outcome::Devices{devices,failures,message})
}

fn devices_message(message:String,failures:usize)->String {
    let partial=format!("部分设备信息暂时无法读取（{failures} 项）；未知电量显示为 —");
    match (message.is_empty(),failures>0) {
        (true,true)=>partial,
        (true,false)=>"每分钟自动刷新 · 设备未上报电量时显示 —".into(),
        (false,true)=>format!("{message}；{partial}"),
        (false,false)=>message,
    }
}

enum Event {
    Qr { generation:u64,png:Vec<u8> },
    Progress { generation:u64,devices:Vec<Device> },
    Done { generation:u64,client:Client,result:Result<Outcome,String> },
}

struct State {
    client:Option<Client>,
    snapshot:Snapshot,
    generation:u64,
    cancel:Arc<AtomicBool>,
    in_flight:bool,
    next_refresh:Instant,
}

impl State {
    fn cancel(&mut self) {
        self.cancel.store(true,Ordering::Relaxed);
        self.generation=self.generation.wrapping_add(1);
        self.in_flight=false;
        self.snapshot.qr_png=None;
        self.snapshot.busy=false;
        self.snapshot.pending_did=None;
    }

    fn forget_session(&mut self) {
        // A failing Credential Manager delete must not keep the live session
        // polling or save its credentials again on the next automatic refresh.
        self.cancel();
        self.client=None;
        self.snapshot=Snapshot::default();
    }

    fn launch(&mut self,job:Job,events:&mpsc::Sender<Event>)->Result<(),String> {
        // Explicit login/QR refresh always creates a fresh account session.
        // Existing credentials are reused only for ordinary background reads.
        let mut client=match (&job,&self.client){(Job::Login,_)|(_,None)=>Client::new(None)?,(_,Some(client))=>client.clone()};
        self.cancel();
        let generation=self.generation;
        let cancel=Arc::new(AtomicBool::new(false));self.cancel=cancel.clone();
        let events=events.clone();
        self.in_flight=true;self.snapshot.busy=true;
        match &job {
            Job::Login=>{self.snapshot.devices.clear();self.snapshot.updated_at=None;self.snapshot.phase=Phase::Loading;self.snapshot.message="正在获取米家登录二维码…".into();},
            Job::Refresh=>{self.snapshot.message="正在刷新米家设备…".into();if self.snapshot.devices.is_empty(){self.snapshot.phase=Phase::Loading;}},
            Job::Power{device,..}=>{
                self.snapshot.pending_did=Some(device.did.clone());self.snapshot.message="正在发送开关指令…".into();
                if let Some(current)=self.snapshot.devices.iter_mut().find(|current|current.did==device.did){current.power=None;}
            },
        }
        std::thread::Builder::new().name("mihome-request".into()).spawn(move||{
            let result=(||match job {
                Job::Login=>{
                    match client.begin_login()? {
                        LoginStart::Complete=>{},
                        LoginStart::Qr{png,poll_url}=>{
                            if cancel.load(Ordering::Relaxed){return Err("扫码已取消".into());}
                            let _=events.send(Event::Qr{generation,png});
                            client.wait_login(&poll_url,&cancel)?;
                        },
                    }
                    Ok(Outcome::LoggedIn)
                },
                Job::Refresh=>{
                    let (devices,failures)=client.fetch_devices(&cancel,|devices|{let _=events.send(Event::Progress{generation,devices});})?;
                    Ok(Outcome::Devices{devices,failures,message:String::new()})
                },
                Job::Power{device,on}=>{
                    if cancel.load(Ordering::Relaxed){return Err("操作已取消".into());}
                    let sent=client.set_power(&device,on);
                    // Read the actual cloud state. Never synthesize a successful
                    // switch value after a transport error or gateway acceptance.
                    // Even a failed POST may have reached the device; do not
                    // replay it, but do attempt a read before exposing controls.
                    let readback=client.fetch_devices(&cancel,|_|{});
                    power_outcome(sent,readback,&device.did,on)
                },
            })();
            let _=events.send(Event::Done{generation,client,result});
        }).map_err(|_|{self.in_flight=false;self.snapshot.busy=false;"无法启动米家后台请求".to_owned()})?;
        Ok(())
    }
}

pub(super) fn run(commands:mpsc::Receiver<Command>,updates:mpsc::Sender<Snapshot>,stop:Arc<AtomicBool>,sleeping:Arc<AtomicBool>) {
    let (events,event_rx)=mpsc::channel();
    let loaded=client::load_auth();
    let initial=loaded.as_ref().ok().cloned().flatten();
    let mut state=State{client:Client::new(initial).ok(),snapshot:Snapshot::default(),generation:0,cancel:Arc::new(AtomicBool::new(false)),in_flight:false,next_refresh:Instant::now()+Duration::from_secs(60)};
    if let Err(error)=loaded{state.snapshot.phase=Phase::Error;state.snapshot.message=error;}
    else if state.client.as_ref().is_some_and(Client::authenticated){
        if let Err(error)=state.launch(Job::Refresh,&events){state.snapshot.phase=Phase::Error;state.snapshot.message=error;}
    } else {state.snapshot.message="用米家 APP 扫码登录，登录信息安全保存在本机".into();}
    let _=updates.send(state.snapshot.clone());
    while !stop.load(Ordering::Relaxed) {
        while let Ok(event)=event_rx.try_recv(){
            match event {
                Event::Qr{generation,png} if generation==state.generation=>{
                    state.snapshot.phase=Phase::WaitingForScan;state.snapshot.qr_png=Some(png);state.snapshot.busy=false;
                    state.snapshot.message="使用米家 APP 扫描二维码，并在手机上确认登录".into();
                },
                Event::Progress{generation,devices} if generation==state.generation=>{
                    state.snapshot.devices=devices;state.snapshot.message="设备列表已获取，正在读取电量和开关状态…".into();
                },
                Event::Done{generation,client,result} if generation==state.generation=>{
                    state.in_flight=false;state.snapshot.busy=false;state.snapshot.pending_did=None;state.snapshot.qr_png=None;
                    state.client=Some(client);
                    state.next_refresh=Instant::now()+Duration::from_secs(60);
                    match result {
                        Ok(Outcome::LoggedIn)=>{
                            // This is deliberately outside the request thread:
                            // a cancelled/old login must never resurrect credentials.
                            let storage_error=state.client.as_ref().and_then(|c|client::save_auth(&c.auth).err());
                            state.snapshot.phase=Phase::Ready;
                            if let Err(error)=state.launch(Job::Refresh,&events){state.snapshot.phase=Phase::Error;state.snapshot.message=error;}
                            if let Some(error)=storage_error{state.snapshot.message=error;}
                        },
                        Ok(Outcome::Devices{devices,failures,message})=>{
                            state.snapshot.devices=devices;state.snapshot.phase=Phase::Ready;state.snapshot.updated_at=Some(SystemTime::now());
                            state.snapshot.message=devices_message(message,failures);
                            if let Some(error)=state.client.as_ref().and_then(|c|client::save_auth(&c.auth).err()){state.snapshot.message.push_str(&format!("；{error}"));}
                        },
                        Err(error)=>{
                            state.snapshot.phase=Phase::Error;state.snapshot.message=error;
                            state.next_refresh=Instant::now()+Duration::from_secs(120);
                        },
                    }
                },
                _=>continue, // A cancelled generation cannot mutate current data.
            }
            if updates.send(state.snapshot.clone()).is_err(){state.cancel();return;}
        }
        // 已经提交的设备操作与扫码继续完成；暂停无人查看时的周期查询。
        let waiting = sleeping.load(Ordering::Relaxed) && !state.in_flight;
        match commands.recv_timeout(Duration::from_millis(if waiting {1000} else {200})) {
            Ok(command)=>{
                let result=match command {
                    Command::Login if state.snapshot.phase!=Phase::Loading=>state.launch(Job::Login,&events),
                    Command::Login=>Ok(()),
                    Command::CancelLogin=>{
                        state.cancel();state.snapshot.phase=if state.client.as_ref().is_some_and(Client::authenticated){Phase::Ready}else{Phase::LoggedOut};state.snapshot.message="扫码已取消".into();Ok(())
                    },
                    Command::Refresh if !state.in_flight=>{
                        if state.client.as_ref().is_some_and(Client::authenticated){state.launch(Job::Refresh,&events)}else{Err("请先使用米家 APP 扫码登录".into())}
                    },
                    Command::Refresh=>Ok(()),
                    Command::Logout=>{
                        state.forget_session();
                        match client::delete_auth(){
                            Ok(())=>{state.snapshot.message="已退出米家，并清除本机保存的登录信息".into();Ok(())},
                            Err(error)=>Err(error),
                        }
                    },
                    Command::SetPower{did,on} if !state.in_flight && state.snapshot.phase==Phase::Ready=>{
                        match state.snapshot.devices.iter().find(|d|d.did==did&&d.online&&d.writable&&d.power.is_some()).cloned(){
                            Some(device)=>state.launch(Job::Power{device,on},&events),
                            None=>Err("该设备当前不能切换电源，请刷新设备状态".into()),
                        }
                    },
                    Command::SetPower{..}=>Ok(()),
                };
                if let Err(error)=result{state.snapshot.phase=Phase::Error;state.snapshot.message=error;state.snapshot.busy=false;state.snapshot.pending_did=None;}
                if updates.send(state.snapshot.clone()).is_err(){state.cancel();return;}
            },
            Err(mpsc::RecvTimeoutError::Disconnected)=>break,
            Err(mpsc::RecvTimeoutError::Timeout)=>{
                if !sleeping.load(Ordering::Relaxed) && !state.in_flight && Instant::now()>=state.next_refresh && state.client.as_ref().is_some_and(Client::authenticated){
                    if let Err(error)=state.launch(Job::Refresh,&events){state.snapshot.phase=Phase::Error;state.snapshot.message=error;state.next_refresh=Instant::now()+Duration::from_secs(120);}
                    if updates.send(state.snapshot.clone()).is_err(){break;}
                }
            },
        }
    }
    state.cancel();
}

#[cfg(test)]
mod tests {
    use super::*;
    fn state_with_device()->State {
        State{client:Some(Client::new(None).unwrap()),snapshot:Snapshot{phase:Phase::Ready,devices:vec![Device{did:"test".into(),power:Some(false),..Device::default()}],..Snapshot::default()},generation:4,cancel:Arc::new(AtomicBool::new(false)),in_flight:false,next_refresh:Instant::now()}
    }

    #[test]
    fn logout_forgets_live_session_before_credential_delete_result() {
        let mut state=state_with_device();
        let old=state.cancel.clone();
        state.forget_session();
        // Even if the subsequent OS deletion fails, no live credentials remain
        // available to the timer, and old request results are invalidated.
        assert!(state.client.is_none());assert!(state.snapshot.devices.is_empty());
        assert_eq!(state.snapshot.phase,Phase::LoggedOut);
        assert!(old.load(Ordering::Relaxed));assert_eq!(state.generation,5);
    }

    #[test]
    fn power_timeout_preserves_error_and_uses_only_readback_state() {
        let device=Device{did:"test".into(),power:Some(true),..Device::default()};
        let result=power_outcome(Err("网络超时".into()),Ok((vec![device],1)),"test",true).unwrap();
        let Outcome::Devices{devices,failures,message}=result else{panic!("expected readback");};
        assert_eq!(devices[0].power,Some(true));
        let message=devices_message(message,failures);
        assert!(message.contains("请求未确认"));assert!(message.contains("网络超时"));
        assert!(message.contains("已回读当前状态为开启"));assert!(message.contains("部分设备"));
        assert!(!message.contains("设备已开启"));
        assert!(power_outcome(Ok("已接收".into()),Err("回读超时".into()),"test",true).is_err());
    }

    #[test]
    fn gateway_acceptance_without_readback_does_not_claim_success() {
        let device=Device{did:"test".into(),power:None,..Device::default()};
        let result=power_outcome(Ok("网关已接收".into()),Ok((vec![device],0)),"test",true).unwrap();
        let Outcome::Devices{devices,message,..}=result else{panic!("expected readback");};
        assert!(devices[0].power.is_none());assert!(message.contains("尚未返回目标状态"));
        assert!(!message.contains("已回读确认"));
    }

    #[test]
    fn cancellation_invalidates_inflight_generation_and_sensitive_qr() {
        let old=Arc::new(AtomicBool::new(false));
        let mut state=State{client:None,snapshot:Snapshot{qr_png:Some(vec![1]),busy:true,pending_did:Some("test".into()),..Snapshot::default()},generation:4,cancel:old.clone(),in_flight:true,next_refresh:Instant::now()};
        state.cancel();assert!(old.load(Ordering::Relaxed));assert_eq!(state.generation,5);assert!(!state.in_flight);assert!(!state.snapshot.busy);assert!(state.snapshot.qr_png.is_none());assert!(state.snapshot.pending_did.is_none());
    }
}
