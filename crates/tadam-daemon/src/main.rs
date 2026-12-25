use std::collections::{HashMap, HashSet};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use log::{debug, error, info, warn};
use tadam_core::{
    Config, Mode, PasteCombo, Trigger, EV_ALT_L, EV_ALT_R, EV_CTRL_L, EV_CTRL_R, EV_META_L,
    EV_META_R, EV_SHIFT_L, EV_SHIFT_R, MOD_ALT, MOD_CTRL, MOD_META, MOD_SHIFT,
};
use tokio::sync::Notify;
use zbus::dbus_interface;

#[derive(Default, Clone)]
struct Status {
    devices: u32,
    entries: u32,
    last: String,
}

struct Shared {
    status: Mutex<Status>,
    reload: Notify,
}

impl Shared {
    fn update(&self, f: impl FnOnce(&mut Status)) {
        let mut s = self.status.lock().unwrap();
        f(&mut s);
    }
    fn status_text(&self) -> String {
        let s = self.status.lock().unwrap();
        format!(
            "evdev: {} cihaz | kısayol: {} | son: {}",
            s.devices, s.entries, s.last
        )
    }
}

struct DaemonSvc {
    shared: Arc<Shared>,
}

#[dbus_interface(name = "tr.md.tadam.Daemon")]
impl DaemonSvc {
    async fn reload(&self) {
        self.shared.reload.notify_one();
    }
    async fn status(&self) -> String {
        self.shared.status_text()
    }
}

/// Tetik anında kullanılacak hazır veri.
struct Fire {
    name: String,
    text: String,
    mode_override: Option<Mode>,
    paste_combo: PasteCombo,
    restore: bool,
}

struct Snapshot {
    map: HashMap<(u16, u16), Fire>, // (mods_bitfield, evdev_code) -> Fire
}

fn build_snapshot(cfg: &Config) -> Arc<Snapshot> {
    let mut map = HashMap::new();
    for e in &cfg.entries {
        let Some(t) = Trigger::parse(&e.trigger) else {
            warn!("geçersiz trigger atlandı: {} = {:?}", e.id, e.trigger);
            continue;
        };
        if t.evdev_is_paste_combo() {
            warn!(
                "Ctrl+V / Ctrl+Shift+V tetikleyicileri paste enjeksiyonuyla çakışır, atlanıyor: {}",
                e.id
            );
            continue;
        }
        let Some(code) = t.evdev_key() else {
            warn!("evdev kodu bulunamadı, atlandı: {} = {:?}", e.id, e.trigger);
            continue;
        };
        map.insert(
            (t.evdev_mods(), code),
            Fire {
                name: e.name.clone(),
                text: e.text.clone(),
                mode_override: e.mode_override,
                paste_combo: e.paste_combo.unwrap_or(PasteCombo::CtrlV),
                restore: cfg.settings.restore_clipboard,
            },
        );
    }
    Arc::new(Snapshot { map })
}

/// Kendi paste enjeksiyonumuzu tekrar tetiklememek için baskı penceresi.
struct Suppression {
    until: Instant,
    pending: HashSet<u16>, // beklenen bırakma kodları
}

impl Suppression {
    fn new() -> Self {
        Self {
            until: Instant::now() - Duration::from_secs(10),
            pending: HashSet::new(),
        }
    }
    fn active(&self) -> bool {
        Instant::now() < self.until || !self.pending.is_empty()
    }
}

struct DevState {
    path: PathBuf,
    name: String,
    dev: evdev::Device,
    pressed: HashSet<u16>,
    done: HashSet<u16>,
    dead: bool,
}

fn evdev_mods_from(pressed: &HashSet<u16>) -> u16 {
    let mut m = 0;
    if pressed.contains(&EV_CTRL_L) || pressed.contains(&EV_CTRL_R) {
        m |= MOD_CTRL;
    }
    if pressed.contains(&EV_ALT_L) || pressed.contains(&EV_ALT_R) {
        m |= MOD_ALT;
    }
    if pressed.contains(&EV_SHIFT_L) || pressed.contains(&EV_SHIFT_R) {
        m |= MOD_SHIFT;
    }
    if pressed.contains(&EV_META_L) || pressed.contains(&EV_META_R) {
        m |= MOD_META;
    }
    m
}

