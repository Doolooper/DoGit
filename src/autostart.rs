//! Start DoGit when the user signs in, hidden in the menu bar or tray
//! (`--hidden`). The system's own entry is the setting, so nothing is kept
//! in `config.toml`:
//! - macOS: a LaunchAgent, `~/Library/LaunchAgents/<LABEL>.plist`, which
//!   launchd reads at sign-in (writing it starts nothing now).
//! - Windows: the value `DoGit` under `HKCU\…\CurrentVersion\Run`, set and
//!   read with `reg.exe` (no new dependency, as `git` is run).
//!
//! Linux is not offered: there is no tray to start into.
//!
//! The text formats (plist, Run value, `reg query` output) are plain
//! functions with tests on every system.

use std::path::Path;

/// Start without a window, in the menu bar or tray.
pub const HIDDEN_ARG: &str = "--hidden";

/// The GPUI experiment compiles this file too. It has an entry of its own, or
/// each app would take over the other's when it starts (`refresh`).
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
const IS_GPUI: bool = matches!(env!("CARGO_PKG_NAME").as_bytes(), b"dogit-gpui");

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const LABEL: &str = if IS_GPUI { "io.github.doolooper.dogit-gpui" } else { "io.github.doolooper.dogit" };
#[cfg(windows)]
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(windows)]
const RUN_VALUE: &str = if IS_GPUI { "DoGit GPUI" } else { "DoGit" };

pub fn supported() -> bool {
    cfg!(any(windows, target_os = "macos"))
}

/// The setting as each system calls it.
pub fn label() -> &'static str {
    if cfg!(target_os = "macos") { "Open at login" } else { "Start with Windows" }
}

/// Add or remove the sign-in entry, pointing at this executable.
pub fn set(enabled: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if enabled { platform::write(&exe) } else { platform::remove() }
}

/// If DoGit starts at sign-in but from another path (it was moved or
/// reinstalled), point the entry here. Returns whether it is enabled.
pub fn refresh() -> bool {
    let Some(program) = registered() else {
        return false;
    };
    if let Ok(exe) = std::env::current_exe()
        && Path::new(&program) != exe
    {
        let _ = platform::write(&exe);
    }
    true
}

/// The program the sign-in entry runs, if there is one.
fn registered() -> Option<String> {
    platform::read()
}

/// The LaunchAgent for `exe`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn plist(exe: &Path) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>{LABEL}</string>
	<key>ProgramArguments</key>
	<array>
		<string>{}</string>
		<string>{HIDDEN_ARG}</string>
	</array>
	<key>RunAtLoad</key>
	<true/>
	<key>LimitLoadToSessionType</key>
	<string>Aqua</string>
	<key>ProcessType</key>
	<string>Interactive</string>
</dict>
</plist>
"#,
        xml_escape(&exe.to_string_lossy())
    )
}

/// The program in a LaunchAgent written by `plist`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn plist_program(text: &str) -> Option<String> {
    let rest = &text[text.find("<key>ProgramArguments</key>")?..];
    let start = rest.find("<string>")? + "<string>".len();
    let end = start + rest[start..].find("</string>")?;
    Some(xml_unescape(&rest[start..end]))
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn xml_unescape(text: &str) -> String {
    text.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

/// The Run value for `exe`: the quoted path, then `--hidden`.
#[cfg_attr(not(windows), allow(dead_code))]
fn run_value(exe: &Path) -> String {
    format!("\"{}\" {HIDDEN_ARG}", exe.display())
}

/// The program in `reg query <key> /v DoGit` output, whose value line is
/// `    DoGit    REG_SZ    "C:\path\dogit.exe" --hidden`.
#[cfg_attr(not(windows), allow(dead_code))]
fn run_program(output: &str) -> Option<String> {
    let line = output.lines().find(|l| l.contains("REG_SZ"))?;
    let value = line[line.find("REG_SZ")? + "REG_SZ".len()..].trim();
    let program = match value.strip_prefix('"') {
        Some(quoted) => &quoted[..quoted.find('"')?],
        None => value.split_whitespace().next()?,
    };
    Some(program.to_string())
}

#[cfg(target_os = "macos")]
mod platform {
    use std::path::{Path, PathBuf};

    use super::{LABEL, plist, plist_program};

    fn file() -> Result<PathBuf, String> {
        let home = std::env::var_os("HOME").filter(|h| !h.is_empty()).ok_or("HOME is not set")?;
        Ok(PathBuf::from(home).join("Library/LaunchAgents").join(format!("{LABEL}.plist")))
    }

    pub fn read() -> Option<String> {
        plist_program(&std::fs::read_to_string(file().ok()?).ok()?)
    }

    pub fn write(exe: &Path) -> Result<(), String> {
        let file = file()?;
        let error = |e: std::io::Error| format!("{}: {e}", file.display());
        std::fs::create_dir_all(file.parent().unwrap_or(Path::new("/"))).map_err(error)?;
        std::fs::write(&file, plist(exe)).map_err(error)
    }

    pub fn remove() -> Result<(), String> {
        let file = file()?;
        match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {e}", file.display())),
            _ => Ok(()),
        }
    }
}

