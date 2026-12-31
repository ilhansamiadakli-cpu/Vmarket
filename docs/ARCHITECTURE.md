# Vmarket — Canlı Mimari Haritası

Bu belge, Vmarket'in güncel katman sınırlarını, ana veri akışlarını, modüler SQLite yapısını, donmuş migration politikasını ve F-Droid uyumluluk kısıtlarını özetler.

---

## 1. Katman Ayrımı ve Sınır Kuralları

```mermaid
flowchart TB
    subgraph Frontend ["Frontend (WebView)"]
        UI["src/ui/ (Arama, Market Defteri, AktuelView + tokens.css)"]
        Core["src/core/ (Headless Store, IPC, Sıralama, tr-locations.json, share.ts)"]
    end

    UI <--> Core
    Core <--> IPC["Tauri v2 IPC (Result<T, AppError>)"]

    subgraph RustCore ["src-tauri/src/ (Paylaşımlı lib.rs Çekirdeği)"]
        Services["services/ (Search, Basket, Aktuel, Sync, Backup)"]
        Domain["domain/ (normalizer, optimizer, history, models)"]
        Adapters["adapters/ (marketfiyati, bim_aktuel, migros_aktuel, sok_aktuel)"]
        Logging["logging.rs (Rotasyonlu & Maskelemeli tracing Subscriber)"]
        Storage["storage/ (StorageRepository Trait)"]
        SQLite["storage/sqlite/ (rusqlite bundled, WAL + FTS5)"]
    end

    IPC --> Services
    Services --> Domain
    Services --> Adapters
    Services --> Logging
    Services --> Storage
    Storage --> SQLite
    Adapters -. "HTTPS (3 sn bağlantı / 6 sn timeout)" .-> MarketAPIs["marketfiyati.org.tr, BİM, Migros & ŞOK Aktüel"]
    Services -. "Opsiyonel HTTPS /v2/pipeline (5 sn / 20 sn)" .-> Turso["Turso (libSQL)"]
```

### Değişmez Sınır Kuralları
- **`src/core/`:** Yalnızca Tauri `invoke` çağrıları, TypeScript tipleri, debounce + iptal yönetimli `MarketRadarStore`, birim fiyat sıralaması, hata çevirileri, çevrimdışı 81 il / 973 ilçe konum veri seti (`tr-locations.json`) ve sepet paylaşım biçimlendiricisini (`share.ts`) barındırır. **CSS veya UI bileşeni içeremez.**
- **`src/ui/`:** Yalnızca `src/core/` verisini ve aksiyonlarını tüketen değiştirilebilir sunum bileşenleri (`Arama`, `Market Defteri` ve 3. `Aktüel` sekmesi olan `AktuelView.tsx`) ile `tokens.css` (Koyu/Açık tema) dosyasını barındırır. **Sepet optimizasyonu, birim fiyat hesabı, `Muadil` seçimi veya fiyat geçmişi matematiği içermez.**
- **`src-tauri/src/domain/`:** Ağ ve veritabanından tamamen izole, saf ve deterministik iş mantığı (`normalizer.rs`, `optimizer.rs`, `history.rs`, `models.rs`).
- **`src-tauri/src/adapters/`:** Her market/aktüel kaynağı `MarketSourceAdapter` veya `AktuelSourceAdapter` trait'ini uygular; tek kaynağın çökmesi veya yavaşlaması diğer kaynakları iptal etmez (kısmi başarı). Tüm dış HTTP istekleri `connect_timeout = 3 sn`, `timeout = 6 sn` ve `CancellationToken` ile korunur; JSON/HTML parse işlemlerinde `unwrap()` / `expect()` / `panic!()` kullanılmaz.
- **`src-tauri/src/storage/`:** Tüm veri erişimi `StorageRepository` trait'i arkasındadır; iş mantığı doğrudan `rusqlite` sürücüsüne bağımlı değildir.
- **Standart Hata Sözleşmesi (`AppError`):** Frontend'e dönen tüm hatalar `{ code, message, retryable, source? }` biçimindedir. İzin verilen kodlar: `NET_OFFLINE`, `NET_TIMEOUT`, `ADAPTER_RATE_LIMITED`, `ADAPTER_SCHEMA_DRIFT`, `LOCATION_NO_BRANCH`, `SYNC_DEFERRED`, `OPT_PARTIAL_STOCK`.
- **Mobil/Masaüstü Ortak Giriş:** Tüm uygulama mantığı ve Tauri komutları `src-tauri/src/lib.rs` içinde tanımlıdır; `main.rs` yalnızca ince bir masaüstü başlatıcıdır.

