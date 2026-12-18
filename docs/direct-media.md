# Windows Direct 媒体后端

2026-12-14 · Windows 日常入口和模拟器回归默认使用 Direct。参见[传输选择、Opus 与 4K60 实测](delivery.md)。

## 选择和回退

| 套件参数 | 实际媒体进程 | 视频管线 |
| --- | --- | --- |
| `-MediaBackend Python` | `host.py` | Python 调用 GStreamer |
| `-MediaBackend Rust` | `sofalink-media-host.exe` | Rust 调用 GStreamer |
| `-MediaBackend Direct` | `sofalink-direct.exe` | Rust 调用 D3D11、NVENC 和 WASAPI，自行封装 H.264 RTP，另有[本机 HEVC 实验](4k60.md) |

Direct 构建需要 CMake 编译 libopus。脚本优先使用 PATH 中的 cmake，也能通过 vswhere 找到 Visual Studio 的 C++ CMake 工具。Android 端从 Cargo 缓存或 crates.io 获取同一版本的源码，校验 SHA-256 后由 NDK 构建，详见[传输与音频回归](delivery.md)。

运行 `./host.ps1`、`./start.ps1` 或 `./desktop.ps1` 会自动构建并预检 Direct。直接执行控制程序时，请先运行 `./scripts/rust-media.ps1 -Direct`。无设备状态模拟和纯浮窗模式跳过媒体构建。

在 Windows x64 的 PowerShell 7 中运行。需要 Rust MSVC 工具链和 Windows SDK。Direct 运行时需要支持硬件编码的 NVIDIA 显卡与驱动、可用的 D3D11 视频处理设备及 VC++ 运行库。日常控制层和电视 APK 无需按后端重新设计。Direct 的 Cargo 配置关闭默认特性，使用 `nvidia-video-codec-sdk` 的 Windows ABI 类型和驱动提供的函数表，从 System32 加载 `nvEncodeAPI64.dll`。无需本机安装 CUDA、GStreamer 或 Python 来运行这个 EXE。完整测试仍会用到 Python 和 Android 工具。未在干净机器验证分发。

```powershell
# 编译和检查，不访问 GPU
./scripts/rust-media.ps1 -Direct -Lint -BuildOnly

# 只检查 GPU 合成输入、色彩转换、编码和按需 IDR
./scripts/rust-media.ps1 -Direct

# 自动启动只读 AVD，执行配对、播放、退出、两端中断和取消
./scripts/test.ps1 -Suite All -MediaBackend Direct

# 可选。额外在本机播放微弱的 480 Hz 测试音并检查按 PID 回采
./scripts/test.ps1 -Suite All -MediaBackend Direct -ProcessAudio

# 已手动启动模拟器并安装客户端时，可用 TUI 交互测试
./scripts/rust-media.ps1 -Direct -Run { ./start.ps1 -Emulator -TestSource }
```

[构建脚本](../scripts/rust-media.ps1)仅在运行块内设置 `SOFALINK_RUST_HOST`。结束后恢复原值。可通过 `-MediaBackend Python` 或 `-MediaBackend Rust` 切回旧后端。单独传 `-Python <路径>` 给 host 或 desktop 脚本也会选择 Python。每次新会话都验证媒体进程，失败时清理，不自动更换采集源或媒体后端。先关闭其他串流入口再测。项目尚未实现传输加密，继续遵守[可信网络边界](../SECURITY.md)。

## 数据路径与验证范围

