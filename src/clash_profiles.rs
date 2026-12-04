//! Built-in Clash / Mihomo subscription profile storage and import.
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::{
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const MAX_PROFILE_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubscriptionUsage {
    pub upload: u64,
    pub download: u64,
    pub total: u64,
    pub expire: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileMeta {
    pub id: String,
    pub name: String,
    pub url: Option<String>,
    pub updated_at: i64,
    pub usage: Option<SubscriptionUsage>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileStore {
    pub active_id: Option<String>,
    pub profiles: Vec<ProfileMeta>,
}

pub fn clash_home_dir() -> PathBuf {
    crate::model::config_dir().join("clash")
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn generate_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("p-{nanos:x}")
}

pub fn parse_userinfo_header(header: &str) -> Option<SubscriptionUsage> {
    let mut upload = 0u64;
    let mut download = 0u64;
    let mut total = 0u64;
    let mut expire = None;
    let mut found = false;

    for part in header.split(';') {
        let Some((k, v)) = part.split_once('=') else { continue };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim();
        match key.as_str() {
            "upload" => {
                if let Ok(n) = val.parse::<u64>() {
                    upload = n;
                    found = true;
                }
            }
            "download" => {
                if let Ok(n) = val.parse::<u64>() {
                    download = n;
                    found = true;
                }
            }
            "total" => {
                if let Ok(n) = val.parse::<u64>() {
                    total = n;
                    found = true;
                }
            }
            "expire" => {
                if let Ok(n) = val.parse::<i64>() {
                    if n > 0 {
                        expire = Some(n);
                        found = true;
                    }
                }
            }
            _ => {}
        }
    }

    if found {
        Some(SubscriptionUsage {
            upload,
            download,
            total,
            expire,
        })
    } else {
        None
    }
}

fn is_valid_clash_yaml(text: &str) -> bool {
    let Ok(val) = serde_yaml::from_str::<serde_yaml::Value>(text) else {
        return false;
    };
    let Some(map) = val.as_mapping() else {
        return false;
    };
    ["proxies", "proxy-providers", "proxy-groups", "rules"]
        .iter()
        .any(|key| map.contains_key(serde_yaml::Value::String((*key).into())))
}

fn decode_base64_candidates(text: &str) -> Option<String> {
    let compact: String = text.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    if compact.len() < 16 {
        return None;
    }
    let engines = [
        base64::engine::general_purpose::STANDARD,
        base64::engine::general_purpose::STANDARD_NO_PAD,
        base64::engine::general_purpose::URL_SAFE,
        base64::engine::general_purpose::URL_SAFE_NO_PAD,
    ];
    for engine in engines {
        if let Ok(bytes) = engine.decode(&compact) {
            if let Ok(decoded) = String::from_utf8(bytes) {
                return Some(decoded);
            }
        }
    }
    None
}

pub fn normalize_subscription_yaml(raw: &[u8]) -> Result<String, String> {
    let text = String::from_utf8(raw.to_vec())
        .map_err(|_| "订阅内容不是有效的 UTF-8 文本".to_string())?;
    let stripped = text.trim_start_matches('\u{feff}');
    if is_valid_clash_yaml(stripped) {
        return Ok(stripped.to_owned());
    }
    if let Some(decoded) = decode_base64_candidates(stripped) {
        let decoded = decoded.trim_start_matches('\u{feff}');
        if is_valid_clash_yaml(decoded) {
            return Ok(decoded.to_owned());
        }
    }
    Err("订阅内容不是有效的 Clash YAML 配置（缺少 proxies / proxy-groups / rules）".into())
}

fn extract_name_from_disposition(header: &str) -> Option<String> {
    for part in header.split(';') {
        let trimmed = part.trim();
        if let Some(rest) = trimmed.strip_prefix("filename*=") {
            let encoded = rest
                .trim_matches('"')
                .split("''")
                .nth(1)
                .unwrap_or(rest.trim_matches('"'));
            let decoded = percent_decode(encoded);
            let cleaned = strip_yaml_ext(decoded.trim());
            if !cleaned.is_empty() {
                return Some(cleaned);
            }
        }
        if let Some(rest) = trimmed.strip_prefix("filename=") {
            let cleaned = strip_yaml_ext(rest.trim_matches('"').trim());
            if !cleaned.is_empty() {
                return Some(cleaned);
            }
        }
    }
    None
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(byte) = u8::from_str_radix(hex, 16) {
                    out.push(byte);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn strip_yaml_ext(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".yaml") {
        name[..name.len() - 5].to_owned()
    } else if lower.ends_with(".yml") {
        name[..name.len() - 4].to_owned()
    } else {
        name.to_owned()
    }
}

fn default_name_from_url(raw_url: &str) -> String {
    url::Url::parse(raw_url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_else(|| "远程订阅".into())
}

fn fetch_subscription_url(raw_url: &str) -> Result<(String, Option<SubscriptionUsage>, Option<String>), String> {
    let trimmed = raw_url.trim();
    let parsed = url::Url::parse(trimmed).map_err(|_| "订阅链接格式无效，请输入 http:// 或 https:// 链接".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("订阅链接仅支持 http:// 或 https://".into());
    }
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(8))
        .timeout(Duration::from_secs(20))
        .build();
    let response = agent
        .get(trimmed)
        .set("User-Agent", "clash.meta/1.19 HDAO")
        .call()
        .map_err(|e| format!("拉取订阅失败：{e}"))?;

    let usage = response
        .header("subscription-userinfo")
        .and_then(parse_userinfo_header);
    let suggested_name = response
        .header("content-disposition")
        .and_then(extract_name_from_disposition);

    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(MAX_PROFILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "读取订阅响应失败".to_string())?;
    if bytes.len() as u64 > MAX_PROFILE_BYTES {
        return Err("订阅文件超过 8 MB 限制".into());
    }

    let yaml = normalize_subscription_yaml(&bytes)?;
    Ok((yaml, usage, suggested_name))
}

impl ProfileStore {
    fn meta_path(dir: &Path) -> PathBuf {
        dir.join("profiles.json")
    }

    pub fn profile_yaml_path(dir: &Path, id: &str) -> PathBuf {
        dir.join("profiles").join(format!("{id}.yaml"))
    }

    pub fn load_in(dir: &Path) -> Self {
        let path = Self::meta_path(dir);
        let Ok(bytes) = std::fs::read(path) else {
            return Self::default();
        };
        serde_json::from_slice(&bytes).unwrap_or_default()
    }

    pub fn save_in(&self, dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(dir).map_err(|_| "无法创建 Clash 配置目录".to_string())?;
        let raw = serde_json::to_vec_pretty(self).map_err(|_| "序列化订阅列表失败".to_string())?;
        crate::model::atomic_write(&Self::meta_path(dir), &raw)
            .map_err(|_| "保存订阅列表失败".to_string())
    }

    pub fn active_yaml_path(&self, dir: &Path) -> Option<PathBuf> {
        let id = self.active_id.as_deref()?;
        let path = Self::profile_yaml_path(dir, id);
        path.is_file().then_some(path)
    }

    pub fn active_meta(&self) -> Option<&ProfileMeta> {
        let id = self.active_id.as_deref()?;
        self.profiles.iter().find(|p| p.id == id)
    }

    pub fn import_url(
        &mut self,
        dir: &Path,
        url: &str,
        name: Option<&str>,
    ) -> Result<ProfileMeta, String> {
        let trimmed_url = url.trim();
        let (yaml, usage, suggested_name) = fetch_subscription_url(trimmed_url)?;
        let final_name = name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or(suggested_name)
            .unwrap_or_else(|| default_name_from_url(trimmed_url));

        let id = generate_id();
        let yaml_path = Self::profile_yaml_path(dir, &id);
        std::fs::create_dir_all(yaml_path.parent().unwrap())
            .map_err(|_| "无法创建订阅目录".to_string())?;
        crate::model::atomic_write(&yaml_path, yaml.as_bytes())
            .map_err(|_| "保存订阅配置失败".to_string())?;

        let meta = ProfileMeta {
            id: id.clone(),
            name: final_name,
            url: Some(trimmed_url.to_owned()),
            updated_at: now_unix(),
            usage,
        };
        self.profiles.push(meta.clone());
        if self.active_id.is_none() {
            self.active_id = Some(id);
        }
        self.save_in(dir)?;
        Ok(meta)
    }

    pub fn import_local_file(
        &mut self,
        dir: &Path,
        source: &Path,
        name: Option<&str>,
    ) -> Result<ProfileMeta, String> {
        let file = std::fs::File::open(source).map_err(|_| "无法打开选中的 YAML 文件".to_string())?;
        let mut bytes = Vec::new();
        file.take(MAX_PROFILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "读取本地 YAML 文件失败".to_string())?;
        if bytes.len() as u64 > MAX_PROFILE_BYTES {
            return Err("本地配置文件超过 8 MB 限制".into());
        }
        let yaml = normalize_subscription_yaml(&bytes)?;
        let final_name = name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| source.file_stem().and_then(|s| s.to_str()).map(str::to_owned))
            .unwrap_or_else(|| "本地配置".into());

        let id = generate_id();
        let yaml_path = Self::profile_yaml_path(dir, &id);
        std::fs::create_dir_all(yaml_path.parent().unwrap())
            .map_err(|_| "无法创建订阅目录".to_string())?;
        crate::model::atomic_write(&yaml_path, yaml.as_bytes())
            .map_err(|_| "保存订阅配置失败".to_string())?;

        let meta = ProfileMeta {
            id: id.clone(),
            name: final_name,
            url: None,
            updated_at: now_unix(),
            usage: None,
        };
        self.profiles.push(meta.clone());
        if self.active_id.is_none() {
            self.active_id = Some(id);
        }
        self.save_in(dir)?;
        Ok(meta)
    }

    pub fn update_profile(&mut self, dir: &Path, id: &str) -> Result<ProfileMeta, String> {
        let index = self
            .profiles
            .iter()
            .position(|p| p.id == id)
            .ok_or_else(|| "未找到该订阅".to_string())?;
        let url = self.profiles[index]
            .url
            .clone()
            .ok_or_else(|| "本地导入的配置不支持在线更新".to_string())?;
        let (yaml, usage, _) = fetch_subscription_url(&url)?;
        let yaml_path = Self::profile_yaml_path(dir, id);
        std::fs::create_dir_all(yaml_path.parent().unwrap())
            .map_err(|_| "无法创建订阅目录".to_string())?;
        crate::model::atomic_write(&yaml_path, yaml.as_bytes())
            .map_err(|_| "保存更新后的订阅失败".to_string())?;
        self.profiles[index].updated_at = now_unix();
        if usage.is_some() {
            self.profiles[index].usage = usage;
        }
        let updated = self.profiles[index].clone();
        self.save_in(dir)?;
        Ok(updated)
    }

    pub fn set_active(&mut self, dir: &Path, id: &str) -> Result<(), String> {
        if !self.profiles.iter().any(|p| p.id == id) {
            return Err("未找到目标订阅".into());
        }
        self.active_id = Some(id.to_owned());
        self.save_in(dir)
    }

    pub fn delete_profile(&mut self, dir: &Path, id: &str) -> Result<(), String> {
        let before = self.profiles.len();
        self.profiles.retain(|p| p.id != id);
        if self.profiles.len() == before {
            return Err("未找到要删除的订阅".into());
        }
        let _ = std::fs::remove_file(Self::profile_yaml_path(dir, id));
        if self.active_id.as_deref() == Some(id) {
            self.active_id = self.profiles.first().map(|p| p.id.clone());
        }
        self.save_in(dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hdao-clash-profiles-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn userinfo_header_parses_traffic_and_expire() {
        let usage = parse_userinfo_header("upload=100; download=200; total=1000; expire=1800000000")
            .expect("should parse header");
        assert_eq!(
            usage,
            SubscriptionUsage {
                upload: 100,
                download: 200,
                total: 1000,
                expire: Some(1800000000),
            }
        );
        assert!(parse_userinfo_header("unrelated=1").is_none());
    }

    #[test]
    fn normalize_yaml_decodes_base64_clash_yaml_and_rejects_invalid() {
        let yaml = "proxies:\n  - name: HK-01\n    type: ss\n    server: 1.2.3.4\n    port: 443\n";
        assert_eq!(normalize_subscription_yaml(yaml.as_bytes()).unwrap(), yaml);

        let encoded = base64::engine::general_purpose::STANDARD.encode(yaml);
        assert_eq!(normalize_subscription_yaml(encoded.as_bytes()).unwrap(), yaml);

        let err = normalize_subscription_yaml(b"not a clash config at all").unwrap_err();
        assert!(
            err.contains("订阅") || err.contains("YAML") || err.contains("Clash"),
            "unexpected err: {err}"
        );
    }

    #[test]
    fn profile_store_crud_and_active_switch() {
        let dir = temp_dir("crud");
        let src1 = dir.join("source1.yaml");
        let src2 = dir.join("source2.yaml");
        std::fs::write(
            &src1,
            "proxies:\n  - name: NodeA\n    type: ss\n    server: 1.1.1.1\n    port: 443\n",
        )
        .unwrap();
        std::fs::write(
            &src2,
            "proxies:\n  - name: NodeB\n    type: ss\n    server: 2.2.2.2\n    port: 443\n",
        )
        .unwrap();

        let mut store = ProfileStore::load_in(&dir);
        assert!(store.profiles.is_empty());

        let p1 = store.import_local_file(&dir, &src1, Some("主订阅")).unwrap();
        assert_eq!(store.active_id.as_deref(), Some(p1.id.as_str()));
        assert!(store.active_yaml_path(&dir).unwrap().is_file());

        let p2 = store.import_local_file(&dir, &src2, None).unwrap();
        assert_eq!(p2.name, "source2");
        store.set_active(&dir, &p2.id).unwrap();
        assert_eq!(store.active_id.as_deref(), Some(p2.id.as_str()));

        let reloaded = ProfileStore::load_in(&dir);
        assert_eq!(reloaded.profiles.len(), 2);
        assert_eq!(reloaded.active_id.as_deref(), Some(p2.id.as_str()));

        store.delete_profile(&dir, &p2.id).unwrap();
        assert_eq!(store.profiles.len(), 1);
        assert_eq!(store.active_id.as_deref(), Some(p1.id.as_str()));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
