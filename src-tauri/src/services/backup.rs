use crate::domain::models::{
    BackupImportMode, BackupImportSummary, BackupSettings, BackupSnapshotMeta, LocalBackupPayload,
};
use crate::error::{AppError, ErrorCode};
use crate::storage::sqlite::backup::{LOCAL_BACKUP_APP_NAME, LOCAL_BACKUP_SCHEMA_VERSION};
use crate::storage::StorageRepository;
use chrono::{DateTime, Duration, Utc};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use ulid::Ulid;

const BACKUPS_SUBDIR: &str = "backups";
const PREFS_FILENAME: &str = "backup_prefs.json";
const SNAPSHOT_PREFIX: &str = "vmarket-snap-";
const AUTO_BACKUP_INTERVAL_HOURS: i64 = 24;

pub struct BackupService {
    repo: Arc<dyn StorageRepository>,
    backups_dir: PathBuf,
    prefs_path: PathBuf,
}

impl BackupService {
    pub fn new(repo: Arc<dyn StorageRepository>, app_data_dir: impl AsRef<Path>) -> Self {
        let backups_dir = app_data_dir.as_ref().join(BACKUPS_SUBDIR);
        let prefs_path = backups_dir.join(PREFS_FILENAME);
        Self {
            repo,
            backups_dir,
            prefs_path,
        }
    }

    pub async fn export_json(&self) -> Result<String, AppError> {
        let payload = self.repo.export_local_backup().await?;
        serde_json::to_string_pretty(&payload).map_err(|err| {
            AppError::new(
                ErrorCode::AdapterSchemaDrift,
                format!("Yedek JSON oluşturulamadı: {err}"),
                false,
            )
            .with_source("backup")
        })
    }

    pub async fn import_json(&self, json_str: &str) -> Result<BackupImportSummary, AppError> {
        let payload = parse_and_validate_backup_json(json_str)?;
        self.repo
            .import_local_backup(payload, BackupImportMode::Merge)
            .await
    }

    pub async fn get_settings(&self) -> Result<BackupSettings, AppError> {
        let prefs_path = self.prefs_path.clone();
        run_fs_blocking(move || read_settings_sync(&prefs_path)).await
    }

    pub async fn save_settings(
        &self,
        auto_backup_enabled: bool,
    ) -> Result<BackupSettings, AppError> {
        let prefs_path = self.prefs_path.clone();
        run_fs_blocking(move || {
            let mut settings = read_settings_sync(&prefs_path).unwrap_or_default();
            settings.auto_backup_enabled = auto_backup_enabled;
            settings.max_snapshots = settings.max_snapshots.clamp(1, 50);
            write_settings_sync(&prefs_path, &settings)?;
            Ok(settings)
        })
        .await
    }

    pub async fn list_snapshots(&self) -> Result<Vec<BackupSnapshotMeta>, AppError> {
        let backups_dir = self.backups_dir.clone();
        run_fs_blocking(move || list_snapshots_sync(&backups_dir)).await
    }

    pub async fn create_snapshot(
        &self,
        kind: Option<&str>,
    ) -> Result<BackupSnapshotMeta, AppError> {
        let normalized_kind = if matches!(kind, Some("auto")) {
            "auto"
        } else {
            "manual"
        };

        let payload = self.repo.export_local_backup().await?;
        let backups_dir = self.backups_dir.clone();
        let prefs_path = self.prefs_path.clone();

        run_fs_blocking(move || {
            let json = serde_json::to_string_pretty(&payload).map_err(|err| {
                AppError::new(
                    ErrorCode::AdapterSchemaDrift,
                    format!("Yedek JSON oluşturulamadı: {err}"),
                    false,
                )
                .with_source("backup")
            })?;

            let stamp = Utc::now().format("%Y%m%d-%H%M%S");
            let base_id = format!("{SNAPSHOT_PREFIX}{stamp}-{normalized_kind}.json");
            let id = if backups_dir.join(&base_id).exists() {
                let suffix = Ulid::new().to_string();
                let short = &suffix[suffix.len().saturating_sub(6)..];
                format!("{SNAPSHOT_PREFIX}{stamp}-{short}-{normalized_kind}.json")
            } else {
                base_id
            };

            let target = backups_dir.join(&id);
            atomic_write_file(&target, json.as_bytes())?;

            let size_bytes = std::fs::metadata(&target)
                .map(|m| m.len())
                .unwrap_or_else(|_| json.len() as u64);

            let settings = read_settings_sync(&prefs_path).unwrap_or_default();
            prune_old_snapshots_sync(&backups_dir, settings.max_snapshots)?;

            let meta = BackupSnapshotMeta {
                id,
                created_at: payload.exported_at,
                kind: normalized_kind.to_string(),
                profiles_count: payload.location_profiles.len(),
                basket_items_count: payload.basket_items.len(),
                templates_count: payload.basket_templates.len(),
                size_bytes,
            };
            tracing::info!(
                snapshot_id = %meta.id,
                kind = %meta.kind,
                basket_items = meta.basket_items_count,
                templates = meta.templates_count,
                "Yerel yedek snapshot olusturuldu"
            );
            Ok(meta)
        })
        .await
    }

