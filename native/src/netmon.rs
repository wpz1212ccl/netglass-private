//! 接口枚举、默认路由识别、字节计数差分。
//!
//! 事实依据（本机实测，见 docs/adr/0002）：
//! - 拨号连接不是 NDIS 适配器，Get-NetAdapterStatistics 里没有它；
//!   必须用 GetIfTable2 / GetIfEntry2 才能拿到 64 位计数。
//! - 同一时刻只有一个接口承载默认路由；"总计"只统计它。

#![allow(dead_code)]

use std::collections::HashMap;
use std::time::{Duration, Instant};

use windows::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetIfEntry2, GetIfTable2, GetIpForwardTable2, GetIpInterfaceEntry, MIB_IF_ROW2,
    MIB_IF_TABLE2, MIB_IPFORWARD_TABLE2, MIB_IPINTERFACE_ROW,
};
use windows::Win32::NetworkManagement::Ndis::NET_LUID_LH;
use windows::Win32::Networking::WinSock::{ADDRESS_FAMILY, AF_INET, AF_INET6};

use crate::facts::{EgressAdapter, EgressFacts, EgressKind, LinkCandidate, RouteFacts};

const IF_TYPE_ETHERNET_CSMACD: u32 = 6;
const IF_TYPE_PPP: u32 = 23;
const IF_TYPE_IEEE80211: u32 = 71;

const IF_OPER_STATUS_UP: i32 = 1;
const NET_IF_CONNECTION_DIALUP: i32 = 1;
const MEDIA_CONNECTED: i32 = 1;

const VIRTUAL_HINTS: &[&str] = &[
    "virtualbox",
    "vmware",
    "hyper-v",
    "vethernet",
    "wsl",
    "loopback",
    "bluetooth",
    "蓝牙",
    "npcap",
    "tap-windows",
    "tap-win32",
    "teredo",
    "isatap",
    "ip-https",
    "6to4",
    "wan miniport",
    "内核调试",
];

#[derive(Clone, Debug)]
pub struct IfaceSample {
    pub id: u32,
    pub alias: String,
    pub kind: &'static str,
    pub state: &'static str,
    pub down: f64,
    pub up: f64,
    pub link_mbps: Option<f64>,
}

#[derive(Clone, Debug)]
pub struct Sample {
    pub ts: u64,
    pub primary_id: Option<u32>,
    pub total_down: f64,
    pub total_up: f64,
    pub ifaces: Vec<IfaceSample>,
}

struct Row {
    index: u32,
    alias: String,
    kind: &'static str,
    up: bool,
    in_octets: u64,
    out_octets: u64,
    link_bps: u64,
}

fn wide_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).trim().to_string()
}

fn classify(if_type: u32, conn_type: i32, alias: &str) -> Option<&'static str> {
    let lower = alias.to_lowercase();
    let is_virtual = VIRTUAL_HINTS.iter().any(|h| lower.contains(h));

    // 本机实测：拨号接口的 ConnectionType 报 3（MAXIMUM），不是文档里的 DialUp(1)。
    // 因此只按 IfType=PPP 判定，ConnectionType 不可靠。
    if if_type == IF_TYPE_PPP {
        return Some("dialup");
    }
    let _ = conn_type;
    if is_virtual && if_type != IF_TYPE_PPP {
        if lower.contains("wintun") || lower.contains("mihomo") || lower.contains("sakura") {
            return Some("tun");
        }
        return None;
    }
    match if_type {
        IF_TYPE_IEEE80211 => Some("wifi"),
        IF_TYPE_ETHERNET_CSMACD => Some("ethernet"),
        _ => None,
    }
}

