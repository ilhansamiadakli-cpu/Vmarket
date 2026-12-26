---
description: "Market Radar — Kişisel 4 zincir market fiyat takip, geçmiş analiz ve sepet optimizasyon uygulaması ana anayasası."
---

# Market Radar — Proje Anayasası (GEMINI.md)

## 1. Proje Amacı
Tek kullanıcılı, **A101, BİM, ŞOK ve Migros** marketlerindeki ürün fiyatlarını konuma/şubeye göre karşılaştıran, geçmiş fiyat değişimlerini takip eden, haftalık aktüel indirimleri ürün altında küçük rozetle gösteren ve 15+ kalemlik alışveriş listesini optimize eden **macOS masaüstü + native Android APK** uygulaması.
Temel UX hedefi: Uygulama açıldığında **5 dakika içinde** alışveriş kararını verdirmek.

## 2. Kesin Ürün Kuralları (Değişmezler)
- **Hibrit Arama:** Klavyeden yazılan her ürün (ör. "kaşar peyniri") gün içi TTL önbellekli canlı sorgulanır; ayrıca sık bakılan/aranan **İlk 20 ürün** tek dokunuşluk hızlı erişim ızgarasında durur.
- **BİM & Aktüel Kuralı:** Elle fiyat girişi yoktur. Standart fiyatlar birincil API adaptöründen, haftalık aktüel fırsatlar broşür/aktüel adaptöründen otomatik çekilir.
- **Sıfır Bildirim:** Push notification / sistem bildirimi kesinlikle eklenmez. Yaklaşan indirimler yalnızca ilgili ürünün altında küçük bir rozetle (ör. `Cuma BİM 119 ₺`) gösterilir.
- **Modüler Konum Profilleri:** Şube/konum sabit kodlanmaz. Kullanıcı kayıtlı konum profilleri arasında tek tıkla geçiş yapar (ör. `Trabzon / Of`, `Kahramanmaraş / Andırın`).
- **Sepet Optimizasyonu:**
  - Hem **En Ucuz Tek Market** hem de **Bölünmüş Sepet** hesaplanır.
  - Varsayılan eşik: **en fazla 2 market** ve **en az 50 TL tasarruf** (her ikisi ayarlardan değiştirilebilir). 50 TL altında tasarruf varsa tek market önerilir.
  - Birebir marka/ürün yoksa aynı kategori + yakın gramajdaki en ucuz ürün önerilir ve belirgin **`Muadil`** etiketiyle işaretlenir. Tüm kıyaslamalar normalize birim fiyata (`TL/kg`, `TL/L`, `TL/adet`) dayanır.
- **Fiyat Geçmişi:** Fiyatlar üzerine yazılmaz; yalnızca fiyat değiştiğinde yeni satır ekleyen (delta append-only) zaman serisi tutulur. 30 günlük en düşük fiyat ve sahte indirim kontrolü yapılır.

## 3. Mimari Sınırlar ve Modülerlik
- **Platform:** Tauri v2 (Rust çekirdek + WebView) -> macOS uygulaması + imzalı Android APK (tarayıcı/PWA değil).
- **Veri ve Senkronizasyon:** Offline-first yerel SQLite / libSQL (Turso Embedded Replica uyumlu). Tüm veri erişimi `StorageRepository` trait'i arkasında soyutlanır; localhost zorunluluğu yoktur. macOS ↔ Android arası liste, İlk 20, konum profilleri ve fiyat geçmişi senkronize olur.
- **Veri Kaynakları:** Tüm market kaynakları `MarketSourceAdapter` trait'ini uygular (Birincil: `marketfiyati.org.tr` API; İkincil: haftalık aktüel adaptörleri).
- **Değiştirilebilir Frontend (Strict Separation):**
  - `src/core/`: Sadece TypeScript IPC istemcisi, tipler, iptal yönetimi ve state. **CSS veya UI bileşeni içeremez.**
  - `src/ui/`: Sadece `src/core/` verisini ekrana basan değiştirilebilir sunum bileşenleri ve `tokens.css` (Koyu/Açık tema).
  - Görsel yön: **Hızlı Araç (Bring! + Cimri melezi)**, mobilde başparmak bölgesinde (altta) arama çubuğu.

## 4. Proje İçi Skill Politikası (Global Kurulum Yasak)
- Tüm skill'ler **yalnızca bu projenin `.agents/skills/` klasörüne** kurulur; `~/.gemini/config/skills/` global dizinine kurulum yapılmaz.
- **Kurulacak Dış Skill'ler (`.agents/skills/`):**
  - `tauri-v2` (Tauri v2 IPC, capabilities, mobil yapı)
  - `rust-async` (non-blocking async trait, iptal ve timeout güvenliği)
  - `frontend-design` (yalnızca `src/ui/` yeni ekran planlaması)
  - `anti-slop-design` (yalnızca `src/ui/` kalite denetimi ve yeniden prototipleme)
