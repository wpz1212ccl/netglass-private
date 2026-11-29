use std::fmt::Write as _;

use crate::card;
use crate::facts;
use crate::fx;
use crate::lock;
use crate::render;
use crate::view;

#[derive(Clone, Debug, Default)]
pub struct Rates {
    pub down: Option<(String, String)>,
    pub up: Option<(String, String)>,
}

impl Rates {
    pub fn capture(view: &view::ViewState) -> Self {
        Self {
            down: Some(rate_pair(&view.down)),
            up: Some(rate_pair(&view.up)),
        }
    }

    pub fn animated(down: f64, up: f64, unit_mb: &mut bool) -> Self {
        Self {
            down: Some(fmt_hysteresis(down, unit_mb)),
            up: Some(card::format_rate(up)),
        }
    }

    fn down_text(&self) -> (String, String) {
        self.down.clone().unwrap_or_else(blank_rate)
    }

    fn up_text(&self) -> (String, String) {
        self.up.clone().unwrap_or_else(blank_rate)
    }
}

fn blank_rate() -> (String, String) {
    ("—".to_string(), String::new())
}

fn rate_pair(value: &view::RateValue) -> (String, String) {
    (
        value.text.clone(),
        value
            .unit
            .map(|unit| unit.as_str().to_string())
            .unwrap_or_default(),
    )
}

#[derive(Clone, Copy, Debug)]
pub struct DotInput {
    pub rgb: (u8, u8, u8),
    pub glow: f32,
    pub alpha: f32,
    pub scale: f32,
    pub phase: u8,
}

pub struct ViewInput<'a> {
    pub view: &'a view::ViewState,
    pub facts: Option<&'a facts::SystemFacts>,
    pub rates: &'a Rates,
    pub hint: bool,
    pub locked: bool,
    pub hover: bool,
}

pub struct FrameInput<'a> {
    pub page: ViewInput<'a>,
    pub hover_fx: fx::HoverFx,
    pub active: bool,
    pub content_alpha: f32,
    pub dot: DotInput,
    pub booting: bool,
}

struct Page {
    title: String,
    state: String,
    down: (String, String),
    up: (String, String),
    wifi: String,
    wifi_ok: bool,
    foot_proxy: String,
    proxy_tone: card::Tone,
    latency: Option<f64>,
    link_mbps: Option<f64>,
    details: [card::DetailRow; 5],
}

impl Page {
    fn of(input: &ViewInput) -> Self {
        let view = input.view;
        Self {
            title: title_of(input.facts),
            state: state_line(view, input),
            down: input.rates.down_text(),
            up: input.rates.up_text(),
            wifi: view.wifi.text().to_string(),
            wifi_ok: view.wifi.is_connected(),
            foot_proxy: view.accelerator.text(),
            proxy_tone: tone_of(view.accelerator.tone()),
            latency: view.last_proxy_ok_ms.map(f64::from),
            link_mbps: link_mbps_of(input.facts),
            details: details_of(view, input.facts),
        }
    }
}

pub fn project(input: &FrameInput) -> render::Frame {
    let dot = dot_paint(input);
    if input.booting {
        return render::Frame {
            title: "正在读取".to_string(),
            state: lock::state_text("—", input.page.locked),
            down_value: "—".to_string(),
            down_unit: String::new(),
            up_value: "—".to_string(),
            up_unit: String::new(),
            wifi: "—".to_string(),
            wifi_ok: false,
            proxy: "未知".to_string(),
            proxy_tone: card::Tone::Warn,
            details: boot_details(),
            hist: Vec::new(),
            hover: input.page.hover,
            hover_fx: input.hover_fx,
            active: input.active,
            dot,
            content_alpha: input.content_alpha,
        };
    }
    let page = Page::of(&input.page);
    render::Frame {
        title: page.title,
        state: page.state,
        down_value: page.down.0,
        down_unit: page.down.1,
        up_value: page.up.0,
        up_unit: page.up.1,
        wifi: page.wifi,
        wifi_ok: page.wifi_ok,
        proxy: page.foot_proxy,
        proxy_tone: page.proxy_tone,
        details: page.details,
        hist: history_frame(input.page.view),
        hover: input.page.hover,
        hover_fx: input.hover_fx,
        active: input.active,
        dot,
        content_alpha: input.content_alpha,
    }
}

