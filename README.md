# NetGlass（桌面网络监看器）

常驻 Windows 桌面的小型网络状态显示工具。它只负责"看见"：测量并呈现当前网络的实际状态，不加速、不限速、不修复网络。

v1.1 起采用单进程原生渲染（Win32 layered window + Direct2D + DirectWrite），不再依赖 WebView2。legacy 的 WebView 版与前端（原 `src-tauri/`、`src/`）已在 v1.2 退役，可从 tag `webview-final` 取回，不参与 `native/` 的构建。

## 构建

前置条件：

- Windows 10 及以上（x64）
- Rust stable，`x86_64-pc-windows-msvc` 工具链
- Windows SDK（可选）：`build.rs` 找到 `rc.exe` 时会把 VERSIONINFO 资源链接进 exe；找不到时构建继续，只注入构建提交与日期环境变量，并在构建日志里给出一条 `versioninfo: rc.exe not found ...` 警告

```powershell
cd native
cargo build --release
```

产物：`native/target/release/netglass-native.exe`。

测试：

```powershell
cd native
cargo test
```

CI（`.github/workflows/ci.yml`）在 `windows-latest` 上以 `native/` 为工作目录运行 `cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test`。

## 运行

直接启动 exe。正常启动是常驻桌面的窗口，不需要管理员权限，不写系统目录，不改系统代理，不编辑 hosts。

常用参数（诊断用途，输出到 stdout）：

| 参数 | 作用 |
|---|---|
| `--silent` | 静默启动（从胶囊态起步），自启使用 |
| `--config` | 打印配置路径与当前配置 JSON |
| `--selftest` | 运行内置自检 |
| `--bench` | 渲染与代理探测基准 |
| `--fonts` | 打印 Inter 字体命中情况 |
| `--dpi` / `--pixels` / `--hit` | 打印 DPI、像素、命中测试信息 |
| `--icon` | 打印托盘图标解码结果 |
| `--tray-menu` | 打印托盘菜单结构 |
| `--autostart-selftest` | 自启注册表读写的临时值自检 |
| `--morph-demo` / `--morph-frame` | 形变动画诊断 |
| `--mode <expanded\|island\|hidden>` | 强制形态 |
| `--pos <x,y>` / `--island-pos <x,y>` | 指定展开卡片/岛的位置 |
| `--show-after <ms>` / `--exit-after <ms>` | 延迟显示/定时退出 |

`--contrast` 是 v1.1 的对比度审计参数，由集成层接线。

## 配置

路径：`%APPDATA%\com.netglass.app\config.json`。v2 结构如下（未知字段原样保留，便于回退到旧版本时不丢配置）：

```json
{
  "version": 2,
  "position": { "monitor": "\\\\.\\DISPLAY1", "x": 120, "y": 200, "unit": "dip" },
  "anchor": "bottom-right",
  "theme": "auto",
  "probe": {
    "enabled": true,
    "target": "github.com",
    "intervalSec": 30,
    "allowMetered": false,
    "direct": false
  },
  "hideOnFullscreen": true,
  "pinExpanded": false,
  "startDelaySec": 10,
  "locked": null,
  "autostart": null,
  "island": { "anchor": "bottom-right", "x": null, "y": null },
  "seenGestureHint": false
}
```

| 字段 | 取值 | 默认 | 说明 |
|---|---|---|---|
| `version` | `2` | `2` | 写入时固定为 2 |
| `position.monitor` | 显示器的稳定设备名 | `null` | 空表示未确定 |
| `position.x` / `position.y` | 整数 | `null` | **相对该显示器工作区左上角的 DIP**，与 `geometry::Placement` 同口径；`unit` 为 `physical` 时按物理像素解释 |
| `position.unit` | `dip` / `physical` | `dip` | 应用只写 `dip`，迁移后也是 `dip` |
| `anchor` | `top-center` / `top-right` / `bottom-right` / `left` / `right` / `custom` | `bottom-right` | 展开卡片挂载点 |
| `theme` | `auto` / `light` / `dark` | `auto` | |
| `probe.enabled` | 布尔 | `true` | 关闭后不做外网探测 |
| `probe.target` | 字符串 | `github.com` | 直连与代理共用同一目标 |
| `probe.intervalSec` | 5–3600 | `30` | 周期，实际带 ±5 秒抖动 |
| `probe.allowMetered` | 布尔 | `false` | 计量网络上是否允许探测 |
| `probe.direct` | 布尔 | `false` | 是否额外做直连探测 |
| `hideOnFullscreen` | 布尔 | `true` | 全屏应用在前台时隐藏 |
| `pinExpanded` | 布尔 | `false` | 固定展开，忽略前台窗口切换 |
| `startDelaySec` | 0–60 | `10` | 自启时延迟显示，避开登录风暴 |
| `locked` | 布尔/null | `null` | `null` 表示用户未决定，按未锁定处理 |
| `autostart` | 布尔/null | `null` | `null` 表示用户未决定，按开启处理 |
| `island.anchor` | 同 `anchor` | `bottom-right` | 岛默认右下、任务栏上方 |
| `island.x` / `island.y` | 整数/null | `null` | 用户拖动后的 DIP 自定义位置；`anchor` 为 `custom` 时生效 |
| `seenGestureHint` | 布尔 | `false` | 首次使用手势提示是否已展示 |

