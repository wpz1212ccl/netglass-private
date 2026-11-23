# NetGlass v1.1 实现报告

| 项 | 值 |
|---|---|
| 分支 | `feat/v1.1-trust-and-usability` |
| HEAD | `14685c7` fix(v1.1): address confirmed review findings |
| 基线 | `40d1a58` style: rustfmt baseline for the native crate |
| 报告日期 | 2026-11-23 |
| 运行环境 | Windows 11 build 26300 x64；本机构建与运行 release 二进制 |
| 证据口径 | 只把本次会话实际执行的命令、读到的代码行、工作流登记数据当作证据；未执行的桌面操作一律标“未验证”。 |

状态口径：

- **完成**：代码路径存在，且有自动化测试覆盖；不等于真机验收。
- **部分**：有明确功能缺口、未接线，或与 spec 字面不符。
- **未完成**：整节缺失。

## 1. 结论摘要

v1.1 的主干是可信的：快照归约器、加速器/出口/Wi-Fi 优先级表、系统事实采集、配置 v2、托盘控制面、显示器几何与手势判定都已在 HEAD 落地，整包 296 条测试、`fmt --check`、`clippy -D warnings` 全绿；离屏对比度审计与三项绘制/探针预算均达到 spec 目标。按本报告口径，17 节中 8 节完成、9 节部分、0 节整节未完成，Testing Decisions 为部分。

没做到的部分同样明确：卡片 scrim 与“自动主题跟随系统”只有代码没有运行时接线；`hosts 修复`动作未实现；自启动场景的托盘重试在 60 次后放弃；出口切换那一拍仍显示 `0.0`；默认路由未知被说成“无默认路由”；本机因缺少 `rc.exe` 未嵌入 VERSIONINFO；发布产物的 checksum/版本流程不在仓库里。

所有 13 项桌面手工验收（Explorer 重启、登录自启、TUN、双屏、F11/D3D、200% 连点、拖动、深色壁纸、SOCKS5/8888/hosts、托盘 50 ms/100 次、60 秒空闲）本次均未执行，统一记为未验证，不能据此宣称通过。

## 2. 逐条 spec 覆盖表

