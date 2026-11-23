#![allow(dead_code)]

use std::time::{Duration, Instant};

use crate::facts::{Connectivity, PowerSource, ProbeError, RouteFacts, SystemFacts};

pub const HISTORY_LEN: usize = 60;
pub const IDLE_BELOW_BPS: f64 = 1024.0;
pub const IDLE_AFTER: Duration = Duration::from_secs(3);
pub const SWITCH_HOLD: Duration = Duration::from_secs(2);
pub const STALE_PERIODS: u32 = 2;
pub const FAILURES_FOR_BLOCKED: u32 = 3;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Green,
    Amber,
    Orange,
    Red,
    Grey,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AcceleratorState {
    HostsResidue,
    AcceleratingUnverified,
    Accelerating(String),
    ProxyBlocked,
    ProxyOk(u32),
    NotAccelerating(String),
    ProxyConfiguredNoEndpoint,
    Paused,
    Stale(u32),
    Off,
    Unknown,
}

impl AcceleratorState {
    pub fn text(&self) -> String {
        match self {
            Self::HostsResidue => "hosts 残留".to_string(),
            Self::AcceleratingUnverified => "加速未验证".to_string(),
            Self::Accelerating(name) => format!("{name} 加速中"),
            Self::ProxyBlocked => "不通".to_string(),
            Self::ProxyOk(ms) => format!("{ms} ms"),
            Self::NotAccelerating(name) => format!("{name} 未加速"),
            Self::ProxyConfiguredNoEndpoint => "代理无端点".to_string(),
            Self::Paused => "暂停".to_string(),
            Self::Stale(ms) => format!("{ms} ms（过期）"),
            Self::Off => "未启用".to_string(),
            Self::Unknown => "未知".to_string(),
        }
    }

    pub fn tone(&self) -> Tone {
        match self {
            Self::HostsResidue | Self::ProxyBlocked => Tone::Red,
            Self::AcceleratingUnverified
            | Self::NotAccelerating(_)
            | Self::ProxyConfiguredNoEndpoint => Tone::Amber,
            Self::Accelerating(_) => Tone::Orange,
            Self::ProxyOk(_) => Tone::Green,
            Self::Paused | Self::Stale(_) | Self::Off | Self::Unknown => Tone::Grey,
        }
    }

