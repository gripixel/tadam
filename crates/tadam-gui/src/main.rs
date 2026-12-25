use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use eframe::egui;
use tadam_core::{Config, Entry, Mode, PasteCombo, Trigger, autostart_enabled, evdev_char};
use tadam_inject as inject;

struct Share {
    daemon: Mutex<Option<String>>,
    msg: Mutex<Option<String>>,
    ctx: egui::Context,
    test_running: AtomicBool,
}

struct EditState {
    entry: Entry,
    is_new: bool,
    capture: bool,
}

struct App {
    cfg: Config,
    selected: Option<usize>,
    editing: Option<EditState>,
    share: Arc<Share>,
    autostart: bool,
    init_done: bool,
}

fn main() -> eframe::Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([840.0, 560.0])
            .with_title("Tadam — Kısayoldan Metin"),
        ..Default::default()
    };
    eframe::run_native(
        "tadam",
        options,
        Box::new(|cc| {
            let app = App::new(cc.egui_ctx.clone());
            Ok(Box::new(app) as Box<dyn eframe::App>)
        }),
    )
}

fn daemon_exe() -> Option<PathBuf> {
    let me = std::env::current_exe().ok()?;
    let dir = me.parent()?;
    let cand = dir.join("tadam-daemon");
    if cand.exists() {
        Some(cand)
    } else {
        None
    }
}

fn is_daemon_running() -> Option<String> {
    let conn = zbus::blocking::Connection::session().ok()?;
    let proxy = zbus::blocking::Proxy::new(
        &conn,
        "tr.md.tadam",
        "/tr/md/tadam",
        "tr.md.tadam.Daemon",
    )
    .ok()?;
    let st: String = proxy.call("Status", &()).ok()?;
    Some(st)
}

fn notify_daemon_reload() {
    std::thread::spawn(|| {
        let Ok(conn) = zbus::blocking::Connection::session() else {
            return;
        };
        let Ok(proxy) = zbus::blocking::Proxy::new(
            &conn,
            "tr.md.tadam",
            "/tr/md/tadam",
            "tr.md.tadam.Daemon",
        ) else {
            return;
        };
        let _: Result<String, _> = proxy.call("Reload", &());
    });
}

fn start_daemon() -> Result<(), String> {
    if is_daemon_running().is_some() {
        return Ok(());
    }
    let exe = daemon_exe().ok_or("tadam-daemon bulunamadı (install.sh ile kurun)")?;
    use std::process::Stdio;
    std::os::unix::process::CommandExt::process_group(
        std::process::Command::new(exe)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
        0,
    )
    .spawn()
    .map_err(|e| format!("daemon başlatılamadı: {e}"))?;
    Ok(())
}

fn new_id() -> String {
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("e{n:x}")
}

fn mode_name(m: Mode) -> &'static str {
    match m {
        Mode::Paste => "Yapıştır (Unicode güvenli)",
        Mode::Type => "Yaz (ASCII/terminal)",
    }
}

fn combo_name(c: PasteCombo) -> &'static str {
    match c {
        PasteCombo::CtrlV => "Ctrl+V",
        PasteCombo::CtrlShiftV => "Ctrl+Shift+V (terminal)",
    }
}

