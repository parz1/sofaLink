# sofaLink 桌面浮窗

Windows 原生 Rust 浮窗，使用 core 的 FocusCore 与 GameSpaceCore。支持开始／结束串流、虚拟屏幕回收、设置里的彻底卸载，以及拿回工作窗口、返回游戏、把游戏移到电视屏幕。当前处于 Windows／Fire TV／Lost Judgment 实验阶段。

在仓库根目录、PowerShell 7 中构建和运行：

这是额外依赖本机环境的实验入口。除 [媒体工具链](../../docs/getting-started.md) 外，还需在 `local/game-space/vdd-control/` 准备脚本所期望的签名虚拟显示驱动、VDD Control 和 devcon；仓库没有提供这些二进制的自动下载或完整版本记录。单独构建桌面程序不会准备这些依赖，新电脑首次体验请先使用根 README 的模拟入口。依赖来源与发行前待办见 [第三方说明](../../THIRD_PARTY_NOTICES.md)。

```powershell
cargo build -p sofalink-desktop
./desktop.ps1
# 实机生命周期验证：创建屏幕、确认真实音画、持续 30 秒、结束和有序回收
./desktop.ps1 -VerifySpaceSeconds 30
# 2560×1440，60 fps，36 Mbps
./desktop.ps1 -Width 2560 -Height 1440 -BitrateKbps 36000
```

构建会生成 `sofalink-desktop.exe` 和 `sofalink-focus-media.exe`。后者与电视和 TUI 共享媒体进程监管逻辑。同一工作区同时只允许一个串流会话。开发时运行 `./scripts/test.ps1 -Suite Control` 可在隔离目录测试进程启动、播放反馈和退出，无需电视或驱动。

默认使用 [Direct](../../docs/direct-media.md)。可传 `-Device <IP> -Shell <pwsh路径>`。只有使用 Python 兼容后端时才传 `-Python <路径>`。打开界面只检查状态，点击开始才检查电视授权、申请 Windows UAC 并创建屏幕。结束依次停止媒体、确认游戏回到主屏、回收设备；设置里的卸载移除 Windows 驱动包，下次开始可重新安装。回收失败则显示恢复操作并禁止新会话。

Ctrl+Alt+F9 拿回电脑，Ctrl+Alt+F10 返回游戏。浮窗不激活自身，不自动抢回焦点。保留 `-FocusOnly -GameProcess LostJudgment -MonitorHandle <handle>` 供已有会话使用。显示句柄每次拓扑变化后重新探测。

关闭管理浮窗会等待同一套有序回收流程，不强制退出游戏。游戏退出、媒体进程结束或电视音画停滞会进入恢复；桌面进程被强杀后，媒体运行器停止，下次打开界面检查遗留归属记录再恢复。生命周期见 [架构说明](../../docs/desktop-focus-architecture.md)。

实机验证复用管理界面的同一套 core 和异步适配器，需要手动允许创建和回收屏幕的 Windows UAC。结果保存在 `local/game-space/verification-<PID>.json`，阶段证据为 `focus-desktop-<PID>.jsonl`；只有持续串流并确认资源释放后才报告成功。失败且资源未释放时保留恢复界面，不反复申请授权。测试不执行驱动包卸载，不强制退出游戏。

2026-10-29 已在真实 Fire TV 上通过完整创建、30 秒串流、结束和回收，修复了输出管道阻塞、混合 DPI 位置误判和大 UDP 反馈丢失，见 [实机验收记录](../../docs/virtual-display-validation-2026-10-29.md)。

同日通过 2560×1440 的 60 秒实测及 15 秒复测；主机和客户端视频 buffer 保持 1440p，Fire TV 的 HDMI 模式为 4K。分辨率、活动模式选择与性能边界见 [1440p 实测](../../docs/1440p-validation-2026-10-29.md)。