pub fn content_key(input: &ViewInput, island: bool) -> String {
    let (down_value, down_unit) = input.rates.down_text();
    let (up_value, up_unit) = input.rates.up_text();
    if island {
        return format!(
            "i|{:?}|{}|{} {}|{} {}",
            input.view.egress,
            proxy_unknown(input.facts),
            down_value,
            down_unit,
            up_value,
            up_unit
        );
    }
    let page = Page::of(input);
    let mut key = String::new();
    let _ = write!(
        key,
        "{}|{}|{} {}|{} {}|{}|{}|{}|{:?}|{}|{:?}|{:?}|{:?}|{}",
        page.title,
        page.state,
        page.down.0,
        page.down.1,
        page.up.0,
        page.up.1,
        page.wifi,
        page.wifi_ok,
        page.foot_proxy,
        page.proxy_tone,
        page.details[4].value,
        page.details[4].tone,
        page.latency,
        page.link_mbps,
        input.hover
    );
    for cell in &page.details {
        let _ = write!(key, "|{}={:?}", cell.value, cell.tone);
    }
    let (hist, up_hist) = history_series(input.view);
    for v in hist {
        let _ = write!(key, ",{v:.0}");
    }
    key.push('|');
    for v in up_hist {
        let _ = write!(key, ",{v:.0}");
    }
    key
}

fn dot_paint(input: &FrameInput) -> render::DotPaint {
    let mut dot = render::DotPaint {
        rgb: input.dot.rgb,
        glow: input.dot.glow,
        alpha: input.dot.alpha,
        scale: input.dot.scale,
        phase: input.dot.phase,
    };
    if proxy_unknown(input.page.facts) {
        dot.rgb = (0x9A, 0xA1, 0xAA);
        dot.glow = 0.0;
    }
    dot
}

fn boot_details() -> [card::DetailRow; 5] {
    [
        detail_row("延迟", "—".to_string(), card::Tone::Normal, false),
        detail_row("峰值", "—".to_string(), card::Tone::Normal, false),
        detail_row("链路", "—".to_string(), card::Tone::Normal, false),
        detail_row("SSID", "—".to_string(), card::Tone::Normal, false),
        detail_row("代理", "未知".to_string(), card::Tone::Warn, true),
    ]
}

fn details_of(view: &view::ViewState, facts: Option<&facts::SystemFacts>) -> [card::DetailRow; 5] {
    let (latency, latency_tone) = latency_text(view);
    [
        detail_row("延迟", latency, latency_tone, false),
        detail_row("峰值", peak_text(view), card::Tone::Normal, false),
        detail_row("链路", link_text(view, facts), card::Tone::Normal, false),
        detail_row("SSID", ssid_text(facts), card::Tone::Normal, false),
        detail_row(
            "代理",
            detail_proxy(view),
            tone_of(view.accelerator.tone()),
            true,
        ),
    ]
}

fn detail_row(
    label: &'static str,
    value: String,
    tone: card::Tone,
    span2: bool,
) -> card::DetailRow {
    card::DetailRow {
        label,
        value,
        tone,
        span2,
    }
}

fn state_line(view: &view::ViewState, input: &ViewInput) -> String {
    if input.hint {
        return "双击收回 · 拖动移动".to_string();
    }
    lock::state_text(view.egress.text(), input.locked)
}

fn adapter_of(facts: Option<&facts::SystemFacts>) -> Option<&facts::EgressAdapter> {
    match facts.map(|f| &f.egress.route) {
        Some(facts::RouteFacts::Present(adapter)) => Some(adapter),
        _ => None,
    }
}

