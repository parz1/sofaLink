# Android TV 模拟器

用于验证客户端的安装、遥控操作、连接、音画协议与生命周期。它运行 Android TV，不模拟 Fire OS、电视芯片和 HDMI；性能验收仍在真实 Fire TV 上完成。Rust TUI 已通过设备后端控制实际音视频会话，纯状态模拟器继续独立保留。

## 日常回归

在 Windows 的 PowerShell 7 中，从项目根目录选择一个入口。默认不会打开模拟器或连接电视。

| 命令 | 运行范围 | 前置条件 |
| --- | --- | --- |
| `./scripts/check.ps1` | 依赖方向、格式、Clippy、Rust 测试、七个故障与正常场景 | Rust stable、MSVC 和 Windows SDK |
| `./scripts/test.ps1 -Suite Control` | 启动真实 Rust 主机，经回环 TCP 检查延迟请求头、未配对访问、配对、旧实例和旧会话指令、凭据隔离和会话抢占。隔离运行游戏空间脚本和媒体监管程序，使用替代的显示器、游戏、ADB 和媒体子进程 | Rust、Python、PowerShell 7 |
| `./scripts/test.ps1 -Suite Protocol` | Kotlin 会话控制、Java 媒体算法和协议样本，Python 和 Rust 从真实 Java 分片还原反馈 | JDK 17、Python、Rust |
| `./scripts/test.ps1` | Fast，以上三项、独立 Rust 媒体协议、版本一致性和升版回滚 | Python 3.11+ 及上述工具，无需 ADB、GPU、GStreamer 或 Steam |
| `./scripts/test.ps1 -Suite Emulator` | Control、构建 APK、原生音频环、首页配对与播放退出、中断与恢复 | 下面的完整 Windows 设备环境 |
| `./scripts/test.ps1 -Suite All` | Fast + 模拟器，共用一次主机控制检查 | 同上 |

交叉对照另用 [Sunshine + Moonlight 同场景基准](sunshine-benchmark.md)。运行 `./scripts/benchmark-sunshine.ps1` 会实际覆盖、采集 Windows 主桌面，使用独立的官方便携版和只读模拟器，默认回归不包含它。

### 对照三个媒体主机

默认后端为 Direct，运行 `./scripts/test.ps1 -Suite All` 即可。按下方准备好环境后，在同一台电脑上依次运行三种后端，避免争用同一组媒体端口和 GPU。

```powershell
./scripts/test.ps1 -Suite All -MediaBackend Python
./scripts/test.ps1 -Suite All -MediaBackend Rust
./scripts/test.ps1 -Suite All -MediaBackend Direct
```

Rust 模式额外执行合成信号编码能力探测与本机网络测试，再让模拟器连接真正的 [Rust 媒体主机](../apps/media-host/README.md)。本地运行默认复用已有 GStreamer wheel 的 DLL 和插件。此模式仍使用 Python 测试工具，支持用 `-Sdk` 改用已配置的 GStreamer MSVC 开发环境。只验证 Java 分片与 Python、Rust 两个接收器时，运行 `./scripts/test.ps1 -Suite Protocol -MediaBackend Rust`，无需 GPU 或 GStreamer。

[Direct 模式](direct-media.md)使用 Rust 直接控制 D3D11 和 NVENC，运行相同的协议、回环和 AVD 验收。这个模式无需 GStreamer，仍需 NVIDIA 驱动、MSVC、Python 测试工具和 Android 环境。可额外加 `-ProcessAudio`，在本机播放微弱的 480 Hz 测试音，验证 WASAPI 按进程回采。

每次完整验收会在 `local/sessions/` 检查本轮四个会话的后端和客户端视频呈现、音频播放计数，包括首页启动一次、恢复流程三次。恢复过程分别写入 `local/avd-test/python-recovery.log`、`local/avd-test/rust-recovery.log` 和 `local/avd-test/direct-recovery.log`。健康样本数随运行时长变化，不能用来比较帧率或延迟。

### 一次性准备

