use super::{protocol::{self, Properties, value_string}, Device};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::{HashMap, HashSet}, io::{Cursor, Read}, sync::{atomic::{AtomicBool,Ordering}, Arc}, time::{Duration, Instant}};

const ACCOUNT: &str = "https://account.xiaomi.com/pass/serviceLogin?_json=true&sid=mijia&_locale=zh_CN";
const API: &str = "https://api.mijia.tech/app";
const EXPIRED: &str = "米家登录已过期，请重新扫码";
const TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Auth {
    ua: String,
    #[serde(rename="deviceId")]
    device_id: String,
    pass_o: String,
    #[serde(rename="passToken")]
    pass_token: String,
    #[serde(rename="userId", deserialize_with="string_or_number")]
    user_id: String,
    #[serde(rename="cUserId")]
    cuser_id: String,
    #[serde(rename="serviceToken")]
    service_token: String,
    ssecurity: String,
}

fn string_or_number<'de,D:serde::Deserializer<'de>>(value:D)->Result<String,D::Error> {
    Value::deserialize(value).map(|v|value_string(&v))
}

impl Auth {
    fn new() -> Result<Self,String> {
        let pass_o=protocol::random_hex(8)?;
        let a=protocol::random_hex(20)?.to_ascii_uppercase();
        let b=protocol::random_hex(16)?.to_ascii_uppercase();
        let c=protocol::random_hex(16)?.to_ascii_uppercase();
        let d=protocol::random_hex(20)?.to_ascii_uppercase();
        Ok(Self { ua:format!("Android-15-11.0.701-Xiaomi-23046RP50C-OS2.0.212.0.VMYCNXM-{a}-CN-{c}-{b}-SmartHome-MI_APP_STORE-{a}|{d}|{pass_o}-64"),device_id:protocol::random_hex(8)?,pass_o,..Self::default() })
    }
    fn valid(&self) -> bool {
        [&self.ua,&self.device_id,&self.ssecurity,&self.service_token,&self.cuser_id,&self.user_id].iter().all(|s|!s.is_empty() && s.len()<4096 && !s.contains(['\r','\n',';']))
    }
    fn update(&mut self, value:&Value) {
        for (key,target) in [("ssecurity",&mut self.ssecurity),("userId",&mut self.user_id),("cUserId",&mut self.cuser_id),("passToken",&mut self.pass_token)] {
            let text=value_string(&value[key]); if !text.is_empty(){*target=text;}
        }
    }
}

pub(super) fn load_auth() -> Result<Option<Auth>,String> {
    #[cfg(windows)] {
        let entry=keyring::Entry::new("Daozai.MiHome","default").map_err(|_|"无法打开 Windows 凭据管理器")?;
        match entry.get_password() {
            Ok(raw) => {
                let auth:Auth=serde_json::from_str(&raw).map_err(|_|EXPIRED)?;
                if auth.valid(){Ok(Some(auth))}else{Err(EXPIRED.into())}
            },
            Err(keyring::Error::NoEntry)=>Ok(None),
            Err(_)=>Err("无法读取已保存的米家凭据，请稍后重试".into()),
        }
    }
    #[cfg(not(windows))] { Ok(None) }
}

pub(super) fn save_auth(auth:&Auth)->Result<(),String> {
    if !auth.valid(){return Err(EXPIRED.into());}
    #[cfg(windows)] {
        keyring::Entry::new("Daozai.MiHome","default").map_err(|_|"无法打开 Windows 凭据管理器")?
            .set_password(&serde_json::to_string(auth).map_err(|_|"无法保存米家凭据")?)
            .map_err(|_|"登录成功，但 Windows 凭据保存失败；退出后需重新扫码".into())
    }
    #[cfg(not(windows))] { Err("当前系统不支持安全保存米家登录".into()) }
}