fn enumerate() -> Vec<Row> {
    let mut out = Vec::new();
    unsafe {
        let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        if GetIfTable2(&mut table).0 != 0 || table.is_null() {
            return out;
        }
        let t = &*table;
        let rows = std::slice::from_raw_parts(t.Table.as_ptr(), t.NumEntries as usize);
        for row in rows {
            // bit1 = FilterInterface：WFP / QoS / Native WiFi Filter 等轻量过滤层
            // 会被 GetIfTable2 当成独立接口列出来，必须剔除，否则会污染候选列表。
            if row.InterfaceAndOperStatusFlags._bitfield & 0x02 != 0 {
                continue;
            }
            let alias = wide_to_string(&row.Alias);
            // Wi-Fi Direct 虚拟适配器（"本地连接* N"）不是真实出口
            if alias.contains("本地连接*") {
                continue;
            }
            let kind = match classify(row.Type, row.ConnectionType.0, &alias) {
                Some(k) => k,
                None => continue,
            };
            out.push(Row {
                index: row.InterfaceIndex,
                alias,
                kind,
                up: row.OperStatus.0 == IF_OPER_STATUS_UP
                    && row.MediaConnectState.0 == MEDIA_CONNECTED,
                in_octets: row.InOctets,
                out_octets: row.OutOctets,
                link_bps: row.ReceiveLinkSpeed,
            });
        }
        FreeMibTable(table as *const core::ffi::c_void);
    }
    out
}

/// 接口自身的度量值。路由表里的 Metric 不含它，必须相加才是系统真正比较的值。
fn iface_metric(idx: u32) -> u32 {
    iface_metric_for(AF_INET, idx)
}

fn iface_metric_for(family: ADDRESS_FAMILY, idx: u32) -> u32 {
    unsafe {
        let mut row = MIB_IPINTERFACE_ROW {
            Family: family,
            InterfaceIndex: idx,
            ..Default::default()
        };
        if GetIpInterfaceEntry(&mut row).0 == 0 {
            row.Metric
        } else {
            0
        }
    }
}

/// 默认路由指向的接口索引：只在前缀长度 0、且接口确实已连通的候选里选有效度量最小的。
pub fn primary_index(connected: &[u32]) -> Option<u32> {
    unsafe {
        let mut table: *mut MIB_IPFORWARD_TABLE2 = std::ptr::null_mut();
        if GetIpForwardTable2(AF_INET, &mut table).0 != 0 || table.is_null() {
            return None;
        }
        let t = &*table;
        let rows = std::slice::from_raw_parts(t.Table.as_ptr(), t.NumEntries as usize);
        let mut best: Option<(u32, u32)> = None;
        for row in rows {
            if row.DestinationPrefix.PrefixLength != 0 || row.Loopback {
                continue;
            }
            let idx = row.InterfaceIndex;
            if idx == 0 || !connected.contains(&idx) {
                continue;
            }
            let m = row.Metric.saturating_add(iface_metric(idx));
            best = match best {
                Some((bm, _)) if bm <= m => best,
                _ => Some((m, idx)),
            };
        }
        FreeMibTable(table as *const core::ffi::c_void);
        best.map(|(_, idx)| idx)
    }
}

/// 调试用：把所有接口行原样写进临时目录，便于核对状态字段。
#[cfg(debug_assertions)]
pub fn dump() {
    let mut out = String::new();
    unsafe {
        let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        if GetIfTable2(&mut table).0 != 0 || table.is_null() {
            return;
        }
        let t = &*table;
        let rows = std::slice::from_raw_parts(t.Table.as_ptr(), t.NumEntries as usize);
        for row in rows {
            out.push_str(&format!(
                "idx={:<3} type={:<3} conn={:<2} oper={:<2} media={:<2} alias={}\n",
                row.InterfaceIndex,
                row.Type,
                row.ConnectionType.0,
                row.OperStatus.0,
                row.MediaConnectState.0,
                wide_to_string(&row.Alias),
            ));
        }
        FreeMibTable(table as *const core::ffi::c_void);

        out.push_str("\n--- default routes ---\n");
        let mut rtable: *mut MIB_IPFORWARD_TABLE2 = std::ptr::null_mut();
        if GetIpForwardTable2(AF_INET, &mut rtable).0 == 0 && !rtable.is_null() {
            let rt = &*rtable;
            let rrows = std::slice::from_raw_parts(rt.Table.as_ptr(), rt.NumEntries as usize);
            for r in rrows {
                if r.DestinationPrefix.PrefixLength == 0 {
                    out.push_str(&format!(
                        "ifindex={:<3} metric={:<5} loopback={}\n",
                        r.InterfaceIndex, r.Metric, r.Loopback
                    ));
                }
            }
            FreeMibTable(rtable as *const core::ffi::c_void);
        }
    }
    let _ = std::fs::write(std::env::temp_dir().join("netglass-dump.txt"), out);
}

