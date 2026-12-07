//! Local Clash / Mihomo external-controller integration.
//! API reference: https://wiki.metacubex.one/api/
//! Only loopback controllers are accepted; credentials are DPAPI encrypted.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::HashMap, io::Read, sync::{mpsc, Arc, atomic::{AtomicBool, Ordering}}, time::{Duration, Instant}};

#[path = "clash_system_proxy.rs"]
pub(crate) mod system_proxy;

#[derive(Clone, Serialize, Deserialize)]
pub struct Config {
    pub endpoint: String,
    pub secret: String,
}
impl Default for Config {
    fn default() -> Self { Self { endpoint: "http://127.0.0.1:9090".into(), secret: String::new() } }
}
impl Config {
    fn path() -> std::path::PathBuf { crate::model::config_dir().join("credentials/clash.bin") }
    pub fn exists() -> bool { Self::path().is_file() }
    pub fn load() -> Result<Self, String> {
        let path = Self::path();
        if !path.exists() { return Ok(Self::default()); }
        let bytes = std::fs::read(path).map_err(|_| "无法读取 Clash 连接配置")?;
        if bytes.len() > 16384 { return Err("Clash 配置文件过大".into()); }
        let config: Self = serde_json::from_slice(&protect(&bytes, false)?)
            .map_err(|_| "Clash 连接配置损坏，请重新填写")?;
        config.validate()?;
        Ok(config)
    }
    /// Explicit user action only. Read the existing FlClash / Clash for Windows file into
    /// editable fields; do not persist credentials or contact the controller.
    pub fn import_local() -> Result<Self, String> {
        parse_local_config(&Self::local_config_text()?)
    }
    fn local_config_text() -> Result<String, String> {
        let flclash = std::env::var_os("APPDATA").map(std::path::PathBuf::from)
            .map(|root|root.join("com.follow/clash/config.yaml")).filter(|path|path.is_file());
        let path = flclash.or_else(||std::env::var_os("USERPROFILE").map(std::path::PathBuf::from)
            .map(|root|root.join(".config/clash/config.yaml")))
            .ok_or("无法定位本机 Clash 配置目录")?;
        let file = std::fs::File::open(path).map_err(|_| "未找到本机 Clash 配置，请手动填写控制器地址和 Secret")?;
        let mut bytes = Vec::new();
        file.take(1024 * 1024 + 1).read_to_end(&mut bytes).map_err(|_| "读取本机 Clash 配置失败")?;
        if bytes.len() > 1024 * 1024 { return Err("本机 Clash 配置超过 1 MB，请手动填写连接信息".into()); }
        String::from_utf8(bytes).map_err(|_| "本机 Clash 配置不是 UTF-8 文本，请手动填写".into())
    }
    pub fn validate(&self) -> Result<(), String> {
        normalize_endpoint(&self.endpoint)?;
        if self.secret.len() > 4096 || self.secret.chars().any(char::is_control) {
            return Err("API Secret 格式无效".into());
        }
        Ok(())
    }
    pub fn save(&self) -> Result<(), String> {
        self.validate()?;
        let config = Self { endpoint: normalize_endpoint(&self.endpoint)?, secret: self.secret.clone() };
        let raw = serde_json::to_vec(&config).map_err(|_| "无法保存 Clash 连接配置")?;
        let bytes = protect(&raw, true)?;
        let path = Self::path();
        std::fs::create_dir_all(path.parent().unwrap()).map_err(|_| "无法创建 Clash 配置目录")?;
        crate::model::atomic_write(&path, &bytes).map_err(|_| "无法保存 Clash 连接配置".into())
    }
}