| 节 | 状态 | 证据（commit / 文件:行 / 命令输出） | 未完成原因 |
|---|---|---|---|
| §1 唯一的新测试缝：快照归约器 | 完成 | `ebc52f0`；`native/src/view.rs:297` 为 `reduce(&ViewState, &SystemFacts, Instant)`，`view.rs:243` 定义 `ViewState`；`docs/adr/0006-state-reducer-and-config-v2.md` 记录唯一测试缝；`cargo test` 中 `view::tests` 32 条全部通过 | — |
| §2 `SystemFacts` 契约 | 部分 | `native/src/facts.rs:369` 定义 `SystemFacts`，`facts.rs:414-423` 由 `FactsSampler::sample` 填充；`view.rs:35` 新增 `AcceleratorState::Unknown`，`view.rs:422-427` 未知事实落“未知”；`view.rs:1113-1140` 的未知事实测试通过 | 出口事实仍缺 `Unknown`：`view.rs:72-82` 的 `EgressState` 没有 Unknown 变体，`view.rs:574-575` 把 `RouteFacts::Unknown` 与 `Absent` 一并判成 `NoRoute`；`view.rs:1541-1547` 的单测也断言 Unknown→NoRoute。与 §2 “缺失 → Unknown，不猜‘无网络’”有偏差 |
| §3 状态优先级表（唯一真相） | 完成 | `view.rs:380-429` 按 1–10 行顺序实现并追加 Unknown 兜底；`view.rs:39-69` 只让 `Accelerating`/`ProxyOk` 用橙/绿；`view.rs:400-407` 用 `FAILURES_FOR_BLOCKED` 与 `probe_fresh`；`view.rs:417-420` 的 Stale 改为“有监听且探测不新鲜”；`view.rs:431-440` 六类失败原因文案；32 条 view 测试覆盖表行与优先级 | —（备注：一次新失败但未满 3 次会落第 10 行 `Off`/“未启用”，这是表内行为，不是表外妥协） |
| §4 出口识别与采样 | 部分 | `netmon.rs:598-608` 候选只保留 `link.up` 的接口；`view.rs:484-486` 默认路由同时要求 `link_up != Some(false)`；LUID 身份与切换重置见 `view.rs:531-543`；IPv6 事实见 `netmon.rs:650-718`，详情“仅 IPv6”见 `main.rs:1320-1321` | 切换那一拍把速率写成 `(0.0, 0.0)`（`view.rs:519-523`），同拍 `Switching` 不在 `view.rs:590` 的空态分支里，直接消费该速率并显示 `0.0`，而不是 spec §4 第 4 行要求的“新出口速率”；默认路由 Unknown 仍落 `NoRoute`（同 spec §2） |
| §5 连通性与 Wi-Fi | 完成 | `connectivity.rs:44-46` 走 NLM `GetConnectivity`；`wifi.rs:16` 定义 10 秒刷新上限，`wifi.rs:68` 注册 `WlanRegisterNotification`；`view.rs:319-337` 六态互斥、查询失败落 Unknown；`cargo test` 中 connectivity 4 条、wifi 4 条、view 的 Wi-Fi 用例通过 | — |
| §6 代理与加速器事实 | 部分 | `probe.rs:249` 用 `GetExtendedTcpTable` 读监听表；`probe.rs:326-360` 先 HTTP CONNECT 后 SOCKS5；`probe.rs:617-638` `hosts_active() -> Option<bool>`；`probe.rs:775-805` 组装 `ProxyFacts`，`probe.rs:798-801` 走 2 秒进程缓存；`probe.rs:809-825` 读注册表 `ProxyEnable`/`ProxyServer`/`AutoConfigURL` | “修复 hosts”动作未实现：`grep -rn "repair_hosts" native/src` 与 `grep -rn "修复 hosts" native/src` 均无命中。spec §6 要求备份原文件、只移除 Steam++ 块、需要用户确认；该项缺失，且没有替代入口 |
| §7 探测策略 | 完成 | `probe.rs:1013-1027` 关闭/电池/计量/无路径四类暂停；`probe.rs:1045-1076` `ProbeEngine::decision`/`mark_done`；`probe.rs:1038-1042` 30 秒±5 秒抖动；`main.rs:3344-3377` 仅可见时探测且直连默认关；`view.rs:366-378` 与 `view.rs:442-481` 输出暂停原因；`probe.rs` 19 条测试通过 | — |
| §8 岛的材质与位置 | 部分 | `island.rs:198-237` 双主题高对比调色板；`card.rs:225-235` `scrim_for_backdrop`；`geometry.rs:239-300` 顶部居中躲让与右下兜底；`main.rs:2064-2081` 把每种加速器状态映射到颜色；`--contrast` 8 行全 PASS | `set_backdrop`（`render.rs:554-557`）与 `set_dot_mark`（`render.rs:550-552`）在 `main.rs` 没有任何调用（grep 零命中）：运行时卡片不采样背景、不加 scrim，岛不显式设形状标记（形状靠 `render.rs:2056-2059` 从 RGB 回退，仍可用）。另外 `main.rs:1534-1538` 固定传 `SystemTheme::Unknown`，Auto 主题恒为浅色，不能跟随系统深色 |
| §9 几何、显示器与持久化 | 完成 | `geometry.rs:76` `Displays`、`120-131` `Placement`、`161` `resolve`、`184-190` 夹取/12 DIP 吸附；`main.rs:1765-1788` 卡片拖动落盘、`1839-1879` 显示器变化重夹并落盘、`2630-2646`/`2853` 的 DPI 与 `WM_DISPLAYCHANGE` 入口；`cargo test` 中 geometry 23 条通过 | —（真机双屏/混合 DPI 未验证，见本报告第 4 节） |
| §10 托盘控制面 | 部分 | `tray.rs:73-101` `add`/`added`/`menu_owner`，`tray.rs:120-150` `on_taskbar_created`，`tray.rs:239` 消息名；`tray.rs:168-229` 2/4/8/16 秒退避；`main.rs:2568-2574` 分发 `TaskbarCreated`；`main.rs:2618-2620` 兜底热键；`menu.rs:19,54,75,241` 菜单项与动作 | 自启动场景不是“重试到成功”：`tray.rs:48` 固定 `AUTOSTART_ATTEMPTS = 60`，`retry_delay_ms` 到上限返回 `None`（`tray.rs:168-178`），循环随后记录 `gave up` 并退出（`tray.rs:225`）。按 2+4+8+16+56×16 秒计算约 15.4 分钟后放弃，直接违反 spec §10 |
| §11 手势与点击 | 完成 | `input.rs:74` 400 ms 拖动阈值，`87-95` 从 `SM_CXDRAG`/`SM_CYDRAG`/`GetDoubleClickTime` 换算，`150-190` `GestureState`，`219-260` `HoverGate` 120 ms 意图延迟；`main.rs:2773-2783` `WM_CAPTURECHANGED`，`2847-2880` 卡片右键菜单，`1724-1735` 首次手势提示；`cargo test` 中 input 18 条通过 | — |
| §12 配置 v2 | 完成 | `config.rs:9` `VERSION = 2`；`config.rs:405-500` 加载与 v1→v2 迁移；`config.rs:332-391` 同目录临时文件 + rename 原子写；`config.rs:580-666` 字段解码/写回并保留未知字段；`docs/adr/0006` 记录 JSON 库豁免；config 16 条测试通过 | —（备注：`config.rs:462-472` 的 `is_legacy` 在“v1 文件混入任意 v2 键”时会跳过迁移，落盘又删除根 `x`/`y`（`config.rs:626-627`），属窄边界，已列入风险） |
| §13 可观测性与版本 | 部分 | `obs.rs:41-62` 在配置目录建 `logs/`，`obs.rs:82-98` 分级日志与 panic hook，`obs.rs:163-197` 1 MB 滚动与 7 天清理；`main.rs:3209-3210` 初始化；`main.rs:1146-1149` 探测状态变化落日志；`build.rs:15-36` 注入构建提交并尝试嵌入 VERSIONINFO | 本机 `cargo build --release` 输出 `versioninfo: rc.exe not found in the Windows SDK or PATH; VERSIONINFO not embedded`，`NETGLASS_VERSIONINFO=0`；spec §13 要求 exe 嵌入 VERSIONINFO，本机未做到。CI 的 windows-latest 是否自带 rc.exe 未验证 |
| §14 设置面 | 部分 | `menu.rs:19` 五种锚点、`menu.rs:54` 三种主题、`menu.rs:75` 动作枚举、`menu.rs:241` 菜单组装；`main.rs:1441-1453` 动作分发、`1460-1519` 固定展开/主题/探测开关、`1634-1666` 自启与菜单状态 | “主题：自动”名不副实：`main.rs:1534-1538` 固定用 `SystemTheme::Unknown` 调 `IslandTheme::from_choice`，`facts.rs:414-422` 的采样从不写 `env.theme`，所以 Auto 永远解析为 Light；系统深色下不会自动切深色岛 |
| §15 性能与资源边界 | 部分 | `--bench` 本次实测 proxy_state 0.476 ms/call、岛 paint+present 0.071 ms/frame、卡片 paint 1.738 ms/frame；`main.rs:3384-3391` 置顶重申改为 10 秒且仅可见时；`main.rs:3319-3338` 隐藏时继续采样；`main.rs:3348-3375` 隐藏时不探测 | 绘制与探针预算达标；“60 秒空闲 CPU/内存”和“常驻内存不超过基线 +10%”没有测量数据，`--bench` 只有瞬时 WorkingSet（8.2→29.0 MB），不能替代 60 秒空闲验收 |
| §16 约束与不改变的东西 | 完成 | `card.rs:31` `CARD_H = 200`、`card.rs:373` 320×200 squircle；`main.rs:3336` 1 秒采样；`main.rs:4` release 使用 `windows_subsystem = "windows"`；`probe.rs:824` 只读 `ProxyServer`，未写系统代理；`Cargo.toml` 新增的依赖只有 `serde`/`serde_json`（另加 windows features，ADR 0006 豁免）；在 `native/`、`.github/`、`README.md` 分别执行 `grep -rn "requireAdministrator"` 与 `grep -rn "runas"`，均无命中 | — |
| §17 工程质量门禁 | 部分 | `.github/workflows/ci.yml:1-23` 在 windows-latest 的 `native/` 跑 fmt/clippy/test；本次 `cargo fmt --check` exit 0、`cargo clippy --all-targets -- -D warnings` exit 0、`cargo test` 296 passed；README、LICENSE、`native/assets/INTER-OFL.txt`、ADR 0006 均存在 | 发布产物的版本号/构建提交/checksum 流程不在仓库里（目前只有 `build.rs` 注入提交）；VERSIONINFO 受本机 `rc.exe` 缺失限制；GitHub Actions runner 未实跑，只在本地按同一命令验证 |
| Testing Decisions | 部分 | 自动化：整包 296 条通过（view 32、geometry 23、input 18、config 16、probe 19、mode 30、integration 26 等）；优先级表、计时、历史/峰值、Wi-Fi 六态、代理原因、配置迁移、几何、手势都有对应用例；`--selftest` 与 `--contrast` 也通过 | 手工矩阵 13 项全部未执行（见本报告第 4 节）；“单位稳定”只有 0.95–1.05 MB/s 死区（`view.rs:169-174`），超出 ±5% 的 1 Hz 抖动仍会翻转，story 41 只部分满足；浏览器 F11 与 D3D 全屏未区分（`main.rs:2917-2934` 只排除最大化和有标题栏窗口），按代码两者都会隐藏，与验收矩阵“F11 不隐藏”冲突，未实测 |