/// 只读单个接口的计数器。比 GetIfTable2 重枚举 47 条便宜得多（~80 µs）。
fn read_row(index: u32) -> Option<(u64, u64, bool, u64)> {
    unsafe {
        let mut row = MIB_IF_ROW2 {
            InterfaceIndex: index,
            ..Default::default()
        };
        if GetIfEntry2(&mut row).0 != 0 {
            return None;
        }
        let is_up =
            row.OperStatus.0 == IF_OPER_STATUS_UP && row.MediaConnectState.0 == MEDIA_CONNECTED;
        Some((row.InOctets, row.OutOctets, is_up, row.ReceiveLinkSpeed))
    }
}

struct Cached {
    index: u32,
    alias: String,
    kind: &'static str,
}

pub struct Sampler {
    prev: HashMap<u32, (u64, u64, Instant)>,
    cached: Vec<Cached>,
    last_discover: Option<Instant>,
    primary: Option<u32>,
    last_primary: Option<Instant>,
}

impl Sampler {
    pub fn new() -> Self {
        Self {
            prev: HashMap::new(),
            cached: Vec::new(),
            last_discover: None,
            primary: None,
            last_primary: None,
        }
    }

    pub fn sample(&mut self, full: bool) -> Sample {
        let now = Instant::now();

        // 接口表 60 秒重建一次：接口增删/重播远比这慢，
        // 每秒重枚举整张表是空闲 CPU 的主要来源。
        let need_discover = self.cached.is_empty()
            || self
                .last_discover
                .map(|t| now.duration_since(t).as_secs_f64() > 60.0)
                .unwrap_or(true);
        if need_discover {
            self.cached = enumerate()
                .into_iter()
                .map(|r| Cached {
                    index: r.index,
                    alias: r.alias,
                    kind: r.kind,
                })
                .collect();
            self.last_discover = Some(now);
            self.last_primary = None;
        }

        let mut rows: Vec<(u32, u64, u64, bool, u64)> = Vec::with_capacity(self.cached.len());
        let mut lost = false;
        for c in &self.cached {
            match read_row(c.index) {
                Some((i, o, is_up, link)) => rows.push((c.index, i, o, is_up, link)),
                None => lost = true,
            }
        }
        if lost {
            self.cached.clear();
            self.last_discover = None;
        }

        // 默认路由 5 秒核对一次
        if self
            .last_primary
            .map(|t| now.duration_since(t).as_secs_f64() > 5.0)
            .unwrap_or(true)
        {
            let connected: Vec<u32> = rows.iter().filter(|r| r.3).map(|r| r.0).collect();
            self.primary = primary_index(&connected);
            self.last_primary = Some(now);
        }
        let primary = self.primary;

        if !full {
            // 隐藏态只维护计数差分，不构建载荷：省每秒的 Vec/String 分配
            return Sample {
                ts: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0),
                primary_id: primary,
                total_down: 0.0,
                total_up: 0.0,
                ifaces: Vec::new(),
            };
        }

        let mut ifaces = Vec::with_capacity(rows.len());
        for (idx, in_octets, out_octets, is_up, link_bps) in rows {
            let (alias, kind) = match self.cached.iter().find(|c| c.index == idx) {
                Some(m) => (m.alias.clone(), m.kind),
                None => (String::new(), "ethernet"),
            };

            let (down, up) = match self.prev.get(&idx) {
                Some((pi, po, pt)) => {
                    let secs = now.duration_since(*pt).as_secs_f64().max(0.001);
                    let backward = in_octets < *pi || out_octets < *po;
                    if backward || secs > 10.0 {
                        (0.0, 0.0)
                    } else {
                        (
                            (in_octets - *pi) as f64 / secs,
                            (out_octets - *po) as f64 / secs,
                        )
                    }
                }
                None => (0.0, 0.0),
            };

            self.prev.insert(idx, (in_octets, out_octets, now));

            ifaces.push(IfaceSample {
                id: idx,
                alias,
                kind,
                state: if is_up { "up" } else { "down" },
                down,
                up,
                link_mbps: if link_bps > 0 {
                    Some(link_bps as f64 / 1_000_000.0)
                } else {
                    None
                },
            });
        }

