<p align="center">
  <img src="src-tauri/icons/128x128@2x.png" alt="Vmarket" width="72" />
</p>

<h1 align="center">Vmarket</h1>

<p align="center">
  <a href="https://github.com/ilhansamiadakli-cpu/Vmarket/actions/workflows/ci.yml"><img src="https://github.com/ilhansamiadakli-cpu/Vmarket/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
  · <strong>Sürüm:</strong> v2.5.0
  · <strong>Lisans:</strong> <a href="LICENSE">MIT</a>
  · <strong>Mimari Harita:</strong> <a href="docs/ARCHITECTURE.md">docs/ARCHITECTURE.md</a>
</p>

**Vmarket**, tek kullanıcılı, **yerel-öncelikli (*local-first*)**, sunucu veya hesap gerektirmeyen bir **macOS + Android (Tauri v2)** market fiyat kıyaslama, sepet optimizasyonu ve aktüel takip uygulamasıdır.

**A101, BİM, ŞOK ve Migros** fiyatlarını seçili konumdaki yakın şubelere göre normalize birim fiyat (`TL/kg`, `TL/L`, `TL/adet`) üzerinden karşılaştırır; **Tek Market** ile **Bölünmüş Sepet** planlarını (varsayılan: maks. 2 market / min. 50 TL tasarruf) hesaplar; **BİM, Migros ve ŞOK** haftalık aktüel fırsatlarını sıfır bildirimle tek sekmede sunar. Tüm veriler yerel SQLite (`WAL` + `FTS5`) üzerinde saklanır; ağ yokken önbellekten anında çalışır ve istenirse ücretsiz bir Turso (libSQL) veritabanı ile cihazlar arasında artımlı olarak eşitlenir.

---

## Ekran Görüntüleri ve Demo (v2.5.0)

| Arama, Aktüel Rozet & 30 Günlük Geçmiş | Market Defteri, Şablonlar & Bölünmüş Sepet | Aktüel Sekmesi (BİM · Migros · ŞOK) |
| :---: | :---: | :---: |
| ![Arama, Aktüel Rozet ve 30 Günlük Fiyat Geçmişi](docs/media3.0/macos-search-v2.5.png) | ![Market Defteri, Şablonlar ve Bölünmüş Sepet Optimizasyonu](docs/media3.0/macos-basket-v2.5.png) | ![Aktüel Sekmesi: BİM, Migros ve ŞOK Fırsatları](docs/media3.0/macos-aktuel-v2.5.png) |

### Kullanım Akışı (Demo)

![Vmarket v2.5.0 Kullanım Demosu](docs/media3.0/demo-flow-v2.5.gif)

---

## Sürüm Özeti (v1.0 → v2.5.0)

- **v1.0–v1.3.1:** 4 zincir markette birim fiyat kıyaslaması (`TL/kg`, `TL/L`, `TL/adet`), 30 günlük delta fiyat geçmişi ve sahte indirim kontrolü, **81 il / 973 ilçe** %100 offline konum seçici, tekrar kullanılabilir sepet şablonları, `Semaphore(3)` ile izole paralel fiyat yenileme (`>6 saat` bayat kalem kontrolü), düz metin/WhatsApp sepet paylaşımı ve uygulama içi 10 snapshot'lık yerel JSON yedek geçmişi.
- **v2.0:** Ayrı **Aktüel** sekmesi (`⌘3` / `Ctrl+3`, sıfır bildirim): **BİM, Migros ve ŞOK** katalogları market/tarih/metin filtresi ve tek tıkla deftere/şablona ekleme desteğiyle birleştirildi.
  > **Not (A101 Aktüel):** `a101.com.tr` aktüel sayfaları Cloudflare Managed Challenge (`HTTP 403`) koruması arkasında olduğundan saf HTTP aktüel adaptörü kapsam dışındadır; standart A101 mağaza fiyatları `marketfiyati.org.tr` üzerinden kesintisiz çekilir.
