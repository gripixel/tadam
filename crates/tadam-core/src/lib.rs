use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Paste,
    Type,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PasteCombo {
    #[default]
    CtrlV,
    CtrlShiftV,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub trigger: String,
    #[serde(default)]
    pub mode_override: Option<Mode>,
    #[serde(default)]
    pub paste_combo: Option<PasteCombo>,
    #[serde(default)]
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default = "default_true")]
    pub restore_clipboard: bool,
    #[serde(default)]
    pub mode: Mode,
}

fn default_true() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            restore_clipboard: true,
            mode: Mode::Paste,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub entries: Vec<Entry>,
}

impl Config {
    pub fn sample() -> Self {
        Self {
            settings: Settings::default(),
            entries: vec![
                Entry {
                    id: "e-adres".into(),
                    name: "Adres (örnek)".into(),
                    trigger: "Ctrl+Alt+A".into(),
                    mode_override: None,
                    paste_combo: None,
                    text: "Mahalle Mah. Cadde Cad.\nNo: 1, Daire: 2\nİlçe / İl — 00000\nTürkiye"
                        .into(),
                },
                Entry {
                    id: "e-posta".into(),
                    name: "E-posta (örnek)".into(),
                    trigger: "Ctrl+Alt+M".into(),
                    mode_override: None,
                    paste_combo: None,
                    text: "ornek@ornek.com".into(),
                },
            ],
        }
    }
}

pub fn config_dir() -> PathBuf {
    let base = std::env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| home().map(|h| h.join(".config")))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    base.join("tadam")
}

pub fn cache_dir() -> PathBuf {
    let base = std::env::var("XDG_CACHE_HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| home().map(|h| h.join(".cache")))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    base.join("tadam")
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

pub fn config_path() -> PathBuf {
    config_dir().join("tadam.toml")
}

pub fn daemon_lock_path() -> PathBuf {
    cache_dir().join("daemon.lock")
}

pub fn load_config() -> Result<Option<Config>, String> {
    let path = config_path();
    if !path.exists() {
        return Ok(None);
    }
    let raw = fs::read_to_string(&path).map_err(|e| format!("{} okunamadı: {e}", path.display()))?;
    match toml_parse(&raw) {
        Ok(c) => Ok(Some(c)),
        Err(e) => {
            let backup = path.with_extension(format!(
                "corrupt-{}.toml",
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0)
            ));
            let _ = fs::rename(&path, &backup);
            Err(format!("config bozuktu ({e}); {} olarak yedeklendi", backup.display()))
        }
    }
}

fn toml_parse(raw: &str) -> Result<Config, String> {
    toml_de(raw)
}

pub fn load_or_init() -> Config {
    match load_config() {
        Ok(Some(c)) => c,
        Ok(None) => {
            let c = Config::sample();
            if let Err(e) = save_config(&c) {
                eprintln!("tadam: örnek config yazılamadı: {e}");
            }
            c
        }
        Err(e) => {
            eprintln!("tadam: {e}");
            Config::default()
        }
    }
}

pub fn save_config(cfg: &Config) -> Result<(), String> {
    let dir = config_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("{} oluşturulamadı: {e}", dir.display()))?;
    let body = toml_ser(cfg)?;
    let tmp = config_path().with_extension("toml.tmp");
    fs::write(&tmp, body).map_err(|e| format!("tmp yazılamadı: {e}"))?;
    fs::rename(&tmp, config_path()).map_err(|e| format!("rename başarısız: {e}"))?;
    Ok(())
}

pub fn write_autostart_file(daemon_path: &Path) -> Result<PathBuf, String> {
    let dir = config_dir()
        .parent()
        .map(|p| p.join("autostart"))
        .ok_or("autostart dizini yok")?;
    fs::create_dir_all(&dir).map_err(|e| format!("{e}"))?;
    let file = dir.join("tadam-daemon.desktop");
    let content = format!(
        "[Desktop Entry]\nType=Application\nName=Tadam Daemon\nComment=Kısayol→metin arka plan servisi\nExec={}\nNoDisplay=true\nOnlyShowIn=KDE;\n",
        daemon_path.display()
    );
    fs::write(&file, content).map_err(|e| format!("{e}"))?;
    Ok(file)
}

