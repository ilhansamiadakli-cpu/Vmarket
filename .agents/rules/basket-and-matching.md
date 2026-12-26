---
trigger: model_decision
description: "Ürün birim fiyat normalizasyonu, Türkçe gramaj ayrıştırma, Muadil ürün eşleştirme, fiyat geçmişi analizi veya sepet optimizasyonu yazarken uygula."
---

# Birim Normalizasyonu, Muadil Eşleştirme ve Sepet Optimizasyonu Kuralları

## 1. Birim Fiyat Normalizasyonu (Shrinkflation Koruması)
- Tüm ürün başlıkları ve ağırlık alanları standart birime çevrilir:
  - Kütle: `kg` ve `g`/`gr` -> **gram** (birim fiyat: `TL / kg`)
  - Hacim: `L`/`Lt`/`lt` ve `ml` -> **mililitre** (birim fiyat: `TL / L`)
  - Adet: `adet`, `yaprak`, `rulo` -> **adet** (birim fiyat: `TL / adet`)
- Çoklu paketleri doğru çarp: `2x250 gr` = `500g`, `6'lı 200 ml` = `1200ml`, `4 x 1 L` = `4000ml`.
- Yağ oranı veya yüzde ifadelerini (`%3,3`, `%45 yağlı`) ağırlık/adet olarak parse etme.
- Normalizer modülü en az **20 gerçek Türkçe market ürün etiketini** içeren golden-test paketi (`cargo test`) ile doğrulanmadan onaylanmaz.

## 2. Muadil Ürün Eşleştirme Kuralı
- Sepetteki her kalem için bir markette önce **birebir eşleşme** (barkod/EAN veya normalize marka + kanonik ürün) aranır.
- Birebir ürün ilgili markette yoksa, aynı `canonical_category` içindeki ve hedef gramaja **±%35 tolerans** aralığındaki ürünler arasından **birim fiyatı (`TL/kg` veya `TL/L`) en düşük** ürün seçilir.
- Seçilen muadil ürün veri modelinde kesinlikle `is_substitute: true` olarak işaretlenir; orijinal ürün adı, muadil ürün adı ve birim fiyat farkı şeffaf biçimde döndürülür.
- Hiçbir eşleşme bulunamazsa ürün sessizce toplamdan düşülmez; `missing_items` listesine eklenir ve sonuçta `OPT_PARTIAL_STOCK` uyarısı verilir.

## 3. Sepet Optimizasyonu (Tek Market vs. Bölünmüş Sepet)
- Girdi: Kullanıcının sepet kalemleri + seçili konum profili + ayarlar (`max_stores = 2`, `min_savings_try = 50.0`).
- Adım 1: Her market için tek başına sepet toplamını ve eksik/muadil sayısını hesapla (**En Ucuz Tek Market**).
- Adım 2: Yalnızca `<= max_stores` (varsayılan 2) marketlik tüm ikili kombinasyonları değerlendir; her kalemi o kombinasyondaki en ucuz (birim fiyat / paket uyumlu) markete ata.
- Adım 3: `savings = best_single_store_total - best_split_total`.
  - Eğer `savings >= min_savings_try` (varsayılan 50 TL) ise bölünmüş sepeti öner (`"X ürün A101, Y ürün Migros — Z TL tasarruf"`).
  - Eğer `savings < min_savings_try` ise kullanıcıyı ikinci markete yürütme; tek marketi öner ve nedenini kısa notla belirt.

## 4. Geçmiş Analizi ve Sahte İndirim Tespiti
- Son 30 günün fiyat geçmişinden `min_30d`, `max_30d`, `avg_30d` ve bir önceki fiyata göre yüzde değişim hesaplanır.
- Ürün "indirimli" görünmesine rağmen mevcut fiyatı son 30 günün ortalamasının veya bir önceki dönem fiyatının üzerindeyse `is_fake_discount: true` bayrağı eklenir.
