//! Uzaktan kumanda: ana ünitenin HTTP uç noktalarını çağıran istemci ve
//! ağdaki ana üniteleri bulan keşif taraması.

use std::collections::HashMap;
use std::net::{IpAddr, UdpSocket};
use std::time::{Duration, Instant};

use announce_core::api::{
    ApiError, DiscoveryReply, Snapshot, UnitInfo, DISCOVERY_MAGIC, DISCOVERY_PORT, KEY_HEADER,
};
use announce_core::{Bell, BellInput};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::engine::Res;

#[derive(Clone)]
pub struct RemoteClient {
    base: String,
    key: String,
    agent: ureq::Agent,
}

fn agent(timeout: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(3))
        .timeout(timeout)
        .build()
}

fn map_err(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(401, _) => "PIN hatalı. Ana ünitedeki PIN'i kontrol edin.".into(),
        ureq::Error::Status(code, resp) => resp
            .into_json::<ApiError>()
            .map(|a| a.error)
            .unwrap_or_else(|_| format!("ana ünite hata verdi ({code})")),
        ureq::Error::Transport(_) => {
            "Ana üniteye ulaşılamıyor. Aynı ağda ve açık olduğundan emin olun.".into()
        }
    }
}

impl RemoteClient {
    pub fn new(host: &str, port: u16, key: &str) -> Self {
        let host = host.trim();
        // IPv6 adresleri köşeli parantez ister.
        let host = if host.contains(':') && !host.starts_with('[') { format!("[{host}]") } else { host.to_string() };
        Self {
            base: format!("http://{host}:{port}"),
            key: key.trim().to_string(),
            agent: agent(Duration::from_secs(8)),
        }
    }

    fn get<T: DeserializeOwned>(&self, path: &str) -> Res<T> {
        self.agent
            .get(&format!("{}{path}", self.base))
            .set(KEY_HEADER, &self.key)
            .call()
            .map_err(map_err)?
            .into_json()
            .map_err(|e| e.to_string())
    }

    fn send<T: DeserializeOwned>(&self, method: &str, path: &str, body: Value) -> Res<T> {
        self.agent
            .request(method, &format!("{}{path}", self.base))
            .set(KEY_HEADER, &self.key)
            .send_json(body)
            .map_err(map_err)?
            .into_json()
            .map_err(|e| e.to_string())
    }

    fn send_unit(&self, method: &str, path: &str, body: Value) -> Res<()> {
        self.send::<Value>(method, path, body).map(|_| ())
    }

    /// PIN istemeyen kimlik bilgisi (bağlanmadan önce ad göstermek için).
    pub fn info(&self) -> Res<UnitInfo> {
        agent(Duration::from_secs(4))
            .get(&format!("{}/api/info", self.base))
            .call()
            .map_err(map_err)?
            .into_json()
            .map_err(|e| e.to_string())
    }

    pub fn snapshot(&self) -> Res<Snapshot> {
        self.get("/api/state")
    }

    pub fn add_bell(&self, input: BellInput) -> Res<Bell> {
        self.send("POST", "/api/bells", serde_json::to_value(input).unwrap())
    }

    pub fn update_bell(&self, id: Uuid, input: BellInput) -> Res<Bell> {
        self.send("PUT", &format!("/api/bells/{id}"), serde_json::to_value(input).unwrap())
    }

    pub fn toggle_bell(&self, id: Uuid, enabled: bool) -> Res<()> {
        self.send_unit("POST", &format!("/api/bells/{id}/enabled"), json!({ "enabled": enabled }))
    }

    pub fn delete_bell(&self, id: Uuid) -> Res<()> {
        self.agent
            .delete(&format!("{}/api/bells/{id}", self.base))
            .set(KEY_HEADER, &self.key)
            .call()
            .map_err(map_err)
            .map(|_| ())
    }

    pub fn set_paused(&self, paused: bool) -> Res<()> {
        self.send_unit("POST", "/api/paused", json!({ "paused": paused }))
    }