    pub async fn restore_snapshot(
        &self,
        snapshot_id: &str,
    ) -> Result<BackupImportSummary, AppError> {
        let valid_id = validate_snapshot_id(snapshot_id)?.to_string();
        let path = self.backups_dir.join(valid_id);
        let raw = run_fs_blocking(move || {
            std::fs::read_to_string(&path).map_err(|err| {
                AppError::new(
                    ErrorCode::AdapterSchemaDrift,
                    format!("Yedek dosyası okunamadı: {err}"),
                    false,
                )
                .with_source("backup")
            })
        })
        .await?;
        let payload = parse_and_validate_backup_json(&raw)?;

        let has_local_data = !self.repo.list_basket_items(None).await?.is_empty()
            || !self.repo.list_basket_templates().await?.is_empty();
        if has_local_data {
            self.create_snapshot(Some("auto")).await?;
        }

        let summary = self
            .repo
            .import_local_backup(payload, BackupImportMode::ReplaceBasketAndTemplates)
            .await?;
        tracing::info!(
            snapshot_id = snapshot_id.trim(),
            basket_items = summary.basket_items,
            templates = summary.templates,
            "Yerel yedek snapshot geri yuklendi"
        );
        Ok(summary)
    }

    pub async fn delete_snapshot(&self, snapshot_id: &str) -> Result<(), AppError> {
        let valid_id = validate_snapshot_id(snapshot_id)?.to_string();
        let path = self.backups_dir.join(valid_id);
        run_fs_blocking(move || match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(AppError::new(
                ErrorCode::SyncDeferred,
                format!("Yedek dosyası silinemedi: {err}"),
                true,
            )
            .with_source("backup")),
        })
        .await
    }

    pub async fn maybe_run_auto_backup(&self) -> Result<Option<BackupSnapshotMeta>, AppError> {
        let settings = self.get_settings().await?;
        if !settings.auto_backup_enabled {
            return Ok(None);
        }

        let basket_items = self.repo.list_basket_items(None).await?;
        let templates = self.repo.list_basket_templates().await?;
        if basket_items.is_empty() && templates.is_empty() {
            return Ok(None);
        }

        let cutoff = Utc::now() - Duration::hours(AUTO_BACKUP_INTERVAL_HOURS);
        let existing = self.list_snapshots().await?;
        let has_recent = existing.iter().any(|snap| {
            DateTime::parse_from_rfc3339(&snap.created_at)
                .map(|dt| dt.with_timezone(&Utc) >= cutoff)
                .unwrap_or(false)
        });
        if has_recent {
            return Ok(None);
        }

        self.create_snapshot(Some("auto")).await.map(Some)
    }
}

fn parse_and_validate_backup_json(json_str: &str) -> Result<LocalBackupPayload, AppError> {
    let payload: LocalBackupPayload = serde_json::from_str(json_str).map_err(|err| {
        AppError::new(
            ErrorCode::AdapterSchemaDrift,
            format!("Geçersiz JSON yedek dosyası: {err}"),
            false,
        )
        .with_source("backup")
    })?;

    if payload.app != LOCAL_BACKUP_APP_NAME {
        return Err(AppError::new(
            ErrorCode::AdapterSchemaDrift,
            "Bu dosya geçerli bir Vmarket yedeği değil",
            false,
        )
        .with_source("backup"));
    }

    if payload.schema_version != LOCAL_BACKUP_SCHEMA_VERSION {
        return Err(AppError::new(
            ErrorCode::AdapterSchemaDrift,
            format!(
                "Desteklenmeyen yedek sürümü: v{} (beklenen: v{})",
                payload.schema_version, LOCAL_BACKUP_SCHEMA_VERSION
            ),
            false,
        )
        .with_source("backup"));
    }

    Ok(payload)
}

