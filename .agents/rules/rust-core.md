---
trigger: model_decision
description: "src-tauri/ altında Rust çekirdek kodu, Tauri v2 komutları, market adaptörleri, SQLite/libSQL şeması veya testleri yazarken ve incelerken uygula."
---

# Rust Çekirdek, Adaptör ve Veri Kuralları

## 1. Tauri v2 Kuralları
- Tüm ortak uygulama mantığını mobil uyumluluk için `src-tauri/src/lib.rs` üzerinden kur; `main.rs` yalnızca masaüstü giriş noktası olarak kalsın.
- Her `#[tauri::command]` fonksiyonunu `tauri::generate_handler![]` içine kaydet ve `Result<T, AppError>` döndür.
- Yeni bir eklenti veya izin eklerken `src-tauri/capabilities/default.json` dosyasını güncelle; Tauri v1 `allowlist` sözdizimini asla kullanma.
- Ortak state erişiminde veri yarışını önlemek için `tokio::sync::RwLock` veya `Mutex` kullan; kilit tutarken asla ağ isteği `.await` etme.

## 2. Adaptör ve Ağ Dayanıklılığı
- Her market/aktüel kaynağı `MarketSourceAdapter` trait'ini uygular ve birbirinden tamamen izoledir.
- HTTP istemcisinde connect timeout maks. **3 sn**, toplam istek timeout maks. **6 sn** olmalıdır.
- Dış JSON parse işlemlerinde `unwrap()`, `expect()` ve `panic!()` kesinlikle yasaktır. Hatalı veya eksik tek bir ürün kaydı tüm yanıtı düşürmez; satır atlanır ve `ADAPTER_SCHEMA_DRIFT` uyarısı ile loglanır.
- Birden fazla kaynak sorgulanırken (`futures::future::join_all` veya `tokio::try_join!` yerine kısmi başarı destekleyen yapı) bir adaptörün çökmesi diğerlerinin sonucunu iptal etmemelidir.

## 3. Fixture Tabanlı Test Zorunluluğu
- Yeni bir adaptör veya parser değişikliği yazmadan önce `src-tauri/tests/fixtures/<adapter>/` altına en az 4 gerçekçi JSON fixture koy:
  1. `valid.json` (normal yanıt)
  2. `null_fields.json` (eksik fiyat/gramaj/görsel)
  3. `malformed.json` (bozuk JSON veya şema kayması)
  4. `empty_stock.json` (ürün/şube boş)
- Tüm adaptör testleri ağa çıkmadan `cargo test` ile offline geçmelidir.

## 4. Veritabanı ve Delta Fiyat Geçmişi
- Tüm veritabanı sorguları `StorageRepository` trait'i arkasında kalır; iş mantığı doğrudan SQL sürücüsüne bağımlı olamaz.
- SQLite yerel bağlantısı her zaman `WAL` modunda ve `FTS5` indeksleriyle çalışır.
- Fiyat geçmişinde (append-only delta): Bir ürünün `(product_key, store_id)` için son kayıtlı fiyatı yeni fiyatla aynıysa yeni satır ekleme, yalnızca `last_seen_at` zaman damgasını güncelle. Fiyat değiştiyse yeni satır ekle.
- Şema değişikliği (migration) yapmadan önce mutlaka kullanıcı onayı al.

## 5. Standart `AppError` Sözleşmesi
- Frontend'e dönen tüm hatalar `serde::Serialize` uygulayan `{ code: ErrorCode, message: String, retryable: bool, source?: String }` yapısında olmalıdır.
- İzin verilen hata kodları: `NET_OFFLINE`, `NET_TIMEOUT`, `ADAPTER_RATE_LIMITED`, `ADAPTER_SCHEMA_DRIFT`, `LOCATION_NO_BRANCH`, `SYNC_DEFERRED`, `OPT_PARTIAL_STOCK`.
