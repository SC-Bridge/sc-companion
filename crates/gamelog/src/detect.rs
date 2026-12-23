//! Finding `Game.log`. The same strategies as the Go build, in its order:
//!
//! 1. The RSI Launcher's own log, which names the channel folder of the last
//!    launch (LIVE, PTU, HOTFIX, any name).
//! 2. A running `StarCitizen.exe`, read through the Windows API. The Go build
//!    asked `wmic`, which newer Windows 11 no longer has.
//! 3. The RSI Launcher's uninstall entry in the registry.
//! 4. `StarCitizen_Launcher.exe` in the usual places on each drive.
//! 5. The usual install folders on each drive.

use regex::Regex;
use std::path::{Path, PathBuf};

const CHANNELS: &[&str] = &["LIVE", "PTU", "EPTU"];

const INSTALL_FOLDERS: &[&str] = &[
    r"Program Files\Roberts Space Industries\StarCitizen",
    r"Roberts Space Industries\StarCitizen",
    r"Games\Roberts Space Industries\StarCitizen",
    r"Games\StarCitizen",
    r"Star Citizen",
    r"StarCitizen",
    r"SC\StarCitizen",
    r"RSI\StarCitizen",
];

const LAUNCHER_EXES: &[&str] = &[
    r"Roberts Space Industries\RSI Launcher\StarCitizen_Launcher.exe",
    r"Program Files\Roberts Space Industries\RSI Launcher\StarCitizen_Launcher.exe",
    r"RSI Launcher\StarCitizen_Launcher.exe",
];

/// The Game.log of the channel most likely in use, if one can be found.
pub fn detect_game_log() -> Option<PathBuf> {
    from_launcher_log()
        .or_else(from_running_game)
        .or_else(from_registry)
        .or_else(from_launcher_exe)
        .or_else(from_install_folders)
}

/// True for an existing file whose name ends in `.log`.
pub fn is_log_file(path: &Path) -> bool {
    path.is_file() && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("log"))
}

fn game_log_in(channel_dir: &Path) -> Option<PathBuf> {
    let log = channel_dir.join("Game.log");
    log.is_file().then_some(log)
}

/// The usual channels first, then any other folder holding a Game.log.
fn game_log_under(star_citizen_dir: &Path) -> Option<PathBuf> {
    CHANNELS.iter().find_map(|c| game_log_in(&star_citizen_dir.join(c))).or_else(|| {
        std::fs::read_dir(star_citizen_dir)
            .ok()?
            .filter_map(|e| e.ok())
            .filter(|e| e.path().is_dir())
            .find_map(|e| game_log_in(&e.path()))
    })
}

