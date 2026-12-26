//! Renstek Announce — Tauri uygulama katmanı.
//!
//! İki çalışma modu vardır (ilk açılışta seçilir, sonra Ayarlar'dan değiştirilebilir):
//!
//! - **Ana ünite**: Hoparlöre bağlı cihaz. Zil programını tutar, zamanı gelince çalar,
//!   yerel ağda PIN korumalı bir sunucu açar (bkz. `server.rs`).
//! - **Uzaktan kumanda**: Ağdaki bir ana üniteye bağlanır; aynı arayüzle onun
//!   zillerini, seslerini ve ayarlarını yönetir (bkz. `remote.rs`). Kendisi zil çalmaz.
//!
//! Arayüz her iki modda aynı komutları çağırır; komutlar o anki moda göre ya yerel
//! motora ya da ağ üzerinden ana üniteye yönlendirilir.

mod audio;
mod config;
mod engine;
mod remote;
mod server;
mod update;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use announce_core::api::{new_key, Snapshot};
use announce_core::{Bell, BellInput};
use chrono::Local;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_fs::FsExt;
use uuid::Uuid;

use config::{AppConfig, Mode, RemoteTarget};
use engine::{Engine, Res, AUDIO_EXTS};
use remote::{FoundUnit, RemoteClient};
use server::{ServerHandle, Shared, VERSION};

// ------------------------------------------------------------------ çalışma zamanı

/// Ana ünite modunda çalışan parçalar. Düşürülünce (mod değişince) hepsi durur.
struct MainRuntime {
    engine: Arc<Engine>,
    running: Arc<AtomicBool>,
    server: Option<ServerHandle>,
    server_error: Option<String>,
}

impl Drop for MainRuntime {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
        self.engine.stop_sound();
        if let Some(s) = &self.server {
            s.stop();
        }
    }
}

enum Backend {
    Unset,
    Main(MainRuntime),
    Remote(RemoteClient),
}

/// Komutların üzerinde çalıştığı hedef (kilit dışına kopyalanabilir).
#[derive(Clone)]
enum Target {
    Main(Arc<Engine>),
    Remote(RemoteClient),
}

impl Target {
    fn snapshot(&self) -> Res<Snapshot> {
        match self {
            Target::Main(e) => Ok(e.snapshot()),
            Target::Remote(c) => c.snapshot(),
        }
    }
    fn add_bell(&self, i: BellInput) -> Res<Bell> {
        match self {
            Target::Main(e) => e.add_bell(i),
            Target::Remote(c) => c.add_bell(i),
        }
    }
    fn update_bell(&self, id: Uuid, i: BellInput) -> Res<Bell> {
        match self {
            Target::Main(e) => e.update_bell(id, i),
            Target::Remote(c) => c.update_bell(id, i),
        }
    }
    fn toggle_bell(&self, id: Uuid, on: bool) -> Res<()> {
        match self {
            Target::Main(e) => e.toggle_bell(id, on),
            Target::Remote(c) => c.toggle_bell(id, on),
        }
    }
    fn delete_bell(&self, id: Uuid) -> Res<()> {
        match self {
            Target::Main(e) => e.delete_bell(id),
            Target::Remote(c) => c.delete_bell(id),
        }
    }
    fn set_paused(&self, p: bool) -> Res<()> {
        match self {
            Target::Main(e) => e.set_paused(p),
            Target::Remote(c) => c.set_paused(p),
        }
    }
    fn set_volume(&self, v: f32) -> Res<()> {
        match self {
            Target::Main(e) => e.set_volume(v),
            Target::Remote(c) => c.set_volume(v),
        }
    }
    fn play_sound(&self, n: &str) -> Res<()> {
        match self {
            Target::Main(e) => e.play_sound(n),
            Target::Remote(c) => c.play_sound(n),
        }
    }
    fn stop_sound(&self) -> Res<()> {
        match self {
            Target::Main(e) => {
                e.stop_sound();
                Ok(())
            }
            Target::Remote(c) => c.stop_sound(),
        }
    }
    fn store_sound(&self, name: &str, bytes: &[u8]) -> Res<String> {
        match self {
            Target::Main(e) => e.store_sound(name, bytes),
            Target::Remote(c) => c.upload_sound(name, bytes),
        }
    }
    fn delete_sound(&self, n: &str) -> Res<()> {
        match self {
            Target::Main(e) => e.delete_sound(n),
            Target::Remote(c) => c.delete_sound(n),
        }
    }
}