pub fn remove_autostart_file() -> bool {
    let file = config_dir()
        .parent()
        .map(|p| p.join("autostart/tadam-daemon.desktop"));
    match file {
        Some(f) if f.exists() => fs::remove_file(&f).is_ok(),
        _ => false,
    }
}

pub fn autostart_enabled() -> bool {
    config_dir()
        .parent()
        .map(|p| p.join("autostart/tadam-daemon.desktop").exists())
        .unwrap_or(false)
}

// ---------- evdev eşleme (linux/input-event-codes.h) ----------

pub const MOD_CTRL: u16 = 1;
pub const MOD_ALT: u16 = 2;
pub const MOD_SHIFT: u16 = 4;
pub const MOD_META: u16 = 8;

pub const EV_CTRL_L: u16 = 29;
pub const EV_CTRL_R: u16 = 97;
pub const EV_ALT_L: u16 = 56;
pub const EV_ALT_R: u16 = 100;
pub const EV_SHIFT_L: u16 = 42;
pub const EV_SHIFT_R: u16 = 54;
pub const EV_META_L: u16 = 125;
pub const EV_META_R: u16 = 126;
pub const EV_KEY_V: u16 = 47;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Trigger {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
    pub key: Key,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    F(u8),
    Enter,
    Tab,
    Space,
    Backspace,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    Up,
    Down,
    Left,
    Right,
}

impl Key {
    fn parse(s: &str) -> Option<Key> {
        let s = s.trim();
        if s.chars().count() == 1 {
            return Some(Key::Char(s.chars().next().unwrap()));
        }
        let lower = s.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix('f') {
            if let Ok(n) = rest.parse::<u8>() {
                if (1..=24).contains(&n) {
                    return Some(Key::F(n));
                }
            }
        }
        Some(match lower.as_str() {
            "return" | "enter" => Key::Enter,
            "tab" => Key::Tab,
            "space" => Key::Space,
            "backspace" => Key::Backspace,
            "delete" | "del" => Key::Delete,
            "insert" | "ins" => Key::Insert,
            "home" => Key::Home,
            "end" => Key::End,
            "pageup" | "pgup" => Key::PageUp,
            "pagedown" | "pgdn" => Key::PageDown,
            "up" => Key::Up,
            "down" => Key::Down,
            "left" => Key::Left,
            "right" => Key::Right,
            _ => return None,
        })
    }

    pub fn to_token(self) -> String {
        match self {
            Key::Char(c) => c.to_string().to_uppercase(),
            Key::F(n) => format!("F{n}"),
            Key::Enter => "Enter".into(),
            Key::Tab => "Tab".into(),
            Key::Space => "Space".into(),
            Key::Backspace => "Backspace".into(),
            Key::Delete => "Delete".into(),
            Key::Insert => "Insert".into(),
            Key::Home => "Home".into(),
            Key::End => "End".into(),
            Key::PageUp => "PageUp".into(),
            Key::PageDown => "PageDown".into(),
            Key::Up => "Up".into(),
            Key::Down => "Down".into(),
            Key::Left => "Left".into(),
            Key::Right => "Right".into(),
        }
    }
}

impl Trigger {
    pub fn parse(s: &str) -> Option<Trigger> {
        let mut ctrl = false;
        let mut alt = false;
        let mut shift = false;
        let mut meta = false;
        let mut key = None;
        for tok in s.split('+') {
            let tok = tok.trim();
            if tok.is_empty() {
                return None;
            }
            let lower = tok.to_ascii_lowercase();
            match lower.as_str() {
                "ctrl" | "control" => ctrl = true,
                "alt" => alt = true,
                "shift" => shift = true,
                "meta" | "super" | "win" | "cmd" => meta = true,
                _ => {
                    if key.is_some() {
                        return None;
                    }
                    key = Key::parse(tok);
                }
            }
        }
        let key = key?;
        if !(ctrl || alt || meta) {
            return None;
        }
        Some(Trigger {
            ctrl,
            alt,
            shift,
            meta,
            key,
        })
    }