## 3. 测试与实测

### 3.1 命令与结果

以下命令均在 `native/` 目录执行（2026-11-23 本次会话）：

| 命令 | 结果 |
|---|---|
| `cargo test` | `test result: ok. 296 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out` |
| `cargo test -- --list` | 按模块计数合计 296：view 32、mode 30、integration 26、geometry 23、probe 19、input 18、config 16、card 14、island 14、netmon 11、morph 11、hotkey 10、number 10、autostart 8、menu 8、obs 7、tray 7、facts 5、connectivity 4、wifi 4、contrast 4、fx 4、anim 3、font 3、instance 3、lock 2 |
| `cargo fmt --check` | exit 0 |
| `cargo clippy --all-targets -- -D warnings` | exit 0（仅 build script 输出 `rc.exe not found` 警告，不是 clippy 诊断） |
| `cargo build --release` | exit 0（同上 rc.exe 警告） |
| `./target/release/netglass-native.exe --bench` | exit 0 |
| `./target/release/netglass-native.exe --contrast` | exit 0，8 行全部 PASS |
| `./target/release/netglass-native.exe --selftest` | exit 0，形状外 `d >= 1.02` 的 alpha 为 0 |

### 3.2 bench 原始数字

```
startup WorkingSet = 8.2 MB
after DIB          = 8.9 MB
after D2D/DWrite   = 16.0 MB
after 1st paint    = 26.8 MB
paint: 1.738 ms/frame (120 frames)
after 120 paints   = 27.3 MB
  gdi blit+tile        0.0063 ms
island paint: 0.007 ms/frame (300 frames, 216x51 physical)
present only: 0.061 ms/frame (300 frames)
island paint+present: 0.071 ms/frame (300 frames)
morph shape paint: 0.628 ms/frame (120 frames, 565x356 buffer)
morph shape present: 0.284 ms/frame (120 frames)
morph shape paint+present: 1.070 ms/frame (120 frames)
proxy_state: 0.476 ms/call (50 calls, 2s probe path)
```

