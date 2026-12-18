# SofaLink 架构与测试回顾 · 2026-12-14

## 结论

保留 Rust 会话核心、GStreamer 媒体管线和 Android 原生播放路径。优先重做两个地方，分别是电视端的构建与控制层，以及 Windows 上分散的会话资源管理。重构的验收标准是电视能自行开始和结束，错误时主机能恢复，开发者可以在本机重复证明这两件事。

[无电视回归](android-tv-emulator.md)已覆盖临时配对、进程重启、电视首页和音视频中断恢复。[Android 工程](../experiments/stream/client/README.md)已完成 Gradle 迁移与 Kotlin 控制层重构。Windows 的入口已共享会话锁、媒体进程管理与遥测解析。[Rust 媒体调研](rust-media-host-investigation.md)记录了替换 Python 的探针、独立进程与双后端模拟器回归。

## 目前实际有三条执行路径

| 入口 | 谁控制会话 | 真实执行 | 最容易漏测的部分 |
| --- | --- | --- | --- |
| 电视首页 → `apps/host` | Rust Runtime，电视轮询 Snapshot 和 RemoteAction | Steam、Windows 输入与声音、Python 或 Rust 媒体进程、Android 播放器 | 旧命令、后台切换、断线后停止确认 |
| TUI → `crates/emulator` | 同一 Runtime，ADB 直接拉起 MainActivity | 可选测试源、桌面、实体机或 AVD | 绕过首页、配对、电视主动确认 |
| 浮窗 → `apps/desktop` | GameSpaceCore 与 FocusCore | Rust 监管媒体主机，PowerShell 移动窗口、控制电视和管理虚拟屏 | 并发占用、失去焦点、启动中取消、上次崩溃的残留 |

状态模拟器通过相同的 Backend 接口推进虚拟时钟。适合覆盖故障和超时，无法发现 TCP 读写时序、实际 APK 安装、输入焦点或设备时间戳问题。前两条路径均在 Android TV AVD 中验证。第三条通过隔离的设备与窗口适配器验证脚本和子进程协议，真实窗口、驱动和 HDMI 另验。

## 这轮回归实际发现了什么

**Windows Direct 实验**已将 [D3D11、NVENC、WASAPI 和自研 RTP](direct-media.md)接入相同的控制协议和模拟器回归。静态画面下工作集较小，编码等待更长。Direct 为默认，保留两种兼容后端，用真实游戏和电视复验。

**新增独立 Rust 媒体主机后**，Python 与 Rust 各通过一次完整模拟器对照验收，各有四个真实播放会话，均通过两种中断恢复、退出及启动取消。[对照记录](rust-media-host-investigation.md)列出停顿观察、测试源范围与切换默认值前需要的实机证据。

**Windows 媒体进程整合后**，本机 `./scripts/test.ps1 -Suite All` 通过。78 项 Rust 测试、7 个状态场景、12 项 JVM 测试、4 项 Python 协议测试、2 项无设备跨进程检查和 AVD 首页验收通过。启动、停止、抢占和过期反馈用真实子进程验证，游戏空间的显示器、游戏、ADB 与媒体源用临时目录中的替代实现。原生音频环检查通过。720p30 恢复测试记录 99 个健康样本，第一次播放和客户端重启后各出现一次短暂 `video_stalled`，随后自行恢复。两次中断均恢复，正常停止和启动取消均回到 Idle，检查确认进程退出且锁已释放。桌面监管程序最后收紧了启动期间的断管判断，重新构建并单独复跑两项无设备跨进程检查通过。

上述整合阶段使用 Python + GStreamer 主机。[独立 Rust 媒体主机](../apps/media-host/README.md)随后接入同一套 AVD 验收。真实虚拟屏驱动、游戏窗口和 Fire TV 仍待实机复验。