pub(super) fn delete_auth()->Result<(),String> {
    #[cfg(windows)] {
        match keyring::Entry::new("Daozai.MiHome","default").map_err(|_|"无法打开 Windows 凭据管理器")?.delete_credential(){
            Ok(())|Err(keyring::Error::NoEntry)=>Ok(()),
            Err(_)=>Err("清除本机米家凭据失败，请稍后重试退出登录".into()),
        }
    }
    #[cfg(not(windows))] { Ok(()) }
}

#[derive(Clone)]
struct Cookie { name:String, value:String, domain:String, host_only:bool, path:String }

fn trusted_url(raw:&str)->Result<url::Url,String> {
    let url=url::Url::parse(raw).map_err(|_|"米家返回了无效的登录地址")?;
    let host=url.host_str().unwrap_or("");
    let allowed=["xiaomi.com","mi.com","mijia.tech"].iter().any(|d|host==*d||host.ends_with(&format!(".{d}")));
    if url.scheme()!="https" || !url.username().is_empty() || url.password().is_some() || url.port_or_known_default()!=Some(443) || !allowed {return Err("米家返回了不受信任的登录地址".into());}
    Ok(url)
}

fn network_error(error:ureq::Error)->String {
    match error {
        ureq::Error::Status(401|403,_)=>EXPIRED.into(),
        ureq::Error::Status(429,_)=>"米家请求过于频繁，请稍后刷新".into(),
        ureq::Error::Status(code,_)=>format!("米家服务暂时不可用（HTTP {code}）"),
        _=>"无法连接米家服务，请检查网络、系统时间或代理后重试".into(),
    }
}

fn body(response:ureq::Response, max:u64)->Result<Vec<u8>,String> {
    let mut bytes=Vec::new();
    response.into_reader().take(max+1).read_to_end(&mut bytes).map_err(|_|"米家响应读取失败")?;
    if bytes.len() as u64>max{return Err("米家响应过大".into());}
    Ok(bytes)
}
fn account_json(response:ureq::Response)->Result<Value,String> {
    let bytes=body(response,1024*1024)?;
    let text=std::str::from_utf8(&bytes).map_err(|_|"米家登录响应无效")?;
    serde_json::from_str(text.trim().strip_prefix("&&&START&&&").unwrap_or(text.trim())).map_err(|_|"米家登录响应无效".into())
}

pub(super) enum LoginStart { Complete, Qr { png:Vec<u8>, poll_url:String } }

#[derive(Clone)]
pub(super) struct Client {
    pub auth:Auth,
    agent:ureq::Agent,
    cookies:Vec<Cookie>,
    specs:HashMap<String,(Properties,Instant)>,
    spec_failures:HashMap<String,Instant>,
    pub properties:HashMap<String,Properties>,
}

impl Client {
    pub fn new(auth:Option<Auth>)->Result<Self,String> {
        Ok(Self { auth:match auth{Some(auth)=>auth,None=>Auth::new()?}, agent:ureq::AgentBuilder::new().redirects(0).timeout_connect(Duration::from_secs(8)).timeout(TIMEOUT).build(), cookies:Vec::new(),specs:HashMap::new(),spec_failures:HashMap::new(),properties:HashMap::new() })
    }
    pub fn authenticated(&self)->bool {self.auth.valid()}

    fn accept_cookies(&mut self, url:&url::Url, response:&ureq::Response) {
        let host=url.host_str().unwrap_or("");
        for header in response.all("set-cookie") {
            let mut parts=header.split(';');
            let Some((name,value))=parts.next().and_then(|p|p.split_once('='))else{continue;};
            if name.is_empty()||value.contains(['\r','\n']) {continue;}
            let mut cookie=Cookie{name:name.trim().into(),value:value.trim().into(),domain:host.into(),host_only:true,path:"/".into()};
            for part in parts {
                if let Some((k,v))=part.trim().split_once('=') {
                    if k.eq_ignore_ascii_case("domain") {cookie.domain=v.trim_start_matches('.').to_ascii_lowercase();cookie.host_only=false;}
                    if k.eq_ignore_ascii_case("path") && v.starts_with('/') {cookie.path=v.into();}
                }
            }
            if cookie.domain!=host && !host.ends_with(&format!(".{}",cookie.domain)){continue;}
            if !cookie.domain.contains('.') {continue;}
            self.cookies.retain(|old|!(old.name==cookie.name&&old.domain==cookie.domain&&old.path==cookie.path));
            self.cookies.push(cookie);
        }
    }

