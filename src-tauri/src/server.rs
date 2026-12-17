//! Ana ünitenin yerel ağ sunucusu: kumanda bu HTTP uç noktalarını kullanır,
//! keşif için de UDP yayınlarına cevap verir.
//!
//! Uç noktalar (hepsi `X-Announce-Key: <PIN>` ister, `/api/info` hariç):
//!
//! | Yöntem | Yol | Gövde |
//! |---|---|---|
//! | GET | /api/info | — |
//! | GET | /api/state | — |
//! | POST | /api/bells | BellInput |
//! | PUT | /api/bells/{id} | BellInput |
//! | POST | /api/bells/{id}/enabled | {"enabled": bool} |
//! | DELETE | /api/bells/{id} | — |
//! | POST | /api/paused | {"paused": bool} |
//! | POST | /api/volume | {"volume": 0..1} |
//! | POST | /api/play | {"name": "..."} |
//! | POST | /api/stop | — |
//! | POST | /api/sounds?name=... | dosyanın baytları |
//! | DELETE | /api/sounds?name=... | — |

use std::io::Read;
use std::net::UdpSocket;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::thread;
use std::time::Duration;

use announce_core::api::{
    keys_match, ApiError, DiscoveryReply, UnitInfo, DISCOVERY_MAGIC, DISCOVERY_PORT, KEY_HEADER,
    MAX_UPLOAD_BYTES,
};
use announce_core::BellInput;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tiny_http::{Header, Method, Request, Response};
use uuid::Uuid;

use crate::engine::Engine;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Sunucu ile kumandanın ortak, değişebilir ayarları.
pub struct Shared {
    pub key: RwLock<String>,
    pub name: RwLock<String>,
}

pub struct ServerHandle {
    http: Arc<tiny_http::Server>,
    running: Arc<AtomicBool>,
}

impl ServerHandle {
    pub fn stop(&self) {
        self.running.store(false, Ordering::Relaxed);
        self.http.unblock();
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn start(engine: Arc<Engine>, shared: Arc<Shared>, port: u16) -> Result<ServerHandle, String> {
    let http = tiny_http::Server::http(("0.0.0.0", port))
        .map_err(|e| format!("{port} portu açılamadı: {e}"))?;
    let http = Arc::new(http);
    let running = Arc::new(AtomicBool::new(true));

    {
        let http = Arc::clone(&http);
        let running = Arc::clone(&running);
        let shared = Arc::clone(&shared);
        thread::Builder::new()
            .name("announce-http".into())
            .spawn(move || {
                for req in http.incoming_requests() {
                    if !running.load(Ordering::Relaxed) {
                        break;
                    }
                    let engine = Arc::clone(&engine);
                    let shared = Arc::clone(&shared);
                    thread::spawn(move || handle(req, &engine, &shared));
                }
            })
            .map_err(|e| e.to_string())?;
    }

    spawn_discovery_responder(Arc::clone(&running), shared, port);

    Ok(ServerHandle { http, running })
}

fn spawn_discovery_responder(running: Arc<AtomicBool>, shared: Arc<Shared>, http_port: u16) {
    thread::Builder::new()
        .name("announce-discovery".into())
        .spawn(move || {
            let sock = match UdpSocket::bind(("0.0.0.0", DISCOVERY_PORT)) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("[announce] keşif portu {DISCOVERY_PORT} açılamadı: {e}");
                    return;
                }
            };
            let _ = sock.set_read_timeout(Some(Duration::from_millis(500)));
            let mut buf = [0u8; 256];
            while running.load(Ordering::Relaxed) {
                let Ok((n, from)) = sock.recv_from(&mut buf) else { continue };
                if &buf[..n] != DISCOVERY_MAGIC {
                    continue;
                }
                let reply = DiscoveryReply {
                    app: "renstek-announce".into(),
                    name: shared.name.read().unwrap().clone(),
                    port: http_port,
                    version: VERSION.into(),
                };
                if let Ok(bytes) = serde_json::to_vec(&reply) {
                    let _ = sock.send_to(&bytes, from);
                }
            }
        })
        .ok();
}

// ------------------------------------------------------------------ istek işleme

fn json<T: Serialize>(status: u16, body: &T) -> Response<std::io::Cursor<Vec<u8>>> {
    let data = serde_json::to_vec(body).unwrap_or_else(|_| b"{}".to_vec());
    Response::from_data(data)
        .with_status_code(status)
        .with_header(Header::from_bytes("Content-Type", "application/json; charset=utf-8").unwrap())
}

fn err(status: u16, msg: impl Into<String>) -> Response<std::io::Cursor<Vec<u8>>> {
    json(status, &ApiError { error: msg.into() })
}

fn ok() -> Response<std::io::Cursor<Vec<u8>>> {
    json(200, &serde_json::json!({ "ok": true }))
}

fn from_result<T: Serialize>(r: Result<T, String>) -> Response<std::io::Cursor<Vec<u8>>> {
    match r {
        Ok(v) => json(200, &v),
        Err(e) => err(400, e),
    }
}