- **v2.0.1–v2.3:** Atomik **Hrana v2** Turso pipeline transaction akışı (ayrı `BEGIN` → chunk'lar → doğrulama sonrası ayrı `COMMIT`, hata durumunda `ROLLBACK`), şablon bulut senkronizasyonu (`0008_sync_basket_templates.sql`), geçmiş tarihli fiyat kayıtları için `price_history.sync_dirty` takibi (`0009_price_history_sync_dirty.sql`), geri yükleme öncesi otomatik güvenlik snapshot'ı, sıfır ek bağımlılıklı rotasyonlu ve hassas veri maskelemeli `logging.rs` altyapısı, Node 24 uyumlu GitHub Actions CI.
- **v2.4–v2.5.0:** Şablon mutasyonlarında arka plan sync tetiklemesi ve `triggerSync` sonrası şablon yenilemesi, bölünmüş sepet metninde dinamik market sayısı, sıkı alt-tip muadil koruması (*Kaşar* yokken *Lor* önerilmez; *Kaşar ↔ Tost* gibi doğal ikameler korunur), kataloğa eşleşmeyen aktüel fırsatların `price_history` kirletmeden bellek-içi `StoreOffer` ile optimizasyonda fiyatlanması, özel Vmarket ikonu (macOS + Android + favicon), Aktüel görsel CSP izin listesi + BİM URL normalizasyonu ve kırık görsel için `ProductImage` monogram yedeği.

---

## Mimari Özet

Uygulama üç katmana sıkı biçimde ayrılmıştır: `src/core/` içinde CSS/UI bileşeni, `src/ui/` içinde fiyat matematiği veya optimizasyon mantığı, `src-tauri/src/domain/` içinde ağ/SQLite bağımlılığı bulunmaz. Ayrıntılar için [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) belgesine bakın.

```mermaid
flowchart LR
    UI["src/ui/ (Arama, Market Defteri, AktuelView, ProductImage + tokens.css)"] <--> Core["src/core/ (Store, IPC, tr-locations.json, share.ts)"]
    Core <--> IPC["Tauri v2 IPC (Standart AppError Sözleşmesi)"]
    IPC --> Services["src-tauri/src/services/ (Search, Basket, Aktuel, Sync, Backup)"]
    Services --> Adapters["adapters/ (marketfiyati, bim_aktuel, migros_aktuel, sok_aktuel)"]
    Services --> Domain["domain/ (optimizer, normalizer, history, models)"]
    Services --> Logging["logging.rs (Rotasyonlu & Maskelemeli tracing)"]
    Services --> Storage["StorageRepository Trait"]
    Storage --> SQLite["Yerel SQLite (rusqlite bundled, WAL + FTS5, 0001..0009)"]
    Services -. "Opsiyonel Atomik Hrana v2 HTTPS /v2/pipeline" .-> Turso["Turso (libSQL)"]
```

- **Neden Tauri v2?** İşletim sisteminin yerleşik WebView bileşenini ve Rust çekirdeğini kullanarak düşük bellek tüketimi ve küçük paket boyutu sunar: macOS `aarch64` `.dmg` **~9.6 MB**, Android `arm64-v8a` `.apk` **~25 MB**.
- **Dayanıklılık & Güvenlik:** Tüm komutlar standart `AppError` (`NET_OFFLINE`, `NET_TIMEOUT`, `ADAPTER_RATE_LIMITED`, `ADAPTER_SCHEMA_DRIFT`, `LOCATION_NO_BRANCH`, `SYNC_DEFERRED`, `OPT_PARTIAL_STOCK`) döner; `src-tauri/src/` genelinde **`0`** `unwrap(` bulunur. Loglar `app_data_dir/logs/vmarket.log` altında `1 MiB × 3` rotasyonla saklanır ve JWT/Bearer/token alanlarını otomatik maskeler.

---

## Kurulum (Son Kullanıcı)

Vmarket'i derlemeden kullanmak için [GitHub Releases](https://github.com/ilhansamiadakli-cpu/Vmarket/releases) sayfasından sürümünüze uygun paketi indirin (Android güncellemelerini otomatik takip etmek için isteğe bağlı olarak **Obtainium** kullanabilirsiniz):

- **Tek cihazda sıfır kurulum:** Hesap, sunucu, URL veya şifre gerekmez. Uygulamayı açıp il/ilçenizi seçmeniz yeterlidir.
- **İsteğe bağlı bulut eşitleme:** macOS ve Android arasında liste, şablon, konum profili ve fiyat geçmişini eşitlemek isterseniz, üst çubuktaki bulut simgesinden kendi ücretsiz Turso veritabanı URL ve Auth Token bilginizi girebilirsiniz.
- **Android (`.apk`):** İndirilen `Vmarket-android-arm64.apk` dosyasını açtığınızda cihazınız *"Bilinmeyen uygulamalara izin ver"* onayı isteyebilir; izin verip kurulumu tamamlayın.
- **macOS (`.dmg`):** `Vmarket-macos.dmg` içinden `Vmarket.app`'i `Applications` klasörüne sürükleyin. İlk açılışta Apple geliştirici imzası olmadığı için Gatekeeper uyarısı görürseniz **Sistem Ayarları → Gizlilik ve Güvenlik → Yine de Aç** seçeneğini kullanın.

---

## Hızlı Geliştirici Kurulumu

### Ön Gereksinimler
- **Genel:** Rust (`rustc` / `cargo`, edition 2021), Node.js (v22/v24+), `pnpm` (v12)
- **Android APK derlemesi için ek olarak:** JDK 21, Android SDK (`platform-tools`, `build-tools`, `platforms`), Android NDK ve `rustup target add aarch64-linux-android`

### Geliştirme, Test ve Paketleme
```bash
pnpm install

make dev          # Masaüstü geliştirme sunucusu (pnpm tauri dev)
make dev-mobile   # Masaüstünde telefon genişliği (390x844) mobil görünüm testi

make test         # 102 Rust offline birim/fixture testi + 27 Vitest testi (0 unwrap)
make verify       # test + pnpm build + Android aarch64 cargo check

make dmg          # macOS release .dmg (~9.6 MB) -> Çıktı/Vmarket-macos.dmg
make apk          # İmzalı Android arm64 APK (~25 MB) + apksigner doğrulaması -> Çıktı/Vmarket-android-arm64.apk
```

### Android Release İmzalama ve Güvenlik Özeti
- `src-tauri/gen/android/app/build.gradle.kts`, git tarafından izlenmeyen `src-tauri/gen/android/key.properties` dosyasını koşullu okur (yoksa derleme kırılmaz).
- Keystore dosyasını repo **dışında** (`~/.vmarket/vmarket-release.keystore`, `0600` izinli) saklayın ve `key.properties` içine `storeFile`, `storePassword`, `keyAlias`, `keyPassword` alanlarını tanımlayın.
- `.gitignore` kuralları `Çıktı/`, `*.apk`, `*.dmg`, `*.keystore`, `*.jks`, `key.properties`, `local.properties` ve `*.db` dosyalarını dışlar.

---

## Yol Haritası

### v3.0
- %100 açık kaynak kamera barkod okuyucu (kapalı ML SDK'ları olmadan)
- İleri fiyat geçmişi görselleştirmeleri ve grafik filtreleri
- Olası iOS derlemesi

*(Dağıtım kanalı: **GitHub Releases** + isteğe bağlı **Obtainium**.)*

---

## Veri Kaynakları ve Yasal Uyarı

Vmarket'in **A101, BİM, ŞOK, Migros** veya **marketfiyati.org.tr** ile hiçbir resmi bağı, ortaklığı, sponsorluğu veya ticari ilişkisi yoktur.

Bu proje yalnızca kişisel kullanım ve eğitim amaçlı geliştirilmiş açık kaynaklı ([MIT](LICENSE)) bir araçtır. Uygulamada görüntülenen ürün adları, fiyatlar, şube bilgileri ve haftalık aktüel fırsatlar yalnızca bilgilendirme amaçlı sunulur; raf/kasa fiyatlarıyla farklılık gösterebilir. Tüm marka adları ve ticari markalar ilgili hak sahiplerine aittir.
