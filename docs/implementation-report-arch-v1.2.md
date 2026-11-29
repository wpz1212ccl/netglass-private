# NetGlass v1.2 架构深化实现报告

| 项 | 值 |
|---|---|
| 分支 | `arch/v1.2-deepening`（worktree `netglass-arch-v12`） |
| HEAD | `d518e53` refactor(native): MorphController — form morph state machine behind tick() (ticket #14) |
| 基线 | `77e13fe` docs(v1.1): implementation report with evidence and unverified items（与用户桌面部署版同源） |
| 报告日期 | 2026-11-30 |
| 运行环境 | Windows 11 build 26300 x64，16 核；release 二进制本机构建与运行 |
| 证据口径 | 本报告每个数字均来自本次会话实际执行的命令输出；基线数字注明「主树基线采集」（由项目负责人在主树 `桌面网络监看器` 采集）。未执行的桌面体验项一律标「未验证」。 |

## 1. 结论摘要

六张票全部落地为六个独立提交，分支级终检四项门槛全绿：`cargo fmt --check` exit 0、`cargo clippy --all-targets -- -D warnings` exit 0（强制重检，非缓存命中）、`cargo test` 309 passed / 0 failed、`cargo build --release` exit 0。

性能与资源没有回退：fresh-launch 稳态工作集 32.5 MB（基线与改后相同），岛态 CPU 0.09% → 0.07%，活进程数 1，均满足 ADR-0005 目标（WS < 40 MB、岛态 CPU < 0.3%、进程数 = 1）。二进制 1,222,656 → 1,223,168 字节（+512 字节，+0.04%），删除的死代码与新增的两处深模块在体积上相互抵消。Rust 源码（native/src + src-tauri/src）由 23,704 行降到 21,336 行，净减 2,368 行，其中 src-tauri 遗留树整体退役。

架构上真正的收益不在行数，而在三处缝隙被缝合：投影成为纯函数 `project()`（形态切换与新呈现不再各自拼装像素）、形变收敛为 `MorphController::tick()`（时间线算术成为模块内部实现）、形态尺寸与呼吸节律只剩唯一来源。App 从决策者退化为执行者。

## 2. 六张票落地概览

| 票 | 标题 | 提交 | 主要改动 |
|---|---|---|---|
| #9 | T1 死路径清除 | `4df26af` | 7 文件，+95 / -828 |
| #10 | T2 遗留树退役 | `da9183e` | 移除 `src-tauri/` 与 `src/`，README 指向 `native/` |
| #11 | T3 形态几何单源 | `b78fe71` | 7 文件，+78 / -59 |
| #12 | T4 死事实源处置 | `cb2cf2e` | 5 文件，+18 / -80 |
| #13 | T5 投影缝 | `de27b04` | `main.rs` -422、新增 `project.rs` 905 行 |
| #14 | T6 MorphController | `d518e53` | `main.rs` -363、`morph.rs` +732 |

**#9 死路径清除（`4df26af`）**：删掉六处已被活路径取代的死区域——netmon 的第二份计数回退采样器、probe 的旧 payload API、mode 的平行锚点枚举与选择函数、card 的详情行投影与代理状态枚举、window 的呈现函数，以及由此暴露的孤儿导入。每条规则此后只剩一个家，ADR-0002「计数回退只在 reduce 一处」重新成立。零行为变化，整包测试全程绿。

**#10 遗留树退役（`da9183e`）**：按 ADR-0005 既定收尾，`git rm` 掉 Tauri/webview 时代的 `src-tauri/`（2,555 行 Rust 加配置与图标）与 `src/`（`index.html` 673 行与字体），根 README 中指向 `src-tauri` 的构建指引改为 `native/`，各模块头部「从 src-tauri 移植」的陈旧注释一并删除。tag 与 git 历史保留，回退能力不受损。

**#11 形态几何单源（`b78fe71`）**：卡片尺寸、岛态尺寸与胶囊半径、呼吸灯节律（2000 ms 周期、相位数、tick 间隔）、「卡片是最大形态」的形变倍率，从 mode / card / island / morph / render 的散落副本收拢到形态状态机模块的尺寸常量处，其余模块只读下行引用。数字不变，纯机械收拢，由既有几何测试与编译器兜底。

**#12 死事实源处置（`cb2cf2e`）**：`SystemFacts` 中显示器、主题、计费网络三个字段在生产采样管线里从未被赋值、永远 Unknown，读取它们的决策分支是不可达死路。字段、unknown 构造项、reduce 与探测调度侧的永假分支、仅服务死分支的辅助函数一并删除，测试夹具同步收紧到只构造真实存在的字段。真实采集的字段与分支全部保留。

**#13 投影缝（`de27b04`）**：把 App 内散装的投影逻辑收进纯函数 `project(view, facts, 动画状态) → render::Frame`，补完 ADR-0006「渲染层只消费 ViewState」到像素的最后一跳：标题推导、publish、详情层单元格、内容键、色调与圆点映射全部成为纯函数；数字弹簧的 16 ms 覆写旁路改为投影输入，屏幕数字不再有绕过 ViewState 的第二写入点；历史序列双缓冲同样经投影输入传递。`render::Frame` 的 15 字段形状保持不变以控制爆炸半径，诊断 demo 复用同一入口，并新增 13 条表驱动测试。

**#14 MorphController（`d518e53`）**：展开/岛态/隐藏三阶段形变状态机从 App 搬进 morph 模块，接口收敛为 `tick(now, 几何) → Effects`：淡出、shape-paint、内容进场、看门狗、重绘/呈现矩形/吸附/定时器开关以效果列表返回，App 只执行 Effects。原先 12 个 1–5 行的时间线算术函数成为模块内部实现，模块对外只剩一个 tick 入口加必要的构造与查询；新增注入 `now` 的状态机级测试 7 条，断言阶段迁移与 Effects 序列。

## 3. 真实数据对比

### 3.1 四项门槛与测试数

命令均在 `D:\code\vibe coding\netglass-arch-v12\native` 执行，2026-11-30 会话内（约 07:00–07:08）。

| 门槛 | 命令 | 结果 |
|---|---|---|
| 格式 | `cargo fmt --check` | exit 0，无输出 |
| 静态检查 | `cargo clean -p netglass-native && cargo clippy --all-targets -- -D warnings` | exit 0；仅 build script 输出 `versioninfo: rc.exe not found`（既有环境限制，不是 clippy 诊断）；强制重检耗时 3.82s |
| 测试 | `cargo test` | `test result: ok. 309 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out` |
| 构建 | `cargo clean && cargo build --release` | exit 0，`Finished release profile in 34.27s`（wall clock 34s） |

| 测试数 | 基线 | 改后 | 差异 |
|---|---|---|---|
| 整包 | 296（主树基线采集） | 309 | +13 |
| 其中新增 | — | `project::tests` 13、`morph::tests` 11→18 | 投影表驱动 13 条 + 状态机 7 条 |
| 其中移除 | `mode::tests` 30、`card::tests` 14 | 25、12 | 随死路径与死事实一并删除 |

改后逐模块分布（`cargo test -- --list` 按模块计数）：view 32、integration 26、mode 25、geometry 23、probe 19、morph 18、input 18、config 16、island 14、project 13、card 12、netmon 11、number 10、hotkey 10、menu 8、autostart 8、tray 7、obs 7、facts 5、fx 4、facts::wifi 4、facts::connectivity 4、contrast 4、instance 3、font 3、anim 3、lock 2，合计 309。

### 3.2 二进制与构建时长

| 指标 | 基线 | 改后 | 采集命令 |
|---|---|---|---|
| release 二进制 | 1,222,656 字节 | 1,223,168 字节（+512，+0.04%） | `ls -la native/target/release/netglass-native.exe`（07:04 / 07:07） |
| 干净全量构建 | 1m26s（含 rsproxy 依赖拉取，主树基线采集） | 34s（依赖已在 cargo 缓存，`cargo clean` 后重建；同命令 `cargo build --release`） | 见 3.1 |

构建时长不可直接横比：基线那次包含首次依赖拉取与编译，改后那次只重建本 crate 与依赖编译，依赖包体已在本地 registry。可比的是两条命令都 exit 0、产物可运行。

### 3.3 运行时数据

测量方法：`Start-Process <exe> --exit-after 40000` → 20 秒预热 → 取 `TotalProcessorTime` 与 `WorkingSet64` 快照 → 12 秒后再取 → CPU% = ΔCPU / 12s / 16 核 × 100。脚本为 `C:\Users\26859\AppData\Local\Temp\measure-netglass-v2.ps1`（与提示提供的脚本等价，另加活进程/原始进程数区分与秒→毫秒换算）。

| 轮次 | 二进制 | WS（稳定态） | 20 秒时 WS | 岛态 CPU | 活进程数 | 原始进程数 | 时间 |
|---|---|---|---|---|---|---|---|
| 基线轮 | 主树 `native/target/release/netglass-native.exe`（1,222,656 B） | 32.5 MB | 32.5 MB | 0.09% | 1 | 3 | 07:05:23 |
| 改后轮 | worktree `native/target/release/netglass-native.exe`（1,223,168 B） | 32.5 MB | 32.4 MB | 0.07% | 1 | 3 | 07:06:00 |
| 生产补充（基线代码，长跑） | `dist/NetGlass.exe`（1,222,656 B） | 38.0 MB（12s 采样）/ 26.8 MB（单次快照） | — | 0.08% | 1 | 1 | 主树基线采集；本轮 07:05 快照 pid 4424（启动 06:24:11） |

原始 RESULT 行（脚本输出原文）：

```
RESULT[baseline] ExePid=9868 WS_MB=32.5 WS_20S_MB=32.5 CPU_PCT=0.09 LIVE_PROCS=1 RAW_PROCS=3 CORES=16
RESULT[after] ExePid=33176 WS_MB=32.5 WS_20S_MB=32.4 CPU_PCT=0.07 LIVE_PROCS=1 RAW_PROCS=3 CORES=16
```

与 ADR-0005 目标对比：

| 目标 | 基线轮 | 改后轮 | 判定 |
|---|---|---|---|
| WS < 40 MB | 32.5 MB | 32.5 MB | 达标 |
| 岛态 CPU < 0.3% | 0.09% | 0.07% | 达标 |
| 进程数 = 1 | 1（活） | 1（活） | 达标 |

两个测量环境事实必须记录：

1. **原始进程数 3 的来源**：机器上存在两个 `netglass-native.exe` 僵死进程（pid 22228、38164，0 线程、0 工作集，`HasExited=True`），来自更早的崩溃运行，`taskkill /F` 与 `Stop-Process -Force` 均返回「拒绝访问」，无法清除。两轮的采样主体 `ExePid` 各自唯一，活进程数（WS > 1 MB）恒为 1。本轮两次测量结束后未产生新的残留，僵死进程数量仍是 2。
2. **`--exit-after` 的单位是毫秒**：提示所附测量脚本把 `-ExitAfter 40` 原样作为参数值传入，实际只活了 40 ms，首次执行即报 `ERROR: process exited early`。改用等价脚本按「秒」入参、内部换算 `40000` 毫秒后两轮均成功。这是脚本入参约定问题，不是产品缺陷。

**既有缺陷（本轮未修复）**：`--exit-after` 到时退出瞬间的 `0xC000000D` 崩溃码在基线上同样复现（主树基线采集记录）。本轮两轮测量都在 34 秒时主动结束进程，没有走到 40 秒的自然退出点，因此未复现该崩溃码；该缺陷按要求留待后续票处理，不计入本轮失败。

### 3.4 代码量

`git diff --shortstat 77e13fe HEAD`（worktree，2026-11-30）：

```
 34 files changed, 1956 insertions(+), 10319 deletions(-)
```

按源码树（`git show 77e13fe:<file> | wc -l` 对每个文件求和，与 `git ls-files "native/src/*.rs" | xargs wc -l`）：

| 范围 | 基线 `77e13fe` | 改后 HEAD | 差异 |
|---|---|---|---|
| `native/src/*.rs` | 21,149 | 21,336 | +187 |
| `src-tauri/src/*.rs` | 2,555 | 0（删除） | -2,555 |
| Rust 合计 | 23,704 | 21,336 | -2,368（-10.0%） |
| 全分支 diff（含配置、HTML、字体、Cargo.lock） | — | — | +1,956 / -10,319 |

主要单文件变化：`main.rs` 4,653 → 4,223（-430），`morph.rs` 269 → 813（+544），`project.rs` 0 → 905（新增），`netmon.rs` 917 → 555（-362），`card.rs` 548 → 405（-143），`mode.rs` 858 → 728（-130），`probe.rs` 1,420 → 1,280（-140），`facts.rs` 512 → 479（-33），`geometry.rs` 752 → 753（+1），`island.rs` 523 → 521（-2）。

`native/src` 净增 187 行而 `main.rs` 净减 430 行，差额来自两个新模块：投影缝把逻辑从 App 搬到有名字、可单测的 `project` 模块，形变状态机把时间线算术吸收进 `morph`，App 只剩执行。总 Rust 行数的下降主要来自遗留树退役。

## 4. 架构收益清单

- **投影缝（seam）**：`project()` 是一条纯函数缝，输入 `ViewState` + `SystemFacts` + 动画状态，输出 `render::Frame`。缝隙之前，标题、详情单元格、内容键、色调在 App 里与窗口消息混在一起；缝隙之后，投影可以脱离窗口单独调用与表驱动断言（13 条测试），渲染层只消费 Frame。`render::Frame` 的 15 字段接口故意不动，把改动的爆炸半径关在投影内部。
- **形态状态机（module / interface）**：`MorphController` 的接口窄到一个 `tick(now, 几何) → Effects`。旧的 12 个小函数是浅接口（shallow）——每个都暴露内部时间线的一段算术，调用方必须知道顺序与时机；新接口把顺序与时机收成模块内部的不变量，调用方只执行效果。这是一个深模块（deep）：接口小、内部行为多，阶段迁移与看门狗不再能被 App 绕过。
- **单源（locality）**：形态尺寸、胶囊半径、呼吸节律、形变倍率各只剩一份定义，改动一处即全形态生效。此前 mode / card / island / morph / render 各持副本，任何尺寸微调都要同步五处，漏一处就是视觉错位。
- **诚实接口（honest interface）**：`SystemFacts` 只保留真正会被填值的字段。永远 Unknown 的显示器、主题、计费网络字段是「接口承诺了模块并不提供的能力」，调用方据此写的分支永远不可达却看起来在处理真实情况。删除后，类型里剩下的每个字段都对应一条真实采集路径，`view` 的 Unknown 分支只服务真实的采样失败。
- **locality / leverage**：死路径清除让 netmon 计数回退、probe payload、锚点枚举各回一处（locality）；投影缝与新状态机让后续任何形态或文案改动只需改一处并被 13 + 7 条新测试兜住（leverage）。`main.rs` 从 4,653 行降到 4,223 行是这两条缝的直接度量，且它剩下的部分更像调度器而非业务逻辑。

## 5. 未验证项

以下项目需要用户在桌面真机上人工体验，本报告没有执行，不能据此宣称通过：

1. 形态切换动画观感（岛 ↔ 卡片 ↔ 隐藏的时序、缓动、是否抖动）。
2. 呼吸灯节律在单源收拢后与 v1.1 的视觉一致性（周期 2000 ms、相位衔接无跳变）。
3. 锚点躲让行为（顶部居中 ↔ 右下兜底、12 DIP 吸附）在真实任务栏/双屏/混合 DPI 下是否与之前一致。
4. 手势（单击展开、双击、右键菜单、120 ms 悬停意图、400 ms 拖动阈值）的触感。
5. 详情层展开的内容、行序、空状态文案与 v1.1 逐字一致。
6. 隐藏态与显示态切换后托盘菜单、热键、置顶重申的实际表现。
7. 长跑资源曲线（本报告只采 20 秒预热 + 12 秒采样；60 秒空闲与数小时长跑未测）。
8. 生产实例的改后版本未部署：本轮 `dist/NetGlass.exe` 仍是基线构建，改后数据只来自 worktree 的 fresh-launch 测量。

既有局限沿用 v1.1 报告：本机缺 `rc.exe`，release 产物未嵌入 VERSIONINFO。

## 6. 合并指引

- 分支 `arch/v1.2-deepening` 共六个提交，**未 push、未 merge**，`main` 零改动。
- 分支自 `77e13fe` 起，可直接 `git merge --ff-only arch/v1.2-deepening`（若 main 未前进）；用户验收后再决定是否合并与推送。
- 若要让桌面运行改后版本：在 `native/` 执行 `cargo build --release`，把 `native/target/release/netglass-native.exe` 复制覆盖 `dist/NetGlass.exe`（自启注册表已指向该路径，无需改动）。覆盖前建议保留一份旧 `dist/NetGlass.exe` 以便回退。
- 回退方式：`dist/` 换回旧二进制，或 `git checkout 77e13fe`；遗留树已删除但 tag 与历史完整，`src-tauri` 可从历史取回。
- 建议先按第 5 节的未验证项做一轮人工体验，再决定是否合并。
