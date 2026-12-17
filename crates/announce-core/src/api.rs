//! Ana ünite ile uzaktan kumanda arasında paylaşılan tanımlar.
//!
//! Ana ünite yerel ağda küçük bir HTTP sunucusu açar (varsayılan port
//! [`DEFAULT_PORT`]). Her istek `X-Announce-Key` başlığında 6 haneli PIN taşır.
//! Kumanda, ana üniteleri UDP yayını ile ([`DISCOVERY_PORT`]) bulabilir.

use serde::{Deserialize, Serialize};

use crate::Schedule;

pub const DEFAULT_PORT: u16 = 47800;
pub const DISCOVERY_PORT: u16 = 47801;
pub const DISCOVERY_MAGIC: &[u8] = b"RENSTEK-ANNOUNCE/1 DISCOVER";
pub const KEY_HEADER: &str = "X-Announce-Key";
/// Uzaktan yüklenebilecek en büyük ses dosyası.
pub const MAX_UPLOAD_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NextBell {
    pub at: String,
    pub label: String,
    pub seconds: i64,
}

/// Arayüzün her saniye çizdiği durum.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Snapshot {
    pub schedule: Schedule,
    pub sounds: Vec<String>,
    pub next: Option<NextBell>,
    pub playing: bool,
    /// Ana ünitenin yerel saati, "YYYY-MM-DDTHH:MM:SS".
    pub now: String,
}

/// Keşif yayınına ana ünitenin cevabı.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DiscoveryReply {
    pub app: String,
    pub name: String,
    pub port: u16,
    pub version: String,
}

/// `GET /api/info` cevabı (PIN gerektirmez; yalnızca kimlik bilgisi).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UnitInfo {
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiError {
    pub error: String,
}

/// 6 haneli PIN üretir.
pub fn new_key() -> String {
    let n = u128::from_le_bytes(*uuid::Uuid::new_v4().as_bytes());
    format!("{:06}", n % 1_000_000)
}

/// Sabit zamanlı karşılaştırma (PIN'i süreden tahmin etmeyi zorlaştırır).
pub fn keys_match(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        for _ in 0..50 {
            let k = new_key();
            assert_eq!(k.len(), 6);
            assert!(k.chars().all(|c| c.is_ascii_digit()));
        }
        assert!(keys_match("123456", "123456"));
        assert!(!keys_match("123456", "123457"));
        assert!(!keys_match("123456", "12345"));
    }

    #[test]
    fn snapshot_roundtrip() {
        let s = Snapshot {
            schedule: Schedule::new(),
            sounds: vec!["a.mp3".into()],
            next: Some(NextBell { at: "2026-12-17T10:40:00".into(), label: "x".into(), seconds: 5 }),
            playing: false,
            now: "2026-12-17T10:39:55".into(),
        };
        let j = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<Snapshot>(&j).unwrap(), s);
    }
}
