# HDAO Built-in Mihomo Integration & Rebrand Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace `daozai`'s external-controller Clash page with a self-contained, built-in Mihomo (Clash.Meta) proxy module (subscription import, latency test, TUN virtual NIC, system proxy, dual-layer egui UI) and rebrand the application to **HDAO**, deploy locally, and push code.

**Architecture:** HDAO embeds and manages the official `mihomo.exe` core alongside `wintun.dll` and `country.mmdb`, storing profiles and settings under `%APPDATA%\HDAO\clash\`. A background Rust service communicates with `mihomo.exe` over a randomized loopback external-controller port and secret, while a two-tier `egui` UI provides quick controls in the top island (`src/clash_ui.rs`) and full management in a dedicated native viewport (`src/clash_manager_ui.rs`).

**Tech Stack:** Rust (`eframe`/`egui` 0.31, `ureq`, `serde`/`serde_json`/`serde_yaml`, `windows` 0.58 WinINet/JobObject/ShellExecuteW), Mihomo (Clash.Meta) Windows x64 binary, Wintun (`wintun.dll`), MaxMind `country.mmdb`.

**Spec:** `docs/superpowers/specs/2026-12-04-hdao-mihomo-integration-design.md`

## Global Constraints

- Pure Rust build toolchain (`stable-x86_64-pc-windows-msvc`); no Flutter/Dart or Go build dependencies.
- All existing non-Clash island features (weather, performance, bluetooth, lyrics, mail OTP, calendar, todo, AI quota, etc.) must remain intact.
- Never prompt UAC on normal HDAO startup; only request elevation when the user enables TUN while non-admin.
- Never leave orphan `mihomo.exe` processes or stale Windows system proxy settings when HDAO exits.
- Network requests and latency tests must run off the `egui` UI thread.
- First launch under `%APPDATA%\HDAO` must auto-migrate existing `%APPDATA%\Daozai` data if `%APPDATA%\HDAO` does not yet exist.
- Local deployment must live outside the `f:\HDAO` git workspace (e.g., `F:\HDAO-App\`) so it never collides with repository files.

## Review Focus

1. **First-run offline/restricted-network validation:** `mihomo -t` and core startup must succeed without hitting GitHub for `country.mmdb` by seeding bundled `country.mmdb` into `%APPDATA%\HDAO\clash\`. (Pinned in Task 3)
2. **Base64-encoded subscription payloads & malformed URLs:** Importing a Base64-wrapped Clash YAML subscription must decode cleanly, and non-Clash/invalid payloads must return a clear Chinese error without corrupting existing profiles. (Pinned in Task 2)
3. **TUN enabled on a subscription without DNS config:** Enabling TUN when the active profile lacks `dns.enable: true` must inject a valid `fake-ip` DNS block in `runtime.yaml` so traffic resolves. (Pinned in Task 3)
4. **Unexpected crash / clean shutdown cleanup:** Exiting HDAO must disable system proxy only if HDAO enabled it and terminate the managed `mihomo.exe` process cleanly; Job Object binding covers crashes. (Pinned in Task 3 & Task 5)
5. **Daozai → HDAO data migration idempotency:** Migration copies `%APPDATA%\Daozai` to `%APPDATA%\HDAO` only when `%APPDATA%\HDAO` does not exist, never overwriting existing HDAO data. (Pinned in Task 7)

---

### Task 1: Environment Setup, YAML Dependency & Core Asset Fetcher

**Files:**
- Modify: `Cargo.toml`
- Modify: `.gitignore`
- Create: `scripts/fetch-clash-core.ps1`

**Interfaces:**
- Produces: Working `cargo` toolchain on local machine; `serde_yaml` crate dependency; `core/mihomo.exe`, `core/wintun.dll`, `core/country.mmdb` downloaded and verified by `scripts/fetch-clash-core.ps1`.

- [ ] **Step 1: Install Rust toolchain if missing and verify baseline compile**
  Run `rustup` installer (`stable-x86_64-pc-windows-msvc`) if `cargo` is not in PATH, then verify:
  Run: `cargo --version; rustc --version`
  Expected: Prints `cargo 1.x` and `rustc 1.x` with exit code 0.

- [ ] **Step 2: Add `serde_yaml = "0.9"` to `Cargo.toml` and ignore `core/` binaries in `.gitignore`**
  Add `serde_yaml = "0.9"` under `[dependencies]` in `Cargo.toml` and add `/core/` to `.gitignore`.

- [ ] **Step 3: Create `scripts/fetch-clash-core.ps1`**
  Script downloads official MetaCubeX Mihomo Windows amd64 release zip (`mihomo-windows-amd64*.exe` → `core/mihomo.exe`), official Wintun amd64 (`wintun.dll` → `core/wintun.dll`), and `country.mmdb` (`core/country.mmdb`), verifies non-empty files and prints SHA256 hashes.

- [ ] **Step 4: Run `scripts/fetch-clash-core.ps1` and `cargo check`**
  Run: `powershell -ExecutionPolicy Bypass -File scripts/fetch-clash-core.ps1`
  Expected: `core/mihomo.exe`, `core/wintun.dll`, and `core/country.mmdb` exist and `core\mihomo.exe -v` prints Mihomo version.

- [ ] **Step 5: Commit**
  `git add Cargo.toml Cargo.lock .gitignore scripts/fetch-clash-core.ps1 docs/superpowers/`
  `git commit -m "chore: add serde_yaml and clash core asset fetcher"`

---

### Task 2: Subscription Profile Manager (`src/clash_profiles.rs`)

**Files:**
- Create: `src/clash_profiles.rs`
- Modify: `src/lib.rs` (declare `pub mod clash_profiles;`)

**Interfaces:**
- Consumes: `crate::model::config_dir()`, `crate::model::atomic_write()`
- Produces:
  - `pub struct SubscriptionUsage { pub upload: u64, pub download: u64, pub total: u64, pub expire: Option<i64> }`
  - `pub struct ProfileMeta { pub id: String, pub name: String, pub url: Option<String>, pub updated_at: i64, pub usage: Option<SubscriptionUsage> }`
  - `pub struct ProfileStore { pub active_id: Option<String>, pub profiles: Vec<ProfileMeta> }`
  - `impl ProfileStore { pub fn load_in(dir: &Path) -> Self; pub fn save_in(&self, dir: &Path) -> Result<(), String>; pub fn active_yaml_path(&self, dir: &Path) -> Option<PathBuf>; pub fn import_url(&mut self, dir: &Path, url: &str, name: Option<&str>) -> Result<ProfileMeta, String>; pub fn import_local_file(&mut self, dir: &Path, source: &Path, name: Option<&str>) -> Result<ProfileMeta, String>; pub fn update_profile(&mut self, dir: &Path, id: &str) -> Result<ProfileMeta, String>; pub fn set_active(&mut self, dir: &Path, id: &str) -> Result<(), String>; pub fn delete_profile(&mut self, dir: &Path, id: &str) -> Result<(), String>; }`
  - `pub fn parse_userinfo_header(header: &str) -> Option<SubscriptionUsage>`
  - `pub fn normalize_subscription_yaml(raw: &[u8]) -> Result<String, String>`

- [ ] **Step 1: Write failing unit tests in `src/clash_profiles.rs`**
  Tests covering:
  - `userinfo_header_parses_traffic_and_expire`: `"upload=100; download=200; total=1000; expire=1800000000"` → exact `SubscriptionUsage`.
  - `normalize_yaml_decodes_base64_clash_yaml_and_rejects_invalid`: Base64-encoded YAML containing `proxies:` decodes to valid YAML; random garbage returns `Err` with Chinese message.
  - `profile_store_crud_and_active_switch`: import local YAML, verify `active_id` auto-selected, import second profile, switch active, delete active falls back to remaining profile.

- [ ] **Step 2: Run tests to verify failure**
  Run: `cargo test clash_profiles -- --nocapture`
  Expected: FAIL (unimplemented).

- [ ] **Step 3: Implement `src/clash_profiles.rs`**
  Use `ureq` with `User-Agent: clash.meta` and 15s timeout for URL downloads, parse `Subscription-Userinfo` and `Content-Disposition` filename, validate decoded YAML contains a YAML mapping with `proxies` or `proxy-providers`, persist `profiles/<id>.yaml` and `profiles.json` via `atomic_write`.

- [ ] **Step 4: Run tests to verify pass**
  Run: `cargo test clash_profiles -- --nocapture`
  Expected: PASS.

- [ ] **Step 5: Commit**
  `git add src/clash_profiles.rs src/lib.rs`
  `git commit -m "feat(clash): add subscription profile manager"`

---

### Task 3: Managed Mihomo Core & Runtime Config Builder (`src/clash_core.rs`)

**Files:**
- Create: `src/clash_core.rs`
- Modify: `src/lib.rs` (declare `pub mod clash_core;`)

**Interfaces:**
- Consumes: `crate::clash_profiles::ProfileStore`, `crate::model::config_dir()`
- Produces:
  - `pub struct CoreSettings { pub mixed_port: u16, pub allow_lan: bool, pub tun_enabled: bool, pub tun_stack: String, pub system_proxy_enabled: bool, pub auto_start_core: bool, pub delay_test_url: String, pub mode: String }`
  - `pub struct RuntimeEndpoint { pub endpoint: String, pub secret: String, pub mixed_port: u16, pub tun_enabled: bool }`
  - `pub fn build_runtime_yaml(profile_yaml: &str, settings: &CoreSettings, controller_port: u16, secret: &str) -> Result<String, String>`
  - `pub struct CoreManager` with:
    - `pub fn new() -> Self`
    - `pub fn settings(&self) -> &CoreSettings`
    - `pub fn save_settings(&mut self, settings: CoreSettings) -> Result<(), String>`
    - `pub fn core_binary_path() -> Result<PathBuf, String>`
    - `pub fn seed_geodata(home_dir: &Path) -> Result<(), String>`
    - `pub fn validate_yaml(home_dir: &Path, yaml_path: &Path) -> Result<(), String>`
    - `pub fn start_or_reload(&mut self, profile_yaml_path: &Path) -> Result<RuntimeEndpoint, String>`
    - `pub fn stop(&mut self)`
    - `pub fn is_running(&mut self) -> bool`
    - `pub fn is_elevated() -> bool`
    - `pub fn request_elevated_tun(&mut self, profile_yaml_path: &Path) -> Result<RuntimeEndpoint, String>`
    - `pub fn recent_logs(&self) -> Vec<String>`

- [ ] **Step 1: Write failing unit tests in `src/clash_core.rs`**
  Tests covering:
  - `runtime_yaml_overrides_controller_port_secret_and_mixed_port`: verifies `external-controller` is `127.0.0.1:<port>`, `secret` matches, `mixed-port` matches, and original `proxies`/`proxy-groups`/`rules` are preserved.
  - `runtime_yaml_injects_fake_ip_dns_when_tun_enabled_without_dns`: when `tun_enabled = true` and profile has no `dns` section, `runtime.yaml` contains `tun.enable: true`, `tun.stack`, `tun.auto-route: true`, `tun.auto-detect-interface: true`, and `dns.enable: true` with `enhanced-mode: fake-ip`.
  - `seed_geodata_copies_country_mmdb_without_overwriting_existing`: verifies `country.mmdb` is copied into target home dir when missing.

- [ ] **Step 2: Run tests to verify failure**
  Run: `cargo test clash_core -- --nocapture`
  Expected: FAIL.

- [ ] **Step 3: Implement `src/clash_core.rs`**
  - Locate `core/mihomo.exe` relative to `current_exe()` (falling back to `%APPDATA%\HDAO\clash\bin\mihomo.exe`).
  - Bind spawned `mihomo.exe` to a Windows Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` and `CREATE_NO_WINDOW`, capturing stdout/stderr lines into a bounded ring buffer (`VecDeque<String>`, max 300 lines) for the Logs tab.
  - For TUN when non-admin, use `ShellExecuteW(..., "runas", ...)` to launch elevated `mihomo.exe` (and stop via `/configs` or elevated shutdown / clean stop on exit) or detect admin token via `OpenProcessToken` + `TokenElevation`.
  - Implement `Drop for CoreManager` to cleanly stop `mihomo.exe`.