        let live: Vec<u32> = ifaces.iter().map(|i| i.id).collect();
        self.prev.retain(|k, _| live.contains(k));

        let (total_down, total_up) = match primary {
            Some(pid) => ifaces
                .iter()
                .find(|i| i.id == pid)
                .map(|i| (i.down, i.up))
                .unwrap_or((0.0, 0.0)),
            None => (0.0, 0.0),
        };

        Sample {
            ts: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0),
            primary_id: primary,
            total_down,
            total_up,
            ifaces,
        }
    }
}

const DISCOVER_TTL: Duration = Duration::from_secs(60);
const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;
const IF_TYPE_TUNNEL: u32 = 131;

const TRANSITION_HINTS: &[&str] = &[
    "teredo",
    "isatap",
    "ip-https",
    "6to4",
    "6rd",
    "loopback",
    "bluetooth",
    "蓝牙",
    "npcap",
    "wsl",
    "内核调试",
];

const TUN_HINTS: &[&str] = &[
    "wintun",
    "mihomo",
    "clash",
    "sing-box",
    "singbox",
    "v2ray",
    "xray",
    "nekoray",
    "sakura",
    "netch",
    "tap-windows",
    "tap-win32",
];

const VPN_HINTS: &[&str] = &[
    "vpn",
    "wireguard",
    "openvpn",
    "openconnect",
    "tailscale",
    "zerotier",
    "anyconnect",
    "fortinet",
    "sangfor",
    "easyconnect",
    "globalprotect",
    "sstp",
    "l2tp",
    "pptp",
    "ikev2",
    "softether",
];

const VM_HINTS: &[&str] = &[
    "virtualbox",
    "vbox",
    "vmware",
    "hyper-v",
    "vethernet",
    "parallels",
];

