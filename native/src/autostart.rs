//! 开机自启（P4-3）：HKCU `...\CurrentVersion\Run` + `--silent`。
//!
//! 与现版 `tauri_plugin_autostart` 写的位置/值名/命令行逐字一致：
//! 值名 `NetGlass`，数据 `"<exe 路径>" --silent`。D10 要求零新增 crate，
//! 所以直接用 `RegCreateKeyExW`/`RegSetValueExW`/`RegDeleteValueW`。
//!
//! 命令行格式与判定是纯函数（单测）；注册表调用在 `Registry` 里。

use windows::core::PCWSTR;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
};

/// 现版 tauri_plugin_autostart 用的值名（= productName）。
pub const VALUE_NAME: &str = "NetGlass";
pub const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// 自启动参数：与现版 `Some(vec!["--silent"])` 一致。
pub const AUTOSTART_ARG: &str = "--silent";

/// 写进注册表的数据：路径始终加引号（路径含空格），后跟 `--silent`。
pub fn command_line(exe: &str) -> String {
    format!("\"{exe}\" {AUTOSTART_ARG}")
}

pub fn exe_of(value: &str) -> &str {
    let value = value.trim();
    match value.strip_prefix('"') {
        Some(rest) => rest.split('"').next().unwrap_or(""),
        None => value.split_whitespace().next().unwrap_or(""),
    }
}

pub fn needs_write(want: bool, current: Option<&str>, exe: &str) -> bool {
    if !want {
        return false;
    }
    match current {
        None => true,
        Some(value) => !exe_of(value).eq_ignore_ascii_case(exe),
    }
}

pub fn should_remove(want: bool, current: Option<&str>) -> bool {
    !want && current.is_some()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Current(String),
    Written(String),
    Removed,
    Absent,
    Failed,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub struct Registry {
    key: HKEY,
    value: &'static str,
}

impl Registry {
    /// 打开（必要时创建）HKCU Run 键，操作正式值名。
    pub fn open() -> Option<Self> {
        Self::open_named(VALUE_NAME)
    }

    /// 打开 Run 键，操作指定值名（自检用临时值名，不碰用户的 NetGlass）。
    pub fn open_named(value: &'static str) -> Option<Self> {
        unsafe {
            let mut key = HKEY::default();
            let r = RegCreateKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(wide(RUN_KEY).as_ptr()),
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE | KEY_QUERY_VALUE,
                None,
                &mut key,
                None,
            );
            (r == ERROR_SUCCESS).then_some(Self { key, value })
        }
    }

    /// 读当前值（不存在返回 None）。
    pub fn read(&self) -> Option<String> {
        unsafe {
            let mut ty = REG_SZ;
            let mut len = 0u32;
            let r = RegQueryValueExW(
                self.key,
                PCWSTR(wide(self.value).as_ptr()),
                None,
                Some(&mut ty),
                None,
                Some(&mut len),
            );
            if r != ERROR_SUCCESS || len < 2 {
                return None;
            }
            let mut buf = vec![0u8; len as usize];
            let mut len2 = len;
            let r = RegQueryValueExW(
                self.key,
                PCWSTR(wide(self.value).as_ptr()),
                None,
                Some(&mut ty),
                Some(buf.as_mut_ptr()),
                Some(&mut len2),
            );
            if r != ERROR_SUCCESS {
                return None;
            }
            let u16s: Vec<u16> = buf[..len2 as usize]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .take_while(|c| *c != 0)
                .collect();
            Some(String::from_utf16_lossy(&u16s))
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.read().is_some()
    }

    pub fn set(&self, value: &str) -> bool {
        let mut data: Vec<u16> = value.encode_utf16().collect();
        data.push(0);
        let bytes: Vec<u8> = data.iter().flat_map(|u| u.to_le_bytes()).collect();
        unsafe {
            RegSetValueExW(
                self.key,
                PCWSTR(wide(self.value).as_ptr()),
                None,
                REG_SZ,
                Some(&bytes),
            ) == ERROR_SUCCESS
        }
    }

    pub fn clear(&self) -> bool {
        unsafe {
            let r = RegDeleteValueW(self.key, PCWSTR(wide(self.value).as_ptr()));
            r == ERROR_SUCCESS || r == ERROR_FILE_NOT_FOUND
        }
    }
}

impl Drop for Registry {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.key);
        }
    }
}

pub fn ensure(want: bool, exe: &str) -> Outcome {
    let Some(reg) = Registry::open() else {
        return Outcome::Failed;
    };
    let current = reg.read();
    if needs_write(want, current.as_deref(), exe) {
        let cmd = command_line(exe);
        return if reg.set(&cmd) {
            Outcome::Written(cmd)
        } else {
            Outcome::Failed
        };
    }
    if should_remove(want, current.as_deref()) {
        return if reg.clear() {
            Outcome::Removed
        } else {
            Outcome::Failed
        };
    }
    match current {
        Some(value) => Outcome::Current(value),
        None => Outcome::Absent,
    }
}

