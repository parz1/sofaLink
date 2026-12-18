# 版本、候选包与更新

## 使用者

Windows 主机的“版本与更新”显示安装版本。点击“检查更新”才会读取 [GitHub Releases](https://github.com/parz1/sofaLink/releases)。预览版默认查询预览渠道，正式版默认查询稳定渠道。可以切换本次查询范围。

| 渠道 | 接受的标签 |
| --- | --- |
| 稳定版 | 正式发布，如 `v0.2.0` |
| 预览版 | 正式发布和标记为预发布的 `alpha.N`、`beta.N`、`rc.N` |

程序匿名查询[发布列表](https://docs.github.com/en/rest/releases/releases#list-releases)的最近 100 条。排除草稿、标签与预发布状态不符的记录、没有对应 Windows ZIP 或 SHA-256 文件的版本，按版本号选择高于当前版本的最高项。预览版切到稳定渠道不会降级。没有合格的版本与网络错误分别显示。

点击“查看发布页”会打开该仓库的固定标签页。请核对版本、来源与校验值后退出主机，解压到新目录再启动。原目录用于手动回退。不要在会话进行时切换版本。SHA-256 用于核对文件完整性，不能替代发行签名。更新程序不接收任意下载地址，不自动下载或执行文件。

## 维护者

1. 以 `version.properties` 记录产品版本和 Android 安装序号。版本格式为 `X.Y.Z` 或 `X.Y.Z-alpha.N`、`-beta.N`、`-rc.N`，数字不带多余前导零，预览序号从 1 开始。只在确定下一版时运行 `python scripts/version.py --bump 0.2.0-alpha.2`。该命令同步两个 Cargo 清单及锁文件，自动递增 Android versionCode，需要本地已有 Cargo 依赖。更新 [变更记录](../CHANGELOG.md) 并提交同一 PR。控制协议版本独立管理。
2. 使用 `python scripts/version.py` 检查一致性。用 `python scripts/version.py --tag v0.2.0-alpha.1` 核对当前候选标签。[Android 版本管理](https://developer.android.com/studio/publish/versioning)要求发布时使用递增的安装序号。需保留同一应用 ID 和发行签名的连续性，debug APK 不能代替正式更新包。
3. 从待发提交创建干净检出，运行下列本地检查。先安装 Python 3.11+、Gitleaks、Actionlint 和[主机工具链](../apps/host/README.md)。`--require-clean` 会拒绝尚未提交的工作树。准备阶段可去掉它，扫描内容会包含未忽略的新文件。

```powershell
python scripts/audit-source.py --require-clean
./scripts/package-host.ps1 -Candidate
$zip = (Get-ChildItem ./local/candidates/*/*.zip | Sort-Object LastWriteTime -Descending | Select-Object -First 1).FullName
./scripts/test.ps1 -Suite All -ProcessAudio -HostPackage $zip
```

默认回归只测试渠道选择与版本窗口，不联网查更新。另在桌面可交互、有 NVENC 和网络的测试机上运行 `python -X utf8 scripts/check_panel.py $zip --live`，从解压后的程序点击“检查更新”，确认能读取 GitHub。空渠道也应正常返回。仅在 PowerShell 加载程序集可能掩盖独立进程的 TLS 配置问题。

4. [Windows 候选工作流](../.github/workflows/candidate.yml)可由维护者手动运行。分支运行用于评审，标签运行还会检查标签与清单一致。工作流只生成候选文件，保留 14 天，不写 GitHub Releases。托管机器的构建检查不覆盖显卡和电视，发布前须在有 NVENC 的 Windows 主机复测实际候选文件。
5. 公开发行前核对源码许可、二进制第三方声明、签名、网络保护和真机验收。将已审核提交标记为 `v<version>`。在 GitHub 建立草稿，附变更记录、已知问题、已验证组合和回退步骤。上传经验证的 `sofaLink-<version>-windows-x64.zip` 与同名 `.zip.sha256`。预览版勾选 Pre-release。稳定版需要完整验收。公开前由维护者确认，已发布版本不覆盖文件，修复需递增版本。
6. Android 发行密钥与 Windows 签名未接入。当前仅提供内部开发包，不在 Actions 中收集或上传本机配置、私钥、配对状态、调试 APK 或原始日志。
