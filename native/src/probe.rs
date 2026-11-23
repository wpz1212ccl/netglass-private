//! 代理路径探测与加速器状态。
//!
//! 代理没有自己的网卡，也不一定暴露 API，所以唯一可靠的办法是
//! "走代理端口主动测一次"：CONNECT 隧道建立的时间就是这条路的质量。
//! 代理没开时不做任何测量，界面直接显示"未启用"。
//!
//! 加速器分两级状态："在运行"（进程存在）≠"在加速"。
//! Watt 的 Hosts 加速模式不监听任何端口，只往 hosts 写加速块；
//! System/PAC 模式才会在本机挂监听端口。

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, NO_ERROR};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP6TABLE_OWNER_PID, MIB_TCPTABLE_OWNER_PID,
    TCP_TABLE_OWNER_PID_LISTENER,
};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE,
    REG_DWORD, REG_SZ,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};

use crate::facts::{
    Listener, PowerSource, ProbeError, ProbeOutcome, ProbePolicy, ProxyEndpoint, ProxyFacts,
    ProxyProtocol, SystemProxyFacts,
};

/// 常见本地代理端口，按顺序探测
const PROXY_PORTS: &[u16] = &[7897, 7890, 1080, 10809, 2080];

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct ProbeResult {
    pub ok: bool,
    pub ms: Option<f64>,
    pub target: String,
    pub error: Option<String>,
}

#[allow(dead_code)]
impl ProbeResult {
    fn fail(target: &str, why: &str) -> Self {
        Self {
            ok: false,
            ms: None,
            target: target.to_string(),
            error: Some(why.to_string()),
        }
    }
    fn ok(target: &str, ms: f64) -> Self {
        Self {
            ok: true,
            ms: Some((ms * 10.0).round() / 10.0),
            target: target.to_string(),
            error: None,
        }
    }
}

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct ProxyState {
    pub port: Option<u16>,
    /// 检测到在运行的加速器（进程存在）
    pub accelerators: Vec<String>,
    /// 检测到正在加速的加速器
    pub accelerating: Vec<String>,
}

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct ProbePayload {
    pub direct: ProbeResult,
    pub proxy: ProxyState,
    pub via: Option<ProbeResult>,
    pub battery: bool,
}

/// 电池供电时不发外网探测，避免把网卡从省电态拉起。
/// 电源状态未知时按 AC 处理，不牺牲功能。
#[allow(dead_code)]
pub fn on_battery() -> bool {
    power_source() == PowerSource::Battery
}

pub fn power_source() -> PowerSource {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe {
        if GetSystemPowerStatus(&mut s).is_err() {
            return PowerSource::Unknown;
        }
    }
    match s.ACLineStatus {
        0 => PowerSource::Battery,
        1 => PowerSource::Ac,
        _ => PowerSource::Unknown,
    }
}

use std::sync::{Arc, Mutex};

/// 目标地址解析一次就缓存：DNS 是探针里最贵的一步，
/// 每次重新解析会在主进程里造成几十毫秒的 CPU 尖峰。
/// TTL 10 分钟：CDN 换 IP 后不至于陈旧到重启。
static DNS_CACHE: Mutex<Vec<(String, SocketAddr, Instant)>> = Mutex::new(Vec::new());
const DNS_TTL: Duration = Duration::from_secs(600);

fn resolve(host: &str, port: u16) -> Option<SocketAddr> {
    let key = format!("{host}:{port}");
    if let Ok(cache) = DNS_CACHE.lock() {
        if let Some((_, addr, _)) = cache
            .iter()
            .find(|(k, _, t)| k == &key && t.elapsed() < DNS_TTL)
        {
            return Some(*addr);
        }
    }
    let addr = (host, port).to_socket_addrs().ok()?.next()?;
    if let Ok(mut cache) = DNS_CACHE.lock() {
        cache.retain(|(k, _, _)| k != &key);
        cache.push((key, addr, Instant::now()));
    }
    Some(addr)
}

