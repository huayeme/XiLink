# XiLink 设计经验与问题复查

按现象查找，也可在[中文文案](../i18n/zh-CN.json)中查找提示对应的键，再用键名搜索源码。文中的尺寸和时间是这版的设计取值，测试中的屏幕大小和数据量是复查样例。

| 遇到的现象 | 先查哪里 |
| --- | --- |
| 重选目录仍报错、路径自己变了、默认目录不对 | [01–08 保存目录](#保存目录) |
| 两处设置不一致、重启丢设置、配置写不进去 | [09–15 状态与配置](#状态与配置) |
| 错误被盖掉、弹了两次、重连后仍显示旧错误 | [16–20 通知与状态栏](#通知与状态栏) |
| 断线、重复发送、草稿丢失、发送按钮不可用 | [21–26 串口与发送](#串口与发送) |
| 文件不完整、数据积压、暂停或切格式后显示异常 | [27–34 自动保存与收发记录](#自动保存与收发记录) |
| 窗口太小、表单拉长、预览变形、切布局丢输入 | [35–41 窗口与控件](#窗口与控件) |
| 测试通过却漏问题、构建目录混乱、交付了旧版本 | [42–45 测试与交付](#测试与交付) |
| 长草稿拖动卡顿、操作别处也变慢、切换 HEX 卡顿 | [46 大数据量下的界面响应](#大数据量下的界面响应) |

**怎样复查**　条目末尾的英文短名链接到测试文件，也可作为 Cargo 测试过滤词。在仓库根目录运行下方命令，替换末尾的短名即可。确认至少一个测试实际运行，避免测试改名后把零匹配当成通过。

```powershell
cargo test --locked --workspace picking_the_same_directory
```

**怎样读这些记录**　“修复”记录已出现的问题。“取舍”记录讨论后保留的行为。“防回归”记录容易漏测的场景，有些功能早于本次整理。模块职责见[工程约束](../AGENTS.md)，完整检查见[回归测试](../README.md#回归测试)。

## 换个模块遇到类似问题

1. **谁有权改这个值？** 从写入位置往回查。页面可以保留未提交草稿，后台可以持有本次任务的快照，但生效值只能由所属模块修改。例见 09、11、27。
2. **什么变了，缓存却没变？** 固定输入文字，单独改变目录、发送格式、时间戳或窗口尺寸。分别检查旧成功和旧失败能否失效。例见 02、24、31、40。
3. **这条消息可以合并吗？** 只关心最新值的订阅者可以合并通知，再读取当前状态。发送排空、连接关闭等事件要按顺序交付。让界面暂时停止消费，再核对总量和事件顺序。例见 10、22、29。
4. **旧任务现在返回会怎样？** 先发起 A，再发起 B，让 A 最后完成。过期的目录校验应丢弃，已经发生的文件保存失败仍要归到 A 报告。例见 05、20、28。
5. **只显示十行，前后各处理了多少行？** 固定窗口和操作，增加屏幕外的数据。分别数格式化的行、交给绘制器的行和无障碍节点，再检查操作另一个控件时这些数字会不会跟着变大。例见 34、46。

## 保存目录

[目录编辑与后台检查](../src/modules/settings/directory.rs) · [目录选择器回调](../src/modules/settings.rs) · [配置校验](../src/core/config/store.rs)

### 01　重选同一路径仍提示“保存目录指向文件，请选择文件夹” · 修复

原先只比较路径字符串，文件夹恢复后仍会命中旧错误。每次主动选择都发起新检查，即使文字完全相同。复查时先让路径指向普通文件，再把文件移走、建成同名目录并重新选择，确认新目录生效。[`picking_the_same_directory`](../src/modules/settings/tests.rs)

### 02　预检通过，保存时路径却已失效 · 修复

输入时的检查只能解释当时的状态。编辑预览、离开输入框提交、切页或退出收尾分别校验。只有当前提交请求检查通过才能更新配置。分别测“有效变无效”和“无效变有效”，前者保留原配置，后者允许提交。[`committing_rechecks_both`](../src/modules/settings/directory.rs)

### 03　保存目录何时重新检查 · 取舍

进入自动保存页、切回该窗口或重新选择目录时检查路径，手动输入时等待 250 毫秒再预检。每次检查结束后线程退出，不持续监听上级目录。复查时把占用默认路径的文件移走，停留在页面时提示保持不变，切回窗口后消失。切页再返回时也应重新检查。[`visible_default_directory_warning`](../src/app/tests/workflows.rs)

### 04　提示“检查保存目录超时”后，旧结果迟到 · 修复

系统调用可能在界面超时后才返回。检查限时 2 秒，处理回复时再次核对期限。超时后保留错误提示。主动重选可发起新请求。复查时让超时任务迟到并返回成功，原配置应保持不变，再重选应能成功。[`pending_validation_never`](../src/modules/settings/directory.rs)

### 05　浏览窗口的旧选择盖掉了新输入 · 修复

选择器和路径校验是两次独立的异步操作。手输新值、恢复默认或结束这次编辑时，丢弃过期选择器的回复。另测 A 路径的检查晚于 B 返回，验证两处都只接受当前请求。[`a_late_picker_reply`](../src/modules/settings/tests.rs) · [`an_old_pending_result`](../src/modules/settings/directory.rs)

### 06　默认路径显示正常，实际检查的却是旧位置 · 修复

配置里的空串代表随程序走的 `data/`。界面保留逻辑位置，检查和开始记录时重新解析目录指向。用不同默认目标配合同一个空串，确认会重新校验。长路径可缩略显示，辅助功能应读到完整值，恢复默认后配置仍为空串。[`a_changed_default_target`](../src/modules/settings/directory.rs) · [`accessible_path_value`](../src/components/controls/fields.rs)

### 07　Windows 报“找不到路径”，仍然建不了目录 · 修复

例如 `C:\日志\今天` 中的“日志”可能是普通文件。Windows 也可能把子路径报告为不存在。向上检查最近存在的路径，确认它是目录。把上级文件换成目录后再试，检查可以通过，实际开始记录前不创建子目录。[`a_missing_subdirectory`](../src/modules/settings/directory.rs)

### 08　点关闭或直接退出，刚修好的路径没有保存 · 修复

编辑框可能仍有焦点，退出时也未必还有下一帧。切页、关设置、退出都要处理剩余草稿。界面异步等待，进程退出时限时等待。分别试“报错后修好直接关闭”和“输入后立即退出”，重启核对最终路径。[`closing_settings_retries`](../src/app/tests/workflows.rs) · [`unfinished_path_is_validated`](../src/app/tests/workflows.rs)

## 状态与配置

[配置唯一写入者](../src/core/config/store.rs) · [配置保存](../src/core/config/save.rs) · [退出顺序](../src/app.rs)

### 09　主界面和收发偏好互相覆盖 · 取舍

两处各存一份生效配置，回写整份旧副本就可能撤销另一处刚改的字段。统一通过 `ConfigStore` 的 `get()` 读取，通过 `apply(Change)` 提交具体修改。交替操作两个页面，检查两处控件、实际发送字节和重启后的值。[`alternating_edits_survive`](../src/app/tests/workflows.rs) · [`settings_change_a_live_session`](../src/app/tests/workflows.rs)

### 10　界面刷新了，保存模块却没收到变化 · 取舍

多个订阅者共用一个已读标记，最先读取的一方会替其他人清掉通知。刷新和写盘各自订阅，连续变化可合并，各自再读最新配置。用快慢两个订阅者交错读取，重复提交相同值时两边都不应收到更新。[`slow_and_fast_subscribers`](../src/core/config/store.rs)

### 11　改外观或选目录，其他开关跟着回退 · 防回归

恢复默认只能重置对应的字段。目录选择器只返回路径，等待期间改过的格式、保存开关和分段值必须保留。复查时在选择器返回前修改一项无关偏好，再连续恢复两次外观。[`picked_directory_preserves`](../src/modules/settings/tests.rs) · [`resetting_appearance_preserves`](../src/core/config/store.rs)

### 12　逐字输入无效数字，前半段却生效了 · 防回归

输入过程可能短暂形成合法数字。分段大小和时长保留编辑草稿，完成后只提交完整的正整数。分别逐字输入、整段粘贴小数和溢出值，检查提示、切页及重启后的原值。[`invalid_limits_typed`](../src/app/tests/workflows.rs) · [`invalid_limits_in_single`](../src/app/tests/workflows.rs)

### 13　重启后配置正确，却不能证明运行中保存成功 · 防回归

退出时补写会掩盖运行期间的故障。最后一次修改后等待 500 毫秒再写盘。保存失败时保留错误提示，下一次修改或退出时再保存。先在窗口仍打开时读取临时配置，再关闭、重启复查。[`main_edits_reach_the_dialog`](../src/app/tests/workflows.rs) · [`edits_debounce`](../src/core/config/save/tests.rs)

### 14　退出时旧写入盖过最后一次修改 · 防回归

退出前先完成编辑，再让保存模块独立检查最后一次变化。已有写入先完成，必要时再写最新快照。退出保存共用 2 秒期限，超时不再启动并发写入。分别模拟旧写入成功、失败和卡住。[`exit_serializes_older`](../src/core/config/save/tests.rs) · [`exit_timeout_never`](../src/core/config/save/tests.rs)

### 15　多开时改了时间戳，另一个窗口保存的追加 CRLF 却丢了 · 修复

文件锁只能让写入排队。取得锁后，读取最新文件，逐项合入本窗口相对上次成功保存的改动。首次保存以启动时的配置为准。只在成功后更新本窗口的比较基准，不能把其他窗口的值带进来，否则下次保存又会覆盖它们。同一项以最后一次成功保存为准。保留未知字段，原文件损坏或被移走时停止写入。复查两个窗口运行中交替修改、失败重试和退出补写。[`two_windows_save`](../src/app/tests/workflows.rs) · [`file_safety_windows_merge`](../src/core/config/tests.rs) · [`load_error_allows`](../src/app/tests.rs)

## 通知与状态栏

[消息合并](../src/core/events.rs) · [全局 Toast](../src/components/toast.rs) · [状态栏](../src/app.rs)

### 16　应该在页面里提示，还是弹 Toast · 取舍

看用户下一步要做什么。刚完成复制、刷新、开关串口，用全局 Toast 给一次反馈。需要用户改正的目录和数字，在对应字段旁指出原因。连接是否仍在通信、保存是否已经停止，由状态栏持续说明。让 Toast 消失后，检查用户能否判断当前状态。[`status_bar_is_readable`](../src/app/tests/workflows.rs) · [`invalid_segment_limits_explain`](../src/modules/settings/tests.rs)

### 17　后一条 Toast 覆盖前一条，多行提示短暂压住标题 · 取舍

保留一个全局提示区域，通常显示 3 秒，最后 0.5 秒淡出。先后到达的普通消息可以替换，常规错误先后到达时，后一条也可以覆盖前一条。多行提示暂时压住设置标题可以接受。复查重点是提示能按时消失，紧凑布局的常规短提示给顶部标签留出操作空间。[`latest_notification_replaces`](../src/components/toast.rs) · [`compact_settings_tabs_are_clear`](../src/app/tests/workflows.rs)

### 18　大量普通消息淹没错误 · 防回归

普通提示只留最新一条，已有错误时普通提示让位。两次界面读取之间出现多个错误时合并展示，超过两条保留首尾和总数，首尾相同则去重。用大量普通消息夹住一条错误，再测多条错误同时到达。[`a_burst_of_routine`](../src/core/events.rs) · [`an_error_burst`](../src/core/events.rs)

### 19　重新连接后，配置保存错误也被清掉 · 防回归

收发文件写入失败与配置写入失败可以共用一个展示区域，各自保留来源和过期时间。让两者同时出现，再成功重连，只撤下旧连接的保存提示。两种先后过期顺序都要测。[`simultaneous_capture_and_config`](../src/app/tests/workflows.rs) · [`two_error_sources`](../src/components/toast.rs)

### 20　快速重连后，上次保存失败漏报、重复报或算到新连接 · 修复

串口关闭时，旧文件可能还在写。每次连接持有自己的 `CaptureReport`，每个任务只发布一次最终结果。连接模块在同一轮界面更新里读取一次，已报告的结果不重播。旧任务收尾失败时标明此前串口，新连接的状态保持独立。分别让失败发生在重连前、重连后和处理完事件即将重连时。[`previous_capture_failure`](../src/modules/terminal/serial/tests.rs) · [`a_failure_seen_between`](../src/modules/terminal/serial/tests.rs) · [`a_delivered_failure`](../src/modules/terminal/serial/tests.rs)

## 串口与发送

[连接与工作线程](../src/modules/terminal/serial.rs) · [发送草稿](../src/modules/terminal/draft.rs)

### 21　刷新串口列表后选中了另一台设备 · 防回归

首次扫描只列出设备，由用户选择串口。手动刷新保留有效选择，通信期间不切换设备。模拟列表从 COM3、COM4 变成仅有 COM5，确认当前连接仍是 COM4，断开后清除失效选择，不擅自切到 COM5。[`port_scans_preserve`](../src/modules/terminal/tests/lifecycle.rs)

### 22　发送按钮点过了，设备究竟收到没有 · 取舍

Windows 串口线程等待收发事件、发送请求或关闭通知。请求入队、驱动接受字节、输出排空、设备应答是四件事。统计按驱动接受的字节计算，设备执行结果依协议应答判断。写入停滞或等待排空超时时，提示本次发送进度，保持串口打开。模拟部分写入、写入零字节和输出一直未排空，检查未误报成功、未重发，且可以继续收发。[`event_only_idle_port`](../src/modules/terminal/serial/tests.rs) · [`blocked_zero_and_undrained`](../src/modules/terminal/serial/tests.rs) · [`separate_sends_are_confirmed`](../src/modules/terminal/serial/tests.rs)

### 23　断线时旧草稿覆盖了正在输入的新指令 · 防回归

发送时按当前格式生成待发字节，编辑器只跟踪发送进度和总字节数。发送 A 后改写为 B 或清空输入，再模拟断线。检查中断提示中的字节数，确认输入框和发送设置保持用户最后的选择，且没有自动重发。[`interrupted_send_reports`](../src/modules/terminal/serial/tests.rs) · [`interruption_keeps_current_input`](../src/modules/terminal/tests/interactions.rs)

### 24　换了发送格式，按钮仍按旧规则判断 · 防回归

文本和发送格式都会影响校验结果。修改输入内容并切换 UTF-8 和 HEX，检查提示和实际发送字节。负载上限为 256 KiB，不含自动追加的 CRLF。HEX 输入文本另限 1 MiB。边界要测恰好达到上限、多一个字节、改短后恢复。[`draft_validation_tracks`](../src/modules/terminal/draft.rs) · [`one_byte_over_the_utf8`](../src/app/tests/workflows.rs)

### 25　输入法候选字或重复按键触发发送 · 防回归

`Ctrl + Enter` 只在发送框有焦点、输入法已确认且非按键重复时生效。测试输入法确认一段文字后立即开始下一段，点击外部取消组合时保留已确认内容。[`ctrl_enter_requires`](../src/modules/terminal/tests/interactions.rs) · [`composing_text_is_never`](../src/modules/terminal/tests/interactions.rs) · [`confirmed_text_survives`](../src/modules/terminal/tests/interactions.rs)

### 26　打开设置或拖动透明窗口时，后台数据怎么办 · 取舍

设置遮罩应隔离底层输入，窗口临时透明只影响可见内容。模拟打开设置后仍有发往底层编辑器的输入，再让窗口隐藏期间持续收数。检查草稿未被改动，恢复可见时能看到最新记录。[`settings_overlay_blocks`](../src/modules/terminal/tests/interactions.rs) · [`transparent_frame_keeps`](../src/modules/terminal/tests.rs)

## 自动保存与收发记录

[自动保存](../src/core/capture.rs) · [历史与刷新](../src/modules/terminal/records.rs) · [记录解析](../src/modules/terminal_log.rs)

### 27　更改自动保存选项后，当前连接仍按原设置写入 · 取舍

每次打开串口时取得本次保存参数，已在写入的文件沿用该快照。显示格式和时间戳则可以即时变化。连接期间换目录或保存模式，检查本次文件不混写，重连后使用新设置。[`updated_capture_options_take_effect`](../src/app/tests.rs)

### 28　硬盘卡住，提示“等待保存队列写完超时” · 修复

停止接收保存数据后，排空有独立的 3 秒期限。超时要报告失败，未完成的段可保留为 `.partial`。阻塞中的系统写入可能晚返回，不能推翻已发布的失败。用模拟阻塞写入确认会话能结束，首个最终结果只唤醒一次。[`drain_timeout_releases`](../src/core/capture/tests.rs) · [`the_first_final_result`](../src/core/capture/tests.rs)

### 29　显示遗漏与“保存队列已满”有什么区别 · 取舍

显示入队受 5,000 项和 256 KiB 数据量限制，过载时合并遗漏计数，保留精确总量和关键控制事件。保存队列上限为 512 批，满时明确报告保存失败，串口仍能接收。模拟 10 万个单字节包后立即关闭，检查收到 10 万字节、显示遗漏 95,000 字节、关闭事件到达。[`tiny_packet_overload`](../src/modules/terminal/tests/stress.rs) · [`stalled_capture_queue`](../src/core/capture/tests.rs)

### 30　暂停、复制、清空与磁盘记录互相影响 · 防回归

显示和文件写入各自消费收发数据。暂停冻结当前画面，复制使用可见记录快照。清空时同时重置统计与遗漏数，保留已写文件。测试中模拟暂停期间的收发，确认清空界面后日志仍保留完整记录。[`pause_copy_resume`](../src/modules/terminal/tests/interactions.rs) · [`pausing_and_clearing`](../src/modules/terminal/serial/tests.rs) · [`clearing_after_overload`](../src/modules/terminal/tests.rs)

### 31　没有新数据，切换格式无效或最后一包不显示 · 防回归

渲染缓存还依赖显示格式和时间戳，变化后从保留的原始记录重建。超过 256 行时，连续数据刷新按 40 毫秒间隔节流，提前返回要安排下一次刷新。让最后一包在上次刷新 10 毫秒后到达，此后停发，检查约 30 毫秒后的刷新已安排。[`switching_format_and_timestamp`](../src/modules/terminal/tests/stress.rs) · [`large_history_schedules`](../src/modules/terminal/tests/stress.rs)

### 32　日志把两次发送拼成一个字符 · 防回归

驱动分次写入同一条指令时要保留发送边界。一次发送或连续读取中拆开的 UTF-8 字符可以续接，独立发送、断线重连和分段边界不能串起来。用同一组字节分别做一次分块写和两次独立发送，比较日志。[`split_utf8_stays`](../src/core/capture/tests.rs) · [`two_separate_sends`](../src/core/capture/tests.rs) · [`open_close_and_reopen`](../src/modules/terminal/tests/lifecycle.rs)

### 33　收发日志分段与同名文件保护 · 防回归

收发共用一份日志。按编码后的字节数和首条记录起算的时长分段，检查边界处的 UTF-8 残留字节。模拟已有同名临时文件，以及写入期间出现同名日志的情况，确认原文件保留，新日志另存。[`capture_rotates_at_the_encoded_byte_limit`](../src/core/capture/tests.rs) · [`configured_minutes_rotate`](../src/core/capture/tests.rs) · [`existing_partial_is_never_reused`](../src/core/capture/tests.rs) · [`log_only_finishing_never_overwrites`](../src/core/capture/tests.rs)

### 34　看起来流畅，却不能证明缓存和渲染有上限 · 防回归

用可重复的数字验收。持续接收 32 MiB 后，统计准确且历史仅留最近 5,000 包。20,000 行记录在 640 × 220 测试窗口中，每帧格式化少于 32 行。满负载 HEX 草稿滚动时只为可见区域及少量缓冲行绘制，跨不可见行复制仍须逐字一致。[`a_sustained_stream`](../src/modules/terminal/tests/stress.rs) · [`large_history_only_formats`](../src/components/controls/data/tests.rs) · [`full_size_hex_draft`](../src/components/controls/data/tests.rs) · [`selection_across_unpainted`](../src/components/controls/data/draft/tests.rs)

## 窗口与控件

[主窗口](../src/components/window/native.rs) · [设置窗口](../src/components/controls/navigation.rs) · [工作台分栏](../src/modules/terminal.rs)

### 35　同为 4K 屏，默认窗口大小看起来不一样 · 取舍

先扣除任务栏等占用，再按系统缩放换算逻辑工作区。主窗口可见区域以 1280 × 800 为基准，大屏参考半屏宽，以 80 × 50 为步长保持 16∶10，受最小尺寸和可用空间约束。普通窗口两侧阴影各占 16，测量外框时要计入。

| 物理工作区 | 缩放 | 预期可见区域（逻辑尺寸） |
| --- | --- | --- |
| 1920 × 1032 | 100% | 1280 × 800 |
| 3840 × 2064 | 200% | 1280 × 800 |
| 3840 × 2112 | 100% | 1920 × 1200 |
| 1920 × 1020 | 125% | 1200 × 750 |
| 1080 × 1872 | 100% | 1040 × 650 |

复查时把相同分辨率不同缩放、不同分辨率相同逻辑面积分开测。[`startup_uses_round`](../src/components/window/native.rs) · [`startup_respects_available`](../src/components/window/native.rs)

### 36　放大设置后控件被拉长，只居中正文又显得空 · 修复

固定小窗在最大化时偏小。随主窗放大后，表单和卡片过宽。只给正文限宽再居中，又拉开了导航与正文的距离。最终采用**整体弹窗居中，外框限宽，正文紧邻导航**。主窗可见区为 1280 × 800 时，设置为 800 × 510，常规下限 760 × 500，上限 960 × 600。空间不足时允许进一步缩小。

「常规与外观」的卡片越宽，按比例计算的高度越大。800 点宽时，500 点高的窗口只留给正文 418 点，实际需要 418.4 至 420.5 点，导致打开就出现滚动条。保留 16∶10 卡片和原有留白，按[设置窗口尺寸规则](spacing.md)给正文留足高度。[滚动回归测试](../src/app/tests/workflows.rs)

保持设置打开，依次最大化、缩小、还原。额外测 2560 × 720 的超宽矮窗口，设置应为 860 × 540，避免只按宽度放大。[`settings_dialog_resizes`](../src/modules/settings/tests.rs)

### 37　大屏下串口下拉框、波特率和打开按钮特别长 · 修复

左栏若只占固定比例，会把额外宽度分给短字段。保留默认 25% 的分栏比例，左栏上限为 360，更多空间留给记录和发送区。把窗口宽度从 2560 改到 3840 再缩小，检查波特率框宽度不超过 250，拖动分隔条也受约束。[`wide_window_gives_extra`](../src/app/tests/workflows.rs) · [`splitter_drags_clamp`](../src/components/three_panel/tests.rs)

### 38　浅色和深色预览变成横条 · 修复

固定高度配合可变宽度会扭曲预览。两张卡片等宽，各自按 16∶10 计算高度，两侧与下方表单对齐。大、中、小窗口都要检查卡片比例、导航间距及下方恢复默认按钮的位置。[`wide_window_keeps_both`](../src/app/tests/workflows.rs)

### 39　保存目录很长，浏览和恢复默认按钮被挤走 · 防回归

先为操作按钮和间距留宽，路径框使用余量。窄到放不下时允许换行。宽屏下检查字段与开关在同一列。长路径仅在失焦且被截短时显示完整路径提示，编辑时不要盖住文本。[`wide_window_keeps_the_directory`](../src/app/tests/workflows.rs) · [`path_tooltip_only`](../src/components/controls/fields.rs)

### 40　临界宽度切换导航，当前页和输入消失 · 防回归

以设置弹窗自身的逻辑宽度判断。小于 720 用顶部标签，达到 720 用双栏。两种布局共享当前页与编辑草稿，正文滚动时导航仍可操作。按测试窗口宽度 792 → 791 → 640 → 1312 来回切换，保留选中页、开关和分段输入。[`settings_tabs_keep`](../src/app/tests/workflows.rs) · [`compact_tabs_stay`](../src/components/controls/navigation/tests.rs)

### 41　控件外观统一了，键盘和辅助功能却不一致 · 取舍

组件负责控件行为、绘制和可访问值，业务层处理布局、输入事件和状态。先在 [xilink_ui](../src/components/controls.rs) 实现缺失能力并补测试，再由业务层调用。复查焦点、键盘输入、辅助功能读值和禁用状态，同时跑 [Clippy 规则](../clippy.toml)。[`capture_fields_expose`](../src/app/tests/workflows.rs) · [`send_button_rejects_invalid`](../src/modules/terminal/tests/interactions.rs)

## 测试与交付

[工程约束](../AGENTS.md) · [工作区检查和发布流程](../.github/workflows/rust.yml)

### 42　单个模块通过，连起来却不生效 · 防回归

先写能在旧代码上失败的用例。跨页面问题在[整窗测试](../src/app/tests/workflows.rs)中走真实事件循环，分别核对控件、模拟设备收到的字节、窗口打开时的临时文件和重启后的结果。异步测试等明确结果并设截止时间。禁止借用用户设备、配置、日志或收发目录。[`main_edits_reach_the_dialog`](../src/app/tests/workflows.rs) · [`settings_change_a_live_session`](../src/app/tests/workflows.rs)

### 43　根目录的 target 多出工具链、平台或试验目录 · 取舍

项目 `target/` 下的一级子目录只允许 `debug/` 和 `release/`。交叉编译或临时验证用项目外的系统临时目录。下例只对这次命令改输出位置，最后一行检查项目目录。

```powershell
$buildDir = Join-Path ([IO.Path]::GetTempPath()) ("xilink-" + [guid]::NewGuid())
cargo test --locked --workspace --target-dir $buildDir
Get-ChildItem -LiteralPath ./target -Directory -Name
```

### 44　改完代码，测试人员运行的仍是旧版本 · 防回归

改代码前核对 `git status --short --branch`，先提交已有改动，确认工作区干净。交付前按 [README 的回归流程](../README.md#回归测试)检查应用和组件库，再单独[编译发布版](../README.md#从源码构建)。Release 测试通过也要确认应用可执行文件已更新。使用外部构建目录时，核对实际产物和交付路径。打包后对比压缩包内外程序的 SHA-256，确认包含许可文件，排除个人配置、日志和收发数据。

### 45　自动化通过，仍需区分模拟结果和实机结果 · 取舍

离屏界面能验证布局坐标与事件，模拟串口能验证顺序和数据完整性。以下实机项目单独记录结果，尚未验证的项目保持待验。

- **Windows 串口**　用回环设备验证驱动、拔插、快速重连、持续收发和实际 CPU、内存占用。
- **系统目录选择器**　在专用测试目录重选同一路径，模拟失效与恢复，核对取消、重试和重新启动后的目录。
- **多屏与窗口**　在不同缩放的显示器之间移动窗口，检查最大化、还原、设置导航和拖动透明效果。

## 大数据量下的界面响应

### 46　长草稿让整个窗口变慢 · 修复

拖动左栏会让整个工作台重绘。原先只检查了排版缓存和可见文字，漏掉了 egui 0.38 在启用 AccessKit 时为每行生成的文字节点和字符位置。旧版实测中，草稿排成 15,841 行，拖动改变宽度的 33 帧平均 CPU 耗时 79.7 毫秒，其中排版仅占 0.44 毫秒。仅固定换行宽度仍然卡顿。

**先确认谁在接收输入。** 窗口里的事件会被多个控件看到。给发送框保留 9,000 行草稿，再修改波特率和设置页的分段大小。此前两次输入分别生成 9,096 和 9,154 个节点，按焦点和事件目标分派后为 95 和 153 个。长草稿在非编辑帧保留完整可访问值，只提交可见行和边界缓冲行绘制。实际编辑、输入法组合和发给该框的辅助操作仍由完整编辑器处理。复查滚动后选区、输入法定位和跨屏复制。[整窗输入测试](../src/app/tests/workflows.rs) · [发送框测试](../src/components/controls/data/tests.rs) · [混排选区测试](../src/components/controls/data/draft/tests.rs)

**再检查绘制之前的工作。** 收发记录早已按可见行绘制，切换 HEX 却会提前生成所有行的字符串。将 16 MiB 无换行数据按每次 4 KiB 送入，文本模式保留一整行，切换至 HEX 显示 4,096 行。读取其中 10 行时只转换这 10 行。长行按视口排版，复制时保留整行。复制全部记录时仍读取全部保留行，暂停和淘汰遵循原来的快照规则。[记录格式化测试](../src/modules/terminal_log.rs) · [历史容量与统计测试](../src/modules/terminal/tests/stress.rs)

## 后续记录

同一现象再次出现时，先查旧条目和现有测试。结论改变时保留原来踩坑的条件，补充日期、提交和新验证结果。新问题按“触发动作 → 可见现象 → 原因 → 处理或保留理由 → 复查方法”记录。涉及异步任务时注明谁持有状态、何时结果失效、超时后谁负责收尾。