/// A deliberately small YAML scalar reader. Importing two connection fields
/// must not interpret aliases, tags, block scalars, or nested profile content.
fn yaml_connection_scalar(raw: &str) -> Result<String, String> {
    const ERROR: &str = "本机连接字段包含不支持的 YAML 写法，请手动填写";
    fn suffix_ok(tail: &str) -> bool {
        tail.is_empty() || tail.chars().next().is_some_and(char::is_whitespace)
            && { let text=tail.trim(); text.is_empty() || text.starts_with('#') }
    }
    let raw=raw.trim();
    if raw.is_empty() || raw.starts_with('#') { return Ok(String::new()); }
    if raw.starts_with('\'') {
        let mut value=String::new();
        let mut chars=raw.char_indices().skip(1).peekable();
        while let Some((index,ch))=chars.next() {
            if ch=='\'' {
                if chars.peek().is_some_and(|(_,next)|*next=='\'') {chars.next();value.push('\'');}
                else {return if suffix_ok(&raw[index+1..]) {Ok(value)}else{Err(ERROR.into())};}
            } else {value.push(ch);}
        }
        return Err(ERROR.into());
    }
    if raw.starts_with('"') {
        let mut escaped=false;
        for (index,ch) in raw.char_indices().skip(1) {
            if escaped {escaped=false;continue;}
            if ch=='\\' {escaped=true;continue;}
            if ch=='"' {
                if !suffix_ok(&raw[index+1..]) {return Err(ERROR.into());}
                // JSON is a safe subset of YAML double-quote escapes. Unsupported
                // YAML escapes fail here instead of silently changing the secret.
                return serde_json::from_str::<String>(&raw[..index+1]).map_err(|_|ERROR.into());
            }
        }
        return Err(ERROR.into());
    }
    if raw.starts_with(['|','>','*','&','!','[',']','{','}',',','@','`']) {return Err(ERROR.into());}
    let mut end=raw.len();let mut previous_space=false;
    for (index,ch) in raw.char_indices() {
        if ch=='#'&&previous_space {end=index;break;}
        previous_space=ch.is_whitespace();
    }
    let value=raw[..end].trim_end();
    if value.contains(": ") || value.contains(":\t") {return Err(ERROR.into());}
    if matches!(value,"~"|"null"|"Null"|"NULL"){Ok(String::new())}else{Ok(value.into())}
}

fn parse_local_config(text: &str) -> Result<Config, String> {
    let mut endpoint=None;let mut secret=None;let mut last_connection_field=false;
    for line in text.trim_start_matches('\u{feff}').lines() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {continue;}
        if line.chars().next().is_some_and(char::is_whitespace) {
            if last_connection_field {return Err("本机连接字段使用了多行 YAML，请手动填写".into());}
            continue;
        }
        last_connection_field=false;
        let Some((key,raw))=line.split_once(':') else {continue;};
        let key=key.trim();
        let key=if key.starts_with(['\'','"']){yaml_connection_scalar(key)?}else{key.to_owned()};
        let destination=match key.as_str() {"external-controller"=>&mut endpoint,"secret"=>&mut secret,_=>continue};
        last_connection_field=true;
        if destination.is_some() {return Err("本机 Clash 配置含重复连接字段，请手动填写".into());}
        *destination=Some(yaml_connection_scalar(raw)?);
    }
    let endpoint=endpoint.filter(|v|!v.is_empty()).ok_or("客户端未启用 External Controller，请先在 FlClash / Clash 中配置控制接口")?;
    let config=Config{endpoint:normalize_endpoint(&endpoint)?,secret:secret.unwrap_or_default()};
    config.validate()?;
    Ok(config)
}

#[cfg(windows)]
fn protect(raw: &[u8], encrypt: bool) -> Result<Vec<u8>, String> {
    use windows::Win32::{Foundation::{HLOCAL, LocalFree}, Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN}};
    let input = CRYPT_INTEGER_BLOB { cbData: raw.len().try_into().map_err(|_| "配置过大")?, pbData: raw.as_ptr().cast_mut() };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        let result = if encrypt { CryptProtectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output) }
            else { CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output) };
        result.map_err(|_| "无法访问 Windows 加密保存的 Clash 配置")?;
        let bytes = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        let _ = LocalFree(HLOCAL(output.pbData.cast()));
        Ok(bytes)
    }
}
#[cfg(not(windows))]
fn protect(_: &[u8], _: bool) -> Result<Vec<u8>, String> { Err("Clash 配置加密需要 Windows".into()) }

