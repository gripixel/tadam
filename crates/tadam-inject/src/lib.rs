use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use tadam_core::{Mode, PasteCombo};

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

fn find_tool(name: &str) -> Option<PathBuf> {
    let mut cands: Vec<PathBuf> = Vec::new();
    if let Some(h) = home() {
        cands.push(h.join(".local/bin").join(name));
    }
    if let Ok(p) = std::env::var("PATH") {
        for d in std::env::split_paths(&p) {
            cands.push(d.join(name));
        }
    }
    cands.push(PathBuf::from("/usr/bin").join(name));
    cands.push(PathBuf::from("/usr/local/bin").join(name));
    cands.into_iter().find(|c| c.is_file())
}

pub fn ydotool_socket() -> Option<PathBuf> {
    if let Ok(s) = std::env::var("YDOTOOL_SOCKET") {
        if !s.is_empty() {
            return Some(PathBuf::from(s));
        }
    }
    std::env::var("XDG_RUNTIME_DIR")
        .ok()
        .filter(|s| !s.is_empty())
        .map(|d| PathBuf::from(d).join(".ydotool_socket"))
}

fn ensure_ydotoold() -> Result<PathBuf, String> {
    if let Some(s) = ydotool_socket() {
        if s.exists() {
            return Ok(s);
        }
    }
    let bin = find_tool("ydotoold").ok_or("ydotoold bulunamadı (ydotool paketini kurun)")?;
    let sock = ydotool_socket().unwrap_or_else(|| PathBuf::from("/tmp/.ydotool_socket"));
    let uid = unsafe { libc::getuid() };
    let gid = unsafe { libc::getgid() };
    let try_spawn = |with_own: bool| {
        let mut c = Command::new(&bin);
        c.arg(format!("--socket-path={}", sock.display()));
        if with_own {
            c.arg(format!("--socket-own={uid}:{gid}"));
        }
        c.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    };
    let spawned = try_spawn(true).or_else(|_| try_spawn(false));
    spawned.map_err(|e| format!("ydotoold başlatılamadı: {e}"))?;
    for _ in 0..60 {
        if sock.exists() {
            return Ok(sock);
        }
        thread::sleep(Duration::from_millis(50));
    }
    Err("ydotoold soketi oluşmadı".into())
}

fn ydotool(args: &[&str]) -> Result<(), String> {
    let sock = ensure_ydotoold()?;
    let bin = find_tool("ydotool").ok_or("ydotool bulunamadı (ydotool paketini kurun)")?;
    let out = Command::new(bin)
        .env("YDOTOOL_SOCKET", &sock)
        .args(args)
        .output()
        .map_err(|e| format!("ydotool çalıştırılamadı: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "ydotool hata: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

pub fn inject_text(
    text: &str,
    mode: Mode,
    combo: PasteCombo,
    restore_clipboard: bool,
) -> Result<(), String> {
    match mode {
        Mode::Paste => paste_text(text, combo, restore_clipboard),
        Mode::Type => type_text(text),
    }
}

pub fn type_text(text: &str) -> Result<(), String> {
    if text.is_empty() {
        return Ok(());
    }
    ydotool(&["type", "--key-delay", "6", text])
}

pub fn paste_text(text: &str, combo: PasteCombo, restore: bool) -> Result<(), String> {
    if text.is_empty() {
        return Ok(());
    }
    let old = if restore { read_clipboard() } else { None };
    write_clipboard(text)?;
    thread::sleep(Duration::from_millis(120));
    match combo {
        PasteCombo::CtrlV => ydotool(&["key", "29:1", "47:1", "47:0", "29:0"])?,
        PasteCombo::CtrlShiftV => {
            ydotool(&["key", "29:1", "42:1", "47:1", "47:0", "42:0", "29:0"])?
        }
    }
    thread::sleep(Duration::from_millis(250));
    if restore {
        let restored = match old {
            Some(t) => write_clipboard(&t),
            None => write_clipboard(""),
        };
        if let Err(e) = restored {
            log::warn!("pano geri yüklenemedi: {e}");
        }
    }
    Ok(())
}

fn read_clipboard() -> Option<String> {
    let bin = find_tool("wl-paste")?;
    let out = Command::new(bin)
        .args(["--no-newline", "--type", "text/plain;charset=utf-8"])
        .output()
        .ok()?;
    if out.status.success() && !out.stdout.is_empty() {
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        None
    }
}

fn write_clipboard(text: &str) -> Result<(), String> {
    if find_tool("wl-copy").is_none() {
        return Err("wl-copy bulunamadı (wl-clipboard paketini kurun)".into());
    }
    let status = Command::new("sh")
        .arg("-c")
        .arg(r#"printf %s "$1" | wl-copy --type text/plain;charset=utf-8"#)
        .arg("sh")
        .arg(text)
        .status()
        .map_err(|e| format!("wl-copy çalıştırılamadı: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err("wl-copy başarısız".into())
    }
}