fn title_of(facts: Option<&facts::SystemFacts>) -> String {
    match adapter_of(facts) {
        Some(adapter) => adapter
            .alias
            .clone()
            .filter(|alias| !alias.is_empty())
            .unwrap_or_else(|| route_kind_text(adapter.kind).to_string()),
        None => match facts.map(|f| &f.egress.route) {
            Some(facts::RouteFacts::Absent) => "无出口".to_string(),
            _ => "未知".to_string(),
        },
    }
}

fn link_mbps_of(facts: Option<&facts::SystemFacts>) -> Option<f64> {
    adapter_of(facts).and_then(|adapter| adapter.link_bps.map(|bps| bps as f64 / 1.0e6))
}

fn detail_proxy(view: &view::ViewState) -> String {
    view.probe_detail
        .clone()
        .unwrap_or_else(|| view.accelerator.text())
}

fn peak_text(view: &view::ViewState) -> String {
    view.peak_down
        .map(|bps| {
            let (number, unit) = card::format_rate(bps);
            format!("{number} {unit}")
        })
        .unwrap_or_else(|| "—".to_string())
}

fn link_text(view: &view::ViewState, facts: Option<&facts::SystemFacts>) -> String {
    let route_absent = matches!(
        facts.map(|f| &f.egress.route),
        Some(facts::RouteFacts::Absent)
    );
    if route_absent && facts.and_then(|f| f.egress.route_v6) == Some(true) {
        return "仅 IPv6".to_string();
    }
    if view.wifi.is_connected() {
        if let Some(summary) = facts.and_then(|f| wifi_summary(&f.wifi)) {
            return summary;
        }
    }
    match link_mbps_of(facts) {
        Some(mbps) => format!("{mbps:.0} Mbps"),
        None => "—".to_string(),
    }
}

fn ssid_text(facts: Option<&facts::SystemFacts>) -> String {
    facts
        .and_then(|f| f.wifi.ssid.clone())
        .unwrap_or_else(|| "—".to_string())
}

fn history_series(view: &view::ViewState) -> ([f64; view::HISTORY_LEN], [f64; view::HISTORY_LEN]) {
    let mut down = [0.0; view::HISTORY_LEN];
    let mut up = [0.0; view::HISTORY_LEN];
    pad_tail(&mut down, view.history.down());
    pad_tail(&mut up, view.history.up());
    (down, up)
}

fn pad_tail(dst: &mut [f64], src: &[f64]) {
    let n = src.len().min(dst.len());
    let offset = dst.len() - n;
    dst[offset..].copy_from_slice(&src[src.len() - n..]);
}

fn history_frame(view: &view::ViewState) -> Vec<f64> {
    if view.history_visible {
        history_series(view).0.to_vec()
    } else {
        Vec::new()
    }
}

pub fn probe_log_key(view: &view::ViewState) -> String {
    let kind = match &view.accelerator {
        view::AcceleratorState::HostsResidue => "hosts-residue".to_string(),
        view::AcceleratorState::AcceleratingUnverified => "accelerating-unverified".to_string(),
        view::AcceleratorState::Accelerating(name) => format!("accelerating:{name}"),
        view::AcceleratorState::ProxyBlocked => "proxy-blocked".to_string(),
        view::AcceleratorState::ProxyOk(_) => "proxy-ok".to_string(),
        view::AcceleratorState::NotAccelerating(name) => format!("not-accelerating:{name}"),
        view::AcceleratorState::ProxyConfiguredNoEndpoint => "proxy-no-endpoint".to_string(),
        view::AcceleratorState::Paused => "paused".to_string(),
        view::AcceleratorState::Stale(_) => "stale".to_string(),
        view::AcceleratorState::Off => "off".to_string(),
        view::AcceleratorState::Unknown => "unknown".to_string(),
    };
    let error = view
        .probe_error
        .map(|error| format!("{error:?}"))
        .unwrap_or_default();
    let detail = match &view.accelerator {
        view::AcceleratorState::HostsResidue
        | view::AcceleratorState::AcceleratingUnverified
        | view::AcceleratorState::NotAccelerating(_)
        | view::AcceleratorState::ProxyConfiguredNoEndpoint
        | view::AcceleratorState::Paused => view.probe_detail.clone().unwrap_or_default(),
        _ => String::new(),
    };
    format!("{kind}|{error}|{detail}")
}

