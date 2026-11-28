# wisland 风格适配

本整合版继续使用岛仔的 Rust / egui 渲染、页面、原生窗口及插件系统。设置 → 外观中的「wisland 动效」可单独开启或关闭；本次提供的毛玻璃胶囊启动入口默认开启。

适配依据是 [MomoCyann/wisland](https://github.com/MomoCyann/wisland) 的提交 `87b00a033d2df667b113fcd8addecacd6bf67e74`（基于 AsamiAkito/wisland，MIT）。来源主要为 `wisland/ui/island.py`、`wisland/ui/shape.py`、`wisland/ui/anim.py`；许可全文保存在 `LICENSE-WISLAND`，Copyright (c) 2026 wisland contributors。

已移植或调整的行为：

- 展开弹簧使用刚度 420、阻尼比 0.62；收起使用 460、0.64，保持岛仔的最小尺寸保护。
- 普通悬停展开等待 220 ms，离开等待 450 ms。极简细线模式仍保留原有防误触延迟。
- 拖动跟随使用 900、0.78，落位使用 300、0.38；保留原有居中磁吸、四边切换和跨屏行为。
- 速度形变参考上游 2600 px/s 的饱和尺度，映射到岛仔已有的沿边拉伸；落位和居中时增加有界的挤压回弹。
- 毛玻璃胶囊加入上亮、中央收淡、底边微亮的细边高光。高光限于边缘，原有按桌面亮度计算的文字对比度与系统模糊继续生效。

这不是把 Python / PySide6 UI 引擎嵌入 Rust。上游的二维自由拖动、液桥拉断、残留水滴和任意轮廓并集没有在此版本实现；岛仔的原生模糊和鼠标区域仍跟随原有圆角几何，以保持控件、捕获、插件材质与多屏一致。

关闭「wisland 动效」即恢复原来的动效参数与玻璃边缘。无需安装 Python、PySide6、sherpa-onnx 或 fugashi。