    pub fn valid(s: &str) -> bool {
        Trigger::parse(s).is_some()
    }

    pub fn to_portable(self) -> String {
        let mut parts = Vec::with_capacity(5);
        if self.ctrl {
            parts.push("Ctrl");
        }
        if self.alt {
            parts.push("Alt");
        }
        if self.shift {
            parts.push("Shift");
        }
        if self.meta {
            parts.push("Meta");
        }
        parts.push(self.key.to_token().leak() as &str);
        parts.join("+")
    }

    /// XDG shortcuts-spec biçimi (portal preferred_trigger): CTRL+ALT+a
    pub fn to_spec(self) -> String {
        let mut parts = Vec::with_capacity(5);
        if self.ctrl {
            parts.push("CTRL");
        }
        if self.alt {
            parts.push("ALT");
        }
        if self.shift {
            parts.push("SHIFT");
        }
        if self.meta {
            parts.push("LOGO");
        }
        let k: String = match self.key {
            Key::Char(c) => c.to_ascii_lowercase().to_string(),
            Key::F(n) => format!("F{n}"),
            Key::Enter => "Return".into(),
            Key::Tab => "Tab".into(),
            Key::Space => "space".into(),
            Key::Backspace => "BackSpace".into(),
            Key::Delete => "Delete".into(),
            Key::Insert => "Insert".into(),
            Key::Home => "Home".into(),
            Key::End => "End".into(),
            Key::PageUp => "Page_Up".into(),
            Key::PageDown => "Page_Down".into(),
            Key::Up => "Up".into(),
            Key::Down => "Down".into(),
            Key::Left => "Left".into(),
            Key::Right => "Right".into(),
        };
        parts.push(&k);
        parts.join("+")
    }

    pub fn evdev_mods(&self) -> u16 {
        let mut m = 0;
        if self.ctrl {
            m |= MOD_CTRL;
        }
        if self.alt {
            m |= MOD_ALT;
        }
        if self.shift {
            m |= MOD_SHIFT;
        }
        if self.meta {
            m |= MOD_META;
        }
        m
    }

    pub fn evdev_key(&self) -> Option<u16> {
        Some(match self.key {
            Key::Char(c) => evdev_char(c)?,
            Key::F(n) => evdev_fn(n)?,
            Key::Enter => 28,
            Key::Tab => 15,
            Key::Space => 57,
            Key::Backspace => 14,
            Key::Delete => 111,
            Key::Insert => 110,
            Key::Home => 102,
            Key::End => 107,
            Key::PageUp => 104,
            Key::PageDown => 109,
            Key::Up => 103,
            Key::Down => 108,
            Key::Left => 105,
            Key::Right => 106,
        })
    }

    /// Ctrl+V / Ctrl+Shift+V kombinasyonları paste enjeksiyonuyla çakışır; izin verme.
    pub fn evdev_is_paste_combo(&self) -> bool {
        let v = self.key == Key::Char('v') || self.key == Key::Char('V');
        v && self.ctrl && !self.alt && !self.meta
    }
}