fn normalize_endpoint(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    let with_scheme = if raw.contains("://") { raw.to_owned() } else { format!("http://{raw}") };
    let mut url = url::Url::parse(&with_scheme).map_err(|_| "控制接口地址格式不正确")?;
    if !matches!(url.scheme(), "http" | "https") || !url.username().is_empty() || url.password().is_some()
        || url.query().is_some() || url.fragment().is_some() || url.path() != "/" {
        return Err("请填写本机控制接口地址，如 http://127.0.0.1:9090".into());
    }
    match url.host() {
        Some(url::Host::Ipv4(ip)) if ip.is_loopback() => {},
        Some(url::Host::Ipv6(ip)) if ip.is_loopback() => {},
        Some(url::Host::Domain("localhost")) => { url.set_host(Some("127.0.0.1")).map_err(|_| "控制接口地址无效")?; },
        _ => return Err("只支持本机控制接口（127.0.0.1 或 ::1）".into()),
    }
    Ok(url.to_string().trim_end_matches('/').to_owned())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DelayState {
    Untested,
    Testing,
    Ms(u32),
    Timeout,
}

#[derive(Clone, Debug, Default)]
pub struct Group { pub name: String, pub now: String, pub options: Vec<String> }
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub connected: bool,
    pub version: String,
    pub mode: String,
    pub tun_enabled: bool,
    pub groups: Vec<Group>,
    pub delays: HashMap<String, DelayState>,
    pub upload_total: u64,
    pub download_total: u64,
    pub upload_rate: u64,
    pub download_rate: u64,
    pub connections: usize,
    pub message: String,
    pub busy: bool,
}
#[derive(Clone, Debug)]
pub enum Command {
    Refresh,
    SetMode(String),
    Select { group: String, proxy: String },
    CloseAllConnections,
}