/// 直连 TCP 握手时延
#[allow(dead_code)]
pub fn tcp_probe(host: &str, port: u16, timeout_ms: u64) -> ProbeResult {
    let target = format!("{host}:{port}");
    let addr = match resolve(host, port) {
        Some(a) => a,
        None => return ProbeResult::fail(&target, "dns"),
    };
    let start = Instant::now();
    match TcpStream::connect_timeout(&addr, Duration::from_millis(timeout_ms)) {
        Ok(_) => ProbeResult::ok(&target, start.elapsed().as_secs_f64() * 1000.0),
        Err(_) => ProbeResult::fail(&target, "tcp"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalListener {
    pub port: u16,
    pub pid: u32,
}

fn local_port(raw: u32) -> u16 {
    u16::from_be_bytes([(raw & 0xff) as u8, ((raw >> 8) & 0xff) as u8])
}

fn tcp4_listeners() -> Option<Vec<LocalListener>> {
    unsafe {
        let mut size = 0u32;
        let ret = GetExtendedTcpTable(
            None,
            &mut size,
            false,
            AF_INET.0 as u32,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        );
        if ret == NO_ERROR.0 {
            return Some(Vec::new());
        }
        if ret != ERROR_INSUFFICIENT_BUFFER.0 {
            return None;
        }
        // u32 缓冲保证 MIB_TCPTABLE_OWNER_PID 的 4 字节对齐（u8 缓冲严格意义是 UB）
        let mut buf = vec![0u32; (size as usize).div_ceil(4)];
        let ret = GetExtendedTcpTable(
            Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
            &mut size,
            false,
            AF_INET.0 as u32,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        );
        if ret != NO_ERROR.0 {
            return None;
        }
        let table = buf.as_ptr() as *const MIB_TCPTABLE_OWNER_PID;
        let rows =
            std::slice::from_raw_parts((*table).table.as_ptr(), (*table).dwNumEntries as usize);
        Some(
            rows.iter()
                .map(|row| LocalListener {
                    port: local_port(row.dwLocalPort),
                    pid: row.dwOwningPid,
                })
                .collect(),
        )
    }
}

fn tcp6_listeners() -> Option<Vec<LocalListener>> {
    unsafe {
        let mut size = 0u32;
        let ret = GetExtendedTcpTable(
            None,
            &mut size,
            false,
            AF_INET6.0 as u32,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        );
        if ret == NO_ERROR.0 {
            return Some(Vec::new());
        }
        if ret != ERROR_INSUFFICIENT_BUFFER.0 {
            return None;
        }
        let mut buf = vec![0u32; (size as usize).div_ceil(4)];
        let ret = GetExtendedTcpTable(
            Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
            &mut size,
            false,
            AF_INET6.0 as u32,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        );
        if ret != NO_ERROR.0 {
            return None;
        }
        let table = buf.as_ptr() as *const MIB_TCP6TABLE_OWNER_PID;
        let rows =
            std::slice::from_raw_parts((*table).table.as_ptr(), (*table).dwNumEntries as usize);
        Some(
            rows.iter()
                .map(|row| LocalListener {
                    port: local_port(row.dwLocalPort),
                    pid: row.dwOwningPid,
                })
                .collect(),
        )
    }
}

pub fn listen_rows() -> Option<Vec<LocalListener>> {
    let v4 = tcp4_listeners();
    let v6 = tcp6_listeners();
    if v4.is_none() && v6.is_none() {
        return None;
    }
    let mut rows = v4.unwrap_or_default();
    rows.extend(v6.unwrap_or_default());
    rows.sort_unstable_by_key(|row| (row.port, row.pid));
    rows.dedup();
    Some(rows)
}

const ACCEL_PORTS: &[u16] = &[7890, 7897];

pub fn protocol_for_port(port: u16) -> ProxyProtocol {
    match port {
        1080 | 10808 => ProxyProtocol::Socks5,
        10809 | 8080 | 8888 | 3128 => ProxyProtocol::Http,
        _ => ProxyProtocol::Unknown,
    }
}

fn ordered_ports(system_port: Option<u16>) -> Vec<u16> {
    let mut order: Vec<u16> = Vec::with_capacity(1 + ACCEL_PORTS.len() + PROXY_PORTS.len());
    if let Some(port) = system_port {
        order.push(port);
    }
    order.extend_from_slice(ACCEL_PORTS);
    order.extend_from_slice(PROXY_PORTS);
    order
}

pub fn preferred_port(rows: &[LocalListener], system_port: Option<u16>) -> Option<u16> {
    ordered_ports(system_port)
        .into_iter()
        .find(|port| rows.iter().any(|row| row.port == *port))
}

pub fn candidate_listeners(rows: &[LocalListener], system_port: Option<u16>) -> Vec<Listener> {
    let mut out: Vec<Listener> = Vec::new();
    for port in ordered_ports(system_port) {
        if rows.iter().any(|row| row.port == port)
            && !out.iter().any(|listener| listener.port == port)
        {
            out.push(Listener {
                port,
                protocol: protocol_for_port(port),
            });
        }
    }
    out
}

/// 经本地代理端口建立 CONNECT 隧道，耗时即这条代理路径的时延
#[allow(dead_code)]
pub fn http_connect_probe(
    proxy_port: u16,
    host: &str,
    target_port: u16,
    timeout_ms: u64,
) -> ProbeResult {
    let target = format!("{host}:{target_port}");
    let outcome = probe_proxy(
        proxy_port,
        protocol_for_port(proxy_port),
        host,
        target_port,
        Duration::from_millis(timeout_ms),
    );
    if let (true, Some(ms)) = (outcome.ok, outcome.latency_ms) {
        return ProbeResult::ok(&target, ms as f64);
    }
    let reason = outcome.error.map(legacy_error).unwrap_or("tcp");
    ProbeResult::fail(&target, reason)
}

pub fn probe_proxy(
    proxy_port: u16,
    protocol: ProxyProtocol,
    host: &str,
    target_port: u16,
    timeout: Duration,
) -> ProbeOutcome {
    let deadline = Instant::now() + timeout;
    let socks_endpoint = protocol == ProxyProtocol::Socks5 || matches!(proxy_port, 1080 | 10808);
    let http_deadline = if socks_endpoint {
        Instant::now() + timeout / 2
    } else {
        deadline
    };
    let http_error = match http_tunnel(proxy_port, host, target_port, http_deadline) {
        Ok(ms) => return ProbeOutcome::ok(ms.round() as u32, Instant::now()),
        Err(error) => error,
    };
    if budget(deadline).is_err() {
        return ProbeOutcome::failed(http_error, Instant::now());
    }
    match socks5_tunnel(proxy_port, host, target_port, deadline) {
        Ok(ms) => ProbeOutcome::ok(ms.round() as u32, Instant::now()),
        Err(error) => {
            let reported = if error == ProbeError::ProxyRefused {
                error
            } else {
                http_error
            };
            ProbeOutcome::failed(reported, Instant::now())
        }
    }
}

pub fn probe_direct(host: &str, port: u16, timeout: Duration) -> ProbeOutcome {
    let Some(addr) = resolve(host, port) else {
        return ProbeOutcome::failed(ProbeError::Dns, Instant::now());
    };
    let start = Instant::now();
    match TcpStream::connect_timeout(&addr, timeout) {
        Ok(_) => ProbeOutcome::ok(
            (start.elapsed().as_secs_f64() * 1000.0).round() as u32,
            Instant::now(),
        ),
        Err(error) => ProbeOutcome::failed(io_error(&error), Instant::now()),
    }
}

#[allow(dead_code)]
fn legacy_error(error: ProbeError) -> &'static str {
    match error {
        ProbeError::Dns => "dns",
        ProbeError::Tcp => "tcp",
        ProbeError::Tls => "tls",
        ProbeError::Http => "bad-response",
        ProbeError::Timeout => "timeout",
        ProbeError::ProxyRefused => "proxy-closed",
    }
}

fn budget(deadline: Instant) -> Result<Duration, ProbeError> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        Err(ProbeError::Timeout)
    } else {
        Ok(left)
    }
}

