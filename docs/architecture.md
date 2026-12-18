# 家庭娱乐控制架构

sofaLink 负责协调电脑和客厅设备。Rust 主线已在 Windows、Android TV 模拟器和真实 Fire TV 上验证音视频会话。默认使用 [Direct](direct-media.md)，也可选 [Rust + GStreamer](../apps/media-host/README.md) 或 Python + GStreamer。[电视端](../experiments/stream/client/README.md)采用 Kotlin 控制会话，Java/C 播放器执行硬件解码和音频输出，均通过设备后端接入 core。电视、TUI 和桌面游戏空间共用 [Rust 媒体进程管理](../crates/media/src/host.rs)。[三后端回归](android-tv-emulator.md)覆盖模拟器合成信号，真实 Fire TV 的验证记录来自 Python 主机。适配范围、能力协商与平台边界见 [设备适配设计](device-adaptation.md)。

工程哲学：底层实现一切向着性能，GUI 一切向着直观。底层通过硬件路径、有界缓冲和分段测量验证选择；界面提供清楚的连接、开始、结束与错误状态，技术细节保留在诊断入口。

设备探测、版本化音视频请求、纯协商规则、实际计划与共享快照已接入；当前接口和 Windows / Fire TV 回归见 [通用音视频协商](media-negotiation-2026-10-12.md)。

`crates/core` 是唯一的主线状态来源，既不依赖终端，也不执行设备 I/O。`crates/simulator` 实现模拟后端，`crates/emulator` 负责实际设备与进程 I/O；`apps/tui` 通过 Runtime、Command 和 Snapshot 控制会话。Fire TV 已验证电视有声、电脑静音、颜色稳定和异常恢复；物理音画同步偏差与电视显示延迟仍需进一步测量。

## 一次串流经过哪些模块

电视端和 Windows 端各有一个控制入口。运行中的音视频直接在媒体进程和播放器之间传输，控制入口消费会话状态和反馈。下图为 Direct 路径。

```mermaid
flowchart LR
    subgraph PC["Windows"]
        Host["apps/host · Rust 主机"]
        Core["crates/core · 会话状态机"]
        Runtime["设备适配与进程管理"]
        Direct["sofalink-direct"]
        Video["D3D11 → NV12 → NVENC"]
        Audio["WASAPI → PCM 或 Opus"]
        Host <--> Core
        Core <--> Runtime
        Runtime --> Direct
        Direct --> Video
        Direct --> Audio
    end
    subgraph TV["Android TV"]
        UI["Kotlin · LauncherActivity / HostControl"]
        FEC["NDK 批量接收 → FecReceiver"]
        FEC --> RTP["Java · RtpAssembler"]
        Queue["VideoQueue · 截止时间和关键帧恢复"]
        Codec["VideoDecoder · MediaCodec 回调"]
        Screen["Surface → SurfaceFlinger"]
        PCM["PcmStream → PcmPlayer"]
        Device["AAudio / AudioTrack"]
        Clock["AudioClock"]
        Schedule["PresentationClock"]
        RTP --> Queue --> Codec --> Schedule --> Screen
        Clock -->|异步解码的入队目标| Queue
        PCM --> Device
        Device -->|播放位置和时间戳| Clock
        Clock -->|音频目标| Schedule
    end
    UI <-->|TCP 47990| Host
    Video -->|TCP 在途上限 2 帧| Send["RTP 封包与发送线程"]
    Send -->|TCP 5004| RTP
    Video -->|SLF1 over UDP 5004| FEC
    Audio -->|TCP 5006| PCM
    TV -.->|UDP 5005 反馈与诊断| Direct
```

