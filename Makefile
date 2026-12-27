.DEFAULT_GOAL := help
.PHONY: help dev dev-mobile test verify apk dmg clean-release clean-all

ANDROID_HOME ?= /opt/homebrew/share/android-commandlinetools
NDK_HOME ?= $(ANDROID_HOME)/ndk/26.1.10909125
JAVA_HOME ?= /Library/Java/JavaVirtualMachines/temurin-21.jdk/Contents/Home
NDK_BIN := $(NDK_HOME)/toolchains/llvm/prebuilt/darwin-x86_64/bin
APKSIGNER ?= $(ANDROID_HOME)/build-tools/36.0.0/apksigner

OUT_DIR := Çıktı
APK_SRC := src-tauri/gen/android/app/build/outputs/apk/universal/release/app-universal-release.apk
DMG_DIR := src-tauri/target/release/bundle/dmg

help: ## Kullanılabilir hedefleri listele
	@echo "Vmarket — Geliştirme, Doğrulama, Paketleme ve Temizlik Komutları"
	@echo ""
	@awk 'BEGIN {FS = ":.*## "} /^[a-zA-Z0-9_-]+:.*## / {printf "  make %-15s %s\n", $$1, $$2}' $(MAKEFILE_LIST)

dev: ## Masaüstü geliştirme sunucusunu başlat (pnpm tauri dev)
	pnpm tauri dev

test: ## Rust ve Vitest birim testlerini çalıştır
	cargo test --manifest-path src-tauri/Cargo.toml
	pnpm test

verify: test ## Tüm testler + frontend build + Android aarch64 cargo check
	pnpm build
	ANDROID_HOME="$(ANDROID_HOME)" \
	NDK_HOME="$(NDK_HOME)" \
	JAVA_HOME="$(JAVA_HOME)" \
	CC_aarch64_linux_android="$(NDK_BIN)/aarch64-linux-android24-clang" \
	AR_aarch64_linux_android="$(NDK_BIN)/llvm-ar" \
	CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$(NDK_BIN)/aarch64-linux-android24-clang" \
	cargo check --manifest-path src-tauri/Cargo.toml --target aarch64-linux-android

apk: verify ## İmzalı Android arm64 APK üret, imzayı doğrula ve Çıktı/ içine kopyala
	ANDROID_HOME="$(ANDROID_HOME)" \
	NDK_HOME="$(NDK_HOME)" \
	JAVA_HOME="$(JAVA_HOME)" \
	pnpm tauri android build --apk --target aarch64
	"$(APKSIGNER)" verify --print-certs "$(APK_SRC)"
	mkdir -p "$(OUT_DIR)"
	cp "$(APK_SRC)" "$(OUT_DIR)/Vmarket-android-arm64.apk"
	ls -lh "$(OUT_DIR)/Vmarket-android-arm64.apk"

dmg: verify ## macOS release .dmg üret ve Çıktı/ içine kopyala
	pnpm tauri build --bundles dmg
	mkdir -p "$(OUT_DIR)"
	@DMG_FILE=$$(ls -t "$(DMG_DIR)"/*.dmg 2>/dev/null | head -n 1); \
	if [ -z "$$DMG_FILE" ]; then echo "DMG dosyası bulunamadı: $(DMG_DIR)" >&2; exit 1; fi; \
	cp "$$DMG_FILE" "$(OUT_DIR)/Vmarket-macos.dmg"
	ls -lh "$(OUT_DIR)/Vmarket-macos.dmg"

clean-release: ## Sadece release ve Android build çıktılarını temizle (debug ve Çıktı/ korunur)
	rm -rf src-tauri/target/release src-tauri/target/aarch64-linux-android src-tauri/gen/android/app/build
	@echo "Temizlendi: release/aarch64 ve Android app/build (target/debug ve $(OUT_DIR)/ korundu)."

clean-all: ## Tüm Rust target ve Android build/.gradle önbelleğini temizle (Çıktı/ ve keystore korunur)
	cargo clean --manifest-path src-tauri/Cargo.toml
	rm -rf src-tauri/gen/android/app/build src-tauri/gen/android/build src-tauri/gen/android/.gradle
	@echo "Temizlendi: cargo target ve Android build/.gradle ($(OUT_DIR)/ ve keystore korundu)."

dev-mobile: ## Masaüstünde telefon genişliğinde (390x844) mobil görünüm testi
	pnpm tauri dev --config '{"app":{"windows":[{"label":"main","title":"Vmarket (Mobile)","width":390,"height":844}]}}'