    fn cookie_header(&self,url:&url::Url)->String {
        let host=url.host_str().unwrap_or("");
        let mut values:Vec<String>=self.cookies.iter().filter(|c|(c.domain==host||!c.host_only&&host.ends_with(&format!(".{}",c.domain)))&&url.path().starts_with(&c.path)).map(|c|format!("{}={}",c.name,c.value)).collect();
        if host=="account.xiaomi.com" {
            for (name,value) in [("deviceId",&self.auth.device_id),("pass_o",&self.auth.pass_o),("passToken",&self.auth.pass_token),("userId",&self.auth.user_id),("cUserId",&self.auth.cuser_id)] {
                if !value.is_empty()&&!value.contains([';','\r','\n'])&&!self.cookies.iter().any(|c|c.name==name&&c.domain==host){values.push(format!("{name}={value}"));}
            }
            values.push("uLocale=zh_CN".into());
        }
        values.join("; ")
    }

    fn get_account(&mut self,raw:&str,timeout:Duration)->Result<ureq::Response,String> {
        let mut url=trusted_url(raw)?;
        for _ in 0..8 {
            let response=self.agent.get(url.as_str()).timeout(timeout).set("User-Agent",&self.auth.ua).set("Cookie",&self.cookie_header(&url)).call().map_err(network_error)?;
            self.accept_cookies(&url,&response);
            if (300..400).contains(&response.status()) {
                let next=response.header("location").and_then(|p|url.join(p).ok()).ok_or("米家登录跳转无效")?;
                url=trusted_url(next.as_str())?;
            } else {return Ok(response);}
        }
        Err("米家登录跳转次数过多".into())
    }

    fn complete_callback(&mut self,data:&Value)->Result<(),String> {
        self.auth.update(data);
        let location=data["location"].as_str().ok_or("米家登录未返回回调地址")?;
        let response=self.get_account(location,TIMEOUT)?;
        let _=body(response,1024*1024)?;
        if let Some(cookie)=self.cookies.iter().rev().find(|c|c.name=="serviceToken"&&!c.value.is_empty()) {self.auth.service_token=cookie.value.clone();}
        if let Some(cookie)=self.cookies.iter().rev().find(|c|c.name=="cUserId"&&!c.value.is_empty()) {self.auth.cuser_id=cookie.value.clone();}
        if !self.auth.valid(){return Err("扫码确认尚未完成，或米家未返回完整凭据，请重新登录".into());}
        Ok(())
    }

    pub fn begin_login(&mut self)->Result<LoginStart,String> {
        let response=self.get_account(ACCOUNT,TIMEOUT)?;
        let data=account_json(response)?;
        if data["code"].as_i64()==Some(0) && data["ssecurity"].as_str().is_some() {
            self.complete_callback(&data)?; return Ok(LoginStart::Complete);
        }
        let location=trusted_url(data["location"].as_str().ok_or("无法获取米家扫码登录地址")?)?;
        let mut url=url::Url::parse("https://account.xiaomi.com/longPolling/loginUrl").unwrap();
        let pairs:Vec<(String,String)>=location.query_pairs().into_owned().collect();
        url.query_pairs_mut().extend_pairs(pairs).extend_pairs([("theme",""),("bizDeviceType",""),("_hasLogo","false"),("_qrsize","240")]).append_pair("_dc",&chrono::Utc::now().timestamp_millis().to_string());
        let response=self.get_account(url.as_str(),TIMEOUT)?;
        let qr=account_json(response)?;
        if qr["code"].as_i64().unwrap_or(0)!=0 {return Err("无法获取米家二维码，请稍后重试".into());}
        let poll_url=qr["lp"].as_str().ok_or("米家未返回扫码确认地址")?.to_owned();
        trusted_url(&poll_url)?;
        let png_url=qr["qr"].as_str().ok_or("米家未返回二维码图片")?;
        let response=self.get_account(png_url,TIMEOUT)?;
        let bytes=body(response,1024*1024)?;
        let reader=image::ImageReader::new(Cursor::new(&bytes)).with_guessed_format().map_err(|_|"二维码图片无效")?;
        let (w,h)=reader.into_dimensions().map_err(|_|"二维码图片无效")?;
        if w==0||h==0||w>2048||h>2048{return Err("二维码图片尺寸异常".into());}
        let image=image::load_from_memory(&bytes).map_err(|_|"二维码图片无效")?;
        let mut png=Cursor::new(Vec::new());image.write_to(&mut png,image::ImageFormat::Png).map_err(|_|"二维码图片无效")?;
        Ok(LoginStart::Qr{png:png.into_inner(),poll_url})
    }