同一 release 二进制的重复运行会有小幅波动；工作流登记的一次运行为 `proxy_state 0.506 / island 0.074 / card 1.951`，结论与本次一致。

### 3.3 与 spec 目标逐项对比

| 指标 | spec 目标 | 本次实测 | 结论 |
|---|---|---|---|
| `proxy_state` | < 5 ms | 0.476 ms/call（50 calls） | 达标 |
| 岛 paint+present | ≤ 0.1 ms/帧 | 0.071 ms/帧（paint 0.007 + present 0.061） | 达标 |
| 卡片 paint | ≤ 2 ms/帧 | 1.738 ms/帧（另有 gdi blit+tile 0.0063 ms，合计约 1.744 ms） | 达标 |
| 正文对比度 | ≥ 4.5:1 | 4.90:1（最低） | 离屏审计达标；运行时因 scrim 未接线，深色壁纸未验证 |
| 大数字对比度 | ≥ 3:1 | 13.16:1（最低） | 同上 |

`--contrast` 原始输出：

```
contrast: mode=expanded bg=#000000 body=4.97:1 large=13.72:1 PASS
contrast: mode=island bg=#000000 body=6.45:1 large=15.60:1 PASS
contrast: mode=expanded bg=#1E1E1E body=4.90:1 large=13.16:1 PASS
contrast: mode=island bg=#1E1E1E body=6.38:1 large=15.43:1 PASS
contrast: mode=expanded bg=#808080 body=4.91:1 large=13.37:1 PASS
contrast: mode=island bg=#808080 body=6.09:1 large=14.73:1 PASS
contrast: mode=expanded bg=#F0F0F0 body=4.91:1 large=13.37:1 PASS
contrast: mode=island bg=#F0F0F0 body=6.05:1 large=17.07:1 PASS
contrast-min body=4.90 large=13.16
```