fn io_error(error: &std::io::Error) -> ProbeError {
    match error.kind() {
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => ProbeError::Timeout,
        std::io::ErrorKind::ConnectionRefused => ProbeError::ProxyRefused,
        _ => ProbeError::Tcp,
    }
}

fn http_tunnel(
    proxy_port: u16,
    host: &str,
    target_port: u16,
    deadline: Instant,
) -> Result<f64, ProbeError> {
    let target = format!("{host}:{target_port}");
    let addr = SocketAddr::from(([127, 0, 0, 1], proxy_port));
    let start = Instant::now();
    let connect_timeout = budget(deadline)?;
    let mut stream =
        TcpStream::connect_timeout(&addr, connect_timeout).map_err(|error| io_error(&error))?;
    let left = budget(deadline)?;
    let _ = stream.set_read_timeout(Some(left));
    let _ = stream.set_write_timeout(Some(left));
    let request = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .map_err(|error| io_error(&error))?;
    let mut buf = [0u8; 96];
    match stream.read(&mut buf) {
        Ok(n) if n > 0 => {
            let head = String::from_utf8_lossy(&buf[..n]);
            if head.starts_with("HTTP/1.1 200") || head.starts_with("HTTP/1.0 200") {
                Ok(start.elapsed().as_secs_f64() * 1000.0)
            } else {
                Err(ProbeError::Http)
            }
        }
        Ok(_) => Err(ProbeError::Http),
        Err(error) => Err(io_error(&error)),
    }
}

fn socks5_tunnel(
    proxy_port: u16,
    host: &str,
    target_port: u16,
    deadline: Instant,
) -> Result<f64, ProbeError> {
    let addr = SocketAddr::from(([127, 0, 0, 1], proxy_port));
    let start = Instant::now();
    let connect_timeout = budget(deadline)?;
    let mut stream =
        TcpStream::connect_timeout(&addr, connect_timeout).map_err(|error| io_error(&error))?;
    let left = budget(deadline)?;
    let _ = stream.set_read_timeout(Some(left));
    let _ = stream.set_write_timeout(Some(left));
    stream
        .write_all(&[0x05, 0x01, 0x00])
        .map_err(|error| io_error(&error))?;
    let mut greeting = [0u8; 2];
    read_exact(&mut stream, &mut greeting)?;
    if greeting != [0x05, 0x00] {
        return Err(ProbeError::Http);
    }
    let name = &host.as_bytes()[..host.len().min(255)];
    let mut request = vec![0x05, 0x01, 0x00, 0x03, name.len() as u8];
    request.extend_from_slice(name);
    request.extend_from_slice(&target_port.to_be_bytes());
    stream
        .write_all(&request)
        .map_err(|error| io_error(&error))?;
    let mut reply = [0u8; 4];
    read_exact(&mut stream, &mut reply)?;
    if reply[0] != 0x05 {
        return Err(ProbeError::Http);
    }
    if reply[1] != 0x00 {
        return Err(ProbeError::ProxyRefused);
    }
    Ok(start.elapsed().as_secs_f64() * 1000.0)
}

fn read_exact(stream: &mut TcpStream, buf: &mut [u8]) -> Result<(), ProbeError> {
    match stream.read_exact(buf) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => Err(ProbeError::Http),
        Err(error) => Err(io_error(&error)),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcInfo {
    pub pid: u32,
    pub parent: u32,
    pub exe: String,
    pub path: Option<String>,
}

fn exe_name(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).to_lowercase()
}

fn process_path(pid: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        ok.then(|| String::from_utf16_lossy(&buf[..len as usize]))
    }
}

