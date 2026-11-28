//! Windows manual proxy for the current user's default LAN connection.
//! The Mihomo external controller can be off when using this switch.
use super::{yaml_connection_scalar, Config};
use std::{net::{Ipv4Addr, SocketAddr, TcpStream}, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Toggle {
    pub port: u16,
    pub enabled: bool,
}

fn local_port(yaml: &str) -> Result<u16, String> {
    let mut mixed = None;
    let mut http = None;
    for line in yaml.trim_start_matches('\u{feff}').lines() {
        let Some((key, value)) = line.split_once(':') else { continue };
        let slot = match key.trim_end().trim_matches(['"', '\'']) {
            "mixed-port" => &mut mixed,
            "port" => &mut http,
            _ => continue,
        };
        if slot.is_some() { return Err("Clash 配置包含重复的代理端口".into()); }
        *slot = Some(yaml_connection_scalar(value)?.parse::<u16>().map_err(|_| "Clash 代理端口无效")?);
    }
    mixed.filter(|p| *p != 0).or(http.filter(|p| *p != 0))
        .ok_or_else(|| "请在 Clash 中启用混合或 HTTP 代理端口".into())
}

struct ManualProxy {
    flags: u32,
    server: String,
}

// WinINet PROXY_TYPE_* bits. Keep automatic detection and other flags intact.
const DIRECT: u32 = 1;
const PROXY: u32 = 2;
const PAC: u32 = 4;

impl ManualProxy {
    fn toggle(&self, port: u16) -> Result<Toggle, String> {
        if self.flags & PAC != 0 {
            return Err("Windows 正在使用自动配置脚本（PAC）".into());
        }
        let enabled = self.flags & PROXY != 0;
        let server = self.server.trim();
        if (enabled || !server.is_empty()) && !same_server(server, port) {
            return Err(if enabled { "Windows 正在使用其他手动代理" }
                else { "Windows 已保存其他手动代理地址" }.into());
        }
        Ok(Toggle { port, enabled })
    }

    fn new_flags(&self, enable: bool) -> u32 {
        if enable { self.flags | DIRECT | PROXY } else { (self.flags | DIRECT) & !PROXY }
    }
}

fn same_server(server: &str, port: u16) -> bool {
    let matches = |entry: &str| entry.rsplit_once(':').is_some_and(|(host, value)| {
        (host == "127.0.0.1" || host.eq_ignore_ascii_case("localhost"))
            && value.parse::<u16>().ok() == Some(port)
    });
    if matches(server) { return true; }
    let mut schemes = (false, false);
    for item in server.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        let Some((scheme, endpoint)) = item.split_once('=') else { return false };
        if !matches(endpoint.trim()) { return false; }
        match scheme.trim().to_ascii_lowercase().as_str() {
            "http" if !schemes.0 => schemes.0 = true,
            "https" if !schemes.1 => schemes.1 = true,
            _ => return false,
        }
    }
    schemes == (true, true)
}

fn observe() -> Result<(ManualProxy, Toggle), String> {
    let port = local_port(&Config::local_config_text()?)?;
    let current = platform::read()?;
    let toggle = current.toggle(port)?;
    Ok((current, toggle))
}

pub(crate) fn read() -> Result<Toggle, String> {
    observe().map(|(_, toggle)| toggle)
}

fn checked_toggle(expected: Toggle, current: Toggle) -> Result<bool, String> {
    if expected != current { return Err("系统代理或端口已变化，请按当前状态重试".into()); }
    Ok(!current.enabled)
}

pub(crate) fn switch(expected: Toggle) -> Result<Toggle, String> {
    if !expected.enabled {
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, expected.port));
        TcpStream::connect_timeout(&address, Duration::from_millis(400))
            .map_err(|_| format!("本机 {} 端口未就绪，请先启动 Clash", expected.port))?;
    }
    // Recheck after probing, immediately before writing, in case the user
    // changed the active port, PAC or manual proxy from another application.
    let (current, actual) = observe()?;
    let enable = checked_toggle(expected, actual)?;
    let update_server = enable && current.server.trim().is_empty();
    platform::write(current.new_flags(enable), update_server.then(|| format!("127.0.0.1:{}", actual.port)))?;
    let after = read()?;
    if after.port != actual.port || after.enabled != enable {
        return Err("Windows 系统代理状态已变化，请重新查看".into());
    }
    Ok(after)
}

#[cfg(windows)]
mod platform {
    use super::ManualProxy;
    use windows::{core::PWSTR, Win32::{Foundation::{GlobalFree, HGLOBAL}, Networking::WinInet::*}};

    fn option_list(options: &mut [INTERNET_PER_CONN_OPTIONW]) -> INTERNET_PER_CONN_OPTION_LISTW {
        INTERNET_PER_CONN_OPTION_LISTW {
            dwSize: size_of::<INTERNET_PER_CONN_OPTION_LISTW>() as u32,
            dwOptionCount: options.len() as u32,
            pOptions: options.as_mut_ptr(),
            ..Default::default() // NULL connection selects LAN
        }
    }