写入规则：

- **原子写**：先写同目录的 `config.json.tmp`（`sync_all` 落盘），再替换 `config.json`；替换失败会删除临时文件并保留旧文件，同时写日志。不会出现半截 JSON。
- **迁移**：读到 v1（只有 `x`/`y`/`locked`/`autostart`，没有 v2 字段）时，按当前 DPI 把物理像素换算成相对工作区的 DIP，按坐标落在哪台显示器归属该显示器，无法判断时用主显示器；迁移只发生一次并立即写回 v2。没有显示器信息时按 96 DPI 保守换算并记日志。
- **容错**：单个字段类型错误只修该字段并记日志，其余字段照常读取；整份 JSON 损坏时使用默认值并记错误日志，旧文件不会被覆盖。
- 未知字段（顶层与 `position`/`probe`/`island` 内部）在写回时保留。

## 日志与崩溃记录

- 目录：`%APPDATA%\com.netglass.app\logs\`
- 文件名：`YYYY-MM-DD.log`，每行格式 `YYYY-MM-DD HH:MM:SS.mmm LEVEL thread=<名称|ThreadId(n)> <事件>`
- 单文件 1 MB 滚动为 `YYYY-MM-DD.<n>.log`；启动时清理文件名日期早于 7 天的日志与崩溃记录
- 崩溃：panic hook 先写 `crash-YYYYMMDD-HHMMSS.log`（时间、版本、构建提交、线程、消息、位置、backtrace），再 `abort`（release 配置保持 `panic = "abort"`）
- 启动、形态切换、锚点变化、探测状态变化、托盘重建、配置迁移、配置写失败、自启校正都会落日志；默认运行路径不依赖 stdout

版本信息：

- 菜单"关于"显示 crate 版本、`NETGLASS_BUILD_COMMIT`、`NETGLASS_BUILD_DATE`、配置路径
- `NETGLASS_VERSIONINFO=1` 表示 exe 已嵌入 VERSIONINFO；为 `0` 时表示构建机上没有可用的 `rc.exe`

## 已知限制

- 只支持 64 位 Windows 10 及以上，MSVC 工具链
- 不提供完整设置窗口：锚点、主题、探测开关、固定展开、自启等通过托盘菜单或直接编辑 `config.json` 调整
- PAC 只记录"存在"，不求值
- 探测默认只在使用本地代理或加速器改变路径时才发起；直连探测默认关闭
- 位置以 DIP 保存在显示器工作区内坐标；几何落位、显示器增删与 DPI 变化的夹取由几何层负责
- 托盘依赖 Explorer；Explorer 重启后依赖 `TaskbarCreated` 重建图标
- 单实例；第二次启动只唤醒既有窗口
- 未知配置字段会被保留但不会被解释；`version` 高于 2 的配置按 v2 读取已知字段后仍写回 2

## 第三方组件与许可

- 本项目代码：MIT，见 `LICENSE`
- **Inter** 字体（`native/assets/inter-400.ttf`、`inter-450.ttf`、`inter-500.ttf`、`inter-560.ttf`、`inter-600.ttf`）：Copyright (c) 2016 The Inter Project Authors，SIL Open Font License 1.1，完整许可见 `native/assets/INTER-OFL.txt`
- **托盘图标**（`native/assets/tray.png`，32×32 RGBA）：自制 Wi-Fi 弧形图标，随 T6 托盘实现进入仓库（原样取自 tag `webview-final` 的 `src-tauri/icons/tray.png`，见 `native/src/tray.rs`）；仓库内没有第三方图标素材或图标下载脚本

## 仓库结构

```
native/        v1.1 原生实现（构建对象）
docs/          规格、ADR、性能与验收文档
```

legacy WebView 版与前端（原 `src-tauri/`、`src/`）已退役，回退点在 tag `webview-final`。