/// Harf/rakam/noktalama karakterleri için evdev tarama kodu (kelime dışı tuşlar).
pub fn evdev_char(c: char) -> Option<u16> {
    Some(match c.to_ascii_lowercase() {
        'a' => 30,
        'b' => 48,
        'c' => 46,
        'd' => 32,
        'e' => 18,
        'f' => 33,
        'g' => 34,
        'h' => 35,
        'i' => 23,
        'j' => 36,
        'k' => 37,
        'l' => 38,
        'm' => 50,
        'n' => 49,
        'o' => 24,
        'p' => 25,
        'q' => 16,
        'r' => 19,
        's' => 31,
        't' => 20,
        'u' => 22,
        'v' => 47,
        'w' => 17,
        'x' => 45,
        'y' => 21,
        'z' => 44,
        '1' => 2,
        '2' => 3,
        '3' => 4,
        '4' => 5,
        '5' => 6,
        '6' => 7,
        '7' => 8,
        '8' => 9,
        '9' => 10,
        '0' => 11,
        '-' => 12,
        '=' => 13,
        '!' => 2,  // shift+1
        '@' => 3,  // shift+2
        '#' => 4,  // shift+3
        '$' => 5,  // shift+4
        '%' => 6,  // shift+5
        '^' => 7,  // shift+6
        '&' => 8,  // shift+7
        '*' => 9,  // shift+8
        '(' => 10, // shift+9
        ')' => 11, // shift+0
        '_' => 12, // shift+-
        '+' => 13, // shift+=
        '`' => 41,
        '~' => 41, // shift+`
        '[' => 26,
        ']' => 27,
        '\\' => 43,
        '{' => 26, // shift+[
        '}' => 27, // shift+]
        '|' => 43, // shift+\
        ';' => 39,
        '\'' => 40,
        ',' => 51,
        '.' => 52,
        '/' => 53,
        '<' => 51,  // shift+,
        '>' => 52,  // shift+.
        '?' => 53,  // shift+/
        ':' => 39,  // shift+;
        '"' => 40,  // shift+'
        _ => return None,
    })
}

fn evdev_fn(n: u8) -> Option<u16> {
    Some(match n {
        1..=10 => 58 + u16::from(n),
        11 => 87,
        12 => 88,
        13..=24 => 170 + u16::from(n),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_roundtrip() {
        for s in ["Ctrl+Alt+A", "Ctrl+Shift+F5", "Ctrl+Alt+Enter"] {
            let t = Trigger::parse(s).unwrap();
            assert_eq!(t.to_portable(), s);
        }
    }

    #[test]
    fn rejects_bare_keys() {
        assert!(Trigger::parse("A").is_none());
        assert!(Trigger::parse("Shift+A").is_none());
        assert!(Trigger::valid("Ctrl+Alt+0"));
    }

    #[test]
    fn evdev_mapping() {
        let t = Trigger::parse("Ctrl+Alt+A").unwrap();
        assert_eq!(
            (t.evdev_mods(), t.evdev_key()),
            (MOD_CTRL | MOD_ALT, Some(30))
        );
        let t = Trigger::parse("Ctrl+Alt+7").unwrap();
        assert_eq!(t.evdev_key(), Some(8));
        let t = Trigger::parse("Ctrl+Alt+Enter").unwrap();
        assert_eq!(t.evdev_key(), Some(28));
        let t = Trigger::parse("Ctrl+V").unwrap();
        assert_eq!((t.evdev_mods(), t.evdev_key()), (MOD_CTRL, Some(47)));
        assert!(t.evdev_is_paste_combo());
        let t = Trigger::parse("Ctrl+Shift+F12").unwrap();
        assert_eq!(t.evdev_key(), Some(88));
        let t = Trigger::parse("Ctrl+Alt+,").unwrap();
        assert_eq!(t.evdev_key(), Some(51));
    }

    #[test]
    fn config_roundtrip() {
        let cfg = Config::sample();
        let s = toml_ser(&cfg).unwrap();
        let back = toml_parse(&s).unwrap();
        assert_eq!(back.entries.len(), 2);
        assert_eq!(back.entries[1].text, "ornek@ornek.com");
    }
}

// minimal toml via serde impls
fn toml_ser(cfg: &Config) -> Result<String, String> {
    toml::to_string_pretty(cfg).map_err(|e| format!("toml ser: {e}"))
}

fn toml_de(raw: &str) -> Result<Config, String> {
    toml::from_str(raw).map_err(|e| format!("toml de: {e}"))
}