#[derive(Clone, Debug)]
struct LinkRow {
    luid: u64,
    alias: String,
    kind: EgressKind,
    virtual_only: bool,
    up: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RouteRow {
    luid: u64,
    index: u32,
    metric: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum KindClass {
    Skip,
    Link(EgressKind, bool),
}

fn classify_kind(if_type: u32, text: &str) -> KindClass {
    let lower = text.to_lowercase();
    if if_type == IF_TYPE_SOFTWARE_LOOPBACK
        || TRANSITION_HINTS.iter().any(|hint| lower.contains(hint))
    {
        return KindClass::Skip;
    }
    if VPN_HINTS.iter().any(|hint| lower.contains(hint)) {
        return KindClass::Link(EgressKind::Vpn, true);
    }
    if TUN_HINTS.iter().any(|hint| lower.contains(hint)) {
        return KindClass::Link(EgressKind::Tun, true);
    }
    if VM_HINTS.iter().any(|hint| lower.contains(hint)) {
        return KindClass::Link(EgressKind::Ethernet, true);
    }
    if if_type == IF_TYPE_TUNNEL {
        return KindClass::Link(EgressKind::Tun, true);
    }
    match if_type {
        IF_TYPE_PPP => KindClass::Link(EgressKind::Dialup, false),
        IF_TYPE_IEEE80211 => KindClass::Link(EgressKind::Wifi, false),
        IF_TYPE_ETHERNET_CSMACD => KindClass::Link(EgressKind::Ethernet, false),
        _ => KindClass::Link(EgressKind::Unknown, true),
    }
}

fn enumerate_links() -> Option<Vec<LinkRow>> {
    unsafe {
        let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        if GetIfTable2(&mut table).0 != 0 || table.is_null() {
            return None;
        }
        let t = &*table;
        let rows = std::slice::from_raw_parts(t.Table.as_ptr(), t.NumEntries as usize);
        let mut out = Vec::new();
        for row in rows {
            if row.InterfaceAndOperStatusFlags._bitfield & 0x02 != 0 {
                continue;
            }
            let alias = wide_to_string(&row.Alias);
            if alias.contains("本地连接*") {
                continue;
            }
            let description = wide_to_string(&row.Description);
            let text = format!("{alias} {description}");
            let (kind, virtual_only) = match classify_kind(row.Type, &text) {
                KindClass::Skip => continue,
                KindClass::Link(kind, virtual_only) => (kind, virtual_only),
            };
            let luid = row.InterfaceLuid.Value;
            if luid == 0 {
                continue;
            }
            out.push(LinkRow {
                luid,
                alias,
                kind,
                virtual_only,
                up: row.OperStatus.0 == IF_OPER_STATUS_UP
                    && row.MediaConnectState.0 == MEDIA_CONNECTED,
            });
        }
        FreeMibTable(table as *const core::ffi::c_void);
        Some(out)
    }
}

fn default_routes(family: ADDRESS_FAMILY) -> Option<Vec<RouteRow>> {
    unsafe {
        let mut table: *mut MIB_IPFORWARD_TABLE2 = std::ptr::null_mut();
        if GetIpForwardTable2(family, &mut table).0 != 0 || table.is_null() {
            return None;
        }
        let t = &*table;
        let rows = std::slice::from_raw_parts(t.Table.as_ptr(), t.NumEntries as usize);
        let mut out = Vec::new();
        for row in rows {
            if row.DestinationPrefix.PrefixLength != 0 || row.Loopback {
                continue;
            }
            let index = row.InterfaceIndex;
            if index == 0 {
                continue;
            }
            let luid = row.InterfaceLuid.Value;
            if luid == 0 {
                continue;
            }
            out.push(RouteRow {
                luid,
                index,
                metric: row.Metric.saturating_add(iface_metric_for(family, index)),
            });
        }
        FreeMibTable(table as *const core::ffi::c_void);
        Some(out)
    }
}

fn best_route(routes: &[RouteRow]) -> Option<RouteRow> {
    routes
        .iter()
        .copied()
        .min_by_key(|route| (route.metric, route.index, route.luid))
}

fn link_candidates(links: &[LinkRow], egress: Option<u64>) -> Vec<LinkCandidate> {
    links
        .iter()
        .filter(|link| link.up && (!link.virtual_only || Some(link.luid) == egress))
        .map(|link| LinkCandidate {
            luid: link.luid,
            alias: Some(link.alias.clone()),
            kind: link.kind,
            link_up: Some(link.up),
        })
        .collect()
}

fn read_egress(link: &LinkRow) -> EgressAdapter {
    let mut adapter = EgressAdapter {
        luid: link.luid,
        alias: Some(link.alias.clone()),
        kind: link.kind,
        link_up: Some(link.up),
        in_octets: None,
        out_octets: None,
        link_bps: None,
    };
    unsafe {
        let mut row = MIB_IF_ROW2 {
            InterfaceLuid: NET_LUID_LH { Value: link.luid },
            ..Default::default()
        };
        if GetIfEntry2(&mut row).0 == 0 {
            adapter.link_up = Some(
                row.OperStatus.0 == IF_OPER_STATUS_UP && row.MediaConnectState.0 == MEDIA_CONNECTED,
            );
            adapter.in_octets = Some(row.InOctets);
            adapter.out_octets = Some(row.OutOctets);
            adapter.link_bps = (row.ReceiveLinkSpeed > 0).then_some(row.ReceiveLinkSpeed);
        }
    }
    adapter
}

pub struct EgressSampler {
    links: Vec<LinkRow>,
    known: bool,
    last_discover: Option<Instant>,
}

enum Picked<'a> {
    Unknown,
    Absent,
    Egress(&'a LinkRow),
}

fn route_v6_facts(routes: Option<&[RouteRow]>) -> Option<bool> {
    routes.map(|routes| !routes.is_empty())
}

fn pick_route<'a>(v4: Option<&[RouteRow]>, links: Option<&'a [LinkRow]>) -> Picked<'a> {
    let Some(routes) = v4 else {
        return Picked::Unknown;
    };
    let Some(route) = best_route(routes) else {
        return Picked::Absent;
    };
    let Some(links) = links else {
        return Picked::Unknown;
    };
    match links.iter().find(|link| link.luid == route.luid) {
        Some(link) => Picked::Egress(link),
        None => Picked::Absent,
    }
}