1. 按[首次运行](getting-started.md)准备本地 JDK 17、Rust 和 NVIDIA 驱动。仅使用 GStreamer 后端时还需运行 `./experiments/stream/setup.ps1 -GStreamer`。快速检查可用 `JAVA_HOME` 或 `local/tools/jdk/<JDK>`。APK 构建还需要 [Android 工程](../experiments/stream/client/README.md)列出的 SDK 和 NDK 包。自定义 r27c 目录可用 `-Ndk` 指定。
2. 按本页末尾说明创建 Android TV API 36 x86_64 AVD。自动测试要求默认 SDK 目录、WHPX 和当前支持的 NVIDIA GPU，使用主机 GPU 渲染。交互式 AVD 若已占用 5580，测试会退出，保留原实例。请避免同时运行其他串流入口。
3. `-Python` 指定运行测试的解释器。使用 Python 主机时，媒体解释器依次取 `LIVINGROOM_PYTHON`、本机 `local/emulator-runtime.json` 的 python 字段、测试解释器。需要与 GStreamer 包的 Python 版本匹配。本机媒体解释器为 Python 3.13。套件先检查插件注册，编码是否成功由实际播放确认。

### 通过条件与隔离

- 首先验证端口所有者属于本次启动的只读 AVD，核对名称后安装 APK，清空临时实例的应用数据。使用 `-no-window -no-snapshot -read-only`，不会保存本次会话。成功和异常都会回收本次进程。不会安装驱动、连接 Fire TV、拉起 Steam、抓取桌面或修改电脑静音。测试音可能从电脑播放。
- 首页测试由真实的 `LauncherActivity` 输入地址、六位配对码。配对后强制终止应用进程并重新打开，确认自动连接和按钮焦点，再按遥控器确认键开始。主机在回环地址分配临时端口，只在内存配对，不读写正式凭据。检查同一主机日志里已呈现视频帧和已播放音频帧，再从会话菜单退出。必须收到新的 Idle，主机和客户端资源均为 stopped，且首页“开始游戏”恢复焦点。
- 加 `-HostPackage <ZIP>` 还会解压桌面主机，在独立用户数据目录验证面板版本、配对码轮换、托盘和重复启动。模拟器播放后强制结束 TV 应用，首次重开无需遥控器操作即可恢复。再次断线要停留在“恢复连接”，确认后再播放。从电视结束后重新开始，最后从桌面结束。四段都要有视频和音频证据。此处使用合成画面，不会启动真实游戏。
- 独立的恢复验收用 TUI 的 `--emulator-test`。它直接启动播放器，三段各要求连续处于 Playing 至少 8 秒，依次真实中断客户端和媒体主机，检查异常原因、重新播放、正常停止和启动中取消。总健康样本数至少 20，清理必须得到确认。不会以连接、接收字节、解码或写入音频缓存充当播放证据。
- 两条路径均用测试图和测试音、NVENC、H.264、1280×720、30 fps、8 Mbps、48 kHz 双声道，Goldfish 解码，优先 AAudio，允许兼容音频输出。媒体监听使用回环地址（TCP 5004、5006 和 UDP 5005）。与真机共享控制和反馈路径，跳过 Fire TV 硬件协商和 HDMI。原 1080p60 在本机无窗口 AVD 出现过帧率不稳和音频停顿，保留手动对照入口；本测试档不改变默认串流参数或健康判断。
- CI 运行无设备检查、Gradle APK 构建、Android Lint 和 Linux 原生音频测试。虚拟屏驱动、Windows 实际按键、主机静音与恢复、原生手柄、Steam 游戏退出、Fire OS 硬件音画、物理延迟与持续游玩按[路线图](roadmap.md)单独验收。

### 失败定位

启动失败先查 `local/avd-test/emulator.log` 和 `emulator.err`。首页阶段查最新的 `local/host-state-<pid>.jsonl`，关注 phase、issue 和 resources。恢复阶段查本次生成的 `local/avd-test/recovery.log`，按 session 和 generation 区分各次连接。媒体细节在 `local/sessions/` 中同名的 `.stderr` 和 `.jsonl`，检查 audioPlayedFrames、rendered、audioTimestampAgeMs、audioResets。目录已被忽略，分享前请脱敏。

## 手动调试配置

- SDK：`%LOCALAPPDATA%/Android/Sdk`，使用现有 Android Emulator 和 WHPX 加速。
- AVD：`Livingroom_TV_API_36`，官方 Android TV API 36、x86_64。
- 显示：1920×1080、60 Hz，配置 8 核、4 GB RAM、4 GB 数据分区。
- ADB：`emulator-5580`，脚本核对 AVD 名称后才安装或停止，不选择局域网电视。
- APK：`local/stream-build/streamlab.apk`，包含 ARM 和 x86_64 原生音频库。