**Gradle 与 Kotlin 迁移后**，清理 app 和 protocol 的构建输出，在无有效 SDK 路径时独立运行 JVM 测试，再跑 `./scripts/test.ps1 -Suite All`。70 项 Rust 测试、7 个状态场景、12 项 JVM 测试、4 项 Python 测试、主机回环和原生音频环均通过。API 36 TV 模拟器完成配对、强制结束进程、冷启动自动连接、遥控播放、菜单停止与焦点恢复。独立的 720p30 测试报告 96 个健康样本，客户端和媒体主机各中断一次后均恢复，停止和启动中取消均回到 Idle，未残留测试进程。APK 与原版包名、调试签名和三个 ABI 一致。Android Lint 为 0 错误、5 条警告，涉及 SDK 版本、固定横屏和旧版备份规则。未执行托管 CI 和 Fire TV 真机性能验收。

迁移前在本机运行 `./scripts/test.ps1 -Suite All` 通过。70 项 Rust 测试、7 个状态场景、5 组 JVM 检查、4 项 Python 反馈测试、主机回环、AVD 原生音频与电视首页流程均通过。中断恢复验收取得 103 个健康样本，两次回到 Idle，已核对测试进程和模拟器退出。三段播放各有一次短暂 video_stalled，随后自行恢复并完成要求的持续播放区间。该结果只证明功能和恢复路径，不代表全程无卡顿。CI 配置已更新，本轮只在本机执行。

| 现象 | 定位和处理 | 仍需观察 |
| --- | --- | --- |
| 回环 TCP 偶发在读回复头前断开 | 接收线程沿用非阻塞监听模式。显式切回阻塞读，保留 1 秒绝对截止时间；测试建立连接后延迟发送请求 | 局域网断线、路由变化和长时间重连 |
| 中断恢复时，视频还在预热便又出现“恢复连接” | 先前的播放标志跨代次残留。现在 WaitingMedia 等待当前代次的连续进度；沿用原超时和帧率要求 | 重新协商失败和实际 HDMI 输出切换 |
| 无窗口 1080p60 验收超时 | 冷启动、虚拟解码帧率不足、AudioTrack 多次复位均有观测。固定独立 720p30 负载并优先走 AAudio；完整流程保留三段持续播放和真实进程中断 | 负载和音频路径同时变化，无法将改善单独归因于其中一项 |
| AAudio 在重置后接收计数持续增加，已播放帧数却停在 11264 | 该次日志中接收计数最后达到 614400，时间戳持续不可用。输出自启动或刷新后累计写入一秒 PCM 仍无时间戳时，重新打开音频，单播放器最多两次。写入数只触发恢复 | JVM 检查阈值和上限，AVD 跑实际播放。未在真机强制复现该驱动状态 |
| 电视端已配对但播放启动失败，提示缺少媒体方案 | 早期受控播放器只能从硬件协商结果取参数。现在 ADB 和受控播放器共享参数选择，模拟器使用明确的虚拟设备配置，真机仍强制协商 | 真实电视的硬件协商、低延迟授权和解码能力 |

## 按风险排序的发现

1. **媒体资源所有权已收敛。** [正式运行器](../crates/emulator/src/lib.rs)和[独立游戏空间](../experiments/game-space/run-focus.ps1)共用 [sofalink-media](../crates/media/src/lib.rs)。同一工作区的入口用独占文件句柄互斥。没有退出证据时保留归属记录，阻止新会话。媒体进程的启动、就绪、异常和退出使用同一份实现。GameSpaceCore 仍按停媒体、恢复窗口、回收显示设备的顺序执行，详见[桌面生命周期](desktop-focus-architecture.md)。
2. **电视控制线程状态已收敛。** 旧实现跨线程分别发布主机、快照和播放状态，实际发送时才读取会话编号。[ControlSession](../experiments/stream/client/protocol/src/main/kotlin/dev/livingroom/streamlab/ControlSession.kt) 将按钮与主机实例、会话和代次绑定，断线或命令集合变化时重新校验。[HostControl](../experiments/stream/client/app/src/main/kotlin/dev/livingroom/streamlab/HostControl.kt) 在主线程提交更新，后台只做网络和设备探测。Rust 主机保留最终校验。
3. **音画正常与游戏可玩需要独立证据。** [Core](../crates/core/src/session.rs) 以视频呈现、帧率和音频播放进度决定 Playing，输入与应用就绪另有状态。后续应明确显示输入不可用、游戏退出待确认和音频恢复失败。先用一个可控的小程序演练正常退出、拒绝退出与窗口替换，再测 Steam 游戏和实体手柄。
4. **测试可以隔离，产品链路仍有发布门槛。** 本次测试控制端口只在回环地址随机监听，凭据只存在于本次进程。真实局域网协议仍有[明文传输限制](../SECURITY.md)，正式发布前要独立审查身份、加密、设备撤销和凭据存储。生产签名、驱动安装和回滚也需要独立验收。

