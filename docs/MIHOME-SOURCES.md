# 米家模块来源与本地使用

本整合版在 Rust 岛仔中新增 `src/mihome.rs`、`src/mihome/` 与对应界面。无需 Python、sherpa-onnx 或 fugashi。

## 来源和许可

- [Do1e/mijia-api](https://github.com/Do1e/mijia-api)，GPL-3.0，参考版本 `2cc61f2e4ae21d9e3736e450c968bbe53c87ebd1`。扫码登录、服务令牌刷新、家庭与设备列表、MIoT 属性查询和设置的协议改编自 `mijiaAPI/apis.py` 与 `mijiaAPI/devices.py`。GPL 全文见根目录 `LICENSE-MIHOME`。
- [huanyuejue/MiHome-Windows](https://github.com/huanyuejue/MiHome-Windows)，GPL-3.0，参考版本 `6540ba4b0afb2384e7a0a2fb430729f688492fde`。家庭/房间归属、共享设备和状态展示行为参考 `app/core/service.py`。
- [Squachen/micloud](https://github.com/Squachen/micloud/blob/master/micloud/miutils.py)，MIT，Copyright (C) 2020 Sammy Svensson。mijia-api 的 `miutils.py` 明确保留此来源；本模块的 nonce、SHA-1 签名与 RC4-drop1024 线缆格式由该帮助代码改写为 Rust。

新增米家适配代码按 GPL-3.0 发布；整合发行版按 GPL-3.0 提供对应源码。原岛仔及其他 MIT 组件的版权与许可仍保留，不能把 GPL 适配代码仅标为 MIT。

### micloud 的 MIT 许可

Copyright (c) 2020 Sammy Svensson

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.

## 当前功能与边界

1. 在米家页点「扫码登录」，用米家 APP 扫码并确认。二维码约两分钟有效，可取消或重新获取。
2. 登录会话保存在 Windows 凭据管理器的 `Daozai.MiHome/default`，重启自动复用；退出登录会删除此项。不会把口令写进源码、配置文本或日志，也不会自动导入其他程序的明文 `auth.json`。
3. 目前使用上游同样的中国区服务（`api.mijia.tech`），获取家庭、房间、个人共享设备、在线状态，并每分钟刷新。
4. 电量从 MIoT `battery-level` 属性读取。没有公开规格、没有提供电量、离线或查询失败的设备显示未知，不补造百分比。
5. 开关只针对公开规格里可读、可写、无歧义的布尔 `on` 属性。指示灯、童锁等辅助开关不会误当成设备总开关；多路设备在无法唯一确定时不显示总开关。
6. 控制结果以设备回读为准；网关接收、超时或未知响应不会伪装成开关成功。UI 请求均在后台完成，取消登录会使旧二维码结果失效。

实际登录、不同家庭和设备型号仍需使用者在手机确认后验证。离线测试只覆盖协议、解析、边界和取消行为，不代表真实设备联调完成。
