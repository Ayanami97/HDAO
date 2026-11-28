//! Available Windows playback endpoints. Call on a worker, never every UI frame.
//!
//! Reading is separate from selecting: no initialization, refresh or test changes
//! the system output. Raw endpoint IDs stay in the host; plugins receive tokens.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OutputDevice {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub devices: Vec<OutputDevice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Re-enumerates active render endpoints and their actual multimedia default.
pub fn snapshot() -> Result<Snapshot, String> {
    #[cfg(windows)]
    { platform::snapshot() }
    #[cfg(not(windows))]
    { Err("当前平台不支持 Windows 播放设备枚举".into()) }
}

/// Selects a freshly resolved endpoint for console and multimedia playback.
/// The communications role is never written. Success includes a fresh readback.
pub fn select(id: &str) -> Result<Snapshot, String> {
    if !valid_token(id) {
        return Err("输出设备标识无效，请刷新设备列表".into());
    }
    #[cfg(windows)]
    { platform::select(id) }
    #[cfg(not(windows))]
    { Err("当前平台不支持 Windows 播放设备切换".into()) }
}

fn token(endpoint: &str) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, endpoint.as_bytes());
    digest.as_ref()[..16].iter().map(|byte| format!("{byte:02x}")).collect()
}

fn valid_token(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

#[derive(Clone, Debug)]
struct Endpoint { raw_id: String, name: String }

#[derive(Clone, Debug, Default)]
struct Observation {
    endpoints: Vec<Endpoint>,
    multimedia: Option<String>,
    console: Option<String>,
    communications: Option<String>,
}

impl Observation {
    fn snapshot(&self) -> Snapshot {
        let mut devices: Vec<_> = self.endpoints.iter().map(|endpoint| OutputDevice {
            id: token(&endpoint.raw_id),
            name: endpoint.name.clone(),
            is_default: self.multimedia.as_deref() == Some(endpoint.raw_id.as_str()),
        }).collect();
        devices.sort_by(|a, b| b.is_default.cmp(&a.is_default)
            .then_with(|| a.name.cmp(&b.name)).then_with(|| a.id.cmp(&b.id)));
        Snapshot { devices, error: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PlaybackRole { Console, Multimedia }

fn select_observed(
    id: &str,
    before: Observation,
    mut write: impl FnMut(&str, PlaybackRole) -> Result<(), String>,
    mut read: impl FnMut() -> Result<Observation, String>,
) -> Result<Snapshot, String> {
    let mut matches = before.endpoints.iter().filter(|endpoint| token(&endpoint.raw_id) == id);
    let target = matches.next().ok_or("输出设备已断开或不可用，请刷新设备列表")?;
    if matches.next().is_some() {
        return Err("输出设备标识冲突，无法安全选择设备".into());
    }
    // Selecting the row already marked default is a true no-op, including when
    // Windows has a deliberately different console or communications default.
    if before.multimedia.as_deref() == Some(target.raw_id.as_str()) {
        return Ok(before.snapshot());
    }
    for (role, previous) in [
        (PlaybackRole::Console, before.console.as_deref()),
        (PlaybackRole::Multimedia, before.multimedia.as_deref()),
    ] {
        if previous != Some(target.raw_id.as_str()) {
            write(&target.raw_id, role)
                .map_err(|error| format!("切换未完成：{error}。请刷新查看系统当前输出"))?;
        }
    }
    let after = read().map_err(|error| format!("无法确认切换结果：{error}"))?;
    if after.multimedia.as_deref() != Some(target.raw_id.as_str())
        || after.console.as_deref() != Some(target.raw_id.as_str())
        || !after.endpoints.iter().any(|endpoint| endpoint.raw_id == target.raw_id)
    {
        return Err("Windows 未确认目标设备为当前播放输出，请刷新后重试".into());
    }
    if after.communications != before.communications {
        return Err("播放输出已更新，但通信默认设备在操作期间发生变化，请检查 Windows 声音设置".into());
    }
    Ok(after.snapshot())
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::ffi::c_void;
    use windows::{
        core::{BSTR, GUID, HRESULT, Interface, IUnknown, IUnknown_Vtbl, PCWSTR},
        Win32::{
            Foundation::{ERROR_NOT_FOUND, RPC_E_CHANGED_MODE},
            Media::Audio::{
                eCommunications, eConsole, eMultimedia, eRender, ERole, IMMDevice,
                IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
            },
            System::Com::{
                CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
                CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ,
            },
            UI::Shell::PropertiesSystem::PROPERTYKEY,
        },
    };

    // PKEY_Device_FriendlyName, documented in functiondiscoverykeys_devpkey.h.
    const FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 14,
    };

    struct Apartment(bool);
    impl Apartment {
        fn enter() -> Result<Self, String> {
            let result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            if result == RPC_E_CHANGED_MODE {
                // The caller already owns an STA. Core Audio supports that
                // apartment; do not uninitialize someone else's COM lifetime.
                return Ok(Self(false));
            }
            result.ok().map_err(|error| failure("初始化音频接口", error))?;
            Ok(Self(true))
        }
    }
    impl Drop for Apartment {
        fn drop(&mut self) { if self.0 { unsafe { CoUninitialize() }; } }
    }

    fn failure(action: &str, error: windows::core::Error) -> String {
        format!("{action}失败（0x{:08X}）：{}", error.code().0 as u32, error.message())
    }

    fn enumerator() -> Result<IMMDeviceEnumerator, String> {
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
            .map_err(|error| failure("连接 Windows 音频服务", error))
    }

    fn endpoint_id(device: &IMMDevice) -> Result<String, String> {
        let allocated = unsafe { device.GetId() }.map_err(|error| failure("读取设备标识", error))?;
        let text = unsafe { allocated.to_string() };
        unsafe { CoTaskMemFree(Some(allocated.0.cast())); }
        text.map_err(|error| format!("音频设备标识编码无效：{error}"))
    }

    fn default_id(enumerator: &IMMDeviceEnumerator, role: ERole) -> Result<Option<String>, String> {
        match unsafe { enumerator.GetDefaultAudioEndpoint(eRender, role) } {
            Ok(device) => endpoint_id(&device).map(Some),
            Err(error) if error.code() == HRESULT::from_win32(ERROR_NOT_FOUND.0) => Ok(None),
            Err(error) => Err(failure("读取默认播放设备", error)),
        }
    }

    fn observe(enumerator: &IMMDeviceEnumerator) -> Result<Observation, String> {
        let collection = unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) }
            .map_err(|error| failure("枚举播放设备", error))?;
        let count = unsafe { collection.GetCount() }.map_err(|error| failure("读取设备数量", error))?;
        let mut endpoints = Vec::new();
        for index in 0..count {
            let device = unsafe { collection.Item(index) }.map_err(|error| failure("读取播放设备", error))?;
            let state = unsafe { device.GetState() }.map_err(|error| failure("读取设备状态", error))?;
            if state != DEVICE_STATE_ACTIVE { continue; }
            let raw_id = endpoint_id(&device)?;
            let properties = unsafe { device.OpenPropertyStore(STGM_READ) }
                .map_err(|error| failure("读取设备属性", error))?;
            let value = unsafe { properties.GetValue(&FRIENDLY_NAME) }
                .map_err(|error| failure("读取设备名称", error))?;
            let name = BSTR::try_from(&value).map_err(|error| failure("解析设备名称", error))?.to_string();
            if name.trim().is_empty() { return Err("Windows 返回了空的播放设备名称".into()); }
            endpoints.push(Endpoint { raw_id, name });
        }
        Ok(Observation {
            endpoints,
            multimedia: default_id(enumerator, eMultimedia)?,
            console: default_id(enumerator, eConsole)?,
            communications: default_id(enumerator, eCommunications)?,
        })
    }

    // IPolicyConfig is an optional, undocumented Windows COM ABI. Only activate
    // its known IID; no registry edits or guessed alternate interfaces.
    // ABI facts: https://github.com/LizardByte/Sunshine/blob/master/src/platform/windows/PolicyConfig.h
    // The first ten methods after IUnknown precede SetDefaultEndpoint (slot 13).
    // This independent binding implements no other policy operations.
    #[repr(transparent)]
    #[derive(Clone)]
    struct PolicyConfig(IUnknown);
    unsafe impl Interface for PolicyConfig {
        type Vtable = PolicyVtable;
        const IID: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
    }
    #[repr(C)]
    struct PolicyVtable {
        base: IUnknown_Vtbl,
        unused: [usize; 10],
        set_default: unsafe extern "system" fn(*mut c_void, PCWSTR, ERole) -> HRESULT,
        unused_visibility: usize,
    }
    impl PolicyConfig {
        fn create() -> Result<Self, String> {
            let class = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
            unsafe { CoCreateInstance(&class, None, CLSCTX_ALL) }
                .map_err(|error| failure("当前系统的默认输出切换接口不可用", error))
        }
        fn select(&self, id: &str, role: PlaybackRole) -> Result<(), String> {
            let wide: Vec<u16> = id.encode_utf16().chain([0]).collect();
            let role = match role { PlaybackRole::Console => eConsole, PlaybackRole::Multimedia => eMultimedia };
            unsafe { (self.vtable().set_default)(self.as_raw(), PCWSTR(wide.as_ptr()), role) }
                .ok().map_err(|error| failure("设置默认播放设备", error))
        }
    }

    pub(super) fn snapshot() -> Result<Snapshot, String> {
        let _apartment = Apartment::enter()?;
        let enumerator = enumerator()?;
        Ok(observe(&enumerator)?.snapshot())
    }

    #[cfg(test)]
    pub(super) fn probe_policy_read_only() -> Result<(), String> {
        let _apartment = Apartment::enter()?;
        // Creating and releasing the interface does not invoke a policy method.
        let _policy = PolicyConfig::create()?;
        Ok(())
    }

    pub(super) fn select(id: &str) -> Result<Snapshot, String> {
        let _apartment = Apartment::enter()?;
        let enumerator = enumerator()?;
        let before = observe(&enumerator)?;
        let mut policy = None;
        select_observed(id, before, |target, role| {
            if policy.is_none() { policy = Some(PolicyConfig::create()?); }
            policy.as_ref().unwrap().select(target, role)
        }, || observe(&enumerator))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn observed(default: &str) -> Observation {
        Observation {
            endpoints: ["endpoint-a", "endpoint-b"].into_iter().map(|id| Endpoint {
                raw_id: id.into(), name: "同名扬声器".into(),
            }).collect(),
            multimedia: Some(default.into()), console: Some(default.into()),
            communications: Some("communications-headset".into()),
        }
    }

    #[test]
    fn audio_output_tokens_are_stable_opaque_and_json_uses_the_sdk_contract() {
        assert_eq!(token("abc"), "ba7816bf8f01cfea414140de5dae2223");
        assert!(valid_token(&token("endpoint-a")));
        assert!(!valid_token("{0.0.0.00000000}.raw-endpoint"));
        let json = serde_json::to_value(observed("endpoint-b").snapshot()).unwrap();
        let devices = json["devices"].as_array().unwrap();
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0]["isDefault"], true);
        assert_eq!(devices[0]["id"], token("endpoint-b"));
        assert!(devices[0].get("is_default").is_none());
        assert!(!json.to_string().contains("endpoint-b"));
        assert_ne!(devices[0]["id"], devices[1]["id"]);
    }

    #[test]
    fn audio_output_already_default_and_stale_tokens_do_not_write_system_state() {
        let before = observed("endpoint-a");
        let result = select_observed(&token("endpoint-a"), before.clone(),
            |_, _| panic!("no-op must not write"), || panic!("no-op already has fresh enumeration"));
        assert!(result.is_ok());
        assert!(select_observed(&token("unplugged"), before,
            |_, _| panic!("missing endpoint must not write"), || panic!("must not reach readback")).is_err());
        assert!(select("bad-token").is_err());
    }

    #[test]
    fn audio_output_selection_resolves_exact_endpoint_and_verifies_both_playback_roles() {
        let mut written = Vec::new();
        let result = select_observed(&token("endpoint-b"), observed("endpoint-a"),
            |id, role| { written.push((id.to_owned(), role)); Ok(()) }, || Ok(observed("endpoint-b")));
        assert!(result.unwrap().devices[0].is_default);
        assert_eq!(written, vec![("endpoint-b".into(), PlaybackRole::Console), ("endpoint-b".into(), PlaybackRole::Multimedia)]);
        assert!(select_observed(&token("endpoint-b"), observed("endpoint-a"),
            |_, _| Ok(()), || Ok(observed("endpoint-a"))).is_err());
    }

    #[test]
    fn audio_output_partial_failure_and_communications_changes_are_not_reported_as_success() {
        let error = select_observed(&token("endpoint-b"), observed("endpoint-a"),
            |_, role| if role == PlaybackRole::Multimedia { Err("denied".into()) } else { Ok(()) },
            || panic!("write failure must be returned")).unwrap_err();
        assert!(error.contains("denied"));
        let mut after = observed("endpoint-b"); after.communications = Some("changed-elsewhere".into());
        assert!(select_observed(&token("endpoint-b"), observed("endpoint-a"),
            |_, _| Ok(()), || Ok(after.clone())).is_err());
    }

    #[test]
    #[cfg(windows)]
    #[ignore = "Read-only hardware check; enumerates playback devices without selecting one"]
    fn audio_outputs_live_read_only() {
        let current = snapshot().expect("Windows audio query must succeed");
        println!("available playback devices={}", current.devices.len());
        platform::probe_policy_read_only().expect("IPolicyConfig activation must succeed");
        println!("IPolicyConfig available=true; no selection method was called");
        assert!(current.devices.iter().filter(|device| device.is_default).count() <= 1);
        for device in current.devices {
            assert!(valid_token(&device.id));
            assert!(!device.name.trim().is_empty());
            println!("output={} default={}", device.name, device.is_default);
        }
    }
}
