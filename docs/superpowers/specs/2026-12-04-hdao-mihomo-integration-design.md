# HDAO 内置 Mihomo 代理集成与更名设计文档

## 1. 背景与目标

将现有的 Windows 桌面信息岛 `daozai` 改造并更名为 **HDAO**，移除旧版“仅连接外部 Clash/FlClash 控制器”的弱依赖实现，内置 **Mihomo（Clash.Meta）** 核心，使 HDAO 能够**彻底取代单独安装的 FlClash**，在一款软件内一站式完成：

- 订阅链接 / 本地 YAML 配置导入、切换、更新与流量/到期信息查看
- 代理模式切换（规则 / 全局 / 直连）与代理组节点选择
- 单节点与全组一键并发延迟测速
- Windows 系统代理一键开关与状态同步
- Windows TUN 虚拟网卡一键开关（随包内置 `wintun.dll`）
- 实时速率、累计流量、活跃连接数与核心运行日志查看
- 保留岛仔原有的信息岛功能（天气、系统性能、蓝牙电量、音乐歌词、邮件验证码、日程、待办、AI 额度等）
- 完成软件全链路更名为 **HDAO**，更新本地安装并上传代码

## 2. 非目标与反目标

**非目标（本次不做）**
- 不引入 Flutter/Dart 或 Go 工具链来复用 FlClash 的 Flutter UI 或自定义 Go IPC 协议
- 不实现 FlClash 的冷门/长尾功能（如 WebDAV 云备份、内置 JS 覆写脚本编辑器、可视化分流规则编辑器、分应用代理 UI）
- 不支持非 Windows 平台的运行时代理托管（保持项目原有 Windows-first 定位）

**反目标（避免出现的问题）**
- 启动 HDAO 时不允许强制弹出 UAC 提权框（仅在用户开启 TUN 且当前非管理员权限时才按需提权）
- 退出 HDAO 时不能留下孤儿 `mihomo.exe` 进程，也不能把 Windows 系统代理残留在无效端口上
- 不能因为代理模块的网络请求或测速卡住信息岛主渲染线程

## 3. 技术方案选型（Approaches）

我们对比了三种方案：

1. **方案 A（已选定）：内置标准 Mihomo 官方内核 + 原生 egui 双层界面**
   - 随 HDAO 内置官方 `mihomo-windows-amd64` 二进制与 `wintun.dll`，由 HDAO 托管子进程并通过本机回环 REST API + 轮询/流控制。
   - 信息岛 Clash 页承载高频快捷控制，另开 `egui` 独立 Viewport 窗口承载订阅、测速、TUN、连接与日志管理。
   - **取舍**：纯 Rust 工具链即可编译，体积小、启动快、与信息岛视觉统一；牺牲 FlClash 的冷门高阶编辑功能。
2. **方案 B（未选）：编译 FlClash Go 内核 (`FlClashCore`) + Rust Helper 服务 + egui**
   - 与 FlClash 行为 100% 一致，但需维护 Rust + Go + MinGW 三套工具链及 Flutter 专用 IPC 协议，维护成本过高。
3. **方案 C（未选）：内置 Mihomo + WebView2 前端管理窗**
   - 管理页排版更自由，但引入 WebView2 依赖与独立前端构建链路，与原生 `egui` 风格割裂。

**选定方案 A**，因为它在“单软件彻底取代 FlClash”和“纯 Rust 可维护/可构建性”之间达到最佳平衡。

## 4. 架构与模块设计

### 4.1 整体结构

移除旧版外部控制器配置导入（不再读取 `%APPDATA%\com.follow\clash\config.yaml` 或要求用户手动填 External Controller），将 `src/clash*` 重构为内置托管内核架构：

| 模块 | 职责 |
|---|---|
| `src/clash_core.rs` | 托管 `mihomo.exe` 生命周期（定位/解压/启动/重启/优雅退出/进程 Job Object 绑定）、生成运行时合并配置 `runtime.yaml`、管理本地回环控制器地址与随机 Secret、TUN 提权切换 |
| `src/clash_profiles.rs` | 订阅管理：通过 URL 拉取订阅（支持 `User-Agent: clash.meta`、解析 `Subscription-Userinfo` 流量与到期时间、解析 `Content-Disposition` 名称）、本地 YAML 导入、多订阅持久化与切换、定时/手动更新 |
| `src/clash.rs` | 本机回环 Mihomo REST API 客户端（`/version`、`/configs`、`/proxies`、`/proxies/{name}/delay`、`/group/{name}/delay`、`/connections`、`/traffic`、`/logs`）、后台异步轮询与命令队列（含测速任务） |
| `src/clash_system_proxy.rs` | 升级现有 WinINet 系统代理控制：改为读取 HDAO 托管内核的 `mixed-port`，支持开启/关闭、绕过局域网列表、退出 HDAO 时自动清理自己开启的系统代理 |
| `src/clash_ui.rs` | 信息岛 Clash 卡片（`419 × 304`）：模式切换、系统代理开关、TUN 开关、实时速率、当前代理组节点切换 + 延迟显示 + 一键测速 + 「管理」入口按钮 |
| `src/clash_manager_ui.rs` | 独立管理窗口（基于 `ctx.show_viewport_immediate`，类似 `settings_window.rs`）：四个页签——**订阅**、**代理与测速**、**网络与 TUN**、**连接与日志** |