    pub fn wait_login(&mut self,poll_url:&str,cancel:&Arc<AtomicBool>)->Result<(),String> {
        let deadline=Instant::now()+Duration::from_secs(150);
        while Instant::now()<deadline && !cancel.load(Ordering::Relaxed) {
            // Xiaomi uses long polling. Bounded requests allow cancelled sessions
            // to finish promptly; cancelled results are also rejected by generation.
            match self.get_account(poll_url,Duration::from_secs(20)) {
                Ok(response)=>{
                    let data=account_json(response)?;
                    if cancel.load(Ordering::Relaxed){return Err("扫码已取消".into());}
                    if data["code"].as_i64().unwrap_or(0)==0 && data["ssecurity"].as_str().is_some(){return self.complete_callback(&data);}
                    return Err("二维码已过期或登录未确认，请刷新二维码".into());
                },
                Err(error) if error=="无法连接米家服务，请检查网络、系统时间或代理后重试"=>{
                    // DNS/proxy failures can return immediately. Back off rather
                    // than hammering the login endpoint until QR expiry.
                    for _ in 0..20 {
                        if cancel.load(Ordering::Relaxed){break;}
                        std::thread::sleep(Duration::from_millis(50));
                    }
                },
                Err(error)=>return Err(error),
            }
        }
        Err(if cancel.load(Ordering::Relaxed){"扫码已取消"}else{"二维码已过期，请刷新二维码"}.into())
    }

    fn api_once(&self,uri:&str,data:&Value)->Result<Value,String> {
        if !self.auth.valid(){return Err(EXPIRED.into());}
        let nonce=protocol::nonce()?;
        let params=protocol::encode(uri,data,&self.auth.ssecurity,&nonce)?;
        let form:Vec<(&str,&str)>=params.iter().map(|(k,v)|(k.as_str(),v.as_str())).collect();
        let cookie=format!("cUserId={};yetAnotherServiceToken={};serviceToken={};timezone_id=Asia/Shanghai;timezone=GMT+08:00;is_daylight=0;dst_offset=0;channel=MI_APP_STORE;countryCode=CN;PassportDeviceId={};locale=zh_CN",self.auth.cuser_id,self.auth.service_token,self.auth.service_token,self.auth.device_id);
        let response=self.agent.post(&format!("{API}{uri}")).set("User-Agent",&self.auth.ua).set("Cookie",&cookie).set("Accept-Encoding","identity").set("miot-accept-encoding","GZIP").set("miot-encrypt-algorithm","ENCRYPT-RC4").set("x-xiaomi-protocal-flag-cli","PROTOCAL-HTTP2").send_form(&form).map_err(network_error)?;
        let bytes=body(response,protocol::MAX_BODY)?;
        let value=protocol::decode(&bytes,&self.auth.ssecurity,&nonce)?;
        let code=value["code"].as_i64().unwrap_or(-1);
        if code!=0 {return Err(if matches!(code,3|-3|401|403|-10001){EXPIRED.into()}else{format!("米家接口返回错误（{code}），请稍后刷新")});}
        value.get("result").cloned().ok_or_else(||"米家响应缺少结果".into())
    }