impl EgressSampler {
    pub fn new() -> Self {
        Self {
            links: Vec::new(),
            known: false,
            last_discover: None,
        }
    }

    pub fn sample(&mut self, now: Instant) -> EgressFacts {
        let v4 = default_routes(AF_INET);
        let v6 = default_routes(AF_INET6);
        let pick = v4.as_deref().and_then(best_route);

        let route_unknown = pick
            .as_ref()
            .is_some_and(|route| !self.links.iter().any(|link| link.luid == route.luid));
        let stale = !self.known
            || self
                .last_discover
                .map(|at| now.saturating_duration_since(at) >= DISCOVER_TTL)
                .unwrap_or(true)
            || route_unknown;
        if stale {
            match enumerate_links() {
                Some(links) => {
                    self.links = links;
                    self.known = true;
                    self.last_discover = Some(now);
                }
                None => {
                    self.links.clear();
                    self.known = false;
                    self.last_discover = None;
                }
            }
        }

        let links = self.known.then_some(self.links.as_slice());
        let route = match pick_route(v4.as_deref(), links) {
            Picked::Unknown => RouteFacts::Unknown,
            Picked::Absent => RouteFacts::Absent,
            Picked::Egress(link) => RouteFacts::Present(read_egress(link)),
        };

        EgressFacts {
            candidates: links.map(|links| link_candidates(links, pick.map(|route| route.luid))),
            route,
            route_v6: route_v6_facts(v6.as_deref()),
        }
    }
}

