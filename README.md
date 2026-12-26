# Renstek Announce

Saatli zil ve anons uygulaması. Belirlenen saatte, seçilen günlerde, seçilen ses dosyasını
(ör. teneffüs zili) çalar. Rust + Tauri 2 ile yazıldı; tek kod tabanından Windows, macOS,
Linux, Android ve iOS hedeflenir.

## İndir

Kurulum dosyaları: [Releases](../../releases/latest) sayfası (Windows `.exe`/`.msi`,
macOS `.dmg`, Linux `.deb`/`.AppImage`/`.rpm`, Android `.apk`).

## İki çalışma modu

İlk açılışta seçilir; sonra ⚙ Ayarlar → *Modu değiştir* ile değiştirilebilir.

| Mod | Ne yapar | Nerede kullanılır |
|---|---|---|
| **Ana ünite** | Zil programını tutar ve zamanı gelince sesi çalar. Yerel ağda PIN korumalı bir sunucu açar. | Okuldaki hoparlöre / anfiye bağlı bilgisayar (Windows/Linux mini PC, Raspberry Pi) |
| **Uzaktan kumanda** | Ağdaki ana üniteyi bulur (ya da IP + PIN ile bağlanır); zil ekler, saat değiştirir, ses yükler, tatil modunu açar. Kendisi zil çalmaz. | Müdür odası bilgisayarı, telefon, tablet |

Bağlanmak için ana ünitenin ekranındaki **Uzaktan kontrol** kartında IP adresi ve
6 haneli **PIN** yazar. Kumandada *Ağda ana ünite ara* ile bulun, PIN'i girin.

Ağ ayrıntıları:
- HTTP API: TCP **47800** (her istek `X-Announce-Key: <PIN>` başlığı ister)
- Keşif: UDP **47801** yayını
- Windows ilk açılışta güvenlik duvarı izni sorar: *Özel ağlar* için **İzin ver**.
- Kumanda ile ana ünite aynı yerel ağda olmalı (internet üzerinden erişim bu sürümde yok).

## Bu sürümde neler var

- Zil ekleme, düzenleme, silme, tek tek açma/kapama
- Gün seçimi (Hafta içi / Her gün kısayolları)
- Ses kütüphanesi: MP3, WAV, OGG, FLAC, M4A. Dosyalar uygulama klasörüne **kopyalanır**;
  orijinal dosya silinse ya da taşınsa da zil çalar.
- 5 hazır zil sesi: Okul zili, Melodi, Ding dong, Çan, Anons gongu. İlk açılışta kütüphaneye eklenir, istenmeyen silinebilir
- "Sıradaki zil" ve geri sayım
- Tatil modu (tek tuşla tüm zilleri durdurur)
- Ses düzeyi, çalan sesi durdurma
- Masaüstünde pencere kapatılınca uygulama **sistem tepsisinde çalışmaya devam eder**.
  Tamamen kapatmak için tepsi simgesi → *Çıkış*.