fn trigger_from_egui(mods: egui::Modifiers, key: egui::Key) -> Option<String> {
    if !(mods.ctrl || mods.alt || mods.mac_cmd) {
        return None;
    }
    let name = format!("{key:?}");
    let token: String = if let Some(rest) = name.strip_prefix("Num") {
        let d: u8 = rest.parse().ok()?;
        if d > 9 {
            return None;
        }
        char::from_digit(d as u32, 10)?.to_string()
    } else if let Some(rest) = name.strip_prefix('F') {
        let n: u8 = rest.parse().ok()?;
        if !(1..=24).contains(&n) {
            return None;
        }
        name.clone()
    } else if name.len() == 1
        && name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic())
    {
        name
    } else {
        match name.as_str() {
            "Enter" => "Enter",
            "Tab" => "Tab",
            "Space" => "Space",
            "Backspace" => "Backspace",
            "Delete" => "Delete",
            "Insert" => "Insert",
            "Home" => "Home",
            "End" => "End",
            "PageUp" => "PageUp",
            "PageDown" => "PageDown",
            "ArrowUp" => "Up",
            "ArrowDown" => "Down",
            "ArrowLeft" => "Left",
            "ArrowRight" => "Right",
            _ => return None,
        }
        .to_string()
    };
    let mut parts = Vec::with_capacity(4);
    if mods.ctrl {
        parts.push("Ctrl");
    }
    if mods.alt {
        parts.push("Alt");
    }
    if mods.shift {
        parts.push("Shift");
    }
    if mods.mac_cmd {
        parts.push("Meta");
    }
    parts.push(&token);
    Some(parts.join("+"))
}

fn trigger_from_char(mods: egui::Modifiers, c: char) -> Option<String> {
    if !(mods.ctrl || mods.alt || mods.mac_cmd) {
        return None;
    }
    if c == '+' || evdev_char(c).is_none() {
        return None;
    }
    let mut parts = Vec::with_capacity(4);
    if mods.ctrl {
        parts.push("Ctrl");
    }
    if mods.alt {
        parts.push("Alt");
    }
    if mods.shift {
        parts.push("Shift");
    }
    if mods.mac_cmd {
        parts.push("Meta");
    }
    let token = c.to_string();
    parts.push(&token);
    Some(parts.join("+"))
}

/// Kayıt doğrulaması: geçerlilik, paste çakışması, başka kayıtla aynı kısayol.
fn chord_conflict(cfg: &Config, entry: &Entry) -> Option<String> {
    let Some(t) = Trigger::parse(&entry.trigger) else {
        return Some("Geçersiz kısayol — örn: Ctrl+Alt+A".into());
    };
    if t.evdev_is_paste_combo() {
        return Some(
            "Ctrl+V / Ctrl+Shift+V tetikleyici olamaz (yapıştırma enjeksiyonuyla çakışır)".into(),
        );
    }
    let key = (t.evdev_mods(), t.evdev_key());
    for other in &cfg.entries {
        if other.id == entry.id {
            continue;
        }
        if let Some(o) = Trigger::parse(&other.trigger) {
            if (o.evdev_mods(), o.evdev_key()) == key {
                return Some(format!(
                    "Bu kısayol '{}' kaydında zaten kullanılıyor",
                    other.name
                ));
            }
        }
    }
    None
}

enum CaptureOut {
    Escape,
    Chord(String),
    Invalid(String),
    NoMods,
}

impl App {
    fn new(ctx: egui::Context) -> Self {
        let cfg = tadam_core::load_or_init();
        let share = Arc::new(Share {
            daemon: Mutex::new(None),
            msg: Mutex::new(None),
            ctx,
            test_running: AtomicBool::new(false),
        });
        {
            let share = share.clone();
            std::thread::spawn(move || loop {
                let st = is_daemon_running();
                *share.daemon.lock().unwrap() = st;
                share.ctx.request_repaint();
                std::thread::sleep(Duration::from_secs(3));
            });
        }
        let autostart = autostart_enabled();
        Self {
            cfg,
            selected: None,
            editing: None,
            share,
            autostart,
            init_done: false,
        }
    }

    fn toast(&self, m: impl Into<String>) {
        *self.share.msg.lock().unwrap() = Some(m.into());
        self.share.ctx.request_repaint();
    }

    fn persist(&self) {
        if let Err(e) = tadam_core::save_config(&self.cfg) {
            self.toast(format!("kayıt hatası: {e}"));
            return;
        }
        notify_daemon_reload();
    }

