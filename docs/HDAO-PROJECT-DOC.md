# HDAO 项目文档

> **版本**：v0.7.1\
> **仓库地址**：https://github.com/Ayanami97/HDAO  
> **平台支持**：Windows 10 / Windows 11（x64）  
> **技术栈**：Rust + `eframe` / `egui` 0.31 + Win32 API + 内置 Mihomo（Clash.Meta）内核  
> **开源协议**：GPL-3.0（原岛仔 MIT 声明保留于 `LICENSE-MIT`）

---

## 1. 项目概述

**HDAO** 是基于开源 Windows 桌面信息岛项目（原岛仔 Daozai）深度演进与更名的桌面效率工具。它以纯 Rust 构建（不依赖 Electron），常驻屏幕边缘、悬停平滑展开，在保留全部桌面信息岛能力的同时，**彻底内置了 Mihomo（Clash.Meta）代理核心**，可在单一软件内一站式完成订阅导入、节点测速、系统代理与 TUN 虚拟网卡管理，无需再单独安装第三方 FlClash / Clash 客户端。

---

## 2. 核心功能全景

### 2.1 内置 Mihomo 代理中心（核心升级）

- **一站式独立运行**：随安装包内置官方 `mihomo.exe`（v1.19.34）、`wintun.dll` 与离线 `country.mmdb`，首启无需外网或外部代理即可校验并启动内核。
- **信息岛 Clash 快捷卡片（`560 × 360` 展开面板）**：
  - 顶部一键开关 **系统代理** 与 **TUN 虚拟网卡**。
  - 快速切换运行模式：**规则（Rule）/ 全局（Global）/ 直连（Direct）**。
  - **4 × 3 节点网格（每页 12 个节点）**：显示选中态、实时延迟颜色徽章（`<150ms` 绿 / `150–400ms` 橙 / `>400ms` 红 / `超时`），测速期间每个节点实时呈现**旋转加载动画**。
  - 实时上/下行网速、累计流量、活跃连接数与代理组切换。
- **原生内嵌管理页（「HDAO 设置 → 代理」）**：
  - **订阅管理**：支持 HTTP/HTTPS 订阅链接（兼容明文与 Base64 编码 Clash YAML、自动解析 `Subscription-Userinfo` 流量与到期时间、`Content-Disposition` 名称）及本地 `.yaml`/`.yml` 导入，支持多订阅切换、在线更新与删除。
  - **代理与测速**：全代理组浏览、按延迟排序、单节点测速与全组并发测速。
  - **网络与 TUN**：自定义混合端口（默认 `7890`）、局域网共享、TUN 协议栈（`system` / `gvisor` / `mixed`）、自定义测速地址、开机自动启动内置内核开关。
  - **连接与日志**：查看活跃连接数与累计流量、一键断开全部连接、实时滚动查看 Mihomo 运行日志（最近 300 条）。

### 2.2 信息岛日常功能（完整保留）

- **外观与交互**：5 款皮肤（经典黑、奶油、毛玻璃浅/深、悬浮云）、刘海/胶囊双形态、四边停靠、多屏适配、全屏自动休眠、OLED 像素偏移、截图/录屏隐藏。
- **消息与效率**：微信/QQ/企微/飞书/钉钉未读提醒、邮箱 IMAP 验证码自动识别与复制、日程同步与提醒、待办事项、桌面架文件暂存、专注计时与健康提醒。
- **媒体与硬件**：音乐播放控制与桌面歌词（SMTC + 主流播放器兼容）、系统性能监控（CPU/GPU/内存/网速）、蓝牙与 2.4G 外设电量、天气、AI 额度监控、米家设备控制、插件集市（JS/WASM 扩展）。

---

## 3. 系统架构与目录结构

### 3.1 代理模块架构图

```mermaid
flowchart LR
    UI["信息岛 Clash 卡片\n(src/clash_ui.rs)"] --> State["clash_ui::State"]
    Settings["HDAO 设置 → 代理\n(src/clash_manager_ui.rs)"] --> State
    State --> Profiles["订阅管理\n(src/clash_profiles.rs)"]
    State --> Core["Mihomo 托管进程\n(src/clash_core.rs)"]
    State --> Client["回环 REST API 后台服务\n(src/clash.rs)"]
    State --> SysProxy["WinINet 系统代理\n(src/clash_system_proxy.rs)"]
    Core -->|"Job Object / UAC"| Mihomo["core/mihomo.exe\n+ wintun.dll + country.mmdb"]
    Client -->|"127.0.0.1:<随机端口> + Bearer Secret"| Mihomo
    Tray["系统托盘退出回调\n(src/tray.rs / src/app.rs)"] --> SysProxy
    Tray --> Core
```

### 3.2 关键目录与源码文件

