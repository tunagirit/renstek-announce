//! Renstek Announce — Tauri uygulama katmanı.
//!
//! - Zil programı `announce-core` içinde tutulur ve `schedule.json` olarak kaydedilir.
//! - Ses dosyaları içe aktarılırken uygulamanın kendi klasörüne kopyalanır
//!   (`sounds/`), böylece orijinal dosya silinse ya da taşınsa da zil çalmaya devam eder.
//! - Arka planda bir thread her yarım saniyede bir saati kontrol eder ve zamanı
//!   gelen zili çalar.
//! - Masaüstünde pencere kapatılınca uygulama kapanmaz, sistem tepsisine iner
//!   (zil çalmaya devam etsin diye). Tamamen kapatmak için tepsi menüsü → Çıkış.

mod audio;

use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use announce_core::{Bell, BellInput, Schedule, Trigger};
use chrono::Local;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_fs::FsExt;
use uuid::Uuid;

use audio::Audio;

const AUDIO_EXTS: [&str; 5] = ["mp3", "wav", "ogg", "flac", "m4a"];

struct AppState {
    schedule: Mutex<Schedule>,
    schedule_path: PathBuf,
    sounds_dir: PathBuf,
    audio: Audio,
}

impl AppState {
    fn save(&self, s: &Schedule) -> Result<(), String> {
        s.save(&self.schedule_path).map_err(|e| e.to_string())
    }

    fn sound_path(&self, name: &str) -> Result<PathBuf, String> {
        // Yalnızca ses klasöründeki dosya adlarına izin ver (../ vb. engelle).
        let clean = PathBuf::from(name);
        if clean.components().count() != 1 || name.is_empty() {
            return Err("geçersiz dosya adı".into());
        }
        Ok(self.sounds_dir.join(clean))
    }

    fn list_sounds(&self) -> Vec<String> {
        let mut out: Vec<String> = fs::read_dir(&self.sounds_dir)
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .filter(|e| e.path().is_file())
                    .filter_map(|e| e.file_name().into_string().ok())
                    .collect()
            })
            .unwrap_or_default();
        out.sort_by_key(|s| s.to_lowercase());
        out
    }
}

#[derive(Serialize)]
struct NextBell {
    at: String,
    label: String,
    seconds: i64,
}

#[derive(Serialize)]
struct Snapshot {
    schedule: Schedule,
    sounds: Vec<String>,
    next: Option<NextBell>,
    playing: bool,
    now: String,
}

fn snapshot(state: &AppState) -> Snapshot {
    let schedule = state.schedule.lock().unwrap().clone();
    let now = Local::now().naive_local();
    let next = schedule.next_after(now).map(|(at, b)| NextBell {
        at: at.format("%Y-%m-%dT%H:%M:%S").to_string(),
        label: b.label.clone(),
        seconds: (at - now).num_seconds(),
    });
    Snapshot {
        sounds: state.list_sounds(),
        next,
        playing: state.audio.is_playing(),
        now: now.format("%Y-%m-%dT%H:%M:%S").to_string(),
        schedule,
    }
}

// ---------------------------------------------------------------- komutlar

#[tauri::command]
fn get_state(state: State<'_, AppState>) -> Snapshot {
    snapshot(&state)
}

#[tauri::command]
fn add_bell(state: State<'_, AppState>, input: BellInput) -> Result<Bell, String> {
    let mut s = state.schedule.lock().unwrap();
    let bell = s.add(input).map_err(|e| e.to_string())?;
    state.save(&s)?;
    Ok(bell)
}

#[tauri::command]
fn update_bell(state: State<'_, AppState>, id: Uuid, input: BellInput) -> Result<Bell, String> {
    let mut s = state.schedule.lock().unwrap();
    let bell = s.update(id, input).map_err(|e| e.to_string())?;
    state.save(&s)?;
    Ok(bell)
}

#[tauri::command]
fn toggle_bell(state: State<'_, AppState>, id: Uuid, enabled: bool) -> Result<(), String> {
    let mut s = state.schedule.lock().unwrap();
    s.set_enabled(id, enabled).map_err(|e| e.to_string())?;
    state.save(&s)
}

#[tauri::command]
fn delete_bell(state: State<'_, AppState>, id: Uuid) -> Result<(), String> {
    let mut s = state.schedule.lock().unwrap();
    s.remove(id).map_err(|e| e.to_string())?;
    state.save(&s)
}

#[tauri::command]
fn set_paused(state: State<'_, AppState>, paused: bool) -> Result<(), String> {
    let mut s = state.schedule.lock().unwrap();
    s.paused = paused;
    state.save(&s)
}

#[tauri::command]
fn set_volume(state: State<'_, AppState>, volume: f32) -> Result<(), String> {
    let v = volume.clamp(0.0, 1.0);
    let mut s = state.schedule.lock().unwrap();
    s.volume = v;
    state.audio.set_volume(v);
    state.save(&s)
}

