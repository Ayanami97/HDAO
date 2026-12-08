//! Managed Mihomo (Clash.Meta) core lifecycle, runtime YAML builder, and Windows TUN support.
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    io::{BufRead, BufReader},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const MAX_LOG_LINES: usize = 300;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CoreSettings {
    pub mixed_port: u16,
    pub allow_lan: bool,
    pub tun_enabled: bool,
    pub tun_stack: String,
    pub system_proxy_enabled: bool,
    pub auto_start_core: bool,
    pub auto_update_interval_hours: u32,
    pub delay_test_url: String,
    pub mode: String,
}

impl Default for CoreSettings {
    fn default() -> Self {
        Self {
            mixed_port: 7890,
            allow_lan: false,
            tun_enabled: false,
            tun_stack: "system".into(),
            system_proxy_enabled: false,
            auto_start_core: true,
            auto_update_interval_hours: 24,
            delay_test_url: "https://www.gstatic.com/generate_204".into(),
            mode: "rule".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeEndpoint {
    pub endpoint: String,
    pub secret: String,
    pub mixed_port: u16,
    pub tun_enabled: bool,
}

fn elevated_state_path(home_dir: &Path) -> PathBuf {
    home_dir.join("elevated-controller.json")
}

pub fn disable_tun_via_api(ep: &RuntimeEndpoint) -> Result<(), String> {
    let agent = ureq::AgentBuilder::new()
        .try_proxy_from_env(false)
        .redirects(0)
        .timeout_connect(Duration::from_secs(1))
        .timeout(Duration::from_secs(2))
        .build();
    let mut req = agent
        .request("PATCH", &format!("{}/configs", ep.endpoint))
        .set("Content-Type", "application/json");
    if !ep.secret.is_empty() {
        req = req.set("Authorization", &format!("Bearer {}", ep.secret));
    }
    req.send_string(r#"{"tun":{"enable":false}}"#)
        .map_err(|e| format!("关闭 TUN 失败：{e}"))?;
    Ok(())
}

#[cfg(windows)]
fn terminate_elevated_mihomo(home_dir: &Path) {
    let mut cmd = Command::new("taskkill");
    cmd.args(["/F", "/IM", "mihomo.exe"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x08000000);
    let ok = cmd.status().is_ok_and(|s| s.success());
    if !ok && !CoreManager::is_elevated() {
        let _ = win_elevate::launch_hidden_runas(
            Path::new("taskkill.exe"),
            "/F /IM mihomo.exe",
            home_dir,
        );
    }
}

pub fn cleanup_elevated_on_exit() {
    let home_dir = crate::clash_profiles::clash_home_dir();
    let state_path = elevated_state_path(&home_dir);
    let Ok(bytes) = std::fs::read(&state_path) else {
        return;
    };
    let _ = std::fs::remove_file(&state_path);
    if let Ok(ep) = serde_json::from_slice::<RuntimeEndpoint>(&bytes) {
        let _ = disable_tun_via_api(&ep);
    }
    #[cfg(windows)]
    terminate_elevated_mihomo(&home_dir);
}

fn yaml_key(s: &str) -> serde_yaml::Value {
    serde_yaml::Value::String(s.to_owned())
}

pub fn build_runtime_yaml(
    profile_yaml: &str,
    settings: &CoreSettings,
    controller_port: u16,
    secret: &str,
) -> Result<String, String> {
    let mut doc: serde_yaml::Value = serde_yaml::from_str(profile_yaml)
        .map_err(|e| format!("订阅 YAML 解析失败：{e}"))?;
    let map = doc
        .as_mapping_mut()
        .ok_or_else(|| "订阅配置顶层必须是 YAML 映射对象".to_string())?;

    let port = if settings.mixed_port == 0 { 7890 } else { settings.mixed_port };
    let mode = match settings.mode.as_str() {
        "rule" | "global" | "direct" => settings.mode.as_str(),
        _ => "rule",
    };
    let stack = match settings.tun_stack.as_str() {
        "system" | "gvisor" | "mixed" => settings.tun_stack.as_str(),
        _ => "system",
    };

    map.insert(yaml_key("mixed-port"), serde_yaml::Value::Number(port.into()));
    map.insert(yaml_key("allow-lan"), serde_yaml::Value::Bool(settings.allow_lan));
    map.insert(yaml_key("mode"), serde_yaml::Value::String(mode.to_owned()));
    map.insert(
        yaml_key("external-controller"),
        serde_yaml::Value::String(format!("127.0.0.1:{controller_port}")),
    );
    map.insert(yaml_key("secret"), serde_yaml::Value::String(secret.to_owned()));
    map.insert(yaml_key("log-level"), serde_yaml::Value::String("info".into()));

    // TUN section
    let mut tun = serde_yaml::Mapping::new();
    tun.insert(yaml_key("enable"), serde_yaml::Value::Bool(settings.tun_enabled));
    tun.insert(yaml_key("stack"), serde_yaml::Value::String(stack.to_owned()));
    tun.insert(yaml_key("auto-route"), serde_yaml::Value::Bool(true));
    tun.insert(yaml_key("auto-detect-interface"), serde_yaml::Value::Bool(true));
    tun.insert(
        yaml_key("dns-hijack"),
        serde_yaml::Value::Sequence(vec![
            serde_yaml::Value::String("any:53".into()),
            serde_yaml::Value::String("tcp://any:53".into()),
        ]),
    );
    map.insert(yaml_key("tun"), serde_yaml::Value::Mapping(tun));

    // When TUN is enabled, Mihomo requires DNS enabled (typically fake-ip) for domain resolution.
    if settings.tun_enabled {
        let dns_already_enabled = map
            .get(&yaml_key("dns"))
            .and_then(|v| v.as_mapping())
            .and_then(|d| d.get(&yaml_key("enable")))
            .and_then(|b| b.as_bool())
            == Some(true);
        if !dns_already_enabled {
            let mut dns = serde_yaml::Mapping::new();
            dns.insert(yaml_key("enable"), serde_yaml::Value::Bool(true));
            dns.insert(yaml_key("ipv6"), serde_yaml::Value::Bool(false));
            dns.insert(
                yaml_key("enhanced-mode"),
                serde_yaml::Value::String("fake-ip".into()),
            );
            dns.insert(
                yaml_key("fake-ip-range"),
                serde_yaml::Value::String("198.18.0.1/16".into()),
            );
            dns.insert(
                yaml_key("default-nameserver"),
                serde_yaml::Value::Sequence(vec![
                    serde_yaml::Value::String("223.5.5.5".into()),
                    serde_yaml::Value::String("119.29.29.29".into()),
                ]),
            );
            dns.insert(
                yaml_key("nameserver"),
                serde_yaml::Value::Sequence(vec![
                    serde_yaml::Value::String("https://doh.pub/dns-query".into()),
                    serde_yaml::Value::String("https://dns.alidns.com/dns-query".into()),
                ]),
            );
            map.insert(yaml_key("dns"), serde_yaml::Value::Mapping(dns));
        }
    }

    serde_yaml::to_string(&doc).map_err(|e| format!("生成运行时配置失败：{e}"))
}

pub fn seed_geodata_from(source_dir: &Path, home_dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(home_dir).map_err(|_| "无法创建 Clash 运行目录".to_string())?;
    for file in ["country.mmdb", "geoip.dat", "geosite.dat", "wintun.dll"] {
        let src = source_dir.join(file);
        let dst = home_dir.join(file);
        if src.is_file() && !dst.is_file() {
            std::fs::copy(&src, &dst)
                .map_err(|e| format!("复制内置资源 {file} 失败：{e}"))?;
        }
    }
    Ok(())
}

fn free_loopback_port() -> Result<u16, String> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .map_err(|_| "无法分配本地控制端口".to_string())?;
    let port = listener
        .local_addr()
        .map_err(|_| "无法读取分配的控制端口".to_string())?
        .port();
    Ok(port)
}

fn generate_secret() -> String {
    let mut bytes = [0u8; 16];
    let rng = SystemRandom::new();
    let _ = rng.fill(&mut bytes);
    let mut out = String::with_capacity(32);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn push_log(logs: &Arc<Mutex<VecDeque<String>>>, line: String) {
    if let Ok(mut guard) = logs.lock() {
        while guard.len() >= MAX_LOG_LINES {
            guard.pop_front();
        }
        guard.push_back(line);
    }
}

pub struct CoreManager {
    settings: CoreSettings,
    child: Option<Child>,
    #[cfg(windows)]
    job: Option<win_job::JobGuard>,
    elevated_active: bool,
    endpoint: Option<RuntimeEndpoint>,
    logs: Arc<Mutex<VecDeque<String>>>,
}

impl Default for CoreManager {
    fn default() -> Self {
        Self::new()
    }
}

impl CoreManager {
    pub fn new() -> Self {
        let settings = Self::load_settings_from(&crate::clash_profiles::clash_home_dir());
        Self {
            settings,
            child: None,
            #[cfg(windows)]
            job: None,
            elevated_active: false,
            endpoint: None,
            logs: Arc::new(Mutex::new(VecDeque::new())),
        }
    }

    fn settings_path(home_dir: &Path) -> PathBuf {
        home_dir.join("settings.json")
    }

    pub fn load_settings_from(home_dir: &Path) -> CoreSettings {
        std::fs::read(Self::settings_path(home_dir))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn settings(&self) -> &CoreSettings {
        &self.settings
    }

    pub fn save_settings(&mut self, settings: CoreSettings) -> Result<(), String> {
        let home_dir = crate::clash_profiles::clash_home_dir();
        std::fs::create_dir_all(&home_dir).map_err(|_| "无法创建 Clash 配置目录".to_string())?;
        let raw = serde_json::to_vec_pretty(&settings)
            .map_err(|_| "序列化代理设置失败".to_string())?;
        crate::model::atomic_write(&Self::settings_path(&home_dir), &raw)
            .map_err(|_| "保存代理设置失败".to_string())?;
        self.settings = settings;
        Ok(())
    }

    pub fn core_assets_dir() -> Option<PathBuf> {
        let mut candidates = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                candidates.push(dir.join("core"));
                candidates.push(dir.to_path_buf());
            }
        }
        candidates.push(crate::clash_profiles::clash_home_dir().join("bin"));
        if let Ok(cwd) = std::env::current_dir() {
            candidates.push(cwd.join("core"));
        }
        candidates
            .into_iter()
            .find(|dir| dir.join("mihomo.exe").is_file())
    }

    pub fn core_binary_path() -> Result<PathBuf, String> {
        Self::core_assets_dir()
            .map(|dir| dir.join("mihomo.exe"))
            .ok_or_else(|| "未找到内置 Mihomo 内核（core/mihomo.exe），请检查安装目录".to_string())
    }

    pub fn seed_geodata(home_dir: &Path) -> Result<(), String> {
        if let Some(assets_dir) = Self::core_assets_dir() {
            seed_geodata_from(&assets_dir, home_dir)?;
        }
        Ok(())
    }

    pub fn validate_yaml(home_dir: &Path, yaml_path: &Path) -> Result<(), String> {
        let bin = Self::core_binary_path()?;
        let mut cmd = Command::new(&bin);
        cmd.args(["-t", "-d"])
            .arg(home_dir)
            .arg("-f")
            .arg(yaml_path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let output = cmd
            .output()
            .map_err(|e| format!("启动 Mihomo 校验失败：{e}"))?;
        if output.status.success() {
            return Ok(());
        }
        let combined = format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let detail = combined
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("配置文件校验失败");
        Err(format!("配置校验未通过：{detail}"))
    }

    pub fn start_or_reload(&mut self, profile_yaml_path: &Path) -> Result<RuntimeEndpoint, String> {
        let home_dir = crate::clash_profiles::clash_home_dir();
        Self::seed_geodata(&home_dir)?;

        let profile_text = std::fs::read_to_string(profile_yaml_path)
            .map_err(|_| "无法读取当前激活的订阅配置".to_string())?;
        let controller_port = free_loopback_port()?;
        let secret = generate_secret();
        let runtime_yaml = build_runtime_yaml(&profile_text, &self.settings, controller_port, &secret)?;

        let candidate_path = home_dir.join("runtime.candidate.yaml");
        let runtime_path = home_dir.join("runtime.yaml");
        crate::model::atomic_write(&candidate_path, runtime_yaml.as_bytes())
            .map_err(|_| "写入临时运行配置失败".to_string())?;
        Self::validate_yaml(&home_dir, &candidate_path)?;
        let previous_endpoint = self.endpoint.clone();
        let previous_yaml = if previous_endpoint.is_some() {
            Some(std::fs::read(&runtime_path).map_err(|_| "无法备份当前运行配置")?)
        } else {
            None
        };
        std::fs::rename(&candidate_path, &runtime_path)
            .map_err(|_| "切换运行时配置失败".to_string())?;

        let desired = RuntimeEndpoint {
            endpoint: format!("http://127.0.0.1:{controller_port}"),
            secret,
            mixed_port: self.settings.mixed_port,
            tun_enabled: self.settings.tun_enabled,
        };
        self.stop();
        match self.start_runtime(&home_dir, &runtime_path, desired, controller_port) {
            Ok(ep) => Ok(ep),
            Err(error) => {
                // A failed launch can still have created a child process.
                self.stop();
                if let (Some(previous), Some(yaml)) = (previous_endpoint, previous_yaml) {
                    let port = previous.endpoint.rsplit_once(':').and_then(|(_, p)| p.parse().ok());
                    let restored = crate::model::atomic_write(&runtime_path, &yaml)
                        .map_err(|e| format!("恢复原配置文件失败：{e}"))
                        .and_then(|()| {
                            let port = port.ok_or("原控制端口无效")?;
                            self.start_runtime(&home_dir, &runtime_path, previous, port)
                        });
                    return match restored {
                        Ok(_) => Err(format!("{error}；已重新启动原配置")),
                        Err(restore_error) => {
                            self.stop();
                            Err(format!("{error}；无法恢复原配置：{restore_error}"))
                        }
                    };
                }
                Err(error)
            }
        }
    }

    fn start_runtime(
        &mut self,
        home_dir: &Path,
        runtime_path: &Path,
        desired: RuntimeEndpoint,
        controller_port: u16,
    ) -> Result<RuntimeEndpoint, String> {
        let bin = Self::core_binary_path()?;
        if desired.tun_enabled && !Self::is_elevated() {
            return self.launch_elevated(&bin, home_dir, runtime_path, controller_port, desired);
        }

        let mut cmd = Command::new(&bin);
        cmd.arg("-d")
            .arg(&home_dir)
            .arg("-f")
            .arg(&runtime_path)
            .current_dir(&home_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("启动 Mihomo 内核失败：{e}"))?;

        #[cfg(windows)]
        {
            self.job = win_job::bind_child(&child).ok();
        }

        if let Some(stdout) = child.stdout.take() {
            let logs = self.logs.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    push_log(&logs, line);
                }
            });
        }
        if let Some(stderr) = child.stderr.take() {
            let logs = self.logs.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    push_log(&logs, line);
                }
            });
        }