async fn run_fs_blocking<F, T>(op: F) -> Result<T, AppError>
where
    F: FnOnce() -> Result<T, AppError> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(op)
        .await
        .map_err(|err| {
            AppError::new(
                ErrorCode::SyncDeferred,
                format!("Yedek dosya görevi tamamlanamadı: {err}"),
                true,
            )
            .with_source("backup")
        })?
}

fn read_settings_sync(prefs_path: &Path) -> Result<BackupSettings, AppError> {
    if !prefs_path.exists() {
        return Ok(BackupSettings::default());
    }
    let raw = std::fs::read_to_string(prefs_path).map_err(|err| {
        AppError::new(
            ErrorCode::SyncDeferred,
            format!("Yedek ayarları okunamadı: {err}"),
            true,
        )
        .with_source("backup")
    })?;
    let mut parsed: BackupSettings = serde_json::from_str(&raw).unwrap_or_default();
    parsed.max_snapshots = parsed.max_snapshots.clamp(1, 50);
    Ok(parsed)
}

fn write_settings_sync(prefs_path: &Path, settings: &BackupSettings) -> Result<(), AppError> {
    let bytes = serde_json::to_vec_pretty(settings).map_err(|err| {
        AppError::new(
            ErrorCode::AdapterSchemaDrift,
            format!("Yedek ayarları serileştirilemedi: {err}"),
            false,
        )
        .with_source("backup")
    })?;
    atomic_write_file(prefs_path, &bytes)
}

fn list_snapshots_sync(backups_dir: &Path) -> Result<Vec<BackupSnapshotMeta>, AppError> {
    if !backups_dir.exists() {
        return Ok(Vec::new());
    }

    let entries = std::fs::read_dir(backups_dir).map_err(|err| {
        AppError::new(
            ErrorCode::SyncDeferred,
            format!("Yedek klasörü okunamadı: {err}"),
            true,
        )
        .with_source("backup")
    })?;

    let mut snapshots = Vec::new();
    for entry in entries.flatten() {
        let file_type = match entry.file_type() {
            Ok(ft) => ft,
            Err(_) => continue,
        };
        if !file_type.is_file() {
            continue;
        }
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        if !name.starts_with(SNAPSHOT_PREFIX) || !name.ends_with(".json") {
            continue;
        }

        let path = entry.path();
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(payload) = serde_json::from_str::<LocalBackupPayload>(&raw) else {
            continue;
        };
        let size_bytes = entry
            .metadata()
            .map(|m| m.len())
            .unwrap_or_else(|_| raw.len() as u64);
        let kind = if name.ends_with("-auto.json") {
            "auto".to_string()
        } else {
            "manual".to_string()
        };

        snapshots.push(BackupSnapshotMeta {
            id: name.to_string(),
            created_at: payload.exported_at,
            kind,
            profiles_count: payload.location_profiles.len(),
            basket_items_count: payload.basket_items.len(),
            templates_count: payload.basket_templates.len(),
            size_bytes,
        });
    }

    snapshots.sort_by(|a, b| {
        b.created_at
            .cmp(&a.created_at)
            .then_with(|| b.id.cmp(&a.id))
    });
    Ok(snapshots)
}

fn prune_old_snapshots_sync(backups_dir: &Path, max_snapshots: usize) -> Result<(), AppError> {
    let limit = max_snapshots.clamp(1, 50);
    let auto_snapshots: Vec<BackupSnapshotMeta> = list_snapshots_sync(backups_dir)?
        .into_iter()
        .filter(|snap| snap.kind == "auto")
        .collect();
    if auto_snapshots.len() <= limit {
        return Ok(());
    }
    for stale in auto_snapshots.into_iter().skip(limit) {
        let _ = std::fs::remove_file(backups_dir.join(&stale.id));
    }
    Ok(())
}