- [ ] **Step 4: Run tests to verify pass**
  Run: `cargo test clash_core -- --nocapture`
  Expected: PASS.

- [ ] **Step 5: Commit**
  `git add src/clash_core.rs src/lib.rs`
  `git commit -m "feat(clash): add managed mihomo core and runtime yaml builder"`

---

### Task 4: Mihomo REST API Client, Latency Testing & Service (`src/clash.rs`)

**Files:**
- Modify: `src/clash.rs`

**Interfaces:**
- Consumes: `RuntimeEndpoint` (endpoint + secret)
- Produces:
  - `pub enum DelayState { Untested, Testing, Ms(u32), Timeout }`
  - Updated `Snapshot` including `pub delays: HashMap<String, DelayState>`, `pub tun_enabled: bool`
  - Updated `Command` enum: `Refresh`, `SetMode(String)`, `Select { group: String, proxy: String }`, `TestProxy { proxy: String, url: String }`, `TestGroup { group: String, url: String }`, `CloseAllConnections`
  - `Service::start(config: Config) -> Self` (keeping loopback-only validation, removing external `Config::import_local()` and DPAPI file load/save)

- [ ] **Step 1: Write failing unit tests in `src/clash.rs`**
  Tests covering:
  - `proxy_delay_endpoint_returns_ms_and_handles_timeout`: mock `GET /proxies/HK-01/delay?timeout=5000&url=...` returning `{"delay":84}` → `DelayState::Ms(84)`, and HTTP 504/503 → `DelayState::Timeout`.
  - `group_delay_endpoint_parses_map`: mock `GET /group/PROXY/delay?...` returning `{"HK-01":42,"JP-01":180}` → map entries populated.
  - `close_all_connections_sends_delete_connections`: mock `DELETE /connections` → 204 No Content.