### 4.2 内核与资源部署

- **目录布局**（位于 `%APPDATA%\HDAO\clash\`，开发/测试可通过 `HDAO_DATA_DIR` 覆盖）：
  - `bin/mihomo.exe`：随安装包/发行包内置在程序目录 `core/mihomo.exe`（优先直接从安装目录运行，避免重复拷贝；若缺失则从 `HDAO_DATA_DIR/clash/bin/` 查找并给出明确提示）
  - `bin/wintun.dll`：与 `mihomo.exe` 同目录，供 Mihomo TUN 模式使用
  - `profiles/<id>.yaml`：原始订阅/本地导入的配置文件
  - `profiles.json`：订阅元数据（名称、URL、更新时间、流量/到期信息、当前激活 ID）
  - `settings.json`：代理基础设置（`mixed_port` 默认 `7890`、`allow_lan` 默认 `false`、`tun_enabled` 默认 `false`、`tun_stack` 默认 `system`、`system_proxy_enabled`、`auto_start_core` 默认 `true`、`delay_test_url` 默认 `https://www.gstatic.com/generate_204`）
  - `runtime.yaml`：由 HDAO 合并“当前激活订阅 + HDAO 托管覆写项（`mixed-port`、`external-controller: 127.0.0.1:<port>`、`secret`、`tun`、`dns` 保底配置）”生成的实际运行配置
- **控制器安全**：每次启动内核生成随机高端口（如自动探测空闲回环端口）和随机 32 字符 `secret`，仅监听 `127.0.0.1`，不对外暴露。
- **进程防残留**：在 Windows 上将 `mihomo.exe` 绑定到带 `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` 的 Job Object，主进程异常崩溃时系统自动清理内核；正常退出时先关闭自己开启的系统代理，再终止 `mihomo.exe`。

### 4.3 订阅导入与配置合并

- **支持格式**：标准 Clash / Clash.Meta YAML 订阅链接（HTTP/HTTPS）与本地 `.yaml` / `.yml` 文件导入；若订阅返回 Base64 编码的 YAML 或单行节点分享链接（`ss://`、`vmess://`、`vless://`、`trojan://`、`hysteria2://`、`tuic://`），至少确保标准 Clash YAML 与 Base64 包装的 Clash YAML 完整解析，并在非支持格式时给出清晰中文报错。
- **合并策略**：保留订阅里的 `proxies`、`proxy-groups`、`rules`、`rule-providers`、`proxy-providers` 等主体字段，由 HDAO 覆写顶层控制字段（`mixed-port`、`allow-lan`、`external-controller`、`secret`、`mode`、`tun`；开启 TUN 且订阅缺少 `dns.enable: true` 时自动补全可用 `fake-ip` DNS 配置，保证 TUN 真正能上网）。
- **校验机制**：切换或更新订阅前先用 `mihomo -t -d <home> -f <candidate.yaml>` 校验，校验失败不覆盖正在运行的 `runtime.yaml` 并把内核错误展示给用户。

### 4.4 延迟测速

- **单节点测速**：点击节点行右侧延迟徽章，调用 `GET /proxies/{name}/delay?timeout=5000&url=...`，独立后台线程执行，不阻塞 UI。
- **全组一键测速**：调用 `GET /group/{group}/delay?timeout=5000&url=...`（Mihomo 内置并发测速），返回所有节点延迟并刷新列表。
- **展示规则**：`< 150ms` 绿色、`150–400ms` 橙色、`> 400ms` 红色、超时显示 `超时`。

### 4.5 TUN 虚拟网卡与权限策略

- **核心约束**：Windows 下创建 Wintun 虚拟网卡需要管理员权限。
- **交互设计**：
  - 当 HDAO 已以管理员身份运行时：直接修改 `runtime.yaml` 中 `tun.enable: true` 并通过 Mihomo `PATCH /configs` 或热重载生效，无需弹窗。
  - 当 HDAO 以普通用户身份运行且用户点击开启 TUN 时：提示“开启虚拟网卡需要管理员权限”，确认后通过 Windows `ShellExecuteW(..., "runas", ...)` 以提权模式拉起独立托管的 `mihomo.exe`（或提权重启 HDAO，由构建者二选一并保证退出时能正常关闭内核）。
  - 关闭 TUN 时切回 `tun.enable: false` 并释放虚拟网卡。
  - 若 `wintun.dll` 缺失或驱动初始化失败，界面给出明确原因，不静默失败。

### 4.6 双层 UI 设计