/// Dosya seçtirip ses kütüphanesine kopyalar. Seçilmezse `None` döner.
#[tauri::command]
async fn import_sound(app: AppHandle, state: State<'_, AppState>) -> Result<Option<String>, String> {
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

    let name = unique_name(&state.sounds_dir, &sanitize(&original));
    fs::create_dir_all(&state.sounds_dir).map_err(|e| e.to_string())?;
    fs::write(state.sounds_dir.join(&name), bytes).map_err(|e| e.to_string())?;
    Ok(Some(name))
}

#[tauri::command]
fn delete_sound(state: State<'_, AppState>, name: String) -> Result<(), String> {
    if state.schedule.lock().unwrap().sound_in_use(&name) {
        return Err("Bu ses bir zilde kullanılıyor; önce o zilin sesini değiştirin.".into());
    }
    fs::remove_file(state.sound_path(&name)?).map_err(|e| e.to_string())
}

#[tauri::command]
fn play_sound(state: State<'_, AppState>, name: String) -> Result<(), String> {
    let path = state.sound_path(&name)?;
    if !path.exists() {
        return Err(format!("ses dosyası bulunamadı: {name}"));
    }
    let volume = state.schedule.lock().unwrap().volume;
    state.audio.play(path, volume);
    Ok(())
}

#[tauri::command]
fn stop_sound(state: State<'_, AppState>) {
    state.audio.stop();
}

// ---------------------------------------------------------------- yardımcılar

fn sanitize(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') { c } else { '_' })
        .collect();
    let trimmed = cleaned.trim().trim_start_matches('.');
    if trimmed.is_empty() { "ses.mp3".into() } else { trimmed.into() }
}

fn unique_name(dir: &std::path::Path, name: &str) -> String {
    if !dir.join(name).exists() {
        return name.to_string();
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) => (s.to_string(), format!(".{e}")),
        None => (name.to_string(), String::new()),
    };
    (2..)
        .map(|i| format!("{stem} ({i}){ext}"))
        .find(|n| !dir.join(n).exists())
        .unwrap()
}

/// Zamanı gelen zilleri çalan arka plan döngüsü.
fn spawn_scheduler(app: AppHandle) {
    thread::Builder::new()
        .name("announce-scheduler".into())
        .spawn(move || {
            let mut trigger = Trigger::new();
            loop {
                let state = app.state::<AppState>();
                let now = Local::now().naive_local();
                let due: Vec<(Bell, f32)> = {
                    let s = state.schedule.lock().unwrap();
                    trigger
                        .poll(&s, now)
                        .into_iter()
                        .map(|b| (b.clone(), s.volume))
                        .collect()
                };
                // Aynı dakikaya iki zil düştüyse ilki çalınır.
                if let Some((bell, volume)) = due.into_iter().next() {
                    match state.sound_path(&bell.sound) {
                        Ok(path) if path.exists() => {
                            state.audio.play(path, volume);
                            let _ = app.emit("bell-rang", &bell);
                        }
                        _ => {
                            let _ = app.emit(
                                "bell-error",
                                format!("{} çalınamadı: ses dosyası bulunamadı ({})", bell.label, bell.sound),
                            );
                        }
                    }
                }
                thread::sleep(Duration::from_millis(500));
            }
        })
        .expect("zamanlayıcı başlatılamadı");
}

#[cfg(desktop)]
fn setup_tray(app: &tauri::App) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let show = MenuItem::with_id(app, "show", "Göster", true, None::<&str>)?;
    let stop = MenuItem::with_id(app, "stop", "Sesi durdur", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Çıkış (ziller çalmaz)", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &stop, &quit])?;

    let mut builder = TrayIconBuilder::with_id("main")
        .tooltip("Renstek Announce")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => show_main(app),
            "stop" => app.state::<AppState>().audio.stop(),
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
            fs::create_dir_all(&data_dir)?;
            let schedule_path = data_dir.join("schedule.json");
            let sounds_dir = data_dir.join("sounds");
            fs::create_dir_all(&sounds_dir)?;

            let schedule = Schedule::load(&schedule_path).unwrap_or_else(|e| {
                // Bozuk ayar dosyasını kenara al, boş programla devam et.
                eprintln!("[announce] schedule.json okunamadı ({e}); yedeklenip sıfırlanıyor");
                let _ = fs::rename(&schedule_path, data_dir.join("schedule.bozuk.json"));
                Schedule::new()
            });

            app.manage(AppState {
                schedule: Mutex::new(schedule),
                schedule_path,
                sounds_dir,
                audio: Audio::spawn(),
            });

            #[cfg(desktop)]
            setup_tray(app)?;

            spawn_scheduler(app.handle().clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            // Masaüstünde kapat tuşu uygulamayı sonlandırmasın; tepsiye insin.
            #[cfg(desktop)]
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
            #[cfg(mobile)]
            let _ = (window, event);
        })
        .invoke_handler(tauri::generate_handler![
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
        ])
        .run(tauri::generate_context!())
        .expect("Renstek Announce başlatılamadı");
}