    fn api(&mut self,uri:&str,data:&Value)->Result<Value,String> {
        match self.api_once(uri,data) {
            Err(error) if error==EXPIRED=>{
                let response=self.get_account(ACCOUNT,TIMEOUT)?;
                let value=account_json(response)?;
                if value["code"].as_i64()!=Some(0){return Err(EXPIRED.into());}
                self.complete_callback(&value)?;
                // Only retry reads. A write may have reached the device before
                // the response failed; it must never be replayed automatically.
                if uri.ends_with("/set"){return Err("登录已刷新，请再次点击开关".into());}
                self.api_once(uri,data)
            },
            result=>result,
        }
    }

    fn spec(&mut self,kind:&str)->Result<Properties,String> {
        if kind.is_empty(){return Ok(Properties::default());}
        if let Some((properties,at))=self.specs.get(kind).filter(|(_,at)|at.elapsed()<Duration::from_secs(24*3600)) {let _=at;return Ok(properties.clone());}
        if self.spec_failures.get(kind).is_some_and(|at|at.elapsed()<Duration::from_secs(120)){return Err("设备规格暂时无法读取".into());}
        // A model can appear many times in one home; back off failed models
        // instead of waiting for the same timeout once for every device.
        let fetched=(||{
            let response=self.agent.get("https://miot-spec.org/miot-spec-v2/instance").timeout(Duration::from_secs(8)).query("type",kind).call().map_err(|_|"设备规格暂时无法读取")?;
            let bytes=body(response,2*1024*1024)?;
            serde_json::from_slice::<Value>(&bytes).map_err(|_|"设备规格数据无效".to_owned())
        })();
        let value=match fetched{Ok(value)=>value,Err(error)=>{self.spec_failures.insert(kind.into(),Instant::now());return Err(error);}};
        let result=protocol::properties(&value);
        self.spec_failures.remove(kind);
        self.specs.insert(kind.into(),(result.clone(),Instant::now()));
        Ok(result)
    }

