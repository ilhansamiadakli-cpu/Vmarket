---
trigger: model_decision
description: "Vmarket reposunda git commit mesajı oluştururken, dal (branch) açarken veya değişiklikleri paketlerken bu Türkçe commit standardını uygula."
---

# Vmarket — Türkçe Git Commit Standardı

## 1. Commit Mesajı Formatı
Her commit mesajı tamamen Türkçe, emir kipinde (veya kısa mastar/fiil kökünde), net ve tek bir amaca odaklı olmalıdır:

`<tip>(<kapsam>): <kısa ve net özet (maks. 65 karakter)>`

Gerekirse bir boş satır bırakılarak madde işaretli gövde eklenir (neden yapıldığı, kırılan/etkilenen kural veya hata kodu).

## 2. İzin Verilen Tipler
- `ozellik`: Yeni kullanıcı özelliği (ör. sepet optimizasyonu, konum profili)
- `hata`: Hata veya çökme düzeltmesi
- `adaptor`: Market API veya haftalık aktüel veri kaynağı ekleme/güncelleme
- `arayuz`: Yalnızca `src/ui/` ve `tokens.css` görsel/ergonomi değişiklikleri
- `duzenleme`: Davranış değiştirmeyen kod iyileştirme (refactor)
- `test`: Fixture, birim veya headless state testi ekleme/güncelleme
- `altyapi`: Tauri v2, Rust bağımlılıkları, Android derleme, CI/CD, `.gitignore`
- `senkron`: SQLite/libSQL şema, migration veya masaüstü ↔ Android senkronizasyonu
- `ajan`: `GEMINI.md`, `.agents/rules/` ve `.agents/skills/` güncellemeleri
- `dokuman`: `README.md` ve teknik dokümantasyon

## 3. Vmarket Kapsamları (Scopes)
`(cekirdek)`, `(sepet)`, `(adaptor)`, `(normalizer)`, `(veritabani)`, `(arayuz)`, `(android)`, `(masaustu)`, `(ajan)`, `(genel)`

## 4. Doğru Commit Örnekleri
- `ajan(genel): GEMINI.md, kural dosyalari ve proje skill iskeletini ekle`
- `altyapi(android): Tauri v2 mobil hedefi ve varsayilan izinleri tanimla`
- `adaptor(marketfiyati): konum bazli arama ve 4 fixture testini ekle`
- `ozellik(sepet): maks 2 market ve 50 TL esikli bolunmus sepet motorunu kur`
- `hata(normalizer): 6'li 200 ml coklu paket birim fiyat hesabini duzelt`
- `arayuz(arayuz): mobilde basparmak arama cubugu ve koyu tema tokenlarini ekle`

## 5. Atomik Commit ve Güvenlik Kuralları
- Bir commit içinde hem `src-tauri/` iş mantığını hem de ilgisiz `src/ui/` makyajını karıştırma; ayrı commit'lere böl.
- Testler (`cargo test` / `vitest`) kırıkken commit atma (yalnızca açıkça istenirse `wip:` değil, ayrı geliştirme dalında tutulur).
- `.env`, Turso/libSQL token'ları, Android `.keystore`/`.jks` imzalama anahtarları ve yerel `.db` dosyaları **asla** commit edilmez.