- [ ] **Step 2: Run tests to verify failure**
  Run: `cargo test clash::tests -- --nocapture`
  Expected: FAIL.

- [ ] **Step 3: Refactor `src/clash.rs`**
  Remove `Config::import_local`, `Config::load/save`, `protect`, and `parse_local_config` (keep `Config { endpoint, secret }`, `normalize_endpoint`, `yaml_connection_scalar` if needed or remove unused). Implement `test_proxy_delay`, `test_group_delay`, `close_all_connections`, and integrate them into `Service` without blocking regular snapshot polling.

- [ ] **Step 4: Run tests to verify pass**
  Run: `cargo test clash::tests -- --nocapture`
  Expected: PASS.

- [ ] **Step 5: Commit**
  `git add src/clash.rs`
  `git commit -m "feat(clash): add delay testing and remove external controller import"`

---

### Task 5: Managed System Proxy Control (`src/clash_system_proxy.rs`)

**Files:**
- Modify: `src/clash_system_proxy.rs`

**Interfaces:**
- Produces:
  - `pub(crate) fn read_for_port(port: u16) -> Result<Toggle, String>`
  - `pub(crate) fn set_enabled(port: u16, enable: bool) -> Result<Toggle, String>`
  - `pub(crate) fn disable_if_owned(port: u16)` (called on HDAO exit; only turns off Windows manual proxy if it currently points to `127.0.0.1:<port>`)