    pub fn set_volume(&self, volume: f32) -> Res<()> {
        self.send_unit("POST", "/api/volume", json!({ "volume": volume }))
    }

    pub fn play_sound(&self, name: &str) -> Res<()> {
        self.send_unit("POST", "/api/play", json!({ "name": name }))
    }

    pub fn stop_sound(&self) -> Res<()> {
        self.send_unit("POST", "/api/stop", json!({}))
    }

    pub fn upload_sound(&self, name: &str, bytes: &[u8]) -> Res<String> {
        #[derive(Deserialize)]
        struct Stored {
            name: String,
        }
        let r: Stored = agent(Duration::from_secs(180))
            .post(&format!("{}/api/sounds", self.base))
            .query("name", name)
            .set(KEY_HEADER, &self.key)
            .set("Content-Type", "application/octet-stream")
            .send_bytes(bytes)
            .map_err(map_err)?
            .into_json()
            .map_err(|e| e.to_string())?;
        Ok(r.name)
    }

    pub fn delete_sound(&self, name: &str) -> Res<()> {
        self.agent
            .delete(&format!("{}/api/sounds", self.base))
            .query("name", name)
            .set(KEY_HEADER, &self.key)
            .call()
            .map_err(map_err)
            .map(|_| ())
    }
}

/// Keşifte bulunan ana ünite.
#[derive(Debug, Clone, Serialize)]
pub struct FoundUnit {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub version: String,
}

/// Yerel ağa yayın yapıp `wait` süresince gelen cevapları toplar.
pub fn discover(wait: Duration) -> Vec<FoundUnit> {
    let Ok(sock) = UdpSocket::bind(("0.0.0.0", 0)) else { return Vec::new() };
    let _ = sock.set_broadcast(true);
    let _ = sock.set_read_timeout(Some(Duration::from_millis(200)));

    let mut targets: Vec<String> = vec![format!("255.255.255.255:{DISCOVERY_PORT}")];
    // Bazı ağlar genel yayını engeller; alt ağın yayın adresini de dene (/24 varsayımı).
    if let Some(IpAddr::V4(ip)) = primary_ip() {
        let o = ip.octets();
        targets.push(format!("{}.{}.{}.255:{DISCOVERY_PORT}", o[0], o[1], o[2]));
    }
    targets.push(format!("127.0.0.1:{DISCOVERY_PORT}"));

    let mut found: HashMap<String, FoundUnit> = HashMap::new();
    let deadline = Instant::now() + wait;
    let mut next_send = Instant::now();
    let mut buf = [0u8; 1024];
    while Instant::now() < deadline {
        if Instant::now() >= next_send {
            for t in &targets {
                let _ = sock.send_to(DISCOVERY_MAGIC, t);
            }
            next_send = Instant::now() + Duration::from_millis(500);
        }
        if let Ok((n, from)) = sock.recv_from(&mut buf) {
            if let Ok(r) = serde_json::from_slice::<DiscoveryReply>(&buf[..n]) {
                if r.app == "renstek-announce" {
                    let mut host = from.ip().to_string();
                    // Aynı cihazdaki ana ünite: gerçek IP'sini göster.
                    if from.ip().is_loopback() {
                        if let Some(ip) = primary_ip() {
                            host = ip.to_string();
                        }
                    }
                    found.insert(
                        format!("{host}:{}", r.port),
                        FoundUnit { name: r.name, host, port: r.port, version: r.version },
                    );
                }
            }
        }
    }
    let mut v: Vec<FoundUnit> = found.into_values().collect();
    v.sort_by(|a, b| a.name.cmp(&b.name).then(a.host.cmp(&b.host)));
    v
}

/// Bu cihazın yerel ağdaki IP adresi. Paket gönderilmez; yalnızca yönlendirme
/// tablosundan hangi arayüzün kullanılacağı öğrenilir.
pub fn primary_ip() -> Option<IpAddr> {
    let sock = UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    sock.connect(("192.0.2.1", 9)).ok()?;
    let ip = sock.local_addr().ok()?.ip();
    (!ip.is_unspecified()).then_some(ip)
}
