# 验证 Direct 诊断日志对 4K60 连续性的影响

2026-12-15 · Windows Direct / Android TV API 36 模拟器

[前次日志复核](streaming-community.md)发现，五次超过 50 ms 的绘制间隔都在发送后、记录帧信息前耗时最多。本次只改变诊断日志的处理位置，保留同步 NVENC、封包、发送和客户端参数。未改变采集真实桌面的默认日志路径。

## 如何复测

```powershell
./scripts/rust-media.ps1 -GpuLoad -Release -Run {
    python scripts/check_media_host.py Loopback.test_direct_slow_diagnostic_reader
    if ($LASTEXITCODE) { throw 'Slow reader regression' }
}
./scripts/benchmark-latency.ps1 -Profile 4k60-hevc-wide -DecoderMode adaptive -Playout coordinated -MaxCompositorMs 80 -Sustained -TraceCpu -IsolateStore -CompareLog -Rounds 2
```

- [慢读者测试](../scripts/check_media_host.py)用真正的 Direct 进程生成 720p60 测试图，启动后暂停读取标准输出 600 ms，检查文件和管道逐行一致、正常收尾、写入确实阻塞超过 250 ms，以及绘制间隔始终短于 250 ms。此上限只用于检出长时间阻塞。
- 长测在同一只读模拟器中按同步、后台、后台、同步顺序运行。为减少商店更新与编译带来的干扰，临时覆盖层内隔离 Play 商店并采样 CPU。4K60 HEVC 40 Mbps 动态场景、TCP、AudioTrack，关闭主机日志标准输出。每场 59 秒，延迟按第 5 至 55 秒的五个 10 秒窗口判定，连续性跨窗口计算。实验条件见[解码积压报告](decoder-pressure.md)。
- `-CompareLog` 保留两个独立的 `summary.json`。每场的 `continuity.draw` 取主机实际绘制开始时间，`continuity.present` 使用可和请求匹配的去重 SurfaceFlinger 呈现时间。报告最大间隔和超过 50 ms 的次数，匹配缺失也可能增大呈现间隔。新增间隔统计单列，不改变原有帧数、延迟和音频验收。

## 设计取舍

[日志输出](../apps/media-host/src/runtime.rs)在采集线程上保留事件原始时间戳，按 FIFO 将结构化事件送到单独的工作线程。工作线程负责 JSON 序列化和文件、标准输出写入。仅 Direct 合成源诊断默认走后台，可用 `--sync-log` 切回同步对照。容量为 512 条事件，满时以错误结束该场，不无限排队或悄悄丢日志。正常退出时等待队列排空，写入失败会传给主进程。若外部输出永久不再读取，退出仍可能等待系统写入返回。

[分析器](../scripts/analyze_latency.py)核验日志模式、结束事件、写入条数和反馈丢弃数，拒绝混合模式的汇总。写入、序列化和[码流扫描](../apps/media-host/src/direct/stream.rs)各自的最大耗时均以整个会话为范围，统计截止到结束事件之前。计时含线程被暂停的时间，不能直接解释为磁盘设备延迟。最大值可能来自不同帧。

## 可复现的慢读者

改动前，同步输出遇到慢读者时最大绘制间隔 527.00 ms。后台写入后，观察到一次输出耗时 523.73 ms，最大绘制间隔为 17.18 ms。这个干预证明慢输出可以阻塞旧版出帧路径，无法证明之前关闭标准输出时的 343.93 ms 停顿完全由文件写入造成。

## 4K60 对照结果

[逐窗数据与日志统计](diagnostic-writer-results.json)来自 `local/latency/20261215-110034-393`。同一组的合并 P95 按匹配帧计算，逐窗验收单独执行。

| 指标 | 同步 | 后台 |
| --- | ---: | ---: |
| 匹配帧 | 5,989 | 5,988 |
| 合并绘制至呈现 P95 ms | 75.85 | 74.68 |
| 最差窗口 P95 ms | 79.82 | 75.10 |
| 平均呈现 fps | 59.89 | 59.88 |
| 最大绘制间隔 ms | 20.82 | 17.60 |
| 最大 SurfaceFlinger 呈现间隔 ms | 48.67 | 36.78 |
| 最大单条日志输出耗时 ms | 9.71 | 0.24 |
| 最大序列化耗时 ms | 0.15 | 0.17 |
| 最大码流扫描耗时 ms | 0.24 | 0.29 |
| 启动期 / 测量期音频欠载 | 9 / 0 | 0 / 0 |
| 通过窗口 | 10/10 | 10/10 |

四场都没有反馈丢弃，日志行数核对通过。两组各有一次请求匹配子集出现超过 50 ms 的间隔。检查同一时间段的完整 SurfaceFlinger 记录后，中间仍有呈现。分析器新增 `continuity.surface`，在首末匹配时刻之间保留全部去重呈现时间，用于和 `continuity.present` 交叉核对。完整记录中没有超过 50 ms 的呈现间隔。此统计无法排除呈现相同内容的情况。

本轮没有复现先前的 344 ms 停顿。每组只有两场，首场承担冷启动开销，无法将约 1.17 ms 的合并 P95 差值归因于日志改动。保留有界后台诊断。后续在实际桌面采集和限速接收端上独立测量 TCP 发送耗时与绘制间隔，确认发送阻塞后再拆分发送线程。

## 回归

GPU 配置的 Clippy、22 项 Rust 测试和 4 项 Direct 进程回归通过，1 项独立 GPU 测试按项目配置跳过。48 项 Python 延迟分析测试通过。复测慢读者时输出阻塞 517.65 ms，最长绘制间隔 17.13 ms。
