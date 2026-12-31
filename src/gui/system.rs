//! What the desktop tells about itself: accent colour, and light or dark on Linux (winit already
//! reports it on macOS and Windows). Read with the system's own command-line tools; anything
//! unknown falls back to Regbee's blue.

use crate::style::Os;
use std::process::Command;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Desktop {
    pub accent: Option<[u8; 3]>,
    pub dark: Option<bool>,
}

/// System the look is made for. `REGBEE_LOOK=macos|windows|linux` shows another one (tests,
/// screenshots).
pub fn os() -> Os {
    match std::env::var("REGBEE_LOOK").as_deref() {
        Ok("macos") => Os::Mac,
        Ok("windows") => Os::Windows,
        Ok("linux") => Os::Linux,
        _ if cfg!(target_os = "macos") => Os::Mac,
        _ if cfg!(windows) => Os::Windows,
        _ => Os::Linux,
    }
}

fn run(cmd: &str, args: &[&str]) -> Option<String> {
    let mut c = Command::new(cmd);
    c.args(args).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no console flash
    }
    let out = c.output().ok().filter(|o| o.status.success())?;
    String::from_utf8(out.stdout).ok()
}

/// Reads the desktop settings (a few milliseconds: call it from a thread).
pub fn read() -> Desktop {
    if cfg!(target_os = "macos") {
        Desktop { accent: run("defaults", &["read", "-g", "AppleAccentColor"]).and_then(|t| mac_accent(&t)), dark: None }
    } else if cfg!(windows) {
        Desktop { accent: run("reg", &["query", r"HKCU\Software\Microsoft\Windows\DWM", "/v", "AccentColor"]).and_then(|t| windows_accent(&t)), dark: None }
    } else {
        let get = |k| run("gsettings", &["get", "org.gnome.desktop.interface", k]);
        Desktop { accent: get("accent-color").and_then(|t| gnome_accent(&t)), dark: get("color-scheme").and_then(|t| gnome_dark(&t)) }
    }
}

/// `defaults read -g AppleAccentColor`: a number, missing when the accent is "multicolour".
fn mac_accent(t: &str) -> Option<[u8; 3]> {
    Some(match t.trim().parse::<i32>().ok()? {
        -1 => [0x8C, 0x8C, 0x8C],
        0 => [0xE0, 0x38, 0x3E],
        1 => [0xF7, 0x82, 0x1B],
        2 => [0xFF, 0xC7, 0x26],
        3 => [0x62, 0xBA, 0x46],
        4 => [0x00, 0x7A, 0xFF],
        5 => [0x95, 0x3D, 0x96],
        6 => [0xF7, 0x4F, 0x9E],
        _ => return None,
    })
}

/// `reg query … /v AccentColor`: "AccentColor    REG_DWORD    0xffd47800", as 0xAABBGGRR.
fn windows_accent(t: &str) -> Option<[u8; 3]> {
    let hex = t.split_whitespace().skip_while(|w| *w != "REG_DWORD").nth(1)?;
    let v = u32::from_str_radix(hex.strip_prefix("0x")?, 16).ok()?;
    Some([v as u8, (v >> 8) as u8, (v >> 16) as u8])
}

/// `gsettings get … accent-color` (GNOME 47 and later): a colour name in quotes.
fn gnome_accent(t: &str) -> Option<[u8; 3]> {
    Some(match t.trim().trim_matches('\'') {
        "blue" => [0x35, 0x84, 0xE4],
        "teal" => [0x21, 0x90, 0xA4],
        "green" => [0x3A, 0x94, 0x4A],
        "yellow" => [0xC8, 0x88, 0x00],
        "orange" => [0xED, 0x5B, 0x00],
        "red" => [0xE6, 0x2D, 0x42],
        "pink" => [0xD5, 0x61, 0x99],
        "purple" => [0x91, 0x41, 0xAC],
        "slate" => [0x6F, 0x83, 0x96],
        _ => return None,
    })
}

fn gnome_dark(t: &str) -> Option<bool> {
    match t.trim().trim_matches('\'') {
        "prefer-dark" => Some(true),
        "prefer-light" | "default" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accents_of_each_system() {
        assert_eq!(mac_accent("4\n"), Some([0x00, 0x7A, 0xFF]));
        assert_eq!(mac_accent("-1"), Some([0x8C, 0x8C, 0x8C]));
        assert_eq!(mac_accent(""), None);
        let reg = "\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\DWM\r\n    AccentColor    REG_DWORD    0xffd47800\r\n\r\n";
        assert_eq!(windows_accent(reg), Some([0x00, 0x78, 0xD4]), "stored as AABBGGRR");
        assert_eq!(windows_accent("ERROR"), None);
        assert_eq!(gnome_accent("'teal'\n"), Some([0x21, 0x90, 0xA4]));
        assert_eq!(gnome_accent("'nope'"), None);
        assert_eq!((gnome_dark("'prefer-dark'\n"), gnome_dark("'default'")), (Some(true), Some(false)));
    }
}