        self.child = Some(child);
        self.elevated_active = false;
        wait_for_controller(controller_port, Duration::from_secs(5))?;

        self.endpoint = Some(desired.clone());
        Ok(desired)
    }

    pub fn request_elevated_tun(&mut self, profile_yaml_path: &Path) -> Result<RuntimeEndpoint, String> {
        let mut next = self.settings.clone();
        next.tun_enabled = true;
        self.save_settings(next)?;
        self.start_or_reload(profile_yaml_path)
    }

    fn launch_elevated(
        &mut self,
        bin: &Path,
        home_dir: &Path,
        runtime_path: &Path,
        controller_port: u16,
        desired: RuntimeEndpoint,
    ) -> Result<RuntimeEndpoint, String> {
        #[cfg(windows)]
        {
            let params = format!(
                "-d \"{}\" -f \"{}\"",
                home_dir.display(),
                runtime_path.display()
            );
            win_elevate::launch_hidden_runas(bin, &params, home_dir)?;
            self.elevated_active = true;
            push_log(&self.logs, "已通过管理员权限启动 Mihomo 内核（TUN 模式）".into());
            wait_for_controller(controller_port, Duration::from_secs(7))?;
            if let Ok(raw) = serde_json::to_vec(&desired) {
                let _ = crate::model::atomic_write(&elevated_state_path(home_dir), &raw);
            }
            self.endpoint = Some(desired.clone());
            Ok(desired)
        }
        #[cfg(not(windows))]
        {
            let _ = (bin, home_dir, runtime_path, controller_port, desired);
            Err("TUN 提权仅支持 Windows".into())
        }
    }

    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let ep = self.endpoint.take();
        #[cfg(windows)]
        {
            self.job = None;
            if self.elevated_active {
                let home_dir = crate::clash_profiles::clash_home_dir();
                let _ = std::fs::remove_file(elevated_state_path(&home_dir));
                if let Some(ref ep) = ep {
                    let _ = disable_tun_via_api(ep);
                }
                terminate_elevated_mihomo(&home_dir);
                self.elevated_active = false;
            }
        }
        let _ = ep;
    }

    pub fn is_running(&mut self) -> bool {
        if let Some(child) = &mut self.child {
            matches!(child.try_wait(), Ok(None))
        } else {
            self.elevated_active
        }
    }

    pub fn active_endpoint(&self) -> Option<&RuntimeEndpoint> {
        self.endpoint.as_ref()
    }

    pub fn is_elevated() -> bool {
        #[cfg(windows)]
        {
            win_elevate::is_process_elevated()
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    pub fn recent_logs(&self) -> Vec<String> {
        self.logs
            .lock()
            .map(|g| g.iter().cloned().collect())
            .unwrap_or_default()
    }
}

impl Drop for CoreManager {
    fn drop(&mut self) {
        self.stop();
    }
}

fn wait_for_controller(port: u16, timeout: Duration) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    while Instant::now() < deadline {
        if TcpStream::connect_timeout(&addr, Duration::from_millis(150)).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(120));
    }
    Err("Mihomo 内核启动超时，控制端口未就绪".into())
}