### 3.4 selftest 形状 alpha

```
outside squircle (d>0, r=52.5px n=4): alpha>0 pixels=106 | at d>=1.02: pixels=0 max_alpha=0
outside capsule (d>0): alpha>0 pixels=56 | at d>=1.02: pixels=0 max_alpha=0
```

形状外 `d >= 1.02` 的 alpha 为 0，符合 spec 的离屏 alpha 审计要求。该结果是离屏渲染，不是桌面真实合成。

## 4. 未验证清单

以下 13 项全部需要真人在真实桌面会话中操作（重启 Explorer、注销/登录、改网络或缩放、换壁纸、启动代理、点击与截图等）。本次只做了静态代码检查、离屏诊断和自动化测试，未执行这些操作，因此一律标“未验证”，不写“通过”。

| 验收项 | 状态 | 未验证原因 |
|---|---|---|
| Explorer 重启三次，托盘图标 2 秒内回来 | 未验证 | 未结束/重启 `explorer.exe`，未观察三次重加与置顶恢复；只读了 `tray.rs:120-150` 的 `TaskbarCreated` 路径 |
| 登录后立即自启（shell 未就绪），图标最终出现且菜单可用 | 未验证 | 未注销/重启登录，未制造 shell 竞态；只确认了 `tray.rs:168-229` 的退避与 `main.rs:3527` 的 `autostart::ensure` 接线 |
| 开关 TUN，2 秒内出口/速度正确且不出现“无网络” | 未验证 | 未安装或切换 TUN 客户端，未制造适配器增删；TUN/VPN 识别只有 `netmon.rs` 单测 |
| 双屏 100% + 150%，副屏在左（负坐标）；重启位置保持；拔屏夹回 | 未验证 | 未连接双屏、未改混合 DPI、未拔屏；只有 geometry 23 条纯函数用例 |
| 浏览器 F11 全屏视频不隐藏；D3D 独占全屏隐藏 | 未验证 | 未启动浏览器全屏视频或 D3D 游戏。代码检查显示 `fg_is_fullscreen`（`main.rs:2917-2934`）不区分浏览器与游戏，按当前实现两者都会被隐藏，与验收矩阵冲突，需真机确认后修 |
| 200% 缩放连续点岛 50 次全部展开 | 未验证 | 未改 200% 缩放，未做 50 次真实点击；阈值换算只有 `input.rs` 单测 |
| 拖动卡片不会粘鼠标 | 未验证 | 未做真实拖动与 capture 被抢的交互；`on_capture_lost`（`main.rs:1739-1765`）只做了代码检查 |
| 深色壁纸/深色应用截图，岛与卡片文字对比度 ≥ 4.5:1 | 未验证 | 未换壁纸、未截图；只跑了离屏 `--contrast`，而运行时卡片 scrim 未接线（见第 2 节 §8 行），离屏结果不能代表桌面 |
| 只开 SOCKS5:1080，代理状态显示正常 | 未验证 | 未启动 SOCKS5 端点；只有 `probe.rs` 的协议握手单测与注册表/监听表解析用例 |
| 只开系统代理 8888，端点被识别 | 未验证 | 未改系统代理（spec 也禁止改系统代理），未做真实读取验收 |
| hosts 残留 + 无加速器进程，显示红色“hosts 残留” | 未验证 | 未运行真实 UI，也未以本机 hosts 做验收；`view.rs:389-398` 与 `main.rs:2064-2081` 只有单测覆盖 |
| 托盘菜单“隐藏”50 ms 内开始淡出；连续开关 100 次无 panic | 未验证 | 未做真实托盘右键与 100 次连续操作；菜单动作与看门狗只有代码检查/单测 |
| 60 秒空闲 CPU/内存不超过 v1.0 基线 +10%，无每秒重绘 | 未验证 | 未让组件常驻 60 秒并采样；`--bench` 只有瞬时 WorkingSet，不能替代 |

