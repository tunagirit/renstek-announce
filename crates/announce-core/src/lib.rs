//! Renstek Announce çekirdeği.
//!
//! Bu crate platformdan ve arayüzden bağımsızdır: zil kayıtlarını (saat, günler,
//! çalınacak ses dosyası), JSON olarak kaydetmeyi ve "şu an hangi zil çalmalı?"
//! sorusunun cevabını içerir. Ses çalma ve arayüz `src-tauri` tarafındadır.

pub mod api;

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime, Timelike, Weekday};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("geçersiz saat: {0} (beklenen biçim SS:DD, ör. 10:40)")]
    InvalidTime(String),
    #[error("en az bir gün seçilmeli")]
    NoDays,
    #[error("ses dosyası seçilmeli")]
    NoSound,
    #[error("kayıt bulunamadı: {0}")]
    NotFound(Uuid),
    #[error("dosya hatası: {0}")]
    Io(#[from] std::io::Error),
    #[error("ayar dosyası okunamadı: {0}")]
    Json(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Haftanın günleri, Pazartesi = 0 … Pazar = 6.
pub const WEEKDAYS: [Weekday; 7] = [
    Weekday::Mon,
    Weekday::Tue,
    Weekday::Wed,
    Weekday::Thu,
    Weekday::Fri,
    Weekday::Sat,
    Weekday::Sun,
];

/// Tek bir zil / anons kaydı.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Bell {
    pub id: Uuid,
    /// Ekranda görünen ad, ör. "1. Teneffüs".
    pub label: String,
    /// "SS:DD" biçiminde saat.
    pub time: String,
    /// Çalacağı günler, Pazartesi = 0 … Pazar = 6.
    pub days: Vec<u8>,
    /// Ses kütüphanesindeki dosya adı (uygulama klasöründeki kopya).
    pub sound: String,
    pub enabled: bool,
}

impl Bell {
    pub fn parsed_time(&self) -> Result<NaiveTime> {
        parse_time(&self.time)
    }

    pub fn rings_on(&self, day: Weekday) -> bool {
        self.days.contains(&(day.num_days_from_monday() as u8))
    }
}

/// Kullanıcının düzenlediği alanlar (yeni kayıt ya da güncelleme için).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BellInput {
    pub label: String,
    pub time: String,
    pub days: Vec<u8>,
    pub sound: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

impl BellInput {
    fn validate(&self) -> Result<(String, Vec<u8>)> {
        let t = parse_time(&self.time)?;
        let mut days: Vec<u8> = self.days.iter().copied().filter(|d| *d < 7).collect();
        days.sort_unstable();
        days.dedup();
        if days.is_empty() {
            return Err(Error::NoDays);
        }
        if self.sound.trim().is_empty() {
            return Err(Error::NoSound);
        }
        Ok((t.format("%H:%M").to_string(), days))
    }
}

/// Bütün ayarlar: zil listesi ve genel "tatil modu" anahtarı.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Schedule {
    #[serde(default)]
    pub bells: Vec<Bell>,
    /// true iken hiçbir zil çalmaz (tatil, sınav günü vb.).
    #[serde(default)]
    pub paused: bool,
    /// Çalma sesi, 0.0 – 1.0.
    #[serde(default = "default_volume")]
    pub volume: f32,
}

fn default_volume() -> f32 {
    1.0
}

impl Schedule {
    pub fn new() -> Self {
        Self {
            bells: Vec::new(),
            paused: false,
            volume: 1.0,
        }
    }