在仓库根目录运行：

```powershell
./scripts/tv-emulator.ps1
./scripts/tv-emulator.ps1 -Action Status
./experiments/stream/build-client.ps1
./scripts/tv-emulator.ps1 -Action Install
./scripts/tv-emulator.ps1 -Action Stop

# 默认桌面捕获 + WASAPI 系统声音；Enter 开始/结束
./start.ps1
# Steam 大屏幕导航与实际键鼠回传
./start.ps1 -SteamBigPicture
# 可重复的测试图 + 测试音，使用实际编码与播放
./start.ps1 -TestSource
# 仅验证 core 状态，不执行设备 I/O
./start.ps1 -Simulate
# 自动验收：播放、中断实际客户端、恢复、停止、启动取消
cargo run --locked -p sofalink-tui -- --emulator --test-source --verify
```

Start 等待系统启动完成；首次启动可能较慢。Install 安装并打开 sofaLink Stream Lab，使用 TCP 连接 `10.0.2.2:5004`。`10.0.2.2` 是模拟器访问 Windows 主机的地址，不写入真实电视配置。未启动媒体主机时，客户端会等待音画。键盘方向键和 Enter 用于遥控操作；Android Back 可退出客户端。

启动和安装脚本在 `local/emulator-runtime.json` 保存当前模拟器进程 ID。采集系统声音时通过 WASAPI 排除模拟器进程树，避免再次采集客户端的播放声音。Python 兼容后端读取可选的解释器路径，`LIVINGROOM_PYTHON` 优先。

模拟器日志放在被 Git 忽略的 `local/tv-emulator.log` 和 `local/tv-emulator-error.log`。默认保存 AVD 快照，Stop 正常关闭。脚本没有清空数据的操作。

已确认系统启动、1920×1080/60 Hz 显示、APK 安装、返回 TV 主页及重新打开客户端。最终设备 profile 使用 `c2.goldfish.h264.decoder`：先等解码器就绪再接收，队列溢出后等待 H.264 IDR 恢复，不反复 flush 丢弃已解码帧。参考 [Android MediaCodec 的流边界要求](https://developer.android.com/reference/android/media/MediaCodec)。Fire TV 的默认硬件选择保持独立。

模拟器的音频输出缓冲约 150–180 ms，原先 4 个编码帧的队列不足以支持按音频时钟等待视频呈现。最终 profile 使用最多 16 个编码帧的有界队列并启用音频时间戳调度，反馈记录 `audioVideoSyncEnabled=true`；恢复后的持续播放也已通过。Fire TV 默认队列仍为 4，不使用模拟器配置。当前已验证调度流程，实际音画偏差和物理延迟仍需独立实测。

实际播放验收已通过：测试图/测试音及桌面/WASAPI 路径均取得持续音画播放帧数；实际终止客户端或主机触发异常，TUI 主操作重建连接并重新确认音画，结束后确认主机退出和客户端进程消失。另验证启动期间取消和第二个会话拒绝。设备指标来自 Surface 呈现回调与音频设备时间戳，不能由连接成功或累计收到字节代替；音视频同步和物理延迟仍需独立实测。

## 其他 Windows 电脑

安装官方 Android SDK Command-line Tools、Emulator 和 Platform Tools，并启用虚拟化及 WHPX。用 SDK 的 sdkmanager 安装 `system-images;android-36;android-tv;x86_64`，再用 avdmanager 创建同名 TV 设备：

```powershell
# 先配置所使用的 JDK；替换 sdkmanager/avdmanager 路径为本机位置
sdkmanager --install 'emulator' 'platform-tools' 'system-images;android-36;android-tv;x86_64'
'no' | avdmanager create avd --name Livingroom_TV_API_36 --package 'system-images;android-36;android-tv;x86_64' --device tv_1080p
```

自定义 SDK 目录可通过脚本的 `-Sdk` 参数指定。APK 构建依赖的本地工具链见 [串流实验](../experiments/stream/README.md)。

[官方模拟器启动与安装说明](https://developer.android.com/studio/run/emulator-commandline) · [官方模拟器网络说明](https://developer.android.com/studio/run/emulator-networking)