- **会话**。电视的 Kotlin 控制层提交命令并展示快照。Windows 的 Rust 主机、终端和原生桌面浮窗复用会话逻辑及媒体进程管理。媒体进程单独运行，异常和恢复由控制层处理。启动进程并不代表播放成功，必须看到音视频实际进度。
- **视频**。日常桌面路径采集屏幕，基准用 GPU 动态场景替代采集。Direct 的 [TCP 发送线程](sender-window.md)把编码后的访问单元封装成带两字节长度的 RTP 包。默认将 NVENC 到发送完成的在途量限制为 2 帧，容量满时在编码前跳过新画面。接收线程把完整帧交给有界队列。专用线程接收 MediaCodec 回调，输入缓冲与帧都就绪时才提交，输出可用时独立安排呈现。默认使用异步解码和在途限流，按音频目标或接收时间判断过期，保留参考帧依赖。[UDP 模式](delivery.md)先纠错、恢复完整帧再解析 RTP。基准保留轮询对照，通过 SurfaceFlinger 核对呈现。详见[异步解码与截止时间](decoder-deadlines.md)。
- **音频**。日常主机采集 WASAPI，基准生成每包 10 ms 的测试音。主机有独立的发送线程。支持 PCM 或[协商 Opus](delivery.md)，电视通过 JNI 解压 Opus 后复用 PCM 播放路径。电视上的单个音频工作线程通过 `PcmStream` 读取完整包，`PcmPlayer` 处理连续性、设备生命周期与时钟发布，`AudioOutput` 负责 AAudio JNI 或 AudioTrack。音频与视频分开排队，避免大视频帧阻塞同一条连接上的声音。
- **同步**。`TrackPolicy` 区分 AudioTrack 设备缓冲、开播预填和跳包映射。分段路径由 `TrackTimeline` 将设备帧位置映射到媒体时间。`AudioClock` 计算与视频 RTP 时间戳对应的音频目标。`PresentationClock` 选择请求时刻。原始音频目标、请求时刻、实际合成时刻分别记录，能区分音频真正变快和画面提前显示。模拟器可选[联合调度实验](coupled-playout.md)。[interactive 模式](interactive-playout.md)用音频余量和显示时隙控制短时调速。[coordinated 实验](coordinated-playout.md)还把电视请求时隙映射到主机单调时钟，Direct 小步调整动态场景的绘制时间，视频 PTS 和 RTP 同步移动。60 fps 的 SurfaceView 会请求匹配的刷新频率，应用连续半速且解码正常时有限次重试。
- **测试**。Gradle 的 `:protocol` 在 JVM 上验证分包、时钟与调度算法。`:app` 接入 Android 设备。PowerShell 管理构建、会话锁和一次性 AVD，Python 编排基准、对齐原始帧和判定结果。日常 Direct 串流无需 Python 和 GStreamer 处理音视频。

基准会直接启动 Direct 和播放器，绕过配对与控制流程。它的延迟结果不包含真实游戏输入、桌面采集、家庭网络、扬声器或面板。控制链路由 `./scripts/test.ps1 -Suite All` 独立覆盖。4K60 HEVC 和本轮提前选帧仅用于实验，见[80 ms 目标与对照记录](4k60-80ms.md)。

## 模块与边界

| 模块 | 责任 |
| --- | --- |
| `crates/core` / Rust | 命令、状态、证据判断、effect/event、超时、清理与可用操作；已实现 |
| `crates/simulator` / Rust | 确定性虚拟时钟、模拟资源、故障与自动验证；已实现 |
| `crates/emulator` / Rust | Android TV ADB、主机进程、反馈、取消与释放确认；已实现 |
| `crates/input` / Rust | 独立输入回传协议、按键状态与断线释放、Windows 扫描码/鼠标注入；已实现 |
| `apps/tui` / Rust + Ratatui | 呈现快照与提交命令；已实现 |
| Fire TV backend | 已在 `crates/emulator` 内接入真实电视控制、客户端能力预检与音视频反馈；后续拆分适配器 |
| Media engine / Rust + GStreamer | 可选子进程，负责采集、硬件编码、音视频传输与时钟同步 |
| Media engine / Rust Direct | 默认媒体进程，使用 D3D11、NVENC、WASAPI 和 Rust RTP 实现 |
| `apps/desktop` / Rust | Windows 原生浮窗，管理游戏空间、虚拟屏幕和窗口焦点 |
| Media provider | 连接 Jellyfin 等服务，提供目录、元数据、鉴权与播放资源；未实现 |