pub fn latency_text(view: &view::ViewState) -> (String, card::Tone) {
    match &view.accelerator {
        view::AcceleratorState::ProxyOk(ms) => (format!("{ms} ms"), card::Tone::Normal),
        view::AcceleratorState::ProxyBlocked => match view.last_proxy_ok_ms {
            Some(ms) => (format!("{ms} ms（过期）"), card::Tone::Warn),
            None => ("不通".to_string(), card::Tone::Error),
        },
        view::AcceleratorState::Stale(ms) => (format!("{ms} ms（过期）"), card::Tone::Warn),
        view::AcceleratorState::Paused => ("暂停".to_string(), card::Tone::Warn),
        _ => ("—".to_string(), card::Tone::Normal),
    }
}

pub fn proxy_unknown(facts: Option<&facts::SystemFacts>) -> bool {
    match facts {
        None => true,
        Some(f) => {
            f.proxy.listeners.is_none()
                && f.proxy.accelerators.is_none()
                && f.proxy.hosts_block.is_none()
        }
    }
}

pub fn tone_of(tone: view::Tone) -> card::Tone {
    match tone {
        view::Tone::Red => card::Tone::Error,
        view::Tone::Amber => card::Tone::Warn,
        view::Tone::Green | view::Tone::Orange | view::Tone::Grey => card::Tone::Normal,
    }
}

pub fn dot_of(state: &view::AcceleratorState) -> crate::island::DotColor {
    use crate::island::DotColor;
    match state {
        view::AcceleratorState::Accelerating(name) => {
            crate::island::dot_color(std::slice::from_ref(name))
        }
        view::AcceleratorState::HostsResidue | view::AcceleratorState::ProxyBlocked => {
            DotColor::Red
        }
        view::AcceleratorState::AcceleratingUnverified
        | view::AcceleratorState::NotAccelerating(_)
        | view::AcceleratorState::ProxyConfiguredNoEndpoint => DotColor::Yellow,
        view::AcceleratorState::ProxyOk(_) => DotColor::Green,
        view::AcceleratorState::Paused
        | view::AcceleratorState::Stale(_)
        | view::AcceleratorState::Off
        | view::AcceleratorState::Unknown => DotColor::Grey,
    }
}

pub fn wifi_summary(wifi: &facts::WifiFacts) -> Option<String> {
    let signal = wifi.signal_percent?;
    let band = match wifi.band {
        Some(facts::Band::B2_4G) => "2.4G",
        Some(facts::Band::B5G) => "5G",
        Some(facts::Band::B6G) => "6G",
        None => return Some(format!("{signal}%")),
    };
    Some(format!("{band} · {signal}%"))
}

pub fn route_kind_text(kind: facts::EgressKind) -> &'static str {
    match kind {
        facts::EgressKind::Dialup => "拨号连接",
        facts::EgressKind::Wifi => "WLAN",
        facts::EgressKind::Ethernet => "以太网",
        facts::EgressKind::Tun => "TUN",
        facts::EgressKind::Vpn => "VPN",
        facts::EgressKind::Unknown => "网络",
    }
}