    pub(super) fn read() -> Result<ManualProxy, String> {
        let mut options = [
            INTERNET_PER_CONN_OPTIONW { dwOption: INTERNET_PER_CONN(INTERNET_PER_CONN_FLAGS_UI), ..Default::default() },
            INTERNET_PER_CONN_OPTIONW { dwOption: INTERNET_PER_CONN_PROXY_SERVER, ..Default::default() },
        ];
        let mut list = option_list(&mut options);
        let mut bytes = list.dwSize;
        unsafe {
            let result = InternetQueryOptionW(None, INTERNET_OPTION_PER_CONNECTION_OPTION,
                Some((&raw mut list).cast()), &mut bytes);
            let allocated = options[1].Value.pszValue;
            let server = if allocated.is_null() { Ok(String::new()) } else {
                let value = allocated.to_string().map_err(|_| "Windows 代理地址无法读取");
                let _ = GlobalFree(HGLOBAL(allocated.0.cast()));
                value
            };
            result.map_err(|e| format!("读取 Windows 系统代理失败（{}）", e.code()))?;
            Ok(ManualProxy { flags: options[0].Value.dwValue, server: server? })
        }
    }

    pub(super) fn write(flags: u32, server: Option<String>) -> Result<(), String> {
        let mut options = vec![INTERNET_PER_CONN_OPTIONW {
            dwOption: INTERNET_PER_CONN_FLAGS,
            Value: INTERNET_PER_CONN_OPTIONW_0 { dwValue: flags },
        }];
        let mut wide = server.map(|s| s.encode_utf16().chain([0]).collect::<Vec<_>>());
        if let Some(address) = &mut wide {
            options.push(INTERNET_PER_CONN_OPTIONW {
                dwOption: INTERNET_PER_CONN_PROXY_SERVER,
                Value: INTERNET_PER_CONN_OPTIONW_0 { pszValue: PWSTR(address.as_mut_ptr()) },
            });
        }
        let list = option_list(&mut options);
        unsafe {
            InternetSetOptionW(None, INTERNET_OPTION_PER_CONNECTION_OPTION, Some((&raw const list).cast()), list.dwSize)
                .map_err(|e| format!("Windows 拒绝修改系统代理（{}）", e.code()))?;
            InternetSetOptionW(None, INTERNET_OPTION_SETTINGS_CHANGED, None, 0)
                .and_then(|_| InternetSetOptionW(None, INTERNET_OPTION_REFRESH, None, 0))
                .map_err(|e| format!("设置已写入，通知应用刷新代理失败（{}）", e.code()))?;
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod platform {
    pub(super) fn read() -> Result<super::ManualProxy, String> { Err("系统代理开关需要 Windows".into()) }
    pub(super) fn write(_: u32, _: Option<String>) -> Result<(), String> { Err("系统代理开关需要 Windows".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    #[ignore = "reads the current Windows LAN settings and installed Clash configuration"]
    fn live_read_only() {
        let status = read().expect("read-only WinINet and Clash configuration query");
        println!("Clash port={} Windows manual proxy enabled={}", status.port, status.enabled);
    }

    #[test]
    fn picks_local_http_listener_without_controller() {
        assert_eq!(local_port("external-controller: \"\"\nport: 0\nmixed-port: 7890\nproxies:\n  port: 22"), Ok(7890));
        assert_eq!(local_port("mixed-port: 0\n'port': \"8080\" # http"), Ok(8080));
        assert!(local_port("socks-port: 1080\nexternal-controller: 127.0.0.1:9090").is_err());
        assert!(local_port("port: 9876\nport: 7890").is_err());
    }

    #[test]
    fn toggle_preserves_auto_discovery_and_refuses_pac_or_foreign_endpoints() {
        let mut current = ManualProxy { flags: DIRECT | 8, server: String::new() };
        assert!(!current.toggle(7890).unwrap().enabled);
        current.flags = current.new_flags(true);
        current.server = "http=localhost:7890;https=127.0.0.1:7890".into();
        assert!(current.toggle(7890).unwrap().enabled);
        assert_eq!(current.new_flags(false), DIRECT | 8);
        current.flags |= PAC;
        assert!(current.toggle(7890).is_err());
        current.flags &= !PAC;
        current.server.push_str(";ftp=other:1234");
        assert!(current.toggle(7890).is_err());
        current.flags = DIRECT;
        assert!(current.toggle(7890).is_err());
    }

    #[test]
    fn stale_click_never_changes_the_new_port_or_state() {
        let old = Toggle { port: 7890, enabled: true };
        assert_eq!(checked_toggle(old, old), Ok(false));
        assert!(checked_toggle(old, Toggle { port: 7891, ..old }).is_err());
        assert!(checked_toggle(old, Toggle { enabled: false, ..old }).is_err());
    }
}