- [桌面](../apps/media-host/src/direct/desktop.rs)通过 [DXGI Desktop Duplication](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/desktop-dup-api) 枚举当前 D3D11 适配器上的输出。指定屏幕失效时报告错误。GPU 内部复制 BGRA 纹理并用视频处理器缩放、转换到 NV12。没有新桌面帧时沿用上一次结果。模拟器使用合成移动图案，实际执行同一个 BGRA → NV12 转换，未采集真实桌面。未覆盖跨显卡、旋转屏、HDR、独立指针叠加及虚拟屏热插拔。
- [编码器](../apps/media-host/src/direct/encoder.rs)直接使用 [NVENC API](https://docs.nvidia.com/video-technologies/video-codec-sdk/13.0/nvenc-video-encoder-api-prog-guide/index.html)。默认同步、单遍 CBR，关闭 B 帧和前向分析，支持 Baseline、High 与按需关键帧。能力探测用合成图检查 SPS、PPS、IDR 及输出顺序。可选异步模式将完成事件交给[等待线程](../apps/media-host/src/direct/completion.rs)，4 组纹理、码流缓冲和事件轮换使用，同时最多提交 2 帧。设备线程按提交顺序取回码流，避免和桌面采集并发访问 D3D11 上下文。TCP 写入仍在设备线程，慢客户端可能推迟后续采集。错过的时间槽会跳过。
- [RTP](../apps/media-host/src/rtp.rs)使用 [RFC 6184](https://www.rfc-editor.org/rfc/rfc6184.html) 单 NAL 和 FU-A 分片，按 [RFC 4571](https://www.rfc-editor.org/rfc/rfc4571.html) 添加 TCP 长度头。Direct 视频默认 TCP 5004，可选 [UDP 5004 与 FEC](delivery.md)，PCM 或 Opus 使用 TCP 5006，反馈走 UDP 5005。回环测试覆盖 RTP、PCM、时钟、关键帧、断线重连和正常退出，独立协议测试检查序号回绕与分片。
- [音频](../apps/media-host/src/direct/wasapi.rs)支持 WASAPI 端点和[进程树包含或排除](https://learn.microsoft.com/en-us/samples/microsoft/windows-classic-samples/applicationloopbackaudio-sample/)。请求失败时不退回全局混音。共享模式输出双声道 S16，按 Windows 性能计数器对齐媒体时间。静音时填充无声 PCM。普通 AVD 验收使用合成测试音。可选的[进程音频测试](../scripts/check_process_audio.py)只指定测试进程，检查音频时间戳与 480 Hz 信号，临时文件自动清理。未验证真实游戏、排除模式、指定声卡或设备切换。
- 两个 Rust 后端共用[控制与事件格式](../apps/media-host/src/runtime.rs)、[电视反馈](../apps/media-host/src/feedback.rs)和[有界音频发送队列](../apps/media-host/src/audio.rs)。完整验收读取每轮新产生的会话，核对后端和客户端实际播放证据。恢复记录见 `local/avd-test/direct-recovery.log`。

## 本机功能验收

`./scripts/test.ps1 -Suite All -MediaBackend Direct -ProcessAudio` 已在这台 Windows 主机上通过。Android TV API 36 的 720p30 合成图经过 D3D11 色彩转换和硬件编码，首页启动及 TUI 三段会话均有视频呈现和 AAudio 播放，客户端与主机各中断一次后恢复。确认停止、启动中取消均回到空闲。额外的 WASAPI 检查在 43 个采样块中识别到测试进程的 480 Hz 信号。此检查独立于模拟器的合成测试音，未打开系统全局混音采集。

在实现过程中，这两项测试分别暴露了 [D3D11 视频输入视图的纹理绑定要求](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/nf-d3d11-id3d11videodevice-createvideoprocessorinputview)和 WASAPI 激活参数的内存所有权问题。BGRA 纹理已使用渲染目标标志，传给 `ActivateAudioInterfaceAsync` 的借用数据已禁用外层 `PROPVARIANT` 的自动释放。后续修改请保留这两条测试路径。

## GPU 竞争测试

不需要游戏、模拟器或电视。Windows 上的独立 [Rust 渲染进程](../apps/media-host/src/gpu_load.rs)和 Direct 分别创建 D3D11 设备。两边使用相同的[程序化街景](../apps/media-host/src/scene.hlsl)，按帧号确定相机、路面、楼群和车辆，600 帧循环。Direct 每次渲染一帧到 BGRA 纹理，经实际 D3D11 视频处理器转成 NV12，使用单遍 NVENC 编码，然后通过本机 TCP 发送 RTP 与测试音。后台进程重复绘制同一场景产生竞争。两个进程的适配器标识必须相同。

```powershell
# 约 5 分钟。后台占空比按 0、30、60、90、100 轮换，每种模式各测两次
./scripts/benchmark-gpu.ps1

# 只跑两个轻载点
./scripts/benchmark-gpu.ps1 -Duties 0,30 -Seconds 5 -Rounds 1

# 只构建、编译着色器和运行单元测试，无需显卡
./scripts/rust-media.ps1 -GpuLoad -Lint -BuildOnly

# 单独运行负载模拟器 15 秒
./apps/media-host/target/release/sofalink-gpu-load.exe --duty 60 --seconds 15
```

`gpu-load` 是可选的 Cargo 特性。日常构建不包含场景、着色器编译或后台进程。运行完整基准需要 PowerShell 7、64 位 Python、支持 D3D11 fence 的设备和提供 NVML 的 NVIDIA 驱动。采样脚本目前要求系统仅有一张 NVIDIA GPU。测试会使用显卡和风扇，性能数据受整机状态影响。脚本从驱动读取最高工作温度，预热和采样时若温度达到该上限减 1°C 则中止。单独运行负载程序仅有时间及退出控制，不包含 NVML 监测。

- **负载**指后台绘制批次占总时间的比例。每批用 GPU fence 确认完成，自适应调整绘制次数，最多一批在途。0% 仍保留前景渲染、编码和系统桌面工作。实测占用和图形频率通过 NVML 每约 200 ms 采样，均为整卡指标。
- **测量**使用 1080p60、H.264 High、P4、20 Mbps、GOP 60 和单帧 VBV。每次单独启动进程，预热 3 秒，采样 10 秒。每档交换同步和异步顺序，第二轮反向遍历负载。各次分别计算分位数，再取中位数。跳过帧位由接收窗口内相邻 RTP 时间戳的差值推算。不会检测画面重复或接收窗口之外的丢帧。
- **计时边界**从映射输入到取回码流并解除映射。GPU 异步执行，计时含等待前序绘制和转换的时间。异步路径还会把转换结果复制到独立的在途纹理，因此比较的是两条实际路径。没有运行桌面复制、游戏引擎、外部网络和电视解码。
- **输出**位于 `local/gpu-benchmark/<时间>/`。打开 `report.html` 切换图表。汇总为 `summary.json`，逐次结果为 `results.jsonl`，每个进程有独立的逐帧日志及对应的 `.gpu.json` 采样文件。未完成的测试不产生汇总。

### 2026-12-14 实测

RTX 4070 SUPER，驱动 621.24。下表每个单元按同步 / 异步排列。共 20 次测量。

| 后台占空比 | 整卡占用 % | 图形频率 MHz | 编码 P50 ms | 编码 P95 ms | 接收帧间隔 P95 ms |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 0% | 24.5 / 25.0 | 353 / 385 | 5.30 / 5.88 | 8.10 / 9.37 | 18.79 / 19.55 |
| 30% | 32.9 / 33.1 | 1168 / 1515 | 3.92 / 4.20 | 6.18 / 6.90 | 18.95 / 19.52 |
| 60% | 59.5 / 60.1 | 2772 / 2771 | 3.40 / 3.35 | 4.73 / 5.88 | 18.98 / 19.70 |
| 90% | 87.4 / 87.7 | 2623 / 2625 | 3.47 / 4.71 | 4.93 / 6.09 | 18.61 / 19.26 |
| 100% | 99.0 / 99.0 | 2551 / 2561 | 3.52 / 4.79 | 5.27 / 6.65 | 18.32 / 18.37 |

采样期间共收到 12,038 帧，未观察到 RTP 帧位缺口。异步模式仅在 0% 档有一次编码超出 16.67 ms 和一次两帧在途。满载时同步 P95 低约 1.38 ms，两条路径均维持约 60 fps，继续使用默认同步模式。低负载时图形频率也较低。满载时采样峰值 88°C，驱动曾报告软件热降频，未锁定频率。仅有一张显卡、每档两轮，不能外推至其他硬件、真实游戏或更高帧率。

## 动态游戏回放

在 PowerShell 7 中准备一个本地游戏视频。动态基准额外需要 PATH 中的 FFmpeg。下列命令都使用本机回环、合成音频和真实 TCP 收发，跳过真实桌面和声卡。

```powershell
$clip = 'local/game-bench/gtav-360.y4m'
# Python + GStreamer、Rust + GStreamer、Direct 同步和 Direct 异步
./scripts/benchmark-media.ps1 -Clip $clip -Seconds 6 -Rounds 4 -CompareAsync
# 只测 Direct，同时对照单遍和驱动预设
./scripts/benchmark-media.ps1 -Clip $clip -Seconds 6 -Rounds 4 -ComparePasses -CompareAsync
```

第一次运行前自行提供片源，仓库不包含录像。省略 `-Clip` 改测静态黑画面。脚本在测量前把视频循环、缩放、转换成连续的 1080p60 NV12 帧，记录 `input.json` 和 SHA-256，计时期间各进程从同一文件读取。临时空间约为 (采样秒数 + 4) × 178 MiB，正常退出或报错时清理。`-ComparePasses` 下 `direct` 用单遍，`direct-preset` 采用驱动返回的值，后缀 `-async` 代表异步。其他显卡的预设可能不同，请核对 `results.jsonl` 的 `multi_pass`。

本次使用 [Xiph 收录的 Twitch 游戏测试素材](https://media.xiph.org/video/derf/#gaming)中 [GTAV.y4m](https://media.xiph.org/video/derf/twitch/y4m/GTAV.y4m) 的前 360 帧。两组临时输入共用同一 SHA-256 `312a95a574fe3c8af01cd157f61ca63b691a87e1336d089677ad101a37e3b773`。RTX 4070 SUPER、H.264 High、P4、超低延迟、20 Mbps CBR、GOP 60、单帧 VBV、48 kHz 双声道、逐帧诊断。每次预热 2 秒再采 6 秒，每组 4 个模式轮换顺序各跑 4 次，取各次指标的中位数。第一组记录两个 GStreamer 后端和改动前的 Direct，第二组在同一构建里交叉验证 Direct 的四种组合。下表的 Direct 均来自第二组。

| 模式 | 编码 P50 / P95，ms | 接收 fps | 帧间隔 P95，ms | 线路 Mbps | CPU，单核 % | 工作集 MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Python + GStreamer | 5.092 / 6.678 | 60.01 | 31.173 | 17.828 | 22.60 | 157.9 |
| Rust + GStreamer | 4.924 / 5.808 | 60.01 | 31.006 | 17.823 | 27.14 | 132.0 |
| Direct 驱动预设，同步 | 6.391 / 6.835 | 60.01 | 17.238 | 19.145 | 7.92 | 71.0 |
| Direct 驱动预设，异步 | 6.459 / 6.845 | 60.00 | 17.316 | 19.140 | 8.31 | 81.1 |
| **Direct 单遍，同步（默认）** | **4.832 / 5.062** | 60.01 | 17.168 | 17.831 | 8.96 | 59.4 |
| Direct 单遍，异步 | 4.845 / 5.075 | 60.01 | 17.193 | 17.807 | 8.18 | 69.6 |

**耗时差异主要来自编码遍数。** 同步切换至单遍后，编码 P50 降低 24.4%，P95 降低 25.9%。同步等待取码流的中位耗时从 6.170 降到 4.690 ms，编码提交从 0.145 降到 0.080 ms。两组的纹理映射约 0.054 ms、复制约 0.003 ms。单遍的准备、封包和写入分别约 0.547、0.022 和 0.062 ms。CPU 占用随遍数切换略有上升。

**异步保留为可选模式。** 单遍异步时，锁定码流仅耗 0.004 ms，但前面还有 4.689 ms 事件等待和 0.011 ms 线程调度。在上述 60 fps 运行中，异步队列峰值均为 1 帧。另用 3840×2160 黑画面请求 240 fps 施压 3 秒，按序输出 423 帧，其中 420 帧提交时队列深度为 2，正常停止。该测试允许跳过时间槽，仅验证并发与回收。

**画质有代价。** 另用 Direct 同步、无音频、相同 20 Mbps 目标，按 RTP 时间戳还原对应的 NV12 源帧。分别接收帧号 1–300 的 H.264，解码后用 FFmpeg 比较全部色彩平面。驱动预设与单遍的 SSIM 分别为 0.912150、0.908675，PSNR 为 34.71、34.47 dB，H.264 裸流平均为 18.82、17.67 Mbps。实际码率不同，不能据此推断等码率画质。这里只检查了一个短片段。

[GStreamer 1.28.7 的 H.264 编码器](https://github.com/GStreamer/gstreamer/blob/1.28.7/subprojects/gst-plugins-bad/sys/nvcodec/gstnvh264encoder.cpp#L1424)会覆盖 P4 返回的多遍设置，[默认映射为关闭](https://github.com/GStreamer/gstreamer/blob/1.28.7/subprojects/gst-plugins-bad/sys/nvcodec/gstnvencoder.cpp#L2423-L2435)。此卡的原始 Direct 预设返回 1，即四分之一分辨率初遍加完整编码。Direct 现在显式选择单遍。两种路径按各自的编码器边界测量主机经过时间，包含驱动和线程调度。测试未测量 GPU 独占执行时间、实际游戏同时渲染时的资源争用、解码或电视显示延迟。

日常会话可临时设置 `$env:SOFALINK_NVENC_ASYNC='1'` 试用异步，或设置 `$env:SOFALINK_NVENC_PRESET_PASSES='1'` 恢复驱动预设。设置为 `'0'` 可关闭。直接执行媒体程序也可传 `--nvenc-async`、`--nvenc-preset-passes`。基准程序会为每次测量明确选择模式。带诊断时查看 `configuration` 中的 `nvenc_async`、`nvenc_multipass` 和逐帧 `nvenc_timing`。同步等待记在 `lock_ns`，异步等待记在 `wait_ns`，从事件通知到开始取码流记在 `dispatch_ns`。读帧与上传、RTP 封包、TCP 写入分别记在 `prepare_ns`、`packetize_ns`、`write_ns`，都在编码时间之外。

单遍同步通过 `./scripts/test.ps1 -Suite Emulator`，单遍异步通过 `./scripts/test.ps1 -Suite All`。两次都核对了配置日志和 4 段实际播放，覆盖主机与客户端各自中断后的恢复、停止及启动中取消。模拟器用合成运动图，和回环录像基准分开跑。

复核原黑画面时执行 `./scripts/benchmark-media.ps1 -Seconds 4 -Rounds 2 -ComparePasses`。两轮的 P95 中位数从 6.746 降到 4.867 ms。驱动预设的 P50 波动较大（3.75 和 5.76 ms），单遍为 4.75 和 4.69 ms。静态短测只能确认尾部耗时改善。

## 早期静态基准（调整前）

```powershell
./scripts/benchmark-media.ps1 -Seconds 10 -Rounds 3
```

[运行器](../scripts/benchmark-media.ps1)占用会话锁，轮换每轮的启动顺序。[采样程序](../scripts/benchmark_media.py)记录子进程 CPU 时间、工作集、逐帧诊断及本机 TCP 接收时间。结果保存在 `local/media-benchmark/<时间>/` 下，每次启动有独立日志，`results.jsonl` 保留各次原始结果，`medians.json` 给出各后端中位数。检查失败或中断时不使用未完成的汇总。

本机为 RTX 4070 SUPER，驱动 621.24，两种 Rust 均用 release。固定 1920×1080、60 fps、20 Mbps、High、P4、GOP 60、48 kHz 双声道、逐帧诊断开启。输入为静态 NV12 黑画面和合成测试音，跳过桌面捕获。每次连接预热 2 秒后约采样 10 秒，每个后端 3 次，共 9 次。以下是三次运行的中位数，P95 先按各次采样计算，再取中位数。

| 指标 | Python + GStreamer | Rust + GStreamer | Direct |
| --- | ---: | ---: | ---: |
| 启动至 host_ready，ms | 1431 | 1219 | 280 |
| 启动至接收首个 RTP 帧末包，ms | 1469 | 1248 | 293 |
| CPU 占单个逻辑核的百分比 | 11.22 | 4.83 | 2.65 |
| 进程工作集，MiB | 155.9 | 131.8 | 70.5 |
| 回环接收帧率，fps | 59.96 | 59.94 | 59.96 |
| 编码 P50，ms | 4.951 | 4.911 | 6.661 |
| 编码 P95，ms | 5.484 | 4.992 | 6.777 |
| 接收帧间隔 P95，ms | 30.808 | 30.708 | 17.283 |
| 接收音频包间隔 P95，ms | 16.057 | 16.050 | 10.805 |

此处的 CPU 与工作集仅统计媒体子进程。启动计时不含构建、外部插件预检、配对和解码。GStreamer 在编码器输入和输出端计时，Direct 从纹理映射前计时到同步取回码流并解除映射，包含额外等待和复制。接收帧间隔受主机调度和本机读线程影响。首个帧末包未必可独立解码。这些数据不能推算手柄到电视的延迟，也不能预估快速运动游戏的画质或码率。

这张表保留调整前的驱动预设结果，当前默认单遍的动态测试见上文。真实使用前仍要验证高运动片源、长时 A/V 漂移、真实显示器、游戏音频隔离、Fire TV、HDMI 色彩和输入延迟。
