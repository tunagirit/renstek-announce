//! Ana ünitenin kendisi: zil programı, ses kütüphanesi, ses çalma ve zamanlayıcı.
//! Hem bu cihazdaki arayüz hem de ağ üzerinden gelen kumanda istekleri bunu kullanır.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use announce_core::api::{NextBell, Snapshot};
use announce_core::{Bell, BellInput, Schedule, Trigger};
use chrono::Local;
use uuid::Uuid;

use crate::audio::Audio;

pub const AUDIO_EXTS: [&str; 5] = ["mp3", "wav", "ogg", "flac", "m4a"];

/// Uygulamayla gelen zil sesleri (src-tauri/sounds/uret.py üretir).
const READY_SOUNDS: [(&str, &[u8]); 5] = [
    ("Okul zili.mp3", include_bytes!("../sounds/okul-zili.mp3")),
    ("Melodi.mp3", include_bytes!("../sounds/melodi.mp3")),
    ("Ding dong.mp3", include_bytes!("../sounds/ding-dong.mp3")),
    ("Çan.mp3", include_bytes!("../sounds/can.mp3")),
    ("Anons gongu.mp3", include_bytes!("../sounds/anons-gongu.mp3")),
];

/// Hazır sesleri kütüphaneye bir kez kopyalar: kullanıcı silerse geri gelmez, aynı adlı dosyası varsa ona dokunulmaz.
fn add_ready_sounds(data_dir: &Path, sounds_dir: &Path) -> std::io::Result<()> {
    let mark = data_dir.join("hazir-sesler.txt");
    if mark.exists() {
        return Ok(());
    }
    for (name, bytes) in READY_SOUNDS {
        let path = sounds_dir.join(name);
        if !path.exists() {
            fs::write(path, bytes)?;
        }
    }
    fs::write(mark, "Hazır zil sesleri eklendi. Bu dosya silinirse yeniden eklenir.\n")
}

pub type Res<T> = Result<T, String>;

pub struct Engine {
    schedule: Mutex<Schedule>,
    schedule_path: PathBuf,
    sounds_dir: PathBuf,
    audio: Audio,
}

impl Engine {
    pub fn open(data_dir: &Path) -> Res<Self> {
        fs::create_dir_all(data_dir).map_err(|e| e.to_string())?;
        let schedule_path = data_dir.join("schedule.json");
        let sounds_dir = data_dir.join("sounds");
        fs::create_dir_all(&sounds_dir).map_err(|e| e.to_string())?;
        if let Err(e) = add_ready_sounds(data_dir, &sounds_dir) {
            eprintln!("[announce] hazır sesler eklenemedi: {e}");
        }
        let schedule = Schedule::load(&schedule_path).unwrap_or_else(|e| {
            eprintln!("[announce] schedule.json okunamadı ({e}); yedeklenip sıfırlanıyor");
            let _ = fs::rename(&schedule_path, data_dir.join("schedule.bozuk.json"));
            Schedule::new()
        });
        Ok(Self {
            schedule: Mutex::new(schedule),
            schedule_path,
            sounds_dir,
            audio: Audio::spawn(),
        })
    }

    fn save(&self, s: &Schedule) -> Res<()> {
        s.save(&self.schedule_path).map_err(|e| e.to_string())
    }

    fn sound_path(&self, name: &str) -> Res<PathBuf> {
        let p = PathBuf::from(name);
        if name.is_empty() || p.components().count() != 1 || name.starts_with('.') {
            return Err("geçersiz dosya adı".into());
        }
        Ok(self.sounds_dir.join(p))
    }