    /// JSON dosyasından yükler; dosya yoksa boş bir program döner.
    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::new());
        }
        let text = fs::read_to_string(path)?;
        let mut s: Schedule = serde_json::from_str(&text)?;
        s.volume = s.volume.clamp(0.0, 1.0);
        s.sort();
        Ok(s)
    }

    /// Önce geçici dosyaya yazar, sonra yerine taşır (yarım kalan kayıt bozulmasın).
    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp: PathBuf = path.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn add(&mut self, input: BellInput) -> Result<Bell> {
        let (time, days) = input.validate()?;
        let bell = Bell {
            id: Uuid::new_v4(),
            label: input.label.trim().to_string(),
            time,
            days,
            sound: input.sound,
            enabled: input.enabled,
        };
        self.bells.push(bell.clone());
        self.sort();
        Ok(bell)
    }

    pub fn update(&mut self, id: Uuid, input: BellInput) -> Result<Bell> {
        let (time, days) = input.validate()?;
        let bell = self
            .bells
            .iter_mut()
            .find(|b| b.id == id)
            .ok_or(Error::NotFound(id))?;
        bell.label = input.label.trim().to_string();
        bell.time = time;
        bell.days = days;
        bell.sound = input.sound;
        bell.enabled = input.enabled;
        let out = bell.clone();
        self.sort();
        Ok(out)
    }

    pub fn set_enabled(&mut self, id: Uuid, enabled: bool) -> Result<()> {
        let bell = self
            .bells
            .iter_mut()
            .find(|b| b.id == id)
            .ok_or(Error::NotFound(id))?;
        bell.enabled = enabled;
        Ok(())
    }

    pub fn remove(&mut self, id: Uuid) -> Result<Bell> {
        let pos = self
            .bells
            .iter()
            .position(|b| b.id == id)
            .ok_or(Error::NotFound(id))?;
        Ok(self.bells.remove(pos))
    }

    /// Bu ses dosyasını kullanan kayıt var mı?
    pub fn sound_in_use(&self, sound: &str) -> bool {
        self.bells.iter().any(|b| b.sound == sound)
    }

    fn sort(&mut self) {
        self.bells.sort_by(|a, b| a.time.cmp(&b.time).then(a.label.cmp(&b.label)));
    }

    /// `now` anından sonraki ilk zil ve zamanı (7 gün ileriye kadar bakar).
    pub fn next_after(&self, now: NaiveDateTime) -> Option<(NaiveDateTime, &Bell)> {
        if self.paused {
            return None;
        }
        let mut best: Option<(NaiveDateTime, &Bell)> = None;
        for offset in 0..=7 {
            let date = now.date() + chrono::Duration::days(offset);
            for bell in self.bells.iter().filter(|b| b.enabled) {
                let Ok(t) = bell.parsed_time() else { continue };
                if !bell.rings_on(date.weekday()) {
                    continue;
                }
                let at = date.and_time(t);
                // Bu dakikanın zili çalmış (ya da geçmiş) sayılır.
                if at <= truncate_minute(now) {
                    continue;
                }
                if best.is_none_or(|(t0, _)| at < t0) {
                    best = Some((at, bell));
                }
            }
            if best.is_some() {
                break;
            }
        }
        best
    }
}

fn truncate_minute(dt: NaiveDateTime) -> NaiveDateTime {
    dt.with_second(0).and_then(|d| d.with_nanosecond(0)).unwrap_or(dt)
}

/// "SS:DD" ya da "S:DD" kabul eder.
pub fn parse_time(s: &str) -> Result<NaiveTime> {
    NaiveTime::parse_from_str(s.trim(), "%H:%M").map_err(|_| Error::InvalidTime(s.to_string()))
}

/// Aynı zilin aynı gün ikinci kez çalmasını engelleyen tetikleyici.
///
/// Uygulama her saniye (ya da daha seyrek) `poll` çağırır. Bilgisayar uykudan
/// uyandığında kaçırılan ziller `grace` süresi içindeyse yine çalınır; daha eskiyse
/// atlanır (sabah 08:30 zili öğlen birden çalmasın diye).
#[derive(Debug, Default)]
pub struct Trigger {
    fired: HashSet<(Uuid, NaiveDate)>,
    last_poll: Option<NaiveDateTime>,
}

impl Trigger {
    /// Kaçırılan zilin en fazla ne kadar gecikmeyle çalınabileceği.
    pub const GRACE_SECONDS: i64 = 90;

    pub fn new() -> Self {
        Self::default()
    }

