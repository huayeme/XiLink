# XiLink

XiLink 是一款用于 Windows x64 的便携式串口调试工具，支持 UTF-8 文本和十六进制数据收发、时间戳显示、收发统计及日志保存。

## 下载与运行

从 [GitHub Releases](https://github.com/huayeme/XiLink/releases/latest) 下载文件名以 `Windows-x86_64.zip` 结尾的压缩包，解压到可写目录，运行 `XiLink.exe`。无需安装。

### 软件更新

启动时，XiLink 在后台向 [GitHub Releases](https://github.com/huayeme/XiLink/releases/latest) 查询最新正式版。获取失败后，每隔 3 秒重试一次，最多重试 3 次。发现新版时，设置图标显示红点，不弹窗，也不自动下载。

1. 打开「设置 → 关于」，查看当前版本、新版版本号和更新内容。点击「检查更新」可以立即再查一次。
2. 点击「下载更新」。下载完成后，可以继续使用或退出，下次用同一 Windows 账户打开仍能使用已校验的更新包。
3. 关闭串口和同一份程序的其他窗口，等待收发和保存结束。需要保留的草稿和界面记录请先自行复制。点击「重启并更新」后，XiLink 直接重启，不再二次确认。

更新时仅替换程序文件，保留配置、运行日志和收发数据。下载和重启前均核对 [发布附件的 SHA-256](https://docs.github.com/en/rest/releases/assets#get-a-release-asset)，校验失败可重新下载。替换或启动新进程失败时尝试恢复旧程序。新版启动后清除对应的红点。

## 基本用法

1. 连接设备，XiLink 会自动选中首个可用 COM 端口，也可在「串口设置」中切换。若未列出设备，点击「刷新串口」。
2. 按设备要求设置通信参数，点击「打开串口」。默认参数为 115200 波特、8 位数据位、无校验、1 位停止位（8N1）。
3. 在「数据发送」中输入指令，点击「发送」或按 `Ctrl+Enter`。在「收发记录」中查看设备响应。
4. 通信结束或需要修改串口参数时，点击「关闭串口」。

### 传输统计

左栏的接收和发送各显示累计量与实时速率。速率每 500 毫秒刷新一次，统计最近 1 秒读取或写入串口驱动的字节数。暂停显示不影响统计。清空记录会重置累计量，断开串口会将速率归零。

底栏左侧显示本次连接时长，右侧每秒刷新当前 XiLink 进程的 [CPU 占用](https://learn.microsoft.com/zh-cn/windows/win32/api/processthreadsapi/nf-processthreadsapi-getprocesstimes)（按全部逻辑处理器折算）和[内存工作集](https://learn.microsoft.com/zh-cn/windows/win32/api/psapi/ns-psapi-process_memory_counters)。自动保存或配置写入失败时，悬停在底栏的错误提示上可查看原因。

### 流控与控制线

默认无流控，DTR 和 RTS 均关闭。在「串口设置」中选择流控方式并设置控制线，打开串口时生效。

| 流控方式 | 收发控制 | DTR | RTS |
| --- | --- | --- | --- |
| 无流控 | 不使用流控信号 | 手动 | 手动 |
| 硬件流控 | RTS/CTS | 手动 | 驱动自动控制 |
| 软件流控 | XON/XOFF（0x11、0x13） | 手动 | 手动 |

从硬件流控切回其他模式时，RTS 恢复上次的手动选择。

### 数据格式

发送格式与接收格式可分别设置。下表以发送 `AT` 指令为例，列出不同输入对应的字节序列。

| 发送格式 | 输入内容 | 追加 CRLF | 发送字节（HEX） |
| --- | --- | --- | --- |
| UTF-8 | `AT` | 否 | `41 54` |
| UTF-8 | `AT` | 是 | `41 54 0D 0A` |
| HEX | `41 54 0D 0A` | 否 | `41 54 0D 0A` |

HEX 每两位表示一个字节。`4154` 和 `41 54` 都可以发送。空格、制表符和换行只能分隔完整字节。输入 `4 1` 时，XiLink 会保留原文并提示错误，禁止发送。

粘贴到发送框的文本会保留原有的 CR、LF 和 CRLF。勾选「追加 CRLF」后，即使原文已有换行，也会在整段数据末尾再追加一次 CRLF。

单次发送上限为 256 KiB，按 UTF-8 编码或 HEX 解码后的字节数计算，自动追加的 CRLF 除外。发送统计按串口驱动已接受的字节数计算，设备是否收到指令需根据应答判断。发送超时时，XiLink 会提示已接受的字节数，保持串口打开，不自动重发。

### 自动保存

在「设置 → 自动保存」中开启「保存收发日志（UTF-8）」。此选项默认关闭，变更在下次打开串口时生效。连接期间关闭此选项，当前连接仍会记录到串口关闭为止。

每次连接使用独立目录。接收（RX）和发送（TX）按时间顺序写入同一份日志，每行包含时间、方向和内容。暂停显示或清空界面记录不会中断通信和文件写入。

默认按 30 分钟或 64 MiB 分段，先到者为准。每段以首条记录的本地时间命名，精确到毫秒，例如 `20261220_143052_137.log`。重名时追加序号，保留已有文件。写入中的文件带有 `.partial` 后缀，正常写完后移除该后缀。

### 运行日志

「设置 → 常规与外观 → 保存运行日志」默认关闭。开启后，程序在 `logs/` 中记录运行和错误信息。关闭后立即停止记录，已有日志会保留。XiLink 不会自动清理日志。

## 本地文件

以下路径均相对于 `XiLink.exe` 所在目录。

| 路径 | 用途 |
| --- | --- |
| `xilink.json` | 外观、运行日志开关、收发偏好和自动保存设置 |
| `xilink.json.lock` | 多个实例写入配置时使用的锁文件 |
| `.xilink-update/` | 更新信息、已下载的压缩包和替换期间的旧程序备份 |
| `logs/` | 程序运行日志 |
| `data/` | 默认收发记录目录，可在设置中更改 |

每个窗口独立运行，修改设置不会改变其他已打开窗口的状态。停止修改约半秒后，XiLink 自动保存本窗口改动的设置，正常退出时会补存未完成的修改。多个窗口修改不同项时各自保留，修改同一项时以最后一次成功保存的值为准。新窗口会读取已保存的设置。

保存时保留当前版本未识别的字段。如果原配置文件被移走或损坏，XiLink 会提示保存失败。

串口号、通信参数和发送草稿仅在本次运行期间保留。收发日志以明文保存，分享前请检查其中的敏感信息。

## 从源码构建

在 Windows x64 上安装 [Rustup](https://rustup.rs/)。使用 MSVC 工具链时，还需安装 Visual Studio 生成工具中的「使用 C++ 的桌面开发」工作负载和 Windows SDK。

在仓库根目录运行以下 PowerShell 命令。Rust 版本由 [rust-toolchain.toml](rust-toolchain.toml) 指定。

```powershell
$env:CARGO_TARGET_DIR = Join-Path $env:TEMP "xilink-build"
cargo build --locked --release --bin XiLink
```

可执行文件位于 `$env:CARGO_TARGET_DIR\release\XiLink.exe`。界面文案来自 [i18n/zh-CN.json](i18n/zh-CN.json)，与字体、图标一同编入程序。

发布前审核 [更新日志](RELEASE_NOTES.md)。发布工作流会将对应标签下的日志用作 GitHub Release 正文，供「关于」页展示。

## 回归测试

```powershell
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo test --locked --workspace --release
```

可用 `cargo test --locked --bin XiLink file_safety` 单独运行文件保护测试。测试会对比操作前后的目录结构、文件内容、修改时间和只读属性，检查是否出现未预期的新增、删除或改写。

自动化测试使用模拟串口和独立的临时目录。串口热插拔、持续收发和多显示器缩放需在 Windows 实机验证。

## 许可证

XiLink 采用 [Apache License 2.0](LICENSE) 许可。字体与图标的来源及许可见[第三方资源说明](THIRD_PARTY_NOTICES.md)。
