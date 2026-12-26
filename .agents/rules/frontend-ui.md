---
trigger: model_decision
description: "src/ altında TypeScript core katmanı, UI bileşenleri, CSS token'ları, tema veya responsive yerleşim üzerinde çalışırken uygula."
---

# Modüler Frontend ve Hızlı Araç UI Kuralları

## 1. Katı Katman Ayrımı (Değiştirilebilir UI Garantisi)
- `src/core/`:
  - Tauri `invoke` çağrıları, TypeScript tipleri, arama debounce + iptal yönetimi, hata kodu çevirileri ve state store'ları burada yaşar.
  - Bu klasörde CSS, Tailwind sınıfı veya görsel bileşen bulunamaz.
- `src/ui/`:
  - Yalnızca `src/core/` store ve aksiyonlarını tüketen saf sunum bileşenlerinden ve `tokens.css` dosyasından oluşur.
  - Sepet optimizasyonu, birim fiyat hesabı, `Muadil` seçimi veya fiyat geçmişi matematiği **asla** `src/ui/` içinde yapılmaz.
  - UI skill'leri (`frontend-design`, `anti-slop-design`) yalnızca `src/ui/` dosyalarını düzenleyebilir.

## 2. Tasarım Yönü: Hızlı Araç (Bring! + Cimri Melezi)
- **5 Dakika Kuralı:** Gereksiz onboarding, pazarlama metni, dekoratif 3D/gradyan blok ve tekrar eden KPI kartları yasaktır.
- **Koyu ve Açık Tema:** Tüm renkler, yüzeyler, kenarlıklar ve kontrastlar `src/ui/tokens.css` içindeki CSS değişkenlerinden okunur; bileşenlere sabit hex renk kodu yazılmaz.
- **Mobil Ergonomi (Android):**
  - Ana arama çubuğu ve sepet/arama geçişi ekranın **altında (başparmak bölgesinde)** konumlanır.
  - Açılış ekranında sık bakılan **İlk 20 ürün** büyük dokunma alanlı hızlı ekleme ızgarası olarak görünür.
  - Ürün satırında paket fiyatının hemen yanında net **birim fiyat (`TL/kg` veya `TL/L`)** yer alır.
- **Masaüstü Ergonomi (macOS):**
  - Geniş ekranda bölünmüş görünüm (solda arama + liste, sağda seçili ürün fiyat matrisi / 30 günlük geçmiş veya sepet özeti).
  - `/` tuşu aramaya odaklanır, `Esc` aramayı temizler.

## 3. Rozetler, Yükleme ve Hata Gösterimi
- **Yaklaşan İndirimler (Sıfır Bildirim):** Aktüel fırsatlar yalnızca ilgili ürün kartının altında tek satırlık sade bir rozetle gösterilir (ör. `Cuma BİM 119 ₺`).
- **Muadil & Sahte İndirim:** `Muadil` seçilen kalemler ve sahte indirim tespiti yüksek kontrastlı ama sade rozetlerle açıkça ayrıştırılır.
- **Engellemeyen Yükleme:** Tam ekranı donduran spinner yasaktır; arama alanında skeleton kartlar, arka plan senkronizasyonunda üstte 2px ilerleme çubuğu kullanılır.
- **Çevrimdışı / Hata Banner'ı:** `NET_OFFLINE` veya `ADAPTER_SCHEMA_DRIFT` gibi hatalar Türkçe kısa mesaj + küçük hata kodu etiketi + tek tık `Tekrar Dene` butonu ile gösterilir; mevcut önbellek verisi ekrandan silinmez.
- **Sıfır Mock Kuralı:** API bağlı değilken bileşen içine sahte ürün dizisi yazılmaz; açık boş/hata durumu (empty/error state) gösterilir.
- Tüm etkileşimli buton ve girişlerde `hover`, `focus-visible`, `active`, `loading` ve `disabled` durumları tanımlı olmalıdır.