fn snapshot_processes() -> Option<Vec<ProcInfo>> {
    let mut out = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut e = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap, &mut e).is_ok() {
            loop {
                let exe = exe_name(&e.szExeFile);
                let generic = KNOWN.iter().any(|known| known.generic && known.exe == exe);
                out.push(ProcInfo {
                    pid: e.th32ProcessID,
                    parent: e.th32ParentProcessID,
                    path: if generic {
                        process_path(e.th32ProcessID)
                    } else {
                        None
                    },
                    exe,
                });
                if Process32NextW(snap, &mut e).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    (!out.is_empty()).then_some(out)
}

struct Known {
    exe: &'static str,
    label: &'static str,
    generic: bool,
}

/// 已知加速器：进程名（小写）→ 显示名。
/// SakuraCat 的代理端口由其 Clash 内核 core.exe 监听（resources/binary/win32/x64），
/// 不含内核进程就永远看不到"SakuraCat 加速中"。
const KNOWN: &[Known] = &[
    Known {
        exe: "sakuracat.exe",
        label: "SakuraCat",
        generic: false,
    },
    Known {
        exe: "core.exe",
        label: "SakuraCat",
        generic: true,
    },
    Known {
        exe: "steam++.exe",
        label: "Watt",
        generic: false,
    },
    Known {
        exe: "steam++.accelerator.exe",
        label: "Watt",
        generic: false,
    },
    Known {
        exe: "uu.exe",
        label: "UU",
        generic: false,
    },
    Known {
        exe: "uuaccelerator.exe",
        label: "UU",
        generic: false,
    },
];

const GENERIC_PATH_HINTS: &[&str] = &["sakuracat", "sakura", "clash", "mihomo", "netch"];

/// Watt 的 Hosts 加速模式不改端口、不挂代理，只在 hosts 里写
/// "# Steam++ Start ... # Steam++ End" 块；块内有未注释的条目才算在加速。
/// 停止加速后 Watt 会撤块；块内被注释掉的历史条目（Watt 卸载残留）不算。
fn hosts_block_active(text: &str) -> bool {
    let mut in_block = false;
    for line in text.lines() {
        let t = line.trim();
        if t.contains("Steam++ Start") || t.contains("Steam++ Hosts Start") {
            in_block = true;
            continue;
        }
        if t.contains("Steam++ End") || t.contains("Steam++ Hosts End") {
            in_block = false;
            continue;
        }
        if in_block && !t.is_empty() && !t.starts_with('#') {
            return true;
        }
    }
    false
}

fn watt_hosts_accelerating() -> bool {
    hosts_active().unwrap_or(false)
}

pub fn hosts_active() -> Option<bool> {
    let path = "C:\\Windows\\System32\\drivers\\etc\\hosts";
    // mtime 没变就不重读文件：Watt 写/撤块才会改 mtime
    let mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    if let Some(stamp) = mtime {
        if let Ok(g) = HOSTS_STATE.lock() {
            if g.0 == Some(stamp) {
                return Some(g.1);
            }
        }
    }
    let text = std::fs::read_to_string(path).ok()?;
    let active = hosts_block_active(&text);
    if let Ok(mut g) = HOSTS_STATE.lock() {
        *g = (mtime, active);
    }
    Some(active)
}

static HOSTS_STATE: Mutex<(Option<std::time::SystemTime>, bool)> = Mutex::new((None, false));

/// 这些 PID 名下是否有 LISTEN 状态的 TCP 端口（System/PAC 加速模式的信号）。
/// 只取 PID 列表，归属用定向 exe 查询，不做全量进程快照。
fn listener_pids() -> Vec<u32> {
    let Some(rows) = listen_rows() else {
        return Vec::new();
    };
    let mut pids: Vec<u32> = rows.into_iter().map(|row| row.pid).collect();
    pids.sort_unstable();
    pids.dedup();
    pids
}

/// 「在运行」展示用全量快照 10s 兜底；加速判定走 2s 廉价路径，不受它滞后。
type ProcCache = (Option<Instant>, Option<Arc<Vec<ProcInfo>>>);
static PROC_CACHE: Mutex<ProcCache> = Mutex::new((None, None));

fn cached_processes(max_age: Duration) -> Option<Arc<Vec<ProcInfo>>> {
    if let Ok(g) = PROC_CACHE.lock() {
        if let Some(at) = g.0 {
            match &g.1 {
                Some(snapshot) if at.elapsed() <= max_age => return Some(snapshot.clone()),
                None if at.elapsed() <= Duration::from_secs(2) => return None,
                _ => {}
            }
        }
    }
    let snapshot = snapshot_processes().map(Arc::new);
    if let Ok(mut g) = PROC_CACHE.lock() {
        *g = (Some(Instant::now()), snapshot.clone());
    }
    snapshot
}

fn processes_cached() -> Option<Arc<Vec<ProcInfo>>> {
    cached_processes(Duration::from_secs(10))
}

fn label_matches(known: &Known, proc: &ProcInfo, procs: &[ProcInfo]) -> bool {
    if !known.generic {
        return true;
    }
    if let Some(path) = &proc.path {
        let lower = path.to_ascii_lowercase();
        if GENERIC_PATH_HINTS.iter().any(|hint| lower.contains(hint)) {
            return true;
        }
    }
    procs
        .iter()
        .find(|candidate| candidate.pid == proc.parent)
        .is_some_and(|parent| {
            KNOWN
                .iter()
                .any(|other| !other.generic && other.exe == parent.exe)
        })
}

/// 监听 PID → 已知加速器标签（按 KNOWN 顺序、按标签去重）。
/// 纯函数：把"每 2s 逐个 OpenProcess 查 exe 名"换成一次进程快照查表。
fn accelerating_labels(pids: &[u32], procs: &[ProcInfo]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for known in KNOWN {
        let hit = procs.iter().any(|proc| {
            pids.contains(&proc.pid) && proc.exe == known.exe && label_matches(known, proc, procs)
        });
        if hit && !out.iter().any(|label| label == known.label) {
            out.push(known.label.to_string());
        }
    }
    out
}

pub fn running_labels(procs: &[ProcInfo]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for known in KNOWN {
        let hit = procs
            .iter()
            .any(|proc| proc.exe == known.exe && label_matches(known, proc, procs));
        if hit && !out.iter().any(|label| label == known.label) {
            out.push(known.label.to_string());
        }
    }
    out
}

/// 取进程快照；监听 PID 不在 10s 缓存里（新启动的加速器）就刷新一次。
/// 已退出的 PID 会一直"缺失"，所以只在快照确实超过 2s 时才全量重枚举，
/// 避免每 2s 触发一次进程枚举。
fn process_snapshot_for(pids: &[u32]) -> Arc<Vec<ProcInfo>> {
    let snapshot = processes_cached();
    let missing = match &snapshot {
        Some(procs) => pids
            .iter()
            .any(|pid| !procs.iter().any(|proc| proc.pid == *pid)),
        None => true,
    };
    if missing {
        if let Some(fresh) = cached_processes(Duration::from_secs(2)) {
            return fresh;
        }
    }
    snapshot.unwrap_or_else(|| Arc::new(Vec::new()))
}

fn hosts_accelerator(running: &[String], hosts_active: bool) -> Option<&'static str> {
    (hosts_active && running.iter().any(|label| label == "Watt")).then_some("Watt")
}