#[cfg(windows)]
mod win_job {
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;
    use windows::Win32::{
        Foundation::{CloseHandle, HANDLE},
        System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
            SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        },
    };

    pub struct JobGuard(HANDLE);
    unsafe impl Send for JobGuard {}
    unsafe impl Sync for JobGuard {}

    impl Drop for JobGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    pub fn bind_child(child: &Child) -> Result<JobGuard, ()> {
        unsafe {
            let job = CreateJobObjectW(None, None).map_err(|_| ())?;
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
            .map_err(|_| {
                let _ = CloseHandle(job);
            })?;
            let proc_handle = HANDLE(child.as_raw_handle());
            AssignProcessToJobObject(job, proc_handle).map_err(|_| {
                let _ = CloseHandle(job);
            })?;
            Ok(JobGuard(job))
        }
    }
}

#[cfg(windows)]
mod win_elevate {
    use std::path::Path;
    use windows::{
        core::PCWSTR,
        Win32::{
            Foundation::{CloseHandle, HANDLE},
            Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY},
            System::Threading::{GetCurrentProcess, OpenProcessToken},
            UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_HIDE},
        },
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn is_process_elevated() -> bool {
        unsafe {
            let mut token = HANDLE::default();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
                return false;
            }
            let mut elevation = TOKEN_ELEVATION::default();
            let mut returned = 0u32;
            let ok = GetTokenInformation(
                token,
                TokenElevation,
                Some((&raw mut elevation).cast()),
                size_of::<TOKEN_ELEVATION>() as u32,
                &mut returned,
            )
            .is_ok();
            let _ = CloseHandle(token);
            ok && elevation.TokenIsElevated != 0
        }
    }

    pub fn launch_hidden_runas(exe: &Path, params: &str, dir: &Path) -> Result<(), String> {
        let verb = wide("runas");
        let file = wide(&exe.to_string_lossy());
        let args = wide(params);
        let cwd = wide(&dir.to_string_lossy());
        let hinst = unsafe {
            ShellExecuteW(
                None,
                PCWSTR(verb.as_ptr()),
                PCWSTR(file.as_ptr()),
                PCWSTR(args.as_ptr()),
                PCWSTR(cwd.as_ptr()),
                SW_HIDE,
            )
        };
        if (hinst.0 as isize) <= 32 {
            return Err("管理员权限授权已取消或失败，无法开启 TUN 虚拟网卡".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hdao-clash-core-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn runtime_yaml_overrides_controller_port_secret_and_mixed_port() {
        let profile = r#"
mixed-port: 1234
external-controller: 0.0.0.0:9999
secret: old
proxies:
  - name: HK-01
    type: ss
    server: 1.2.3.4
    port: 443
proxy-groups:
  - name: PROXY
    type: select
    proxies: [HK-01]
rules:
  - MATCH,PROXY
"#;
        let settings = CoreSettings {
            mixed_port: 7891,
            allow_lan: true,
            mode: "global".into(),
            ..Default::default()
        };
        let rendered = build_runtime_yaml(profile, &settings, 19090, "secret-xyz").unwrap();
        let val: serde_yaml::Value = serde_yaml::from_str(&rendered).unwrap();
        assert_eq!(val["mixed-port"].as_u64(), Some(7891));
        assert_eq!(val["allow-lan"].as_bool(), Some(true));
        assert_eq!(val["external-controller"].as_str(), Some("127.0.0.1:19090"));
        assert_eq!(val["secret"].as_str(), Some("secret-xyz"));
        assert_eq!(val["mode"].as_str(), Some("global"));
        assert_eq!(val["proxies"][0]["name"].as_str(), Some("HK-01"));
        assert_eq!(val["rules"][0].as_str(), Some("MATCH,PROXY"));
    }

    #[test]
    fn runtime_yaml_injects_fake_ip_dns_when_tun_enabled_without_dns() {
        let profile = "proxies:\n  - name: A\n    type: ss\n    server: 1.1.1.1\n    port: 443\n";
        let settings = CoreSettings {
            tun_enabled: true,
            tun_stack: "gvisor".into(),
            ..Default::default()
        };
        let rendered = build_runtime_yaml(profile, &settings, 19091, "sec").unwrap();
        let val: serde_yaml::Value = serde_yaml::from_str(&rendered).unwrap();
        assert_eq!(val["tun"]["enable"].as_bool(), Some(true));
        assert_eq!(val["tun"]["stack"].as_str(), Some("gvisor"));
        assert_eq!(val["tun"]["auto-route"].as_bool(), Some(true));
        assert_eq!(val["tun"]["auto-detect-interface"].as_bool(), Some(true));
        assert_eq!(val["dns"]["enable"].as_bool(), Some(true));
        assert_eq!(val["dns"]["enhanced-mode"].as_str(), Some("fake-ip"));
    }

    #[test]
    fn seed_geodata_copies_country_mmdb_without_overwriting_existing() {
        let src = temp_dir("geo-src");
        let dst = temp_dir("geo-dst");
        std::fs::write(src.join("country.mmdb"), b"new-mmdb-data").unwrap();
        seed_geodata_from(&src, &dst).unwrap();
        assert_eq!(std::fs::read(dst.join("country.mmdb")).unwrap(), b"new-mmdb-data");

        std::fs::write(dst.join("country.mmdb"), b"existing-user-mmdb").unwrap();
        seed_geodata_from(&src, &dst).unwrap();
        assert_eq!(
            std::fs::read(dst.join("country.mmdb")).unwrap(),
            b"existing-user-mmdb"
        );

        let _ = std::fs::remove_dir_all(&src);
        let _ = std::fs::remove_dir_all(&dst);
    }

    #[test]
    fn disable_tun_via_api_patches_configs_with_bearer_secret() {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut head = String::new();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                head.push_str(&line);
            }
            let len = head
                .lines()
                .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").and_then(|n| n.trim().parse::<usize>().ok()))
                .unwrap_or(0);
            let mut body = vec![0u8; len];
            reader.read_exact(&mut body).unwrap();
            let _ = stream.write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            format!("{head}{}", String::from_utf8_lossy(&body))
        });
        let ep = RuntimeEndpoint {
            endpoint: format!("http://{addr}"),
            secret: "my-secret".into(),
            mixed_port: 7890,
            tun_enabled: true,
        };
        disable_tun_via_api(&ep).unwrap();
        let req = handle.join().unwrap();
        assert!(req.starts_with("PATCH /configs "));
        assert!(req.contains("Authorization: Bearer my-secret"));
        assert!(req.contains(r#"{"tun":{"enable":false}}"#));
    }
}