    fn run_test(&mut self) {
        let Some(i) = self.selected else {
            self.toast("Önce listeden bir kayıt seçin");
            return;
        };
        if self.share.test_running.swap(true, Ordering::Relaxed) {
            return;
        }
        let entry = self.cfg.entries[i].clone();
        let settings = self.cfg.settings.clone();
        let share = self.share.clone();
        self.toast("3 sn içinde hedef penceredeki metin alanına odaklanın…");
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(2500));
            let mode = entry.mode_override.unwrap_or(settings.mode);
            let r = inject::inject_text(
                &entry.text,
                mode,
                entry.paste_combo.unwrap_or(PasteCombo::CtrlV),
                settings.restore_clipboard,
            );
            let msg = match r {
                Ok(()) => "Test tamamlandı".into(),
                Err(e) => format!("Test hatası: {e}"),
            };
            *share.msg.lock().unwrap() = Some(msg);
            share.test_running.store(false, Ordering::Relaxed);
            share.ctx.request_repaint();
        });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // İlk açılışta daemon kapalıysa sessizce başlat
        if !self.init_done {
            self.init_done = true;
            if is_daemon_running().is_none() {
                let _ = start_daemon();
            }
        }

        // kısayol algılama (saf hesap; self'e dokunmaz)
        let mut cap_out: Option<CaptureOut> = None;
        if self
            .editing
            .as_ref()
            .is_some_and(|ed| ed.capture)
        {
            ctx.input(|i| {
                let mnow = i.modifiers;
                for ev in &i.raw.events {
                    match ev {
                        egui::Event::Key {
                            key,
                            pressed: true,
                            repeat: false,
                            modifiers,
                            ..
                        } => {
                            if *key == egui::Key::Escape {
                                cap_out.get_or_insert(CaptureOut::Escape);
                            } else if cap_out.is_none() {
                                cap_out = Some(match trigger_from_egui(*modifiers, *key) {
                                    Some(s) => CaptureOut::Chord(s),
                                    None if modifiers.ctrl || modifiers.alt || modifiers.mac_cmd => {
                                        CaptureOut::Invalid(
                                            "Bu tuş desteklenmiyor (harf/rakam/F tuşu/isimli tuş ya da noktalama kullanın)".into(),
                                        )
                                    }
                                    None => CaptureOut::NoMods,
                                });
                            }
                        }
                        egui::Event::Text(txt) => {
                            if cap_out.is_none() {
                                let c = txt.chars().find(|c| !c.is_control());
                                if let Some(c) = c {
                                    cap_out = Some(match trigger_from_char(mnow, c) {
                                        Some(s) => CaptureOut::Chord(s),
                                        None => CaptureOut::Invalid(format!(
                                            "'{c}' tuşu desteklenmiyor"
                                        )),
                                    });
                                }
                            }
                        }
                        _ => {}
                    }
                }
            });
        }

        egui::TopBottomPanel::top("bar").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.heading("Tadam");
                ui.separator();
                if ui.button("Yeni kayıt").clicked() {
                    self.editing = Some(EditState {
                        entry: Entry {
                            id: String::new(),
                            name: "Yeni kayıt".into(),
                            trigger: "Ctrl+Alt+X".into(),
                            mode_override: None,
                            paste_combo: None,
                            text: String::new(),
                        },
                        is_new: true,
                        capture: false,
                    });
                    self.selected = None;
                }
                if ui.button("Düzenle").clicked() {
                    if let Some(i) = self.selected {
                        if let Some(e) = self.cfg.entries.get(i).cloned() {
                            self.editing = Some(EditState {
                                entry: e,
                                is_new: false,
                                capture: false,
                            });
                        }
                    }
                }
                if ui.button("Sil").clicked() {
                    if let Some(i) = self.selected {
                        self.cfg.entries.remove(i);
                        self.selected = None;
                        self.persist();
                    }
                }
                ui.separator();
                if ui.button("Test et").clicked() {
                    self.run_test();
                }
                if ui.button("Daemon başlat").clicked() {
                    if let Err(e) = start_daemon() {
                        self.toast(e);
                    } else {
                        self.toast("Daemon başlatıldı / zaten çalışıyor");
                    }
                }
                if ui.button("KDE Kısayolları").clicked() {
                    let r = std::process::Command::new("kcmshell6")
                        .arg("kcm_keys")
                        .spawn();
                    if r.is_err() {
                        let _ = std::process::Command::new("systemsettings").spawn();
                    }
                }
                if ui.button("Klasörü aç").clicked() {
                    let _ = std::process::Command::new("xdg-open")
                        .arg(tadam_core::config_dir())
                        .spawn();
                }
            });
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            if self.cfg.entries.is_empty() {
                ui.add_space(12.0);
                ui.label("Henüz kayıt yok. 'Yeni kayıt' ile ilk kısayolunuzu tanımlayın.");
                return;
            }
            let sel = self.selected;
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for (i, e) in self.cfg.entries.iter().enumerate() {
                        let selected = sel == Some(i);
                        let label = format!("{}  —  {}", e.trigger, e.name);
                        if ui
                            .add(egui::SelectableLabel::new(selected, label))
                            .clicked()
                        {
                            self.selected = Some(i);
                        }
                        if !e.text.is_empty() {
                            let mut prev = e.text.replace('\n', " ⏎ ");
                            if prev.len() > 90 {
                                prev.truncate(90);
                                prev.push('…');
                            }
                            ui.monospace(format!("    {prev}"));
                        }
                        ui.separator();
                    }
                });
            ui.add_space(8.0);
            ui.separator();
            let daemon_txt = self
                .share
                .daemon
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| "kapalı — 'Daemon başlat' ile açın".into());
            ui.label(format!("Durum: {daemon_txt}"));
            let msg = self.share.msg.lock().unwrap().clone();
            if let Some(m) = msg {
                ui.label(m);
            }
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                let mut a = self.autostart;
                if ui
                    .checkbox(&mut a, "Sistem açılışında otomatik başlat")
                    .changed()
                {
                    let r = if a {
                        match daemon_exe() {
                            Some(p) => tadam_core::write_autostart_file(&p).map(|_| ()),
                            None => Err("tadam-daemon bulunamadı; önce install.sh çalıştırın".into()),
                        }
                    } else {
                        tadam_core::remove_autostart_file();
                        Ok(())
                    };
                    match r {
                        Ok(()) => {
                            self.autostart = a;
                            self.toast(if a {
                                "Otomatik başlatma açık".to_string()
                            } else {
                                "Otomatik başlatma kapalı".to_string()
                            });
                        }
                        Err(e) => self.toast(e),
                    }
                }
                ui.checkbox(
                    &mut self.cfg.settings.restore_clipboard,
                    "Yapıştırınca panoyu geri yükle",
                );
                ui.label("Varsayılan yöntem:");
                egui::ComboBox::from_id_source("gmode")
                    .selected_text(mode_name(self.cfg.settings.mode))
                    .width(180.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.cfg.settings.mode,
                            Mode::Paste,
                            mode_name(Mode::Paste),
                        );
                        ui.selectable_value(
                            &mut self.cfg.settings.mode,
                            Mode::Type,
                            mode_name(Mode::Type),
                        );
                    });
                if ui.button("Ayarları kaydet").clicked() {
                    self.persist();
                    self.toast("Ayarlar kaydedildi");
                }
            });
        });

        // düzenleme penceresi
        let mut apply_edit: Option<(Entry, bool)> = None;
        let mut cancel = false;
        let default_mode = self.cfg.settings.mode;
        let mut editing = self.editing.take();
        if let Some(ed) = &mut editing {
            let mut open = true;
            let w = egui::Window::new(if ed.is_new {
                "Yeni kayıt"
            } else {
                "Kaydı düzenle"
            })
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(500.0);
            w.show(ctx, |ui| {
                if ed.capture {
                    ui.add_space(6.0);
                    ui.label("Şimdi kısayol tuşlarına basın (Esc = iptal)");
                    let shown = if ed.entry.trigger.is_empty() {
                        "…".to_string()
                    } else {
                        ed.entry.trigger.clone()
                    };
                    ui.heading(shown);
                    ui.add_space(6.0);
                } else {
                    egui::Grid::new("ed")
                        .num_columns(2)
                        .spacing([10.0, 8.0])
                        .show(ui, |ui| {
                            ui.label("Ad:");
                            ui.text_edit_singleline(&mut ed.entry.name);
                            ui.end_row();
                            ui.label("Kısayol:");
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut ed.entry.trigger)
                                        .desired_width(150.0),
                                );
                                if ui.button("Algıla").clicked() {
                                    ed.capture = true;
                                }
                            });
                            ui.end_row();
                            ui.label("Yöntem:");
                            ui.horizontal(|ui| {
                                let mut m = ed.entry.mode_override.unwrap_or(default_mode);
                                egui::ComboBox::from_id_source("emode")
                                    .selected_text(mode_name(m))
                                    .width(180.0)
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(&mut m, Mode::Paste, mode_name(Mode::Paste));
                                        ui.selectable_value(&mut m, Mode::Type, mode_name(Mode::Type));
                                    });
                                ed.entry.mode_override = Some(m);
                                let mut c = ed.entry.paste_combo.unwrap_or(PasteCombo::CtrlV);
                                egui::ComboBox::from_id_source("ecombo")
                                    .selected_text(combo_name(c))
                                    .width(170.0)
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(&mut c, PasteCombo::CtrlV, combo_name(PasteCombo::CtrlV));
                                        ui.selectable_value(&mut c, PasteCombo::CtrlShiftV, combo_name(PasteCombo::CtrlShiftV));
                                    });
                                ed.entry.paste_combo = Some(c);
                            });
                            ui.end_row();
                        });
                    ui.label("Metin:");
                    ui.add(
                        egui::TextEdit::multiline(&mut ed.entry.text)
                            .desired_rows(6)
                            .desired_width(470.0),
                    );
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Kaydet").clicked() {
                        apply_edit = Some((ed.entry.clone(), ed.is_new));
                    }
                    if ui.button("İptal").clicked() {
                        cancel = true;
                    }
                });
            });
            if cancel || !open {
                editing = None;
            }
        }
        self.editing = editing;

        // algılama sonucunu uygula
        let mut toast_msg: Option<String> = None;
        if let Some(out) = cap_out {
            if let Some(ed) = self.editing.as_mut() {
                if ed.capture {
                    match out {
                        CaptureOut::Escape => {
                            ed.capture = false;
                            toast_msg = Some("Kısayol algılama iptal edildi".into());
                        }
                        CaptureOut::Chord(s) => {
                            let old = ed.entry.trigger.clone();
                            ed.entry.trigger = s;
                            if let Some(msg) = chord_conflict(&self.cfg, &ed.entry) {
                                ed.entry.trigger = old;
                                toast_msg = Some(msg);
                            } else {
                                ed.capture = false;
                                toast_msg = Some(format!(
                                    "Kısayol algılandı: {}",
                                    ed.entry.trigger
                                ));
                            }
                        }
                        CaptureOut::Invalid(m) => {
                            toast_msg = Some(m);
                        }
                        CaptureOut::NoMods => {}
                    }
                }
            }
        }
        if let Some(m) = toast_msg {
            self.toast(m);
        }

        if let Some((entry, is_new)) = apply_edit {
            if let Some(msg) = chord_conflict(&self.cfg, &entry) {
                self.toast(msg);
            } else if entry.name.trim().is_empty() {
                self.toast("Ad boş olamaz");
            } else if is_new {
                let mut e = entry;
                if e.id.is_empty() {
                    e.id = new_id();
                }
                self.cfg.entries.push(e);
                self.persist();
                self.editing = None;
            } else {
                if let Some(i) = self.selected {
                    if let Some(t) = self.cfg.entries.get_mut(i) {
                        *t = entry;
                    }
                }
                self.persist();
                self.editing = None;
            }
        }
    }
}
