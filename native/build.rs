use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    for dir in git_dirs() {
        for name in ["HEAD", "refs"] {
            let path = dir.join(name);
            if path.exists() {
                println!("cargo:rerun-if-changed={}", path.display());
            }
        }
    }
    println!("cargo:rerun-if-env-changed=GITHUB_SHA");
    println!("cargo:rerun-if-env-changed=NETGLASS_BUILD_COMMIT");

    let commit = sanitize(&build_commit());
    let date = build_date();
    println!("cargo:rustc-env=NETGLASS_BUILD_COMMIT={commit}");
    println!("cargo:rustc-env=NETGLASS_BUILD_DATE={date}");

    let embedded = match resource_compiler() {
        Some(rc) => match embed(&rc, &commit, &date) {
            Ok(()) => true,
            Err(e) => {
                println!("cargo:warning=versioninfo: rc.exe found but failed ({e}); VERSIONINFO not embedded");
                false
            }
        },
        None => {
            println!("cargo:warning=versioninfo: rc.exe not found in the Windows SDK or PATH; VERSIONINFO not embedded");
            false
        }
    };
    println!(
        "cargo:rustc-env=NETGLASS_VERSIONINFO={}",
        if embedded { "1" } else { "0" }
    );
}

fn build_commit() -> String {
    if let Ok(value) = std::env::var("NETGLASS_BUILD_COMMIT") {
        if !value.trim().is_empty() {
            return value.trim().to_string();
        }
    }
    if let Ok(sha) = std::env::var("GITHUB_SHA") {
        if !sha.trim().is_empty() {
            return sha.trim().chars().take(7).collect();
        }
    }
    let output = Command::new("git")
        .args(["rev-parse", "--short=7", "HEAD"])
        .current_dir(manifest_dir())
        .output();
    match output {
        Ok(out) if out.status.success() => {
            let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if text.is_empty() {
                "unknown".to_string()
            } else {
                text
            }
        }
        _ => "unknown".to_string(),
    }
}

fn manifest_dir() -> PathBuf {
    PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".to_string()))
}

fn git_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for flag in ["--git-dir", "--git-common-dir"] {
        if let Some(dir) = rev_parse(flag) {
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
    }
    dirs
}

fn rev_parse(flag: &str) -> Option<PathBuf> {
    let output = Command::new("git")
        .args(["rev-parse", flag])
        .current_dir(manifest_dir())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() {
        return None;
    }
    let path = PathBuf::from(text);
    Some(if path.is_absolute() {
        path
    } else {
        manifest_dir().join(path)
    })
}

fn sanitize(value: &str) -> String {
    let cleaned: String = value
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "unknown".to_string()
    } else {
        cleaned
    }
}

fn build_date() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(month <= 2);
    (year, month as u32, day as u32)
}

fn resource_compiler() -> Option<PathBuf> {
    if let Ok(exe) = std::env::var("RC") {
        let path = PathBuf::from(exe);
        if path.is_file() {
            return Some(path);
        }
    }
    if let (Ok(dir), Ok(version)) = (
        std::env::var("WindowsSdkDir"),
        std::env::var("WindowsSDKVersion"),
    ) {
        let candidate = PathBuf::from(dir)
            .join("bin")
            .join(version.trim_end_matches('\\'))
            .join("x64")
            .join("rc.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Some(kits) = kits_bin_dir() {
        if let Ok(entries) = std::fs::read_dir(&kits) {
            let mut versions: Vec<PathBuf> = entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.is_dir())
                .collect();
            versions.sort();
            for version in versions.iter().rev() {
                let candidate = version.join("x64").join("rc.exe");
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join("rc.exe"))
            .find(|candidate| candidate.is_file())
    })
}

fn kits_bin_dir() -> Option<PathBuf> {
    std::env::var("ProgramFiles(x86)")
        .ok()
        .or_else(|| std::env::var("ProgramFiles").ok())
        .map(|base| {
            PathBuf::from(base)
                .join("Windows Kits")
                .join("10")
                .join("bin")
        })
        .filter(|dir: &PathBuf| dir.is_dir())
}

fn embed(rc: &Path, commit: &str, date: &str) -> Result<(), String> {
    let out = PathBuf::from(std::env::var("OUT_DIR").map_err(|e| e.to_string())?);
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".to_string());
    let numbers = version_numbers(&version);
    let rc_file = out.join("netglass-version.rc");
    std::fs::write(&rc_file, versioninfo(&version, numbers, commit, date))
        .map_err(|e| format!("write {}: {e}", rc_file.display()))?;
    let res_file = out.join("netglass-version.res");
    let output = Command::new(rc)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_file)
        .arg(&rc_file)
        .output()
        .map_err(|e| format!("run {}: {e}", rc.display()))?;
    if !output.status.success() {
        return Err(format!(
            "rc exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    if !res_file.is_file() {
        return Err("rc produced no .res file".to_string());
    }
    println!("cargo:rustc-link-arg-bins={}", res_file.display());
    Ok(())
}

fn version_numbers(version: &str) -> (u32, u32, u32, u32) {
    let mut parts = version
        .split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .map(|part| part.parse::<u32>().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

fn versioninfo(version: &str, numbers: (u32, u32, u32, u32), commit: &str, date: &str) -> String {
    let (major, minor, patch, build) = numbers;
    format!(
        r#"1 VERSIONINFO
 FILEVERSION {major},{minor},{patch},{build}
 PRODUCTVERSION {major},{minor},{patch},{build}
 FILEFLAGSMASK 0x3fL
 FILEFLAGS 0x0L
 FILEOS 0x40004L
 FILETYPE 0x1L
 FILESUBTYPE 0x0L
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "CompanyName", "NetGlass"
      VALUE "FileDescription", "NetGlass desktop network monitor"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "netglass-native"
      VALUE "OriginalFilename", "netglass-native.exe"
      VALUE "ProductName", "NetGlass"
      VALUE "ProductVersion", "{version}"
      VALUE "BuildCommit", "{commit}"
      VALUE "BuildDate", "{date}"
      VALUE "ConfigVersion", "2"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    )
}
