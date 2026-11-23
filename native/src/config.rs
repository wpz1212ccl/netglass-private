use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Map, Value};

use crate::obs;

pub const VERSION: u32 = 2;
pub const DEFAULT_TARGET: &str = "github.com";
pub const DEFAULT_INTERVAL_SEC: u32 = 30;
pub const DEFAULT_START_DELAY_SEC: u32 = 10;

const DELAY_RANGE: std::ops::RangeInclusive<u32> = 0..=60;
const INTERVAL_RANGE: std::ops::RangeInclusive<u32> = 5..=3600;
const V2_MARKERS: [&str; 10] = [
    "version",
    "position",
    "anchor",
    "theme",
    "probe",
    "hideOnFullscreen",
    "pinExpanded",
    "startDelaySec",
    "island",
    "seenGestureHint",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Anchor {
    TopCenter,
    TopRight,
    #[default]
    BottomRight,
    Left,
    Right,
    Custom,
}

impl Anchor {
    pub fn as_str(self) -> &'static str {
        match self {
            Anchor::TopCenter => "top-center",
            Anchor::TopRight => "top-right",
            Anchor::BottomRight => "bottom-right",
            Anchor::Left => "left",
            Anchor::Right => "right",
            Anchor::Custom => "custom",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "top-center" => Anchor::TopCenter,
            "top-right" => Anchor::TopRight,
            "bottom-right" => Anchor::BottomRight,
            "left" => Anchor::Left,
            "right" => Anchor::Right,
            "custom" => Anchor::Custom,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Theme {
    #[default]
    Auto,
    Light,
    Dark,
}

impl Theme {
    pub fn as_str(self) -> &'static str {
        match self {
            Theme::Auto => "auto",
            Theme::Light => "light",
            Theme::Dark => "dark",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "auto" => Theme::Auto,
            "light" => Theme::Light,
            "dark" => Theme::Dark,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Unit {
    #[default]
    Dip,
    Physical,
}

impl Unit {
    pub fn as_str(self) -> &'static str {
        match self {
            Unit::Dip => "dip",
            Unit::Physical => "physical",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "dip" => Unit::Dip,
            "physical" => Unit::Physical,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Position {
    pub monitor: Option<String>,
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub unit: Unit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeConfig {
    pub enabled: bool,
    pub target: String,
    pub interval_sec: u32,
    pub allow_on_battery: bool,
    pub allow_metered: bool,
    pub direct: bool,
}

impl Default for ProbeConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            target: DEFAULT_TARGET.to_string(),
            interval_sec: DEFAULT_INTERVAL_SEC,
            allow_on_battery: false,
            allow_metered: false,
            direct: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct IslandConfig {
    pub anchor: Anchor,
    pub monitor: Option<String>,
    pub x: Option<i32>,
    pub y: Option<i32>,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub position: Position,
    pub anchor: Anchor,
    pub theme: Theme,
    pub probe: ProbeConfig,
    pub hide_on_fullscreen: bool,
    pub pin_expanded: bool,
    pub snap: bool,
    pub start_delay_sec: u32,
    pub locked: Option<bool>,
    pub autostart: Option<bool>,
    pub island: IslandConfig,
    pub seen_gesture_hint: bool,
    raw: Value,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            position: Position::default(),
            anchor: Anchor::BottomRight,
            theme: Theme::Auto,
            probe: ProbeConfig::default(),
            hide_on_fullscreen: true,
            pin_expanded: false,
            snap: true,
            start_delay_sec: DEFAULT_START_DELAY_SEC,
            locked: None,
            autostart: None,
            island: IslandConfig::default(),
            seen_gesture_hint: false,
            raw: Value::Null,
        }
    }
}

impl PartialEq for Config {
    fn eq(&self, other: &Self) -> bool {
        self.position == other.position
            && self.anchor == other.anchor
            && self.theme == other.theme
            && self.probe == other.probe
            && self.hide_on_fullscreen == other.hide_on_fullscreen
            && self.pin_expanded == other.pin_expanded
            && self.snap == other.snap
            && self.start_delay_sec == other.start_delay_sec
            && self.locked == other.locked
            && self.autostart == other.autostart
            && self.island == other.island
            && self.seen_gesture_hint == other.seen_gesture_hint
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayInfo {
    pub device: String,
    pub bounds: (i32, i32, i32, i32),
    pub work: (i32, i32, i32, i32),
    pub dpi: u32,
    pub primary: bool,
}

pub fn dir() -> PathBuf {
    let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    PathBuf::from(base).join("com.netglass.app")
}

pub fn path() -> PathBuf {
    dir().join("config.json")
}

fn read_config_text(file: &Path) -> Result<Option<String>, String> {
    let bytes = match std::fs::read(file) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("read failed: {e}")),
    };
    decode_config_bytes(&bytes).map(Some)
}

fn decode_config_bytes(bytes: &[u8]) -> Result<String, String> {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8(rest.to_vec())
            .map_err(|e| format!("invalid utf-8 after BOM: {e}"));
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return utf16_text(rest, true);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return utf16_text(rest, false);
    }
    String::from_utf8(bytes.to_vec()).map_err(|e| format!("invalid utf-8: {e}"))
}

fn utf16_text(bytes: &[u8], little_endian: bool) -> Result<String, String> {
    if !bytes.len().is_multiple_of(2) {
        return Err("odd utf-16 byte count".to_string());
    }
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            if little_endian {
                u16::from_le_bytes(*pair)
            } else {
                u16::from_be_bytes(*pair)
            }
        })
        .collect();
    String::from_utf16(&units).map_err(|e| format!("invalid utf-16: {e}"))
}

fn backup_broken_config(file: &Path) {
    if !file.is_file() {
        return;
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0);
    let mut target = PathBuf::from(format!("{}.bad-{stamp}", file.display()));
    let mut attempt = 1u32;
    while target.exists() {
        target = PathBuf::from(format!("{}.bad-{stamp}-{attempt}", file.display()));
        attempt += 1;
    }
    match std::fs::copy(file, &target) {
        Ok(bytes) => obs::warn(&format!(
            "config backup path={} bytes={bytes}",
            target.display()
        )),
        Err(e) => obs::error(&format!(
            "config backup path={} failed: {e}",
            target.display()
        )),
    }
}

pub fn load() -> Config {
    load_at(&path())
}

pub fn load_at(path: &Path) -> Config {
    let text = match read_config_text(path) {
        Ok(Some(text)) => text,
        Ok(None) => return Config::default(),
        Err(e) => {
            obs::warn(&format!(
                "config read failed path={} error={e}",
                path.display()
            ));
            return Config::default();
        }
    };
    match parse_noted(&text) {
        Ok((cfg, notes)) => {
            for note in notes {
                obs::warn(&format!("config repair {note}"));
            }
            cfg
        }
        Err(e) => {
            obs::error(&format!(
                "config parse failed path={} error={e} keeping defaults",
                path.display()
            ));
            Config::default()
        }
    }
}

pub fn save(cfg: &Config) {
    let _ = save_at(&path(), cfg);
}

pub fn save_at(path: &Path, cfg: &Config) -> Result<(), String> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    if let Err(e) = std::fs::create_dir_all(parent) {
        let msg = format!(
            "config save create_dir {} failed: {e}; keeping previous file",
            parent.display()
        );
        obs::error(&msg);
        return Err(msg);
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let text = cfg.to_pretty();
    let write = || -> std::io::Result<()> {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()
    };
    if let Err(e) = write() {
        let msg = format!(
            "config save write {} failed: {e}; keeping previous file",
            tmp.display()
        );
        let _ = std::fs::remove_file(&tmp);
        obs::error(&msg);
        return Err(msg);
    }
    match replace(&tmp, path) {
        Ok(()) => {
            obs::info(&format!(
                "config saved path={} bytes={}",
                path.display(),
                text.len()
            ));
            Ok(())
        }
        Err(e) => {
            let msg = format!(
                "config save replace {} failed: {e}; keeping previous file",
                path.display()
            );
            let _ = std::fs::remove_file(&tmp);
            obs::error(&msg);
            Err(msg)
        }
    }
}

fn replace(tmp: &Path, target: &Path) -> std::io::Result<()> {
    let mut last = None;
    for attempt in 0..5 {
        match std::fs::rename(tmp, target) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last = Some(e);
                if attempt < 4 {
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("replace failed")))
}

fn parse_noted(text: &str) -> Result<(Config, Vec<String>), String> {
    let value: Value = serde_json::from_str(text).map_err(|e| format!("invalid json: {e}"))?;
    if !value.is_object() {
        return Err("root is not an object".to_string());
    }
    Ok(decode(value))
}

pub fn load_or_migrate(displays: &[DisplayInfo]) -> (Config, bool, bool) {
    load_or_migrate_at(&path(), displays)
}

pub fn load_or_migrate_at(file: &Path, displays: &[DisplayInfo]) -> (Config, bool, bool) {
    let text = match read_config_text(file) {
        Ok(Some(text)) => text,
        Ok(None) => return (Config::default(), false, false),
        Err(e) => {
            obs::error(&format!(
                "config read failed path={} error={e}",
                file.display()
            ));
            backup_broken_config(file);
            return (Config::default(), false, true);
        }
    };
    let value: Value = match serde_json::from_str(&text) {
        Ok(value) => value,
        Err(e) => {
            obs::error(&format!(
                "config parse failed path={} error={e} keeping defaults",
                file.display()
            ));
            backup_broken_config(file);
            return (Config::default(), false, true);
        }
    };
    if !value.is_object() {
        obs::error(&format!(
            "config parse failed path={} error=root is not an object keeping defaults",
            file.display()
        ));
        backup_broken_config(file);
        return (Config::default(), false, true);
    }
    if let Some(cfg) = migrate(&value, displays) {
        if displays.is_empty() {
            obs::warn("config migration found no display info; assumed 96 dpi");
        }
        obs::info(&format!(
            "config migrated v1->v2 monitor={:?} dip=({:?},{:?})",
            cfg.position.monitor, cfg.position.x, cfg.position.y
        ));
        match save_at(file, &cfg) {
            Ok(()) => obs::info("config migration written back"),
            Err(e) => obs::error(&format!("config migration write-back failed: {e}")),
        }
        return (cfg, true, false);
    }
    let (cfg, notes) = decode(value);
    for note in notes {
        obs::warn(&format!("config repair {note}"));
    }
    (cfg, false, false)
}

fn is_legacy(value: &Value) -> bool {
    let Some(obj) = value.as_object() else {
        return false;
    };
    if obj.keys().any(|key| V2_MARKERS.contains(&key.as_str())) {
        return false;
    }
    ["x", "y", "locked", "autostart"]
        .iter()
        .any(|key| obj.contains_key(*key))
}

fn migrate(value: &Value, displays: &[DisplayInfo]) -> Option<Config> {
    if !is_legacy(value) {
        return None;
    }
    let obj = value.as_object()?;
    let mut cfg = Config::from_value(value.clone());
    if let (Some(x), Some(y)) = (
        obj.get("x").and_then(Value::as_i64),
        obj.get("y").and_then(Value::as_i64),
    ) {
        if let (Ok(x), Ok(y)) = (i32::try_from(x), i32::try_from(y)) {
            cfg.position = position_from_physical(x, y, displays);
        }
    }
    Some(cfg)
}

fn position_from_physical(x: i32, y: i32, displays: &[DisplayInfo]) -> Position {
    let chosen = displays
        .iter()
        .find(|d| contains(d.bounds, x, y))
        .or_else(|| displays.iter().find(|d| d.primary))
        .or_else(|| displays.first());
    match chosen {
        Some(display) => {
            let dpi = if display.dpi == 0 { 96 } else { display.dpi };
            Position {
                monitor: Some(display.device.clone()),
                x: Some(dip(x, display.work.0, dpi)),
                y: Some(dip(y, display.work.1, dpi)),
                unit: Unit::Dip,
            }
        }
        None => Position {
            monitor: None,
            x: Some(x),
            y: Some(y),
            unit: Unit::Dip,
        },
    }
}

fn contains(rect: (i32, i32, i32, i32), x: i32, y: i32) -> bool {
    let (rx, ry, w, h) = rect;
    w > 0 && h > 0 && x >= rx && x < rx + w && y >= ry && y < ry + h
}

fn dip(value: i32, origin: i32, dpi: u32) -> i32 {
    (((value - origin) as f64) * 96.0 / f64::from(dpi)).round() as i32
}

fn decode(value: Value) -> (Config, Vec<String>) {
    let mut notes = Vec::new();
    let raw = if value.is_object() {
        value.clone()
    } else {
        Value::Null
    };
    let empty = Map::new();
    let obj = value.as_object().unwrap_or(&empty);
    if !value.is_object() {
        notes.push(format!("root: expected object, got {}", kind(&value)));
    }
    let mut cfg = Config::default();

    match obj.get("position") {
        Some(Value::Object(pos)) => {
            cfg.position = Position {
                monitor: opt_string(pos, "monitor", &mut notes),
                x: opt_i32(pos, "x", &mut notes),
                y: opt_i32(pos, "y", &mut notes),
                unit: coded(pos, "unit", Unit::Dip, &mut notes, Unit::parse),
            };
        }
        None | Some(Value::Null) => {}
        Some(other) => notes.push(format!("position: expected object, got {}", kind(other))),
    }
    cfg.anchor = coded(
        obj,
        "anchor",
        Anchor::BottomRight,
        &mut notes,
        Anchor::parse,
    );
    cfg.theme = coded(obj, "theme", Theme::Auto, &mut notes, Theme::parse);
    if let Some(Value::Object(probe)) = obj.get("probe") {
        let defaults = ProbeConfig::default();
        cfg.probe = ProbeConfig {
            enabled: bool_or(probe, "enabled", defaults.enabled, &mut notes),
            target: string_or(probe, "target", &defaults.target, &mut notes),
            interval_sec: opt_i32(probe, "intervalSec", &mut notes)
                .map(clamp_interval)
                .unwrap_or(defaults.interval_sec),
            allow_on_battery: bool_or(
                probe,
                "allowOnBattery",
                defaults.allow_on_battery,
                &mut notes,
            ),
            allow_metered: bool_or(probe, "allowMetered", defaults.allow_metered, &mut notes),
            direct: bool_or(probe, "direct", defaults.direct, &mut notes),
        };
    } else if let Some(other) = obj.get("probe") {
        if !other.is_null() {
            notes.push(format!("probe: expected object, got {}", kind(other)));
        }
    }
    cfg.hide_on_fullscreen = bool_or(obj, "hideOnFullscreen", true, &mut notes);
    cfg.pin_expanded = bool_or(obj, "pinExpanded", false, &mut notes);
    cfg.snap = bool_or(obj, "snap", true, &mut notes);
    cfg.start_delay_sec = opt_i32(obj, "startDelaySec", &mut notes)
        .map(clamp_delay)
        .unwrap_or(DEFAULT_START_DELAY_SEC);
    cfg.locked = opt_bool(obj, "locked", &mut notes);
    cfg.autostart = opt_bool(obj, "autostart", &mut notes);
    if let Some(Value::Object(island)) = obj.get("island") {
        cfg.island = IslandConfig {
            anchor: coded(
                island,
                "anchor",
                Anchor::BottomRight,
                &mut notes,
                Anchor::parse,
            ),
            monitor: opt_string(island, "monitor", &mut notes),
            x: opt_i32(island, "x", &mut notes),
            y: opt_i32(island, "y", &mut notes),
        };
    } else if let Some(other) = obj.get("island") {
        if !other.is_null() {
            notes.push(format!("island: expected object, got {}", kind(other)));
        }
    }
    cfg.seen_gesture_hint = bool_or(obj, "seenGestureHint", false, &mut notes);
    cfg.raw = raw;
    (cfg, notes)
}

pub fn to_pretty(cfg: &Config) -> String {
    cfg.to_pretty()
}

impl Config {
    pub fn from_value(value: Value) -> Config {
        decode(value).0
    }

    pub fn to_json(&self) -> Value {
        let mut root = match &self.raw {
            Value::Object(map) => map.clone(),
            _ => Map::new(),
        };
        root.remove("x");
        root.remove("y");
        let mut position = take_object(&mut root, "position");
        position.insert("monitor".into(), opt_value(self.position.monitor.clone()));
        position.insert("x".into(), opt_value(self.position.x));
        position.insert("y".into(), opt_value(self.position.y));
        position.insert("unit".into(), Value::from(self.position.unit.as_str()));
        root.insert("position".into(), Value::Object(position));
        root.insert("anchor".into(), Value::from(self.anchor.as_str()));
        root.insert("theme".into(), Value::from(self.theme.as_str()));
        let mut probe = take_object(&mut root, "probe");
        probe.insert("enabled".into(), Value::from(self.probe.enabled));
        probe.insert("target".into(), Value::from(self.probe.target.clone()));
        probe.insert("intervalSec".into(), Value::from(self.probe.interval_sec));
        probe.insert(
            "allowOnBattery".into(),
            Value::from(self.probe.allow_on_battery),
        );
        probe.insert("allowMetered".into(), Value::from(self.probe.allow_metered));
        probe.insert("direct".into(), Value::from(self.probe.direct));
        root.insert("probe".into(), Value::Object(probe));
        root.insert(
            "hideOnFullscreen".into(),
            Value::from(self.hide_on_fullscreen),
        );
        root.insert("pinExpanded".into(), Value::from(self.pin_expanded));
        root.insert("snap".into(), Value::from(self.snap));
        root.insert("startDelaySec".into(), Value::from(self.start_delay_sec));
        root.insert("locked".into(), opt_value(self.locked));
        root.insert("autostart".into(), opt_value(self.autostart));
        let mut island = take_object(&mut root, "island");
        island.insert("anchor".into(), Value::from(self.island.anchor.as_str()));
        island.insert("monitor".into(), opt_value(self.island.monitor.clone()));
        island.insert("x".into(), opt_value(self.island.x));
        island.insert("y".into(), opt_value(self.island.y));
        root.insert("island".into(), Value::Object(island));
        root.insert(
            "seenGestureHint".into(),
            Value::from(self.seen_gesture_hint),
        );
        root.insert("version".into(), Value::from(VERSION));
        Value::Object(root)
    }

    pub fn to_pretty(&self) -> String {
        serde_json::to_string_pretty(&self.to_json()).unwrap_or_else(|_| "{}".to_string())
    }
}

fn take_object(root: &mut Map<String, Value>, key: &str) -> Map<String, Value> {
    match root.remove(key) {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

fn opt_value<T: Into<Value>>(value: Option<T>) -> Value {
    value.map_or(Value::Null, Into::into)
}

fn kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn opt_i32(obj: &Map<String, Value>, key: &str, notes: &mut Vec<String>) -> Option<i32> {
    match obj.get(key) {
        None | Some(Value::Null) => None,
        Some(value) => match value.as_i64().and_then(|n| i32::try_from(n).ok()) {
            Some(n) => Some(n),
            None => {
                notes.push(format!("{key}: expected a 32-bit integer, got {value}"));
                None
            }
        },
    }
}

fn opt_bool(obj: &Map<String, Value>, key: &str, notes: &mut Vec<String>) -> Option<bool> {
    match obj.get(key) {
        None | Some(Value::Null) => None,
        Some(value) => match value.as_bool() {
            Some(b) => Some(b),
            None => {
                notes.push(format!("{key}: expected a boolean, got {value}"));
                None
            }
        },
    }
}

fn opt_string(obj: &Map<String, Value>, key: &str, notes: &mut Vec<String>) -> Option<String> {
    match obj.get(key) {
        None | Some(Value::Null) => None,
        Some(value) => match value.as_str() {
            Some(s) => Some(s.to_string()),
            None => {
                notes.push(format!("{key}: expected a string, got {value}"));
                None
            }
        },
    }
}

fn bool_or(obj: &Map<String, Value>, key: &str, default: bool, notes: &mut Vec<String>) -> bool {
    opt_bool(obj, key, notes).unwrap_or(default)
}

fn string_or(
    obj: &Map<String, Value>,
    key: &str,
    default: &str,
    notes: &mut Vec<String>,
) -> String {
    opt_string(obj, key, notes).unwrap_or_else(|| default.to_string())
}

fn coded<T: Copy>(
    obj: &Map<String, Value>,
    key: &str,
    default: T,
    notes: &mut Vec<String>,
    parse: fn(&str) -> Option<T>,
) -> T {
    match obj.get(key) {
        None | Some(Value::Null) => default,
        Some(Value::String(s)) => parse(s).unwrap_or_else(|| {
            notes.push(format!("{key}: unknown value {s:?}, using default"));
            default
        }),
        Some(other) => {
            notes.push(format!("{key}: expected a string, got {}", kind(other)));
            default
        }
    }
}

fn clamp_delay(value: i32) -> u32 {
    value.clamp(*DELAY_RANGE.start() as i32, *DELAY_RANGE.end() as i32) as u32
}

fn clamp_interval(value: i32) -> u32 {
    value.clamp(*INTERVAL_RANGE.start() as i32, *INTERVAL_RANGE.end() as i32) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Result<Config, String> {
        parse_noted(text).map(|(cfg, _)| cfg)
    }

    fn temp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("netglass-config-{name}-{}", std::process::id()))
    }

    fn backups_of(dir: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("config.json.bad-"))
            })
            .collect()
    }

    fn fixture_displays() -> Vec<DisplayInfo> {
        vec![
            DisplayInfo {
                device: "\\\\.\\DISPLAY1".to_string(),
                bounds: (0, 0, 1920, 1080),
                work: (0, 0, 1920, 1040),
                dpi: 96,
                primary: true,
            },
            DisplayInfo {
                device: "\\\\.\\DISPLAY2".to_string(),
                bounds: (1920, 0, 2560, 1440),
                work: (2040, 0, 2440, 1400),
                dpi: 144,
                primary: false,
            },
        ]
    }

    #[test]
    fn v2_roundtrip_keeps_every_field() {
        let cfg = Config {
            position: Position {
                monitor: Some("\\\\.\\DISPLAY2".to_string()),
                x: Some(-120),
                y: Some(340),
                unit: Unit::Dip,
            },
            anchor: Anchor::Left,
            theme: Theme::Dark,
            probe: ProbeConfig {
                enabled: false,
                target: "example.com".to_string(),
                interval_sec: 45,
                allow_on_battery: true,
                allow_metered: true,
                direct: true,
            },
            hide_on_fullscreen: false,
            pin_expanded: true,
            start_delay_sec: 0,
            locked: Some(true),
            autostart: Some(false),
            island: IslandConfig {
                anchor: Anchor::Custom,
                monitor: Some("\\\\.\\DISPLAY2".to_string()),
                x: Some(10),
                y: Some(20),
            },
            seen_gesture_hint: true,
            ..Config::default()
        };

        let text = cfg.to_pretty();
        let back = parse(&text).expect("v2 document must roundtrip");
        assert_eq!(back, cfg);

        let json: Value = serde_json::from_str(&text).expect("pretty output must be json");
        assert_eq!(json["version"], 2);
        assert_eq!(json["position"]["unit"], "dip");
        assert_eq!(json["probe"]["intervalSec"], 45);
        assert_eq!(json["island"]["anchor"], "custom");
        assert_eq!(json["seenGestureHint"], true);
    }

    #[test]
    fn snap_defaults_on_and_can_be_turned_off() {
        assert!(Config::default().snap);
        let cfg = parse(r#"{"version": 2, "snap": false}"#).expect("snap only");
        assert!(!cfg.snap);
        let json: Value = serde_json::from_str(&cfg.to_pretty()).expect("json");
        assert_eq!(json["snap"], false);
    }

    #[test]
    fn default_config_serializes_as_version_two() {
        let json: Value =
            serde_json::from_str(&Config::default().to_pretty()).expect("defaults must be json");
        assert_eq!(json["version"], 2);
        assert_eq!(json["anchor"], "bottom-right");
        assert_eq!(json["theme"], "auto");
        assert_eq!(json["probe"]["enabled"], true);
        assert_eq!(json["probe"]["target"], DEFAULT_TARGET);
        assert_eq!(json["probe"]["allowMetered"], false);
        assert_eq!(json["probe"]["direct"], false);
        assert_eq!(json["startDelaySec"], DEFAULT_START_DELAY_SEC);
        assert_eq!(json["hideOnFullscreen"], true);
        assert_eq!(json["pinExpanded"], false);
        assert!(json.get("x").is_none());
        assert!(json["locked"].is_null());
        assert!(json["autostart"].is_null());
    }

    #[test]
    fn v1_migrates_to_dip_on_owning_monitor() {
        let v1: Value = serde_json::from_str(
            r#"{"x": 2100, "y": 300, "locked": false, "autostart": null, "future": {"a": [1, 2]}}"#,
        )
        .unwrap();
        let cfg = migrate(&v1, &fixture_displays()).expect("v1 must migrate");
        assert_eq!(cfg.position.monitor.as_deref(), Some("\\\\.\\DISPLAY2"));
        assert_eq!(cfg.position.x, Some(40));
        assert_eq!(cfg.position.y, Some(200));
        assert_eq!(cfg.position.unit, Unit::Dip);
        assert_eq!(cfg.locked, Some(false));
        assert_eq!(cfg.autostart, None);

        let json: Value = serde_json::from_str(&cfg.to_pretty()).unwrap();
        assert_eq!(json["version"], 2);
        assert!(json.get("x").is_none());
        assert!(json.get("y").is_none());
        assert_eq!(json["position"]["monitor"], "\\\\.\\DISPLAY2");
        assert_eq!(json["future"]["a"][1], 2);
    }

    #[test]
    fn migration_is_written_back_exactly_once() {
        let dir = temp("migrate-once");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config.json");
        std::fs::write(
            &file,
            r#"{"x": 100, "y": 100, "locked": false, "keepMe": 42}"#,
        )
        .unwrap();

        let (cfg, migrated, failed) = load_or_migrate_at(&file, &fixture_displays());
        assert!(migrated);
        assert!(!failed);
        assert_eq!(cfg.position.monitor.as_deref(), Some("\\\\.\\DISPLAY1"));
        assert_eq!((cfg.position.x, cfg.position.y), (Some(100), Some(100)));

        let json: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(json["version"], 2);
        assert_eq!(json["keepMe"], 42);
        assert!(json.get("x").is_none());

        let (_, again, failed) = load_or_migrate_at(&file, &fixture_displays());
        assert!(!again, "v2 file must not migrate a second time");
        assert!(!failed);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn broken_config_is_backed_up_and_flagged() {
        let dir = temp("broken-backup");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config.json");
        let broken = "{\"version\": 2, \"anchor\":";
        std::fs::write(&file, broken).unwrap();

        let (cfg, migrated, failed) = load_or_migrate_at(&file, &fixture_displays());
        assert!(failed, "解析失败必须让启动流程知道");
        assert!(!migrated);
        assert_eq!(cfg, Config::default());
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            broken,
            "坏文件必须原样保留"
        );

        let backups = backups_of(&dir);
        assert_eq!(backups.len(), 1);
        assert_eq!(std::fs::read_to_string(&backups[0]).unwrap(), broken);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn non_object_config_is_backed_up_and_flagged() {
        let dir = temp("non-object");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config.json");
        std::fs::write(&file, "[1, 2, 3]").unwrap();

        let (_, _, failed) = load_or_migrate_at(&file, &fixture_displays());
        assert!(failed);
        assert_eq!(backups_of(&dir).len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bom_and_utf16_configs_load_without_defaults() {
        let dir = temp("bom");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config.json");
        let json = r#"{"version": 2, "anchor": "top-right"}"#;

        let mut utf8 = vec![0xEF, 0xBB, 0xBF];
        utf8.extend_from_slice(json.as_bytes());
        std::fs::write(&file, utf8).unwrap();
        let (cfg, migrated, failed) = load_or_migrate_at(&file, &[]);
        assert!(!failed && !migrated);
        assert_eq!(cfg.anchor, Anchor::TopRight);
        assert_eq!(load_at(&file).anchor, Anchor::TopRight);

        let mut utf16 = vec![0xFF, 0xFE];
        for unit in json.encode_utf16() {
            utf16.extend_from_slice(&unit.to_le_bytes());
        }
        std::fs::write(&file, utf16).unwrap();
        let (cfg, migrated, failed) = load_or_migrate_at(&file, &[]);
        assert!(!failed && !migrated);
        assert_eq!(cfg.anchor, Anchor::TopRight);
        assert_eq!(load_at(&file).anchor, Anchor::TopRight);
        assert!(backups_of(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unknown_fields_survive_load_and_save() {
        let dir = temp("unknown");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config.json");
        let original = r#"{
  "version": 2,
  "position": { "monitor": "\\\\.\\DISPLAY1", "x": 10, "y": 20, "unit": "dip", "futureMode": "keep-me" },
  "anchor": "top-right",
  "probe": { "enabled": true, "target": "github.com", "intervalSec": 30, "allowMetered": false, "direct": false, "jitterSec": 5 },
  "futureTop": { "nested": [1, 2, 3] }
}"#;
        std::fs::write(&file, original).unwrap();

        let cfg = load_at(&file);
        assert_eq!(cfg.anchor, Anchor::TopRight);
        save_at(&file, &cfg).unwrap();

        let json: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(json["position"]["futureMode"], "keep-me");
        assert_eq!(json["probe"]["jitterSec"], 5);
        assert_eq!(json["futureTop"]["nested"][2], 3);
        assert_eq!(json["position"]["x"], 10);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_atomic_write_keeps_previous_file() {
        let dir = temp("atomic");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config.json");
        let first = Config {
            locked: Some(true),
            ..Config::default()
        };
        save_at(&file, &first).unwrap();
        let before = std::fs::read_to_string(&file).unwrap();

        let mut tmp_name = file.as_os_str().to_owned();
        tmp_name.push(".tmp");
        let tmp = PathBuf::from(tmp_name);
        std::fs::create_dir_all(&tmp).unwrap();

        let second = Config {
            locked: Some(false),
            anchor: Anchor::Left,
            ..Config::default()
        };
        let err = save_at(&file, &second).expect_err("blocked temp path must fail the save");
        assert!(err.contains("keeping previous file"), "{err}");

        let after = std::fs::read_to_string(&file).unwrap();
        assert_eq!(after, before);
        assert_eq!(parse(&after).unwrap().locked, Some(true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn malformed_json_falls_back_to_defaults() {
        let dir = temp("malformed");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config.json");
        std::fs::write(&file, "{ not json").unwrap();
        assert_eq!(load_at(&file), Config::default());
        assert!(parse("{").is_err());
        assert!(parse("[]").is_err());
        assert!(parse("").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wrong_types_do_not_discard_other_fields() {
        let cfg = parse(
            r#"{"version": 2, "anchor": 3, "locked": true, "startDelaySec": "soon", "probe": {"enabled": false, "target": 7}}"#,
        )
        .expect("type repairs must not reject the document");
        assert_eq!(cfg.anchor, Anchor::BottomRight);
        assert_eq!(cfg.locked, Some(true));
        assert_eq!(cfg.start_delay_sec, DEFAULT_START_DELAY_SEC);
        assert!(!cfg.probe.enabled);
        assert_eq!(cfg.probe.target, DEFAULT_TARGET);
    }

    #[test]
    fn delay_and_interval_are_clamped() {
        assert_eq!(
            parse(r#"{"startDelaySec": 300}"#).unwrap().start_delay_sec,
            60
        );
        assert_eq!(
            parse(r#"{"startDelaySec": -4}"#).unwrap().start_delay_sec,
            0
        );
        assert_eq!(parse(r#"{"startDelaySec": 7}"#).unwrap().start_delay_sec, 7);
        assert_eq!(
            parse(r#"{"probe": {"intervalSec": 1}}"#)
                .unwrap()
                .probe
                .interval_sec,
            5
        );
        assert_eq!(
            parse(r#"{"probe": {"intervalSec": 99999}}"#)
                .unwrap()
                .probe
                .interval_sec,
            3600
        );
    }

    #[test]
    fn v2_document_is_not_treated_as_legacy() {
        let v2: Value = serde_json::from_str(
            r#"{"version": 2, "position": {"monitor": "M", "x": 1, "y": 2, "unit": "dip"}}"#,
        )
        .unwrap();
        assert!(!is_legacy(&v2));
        assert!(migrate(&v2, &fixture_displays()).is_none());

        let legacy: Value = serde_json::from_str(r#"{"locked": true}"#).unwrap();
        assert!(is_legacy(&legacy));
        let cfg = migrate(&legacy, &[]).expect("legacy flags still migrate");
        assert_eq!(cfg.position, Position::default());
        assert_eq!(cfg.locked, Some(true));
    }

    #[test]
    fn legacy_position_outside_all_monitors_uses_primary() {
        let legacy: Value = serde_json::from_str(r#"{"x": 9000, "y": 9000}"#).unwrap();
        let cfg = migrate(&legacy, &fixture_displays()).unwrap();
        assert_eq!(cfg.position.monitor.as_deref(), Some("\\\\.\\DISPLAY1"));
        assert_eq!((cfg.position.x, cfg.position.y), (Some(9000), Some(9000)));
    }

    #[test]
    fn save_then_load_roundtrips_through_disk() {
        let dir = temp("disk");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config.json");
        let cfg = Config {
            position: Position {
                monitor: Some("\\\\.\\DISPLAY1".to_string()),
                x: Some(64),
                y: Some(128),
                unit: Unit::Dip,
            },
            locked: Some(true),
            autostart: Some(false),
            ..Config::default()
        };
        save_at(&file, &cfg).unwrap();
        assert_eq!(load_at(&file), cfg);
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.ends_with('}'));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