- **Proje-Özel Skill'ler (`.agents/skills/`):**
  - `tauri-android-preflight` (macOS eksik araç denetimi ve kurulumu)
  - `market-adapter-builder` (gerçek JSON fixture tabanlı adaptör geliştirme)

## 5. Dayanıklılık, Yükleme ve Hata Kodları
- Her dış HTTP isteği maks. **6 saniye** timeout ve iptal (cancellation) desteğine sahiptir; yavaş veya çöken tek bir kaynak diğer marketleri bloklamaz (kısmi başarı / partial degradation).
- Ağ yoksa yerel SQLite önbelleği anında gösterilir (stale-while-revalidate). Tam ekranı kilitleyen dönen yükleme çarkı yasaktır; iskelet kart (skeleton) ve 2px üst ilerleme çubuğu kullanılır.
- Tüm Rust komutları `Result<T, AppError>` döner. Zorunlu standart hata kodları:
  `NET_OFFLINE`, `NET_TIMEOUT`, `ADAPTER_RATE_LIMITED`, `ADAPTER_SCHEMA_DRIFT`, `LOCATION_NO_BRANCH`, `SYNC_DEFERRED`, `OPT_PARTIAL_STOCK`.

## 6. Anti-Halüsinasyon ve 5 Zorunlu Onay Kapısı
- **Sıfır Mock / Sıfır Uydurma:** Gerçek API JSON çıktısı `tests/fixtures/` altına kaydedilmeden parser yazılmaz. Sahte/hardcoded ürün veya fiyat listesi ile ekran doldurmak yasaktır.
- **Tauri v2 Disiplini:** Eski Tauri v1 API'leri (`allowlist`, eski import'lar) kullanılmaz.
- **Kullanıcı Onayı Olmadan Değiştirilemeyecek 5 Alan:**
  1. Veritabanı şeması ve SQL migration dosyaları
  2. Gerçek API fixture örneklerinin doğrulanması
  3. macOS sistem/SDK kurulumları ve Tauri Android `capabilities` izinleri
  4. Sepet optimizasyonu (2 market / 50 TL eşiği) ve `Muadil` eşleştirme kuralları
  5. Faz geçişleri (mevcut fazın `cargo test` ve `vitest` testleri yeşil olmadan sonraki faza geçilmez)

## 7. Geliştirme Ortamı (macOS Preflight) ve Fazlı Yol Haritası
- Geliştirme ortamı **macOS**'tur ve başlangıçta yalnızca **Rust** kuruludur. Eksik araçları (`node`, `pnpm`, `@tauri-apps/cli`, JDK, Android SDK/NDK, Rust Android hedefleri) önce tespit et, listeleyip onay alarak kur.
- **Faz 0 (Ortam & İskelet):** macOS preflight, Tauri v2 iskeleti, `.agents/rules/` ve proje içi `.agents/skills/` kurulumu.
- **Faz 1 (Çekirdek Veri & Arama):** `StorageRepository`, konum profilleri, `marketfiyati` adaptörü + fixture testleri, birim normalizasyonu, delta fiyat geçmişi ve hibrit arama (canlı + İlk 20).
- **Faz 2 (Sepet & Aktüel):** 15+ kalemlik sepet, `Muadil` eşleştirme, 2-market / 50 TL optimizasyon motoru ve haftalık aktüel rozet adaptörü.
- **Faz 3 (Senkronizasyon & Android APK):** macOS ↔ Android libSQL senkronizasyonu, Koyu/Açık tema UI cilası (`anti-slop-design`) ve imzalı Android APK çıktısı.

- **Dur ve Danış Kuralı (Kritik Değişiklik ve Sorunlarda Tahmin Yasak):**
  - Mimaride kritik bir değişiklik gerektiğinde, bir kütüphane/API beklendiği gibi çalışmadığında, belirsiz bir gereksinimle karşılaşıldığında veya mevcut kurallardan birini esnetmek gerektiğinde **asla kendi başına varsayım yapıp kod yazmaya devam etme**.
  - O anda dur; (1) karşılaştığın somut sorunu, (2) 2–3 teknik çözüm seçeneğini ve artı/eksilerini, (3) kendi önerini kısaca sun ve kullanıcıdan onay almadan tek satır değişiklik yapma.