- [ ] **Step 1: Write failing unit tests in `src/clash_system_proxy.rs`**
  Tests covering:
  - `same_server_matches_localhost_and_http_https_pairs`
  - `disable_if_owned_leaves_foreign_proxy_untouched` (unit test on `ManualProxy` helper logic)

- [ ] **Step 2: Run tests to verify failure**
  Run: `cargo test clash::system_proxy -- --nocapture`
  Expected: FAIL.

- [ ] **Step 3: Refactor `src/clash_system_proxy.rs`**
  Remove dependency on `Config::local_config_text()`. Accept `port: u16` directly from HDAO's `CoreSettings.mixed_port`, write standard Windows LAN bypass list (`localhost;127.*;10.*;172.16.*;172.17.*;172.18.*;172.19.*;172.20.*;172.21.*;172.22.*;172.23.*;172.24.*;172.25.*;172.26.*;172.27.*;172.28.*;172.29.*;172.30.*;172.31.*;192.168.*;<local>`) when enabling, and implement `disable_if_owned`.

- [ ] **Step 4: Run tests to verify pass**
  Run: `cargo test clash::system_proxy -- --nocapture`
  Expected: PASS.

- [ ] **Step 5: Commit**
  `git add src/clash_system_proxy.rs`
  `git commit -m "feat(clash): bind system proxy directly to managed mihomo port"`