- Güvenlik ayrıntıları:
  - Aynı zil aynı gün iki kez çalmaz.
  - Bilgisayar kısa süre takılırsa (90 sn'ye kadar) kaçan zil yine çalar; uzun uykudan
    sonra eski ziller çalmaz (sabah zili öğlen çalmasın diye).
  - Ses aygıtı yoksa uygulama çökmez, bir sonraki zilde tekrar dener.
  - Bozuk ayar dosyası `schedule.bozuk.json` olarak yedeklenir.

## Güncelleme

- Uygulama açılışta ve günde bir kez yeni sürümü denetler, varsa haber verir. Kendiliğinden kurmaz; ⚙ Ayarlar'dan da denetlenebilir.
- Windows (`.exe` kurulumu) ve AppImage kendini günceller. macOS, `.deb`, `.rpm` ve `.msi` indirme sayfasını açar.
- İnen dosya kurulmadan önce SHA-256 özetiyle doğrulanır.
- Bilgisayarda **Renstek Launcher** varsa bu özellik kapanır, güncellemeyi Launcher yapar. Launcher kaldırılırsa yeniden açılır.
- Telefon ve tablette uygulama içi güncelleme yoktur.

## Klasör yapısı

```
crates/announce-core/   Zamanlama, veri modeli ve ağ API tanımları (platformdan bağımsız, testli)
src-tauri/src/
  engine.rs             Ana ünite motoru: zil programı, ses kütüphanesi, zamanlayıcı
  server.rs             Ana ünitenin ağ sunucusu (HTTP + UDP keşif)
  remote.rs             Kumanda istemcisi ve ağda ana ünite arama
  config.rs             Mod ayarları (config.json)
  audio.rs              Ses çalma (rodio)
  update.rs             Uygulama içi güncelleme
  ../sounds/            Hazır zil sesleri ve onları üreten betik
  icons/                Uygulama ikonları (source-1024.png = ana kaynak)
ui/                     Arayüz (HTML/CSS/JS, derleme adımı yok)
branding/               Renstek Announce logo dosyaları (SVG + PNG)
.github/workflows/      Windows/macOS/Linux kurulum dosyalarını otomatik üreten iş akışı
```

Ayarlar ve sesler şurada tutulur:

| Platform | Klasör |
|---|---|
| Windows | `%APPDATA%\com.renstek.announce\` |
| macOS | `~/Library/Application Support/com.renstek.announce/` |
| Linux | `~/.local/share/com.renstek.announce/` |

## Kurulum (geliştirici makinesi)

1. Rust: https://rustup.rs
2. Tauri ön gereksinimleri: https://v2.tauri.app/start/prerequisites/
   - Windows: Visual Studio Build Tools (C++), WebView2 (Windows 10/11'de hazır)
   - macOS: Xcode Command Line Tools
   - Linux (Ubuntu/Debian):
     ```
     sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev \
                      librsvg2-dev libasound2-dev build-essential pkg-config
     ```
3. Tauri CLI: `cargo install tauri-cli --version "^2"`

## Çalıştırma ve paketleme

```
cargo tauri dev      # geliştirme modunda aç
cargo tauri build    # kurulum dosyası üret
```

`cargo tauri build` çıktısı `target/release/bundle/` altındadır:
Windows `.msi` / `.exe`, macOS `.app` / `.dmg`, Linux `.deb` / `.AppImage` / `.rpm`.

Her işletim sisteminin paketi kendi işletim sisteminde üretilir. Yeni sürüm çıkarmak için
`Cargo.toml` ve `src-tauri/tauri.conf.json` içindeki sürümü artırıp `v0.2.0` gibi bir
etiket (tag) gönderin; `.github/workflows/release.yml` Windows, macOS, Linux ve Android
paketlerini derleyip GitHub Release olarak yayınlar.

Testler: `cargo test`

Arayüzü derlemeden görmek için `ui/index.html` dosyasını tarayıcıda açabilirsiniz;
örnek verilerle çalışan bir önizleme modu açılır.

## Mobil (Android / iOS)

Kod mobil derlemeye hazır (`lib.rs` içinde `mobile_entry_point`, tepsi yalnızca masaüstünde).

```
cargo tauri icon src-tauri/icons/source-1024.png   # mobil ikonları da üretir
cargo tauri android init && cargo tauri android dev   # Android Studio + NDK gerekir
cargo tauri ios init && cargo tauri ios dev           # yalnızca macOS + Xcode
```

**Önemli sınırlama:** Telefonlar arka planda çalışan uygulamaları kapatır.

- **Android:** Uygulama ön plandayken zil sorunsuz çalar. Ekran kilitliyken de güvenilir
  çalması için bir sonraki sürümde *Foreground Service* + *AlarmManager* eklenmeli.
- **iOS:** Apple, uygulamanın arka planda kendi kendine ses çalmasına izin vermez.
  Pratik çözümler: (a) cihazı zil cihazı olarak ekranı açık bırakmak (*Rehberli Erişim*),
  ya da (b) özel sesli yerel bildirimler (en fazla 30 sn ses).

Bu yüzden okullarda asıl kurulum olarak **Windows/Linux mini PC veya Raspberry Pi +
anfi** öneririm; telefon/tablet uygulaması yönetim ve yedek amaçlı daha uygundur.

## Sonraki sürüm için fikirler

- Bilgisayar açılınca otomatik başlama (`tauri-plugin-autostart`)
- Hazır şablonlar (ilkokul / ortaokul / lise ders saatleri)
- Tatil takvimi (resmî tatillerde otomatik sessiz)
- Mikrofondan canlı anons (kumandadan ana üniteye)
- İnternet üzerinden (okul dışından) erişim için Renstek bulut bağlantısı
- Bir merkezden birden çok okulu yönetme (Renstek bulut paneli)