/// (运行中, 正在加速)。加速判定 2s 廉价路径：监听表 PID + 进程快照查表 +
/// hosts mtime 门控（新启动加速器 ≤2-3s 反映）；「在运行」展示同一份快照。
fn accelerator_state() -> (Vec<String>, Vec<String>) {
    let pids = listener_pids();
    let procs = process_snapshot_for(&pids);
    let mut accelerating = accelerating_labels(&pids, &procs);
    let running = running_labels(&procs);
    if let Some(label) = hosts_accelerator(&running, watt_hosts_accelerating()) {
        if !accelerating.iter().any(|other| other == label) {
            accelerating.push(label.to_string());
        }
    }
    (running, accelerating)
}

pub fn proxy_state() -> ProxyState {
    let system_port = system_proxy().endpoint.map(|endpoint| endpoint.port);
    let rows = listen_rows();
    let port = rows
        .as_ref()
        .and_then(|rows| preferred_port(rows, system_port));
    let (accelerators, accelerating) = accelerator_state();
    ProxyState {
        port,
        accelerators,
        accelerating,
    }
}

pub fn proxy_facts() -> ProxyFacts {
    let system = system_proxy();
    let rows = listen_rows();
    let system_port = system.endpoint.as_ref().map(|endpoint| endpoint.port);
    let listeners = rows
        .as_ref()
        .map(|rows| candidate_listeners(rows, system_port));
    let hosts = hosts_active();
    let target_reachable = match (hosts, rows.as_deref()) {
        (Some(true), Some(rows)) if rows.iter().any(|row| row.port == 80 || row.port == 443) => {
            Some(true)
        }
        _ => None,
    };
    ProxyFacts {
        system,
        listeners,
        accelerators: accelerator_processes(),
        hosts_block: hosts,
        target_reachable,
    }
}

pub fn accelerator_processes() -> Option<Vec<String>> {
    let procs = cached_processes(Duration::from_secs(2))?;
    Some(running_labels(&procs))
}

const SETTINGS_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Internet Settings";

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn system_proxy() -> SystemProxyFacts {
    unsafe {
        let mut key = HKEY::default();
        let path = wide(SETTINGS_KEY);
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(path.as_ptr()),
            None,
            KEY_QUERY_VALUE,
            &mut key,
        ) != ERROR_SUCCESS
        {
            return SystemProxyFacts::default();
        }
        let enabled = read_dword(key, "ProxyEnable").map(|value| value != 0);
        let server = read_string(key, "ProxyServer");
        let pac = read_string(key, "AutoConfigURL").filter(|url| !url.trim().is_empty());
        let _ = RegCloseKey(key);
        SystemProxyFacts {
            enabled,
            endpoint: server.as_deref().and_then(parse_proxy_server),
            pac_url: pac,
        }
    }
}

fn read_dword(key: HKEY, name: &str) -> Option<u32> {
    unsafe {
        let name = wide(name);
        let mut kind = REG_DWORD;
        let mut len = 0u32;
        let ret = RegQueryValueExW(
            key,
            PCWSTR(name.as_ptr()),
            None,
            Some(&mut kind),
            None,
            Some(&mut len),
        );
        if ret != ERROR_SUCCESS || kind != REG_DWORD || len < 4 {
            return None;
        }
        let mut buf = [0u8; 4];
        let mut read = 4u32;
        let ret = RegQueryValueExW(
            key,
            PCWSTR(name.as_ptr()),
            None,
            Some(&mut kind),
            Some(buf.as_mut_ptr()),
            Some(&mut read),
        );
        (ret == ERROR_SUCCESS).then(|| u32::from_le_bytes(buf))
    }
}

fn read_string(key: HKEY, name: &str) -> Option<String> {
    unsafe {
        let name = wide(name);
        let mut kind = REG_SZ;
        let mut len = 0u32;
        let ret = RegQueryValueExW(
            key,
            PCWSTR(name.as_ptr()),
            None,
            Some(&mut kind),
            None,
            Some(&mut len),
        );
        if ret != ERROR_SUCCESS || kind != REG_SZ || len < 2 {
            return None;
        }
        let mut buf = vec![0u8; len as usize];
        let mut read = len;
        let ret = RegQueryValueExW(
            key,
            PCWSTR(name.as_ptr()),
            None,
            Some(&mut kind),
            Some(buf.as_mut_ptr()),
            Some(&mut read),
        );
        if ret != ERROR_SUCCESS {
            return None;
        }
        let units: Vec<u16> = buf[..read as usize]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .take_while(|unit| *unit != 0)
            .collect();
        Some(String::from_utf16_lossy(&units))
    }
}