---

### Task 6: Island Clash Card UI & Independent Management Window (`src/clash_ui.rs`, `src/clash_manager_ui.rs`, `src/app.rs`, `src/main.rs`)

**Files:**
- Modify: `src/clash_ui.rs`
- Create: `src/clash_manager_ui.rs`
- Modify: `src/lib.rs`, `src/app.rs`, `src/main.rs`, `src/mihome_ui_tests.rs`, `src/ui_tests.rs`

**Interfaces:**
- Consumes: `clash_profiles::ProfileStore`, `clash_core::CoreManager`, `clash::Service`, `clash::system_proxy`
- Produces:
  - `clash_ui::State` holding `CoreManager`, `ProfileStore`, `Option<clash::Service>`, `Snapshot`, `manager_open: bool`, and async task receivers for profile import/update/core start.
  - `App::page_clash(&mut self, c: &Card, env: &Env, cmds: &mut Vec<Cmd>)`
  - `App::show_clash_manager(&mut self, ctx: &egui::Context)` (rendered via `ctx.show_viewport_immediate` when `self.clash.manager_open` is true)
  - `App::shutdown_clash(&mut self)` (called on app exit to disable owned system proxy and stop `mihomo.exe`)

- [ ] **Step 1: Implement `src/clash_manager_ui.rs` with 4 tabs**
  - **订阅** tab: URL input + optional name + 「导入」 button, 「从本地文件导入」 button (Windows file picker or path input), profile list with traffic usage bar (`upload + download / total`), expiry date, active badge, 「切换」 / 「更新」 / 「删除」 buttons.
  - **代理与测速** tab: mode selector (`规则` / `全局` / `直连`), group selector, 「一键测速」 button, sort-by-delay toggle, scrollable node list with colored delay badge (`<150ms` green, `150-400ms` orange, `>400ms` red, `超时`).
  - **网络与 TUN** tab: system proxy toggle, TUN toggle (with elevation status/prompt), `mixed-port` input, `allow-lan` toggle, `tun_stack` selector (`system`/`gvisor`/`mixed`), `auto_start_core` toggle, core version & 「重启内核」 button.
  - **连接与日志** tab: active connections count, cumulative upload/download, 「断开全部连接」 button, scrollable recent core logs.

- [ ] **Step 2: Rewrite `src/clash_ui.rs` for the top island card**
  - Header: core status dot + live speeds + 「管理」 button (sets `manager_open = true`).
  - Quick toggles row: System Proxy toggle + TUN toggle.
  - Mode row: `规则` / `全局` / `直连`.
  - Proxy group switcher + 「测速」 button + node buttons with right-aligned delay ms text + pagination.
  - If no profile is imported yet, show clear empty state with 「导入订阅」 button opening the manager window on the Subscriptions tab.

- [ ] **Step 3: Wire `show_clash_manager` and `shutdown_clash` in `src/app.rs` & `src/main.rs`, update tests**
  Call `self.show_clash_manager(ctx)` in the main `update()` loop alongside `show_settings_window`, and call `self.shutdown_clash()` on app exit / `Drop`. Update `mihome_ui_tests.rs` and `ui_tests.rs` for the updated `clash_ui::State`.