| 路径 | 职责说明 |
|---|---|
| `Cargo.toml` / `app.rc` | Rust 工程配置、二进制目标 `hdao`（v0.7.1）及 Windows 版本资源 |
| `src/main.rs` | 程序入口、主窗口宿主、后台模块对齐、退出与重启生命周期 |
| `src/app.rs` | 信息岛主状态机、展开尺寸（`expanded_width`/`expanded_height`）、页面路由与托盘退出回调 |
| `src/extras.rs` | 「HDAO 设置」独立窗口、左侧栏分组与通用设置卡片组件 |
| `src/model.rs` | 全局设置持久化、`%APPDATA%\HDAO` 路径管理与旧版 `%APPDATA%\Daozai` 自动迁移 |
| `src/tray.rs` | Windows 系统托盘图标、菜单、单实例互斥锁（`Local\HDAO.SingleInstance`）与开机自启 |
| `src/clash_profiles.rs` | 订阅链接拉取、Base64/YAML 校验、流量头解析与多订阅 CRUD |
| `src/clash_core.rs` | `mihomo.exe` 托管生命周期、运行时 `runtime.yaml` 合并、TUN fake-ip DNS 补全、Job Object 绑定与提权启停 |
| `src/clash.rs` | 本机回环 Mihomo REST API 客户端（快照、切模式、切节点、单节点/全组测速、断开连接） |
| `src/clash_system_proxy.rs` | Windows WinINet 系统代理读写、局域网绕过列表、退出自动还原与地址清空 |
| `src/clash_ui.rs` | 信息岛 Clash 4×3 节点网格卡片与测速旋转动画 |
| `src/clash_manager_ui.rs` | 嵌入「HDAO 设置 → 代理」的四页签管理界面 |
| `scripts/fetch-clash-core.ps1` | 下载并校验 `core/mihomo.exe`、`core/wintun.dll`、`core/country.mmdb` |
| `scripts/package.ps1` | Release 打包脚本（输出安装包与便携 ZIP） |
| `installer/setup.nsi` | NSIS 安装与卸载脚本（内置 `hdao.exe` 与 `core/` 资源） |
| `docs/superpowers/` | 本次集成的设计规格书与实施计划 |

---

## 4. 内置代理关键技术细节

1. **安全回环控制**：每次启动内核自动向系统申请空闲回环端口（`127.0.0.1:<port>`）并用 `ring::rand::SystemRandom` 生成 32 位随机十六进制 `secret`，仅限本机访问，不与外部客户端端口冲突。
2. **运行时配置合并与校验**：
   - 保留订阅中的 `proxies`、`proxy-groups`、`rules`、`rule-providers`、`proxy-providers`。
   - 由 HDAO 覆写顶层 `mixed-port`、`allow-lan`、`external-controller`、`secret`、`mode`、`tun`。
   - 当开启 TUN 且订阅未启用 `dns.enable: true` 时，自动注入可用的 `fake-ip` DNS 配置，避免 TUN 无法解析域名。
   - 切换/更新配置前先执行 `mihomo -t -d <home> -f runtime.candidate.yaml` 预校验，失败不覆盖正在运行的 `runtime.yaml`。
3. **无残留退出保障**：
   - 普通模式下 `mihomo.exe` 绑定到带 `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` 的 Windows Job Object，主进程崩溃由系统自动回收。
   - 提权 TUN 模式下持久化回环控制信息至 `elevated-controller.json`；停止内核、关 TUN 或右键托盘「退出」时，先通过 `PATCH /configs`（`{"tun":{"enable":false}}`）**免提权立刻卸载 `Meta` 虚拟网卡与路由**，随后自动终止提权 `mihomo.exe`，并同步关闭且清空 HDAO 开启的 Windows 系统代理。

---

### 4.1 代理交互与性能