pub fn parse_proxy_server(raw: &str) -> Option<ProxyEndpoint> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if !raw.contains('=') {
        return parse_endpoint(raw, ProxyProtocol::Http);
    }
    let mut http = None;
    let mut https = None;
    let mut socks = None;
    let mut any = None;
    for part in raw.split(';') {
        let Some((scheme, address)) = part.split_once('=') else {
            continue;
        };
        let scheme = scheme.trim().to_ascii_lowercase();
        let Some(endpoint) = parse_endpoint(address.trim(), protocol_for_scheme(&scheme)) else {
            continue;
        };
        match scheme.as_str() {
            "http" => http = http.or(Some(endpoint)),
            "https" => https = https.or(Some(endpoint)),
            "socks" | "socks5" | "socks4" => socks = socks.or(Some(endpoint)),
            _ => any = any.or(Some(endpoint)),
        }
    }
    http.or(https).or(socks).or(any)
}

fn protocol_for_scheme(scheme: &str) -> ProxyProtocol {
    match scheme {
        "socks" | "socks5" | "socks4" => ProxyProtocol::Socks5,
        "http" | "https" => ProxyProtocol::Http,
        _ => ProxyProtocol::Unknown,
    }
}

fn parse_endpoint(address: &str, protocol: ProxyProtocol) -> Option<ProxyEndpoint> {
    let address = address.trim();
    let address = address
        .strip_prefix("http://")
        .or_else(|| address.strip_prefix("https://"))
        .or_else(|| address.strip_prefix("socks5://"))
        .or_else(|| address.strip_prefix("socks://"))
        .unwrap_or(address);
    let (host, port) = address.rsplit_once(':')?;
    let host = host.trim().trim_start_matches('[').trim_end_matches(']');
    if host.is_empty() {
        return None;
    }
    let port: u16 = port.trim().parse().ok()?;
    if port == 0 {
        return None;
    }
    Some(ProxyEndpoint {
        host: host.to_string(),
        port,
        protocol,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProbePause {
    Disabled,
    Battery,
    Metered,
    NoPath,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProbeDecision {
    Paused(ProbePause),
    Wait,
    Due,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProbeContext {
    pub power: PowerSource,
    pub metered: Option<bool>,
    pub proxy_port: Option<u16>,
    pub accelerator_changing: bool,
}

impl ProbeContext {
    pub fn from_facts(facts: &crate::facts::SystemFacts) -> Self {
        let proxy_port = facts
            .proxy
            .listeners
            .as_ref()
            .and_then(|listeners| listeners.first())
            .map(|listener| listener.port);
        let accelerator_changing = facts.proxy.hosts_block == Some(true)
            && facts
                .proxy
                .accelerators
                .as_ref()
                .is_some_and(|accelerators| !accelerators.is_empty());
        Self {
            power: facts.env.power,
            metered: facts.env.metered,
            proxy_port,
            accelerator_changing,
        }
    }
}

pub fn pause_reason(context: &ProbeContext, policy: &ProbePolicy) -> Option<ProbePause> {
    if !policy.enabled {
        return Some(ProbePause::Disabled);
    }
    if context.power == PowerSource::Battery && !policy.allow_on_battery {
        return Some(ProbePause::Battery);
    }
    if context.metered == Some(true) && !policy.allow_on_metered {
        return Some(ProbePause::Metered);
    }
    if context.proxy_port.is_none() && !context.accelerator_changing {
        return Some(ProbePause::NoPath);
    }
    None
}

fn next_rand(seed: &mut u64) -> u64 {
    let mut x = *seed;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *seed = x;
    x
}

pub fn jittered(interval: Duration, seed: &mut u64) -> Duration {
    let spread = interval.div_f32(2.0).min(Duration::from_secs(5));
    let span = spread.as_millis() as u64 * 2 + 1;
    let offset = Duration::from_millis(next_rand(seed) % span);
    interval + offset - spread
}

pub struct ProbeEngine {
    next_at: Option<Instant>,
    seed: u64,
}

impl ProbeEngine {
    pub fn new(seed: u64) -> Self {
        Self {
            next_at: None,
            seed: seed | 1,
        }
    }

    pub fn decision(
        &self,
        context: &ProbeContext,
        policy: &ProbePolicy,
        now: Instant,
    ) -> ProbeDecision {
        if let Some(reason) = pause_reason(context, policy) {
            return ProbeDecision::Paused(reason);
        }
        match self.next_at {
            Some(at) if now < at => ProbeDecision::Wait,
            _ => ProbeDecision::Due,
        }
    }

    pub fn mark_done(&mut self, policy: &ProbePolicy, now: Instant) {
        self.next_at = Some(now + jittered(policy.interval, &mut self.seed));
    }

    #[allow(dead_code)]
    pub fn reset(&mut self) {
        self.next_at = None;
    }
}

#[allow(dead_code)]
pub fn run_probe() -> ProbePayload {
    // 直连时延用一个国内可达目标，避免"被墙"把延迟变成红线；
    // 代理路径则测真实用途（github），这才是有意义的对比。
    let direct = tcp_probe("www.baidu.com", 443, 3000);
    let proxy = proxy_state();
    let via = proxy
        .port
        .map(|p| http_connect_probe(p, "github.com", 443, 5000));
    ProbePayload {
        direct,
        proxy,
        via,
        battery: on_battery(),
    }
}

/// 从未成功外网探测时的基础载荷（电池冷启动 / 启动初期）：
/// 直连时延显示"暂停"，本地代理/加速器状态现算。
#[allow(dead_code)]
pub fn offline_payload() -> ProbePayload {
    ProbePayload {
        direct: ProbeResult::fail("www.baidu.com:443", "paused"),
        proxy: proxy_state(),
        via: None,
        battery: on_battery(),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        accelerating_labels, candidate_listeners, hosts_accelerator, hosts_block_active, jittered,
        parse_proxy_server, pause_reason, preferred_port, running_labels, LocalListener,
        ProbeContext, ProbeDecision, ProbeEngine, ProbePause, ProcInfo,
    };
    use crate::facts::{PowerSource, ProbePolicy, ProxyProtocol};
    use std::time::{Duration, Instant};

    fn procs(v: &[(&str, u32)]) -> Vec<ProcInfo> {
        v.iter()
            .map(|(exe, pid)| ProcInfo {
                pid: *pid,
                parent: 0,
                exe: (*exe).to_string(),
                path: None,
            })
            .collect()
    }

    fn context() -> ProbeContext {
        ProbeContext {
            power: PowerSource::Ac,
            metered: None,
            proxy_port: Some(7890),
            accelerator_changing: false,
        }
    }

    #[test]
    fn accelerating_labels_match_known_exes() {
        let pids = [10, 20, 30];
        let procs = vec![
            ProcInfo {
                pid: 10,
                parent: 0,
                exe: "sakuracat.exe".to_string(),
                path: None,
            },
            ProcInfo {
                pid: 20,
                parent: 0,
                exe: "core.exe".to_string(),
                path: Some(r"C:\Program Files\SakuraCat\core.exe".to_string()),
            },
            ProcInfo {
                pid: 30,
                parent: 0,
                exe: "chrome.exe".to_string(),
                path: None,
            },
        ];
        assert_eq!(accelerating_labels(&pids, &procs), vec!["SakuraCat"]);
    }

    #[test]
    fn accelerating_labels_dedup_and_keep_known_order() {
        let pids = [1, 2, 3];
        let procs = procs(&[
            ("steam++.accelerator.exe", 2),
            ("uu.exe", 3),
            ("steam++.exe", 1),
        ]);
        assert_eq!(accelerating_labels(&pids, &procs), vec!["Watt", "UU"]);
    }

    #[test]
    fn accelerating_labels_ignore_processes_without_listener() {
        let pids = [1];
        let procs = procs(&[("sakuracat.exe", 2)]);
        assert!(accelerating_labels(&pids, &procs).is_empty());
    }

    #[test]
    fn generic_core_exe_needs_a_path_or_accelerator_parent() {
        let pids = [20];
        let unrelated = vec![ProcInfo {
            pid: 20,
            parent: 1,
            exe: "core.exe".to_string(),
            path: Some(r"C:\tools\core.exe".to_string()),
        }];
        assert!(accelerating_labels(&pids, &unrelated).is_empty());

        let by_path = vec![ProcInfo {
            pid: 20,
            parent: 1,
            exe: "core.exe".to_string(),
            path: Some(r"C:\Program Files\SakuraCat\core.exe".to_string()),
        }];
        assert_eq!(accelerating_labels(&pids, &by_path), vec!["SakuraCat"]);

        let by_parent = vec![
            ProcInfo {
                pid: 20,
                parent: 10,
                exe: "core.exe".to_string(),
                path: None,
            },
            ProcInfo {
                pid: 10,
                parent: 1,
                exe: "sakuracat.exe".to_string(),
                path: None,
            },
        ];
        assert_eq!(accelerating_labels(&pids, &by_parent), vec!["SakuraCat"]);
    }

    #[test]
    fn running_accelerator_is_reported_without_a_listener() {
        let procs = procs(&[("steam++.exe", 5)]);
        assert_eq!(running_labels(&procs), vec!["Watt"]);
        assert!(accelerating_labels(&[9], &procs).is_empty());
    }

    #[test]
    fn hosts_acceleration_requires_the_process_to_be_running() {
        let watt = vec!["Watt".to_string()];
        assert_eq!(hosts_accelerator(&watt, true), Some("Watt"));
        assert_eq!(hosts_accelerator(&watt, false), None);
        assert_eq!(hosts_accelerator(&[], true), None);
        let sakura = vec!["SakuraCat".to_string()];
        assert_eq!(hosts_accelerator(&sakura, true), None);
    }

    #[test]
    fn system_proxy_server_plain_and_per_protocol_forms_parse() {
        let plain = parse_proxy_server("127.0.0.1:7897").expect("plain endpoint");
        assert_eq!(plain.host, "127.0.0.1");
        assert_eq!(plain.port, 7897);
        assert_eq!(plain.protocol, ProxyProtocol::Http);

        let mixed =
            parse_proxy_server("http=127.0.0.1:8888;https=127.0.0.1:8443").expect("mixed form");
        assert_eq!(mixed.port, 8888);

        let socks = parse_proxy_server("socks=127.0.0.1:1080").expect("socks form");
        assert_eq!(socks.port, 1080);
        assert_eq!(socks.protocol, ProxyProtocol::Socks5);

        assert!(parse_proxy_server("").is_none());
        assert!(parse_proxy_server("localhost").is_none());
    }

    #[test]
    fn candidate_order_prefers_system_then_accelerator_then_common_ports() {
        let rows = [
            LocalListener { port: 1080, pid: 1 },
            LocalListener { port: 7890, pid: 2 },
            LocalListener { port: 8888, pid: 3 },
        ];
        assert_eq!(preferred_port(&rows, Some(8888)), Some(8888));
        assert_eq!(preferred_port(&rows, None), Some(7890));

        let listeners = candidate_listeners(&rows, Some(8888));
        assert_eq!(
            listeners
                .iter()
                .map(|listener| listener.port)
                .collect::<Vec<_>>(),
            vec![8888, 7890, 1080]
        );
        assert_eq!(listeners[0].protocol, ProxyProtocol::Http);
        assert_eq!(listeners[2].protocol, ProxyProtocol::Socks5);
        assert_eq!(
            preferred_port(&[LocalListener { port: 1234, pid: 1 }], None),
            None
        );
    }

    #[test]
    fn probe_context_reads_the_proxy_path_from_facts() {
        use crate::facts::{Listener, PowerSource, ProxyFacts, SystemFacts};

        let now = Instant::now();
        let mut facts = SystemFacts::unknown(now);
        assert_eq!(
            ProbeContext::from_facts(&facts),
            ProbeContext {
                power: PowerSource::Unknown,
                metered: None,
                proxy_port: None,
                accelerator_changing: false,
            }
        );

        facts.proxy = ProxyFacts {
            system: Default::default(),
            listeners: Some(vec![Listener {
                port: 8888,
                protocol: ProxyProtocol::Http,
            }]),
            accelerators: Some(Vec::new()),
            hosts_block: Some(true),
            target_reachable: None,
        };
        let context = ProbeContext::from_facts(&facts);
        assert_eq!(context.proxy_port, Some(8888));
        assert!(!context.accelerator_changing);

        facts.proxy.accelerators = Some(vec!["Watt".to_string()]);
        assert!(ProbeContext::from_facts(&facts).accelerator_changing);
    }

    #[test]
    fn battery_metered_and_missing_path_pause_probing() {
        let policy = ProbePolicy::default();
        let mut ctx = context();

        ctx.power = PowerSource::Battery;
        assert_eq!(pause_reason(&ctx, &policy), Some(ProbePause::Battery));

        ctx.power = PowerSource::Ac;
        ctx.metered = Some(true);
        assert_eq!(pause_reason(&ctx, &policy), Some(ProbePause::Metered));

        ctx.metered = None;
        ctx.proxy_port = None;
        assert_eq!(pause_reason(&ctx, &policy), Some(ProbePause::NoPath));

        ctx.accelerator_changing = true;
        assert_eq!(pause_reason(&ctx, &policy), None);

        let mut disabled = policy.clone();
        disabled.enabled = false;
        assert_eq!(pause_reason(&ctx, &disabled), Some(ProbePause::Disabled));
    }

    #[test]
    fn allowing_battery_and_metered_removes_the_pause() {
        let policy = ProbePolicy {
            allow_on_battery: true,
            allow_on_metered: true,
            ..Default::default()
        };
        let context = ProbeContext {
            power: PowerSource::Battery,
            metered: Some(true),
            proxy_port: Some(1080),
            accelerator_changing: false,
        };
        assert_eq!(pause_reason(&context, &policy), None);
    }

    #[test]
    fn probing_waits_for_the_next_period() {
        let policy = ProbePolicy::default();
        let mut engine = ProbeEngine::new(7);
        let t0 = Instant::now();

        assert_eq!(engine.decision(&context(), &policy, t0), ProbeDecision::Due);
        engine.mark_done(&policy, t0);
        assert_eq!(
            engine.decision(&context(), &policy, t0 + Duration::from_secs(24)),
            ProbeDecision::Wait
        );
        assert_eq!(
            engine.decision(&context(), &policy, t0 + Duration::from_secs(36)),
            ProbeDecision::Due
        );
    }

    #[test]
    fn jitter_stays_within_five_seconds_of_thirty() {
        let mut seed = 99;
        for _ in 0..1000 {
            let period = jittered(Duration::from_secs(30), &mut seed);
            assert!(period >= Duration::from_secs(25), "period {period:?}");
            assert!(period <= Duration::from_secs(35), "period {period:?}");
        }
    }

    #[test]
    fn active_block_is_accelerating() {
        let text = "# junk\n# Steam++ Start\n127.0.0.1 github.com\n# Steam++ End\n";
        assert!(hosts_block_active(text));
    }

    #[test]
    fn commented_entries_do_not_count() {
        // Watt 停止/卸载后残留的注释条目不算加速
        let text = "# Steam++ Start\n#127.0.0.1 github.com\n# Steam++ End\n";
        assert!(!hosts_block_active(text));
    }

    #[test]
    fn no_block_is_not_accelerating() {
        assert!(!hosts_block_active("127.0.0.1 localhost\n"));
    }

    #[test]
    fn empty_block_is_not_accelerating() {
        assert!(!hosts_block_active("# Steam++ Start\n# Steam++ End\n"));
    }

    #[test]
    fn entry_after_end_marker_does_not_count() {
        let text = "# Steam++ Start\n# Steam++ End\n127.0.0.1 github.com\n";
        assert!(!hosts_block_active(text));
    }

    #[test]
    fn hosts_variant_marker_matches() {
        let text = "# Steam++ Hosts Start\n127.0.0.1 github.com\n# Steam++ Hosts End\n";
        assert!(hosts_block_active(text));
    }
}