## 选型比较

| 方案 | 收益 | 代价与决定 |
| --- | --- | --- |
| 继续 Java + 手工 javac、D8、aapt2 | 原有算法测试快 | 自行管理 class、ABI、签名和打包，维护成本高。已移除手工打包流程 |
| Gradle + Kotlin 与 Java 混编 | 按模块替换，收敛状态所有权和生命周期，继续使用现有解码器 | **已采用**。构建要求 JDK 17 和 r27c，构建 APK 需 SDK，JVM 测试可独立运行 |
| Kotlin + Compose for TV 整端重写 | 能同时重设首页导航和焦点模型 | 设备生命周期、Surface、音频和输入同时变化会使回归难定位。等首页出现多主机、游戏库等交互再评估 Compose，播放器继续独立持有 Surface |
| Rust 主机与状态机 | 已有可重放的事件、命令、代次与清理契约 | 保留。把 `crates/emulator` 中的 ADB、配对控制、媒体子进程和系统恢复逐步拆开。测试和产品都消费同一套播放器配置 |
| Python + GStreamer / Rust + GStreamer | 两种主机共享原生视频插件，Rust 可接管能力探测、PCM 转发和反馈 | Direct 已切换为默认。仍需验证实机采集、独立部署与持续运行 |
| C / AAudio 与 AudioTrack | 实时回调、有界缓冲、真实设备时间戳，已有跨线程测试 | 保留。回调不引入 UI、协程或分配。将断流、静音填充、重开输出和时间戳缺失纳入持续回归 |
| PowerShell 与旧 C# 原型 | PowerShell 适合准备环境、执行本机诊断。旧原型保留早期验证依据 | PowerShell 逐步退出常驻业务状态判断。停止在 legacy-control 扩展新能力 |

Android 官方支持 [Java 与 Kotlin 混编](https://developer.android.com/kotlin/first)，[AGP 9 内置 Kotlin](https://developer.android.com/build/migrate-to-built-in-kotlin)。后续可以用 [UI Automator](https://developer.android.com/training/testing/other-components/ui-automator) 的元素条件等待替代当前外部脚本解析界面树。采用 [Compose for TV](https://developer.android.com/training/tv/playback/compose) 是独立的 UI 选择。没有证据表明仅切语言就能缩短串流延迟。

## 重构顺序与退出条件

1. **守住回归基线。** 每次变更跑 Fast，跨端变更跑 All。记录启动、异常、确认清理，保留失败现场。真实延迟、色彩和性能用单独记录。
2. **已迁移 Android 构建。** 包名、调试签名、入口、native 方法名、三个 ABI 和协议保持一致。目标 API 升至 35，最低 API 维持 30。JVM 测试继续生成 Python 使用的遥测样本。
3. **已迁移电视控制层。** Kotlin 接管首页、配对、命令排队、播放协调和会话菜单。Java 继续持有播放器与媒体资源。JVM 覆盖重复点击、断线、主机重启、旧回复与停止确认。AVD 验证配对后的冷启动和遥控操作。实际 Fire OS 休眠与恢复仍待验证。
4. **已统一 Windows 媒体生命周期。** 桌面管理界面保留 GameSpaceCore 和 FocusCore，电视与 TUI 保留 Session Runtime。下一阶段再考虑让浮窗通过主机协议提交命令，把虚拟屏纳入可选捕获目标。跨工作区互斥、真实屏幕拓扑变化、游戏窗口重建和输入归属仍需独立验收。
5. **完成游戏里程碑。** 按[路线图](roadmap.md)做固定游戏 20 分钟、原生手柄、游戏正常退出、五次连续会话和电脑状态恢复。AVD 通过无法替代这些结果。