---

## 2. Ana Veri Akışları

### 2.1. 2 Adımlı Konum/Şube ve 4 Saatlik Hibrit Arama
1. **Aktif konum profili:** `location_profiles` tablosundan tek aktif profil (`idx_location_profiles_single_active`) okunur.
2. **Adım 1 — 24 saat şube önbelleği:** `stores` tablosunda aktif profile ait ve `updated_at` yaşı ≤ 24 saat olan şubeler varsa yeniden `fetch_nearest_stores` çağrılmaz. Yoksa adaptörlerden en yakın şubeler çekilip `stores` içine kaydedilir.
3. **Adım 2 — 4 saat arama önbelleği:** `(location_profile_id, normalized_query)` anahtarıyla `search_cache` sorgulanır. Taze ise canlı HTTP isteği yapılmaz; teklifler ve aktif aktüel rozetler yerel SQLite'tan birleştirilerek döner.
4. **Canlı sorgu ve kısmi başarı:** Önbellek bayatsa veya `force_refresh` istendiyse, önceki arama `CancellationToken` ile iptal edilir; tüm `MarketSourceAdapter` kaynakları paralel sorgulanır. Gelen ürünler `products` (`ON CONFLICT DO UPDATE` — `INSERT OR REPLACE` yasak, FK cascade korumalı) ve `price_history` tablolarına yazılır.
5. **Çevrimdışı fallback:** Tüm adaptörler başarısız olursa önce süresi dolmuş `search_cache` (`is_stale = true`), o da yoksa Türkçe ASCII katlanmış `products_fts` (FTS5) yerel indeksi döndürülür.
6. **Temiz İlk 20 (`top_queries`):** Ham/debounce yarım aramalar `top_queries` tablosuna **asla yazılmaz**; yalnızca kullanıcının tıklayıp detayını açtığı (`record_product_view`) veya sepete eklediği (`add_basket_item`) gerçek ürünler (`canonical_product_key IS NOT NULL AND view_count > 0`) kaydedilir.

### 2.2. Market Defteri, Tekrar Kullanılabilir Şablonlar ve Bölünmüş Sepet Optimizasyonu
1. **Tek Aktif Market Defteri & Şablonlar:** `basket_items` (aynı `product_key` eklendiğinde `UNIQUE` indeks üzerinden adet artar) ve `optimizer_settings` (varsayılan: `max_stores = 2`, `min_savings_try = 50.0`) yüklenir. Sık kullanılan listeler `0007_basket_templates.sql` (`basket_templates` + `basket_template_items`, `storage/sqlite/templates.rs`) ile şablon olarak saklanır. Kullanıcı `BasketTemplatesBar.tsx` üzerinden seçili kalemlerle veya boş şablon oluşturabilir, şablonları atomik tek transaction ile aktif deftere uygulayabilir ve `ProductDetailPanel.tsx` içinden arama sonucundaki bir ürünü sepeti kirletmeden doğrudan bir şablona ekleyebilir.
2. **İzole Paralel Fiyat Yenileme:** `BasketService::refresh_prices_with_options`, `SearchService::search_isolated` kullanarak aktif aramanın iptal token'ını etkilemeden `Semaphore(3)` + `JoinSet` kontrollü paralellikle sepetteki kalemlerin fiyatlarını yeniler. `force = false` açılış/arka plan kontrollerinde yalnızca en son gözlemi **`>6 saat`** bayat olan kalemler sessizce güncellenir.
3. `get_profile_catalog_offers` aktif profildeki şubelerden aynı kategori ve mevcut ürün anahtarlarına ait aday havuzunu getirir.
4. `domain/optimizer.rs` tüm kıyaslamaları normalize birim fiyat (`TL/kg`, `TL/L`, `TL/adet`) üzerinden yapar:
   - **Birebir eşleşme** varsa doğrudan o ürün seçilir.
   - Yoksa aynı kategori, aynı birim tipi, `±35%` gramaj sınırı, **sıkı alt-tip koruması** (ayırt edici alt-tipi olan ürünlerde uyumsuz adaylara fallback yapılmaz — ör. zincirde *Kaşar* yoksa *Lor* seçilmez, ürün eksik sayılır; günlük doğal ikameler `SUBTYPE_EQUIVALENT_GROUPS` ile desteklenir: *Kaşar ↔ Tost*, *Ayçiçek ↔ Çiçek*, *Toz ↔ Kristal*, *Pilavlık ↔ Baldo ↔ Osmancık*; alt-tipsiz genel ürünlerde önce sade adaylar seçilir) ve shrinkflation koruması ile en ucuz aday seçilip **`Muadil`** olarak işaretlenir.
   - Eksik ürünler sessizce yutulmaz; `OPT_PARTIAL_STOCK` uyarısı ile listelenir.