核心状态和命令支持 serde 序列化，快照包含 schema_version、revision、会话/代次标识、音画状态、资源状态、问题和 available_commands。TUI 直接使用快照中可用的会话操作。

## 会话流程

Idle → Checking → StartingHost → StartingClient → WaitingMedia → Playing → Stopping → Idle。

异常路径：Playing → Degraded → Recovering → WaitingMedia → Playing。启动失败或超时先进入 Stopping，清理确认后进入 Faulted；用户可以重试启动。清理失败进入 Faulted 并保留未知资源，主操作为重试清理，禁止重新开始。

应用已启动不等于播放成立。core 要求两份递增且有效的音画反馈，画面呈现和音频实际播放计数均推进，且视频帧率至少 45 fps（健康下限，不是 1080p60 性能验收）。反馈过期、画面停止或声音停止都会进入异常状态。恢复必须重新确认进度，旧会话/代次、重复序号和非法指标被忽略。

core 发出非阻塞 effects，backend 回传实际 evidence/events。取消、结束和恢复会更换 generation，backend 必须取消旧操作；两端资源释放都得到确认才显示 Idle。模拟器已验证此行为。未来真实设备需要补充持久化设置快照、进程崩溃恢复和用户设置冲突处理，当前没有实现这些系统能力。

## Jellyfin 与媒体库边界

媒体来源和会话执行分别设计。未来 provider 提供目录、搜索、鉴权、媒体描述和播放地址；session backend 使用这些资源控制客户端播放。视频文件播放优先考虑客户端直接播放兼容资源，不必先在电脑打开电影再捕获桌面。是否需要转码由客户端能力和资源格式决定。

当前 ActivityKind 预留 MediaPlayback，但 core 会返回 UnsupportedActivity；仅支持 DesktopStream 会话。没有实现 Jellyfin 客户端、服务端、转码、账号或媒体库。先接现有服务还是自建服务留待具体需求明确，核心不绑定某一个提供商。Jellyfin 的能力和现有 SDK 参考 [官方文档](https://jellyfin.org/docs/index.html) 和 [TypeScript SDK](https://typescript-sdk.jellyfin.org/)。

## 历史 Fire TV 验证与后续接入

首先验证 ADB 授权、Fire OS 版本、Moonlight 实际包名、启动入口、UI 层级与截图可用性，再选择控制路径。优先使用经验证的应用入口和状态查询；界面操作读取当前状态后再执行，并确认结果，避免仅依赖坐标和固定等待。

初次 ADB 授权与 Moonlight 配对需要设备端交互。Fire TV 深度休眠后的连接恢复、电视电源和 HDMI 切换需分别验证，不预设 ADB 能完成所有操作。

## Agent 工具接口

规划提供 get_devices、get_session_status、start_session、stop_session、get_diagnostics、capture_client_screen 等结构化工具。工具返回状态、耗时和错误码，Agent 与桌面按钮使用同一套执行逻辑。

正常流程由确定性程序执行；Agent 处理意外界面与故障解释。设备命令限定到适配器支持的操作；截图按需获取，日志与公开问题报告隐藏设备地址和凭证。模型提供商和密钥配置留到 Agent 接入阶段确定。

## 延迟诊断

当前音频优化与逐帧前后对照见 [2026-10-11 音频实测](audio-optimization-2026-10-11.md)，主机和客户端分层对照见 [Sunshine 与当前架构](sunshine-comparison.md)。

记录本程序的步骤耗时与设备状态；可获取时分别收集主机编码、网络、客户端解码和丢帧信息，并保留数据来源。控制流程耗时不能代替游戏输入到电视显示的端到端延迟。

先用同一输入比较电脑与电视响应，再控制分辨率、帧率、码率和网络条件做对照。现有 Sunshine 日志的编码器探测不能证明实际会话性能。

## 发布与依赖

首版通过进程和协议调用已安装的软件，暂不复制 Sunshine 或 Moonlight 源码，也不打包其二进制。公开发布前核对各依赖许可证、再分发条款和署名要求，并选择本项目许可证。