fn fmt_hysteresis(v: f64, mb: &mut bool) -> (String, String) {
    if !v.is_finite() || v < 1024.0 {
        return ("0.0".to_string(), "MB/s".to_string());
    }
    let m = v / 1048576.0;
    if *mb {
        if m < 0.95 {
            *mb = false;
        }
    } else if m > 1.05 {
        *mb = true;
    }
    if *mb {
        (format!("{m:.1}"), "MB/s".to_string())
    } else {
        (
            format!("{}", (v / 1024.0).round() as i64),
            "KB/s".to_string(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::{Band, Connectivity, EgressAdapter, EgressKind, RouteFacts, SystemFacts};
    use std::time::{Duration, Instant};

    fn base_facts(route: RouteFacts) -> SystemFacts {
        let mut facts = SystemFacts::unknown(Instant::now());
        facts.egress.route = route;
        facts.connectivity = Connectivity::Internet;
        facts
    }

    fn adapter(alias: Option<&str>, kind: EgressKind, link_bps: Option<u64>) -> EgressAdapter {
        EgressAdapter {
            luid: 1,
            alias: alias.map(str::to_string),
            kind,
            link_up: Some(true),
            in_octets: None,
            out_octets: None,
            link_bps,
        }
    }

    fn known_proxy() -> SystemFacts {
        let mut facts = base_facts(RouteFacts::Present(adapter(
            Some("以太网 2"),
            EgressKind::Ethernet,
            Some(1_000_000_000),
        )));
        facts.proxy.listeners = Some(Vec::new());
        facts.proxy.accelerators = Some(Vec::new());
        facts.proxy.hosts_block = Some(false);
        facts
    }

    fn view_with(
        accelerator: view::AcceleratorState,
        egress: view::EgressState,
        wifi: view::WifiState,
    ) -> view::ViewState {
        view::ViewState {
            accelerator,
            egress,
            wifi,
            ..Default::default()
        }
    }

    fn rates(down: (&str, &str), up: (&str, &str)) -> Rates {
        Rates {
            down: Some((down.0.to_string(), down.1.to_string())),
            up: Some((up.0.to_string(), up.1.to_string())),
        }
    }

    fn page<'a>(
        view: &'a view::ViewState,
        facts: Option<&'a SystemFacts>,
        rates: &'a Rates,
    ) -> ViewInput<'a> {
        ViewInput {
            view,
            facts,
            rates,
            hint: false,
            locked: false,
            hover: false,
        }
    }

    fn frame_input<'a>(page: ViewInput<'a>) -> FrameInput<'a> {
        FrameInput {
            page,
            hover_fx: fx::HoverFx::IDLE,
            active: false,
            content_alpha: 1.0,
            dot: DotInput {
                rgb: (0x34, 0xC7, 0x59),
                glow: 0.4,
                alpha: 1.0,
                scale: 1.0,
                phase: 3,
            },
            booting: false,
        }
    }

    fn frame_of(
        view: &view::ViewState,
        facts: Option<&SystemFacts>,
        rates: &Rates,
    ) -> render::Frame {
        project(&frame_input(page(view, facts, rates)))
    }

    #[test]
    fn title_prefers_alias_then_kind_then_absence() {
        let named = base_facts(RouteFacts::Present(adapter(
            Some("WLAN 2"),
            EgressKind::Wifi,
            None,
        )));
        assert_eq!(title_of(Some(&named)), "WLAN 2");
        let blank = base_facts(RouteFacts::Present(adapter(
            Some(""),
            EgressKind::Tun,
            None,
        )));
        assert_eq!(title_of(Some(&blank)), "TUN");
        let unnamed = base_facts(RouteFacts::Present(adapter(None, EgressKind::Dialup, None)));
        assert_eq!(title_of(Some(&unnamed)), "拨号连接");
        let absent = base_facts(RouteFacts::Absent);
        assert_eq!(title_of(Some(&absent)), "无出口");
        let unknown = base_facts(RouteFacts::Unknown);
        assert_eq!(title_of(Some(&unknown)), "未知");
        assert_eq!(title_of(None), "未知");
    }

    #[test]
    fn state_line_yields_to_hint_and_appends_lock() {
        let state = view_with(
            view::AcceleratorState::Off,
            view::EgressState::Active,
            view::WifiState::Connected,
        );
        let blank = Rates::default();
        let mut input = page(&state, None, &blank);
        assert_eq!(state_line(&state, &input), "已连接");
        input.locked = true;
        assert_eq!(state_line(&state, &input), "已连接 · 已锁定");
        input.hint = true;
        assert_eq!(state_line(&state, &input), "双击收回 · 拖动移动");
    }

    #[test]
    fn rate_snapshot_drives_the_header_numbers() {
        let state = view_with(
            view::AcceleratorState::ProxyOk(23),
            view::EgressState::Active,
            view::WifiState::Connected,
        );
        let known = known_proxy();
        let measured = rates(("2.9", "MB/s"), ("148", "KB/s"));
        let f = frame_of(&state, Some(&known), &measured);
        assert_eq!(
            (f.down_value.as_str(), f.down_unit.as_str()),
            ("2.9", "MB/s")
        );
        assert_eq!((f.up_value.as_str(), f.up_unit.as_str()), ("148", "KB/s"));
        let blank = frame_of(&state, Some(&known), &Rates::default());
        assert_eq!(
            (blank.down_value.as_str(), blank.down_unit.as_str()),
            ("—", "")
        );
        assert_eq!((blank.up_value.as_str(), blank.up_unit.as_str()), ("—", ""));
    }

    #[test]
    fn detail_layer_joins_probe_route_wifi_and_ssid() {
        let mut state = view_with(
            view::AcceleratorState::ProxyOk(23),
            view::EgressState::Active,
            view::WifiState::Connected,
        );
        state.peak_down = Some(2.9 * 1048576.0);
        state.probe_detail = Some("Watt 加速中".to_string());
        let mut known = known_proxy();
        known.wifi.ssid = Some("ChinaNet".to_string());
        known.wifi.signal_percent = Some(82);
        known.wifi.band = Some(Band::B5G);
        let f = frame_of(&state, Some(&known), &Rates::default());
        assert_eq!(f.details[0].label, "延迟");
        assert_eq!(f.details[0].value, "23 ms");
        assert_eq!(f.details[0].tone, card::Tone::Normal);
        assert_eq!(f.details[1].label, "峰值");
        assert_eq!(f.details[1].value, "2.9 MB/s");
        assert_eq!(f.details[2].label, "链路");
        assert_eq!(f.details[2].value, "5G · 82%");
        assert_eq!(f.details[3].label, "SSID");
        assert_eq!(f.details[3].value, "ChinaNet");
        assert_eq!(f.details[4].label, "代理");
        assert_eq!(f.details[4].value, "Watt 加速中");
        assert!(f.details[4].span2);
        assert_eq!(f.proxy, "23 ms");
    }

    #[test]
    fn link_cell_falls_back_to_rate_then_ipv6_then_dash() {
        let state = view_with(
            view::AcceleratorState::Off,
            view::EgressState::Active,
            view::WifiState::NotConnected,
        );
        let wired = base_facts(RouteFacts::Present(adapter(
            Some("以太网 2"),
            EgressKind::Ethernet,
            Some(1_000_000_000),
        )));
        assert_eq!(link_text(&state, Some(&wired)), "1000 Mbps");
        let mut only_v6 = base_facts(RouteFacts::Absent);
        only_v6.egress.route_v6 = Some(true);
        assert_eq!(link_text(&state, Some(&only_v6)), "仅 IPv6");
        assert_eq!(link_text(&state, None), "—");
    }

    #[test]
    fn footer_wifi_mirrors_view_connectivity() {
        let known = known_proxy();
        let rows = [
            (view::WifiState::Connected, "已连接", true),
            (
                view::WifiState::ConnectedNoInternet,
                "已连接无 Internet",
                true,
            ),
            (view::WifiState::NotConnected, "未连接", false),
            (view::WifiState::RadioOff, "已关闭", false),
            (view::WifiState::NoHardware, "无硬件", false),
            (view::WifiState::Unknown, "未知", false),
        ];
        for (wifi, text, ok) in rows {
            let state = view_with(view::AcceleratorState::Off, view::EgressState::Active, wifi);
            let f = frame_of(&state, Some(&known), &Rates::default());
            assert_eq!(f.wifi, text);
            assert_eq!(f.wifi_ok, ok);
        }
    }

    #[test]
    fn boot_frame_is_the_reading_placeholder() {
        let state = view::ViewState::default();
        let blank = Rates::default();
        let mut input = page(&state, None, &blank);
        input.locked = true;
        let mut fi = frame_input(input);
        fi.booting = true;
        let f = project(&fi);
        assert_eq!(f.title, "正在读取");
        assert_eq!(f.state, "— · 已锁定");
        assert_eq!((f.down_value.as_str(), f.down_unit.as_str()), ("—", ""));
        assert_eq!(f.wifi, "—");
        assert!(!f.wifi_ok);
        assert_eq!(f.proxy, "未知");
        assert_eq!(f.proxy_tone, card::Tone::Warn);
        assert_eq!(f.details[4].value, "未知");
        assert_eq!(f.details[4].tone, card::Tone::Warn);
        assert!(f.details[4].span2);
        assert!(f.hist.is_empty());
        assert_eq!(f.dot.rgb, (0x9A, 0xA1, 0xAA));
        assert_eq!(f.dot.glow, 0.0);
    }

    #[test]
    fn dot_uses_tint_snapshot_until_proxy_facts_are_known() {
        let state = view_with(
            view::AcceleratorState::Off,
            view::EgressState::Active,
            view::WifiState::Connected,
        );
        let blank = Rates::default();
        let unknown = SystemFacts::unknown(Instant::now());
        let grey = frame_of(&state, Some(&unknown), &blank);
        assert_eq!(grey.dot.rgb, (0x9A, 0xA1, 0xAA));
        assert_eq!(grey.dot.glow, 0.0);
        let known = frame_of(&state, Some(&known_proxy()), &blank);
        assert_eq!(known.dot.rgb, (0x34, 0xC7, 0x59));
        assert_eq!(known.dot.glow, 0.4);
        assert_eq!(known.dot.alpha, 1.0);
        assert_eq!(known.dot.scale, 1.0);
        assert_eq!(known.dot.phase, 3);
    }

    #[test]
    fn frame_carries_the_animation_snapshot_verbatim() {
        let state = view_with(
            view::AcceleratorState::Off,
            view::EgressState::Active,
            view::WifiState::Connected,
        );
        let blank = Rates::default();
        let known = known_proxy();
        let mut input = page(&state, Some(&known), &blank);
        input.hover = true;
        let mut fi = frame_input(input);
        fi.hover_fx = fx::HoverFx::HOVER;
        fi.active = true;
        fi.content_alpha = 0.25;
        let f = project(&fi);
        assert!(f.hover);
        assert!(f.active);
        assert_eq!(f.content_alpha, 0.25);
        assert_eq!(f.hover_fx.details_alpha, 1.0);
        assert_eq!(f.hover_fx.chart_alpha, 0.0);
    }

    #[test]
    fn content_key_is_stable_and_tracks_each_visible_input() {
        let state = view_with(
            view::AcceleratorState::ProxyOk(23),
            view::EgressState::Active,
            view::WifiState::Connected,
        );
        let known = known_proxy();
        let measured = rates(("2.9", "MB/s"), ("148", "KB/s"));
        let same = content_key(&page(&state, Some(&known), &measured), false);
        assert_eq!(
            same,
            content_key(&page(&state, Some(&known), &measured), false)
        );

        let other_rates = rates(("3.0", "MB/s"), ("148", "KB/s"));
        assert_ne!(
            same,
            content_key(&page(&state, Some(&known), &other_rates), false)
        );

        let mut hovered = page(&state, Some(&known), &measured);
        hovered.hover = true;
        assert_ne!(same, content_key(&hovered, false));

        let mut locked = page(&state, Some(&known), &measured);
        locked.locked = true;
        assert_ne!(same, content_key(&locked, false));

        let other_view = view_with(
            view::AcceleratorState::ProxyOk(23),
            view::EgressState::NoRoute,
            view::WifiState::Connected,
        );
        let mut moved = page(&state, Some(&known), &measured);
        moved.view = &other_view;
        assert_ne!(same, content_key(&moved, false));
    }

    #[test]
    fn island_key_ignores_expanded_only_content() {
        let state = view_with(
            view::AcceleratorState::ProxyOk(23),
            view::EgressState::Active,
            view::WifiState::Connected,
        );
        let known = known_proxy();
        let measured = rates(("2.9", "MB/s"), ("148", "KB/s"));
        let key = content_key(&page(&state, Some(&known), &measured), true);
        assert!(key.starts_with("i|"));

        let mut hovered = page(&state, Some(&known), &measured);
        hovered.hover = true;
        assert_eq!(key, content_key(&hovered, true));

        let mut locked = page(&state, Some(&known), &measured);
        locked.locked = true;
        assert_eq!(key, content_key(&locked, true));

        let other_rates = rates(("3.0", "MB/s"), ("148", "KB/s"));
        assert_ne!(
            key,
            content_key(&page(&state, Some(&known), &other_rates), true)
        );
    }

    #[test]
    fn history_series_is_zero_padded_and_frame_hides_it_when_empty() {
        let sampled = |at: Instant, in_octets: u64, out_octets: u64| {
            let mut facts = base_facts(RouteFacts::Present(EgressAdapter {
                luid: 9,
                alias: Some("WLAN".to_string()),
                kind: EgressKind::Wifi,
                link_up: Some(true),
                in_octets: Some(in_octets),
                out_octets: Some(out_octets),
                link_bps: Some(866_000_000),
            }));
            facts.now = at;
            facts
        };
        let t = Instant::now();
        let s0 = view::reduce(
            &view::ViewState::default(),
            &sampled(t, 10_000_000, 5_000_000),
            t,
        );
        let s1 = view::reduce(
            &s0,
            &sampled(t + Duration::from_secs(1), 12_000_000, 5_500_000),
            t + Duration::from_secs(1),
        );
        assert_eq!(s1.history.down(), &[2_000_000.0]);

        let blank = Rates::default();
        let f = frame_of(&s1, None, &blank);
        assert_eq!(f.hist.len(), view::HISTORY_LEN);
        assert_eq!(f.hist[view::HISTORY_LEN - 1], 2_000_000.0);
        assert!(f.hist[..view::HISTORY_LEN - 1].iter().all(|v| *v == 0.0));

        let (down, up) = history_series(&s1);
        assert_eq!(down[view::HISTORY_LEN - 1], 2_000_000.0);
        assert_eq!(up[view::HISTORY_LEN - 1], 500_000.0);
        assert_eq!(down[0], 0.0);

        assert!(frame_of(&s0, None, &blank).hist.is_empty());
    }

    #[test]
    fn animated_rates_keep_units_until_hysteresis_flips() {
        let mut mb = true;
        assert_eq!(
            Rates::animated(1.5 * 1048576.0, 0.0, &mut mb).down,
            Some(("1.5".to_string(), "MB/s".to_string()))
        );
        assert!(mb);
        assert_eq!(
            Rates::animated(0.6 * 1048576.0, 0.0, &mut mb).down,
            Some(("614".to_string(), "KB/s".to_string()))
        );
        assert!(!mb);
        assert_eq!(
            Rates::animated(0.0, 0.0, &mut mb).down,
            Some(("0.0".to_string(), "MB/s".to_string()))
        );
    }
}
