# Vmarket

[![CI](https://github.com/ilhansamiadakli-cpu/Vmarket/actions/workflows/ci.yml/badge.svg)](https://github.com/ilhansamiadakli-cpu/Vmarket/actions/workflows/ci.yml)
**Lisans:** [MIT](LICENSE)

A101, BİM, ŞOK ve Migros fiyatlarını seçili konumdaki yakın şubelere göre karşılaştıran, birim fiyat (`TL/kg`, `TL/L`, `TL/adet`) temelli `Muadil` eşleştirmesi ve varsayılan olarak en fazla 2 market / en az 50 TL tasarruf eşikli sepet optimizasyonu yapan, offline-first macOS ve Android (Tauri v2) uygulaması.

Tüm veriler yerel SQLite (WAL + FTS5) üzerinde tutulur; ağ yokken önbellekten anında çalışır ve istenirse ücretsiz bir Turso (libSQL) veritabanı üzerinden macOS ile Android arasında artımlı olarak senkronize edilir.

---

## Öne Çıkan Özellikler

- **Hibrit Arama & Temiz İlk 20:** Yazılan ürünler gün içi önbellekli (4 saat TTL, şube listesi 24 saat TTL) canlı sorgulanır; ağ kesildiğinde yerel FTS5 indeksinden anında sonuç döner. Hızlı erişim (İlk 20) ızgarası yarım aramaları kaydetmez; yalnızca gerçekten tıklanan veya sepete eklenen ürünleri toplar.
- **Market Defteri & Sepet Optimizasyonu:** Çok kalemli alışveriş listesinde adet, kısa not, markette *alındı* işareti ve **Kalan tutar** takibi yapılır. Motor aynı anda **En Ucuz Tek Market** ve **Bölünmüş Sepet** (varsayılan: maks. 2 market, min. 50 TL tasarruf) planlarını hesaplar; birebir ürün bulunmadığında aynı kategori ve yakın gramajdaki en ucuz seçeneği `Muadil` rozetiyle önerir.
- **30 Günlük Delta Fiyat Geçmişi & Sahte İndirim Kontrolü:** Fiyatlar üzerine yazılmaz; yalnızca fiyat değiştiğinde yeni satır ekleyen (append-only delta) zaman serisi tutulur. 30 günlük en düşük/ortalama/en yüksek metrikleri ve sahte indirim kontrolü ürün detayında gösterilir.
- **BİM Haftalık Aktüel Rozetleri (Sıfır Bildirim):** Push bildirimi veya sistem bildirimi gönderilmez. Haftalık aktüel fırsatlar (6 saat TTL) yalnızca eşleşen ürün kartının altında tek satırlık sade bir rozetle (ör. `Cuma BİM 289 ₺`) görünür.
- **Modüler Konum Profilleri:** Birden fazla konum profili (ör. *Ev*, *İş*) kaydedilebilir ve tek tıkla geçiş yapılabilir.
- **Opsiyonel Cihazlar Arası Senkronizasyon:** Yerel `rusqlite` veritabanı bozulmadan, Turso HTTP `/v2/pipeline` üzerinden konum profilleri, Market Defteri, İlk 20, optimizasyon ayarları ve fiyat geçmişi artımlı olarak eşitlenir. Yapılandırılmazsa uygulama %100 yerel çalışır.
- **Hızlı Araç UX & Tema Desteği:** Koyu/Açık tema (`tokens.css`, `localStorage` kalıcılığı), masaüstünde bağımsız kaydırılabilir split-view + klavye kısayolları (`/`, `Esc`, `↑`/`↓`, `Cmd/Ctrl+1/2`), mobilde başparmak bölgesinde alt arama/gezinme çubuğu ve 44px dokunma hedefleri.

---

## Ekran Görüntüleri ve Demo

Görseller ve kısa kullanım kayıtları `docs/media/` klasöründe tutulur:

<!--
Medya ekleme rehberi:
1. Aşağıdaki dosyaları `docs/media/` altına kaydedin:
   - `macos-split-view.png`        (Masaüstü arama + ürün detay + 30 günlük fiyat geçmişi)
   - `market-defteri-optimizer.png` (Market Defteri + Tek Market vs. 2 Market optimizasyonu)
   - `android-thumb-ux.png`        (Android alt arama çubuğu + aktüel rozet görünümü)
   - `demo-flow.gif`               (Kısa uçtan uca kullanım akışı)
2. Aşağıdaki yorum bloğunu kaldırın:

| Masaüstü Split-View | Market Defteri Optimizasyonu | Android Mobil Görünüm |
| :---: | :---: | :---: |
| ![Masaüstü Split-View](docs/media/macos-split-view.png) | ![Market Defteri](docs/media/market-defteri-optimizer.png) | ![Android Mobil](docs/media/android-thumb-ux.png) |

![Kullanım Demosu](docs/media/demo-flow.gif)
-->

> `docs/media/` medya dosyaları eklendikten sonra yukarıdaki tablo doğrudan etkinleştirilebilir.

---

## Nasıl Çalışır? (Mimari)

Uygulama üç katmana sıkı biçimde ayrılmıştır; `src/core/` içinde hiçbir CSS/UI kodu, `src/ui/` içinde hiçbir iş mantığı veya fiyat matematiği bulunmaz:

```mermaid
flowchart LR
    UI["src/ui/ (Değiştirilebilir Sunum + tokens.css)"] <--> Core["src/core/ (Headless Store, IPC, Sıralama)"]
    Core <--> IPC["Tauri v2 IPC (Standart AppError Sözleşmesi)"]
    IPC --> Services["src-tauri/src/services/ (Search, Basket, Aktuel, Sync)"]
    Services --> Adapters["MarketSourceAdapter / AktuelSourceAdapter (6 sn timeout)"]
    Services --> Optimizer["domain/optimizer + normalizer + history"]
    Services --> Storage["StorageRepository Trait"]
    Storage --> SQLite["Yerel SQLite (rusqlite bundled, WAL + FTS5)"]
    Services -. "Opsiyonel HTTPS /v2/pipeline" .-> Turso["Turso (libSQL)"]
```

### Neden Electron Yerine Tauri v2?
- **Küçük paket boyutu ve düşük bellek:** Chromium + Node.js çalışma zamanı paketlemek yerine işletim sisteminin yerleşik WebView bileşenini (macOS WKWebView, Android WebView) ve Rust çekirdeğini kullanır. Release çıktı boyutları: macOS `aarch64` `.dmg` **~6.2 MB**, Android `arm64-v8a` `.apk` **~22 MB**.
- **Tek çekirdek, iki platform:** Tüm ağ istekleri (`reqwest` + `rustls-tls`, 3 sn bağlantı / 6 sn toplam timeout, `CancellationToken`), SQLite (`rusqlite` bundled), birim fiyat normalizasyonu ve sepet optimizasyonu `src-tauri/src/lib.rs` üzerinden hem macOS hem Android için derlenir.
- **Dayanıklılık sözleşmesi:** Tüm Tauri komutları standart `AppError` (`NET_OFFLINE`, `NET_TIMEOUT`, `ADAPTER_RATE_LIMITED`, `ADAPTER_SCHEMA_DRIFT`, `LOCATION_NO_BRANCH`, `SYNC_DEFERRED`, `OPT_PARTIAL_STOCK`) döndürür; tek bir kaynağın yavaşlaması diğerlerini bloklamaz.

### Dizin Yapısı
- `src/core/` — Tauri `invoke` istemcisi, TypeScript tipleri, debounce + iptal yönetimli `MarketRadarStore`, birim fiyat sıralaması ve Vitest testleri.
- `src/ui/` — Değiştirilebilir React 19 sunum bileşenleri ve `tokens.css` tema değişkenleri.
- `src-tauri/src/adapters/` — İzole market ve BİM aktüel adaptörleri (offline HTML/JSON fixture testli).
- `src-tauri/src/domain/` — Türkçe gramaj/birim normalizasyonu, 30 günlük fiyat geçmişi analizi ve sepet optimizasyon motoru.
- `src-tauri/src/storage/` — `StorageRepository` trait'i, `SqliteRepository` ve SQL migration'ları (`src-tauri/migrations/0001..0004`).
- `src-tauri/src/services/` — Arama, Market Defteri, aktüel rozet eşleştirme ve Turso HTTP artımlı senkronizasyon servisi.

---

## Nasıl Kullanılır? (Hızlı Kullanım Akışı)

1. **Konum profili seç:** Üst çubuktaki konum menüsünden bir konum profili ekle (etiket, il, ilçe, enlem/boylam ve arama yarıçapı) ve aktif et.
2. **Ürün ara ve `+ Ekle`:** Arama çubuğuna ürün adını yaz (ör. `kaşar peyniri`), sonuçları birim fiyata (`TL/kg`, `TL/L`) göre tara, 30 günlük geçmiş ve BİM aktüel rozetini gör, tek tıkla Market Defteri'ne ekle.
3. **Market Defteri'nde optimize et:** `Market Defteri` sekmesinde adet/not düzenle; **Tek Market** ile **Bölünmüş Sepet** (maks. 2 market / 50 TL tasarruf eşiği) önerisini, `Muadil` eşleştirmelerini ve markette ürün işaretledikçe güncellenen **Kalan tutar** bilgisini takip et.
4. **İsteğe bağlı senkronizasyon:** Üst çubuktaki bulut simgesinden kendi Turso veritabanı URL (`libsql://...` veya `https://...`) ve Auth Token bilgini girerek macOS ile Android arasında otomatik arka plan eşitlemesini etkinleştir.

---

## Geliştirici Kurulumu, Testler ve Derleme

### Ön Gereksinimler
- **Genel:** Rust (`rustc` / `cargo`, edition 2021), Node.js (v20+), `pnpm`
- **Android APK derlemesi için ek olarak:** JDK 17+, Android SDK (`platform-tools`, `build-tools`, `platforms`), Android NDK ve `rustup target add aarch64-linux-android`

### Kurulum ve Geliştirme
```bash
pnpm install
make dev          # veya: pnpm tauri dev
```

### Offline Test ve Doğrulama
Tüm birim ve fixture testleri internete çıkmadan çalışır (**46** Rust testi + **12** Vitest çekirdek testi):

```bash
# Tüm Rust + Frontend testleri
make test
# Eşdeğeri:
cargo test --manifest-path src-tauri/Cargo.toml
pnpm test

# Testler + TypeScript/Vite üretim derlemesi + Android aarch64 çapraz derleme kontrolü
make verify
# Eşdeğeri:
pnpm build
cargo check --manifest-path src-tauri/Cargo.toml --target aarch64-linux-android
```

### macOS `.dmg` ve Android `.apk` Paketleme
```bash
# macOS release .dmg üret ve Çıktı/Vmarket-macos.dmg olarak kopyala
make dmg          # veya: pnpm tauri build --bundles dmg

# İmzalı Android arm64 APK üret, apksigner ile doğrula ve Çıktı/Vmarket-android-arm64.apk olarak kopyala
make apk
```

Gerektiğinde SDK/NDK yollarını ortam değişkenleriyle geçebilirsiniz:
```bash
ANDROID_HOME=/path/to/android-sdk NDK_HOME=/path/to/android-ndk make apk
```

### Android Release İmzalama ve Güvenlik Notu
- `src-tauri/gen/android/app/build.gradle.kts`, repo içinde git tarafından izlenmeyen `src-tauri/gen/android/key.properties` dosyasını koşullu olarak okur. Bu dosya yoksa derleme kırılmaz (imzasız/debug akışı sürer).
- Release keystore dosyasını repo **dışında** (ör. `~/.vmarket/vmarket-release.keystore`, `0600` izinli) oluşturup `src-tauri/gen/android/key.properties` içine şu biçimde tanımlayın:
  ```properties
  storeFile=/path/to/vmarket-release.keystore
  storePassword=...
  keyAlias=vmarket-release
  keyPassword=...
  ```
- `.gitignore` kuralları `Çıktı/`, `*.apk`, `*.dmg`, `*.keystore`, `*.jks`, `key.properties`, `local.properties` ve `*.db` dosyalarını dışlar. Turso Auth Token yalnızca yerel uygulama veri dizinindeki `sync_config.json` dosyasında (`0600` izinli) saklanır; loglara veya hata mesajlarına yazılmaz.

### Disk Temizliği
```bash
make clean-release   # Yalnızca release/aarch64 ve Android app/build temizler (target/debug ve Çıktı/ korunur)
make clean-all       # Tüm Rust target ve Android build/.gradle önbelleğini temizler (Çıktı/ ve keystore korunur)
```

---

## Yol Haritası (v1.1+)

- A101, ŞOK ve Migros haftalık aktüel broşür adaptörlerinin eklenmesi (`AktuelSourceAdapter` üzerinden)
- Market Defteri'nde sabitlenmiş (pin) favori şablon listeleri (ör. *Haftalık Temel*, *Kahvaltılık*)
- Barkod okuma ile hızlı ürün sorgulama ve fiyat geçmişine erişim (Android)
- Konum profili eklerken adres/ilçe araması ile otomatik koordinat doldurma
- İsteğe bağlı yerel JSON yedek dışa/içe aktarma

---

## Veri Kaynakları ve Yasal Uyarı

Vmarket'in **A101, BİM, ŞOK, Migros** veya **marketfiyati.org.tr** ile hiçbir resmi bağı, ortaklığı, sponsorluğu veya ticari ilişkisi yoktur.

Bu proje yalnızca kişisel kullanım ve eğitim amaçlı geliştirilmiş açık kaynaklı ([MIT](LICENSE)) bir araçtır. Uygulamada görüntülenen ürün adları, fiyatlar, şube bilgileri ve haftalık aktüel fırsatlar yalnızca bilgilendirme amaçlı sunulur; raf/kasa fiyatlarıyla farklılık gösterebilir. Tüm marka adları ve ticari markalar ilgili hak sahiplerine aittir.
