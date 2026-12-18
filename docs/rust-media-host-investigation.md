# 用 Rust 重写 Windows 媒体主机的可行性

2026-12-14 · 独立媒体进程与 Android TV 模拟器对照

后续新增了 [Direct 原生路径和三后端基准](direct-media.md)。本文保留最早的独立探针与两种 GStreamer 主机验证记录。

**Rust 媒体主机已在 Android TV 模拟器上跑通。** [独立进程](../apps/media-host/README.md)直接调用 GStreamer 原生插件，接管能力探测、管线、PCM 转发、时钟和电视反馈。当时以 Python 为默认后端，现已切换至 [Direct](direct-media.md)。两边共用控制程序、APK 和媒体协议。是否继续替换 GStreamer，需要先有打包、驱动兼容或性能方面的证据。

## 同机对照

在 Windows x64 上使用相同的 GStreamer 1.28.7 插件、NVENC、720p30 合成源和 Android TV API 36 模拟器，依次执行 [All 套件](android-tv-emulator.md)。每次启动新的只读 AVD。以下是最近一次配对运行的结果。

| 媒体进程 | 有呈现和音频播放的会话 | 强制中断后恢复 | 恢复测试健康样本 | 额外停顿告警 |
| --- | --- | --- | --- | --- |
| Python | 4/4 | 客户端、主机均恢复 | 99 | 一次视频停顿后自行恢复 |
| Rust | 4/4 | 客户端、主机均恢复 | 97 | 本次无 |

每组包含首页遥控配对、播放、菜单退出，再由 TUI 启动并先后中断客户端和媒体进程。正常停止和启动中取消均回到 Idle。脚本从本轮会话配置核对后端，检查 Android 客户端的 rendered 与 audioPlayedFrames。额外的 Rust 回环测试检查真实编码器、RTP 格式、时钟、关键帧反馈、音频重连和退出。结束时确认模拟器、媒体进程已退出，会话锁可再次获取。

健康样本计数会随测试时长和调度变化。早一轮 Rust 测试也出现过一次视频和一次音频短暂停顿，均自行恢复。以上结果足以确认基本功能，无法说明 Rust 更快或停顿更少。进入实机前，仍需对照同源长时间运行的停顿、队列与时延分布。

本机开发构建使用 wheel 中的原生库，串流时无需 Python 媒体进程。自动化测试仍使用 Python。正式 SDK 构建、脱离开发环境分发、真实桌面与 WASAPI 采集均待验。Windows 设备管线只检查了参数和图结构，没有打开真实显示器或音频端点。

## 早期独立探针的验证范围

[独立 Rust 探针](../experiments/rust-media-probe/README.md)在本机 Windows x64 MSVC、Rust 1.96、gstreamer-rs 0.24.5、GStreamer 1.28.7 和 NVIDIA 驱动上跑通。输入是约一秒 1280×720、30 fps 的合成图和 48 kHz 双声道测试音。Rust 进程直接加载已有 wheel 提供的原生 DLL，未启动 Python，也没有监听端口、打开 AVD 或采集桌面。实测如下。

| 检查 | 结果 | 尚未证明 |
| --- | --- | --- |
| 视频 | 编码器输入协商为 D3D11Memory、NV12、模拟器色彩参数。H.264 baseline、8 Mbps、GOP 15，经 RTP 和 TCP 长度封装进入内存 | 真实屏幕捕获、跨 GPU 复制、接收端呈现 |
| 报文 | 79 个带长度头的包，30 个 RTP 帧末标记，最大 RTP 包长 1200 字节，格式错误 0 | TCP 背压、接收端组帧和解码 |
| 音频 | 100 块非零 PCM，共 192000 字节，检查 PTS 存在和每块长度 | WASAPI 采集、音画对齐及电视已播放帧 |
| 恢复控制 | 关键帧事件获接收，管线进入 Playing，收到 EOS，最终回到 Null | 强制 IDR 的实际码流、断线重连及卡死退出 |

将探针移入独立工作区后，重新执行 `./experiments/rust-media-probe/probe-wheel.ps1`，输出与首次验证的包数、帧末标记和 PCM 字节数一致。探针验证了原生插件调用与封装可行性，不能据此推断端到端延迟改善。

## 两条路线