fn drives() -> impl Iterator<Item = PathBuf> {
    ('C'..='Z').map(|d| PathBuf::from(format!(r"{d}:\"))).filter(|root| root.exists())
}

fn from_launcher_log() -> Option<PathBuf> {
    let logs = PathBuf::from(std::env::var_os("APPDATA")?).join(r"rsilauncher\logs");
    ["log.log", "log.old.log"].iter().find_map(|name| {
        let text = std::fs::read_to_string(logs.join(name)).ok()?;
        game_log_in(&last_launch_dir(&text)?)
    })
}

/// The channel folder of the last launch the launcher logged. The launcher
/// writes JSON, so the path's backslashes arrive doubled.
fn last_launch_dir(launcher_log: &str) -> Option<PathBuf> {
    let re = Regex::new(r"\[Launcher::launch\] Launching Star Citizen \S+ from \(([^)]+)\)").expect("pattern compiles");
    let raw = re.captures_iter(launcher_log).last()?.get(1)?.as_str();
    Some(PathBuf::from(raw.replace(r"\\", r"\")))
}

/// `StarCitizen.exe` sits in `<channel>\Bin64`, so the channel folder is
/// two levels up from it.
fn from_running_game() -> Option<PathBuf> {
    running_game_exes().iter().find_map(|exe| game_log_in(exe.parent()?.parent()?))
}

#[cfg(windows)]
fn running_game_exes() -> Vec<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };

    let mut found = Vec::new();
    // SAFETY: plain Win32 calls; every handle opened here is closed here, and
    // the buffers passed are sized as the calls require.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return found;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot, &mut entry) != 0;
        while more {
            let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
            if name.eq_ignore_ascii_case("StarCitizen.exe") {
                let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, entry.th32ProcessID);
                if !process.is_null() {
                    let mut buf = [0u16; 1024];
                    let mut size = buf.len() as u32;
                    if QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut size) != 0 {
                        found.push(PathBuf::from(OsString::from_wide(&buf[..size as usize])));
                    }
                    CloseHandle(process);
                }
            }
            more = Process32NextW(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
    found
}

#[cfg(not(windows))]
fn running_game_exes() -> Vec<PathBuf> {
    Vec::new()
}

fn from_registry() -> Option<PathBuf> {
    ["HKLM", "HKCU"].iter().find_map(|hive| game_log_under(&rsi_root_from_registry(hive)?.join("StarCitizen")))
}

#[cfg(windows)]
fn rsi_root_from_registry(hive: &str) -> Option<PathBuf> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let key = format!(r"{hive}\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall");
    let out = std::process::Command::new("reg")
        .args(["query", &key, "/s"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    rsi_root_from_uninstall(&String::from_utf8_lossy(&out.stdout))
}

#[cfg(not(windows))]
fn rsi_root_from_registry(_hive: &str) -> Option<PathBuf> {
    None
}

/// From `UninstallString REG_SZ "D:\Roberts Space Industries\RSI Launcher\Uninstall RSI Launcher.exe"`,
/// the folder two levels up from the uninstaller.
fn rsi_root_from_uninstall(reg_output: &str) -> Option<PathBuf> {
    reg_output
        .lines()
        .filter(|l| l.contains("UninstallString") && l.to_lowercase().contains("rsi launcher"))
        .filter_map(|l| l.split('"').nth(1))
        .filter_map(|uninstaller| Some(Path::new(uninstaller).parent()?.parent()?.to_path_buf()))
        .find(|root| root.exists())
}

fn from_launcher_exe() -> Option<PathBuf> {
    drives().find_map(|root| {
        LAUNCHER_EXES.iter().map(|rel| root.join(rel)).filter(|exe| exe.is_file()).find_map(|exe| {
            let rsi_root = exe.parent()?.parent()?;
            game_log_under(&rsi_root.join("StarCitizen"))
        })
    })
}

fn from_install_folders() -> Option<PathBuf> {
    let roots: Vec<PathBuf> = drives().collect();
    let folders = || roots.iter().flat_map(|root| INSTALL_FOLDERS.iter().map(move |f| root.join(f)));
    folders()
        .find_map(|dir| CHANNELS.iter().find_map(|c| game_log_in(&dir.join(c))))
        .or_else(|| folders().find_map(|dir| game_log_under(&dir)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launcher_log_gives_the_last_launch_with_backslashes_undone() {
        let log = concat!(
            r#"{ "t":"2026-12-20 10:00:00.000", "[main][info] ": "[Launcher::launch] Launching Star Citizen PTU from (D:\\Roberts Space Industries\\StarCitizen\\PTU)"  },"#,
            "\n",
            r#"{ "t":"2026-12-23 12:49:25.874", "[main][info] ": "[Launcher::launch] Launching Star Citizen LIVE from (D:\\Roberts Space Industries\\StarCitizen\\LIVE)"  },"#,
        );
        assert_eq!(last_launch_dir(log), Some(PathBuf::from(r"D:\Roberts Space Industries\StarCitizen\LIVE")));
        assert_eq!(last_launch_dir("nothing here"), None);
    }

    #[test]
    fn uninstall_entry_gives_the_rsi_folder() {
        let dir = std::env::temp_dir().join(format!("gamelog-detect-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("RSI Launcher")).unwrap();
        let out = format!(
            "    DisplayName    REG_SZ    Something else\n    UninstallString    REG_SZ    \"{}\\RSI Launcher\\Uninstall RSI Launcher.exe\" /allusers\n",
            dir.display()
        );
        assert_eq!(rsi_root_from_uninstall(&out), Some(dir));
    }

    #[test]
    fn channel_folders_are_searched_known_ones_first() {
        let sc = std::env::temp_dir().join(format!("gamelog-channels-{}", std::process::id()));
        for c in ["HOTFIX", "PTU"] {
            std::fs::create_dir_all(sc.join(c)).unwrap();
            std::fs::write(sc.join(c).join("Game.log"), "").unwrap();
        }
        assert_eq!(game_log_under(&sc), Some(sc.join("PTU").join("Game.log")));
        std::fs::remove_file(sc.join("PTU").join("Game.log")).unwrap();
        assert_eq!(game_log_under(&sc), Some(sc.join("HOTFIX").join("Game.log")));
    }
}