fn chord_codes_for(mods: u16, code: u16) -> Vec<u16> {
    let mut v = Vec::new();
    if mods & MOD_CTRL != 0 {
        v.push(EV_CTRL_L);
    }
    if mods & MOD_ALT != 0 {
        v.push(EV_ALT_L);
    }
    if mods & MOD_SHIFT != 0 {
        v.push(EV_SHIFT_L);
    }
    if mods & MOD_META != 0 {
        v.push(EV_META_L);
    }
    v.push(code);
    v
}

fn read_events(dev: &mut DevState) -> Vec<(u16, i32)> {
    let mut out = Vec::new();
    match dev.dev.fetch_events() {
        Ok(events) => {
            for ev in events {
                if let evdev::EventSummary::Key(_, key, value) = ev.destructure() {
                    out.push((key.0, value));
                }
            }
        }
        Err(e) if matches!(e.raw_os_error(), Some(libc::ENODEV)) => dev.dead = true,
        Err(e) if matches!(e.raw_os_error(), Some(libc::EAGAIN)) => {}
        Err(e) => {
            debug!("{} okuma uyarısı: {}", dev.name, e);
        }
    }
    out
}

fn open_device(path: &Path) -> Option<DevState> {
    let dev = match evdev::Device::open(path) {
        Ok(d) => d,
        Err(e) => {
            debug!("{} açılamadı: {}", path.display(), e);
            return None;
        }
    };
    if dev.set_nonblocking(true).is_err() {
        return None;
    }
    let name = dev.name().unwrap_or("?").to_string();
    Some(DevState {
        path: path.into(),
        name,
        dev,
        pressed: HashSet::new(),
        done: HashSet::new(),
        dead: false,
    })
}

fn scan_devices() -> Vec<DevState> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir("/dev/input").ok().into_iter().flatten() {
        let Ok(entry) = entry else { continue };
        let path = entry.path();
        if path.file_name().is_some_and(|f| {
            let f = f.to_string_lossy();
            f.starts_with("event")
        }) {
            out.extend(open_device(&path));
        }
    }
    out
}

fn process_key(
    dev: &mut DevState,
    code: u16,
    value: i32,
    snap: &Snapshot,
    sup: &Arc<Mutex<Suppression>>,
    shared: &Arc<Shared>,
) {
    if value == 2 {
        return; // tekrar (autorepeat) yok sayılır
    }
    if value == 1 {
        let sup_m = sup.lock().unwrap();
        if !sup_m.active() {
            drop(sup_m);
            dev.pressed.insert(code);
            dev.done.remove(&code);
            if dev.done.contains(&code) {
                return;
            }
            let mods = evdev_mods_from(&dev.pressed);
            if let Some(f) = snap.map.get(&(mods, code)) {
                let fire = Fire {
                    name: f.name.clone(),
                    text: f.text.clone(),
                    mode_override: f.mode_override,
                    paste_combo: f.paste_combo,
                    restore: f.restore,
                };
                dev.done.insert(code);
                let codes = chord_codes_for(mods, code);
                let mut sup_m = sup.lock().unwrap();
                sup_m.until = Instant::now() + Duration::from_millis(350);
                sup_m.pending.extend(codes);
                drop(sup_m);
                shared.update(|s| {
                    s.last = format!("{} (evdev)", fire.name);
                });
                info!("tetiklendi: {}", fire.name);
                std::thread::spawn(move || {
                    if std::env::var_os("TADAM_DRYRUN").is_some() {
                        info!("dry-run: enjeksiyon atlandı ({})", fire.name);
                        return;
                    }
                    let mode = fire.mode_override.unwrap_or(Mode::Paste);
                    if let Err(e) = tadam_inject::inject_text(
                        &fire.text,
                        mode,
                        fire.paste_combo,
                        fire.restore,
                    ) {
                        error!("enjeksiyon başarısız ({}): {}", fire.name, e);
                    }
                });
            }
        } else {
            dev.pressed.insert(code);
            dev.done.insert(code);
        }
    } else {
        dev.pressed.remove(&code);
        dev.done.clear();
        let mut sup_m = sup.lock().unwrap();
        if sup_m.pending.remove(&code) && sup_m.pending.is_empty() {
            sup_m.until = Instant::now() - Duration::from_secs(1);
        }
    }
}

