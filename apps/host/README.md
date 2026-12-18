# sofaLink Windows 主机

## 使用预览包

在 Windows x64 上完整解压 ZIP，双击 `sofaLink.exe` 打开桌面窗口。首次配对、网络要求和退出方式见 [QUICKSTART.txt](QUICKSTART.txt)。这版在已登录用户的桌面会话内运行，仅供可信专用网络内部试用。电视客户端单独安装。当前传输未加密，不能暴露到公网。

| 入口 | 行为 |
| --- | --- |
| `sofaLink.exe` | 打开主机面板，显示电脑地址、临时配对码、检查结果和会话操作。再次启动会唤回当前用户的窗口 |
| “版本与更新” | 选择稳定版或预览版，手动检查 [GitHub Releases](../../docs/releases.md)。不后台下载 |
| 关闭窗口或“收起到托盘” | 保持主机和当前串流运行，单击托盘图标重新打开 |
| “结束会话并恢复” | 通过当前会话请求停止，保留主机进程与配对。恢复失败后可重试清理 |
| “退出主机” | 从窗口或托盘右键菜单发起，清理后关闭进程 |
| `sofalink-host.exe` | 从程序所在目录加载 Direct 和脚本，默认监听 TCP 47990，未配对时显示五分钟有效的配对码 |
| `sofalink-host.exe --check` | 检查随包文件并调用 Direct 的 D3D11 和 NVENC 自检，不监听、不启动 Steam、不改变配对 |
| 控制台输入 `renew` | 未配对时作废旧码，生成新码，已配对时拒绝 |
| `Ctrl+C` | 通过同一会话发起停止，等待电视确认和电脑恢复，清理失败返回错误 |
| `sofalink-host.exe --reset-pairing` | 正常退出旧主机后使用。撤销旧电视授权并重新等待配对 |
| `--diagnostics` 和 `--run-seconds 70` | 分别开启逐帧记录和设置运行时限 |

面板选取有默认网关的局域网网卡优先展示。切换网卡只改变显示的 IPv4 地址。实际控制监听仍为所有网卡的 TCP 47990。检查项分别验证 Direct 可否创建编码器、Steam 安装与进程、可用局域网地址。Steam 登录、电视能否穿过防火墙需单独确认。播放期间的“接收到渲染”来自电视端 `receive_to_render_ms`，不能代替手柄到屏幕或主机渲染到合成器的测量。

程序与状态分离。发布包使用 `%LOCALAPPDATA%\sofaLink\local`，含配对凭据、会话日志、独占锁、Steam 与音频恢复记录。锁由文件句柄持有，重复启动在更改配对之前退出。排查时不要分享整个目录。源码入口 `./host.ps1` 显式传 `--root`，继续使用仓库的 `local` 和开发后端选择，不自动导入预览版配对。不同数据目录的锁相互独立，请勿同时启动两份串流。

## 构建与回归

在仓库根目录使用 Python 3.11+、PowerShell 7、Rust MSVC x64 和 Visual Studio C++ 工具集，需 Windows SDK、CMake 与 dumpbin。[窗口构建脚本](../../scripts/build-panel.ps1)用 Windows 的 .NET Framework 4.8 C# 编译器将 WPF 窗口、插画和图标嵌入 `sofaLink.exe`。运行时需 .NET Framework 4.8 和 Windows PowerShell 5.1。测试机另需 [Android TV 模拟器工具链](../../docs/android-tv-emulator.md)。

```powershell
./scripts/package-host.ps1
$zip = (Get-ChildItem ./local/dist/*.zip | Sort-Object LastWriteTime -Descending | Select-Object -First 1).FullName
./scripts/test.ps1 -Suite Control -HostPackage $zip
./scripts/test.ps1 -Suite All -ProcessAudio -HostPackage $zip
```

[打包脚本](../../scripts/package-host.ps1)分别构建主工作区的 host 和独立媒体工作区的 Direct，显式选择 x64 MSVC 和静态 CRT，检查导入表，按文件清单生成独立目录、ZIP 和 SHA-256。缺少 Direct 时不会切换 Python。开发脚本保留 `-MediaBackend Rust` 与 `-MediaBackend Python` 对照能力。

[便携包验收](../../scripts/check_host_package.py)解压到带中文和空格的临时目录，在另一个工作目录启动，限制 PATH，隔离用户数据。包内脚本只做只读状态查询。检查缺件、启动、重复启动、正常配对、空闲时强制退出、换目录重启、撤销和日志。测试使用临时目录中的凭据，控制端口只绑定回环地址。

[面板验收](../../scripts/check_panel.py)通过 Windows UI Automation 读取实际桌面窗口，验证换码、托盘收起、后台监听和重复启动。需要可交互的 Windows 桌面会话。[电视验收](../../scripts/check_tv.py)通过同一 ZIP 的 `sofaLink.exe --emulator-test` 启动主机，默认使用独立的 `%LOCALAPPDATA%\sofaLink-emulator`，测试脚本再将其重定向到临时目录。该入口使用回环随机端口、内存配对和 720p30 合成音画，拒绝指定监听地址和重置配对。窗口退出、管道断开或达到 120 秒会触发测试主机清理。该测试不操作真实 Steam 或电脑静音。4K60 性能另用开发工具的 GPU 动态场景测量。

## 主机内部

- [面板](../panel/Panel.cs)在后台启动同目录的 `sofalink-host.exe --panel`，使用继承的标准输入输出传递本地命令与精简状态。无额外管理端口。控制台仍能单独使用。
- [面板协议](src/panel.rs)单独处理本机显示、换码、撤销配对、停止、重试清理和退出。普通状态更新不携带配对码或密钥。控制命令需匹配会话与代次，实际可用操作由 core 决定，管道写入排队有上限。
- [main.rs](src/main.rs) 处理参数、控制台和退出信号。[options.rs](src/options.rs) 负责安装与开发路径，并构建对应的 Runtime。
- [lib.rs](src/lib.rs) 持有实例锁、监听器和会话。前端在单一所有者线程调用 `Host::tick`，读取 `snapshot`，退出时调用 `shutdown` 后持续驱动到返回 false 或出错。
- [transport.rs](src/transport.rs) 限制连接数、请求长度和读写时间。[protocol.rs](src/protocol.rs) 验证请求。[pairing.rs](src/pairing.rs) 管理凭据与有效期。
- [session.rs](src/session.rs) 校验已授权设备、主机实例和会话代次，再将命令交给同一个 core Runtime。配对码由本机接口单独读取。
- [Windows 适配器](../../crates/emulator/src/lib.rs) 在工作线程执行副作用。安装包资源、配置、发送端、电视启动、ADB、音频与 Steam 各有独立模块。已配对电视通过 RemoteBridge 主动上报，主机无需 ADB。

协议背景见[电视控制闭环](../../docs/tv-host-control-2026-10-12.md)。
