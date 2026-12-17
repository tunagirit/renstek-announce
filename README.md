# Renstek Announce v0.1

Saatli zil ve anons uygulaması. Belirlenen saatte, seçilen günlerde, seçilen ses dosyasını
(ör. teneffüs zili) çalar. Rust + Tauri 2 ile yazıldı; tek kod tabanından Windows, macOS,
Linux, Android ve iOS hedeflenir.

## Bu sürümde neler var

- Zil ekleme, düzenleme, silme, tek tek açma/kapama
- Gün seçimi (Hafta içi / Her gün kısayolları)
- Ses kütüphanesi: MP3, WAV, OGG, FLAC, M4A. Dosyalar uygulama klasörüne **kopyalanır**;
  orijinal dosya silinse ya da taşınsa da zil çalar.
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

## Klasör yapısı

```
crates/announce-core/   Zamanlama ve veri modeli (platformdan bağımsız, testli)
src-tauri/              Uygulama: ses çalma, zamanlayıcı, tepsi, komutlar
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

Her işletim sisteminin paketi kendi işletim sisteminde üretilir. Üç masaüstü paketini tek
seferde almak için projeyi GitHub'a yükleyip `v0.1.0` gibi bir etiket (tag) gönderin;
`.github/workflows/release.yml` hepsini derleyip taslak bir GitHub Release'e koyar.

Testler: `cargo test -p announce-core`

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
- Mikrofondan canlı anons
- Bir merkezden birden çok okulu yönetme (Renstek bulut paneli)