struct Client { endpoint: String, secret: String, agent: ureq::Agent }
impl Client {
    fn new(config: Config) -> Result<Self, String> {
        config.validate()?;
        Ok(Self { endpoint: normalize_endpoint(&config.endpoint)?, secret: config.secret,
            agent: ureq::AgentBuilder::new().try_proxy_from_env(false).redirects(0)
                .timeout_connect(Duration::from_secs(2)).timeout(Duration::from_secs(4)).build() })
    }
    fn request(&self, method: &str, path: &str, payload: Option<&Value>) -> Result<ureq::Response, String> {
        let mut request = self.agent.request(method, &format!("{}{path}", self.endpoint)).set("Accept", "application/json");
        if !self.secret.is_empty() { request = request.set("Authorization", &format!("Bearer {}", self.secret)); }
        let result = match payload {
            Some(body) => request.set("Content-Type", "application/json").send_string(&body.to_string()),
            None => request.call(),
        };
        let response = result.map_err(|error| match error {
            ureq::Error::Status(401 | 403, _) => "Clash 拒绝访问，请检查 API Secret".into(),
            ureq::Error::Status(404, _) => "未找到控制接口，请检查端口（不是代理端口）".into(),
            ureq::Error::Status(code, _) => format!("Clash 请求失败（HTTP {code}）"),
            _ => "无法连接 Clash，请启动客户端并启用 External Controller".into(),
        })?;
        if !(200..300).contains(&response.status()) { return Err("Clash 控制接口发生重定向，已停止请求".into()); }
        Ok(response)
    }
    fn get(&self, path: &str) -> Result<Value, String> {
        let mut bytes = Vec::new();
        self.request("GET", path, None)?.into_reader().take(4 * 1024 * 1024 + 1).read_to_end(&mut bytes)
            .map_err(|_| "读取 Clash 响应失败")?;
        if bytes.len() > 4 * 1024 * 1024 { return Err("Clash 返回的数据过大".into()); }
        serde_json::from_slice(&bytes).map_err(|_| "控制端口返回了无效数据，请检查地址".into())
    }
    fn snapshot(&self) -> Result<Snapshot, String> {
        let version = self.get("/version")?["version"].as_str().filter(|s| !s.is_empty())
            .ok_or("这个端口没有返回 Clash / Mihomo 版本")?.to_owned();
        let config = self.get("/configs")?;
        let mode = config["mode"].as_str().ok_or("Clash 配置未包含运行模式")?.to_ascii_lowercase();
        let tun_enabled = config["tun"]["enable"].as_bool().unwrap_or(false);
        let groups = parse_groups(&self.get("/proxies")?);
        let connections = self.get("/connections")?;
        Ok(Snapshot { connected: true, version, mode, tun_enabled, groups,
            upload_total: connections["uploadTotal"].as_u64().ok_or("缺少上传流量数据")?,
            download_total: connections["downloadTotal"].as_u64().ok_or("缺少下载流量数据")?,
            connections: connections["connections"].as_array().map_or(0, Vec::len),
            ..Default::default() })
    }
    fn set_mode(&self, mode: &str) -> Result<(), String> {
        if !matches!(mode, "rule" | "global" | "direct") { return Err("不支持的 Clash 模式".into()); }
        self.request("PATCH", "/configs", Some(&json!({"mode":mode})))?;
        Ok(())
    }
    fn select(&self, group: &str, proxy: &str) -> Result<(), String> {
        // Validate against a fresh controller response, never an arbitrary supplied path.
        let groups = parse_groups(&self.get("/proxies")?);
        if !groups.iter().any(|g| g.name == group && g.options.iter().any(|p| p == proxy)) {
            return Err("代理组或节点已变化，请刷新后重试".into());
        }
        self.request("PUT", &proxy_path(group), Some(&json!({"name":proxy})))?;
        Ok(())
    }
    fn test_proxy_delay(&self, proxy: &str, test_url: &str) -> DelayState {
        let path = delay_path("proxies", proxy, test_url, 5000);
        let agent = ureq::AgentBuilder::new()
            .try_proxy_from_env(false)
            .redirects(0)
            .timeout_connect(Duration::from_secs(2))
            .timeout(Duration::from_secs(7))
            .build();
        let mut req = agent.get(&format!("{}{path}", self.endpoint)).set("Accept", "application/json");
        if !self.secret.is_empty() {
            req = req.set("Authorization", &format!("Bearer {}", self.secret));
        }
        let Ok(resp) = req.call() else { return DelayState::Timeout; };
        let Ok(val) = serde_json::from_reader::<_, Value>(resp.into_reader().take(256 * 1024)) else { return DelayState::Timeout; };
        match val["delay"].as_u64() {
            Some(ms) if ms > 0 => DelayState::Ms(ms.min(u32::MAX as u64) as u32),
            _ => DelayState::Timeout,
        }
    }
    fn test_group_delay(&self, group: &str, test_url: &str) -> Result<HashMap<String, DelayState>, String> {
        let path = delay_path("group", group, test_url, 5000);
        let agent = ureq::AgentBuilder::new()
            .try_proxy_from_env(false)
            .redirects(0)
            .timeout_connect(Duration::from_secs(2))
            .timeout(Duration::from_secs(12))
            .build();
        let mut req = agent.get(&format!("{}{path}", self.endpoint)).set("Accept", "application/json");
        if !self.secret.is_empty() {
            req = req.set("Authorization", &format!("Bearer {}", self.secret));
        }
        let resp = req.call().map_err(|_| "全组测速超时或失败".to_string())?;
        let val: Value = serde_json::from_reader(resp.into_reader().take(4 * 1024 * 1024))
            .map_err(|_| "测速结果解析失败".to_string())?;
        let mut out = HashMap::new();
        if let Some(obj) = val.as_object() {
            for (name, ms) in obj {
                let state = match ms.as_u64() {
                    Some(v) if v > 0 => DelayState::Ms(v.min(u32::MAX as u64) as u32),
                    _ => DelayState::Timeout,
                };
                out.insert(name.clone(), state);
            }
        }
        Ok(out)
    }
    fn close_all_connections(&self) -> Result<(), String> {
        self.request("DELETE", "/connections", None)?;
        Ok(())
    }
}
fn delay_path(kind: &str, name: &str, test_url: &str, timeout_ms: u32) -> String {
    let mut url = url::Url::parse(&format!("http://127.0.0.1/{kind}/")).unwrap();
    url.path_segments_mut().unwrap().pop_if_empty().push(name).push("delay");
    url.query_pairs_mut()
        .append_pair("timeout", &timeout_ms.to_string())
        .append_pair("url", test_url);
    match url.query() {
        Some(q) => format!("{}?{q}", url.path()),
        None => url.path().to_owned(),
    }
}
fn proxy_path(name: &str) -> String {
    let mut url = url::Url::parse("http://127.0.0.1/proxies/").unwrap();
    url.path_segments_mut().unwrap().pop_if_empty().push(name);
    url.path().to_owned()
}
fn parse_groups(value: &Value) -> Vec<Group> {
    value["proxies"].as_object().into_iter().flat_map(|object| object.iter())
        .filter(|(_, p)| p["type"].as_str() == Some("Selector") && p["hidden"].as_bool() != Some(true))
        .take(256).map(|(name,p)| Group { name: name.clone(), now: p["now"].as_str().unwrap_or_default().into(),
            options: p["all"].as_array().into_iter().flatten().filter_map(Value::as_str).take(4096).map(str::to_owned).collect() }).collect()
}
fn rate(current: u64, previous: u64, seconds: f64) -> u64 {
    if seconds <= 0.0 || !seconds.is_finite() { return 0; }
    (current.saturating_sub(previous) as f64 / seconds) as u64
}

pub(crate) enum DelayTarget {
    Proxy(String),
    Group(String),
}

struct DelayRequest {
    target: DelayTarget,
    url: String,
    nodes: Vec<String>,
}