5. **Tek Market vs. Bölünmüş Sepet:** En ucuz tek market ile en fazla `max_stores` marketli bölünmüş plan kıyaslanır (öneri açıklaması gerçek `split.chains.len()` market sayısını yazar). Tasarruf `min_savings_try` eşiğini karşılamıyorsa tek market önerilir. Markette alınan kalemler işaretlendikçe **Kalan tutar** güncellenir; `src/core/share.ts` planı paylaşılabilir düz metne biçimlendirir.

### 2.3. 30 Günlük Delta Fiyat Geçmişi
- `price_history` tablosu **append-only delta** mantığıyla çalışır: `(product_key, store_id)` için en son kayıtlı fiyat yeni fiyatla aynıysa (`|Δ| < 0.005`) yeni satır eklenmez, yalnızca `last_seen_at` güncellenir. Fiyat değiştiğinde yeni ULID kimlikli satır eklenir.
- `domain/history.rs` son 30 gün içindeki `min_30d`, `avg_30d`, `max_30d`, değişim yüzdesi ve sahte indirim (`is_fake_discount`) analizini üretir.

### 2.4. Çoklu Haftalık Aktüel Adaptörleri (BİM · Migros · ŞOK) ve Seçenek A Eşleştirme
- **Ortak yardımcılar (`src-tauri/src/adapters/mod.rs`):** Türkçe binlik/kuruş fiyat ayrıştırıcısı (`parse_tr_price_parts`), rozet fiyat biçimlendiricisi (`format_tr_badge_price`) ve Türkçe ay çözümleyicileri (`tr_month_number`, `tr_month_short`) tüm aktüel adaptörleri arasında paylaşılır (`1.299,00` asla `129900` olmaz).
- **Aktif adaptörler (kısmi başarı + kaynak bazlı TTL):**
  - `bim_aktuel.rs` (HTML): BİM haftalık aktüel tarih sekmelerini tarar; `.product.justImage` afiş kartlarını eler.
  - `migros_aktuel.rs` (REST JSON): `indirimli-urunler-dt-0` ilk 2 sayfasını (`?sayfa=1..2`) kısmi başarıyla çeker; `IN_SALE` filtresi, kuruş → TL dönüşümü (`/ 100.0`), `validityPeriod` tarih aralığı ve `MIGROSKOP` / `crmDiscountTags` rozetlerini üretir.
  - `sok_aktuel.rs` (SSR HTML): `indirimli-urunler-cms-pl1` sayfasını CSS module hash'inden bağımsız seçicilerle (`[class*="PLPProductListing_PLPCardParent"]`, `[data-testid="discountedPrice"]` → `[data-testid="price"]`) ayrıştırır.
  - **A101 WAF notu:** `a101.com.tr` aktüel uç noktaları Cloudflare Managed Challenge (`HTTP 403`) arkasında olduğu için saf HTTP aktüel adaptörü kapsam dışındadır; standart A101 mağaza fiyatları `marketfiyati.org.tr` üzerinden kesintisiz gelir.