struct AppCtx {
    data_dir: PathBuf,
    config: Mutex<AppConfig>,
    backend: RwLock<Backend>,
    shared: Arc<Shared>,
}

impl AppCtx {
    fn config_path(&self) -> PathBuf {
        self.data_dir.join("config.json")
    }

    fn target(&self) -> Res<Target> {
        match &*self.backend.read().unwrap() {
            Backend::Unset => Err("Önce çalışma modunu seçin.".into()),
            Backend::Main(rt) => Ok(Target::Main(Arc::clone(&rt.engine))),
            Backend::Remote(c) => Ok(Target::Remote(c.clone())),
        }
    }

    /// Yapılandırmaya göre arka ucu (yeniden) kurar.
    fn apply(&self, app: &AppHandle) -> Res<()> {
        let cfg = self.config.lock().unwrap().clone();
        // Önce eskisini kapat (port serbest kalsın).
        *self.backend.write().unwrap() = Backend::Unset;

        let backend = match cfg.mode {
            None => Backend::Unset,
            Some(Mode::Remote) => match &cfg.remote {
                Some(t) => Backend::Remote(RemoteClient::new(&t.host, t.port, &t.key)),
                None => Backend::Unset,
            },
            Some(Mode::Main) => {
                let engine = Arc::new(Engine::open(&self.data_dir)?);
                let running = Arc::new(AtomicBool::new(true));
                let handle = app.clone();
                engine.spawn_scheduler(Arc::clone(&running), move |r| match r {
                    Ok(bell) => {
                        let _ = handle.emit("bell-rang", bell);
                    }
                    Err(msg) => {
                        let _ = handle.emit("bell-error", msg);
                    }
                });
                let (server, server_error) =
                    match server::start(Arc::clone(&engine), Arc::clone(&self.shared), cfg.port) {
                        Ok(s) => (Some(s), None),
                        Err(e) => {
                            eprintln!("[announce] uzaktan kontrol sunucusu açılamadı: {e}");
                            (None, Some(e))
                        }
                    };
                Backend::Main(MainRuntime { engine, running, server, server_error })
            }
        };
        *self.backend.write().unwrap() = backend;
        Ok(())
    }
}

/// Engelleyici işleri (ağ, disk) arayüzü dondurmadan çalıştırır.
async fn blocking<T, F>(f: F) -> Res<T>
where
    T: Send + 'static,
    F: FnOnce() -> Res<T> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

async fn on_target<T, F>(ctx: &AppCtx, f: F) -> Res<T>
where
    T: Send + 'static,
    F: FnOnce(Target) -> Res<T> + Send + 'static,
{
    let t = ctx.target()?;
    blocking(move || f(t)).await
}

// ------------------------------------------------------------------ mod / kurulum komutları

#[derive(Serialize)]
struct MainInfo {
    ips: Vec<String>,
    port: u16,
    key: String,
    server_error: Option<String>,
}

#[derive(Serialize)]
struct RemoteInfo {
    host: String,
    port: u16,
    name: String,
}

#[derive(Serialize)]
struct AppInfo {
    mode: Option<Mode>,
    version: &'static str,
    device_name: String,
    platform: &'static str,
    update: update::Method,
    main: Option<MainInfo>,
    remote: Option<RemoteInfo>,
}

fn app_info(ctx: &AppCtx) -> AppInfo {
    let cfg = ctx.config.lock().unwrap().clone();
    let main = match &*ctx.backend.read().unwrap() {
        Backend::Main(rt) => Some(MainInfo {
            ips: remote::primary_ip().map(|ip| vec![ip.to_string()]).unwrap_or_default(),
            port: cfg.port,
            key: cfg.key.clone(),
            server_error: rt.server_error.clone(),
        }),
        _ => None,
    };
    let remote = match (cfg.mode, &cfg.remote) {
        (Some(Mode::Remote), Some(t)) => {
            Some(RemoteInfo { host: t.host.clone(), port: t.port, name: t.name.clone() })
        }
        _ => None,
    };
    AppInfo {
        mode: cfg.mode,
        version: VERSION,
        device_name: cfg.device_name,
        platform: std::env::consts::OS,
        update: update::method(),
        main,
        remote,
    }
}

#[tauri::command]
fn get_app_info(ctx: State<'_, AppCtx>) -> AppInfo {
    app_info(&ctx)
}

#[tauri::command]
async fn discover_units() -> Res<Vec<FoundUnit>> {
    blocking(|| Ok(remote::discover(Duration::from_millis(1800)))).await
}