## 5. 回退方式

- 分支：`feat/v1.1-trust-and-usability`
- 基线：`40d1a58`（`style: rustfmt baseline for the native crate`）
- 当前 HEAD：`14685c7`；相对基线共 8 个提交，34 个文件变更（`git diff --stat 40d1a58..HEAD`：11732 insertions / 1198 deletions）

整分支回退（本地未推送、允许丢弃历史时）：

```bash
git switch feat/v1.1-trust-and-usability
git reset --hard 40d1a58
```

整分支回退（已推送或需要保留历史时，用反向提交而不是改写历史）：

```bash
git switch feat/v1.1-trust-and-usability
git revert --no-commit 40d1a58..HEAD
git commit -m "revert: NetGlass v1.1"
git push origin feat/v1.1-trust-and-usability
```

只回退某个文件：

```bash
git checkout 40d1a58 -- native/src/view.rs
```

回退后应重新执行 `cargo test`、`cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`，确认回到基线状态。`git reset --hard` 会丢弃工作区改动，执行前先确认没有未提交内容。

## 6. 风险与后续建议

### 6.1 复核遗留

本轮复核记录 15 条发现，其中 9 条已在 HEAD 修复（岛上非工作状态变灰、Unknown 不再落 Off、Stale 只看新鲜度、进程缓存 2 秒、链路 down 不再算 NoRoute、配置坏文件先备份、岛 DIP 用所在显示器 scale、capture 丢失回弹、Hidden 投递）。以下 6 条低危问题在 HEAD 仍可复现：

1. 出口切换那一拍显示 `0.0`：`view.rs:519-523` 在 LUID 变化时写 `(0.0, 0.0)`，`view.rs:545-604` 同拍 `Switching` 直接消费该值。建议切换拍显示“—”，或等新出口第一个完整采样后再显示速率。
2. 单位滞回死区只有 0.95–1.05 MB/s：`view.rs:169-174`。900 KB/s 与 1.1 MB/s 交替时仍会在 KB/s 与 MB/s 之间翻转；story 41 只部分满足。建议扩大死区或在跨单位时加更长时间常数。
3. 默认路由 Unknown 被说成“无默认路由”：`view.rs:574-575`，`EgressState`（`view.rs:72-82`）没有 Unknown 变体。建议补 `Unknown` 或让“无默认路由”只在 `RouteFacts::Absent` 时出现。
4. 拖动岛后锚点变 Custom，但菜单把 Custom 映射成 BottomRight（`main.rs:2104-2111`），而 `menu::Anchor::ALL` 只有 5 项（`menu.rs:19`），托盘中“右下”会被误勾选。建议菜单显示“自定义（不勾选五项）”或在拖动后保留最近一次锚点语义。
5. 自启动托盘重试有 60 次上限（`tray.rs:48`、`tray.rs:168-178`、`tray.rs:198-229`），与 spec §10“重试到成功”冲突。建议去掉上限或把 spec 改成有界重试并说明放弃条件。
6. `is_legacy` 只要发现任意 v2 键就跳过迁移（`config.rs:462-472`），而 `to_json` 无条件删除根 `x`/`y`（`config.rs:626-627`）；v1 文件混入一个 v2 键时坐标会丢。建议按“存在根 x/y 且没有 version/position”判 v1。