pub(crate) struct DelayResult {
    pub states: HashMap<String, DelayState>,
    pub error: Option<String>,
}

impl Client {
    fn run_delay(&self, request: DelayRequest) -> DelayResult {
        match request.target {
            DelayTarget::Proxy(proxy) => {
                let result = self.test_proxy_delay(&proxy, &request.url);
                DelayResult { states: HashMap::from([(proxy, result)]), error: None }
            }
            DelayTarget::Group(group) => {
                let (mut states, error) = match self.test_group_delay(&group, &request.url) {
                    Ok(states) => (states, None),
                    Err(error) => (HashMap::new(), Some(error)),
                };
                for node in request.nodes {
                    states.entry(node).or_insert(DelayState::Timeout);
                }
                DelayResult { states, error }
            }
        }
    }
}

pub struct Service {
    pub rx: mpsc::Receiver<Snapshot>,
    pub tx: mpsc::Sender<Command>,
    delay_tx: mpsc::SyncSender<DelayRequest>,
    pub(crate) delay_rx: mpsc::Receiver<DelayResult>,
    stop: Arc<AtomicBool>,
    sleeping: Arc<AtomicBool>,
}
impl Service {
    pub fn start(config: Config) -> Self {
        let (tx, commands) = mpsc::channel();
        let (updates, rx) = mpsc::channel();
        let (delay_tx, delays) = mpsc::sync_channel(1);
        let (delay_updates, delay_rx) = mpsc::channel();
        let delay_config = config.clone();
        std::thread::spawn(move || {
            let Ok(client) = Client::new(delay_config) else { return };
            while let Ok(request) = delays.recv() {
                if delay_updates.send(client.run_delay(request)).is_err() {
                    break;
                }
            }
        });
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let sleeping = Arc::new(AtomicBool::new(false));
        let worker_sleeping = sleeping.clone();
        std::thread::spawn(move || {
            let client = match Client::new(config) {
                Ok(client) => client,
                Err(message) => { let _ = updates.send(Snapshot { message, ..Default::default() }); return; }
            };
            let mut snapshot = Snapshot::default();
            let mut previous: Option<(Instant, u64, u64)> = None;
            let mut command = Some(Command::Refresh);
            while !stopped.load(Ordering::Relaxed) {
                snapshot.busy = true;
                let _ = updates.send(snapshot.clone());
                let action = match command.take().unwrap_or(Command::Refresh) {
                    Command::Refresh => Ok(()),
                    Command::SetMode(mode) => client.set_mode(&mode),
                    Command::Select { group, proxy } => client.select(&group, &proxy),
                    Command::CloseAllConnections => client.close_all_connections(),
                };
                if stopped.load(Ordering::Relaxed) { break; }
                let refreshed = if action.is_ok() { client.snapshot() } else { Err(action.clone().unwrap_err()) };
                match refreshed {
                    Ok(mut next) => {
                        let now = Instant::now();
                        if let Some((time, up, down)) = previous {
                            let seconds = now.saturating_duration_since(time).as_secs_f64();
                            next.upload_rate = rate(next.upload_total, up, seconds);
                            next.download_rate = rate(next.download_total, down, seconds);
                        }
                        previous = Some((now, next.upload_total, next.download_total));
                        snapshot = next;
                    },
                    Err(error) => {
                        snapshot.connected = false;
                        snapshot.busy = false;
                        snapshot.message = error;
                        snapshot.upload_rate = 0;
                        snapshot.download_rate = 0;
                        previous = None;
                    }
                }
                if stopped.load(Ordering::Relaxed) || updates.send(snapshot.clone()).is_err() { break; }
                let until = Instant::now() + Duration::from_secs(if snapshot.connected { 5 } else { 15 });
                loop {
                    if stopped.load(Ordering::Relaxed) { return; }
                    let asleep = worker_sleeping.load(Ordering::Relaxed);
                    if !asleep && Instant::now() >= until { break; }
                    if asleep { previous = None; }
                    match commands.recv_timeout(Duration::from_millis(if asleep {1000} else {200})) {
                        Ok(next) => { command = Some(next); break; },
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        Err(mpsc::RecvTimeoutError::Timeout) => {},
                    }
                }
            }
        });
        Self { rx, tx, delay_tx, delay_rx, stop, sleeping }
    }

    pub(crate) fn try_test(&self, target: DelayTarget, url: String, nodes: Vec<String>) -> bool {
        self.delay_tx.try_send(DelayRequest { target, url, nodes }).is_ok()
    }

