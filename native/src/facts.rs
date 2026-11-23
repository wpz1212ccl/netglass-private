#![allow(dead_code)]

use std::time::{Duration, Instant};

#[path = "connectivity.rs"]
pub mod connectivity;
#[path = "wifi.rs"]
pub mod wifi;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Connectivity {
    Internet,
    LocalOnly,
    None,
    #[default]
    Unknown,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum EgressKind {
    Dialup,
    Wifi,
    Ethernet,
    Tun,
    Vpn,
    #[default]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EgressAdapter {
    pub luid: u64,
    pub alias: Option<String>,
    pub kind: EgressKind,
    pub link_up: Option<bool>,
    pub in_octets: Option<u64>,
    pub out_octets: Option<u64>,
    pub link_bps: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkCandidate {
    pub luid: u64,
    pub alias: Option<String>,
    pub kind: EgressKind,
    pub link_up: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum RouteFacts {
    Present(EgressAdapter),
    Absent,
    #[default]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EgressFacts {
    pub candidates: Option<Vec<LinkCandidate>>,
    pub route: RouteFacts,
    pub route_v6: Option<bool>,
}

impl EgressFacts {
    pub fn unknown() -> Self {
        Self {
            candidates: None,
            route: RouteFacts::Unknown,
            route_v6: None,
        }
    }
}

impl Default for EgressFacts {
    fn default() -> Self {
        Self::unknown()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Band {
    B2_4G,
    B5G,
    B6G,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WifiFacts {
    pub hardware: Option<bool>,
    pub radio_on: Option<bool>,
    pub associated: Option<bool>,
    pub ssid: Option<String>,
    pub signal_percent: Option<u8>,
    pub band: Option<Band>,
    pub rx_bps: Option<u64>,
    pub tx_bps: Option<u64>,
}

impl WifiFacts {
    pub fn unknown() -> Self {
        Self {
            hardware: None,
            radio_on: None,
            associated: None,
            ssid: None,
            signal_percent: None,
            band: None,
            rx_bps: None,
            tx_bps: None,
        }
    }
}

impl Default for WifiFacts {
    fn default() -> Self {
        Self::unknown()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ProxyProtocol {
    Http,
    Socks5,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProxyEndpoint {
    pub host: String,
    pub port: u16,
    pub protocol: ProxyProtocol,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Listener {
    pub port: u16,
    pub protocol: ProxyProtocol,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct SystemProxyFacts {
    pub enabled: Option<bool>,
    pub endpoint: Option<ProxyEndpoint>,
    pub pac_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProxyFacts {
    pub system: SystemProxyFacts,
    pub listeners: Option<Vec<Listener>>,
    pub accelerators: Option<Vec<String>>,
    pub hosts_block: Option<bool>,
    pub target_reachable: Option<bool>,
}

impl ProxyFacts {
    pub fn unknown() -> Self {
        Self {
            system: SystemProxyFacts::default(),
            listeners: None,
            accelerators: None,
            hosts_block: None,
            target_reachable: None,
        }
    }
}

impl Default for ProxyFacts {
    fn default() -> Self {
        Self::unknown()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ProbeError {
    Dns,
    Tcp,
    Tls,
    Http,
    Timeout,
    ProxyRefused,
}

impl ProbeError {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Dns => "dns",
            Self::Tcp => "tcp",
            Self::Tls => "tls",
            Self::Http => "http",
            Self::Timeout => "timeout",
            Self::ProxyRefused => "proxy-refused",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeOutcome {
    pub ok: bool,
    pub latency_ms: Option<u32>,
    pub error: Option<ProbeError>,
    pub finished_at: Instant,
}

impl ProbeOutcome {
    pub fn ok(latency_ms: u32, finished_at: Instant) -> Self {
        Self {
            ok: true,
            latency_ms: Some(latency_ms),
            error: None,
            finished_at,
        }
    }

    pub fn failed(error: ProbeError, finished_at: Instant) -> Self {
        Self {
            ok: false,
            latency_ms: None,
            error: Some(error),
            finished_at,
        }
    }

    pub fn fresh_at(&self, now: Instant, max_age: Duration) -> bool {
        now.saturating_duration_since(self.finished_at) <= max_age
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ProbeFacts {
    pub direct: Option<ProbeOutcome>,
    pub proxy: Option<ProbeOutcome>,
}

impl ProbeFacts {
    pub fn latest(&self) -> Option<&ProbeOutcome> {
        match (&self.direct, &self.proxy) {
            (Some(a), Some(b)) => Some(if a.finished_at >= b.finished_at { a } else { b }),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayFacts {
    pub device: String,
    pub work: Rect,
    pub dpi: u32,
    pub primary: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SystemTheme {
    Light,
    Dark,
    #[default]
    Unknown,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ThemeChoice {
    #[default]
    Auto,
    Light,
    Dark,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum PowerSource {
    Ac,
    Battery,
    #[default]
    Unknown,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Anchor {
    TopCenter,
    TopRight,
    #[default]
    BottomRight,
    Left,
    Right,
    Custom,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbePolicy {
    pub enabled: bool,
    pub allow_on_battery: bool,
    pub allow_on_metered: bool,
    pub direct: bool,
    pub target: String,
    pub interval: Duration,
    pub timeout: Duration,
}

impl Default for ProbePolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            allow_on_battery: false,
            allow_on_metered: false,
            direct: false,
            target: "github.com".to_string(),
            interval: Duration::from_secs(30),
            timeout: Duration::from_secs(5),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserSettings {
    pub anchor: Anchor,
    pub theme: ThemeChoice,
    pub pin_expanded: bool,
    pub probe: ProbePolicy,
}

impl Default for UserSettings {
    fn default() -> Self {
        Self {
            anchor: Anchor::BottomRight,
            theme: ThemeChoice::Auto,
            pin_expanded: false,
            probe: ProbePolicy::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvironmentFacts {
    pub displays: Option<Vec<DisplayFacts>>,
    pub theme: SystemTheme,
    pub power: PowerSource,
    pub metered: Option<bool>,
    pub settings: UserSettings,
}

impl EnvironmentFacts {
    pub fn unknown() -> Self {
        Self {
            displays: None,
            theme: SystemTheme::Unknown,
            power: PowerSource::Unknown,
            metered: None,
            settings: UserSettings::default(),
        }
    }
}

impl Default for EnvironmentFacts {
    fn default() -> Self {
        Self::unknown()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemFacts {
    pub now: Instant,
    pub egress: EgressFacts,
    pub connectivity: Connectivity,
    pub wifi: WifiFacts,
    pub proxy: ProxyFacts,
    pub probe: ProbeFacts,
    pub env: EnvironmentFacts,
}

impl SystemFacts {
    pub fn unknown(now: Instant) -> Self {
        Self {
            now,
            egress: EgressFacts::unknown(),
            connectivity: Connectivity::Unknown,
            wifi: WifiFacts::unknown(),
            proxy: ProxyFacts::unknown(),
            probe: ProbeFacts::default(),
            env: EnvironmentFacts::unknown(),
        }
    }
}

pub struct FactsSampler {
    egress: crate::netmon::EgressSampler,
    wifi: wifi::WifiSampler,
    connectivity: connectivity::ConnectivitySampler,
    settings: UserSettings,
}

impl FactsSampler {
    pub fn new(settings: UserSettings) -> Self {
        Self {
            egress: crate::netmon::EgressSampler::new(),
            wifi: wifi::WifiSampler::new(),
            connectivity: connectivity::ConnectivitySampler::new(),
            settings,
        }
    }

    pub fn set_settings(&mut self, settings: UserSettings) {
        self.settings = settings;
    }

    pub fn sample(&mut self, now: Instant) -> SystemFacts {
        let mut facts = SystemFacts::unknown(now);
        facts.egress = self.egress.sample(now);
        facts.connectivity = self.connectivity.sample(now);
        facts.wifi = self.wifi.facts(now);
        facts.proxy = crate::probe::proxy_facts();
        facts.env.power = crate::probe::power_source();
        facts.env.settings = self.settings.clone();
        facts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_facts_leave_every_source_unknown() {
        let now = Instant::now();
        let f = SystemFacts::unknown(now);
        assert_eq!(f.now, now);
        assert_eq!(f.egress.candidates, None);
        assert_eq!(f.egress.route, RouteFacts::Unknown);
        assert_eq!(f.egress.route_v6, None);
        assert_eq!(f.connectivity, Connectivity::Unknown);
        assert_eq!(f.wifi, WifiFacts::unknown());
        assert_eq!(f.proxy, ProxyFacts::unknown());
        assert_eq!(f.probe, ProbeFacts::default());
        assert_eq!(f.env.displays, None);
        assert_eq!(f.env.theme, SystemTheme::Unknown);
        assert_eq!(f.env.power, PowerSource::Unknown);
        assert_eq!(f.env.metered, None);
        assert!(f.env.settings.probe.enabled);
        assert!(f.egress.route != RouteFacts::Absent);
        assert!(f.proxy.listeners.is_none());
        assert!(f.proxy.accelerators.is_none());
        assert!(f.proxy.hosts_block.is_none());
    }

    #[test]
    fn probe_outcome_carries_category_and_finish_time() {
        let at = Instant::now();
        let fail = ProbeOutcome::failed(ProbeError::Tls, at);
        assert!(!fail.ok);
        assert_eq!(fail.error, Some(ProbeError::Tls));
        assert_eq!(fail.error.unwrap().as_str(), "tls");
        assert_eq!(fail.finished_at, at);
        assert_eq!(fail.latency_ms, None);

        let ok = ProbeOutcome::ok(23, at);
        assert!(ok.ok);
        assert_eq!(ok.latency_ms, Some(23));
        assert_eq!(ok.error, None);
    }

    #[test]
    fn probe_error_categories_are_the_six_spec_names() {
        let names: Vec<&str> = [
            ProbeError::Dns,
            ProbeError::Tcp,
            ProbeError::Tls,
            ProbeError::Http,
            ProbeError::Timeout,
            ProbeError::ProxyRefused,
        ]
        .iter()
        .map(|e| e.as_str())
        .collect();
        assert_eq!(
            names,
            vec!["dns", "tcp", "tls", "http", "timeout", "proxy-refused"]
        );
    }

    #[test]
    fn latest_probe_is_the_most_recently_finished() {
        let t = Instant::now();
        let direct = ProbeOutcome::failed(ProbeError::Dns, t);
        let proxy = ProbeOutcome::ok(30, t + Duration::from_secs(1));
        let facts = ProbeFacts {
            direct: Some(direct),
            proxy: Some(proxy.clone()),
        };
        assert_eq!(facts.latest(), Some(&proxy));
        assert_eq!(ProbeFacts::default().latest(), None);
    }

    #[test]
    fn default_probe_policy_is_thirty_seconds_and_five_second_timeout() {
        let p = ProbePolicy::default();
        assert!(p.enabled);
        assert!(!p.allow_on_battery);
        assert!(!p.allow_on_metered);
        assert!(!p.direct);
        assert_eq!(p.target, "github.com");
        assert_eq!(p.interval, Duration::from_secs(30));
        assert_eq!(p.timeout, Duration::from_secs(5));
    }
}