    pub fn fetch_devices(&mut self,stop:&Arc<AtomicBool>,mut progress:impl FnMut(Vec<Device>))->Result<(Vec<Device>,usize),String> {
        if stop.load(Ordering::Relaxed){return Err("刷新已取消".into());}
        let result=self.api("/v2/homeroom/gethome_merged",&json!({"fg":true,"fetch_share":true,"fetch_share_dev":true,"fetch_cariot":true,"limit":300,"app_ver":7,"plat_form":0}))?;
        let homes=result["homelist"].as_array().ok_or("米家家庭列表格式无效")?;
        let rooms=protocol::room_map(homes);
        let mut raw=Vec::new();
        for home in homes.iter().take(100) {
            if stop.load(Ordering::Relaxed){return Err("刷新已取消".into());}
            let home_id=value_string(&home["id"]).parse::<u64>().map_err(|_|"米家家庭编号无效")?;
            let owner=value_string(&home["uid"]).parse::<u64>().map_err(|_|"米家家庭归属无效")?;
            let mut start=String::new();
            let mut cursors=HashSet::new();
            for _ in 0..50 {
                if stop.load(Ordering::Relaxed){return Err("刷新已取消".into());}
                let result=self.api("/home/home_device_list",&json!({"home_owner":owner,"home_id":home_id,"limit":200,"start_did":start,"get_split_device":true,"support_smart_home":true,"get_cariot_device":true,"get_third_device":true}))?;
                if let Some(devices)=result["device_info"].as_array(){for device in devices{raw.push((device.clone(),home["name"].as_str().unwrap_or("未命名家庭").to_owned()));}}
                start=value_string(&result["max_did"]);
                if !result["has_more"].as_bool().unwrap_or(false)||start.is_empty(){break;}
                if !cursors.insert(start.clone()){return Err("米家设备分页重复，请稍后刷新".into());}
            }
        }
        // Individual shared devices need not belong to a shared home.
        if stop.load(Ordering::Relaxed){return Err("刷新已取消".into());}
        let mut failures=0;
        match self.api("/v2/home/device_list_page",&json!({"ssid":"<unknown ssid>","bssid":"02:00:00:00:00:00","getVirtualModel":true,"getHuamiDevices":1,"get_split_device":true,"support_smart_home":true,"get_cariot_device":true,"get_third_device":true,"get_phone_device":true,"get_miwear_device":true})) {
            Ok(result)=>for device in result["list"].as_array().into_iter().flatten(){if device.get("owner").is_some_and(|v|v!=&Value::Bool(false)&&!v.is_null()){raw.push((device.clone(),"共享设备".into()));}},
            Err(error) if error==EXPIRED=>return Err(error),
            Err(_)=>failures+=1,
        }
        let mut devices=Vec::new();let mut seen=HashSet::new();let mut kinds=HashMap::new();
        for (value,fallback_home) in raw {
            let did=value_string(&value["did"]);
            if did.is_empty()||!seen.insert(did.clone()){continue;}
            let (home,room)=rooms.get(&did).cloned().unwrap_or((fallback_home,"未分配房间".into()));
            kinds.insert(did.clone(),value["spec_type"].as_str().unwrap_or("").to_owned());
            devices.push(Device{did:did.clone(),name:value["name"].as_str().unwrap_or(&did).into(),model:value["model"].as_str().unwrap_or("").into(),home,room,online:value["isOnline"].as_bool().unwrap_or(false),..Device::default()});
        }
        devices.sort_by(|a,b|(&a.home,&a.room,&a.name,&a.did).cmp(&(&b.home,&b.room,&b.name,&b.did)));
        progress(devices.clone());self.properties.clear();
        for device in &mut devices {
            if stop.load(Ordering::Relaxed){return Err("刷新已取消".into());}
            match self.spec(kinds.get(&device.did).map(String::as_str).unwrap_or("")) {
                Ok(properties)=>{device.writable=properties.power.as_ref().is_some_and(|p|p.writable);self.properties.insert(device.did.clone(),properties);},
                Err(_)=>failures+=1,
            }
        }
        let mut queries=Vec::new();
        for device in devices.iter().filter(|d|d.online) {
            if let Some(properties)=self.properties.get(&device.did){for property in [&properties.battery,&properties.power].into_iter().flatten(){queries.push(property.query(&device.did));}}
        }
        for batch in queries.chunks(40) {
            if stop.load(Ordering::Relaxed){return Err("刷新已取消".into());}
            match self.api("/miotspec/prop/get",&json!({"params":batch,"datasource":1})) {
                Ok(values)=>apply_values(&mut devices,&self.properties,&values),
                Err(error) if error==EXPIRED=>return Err(error),
                Err(_)=>failures+=1,
            }
        }
        Ok((devices,failures))
    }

    pub fn set_power(&mut self,device:&Device,on:bool)->Result<String,String> {
        if !device.online{return Err("设备离线，无法控制".into());}
        let property=self.properties.get(&device.did).and_then(|p|p.power.clone()).filter(|p|p.writable).ok_or("该设备没有可写的电源开关")?;
        let mut request=property.query(&device.did);request["value"]=Value::Bool(on);
        let result=self.api("/miotspec/prop/set",&json!({"params":[request]}))?;
        let result=result.as_array().and_then(|v|v.iter().find(|v|value_string(&v["did"])==device.did&&property.matches(v))).ok_or("米家未返回此设备的控制结果，请刷新检查")?;
        match result["code"].as_i64(){
            Some(0)=>Ok("指令已发送，正在回读设备状态".into()),
            Some(1)=>Ok("网关已接收指令，等待设备确认；请以回读状态为准".into()),
            Some(code)=>Err(format!("设备未接受开关指令（{code}）")),
            None=>Err("米家控制响应无效，请刷新检查".into()),
        }
    }
}