impl Default for EgressSampler {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        best_route, classify_kind, link_candidates, pick_route, route_v6_facts, KindClass, LinkRow,
        Picked, RouteRow,
    };
    use crate::facts::EgressKind;

    fn link(luid: u64, kind: EgressKind, virtual_only: bool, up: bool) -> LinkRow {
        LinkRow {
            luid,
            alias: format!("link-{luid}"),
            kind,
            virtual_only,
            up,
        }
    }

    #[test]
    fn ppp_is_dialup_and_wifi_ethernet_are_physical() {
        assert_eq!(
            classify_kind(23, "宽带连接"),
            KindClass::Link(EgressKind::Dialup, false)
        );
        assert_eq!(
            classify_kind(71, "WLAN"),
            KindClass::Link(EgressKind::Wifi, false)
        );
        assert_eq!(
            classify_kind(6, "以太网"),
            KindClass::Link(EgressKind::Ethernet, false)
        );
    }

    #[test]
    fn tun_and_vpn_names_are_virtual_egress_candidates() {
        assert_eq!(
            classify_kind(6, "Wintun Userspace Tunnel"),
            KindClass::Link(EgressKind::Tun, true)
        );
        assert_eq!(
            classify_kind(23, "Sangfor SSL VPN CS Support System VNIC"),
            KindClass::Link(EgressKind::Vpn, true)
        );
        assert_eq!(
            classify_kind(6, "OpenVPN TAP-Windows6"),
            KindClass::Link(EgressKind::Vpn, true)
        );
        assert_eq!(
            classify_kind(6, "vEthernet (Default Switch)"),
            KindClass::Link(EgressKind::Ethernet, true)
        );
    }

    #[test]
    fn unknown_adapter_types_stay_measurable_as_egress_candidates() {
        assert_eq!(
            classify_kind(243, "Mobile Broadband"),
            KindClass::Link(EgressKind::Unknown, true)
        );
    }

    #[test]
    fn transition_and_loopback_interfaces_are_not_candidates() {
        assert_eq!(
            classify_kind(6, "Teredo Tunneling Pseudo-Interface"),
            KindClass::Skip
        );
        assert_eq!(
            classify_kind(24, "Loopback Pseudo-Interface 1"),
            KindClass::Skip
        );
        assert_eq!(
            classify_kind(6, "Bluetooth Network Connection"),
            KindClass::Skip
        );
    }

    #[test]
    fn virtual_only_links_appear_only_when_they_are_the_egress() {
        let links = [
            link(1, EgressKind::Ethernet, false, true),
            link(2, EgressKind::Tun, true, true),
        ];
        let without = link_candidates(&links, None);
        assert_eq!(without.len(), 1);
        assert_eq!(without[0].luid, 1);

        let with = link_candidates(&links, Some(2));
        assert_eq!(with.len(), 2);
        assert_eq!(with[1].luid, 2);
        assert_eq!(with[1].kind, EgressKind::Tun);
    }

    #[test]
    fn down_links_are_not_candidates() {
        let links = [
            link(1, EgressKind::Ethernet, false, false),
            link(2, EgressKind::Wifi, false, true),
            link(3, EgressKind::Tun, true, false),
        ];
        let candidates = link_candidates(&links, Some(3));
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].luid, 2);
        assert!(link_candidates(&links[..1], None).is_empty());
        assert!(
            link_candidates(&[], None).is_empty(),
            "没有 up 链路就是 AllDown 的输入"
        );
    }

    #[test]
    fn default_route_is_the_lowest_metric() {
        let routes = [
            RouteRow {
                luid: 7,
                index: 7,
                metric: 45,
            },
            RouteRow {
                luid: 3,
                index: 3,
                metric: 12,
            },
        ];
        assert_eq!(best_route(&routes).map(|route| route.luid), Some(3));
        assert_eq!(best_route(&[]), None);
    }

    #[test]
    fn route_facts_are_unknown_when_tables_are_unavailable() {
        let links = [link(2, EgressKind::Tun, true, true)];
        let routes = [RouteRow {
            luid: 2,
            index: 2,
            metric: 3,
        }];
        assert!(matches!(pick_route(None, Some(&links)), Picked::Unknown));
        assert!(matches!(pick_route(Some(&routes), None), Picked::Unknown));
        assert!(matches!(pick_route(Some(&[]), Some(&[])), Picked::Absent));
    }

    #[test]
    fn tun_egress_is_picked_and_becomes_a_candidate() {
        let links = [
            link(1, EgressKind::Ethernet, false, true),
            link(9, EgressKind::Tun, true, true),
        ];
        let routes = [RouteRow {
            luid: 9,
            index: 9,
            metric: 3,
        }];
        match pick_route(Some(&routes), Some(&links)) {
            Picked::Egress(link) => assert_eq!(link.kind, EgressKind::Tun),
            _ => panic!("tun egress must be picked"),
        }
        let candidates = link_candidates(&links, Some(9));
        assert_eq!(candidates.len(), 2);
        assert_eq!(candidates[1].luid, 9);
    }

    #[test]
    fn ipv6_only_machine_reports_absent_ipv4_route_with_v6_flag() {
        let v6 = [RouteRow {
            luid: 9,
            index: 9,
            metric: 1,
        }];
        assert_eq!(route_v6_facts(Some(&v6)), Some(true));
        assert_eq!(route_v6_facts(Some(&[])), Some(false));
        assert_eq!(route_v6_facts(None), None);
        assert!(matches!(pick_route(Some(&[]), Some(&[])), Picked::Absent));
    }

    #[test]
    fn stale_route_without_its_adapter_is_absent() {
        let links = [link(1, EgressKind::Ethernet, false, true)];
        let routes = [RouteRow {
            luid: 5,
            index: 5,
            metric: 1,
        }];
        assert!(matches!(
            pick_route(Some(&routes), Some(&links)),
            Picked::Absent
        ));
    }
}
