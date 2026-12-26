---
name: market-adapter-builder
description: "Vmarket için yeni bir market veya aktüel veri kaynağı adaptörü (MarketSourceAdapter) oluştururken ya da kırılan bir parser'ı onarırken gerçek JSON fixture tabanlı güvenli geliştirme akışını uygular."
---

# Vmarket — Market Adaptörü Geliştirme Skill'i

## Ne Zaman Kullanılır?
- `marketfiyati.org.tr` adaptörü, BİM/A101/ŞOK/Migros haftalık aktüel adaptörleri eklenirken veya `ADAPTER_SCHEMA_DRIFT` hatası sonrası parser güncellenirken.

## Kesin Yasaklar
- Gerçek API yanıtını görmeden alan adı (`discounted_price`, `campaignPrice` vb.) **tahmin ederek** struct yazmak yasaktır.
- Parser kodunda `unwrap()`, `expect()` ve `panic!()` kullanmak yasaktır.
- Çalışmayan adaptör yerine sahte/hardcoded ürün listesi (mock veri) döndürmek yasaktır.

## 5 Adımlı Geliştirme Akışı

### 1. Gerçek Yanıt Yakalama (Fixture Hazırlığı)
- Hedef endpoint'ten gerçek bir örnek yanıt al (konum parametresi dinamik olmalı; ör. `Trabzon / Of` veya `Kahramanmaraş / Andırın`).
- Ham yanıtı hassas bilgi içermeyecek şekilde şu klasöre kaydet:
  `src-tauri/tests/fixtures/<adapter_adi>/valid.json`
- Aynı klasörde şu 3 sınır durum (edge-case) fixture dosyasını da oluştur:
  - `null_fields.json` (fiyatı, gramajı veya görseli `null`/eksik ürün)
  - `malformed.json` (bozuk JSON veya değişmiş alan adı)
  - `empty_stock.json` (boş ürün dizisi / şube bulunamadı)
- **Onay Kapısı:** `valid.json` içindeki gerçek alan eşleştirmesini kullanıcıya gösterip onay almadan koda geçme.

### 2. Savunmacı `serde` Modelleri
- Dış API struct'larını `src-tauri/src/adapters/<adapter_adi>.rs` içinde izole tanımla.
- Opsiyonel veya kırılgan alanları `Option<T>` yap; sayısal fiyatların string veya integer/float gelme ihtimaline karşı özel deserializer yaz.
- Tek bir ürün kaydı bozuksa sadece o satırı atla, `tracing::warn!` ile kırılan alanı kaydet ve diğer ürünleri dönmeye devam et.

### 3. `MarketSourceAdapter` Trait Uygulaması
- Tüm isteklerde connect timeout maks. **3 sn**, toplam timeout maks. **6 sn** uygula.
- HTTP durum kodlarını standart `AppError` kodlarına eşle:
  - Zaman aşımı -> `NET_TIMEOUT`
  - Ağ yok -> `NET_OFFLINE`
  - `429` / `403` -> `ADAPTER_RATE_LIMITED`
  - Beklenmeyen JSON -> `ADAPTER_SCHEMA_DRIFT`
  - Şube yok -> `LOCATION_NO_BRANCH`

### 4. Birim Normalizasyonu Entegrasyonu
- Ham ürün başlığı ve gramajını doğrudan `src-tauri/src/domain/normalizer.rs` üzerinden geçirerek `TL/kg`, `TL/L` veya `TL/adet` birim fiyatını hesapla.

### 5. Offline Doğrulama
- `cargo test --manifest-path src-tauri/Cargo.toml` çalıştır; 4 fixture testinin tamamının ağ bağlantısı olmadan yeşil geçtiğini doğrula.
