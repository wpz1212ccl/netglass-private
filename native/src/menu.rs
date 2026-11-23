//! 托盘菜单的**模型**（纯逻辑）：项 ID、文案、勾选态。
//!
//! 渲染成 `CreatePopupMenu` + `Shell_NotifyIconW` 在 `tray.rs`；这里只保证
//! 菜单结构与现版一致（显示/隐藏、锁定/解锁+快捷键名、开机自启√、分隔、退出），
//! 因此顺序/ID/文案都能单测。

use crate::hotkey::{lock_label, Hotkey};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Anchor {
    TopCenter,
    TopRight,
    BottomRight,
    Left,
    Right,
}

impl Anchor {
    pub const ALL: [Anchor; 5] = [
        Anchor::TopCenter,
        Anchor::TopRight,
        Anchor::BottomRight,
        Anchor::Left,
        Anchor::Right,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Anchor::TopCenter => "顶部居中",
            Anchor::TopRight => "右上",
            Anchor::BottomRight => "右下",
            Anchor::Left => "左",
            Anchor::Right => "右",
        }
    }

    pub fn from_index(index: usize) -> Option<Anchor> {
        Self::ALL.get(index).copied()
    }

    fn index(self) -> usize {
        Self::ALL.iter().position(|a| *a == self).unwrap_or(0)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Theme {
    Auto,
    Light,
    Dark,
}

impl Theme {
    pub const ALL: [Theme; 3] = [Theme::Auto, Theme::Light, Theme::Dark];

    pub fn label(self) -> &'static str {
        match self {
            Theme::Auto => "自动",
            Theme::Light => "浅色",
            Theme::Dark => "深色",
        }
    }

    pub fn from_index(index: usize) -> Option<Theme> {
        Self::ALL.get(index).copied()
    }

    fn index(self) -> usize {
        Self::ALL.iter().position(|t| *t == self).unwrap_or(0)
    }
}

/// 菜单项 ID（`TrackPopupMenu(TPM_RETURNCMD)` 的返回值）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MenuAction {
    ToggleVisible,
    ToggleLock,
    TogglePinExpanded,
    ToggleAutostart,
    ResetPosition,
    SetAnchor(Anchor),
    SetTheme(Theme),
    ToggleProbe,
    ToggleProbeOnBattery,
    ToggleProbeOnMetered,
    About,
    OpenLogs,
    Quit,
}

/// ID 编码：100 起，与 Win32 菜单的 `wID` 一一对应。
pub const ID_TOGGLE_VISIBLE: usize = 100;
pub const ID_TOGGLE_LOCK: usize = 101;
pub const ID_TOGGLE_PIN: usize = 102;
pub const ID_TOGGLE_AUTOSTART: usize = 103;
pub const ID_RESET_POSITION: usize = 104;
pub const ID_ANCHOR_BASE: usize = 110;
pub const ID_THEME_BASE: usize = 120;
pub const ID_TOGGLE_PROBE: usize = 130;
pub const ID_TOGGLE_PROBE_BATTERY: usize = 131;
pub const ID_TOGGLE_PROBE_METERED: usize = 132;
pub const ID_ABOUT: usize = 140;
pub const ID_OPEN_LOGS: usize = 141;
pub const ID_QUIT: usize = 199;

pub fn id_of(action: MenuAction) -> usize {
    match action {
        MenuAction::ToggleVisible => ID_TOGGLE_VISIBLE,
        MenuAction::ToggleLock => ID_TOGGLE_LOCK,
        MenuAction::TogglePinExpanded => ID_TOGGLE_PIN,
        MenuAction::ToggleAutostart => ID_TOGGLE_AUTOSTART,
        MenuAction::ResetPosition => ID_RESET_POSITION,
        MenuAction::SetAnchor(a) => ID_ANCHOR_BASE + a.index(),
        MenuAction::SetTheme(t) => ID_THEME_BASE + t.index(),
        MenuAction::ToggleProbe => ID_TOGGLE_PROBE,
        MenuAction::ToggleProbeOnBattery => ID_TOGGLE_PROBE_BATTERY,
        MenuAction::ToggleProbeOnMetered => ID_TOGGLE_PROBE_METERED,
        MenuAction::About => ID_ABOUT,
        MenuAction::OpenLogs => ID_OPEN_LOGS,
        MenuAction::Quit => ID_QUIT,
    }
}