- **内核生命周期**：开关 TUN、切换订阅及手动启停由 `src/clash_ui.rs` 的后台生命周期任务执行。界面只读取最近状态；同一时间只允许一个生命周期操作。退出时与后台任务串行收尾；禁用再启用卡片时，托盘会跟踪新的内核状态。未启动托管内核时，退出不会按默认端口关闭其他应用的代理。
- **失败处理**：`src/clash_core.rs` 先校验候选 YAML，再停止现有进程。校验失败不动运行中的配置；新进程启动失败时，尝试还原并重启原配置。显式切订阅只有在内核启动成功后才更新选中项。真实重启仍可能短暂断开网络，不是热重载。
- **测速与控制解耦**：`src/clash.rs` 把单节点和整组测速放到独立后台队列；未测完也可以切换节点或模式。最多一个测速任务，内核实例变化时丢弃旧实例的测速结果。
- **管理页与自动更新**：`src/clash_manager_ui.rs` 支持当前代理组内按名称搜索，长列表只绘制可见行；信息岛保留原有快捷卡片，并在组名旁显示当前节点。支持远程订阅定时自动更新（`auto_update_interval_hours`，默认 24 小时，可选关闭 / 6h / 12h / 24h / 3 天，带 15 分钟失败冷却），信息岛与管理页的「刷新」按钮会同时在后台拉取当前远程订阅并重载内核，不阻塞界面与测速。
- **验证入口**：`cargo test --locked --lib --features sdk-js,sdk-material clash -- --test-threads=1`。回归用例 `can_switch_nodes_while_group_delay_request_is_pending` 使用本机模拟控制器验证测速不阻塞切节点；`profile_auto_update_due_respects_interval_and_remote_url` 验证自动更新间隔与本地/远程订阅区分。本轮定向测试通过 31 项，跳过 1 项（读取当前系统代理及外部 Clash 配置）。
- **Windows 手动验收**：在独立测试配置中，分别切订阅、开启/关闭 TUN，观察窗口能否继续响应；在慢速整组测速期间切换节点；用无效订阅确认原内核继续工作。测 TUN 前请完全退出 FlClash 或其他 Mihomo 客户端。本轮未改变旧版提权 Mihomo 的按名称清理逻辑，不能用两款客户端并跑做 TUN 验收。实际转发、DNS 和路由性能尚未与 FlClash 实测对比。

## 5. 数据目录与迁移机制

- **配置根目录**：`%APPDATA%\HDAO`（可通过环境变量 `HDAO_DATA_DIR` 覆盖，向下兼容 `DAOZAI_DATA_DIR`）。
- **自动迁移**：首次启动时若 `%APPDATA%\HDAO` 不存在且 `%APPDATA%\Daozai` 存在，自动递归复制原有设置、待办、日程等数据，不覆盖已存在的 HDAO 配置。
- **代理子目录**（`%APPDATA%\HDAO\clash\`）：
  - `profiles.json`：订阅列表元数据（名称、链接、更新时间、流量/到期、当前激活 ID）
  - `profiles/<id>.yaml`：各订阅原始 YAML 配置
  - `settings.json`：端口、模式、TUN、测速地址等代理配置
  - `runtime.yaml`：合并生成的当前生效运行配置
  - `country.mmdb` / `wintun.dll`：从安装目录 `core/` 自动预置的离线资源

---

## 6. 本地开发、测试与打包指南

### 6.1 环境要求

- Windows 10 / 11 x64
- Visual Studio 2022（含 C++ 桌面开发工具链 `MSVC`）
- Rust `stable-x86_64-pc-windows-msvc`（通过 `rustup` 安装）

### 6.2 拉取内置内核资源

`core/` 目录在 `.gitignore` 中被忽略，首次构建或打包前需执行一次：

```powershell
powershell -ExecutionPolicy Bypass -File scripts/fetch-clash-core.ps1
```

执行后会在 `core/` 生成并校验 `mihomo.exe`、`wintun.dll`、`country.mmdb`。

### 6.3 运行测试

```powershell
# 运行全部代理相关单元测试
cargo test --lib clash -- --nocapture

# 运行数据迁移与托盘测试
cargo test --lib migrate_from_daozai -- --nocapture
cargo test --lib tray::tests -- --nocapture

# 运行完整测试套件（注意需要单线程以隔离环境变量）
cargo test --lib --features sdk-js,sdk-material -- --test-threads=1
```

### 6.4 编译 Release 与生成安装包

```powershell
# 编译 Release 主程序（输出至 target/x86_64-pc-windows-msvc/release/hdao.exe）
cargo build --release --features sdk-js,sdk-material --bin hdao --target x86_64-pc-windows-msvc

# 使用 NSIS 打包安装程序（输出至 dist/HDAO-Setup-v0.7.1-x64.exe）
$compiler = .\scripts\get-nsis.ps1 -Directory "$env:TEMP\hdao-nsis"
.\scripts\package.ps1 -SkipBuild -Executable "target\x86_64-pc-windows-msvc\release\hdao.exe" -NsisCompiler $compiler
```

---

## 7. 运维与常见问题排查

1. **与 FlClash / Clash Verge 同时运行冲突**：
   - 默认混合端口同为 `7890` 且不能同时开启两个 TUN 虚拟网卡。日常建议只运行 HDAO；若需临时共存，请在「HDAO 设置 → 代理 → 网络与 TUN」修改混合端口（如 `7892`），且仅让其中一个开启系统代理或 TUN。
2. **极端异常导致路由/网卡残留时的一键恢复**（以管理员身份运行 PowerShell）：
   ```powershell
   taskkill /F /IM mihomo.exe
   ipconfig /flushdns
   ```
3. **免 UAC 频繁弹窗使用 TUN**：
   - 若日常长期开启 TUN 虚拟网卡，可直接右键 `hdao.exe` → 属性 → 兼容性 → 勾选「以管理员身份运行此程序」，之后开关 TUN、切换订阅、停止内核均无需再弹 UAC。