    /// `now` anında çalınması gereken zilleri döndürür ve onları "çaldı" olarak işaretler.
    pub fn poll<'a>(&mut self, schedule: &'a Schedule, now: NaiveDateTime) -> Vec<&'a Bell> {
        let today = now.date();
        // Eski günlerin kayıtlarını temizle.
        self.fired.retain(|(_, d)| *d >= today - chrono::Duration::days(1));

        // İlk çağrıda, uygulama açılmadan önce geçen zilleri çalma.
        let window_start = match self.last_poll {
            Some(prev) if prev <= now => {
                let floor = now - chrono::Duration::seconds(Self::GRACE_SECONDS);
                prev.max(floor)
            }
            _ => truncate_minute(now) - chrono::Duration::nanoseconds(1),
        };
        self.last_poll = Some(now);

        if schedule.paused {
            return Vec::new();
        }

        let mut out = Vec::new();
        for bell in schedule.bells.iter().filter(|b| b.enabled) {
            let Ok(t) = bell.parsed_time() else { continue };
            // window_start (hariç) ile now (dahil) arasında kalan zil anları.
            for date in [today - chrono::Duration::days(1), today] {
                if !bell.rings_on(date.weekday()) {
                    continue;
                }
                let at = date.and_time(t);
                if at > window_start && at <= now && self.fired.insert((bell.id, date)) {
                    out.push(bell);
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dt(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").unwrap()
    }

    fn weekdays() -> Vec<u8> {
        vec![0, 1, 2, 3, 4]
    }

    fn schedule_with(time: &str, days: Vec<u8>) -> Schedule {
        let mut s = Schedule::new();
        s.add(BellInput {
            label: "1. Teneffüs".into(),
            time: time.into(),
            days,
            sound: "teneffus.mp3".into(),
            enabled: true,
        })
        .unwrap();
        s
    }

    // 2026-12-14 Pazartesi, 2026-12-19 Cumartesi.

    #[test]
    fn fires_once_at_the_right_minute() {
        let s = schedule_with("10:40", weekdays());
        let mut t = Trigger::new();
        assert!(t.poll(&s, dt("2026-12-14 10:39:58")).is_empty());
        assert_eq!(t.poll(&s, dt("2026-12-14 10:40:00")).len(), 1);
        assert!(t.poll(&s, dt("2026-12-14 10:40:01")).is_empty());
        assert!(t.poll(&s, dt("2026-12-14 10:40:59")).is_empty());
        assert!(t.poll(&s, dt("2026-12-14 10:41:00")).is_empty());
    }

    #[test]
    fn fires_again_next_day() {
        let s = schedule_with("10:40", weekdays());
        let mut t = Trigger::new();
        t.poll(&s, dt("2026-12-14 10:39:59"));
        assert_eq!(t.poll(&s, dt("2026-12-14 10:40:00")).len(), 1);
        t.poll(&s, dt("2026-12-15 10:39:59"));
        assert_eq!(t.poll(&s, dt("2026-12-15 10:40:00")).len(), 1);
    }

    #[test]
    fn skips_unselected_days() {
        let s = schedule_with("10:40", weekdays());
        let mut t = Trigger::new();
        t.poll(&s, dt("2026-12-19 10:39:59"));
        assert!(t.poll(&s, dt("2026-12-19 10:40:00")).is_empty());
    }

    #[test]
    fn opening_app_mid_minute_still_rings_that_minute() {
        // Uygulama 10:40:20'de açıldı: 10:40 zili hâlâ "bu dakika", çalmalı.
        let s = schedule_with("10:40", weekdays());
        let mut t = Trigger::new();
        assert_eq!(t.poll(&s, dt("2026-12-14 10:40:20")).len(), 1);
    }

    #[test]
    fn does_not_ring_old_bells_on_startup() {
        let s = schedule_with("08:30", weekdays());
        let mut t = Trigger::new();
        assert!(t.poll(&s, dt("2026-12-14 12:00:00")).is_empty());
    }

    #[test]
    fn short_sleep_catches_up_long_sleep_skips() {
        let s = schedule_with("10:40", weekdays());

        // 1 dakikalık takılma: yine çalar.
        let mut t = Trigger::new();
        t.poll(&s, dt("2026-12-14 10:39:30"));
        assert_eq!(t.poll(&s, dt("2026-12-14 10:40:45")).len(), 1);

        // Bilgisayar 2 saat uyudu: eski zil çalmaz.
        let mut t = Trigger::new();
        t.poll(&s, dt("2026-12-14 09:00:00"));
        assert!(t.poll(&s, dt("2026-12-14 11:00:00")).is_empty());
    }

    #[test]
    fn midnight_bell_works() {
        let s = schedule_with("00:00", vec![0, 1, 2, 3, 4, 5, 6]);
        let mut t = Trigger::new();
        t.poll(&s, dt("2026-12-14 23:59:59"));
        assert_eq!(t.poll(&s, dt("2026-12-15 00:00:00")).len(), 1);
    }

    #[test]
    fn paused_and_disabled_do_not_ring() {
        let mut s = schedule_with("10:40", weekdays());
        s.paused = true;
        let mut t = Trigger::new();
        t.poll(&s, dt("2026-12-14 10:39:59"));
        assert!(t.poll(&s, dt("2026-12-14 10:40:00")).is_empty());

        let mut s = schedule_with("10:40", weekdays());
        let id = s.bells[0].id;
        s.set_enabled(id, false).unwrap();
        let mut t = Trigger::new();
        t.poll(&s, dt("2026-12-14 10:39:59"));
        assert!(t.poll(&s, dt("2026-12-14 10:40:00")).is_empty());
    }

    #[test]
    fn validation() {
        let mut s = Schedule::new();
        let base = BellInput {
            label: "x".into(),
            time: "25:00".into(),
            days: weekdays(),
            sound: "a.mp3".into(),
            enabled: true,
        };
        assert!(matches!(s.add(base.clone()), Err(Error::InvalidTime(_))));
        assert!(matches!(
            s.add(BellInput { time: "9:05".into(), days: vec![], ..base.clone() }),
            Err(Error::NoDays)
        ));
        assert!(matches!(
            s.add(BellInput { time: "9:05".into(), sound: " ".into(), ..base.clone() }),
            Err(Error::NoSound)
        ));
        let b = s
            .add(BellInput { time: "9:05".into(), days: vec![4, 0, 4, 9], ..base })
            .unwrap();
        assert_eq!(b.time, "09:05");
        assert_eq!(b.days, vec![0, 4]);
    }

    #[test]
    fn next_bell() {
        let mut s = schedule_with("10:40", weekdays());
        s.add(BellInput {
            label: "Öğle".into(),
            time: "12:20".into(),
            days: weekdays(),
            sound: "ogle.mp3".into(),
            enabled: true,
        })
        .unwrap();
        let (at, b) = s.next_after(dt("2026-12-14 10:00:00")).unwrap();
        assert_eq!(at, dt("2026-12-14 10:40:00"));
        assert_eq!(b.label, "1. Teneffüs");
        let (at, b) = s.next_after(dt("2026-12-14 10:40:10")).unwrap();
        assert_eq!(at, dt("2026-12-14 12:20:00"));
        assert_eq!(b.label, "Öğle");
        // Cuma akşamından sonra bir sonraki zil Pazartesi.
        let (at, _) = s.next_after(dt("2026-12-18 18:00:00")).unwrap();
        assert_eq!(at, dt("2026-12-21 10:40:00"));
    }

    #[test]
    fn save_and_load_roundtrip() {
        let dir = std::env::temp_dir().join(format!("announce-test-{}", Uuid::new_v4()));
        let path = dir.join("schedule.json");
        let mut s = schedule_with("10:40", weekdays());
        s.volume = 0.6;
        s.save(&path).unwrap();
        assert_eq!(Schedule::load(&path).unwrap(), s);
        assert_eq!(Schedule::load(&dir.join("yok.json")).unwrap(), Schedule::new());
        fs::remove_dir_all(dir).ok();
    }
}