    pub fn is_working(&self) -> bool {
        matches!(self, Self::Accelerating(_) | Self::ProxyOk(_))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum EgressState {
    #[default]
    Starting,
    AllDown,
    NoRoute,
    Switching,
    NoInternet,
    Idle,
    Active,
}

impl EgressState {
    pub fn text(&self) -> &'static str {
        match self {
            Self::Starting => "启动中",
            Self::AllDown => "无网络",
            Self::NoRoute => "无默认路由",
            Self::Switching => "已切换",
            Self::NoInternet => "无 Internet",
            Self::Idle => "空闲",
            Self::Active => "已连接",
        }
    }

    pub fn curve_hidden(&self) -> bool {
        matches!(self, Self::AllDown)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum WifiState {
    NoHardware,
    RadioOff,
    NotConnected,
    Connected,
    ConnectedNoInternet,
    #[default]
    Unknown,
}

impl WifiState {
    pub fn text(&self) -> &'static str {
        match self {
            Self::NoHardware => "无硬件",
            Self::RadioOff => "已关闭",
            Self::NotConnected => "未连接",
            Self::Connected => "已连接",
            Self::ConnectedNoInternet => "已连接无 Internet",
            Self::Unknown => "未知",
        }
    }

    pub fn is_connected(&self) -> bool {
        matches!(self, Self::Connected | Self::ConnectedNoInternet)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum RateUnit {
    #[default]
    Mb,
    Kb,
}

impl RateUnit {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Mb => "MB/s",
            Self::Kb => "KB/s",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RateValue {
    pub bps: Option<f64>,
    pub text: String,
    pub unit: Option<RateUnit>,
}

impl RateValue {
    pub fn empty() -> Self {
        Self {
            bps: None,
            text: "—".to_string(),
            unit: None,
        }
    }

    pub fn measured(bps: f64, previous: Option<RateUnit>) -> Self {
        let bps = if bps.is_finite() { bps.max(0.0) } else { 0.0 };
        if bps < IDLE_BELOW_BPS {
            return Self {
                bps: Some(bps),
                text: "0.0".to_string(),
                unit: None,
            };
        }
        let mb = bps / 1_048_576.0;
        let unit = match previous.unwrap_or(RateUnit::Mb) {
            RateUnit::Mb if mb < 0.95 => RateUnit::Kb,
            RateUnit::Kb if mb > 1.05 => RateUnit::Mb,
            kept => kept,
        };
        let text = match unit {
            RateUnit::Mb => format!("{mb:.1}"),
            RateUnit::Kb => format!("{}", (bps / 1024.0).round() as i64),
        };
        Self {
            bps: Some(bps),
            text,
            unit: Some(unit),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.bps.is_none()
    }
}

impl Default for RateValue {
    fn default() -> Self {
        Self::empty()
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct History {
    down: Vec<f64>,
    up: Vec<f64>,
}

impl History {
    pub fn down(&self) -> &[f64] {
        &self.down
    }

    pub fn up(&self) -> &[f64] {
        &self.up
    }

    pub fn len(&self) -> usize {
        self.down.len().max(self.up.len())
    }

    pub fn is_empty(&self) -> bool {
        self.down.is_empty() && self.up.is_empty()
    }

    fn push(&mut self, down: f64, up: f64) {
        self.down.push(down);
        self.up.push(up);
        if self.down.len() > HISTORY_LEN {
            self.down.remove(0);
        }
        if self.up.len() > HISTORY_LEN {
            self.up.remove(0);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Counters {
    pub luid: u64,
    pub in_octets: u64,
    pub out_octets: u64,
    pub at: Instant,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ViewState {
    pub accelerator: AcceleratorState,
    pub egress: EgressState,
    pub wifi: WifiState,
    pub down: RateValue,
    pub up: RateValue,
    pub history: History,
    pub peak_down: Option<f64>,
    pub peak_up: Option<f64>,
    pub history_visible: bool,
    pub idle_since: Option<Instant>,
    pub probe_age: Option<Duration>,
    pub probe_fresh: bool,
    pub probe_error: Option<ProbeError>,
    pub probe_detail: Option<String>,
    pub switch_at: Option<Instant>,
    pub switch_flag: bool,
    pub samples: u64,
    pub last_counters: Option<Counters>,
    pub last_egress_luid: Option<u64>,
    pub proxy_fail_streak: u32,
    pub last_proxy_at: Option<Instant>,
    pub last_proxy_ok_ms: Option<u32>,
}

impl Default for ViewState {
    fn default() -> Self {
        Self {
            accelerator: AcceleratorState::Unknown,
            egress: EgressState::Starting,
            wifi: WifiState::Unknown,
            down: RateValue::empty(),
            up: RateValue::empty(),
            history: History::default(),
            peak_down: None,
            peak_up: None,
            history_visible: false,
            idle_since: None,
            probe_age: None,
            probe_fresh: false,
            probe_error: None,
            probe_detail: None,
            switch_at: None,
            switch_flag: false,
            samples: 0,
            last_counters: None,
            last_egress_luid: None,
            proxy_fail_streak: 0,
            last_proxy_at: None,
            last_proxy_ok_ms: None,
        }
    }
}

pub fn reduce(previous: &ViewState, facts: &SystemFacts, now: Instant) -> ViewState {
    let mut out = previous.clone();
    out.samples = previous.samples.saturating_add(1);
    out.wifi = wifi_state(facts);

    let (fail_streak, last_at, last_ok, error) = consume_probe(previous, facts);
    out.proxy_fail_streak = fail_streak;
    out.last_proxy_at = last_at;
    out.last_proxy_ok_ms = last_ok;
    out.probe_error = error;
    out.probe_age = last_at.map(|at| now.saturating_duration_since(at));
    out.probe_fresh = out
        .probe_age
        .is_some_and(|age| age <= facts.env.settings.probe.interval * STALE_PERIODS);

    out.accelerator = accelerator_state(&out, facts);
    out.probe_detail = accelerator_detail(&out, facts);

    reduce_egress(previous, facts, now, &mut out);
    out
}

fn wifi_state(facts: &SystemFacts) -> WifiState {
    let wifi = &facts.wifi;
    if wifi.hardware == Some(false) {
        return WifiState::NoHardware;
    }
    if wifi.radio_on == Some(false) {
        return WifiState::RadioOff;
    }
    if wifi.associated == Some(false) {
        return WifiState::NotConnected;
    }
    if wifi.associated == Some(true) {
        return match facts.connectivity {
            Connectivity::LocalOnly | Connectivity::None => WifiState::ConnectedNoInternet,
            _ => WifiState::Connected,
        };
    }
    WifiState::Unknown
}

fn consume_probe(
    previous: &ViewState,
    facts: &SystemFacts,
) -> (u32, Option<Instant>, Option<u32>, Option<ProbeError>) {
    let mut fail_streak = previous.proxy_fail_streak;
    let mut last_at = previous.last_proxy_at;
    let mut last_ok = previous.last_proxy_ok_ms;
    let mut error = previous.probe_error;

    if let Some(outcome) = &facts.probe.proxy {
        if Some(outcome.finished_at) != last_at {
            last_at = Some(outcome.finished_at);
            if outcome.ok {
                fail_streak = 0;
                error = None;
                if let Some(ms) = outcome.latency_ms {
                    last_ok = Some(ms);
                }
            } else {
                fail_streak = fail_streak.saturating_add(1);
                error = outcome.error.or(error);
            }
        }
    }
    (fail_streak, last_at, last_ok, error)
}

fn pause_reason(facts: &SystemFacts) -> Option<&'static str> {
    let policy = &facts.env.settings.probe;
    if !policy.enabled {
        return Some("外网探测已关闭");
    }
    if facts.env.power == PowerSource::Battery && !policy.allow_on_battery {
        return Some("电池供电，外网探测暂停");
    }
    if facts.env.metered == Some(true) && !policy.allow_on_metered {
        return Some("计量网络，外网探测暂停");
    }
    None
}

fn accelerator_state(out: &ViewState, facts: &SystemFacts) -> AcceleratorState {
    let listeners = facts.proxy.listeners.as_deref();
    let has_listener = listeners.is_some_and(|list| !list.is_empty());
    let no_listener = matches!(listeners, Some(list) if list.is_empty());
    let accelerators = facts.proxy.accelerators.as_deref();
    let running = accelerators.is_some_and(|list| !list.is_empty());
    let no_process = matches!(accelerators, Some(list) if list.is_empty());
    let name = accelerators.and_then(|list| list.first()).cloned();

    if facts.proxy.hosts_block == Some(true) {
        if no_process {
            return AcceleratorState::HostsResidue;
        }
        if running && facts.proxy.target_reachable == Some(true) {
            if let Some(name) = name.clone() {
                return AcceleratorState::Accelerating(name);
            }
        }
        return AcceleratorState::AcceleratingUnverified;
    }
    if has_listener && out.proxy_fail_streak >= FAILURES_FOR_BLOCKED {
        return AcceleratorState::ProxyBlocked;
    }
    if has_listener && out.proxy_fail_streak == 0 && out.probe_fresh {
        if let Some(ms) = out.last_proxy_ok_ms {
            return AcceleratorState::ProxyOk(ms);
        }
    }
    if running && facts.proxy.hosts_block == Some(false) && no_listener {
        return AcceleratorState::NotAccelerating(name.unwrap_or_default());
    }
    if facts.proxy.system.enabled == Some(true) && no_listener {
        return AcceleratorState::ProxyConfiguredNoEndpoint;
    }
    if pause_reason(facts).is_some() {
        return AcceleratorState::Paused;
    }
    if has_listener && !out.probe_fresh {
        if let Some(ms) = out.last_proxy_ok_ms {
            return AcceleratorState::Stale(ms);
        }
    }
    if facts.proxy.hosts_block.is_none()
        || listeners.is_none()
        || facts.proxy.accelerators.is_none()
    {
        return AcceleratorState::Unknown;
    }
    AcceleratorState::Off
}

pub fn probe_error_text(error: ProbeError) -> &'static str {
    match error {
        ProbeError::Dns => "DNS 解析失败",
        ProbeError::Tcp => "TCP 连接失败",
        ProbeError::Tls => "TLS 握手失败",
        ProbeError::Http => "HTTP 错误",
        ProbeError::Timeout => "超时",
        ProbeError::ProxyRefused => "代理拒绝",
    }
}

fn accelerator_detail(out: &ViewState, facts: &SystemFacts) -> Option<String> {
    match &out.accelerator {
        AcceleratorState::HostsResidue => {
            Some("hosts 块仍然活跃，但没有检测到加速器进程".to_string())
        }
        AcceleratorState::AcceleratingUnverified => {
            Some(if facts.proxy.target_reachable == Some(false) {
                "目标不可达，加速效果无法验证".to_string()
            } else {
                "加速器进程在运行，目标可达性未知".to_string()
            })
        }
        AcceleratorState::Accelerating(_) | AcceleratorState::ProxyOk(_) => None,
        AcceleratorState::ProxyBlocked => {
            let cause = out.probe_error.map(probe_error_text).unwrap_or("探测失败");
            Some(match out.last_proxy_ok_ms {
                Some(ms) => format!("{cause}；上次成功 {ms} ms（过期）"),
                None => cause.to_string(),
            })
        }
        AcceleratorState::NotAccelerating(name) => {
            Some(format!("{name} 进程在运行，但没有 hosts 块或本地代理端口"))
        }
        AcceleratorState::ProxyConfiguredNoEndpoint => {
            Some("系统代理已启用，但本地没有监听端点".to_string())
        }
        AcceleratorState::Paused => pause_reason(facts).map(str::to_string),
        AcceleratorState::Stale(ms) => Some(match out.probe_error {
            Some(error) => format!(
                "最后成功 {ms} ms（已过期）；最近失败：{}",
                probe_error_text(error)
            ),
            None => format!("最后成功 {ms} ms（已过期）"),
        }),
        AcceleratorState::Off => out
            .probe_error
            .map(|error| format!("探测失败：{}", probe_error_text(error))),
        AcceleratorState::Unknown => None,
    }
}

fn reduce_egress(previous: &ViewState, facts: &SystemFacts, now: Instant, out: &mut ViewState) {
    let route_present = matches!(
        &facts.egress.route,
        RouteFacts::Present(adapter) if adapter.link_up != Some(false)
    );
    let links_known_empty = matches!(&facts.egress.candidates, Some(links) if links.is_empty());

    let mut rates: Option<(f64, f64)> = None;
    let mut baseline_reset = false;
    let mut luid = None;

    if let RouteFacts::Present(adapter) = &facts.egress.route {
        luid = Some(adapter.luid);
        if let (Some(in_octets), Some(out_octets)) = (adapter.in_octets, adapter.out_octets) {
            let current = Counters {
                luid: adapter.luid,
                in_octets,
                out_octets,
                at: now,
            };
            match previous.last_counters {
                Some(prev) if prev.luid == adapter.luid => {
                    if prev.at < now {
                        let secs = now.saturating_duration_since(prev.at).as_secs_f64();
                        if in_octets >= prev.in_octets && out_octets >= prev.out_octets {
                            rates = Some((
                                (in_octets - prev.in_octets) as f64 / secs,
                                (out_octets - prev.out_octets) as f64 / secs,
                            ));
                        } else {
                            rates = Some((0.0, 0.0));
                            baseline_reset = true;
                        }
                        out.last_counters = Some(current);
                    }
                }
                Some(_) => {
                    rates = Some((0.0, 0.0));
                    baseline_reset = true;
                    out.last_counters = Some(current);
                }
                None => out.last_counters = Some(current),
            }
        }
    } else {
        out.last_counters = None;
    }

    let egress_changed = match (luid, previous.last_egress_luid) {
        (Some(current), Some(prev)) => current != prev,
        _ => false,
    };
    if let Some(current) = luid {
        out.last_egress_luid = Some(current);
    }
    if egress_changed {
        out.switch_at = Some(now);
        out.history = History::default();
        out.peak_down = None;
        out.peak_up = None;
    }

    match rates {
        Some((down_bps, up_bps)) => {
            if !baseline_reset && !egress_changed {
                out.history.push(down_bps, up_bps);
                out.peak_down = Some(out.peak_down.map_or(down_bps, |peak| peak.max(down_bps)));
                out.peak_up = Some(out.peak_up.map_or(up_bps, |peak| peak.max(up_bps)));
            }
            if down_bps.max(up_bps) < IDLE_BELOW_BPS {
                if out.idle_since.is_none() {
                    out.idle_since = Some(now);
                }
            } else {
                out.idle_since = None;
            }
        }
        None => out.idle_since = None,
    }

    let idle_active = out
        .idle_since
        .is_some_and(|since| now.saturating_duration_since(since) >= IDLE_AFTER);
    let switching = out
        .switch_at
        .is_some_and(|at| now.saturating_duration_since(at) < SWITCH_HOLD);

    out.egress = if previous.samples == 0 {
        EgressState::Starting
    } else if links_known_empty {
        EgressState::AllDown
    } else if !route_present {
        EgressState::NoRoute
    } else if switching {
        EgressState::Switching
    } else if matches!(
        facts.connectivity,
        Connectivity::LocalOnly | Connectivity::None
    ) {
        EgressState::NoInternet
    } else if idle_active {
        EgressState::Idle
    } else {
        EgressState::Active
    };

    match out.egress {
        EgressState::Starting | EgressState::AllDown | EgressState::NoRoute => {
            out.down = RateValue::empty();
            out.up = RateValue::empty();
        }
        _ => match rates {
            Some((down_bps, up_bps)) => {
                out.down = RateValue::measured(down_bps, previous.down.unit);
                out.up = RateValue::measured(up_bps, previous.up.unit);
            }
            None => {
                out.down = RateValue::empty();
                out.up = RateValue::empty();
            }
        },
    }

    out.switch_flag = switching && out.egress == EgressState::Switching;
    out.history_visible = !out.history.is_empty() && !out.egress.curve_hidden();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::{
        Connectivity, EgressAdapter, EgressKind, LinkCandidate, Listener, PowerSource, ProbeError,
        ProbeOutcome, ProxyProtocol, RouteFacts, SystemFacts, WifiFacts,
    };

    fn t0() -> Instant {
        Instant::now()
    }

    fn at(base: Instant, secs: u64) -> Instant {
        base + Duration::from_secs(secs)
    }

    fn candidate(luid: u64) -> LinkCandidate {
        LinkCandidate {
            luid,
            alias: Some(format!("adapter-{luid}")),
            kind: EgressKind::Ethernet,
            link_up: Some(true),
        }
    }

    fn adapter(luid: u64, in_octets: u64, out_octets: u64) -> EgressAdapter {
        EgressAdapter {
            luid,
            alias: Some(format!("adapter-{luid}")),
            kind: EgressKind::Ethernet,
            link_up: Some(true),
            in_octets: Some(in_octets),
            out_octets: Some(out_octets),
            link_bps: Some(1_000_000_000),
        }
    }

    fn base_facts(now: Instant, luid: u64, in_octets: u64, out_octets: u64) -> SystemFacts {
        let mut f = SystemFacts::unknown(now);
        f.env.power = PowerSource::Ac;
        f.egress.candidates = Some(vec![candidate(luid)]);
        f.egress.route = RouteFacts::Present(adapter(luid, in_octets, out_octets));
        f.connectivity = Connectivity::Internet;
        f.wifi = WifiFacts {
            hardware: Some(true),
            radio_on: Some(true),
            associated: Some(false),
            ..WifiFacts::unknown()
        };
        f.proxy.listeners = Some(Vec::new());
        f.proxy.accelerators = Some(Vec::new());
        f.proxy.hosts_block = Some(false);
        f
    }

    fn listener(port: u16, protocol: ProxyProtocol) -> Listener {
        Listener { port, protocol }
    }

    fn view(
        previous: &ViewState,
        now: Instant,
        luid: u64,
        in_octets: u64,
        out_octets: u64,
    ) -> ViewState {
        reduce(previous, &base_facts(now, luid, in_octets, out_octets), now)
    }

    fn prime(now: Instant) -> ViewState {
        view(&ViewState::default(), now, 1, 0, 0)
    }

    #[test]
    fn first_sample_is_starting_without_fake_zero() {
        let t = t0();
        let s = view(&ViewState::default(), t, 1, 5_000_000, 200_000);
        assert_eq!(s.egress, EgressState::Starting);
        assert_eq!(s.egress.text(), "启动中");
        assert_eq!(s.down, RateValue::empty());
        assert_eq!(s.up, RateValue::empty());
        assert_eq!(s.down.text, "—");
        assert_eq!(s.down.bps, None);
        assert_eq!(s.peak_down, None);
        assert_eq!(s.peak_up, None);
        assert!(s.history.is_empty());
        assert_eq!(s.samples, 1);
    }

    #[test]
    fn egress_rows_alldown_noroute_nointernet_and_active() {
        let t = t0();
        let primed = prime(t);

        let mut down = base_facts(at(t, 1), 1, 0, 0);
        down.egress.candidates = Some(Vec::new());
        down.egress.route = RouteFacts::Absent;
        down.connectivity = Connectivity::None;
        let s = reduce(&primed, &down, at(t, 1));
        assert_eq!(s.egress, EgressState::AllDown);
        assert_eq!(s.egress.text(), "无网络");
        assert!(s.egress.curve_hidden());
        assert!(!s.history_visible);
        assert_eq!(s.down.text, "—");

        let mut no_route = base_facts(at(t, 1), 1, 0, 0);
        no_route.egress.route = RouteFacts::Absent;
        let s = reduce(&primed, &no_route, at(t, 1));
        assert_eq!(s.egress, EgressState::NoRoute);
        assert_eq!(s.egress.text(), "无默认路由");
        assert_eq!(s.down.text, "—");

        let mut local_only = base_facts(at(t, 1), 1, 4_000_000, 0);
        local_only.connectivity = Connectivity::LocalOnly;
        let s = reduce(&primed, &local_only, at(t, 1));
        assert_eq!(s.egress, EgressState::NoInternet);
        assert_eq!(s.egress.text(), "无 Internet");
        assert!(s.down.bps.is_some());

        let mut none = base_facts(at(t, 1), 1, 4_000_000, 0);
        none.connectivity = Connectivity::None;
        let s = reduce(&primed, &none, at(t, 1));
        assert_eq!(s.egress, EgressState::NoInternet);

        let mut unknown = base_facts(at(t, 1), 1, 4_000_000, 0);
        unknown.connectivity = Connectivity::Unknown;
        let s = reduce(&primed, &unknown, at(t, 1));
        assert_eq!(
            s.egress,
            EgressState::Active,
            "连通性未知不能被当成无 Internet"
        );

        let active = base_facts(at(t, 1), 1, 4_000_000, 0);
        let s = reduce(&primed, &active, at(t, 1));
        assert_eq!(s.egress, EgressState::Active);
        assert_eq!(s.egress.text(), "已连接");
    }

    #[test]
    fn egress_switching_holds_two_seconds_and_resets_history() {
        let t = t0();
        let s0 = prime(t);
        let s1 = view(&s0, at(t, 1), 1, 4_000_000, 400_000);
        assert_eq!(s1.egress, EgressState::Active);
        assert_eq!(s1.history.down(), &[4_000_000.0]);
        assert_eq!(s1.peak_down, Some(4_000_000.0));

        let switched_at = at(t, 2);
        let s2 = view(&s1, switched_at, 2, 10_000_000, 1_000_000);
        assert_eq!(s2.egress, EgressState::Switching);
        assert_eq!(s2.egress.text(), "已切换");
        assert_eq!(s2.switch_at, Some(switched_at));
        assert!(s2.switch_flag);
        assert!(s2.history.is_empty());
        assert_eq!(s2.peak_down, None);
        assert_eq!(s2.peak_up, None);

        let s3 = view(&s2, at(t, 3), 2, 14_000_000, 1_400_000);
        assert_eq!(s3.egress, EgressState::Switching);
        assert!(s3.switch_flag);

        let s4 = view(&s3, at(t, 4), 2, 18_000_000, 1_800_000);
        assert_ne!(s4.egress, EgressState::Switching);
        assert!(!s4.switch_flag);
        assert_eq!(s4.egress, EgressState::Active);
        assert_eq!(s4.switch_at, Some(switched_at));
    }

    #[test]
    fn egress_idle_after_three_seconds_below_one_kilobyte() {
        let t = t0();
        let mut s = prime(t);
        for i in 1..=3u64 {
            let now = at(t, i);
            s = view(&s, now, 1, 100, 100);
            assert_ne!(s.egress, EgressState::Idle, "第 {i} 秒还不够 3 秒");
        }

        let now = at(t, 4);
        s = view(&s, now, 1, 100, 100);
        assert_eq!(s.egress, EgressState::Idle);
        assert_eq!(s.egress.text(), "空闲");
        assert_eq!(s.down.text, "0.0");
        assert_eq!(s.idle_since, Some(at(t, 1)));

        let now = at(t, 5);
        s = view(&s, now, 1, 5_000_100, 100);
        assert_eq!(s.egress, EgressState::Active);
        assert_eq!(s.idle_since, None);
    }

    #[test]
    fn wifi_table_covers_six_states() {
        let now = t0();
        let mut f = base_facts(now, 1, 0, 0);

        f.wifi.hardware = Some(false);
        let s = reduce(&ViewState::default(), &f, now);
        assert_eq!(s.wifi, WifiState::NoHardware);
        assert_eq!(s.wifi.text(), "无硬件");

        f.wifi.hardware = Some(true);
        f.wifi.radio_on = Some(false);
        let s = reduce(&ViewState::default(), &f, now);
        assert_eq!(s.wifi, WifiState::RadioOff);
        assert_eq!(s.wifi.text(), "已关闭");

        f.wifi.radio_on = Some(true);
        f.wifi.associated = Some(false);
        let s = reduce(&ViewState::default(), &f, now);
        assert_eq!(s.wifi, WifiState::NotConnected);
        assert_eq!(s.wifi.text(), "未连接");

        f.wifi.associated = Some(true);
        f.connectivity = Connectivity::Internet;
        let s = reduce(&ViewState::default(), &f, now);
        assert_eq!(s.wifi, WifiState::Connected);
        assert_eq!(s.wifi.text(), "已连接");
        assert!(s.wifi.is_connected());

        f.connectivity = Connectivity::LocalOnly;
        let s = reduce(&ViewState::default(), &f, now);
        assert_eq!(s.wifi, WifiState::ConnectedNoInternet);
        assert_eq!(s.wifi.text(), "已连接无 Internet");

        f.wifi.associated = None;
        f.connectivity = Connectivity::Internet;
        let s = reduce(&ViewState::default(), &f, now);
        assert_eq!(s.wifi, WifiState::Unknown);
        assert_eq!(s.wifi.text(), "未知");
        assert_ne!(s.wifi, WifiState::NotConnected);

        f.wifi = WifiFacts::unknown();
        let s = reduce(&ViewState::default(), &f, now);
        assert_eq!(s.wifi, WifiState::Unknown);
        assert_eq!(s.wifi.text(), "未知");
    }

    #[test]
    fn accelerator_texts_and_tones_match_the_table() {
        let cases = [
            (AcceleratorState::HostsResidue, "hosts 残留", Tone::Red),
            (
                AcceleratorState::AcceleratingUnverified,
                "加速未验证",
                Tone::Amber,
            ),
            (
                AcceleratorState::Accelerating("Watt".to_string()),
                "Watt 加速中",
                Tone::Orange,
            ),
            (AcceleratorState::ProxyBlocked, "不通", Tone::Red),
            (AcceleratorState::ProxyOk(23), "23 ms", Tone::Green),
            (
                AcceleratorState::NotAccelerating("SakuraCat".to_string()),
                "SakuraCat 未加速",
                Tone::Amber,
            ),
            (
                AcceleratorState::ProxyConfiguredNoEndpoint,
                "代理无端点",
                Tone::Amber,
            ),
            (AcceleratorState::Paused, "暂停", Tone::Grey),
            (AcceleratorState::Stale(23), "23 ms（过期）", Tone::Grey),
            (AcceleratorState::Off, "未启用", Tone::Grey),
            (AcceleratorState::Unknown, "未知", Tone::Grey),
        ];
        for (state, text, tone) in cases {
            assert_eq!(state.text(), text);
            assert_eq!(state.tone(), tone);
        }
    }

    #[test]
    fn tone_is_green_or_orange_only_for_working_states() {
        let all = [
            AcceleratorState::HostsResidue,
            AcceleratorState::AcceleratingUnverified,
            AcceleratorState::Accelerating("Watt".to_string()),
            AcceleratorState::ProxyBlocked,
            AcceleratorState::ProxyOk(23),
            AcceleratorState::NotAccelerating("Watt".to_string()),
            AcceleratorState::ProxyConfiguredNoEndpoint,
            AcceleratorState::Paused,
            AcceleratorState::Stale(23),
            AcceleratorState::Off,
            AcceleratorState::Unknown,
        ];
        for state in all {
            let tone = state.tone();
            if matches!(tone, Tone::Green | Tone::Orange) {
                assert!(state.is_working(), "{state:?} 不该是 {tone:?}");
            }
            if state.is_working() {
                assert!(
                    matches!(tone, Tone::Green | Tone::Orange),
                    "{state:?} 工作态必须是绿/橙"
                );
            }
        }
    }

    fn accelerator_case(setup: fn(&mut SystemFacts), expected: AcceleratorState) {
        let now = t0();
        let mut f = base_facts(now, 1, 0, 0);
        setup(&mut f);
        let s = reduce(&ViewState::default(), &f, now);
        assert_eq!(s.accelerator, expected);
    }

    #[test]
    fn accelerator_rows_match_priority_table() {
        accelerator_case(
            |f| {
                f.proxy.hosts_block = Some(true);
                f.proxy.accelerators = Some(Vec::new());
            },
            AcceleratorState::HostsResidue,
        );

        accelerator_case(
            |f| {
                f.proxy.hosts_block = Some(true);
                f.proxy.accelerators = Some(vec!["Watt".to_string()]);
                f.proxy.target_reachable = None;
            },
            AcceleratorState::AcceleratingUnverified,
        );

        accelerator_case(
            |f| {
                f.proxy.hosts_block = Some(true);
                f.proxy.accelerators = Some(vec!["Watt".to_string()]);
                f.proxy.target_reachable = Some(true);
            },
            AcceleratorState::Accelerating("Watt".to_string()),
        );

        accelerator_case(
            |f| {
                f.proxy.accelerators = Some(vec!["SakuraCat".to_string()]);
            },
            AcceleratorState::NotAccelerating("SakuraCat".to_string()),
        );

        accelerator_case(
            |f| {
                f.proxy.system.enabled = Some(true);
            },
            AcceleratorState::ProxyConfiguredNoEndpoint,
        );

        accelerator_case(
            |f| {
                f.env.settings.probe.enabled = false;
            },
            AcceleratorState::Paused,
        );

        accelerator_case(
            |f| {
                f.env.power = PowerSource::Battery;
            },
            AcceleratorState::Paused,
        );

        accelerator_case(|_| {}, AcceleratorState::Off);
    }

    #[test]
    fn accelerator_blocked_after_three_consecutive_failures() {
        let t = t0();
        let mut f = base_facts(t, 1, 0, 0);
        f.proxy.listeners = Some(vec![listener(7897, ProxyProtocol::Http)]);
        let mut s = reduce(&ViewState::default(), &f, t);
        assert_ne!(s.accelerator, AcceleratorState::ProxyBlocked);

        for i in 1..=2u64 {
            let now = at(t, i);
            f.now = now;
            f.probe.proxy = Some(ProbeOutcome::failed(ProbeError::Tcp, now));
            s = reduce(&s, &f, now);
            assert_ne!(
                s.accelerator,
                AcceleratorState::ProxyBlocked,
                "第 {i} 次失败还不够红"
            );
        }

        let now = at(t, 3);
        f.now = now;
        f.probe.proxy = Some(ProbeOutcome::failed(ProbeError::Dns, now));
        s = reduce(&s, &f, now);
        assert_eq!(s.accelerator, AcceleratorState::ProxyBlocked);
        assert_eq!(s.accelerator.text(), "不通");
        assert_eq!(s.accelerator.tone(), Tone::Red);
    }

    #[test]
    fn accelerator_repeated_failure_outcome_counts_once() {
        let t = t0();
        let mut f = base_facts(t, 1, 0, 0);
        f.proxy.listeners = Some(vec![listener(7897, ProxyProtocol::Http)]);
        let mut s = reduce(&ViewState::default(), &f, t);
        let repeated = ProbeOutcome::failed(ProbeError::Tcp, at(t, 1));

        for i in 1..=3u64 {
            let now = at(t, i);
            f.now = now;
            f.probe.proxy = Some(repeated.clone());
            s = reduce(&s, &f, now);
            assert_ne!(
                s.accelerator,
                AcceleratorState::ProxyBlocked,
                "同一份失败结果不能重复计数"
            );
        }

        let now = at(t, 4);
        f.now = now;
        f.probe.proxy = Some(ProbeOutcome::failed(ProbeError::Timeout, now));
        s = reduce(&s, &f, now);
        assert_ne!(s.accelerator, AcceleratorState::ProxyBlocked);

        let now = at(t, 5);
        f.now = now;
        f.probe.proxy = Some(ProbeOutcome::failed(ProbeError::Timeout, now));
        s = reduce(&s, &f, now);
        assert_eq!(s.accelerator, AcceleratorState::ProxyBlocked);
    }

    #[test]
    fn accelerator_proxy_ok_on_success() {
        let now = t0();
        let mut f = base_facts(now, 1, 0, 0);
        f.proxy.listeners = Some(vec![listener(7897, ProxyProtocol::Http)]);
        f.probe.proxy = Some(ProbeOutcome::ok(23, now));
        let s = reduce(&ViewState::default(), &f, now);
        assert_eq!(s.accelerator, AcceleratorState::ProxyOk(23));
        assert_eq!(s.accelerator.text(), "23 ms");
        assert_eq!(s.accelerator.tone(), Tone::Green);
        assert!(s.accelerator.is_working());
        assert!(s.probe_fresh);
        assert_eq!(s.probe_age, Some(Duration::ZERO));
    }

    #[test]
    fn accelerator_stale_after_two_probe_periods() {
        let t = t0();
        let mut f = base_facts(t, 1, 0, 0);
        f.proxy.listeners = Some(vec![listener(7897, ProxyProtocol::Http)]);
        f.probe.proxy = Some(ProbeOutcome::ok(23, t));
        let s0 = reduce(&ViewState::default(), &f, t);
        assert_eq!(s0.accelerator, AcceleratorState::ProxyOk(23));

        let interval = f.env.settings.probe.interval;
        let fresh_at = t + interval * STALE_PERIODS;
        f.now = fresh_at;
        let s1 = reduce(&s0, &f, fresh_at);
        assert_eq!(
            s1.accelerator,
            AcceleratorState::ProxyOk(23),
            "两个周期内仍算新鲜"
        );
        assert!(s1.probe_fresh);

        let stale_at = fresh_at + Duration::from_millis(1);
        f.now = stale_at;
        let s2 = reduce(&s1, &f, stale_at);
        assert_eq!(s2.accelerator, AcceleratorState::Stale(23));
        assert_eq!(s2.accelerator.text(), "23 ms（过期）");
        assert_eq!(s2.accelerator.tone(), Tone::Grey);
        assert!(!s2.accelerator.is_working());
        assert!(!s2.probe_fresh);
    }

    #[test]
    fn a_fresh_failure_is_not_reported_as_stale() {
        let t = t0();
        let mut f = base_facts(t, 1, 0, 0);
        f.proxy.listeners = Some(vec![listener(7897, ProxyProtocol::Http)]);
        f.probe.proxy = Some(ProbeOutcome::ok(23, t));
        let s = reduce(&ViewState::default(), &f, t);
        assert_eq!(s.accelerator, AcceleratorState::ProxyOk(23));

        let failed_at = t + Duration::from_secs(1);
        f.now = failed_at;
        f.probe.proxy = Some(ProbeOutcome::failed(ProbeError::Tcp, failed_at));
        let s = reduce(&s, &f, failed_at);
        assert!(s.probe_fresh);
        assert_ne!(
            s.accelerator,
            AcceleratorState::Stale(23),
            "最近一次结果刚失败，不能说上次成功已过期"
        );
        assert_eq!(s.accelerator, AcceleratorState::Off);
        assert_eq!(s.accelerator.text(), "未启用");
    }

    #[test]
    fn accelerator_unknown_facts_are_never_green() {
        let now = t0();
        let f = SystemFacts::unknown(now);
        let s = reduce(&ViewState::default(), &f, now);
        assert_eq!(s.accelerator, AcceleratorState::Unknown);
        assert_eq!(s.accelerator.text(), "未知");
        assert_eq!(s.accelerator.tone(), Tone::Grey);
        assert!(!s.accelerator.is_working());
        assert_eq!(s.wifi, WifiState::Unknown);
        assert_ne!(s.wifi, WifiState::NotConnected);

        let mut listener_unknown = base_facts(now, 1, 0, 0);
        listener_unknown.proxy.listeners = None;
        listener_unknown.proxy.system.enabled = Some(true);
        let s = reduce(&ViewState::default(), &listener_unknown, now);
        assert_eq!(s.accelerator, AcceleratorState::Unknown);

        let mut hosts_unknown = base_facts(now, 1, 0, 0);
        hosts_unknown.proxy.hosts_block = None;
        hosts_unknown.proxy.accelerators = Some(vec!["Watt".to_string()]);
        let s = reduce(&ViewState::default(), &hosts_unknown, now);
        assert_eq!(s.accelerator, AcceleratorState::Unknown);

        let mut hosts_only = base_facts(now, 1, 0, 0);
        hosts_only.proxy.hosts_block = Some(true);
        hosts_only.proxy.accelerators = None;
        hosts_only.proxy.target_reachable = Some(true);
        let s = reduce(&ViewState::default(), &hosts_only, now);
        assert_eq!(s.accelerator, AcceleratorState::AcceleratingUnverified);
        assert!(!s.accelerator.is_working());
    }

    #[test]
    fn priority_hosts_residue_beats_listener_and_success() {
        let now = t0();
        let mut f = base_facts(now, 1, 0, 0);
        f.proxy.hosts_block = Some(true);
        f.proxy.accelerators = Some(Vec::new());
        f.proxy.listeners = Some(vec![listener(7897, ProxyProtocol::Http)]);
        f.probe.proxy = Some(ProbeOutcome::ok(12, now));
        let s = reduce(&ViewState::default(), &f, now);
        assert_eq!(s.accelerator, AcceleratorState::HostsResidue);
    }

    #[test]
    fn priority_hosts_unverified_beats_proxy_ok() {
        let now = t0();
        let mut f = base_facts(now, 1, 0, 0);
        f.proxy.hosts_block = Some(true);
        f.proxy.accelerators = Some(vec!["Watt".to_string()]);
        f.proxy.target_reachable = Some(false);
        f.proxy.listeners = Some(vec![listener(7897, ProxyProtocol::Http)]);
        f.probe.proxy = Some(ProbeOutcome::ok(42, now));
        let s = reduce(&ViewState::default(), &f, now);
        assert_eq!(s.accelerator, AcceleratorState::AcceleratingUnverified);
    }

    #[test]
    fn priority_blocked_beats_not_accelerating() {
        let t = t0();
        let mut f = base_facts(t, 1, 0, 0);
        f.proxy.listeners = Some(vec![listener(7897, ProxyProtocol::Http)]);
        f.proxy.accelerators = Some(vec!["Watt".to_string()]);
        f.proxy.hosts_block = Some(false);
        let mut s = reduce(&ViewState::default(), &f, t);
        for i in 1..=3u64 {
            let now = at(t, i);
            f.now = now;
            f.probe.proxy = Some(ProbeOutcome::failed(ProbeError::Tcp, now));
            s = reduce(&s, &f, now);
        }
        assert_eq!(s.accelerator, AcceleratorState::ProxyBlocked);
    }

    #[test]
    fn priority_proxy_ok_beats_not_accelerating() {
        let now = t0();
        let mut f = base_facts(now, 1, 0, 0);
        f.proxy.listeners = Some(vec![listener(1080, ProxyProtocol::Socks5)]);
        f.proxy.accelerators = Some(vec!["SakuraCat".to_string()]);
        f.proxy.hosts_block = Some(false);
        f.probe.proxy = Some(ProbeOutcome::ok(18, now));
        let s = reduce(&ViewState::default(), &f, now);
        assert_eq!(s.accelerator, AcceleratorState::ProxyOk(18));
    }

    #[test]
    fn priority_not_accelerating_beats_proxy_without_endpoint() {
        let now = t0();
        let mut f = base_facts(now, 1, 0, 0);
        f.proxy.accelerators = Some(vec!["SakuraCat".to_string()]);
        f.proxy.system.enabled = Some(true);
        f.proxy.listeners = Some(Vec::new());
        let s = reduce(&ViewState::default(), &f, now);
        assert_eq!(
            s.accelerator,
            AcceleratorState::NotAccelerating("SakuraCat".to_string())
        );
    }

    #[test]
    fn history_records_rates_and_tracks_peaks() {
        let t = t0();
        let s0 = prime(t);
        let s1 = view(&s0, at(t, 1), 1, 1_000_000, 300_000);
        assert_eq!(s1.down.bps, Some(1_000_000.0));
        assert_eq!(s1.up.bps, Some(300_000.0));
        assert_eq!(s1.history.down(), &[1_000_000.0]);
        assert_eq!(s1.history.up(), &[300_000.0]);
        assert_eq!(s1.peak_down, Some(1_000_000.0));
        assert_eq!(s1.peak_up, Some(300_000.0));

        let s2 = view(&s1, at(t, 2), 1, 3_000_000, 500_000);
        assert_eq!(s2.history.down(), &[1_000_000.0, 2_000_000.0]);
        assert_eq!(s2.history.up(), &[300_000.0, 200_000.0]);
        assert_eq!(s2.peak_down, Some(2_000_000.0));
        assert_eq!(s2.peak_up, Some(300_000.0));

        let s3 = view(&s2, at(t, 3), 1, 3_500_000, 600_000);
        assert_eq!(s3.history.down(), &[1_000_000.0, 2_000_000.0, 500_000.0]);
        assert_eq!(s3.peak_down, Some(2_000_000.0));
    }

    #[test]
    fn counter_rollback_zeroes_tick_without_history_point() {
        let t = t0();
        let f = base_facts(t, 1, 10_000_000, 5_000_000);
        let s0 = reduce(&ViewState::default(), &f, t);

        let f1 = base_facts(at(t, 1), 1, 11_000_000, 5_100_000);
        let s1 = reduce(&s0, &f1, at(t, 1));
        assert_eq!(s1.down.bps, Some(1_000_000.0));
        assert_eq!(s1.history.down().len(), 1);
        let peak = s1.peak_down;

        let f2 = base_facts(at(t, 2), 1, 5_000_000, 5_050_000);
        let s2 = reduce(&s1, &f2, at(t, 2));
        assert_eq!(s2.down.bps, Some(0.0));
        assert_eq!(s2.history.down().len(), 1, "回退当拍不进入历史");
        assert_eq!(s2.peak_down, peak);

        let f3 = base_facts(at(t, 3), 1, 6_000_000, 5_150_000);
        let s3 = reduce(&s2, &f3, at(t, 3));
        assert_eq!(s3.down.bps, Some(1_000_000.0));
        assert_eq!(s3.history.down(), &[1_000_000.0, 1_000_000.0]);
        assert_eq!(s3.peak_down, peak);
    }

    #[test]
    fn down_links_are_alldown_even_when_a_stale_route_remains() {
        let t = t0();
        let primed = prime(t);

        let mut gone = base_facts(at(t, 1), 1, 4_000_000, 400_000);
        gone.egress.candidates = Some(Vec::new());
        let mut down = adapter(1, 4_000_000, 400_000);
        down.link_up = Some(false);
        gone.egress.route = RouteFacts::Present(down);
        let s = reduce(&primed, &gone, at(t, 1));
        assert_eq!(s.egress, EgressState::AllDown);
        assert_eq!(s.egress.text(), "无网络");
        assert_eq!(s.down.text, "—");

        let mut other_link = base_facts(at(t, 1), 1, 4_000_000, 400_000);
        other_link.egress.candidates = Some(vec![candidate(2)]);
        let mut down = adapter(1, 4_000_000, 400_000);
        down.link_up = Some(false);
        other_link.egress.route = RouteFacts::Present(down);
        let s = reduce(&primed, &other_link, at(t, 1));
        assert_eq!(s.egress, EgressState::NoRoute);
        assert_eq!(s.down.text, "—");
    }

    #[test]
    fn alldown_hides_curve() {
        let t = t0();
        let s0 = prime(t);
        let s1 = view(&s0, at(t, 1), 1, 4_000_000, 400_000);
        assert!(s1.history_visible);

        let mut f = base_facts(at(t, 2), 1, 4_000_000, 400_000);
        f.egress.candidates = Some(Vec::new());
        f.egress.route = RouteFacts::Absent;
        f.connectivity = Connectivity::None;
        let s2 = reduce(&s1, &f, at(t, 2));
        assert_eq!(s2.egress, EgressState::AllDown);
        assert!(!s2.history_visible);
        assert!(s2.egress.curve_hidden());
        assert_eq!(s2.down, RateValue::empty());
        assert_eq!(s2.up, RateValue::empty());
    }

    #[test]
    fn history_caps_at_sixty_points() {
        let t = t0();
        let mut s = prime(t);
        let mut octets = 0u64;
        for i in 1..=70u64 {
            octets += 100_000;
            s = view(&s, at(t, i), 1, octets, octets);
        }
        assert_eq!(s.history.down().len(), HISTORY_LEN);
        assert_eq!(s.history.up().len(), HISTORY_LEN);
        assert_eq!(s.history.down().last(), Some(&100_000.0));
        assert_eq!(s.peak_down, Some(100_000.0));
    }

    #[test]
    fn units_do_not_flicker_near_one_megabyte() {
        let t = t0();
        let mut s = prime(t);
        let mut octets = 0u64;
        for i in 1..=8u64 {
            octets += if i % 2 == 0 { 1_048_575 } else { 1_048_577 };
            s = view(&s, at(t, i), 1, octets, octets);
            assert_eq!(s.down.unit, Some(RateUnit::Mb));
            assert_eq!(s.down.text, "1.0");
            assert_eq!(s.up.unit, Some(RateUnit::Mb));
            assert_eq!(s.up.text, "1.0");
        }
    }

    #[test]
    fn empty_states_never_show_zero_megabytes() {
        let now = t0();
        let starting = reduce(&ViewState::default(), &base_facts(now, 1, 0, 0), now);
        assert_eq!(starting.down.text, "—");
        assert_eq!(starting.down.unit, None);
        assert_eq!(starting.up.text, "—");
        assert_eq!(starting.up.unit, None);

        let mut f = base_facts(at(now, 1), 1, 0, 0);
        f.egress.candidates = Some(Vec::new());
        f.egress.route = RouteFacts::Absent;
        let gone = reduce(&starting, &f, at(now, 1));
        assert_eq!(gone.egress, EgressState::AllDown);
        assert_ne!(gone.down.text, "0.0");
        assert_eq!(gone.down.unit, None);
        assert_ne!(gone.up.text, "0.0");
        assert_eq!(gone.up.unit, None);
    }

    #[test]
    fn unit_hysteresis_holds_across_the_kilobyte_megabyte_boundary() {
        let t = t0();
        let mut s = prime(t);
        let steps = [
            (409_600u64, RateUnit::Kb, "400"),
            (921_600, RateUnit::Kb, "900"),
            (1_110_000, RateUnit::Mb, "1.1"),
            (1_048_576, RateUnit::Mb, "1.0"),
            (943_718, RateUnit::Kb, "922"),
            (1_048_576, RateUnit::Kb, "1024"),
            (1_110_000, RateUnit::Mb, "1.1"),
        ];
        let mut octets = 0u64;
        for (i, (delta, unit, text)) in steps.iter().enumerate() {
            octets += delta;
            s = view(&s, at(t, i as u64 + 1), 1, octets, 0);
            assert_eq!(s.down.unit, Some(*unit), "第 {i} 步单位不该跳变");
            assert_eq!(s.down.text, *text, "第 {i} 步文案");
        }
    }

    #[test]
    fn idle_reads_zero_while_empty_egress_reads_dashes() {
        let t = t0();
        let starting = reduce(&ViewState::default(), &base_facts(t, 1, 0, 0), t);
        assert_eq!(starting.egress, EgressState::Starting);
        assert_eq!(starting.down.text, "—");
        assert_eq!(starting.up.text, "—");
        assert_eq!(starting.down.unit, None);

        let mut no_route = base_facts(at(t, 1), 1, 0, 0);
        no_route.egress.route = RouteFacts::Absent;
        let s = reduce(&starting, &no_route, at(t, 1));
        assert_eq!(s.egress, EgressState::NoRoute);
        assert_eq!(s.down.text, "—");
        assert_eq!(s.up.text, "—");
        assert_eq!(s.down.unit, None);
        assert_eq!(s.up.unit, None);

        let mut s = prime(t);
        for i in 1..=4u64 {
            s = view(&s, at(t, i), 1, 0, 0);
        }
        assert_eq!(s.egress, EgressState::Idle);
        assert_eq!(s.down.text, "0.0");
        assert_eq!(s.down.unit, None);
        assert_eq!(s.down.bps, Some(0.0));
        assert_eq!(s.up.text, "0.0");
        assert_eq!(s.up.unit, None);
    }

    #[test]
    fn stale_and_blocked_keep_the_last_latency_and_mark_it_expired() {
        let t = t0();
        let mut f = base_facts(t, 1, 0, 0);
        f.proxy.listeners = Some(vec![listener(7897, ProxyProtocol::Http)]);
        f.probe.proxy = Some(ProbeOutcome::ok(23, t));
        let mut s = reduce(&ViewState::default(), &f, t);
        assert_eq!(s.accelerator, AcceleratorState::ProxyOk(23));
        assert_eq!(s.last_proxy_ok_ms, Some(23));

        let stale_at = t + f.env.settings.probe.interval * STALE_PERIODS + Duration::from_millis(1);
        f.now = stale_at;
        s = reduce(&s, &f, stale_at);
        assert_eq!(s.accelerator, AcceleratorState::Stale(23));
        assert_eq!(s.accelerator.text(), "23 ms（过期）");
        assert_eq!(s.last_proxy_ok_ms, Some(23));

        for i in 1..=3u64 {
            let now = stale_at + Duration::from_secs(i);
            f.now = now;
            f.probe.proxy = Some(ProbeOutcome::failed(ProbeError::ProxyRefused, now));
            s = reduce(&s, &f, now);
        }
        assert_eq!(s.accelerator, AcceleratorState::ProxyBlocked);
        assert_eq!(s.accelerator.tone(), Tone::Red);
        assert_eq!(s.last_proxy_ok_ms, Some(23));
        let detail = s.probe_detail.clone().unwrap_or_default();
        assert!(detail.contains("代理拒绝"), "{detail}");
        assert!(detail.contains("23 ms"), "{detail}");
        assert!(detail.contains("过期"), "{detail}");
    }

    #[test]
    fn wifi_states_are_mutually_exclusive_and_unknown_never_reads_not_connected() {
        let now = t0();
        let hardware = [None, Some(true), Some(false)];
        let radio = [None, Some(true), Some(false)];
        let associated = [None, Some(true), Some(false)];
        let connectivity = [
            Connectivity::Internet,
            Connectivity::LocalOnly,
            Connectivity::None,
            Connectivity::Unknown,
        ];
        for hardware in hardware {
            for radio in radio {
                for associated in associated {
                    for connectivity in connectivity {
                        let mut f = base_facts(now, 1, 0, 0);
                        f.wifi = WifiFacts {
                            hardware,
                            radio_on: radio,
                            associated,
                            ..WifiFacts::unknown()
                        };
                        f.connectivity = connectivity;
                        let s = reduce(&ViewState::default(), &f, now);
                        let expected = if hardware == Some(false) {
                            WifiState::NoHardware
                        } else if radio == Some(false) {
                            WifiState::RadioOff
                        } else if associated == Some(false) {
                            WifiState::NotConnected
                        } else if associated == Some(true) {
                            if matches!(connectivity, Connectivity::LocalOnly | Connectivity::None)
                            {
                                WifiState::ConnectedNoInternet
                            } else {
                                WifiState::Connected
                            }
                        } else {
                            WifiState::Unknown
                        };
                        assert_eq!(
                            s.wifi, expected,
                            "hardware={hardware:?} radio={radio:?} associated={associated:?} connectivity={connectivity:?}"
                        );
                        if associated.is_none() {
                            assert_ne!(s.wifi, WifiState::NotConnected, "未知不能落到未连接");
                        }
                    }
                }
            }
        }
        let mut texts: Vec<&str> = [
            WifiState::NoHardware,
            WifiState::RadioOff,
            WifiState::NotConnected,
            WifiState::Connected,
            WifiState::ConnectedNoInternet,
            WifiState::Unknown,
        ]
        .into_iter()
        .map(|state| state.text())
        .collect();
        texts.sort_unstable();
        texts.dedup();
        assert_eq!(texts.len(), 6, "六个 Wi-Fi 状态的文案必须互不相同");
    }

    #[test]
    fn probe_failure_reasons_reach_the_detail_layer() {
        let cases = [
            (ProbeError::Dns, "DNS"),
            (ProbeError::Tcp, "TCP"),
            (ProbeError::Tls, "TLS"),
            (ProbeError::Http, "HTTP"),
            (ProbeError::Timeout, "超时"),
            (ProbeError::ProxyRefused, "代理拒绝"),
        ];
        for (error, needle) in cases {
            let now = t0();
            let mut f = base_facts(now, 1, 0, 0);
            f.proxy.listeners = Some(vec![listener(7897, ProxyProtocol::Http)]);
            f.probe.proxy = Some(ProbeOutcome::failed(error, now));
            let s = reduce(&ViewState::default(), &f, now);
            assert_eq!(s.probe_error, Some(error));
            let detail = s.probe_detail.clone().unwrap_or_default();
            assert!(
                detail.contains(needle),
                "{error:?} 的详情应含 {needle}，实际 {detail}"
            );
            assert!(
                !matches!(s.accelerator.tone(), Tone::Green | Tone::Orange),
                "{error:?} 失败不能是工作色"
            );
        }
    }

    #[test]
    fn unknown_facts_never_read_as_zero_or_connected_or_working() {
        let t = t0();
        let s = prime(t);
        let now = at(t, 1);
        let s = reduce(&s, &SystemFacts::unknown(now), now);
        assert_eq!(s.down.text, "—");
        assert_eq!(s.down.bps, None);
        assert_eq!(s.up.text, "—");
        assert_eq!(s.up.bps, None);
        assert_ne!(s.egress, EgressState::Active, "缺事实时不能声称已连接");
        assert_eq!(s.egress, EgressState::NoRoute);
        assert_eq!(s.wifi, WifiState::Unknown);
        assert!(!matches!(s.accelerator.tone(), Tone::Green | Tone::Orange));
        assert!(!s.accelerator.is_working());
        assert!(s.probe_error.is_none());
        assert!(s.probe_detail.is_none());
    }
}
