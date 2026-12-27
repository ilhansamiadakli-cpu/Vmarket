# Vmarket

[![CI](https://github.com/ilhansamiadakli-cpu/Vmarket/actions/workflows/ci.yml/badge.svg)](https://github.com/ilhansamiadakli-cpu/Vmarket/actions/workflows/ci.yml)
**Lisans:** [MIT](LICENSE) · **Mimari Harita:** [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)

A101, BİM, ŞOK ve Migros fiyatlarını seçili konumdaki yakın şubelere göre karşılaştıran, birim fiyat (`TL/kg`, `TL/L`, `TL/adet`) temelli `Muadil` eşleştirmesi ve varsayılan olarak en fazla 2 market / en az 50 TL tasarruf eşikli sepet optimizasyonu yapan, **BİM · Migros · ŞOK** haftalık aktüel fırsatlarını tek sekmede sunan offline-first macOS ve Android (Tauri v2) uygulaması.

Tüm veriler yerel SQLite (WAL + FTS5) üzerinde tutulur; ağ yokken önbellekten anında çalışır ve istenirse ücretsiz bir Turso (libSQL) veritabanı üzerinden macOS ile Android arasında artımlı olarak senkronize edilir.

---

## Öne Çıkan Özellikler (v2.0)

- **Ayrı "Aktüel" Sekmesi (`⌘3` / `Ctrl+3`, Sıfır Bildirim):** BİM, Migros ve ŞOK aktüel/indirim katalogları tek ekranda toplanır. Market, tarih/kampanya ve anında metin içi filtreleme sunar. Her karttan tek tıkla Market Defteri'ne (kalıcı `✓ Defterde` + `− [adet] +` kontrolü) veya kayıtlı şablonlara (kalıcı `✓ Şablonda (N)` toggle) eklenebilir; yerel katalogda karşılığı varsa otomatik eşleştirilerek 4 market optimizasyonuna dahil edilir. Push veya sistem bildirimi gönderilmez.
  > **Not (A101 Aktüel):** `a101.com.tr` aktüel sayfaları Cloudflare Managed Challenge (`HTTP 403`) koruması arkasında olduğundan saf HTTP aktüel adaptörü kapsam dışındadır; standart A101 mağaza fiyatları `marketfiyati.org.tr` üzerinden kesintisiz çekilmeye devam eder.
- **Hibrit Arama & Temiz İlk 20:** Yazılan ürünler gün içi önbellekli (4 saat TTL, şube listesi 24 saat TTL) canlı sorgulanır; ağ kesildiğinde yerel FTS5 indeksinden anında sonuç döner. Hızlı erişim (İlk 20) ızgarası yarım aramaları kaydetmez; yalnızca gerçekten tıklanan veya sepete eklenen ürünleri toplar.
- **81 İl / 973 İlçe %100 Offline Konum Seçici:** `src/core/data/tr-locations.json` üzerinden internete çıkmadan il/ilçe aramasıyla koordinatlar otomatik doldurulur; birden fazla konum profili (ör. *Trabzon / Of*, *Kahramanmaraş / Andırın*) kaydedilip tek tıkla geçiş yapılır.
- **Market Defteri, Tekrar Kullanılabilir Şablonlar & Sepet Optimizasyonu:** Çok kalemli alışveriş listesinde adet, kısa not, markette *alındı* işareti ve **Kalan tutar** takibi yapılır. Sık kullanılan listeler şablon olarak saklanır; ürün detayından veya `Aktüel` sekmesinden doğrudan şablona ürün eklenebilir ve şablonlar tek SQLite transaction içinde atomik olarak deftere uygulanır. Motor aynı anda **En Ucuz Tek Market** ve **Bölünmüş Sepet** (varsayılan: maks. 2 market, min. 50 TL tasarruf) planlarını hesaplar; birebir ürün yoksa aynı kategori ve yakın gramajdaki en ucuz ürünü `Muadil` rozetiyle önerir.
- **Kontrollü Paralel Fiyat Yenileme:** `SearchService::search_isolated` + `Semaphore(3)` ve `JoinSet` ile aktif aramayı iptal etmeden sepet fiyatları paralel yenilenir; açılış/arka plan kontrollerinde yalnızca **`>6 saat`** bayatlamış kalemler sessizce güncellenir.
- **Market Defteri Paylaşımı:** Aktif alışveriş listesi ve optimizasyon özeti `src/core/share.ts` ile sade metin / WhatsApp formatına çevrilir (`navigator.share` + pano yedeği).
- **Yerel JSON Yedekleme & Uygulama İçi Günlük Oto-Yedek Geçmişi:** Konum profilleri, Market Defteri, şablonlar, optimizasyon ayarları ve İlk 20 taşınabilir `.json` olarak dışa/içe aktarılır. Uygulama içi `backups/` geçmişinde en fazla **10 yedek** rotasyonla tutulur (24 saat soğuma süreli günlük oto-yedek); harici `.json` dosyaları birleştirerek (`Merge`), geçmiş snapshot'lar ise `sync_tombstones` korumalı değiştirerek (`ReplaceBasketAndTemplates`) geri yüklenir.
- **30 Günlük Delta Fiyat Geçmişi & Sahte İndirim Kontrolü:** Fiyatlar üzerine yazılmaz; yalnızca fiyat değiştiğinde yeni satır ekleyen (append-only delta) zaman serisi tutulur. 30 günlük en düşük/ortalama/en yüksek metrikleri ve sahte indirim kontrolü ürün detayında gösterilir.
- **Opsiyonel Cihazlar Arası Senkronizasyon:** Yerel `rusqlite` veritabanı bozulmadan, Turso HTTP `/v2/pipeline` (`server_rev` cursor + LWW) üzerinden konum profilleri, Market Defteri, İlk 20, optimizasyon ayarları ve fiyat geçmişi artımlı olarak eşitlenir. Yapılandırılmazsa uygulama %100 yerel çalışır.
- **Hızlı Araç UX & Tema Desteği:** Koyu/Açık tema (`tokens.css`, `localStorage` kalıcılığı), masaüstünde klavye kısayolları (`/`, `Esc`, `↑`/`↓`, `⌘1`/`⌘2`/`⌘3` veya `Ctrl+1/2/3`), mobilde başparmak bölgesinde 3 sekmeli alt gezinme çubuğu ve 44px dokunma hedefleri.

---

## Ekran Görüntüleri ve Demo (v2.0)

| Arama, Aktüel Rozet & 30 Günlük Geçmiş | Market Defteri, Şablonlar & Bölünmüş Sepet | Aktüel Sekmesi (BİM · Migros · ŞOK) |
| :---: | :---: | :---: |
| ![Arama, Aktüel Rozet ve 30 Günlük Fiyat Geçmişi](docs/mediav2.0/macos-search-v2.png) | ![Market Defteri, Şablonlar ve Bölünmüş Sepet Optimizasyonu](docs/mediav2.0/macos-basket-v2.png) | ![Aktüel Sekmesi: BİM, Migros ve ŞOK Fırsatları](docs/mediav2.0/macos-aktuel-v2.png) |

### Kullanım Akışı (Demo)

![Vmarket v2.0 Kullanım Demosu](docs/mediav2.0/demo-flow-v2.gif)

---

## Nasıl Çalışır? (Mimari)

Uygulama üç katmana sıkı biçimde ayrılmıştır; `src/core/` içinde hiçbir CSS/UI kodu, `src/ui/` içinde hiçbir iş mantığı veya fiyat matematiği bulunmaz. Detaylı akış ve sınır kuralları için [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) belgesine bakın:

```mermaid
flowchart LR
    UI["src/ui/ (Arama, Defter, AktuelView + tokens.css)"] <--> Core["src/core/ (Store, IPC, tr-locations.json, share.ts)"]
    Core <--> IPC["Tauri v2 IPC (Standart AppError Sözleşmesi)"]
    IPC --> Services["src-tauri/src/services/ (Search, Basket, Aktuel, Sync, Backup)"]
    Services --> Adapters["adapters/ (marketfiyati, bim_aktuel, migros_aktuel, sok_aktuel)"]
    Services --> Optimizer["domain/ (optimizer, normalizer, history, models)"]
    Services --> Storage["StorageRepository Trait"]
    Storage --> SQLite["Yerel SQLite (rusqlite bundled, WAL + FTS5, 0001..0007)"]
    Services -. "Opsiyonel HTTPS /v2/pipeline" .-> Turso["Turso (libSQL)"]
```

### Neden Electron Yerine Tauri v2?
- **Küçük paket boyutu ve düşük bellek:** Chromium + Node.js çalışma zamanı paketlemek yerine işletim sisteminin yerleşik WebView bileşenini (macOS WKWebView, Android WebView) ve Rust çekirdeğini kullanır. Release çıktı boyutları: macOS `aarch64` `.dmg` **~6.2 MB**, Android `arm64-v8a` `.apk` **~22 MB**.
- **Tek çekirdek, iki platform:** Tüm ağ istekleri (`reqwest` + `rustls-tls`, 3 sn bağlantı / 6 sn toplam timeout, `CancellationToken`), SQLite (`rusqlite` bundled), birim fiyat normalizasyonu ve sepet optimizasyonu `src-tauri/src/lib.rs` üzerinden hem macOS hem Android için derlenir.
- **Dayanıklılık sözleşmesi:** Tüm Tauri komutları standart `AppError` (`NET_OFFLINE`, `NET_TIMEOUT`, `ADAPTER_RATE_LIMITED`, `ADAPTER_SCHEMA_DRIFT`, `LOCATION_NO_BRANCH`, `SYNC_DEFERRED`, `OPT_PARTIAL_STOCK`) döndürür; tek bir kaynağın yavaşlaması diğerlerini bloklamaz (`src-tauri/src/` içinde `0` `unwrap(`).

### Dizin Yapısı
- `src/core/` — Tauri `invoke` istemcisi, TypeScript tipleri, debounce + iptal yönetimli `MarketRadarStore`, birim fiyat sıralaması, offline 81 il/973 ilçe veri seti (`tr-locations.json`), paylaşım biçimlendiricisi (`share.ts`) ve Vitest testleri.
- `src/ui/` — Değiştirilebilir React 19 sunum bileşenleri (`AktuelView.tsx`, `BasketTemplatesBar.tsx`, `ProductDetailPanel.tsx`, `SyncPopover.tsx` vb.) ve `tokens.css` tema değişkenleri.
- `src-tauri/src/adapters/` — İzole `marketfiyati`, `bim_aktuel`, `migros_aktuel` ve `sok_aktuel` adaptörleri (ortak Türkçe fiyat/tarih yardımcıları ve 4'er offline HTML/JSON fixture testi).
- `src-tauri/src/domain/` — Türkçe gramaj/birim normalizasyonu, 30 günlük fiyat geçmişi analizi ve sepet optimizasyon motoru.
- `src-tauri/src/storage/` — `StorageRepository` trait'i, modüler `SqliteRepository` (`locations`, `catalog`, `basket`, `templates`, `backup`, `aktuel`, `sync_store`) ve donmuş SQL migration'ları (`src-tauri/migrations/0001..0007`).
- `src-tauri/src/services/` — Arama (`search_isolated`), Market Defteri (`Semaphore(3)` paralel yenileme), Aktüel (Seçenek A katalog eşleştirme), Turso HTTP senkronizasyon ve non-blocking `Backup` servisleri.
- `docs/ARCHITECTURE.md` — Canlı mimari harita, veri akışları, donmuş migration ve F-Droid kısıtları.

---

## Nasıl Kullanılır? (Hızlı Kullanım Akışı)

1. **Konum profili seç:** Üst çubuktaki konum menüsünden 81 il / 973 ilçe çevrimdışı listesinden il ve ilçeni seçerek profilini kaydet (koordinatlar otomatik dolar).
2. **Ürün ara & birim fiyat kıyasla (`⌘1` / `Ctrl+1`):** Arama çubuğuna ürün adını yaz (ör. `kaşar`), sonuçları birim fiyata (`TL/kg`, `TL/L`) göre tara, 30 günlük fiyat geçmişini ve aktüel rozetlerini gör; tek tıkla Market Defteri'ne veya bir şablona ekle.
3. **Market Defteri, Şablonlar & Paylaşım (`⌘2` / `Ctrl+2`):** Sık aldığın ürünleri şablon olarak kaydet veya tek tıkla deftere uygula. **Tek Market** ile **Bölünmüş Sepet** (maks. 2 market / 50 TL tasarruf eşiği) önerisini, `Muadil` eşleştirmelerini ve **Kalan tutar** bilgisini takip et; tek tıkla **Paylaş** ile listeyi düz metin/WhatsApp olarak gönder.
4. **Aktüel fırsatları tara (`⌘3` / `Ctrl+3`):** BİM, Migros ve ŞOK indirimlerini market, tarih veya metin filtresiyle süz; tek tıkla `+ Deftere Ekle` (`✓ Defterde` + adet kontrolü) veya `Şablona Ekle` (`✓ Şablonda` toggle) ile listene dahil et.
5. **Yerel yedekleme & opsiyonel Turso senkronizasyonu:** Üst çubuktaki bulut simgesinden uygulama içi günlük yedek geçmişini yönet, başka cihaza taşımak için `.json` dışa/içe aktar veya kendi Turso veritabanı URL ve Auth Token bilginle macOS ↔ Android eşitlemesini aç.

---

## Geliştirici Kurulumu, Testler ve Derleme

### Ön Gereksinimler
- **Genel:** Rust (`rustc` / `cargo`, edition 2021), Node.js (v20+), `pnpm`
- **Android APK derlemesi için ek olarak:** JDK 17+, Android SDK (`platform-tools`, `build-tools`, `platforms`), Android NDK ve `rustup target add aarch64-linux-android`

### Kurulum ve Geliştirme
```bash
pnpm install
make dev          # Masaüstü geliştirme sunucusu (pnpm tauri dev)
make dev-mobile   # Masaüstünde telefon genişliği (390x844) mobil görünüm testi
```

### Offline Test ve Doğrulama
Tüm birim ve fixture testleri internete çıkmadan çalışır (**74** Rust birim/fixture testi + **25** Vitest çekirdek testi, `src-tauri/src/` içinde **`0`** `unwrap(`):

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

## Yol Haritası

### v2.5
- Özel Vmarket uygulama ikonu (macOS + Android)
- Gerçek Android cihazda canlı Turso senkronizasyon doğrulaması ve Android ekran görüntüleri
- F-Droid `fastlane/` metadata ve reproducible build hazırlığı

### v3.0
- Google ML Kit kullanmadan %100 açık kaynak kamera barkod okuyucu
- İleri fiyat geçmişi görselleştirmeleri
- Olası iOS derlemesi

---

## Veri Kaynakları ve Yasal Uyarı

Vmarket'in **A101, BİM, ŞOK, Migros** veya **marketfiyati.org.tr** ile hiçbir resmi bağı, ortaklığı, sponsorluğu veya ticari ilişkisi yoktur.

Bu proje yalnızca kişisel kullanım ve eğitim amaçlı geliştirilmiş açık kaynaklı ([MIT](LICENSE)) bir araçtır. Uygulamada görüntülenen ürün adları, fiyatlar, şube bilgileri ve haftalık aktüel fırsatlar yalnızca bilgilendirme amaçlı sunulur; raf/kasa fiyatlarıyla farklılık gösterebilir. Tüm marka adları ve ticari markalar ilgili hak sahiplerine aittir.