    pub fn sounds(&self) -> Vec<String> {
        let mut out: Vec<String> = fs::read_dir(&self.sounds_dir)
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .filter(|e| e.path().is_file())
                    .filter_map(|e| e.file_name().into_string().ok())
                    .filter(|n| !n.starts_with('.'))
                    .collect()
            })
            .unwrap_or_default();
        out.sort_by_key(|s| s.to_lowercase());
        out
    }

    pub fn snapshot(&self) -> Snapshot {
        let schedule = self.schedule.lock().unwrap().clone();
        let now = Local::now().naive_local();
        let next = schedule.next_after(now).map(|(at, b)| NextBell {
            at: at.format("%Y-%m-%dT%H:%M:%S").to_string(),
            label: b.label.clone(),
            seconds: (at - now).num_seconds(),
        });
        Snapshot {
            sounds: self.sounds(),
            next,
            playing: self.audio.is_playing(),
            now: now.format("%Y-%m-%dT%H:%M:%S").to_string(),
            schedule,
        }
    }

    pub fn add_bell(&self, input: BellInput) -> Res<Bell> {
        let mut s = self.schedule.lock().unwrap();
        let b = s.add(input).map_err(|e| e.to_string())?;
        self.save(&s)?;
        Ok(b)
    }

    pub fn update_bell(&self, id: Uuid, input: BellInput) -> Res<Bell> {
        let mut s = self.schedule.lock().unwrap();
        let b = s.update(id, input).map_err(|e| e.to_string())?;
        self.save(&s)?;
        Ok(b)
    }

    pub fn toggle_bell(&self, id: Uuid, enabled: bool) -> Res<()> {
        let mut s = self.schedule.lock().unwrap();
        s.set_enabled(id, enabled).map_err(|e| e.to_string())?;
        self.save(&s)
    }

    pub fn delete_bell(&self, id: Uuid) -> Res<()> {
        let mut s = self.schedule.lock().unwrap();
        s.remove(id).map_err(|e| e.to_string())?;
        self.save(&s)
    }

    pub fn set_paused(&self, paused: bool) -> Res<()> {
        let mut s = self.schedule.lock().unwrap();
        s.paused = paused;
        self.save(&s)
    }

    pub fn set_volume(&self, volume: f32) -> Res<()> {
        let v = volume.clamp(0.0, 1.0);
        let mut s = self.schedule.lock().unwrap();
        s.volume = v;
        self.audio.set_volume(v);
        self.save(&s)
    }

    /// Ses dosyasını kütüphaneye yazar; çakışmada "(2)" ekler. Kaydedilen adı döner.
    pub fn store_sound(&self, original_name: &str, bytes: &[u8]) -> Res<String> {
        if bytes.is_empty() {
            return Err("dosya boş".into());
        }
        let clean = sanitize(original_name);
        let ext_ok = clean
            .rsplit_once('.')
            .map(|(_, e)| AUDIO_EXTS.contains(&e.to_lowercase().as_str()))
            .unwrap_or(false);
        if !ext_ok {
            return Err("desteklenen biçimler: MP3, WAV, OGG, FLAC, M4A".into());
        }
        let name = unique_name(&self.sounds_dir, &clean);
        fs::write(self.sounds_dir.join(&name), bytes).map_err(|e| e.to_string())?;
        Ok(name)
    }

    pub fn delete_sound(&self, name: &str) -> Res<()> {
        if self.schedule.lock().unwrap().sound_in_use(name) {
            return Err("Bu ses bir zilde kullanılıyor; önce o zilin sesini değiştirin.".into());
        }
        fs::remove_file(self.sound_path(name)?).map_err(|e| e.to_string())
    }

    pub fn play_sound(&self, name: &str) -> Res<()> {
        let path = self.sound_path(name)?;
        if !path.exists() {
            return Err(format!("ses dosyası bulunamadı: {name}"));
        }
        let volume = self.schedule.lock().unwrap().volume;
        self.audio.play(path, volume);
        Ok(())
    }

    pub fn stop_sound(&self) {
        self.audio.stop();
    }

    /// Zamanı gelen zilleri çalan döngüyü başlatır. `running` false olunca durur.
    /// `on_ring` zil çaldığında (Ok) ya da ses bulunamadığında (Err) çağrılır.
    pub fn spawn_scheduler<F>(self: &Arc<Self>, running: Arc<AtomicBool>, on_ring: F)
    where
        F: Fn(Result<&Bell, String>) + Send + 'static,
    {
        let engine = Arc::clone(self);
        thread::Builder::new()
            .name("announce-scheduler".into())
            .spawn(move || {
                let mut trigger = Trigger::new();
                while running.load(Ordering::Relaxed) {
                    let now = Local::now().naive_local();
                    let due: Vec<(Bell, f32)> = {
                        let s = engine.schedule.lock().unwrap();
                        trigger.poll(&s, now).into_iter().map(|b| (b.clone(), s.volume)).collect()
                    };
                    // Aynı dakikaya iki zil düştüyse ilki çalınır.
                    if let Some((bell, volume)) = due.into_iter().next() {
                        match engine.sound_path(&bell.sound) {
                            Ok(path) if path.exists() => {
                                engine.audio.play(path, volume);
                                on_ring(Ok(&bell));
                            }
                            _ => on_ring(Err(format!(
                                "{} çalınamadı: ses dosyası bulunamadı ({})",
                                bell.label, bell.sound
                            ))),
                        }
                    }
                    thread::sleep(Duration::from_millis(500));
                }
            })
            .expect("zamanlayıcı başlatılamadı");
    }
}

pub fn sanitize(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let cleaned: String = base
        .chars()
        .map(|c| if c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ' | '(' | ')') { c } else { '_' })
        .collect();
    let trimmed = cleaned.trim().trim_start_matches('.');
    if trimmed.is_empty() { "ses.mp3".into() } else { trimmed.chars().take(120).collect() }
}

fn unique_name(dir: &Path, name: &str) -> String {
    if !dir.join(name).exists() {
        return name.to_string();
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) => (s.to_string(), format!(".{e}")),
        None => (name.to_string(), String::new()),
    };
    (2..).map(|i| format!("{stem} ({i}){ext}")).find(|n| !dir.join(n).exists()).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_sounds_are_added_once_and_play() {
        let dir = std::env::temp_dir().join(format!("announce-{}", Uuid::new_v4()));
        let sounds = dir.join("sounds");
        fs::create_dir_all(&sounds).unwrap();
        fs::write(sounds.join("Melodi.mp3"), b"benim").unwrap();
        add_ready_sounds(&dir, &sounds).unwrap();
        assert_eq!(fs::read_dir(&sounds).unwrap().count(), 5);
        assert_eq!(fs::read(sounds.join("Melodi.mp3")).unwrap(), b"benim"); // kullanıcının dosyası korunur
        fs::remove_file(sounds.join("Çan.mp3")).unwrap();
        add_ready_sounds(&dir, &sounds).unwrap();
        assert!(!sounds.join("Çan.mp3").exists()); // silinen geri gelmez
        fs::remove_dir_all(&dir).unwrap();
        for (name, bytes) in READY_SOUNDS {
            assert_eq!(sanitize(name), name);
            let samples = rodio::Decoder::new(std::io::Cursor::new(bytes)).unwrap().count();
            assert!(samples > 44100 * 4, "{name}: {samples}");
        }
    }
}