/// 托盘「开机自启」开关：写/删 HKCU Run，返回是否达到目标状态。
pub fn set_enabled(on: bool, exe: &str) -> bool {
    let Some(reg) = Registry::open() else {
        return false;
    };
    if on {
        let cmd = command_line(exe);
        reg.set(&cmd) && reg.read().as_deref() == Some(cmd.as_str())
    } else {
        reg.clear() && !reg.is_enabled()
    }
}

/// 当前是否已写入自启（菜单勾选态）。
pub fn is_enabled() -> bool {
    Registry::open().map(|r| r.is_enabled()).unwrap_or(false)
}

/// `--autostart-selftest`：在**临时值名**上跑一遍 写→读→删，证明注册表
/// 通路可用，绝不碰用户真实的 `NetGlass` 自启项。
pub fn selftest() -> bool {
    const TEMP_VALUE: &str = "NetGlassT6Selftest";
    let Some(reg) = Registry::open_named(TEMP_VALUE) else {
        println!("autostart selftest: open Run key FAILED");
        return false;
    };
    let _ = reg.clear();
    let want = command_line(r"D:\tmp\NetGlass.exe");
    let wrote = reg.set(&want);
    let read = reg.read();
    let cleared = reg.clear();
    let gone = reg.read().is_none();
    println!(
        "autostart selftest: value={TEMP_VALUE} write={wrote} read={read:?} cleared={cleared} gone={gone}"
    );
    wrote && read.as_deref() == Some(want.as_str()) && cleared && gone
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXE: &str = r"D:\code\vibe coding\桌面网络监看器\dist\NetGlass.exe";

    #[test]
    fn command_line_quotes_the_path_and_adds_silent() {
        assert_eq!(
            command_line(r"D:\code\vibe coding\桌面网络监看器\dist\NetGlass.exe"),
            "\"D:\\code\\vibe coding\\桌面网络监看器\\dist\\NetGlass.exe\" --silent"
        );
    }

    #[test]
    fn run_key_and_value_name_match_the_webview_version() {
        assert_eq!(RUN_KEY, r"Software\Microsoft\Windows\CurrentVersion\Run");
        assert_eq!(VALUE_NAME, "NetGlass");
    }

    #[test]
    fn exe_of_unwraps_quoted_and_bare_command_lines() {
        assert_eq!(
            exe_of("\"D:\\a b\\NetGlass.exe\" --silent"),
            "D:\\a b\\NetGlass.exe"
        );
        assert_eq!(
            exe_of("D:\\a\\NetGlass.exe --silent"),
            "D:\\a\\NetGlass.exe"
        );
        assert_eq!(exe_of("  \"D:\\a\\NetGlass.exe\"  "), "D:\\a\\NetGlass.exe");
        assert_eq!(exe_of(""), "");
        assert_eq!(exe_of("\"\" --silent"), "");
    }

    #[test]
    fn enabled_config_writes_when_the_value_is_missing() {
        assert!(needs_write(true, None, EXE), "配置开启 + 注册表缺失 → 写入");
        assert!(!should_remove(true, None));
    }

    #[test]
    fn enabled_config_keeps_a_value_that_already_points_at_this_exe() {
        let same = command_line(EXE);
        assert!(!needs_write(true, Some(&same), EXE));
        assert!(
            !needs_write(true, Some(&same.to_uppercase()), EXE),
            "路径比较不区分大小写"
        );
        assert!(!needs_write(true, Some("NetGlass.exe"), "NetGlass.exe"));
    }

    #[test]
    fn enabled_config_rewrites_a_value_that_points_elsewhere() {
        let stale = command_line(r"C:\old\NetGlass.exe");
        assert!(
            needs_write(true, Some(&stale), EXE),
            "配置开启 + 路径不匹配 → 重写"
        );
        assert!(needs_write(
            true,
            Some(r"C:\old\NetGlass.exe --silent"),
            EXE
        ));
    }

    #[test]
    fn disabled_config_removes_only_when_something_is_there() {
        assert!(should_remove(
            false,
            Some("\"C:\\x\\NetGlass.exe\" --silent")
        ));
        assert!(!should_remove(false, None));
        assert!(!needs_write(
            false,
            Some("\"C:\\x\\NetGlass.exe\" --silent"),
            EXE
        ));
        assert!(!should_remove(
            true,
            Some("\"C:\\x\\NetGlass.exe\" --silent")
        ));
    }

    #[test]
    fn silent_flag_survives_every_rewrite() {
        for exe in [EXE, r"C:\NetGlass.exe", r"\\server\share\NetGlass.exe"] {
            let cmd = command_line(exe);
            assert!(cmd.ends_with(" --silent"), "{cmd}");
            assert!(cmd.starts_with('"') && cmd.contains("\" "), "{cmd}");
            assert_eq!(exe_of(&cmd), exe);
        }
    }
}
