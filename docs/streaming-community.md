# Rust 串流社区实现与 SofaLink 的出帧停顿

2026-12-15 · 代码调研和既有日志复核

优先参考 Rubylight 的 Windows 主机和 Moonshine 的编码前限流。保留 Direct，在改动编码策略前先验证同步诊断写入是否阻塞出帧。本轮没有运行第三方主机，也没有引入它们的代码或依赖。

## 最有用的上游实现

| 实现 | 源码或上游设计 | 对 SofaLink 的意义 |
| --- | --- | --- |
| [Rubylight](https://github.com/RamazanKara/Rubylight) | [Windows 架构](https://github.com/RamazanKara/Rubylight/blob/50cb4492204eec0c66bd504415719eba860bf14c/docs/architecture.md#L43-L57)把封包与按节奏发送交给独立工作线程。常规编码路径合计编码器和发送端在途量，并保持发送顺序。[NVENC 说明](https://github.com/RamazanKara/Rubylight/blob/50cb4492204eec0c66bd504415719eba860bf14c/docs/nvenc.md)另有编码器停滞处理。 | 最接近我们的 Rust Windows 主机。先复用分阶段计时和总在途上限的思路。主机工作区声明 [GPL-3.0-only](https://github.com/RamazanKara/Rubylight/blob/50cb4492204eec0c66bd504415719eba860bf14c/Cargo.toml#L15-L21)。无需为此迁移到 D3D12。 |
| [Moonshine](https://github.com/hgaiser/moonshine) | [Linux 无头主机](https://github.com/hgaiser/moonshine/blob/f803a216eb7625bc10f6a72c656b826be37d0a85/README.md#L34)的 Rust 管线将[在途帧上限设为 3](https://github.com/hgaiser/moonshine/blob/f803a216eb7625bc10f6a72c656b826be37d0a85/src/session/stream/video/pipeline/mod.rs#L45-L62)，统计到发送端取走帧。满时[在编码前跳过新采集帧并区分网络和编码积压](https://github.com/hgaiser/moonshine/blob/f803a216eb7625bc10f6a72c656b826be37d0a85/src/session/stream/video/pipeline/mod.rs#L1101-L1134)，保留恢复路径。 | 跳过尚未编码的画面不会破坏预测参考链。上限的含义和电视 MediaCodec 的 3 个输入额度不同。可对比主机总在途 1、2、3 帧，不宜直接照抄常数。 |
| [ALVR](https://github.com/alvr-org/ALVR) | [Rust 服务端](https://github.com/alvr-org/ALVR/blob/2945d90e6285c4794a7ce89b07d85ca8e5d52185/alvr/server_core/src/lib.rs#L439-L473)尝试非阻塞投递。已编码数据因队列满而丢失时标记参考链受损、请求 IDR，并可按配置暂停后续预测帧。 | 主动减负和已发生丢包应走两种路径。保留真正丢包后的完整参数和重置验证。VR 的延迟指标不能直接用作电视目标。 |
| Sunshine 与 Moonlight | Sunshine 提供[同步及异步捕获实现](https://github.com/LizardByte/Sunshine/blob/master/src/video.cpp)和[独立视频发送线程](https://github.com/LizardByte/Sunshine/blob/master/src/stream.cpp)。Moonlight Android [根据解码器能力选择参数单独提交或与 IDR 合并](https://github.com/moonlight-stream/moonlight-android/blob/b33c5453ca91370e2802d8596dc24543fadcc672/app/src/main/java/com/limelight/binding/video/MediaCodecDecoderRenderer.java#L1587-L1673)。 | 手机和电视硬解的参数处理可能不同。我们的相同参数复用目前只在模拟器诊断模式生效，真机需要按解码器验证。 |

这些项目给出的是可验证的设计选择。已有的 [Sunshine 同场对照](sunshine-benchmark.md)是 1440p 桌面放大到 4K、H.264、无音频。当前 HEVC 直送动态场景含音频，不能用两轮数字排出产品快慢。

## 344 ms 的主机间断可以再缩小范围

复核[解码积压实验的逐窗记录](decoder-pressure-results.json)中五组各两场的原始 `events.jsonl`。排除主动注入的短测，取每场第 5 至 55 秒内相邻绘制开始时间，跨窗口也检查。超过 50 ms 的五个样本如下。50 ms 只用于筛查。

| 组 / 场 | 前帧开始秒 | 出帧间隔 ms | 绘制至编码完成 ms | 编码完成至第一条记录 ms | 两条记录之间 ms | 后续至下帧开始 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| window_only / 1 | 43.135 | 62.79 | 11.753 | 0.119 | 50.889 | 0.030 |
| warm_reuse / 2 | 33.892 | 218.55 | 11.704 | 0.146 | 206.580 | 0.123 |
| traced / 2 | 28.032 | 51.97 | 11.954 | 0.150 | 39.736 | 0.132 |
| isolated / 1 | 42.411 | 63.20 | 11.683 | 0.141 | 51.326 | 0.054 |
| isolated / 1 | 45.127 | 343.93 | 11.840 | 0.129 | 331.873 | 0.090 |

第一条取 `nvenc_timing.host_monotonic_ns`，第二条取同一帧的 `host_frames.host_monotonic_ns`。核对 `nvenc_timing.begin_ns == host_frames.rows[0][2]`。绘制开始、编码完成分别取行内第 2 和第 4 个值。注意反馈线程的时间戳可以早于文件中排在前面的记录。

[Direct 主循环](../apps/media-host/src/direct/stream.rs#L209-L250)在发送返回后才记录第一条。[Log::emit](../apps/media-host/src/runtime.rs#L41-L52)先打时间戳，再序列化和同步写入文件。到第二条打时间戳前还有关键帧扫描、可能的 IDR 记录、构造帧统计以及被系统暂停调度的可能。**331.873 ms 是整个区间的长度**，当前无法区分其中多少花在文件写入。上一轮也曾出现[提交到读取间隔 397 ms](coordinated-playout.md#冷启动积压)。

第一步已完成，见[诊断日志写入对照与连续性复核](diagnostic-writer.md)。

## 实验顺序

1. 先将序列化、写文件、码流扫描、循环等待的开始与结束记入内存，批量导出。保持同步 NVENC、画质、音频和传输固定。避免在被测区间里再增加同步日志。
2. 对照同步记录和有界后台记录。现有 Rust 标准库通道即可做原型。也可评估 [tracing-appender 的非阻塞写入器](https://docs.rs/tracing-appender/latest/tracing_appender/non_blocking/struct.NonBlockingBuilder.html#method.lossy)。其默认满队列会丢日志，改为无损则会阻塞调用方。验收追踪必须检测缺失、保留原始时间戳、结束时排空，丢失必要记录的场次单列为无效。仅异步写字节仍会在出帧线程做序列化。
3. 只有确认发送会阻塞时，再独立对照有界发送线程。在编码前决定是否接收新画面，单独记录发送积压和编码积压。真实丢包继续跑 HEVC 恢复测试。
4. 普通和隔离模拟器分别比较。沿用 80 ms 呈现与 25 ms 音画偏差的逐窗门槛，另报最长出帧和呈现间隔、超过 50 ms 的次数、跳过源帧数、欠载及日志缺失。单次没有复现不足以认定修复。