| 选项 | 可复用 | 需要自己负责 | 建议 |
| --- | --- | --- | --- |
| Rust + GStreamer | 现有捕获、GPU 转换、NVENC、RTP 和 WASAPI 插件，保留已有设备调校 | Rust 组织管线，管理时钟、PCM 发送、反馈、诊断和退出，分发匹配的插件与 DLL | 立即做兼容子进程 |
| Rust + Windows 原生 API + NVENC SDK | Rust 会话与遥测、电视协议、驱动编码器 | 捕获丢失与重建、光标、GPU 纹理和颜色转换、编码队列、H.264 分包、音频采集重采样、时钟和设备变更 | 仅在量化瓶颈后替换具体组件 |

[Python 主机](../experiments/stream/host.py)的视频图像主要由原生组件处理。[屏幕采集插件](https://gstreamer.freedesktop.org/documentation/d3d11/d3d11screencapturesrc.html)支持明确指定显示器，[编码器插件](https://gstreamer.freedesktop.org/documentation/nvcodec/nvd3d11h264enc.html)可接收 D3D11 中的 NV12。Rust 最有机会简化的是部署、异步回调、字节处理和子进程错误定位。视频延迟需要前后同条件实测。

移除整个框架后，可以用 [DXGI 桌面复制](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/desktop-dup-api)配合 [NVENC DirectX 11 接口](https://docs.nvidia.com/video-technologies/video-codec-sdk/13.0/nvenc-video-encoder-api-prog-guide/index.html)，但需要自己处理设备丢失、纹理注册和资源回收。进程音频仍要接入 [Windows 应用回环](https://learn.microsoft.com/en-us/samples/microsoft/windows-classic-samples/applicationloopbackaudio-sample/)。这条路线仍依赖 Windows 与驱动。工作区禁止自身使用 unsafe，直接调用原生 API 还需要审查单独的绑定层。

## 迁移时必须保留的行为

1. **只有一个资源所有者。** 在 [sofalink-media](../crates/media/src/lib.rs) 的 `SessionLease` 内，给 [host_command](../crates/media/src/host.rs) 增加显式后端选择。Python 路径使用解释器、`-u` 和脚本，Rust 路径使用独立可执行文件，后续参数和日志接口共用。两个入口都交给 `MediaHost` 管理。插件崩溃时由父进程负责回收，媒体程序不再获取第二把会话锁。根工作区的常规构建与测试保持无需 GStreamer SDK。
2. **用同一组事件判定就绪和成功。** 标准输出每行一个 JSON 对象，包含 `session_id`、`host_monotonic_ns` 和 `type`，诊断文本写 stderr。记录 configuration，核对管线确实进入 Playing 后才发 host_ready。保留 host、client、error、host_stopped 和诊断事件。复用[现有遥测解析与焦点模式检查](../crates/media/src/telemetry.rs)，按实际呈现与播放进度确认串流。收到 stdin 的 stop 或 EOF 后停止管线、关闭连接、结束线程并退出，测试应能区分正常退出与父进程强制结束。
3. **保持 GPU 和传输参数。** 复用一帧上限、积压丢旧的 GPU 队列，保持预设、VBV、GOP、profile、色彩和码率策略。虚拟屏句柄失效必须报错，不能捕获默认屏幕。保持 [H.264 RTP](https://gstreamer.freedesktop.org/documentation/rtp/rtph264pay.html) 的 PT 96、MTU 1200、timestamp-offset 0、config-interval -1。TCP 5004 使用 [RFC 4571 长度封装](https://gstreamer.freedesktop.org/documentation/rtp/rtpstreampay.html)，实验性 UDP 单独验证。
4. **把时钟和音频当成核心协议。** 视频与音频共享管线时钟，依照 [GStreamer 时间模型](https://gstreamer.freedesktop.org/documentation/application-development/advanced/clocks.html)用各自 segment 将 PTS 转成 running time。用首个 RTP 包的 90 kHz 时间戳求有符号偏移，偏移尚未建立时不发 PCM。NVENC 的输出 PTS 偏移另用于诊断配对。按[原格式](../experiments/stream/audio_transport.py)向 TCP 5006 发送 24 字节大端头（LHPA、u32 字节数、u64 媒体 PTS、i64 视频偏移）和小端 S16 双声道载荷。保留 44.1/48 kHz、两块 appsink 缓冲、四块发送队列、满时丢旧、重连清积压和独立发送线程。回调不等待网络。1.28 的 [appsink](https://gstreamer.freedesktop.org/documentation/app/appsink.html) 已推荐使用 leaky-type，切换时验证丢旧方向。实机需覆盖指定声卡、包含游戏进程树和排除模拟器进程树，[wasapi2src](https://gstreamer.freedesktop.org/documentation/wasapi2/wasapi2src.html) 的进程回环要求 Windows build 20348 或以上。
5. **保留反馈与诊断。** UDP 5005 按来源和会话校验，兼容小 JSON 和 [SLT1 分片](../experiments/stream/telemetry_transport.py)，限制总长 16384 字节、最多 64 条待拼消息、2 秒过期。clock_ping/pong 与 host_frames 共用单调时基。按递增序号和 500 ms 间隔处理关键帧请求。在控制线程发送事件并检查实际 IDR 和参数集。沿用 [TUI 诊断](../apps/tui/src/diagnostics.rs)需要的 host_frames、client_frames、时钟偏差、误差与队列字段。

## 构建与交付

- 本机 `cargo info gstreamer@0.24.5` 给出最低 Rust 1.83，`cargo info gstreamer@0.25.4` 给出 1.92。根工程声明 Rust 1.88，因此探针锁定 0.24.5 系列。要验证最低版本，还需在真实 1.88 工具链上编译。
- [Rust 绑定](https://docs.rs/gstreamer/latest/gstreamer/)和 [Windows 安装指南](https://gstreamer.freedesktop.org/documentation/installing/on-windows.html)要求工具链与原生组件相匹配。正式构建在独立任务中准备 [1.28.7 MSVC x64](https://gstreamer.freedesktop.org/data/pkg/windows/1.28.7/msvc/) 开发与运行组件，校验下载摘要、pkg-config 版本和加载路径。本机 wheel 有 DLL，未提供开发用导入库与 .pc，直接 cargo build 缺 pkg-config。探针临时生成导入库并通过 [system-deps](https://docs.rs/system-deps/latest/system_deps/) 指定本机库路径。它绕过原生版本检测，正式构建不采用。
- 运行时将经验证的 DLL、插件、scanner 与版本清单一同部署，使用子进程自己的搜索路径和可写插件缓存。在没有 Python、开发 SDK 或开发机 PATH 的干净环境中验证加载。逐一核对插件和编解码组件的分发条件，参阅[项目第三方清单](../THIRD_PARTY_NOTICES.md)。移除产品对 Python 的依赖后，Python 仍可作为协议对照测试工具。

## 分阶段验收与回退

| 阶段 | 可执行的验收 |
| --- | --- |
| 1. 纯 Rust 协议 | 交叉读取 JVM 遥测样本。用 Python 生成 LHPA 样本，比对负偏移、44.1/48 kHz、重连、队列溢出。覆盖乱序、重复、损坏、过期、旧会话和 RTP 回绕。 |
| 2. 可替换的测试源主机 | 先接测试图与测试音。把后端选择贯穿构建预检、临时配对主机和恢复测试，移除 Rust 模式对 Python 媒体插件检查的依赖。分别运行 [All 套件](android-tv-emulator.md)，覆盖配对、冷启动、遥控退出、两端中断、恢复、启动中取消。每次在日志里确认实际使用的后端和进程退出码。 |
| 3. 真实 Windows 采集 | 桌面、虚拟屏和指定进程音频分别验证。测显示器移除、游戏重启、设备切换、断网及正常退出。检查不存在错误屏幕或其他进程声音泄漏，且端口、窗口、音频与会话锁均恢复。 |
| 4. 切换默认值 | 建议相同 GPU、驱动、插件、片源和编码参数下交替各跑 5 次，每次稳定采集 60 秒，冷启动另计。比较就绪耗时、CPU、内存、编码 P95、PCM 队列与发送 P95、丢帧、实际音频停顿、恢复耗时和残留进程。若超出旧后端重复试验波动范围，先定位原因。真实 Fire TV 的 1080p60、色彩、HDMI 与持续游玩另验。 |

初期迁移以 Python 为默认，当前默认值已更新为 Direct。失败时先返回具体错误并完成既有清理，下一次新会话可显式选择 Python。不得在同一代会话里悄悄切换后端，也不让两个进程同时抢占固定端口。只有兼容性、无 Python 部署、实机和故障恢复全部通过，再考虑移除旧运行入口。
