---
name: tauri-android-preflight
description: "Vmarket projesi için macOS geliştirme ortamındaki eksik araçları (Node.js, pnpm, Tauri v2 CLI, JDK, Android SDK/NDK, Rust Android hedefleri) denetler, raporlar ve kullanıcı onayıyla adım adım kurar."
---

# Vmarket — macOS & Android Preflight Skill

## Ne Zaman Kullanılır?
- Faz 0 başlangıcında, yeni bir macOS makinede ortam kurarken veya Android APK derlemesi öncesi eksik araç/SDK hatası alındığında.

## Zorunlu Kurallar
- Kullanıcının onayı olmadan sisteme **hiçbir** paket, SDK veya ortam değişkeni kurma.
- Tüm kurulum adımlarında önce sadece salt-okunur (read-only) kontrol komutlarını çalıştır ve eksiklerin net tablosunu kullanıcıya sun.
- Tauri v1 araçlarını veya eski paketlerini asla kurma; yalnızca **Tauri v2** (`@tauri-apps/cli@^2`) kullan.

## Adım 1: Salt-Okunur Ortam Denetimi
Aşağıdaki araçların mevcut sürüm ve yollarını kontrol et:
1. **Rust & Cargo:** `rustc --version`, `cargo --version`, `rustup target list --installed`
   - Gerekli Android hedefleri: `aarch64-linux-android`, `armv7-linux-androideabi`, `x86_64-linux-android`
2. **Homebrew:** `brew --version`
3. **Node.js & pnpm:** `node --version` (v20+ veya v22+), `pnpm --version`
4. **Java (JDK 17):** `java -version` ve `JAVA_HOME`
5. **Android SDK & NDK:** `ANDROID_HOME` ve `NDK_HOME` ortam değişkenleri, `sdkmanager --version`, `adb --version`
6. **Tauri v2 CLI:** `pnpm tauri --version` veya `cargo tauri --version`

## Adım 2: Eksik Raporu ve Onay
Kullanıcıya şu formatta kısa bir tablo sun ve kurulum onayı iste:
- Kurulu olanlar (sürümüyle)
- Eksik olanlar ve her biri için çalıştırılacak kesin kurulum komutu (ör. `brew install node pnpm openjdk@17`, `rustup target add aarch64-linux-android`, Android command-line tools + NDK)
- `~/.zshrc` dosyasına eklenecek `JAVA_HOME`, `ANDROID_HOME`, `NDK_HOME` satırları

## Adım 3: Kurulum ve Doğrulama
Kullanıcı onay verdikten sonra:
1. Eksikleri sırayla kur ve her adımda çıkış kodunu doğrula.
2. Proje dizininde `pnpm tauri info` çalıştır; macOS ve Android hedeflerinin temiz göründüğünü doğrula.
3. İlk doğrulama olarak `cargo check --manifest-path src-tauri/Cargo.toml` komutunun sıfır hata ile geçtiğini kanıtla.