- [ ] **Step 4: Run UI & clash tests**
  Run: `cargo test clash -- --nocapture; cargo test mihome_ui_tests -- --nocapture`
  Expected: PASS.

- [ ] **Step 5: Commit**
  `git add src/clash_ui.rs src/clash_manager_ui.rs src/lib.rs src/app.rs src/main.rs src/mihome_ui_tests.rs src/ui_tests.rs`
  `git commit -m "feat(clash): add built-in island controls and management window"`

---

### Task 7: Rebrand Daozai → HDAO & Auto-Migrate User Data

**Files:**
- Modify: `Cargo.toml`, `app.rc`, `build.rs`
- Modify: `src/model.rs`, `src/tray.rs`, `src/main.rs`, `src/app.rs`, `src/extras.rs`, `src/updates.rs`, `src/diagnostics.rs`
- Modify: `scripts/package.ps1`, `installer/setup.nsi`, `installer/bundle-files.txt`, `.github/workflows/ci.yml`

**Interfaces:**
- Produces:
  - Binary & package name `hdao` (`hdao.exe`)
  - `model::config_dir()` returning `%APPDATA%\HDAO` (overridable by `HDAO_DATA_DIR`, falling back to `DAOZAI_DATA_DIR` for compatibility), with `migrate_from_daozai_if_needed(target: &Path, legacy: &Path)` copying `%APPDATA%\Daozai` once when target does not exist.
  - Tray & window identity: title `"HDAO"`, tray tip `"HDAO"`, menu `"关于 HDAO"`, mutex `"Local\\HDAO.SingleInstance"`, tray class `"HdaoTray"`, registry run key `"HDAO"`.
  - Packaging scripts bundling `core/mihomo.exe`, `core/wintun.dll`, `core/country.mmdb`.

- [ ] **Step 1: Write failing unit test for `migrate_from_daozai_if_needed` in `src/model.rs`**
  - Test that when `target` does not exist and `legacy` has `settings.txt`, files are copied to `target`.
  - Test that when `target` already exists, existing files in `target` are NOT overwritten.

- [ ] **Step 2: Apply HDAO rename across Rust code, `Cargo.toml`, `app.rc`, and packaging scripts**
  Update all user-facing strings, window titles, tray labels, single-instance mutex, auto-start key, and `package.ps1` / `setup.nsi` / `ci.yml`. Keep all tests updated to match `"HDAO"`.

- [ ] **Step 3: Run full test suite**
  Run: `cargo test --lib --bins --features sdk-js,sdk-material -- --test-threads=1`
  Expected: All tests PASS.

- [ ] **Step 4: Commit**
  `git add -A`
  `git commit -m "feat: rebrand Daozai to HDAO with data migration and core bundling"`

---

### Task 8: Release Build, Local Deployment & Git Push

**Files:**
- Deploy output: `F:\HDAO-App\hdao.exe`, `F:\HDAO-App\core\mihomo.exe`, `F:\HDAO-App\core\wintun.dll`, `F:\HDAO-App\core\country.mmdb`

- [ ] **Step 1: Build Release `hdao.exe`**
  Run: `cargo build --release --features sdk-js,sdk-material --bin hdao --target x86_64-pc-windows-msvc`
  Expected: `target\x86_64-pc-windows-msvc\release\hdao.exe` built with exit code 0.

- [ ] **Step 2: Replace running local Daozai with HDAO**
  - Stop running `daozai.exe` process.
  - Check `HKCU:\Software\Microsoft\Windows\CurrentVersion\Run` for `Daozai` and remove it if present so both apps don't auto-start together.
  - Copy `hdao.exe` and `core/` (`mihomo.exe`, `wintun.dll`, `country.mmdb`) into `F:\HDAO-App\`.
  - Launch `F:\HDAO-App\hdao.exe` and verify `Get-Process hdao` is running and `%APPDATA%\HDAO` was created/migrated.

- [ ] **Step 3: Push code to remote repository**
  Confirm target remote URL/branch with user (default `origin` in `f:\HDAO`), then `git push`.
