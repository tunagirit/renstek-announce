//! Uygulama içi güncelleme: GitHub'daki son sürümü bulur, indirir, SHA-256 özetini doğrular ve kurar.
//!
//! Bilgisayarda Renstek Launcher varsa güncellemeyi o yapar; buradaki denetim kapanır.
//! Kendiliğinden kurmaz: ana ünitede kurulum sürerken zil çalmayacağı için kullanıcı başlatır.

use serde::Serialize;
use tauri::AppHandle;

use crate::engine::Res;

/// Bu cihazda güncelleme nasıl yapılır?
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Method {
    /// Renstek Launcher yapar
    Launcher,
    /// Uygulama kendini günceller
    Install,
    /// Yeni sürümü haber verir, indirme sayfasını açar (macOS, .deb, .rpm, .msi)
    Page,
    /// Denetim yok (telefon ve tablet)
    #[cfg_attr(desktop, allow(dead_code))]
    None,
}

#[derive(Debug, Clone, Serialize)]
pub struct Progress {
    pub percent: u64,
}

#[cfg(not(desktop))]
mod imp {
    use super::*;
    pub fn method() -> Method {
        Method::None
    }
    pub fn check() -> Res<Option<String>> {
        Ok(None)
    }
    pub fn install(_: &AppHandle) -> Res<()> {
        Err("Bu cihazda uygulama içi güncelleme yok.".into())
    }
}

#[cfg(desktop)]
mod imp {
    use super::*;
    use std::io::{Read, Write};
    use std::path::Path;
    use std::time::Duration;

    use sha2::{Digest, Sha256};
    use tauri::Emitter;

    use crate::server::VERSION;

    const LATEST: &str = "https://api.github.com/repos/tunagirit/renstek-announce/releases/latest";
    const FILES: &str = "https://github.com/tunagirit/renstek-announce/releases/download/";
    const PAGE: &str = "https://github.com/tunagirit/renstek-announce/releases/latest";

    #[derive(Debug, Clone, PartialEq)]
    pub struct Package {
        pub version: String,
        url: String,
        size: u64,
        sha256: String,
    }

    /// Launcher yerini %APPDATA%\Renstek\launcher.json dosyasına yazar; kaldırılmışsa dosya kalsa da sayılmaz.
    pub fn has_launcher(json: &str) -> bool {
        serde_json::from_str::<serde_json::Value>(json)
            .ok()
            .and_then(|v| v.get("exe")?.as_str().map(|exe| Path::new(exe).is_file()))
            .unwrap_or(false)
    }

    fn launcher() -> bool {
        cfg!(windows)
            && std::env::var_os("APPDATA")
                .and_then(|d| std::fs::read_to_string(Path::new(&d).join("Renstek").join("launcher.json")).ok())
                .is_some_and(|t| has_launcher(&t))
    }

    pub fn method() -> Method {
        if launcher() {
            return Method::Launcher;
        }
        // .exe kurulumu kaldırma programını uygulamanın yanına koyar; .msi kurulumunda yoktur
        let nsis = cfg!(windows)
            && std::env::current_exe().ok().and_then(|p| Some(p.parent()?.join("uninstall.exe").is_file())) == Some(true);
        let appimage = cfg!(all(target_os = "linux", target_arch = "x86_64")) && std::env::var_os("APPIMAGE").is_some();
        if nsis || appimage { Method::Install } else { Method::Page }
    }

    pub fn newer(a: &str, b: &str) -> bool {
        let p = |v: &str| v.split('.').map(|x| x.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
        p(a) > p(b)
    }

    /// Son yayından bu sisteme uygun dosyayı seçer; yalnızca bu deponun, özeti bilinen dosyası alınır.
    pub fn pick(v: &serde_json::Value, suffix: &str) -> Option<Package> {
        let version = v["tag_name"].as_str()?.trim_start_matches('v').to_string();
        v["assets"].as_array()?.iter().find_map(|a| {
            let url = a["browser_download_url"].as_str().filter(|u| u.starts_with(FILES) && u.ends_with(suffix))?;
            let sha256 = a["digest"].as_str()?.strip_prefix("sha256:").filter(|s| s.len() == 64)?;
            Some(Package { version: version.clone(), url: url.into(), size: a["size"].as_u64()?, sha256: sha256.into() })
        })
    }

    fn agent() -> ureq::Agent {
        ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(8))
            .timeout_read(Duration::from_secs(30))
            .https_only(true)
            .try_proxy_from_env(true)
            .user_agent("renstek-announce")
            .build()
    }

    fn latest() -> Res<serde_json::Value> {
        agent()
            .get(LATEST)
            .call()
            .map_err(|_| "Güncelleme denetlenemedi. İnternet bağlantısını kontrol edin.".to_string())?
            .into_json()
            .map_err(|e| e.to_string())
    }