### 6.2 主要风险

- **手工验收债是最大风险。** 13 项全部未验证，其中 Explorer 重启、登录自启、TUN、双屏/拔屏、F11/D3D 都属于“代码看起来对、真机可能不对”的类型；在完成这些验收前，不能对外宣称 v1.1 可用性达标。
- **运行时视觉接线缺口。** `set_backdrop` 与系统主题采样都没有生产调用点：卡片在深色壁纸上的 scrim 实际为 0，Auto 主题恒为浅色。离屏 `--contrast` 只证明“算法能达到 4.90/13.16”，不证明桌面运行路径能达到。
- **F11 与 D3D 全屏未区分。** `fg_is_fullscreen` 只排除最大化和有标题栏窗口；浏览器 F11 无标题栏且铺满屏幕，会与 D3D 全屏走同一分支。要么补前台进程/窗口类启发式，要么修改 spec 的验收矩阵，不能两边都宣称满足。
- **hosts 修复动作缺失。** spec §6 明确要求备份、只移除 Steam++ 块、用户确认；当前只有检测没有修复。若本机仍处于 hosts 残留状态（spec Further Notes 第 1 条），验收会一直命中红色状态。
- **版本与发布信息不完整。** 本机 VERSIONINFO 未嵌入（`rc.exe` 缺失），仓库也没有发布 checksum/版本流程；“关于”里能显示版本与提交，但 exe 属性页没有版本资源。
- **剩余 6 条低危问题**均在 §6.1 列出，单条影响有限，但第 1、3 条会直接影响“读数可信”的产品主张，建议在 v1.1 发布前处理。
- **测试口径风险。** 296 条测试与 bench 都是离屏/合成输入，不覆盖真实 Win32 消息时序、Explorer 生命周期、真实代理与壁纸；手工矩阵不能由自动化测试替代。

### 6.3 后续建议

1. 在真实桌面上按本报告第 4 节的 13 项逐条执行，记录日志（`%APPDATA%\com.netglass.app\logs\`）、截图与耗时；F11/D3D 先做，因为它可能直接推翻当前实现。
2. 接线 `Renderer::set_backdrop`：在卡片位置、显示器、壁纸变化时采样背景 RGB；接线系统主题采样（读 `AppsUseLightTheme` 或等价 API），让 Auto 真正跟随系统；接线后重跑深色壁纸截图对比度。
3. 决定 F11 与 D3D 的产品规则：若保持 spec，需要区分浏览器全屏与独占全屏；若接受“所有无标题栏全屏都隐藏”，修改 spec 与验收矩阵，避免报告与实现各说一套。
4. 实现 hosts 修复动作（备份 + 只移除 Steam++ 块 + 确认对话框），或把该项从 v1.1 明确 descope 并写入后续 spec。
5. 去掉自启动托盘重试的 60 次上限，或把“重试到成功”改成有界重试并在 spec 中写清放弃条件。
6. 修切换拍速率与路由 Unknown 的表达；为 `EgressState` 补 Unknown，或让 `NoRoute` 只在 `Absent` 时出现。
7. 在 CI/发布流程中加入 `rc.exe` 可用性检查、VERSIONINFO 验证与产物 checksum；本机至少记录 `NETGLASS_VERSIONINFO=0` 的原因。
8. 把单位滞回死区与自定义锚点菜单两项低危问题排进 v1.1 收尾或 v1.1.1。