#[derive(Deserialize)]
struct RemoteInput {
    host: String,
    port: Option<u16>,
    key: String,
}

/// Ana üniteye bağlanmayı dener; başarılıysa ünitenin adını döner.
#[tauri::command]
async fn test_remote(target: RemoteInput) -> Res<String> {
    blocking(move || {
        let port = target.port.unwrap_or(announce_core::api::DEFAULT_PORT);
        let c = RemoteClient::new(&target.host, port, &target.key);
        let info = c.info()?;
        c.snapshot()?; // PIN doğru mu?
        Ok(info.name)
    })
    .await
}

#[tauri::command]
async fn set_mode(
    app: AppHandle,
    ctx: State<'_, AppCtx>,
    mode: Option<Mode>,
    target: Option<RemoteInput>,
) -> Res<AppInfo> {
    let remote = match (mode, target) {
        (Some(Mode::Remote), Some(t)) => {
            let port = t.port.unwrap_or(announce_core::api::DEFAULT_PORT);
            let (host, key) = (t.host.trim().to_string(), t.key.trim().to_string());
            let probe = RemoteClient::new(&host, port, &key);
            let name = blocking(move || {
                let info = probe.info()?;
                probe.snapshot()?;
                Ok(info.name)
            })
            .await?;
            Some(RemoteTarget { host, port, key, name })
        }
        (Some(Mode::Remote), None) => return Err("Ana ünite bilgileri eksik.".into()),
        _ => None,
    };
    {
        let mut cfg = ctx.config.lock().unwrap();
        cfg.mode = mode;
        if let Some(r) = remote {
            cfg.remote = Some(r);
        }
        cfg.save(&ctx.config_path())?;
    }
    ctx.apply(&app)?;
    Ok(app_info(&ctx))
}

#[tauri::command]
fn regen_key(ctx: State<'_, AppCtx>) -> Res<String> {
    let key = new_key();
    let mut cfg = ctx.config.lock().unwrap();
    cfg.key = key.clone();
    cfg.save(&ctx.config_path())?;
    *ctx.shared.key.write().unwrap() = key.clone();
    Ok(key)
}

#[tauri::command]
fn set_device_name(ctx: State<'_, AppCtx>, name: String) -> Res<()> {
    let name = name.trim().chars().take(60).collect::<String>();
    if name.is_empty() {
        return Err("Ad boş olamaz.".into());
    }
    let mut cfg = ctx.config.lock().unwrap();
    cfg.device_name = name.clone();
    cfg.save(&ctx.config_path())?;
    *ctx.shared.name.write().unwrap() = name;
    Ok(())
}

// ------------------------------------------------------------------ güncelleme

/// Yeni sürüm varsa numarası; güncellemeyi Launcher yapıyorsa hep `None`.
#[tauri::command]
async fn update_check() -> Res<Option<String>> {
    blocking(update::check).await
}

/// İndirir, doğrular, kurar ve uygulamayı yeniden açar (ya da indirme sayfasını açar).
#[tauri::command]
async fn update_install(app: AppHandle) -> Res<()> {
    static BUSY: Mutex<()> = Mutex::new(());
    blocking(move || {
        let _one = BUSY.try_lock().map_err(|_| "Güncelleme zaten sürüyor.")?;
        update::install(&app)
    })
    .await
}

// ------------------------------------------------------------------ zil komutları

#[tauri::command]
async fn get_state(ctx: State<'_, AppCtx>) -> Res<Snapshot> {
    on_target(&ctx, |t| t.snapshot()).await
}

#[tauri::command]
async fn add_bell(ctx: State<'_, AppCtx>, input: BellInput) -> Res<Bell> {
    on_target(&ctx, move |t| t.add_bell(input)).await
}

#[tauri::command]
async fn update_bell(ctx: State<'_, AppCtx>, id: Uuid, input: BellInput) -> Res<Bell> {
    on_target(&ctx, move |t| t.update_bell(id, input)).await
}

#[tauri::command]
async fn toggle_bell(ctx: State<'_, AppCtx>, id: Uuid, enabled: bool) -> Res<()> {
    on_target(&ctx, move |t| t.toggle_bell(id, enabled)).await
}

#[tauri::command]
async fn delete_bell(ctx: State<'_, AppCtx>, id: Uuid) -> Res<()> {
    on_target(&ctx, move |t| t.delete_bell(id)).await
}