- **Kaynak bazlı önbellek ve retry cooldown (`services/aktuel.rs`):** Başarılı adaptörler `aktuel_sync_state` içinde **6 saat TTL** alır; başarısız olan adaptörler diğerlerini kilitlemeden **10 dakika** kısa retry cooldown ve `last_error_code` ile kaydedilir.
- **Seçenek A katalog eşleştirme & IPC komutları:**
  - Yeni Tauri komutları: `list_aktuel_deals(chain?)` (anında yerel SQLite'tan `AktuelListResponse` döner), `add_aktuel_deal_to_basket(deal_id, quantity?)`, `add_aktuel_deal_to_template(template_id, deal_id, quantity?)`.
  - `AktuelService::resolve_or_upsert_aktuel_product`: Fırsat önce yerel `products` tablosunda (FTS5 + marka/anahtar kelime + birim tipi + `±10%` gramaj uyumu) yüksek güvenli tekil mevcut ürünle eşleştirilir. Eşleşme varsa o `product_key` kullanılır (4 market kıyaslaması ve sepet optimizasyonu doğrudan çalışır); yoksa `aktuel_synthetic_product_key` ile `aktuel:<CHAIN>:<ref>` anahtarıyla `products` tablosuna `ON CONFLICT DO UPDATE` ile eklenir.
  - **Eşleşmeyen aktüel fırsatların fiyatlanması:** `aktuel:<CHAIN>:<ref>` anahtarlı sepet kalemleri için `price_history` veya `stores` tablolarına sentetik kayıt yazılmaz; `BasketService::list_items()` ve `BasketService::optimize()` aktif `aktuel_deals` tablosundan bellek-içi `StoreOffer` üreterek ürünü ilgili zincir altında promosyon fiyatıyla fiyatlar (`missing_items`'a düşmez, `price_history` ve `sync_dirty` akışı kirletilmez).
- **UI & Sıfır Bildirim:** `AktuelView.tsx` (3. sekme, `⌘3` / `Ctrl+3`), `aktuelProductKeyByDealId` haritası ile kalıcı `✓ Defterde` + adet stepper'ı ve `✓ Şablonda (N)` toggle akışı sunar. Eşleşen ürün kartlarının altında sade tek satırlık rozet gösterilir; sistem veya push bildirimi gönderilmez.

### 2.5. Turso HTTP `/v2/pipeline` (`server_rev` Cursor, Atomik Hrana v2 + `sync_dirty`) Senkronizasyonu
- **Offline-first yerel yazma:** Tüm kullanıcı işlemleri önce yerel SQLite'a yazılır. Uzak senkronizasyon isteğe bağlıdır; yapılandırılmadıysa uygulama tamamen yerel çalışır.
- **Sunucu revizyon cursor'ı (`server_rev`) ve 10 senkron tablosu:**
  - Uzak şemada `sync_meta (id = 'default', current_rev)` tablosu ve **10 senkron tablosunda** (`location_profiles`, `products`, `stores`, `basket_items`, `basket_templates`, `basket_template_items`, `top_queries`, `optimizer_settings`, `price_history`, `sync_tombstones`) `server_rev` kolonu tutulur (`0008_sync_basket_templates.sql` ile şablonlar ve `basket_template` tombstone'ları bulut senkronizasyonuna dahildir).
  - Push pipeline'ında en az 1 değişiklik varsa başta `current_rev = current_rev + 1` çalışır ve tüm yazılan/güncellenen satırlar bu revizyonu alır.
  - Pull pipeline'ı cihaz saati yerine `last_pulled_rev == 0` için tüm satırları, `last_pulled_rev > 0` için `WHERE server_rev > ?1` satırlarını çeker; böylece çevrimdışı oluşturulup geç gönderilen kayıtlar diğer cihazlarda **kaybolmaz**.
  - `ensure_remote_schema`, eski uzak veritabanlarında `PRAGMA table_info` + `ALTER TABLE ... ADD COLUMN server_rev` ile geriye dönük güvenli yükseltme yapar.
- **Atomik Hrana v2 baton transaction akışı (`services/sync.rs`):**
  - `execute_transaction_via` üç ayrı adımda çalışır: (1) `BEGIN` / `BEGIN IMMEDIATE` ayrı istekte açılıp doğrulanır, (2) tüm veri komutları `MAX_PIPELINE_BATCH` chunk'ları hâlinde `COMMIT` eklenmeden ve akış kapatılmadan gönderilir, (3) yalnızca tüm sonuçların `type == "ok"` olduğu doğrulandıktan sonra `COMMIT` + `close` ayrı son istekte gönderilir.
  - Herhangi bir komut ortada hata verirse `COMMIT` hiç gönderilmez ve aktif/dönen `baton` üzerinden `ROLLBACK` + `close` (`5 sn` zaman aşımı) çalıştırılır.
  - Mobil ağlarda büyük ilk çekme/push işlemlerinin erken kesilmemesi için `SYNC_CONNECT_TIMEOUT_SECS = 5`, `SYNC_REQUEST_TIMEOUT_SECS = 20` kullanılır (`CancellationToken` desteği korunur).
- **`price_history.sync_dirty` takibi (`0009_price_history_sync_dirty.sql`):**
  - `marketfiyati.org.tr` `depot.index_time` kaynaklı geçmiş tarihli fiyat kayıtlarının veya cihaz saat farklarının push filtresinde kaybolmaması için `price_history` tablosunda `sync_dirty INTEGER NOT NULL DEFAULT 1` kolonu ve `WHERE sync_dirty = 1` kısmi indeksi (`idx_price_history_sync_dirty`) kullanılır.
  - Yerel yazma/touch işlemleri `sync_dirty = 1`, uzaktan çekilen yeni satırlar `sync_dirty = 0` yazar. Push başarıyla tamamlandığında `mark_price_history_synced` yalnızca `(id, last_seen_at, is_discounted)` eşleşen satırları `0` yapar; push ağda beklerken aynı satır yerelde güncellenirse `sync_dirty = 1` korunur.
- **Birleştirme sırası ve LWW (`sync_store.rs`):** `products` → `location_profiles` → `stores` (doğrulanmış `location_profile_id` + `updated_at` LWW tek sorguda) → `basket_items` (`UNIQUE(product_key)` + tombstone koruması) → `basket_templates` / `basket_template_items` (şablon düzeyinde LWW snapshot) → `top_queries` (`MAX(view_count)`) → `optimizer_settings` (LWW) → `price_history` (ULID delta append-only merge + `is_discounted`/birim fiyat güncellemesi) → `sync_tombstones` (silme yayılımı).
- **Frontend tetikleme (`src/core/store.ts`):** Sepet, konum, ayar ve tüm şablon mutasyonları debounce'lu arka plan senkronizasyonunu tetikler; `triggerSync` sonrasında `templates` dahil tüm state yenilenir ve sepet boşaldıysa eski optimizasyon sonucu temizlenir.
- **Kapsam dışı önbellekler:** `search_cache` (4s TTL) ve `aktuel_deals` / `aktuel_sync_state` (6s TTL) senkronize edilmez.
- **Kimlik bilgisi güvenliği:** `sync_config.json` Unix'te `0600` izniyle uygulama veri dizininde tutulur. `SyncCredentials` `Debug` çıktısında ve tüm hata/log mesajlarında token `[REDACTED]` olarak maskelenir. Ağ hataları yerel veriye dokunmadan `SYNC_DEFERRED` döndürür.

### 2.6. Yerel JSON Yedekleme ve Uygulama İçi Snapshot Geçmişi
- `services/backup.rs` ve `storage/sqlite/backup.rs`, konum profillerini, aktif Market Defterini, şablonları, referans verilen ürünleri, `optimizer_settings` ve `top_queries` kayıtlarını taşınabilir JSON (`schema_version = 1`) olarak dışa/içe aktarır.
- **Snapshot geçmişi (`backups/`):** Uygulama veri dizini altındaki `backups/` klasöründe `vmarket-snap-*.json` adlandırmasıyla atomik dosya yazımı yapılır; otomatik rotasyon yalnızca `auto` yedekleri en fazla **10** ile sınırlar (`manual` yedekler korunur) ve günlük (**24 saat** soğuma süreli) otomatik yedekleme desteklenir. Tüm dosya I/O işlemleri `spawn_blocking` üzerinde non-blocking çalışır.
- **Geri yükleme modları ve ön-güvenlik snapshot'ı:**
  - Harici `.json` dosyasından içe aktarma **`Merge`** modunda çalışır (mevcut aktif konum profili ve diğer veriler korunarak birleştirilir).
  - Uygulama içi geçmiş snapshot'tan geri yükleme **`ReplaceBasketAndTemplates`** modunda çalışır: hedef dosya önce `parse_and_validate_backup_json` ile doğrulanır (bozuksa yan etki olmadan hata döner); yerelde sepet veya şablon verisi varsa geri yükleme öncesinde otomatik bir `auto` **ön-güvenlik snapshot'ı** alınır; mevcut `basket_items` / `basket_templates` silinmeden önce kimlikleri `sync_tombstones` tablosuna yazılır ve geri yüklenen kalemlerin tombstone'ları temizlenir.

### 2.7. Yapısal Loglama (`src-tauri/src/logging.rs`)
- Ek dış crate gerektirmeden mevcut `tracing` + `chrono` üzerine kurulu `VmarketSubscriber`, `lib.rs` `setup` aşamasında `init_logging(Some(&app_data_dir))` ile idempotent biçimde başlatılır.
- **Çıktı ve rotasyon:** `debug` derlemelerinde `stderr` + `app_data_dir/logs/vmarket.log`, `release` derlemelerinde yalnızca `app_data_dir/logs/vmarket.log` (`1 MiB` boyut sınırı, maks. `3` rotasyon dosyası, Unix/Android'de `0600` izin) kullanılır; log dizini açılamazsa uygulama çökmeden sessizce `stderr` fallback'e geçer.
- **Gürültü ve gizlilik koruması:** 3. parti kütüphane hedefleri yalnızca `WARN`/`ERROR` seviyesinde geçer; hassas alan adları (`token`, `secret`, `password`, `authorization`, `jwt` vb.) ile satır içi `Bearer`, query `jwt=`, URL kimlik bilgileri ve ham JWT (`eyJ...`) dizgeleri otomatik maskelenir.

---

## 3. Modüler SQLite Depolama Yapısı (`src-tauri/src/storage/sqlite/`)

| Dosya | Sorumluluk |
| :--- | :--- |
| `mod.rs` | `SqliteRepository` yapısı, `open` / `open_in_memory`, `WAL` & migration kurulumu (`0001`–`0009`, `CURRENT_SCHEMA_VERSION = 9`), ortak helper'lar, `is_cache_fresh` ve `StorageRepository` trait delegasyonu |
| `locations.rs` | `location_profiles` ve `stores` CRUD, tek aktif profil kısıtı ve 24 saat şube önbelleği |
| `catalog.rs` | `products` upsert, FTS5 Türkçe yerel arama, delta `price_history`, 4 saat `search_cache`, gerçek ürün odaklı `top_queries` |
| `basket.rs` | `basket_items` CRUD + silme tombstone'ları, `optimizer_settings` ve `Muadil` aday havuzu (`get_profile_catalog_offers`) |
| `templates.rs` | `basket_templates` ve `basket_template_items` CRUD, doğrudan şablona ürün ekleme ve atomik toplu şablon uygulama |
| `backup.rs` | Yerel JSON yedek dışa aktarımı ve `Merge` / `ReplaceBasketAndTemplates` (+ `sync_tombstones` korumalı) içe aktarımı |
| `aktuel.rs` | `aktuel_deals` (`get_aktuel_deal_by_id` dahil) ve 6 saat TTL / 10 dk retry cooldown `aktuel_sync_state` (`list_aktuel_sync_states`) |
| `sync_store.rs` | `sync_state` (`last_pulled_rev` dahil), `collect_sync_changes_since` (`price_history.sync_dirty` filtreli), `mark_price_history_synced` ve FK-güvenli/LWW `apply_remote_sync_changes` |
| `tests.rs` | Offline SQLite birim testleri (toplam **102** offline Rust + **1** `#[ignore]` canlı Turso + **27** Vitest test paketi; `src-tauri/src/` içinde `0` `unwrap(`) |

---

## 4. Donmuş Migration Politikası ve F-Droid Açık Kaynak Kısıtı

### Donmuş Migration'lar (`0001`–`0009`)
- `src-tauri/migrations/0001_initial_schema.sql` .. `0009_price_history_sync_dirty.sql` dosyaları canlı cihazlarda uygulanmış durumdadır ve **değiştirilemez (immutable)** kabul edilir.
  - `0008_sync_basket_templates.sql`: `sync_tombstones` tablosuna `basket_template` türü ekler.
  - `0009_price_history_sync_dirty.sql`: `price_history` tablosuna `sync_dirty` kolonu ve `WHERE sync_dirty = 1` kısmi indeksi ekler.
- Her yeni yerel şema değişikliği kullanıcı onayıyla (Anayasa Onay Kapısı #1) yalnızca **`0010_*.sql` ve üzeri** numaralı yeni migration dosyası olarak eklenir.

### F-Droid %100 Açık Kaynak Uyumluluğu
- Android derlemesinde **sıfır** kapalı/tescilli bağımlılık bulunur: Google Play Services, Firebase, FCM, reklam veya analitik SDK'sı kullanılmaz.
- Ağ ve TLS katmanı saf açık kaynak `reqwest` + `rustls-tls`, veritabanı katmanı gömülü `rusqlite (bundled)` ile çalışır.
- Android manifest'inde yalnızca `android.permission.INTERNET` izni yer alır; bildirim izni (`POST_NOTIFICATIONS`), arka plan takip servisi veya telemetri yoktur.