fn apply_values(devices:&mut [Device],properties:&HashMap<String,Properties>,values:&Value) {
    for value in values.as_array().into_iter().flatten() {
        if value["code"].as_i64()!=Some(0){continue;}
        let did=value_string(&value["did"]);
        let Some(device)=devices.iter_mut().find(|d|d.did==did)else{continue;};
        let Some(properties)=properties.get(&did)else{continue;};
        if properties.battery.as_ref().is_some_and(|p|p.matches(value)){device.battery=protocol::percentage(&value["value"]);}
        if properties.power.as_ref().is_some_and(|p|p.matches(value)){device.power=value["value"].as_bool();}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancelled_refresh_stops_before_auth_or_network_requests() {
        let mut client=Client::new(None).unwrap();
        let cancelled=Arc::new(AtomicBool::new(true));
        let result=client.fetch_devices(&cancelled,|_|panic!("cancelled refresh cannot publish data"));
        assert_eq!(result.unwrap_err(),"刷新已取消");
    }

    #[test]
    #[ignore = "requires live Xiaomi network access; does not load credentials or poll login"]
    fn live_qr_smoke() {
        let mut client=Client::new(None).unwrap();
        match client.begin_login().expect("fresh anonymous Xiaomi QR request") {
            LoginStart::Qr{png,poll_url}=>{
                assert!(trusted_url(&poll_url).is_ok());
                assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
                let image=image::load_from_memory(&png).expect("valid QR image");
                assert!((100..=2048).contains(&image.width()));
                assert!((100..=2048).contains(&image.height()));
            },
            LoginStart::Complete=>panic!("new anonymous client unexpectedly had an authenticated session"),
        }
    }

    #[test]
    fn login_redirects_only_allow_https_xiaomi_hosts() {
        for url in ["https://account.xiaomi.com/login","https://sts.api.io.mi.com/sts","https://api.mijia.tech/sts"]{assert!(trusted_url(url).is_ok());}
        for url in ["http://account.xiaomi.com/","https://account.xiaomi.com.evil.test/","https://evilxiaomi.com/","https://user@account.xiaomi.com/","https://account.xiaomi.com:8443/"]{assert!(trusted_url(url).is_err());}
    }
    #[test]
    fn auth_user_id_accepts_numeric_and_string_and_rejects_header_injection() {
        let a:Auth=serde_json::from_value(json!({"userId":123})).unwrap();assert_eq!(a.user_id,"123");
        let mut auth=Auth::new().unwrap();auth.ssecurity="x".into();auth.service_token="token".into();auth.cuser_id="user".into();auth.user_id="1".into();assert!(auth.valid());
        auth.service_token="token; injected=1".into();assert!(!auth.valid());
    }
    #[test]
    fn property_results_require_device_property_success_and_correct_types() {
        let mut devices=vec![Device{did:"one".into(),..Device::default()}];
        let properties=HashMap::from([("one".into(),Properties{battery:Some(protocol::Property{siid:3,piid:1,writable:false}),power:Some(protocol::Property{siid:2,piid:1,writable:true})})]);
        apply_values(&mut devices,&properties,&json!([
            {"did":"other","siid":3,"piid":1,"code":0,"value":88},
            {"did":"one","siid":3,"piid":1,"code":-1,"value":88},
            {"did":"one","siid":2,"piid":1,"code":0,"value":1}
        ]));assert!(devices[0].battery.is_none());assert!(devices[0].power.is_none());
        apply_values(&mut devices,&properties,&json!([{"did":"one","siid":3,"piid":1,"code":0,"value":19},{"did":"one","siid":2,"piid":1,"code":0,"value":false}]));
        assert_eq!(devices[0].battery,Some(19));assert_eq!(devices[0].power,Some(false));
    }
}