#[tauri::command]
async fn set_paused(ctx: State<'_, AppCtx>, paused: bool) -> Res<()> {
    on_target(&ctx, move |t| t.set_paused(paused)).await
}

#[tauri::command]
async fn set_volume(ctx: State<'_, AppCtx>, volume: f32) -> Res<()> {
    on_target(&ctx, move |t| t.set_volume(volume)).await
}

#[tauri::command]
async fn play_sound(ctx: State<'_, AppCtx>, name: String) -> Res<()> {
    on_target(&ctx, move |t| t.play_sound(&name)).await
}

#[tauri::command]
async fn stop_sound(ctx: State<'_, AppCtx>) -> Res<()> {
    on_target(&ctx, |t| t.stop_sound()).await
}

#[tauri::command]
async fn delete_sound(ctx: State<'_, AppCtx>, name: String) -> Res<()> {
    on_target(&ctx, move |t| t.delete_sound(&name)).await
}

/// Bu cihazdan dosya seçtirir ve ana ünitenin kütüphanesine ekler
/// (kumanda modunda ağ üzerinden yükler). Seçilmezse `None`.
#[tauri::command]
async fn import_sound(app: AppHandle, ctx: State<'_, AppCtx>) -> Res<Option<String>> {
    let target = ctx.target()?;
    let picked = app
        .dialog()
        .file()
        .set_title("Zil / anons sesi seç")
        .add_filter("Ses dosyaları", &AUDIO_EXTS)
        .blocking_pick_file();
    let Some(picked) = picked else { return Ok(None) };

    // Android'de seçilen dosya content:// adresi olabilir; fs eklentisi ikisini de okur.
    let bytes = app.fs().read(picked.clone()).map_err(|e| format!("dosya okunamadı: {e}"))?;
    let original = picked
        .as_path()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .map(str::to_string)
        .unwrap_or_else(|| format!("ses-{}.mp3", Local::now().format("%Y%m%d-%H%M%S")));

    blocking(move || target.store_sound(&original, &bytes).map(Some)).await
}

// ------------------------------------------------------------------ masaüstü tepsisi

#[cfg(desktop)]
fn setup_tray(app: &tauri::App) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let show = MenuItem::with_id(app, "show", "Göster", true, None::<&str>)?;
    let stop = MenuItem::with_id(app, "stop", "Sesi durdur", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Çıkış", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &stop, &quit])?;

    let mut builder = TrayIconBuilder::with_id("main")
        .tooltip("Renstek Announce")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => show_main(app),
            "stop" => {
                if let Ok(t) = app.state::<AppCtx>().target() {
                    std::thread::spawn(move || {
                        let _ = t.stop_sound();
                    });
                }
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                show_main(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

#[cfg(desktop)]
fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            let cfg = AppConfig::load(&data_dir.join("config.json"));
            // PIN ve ad ilk açılışta üretilir; kalıcı olsun diye hemen kaydet.
            let _ = cfg.save(&data_dir.join("config.json"));

            let shared = Arc::new(Shared {
                key: RwLock::new(cfg.key.clone()),
                name: RwLock::new(cfg.device_name.clone()),
            });
            app.manage(AppCtx {
                data_dir,
                config: Mutex::new(cfg),
                backend: RwLock::new(Backend::Unset),
                shared,
            });

            let ctx = app.state::<AppCtx>();
            if let Err(e) = ctx.apply(app.handle()) {
                eprintln!("[announce] başlatılamadı: {e}");
            }

            #[cfg(desktop)]
            setup_tray(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            // Ana ünite modunda kapat tuşu uygulamayı sonlandırmasın; tepsiye insin
            // (ziller çalmaya devam etsin). Kumanda modunda normal kapanır.
            #[cfg(desktop)]
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let is_main = matches!(
                    window.app_handle().state::<AppCtx>().config.lock().unwrap().mode,
                    Some(Mode::Main)
                );
                if is_main {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
            #[cfg(mobile)]
            let _ = (window, event);
        })
        .invoke_handler(tauri::generate_handler![
            get_app_info,
            discover_units,
            test_remote,
            set_mode,
            regen_key,
            set_device_name,
            get_state,
            add_bell,
            update_bell,
            toggle_bell,
            delete_bell,
            set_paused,
            set_volume,
            import_sound,
            delete_sound,
            play_sound,
            stop_sound,
            update_check,
            update_install,
        ])
        .run(tauri::generate_context!())
        .expect("Renstek Announce başlatılamadı");
}