fn spawn_hotkey_thread(snapshot: Arc<RwLock<Arc<Snapshot>>>, shared: Arc<Shared>) {
    let sup = Arc::new(Mutex::new(Suppression::new()));
    std::thread::spawn(move || {
        let mut devs: Vec<DevState> = Vec::new();
        let mut last_scan = Instant::now();
        loop {
            let snap = snapshot.read().unwrap().clone();
            shared.update(|s| {
                s.entries = snap.map.len() as u32;
                s.devices = devs.iter().filter(|d| !d.dead).count() as u32;
            });
            if last_scan.elapsed() >= Duration::from_secs(2) {
                last_scan = Instant::now();
                let existing: HashSet<PathBuf> =
                    devs.iter().map(|d| d.path.clone()).collect();
                let mut new_devs = scan_devices();
                new_devs.retain(|d| !existing.contains(&d.path));
                for d in new_devs {
                    info!("klavye izleniyor: {} ({})", d.name, d.path.display());
                    devs.push(d);
                }
            }
            devs.retain(|d| {
                if d.dead {
                    info!("cihaz gitti: {} ({})", d.name, d.path.display());
                }
                !d.dead
            });
            for d in &mut devs {
                for (code, value) in read_events(d) {
                    process_key(d, code, value, &snap, &sup, &shared);
                }
            }
            std::thread::sleep(Duration::from_millis(8));
        }
    });
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .format_timestamp_secs()
        .init();
    if let Err(e) = run() {
        error!("{e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    std::fs::create_dir_all(tadam_core::cache_dir()).map_err(|e| e.to_string())?;
    let lock_file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(tadam_core::daemon_lock_path())
        .map_err(|e| format!("kilit dosyası açılamadı: {e}"))?;
    let rc = unsafe { libc::flock(lock_file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc != 0 {
        info!("tadam-daemon zaten çalışıyor, çıkılıyor");
        return Ok(());
    }

    let cfg = tadam_core::load_or_init();
    let rt = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
    rt.block_on(async_main(cfg))
}

fn spawn_watcher(tx: tokio::sync::mpsc::Sender<()>) {
    std::thread::spawn(move || {
        use notify::{RecursiveMode, Watcher, recommended_watcher};
        let (txn, rxn) = std::sync::mpsc::channel();
        let mut watcher = match recommended_watcher(txn) {
            Ok(w) => w,
            Err(e) => {
                warn!("config izleyici başlatılamadı: {e}");
                return;
            }
        };
        let dir = tadam_core::config_dir();
        let _ = std::fs::create_dir_all(&dir);
        if let Err(e) = watcher.watch(Path::new(&dir), RecursiveMode::NonRecursive) {
            warn!("watch başarısız: {e}");
        }
        loop {
            match rxn.recv() {
                Ok(_) => loop {
                    match rxn.recv_timeout(Duration::from_millis(400)) {
                        Ok(_) => continue,
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => break,
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                    }
                },
                Err(_) => continue,
            }
            if tx.blocking_send(()).is_err() {
                return;
            }
        }
    });
}

async fn async_main(cfg: Config) -> Result<(), String> {
    let shared = Arc::new(Shared {
        status: Mutex::new(Status::default()),
        reload: Notify::new(),
    });

    let svc = DaemonSvc {
        shared: shared.clone(),
    };
    let _conn = zbus::ConnectionBuilder::session()
        .map_err(|e| e.to_string())?
        .name("tr.md.tadam")
        .map_err(|e| e.to_string())?
        .serve_at("/tr/md/tadam", svc)
        .map_err(|e| e.to_string())?
        .build()
        .await
        .map_err(|e| e.to_string())?;
    info!("D-Bus servisi hazır: tr.md.tadam");

    let snapshot: Arc<RwLock<Arc<Snapshot>>> = Arc::new(RwLock::new(build_snapshot(&cfg)));
    shared.update(|s| {
        s.entries = snapshot.read().unwrap().map.len() as u32;
    });

    spawn_hotkey_thread(snapshot.clone(), shared.clone());

    let (ctx, mut crx) = tokio::sync::mpsc::channel::<()>(8);
    spawn_watcher(ctx);

    info!("tadam-daemon çalışıyor (evdev + ydotool)");
    loop {
        tokio::select! {
            _ = crx.recv() => {}
            _ = shared.reload.notified() => {}
        }
        let cfg = tadam_core::load_or_init();
        let n = build_snapshot(&cfg).map.len();
        *snapshot.write().unwrap() = build_snapshot(&cfg);
        info!("config yeniden yüklendi ({n} kısayol)");
    }
}