#[cfg(windows)]
mod platform {
    use std::path::Path;
    use std::process::{Command, Stdio};

    use super::{RUN_KEY, RUN_VALUE, run_program, run_value};

    fn reg(args: &[&str]) -> Result<String, String> {
        use std::os::windows::process::CommandExt as _;
        let out = Command::new("reg")
            .args(args)
            .stdin(Stdio::null())
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .output()
            .map_err(|e| format!("reg.exe: {e}"))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    }

    pub fn read() -> Option<String> {
        run_program(&reg(&["query", RUN_KEY, "/v", RUN_VALUE]).ok()?)
    }

    pub fn write(exe: &Path) -> Result<(), String> {
        reg(&["add", RUN_KEY, "/v", RUN_VALUE, "/t", "REG_SZ", "/d", &run_value(exe), "/f"]).map(drop)
    }

    pub fn remove() -> Result<(), String> {
        if read().is_none() {
            return Ok(());
        }
        reg(&["delete", RUN_KEY, "/v", RUN_VALUE, "/f"]).map(drop)
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod platform {
    use std::path::Path;

    pub fn read() -> Option<String> {
        None
    }
    pub fn write(_exe: &Path) -> Result<(), String> {
        Err("not supported on this system".to_string())
    }
    pub fn remove() -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plist_names_the_program_and_reads_back() {
        let exe = Path::new("/Applications/R&D <test>/DoGit.app/Contents/MacOS/dogit");
        let text = plist(exe);
        assert!(text.contains("R&amp;D &lt;test&gt;"));
        assert!(text.contains("<string>--hidden</string>"));
        assert_eq!(plist_program(&text).as_deref(), Some(exe.to_str().unwrap()));
        assert_eq!(plist_program("<plist></plist>"), None);
    }

    /// The LaunchAgent is a valid property list by Apple's own checker.
    #[cfg(target_os = "macos")]
    #[test]
    fn plist_passes_plutil() {
        let file = std::env::temp_dir().join(format!("dogit-plist-{}.plist", std::process::id()));
        std::fs::write(&file, plist(Path::new("/Applications/DoGit & Co/DoGit.app/Contents/MacOS/dogit"))).unwrap();
        let out = std::process::Command::new("plutil").arg("-lint").arg(&file).output().unwrap();
        let _ = std::fs::remove_file(&file);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
    }

    #[test]
    fn run_value_quotes_the_path_and_reg_output_reads_back() {
        let exe = Path::new(r"C:\Program Files\DoGit\dogit.exe");
        assert_eq!(run_value(exe), r#""C:\Program Files\DoGit\dogit.exe" --hidden"#);
        let output = "\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Run\r\n    DoGit    REG_SZ    \"C:\\Program Files\\DoGit\\dogit.exe\" --hidden\r\n\r\n";
        assert_eq!(run_program(output).as_deref(), Some(r"C:\Program Files\DoGit\dogit.exe"));
        assert_eq!(run_program("    DoGit    REG_SZ    C:\\dogit.exe --hidden").as_deref(), Some(r"C:\dogit.exe"));
        assert_eq!(run_program("ERROR: not found"), None);
    }
}