1. **信息岛 Clash 卡片（`src/clash_ui.rs`，保持卡片宽度 419px，高度可微调适配）**
   - 顶部状态行：内核运行状态圆点（运行中/未启动/错误）+ 实时网速 `↑ / ↓` + 右上角「管理」按钮（打开独立管理窗）
   - 快捷开关行：
     - 系统代理开关（`已开启` / `已关闭` + 端口提示）
     - TUN 虚拟网卡开关（`已开启` / `已关闭`）
   - 运行模式行：`规则` / `全局` / `直连` 三选一
   - 代理组快捷切换区：左右切换代理组 + 「测速」按钮 + 节点列表（显示当前选中点、节点名、延迟 ms）+ 翻页
   - 底部状态提示行：当前激活订阅名或操作反馈（未导入订阅时显示引导按钮「导入订阅」，点击直接打开管理窗的订阅页）
2. **独立管理窗口（`src/clash_manager_ui.rs`，默认约 `760 × 540`，可调整大小）**
   - **订阅页**：输入订阅链接 + 可选名称 + 「导入」按钮；「从本地文件导入」按钮；订阅卡片列表（名称、更新时间、已用/总流量进度、到期时间、「使用中」标识、「更新」/「删除」按钮）
   - **代理与测速页**：顶部模式选择 + 代理组列表 + 右侧/下方节点网格或列表 + 一键测速 + 按延迟排序选项
   - **网络与 TUN 页**：系统代理开关、混合端口设置（默认 7890）、局域网共享开关、TUN 开关、TUN 协议栈（`system` / `gvisor` / `mixed`）、开机/启动时自动启动内核开关、内核版本与重启内核按钮
   - **连接与日志页**：活跃连接数、累计上传/下载流量、一键断开全部连接、内核最近日志滚动视图

### 4.7 软件更名为 HDAO 与本地交付

- **品牌与标识更新**：
  - `Cargo.toml`：包名与主二进制名改为 `hdao`（`src/main.rs`），描述更新为 HDAO 桌面信息岛
  - 窗口标题、托盘提示、关于对话框、托盘菜单（`关于 HDAO`）、单实例互斥锁 `Local\HDAO.SingleInstance`、窗口类名 `HdaoTray`、开机自启注册表项 `HDAO`
  - 配置数据目录迁移为 `%APPDATA%\HDAO`（环境变量 `HDAO_DATA_DIR`）；首次启动时若 `%APPDATA%\HDAO` 不存在但 `%APPDATA%\Daozai` 存在，自动迁移/复制原有设置、待办、日程等数据，避免用户已有岛仔配置丢失
  - 更新安装/卸载/打包脚本（`installer/setup.nsi`、`scripts/package.ps1`、`安装*.cmd` 等），确保打包时自动包含 `core/mihomo.exe` 和 `core/wintun.dll`
- **本地环境与安装更新**：
  - 本机自动安装 Rust 工具链（`rustup` + `stable-x86_64-pc-windows-msvc`）及所需构建依赖，下载官方最新稳定版 `mihomo-windows-amd64.exe` 与 `wintun.dll` 校验后放入打包资源
  - 编译 Release 版本，停止旧的 `F:\daozai\daozai.exe`，部署新的 `HDAO` 到本地并启动验证
- **代码上传**：
  - 在 `f:\HDAO` 工作区克隆仓库并提交完整改动；推送前确认目标远程仓库（默认推送到 `Ayanami97/daozai` 或用户指定的新 `HDAO` 仓库）

## 5. 交由实现者决定的细节

以下实现细节无需再次打扰用户，由实现者在规划与编码阶段合理决定：
- `mihomo.exe` 与 `wintun.dll` 的具体获取与缓存脚本（确保校验 SHA256 且不把大二进制直接硬塞进 git 历史，或在打包脚本中自动拉取）
- TUN 提权的具体实现方式（提权单独启动 `mihomo.exe` vs 提权重启 HDAO）以及 Windows 托盘右键快捷菜单是否顺带加“系统代理 / TUN”开关
- YAML 合并库选择（如引入轻量的 `serde_yaml` / `serde_yml`）与订阅 Base64 解码细节
- `ui_tests.rs` 及旧 `clash` 单元测试的迁移与新增测试用例覆盖范围

## 6. 验收标准

1. 启动 HDAO 后，原有信息岛功能（天气、系统性能、蓝牙、歌词、邮件、日程、待办、AI 额度）正常工作，且已有 `%APPDATA%\Daozai` 配置无缝保留。
2. 电脑上**不启动**任何外部 Clash/FlClash 客户端时，在 HDAO 内导入订阅链接，即可启动内置 Mihomo 内核并正常代理上网。
3. 在 HDAO 信息岛及管理窗内均可完成：切换模式（规则/全局/直连）、切换节点、单节点与全组测速、开关系统代理、开关 TUN 虚拟网卡。
4. 软件名称、托盘、窗口标题、二进制名均已更新为 **HDAO**，退出 HDAO 后无残留 `mihomo.exe` 进程且系统代理正确恢复。
5. `cargo test` 通过，本地已替换为新版 HDAO 并运行正常，代码已提交并推送。
