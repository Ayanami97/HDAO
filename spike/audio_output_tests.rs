use super::*;
use std::time::SystemTime;

const ID: &str = "example.audio-output-test";
const TOKEN: &str = "0123456789abcdef0123456789abcdef";

fn manifest() -> Value {
    json!({
        "id": ID, "name": "音频测试", "author": "测试", "version": "1.0.0",
        "api": 1, "runtime": "js", "entry": "main.js", "cover": "cover.png",
        "owner": "tasks", "capabilities": ["card", "status.page", "action", "audio.output"],
        "dataVersion": 1, "permissions": {"audio.output": true}, "settings": []
    })
}

fn snapshot() -> Snapshot {
    Snapshot {
        devices: vec![Device {
            id: TOKEN.into(), name: "扬声器".into(), is_default: true,
        }],
        error: None,
    }
}

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Result<Self> {
        let suffix = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?.as_nanos();
        let root = std::env::temp_dir()
            .join(format!("daozai-audio-host-{}-{suffix}", std::process::id()));
        fs::create_dir(&root)?;
        let fixture = Self(root);
        fs::write(fixture.0.join("plugin.json"), manifest().to_string())?;
        fs::write(fixture.0.join("cover.png"), include_bytes!("examples/payday/cover.png"))?;
        fs::write(fixture.0.join("main.js"), r#"
function refresh(i) {
    if (!i.audioOutputs) return {card:"未授权"};
    return {card:i.audioOutputs.error || i.audioOutputs.devices.map(d=>d.name+":"+d.isDefault).join(",") || "无设备"};
}
"#)?;
        Ok(fixture)
    }
    fn path(&self) -> PathBuf {
        self.0.join("plugin.json")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn render(
    package: &Package,
    mock: Option<&devtools::MockInput>,
    audio: Option<Snapshot>,
) -> Result<Output> {
    package.render_input_with_audio(
        &Values::new(), &Value::Null, "2026-11-27", SourceInput::Unconfigured,
        Call::Refresh, mock, &mut Vec::new(), audio,
    ).map(|(output, _)| output)
}

#[test]
fn audio_manifest_requires_explicit_permission_and_companion_capabilities() -> Result<()> {
    assert!(Manifest::decode(&manifest().to_string())?.requests_audio_output());
    for (key, value) in [
        ("permissions", json!({})),
        ("permissions", json!({"audio.output": false})),
        ("permissions", json!({"audio.output": "true"})),
        ("capabilities", json!(["card", "status.page", "audio.output"])),
        ("capabilities", json!(["card", "action", "audio.output"])),
        ("capabilities", json!(["card", "status.page", "action"])),
    ] {
        let mut invalid = manifest();
        invalid[key] = value;
        assert!(Manifest::decode(&invalid.to_string()).is_err(), "{invalid}");
    }
    #[cfg(windows)]
    {
        let mut combined = manifest();
        combined["permissions"]["source.read"] = json!("file");
        let parsed = Manifest::decode(&combined.to_string())?;
        assert!(parsed.requests_audio_output());
        assert!(parsed.source_kind().is_some());
    }
    Ok(())
}

#[test]
fn audio_mock_is_explicit_validated_and_never_an_authorization_snapshot() -> Result<()> {
    let fixture = Fixture::new()?;
    let package = Package::read(&fixture.path())?;
    let ungranted = render(&package, None, None)?;
    assert_eq!(ungranted.card, "未授权");
    assert!(ungranted.audio_outputs.is_none());
    let mock: devtools::MockInput = serde_json::from_value(json!({"audioOutputs": snapshot()}))?;
    let simulated = render(&package, Some(&mock), None)?;
    assert_eq!(simulated.card, "扬声器:true");
    assert!(simulated.audio_outputs.is_none(), "离线模拟不能授予点击权限");
    let accepted = render(&package, None, Some(snapshot()))?;
    assert!(accepted.audio_outputs.as_ref().unwrap().contains(TOKEN));
    let mut failure = snapshot();
    failure.error = Some("切换失败，请刷新".into());
    let mock: devtools::MockInput = serde_json::from_value(json!({"audioOutputs": failure}))?;
    let failed = render(&package, Some(&mock), None)?;
    assert_eq!(failed.card, "切换失败，请刷新");
    assert!(!failure.contains(TOKEN));
    Ok(())
}

#[test]
fn ordinary_plugins_never_receive_audio_input_even_with_forged_permission_record() -> Result<()> {
    let fixture = Fixture::new()?;
    let mut raw = manifest();
    raw["permissions"] = json!({});
    raw["capabilities"] = json!(["card"]);
    fs::write(fixture.path(), raw.to_string())?;
    let package = Package::read(&fixture.path())?;
    let output = render(&package, None, Some(snapshot()))?;
    assert_eq!(output.card, "未授权");
    assert!(output.audio_outputs.is_none());
    let mock: devtools::MockInput = serde_json::from_value(json!({"audioOutputs": snapshot()}))?;
    assert!(render(&package, Some(&mock), None).is_err());
    let mut host = LocalPlugins::open(fixture.0.join("installed"));
    host.install(&fixture.path())?;
    assert!(host.set_audio_output_permission(ID, true).is_err());
    host.records.get_mut(ID).unwrap().audio_output_granted = true;
    assert!(!host.audio_output_permission_granted(ID));
    Ok(())
}

#[test]
fn audio_mock_rejects_malformed_tokens_duplicates_and_unknown_fields() -> Result<()> {
    let fixture = Fixture::new()?;
    let package = Package::read(&fixture.path())?;
    let mut invalid = Vec::new();
    for token in ["a".repeat(31), "a".repeat(33), TOKEN.to_uppercase(), "g".repeat(32)] {
        let mut value = snapshot();
        value.devices[0].id = token;
        invalid.push(value);
    }
    let mut duplicate = snapshot();
    duplicate.devices.push(duplicate.devices[0].clone());
    invalid.push(duplicate);
    let mut long_name = snapshot();
    long_name.devices[0].name = "x".repeat(257);
    invalid.push(long_name);
    let mut bad_name = snapshot();
    bad_name.devices[0].name = "扬声器\u{0000}".into();
    invalid.push(bad_name);
    for value in invalid {
        assert!(!value.valid());
        let mock: devtools::MockInput = serde_json::from_value(json!({"audioOutputs": value}))?;
        assert!(render(&package, Some(&mock), None).is_err());
    }
    let mut unknown = json!({"audioOutputs": snapshot()});
    unknown["audioOutputs"]["devices"][0]["endpointPath"] = json!("raw-path");
    assert!(serde_json::from_value::<devtools::MockInput>(unknown).is_err());
    Ok(())
}

#[test]
fn audio_permission_persists_but_uninstall_and_reinstall_require_a_new_grant() -> Result<()> {
    let fixture = Fixture::new()?;
    let dir = fixture.0.join("installed");
    let mut host = LocalPlugins::open(dir.clone());
    host.install(&fixture.path())?;
    assert!(!host.audio_output_permission_granted(ID));
    host.set_audio_output_permission(ID, true)?;
    drop(host);
    let mut host = LocalPlugins::open(dir);
    assert!(host.audio_output_permission_granted(ID));
    host.uninstall(ID, true)?;
    host.install(&fixture.path())?;
    assert!(!host.audio_output_permission_granted(ID));
    Ok(())
}

#[test]
fn audio_revocation_and_disable_cancel_existing_worker_before_os_selection() -> Result<()> {
    let fixture = Fixture::new()?;
    let mut host = LocalPlugins::open(fixture.0.join("installed"));
    host.install(&fixture.path())?;
    for revoke in [true, false] {
        host.set_audio_output_permission(ID, true)?;
        host.enable(ID, true)?;
        let cancelled = Arc::new(AtomicBool::new(false));
        host.jobs.insert(ID.into(), Job {
            cancelled: cancelled.clone(),
            reading_source: false,
            #[cfg(windows)]
            fetch: std::sync::mpsc::channel().1,
            // No OS operation: this is only the cancellation lifecycle fixture.
            result: std::thread::spawn(|| Err("fixture".into())),
        });
        host.audio_outputs.insert(ID.into(), snapshot());
        if revoke {
            host.set_audio_output_permission(ID, false)?;
        } else {
            host.enable(ID, false)?;
        }
        assert!(cancelled.load(Ordering::Acquire));
        assert!(!host.audio_outputs.contains_key(ID));
        assert!(!host.audio_output_token_authorized(ID, TOKEN));
        assert!(host.jobs.remove(ID).unwrap().result.join().unwrap().is_err());
    }
    Ok(())
}