    pub fn set_sleeping(&self, sleeping: bool) { self.sleeping.store(sleeping, Ordering::Relaxed); }
}
impl Drop for Service { fn drop(&mut self) { self.stop.store(true, Ordering::Relaxed); } }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn can_switch_nodes_while_group_delay_request_is_pending() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let (probing, probe_started) = mpsc::channel();
        let (release_probe, wait_for_release) = mpsc::channel();
        let (selected, selection_seen) = mpsc::channel();
        let server = std::thread::spawn(move || {
            let mut wait_for_release = Some(wait_for_release);
            let deadline = Instant::now() + Duration::from_secs(8);
            while Instant::now() < deadline {
                let (socket, _) = match listener.accept() {
                    Ok(pair) => pair,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                    Err(e) => panic!("mock controller accept: {e}"),
                };
                socket.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                let mut reader = BufReader::new(socket.try_clone().unwrap());
                let mut request = String::new();
                reader.read_line(&mut request).unwrap();
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line.trim().is_empty() { break; }
                    if let Some((name, value)) = line.split_once(':') {
                        if name.eq_ignore_ascii_case("content-length") {
                            length = value.trim().parse::<usize>().unwrap();
                        }
                    }
                }
                if length > 0 { reader.read_exact(&mut vec![0; length]).unwrap(); }
                let reply = |mut socket: std::net::TcpStream, body: &str| {
                    write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
                };
                if request.starts_with("GET /group/G/delay?") {
                    let wait = wait_for_release.take().unwrap();
                    let probing = probing.clone();
                    std::thread::spawn(move || {
                        probing.send(()).unwrap();
                        if wait.recv_timeout(Duration::from_secs(5)).is_ok() { reply(socket, r#"{"B":42}"#); }
                    });
                    continue;
                }
                let body = if request.starts_with("GET /version ") { r#"{"version":"test"}"# }
                else if request.starts_with("GET /configs ") { r#"{"mode":"rule"}"# }
                else if request.starts_with("GET /proxies ") { r#"{"proxies":{"G":{"type":"Selector","now":"A","all":["A","B"]}}}"# }
                else if request.starts_with("GET /proxies/G ") { r#"{"type":"Selector","now":"A","all":["A","B"]}"# }
                else if request.starts_with("PUT /proxies/G ") {
                    selected.send(()).unwrap();
                    "{}"
                } else { r#"{"uploadTotal":0,"downloadTotal":0,"connections":[]}"# };
                reply(socket, body);
                if request.starts_with("PUT /proxies/G ") { break; }
            }
        });
        let service = Service::start(Config { endpoint: format!("http://{address}"), secret: String::new() });
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let snapshot = service.rx.recv_timeout(deadline.saturating_duration_since(Instant::now())).unwrap();
            if snapshot.connected { break; }
        }
        assert!(service.try_test(DelayTarget::Group("G".into()), "https://example.com".into(), vec!["A".into(), "B".into()]));
        probe_started.recv_timeout(Duration::from_secs(2)).unwrap();
        service.tx.send(Command::Select { group: "G".into(), proxy: "B".into() }).unwrap();
        let switched = selection_seen.recv_timeout(Duration::from_secs(2));
        release_probe.send(()).unwrap();
        switched.expect("node selection must reach Mihomo before the pending delay test finishes");
        let result = service.delay_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(result.states["B"], DelayState::Ms(42));
        assert_eq!(result.states["A"], DelayState::Timeout);
        server.join().unwrap();
    }

    #[test]
    fn local_yaml_import_reads_only_top_level_connection_fields() {
        let config=parse_local_config("\u{feff}mixed-port: 7890\nproxies:\n  secret: unrelated\n  external-controller: remote.invalid\nexternal-controller: 127.0.0.1:4468 # local controller\nsecret: test#not-a-comment # real comment\n").unwrap();
        assert_eq!(config.endpoint,"http://127.0.0.1:4468");
        assert_eq!(config.secret,"test#not-a-comment");
        let empty=parse_local_config("external-controller: localhost:9090\nsecret: null\n").unwrap();
        assert!(empty.secret.is_empty());
    }
    #[test]
    fn local_yaml_import_supports_quoted_scalars_without_losing_secret_characters() {
        let single=parse_local_config("external-controller: '127.0.0.1:9090'\nsecret: 'test''value # inside' # outside\n").unwrap();
        assert_eq!(single.secret,"test'value # inside");
        let double=parse_local_config(r#""external-controller": "http://[::1]:9090"
"secret": "test\\value\"\u0041" # comment
"#).unwrap();
        assert_eq!(double.endpoint,"http://[::1]:9090");
        assert_eq!(double.secret,"test\\value\"A");
    }
    #[test]
    fn local_yaml_import_rejects_ambiguous_or_unsupported_values() {
        for scalar in ["|\n  multiline",">\n  multiline","*alias","&anchor value","!tag value",r#""unsupported\x41""#,r#""unterminated"#, "plain\n  continuation", "'closed' junk", "[a,b]"] {
            assert!(parse_local_config(&format!("external-controller: 127.0.0.1:9090\nsecret: {scalar}\n")).is_err());
        }
        assert!(parse_local_config("external-controller: 127.0.0.1:9090\nsecret: a\nsecret: b").is_err());
        assert!(parse_local_config("external-controller: remote.invalid:9090\nsecret: test").is_err());
        assert!(parse_local_config("external-controller: 127.0.0.1:9090\nsecret: \"a\\nb\"").is_err());
    }
    #[test]
    fn endpoint_is_local_and_has_no_credentials_or_extra_path() {
        assert_eq!(normalize_endpoint("localhost:9090").unwrap(), "http://127.0.0.1:9090");
        assert!(normalize_endpoint("http://[::1]:9090").is_ok());
        for invalid in ["https://example.org", "http://127.0.0.1.evil:9090", "http://user:secret@127.0.0.1:9090", "file:///x", "http://127.0.0.1:9090/configs", "http://127.0.0.1:9090?secret=x"] {
            assert!(normalize_endpoint(invalid).is_err(), "{invalid}");
        }
    }
    #[test]
    fn selector_filter_and_path_escaping() {
        let groups = parse_groups(&json!({"proxies": {
            "代理 / 日本?": {"type":"Selector","now":"A","all":["A","B"]},
            "auto": {"type":"URLTest","all":["C"]},
            "hidden": {"type":"Selector","hidden":true,"all":["D"]}
        }}));
        assert_eq!(groups.len(),1);
        assert_eq!(groups[0].options, ["A", "B"]);
        let path = proxy_path(&groups[0].name);
        assert!(path.contains("%2F"));
        assert!(path.contains("%3F"));
        assert_eq!(path.matches('/').count(),2);
    }
    #[test]
    fn traffic_rates_handle_core_restart_and_bad_interval() {
        assert_eq!(rate(600,100,5.0),100);
        assert_eq!(rate(1,600,5.0),0);
        assert_eq!(rate(600,100,0.0),0);
    }
    fn mock(responses: Vec<(&'static str, &'static str)>) -> (Config, std::thread::JoinHandle<Vec<String>>) {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}",listener.local_addr().unwrap());
        let worker = std::thread::spawn(move || {
            let mut requests = Vec::new();
            for (status, body) in responses {
                let (mut stream,_) = listener.accept().unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut head=String::new();
                loop { let mut line=String::new(); reader.read_line(&mut line).unwrap(); if line=="\r\n" || line.is_empty() { break; } head.push_str(&line); }
                let len = head.lines().find_map(|line|line.to_ascii_lowercase().strip_prefix("content-length:").and_then(|n|n.trim().parse::<usize>().ok())).unwrap_or(0);
                let mut payload=vec![0;len]; reader.read_exact(&mut payload).unwrap();
                requests.push(format!("{}{}",head,String::from_utf8_lossy(&payload)));
                write!(stream,"HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
            }
            requests
        });
        (Config{endpoint,secret:"test-only-secret".into()},worker)
    }
    #[test]
    fn authenticated_read_and_explicit_mode_patch_use_real_api_contract() {
        let (config, server)=mock(vec![
            ("200 OK",r#"{"version":"test","meta":true}"#),
            ("200 OK",r#"{"mode":"rule"}"#),
            ("200 OK",r#"{"proxies":{"GLOBAL":{"type":"Selector","now":"A","all":["A","B"]}}}"#),
            ("200 OK",r#"{"uploadTotal":10,"downloadTotal":30,"connections":[]}"#),
            ("204 No Content",""),
        ]);
        let client=Client::new(config).unwrap();
        let snapshot=client.snapshot().unwrap();
        assert!(snapshot.connected); assert_eq!(snapshot.mode,"rule"); assert_eq!(snapshot.download_total,30);
        client.set_mode("direct").unwrap();
        let requests=server.join().unwrap();
        assert!(requests.iter().all(|r|r.contains("Authorization: Bearer test-only-secret")));
        assert!(requests[4].starts_with("PATCH /configs "));
        assert!(requests[4].contains(r#"{"mode":"direct"}"#));
    }
    #[test]
    fn auth_failure_never_exposes_response_or_secret() {
        let (config,server)=mock(vec![("401 Unauthorized","private controller diagnostics")]);
        let error=Client::new(config).unwrap().snapshot().unwrap_err();
        assert!(error.contains("Secret"));
        assert!(!error.contains("test-only-secret"));
        assert!(!error.contains("private"));
        server.join().unwrap();
    }
    #[test]
    fn selector_put_validates_fresh_membership_and_encodes_group_path() {
        let (config,server)=mock(vec![
            ("200 OK",r#"{"proxies":{"代理 / 日本?":{"type":"Selector","now":"A","all":["A","B"]}}}"#),
            ("204 No Content",""),
        ]);
        Client::new(config).unwrap().select("代理 / 日本?","B").unwrap();
        let requests=server.join().unwrap();
        assert_eq!(requests.len(),2);
        assert!(requests[0].starts_with("GET /proxies "));
        assert!(requests[1].starts_with("PUT /proxies/%E4%BB%A3%E7%90%86%20%2F%20%E6%97%A5%E6%9C%AC%3F "));
        assert!(requests[1].contains(r#"{"name":"B"}"#));
        assert!(requests[1].contains("Authorization: Bearer test-only-secret"));
    }
    #[test]
    fn stale_selector_options_never_send_a_mutation() {
        let (config,server)=mock(vec![
            ("200 OK",r#"{"proxies":{"group":{"type":"Selector","now":"A","all":["A"]}}}"#),
        ]);
        let error=Client::new(config).unwrap().select("group","removed-option").unwrap_err();
        assert!(error.contains("已变化"));
        let requests=server.join().unwrap();
        assert_eq!(requests.len(),1);
        assert!(requests[0].starts_with("GET /proxies "));
    }
    #[test]
    fn controller_redirect_is_rejected_without_following() {
        // Relative redirect stays within this mock even if the regression being
        // tested occurs. An external host is never contacted by this test.
        let (config,server)=mock(vec![("302 Found\r\nLocation: /redirected","")]);
        let error=Client::new(config).unwrap().snapshot().unwrap_err();
        assert!(error.contains("重定向"));
        assert!(!error.contains("test-only-secret"));
        let requests=server.join().unwrap();
        assert_eq!(requests.len(),1);
        assert!(requests[0].starts_with("GET /version "));
    }
    #[test]
    fn proxy_delay_endpoint_returns_ms_and_handles_timeout() {
        let (config, server) = mock(vec![
            ("200 OK", r#"{"delay":84}"#),
            ("504 Gateway Timeout", r#"{"message":"timeout"}"#),
        ]);
        let client = Client::new(config).unwrap();
        assert_eq!(
            client.test_proxy_delay("HK-01", "https://www.gstatic.com/generate_204"),
            DelayState::Ms(84)
        );
        assert_eq!(
            client.test_proxy_delay("HK-02", "https://www.gstatic.com/generate_204"),
            DelayState::Timeout
        );
        let requests = server.join().unwrap();
        assert!(requests[0].starts_with("GET /proxies/HK-01/delay?timeout=5000&url="));
        assert!(requests[0].contains("Authorization: Bearer test-only-secret"));
    }
    #[test]
    fn group_delay_endpoint_parses_map() {
        let (config, server) = mock(vec![("200 OK", r#"{"HK-01":42,"JP-01":0}"#)]);
        let client = Client::new(config).unwrap();
        let map = client
            .test_group_delay("PROXY", "https://www.gstatic.com/generate_204")
            .unwrap();
        assert_eq!(map.get("HK-01"), Some(&DelayState::Ms(42)));
        assert_eq!(map.get("JP-01"), Some(&DelayState::Timeout));
        let requests = server.join().unwrap();
        assert!(requests[0].starts_with("GET /group/PROXY/delay?timeout=5000&url="));
    }
    #[test]
    fn close_all_connections_sends_delete_connections() {
        let (config, server) = mock(vec![("204 No Content", "")]);
        Client::new(config).unwrap().close_all_connections().unwrap();
        let requests = server.join().unwrap();
        assert!(requests[0].starts_with("DELETE /connections "));
    }
}