    fn suffix() -> &'static str {
        if cfg!(windows) { "_x64-setup.exe" } else { "_amd64.AppImage" }
    }

    /// Yeni sürüm varsa numarasını döner.
    pub fn check() -> Res<Option<String>> {
        let m = method();
        if m == Method::Launcher {
            return Ok(None);
        }
        let v = latest()?;
        let found = match m {
            // dosyası henüz eklenmemiş (derlenmekte olan) sürüm gösterilmez
            Method::Install => pick(&v, suffix()).map(|p| p.version),
            _ => v["tag_name"].as_str().map(|t| t.trim_start_matches('v').to_string()),
        };
        Ok(found.filter(|n| newer(n, VERSION)))
    }

    pub fn download(p: &Package, to: &Path, progress: impl Fn(u64)) -> Res<()> {
        let r = agent().get(&p.url).call().map_err(|_| "Güncelleme indirilemedi. İnternet bağlantısını kontrol edin.".to_string())?;
        let mut body = r.into_reader().take(p.size + 1);
        let mut file = std::fs::File::create(to).map_err(|e| e.to_string())?;
        let (mut hash, mut done, mut last, mut buf) = (Sha256::new(), 0u64, u64::MAX, vec![0u8; 64 * 1024]);
        loop {
            let n = body.read(&mut buf).map_err(|_| "İndirme yarım kaldı, tekrar deneyin.".to_string())?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            hash.update(&buf[..n]);
            done += n as u64;
            let percent = (done * 100 / p.size.max(1)).min(100);
            if percent != last {
                last = percent;
                progress(percent);
            }
        }
        file.sync_all().map_err(|e| e.to_string())?;
        let got: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if done != p.size || !got.eq_ignore_ascii_case(&p.sha256) {
            return Err("İnen dosya doğrulanamadı, kurulmadı. Tekrar deneyin.".into());
        }
        Ok(())
    }

    fn open_page() -> Res<()> {
        let (cmd, args): (&str, &[&str]) = if cfg!(windows) {
            ("rundll32", &["url.dll,FileProtocolHandler", PAGE])
        } else if cfg!(target_os = "macos") {
            ("open", &[PAGE])
        } else {
            ("xdg-open", &[PAGE])
        };
        std::process::Command::new(cmd).args(args).spawn().map(|_| ()).map_err(|e| format!("Sayfa açılamadı: {e}"))
    }

    pub fn install(app: &AppHandle) -> Res<()> {
        match method() {
            Method::Launcher => return Err("Güncellemeleri Renstek Launcher yapar.".into()),
            Method::Install => {}
            _ => return open_page(),
        }
        let p = pick(&latest()?, suffix()).filter(|p| newer(&p.version, VERSION)).ok_or("Uygulama zaten güncel.")?;
        let progress = |percent| {
            let _ = app.emit("update-progress", Progress { percent });
        };
        if cfg!(windows) {
            let file = std::env::temp_dir().join("renstek-announce-update-setup.exe");
            download(&p, &file, progress)?;
            // /P: soru sormadan, /R: bitince uygulamayı yeniden aç
            std::process::Command::new(&file)
                .args(["/P", "/R", "/UPDATE"])
                .spawn()
                .map_err(|e| format!("Kurulum başlatılamadı: {e}"))?;
            app.exit(0);
            return Ok(());
        }
        let target = std::path::PathBuf::from(std::env::var_os("APPIMAGE").ok_or("AppImage bulunamadı")?);
        let tmp = target.with_extension("yeni");
        let done = download(&p, &tmp, progress).and_then(|_| replace(&tmp, &target));
        if done.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        done?;
        app.restart()
    }

    fn replace(tmp: &Path, target: &Path) -> Res<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(tmp, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
        }
        std::fs::rename(tmp, target).map_err(|e| format!("Yeni sürüm yazılamadı: {e}"))
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use serde_json::json;

        #[test]
        fn launcher_counts_only_while_installed() {
            let exe = std::env::current_exe().unwrap();
            assert!(has_launcher(&json!({ "exe": exe, "apps": [] }).to_string()));
            assert!(!has_launcher(&json!({ "exe": exe.with_file_name("yok.exe") }).to_string()));
            assert!(!has_launcher("{}") && !has_launcher("bozuk"));
        }

        #[test]
        fn picks_only_own_verified_files() {
            let sha = "a".repeat(64);
            let v = json!({ "tag_name": "v0.2.0", "assets": [
                { "browser_download_url": "https://baska.site/x_x64-setup.exe", "size": 1, "digest": format!("sha256:{sha}") },
                { "browser_download_url": format!("{FILES}v0.2.0/A_0.2.0_x64-setup.exe"), "size": 5, "digest": format!("sha256:{sha}") },
                { "browser_download_url": format!("{FILES}v0.2.0/A_0.2.0_amd64.AppImage"), "size": 5 }] });
            assert_eq!(pick(&v, "_x64-setup.exe").unwrap().size, 5);
            assert!(pick(&v, "_amd64.AppImage").is_none()); // özeti yok
            assert!(newer("0.2.0", "0.1.9") && newer("0.1.10", "0.1.9") && !newer("0.2.0", "0.2.0"));
        }

        /// İnternet ister: cargo test -p renstek-announce -- --ignored
        #[test]
        #[ignore]
        fn real_release() {
            let mut p = pick(&latest().unwrap(), "_x64-setup.exe").unwrap();
            let f = std::env::temp_dir().join("announce-test.exe");
            download(&p, &f, |_| ()).unwrap();
            p.sha256 = "0".repeat(64);
            assert!(download(&p, &f, |_| ()).unwrap_err().contains("doğrulanamadı"));
            let _ = std::fs::remove_file(f);
        }
    }
}

pub use imp::{check, install, method};
