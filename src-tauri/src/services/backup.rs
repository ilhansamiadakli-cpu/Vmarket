use crate::domain::models::{BackupImportSummary, LocalBackupPayload};
use crate::error::{AppError, ErrorCode};
use crate::storage::sqlite::backup::{LOCAL_BACKUP_APP_NAME, LOCAL_BACKUP_SCHEMA_VERSION};
use crate::storage::StorageRepository;
use std::sync::Arc;

pub struct BackupService {
    repo: Arc<dyn StorageRepository>,
}

impl BackupService {
    pub fn new(repo: Arc<dyn StorageRepository>) -> Self {
        Self { repo }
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

        self.repo.import_local_backup(payload).await
    }
}