fn read_body(req: &mut Request, limit: usize) -> Result<Vec<u8>, String> {
    if req.body_length().is_some_and(|n| n > limit) {
        return Err(format!("dosya çok büyük (en fazla {} MB)", limit / 1024 / 1024));
    }
    let mut buf = Vec::new();
    req.as_reader()
        .take(limit as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    if buf.len() > limit {
        return Err(format!("dosya çok büyük (en fazla {} MB)", limit / 1024 / 1024));
    }
    Ok(buf)
}

fn read_json<T: DeserializeOwned>(req: &mut Request) -> Result<T, String> {
    let body = read_body(req, 1024 * 1024)?;
    serde_json::from_slice(&body).map_err(|e| format!("geçersiz istek: {e}"))
}

fn query_param(url: &str, key: &str) -> Option<String> {
    let q = url.split_once('?')?.1;
    url::form_urlencoded::parse(q.as_bytes())
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
}

#[derive(Deserialize)]
struct Enabled {
    enabled: bool,
}
#[derive(Deserialize)]
struct Paused {
    paused: bool,
}
#[derive(Deserialize)]
struct Volume {
    volume: f32,
}
#[derive(Deserialize)]
struct Name {
    name: String,
}

fn handle(mut req: Request, engine: &Engine, shared: &Shared) {
    let url = req.url().to_string();
    let path = url.split('?').next().unwrap_or("").trim_end_matches('/').to_string();
    let parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let method = req.method().clone();

    // Kimlik bilgisi PIN istemez (kumanda bağlanmadan önce adı göstermek için).
    if method == Method::Get && parts == ["api", "info"] {
        let info = UnitInfo { name: shared.name.read().unwrap().clone(), version: VERSION.into() };
        let _ = req.respond(json(200, &info));
        return;
    }

    let given = req
        .headers()
        .iter()
        .find(|h| h.field.equiv(KEY_HEADER))
        .map(|h| h.value.as_str().to_string())
        .unwrap_or_default();
    if !keys_match(&given, &shared.key.read().unwrap()) {
        // Tahmin denemelerini yavaşlat.
        thread::sleep(Duration::from_millis(400));
        let _ = req.respond(err(401, "PIN hatalı"));
        return;
    }

    let resp = match (&method, parts.as_slice()) {
        (Method::Get, ["api", "state"]) => json(200, &engine.snapshot()),

        (Method::Post, ["api", "bells"]) => match read_json::<BellInput>(&mut req) {
            Ok(input) => from_result(engine.add_bell(input)),
            Err(e) => err(400, e),
        },
        (Method::Put, ["api", "bells", id]) => match (Uuid::parse_str(id), read_json::<BellInput>(&mut req)) {
            (Ok(id), Ok(input)) => from_result(engine.update_bell(id, input)),
            (Err(_), _) => err(400, "geçersiz zil kimliği"),
            (_, Err(e)) => err(400, e),
        },
        (Method::Post, ["api", "bells", id, "enabled"]) => match (Uuid::parse_str(id), read_json::<Enabled>(&mut req)) {
            (Ok(id), Ok(b)) => from_result(engine.toggle_bell(id, b.enabled).map(|_| serde_json::json!({"ok": true}))),
            (Err(_), _) => err(400, "geçersiz zil kimliği"),
            (_, Err(e)) => err(400, e),
        },
        (Method::Delete, ["api", "bells", id]) => match Uuid::parse_str(id) {
            Ok(id) => from_result(engine.delete_bell(id).map(|_| serde_json::json!({"ok": true}))),
            Err(_) => err(400, "geçersiz zil kimliği"),
        },

        (Method::Post, ["api", "paused"]) => match read_json::<Paused>(&mut req) {
            Ok(p) => from_result(engine.set_paused(p.paused).map(|_| serde_json::json!({"ok": true}))),
            Err(e) => err(400, e),
        },
        (Method::Post, ["api", "volume"]) => match read_json::<Volume>(&mut req) {
            Ok(v) => from_result(engine.set_volume(v.volume).map(|_| serde_json::json!({"ok": true}))),
            Err(e) => err(400, e),
        },
        (Method::Post, ["api", "play"]) => match read_json::<Name>(&mut req) {
            Ok(n) => from_result(engine.play_sound(&n.name).map(|_| serde_json::json!({"ok": true}))),
            Err(e) => err(400, e),
        },
        (Method::Post, ["api", "stop"]) => {
            engine.stop_sound();
            ok()
        }

        (Method::Post, ["api", "sounds"]) => match query_param(&url, "name") {
            None => err(400, "dosya adı eksik"),
            Some(name) => match read_body(&mut req, MAX_UPLOAD_BYTES) {
                Ok(bytes) => from_result(engine.store_sound(&name, &bytes).map(|n| serde_json::json!({"name": n}))),
                Err(e) => err(413, e),
            },
        },
        (Method::Delete, ["api", "sounds"]) => match query_param(&url, "name") {
            None => err(400, "dosya adı eksik"),
            Some(name) => from_result(engine.delete_sound(&name).map(|_| serde_json::json!({"ok": true}))),
        },

        _ => err(404, "bulunamadı"),
    };
    let _ = req.respond(resp);
}