/// `TrackPopupMenu` 返回 0（用户点空白处取消）时不要误判成某个动作。
pub fn action_of(id: usize) -> Option<MenuAction> {
    match id {
        ID_TOGGLE_VISIBLE => Some(MenuAction::ToggleVisible),
        ID_TOGGLE_LOCK => Some(MenuAction::ToggleLock),
        ID_TOGGLE_PIN => Some(MenuAction::TogglePinExpanded),
        ID_TOGGLE_AUTOSTART => Some(MenuAction::ToggleAutostart),
        ID_RESET_POSITION => Some(MenuAction::ResetPosition),
        ID_TOGGLE_PROBE => Some(MenuAction::ToggleProbe),
        ID_TOGGLE_PROBE_BATTERY => Some(MenuAction::ToggleProbeOnBattery),
        ID_TOGGLE_PROBE_METERED => Some(MenuAction::ToggleProbeOnMetered),
        ID_ABOUT => Some(MenuAction::About),
        ID_OPEN_LOGS => Some(MenuAction::OpenLogs),
        ID_QUIT => Some(MenuAction::Quit),
        _ => {
            if (ID_ANCHOR_BASE..ID_ANCHOR_BASE + Anchor::ALL.len()).contains(&id) {
                return Anchor::from_index(id - ID_ANCHOR_BASE).map(MenuAction::SetAnchor);
            }
            if (ID_THEME_BASE..ID_THEME_BASE + Theme::ALL.len()).contains(&id) {
                return Theme::from_index(id - ID_THEME_BASE).map(MenuAction::SetTheme);
            }
            None
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Item {
    pub action: Option<MenuAction>,
    pub label: String,
    pub checked: bool,
    pub disabled: bool,
    pub submenu: Option<Vec<Item>>,
}

impl Item {
    fn action(action: MenuAction, label: impl Into<String>) -> Self {
        Self {
            action: Some(action),
            label: label.into(),
            checked: false,
            disabled: false,
            submenu: None,
        }
    }

    fn checked(action: MenuAction, label: impl Into<String>, checked: bool) -> Self {
        Self {
            action: Some(action),
            label: label.into(),
            checked,
            disabled: false,
            submenu: None,
        }
    }

    fn submenu(label: impl Into<String>, items: Vec<Item>) -> Self {
        Self {
            action: None,
            label: label.into(),
            checked: false,
            disabled: false,
            submenu: Some(items),
        }
    }

    fn separator() -> Self {
        Self {
            action: None,
            label: String::new(),
            checked: false,
            disabled: false,
            submenu: None,
        }
    }

    fn disabled_when(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn is_separator(&self) -> bool {
        self.action.is_none() && self.submenu.is_none()
    }
}

#[derive(Clone, Copy)]
pub struct State<'a> {
    pub visible: bool,
    pub locked: bool,
    pub pin_expanded: bool,
    pub autostart: bool,
    pub probe_enabled: bool,
    pub probe_paused_on_battery: bool,
    pub probe_paused_on_metered: bool,
    pub anchor: Anchor,
    pub theme: Theme,
    pub hotkey: Option<&'a Hotkey>,
}

impl Default for State<'_> {
    fn default() -> Self {
        Self {
            visible: true,
            locked: false,
            pin_expanded: false,
            autostart: false,
            probe_enabled: true,
            probe_paused_on_battery: true,
            probe_paused_on_metered: true,
            anchor: Anchor::BottomRight,
            theme: Theme::Auto,
            hotkey: None,
        }
    }
}

pub fn items(state: &State) -> Vec<Item> {
    vec![
        Item::checked(MenuAction::ToggleVisible, "显示 / 隐藏", state.visible),
        Item::checked(
            MenuAction::ToggleLock,
            lock_label(state.hotkey),
            state.locked,
        ),
        Item::checked(
            MenuAction::TogglePinExpanded,
            "固定展开",
            state.pin_expanded,
        ),
        Item::checked(MenuAction::ToggleAutostart, "开机自启", state.autostart),
        Item::separator(),
        Item::action(MenuAction::ResetPosition, "重置位置"),
        Item::submenu(
            "设置",
            vec![
                Item::submenu("锚点", anchor_items(state.anchor)),
                Item::submenu("主题", theme_items(state.theme)),
                Item::separator(),
                Item::checked(MenuAction::ToggleProbe, "外网探测", state.probe_enabled),
                Item::checked(
                    MenuAction::ToggleProbeOnBattery,
                    "电池供电时暂停探测",
                    state.probe_paused_on_battery,
                )
                .disabled_when(!state.probe_enabled),
                Item::checked(
                    MenuAction::ToggleProbeOnMetered,
                    "计量网络时暂停探测",
                    state.probe_paused_on_metered,
                )
                .disabled_when(!state.probe_enabled),
            ],
        ),
        Item::separator(),
        Item::action(MenuAction::About, "关于 NetGlass"),
        Item::action(MenuAction::OpenLogs, "打开日志"),
        Item::separator(),
        Item::action(MenuAction::Quit, "退出"),
    ]
}

fn anchor_items(current: Anchor) -> Vec<Item> {
    Anchor::ALL
        .iter()
        .map(|a| Item::checked(MenuAction::SetAnchor(*a), a.label(), *a == current))
        .collect()
}

fn theme_items(current: Theme) -> Vec<Item> {
    Theme::ALL
        .iter()
        .map(|t| Item::checked(MenuAction::SetTheme(*t), t.label(), *t == current))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hotkey::pick;

    fn state<'a>(hotkey: Option<&'a Hotkey>) -> State<'a> {
        State {
            hotkey,
            ..Default::default()
        }
    }

    fn labels(items: &[Item]) -> Vec<&str> {
        items.iter().map(|i| i.label.as_str()).collect()
    }

    fn find<'a>(items: &'a [Item], label: &str) -> &'a Item {
        items
            .iter()
            .find(|i| i.label == label)
            .unwrap_or_else(|| panic!("missing item {label}"))
    }

    #[test]
    fn menu_lists_every_control_in_order() {
        let h = pick(|_| true).unwrap();
        let it = items(&state(Some(h)));
        assert_eq!(
            labels(&it),
            vec![
                "显示 / 隐藏",
                "锁定 / 解锁（Ctrl+Alt+L）",
                "固定展开",
                "开机自启",
                "",
                "重置位置",
                "设置",
                "",
                "关于 NetGlass",
                "打开日志",
                "",
                "退出"
            ]
        );
        assert!(it[4].is_separator());
        assert!(it[7].is_separator());
        assert!(it[10].is_separator());
        assert!(it[6].submenu.is_some());
        assert_eq!(it[6].action, None);
    }

    #[test]
    fn settings_submenu_holds_anchor_theme_and_probe_switches() {
        let it = items(&state(None));
        let settings = find(&it, "设置").submenu.as_ref().expect("设置 submenu");
        assert_eq!(
            labels(settings),
            vec![
                "锚点",
                "主题",
                "",
                "外网探测",
                "电池供电时暂停探测",
                "计量网络时暂停探测"
            ]
        );
        let anchors = find(settings, "锚点")
            .submenu
            .as_ref()
            .expect("锚点 submenu");
        assert_eq!(
            labels(anchors),
            vec!["顶部居中", "右上", "右下", "左", "右"]
        );
        let themes = find(settings, "主题")
            .submenu
            .as_ref()
            .expect("主题 submenu");
        assert_eq!(labels(themes), vec!["自动", "浅色", "深色"]);
    }

    #[test]
    fn check_marks_follow_the_current_state() {
        let h = pick(|_| true).unwrap();
        let s = State {
            visible: false,
            locked: true,
            pin_expanded: true,
            autostart: true,
            probe_enabled: false,
            probe_paused_on_battery: true,
            probe_paused_on_metered: false,
            anchor: Anchor::TopRight,
            theme: Theme::Dark,
            hotkey: Some(h),
        };
        let it = items(&s);
        assert!(!find(&it, "显示 / 隐藏").checked);
        assert!(find(&it, "锁定 / 解锁（Ctrl+Alt+L）").checked);
        assert!(find(&it, "固定展开").checked);
        assert!(find(&it, "开机自启").checked);
        let settings = find(&it, "设置").submenu.as_ref().unwrap();
        assert!(!find(settings, "外网探测").checked);
        assert!(find(settings, "电池供电时暂停探测").checked);
        assert!(!find(settings, "计量网络时暂停探测").checked);
        let anchors = find(settings, "锚点").submenu.as_ref().unwrap();
        let checked: Vec<&str> = anchors
            .iter()
            .filter(|i| i.checked)
            .map(|i| i.label.as_str())
            .collect();
        assert_eq!(checked, vec!["右上"]);
        let themes = find(settings, "主题").submenu.as_ref().unwrap();
        let checked: Vec<&str> = themes
            .iter()
            .filter(|i| i.checked)
            .map(|i| i.label.as_str())
            .collect();
        assert_eq!(checked, vec!["深色"]);
    }

    #[test]
    fn probe_pause_switches_gray_out_while_probing_is_off() {
        let off = State {
            probe_enabled: false,
            ..Default::default()
        };
        let it = items(&off);
        let settings = find(&it, "设置").submenu.as_ref().unwrap();
        assert!(!find(settings, "外网探测").disabled);
        assert!(find(settings, "电池供电时暂停探测").disabled);
        assert!(find(settings, "计量网络时暂停探测").disabled);
        assert!(!find(&it, "重置位置").disabled);

        let on = State {
            probe_enabled: true,
            ..Default::default()
        };
        let it = items(&on);
        let settings = find(&it, "设置").submenu.as_ref().unwrap();
        assert!(!find(settings, "电池供电时暂停探测").disabled);
    }

    #[test]
    fn lock_label_degrades_when_no_hotkey_registered() {
        let it = items(&state(None));
        assert_eq!(it[1].label, "锁定 / 解锁（快捷键不可用）");
    }

    #[test]
    fn every_action_has_a_unique_id_that_maps_back() {
        let mut actions = vec![
            MenuAction::ToggleVisible,
            MenuAction::ToggleLock,
            MenuAction::TogglePinExpanded,
            MenuAction::ToggleAutostart,
            MenuAction::ResetPosition,
            MenuAction::ToggleProbe,
            MenuAction::ToggleProbeOnBattery,
            MenuAction::ToggleProbeOnMetered,
            MenuAction::About,
            MenuAction::OpenLogs,
            MenuAction::Quit,
        ];
        actions.extend(Anchor::ALL.iter().map(|a| MenuAction::SetAnchor(*a)));
        actions.extend(Theme::ALL.iter().map(|t| MenuAction::SetTheme(*t)));

        let ids: Vec<usize> = actions.iter().map(|a| id_of(*a)).collect();
        let mut unique = ids.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), ids.len(), "菜单 ID 必须互不冲突");

        for a in actions {
            assert_eq!(action_of(id_of(a)), Some(a));
        }
        assert_eq!(action_of(0), None, "TrackPopupMenu 返回 0 表示取消");
        assert_eq!(action_of(9999), None);
    }

    #[test]
    fn anchor_and_theme_indices_roundtrip() {
        for (i, a) in Anchor::ALL.iter().enumerate() {
            assert_eq!(Anchor::from_index(i), Some(*a));
            assert_eq!(id_of(MenuAction::SetAnchor(*a)), ID_ANCHOR_BASE + i);
        }
        for (i, t) in Theme::ALL.iter().enumerate() {
            assert_eq!(Theme::from_index(i), Some(*t));
            assert_eq!(id_of(MenuAction::SetTheme(*t)), ID_THEME_BASE + i);
        }
        assert_eq!(Anchor::from_index(5), None);
        assert_eq!(Theme::from_index(3), None);
    }

    #[test]
    fn separators_and_submenus_are_told_apart() {
        let sep = Item::separator();
        assert!(sep.is_separator());
        assert!(sep.submenu.is_none());
        assert_eq!(sep.action, None);

        let sub = Item::submenu("设置", vec![Item::action(MenuAction::Quit, "退出")]);
        assert!(!sub.is_separator());
        assert!(sub.submenu.is_some());
        assert_eq!(sub.action, None);
    }
}