fn validate_snapshot_id(snapshot_id: &str) -> Result<&str, AppError> {
    let trimmed = snapshot_id.trim();
    if trimmed.is_empty()
        || trimmed.contains("..")
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
        || trimmed.starts_with('.')
        || trimmed == PREFS_FILENAME
        || !trimmed.starts_with(SNAPSHOT_PREFIX)
        || !trimmed.ends_with(".json")
    {
        return Err(AppError::new(
            ErrorCode::AdapterSchemaDrift,
            "Geçersiz yedek dosya adı",
            false,
        )
        .with_source("backup"));
    }
    Ok(trimmed)
}

fn atomic_write_file(target: &Path, bytes: &[u8]) -> Result<(), AppError> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|err| {
            AppError::new(
                ErrorCode::SyncDeferred,
                format!("Yedek klasörü oluşturulamadı: {err}"),
                true,
            )
            .with_source("backup")
        })?;
    }

    let file_name = target
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("backup");
    let tmp_name = format!(".{file_name}.tmp-{}", Ulid::new());
    let tmp_path = target.with_file_name(tmp_name);

    std::fs::write(&tmp_path, bytes).map_err(|err| {
        AppError::new(
            ErrorCode::SyncDeferred,
            format!("Yedek dosyası yazılamadı: {err}"),
            true,
        )
        .with_source("backup")
    })?;

    if let Err(err) = std::fs::rename(&tmp_path, target) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(AppError::new(
            ErrorCode::SyncDeferred,
            format!("Yedek dosyası kaydedilemedi: {err}"),
            true,
        )
        .with_source("backup"));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::models::{LocationProfile, Product, UnitType};
    use crate::storage::sqlite::SqliteRepository;
    use chrono::SecondsFormat;

    fn make_temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vmarket-backup-test-{}", Ulid::new()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    async fn seed_repo(repo: &Arc<SqliteRepository>) {
        let now = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
        repo.upsert_location_profile(LocationProfile {
            id: "loc-of".to_string(),
            label: "Trabzon / Of".to_string(),
            city: "Trabzon".to_string(),
            district: "Of".to_string(),
            latitude: 40.9476,
            longitude: 40.2694,
            radius_km: 5.0,
            is_active: true,
            created_at: now.clone(),
            updated_at: now.clone(),
        })
        .await
        .expect("profile");

        repo.upsert_products(&[Product {
            product_key: "p-sut".to_string(),
            barcode: None,
            title: "Sutas Sut 1 L".to_string(),
            brand: Some("Sutas".to_string()),
            canonical_name: "sutas sut 1 l".to_string(),
            canonical_category: Some("Sut".to_string()),
            unit_type: UnitType::Milliliter,
            net_quantity: Some(1000.0),
            pack_count: 1,
            image_url: None,
            source_adapter: "marketfiyati".to_string(),
            first_seen_at: now.clone(),
            updated_at: now,
        }])
        .await
        .expect("product");

        repo.add_basket_item("p-sut", 2, None)
            .await
            .expect("basket");
    }

    #[tokio::test]
    async fn snapshot_lifecycle_list_restore_delete_and_rotation() {
        let temp_dir = make_temp_dir();
        let src_repo = Arc::new(SqliteRepository::open_in_memory().expect("src"));
        seed_repo(&src_repo).await;

        let service = BackupService::new(src_repo.clone(), &temp_dir);

        // maxSnapshots = 2 rotasyonu test et
        write_settings_sync(
            &service.prefs_path,
            &BackupSettings {
                auto_backup_enabled: true,
                max_snapshots: 2,
            },
        )
        .expect("write prefs");

        let s1 = service.create_snapshot(Some("auto")).await.expect("s1");
        rewrite_snapshot_exported_at(&service.backups_dir, &s1.id, "2026-12-27T10:00:00Z");
        let s2 = service.create_snapshot(Some("auto")).await.expect("s2");
        rewrite_snapshot_exported_at(&service.backups_dir, &s2.id, "2026-12-27T11:00:00Z");
        let s3 = service.create_snapshot(Some("auto")).await.expect("s3");

        let list = service.list_snapshots().await.expect("list snapshots");
        assert_eq!(
            list.len(),
            2,
            "max_snapshots=2 rotasyonu yalnizca en eski auto snapshot'i silmeli"
        );
        assert!(!list.iter().any(|s| s.id == s1.id));
        assert!(list.iter().any(|s| s.id == s2.id));
        assert!(list.iter().any(|s| s.id == s3.id));
        assert_eq!(s3.kind, "auto");
        assert_eq!(s3.basket_items_count, 1);
        assert!(s1.id != s2.id);

        // Temiz DB'ye snapshot geri yukle
        let dst_repo = Arc::new(SqliteRepository::open_in_memory().expect("dst"));
        let dst_service = BackupService::new(dst_repo.clone(), &temp_dir);
        let summary = dst_service.restore_snapshot(&s3.id).await.expect("restore");
        assert_eq!(summary.profiles, 1);
        assert_eq!(summary.basket_items, 1);

        // Silme
        dst_service.delete_snapshot(&s3.id).await.expect("delete");
        let after_del = dst_service
            .list_snapshots()
            .await
            .expect("list after del");
        assert!(!after_del.iter().any(|s| s.id == s3.id));

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[tokio::test]
    async fn auto_backup_respects_empty_db_disabled_and_24h_cooldown() {
        let temp_dir = make_temp_dir();
        let repo = Arc::new(SqliteRepository::open_in_memory().expect("db"));
        let service = BackupService::new(repo.clone(), &temp_dir);

        // Bos DB -> oto-yedek alinmaz
        assert!(service.maybe_run_auto_backup().await.expect("empty").is_none());

        seed_repo(&repo).await;

        // Kapaliysa -> oto-yedek alinmaz
        service.save_settings(false).await.expect("disable");
        assert!(service.maybe_run_auto_backup().await.expect("disabled").is_none());

        // Acinca -> ilk cagri "auto" alir, ikinci cagri 24s soguma suresi nedeniyle None doner
        service.save_settings(true).await.expect("enable");
        let first = service.maybe_run_auto_backup().await.expect("first");
        assert!(first.is_some());
        assert_eq!(first.as_ref().map(|s| s.kind.as_str()), Some("auto"));

        let second = service.maybe_run_auto_backup().await.expect("second");
        assert!(second.is_none());

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[tokio::test]
    async fn snapshot_commands_reject_path_traversal() {
        let temp_dir = make_temp_dir();
        let repo = Arc::new(SqliteRepository::open_in_memory().expect("db"));
        let service = BackupService::new(repo, &temp_dir);

        for bad in [
            "../secret.json",
            "sub/file.json",
            "sub\\file.json",
            "backup_prefs.json",
            "other-file.json",
            "not-json.txt",
            ".hidden.json",
            "",
        ] {
            assert!(service.restore_snapshot(bad).await.is_err(), "restore should reject {bad}");
            assert!(service.delete_snapshot(bad).await.is_err(), "delete should reject {bad}");
        }

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[tokio::test]
    async fn restore_snapshot_replaces_basket_and_templates_to_exact_snapshot_state() {
        let temp_dir = make_temp_dir();
        let repo = Arc::new(SqliteRepository::open_in_memory().expect("db"));
        let now = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);

        repo.upsert_location_profile(LocationProfile {
            id: "loc-of".to_string(),
            label: "Trabzon / Of".to_string(),
            city: "Trabzon".to_string(),
            district: "Of".to_string(),
            latitude: 40.9476,
            longitude: 40.2694,
            radius_km: 5.0,
            is_active: true,
            created_at: now.clone(),
            updated_at: now.clone(),
        })
        .await
        .expect("profile");

        let mut all_products = Vec::new();
        for idx in 1..=9 {
            all_products.push(Product {
                product_key: format!("p-{idx}"),
                barcode: None,
                title: format!("Urun {idx}"),
                brand: None,
                canonical_name: format!("urun {idx}"),
                canonical_category: Some("Temel".to_string()),
                unit_type: UnitType::Piece,
                net_quantity: Some(1.0),
                pack_count: 1,
                image_url: None,
                source_adapter: "marketfiyati".to_string(),
                first_seen_at: now.clone(),
                updated_at: now.clone(),
            });
        }
        repo.upsert_products(&all_products).await.expect("products");

        // 7 urun + 2 sablon ile snapshot al
        for idx in 1..=7 {
            repo.add_basket_item(&format!("p-{idx}"), 1, None)
                .await
                .expect("add basket");
        }
        let tpl1_keys = vec!["p-1".to_string(), "p-2".to_string()];
        let tpl2_keys = vec!["p-3".to_string(), "p-4".to_string()];
        repo.save_basket_as_template("Haftalik", Some(&tpl1_keys))
            .await
            .expect("tpl1");
        repo.save_basket_as_template("Kahvaltilik", Some(&tpl2_keys))
            .await
            .expect("tpl2");

        let service = BackupService::new(repo.clone(), &temp_dir);
        let snap = service
            .create_snapshot(Some("manual"))
            .await
            .expect("snapshot");
        assert_eq!(snap.basket_items_count, 7);
        assert_eq!(snap.templates_count, 2);

        // Snapshot sonrasi 2 yeni urun + 1 yeni sablon ("deneme") ekle
        repo.add_basket_item("p-8", 1, None).await.expect("add 8");
        repo.add_basket_item("p-9", 1, None).await.expect("add 9");
        let extra_keys = vec!["p-8".to_string()];
        repo.save_basket_as_template("deneme", Some(&extra_keys))
            .await
            .expect("deneme tpl");

        assert_eq!(repo.list_basket_items(None).await.expect("9").len(), 9);
        assert_eq!(repo.list_basket_templates().await.expect("3").len(), 3);

        // Snapshot'tan geri yukle -> tam 7 urun ve tam 2 sablon kalmali ("deneme" gitmeli)
        let summary = service.restore_snapshot(&snap.id).await.expect("restore");
        assert_eq!(summary.basket_items, 7);
        assert_eq!(summary.templates, 2);

        let basket_after = repo.list_basket_items(None).await.expect("after basket");
        assert_eq!(basket_after.len(), 7);
        assert!(!basket_after.iter().any(|b| b.product.product_key == "p-8"));
        assert!(!basket_after.iter().any(|b| b.product.product_key == "p-9"));

        let templates_after = repo.list_basket_templates().await.expect("after tpls");
        assert_eq!(templates_after.len(), 2);
        assert!(!templates_after.iter().any(|t| t.name == "deneme"));

        // Konum profili korunmus olmali
        assert_eq!(
            repo.list_location_profiles().await.expect("profiles").len(),
            1
        );

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    fn rewrite_snapshot_exported_at(backups_dir: &Path, snapshot_id: &str, exported_at: &str) {
        let path = backups_dir.join(snapshot_id);
        let raw = std::fs::read_to_string(&path).expect("read snapshot json");
        let mut payload: LocalBackupPayload =
            serde_json::from_str(&raw).expect("parse snapshot json");
        payload.exported_at = exported_at.to_string();
        let updated = serde_json::to_string_pretty(&payload).expect("serialize snapshot json");
        std::fs::write(&path, updated).expect("write snapshot json");
    }

    #[tokio::test]
    async fn auto_backup_rotation_preserves_manual_snapshots() {
        let temp_dir = make_temp_dir();
        let repo = Arc::new(SqliteRepository::open_in_memory().expect("db"));
        seed_repo(&repo).await;

        let service = BackupService::new(repo, &temp_dir);
        write_settings_sync(
            &service.prefs_path,
            &BackupSettings {
                auto_backup_enabled: true,
                max_snapshots: 2,
            },
        )
        .expect("write prefs");

        let manual = service
            .create_snapshot(Some("manual"))
            .await
            .expect("manual snap");
        rewrite_snapshot_exported_at(&service.backups_dir, &manual.id, "2026-12-27T10:00:00Z");

        let auto1 = service
            .create_snapshot(Some("auto"))
            .await
            .expect("auto1 snap");
        rewrite_snapshot_exported_at(&service.backups_dir, &auto1.id, "2026-12-27T11:00:00Z");

        let auto2 = service
            .create_snapshot(Some("auto"))
            .await
            .expect("auto2 snap");

        let list_after_2_auto = service.list_snapshots().await.expect("list after 2 auto");
        assert!(
            list_after_2_auto.iter().any(|s| s.id == manual.id),
            "manual snapshot otomatik rotasyonla silinmemeli"
        );
        assert!(list_after_2_auto.iter().any(|s| s.id == auto1.id));
        assert!(list_after_2_auto.iter().any(|s| s.id == auto2.id));
        assert_eq!(list_after_2_auto.len(), 3);

        // Ucuncu auto snapshot geldiginde yalnizca en eski auto (auto1) budanmali, manual korunmali
        rewrite_snapshot_exported_at(&service.backups_dir, &auto2.id, "2026-12-27T12:00:00Z");
        let auto3 = service
            .create_snapshot(Some("auto"))
            .await
            .expect("auto3 snap");

        let list_after_3_auto = service.list_snapshots().await.expect("list after 3 auto");
        assert!(
            list_after_3_auto.iter().any(|s| s.id == manual.id),
            "manual snapshot 3. auto snapshot sonrasinda da korunmali"
        );
        assert_eq!(
            list_after_3_auto
                .iter()
                .filter(|s| s.kind == "auto")
                .count(),
            2,
            "auto snapshot sayisi max_snapshots=2 ile sinirli kalmali"
        );
        assert!(
            !list_after_3_auto.iter().any(|s| s.id == auto1.id),
            "en eski auto snapshot budanmali"
        );
        assert!(list_after_3_auto.iter().any(|s| s.id == auto2.id));
        assert!(list_after_3_auto.iter().any(|s| s.id == auto3.id));

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[tokio::test]
    async fn restore_snapshot_creates_pre_restore_safety_snapshot_when_local_data_exists() {
        let temp_dir = make_temp_dir();
        let repo = Arc::new(SqliteRepository::open_in_memory().expect("db"));
        seed_repo(&repo).await;

        let service = BackupService::new(repo.clone(), &temp_dir);
        let snap = service
            .create_snapshot(Some("manual"))
            .await
            .expect("manual snapshot");
        assert_eq!(snap.basket_items_count, 1);

        let now = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
        repo.upsert_products(&[Product {
            product_key: "p-yeni".to_string(),
            barcode: None,
            title: "Yeni Urun 1 Adet".to_string(),
            brand: Some("Test".to_string()),
            canonical_name: "yeni urun 1 adet".to_string(),
            canonical_category: Some("Temel".to_string()),
            unit_type: UnitType::Piece,
            net_quantity: Some(1.0),
            pack_count: 1,
            image_url: None,
            source_adapter: "marketfiyati".to_string(),
            first_seen_at: now.clone(),
            updated_at: now,
        }])
        .await
        .expect("new product");
        repo.add_basket_item("p-yeni", 1, None)
            .await
            .expect("add p-yeni");

        service
            .restore_snapshot(&snap.id)
            .await
            .expect("restore manual snapshot");

        let snapshots = service.list_snapshots().await.expect("list snapshots");
        let safety_snap = snapshots
            .iter()
            .find(|s| s.id != snap.id && s.kind == "auto")
            .expect("geri yukleme oncesi otomatik guvenlik snapshot'i olusturulmali");
        assert_eq!(safety_snap.basket_items_count, 2);

        service
            .restore_snapshot(&safety_snap.id)
            .await
            .expect("restore safety snapshot");

        let basket_after_undo = repo.list_basket_items(None).await.expect("basket after undo");
        assert_eq!(basket_after_undo.len(), 2);
        assert!(
            basket_after_undo
                .iter()
                .any(|item| item.product.product_key == "p-yeni"),
            "guvenlik snapshot'i geri yuklendiginde p-yeni eksiksiz geri gelmeli"
        );

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[tokio::test]
    async fn restore_snapshot_does_not_create_safety_snapshot_when_target_file_is_invalid() {
        let temp_dir = make_temp_dir();
        let repo = Arc::new(SqliteRepository::open_in_memory().expect("db"));
        seed_repo(&repo).await;

        let service = BackupService::new(repo.clone(), &temp_dir);
        std::fs::create_dir_all(&service.backups_dir).expect("backups dir");
        let invalid_id = "vmarket-snap-20261229-000000-manual.json";
        std::fs::write(service.backups_dir.join(invalid_id), "{ bozuk json")
            .expect("write invalid snapshot");

        let result = service.restore_snapshot(invalid_id).await;
        assert!(
            result.is_err(),
            "gecersiz JSON snapshot geri yuklemesi hata donmeli"
        );

        let snapshots = service.list_snapshots().await.expect("list snapshots");
        assert!(
            !snapshots.iter().any(|s| s.kind == "auto"),
            "bozuk hedef dosya icin gereksiz auto guvenlik snapshot'i olusturulmamali"
        );
        assert_eq!(
            repo.list_basket_items(None).await.expect("basket").len(),
            1,
            "mevcut sepet verisi bozulmamali"
        );

        let _ = std::fs::remove_dir_all(&temp_dir);
    }
}
