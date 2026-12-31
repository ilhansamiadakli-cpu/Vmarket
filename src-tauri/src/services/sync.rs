use crate::domain::models::{
    BasketItem, BasketTemplateSyncItem, BasketTemplateSyncRecord, LocationProfile, MarketChain,
    OptimizerSettings, PriceHistoryPoint, Product, Store, SyncChangeSet, SyncConfigInput,
    SyncReport, SyncStateRecord, SyncStatus, SyncTombstone, TopQueryItem, UnitPriceBasis, UnitType,
};
use crate::error::{AppError, ErrorCode};
use crate::storage::StorageRepository;
use async_trait::async_trait;
use chrono::{SecondsFormat, Utc};
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const SYNC_CONNECT_TIMEOUT_SECS: u64 = 5;
const SYNC_REQUEST_TIMEOUT_SECS: u64 = 20;
const MAX_PIPELINE_BATCH: usize = 40;
const SYNC_CONFIG_FILENAME: &str = "sync_config.json";
const SYNC_SOURCE_ID: &str = "turso_sync";

#[derive(Clone, Serialize, Deserialize)]
pub struct SyncCredentials {
    pub database_url: String,
    pub auth_token: String,
}

impl fmt::Debug for SyncCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SyncCredentials")
            .field("database_url", &mask_database_url(&self.database_url))
            .field("auth_token", &"[REDACTED]")
            .finish()
    }
}

/// URL'i dogrular ve `/v2/pipeline` HTTPS uc noktasina donusturur.
pub fn normalize_pipeline_url(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(AppError::new(
            ErrorCode::SyncDeferred,
            "Veritabani URL adresi bos olamaz",
            false,
        )
        .with_source(SYNC_SOURCE_ID));
    }

    let (scheme, rest) = if let Some(r) = trimmed.strip_prefix("libsql://") {
        ("https", r)
    } else if let Some(r) = trimmed.strip_prefix("https://") {
        ("https", r)
    } else if cfg!(test) && trimmed.starts_with("http://127.0.0.1") {
        let r = trimmed.trim_start_matches("http://");
        ("http", r)
    } else {
        return Err(AppError::new(
            ErrorCode::SyncDeferred,
            "Yalnizca libsql:// veya https:// Turso URL adresi desteklenir",
            false,
        )
        .with_source(SYNC_SOURCE_ID));
    };

    let host = rest
        .split('/')
        .next()
        .unwrap_or("")
        .split('?')
        .next()
        .unwrap_or("")
        .rsplit('@')
        .next()
        .unwrap_or("")
        .trim();

    if host.is_empty() || host.contains(' ') {
        return Err(AppError::new(
            ErrorCode::SyncDeferred,
            "Gecersiz veritabani ana makine adi",
            false,
        )
        .with_source(SYNC_SOURCE_ID));
    }

    Ok(format!("{scheme}://{host}/v2/pipeline"))
}

/// UI'da gostermek uzere yalnizca scheme + host kismini dondurur (token/path/query silinir).
pub fn mask_database_url(raw: &str) -> String {
    let trimmed = raw.trim();
    let (scheme, rest) = if let Some(r) = trimmed.strip_prefix("libsql://") {
        ("https", r)
    } else if let Some(r) = trimmed.strip_prefix("https://") {
        ("https", r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        ("http", r)
    } else {
        return "***".to_string();
    };
    let host = rest
        .split('/')
        .next()
        .unwrap_or("")
        .split('?')
        .next()
        .unwrap_or("")
        .rsplit('@')
        .next()
        .unwrap_or("");
    if host.is_empty() {
        "***".to_string()
    } else {
        format!("{scheme}://{host}")
    }
}

fn config_path_in_dir(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join(SYNC_CONFIG_FILENAME)
}

fn load_credentials_file(path: &Path) -> Result<Option<SyncCredentials>, AppError> {
    if !path.exists() {
        return Ok(None);
    }
    let content = std::fs::read_to_string(path).map_err(|_| {
        AppError::new(
            ErrorCode::SyncDeferred,
            "Senkronizasyon ayar dosyasi okunamadi",
            false,
        )
        .with_source(SYNC_SOURCE_ID)
    })?;
    let creds: SyncCredentials = serde_json::from_str(&content).map_err(|_| {
        AppError::new(
            ErrorCode::SyncDeferred,
            "Senkronizasyon ayar dosyasi bicimi gecersiz",
            false,
        )
        .with_source(SYNC_SOURCE_ID)
    })?;
    if creds.database_url.trim().is_empty() || creds.auth_token.trim().is_empty() {
        return Ok(None);
    }
    Ok(Some(creds))
}

fn save_credentials_file(path: &Path, creds: &SyncCredentials) -> Result<(), AppError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|_| {
            AppError::new(
                ErrorCode::SyncDeferred,
                "Senkronizasyon ayar dizini olusturulamadi",
                false,
            )
            .with_source(SYNC_SOURCE_ID)
        })?;
    }

    let payload = serde_json::to_vec_pretty(creds).map_err(|_| {
        AppError::new(
            ErrorCode::SyncDeferred,
            "Senkronizasyon ayari serilestirilemedi",
            false,
        )
        .with_source(SYNC_SOURCE_ID)
    })?;

    #[cfg(unix)]
    {
        use std::fs::OpenOptions;
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

        let mut file = OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(0o600)
            .open(path)
            .map_err(|_| {
                AppError::new(
                    ErrorCode::SyncDeferred,
                    "Senkronizasyon ayar dosyasi yazilamadi",
                    false,
                )
                .with_source(SYNC_SOURCE_ID)
            })?;
        file.write_all(&payload).map_err(|_| {
            AppError::new(
                ErrorCode::SyncDeferred,
                "Senkronizasyon ayar dosyasi kaydedilemedi",
                false,
            )
            .with_source(SYNC_SOURCE_ID)
        })?;
        let perms = std::fs::Permissions::from_mode(0o600);
        std::fs::set_permissions(path, perms).map_err(|_| {
            AppError::new(
                ErrorCode::SyncDeferred,
                "Senkronizasyon ayar dosyasi izinleri ayarlanamadi",
                false,
            )
            .with_source(SYNC_SOURCE_ID)
        })?;
    }

    #[cfg(not(unix))]
    {
        std::fs::write(path, payload).map_err(|_| {
            AppError::new(
                ErrorCode::SyncDeferred,
                "Senkronizasyon ayar dosyasi yazilamadi",
                false,
            )
            .with_source(SYNC_SOURCE_ID)
        })?;
    }

    Ok(())
}

fn delete_credentials_file(path: &Path) -> Result<(), AppError> {
    if path.exists() {
        std::fs::remove_file(path).map_err(|_| {
            AppError::new(
                ErrorCode::SyncDeferred,
                "Senkronizasyon ayar dosyasi silinemedi",
                false,
            )
            .with_source(SYNC_SOURCE_ID)
        })?;
    }
    Ok(())
}

fn redact_token_if_present(text: &str, token: &str) -> String {
    if token.is_empty() {
        text.to_string()
    } else {
        text.replace(token, "[REDACTED]")
    }
}

#[derive(Debug, Clone)]
pub struct PipelineStatement {
    pub sql: String,
    pub args: Vec<Value>,
}

impl PipelineStatement {
    fn new(sql: &str, args: Vec<Value>) -> Self {
        Self {
            sql: sql.to_string(),
            args,
        }
    }

    fn to_request_json(&self) -> Value {
        json!({
            "type": "execute",
            "stmt": {
                "sql": self.sql,
                "args": self.args,
            }
        })
    }
}

fn arg_text(val: &str) -> Value {
    json!({ "type": "text", "value": val })
}

fn arg_opt_text(val: &Option<String>) -> Value {
    match val {
        Some(v) => arg_text(v),
        None => json!({ "type": "null" }),
    }
}

fn arg_int(val: i64) -> Value {
    json!({ "type": "integer", "value": val.to_string() })
}

fn arg_float(val: f64) -> Value {
    if val.is_finite() {
        json!({ "type": "float", "value": val })
    } else {
        json!({ "type": "null" })
    }
}

fn arg_opt_float(val: Option<f64>) -> Value {
    match val {
        Some(v) => arg_float(v),
        None => json!({ "type": "null" }),
    }
}

fn parse_cell_text(cell: Option<&Value>) -> Option<String> {
    let obj = cell?;
    let ty = obj.get("type")?.as_str()?;
    if ty == "null" {
        return None;
    }
    match obj.get("value") {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

fn parse_cell_i64(cell: Option<&Value>) -> Option<i64> {
    let obj = cell?;
    let ty = obj.get("type")?.as_str()?;
    if ty == "null" {
        return None;
    }
    match obj.get("value") {
        Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Some(Value::String(s)) => s.parse::<i64>().ok(),
        _ => None,
    }
}

fn parse_cell_f64(cell: Option<&Value>) -> Option<f64> {
    let obj = cell?;
    let ty = obj.get("type")?.as_str()?;
    if ty == "null" {
        return None;
    }
    match obj.get("value") {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => s.parse::<f64>().ok(),
        _ => None,
    }
}

#[derive(Debug, Clone, Default)]
pub struct PipelineQueryResult {
    pub rows: Vec<Vec<Value>>,
}

#[async_trait]
pub trait SyncRemoteTransport: Send + Sync {
    async fn execute_pipeline(
        &self,
        creds: &SyncCredentials,
        statements: &[PipelineStatement],
        cancel: CancellationToken,
    ) -> Result<Vec<PipelineQueryResult>, AppError>;

    async fn execute_transaction(
        &self,
        creds: &SyncCredentials,
        statements: &[PipelineStatement],
        read_only: bool,
        cancel: CancellationToken,
    ) -> Result<Vec<PipelineQueryResult>, AppError>;
}

struct PipelineBatchResponse {
    results: Vec<PipelineQueryResult>,
    baton: Option<String>,
    base_url: Option<String>,
}

struct PipelineBatchError {
    error: AppError,
    baton: Option<String>,
    base_url: Option<String>,
}

fn resolve_baton_endpoint(base_url: &str, fallback: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    let allowed = trimmed.starts_with("https://")
        || (cfg!(test) && trimmed.starts_with("http://127.0.0.1"));
    if !allowed {
        return fallback.to_string();
    }
    if trimmed.ends_with("/v2/pipeline") {
        trimmed.to_string()
    } else {
        format!("{trimmed}/v2/pipeline")
    }
}

fn build_pipeline_request_body(
    baton: Option<&str>,
    chunk: &[PipelineStatement],
    close_stream: bool,
) -> Value {
    let mut requests: Vec<Value> = chunk.iter().map(|s| s.to_request_json()).collect();
    if close_stream {
        requests.push(json!({ "type": "close" }));
    }
    match baton {
        Some(b) => json!({ "baton": b, "requests": requests }),
        None => json!({ "requests": requests }),
    }
}

fn build_rollback_request_body(baton: &str) -> Value {
    json!({
        "baton": baton,
        "requests": [
            PipelineStatement::new("ROLLBACK", vec![]).to_request_json(),
            { "type": "close" }
        ]
    })
}

fn parse_pipeline_batch_response(
    json_body: &Value,
    expected_len: usize,
    auth_token: &str,
) -> Result<PipelineBatchResponse, PipelineBatchError> {
    let next_baton = json_body
        .get("baton")
        .and_then(Value::as_str)
        .map(str::to_string);
    let next_base_url = json_body
        .get("base_url")
        .and_then(Value::as_str)
        .map(str::to_string);

    let Some(results) = json_body.get("results").and_then(Value::as_array) else {
        return Err(PipelineBatchError {
            error: AppError::new(
                ErrorCode::SyncDeferred,
                "Turso yanitinda results alani bulunamadi",
                true,
            )
            .with_source(SYNC_SOURCE_ID),
            baton: next_baton,
            base_url: next_base_url,
        });
    };

    if results.len() < expected_len {
        return Err(PipelineBatchError {
            error: AppError::new(
                ErrorCode::SyncDeferred,
                "Turso yanitinda eksik sonuc sayisi",
                true,
            )
            .with_source(SYNC_SOURCE_ID),
            baton: next_baton,
            base_url: next_base_url,
        });
    }

    let mut parsed = Vec::with_capacity(expected_len);
    for res in results.iter().take(expected_len) {
        let rtype = res.get("type").and_then(Value::as_str).unwrap_or("");
        if rtype != "ok" {
            let raw_err = res
                .get("error")
                .and_then(|e| e.get("message"))
                .and_then(Value::as_str)
                .unwrap_or("Uzak veritabani sorgu hatasi");
            let safe_err = redact_token_if_present(raw_err, auth_token);
            tracing::warn!(
                error = %safe_err,
                rtype = %rtype,
                "SYNC_DEFERRED: Turso pipeline sorgusu hata dondu"
            );
            return Err(PipelineBatchError {
                error: AppError::new(
                    ErrorCode::SyncDeferred,
                    "Uzak veritabani senkronizasyonu ertelendi",
                    true,
                )
                .with_source(SYNC_SOURCE_ID),
                baton: next_baton,
                base_url: next_base_url,
            });
        }

        let rows = res
            .get("response")
            .and_then(|r| r.get("result"))
            .and_then(|r| r.get("rows"))
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|row| row.as_array().cloned())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        parsed.push(PipelineQueryResult { rows });
    }

    Ok(PipelineBatchResponse {
        results: parsed,
        baton: next_baton,
        base_url: next_base_url,
    })
}

#[async_trait]
trait HranaPipelineExchange: Send + Sync {
    async fn post_pipeline_json(
        &self,
        endpoint: &str,
        auth_header: &str,
        body: &Value,
        cancel: CancellationToken,
    ) -> Result<Value, AppError>;

    async fn post_rollback_json(&self, endpoint: &str, auth_header: &str, body: &Value);
}

#[allow(clippy::too_many_arguments)]
async fn send_pipeline_batch_via<E: HranaPipelineExchange + ?Sized>(
    exchange: &E,
    endpoint: &str,
    auth_header: &str,
    auth_token: &str,
    baton: Option<&str>,
    chunk: &[PipelineStatement],
    close_stream: bool,
    cancel: CancellationToken,
) -> Result<PipelineBatchResponse, PipelineBatchError> {
    let body = build_pipeline_request_body(baton, chunk, close_stream);
    let json_body = exchange
        .post_pipeline_json(endpoint, auth_header, &body, cancel)
        .await
        .map_err(|error| PipelineBatchError {
            error,
            baton: None,
            base_url: None,
        })?;
    parse_pipeline_batch_response(&json_body, chunk.len(), auth_token)
}

async fn best_effort_rollback_via<E: HranaPipelineExchange + ?Sized>(
    exchange: &E,
    endpoint: &str,
    auth_header: &str,
    baton: &str,
) {
    tracing::warn!("Turso transaction hatasi sonrasi ROLLBACK gonderiliyor");
    let body = build_rollback_request_body(baton);
    exchange.post_rollback_json(endpoint, auth_header, &body).await;
}

async fn execute_transaction_via<E: HranaPipelineExchange + ?Sized>(
    exchange: &E,
    creds: &SyncCredentials,
    statements: &[PipelineStatement],
    read_only: bool,
    cancel: CancellationToken,
) -> Result<Vec<PipelineQueryResult>, AppError> {
    if statements.is_empty() {
        return Ok(Vec::new());
    }
    let mut active_endpoint = normalize_pipeline_url(&creds.database_url)?;
    let auth_header = format!("Bearer {}", creds.auth_token.trim());

    // 1. Transaction'i ayri bir istekte baslat; BEGIN basarisizsa hicbir DML calistirma.
    let begin_stmt = [PipelineStatement::new(
        if read_only {
            "BEGIN"
        } else {
            "BEGIN IMMEDIATE"
        },
        vec![],
    )];
    let begin_batch = match send_pipeline_batch_via(
        exchange,
        &active_endpoint,
        &auth_header,
        &creds.auth_token,
        None,
        &begin_stmt,
        false,
        cancel.child_token(),
    )
    .await
    {
        Ok(batch) => batch,
        Err(batch_err) => {
            if let Some(ref base) = batch_err.base_url {
                active_endpoint = resolve_baton_endpoint(base, &active_endpoint);
            }
            if let Some(rollback_baton) = batch_err.baton {
                best_effort_rollback_via(exchange, &active_endpoint, &auth_header, &rollback_baton)
                    .await;
            }
            return Err(batch_err.error);
        }
    };

    if let Some(ref base) = begin_batch.base_url {
        active_endpoint = resolve_baton_endpoint(base, &active_endpoint);
    }
    let mut active_baton = match begin_batch.baton {
        Some(baton) => Some(baton),
        None => {
            return Err(AppError::new(
                ErrorCode::SyncDeferred,
                "Turso transaction oturumu beklenmedik sekilde kapandi",
                true,
            )
            .with_source(SYNC_SOURCE_ID));
        }
    };

    // 2. Tum veri komutlarini COMMIT eklemeden ve akisi kapatmadan chunk'lar halinde gonder.
    let mut raw_results = Vec::with_capacity(statements.len());
    for chunk in statements.chunks(MAX_PIPELINE_BATCH) {
        match send_pipeline_batch_via(
            exchange,
            &active_endpoint,
            &auth_header,
            &creds.auth_token,
            active_baton.as_deref(),
            chunk,
            false,
            cancel.child_token(),
        )
        .await
        {
            Ok(batch) => {
                if let Some(ref base) = batch.base_url {
                    active_endpoint = resolve_baton_endpoint(base, &active_endpoint);
                }
                active_baton = batch.baton;
                raw_results.extend(batch.results);

                if active_baton.is_none() {
                    return Err(AppError::new(
                        ErrorCode::SyncDeferred,
                        "Turso transaction oturumu beklenmedik sekilde kapandi",
                        true,
                    )
                    .with_source(SYNC_SOURCE_ID));
                }
            }
            Err(batch_err) => {
                if let Some(ref base) = batch_err.base_url {
                    active_endpoint = resolve_baton_endpoint(base, &active_endpoint);
                }
                if let Some(rollback_baton) = batch_err.baton.or(active_baton.take()) {
                    best_effort_rollback_via(
                        exchange,
                        &active_endpoint,
                        &auth_header,
                        &rollback_baton,
                    )
                    .await;
                }
                return Err(batch_err.error);
            }
        }
    }

    if raw_results.len() != statements.len() {
        if let Some(rollback_baton) = active_baton.take() {
            best_effort_rollback_via(exchange, &active_endpoint, &auth_header, &rollback_baton)
                .await;
        }
        return Err(AppError::new(
            ErrorCode::SyncDeferred,
            "Turso transaction yanit sayisi beklenenden farkli",
            true,
        )
        .with_source(SYNC_SOURCE_ID));
    }

    // 3. Tum komutlarin basarili oldugu dogrulandiktan sonra COMMIT'i ayri istekte gonder.
    let commit_stmt = [PipelineStatement::new("COMMIT", vec![])];
    let commit_baton = active_baton.take();
    if let Err(batch_err) = send_pipeline_batch_via(
        exchange,
        &active_endpoint,
        &auth_header,
        &creds.auth_token,
        commit_baton.as_deref(),
        &commit_stmt,
        true,
        cancel.child_token(),
    )
    .await
    {
        if let Some(ref base) = batch_err.base_url {
            active_endpoint = resolve_baton_endpoint(base, &active_endpoint);
        }
        if let Some(rollback_baton) = batch_err.baton.or(commit_baton) {
            best_effort_rollback_via(exchange, &active_endpoint, &auth_header, &rollback_baton)
                .await;
        }
        return Err(batch_err.error);
    }

    Ok(raw_results)
}

#[derive(Clone)]
pub struct TursoHttpTransport {
    client: Client,
}

impl TursoHttpTransport {
    pub fn new() -> Result<Self, AppError> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(SYNC_CONNECT_TIMEOUT_SECS))
            .timeout(Duration::from_secs(SYNC_REQUEST_TIMEOUT_SECS))
            .build()
            .map_err(|_| {
                AppError::new(
                    ErrorCode::SyncDeferred,
                    "Senkronizasyon HTTP istemcisi olusturulamadi",
                    true,
                )
                .with_source(SYNC_SOURCE_ID)
            })?;
        Ok(Self { client })
    }
}

#[async_trait]
impl HranaPipelineExchange for TursoHttpTransport {
    async fn post_pipeline_json(
        &self,
        endpoint: &str,
        auth_header: &str,
        body: &Value,
        cancel: CancellationToken,
    ) -> Result<Value, AppError> {
        let response = tokio::select! {
            _ = cancel.cancelled() => {
                return Err(AppError::new(
                    ErrorCode::SyncDeferred,
                    "Senkronizasyon istegi iptal edildi",
                    true,
                )
                .with_source(SYNC_SOURCE_ID));
            }
            res = self.client
                .post(endpoint)
                .header(CONTENT_TYPE, "application/json")
                .header(AUTHORIZATION, auth_header)
                .json(body)
                .send() => {
                res.map_err(|err| {
                    let msg = if err.is_timeout() {
                        "Senkronizasyon sunucusu zaman asimina ugradi"
                    } else {
                        "Senkronizasyon sunucusuna baglanilamadi"
                    };
                    AppError::new(ErrorCode::SyncDeferred, msg, true)
                        .with_source(SYNC_SOURCE_ID)
                })?
            }
        };

        let status = response.status();
        if status.as_u16() == 401 || status.as_u16() == 403 {
            return Err(AppError::new(
                ErrorCode::SyncDeferred,
                "Turso kimlik dogrulamasi basarisiz (token kontrol edin)",
                false,
            )
            .with_source(SYNC_SOURCE_ID));
        }
        if !status.is_success() {
            return Err(AppError::new(
                ErrorCode::SyncDeferred,
                format!("Turso senkronizasyon HTTP hatasi: {}", status.as_u16()),
                true,
            )
            .with_source(SYNC_SOURCE_ID));
        }

        tokio::select! {
            _ = cancel.cancelled() => {
                Err(AppError::new(
                    ErrorCode::SyncDeferred,
                    "Senkronizasyon yaniti iptal edildi",
                    true,
                )
                .with_source(SYNC_SOURCE_ID))
            }
            res = response.json() => {
                res.map_err(|_| {
                    AppError::new(
                        ErrorCode::SyncDeferred,
                        "Turso yaniti cozumlenemedi",
                        true,
                    )
                    .with_source(SYNC_SOURCE_ID)
                })
            }
        }
    }

    async fn post_rollback_json(&self, endpoint: &str, auth_header: &str, body: &Value) {
        let _ = tokio::time::timeout(
            Duration::from_secs(5),
            self.client
                .post(endpoint)
                .header(CONTENT_TYPE, "application/json")
                .header(AUTHORIZATION, auth_header)
                .json(body)
                .send(),
        )
        .await;
    }
}

#[async_trait]
impl SyncRemoteTransport for TursoHttpTransport {
    async fn execute_pipeline(
        &self,
        creds: &SyncCredentials,
        statements: &[PipelineStatement],
        cancel: CancellationToken,
    ) -> Result<Vec<PipelineQueryResult>, AppError> {
        if statements.is_empty() {
            return Ok(Vec::new());
        }
        let endpoint = normalize_pipeline_url(&creds.database_url)?;
        let auth_header = format!("Bearer {}", creds.auth_token.trim());
        let mut out = Vec::with_capacity(statements.len());

        for chunk in statements.chunks(MAX_PIPELINE_BATCH) {
            let batch = send_pipeline_batch_via(
                self,
                &endpoint,
                &auth_header,
                &creds.auth_token,
                None,
                chunk,
                true,
                cancel.child_token(),
            )
            .await
            .map_err(|e| e.error)?;
            out.extend(batch.results);
        }

        Ok(out)
    }

    async fn execute_transaction(
        &self,
        creds: &SyncCredentials,
        statements: &[PipelineStatement],
        read_only: bool,
        cancel: CancellationToken,
    ) -> Result<Vec<PipelineQueryResult>, AppError> {
        execute_transaction_via(self, creds, statements, read_only, cancel).await
    }
}

const REMOTE_SYNC_TABLES: [&str; 10] = [
    "location_profiles",
    "products",
    "stores",
    "basket_items",
    "basket_templates",
    "basket_template_items",
    "top_queries",
    "optimizer_settings",
    "price_history",
    "sync_tombstones",
];

fn remote_schema_statements() -> Vec<PipelineStatement> {
    vec![
        PipelineStatement::new(
            "CREATE TABLE IF NOT EXISTS sync_meta (
                id TEXT PRIMARY KEY CHECK (id = 'default'),
                current_rev INTEGER NOT NULL DEFAULT 0
            )",
            vec![],
        ),
        PipelineStatement::new(
            "INSERT OR IGNORE INTO sync_meta (id, current_rev) VALUES ('default', 0)",
            vec![],
        ),
        PipelineStatement::new(
            "CREATE TABLE IF NOT EXISTS location_profiles (
                id TEXT PRIMARY KEY,
                label TEXT NOT NULL,
                city TEXT NOT NULL,
                district TEXT NOT NULL,
                latitude REAL NOT NULL,
                longitude REAL NOT NULL,
                radius_km REAL NOT NULL DEFAULT 5.0,
                is_active INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                server_rev INTEGER NOT NULL DEFAULT 0
            )",
            vec![],
        ),
        PipelineStatement::new(
            "CREATE TABLE IF NOT EXISTS stores (
                id TEXT PRIMARY KEY,
                chain TEXT NOT NULL,
                branch_name TEXT NOT NULL,
                address TEXT,
                latitude REAL,
                longitude REAL,
                location_profile_id TEXT,
                source_adapter TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                server_rev INTEGER NOT NULL DEFAULT 0
            )",
            vec![],
        ),
        PipelineStatement::new(
            "CREATE TABLE IF NOT EXISTS products (
                product_key TEXT PRIMARY KEY,
                barcode TEXT,
                title TEXT NOT NULL,
                brand TEXT,
                canonical_name TEXT NOT NULL,
                canonical_category TEXT,
                unit_type TEXT NOT NULL,
                net_quantity REAL,
                pack_count INTEGER NOT NULL DEFAULT 1,
                image_url TEXT,
                source_adapter TEXT NOT NULL,
                first_seen_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                server_rev INTEGER NOT NULL DEFAULT 0
            )",
            vec![],
        ),
        PipelineStatement::new(
            "CREATE TABLE IF NOT EXISTS basket_items (
                id TEXT PRIMARY KEY,
                product_key TEXT NOT NULL,
                quantity INTEGER NOT NULL DEFAULT 1,
                note TEXT,
                is_checked INTEGER NOT NULL DEFAULT 0,
                sort_order INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                server_rev INTEGER NOT NULL DEFAULT 0
            )",
            vec![],
        ),
        PipelineStatement::new(
            "CREATE TABLE IF NOT EXISTS basket_templates (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                sort_order INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                server_rev INTEGER NOT NULL DEFAULT 0
            )",
            vec![],
        ),
        PipelineStatement::new(
            "CREATE TABLE IF NOT EXISTS basket_template_items (
                id TEXT PRIMARY KEY,
                template_id TEXT NOT NULL,
                product_key TEXT NOT NULL,
                quantity INTEGER NOT NULL DEFAULT 1,
                note TEXT,
                sort_order INTEGER NOT NULL DEFAULT 0,
                server_rev INTEGER NOT NULL DEFAULT 0,
                UNIQUE(template_id, product_key)
            )",
            vec![],
        ),
        PipelineStatement::new(
            "CREATE TABLE IF NOT EXISTS top_queries (
                normalized_query TEXT PRIMARY KEY,
                display_label TEXT NOT NULL,
                canonical_product_key TEXT,
                search_count INTEGER NOT NULL DEFAULT 0,
                view_count INTEGER NOT NULL DEFAULT 0,
                is_pinned INTEGER NOT NULL DEFAULT 0,
                last_interacted_at TEXT NOT NULL,
                server_rev INTEGER NOT NULL DEFAULT 0
            )",
            vec![],
        ),
        PipelineStatement::new(
            "CREATE TABLE IF NOT EXISTS optimizer_settings (
                id TEXT PRIMARY KEY,
                max_stores INTEGER NOT NULL DEFAULT 2,
                min_savings_try REAL NOT NULL DEFAULT 50.0,
                updated_at TEXT NOT NULL,
                server_rev INTEGER NOT NULL DEFAULT 0
            )",
            vec![],
        ),
        PipelineStatement::new(
            "CREATE TABLE IF NOT EXISTS price_history (
                id TEXT PRIMARY KEY,
                product_key TEXT NOT NULL,
                store_id TEXT NOT NULL,
                chain TEXT NOT NULL,
                price_try REAL NOT NULL,
                unit_price_try REAL,
                unit_price_basis TEXT,
                is_discounted INTEGER NOT NULL DEFAULT 0,
                observed_at TEXT NOT NULL,
                last_seen_at TEXT NOT NULL,
                source_adapter TEXT NOT NULL,
                server_rev INTEGER NOT NULL DEFAULT 0
            )",
            vec![],
        ),
        PipelineStatement::new(
            "CREATE TABLE IF NOT EXISTS sync_tombstones (
                entity_type TEXT NOT NULL,
                entity_id TEXT NOT NULL,
                deleted_at TEXT NOT NULL,
                server_rev INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (entity_type, entity_id)
            )",
            vec![],
        ),
    ]
}

fn table_has_server_rev(result: &PipelineQueryResult) -> bool {
    result
        .rows
        .iter()
        .any(|row| parse_cell_text(row.get(1)).as_deref() == Some("server_rev"))
}

fn build_push_statements(changes: &SyncChangeSet) -> Vec<PipelineStatement> {
    let mut stmts = Vec::new();

    for p in &changes.products {
        stmts.push(PipelineStatement::new(
            "INSERT INTO products (
                product_key, barcode, title, brand, canonical_name, canonical_category,
                unit_type, net_quantity, pack_count, image_url, source_adapter,
                first_seen_at, updated_at, server_rev
             ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13,
                (SELECT current_rev FROM sync_meta WHERE id = 'default')
             )
             ON CONFLICT(product_key) DO UPDATE SET
                 barcode = COALESCE(excluded.barcode, products.barcode),
                 title = excluded.title,
                 brand = COALESCE(excluded.brand, products.brand),
                 canonical_name = excluded.canonical_name,
                 canonical_category = COALESCE(excluded.canonical_category, products.canonical_category),
                 unit_type = excluded.unit_type,
                 net_quantity = excluded.net_quantity,
                 pack_count = excluded.pack_count,
                 image_url = COALESCE(excluded.image_url, products.image_url),
                 source_adapter = excluded.source_adapter,
                 updated_at = excluded.updated_at,
                 server_rev = (SELECT current_rev FROM sync_meta WHERE id = 'default')
             WHERE excluded.updated_at >= products.updated_at",
            vec![
                arg_text(&p.product_key),
                arg_opt_text(&p.barcode),
                arg_text(&p.title),
                arg_opt_text(&p.brand),
                arg_text(&p.canonical_name),
                arg_opt_text(&p.canonical_category),
                arg_text(p.unit_type.as_db_str()),
                arg_opt_float(p.net_quantity),
                arg_int(i64::from(p.pack_count.max(1))),
                arg_opt_text(&p.image_url),
                arg_text(&p.source_adapter),
                arg_text(&p.first_seen_at),
                arg_text(&p.updated_at),
            ],
        ));
    }

    for lp in &changes.location_profiles {
        stmts.push(PipelineStatement::new(
            "INSERT INTO location_profiles (
                id, label, city, district, latitude, longitude, radius_km,
                is_active, created_at, updated_at, server_rev
             ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10,
                (SELECT current_rev FROM sync_meta WHERE id = 'default')
             )
             ON CONFLICT(id) DO UPDATE SET
                 label = excluded.label,
                 city = excluded.city,
                 district = excluded.district,
                 latitude = excluded.latitude,
                 longitude = excluded.longitude,
                 radius_km = excluded.radius_km,
                 is_active = excluded.is_active,
                 updated_at = excluded.updated_at,
                 server_rev = (SELECT current_rev FROM sync_meta WHERE id = 'default')
             WHERE excluded.updated_at >= location_profiles.updated_at",
            vec![
                arg_text(&lp.id),
                arg_text(&lp.label),
                arg_text(&lp.city),
                arg_text(&lp.district),
                arg_float(lp.latitude),
                arg_float(lp.longitude),
                arg_float(lp.radius_km),
                arg_int(if lp.is_active { 1 } else { 0 }),
                arg_text(&lp.created_at),
                arg_text(&lp.updated_at),
            ],
        ));
    }

    for s in &changes.stores {
        stmts.push(PipelineStatement::new(
            "INSERT INTO stores (
                id, chain, branch_name, address, latitude, longitude,
                location_profile_id, source_adapter, updated_at, server_rev
             ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9,
                (SELECT current_rev FROM sync_meta WHERE id = 'default')
             )
             ON CONFLICT(id) DO UPDATE SET
                 chain = excluded.chain,
                 branch_name = excluded.branch_name,
                 address = COALESCE(excluded.address, stores.address),
                 latitude = COALESCE(excluded.latitude, stores.latitude),
                 longitude = COALESCE(excluded.longitude, stores.longitude),
                 location_profile_id = COALESCE(excluded.location_profile_id, stores.location_profile_id),
                 source_adapter = excluded.source_adapter,
                 updated_at = excluded.updated_at,
                 server_rev = (SELECT current_rev FROM sync_meta WHERE id = 'default')
             WHERE excluded.updated_at >= stores.updated_at",
            vec![
                arg_text(&s.id),
                arg_text(s.chain.as_db_str()),
                arg_text(&s.branch_name),
                arg_opt_text(&s.address),
                arg_opt_float(s.latitude),
                arg_opt_float(s.longitude),
                arg_opt_text(&s.location_profile_id),
                arg_text(&s.source_adapter),
                arg_text(&s.updated_at),
            ],
        ));
    }

    for bi in &changes.basket_items {
        stmts.push(PipelineStatement::new(
            "INSERT INTO basket_items (
                id, product_key, quantity, note, is_checked, sort_order, created_at, updated_at, server_rev
             ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
                (SELECT current_rev FROM sync_meta WHERE id = 'default')
             )
             ON CONFLICT(id) DO UPDATE SET
                 product_key = excluded.product_key,
                 quantity = excluded.quantity,
                 note = excluded.note,
                 is_checked = excluded.is_checked,
                 sort_order = excluded.sort_order,
                 updated_at = excluded.updated_at,
                 server_rev = (SELECT current_rev FROM sync_meta WHERE id = 'default')
             WHERE excluded.updated_at >= basket_items.updated_at",
            vec![
                arg_text(&bi.id),
                arg_text(&bi.product_key),
                arg_int(i64::from(bi.quantity.clamp(1, 99))),
                arg_opt_text(&bi.note),
                arg_int(if bi.is_checked { 1 } else { 0 }),
                arg_int(bi.sort_order),
                arg_text(&bi.created_at),
                arg_text(&bi.updated_at),
            ],
        ));
    }

    for tq in &changes.top_queries {
        if let Some(pk) = &tq.canonical_product_key {
            stmts.push(PipelineStatement::new(
                "INSERT INTO top_queries (
                    normalized_query, display_label, canonical_product_key,
                    search_count, view_count, is_pinned, last_interacted_at, server_rev
                 ) VALUES (
                    ?1, ?2, ?3, 0, ?4, ?5, ?6,
                    (SELECT current_rev FROM sync_meta WHERE id = 'default')
                 )
                 ON CONFLICT(normalized_query) DO UPDATE SET
                     display_label = CASE WHEN excluded.last_interacted_at >= top_queries.last_interacted_at
                         THEN excluded.display_label ELSE top_queries.display_label END,
                     canonical_product_key = COALESCE(excluded.canonical_product_key, top_queries.canonical_product_key),
                     view_count = MAX(top_queries.view_count, excluded.view_count),
                     is_pinned = CASE WHEN excluded.last_interacted_at >= top_queries.last_interacted_at
                         THEN excluded.is_pinned ELSE top_queries.is_pinned END,
                     last_interacted_at = MAX(top_queries.last_interacted_at, excluded.last_interacted_at),
                     server_rev = (SELECT current_rev FROM sync_meta WHERE id = 'default')",
                vec![
                    arg_text(&tq.normalized_query),
                    arg_text(&tq.display_label),
                    arg_text(pk),
                    arg_int(tq.view_count as i64),
                    arg_int(if tq.is_pinned { 1 } else { 0 }),
                    arg_text(&tq.last_interacted_at),
                ],
            ));
        }
    }

    if let Some(opt) = &changes.optimizer_settings {
        stmts.push(PipelineStatement::new(
            "INSERT INTO optimizer_settings (id, max_stores, min_savings_try, updated_at, server_rev)
             VALUES (
                'default', ?1, ?2, ?3,
                (SELECT current_rev FROM sync_meta WHERE id = 'default')
             )
             ON CONFLICT(id) DO UPDATE SET
                 max_stores = excluded.max_stores,
                 min_savings_try = excluded.min_savings_try,
                 updated_at = excluded.updated_at,
                 server_rev = (SELECT current_rev FROM sync_meta WHERE id = 'default')
             WHERE excluded.updated_at >= optimizer_settings.updated_at",
            vec![
                arg_int(i64::from(opt.max_stores.clamp(1, 4))),
                arg_float(opt.min_savings_try.max(0.0)),
                arg_text(&opt.updated_at),
            ],
        ));
    }

    for ph in &changes.price_history {
        stmts.push(PipelineStatement::new(
            "INSERT INTO price_history (
                id, product_key, store_id, chain, price_try,
                unit_price_try, unit_price_basis, is_discounted,
                observed_at, last_seen_at, source_adapter, server_rev
             ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11,
                (SELECT current_rev FROM sync_meta WHERE id = 'default')
             )
             ON CONFLICT(id) DO UPDATE SET
                 last_seen_at = MAX(price_history.last_seen_at, excluded.last_seen_at),
                 is_discounted = CASE WHEN excluded.last_seen_at >= price_history.last_seen_at
                     THEN excluded.is_discounted ELSE price_history.is_discounted END,
                 unit_price_try = COALESCE(excluded.unit_price_try, price_history.unit_price_try),
                 unit_price_basis = COALESCE(excluded.unit_price_basis, price_history.unit_price_basis),
                 server_rev = (SELECT current_rev FROM sync_meta WHERE id = 'default')",
            vec![
                arg_text(&ph.id),
                arg_text(&ph.product_key),
                arg_text(&ph.store_id),
                arg_text(ph.chain.as_db_str()),
                arg_float(ph.price_try),
                arg_opt_float(ph.unit_price_try),
                arg_opt_text(&ph.unit_price_basis.map(|b| b.as_db_str().to_string())),
                arg_int(if ph.is_discounted { 1 } else { 0 }),
                arg_text(&ph.observed_at),
                arg_text(&ph.last_seen_at),
                arg_text(&ph.source_adapter),
            ],
        ));
    }

    for tpl in &changes.basket_templates {
        stmts.push(PipelineStatement::new(
            "INSERT INTO basket_templates (
                id, name, sort_order, created_at, updated_at, server_rev
             ) VALUES (
                ?1, ?2, ?3, ?4, ?5,
                (SELECT current_rev FROM sync_meta WHERE id = 'default')
             )
             ON CONFLICT(id) DO UPDATE SET
                 name = excluded.name,
                 sort_order = excluded.sort_order,
                 updated_at = excluded.updated_at,
                 server_rev = (SELECT current_rev FROM sync_meta WHERE id = 'default')
             WHERE excluded.updated_at >= basket_templates.updated_at",
            vec![
                arg_text(&tpl.id),
                arg_text(&tpl.name),
                arg_int(tpl.sort_order),
                arg_text(&tpl.created_at),
                arg_text(&tpl.updated_at),
            ],
        ));

        stmts.push(PipelineStatement::new(
            "DELETE FROM basket_template_items
             WHERE template_id = ?1
               AND EXISTS (
                   SELECT 1 FROM basket_templates
                   WHERE id = ?1 AND updated_at = ?2
               )",
            vec![arg_text(&tpl.id), arg_text(&tpl.updated_at)],
        ));

        for item in &tpl.items {
            stmts.push(PipelineStatement::new(
                "INSERT INTO basket_template_items (
                    id, template_id, product_key, quantity, note, sort_order, server_rev
                 )
                 SELECT ?1, ?2, ?3, ?4, ?5, ?6,
                        (SELECT current_rev FROM sync_meta WHERE id = 'default')
                 WHERE EXISTS (
                     SELECT 1 FROM basket_templates
                     WHERE id = ?2 AND updated_at = ?7
                 )
                 ON CONFLICT(template_id, product_key) DO UPDATE SET
                     id = excluded.id,
                     quantity = excluded.quantity,
                     note = excluded.note,
                     sort_order = excluded.sort_order,
                     server_rev = (SELECT current_rev FROM sync_meta WHERE id = 'default')",
                vec![
                    arg_text(&item.id),
                    arg_text(&tpl.id),
                    arg_text(&item.product_key),
                    arg_int(i64::from(item.quantity.clamp(1, 99))),
                    arg_opt_text(&item.note),
                    arg_int(item.sort_order),
                    arg_text(&tpl.updated_at),
                ],
            ));
        }
    }

    for t in &changes.tombstones {
        stmts.push(PipelineStatement::new(
            "INSERT INTO sync_tombstones (entity_type, entity_id, deleted_at, server_rev)
             VALUES (
                ?1, ?2, ?3,
                (SELECT current_rev FROM sync_meta WHERE id = 'default')
             )
             ON CONFLICT(entity_type, entity_id) DO UPDATE SET
                 deleted_at = MAX(sync_tombstones.deleted_at, excluded.deleted_at),
                 server_rev = (SELECT current_rev FROM sync_meta WHERE id = 'default')",
            vec![
                arg_text(&t.entity_type),
                arg_text(&t.entity_id),
                arg_text(&t.deleted_at),
            ],
        ));
    }

    if !stmts.is_empty() {
        stmts.insert(
            0,
            PipelineStatement::new(
                "UPDATE sync_meta SET current_rev = current_rev + 1 WHERE id = 'default'",
                vec![],
            ),
        );
    }

    stmts
}

fn build_pull_statements(last_pulled_rev: i64) -> Vec<PipelineStatement> {
    let since_rev = arg_int(last_pulled_rev.max(0));
    vec![
        PipelineStatement::new(
            "SELECT product_key, barcode, title, brand, canonical_name, canonical_category,
                    unit_type, net_quantity, pack_count, image_url, source_adapter,
                    first_seen_at, updated_at, server_rev
             FROM products WHERE ?1 = 0 OR server_rev > ?1",
            vec![since_rev.clone()],
        ),
        PipelineStatement::new(
            "SELECT id, chain, branch_name, address, latitude, longitude,
                    location_profile_id, source_adapter, updated_at, server_rev
             FROM stores WHERE ?1 = 0 OR server_rev > ?1",
            vec![since_rev.clone()],
        ),
        PipelineStatement::new(
            "SELECT id, label, city, district, latitude, longitude, radius_km,
                    is_active, created_at, updated_at, server_rev
             FROM location_profiles WHERE ?1 = 0 OR server_rev > ?1",
            vec![since_rev.clone()],
        ),
        PipelineStatement::new(
            "SELECT id, product_key, quantity, note, is_checked, sort_order, created_at, updated_at, server_rev
             FROM basket_items WHERE ?1 = 0 OR server_rev > ?1",
            vec![since_rev.clone()],
        ),
        PipelineStatement::new(
            "SELECT normalized_query, display_label, canonical_product_key,
                    search_count, view_count, is_pinned, last_interacted_at, server_rev
             FROM top_queries
             WHERE canonical_product_key IS NOT NULL AND view_count > 0
               AND (?1 = 0 OR server_rev > ?1)",
            vec![since_rev.clone()],
        ),
        PipelineStatement::new(
            "SELECT max_stores, min_savings_try, updated_at, server_rev
             FROM optimizer_settings WHERE id = 'default' AND (?1 = 0 OR server_rev > ?1)",
            vec![since_rev.clone()],
        ),
        PipelineStatement::new(
            "SELECT id, product_key, store_id, chain, price_try,
                    unit_price_try, unit_price_basis, is_discounted,
                    observed_at, last_seen_at, source_adapter, server_rev
             FROM price_history
             WHERE ?1 = 0 OR server_rev > ?1",
            vec![since_rev.clone()],
        ),
        PipelineStatement::new(
            "SELECT entity_type, entity_id, deleted_at, server_rev
             FROM sync_tombstones WHERE ?1 = 0 OR server_rev > ?1",
            vec![since_rev.clone()],
        ),
        PipelineStatement::new(
            "SELECT id, name, sort_order, created_at, updated_at, server_rev
             FROM basket_templates WHERE ?1 = 0 OR server_rev > ?1
             ORDER BY sort_order ASC, created_at ASC",
            vec![since_rev.clone()],
        ),
        PipelineStatement::new(
            "SELECT id, template_id, product_key, quantity, note, sort_order, server_rev
             FROM basket_template_items
             WHERE template_id IN (
                 SELECT id FROM basket_templates WHERE ?1 = 0 OR server_rev > ?1
             )
             ORDER BY template_id ASC, sort_order ASC, id ASC",
            vec![since_rev],
        ),
        PipelineStatement::new(
            "SELECT COALESCE(MAX(current_rev), 0) FROM sync_meta",
            vec![],
        ),
    ]
}

fn decode_pull_results(results: &[PipelineQueryResult]) -> (SyncChangeSet, i64) {
    let mut cs = SyncChangeSet::default();
    let mut max_rev = 0_i64;

    if let Some(res) = results.first() {
        for r in &res.rows {
            if let Some(rev) = parse_cell_i64(r.get(13)) {
                max_rev = max_rev.max(rev);
            }
            if let (Some(pk), Some(title), Some(canon), Some(ut), Some(src), Some(fs), Some(up)) = (
                parse_cell_text(r.first()),
                parse_cell_text(r.get(2)),
                parse_cell_text(r.get(4)),
                parse_cell_text(r.get(6)),
                parse_cell_text(r.get(10)),
                parse_cell_text(r.get(11)),
                parse_cell_text(r.get(12)),
            ) {
                cs.products.push(Product {
                    product_key: pk,
                    barcode: parse_cell_text(r.get(1)),
                    title,
                    brand: parse_cell_text(r.get(3)),
                    canonical_name: canon,
                    canonical_category: parse_cell_text(r.get(5)),
                    unit_type: UnitType::from_db_str(&ut),
                    net_quantity: parse_cell_f64(r.get(7)),
                    pack_count: parse_cell_i64(r.get(8)).unwrap_or(1).max(1) as u32,
                    image_url: parse_cell_text(r.get(9)),
                    source_adapter: src,
                    first_seen_at: fs,
                    updated_at: up,
                });
            }
        }
    }

    if let Some(res) = results.get(1) {
        for r in &res.rows {
            if let Some(rev) = parse_cell_i64(r.get(9)) {
                max_rev = max_rev.max(rev);
            }
            if let (Some(id), Some(chain_raw), Some(branch), Some(src), Some(up)) = (
                parse_cell_text(r.first()),
                parse_cell_text(r.get(1)),
                parse_cell_text(r.get(2)),
                parse_cell_text(r.get(7)),
                parse_cell_text(r.get(8)),
            ) {
                if let Some(chain) = MarketChain::from_db_str(&chain_raw) {
                    cs.stores.push(Store {
                        id,
                        chain,
                        branch_name: branch,
                        address: parse_cell_text(r.get(3)),
                        latitude: parse_cell_f64(r.get(4)),
                        longitude: parse_cell_f64(r.get(5)),
                        location_profile_id: parse_cell_text(r.get(6)),
                        source_adapter: src,
                        updated_at: up,
                    });
                }
            }
        }
    }

    if let Some(res) = results.get(2) {
        for r in &res.rows {
            if let Some(rev) = parse_cell_i64(r.get(10)) {
                max_rev = max_rev.max(rev);
            }
            if let (Some(id), Some(label), Some(city), Some(dist), Some(lat), Some(lon), Some(rad), Some(cr), Some(up)) = (
                parse_cell_text(r.first()),
                parse_cell_text(r.get(1)),
                parse_cell_text(r.get(2)),
                parse_cell_text(r.get(3)),
                parse_cell_f64(r.get(4)),
                parse_cell_f64(r.get(5)),
                parse_cell_f64(r.get(6)),
                parse_cell_text(r.get(8)),
                parse_cell_text(r.get(9)),
            ) {
                cs.location_profiles.push(LocationProfile {
                    id,
                    label,
                    city,
                    district: dist,
                    latitude: lat,
                    longitude: lon,
                    radius_km: rad,
                    is_active: parse_cell_i64(r.get(7)).unwrap_or(0) == 1,
                    created_at: cr,
                    updated_at: up,
                });
            }
        }
    }

    if let Some(res) = results.get(3) {
        for r in &res.rows {
            if let Some(rev) = parse_cell_i64(r.get(8)) {
                max_rev = max_rev.max(rev);
            }
            if let (Some(id), Some(pk), Some(qty), Some(cr), Some(up)) = (
                parse_cell_text(r.first()),
                parse_cell_text(r.get(1)),
                parse_cell_i64(r.get(2)),
                parse_cell_text(r.get(6)),
                parse_cell_text(r.get(7)),
            ) {
                cs.basket_items.push(BasketItem {
                    id,
                    product_key: pk,
                    quantity: qty.clamp(1, 99) as u32,
                    note: parse_cell_text(r.get(3)),
                    is_checked: parse_cell_i64(r.get(4)).unwrap_or(0) == 1,
                    sort_order: parse_cell_i64(r.get(5)).unwrap_or(0),
                    created_at: cr,
                    updated_at: up,
                });
            }
        }
    }

    if let Some(res) = results.get(4) {
        for r in &res.rows {
            if let Some(rev) = parse_cell_i64(r.get(7)) {
                max_rev = max_rev.max(rev);
            }
            if let (Some(nq), Some(dl), Some(pk), Some(vc), Some(li)) = (
                parse_cell_text(r.first()),
                parse_cell_text(r.get(1)),
                parse_cell_text(r.get(2)),
                parse_cell_i64(r.get(4)),
                parse_cell_text(r.get(6)),
            ) {
                if vc > 0 {
                    cs.top_queries.push(TopQueryItem {
                        normalized_query: nq,
                        display_label: dl,
                        canonical_product_key: Some(pk),
                        search_count: parse_cell_i64(r.get(3)).unwrap_or(0).max(0) as u64,
                        view_count: vc as u64,
                        is_pinned: parse_cell_i64(r.get(5)).unwrap_or(0) == 1,
                        last_interacted_at: li,
                    });
                }
            }
        }
    }

    if let Some(res) = results.get(5) {
        if let Some(r) = res.rows.first() {
            if let Some(rev) = parse_cell_i64(r.get(3)) {
                max_rev = max_rev.max(rev);
            }
            if let (Some(ms), Some(min_s), Some(up)) = (
                parse_cell_i64(r.first()),
                parse_cell_f64(r.get(1)),
                parse_cell_text(r.get(2)),
            ) {
                cs.optimizer_settings = Some(OptimizerSettings {
                    max_stores: ms.clamp(1, 4) as u32,
                    min_savings_try: min_s.max(0.0),
                    updated_at: up,
                });
            }
        }
    }

    if let Some(res) = results.get(6) {
        for r in &res.rows {
            if let Some(rev) = parse_cell_i64(r.get(11)) {
                max_rev = max_rev.max(rev);
            }
            if let (Some(id), Some(pk), Some(sid), Some(chain_raw), Some(price), Some(obs), Some(seen), Some(src)) = (
                parse_cell_text(r.first()),
                parse_cell_text(r.get(1)),
                parse_cell_text(r.get(2)),
                parse_cell_text(r.get(3)),
                parse_cell_f64(r.get(4)),
                parse_cell_text(r.get(8)),
                parse_cell_text(r.get(9)),
                parse_cell_text(r.get(10)),
            ) {
                if let Some(chain) = MarketChain::from_db_str(&chain_raw) {
                    cs.price_history.push(PriceHistoryPoint {
                        id,
                        product_key: pk,
                        store_id: sid,
                        chain,
                        price_try: price,
                        unit_price_try: parse_cell_f64(r.get(5)),
                        unit_price_basis: parse_cell_text(r.get(6))
                            .as_deref()
                            .and_then(UnitPriceBasis::from_db_str),
                        is_discounted: parse_cell_i64(r.get(7)).unwrap_or(0) == 1,
                        observed_at: obs,
                        last_seen_at: seen,
                        source_adapter: src,
                    });
                }
            }
        }
    }

    if let Some(res) = results.get(7) {
        for r in &res.rows {
            if let Some(rev) = parse_cell_i64(r.get(3)) {
                max_rev = max_rev.max(rev);
            }
            if let (Some(et), Some(eid), Some(da)) = (
                parse_cell_text(r.first()),
                parse_cell_text(r.get(1)),
                parse_cell_text(r.get(2)),
            ) {
                cs.tombstones.push(SyncTombstone {
                    entity_type: et,
                    entity_id: eid,
                    deleted_at: da,
                });
            }
        }
    }

    if let Some(res) = results.get(8) {
        for r in &res.rows {
            if let Some(rev) = parse_cell_i64(r.get(5)) {
                max_rev = max_rev.max(rev);
            }
            if let (Some(id), Some(name), Some(cr), Some(up)) = (
                parse_cell_text(r.first()),
                parse_cell_text(r.get(1)),
                parse_cell_text(r.get(3)),
                parse_cell_text(r.get(4)),
            ) {
                cs.basket_templates.push(BasketTemplateSyncRecord {
                    id,
                    name,
                    sort_order: parse_cell_i64(r.get(2)).unwrap_or(0),
                    created_at: cr,
                    updated_at: up,
                    items: Vec::new(),
                });
            }
        }
    }

    if let Some(res) = results.get(9) {
        let mut items_by_tpl: HashMap<String, Vec<BasketTemplateSyncItem>> = HashMap::new();
        for r in &res.rows {
            if let Some(rev) = parse_cell_i64(r.get(6)) {
                max_rev = max_rev.max(rev);
            }
            if let (Some(id), Some(tpl_id), Some(pk), Some(qty)) = (
                parse_cell_text(r.first()),
                parse_cell_text(r.get(1)),
                parse_cell_text(r.get(2)),
                parse_cell_i64(r.get(3)),
            ) {
                items_by_tpl
                    .entry(tpl_id.clone())
                    .or_default()
                    .push(BasketTemplateSyncItem {
                        id,
                        template_id: tpl_id,
                        product_key: pk,
                        quantity: qty.clamp(1, 99) as u32,
                        note: parse_cell_text(r.get(4)),
                        sort_order: parse_cell_i64(r.get(5)).unwrap_or(0),
                    });
            }
        }
        for tpl in &mut cs.basket_templates {
            if let Some(items) = items_by_tpl.remove(&tpl.id) {
                tpl.items = items;
            }
        }
    }

    if let Some(res) = results.get(10) {
        if let Some(rev) = res
            .rows
            .first()
            .and_then(|r| parse_cell_i64(r.first()))
        {
            max_rev = max_rev.max(rev);
        }
    }

    (cs, max_rev.max(0))
}

pub struct SyncService {
    repo: Arc<dyn StorageRepository>,
    transport: Arc<dyn SyncRemoteTransport>,
    config_path: PathBuf,
    sync_lock: tokio::sync::Mutex<()>,
}

impl SyncService {
    pub fn new(
        repo: Arc<dyn StorageRepository>,
        app_data_dir: impl AsRef<Path>,
    ) -> Result<Self, AppError> {
        let transport = Arc::new(TursoHttpTransport::new()?);
        Ok(Self {
            repo,
            transport,
            config_path: config_path_in_dir(app_data_dir.as_ref()),
            sync_lock: tokio::sync::Mutex::new(()),
        })
    }

    pub fn with_transport(
        repo: Arc<dyn StorageRepository>,
        app_data_dir: impl AsRef<Path>,
        transport: Arc<dyn SyncRemoteTransport>,
    ) -> Self {
        Self {
            repo,
            transport,
            config_path: config_path_in_dir(app_data_dir.as_ref()),
            sync_lock: tokio::sync::Mutex::new(()),
        }
    }

    pub async fn get_status(&self) -> Result<SyncStatus, AppError> {
        let creds = load_credentials_file(&self.config_path)?;
        let state = self.repo.get_sync_state().await?;
        Ok(build_status(creds.as_ref(), &state))
    }

    pub async fn save_config(&self, input: SyncConfigInput) -> Result<SyncStatus, AppError> {
        if input.clear_config.unwrap_or(false) {
            delete_credentials_file(&self.config_path)?;
            let cleared_state = SyncStateRecord::default();
            self.repo.put_sync_state(&cleared_state).await?;
            return Ok(build_status(None, &cleared_state));
        }

        let trimmed_url = input.database_url.trim().to_string();
        let _validated = normalize_pipeline_url(&trimmed_url)?;

        let existing = load_credentials_file(&self.config_path)?;
        let token = match input.auth_token.as_deref().map(str::trim) {
            Some(t) if !t.is_empty() => t.to_string(),
            _ => existing
                .map(|c| c.auth_token)
                .filter(|t| !t.trim().is_empty())
                .ok_or_else(|| {
                    AppError::new(
                        ErrorCode::SyncDeferred,
                        "Turso Auth Token bos olamaz",
                        false,
                    )
                    .with_source(SYNC_SOURCE_ID)
                })?,
        };

        let creds = SyncCredentials {
            database_url: trimmed_url,
            auth_token: token,
        };
        save_credentials_file(&self.config_path, &creds)?;

        let mut state = self.repo.get_sync_state().await?;
        state.last_error_code = None;
        state.last_error_message = None;
        self.repo.put_sync_state(&state).await?;
        Ok(build_status(Some(&creds), &state))
    }

    async fn ensure_remote_schema(
        &self,
        creds: &SyncCredentials,
        cancel: CancellationToken,
    ) -> Result<(), AppError> {
        let mut stmts = remote_schema_statements();
        let schema_len = stmts.len();
        for table in REMOTE_SYNC_TABLES {
            stmts.push(PipelineStatement::new(
                &format!("PRAGMA table_info({table})"),
                vec![],
            ));
        }

        let results = self
            .transport
            .execute_pipeline(creds, &stmts, cancel.child_token())
            .await?;

        let mut missing_tables = Vec::new();
        for (idx, table) in REMOTE_SYNC_TABLES.iter().enumerate() {
            let has_col = results
                .get(schema_len + idx)
                .is_some_and(table_has_server_rev);
            if !has_col {
                missing_tables.push(*table);
            }
        }

        for table in missing_tables {
            let alter = PipelineStatement::new(
                &format!("ALTER TABLE {table} ADD COLUMN server_rev INTEGER NOT NULL DEFAULT 0"),
                vec![],
            );
            if let Err(err) = self
                .transport
                .execute_pipeline(creds, &[alter], cancel.child_token())
                .await
            {
                // Eszamanli cihaz yukseltmesinde kolon bu sirada eklendiyse hatayi yok say.
                let verify = self
                    .transport
                    .execute_pipeline(
                        creds,
                        &[PipelineStatement::new(
                            &format!("PRAGMA table_info({table})"),
                            vec![],
                        )],
                        cancel.child_token(),
                    )
                    .await;
                let upgraded_concurrently = verify
                    .ok()
                    .and_then(|res| res.into_iter().next())
                    .is_some_and(|r| table_has_server_rev(&r));
                if !upgraded_concurrently {
                    return Err(err);
                }
            }
        }

        Ok(())
    }

    pub async fn sync_now(&self, cancel: CancellationToken) -> Result<SyncReport, AppError> {
        let _guard = self.sync_lock.lock().await;
        let Some(creds) = load_credentials_file(&self.config_path)? else {
            return Err(AppError::new(
                ErrorCode::SyncDeferred,
                "Senkronizasyon henuz yapilandirilmadi",
                false,
            )
            .with_source(SYNC_SOURCE_ID));
        };

        let mut state = self.repo.get_sync_state().await?;
        let now_iso = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);

        let result: Result<(usize, usize, i64), AppError> = async {
            // 1. Uzak tablo semasini ve v1.0 -> v1.1 server_rev kolonlarini guvenle hazirla
            self.ensure_remote_schema(&creds, cancel.child_token())
                .await?;

            // 2. Yerel delta degisikliklerini tek atomik transaction icinde gonder
            let local_changes = self
                .repo
                .collect_sync_changes_since(state.last_pushed_at.as_deref())
                .await?;
            let pushed_rows = local_changes.total_rows();
            let push_stmts = build_push_statements(&local_changes);
            if !push_stmts.is_empty() {
                self.transport
                    .execute_transaction(&creds, &push_stmts, false, cancel.child_token())
                    .await?;
                if !local_changes.price_history.is_empty() {
                    self.repo
                        .mark_price_history_synced(&local_changes.price_history)
                        .await?;
                }
            }

            // 3. Uzak delta degisikliklerini tek tutarli okuma anlik goruntusunden cek ve uygula
            let pull_stmts = build_pull_statements(state.last_pulled_rev);
            let pull_results = self
                .transport
                .execute_transaction(&creds, &pull_stmts, true, cancel.child_token())
                .await?;
            let (remote_changes, remote_rev) = decode_pull_results(&pull_results);
            let pulled_rows = self.repo.apply_remote_sync_changes(&remote_changes).await?;
            let next_pulled_rev = state.last_pulled_rev.max(remote_rev);

            Ok((pushed_rows, pulled_rows, next_pulled_rev))
        }
        .await;

        match result {
            Ok((pushed_rows, pulled_rows, next_pulled_rev)) => {
                state.last_pushed_at = Some(now_iso.clone());
                state.last_pulled_at = Some(now_iso.clone());
                state.last_pulled_rev = next_pulled_rev;
                state.last_synced_at = Some(now_iso.clone());
                state.last_error_code = None;
                state.last_error_message = None;
                self.repo.put_sync_state(&state).await?;
                tracing::info!(
                    pushed_rows,
                    pulled_rows,
                    remote_rev = next_pulled_rev,
                    "Turso senkronizasyonu tamamlandi"
                );
                Ok(SyncReport {
                    pushed_rows,
                    pulled_rows,
                    synced_at: now_iso,
                    status: build_status(Some(&creds), &state),
                })
            }
            Err(err) => {
                let safe_msg = redact_token_if_present(&err.message, &creds.auth_token);
                tracing::warn!(
                    code = "SYNC_DEFERRED",
                    retryable = err.retryable,
                    error = %safe_msg,
                    "Turso senkronizasyonu ertelendi"
                );
                state.last_error_code = Some("SYNC_DEFERRED".to_string());
                state.last_error_message = Some(safe_msg.clone());
                let _ = self.repo.put_sync_state(&state).await;
                Err(AppError::new(ErrorCode::SyncDeferred, safe_msg, err.retryable)
                    .with_source(SYNC_SOURCE_ID))
            }
        }
    }
}

fn build_status(creds: Option<&SyncCredentials>, state: &SyncStateRecord) -> SyncStatus {
    SyncStatus {
        configured: creds.is_some(),
        database_url_masked: creds.map(|c| mask_database_url(&c.database_url)),
        last_synced_at: state.last_synced_at.clone(),
        last_error_code: state.last_error_code.clone(),
        last_error_message: state.last_error_message.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::models::{InteractionKind, PriceObservation};
    use crate::domain::normalizer::fold_turkish_ascii;
    use crate::storage::sqlite::SqliteRepository;
    use rusqlite::types::{Value as SqlValue, ValueRef};
    use rusqlite::{params_from_iter, Connection};
    use std::sync::Mutex;
    use tempfile::tempdir;

    struct InMemoryRemoteTransport {
        conn: Arc<Mutex<Connection>>,
        fail_with_token_leak: Mutex<Option<String>>,
        pause_after_rev_bump:
            Mutex<Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>>,
        fail_on_chunk_index: Mutex<Option<usize>>,
    }

    impl InMemoryRemoteTransport {
        fn new() -> Self {
            Self {
                conn: Arc::new(Mutex::new(
                    Connection::open_in_memory().expect("remote sqlite in-memory"),
                )),
                fail_with_token_leak: Mutex::new(None),
                pause_after_rev_bump: Mutex::new(None),
                fail_on_chunk_index: Mutex::new(None),
            }
        }

        fn exec_raw(&self, sql: &str) {
            let guard = self.conn.lock().expect("remote conn lock");
            guard.execute_batch(sql).expect("remote raw sql");
        }

        fn execute_statement_on_conn(
            conn: &Connection,
            stmt: &PipelineStatement,
        ) -> Result<PipelineQueryResult, AppError> {
            let mut prepared = conn.prepare(&stmt.sql).map_err(|err| {
                AppError::new(
                    ErrorCode::SyncDeferred,
                    format!("Uzak SQL prepare hatasi: {err}"),
                    true,
                )
                .with_source(SYNC_SOURCE_ID)
            })?;

            let sql_args: Vec<SqlValue> =
                stmt.args.iter().map(hrana_arg_to_sql_value).collect();
            let col_count = prepared.column_count();

            if col_count > 0 {
                let mapped = prepared
                    .query_map(params_from_iter(sql_args.iter()), |row| {
                        let mut cells = Vec::with_capacity(col_count);
                        for idx in 0..col_count {
                            let cell = row.get_ref(idx)?;
                            cells.push(sql_value_ref_to_hrana(cell));
                        }
                        Ok(cells)
                    })
                    .map_err(|err| {
                        AppError::new(
                            ErrorCode::SyncDeferred,
                            format!("Uzak SQL sorgu hatasi: {err}"),
                            true,
                        )
                        .with_source(SYNC_SOURCE_ID)
                    })?;

                let mut rows = Vec::new();
                for row in mapped {
                    rows.push(row.map_err(|err| {
                        AppError::new(
                            ErrorCode::SyncDeferred,
                            format!("Uzak SQL satir okuma hatasi: {err}"),
                            true,
                        )
                        .with_source(SYNC_SOURCE_ID)
                    })?);
                }
                Ok(PipelineQueryResult { rows })
            } else {
                prepared
                    .execute(params_from_iter(sql_args.iter()))
                    .map_err(|err| {
                        AppError::new(
                            ErrorCode::SyncDeferred,
                            format!("Uzak SQL yazma hatasi: {err}"),
                            true,
                        )
                        .with_source(SYNC_SOURCE_ID)
                    })?;
                Ok(PipelineQueryResult { rows: Vec::new() })
            }
        }
    }

    fn hrana_arg_to_sql_value(arg: &Value) -> SqlValue {
        let ty = arg.get("type").and_then(Value::as_str).unwrap_or("null");
        match ty {
            "null" => SqlValue::Null,
            "text" => SqlValue::Text(
                arg.get("value")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            ),
            "integer" => {
                let parsed = match arg.get("value") {
                    Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
                    Some(Value::String(s)) => s.parse::<i64>().unwrap_or(0),
                    _ => 0,
                };
                SqlValue::Integer(parsed)
            }
            "float" => {
                let parsed = match arg.get("value") {
                    Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
                    Some(Value::String(s)) => s.parse::<f64>().unwrap_or(0.0),
                    _ => 0.0,
                };
                SqlValue::Real(parsed)
            }
            _ => SqlValue::Null,
        }
    }

    fn sql_value_ref_to_hrana(val: ValueRef<'_>) -> Value {
        match val {
            ValueRef::Null => json!({ "type": "null" }),
            ValueRef::Integer(i) => json!({ "type": "integer", "value": i.to_string() }),
            ValueRef::Real(f) => json!({ "type": "float", "value": f }),
            ValueRef::Text(bytes) => {
                json!({ "type": "text", "value": String::from_utf8_lossy(bytes).into_owned() })
            }
            ValueRef::Blob(_) => json!({ "type": "null" }),
        }
    }

    #[async_trait]
    impl SyncRemoteTransport for InMemoryRemoteTransport {
        async fn execute_pipeline(
            &self,
            creds: &SyncCredentials,
            statements: &[PipelineStatement],
            _cancel: CancellationToken,
        ) -> Result<Vec<PipelineQueryResult>, AppError> {
            if let Ok(guard) = self.fail_with_token_leak.lock() {
                if let Some(err_msg) = guard.as_ref() {
                    let safe = redact_token_if_present(err_msg, &creds.auth_token);
                    return Err(AppError::new(ErrorCode::SyncDeferred, safe, true)
                        .with_source(SYNC_SOURCE_ID));
                }
            }

            let mut results = Vec::with_capacity(statements.len());
            for (chunk_idx, chunk) in statements.chunks(MAX_PIPELINE_BATCH).enumerate() {
                if let Ok(mut fail_guard) = self.fail_on_chunk_index.lock() {
                    if *fail_guard == Some(chunk_idx) {
                        *fail_guard = None;
                        return Err(AppError::new(
                            ErrorCode::SyncDeferred,
                            format!("Simule edilmis chunk #{chunk_idx} ag kesintisi"),
                            true,
                        )
                        .with_source(SYNC_SOURCE_ID));
                    }
                }

                for stmt in chunk {
                    let (res, should_pause) = {
                        let conn = self.conn.lock().map_err(|_| {
                            AppError::new(
                                ErrorCode::SyncDeferred,
                                "Uzak test kilidi alinamadi",
                                true,
                            )
                            .with_source(SYNC_SOURCE_ID)
                        })?;
                        let r = Self::execute_statement_on_conn(&conn, stmt)?;
                        let pause = stmt.sql.contains("UPDATE sync_meta SET current_rev")
                            && conn.is_autocommit();
                        (r, pause)
                    };
                    results.push(res);

                    if should_pause {
                        let hook = self
                            .pause_after_rev_bump
                            .lock()
                            .ok()
                            .and_then(|mut g| g.take());
                        if let Some((rev_bumped, resume_push)) = hook {
                            rev_bumped.notify_one();
                            resume_push.notified().await;
                        }
                    }
                }
            }

            Ok(results)
        }

        async fn execute_transaction(
            &self,
            creds: &SyncCredentials,
            statements: &[PipelineStatement],
            read_only: bool,
            _cancel: CancellationToken,
        ) -> Result<Vec<PipelineQueryResult>, AppError> {
            if statements.is_empty() {
                return Ok(Vec::new());
            }
            if let Ok(guard) = self.fail_with_token_leak.lock() {
                if let Some(err_msg) = guard.as_ref() {
                    let safe = redact_token_if_present(err_msg, &creds.auth_token);
                    return Err(AppError::new(ErrorCode::SyncDeferred, safe, true)
                        .with_source(SYNC_SOURCE_ID));
                }
            }

            let conn = self.conn.lock().map_err(|_| {
                AppError::new(ErrorCode::SyncDeferred, "Uzak test kilidi alinamadi", true)
                    .with_source(SYNC_SOURCE_ID)
            })?;

            let begin_sql = if read_only { "BEGIN" } else { "BEGIN IMMEDIATE" };
            conn.execute_batch(begin_sql).map_err(|err| {
                AppError::new(
                    ErrorCode::SyncDeferred,
                    format!("Uzak transaction baslatilamadi: {err}"),
                    true,
                )
                .with_source(SYNC_SOURCE_ID)
            })?;

            let mut results = Vec::with_capacity(statements.len());
            for (chunk_idx, chunk) in statements.chunks(MAX_PIPELINE_BATCH).enumerate() {
                if let Ok(mut fail_guard) = self.fail_on_chunk_index.lock() {
                    if *fail_guard == Some(chunk_idx) {
                        *fail_guard = None;
                        let _ = conn.execute_batch("ROLLBACK");
                        return Err(AppError::new(
                            ErrorCode::SyncDeferred,
                            format!("Simule edilmis chunk #{chunk_idx} ag kesintisi"),
                            true,
                        )
                        .with_source(SYNC_SOURCE_ID));
                    }
                }

                for stmt in chunk {
                    match Self::execute_statement_on_conn(&conn, stmt) {
                        Ok(res) => results.push(res),
                        Err(err) => {
                            let _ = conn.execute_batch("ROLLBACK");
                            return Err(err);
                        }
                    }
                }
            }

            if let Err(err) = conn.execute_batch("COMMIT") {
                let _ = conn.execute_batch("ROLLBACK");
                return Err(AppError::new(
                    ErrorCode::SyncDeferred,
                    format!("Uzak transaction commit hatasi: {err}"),
                    true,
                )
                .with_source(SYNC_SOURCE_ID));
            }

            Ok(results)
        }
    }

    async fn configured_service(
        repo: Arc<SqliteRepository>,
        dir: &Path,
        transport: Arc<InMemoryRemoteTransport>,
    ) -> SyncService {
        let service = SyncService::with_transport(repo, dir, transport);
        service
            .save_config(SyncConfigInput {
                database_url: "libsql://vmarket-test.turso.io".to_string(),
                auth_token: Some("test-sync-token".to_string()),
                clear_config: None,
            })
            .await
            .expect("sync config");
        service
    }

    #[test]
    fn normalizes_and_masks_turso_urls_and_redacts_token_in_debug() {
        assert_eq!(
            normalize_pipeline_url("libsql://vmarket-user.turso.io").ok().as_deref(),
            Some("https://vmarket-user.turso.io/v2/pipeline")
        );
        assert_eq!(
            normalize_pipeline_url("https://vmarket-user.turso.io/").ok().as_deref(),
            Some("https://vmarket-user.turso.io/v2/pipeline")
        );
        assert!(normalize_pipeline_url("ftp://bad.host").is_err());
        assert_eq!(
            mask_database_url("libsql://vmarket-user.turso.io?jwt=secret"),
            "https://vmarket-user.turso.io"
        );

        let creds = SyncCredentials {
            database_url: "libsql://vmarket-user.turso.io".to_string(),
            auth_token: "super-secret-jwt-token".to_string(),
        };
        let dbg = format!("{creds:?}");
        assert!(!dbg.contains("super-secret-jwt-token"));
        assert!(dbg.contains("[REDACTED]"));
    }

    #[tokio::test]
    async fn saves_config_with_0600_permissions_on_unix() {
        let dir = tempdir().expect("tempdir");
        let repo = Arc::new(SqliteRepository::open_in_memory().expect("db"));
        let transport = Arc::new(InMemoryRemoteTransport::new());
        let service = SyncService::with_transport(repo, dir.path(), transport);

        let status = service
            .save_config(SyncConfigInput {
                database_url: "libsql://vmarket-test.turso.io".to_string(),
                auth_token: Some("secret-token-xyz".to_string()),
                clear_config: None,
            })
            .await
            .expect("save config");
        assert!(status.configured);
        assert_eq!(
            status.database_url_masked.as_deref(),
            Some("https://vmarket-test.turso.io")
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let meta = std::fs::metadata(dir.path().join(SYNC_CONFIG_FILENAME)).expect("meta");
            assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        }
    }

    #[tokio::test]
    async fn round_trips_two_devices_with_tombstones_and_delta_history() {
        let now = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
        let mac_repo = Arc::new(SqliteRepository::open_in_memory().expect("mac db"));
        let android_repo = Arc::new(SqliteRepository::open_in_memory().expect("android db"));

        // macOS verilerini olustur
        mac_repo
            .upsert_location_profile(LocationProfile {
                id: "loc-of".to_string(),
                label: "Trabzon / Of".to_string(),
                city: "Trabzon".to_string(),
                district: "Of".to_string(),
                latitude: 40.94,
                longitude: 40.26,
                radius_km: 5.0,
                is_active: true,
                created_at: now.clone(),
                updated_at: now.clone(),
            })
            .await
            .expect("prof");
        mac_repo
            .upsert_stores(&[Store {
                id: "bim-1".to_string(),
                chain: MarketChain::Bim,
                branch_name: "Of BİM".to_string(),
                address: None,
                latitude: Some(40.94),
                longitude: Some(40.26),
                location_profile_id: Some("loc-of".to_string()),
                source_adapter: "marketfiyati".to_string(),
                updated_at: now.clone(),
            }])
            .await
            .expect("store");
        mac_repo
            .upsert_products(&[Product {
                product_key: "p-kasar".to_string(),
                barcode: None,
                title: "Teksüt Kaşar 700 g".to_string(),
                brand: Some("Teksüt".to_string()),
                canonical_name: fold_turkish_ascii("Teksüt Kaşar 700 g"),
                canonical_category: Some("Peynir".to_string()),
                unit_type: UnitType::Gram,
                net_quantity: Some(700.0),
                pack_count: 1,
                image_url: None,
                source_adapter: "marketfiyati".to_string(),
                first_seen_at: now.clone(),
                updated_at: now.clone(),
            }])
            .await
            .expect("prod");
        mac_repo
            .record_price_observations(&[PriceObservation {
                product_key: "p-kasar".to_string(),
                store_id: "bim-1".to_string(),
                chain: MarketChain::Bim,
                price_try: 419.0,
                unit_price_try: Some(598.57),
                unit_price_basis: Some(UnitPriceBasis::Kg),
                is_discounted: false,
                observed_at: now.clone(),
                source_adapter: "marketfiyati".to_string(),
            }])
            .await
            .expect("price");
        let basket = mac_repo
            .add_basket_item("p-kasar", 2, Some("Tostluk"))
            .await
            .expect("basket");
        mac_repo
            .record_query_interaction(
                "teksut kasar 700 g",
                "Teksüt Kaşar 700 g",
                Some("p-kasar"),
                InteractionKind::View,
            )
            .await
            .expect("top view");
        mac_repo
            .save_optimizer_settings(OptimizerSettings {
                max_stores: 3,
                min_savings_try: 40.0,
                updated_at: now.clone(),
            })
            .await
            .expect("opt");

        // macOS -> Android sync (remote changes uzerinden)
        let mac_delta = mac_repo
            .collect_sync_changes_since(None)
            .await
            .expect("collect");
        let applied = android_repo
            .apply_remote_sync_changes(&mac_delta)
            .await
            .expect("apply");
        assert!(applied >= 6);

        let android_profiles = android_repo.list_location_profiles().await.expect("ap");
        assert_eq!(android_profiles.len(), 1);
        assert_eq!(android_profiles[0].id, "loc-of");
        assert!(android_profiles[0].is_active);

        let android_basket = android_repo
            .list_basket_items(Some("loc-of"))
            .await
            .expect("ab");
        assert_eq!(android_basket.len(), 1);
        assert_eq!(android_basket[0].item.quantity, 2);
        assert_eq!(android_basket[0].offers.len(), 1);

        let android_top = android_repo.get_top_queries(20).await.expect("at");
        assert_eq!(android_top.len(), 1);
        assert_eq!(android_top[0].view_count, 2); // add_basket + view

        let android_opt = android_repo.get_optimizer_settings().await.expect("ao");
        assert_eq!(android_opt.max_stores, 3);
        assert_eq!(android_opt.min_savings_try, 40.0);

        let android_hist = android_repo
            .get_price_history("p-kasar", 30)
            .await
            .expect("ah");
        assert_eq!(android_hist.len(), 1);

        // macOS'ta sepet kalemini sil -> tombstone Android'e yayilmali
        mac_repo.remove_basket_item(&basket.id).await.expect("rm");
        let del_delta = mac_repo
            .collect_sync_changes_since(None)
            .await
            .expect("del collect");
        assert!(del_delta
            .tombstones
            .iter()
            .any(|t| t.entity_type == "basket_item" && t.entity_id == basket.id));
        android_repo
            .apply_remote_sync_changes(&del_delta)
            .await
            .expect("del apply");
        let after_del = android_repo
            .list_basket_items(Some("loc-of"))
            .await
            .expect("after del");
        assert!(after_del.is_empty());
    }

    #[tokio::test]
    async fn sync_deferred_never_leaks_token_or_deletes_local_data() {
        let dir = tempdir().expect("tempdir");
        let repo = Arc::new(SqliteRepository::open_in_memory().expect("db"));
        let now = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
        repo.upsert_location_profile(LocationProfile {
            id: "loc-of".to_string(),
            label: "Trabzon / Of".to_string(),
            city: "Trabzon".to_string(),
            district: "Of".to_string(),
            latitude: 40.94,
            longitude: 40.26,
            radius_km: 5.0,
            is_active: true,
            created_at: now.clone(),
            updated_at: now,
        })
        .await
        .expect("prof");

        let transport = Arc::new(InMemoryRemoteTransport::new());
        *transport.fail_with_token_leak.lock().expect("lock") =
            Some("upstream failed with Bearer top-secret-token-999".to_string());
        let service = SyncService::with_transport(repo.clone(), dir.path(), transport);

        service
            .save_config(SyncConfigInput {
                database_url: "libsql://vmarket-test.turso.io".to_string(),
                auth_token: Some("top-secret-token-999".to_string()),
                clear_config: None,
            })
            .await
            .expect("cfg");

        let err = service
            .sync_now(CancellationToken::new())
            .await
            .expect_err("sync deferred expected");
        assert_eq!(err.code, ErrorCode::SyncDeferred);
        assert!(!err.message.contains("top-secret-token-999"));

        let status = service.get_status().await.expect("status");
        assert_eq!(status.last_error_code.as_deref(), Some("SYNC_DEFERRED"));
        assert!(status
            .last_error_message
            .as_deref()
            .is_none_or(|m| !m.contains("top-secret-token-999")));

        // Yerel veri kesinlikle korunmali
        let profiles = repo.list_location_profiles().await.expect("profiles");
        assert_eq!(profiles.len(), 1);
    }

    #[tokio::test]
    async fn late_offline_push_is_not_missed_by_other_device() {
        let dir_a = tempdir().expect("dir a");
        let dir_b = tempdir().expect("dir b");
        let repo_a = Arc::new(SqliteRepository::open_in_memory().expect("db a"));
        let repo_b = Arc::new(SqliteRepository::open_in_memory().expect("db b"));
        let remote = Arc::new(InMemoryRemoteTransport::new());

        let svc_a = configured_service(repo_a.clone(), dir_a.path(), remote.clone()).await;
        let svc_b = configured_service(repo_b.clone(), dir_b.path(), remote.clone()).await;

        let t_1000 = "2026-12-27T10:00:00Z".to_string();
        let t_1030 = "2026-12-27T10:30:00Z".to_string();

        // 1. Cihaz A cevrimdisiyken 10:00 zaman damgali profil + urun + sepet kalemi olusturur
        let offline_changes = SyncChangeSet {
            products: vec![Product {
                product_key: "p-offline-sut".to_string(),
                barcode: None,
                title: "Sütaş Tam Yağlı Süt 1 L".to_string(),
                brand: Some("Sütaş".to_string()),
                canonical_name: fold_turkish_ascii("Sütaş Tam Yağlı Süt 1 L"),
                canonical_category: Some("Süt".to_string()),
                unit_type: UnitType::Milliliter,
                net_quantity: Some(1000.0),
                pack_count: 1,
                image_url: None,
                source_adapter: "marketfiyati".to_string(),
                first_seen_at: t_1000.clone(),
                updated_at: t_1000.clone(),
            }],
            location_profiles: vec![LocationProfile {
                id: "loc-offline-a".to_string(),
                label: "Ev".to_string(),
                city: "İstanbul".to_string(),
                district: "Kadıköy".to_string(),
                latitude: 40.99,
                longitude: 29.03,
                radius_km: 5.0,
                is_active: true,
                created_at: t_1000.clone(),
                updated_at: t_1000.clone(),
            }],
            basket_items: vec![BasketItem {
                id: "bi-offline-1".to_string(),
                product_key: "p-offline-sut".to_string(),
                quantity: 2,
                note: Some("Günlük".to_string()),
                is_checked: false,
                sort_order: 0,
                created_at: t_1000.clone(),
                updated_at: t_1000.clone(),
            }],
            ..SyncChangeSet::default()
        };
        repo_a
            .apply_remote_sync_changes(&offline_changes)
            .await
            .expect("seed a offline");

        // 2. Cihaz B 10:30'da kendi profilini kaydedip senkronize olur (last_pulled_rev = 1)
        repo_b
            .upsert_location_profile(LocationProfile {
                id: "loc-b".to_string(),
                label: "İş".to_string(),
                city: "Ankara".to_string(),
                district: "Çankaya".to_string(),
                latitude: 39.92,
                longitude: 32.85,
                radius_km: 5.0,
                is_active: true,
                created_at: t_1030.clone(),
                updated_at: t_1030.clone(),
            })
            .await
            .expect("prof b");
        let b_sync_1 = svc_b
            .sync_now(CancellationToken::new())
            .await
            .expect("b sync 1");
        assert!(b_sync_1.pushed_rows >= 1);
        let b_state_1 = repo_b.get_sync_state().await.expect("b state 1");
        assert_eq!(b_state_1.last_pulled_rev, 1);

        // 3. Cihaz A 11:00'de ag gelince 10:00 kayitlarini push eder (server_rev = 2)
        let a_sync = svc_a
            .sync_now(CancellationToken::new())
            .await
            .expect("a sync");
        assert!(a_sync.pushed_rows >= 3);
        let a_state = repo_a.get_sync_state().await.expect("a state");
        assert_eq!(a_state.last_pulled_rev, 2);

        // 4. Cihaz B 11:05'te tekrar sync olur -> 10:00 tarihli profil + sepet kalemini eksiksiz alir
        let b_sync_2 = svc_b
            .sync_now(CancellationToken::new())
            .await
            .expect("b sync 2");
        assert!(b_sync_2.pulled_rows >= 3);
        let b_state_2 = repo_b.get_sync_state().await.expect("b state 2");
        assert_eq!(b_state_2.last_pulled_rev, 2);

        let b_profiles = repo_b.list_location_profiles().await.expect("b profiles");
        assert!(b_profiles.iter().any(|p| p.id == "loc-offline-a"));

        let b_basket = repo_b.list_basket_items(None).await.expect("b basket");
        assert_eq!(b_basket.len(), 1);
        assert_eq!(b_basket[0].item.id, "bi-offline-1");
        assert_eq!(b_basket[0].item.quantity, 2);
        assert_eq!(b_basket[0].item.note.as_deref(), Some("Günlük"));
    }

    #[tokio::test]
    async fn synced_store_profile_link_serves_offers_immediately_and_preserves_lww() {
        let dir_a = tempdir().expect("dir a");
        let dir_b = tempdir().expect("dir b");
        let repo_a = Arc::new(SqliteRepository::open_in_memory().expect("db a"));
        let repo_b = Arc::new(SqliteRepository::open_in_memory().expect("db b"));
        let remote = Arc::new(InMemoryRemoteTransport::new());

        let svc_a = configured_service(repo_a.clone(), dir_a.path(), remote.clone()).await;
        let svc_b = configured_service(repo_b.clone(), dir_b.path(), remote.clone()).await;

        let t_old = "2026-12-27T09:00:00Z".to_string();
        let t_now = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
        let t_newer = "2027-01-01T12:00:00Z".to_string();

        repo_a
            .upsert_location_profile(LocationProfile {
                id: "loc-sync".to_string(),
                label: "Merkez".to_string(),
                city: "İzmir".to_string(),
                district: "Konak".to_string(),
                latitude: 38.42,
                longitude: 27.14,
                radius_km: 5.0,
                is_active: true,
                created_at: t_now.clone(),
                updated_at: t_now.clone(),
            })
            .await
            .expect("prof a");
        repo_a
            .upsert_stores(&[Store {
                id: "bim-konak-1".to_string(),
                chain: MarketChain::Bim,
                branch_name: "Konak BİM".to_string(),
                address: None,
                latitude: Some(38.42),
                longitude: Some(27.14),
                location_profile_id: Some("loc-sync".to_string()),
                source_adapter: "marketfiyati".to_string(),
                updated_at: t_now.clone(),
            }])
            .await
            .expect("store a");
        repo_a
            .upsert_products(&[Product {
                product_key: "p-kasar-sync".to_string(),
                barcode: None,
                title: "Teksüt Kaşar Peyniri 700 g".to_string(),
                brand: Some("Teksüt".to_string()),
                canonical_name: fold_turkish_ascii("Teksüt Kaşar Peyniri 700 g"),
                canonical_category: Some("Peynir".to_string()),
                unit_type: UnitType::Gram,
                net_quantity: Some(700.0),
                pack_count: 1,
                image_url: None,
                source_adapter: "marketfiyati".to_string(),
                first_seen_at: t_now.clone(),
                updated_at: t_now.clone(),
            }])
            .await
            .expect("prod a");
        repo_a
            .record_price_observations(&[PriceObservation {
                product_key: "p-kasar-sync".to_string(),
                store_id: "bim-konak-1".to_string(),
                chain: MarketChain::Bim,
                price_try: 419.0,
                unit_price_try: Some(598.57),
                unit_price_basis: Some(UnitPriceBasis::Kg),
                is_discounted: false,
                observed_at: t_now.clone(),
                source_adapter: "marketfiyati".to_string(),
            }])
            .await
            .expect("price a");

        svc_a
            .sync_now(CancellationToken::new())
            .await
            .expect("push a");
        svc_b
            .sync_now(CancellationToken::new())
            .await
            .expect("pull b");

        let active_b = repo_b
            .get_active_location_profile()
            .await
            .expect("active b")
            .expect("profile exists on b");
        assert_eq!(active_b.id, "loc-sync");

        // Cihaz B canli arama yapmadan teklifleri aninda dondurmeli
        let offers_b = repo_b
            .get_latest_offers_for_products(&["p-kasar-sync".to_string()], &active_b.id)
            .await
            .expect("offers b");
        assert_eq!(offers_b.len(), 1);
        assert_eq!(offers_b[0].offers.len(), 1);
        assert_eq!(offers_b[0].offers[0].store_id, "bim-konak-1");
        assert_eq!(offers_b[0].offers[0].price_try, 419.0);

        // LWW kontrolu: yerelde daha yeni bir sube adi varken daha eski uzak guncelleme ezmemeli
        repo_b
            .upsert_stores(&[Store {
                id: "bim-konak-1".to_string(),
                chain: MarketChain::Bim,
                branch_name: "Konak Yeni BİM".to_string(),
                address: None,
                latitude: Some(38.42),
                longitude: Some(27.14),
                location_profile_id: Some("loc-sync".to_string()),
                source_adapter: "marketfiyati".to_string(),
                updated_at: t_newer,
            }])
            .await
            .expect("newer store b");
        repo_b
            .apply_remote_sync_changes(&SyncChangeSet {
                stores: vec![Store {
                    id: "bim-konak-1".to_string(),
                    chain: MarketChain::Bim,
                    branch_name: "Eski Konak BİM".to_string(),
                    address: None,
                    latitude: Some(38.42),
                    longitude: Some(27.14),
                    location_profile_id: Some("loc-sync".to_string()),
                    source_adapter: "marketfiyati".to_string(),
                    updated_at: t_old,
                }],
                ..SyncChangeSet::default()
            })
            .await
            .expect("apply stale store");
        let after_lww = repo_b
            .get_latest_offers_for_products(&["p-kasar-sync".to_string()], &active_b.id)
            .await
            .expect("offers after lww");
        assert_eq!(after_lww[0].offers[0].branch_name, "Konak Yeni BİM");
    }

    #[tokio::test]
    async fn upgrades_v1_remote_schema_without_server_rev_and_pulls_existing_rows() {
        let dir = tempdir().expect("dir");
        let repo = Arc::new(SqliteRepository::open_in_memory().expect("db"));
        let remote = Arc::new(InMemoryRemoteTransport::new());

        // v1.0 tarzi uzak sema (server_rev kolonu ve sync_meta tablosu yok)
        remote.exec_raw(
            "CREATE TABLE location_profiles (
                id TEXT PRIMARY KEY,
                label TEXT NOT NULL,
                city TEXT NOT NULL,
                district TEXT NOT NULL,
                latitude REAL NOT NULL,
                longitude REAL NOT NULL,
                radius_km REAL NOT NULL DEFAULT 5.0,
                is_active INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE stores (
                id TEXT PRIMARY KEY,
                chain TEXT NOT NULL,
                branch_name TEXT NOT NULL,
                address TEXT,
                latitude REAL,
                longitude REAL,
                location_profile_id TEXT,
                source_adapter TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE products (
                product_key TEXT PRIMARY KEY,
                barcode TEXT,
                title TEXT NOT NULL,
                brand TEXT,
                canonical_name TEXT NOT NULL,
                canonical_category TEXT,
                unit_type TEXT NOT NULL,
                net_quantity REAL,
                pack_count INTEGER NOT NULL DEFAULT 1,
                image_url TEXT,
                source_adapter TEXT NOT NULL,
                first_seen_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE basket_items (
                id TEXT PRIMARY KEY,
                product_key TEXT NOT NULL,
                quantity INTEGER NOT NULL DEFAULT 1,
                note TEXT,
                is_checked INTEGER NOT NULL DEFAULT 0,
                sort_order INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE top_queries (
                normalized_query TEXT PRIMARY KEY,
                display_label TEXT NOT NULL,
                canonical_product_key TEXT,
                search_count INTEGER NOT NULL DEFAULT 0,
                view_count INTEGER NOT NULL DEFAULT 0,
                is_pinned INTEGER NOT NULL DEFAULT 0,
                last_interacted_at TEXT NOT NULL
            );
            CREATE TABLE optimizer_settings (
                id TEXT PRIMARY KEY,
                max_stores INTEGER NOT NULL DEFAULT 2,
                min_savings_try REAL NOT NULL DEFAULT 50.0,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE price_history (
                id TEXT PRIMARY KEY,
                product_key TEXT NOT NULL,
                store_id TEXT NOT NULL,
                chain TEXT NOT NULL,
                price_try REAL NOT NULL,
                unit_price_try REAL,
                unit_price_basis TEXT,
                is_discounted INTEGER NOT NULL DEFAULT 0,
                observed_at TEXT NOT NULL,
                last_seen_at TEXT NOT NULL,
                source_adapter TEXT NOT NULL
            );
            CREATE TABLE sync_tombstones (
                entity_type TEXT NOT NULL,
                entity_id TEXT NOT NULL,
                deleted_at TEXT NOT NULL,
                PRIMARY KEY (entity_type, entity_id)
            );
            INSERT INTO location_profiles VALUES (
                'loc-v1', 'Eski Profil', 'Bursa', 'Nilüfer', 40.21, 28.98, 5.0, 1,
                '2026-12-20T08:00:00Z', '2026-12-20T08:00:00Z'
            );
            INSERT INTO products VALUES (
                'p-v1', NULL, 'V1 Yoğurt 1 Kg', 'Marka', 'v1 yogurt 1 kg', 'Yoğurt',
                'GRAM', 1000.0, 1, NULL, 'marketfiyati',
                '2026-12-20T08:00:00Z', '2026-12-20T08:00:00Z'
            );
            INSERT INTO basket_items VALUES (
                'bi-v1', 'p-v1', 1, 'v1 kayit', 0, 0,
                '2026-12-20T08:00:00Z', '2026-12-20T08:00:00Z'
            );",
        );

        let svc = configured_service(repo.clone(), dir.path(), remote.clone()).await;

        // Ilk sync: v1.0 uzak tablolari server_rev ile yukseltip mevcut kayitlari cekmeli
        let first = svc
            .sync_now(CancellationToken::new())
            .await
            .expect("v1 schema upgrade sync");
        assert!(first.pulled_rows >= 3);

        let profiles = repo.list_location_profiles().await.expect("profiles");
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].id, "loc-v1");

        let basket = repo.list_basket_items(None).await.expect("basket");
        assert_eq!(basket.len(), 1);
        assert_eq!(basket[0].item.id, "bi-v1");

        // Ikinci sync: server_rev zaten mevcutken hata vermeden idempotent calismali
        let second = svc
            .sync_now(CancellationToken::new())
            .await
            .expect("second sync idempotent");
        assert_eq!(second.status.last_error_code, None);
    }

    #[tokio::test]
    async fn restored_deleted_basket_item_syncs_to_peer_and_survives_remote_tombstone() {
        use crate::services::backup::BackupService;

        let dir_a = tempdir().expect("dir a");
        let dir_b = tempdir().expect("dir b");
        let dir_c = tempdir().expect("dir c");
        let repo_a = Arc::new(SqliteRepository::open_in_memory().expect("db a"));
        let repo_b = Arc::new(SqliteRepository::open_in_memory().expect("db b"));
        let repo_c = Arc::new(SqliteRepository::open_in_memory().expect("db c"));
        let remote = Arc::new(InMemoryRemoteTransport::new());

        let svc_a = configured_service(repo_a.clone(), dir_a.path(), remote.clone()).await;
        let svc_b = configured_service(repo_b.clone(), dir_b.path(), remote.clone()).await;
        let svc_c = configured_service(repo_c.clone(), dir_c.path(), remote.clone()).await;
        let backup_a = BackupService::new(repo_a.clone(), dir_a.path());

        let t1 = "2026-12-27T10:00:00Z".to_string();
        repo_a
            .apply_remote_sync_changes(&SyncChangeSet {
                products: vec![Product {
                    product_key: "p-restore".to_string(),
                    barcode: None,
                    title: "Sütaş Tam Yağlı Süt 1 L".to_string(),
                    brand: Some("Sütaş".to_string()),
                    canonical_name: fold_turkish_ascii("Sütaş Tam Yağlı Süt 1 L"),
                    canonical_category: Some("Süt".to_string()),
                    unit_type: UnitType::Milliliter,
                    net_quantity: Some(1000.0),
                    pack_count: 1,
                    image_url: None,
                    source_adapter: "marketfiyati".to_string(),
                    first_seen_at: t1.clone(),
                    updated_at: t1.clone(),
                }],
                basket_items: vec![BasketItem {
                    id: "bi-restore-1".to_string(),
                    product_key: "p-restore".to_string(),
                    quantity: 2,
                    note: Some("Yedekli".to_string()),
                    is_checked: false,
                    sort_order: 0,
                    created_at: t1.clone(),
                    updated_at: t1,
                }],
                ..SyncChangeSet::default()
            })
            .await
            .expect("seed device a");

        // Snapshot al ve Cihaz B ile senkronla
        let snap = backup_a
            .create_snapshot(Some("manual"))
            .await
            .expect("create snapshot");

        svc_a
            .sync_now(CancellationToken::new())
            .await
            .expect("a sync 1");
        svc_b
            .sync_now(CancellationToken::new())
            .await
            .expect("b sync 1");
        let b_initial = repo_b.list_basket_items(None).await.expect("b initial");
        assert_eq!(b_initial.len(), 1);
        assert_eq!(b_initial[0].item.id, "bi-restore-1");

        // Cihaz A kalemi siler ve her iki cihaz senkronlar -> Turso'da tombstone olusur, Cihaz B'den silinir
        repo_a
            .remove_basket_item("bi-restore-1")
            .await
            .expect("remove on a");
        svc_a
            .sync_now(CancellationToken::new())
            .await
            .expect("a sync after delete");
        svc_b
            .sync_now(CancellationToken::new())
            .await
            .expect("b sync after delete");
        assert!(
            repo_b
                .list_basket_items(None)
                .await
                .expect("b empty after delete")
                .is_empty(),
            "silme Cihaz B'ye yayilmali"
        );

        // Cihaz A snapshot'i geri yukler ve her iki cihaz tekrar sync_now() calistirir
        backup_a
            .restore_snapshot(&snap.id)
            .await
            .expect("restore snapshot");
        svc_a
            .sync_now(CancellationToken::new())
            .await
            .expect("a sync after restore");
        svc_b
            .sync_now(CancellationToken::new())
            .await
            .expect("b sync after restore");

        let b_restored = repo_b.list_basket_items(None).await.expect("b restored");
        assert_eq!(
            b_restored.len(),
            1,
            "Cihaz B geri yuklenen sepet kalemini almali"
        );
        assert_eq!(b_restored[0].item.id, "bi-restore-1");

        // Temiz Cihaz C last_pulled_rev = 0 ile cektiginde uzak tombstone geri yuklenen kalemi silmemeli
        assert_eq!(
            repo_c
                .get_sync_state()
                .await
                .expect("c state")
                .last_pulled_rev,
            0
        );
        svc_c
            .sync_now(CancellationToken::new())
            .await
            .expect("c full sync");
        let c_basket = repo_c.list_basket_items(None).await.expect("c basket");
        assert_eq!(
            c_basket.len(),
            1,
            "temiz Cihaz C cektiginde uzak tombstone geri yuklenen kalemi silmemeli"
        );
        assert_eq!(c_basket[0].item.id, "bi-restore-1");
    }

    #[tokio::test]
    async fn offline_duplicate_product_add_converges_id_and_propagates_delete() {
        let dir_a = tempdir().expect("dir a");
        let dir_b = tempdir().expect("dir b");
        let repo_a = Arc::new(SqliteRepository::open_in_memory().expect("db a"));
        let repo_b = Arc::new(SqliteRepository::open_in_memory().expect("db b"));
        let remote = Arc::new(InMemoryRemoteTransport::new());

        let svc_a = configured_service(repo_a.clone(), dir_a.path(), remote.clone()).await;
        let svc_b = configured_service(repo_b.clone(), dir_b.path(), remote.clone()).await;

        let t1 = "2026-12-27T10:00:00Z".to_string();
        let t2 = "2026-12-27T11:00:00Z".to_string();

        let shared_product = Product {
            product_key: "p-dup".to_string(),
            barcode: None,
            title: "Teksüt Kaşar Peyniri 700 g".to_string(),
            brand: Some("Teksüt".to_string()),
            canonical_name: fold_turkish_ascii("Teksüt Kaşar Peyniri 700 g"),
            canonical_category: Some("Peynir".to_string()),
            unit_type: UnitType::Gram,
            net_quantity: Some(700.0),
            pack_count: 1,
            image_url: None,
            source_adapter: "marketfiyati".to_string(),
            first_seen_at: t1.clone(),
            updated_at: t1.clone(),
        };

        // Iki cihaz cevrimdisiyken ayni product_key icin farkli id'lerle ekler
        repo_a
            .apply_remote_sync_changes(&SyncChangeSet {
                products: vec![shared_product.clone()],
                basket_items: vec![BasketItem {
                    id: "bi-from-a".to_string(),
                    product_key: "p-dup".to_string(),
                    quantity: 1,
                    note: Some("A notu".to_string()),
                    is_checked: false,
                    sort_order: 0,
                    created_at: t1.clone(),
                    updated_at: t1,
                }],
                ..SyncChangeSet::default()
            })
            .await
            .expect("seed a");

        repo_b
            .apply_remote_sync_changes(&SyncChangeSet {
                products: vec![shared_product],
                basket_items: vec![BasketItem {
                    id: "bi-from-b".to_string(),
                    product_key: "p-dup".to_string(),
                    quantity: 3,
                    note: Some("B notu".to_string()),
                    is_checked: false,
                    sort_order: 0,
                    created_at: t2.clone(),
                    updated_at: t2,
                }],
                ..SyncChangeSet::default()
            })
            .await
            .expect("seed b");

        // Karsilikli senkronizasyon
        svc_a
            .sync_now(CancellationToken::new())
            .await
            .expect("a sync 1");
        svc_b
            .sync_now(CancellationToken::new())
            .await
            .expect("b sync 1");
        svc_a
            .sync_now(CancellationToken::new())
            .await
            .expect("a sync 2");

        let a_after_converge = repo_a.list_basket_items(None).await.expect("a converge");
        let b_after_converge = repo_b.list_basket_items(None).await.expect("b converge");
        assert_eq!(a_after_converge.len(), 1);
        assert_eq!(b_after_converge.len(), 1);
        assert_eq!(
            a_after_converge[0].item.id, b_after_converge[0].item.id,
            "iki cihaz ayni basket_items.id uzerinde yakinsamali"
        );

        // Cihaz B urunu siler ve senkronlar -> Cihaz A'da da zombi kayit kalmamali
        repo_b
            .remove_basket_item(&b_after_converge[0].item.id)
            .await
            .expect("b remove");
        svc_b
            .sync_now(CancellationToken::new())
            .await
            .expect("b sync after delete");
        svc_a
            .sync_now(CancellationToken::new())
            .await
            .expect("a sync after delete");

        let a_final = repo_a.list_basket_items(None).await.expect("a final");
        assert!(
            a_final.is_empty(),
            "Cihaz B sildikten sonra Cihaz A'da zombi sepet kaydi kalmamali"
        );
    }

    #[tokio::test]
    async fn concurrent_sync_cannot_observe_uncommitted_rev_bump_or_miss_rows() {
        let dir_a = tempdir().expect("dir a");
        let dir_b = tempdir().expect("dir b");
        let repo_a = Arc::new(SqliteRepository::open_in_memory().expect("db a"));
        let repo_b = Arc::new(SqliteRepository::open_in_memory().expect("db b"));
        let remote = Arc::new(InMemoryRemoteTransport::new());

        let svc_a = configured_service(repo_a.clone(), dir_a.path(), remote.clone()).await;
        let svc_b = configured_service(repo_b.clone(), dir_b.path(), remote.clone()).await;

        let t1 = "2026-12-27T10:00:00Z".to_string();
        repo_a
            .apply_remote_sync_changes(&SyncChangeSet {
                products: vec![Product {
                    product_key: "p-conc".to_string(),
                    barcode: None,
                    title: "Sütaş Tam Yağlı Süt 1 L".to_string(),
                    brand: Some("Sütaş".to_string()),
                    canonical_name: fold_turkish_ascii("Sütaş Tam Yağlı Süt 1 L"),
                    canonical_category: Some("Süt".to_string()),
                    unit_type: UnitType::Milliliter,
                    net_quantity: Some(1000.0),
                    pack_count: 1,
                    image_url: None,
                    source_adapter: "marketfiyati".to_string(),
                    first_seen_at: t1.clone(),
                    updated_at: t1.clone(),
                }],
                basket_items: vec![BasketItem {
                    id: "bi-concurrent-1".to_string(),
                    product_key: "p-conc".to_string(),
                    quantity: 2,
                    note: Some("Eszamanli".to_string()),
                    is_checked: false,
                    sort_order: 0,
                    created_at: t1.clone(),
                    updated_at: t1,
                }],
                ..SyncChangeSet::default()
            })
            .await
            .expect("seed a");

        // Cihaz A'nin push'u sirasinda current_rev artisi acik bir transaction disinda olursa
        // Cihaz B'nin araya girip sync_now() calistirmasina izin ver
        let rev_bumped = Arc::new(tokio::sync::Notify::new());
        let resume_push = Arc::new(tokio::sync::Notify::new());
        *remote.pause_after_rev_bump.lock().expect("hook lock") =
            Some((rev_bumped.clone(), resume_push.clone()));

        let mut a_handle =
            tokio::spawn(async move { svc_a.sync_now(CancellationToken::new()).await });

        tokio::select! {
            _ = rev_bumped.notified() => {
                svc_b
                    .sync_now(CancellationToken::new())
                    .await
                    .expect("b mid-push sync");
                resume_push.notify_one();
                a_handle.await.expect("join a").expect("a sync");
            }
            res = &mut a_handle => {
                res.expect("join a").expect("a sync");
                svc_b
                    .sync_now(CancellationToken::new())
                    .await
                    .expect("b sync after atomic a");
            }
        }

        // Cihaz A'nin push'u tamamlandiktan sonra Cihaz B tekrar sync_now() calistirir
        svc_b
            .sync_now(CancellationToken::new())
            .await
            .expect("b final sync");

        let b_basket = repo_b.list_basket_items(None).await.expect("b basket");
        assert_eq!(
            b_basket.len(),
            1,
            "Cihaz B, Cihaz A'nin sepet kalemini revizyon yarisi yuzunden kacirmamali"
        );
        assert_eq!(b_basket[0].item.id, "bi-concurrent-1");
    }

    #[tokio::test]
    async fn mid_push_chunk_failure_rolls_back_remote_atomically() {
        let dir_a = tempdir().expect("dir a");
        let dir_b = tempdir().expect("dir b");
        let repo_a = Arc::new(SqliteRepository::open_in_memory().expect("db a"));
        let repo_b = Arc::new(SqliteRepository::open_in_memory().expect("db b"));
        let remote = Arc::new(InMemoryRemoteTransport::new());

        let svc_a = configured_service(repo_a.clone(), dir_a.path(), remote.clone()).await;
        let svc_b = configured_service(repo_b.clone(), dir_b.path(), remote.clone()).await;

        let t1 = "2026-12-27T10:00:00Z".to_string();
        let mut products = Vec::new();
        let mut basket_items = Vec::new();
        // 22 urun + 22 sepet kalemi + 1 sync_meta = 45 ifade (> MAX_PIPELINE_BATCH=40)
        for idx in 1..=22 {
            let key = format!("p-chunk-{idx:02}");
            products.push(Product {
                product_key: key.clone(),
                barcode: None,
                title: format!("Chunk Urun {idx}"),
                brand: None,
                canonical_name: format!("chunk urun {idx}"),
                canonical_category: Some("Temel".to_string()),
                unit_type: UnitType::Piece,
                net_quantity: Some(1.0),
                pack_count: 1,
                image_url: None,
                source_adapter: "marketfiyati".to_string(),
                first_seen_at: t1.clone(),
                updated_at: t1.clone(),
            });
            basket_items.push(BasketItem {
                id: format!("bi-chunk-{idx:02}"),
                product_key: key,
                quantity: 1,
                note: None,
                is_checked: false,
                sort_order: i64::from(idx),
                created_at: t1.clone(),
                updated_at: t1.clone(),
            });
        }
        repo_a
            .apply_remote_sync_changes(&SyncChangeSet {
                products,
                basket_items,
                ..SyncChangeSet::default()
            })
            .await
            .expect("seed 22 items");

        // 2. chunk'ta (index 1) ag kesintisi simule et
        *remote.fail_on_chunk_index.lock().expect("fail lock") = Some(1);

        let push_err = svc_a
            .sync_now(CancellationToken::new())
            .await
            .expect_err("2. chunk kesintisi hata dondurmeli");
        assert_eq!(push_err.code, ErrorCode::SyncDeferred);

        // Uzak veritabaninda artmis current_rev kalmamali (ROLLBACK geri almis olmali)
        let remote_rev_after_abort: i64 = remote
            .conn
            .lock()
            .expect("remote lock")
            .query_row(
                "SELECT current_rev FROM sync_meta WHERE id = 'default'",
                [],
                |row| row.get(0),
            )
            .expect("remote current_rev");
        assert_eq!(
            remote_rev_after_abort, 0,
            "yari kalan push uzak current_rev degerini artirmamis olmali"
        );

        // Cihaz B senkronlandiginda yari yazilmis hicbir sepet kalemi gelmemeli
        svc_b
            .sync_now(CancellationToken::new())
            .await
            .expect("b sync");
        let b_basket = repo_b.list_basket_items(None).await.expect("b basket");
        assert_eq!(
            b_basket.len(),
            0,
            "yari kalan push uzak veritabaninda hicbir sepet kalemi birakmamali"
        );
    }

    #[tokio::test]
    async fn sync_basket_templates_create_edit_item_remove_and_delete_across_devices() {
        let dir_a = tempdir().expect("dir a");
        let dir_b = tempdir().expect("dir b");
        let repo_a = Arc::new(SqliteRepository::open_in_memory().expect("db a"));
        let repo_b = Arc::new(SqliteRepository::open_in_memory().expect("db b"));
        let remote = Arc::new(InMemoryRemoteTransport::new());

        let svc_a = configured_service(repo_a.clone(), dir_a.path(), remote.clone()).await;
        let svc_b = configured_service(repo_b.clone(), dir_b.path(), remote.clone()).await;

        let now = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
        repo_a
            .upsert_products(&[
                Product {
                    product_key: "p-tpl-1".to_string(),
                    barcode: None,
                    title: "Sütaş Tam Yağlı Süt 1 L".to_string(),
                    brand: Some("Sütaş".to_string()),
                    canonical_name: fold_turkish_ascii("Sütaş Tam Yağlı Süt 1 L"),
                    canonical_category: Some("Süt".to_string()),
                    unit_type: UnitType::Milliliter,
                    net_quantity: Some(1000.0),
                    pack_count: 1,
                    image_url: None,
                    source_adapter: "marketfiyati".to_string(),
                    first_seen_at: now.clone(),
                    updated_at: now.clone(),
                },
                Product {
                    product_key: "p-tpl-2".to_string(),
                    barcode: None,
                    title: "Teksüt Kaşar Peyniri 700 g".to_string(),
                    brand: Some("Teksüt".to_string()),
                    canonical_name: fold_turkish_ascii("Teksüt Kaşar Peyniri 700 g"),
                    canonical_category: Some("Peynir".to_string()),
                    unit_type: UnitType::Gram,
                    net_quantity: Some(700.0),
                    pack_count: 1,
                    image_url: None,
                    source_adapter: "marketfiyati".to_string(),
                    first_seen_at: now.clone(),
                    updated_at: now,
                },
            ])
            .await
            .expect("products");

        repo_a
            .add_basket_item("p-tpl-1", 2, Some("Günlük"))
            .await
            .expect("add p1");
        repo_a
            .add_basket_item("p-tpl-2", 1, None)
            .await
            .expect("add p2");

        // 1. Cihaz A iki urunlu sablon olusturur ve senkronlar -> Cihaz B eksiksiz almali
        let tpl = repo_a
            .save_basket_as_template("Haftalık Temel", None)
            .await
            .expect("save template");
        assert_eq!(tpl.items.len(), 2);

        svc_a
            .sync_now(CancellationToken::new())
            .await
            .expect("a sync create");
        svc_b
            .sync_now(CancellationToken::new())
            .await
            .expect("b sync create");

        let b_templates = repo_b
            .list_basket_templates()
            .await
            .expect("b templates after create");
        assert_eq!(
            b_templates.len(),
            1,
            "Cihaz B senkronlanan sepet sablonunu almali"
        );
        assert_eq!(b_templates[0].id, tpl.id);
        assert_eq!(b_templates[0].name, "Haftalık Temel");
        assert_eq!(b_templates[0].items.len(), 2);

        // 2. Cihaz A p-tpl-2 urununu sablondan cikarir ve senkronlar -> Cihaz B'de yalnizca p-tpl-1 kalmali
        repo_a
            .remove_template_item(&tpl.id, "p-tpl-2")
            .await
            .expect("remove p2 from template");
        svc_a
            .sync_now(CancellationToken::new())
            .await
            .expect("a sync item remove");
        svc_b
            .sync_now(CancellationToken::new())
            .await
            .expect("b sync item remove");

        let b_after_rm = repo_b
            .list_basket_templates()
            .await
            .expect("b templates after item remove");
        assert_eq!(b_after_rm.len(), 1);
        assert_eq!(
            b_after_rm[0].items.len(),
            1,
            "sablondan cikarilan urun Cihaz B'den de kalkmali"
        );
        assert_eq!(b_after_rm[0].items[0].product_key, "p-tpl-1");

        // 3. Cihaz A sablonu siler ve senkronlar -> Cihaz B'den de silinmeli
        repo_a
            .delete_basket_template(&tpl.id)
            .await
            .expect("delete template");
        svc_a
            .sync_now(CancellationToken::new())
            .await
            .expect("a sync delete");
        svc_b
            .sync_now(CancellationToken::new())
            .await
            .expect("b sync delete");

        let b_after_del = repo_b
            .list_basket_templates()
            .await
            .expect("b templates after delete");
        assert!(
            b_after_del.is_empty(),
            "silinen sablon Cihaz B'den de silinmeli"
        );
    }

    #[tokio::test]
    async fn restored_deleted_basket_template_syncs_to_peer_and_survives_remote_tombstone() {
        use crate::services::backup::BackupService;

        let dir_a = tempdir().expect("dir a");
        let dir_b = tempdir().expect("dir b");
        let dir_c = tempdir().expect("dir c");
        let repo_a = Arc::new(SqliteRepository::open_in_memory().expect("db a"));
        let repo_b = Arc::new(SqliteRepository::open_in_memory().expect("db b"));
        let repo_c = Arc::new(SqliteRepository::open_in_memory().expect("db c"));
        let remote = Arc::new(InMemoryRemoteTransport::new());

        let svc_a = configured_service(repo_a.clone(), dir_a.path(), remote.clone()).await;
        let svc_b = configured_service(repo_b.clone(), dir_b.path(), remote.clone()).await;
        let svc_c = configured_service(repo_c.clone(), dir_c.path(), remote.clone()).await;
        let backup_a = BackupService::new(repo_a.clone(), dir_a.path());

        let now = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
        repo_a
            .upsert_products(&[Product {
                product_key: "p-tpl-restore".to_string(),
                barcode: None,
                title: "Çaykur Rize Turist Çayı 1 Kg".to_string(),
                brand: Some("Çaykur".to_string()),
                canonical_name: fold_turkish_ascii("Çaykur Rize Turist Çayı 1 Kg"),
                canonical_category: Some("Çay".to_string()),
                unit_type: UnitType::Gram,
                net_quantity: Some(1000.0),
                pack_count: 1,
                image_url: None,
                source_adapter: "marketfiyati".to_string(),
                first_seen_at: now.clone(),
                updated_at: now,
            }])
            .await
            .expect("product");
        repo_a
            .add_basket_item("p-tpl-restore", 1, Some("Klasik"))
            .await
            .expect("basket item");

        let tpl = repo_a
            .save_basket_as_template("Kahvaltılık", None)
            .await
            .expect("save template");

        // Manuel snapshot al ve Cihaz B ile senkronla
        let snap = backup_a
            .create_snapshot(Some("manual"))
            .await
            .expect("create manual snapshot");

        svc_a
            .sync_now(CancellationToken::new())
            .await
            .expect("a sync 1");
        svc_b
            .sync_now(CancellationToken::new())
            .await
            .expect("b sync 1");
        let b_initial = repo_b.list_basket_templates().await.expect("b initial");
        assert_eq!(b_initial.len(), 1, "Cihaz B baslangic sablonunu almali");
        assert_eq!(b_initial[0].id, tpl.id);

        // Cihaz A sablonu siler ve iki cihaz senkronlar
        repo_a
            .delete_basket_template(&tpl.id)
            .await
            .expect("delete template");
        svc_a
            .sync_now(CancellationToken::new())
            .await
            .expect("a sync after delete");
        svc_b
            .sync_now(CancellationToken::new())
            .await
            .expect("b sync after delete");
        assert!(
            repo_b
                .list_basket_templates()
                .await
                .expect("b empty after delete")
                .is_empty(),
            "sablon silme Cihaz B'ye yayilmali"
        );

        // Cihaz A snapshot'i geri yukler ve iki cihaz tekrar senkronlar
        backup_a
            .restore_snapshot(&snap.id)
            .await
            .expect("restore snapshot");
        svc_a
            .sync_now(CancellationToken::new())
            .await
            .expect("a sync after restore");
        svc_b
            .sync_now(CancellationToken::new())
            .await
            .expect("b sync after restore");

        let b_restored = repo_b.list_basket_templates().await.expect("b restored");
        assert_eq!(
            b_restored.len(),
            1,
            "Cihaz B geri yuklenen sablonu almali"
        );
        assert_eq!(b_restored[0].id, tpl.id);
        assert_eq!(b_restored[0].items.len(), 1);

        // Temiz Cihaz C last_pulled_rev = 0 ile cektiginde uzak tombstone geri yuklenen sablonu silmemeli
        assert_eq!(
            repo_c
                .get_sync_state()
                .await
                .expect("c state")
                .last_pulled_rev,
            0
        );
        svc_c
            .sync_now(CancellationToken::new())
            .await
            .expect("c full sync");
        let c_templates = repo_c.list_basket_templates().await.expect("c templates");
        assert_eq!(
            c_templates.len(),
            1,
            "temiz Cihaz C cektiginde uzak tombstone geri yuklenen sablonu silmemeli"
        );
        assert_eq!(c_templates[0].id, tpl.id);
        assert_eq!(c_templates[0].items.len(), 1);
    }

    struct MockHranaV2Exchange {
        conn: std::sync::Mutex<Connection>,
        active_baton: std::sync::Mutex<Option<String>>,
        baton_seq: std::sync::Mutex<u64>,
        request_log: std::sync::Mutex<Vec<Vec<String>>>,
    }

    impl MockHranaV2Exchange {
        fn new(init_sql: &str) -> Self {
            let conn = Connection::open_in_memory().expect("hrana mock sqlite");
            conn.execute_batch(init_sql).expect("init mock schema");
            Self {
                conn: std::sync::Mutex::new(conn),
                active_baton: std::sync::Mutex::new(None),
                baton_seq: std::sync::Mutex::new(0),
                request_log: std::sync::Mutex::new(Vec::new()),
            }
        }

        fn handle_request(&self, body: &Value) -> Result<Value, AppError> {
            let incoming_baton = body
                .get("baton")
                .and_then(Value::as_str)
                .map(str::to_string);
            let mut baton_guard = self.active_baton.lock().expect("baton lock");
            if let Some(ref b) = incoming_baton {
                if baton_guard.as_deref() != Some(b.as_str()) {
                    return Err(AppError::new(
                        ErrorCode::SyncDeferred,
                        "Turso senkronizasyon HTTP hatasi: 400",
                        true,
                    )
                    .with_source(SYNC_SOURCE_ID));
                }
            }

            let req_list = body
                .get("requests")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();

            let mut step_log = Vec::new();
            let mut results = Vec::with_capacity(req_list.len());
            let mut closed = false;

            {
                let conn_guard = self.conn.lock().expect("mock hrana conn lock");
                for item in &req_list {
                    let ty = item.get("type").and_then(Value::as_str).unwrap_or("");
                    if ty == "close" {
                        step_log.push("close".to_string());
                        if !conn_guard.is_autocommit() {
                            let _ = conn_guard.execute_batch("ROLLBACK");
                        }
                        closed = true;
                        *baton_guard = None;
                        results.push(json!({
                            "type": "ok",
                            "response": { "type": "close" }
                        }));
                        continue;
                    }
                    if ty == "execute" {
                        let sql = item
                            .get("stmt")
                            .and_then(|s| s.get("sql"))
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let args = item
                            .get("stmt")
                            .and_then(|s| s.get("args"))
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                        step_log.push(sql.to_string());

                        // Gercek Turso Hrana v2 gibi: bir komut hata verse bile
                        // ayni pipeline icindeki sonraki komutlari calistirmaya devam eder.
                        let stmt = PipelineStatement {
                            sql: sql.to_string(),
                            args,
                        };
                        match InMemoryRemoteTransport::execute_statement_on_conn(&conn_guard, &stmt)
                        {
                            Ok(res) => {
                                results.push(json!({
                                    "type": "ok",
                                    "response": {
                                        "type": "execute",
                                        "result": {
                                            "cols": [],
                                            "rows": res.rows
                                        }
                                    }
                                }));
                            }
                            Err(err) => {
                                results.push(json!({
                                    "type": "error",
                                    "error": { "message": err.message }
                                }));
                            }
                        }
                    }
                }
            }

            self.request_log
                .lock()
                .expect("request log lock")
                .push(step_log);

            if !closed {
                let mut seq = self.baton_seq.lock().expect("baton seq lock");
                *seq += 1;
                *baton_guard = Some(format!("baton-{}", *seq));
            }

            Ok(json!({
                "baton": baton_guard.clone(),
                "base_url": Value::Null,
                "results": results,
            }))
        }

        fn row_count(&self, table: &str) -> i64 {
            let guard = self.conn.lock().expect("row_count lock");
            guard
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                    row.get(0)
                })
                .expect("count query")
        }

        fn requests(&self) -> Vec<Vec<String>> {
            self.request_log.lock().expect("requests lock").clone()
        }
    }

    #[async_trait]
    impl HranaPipelineExchange for MockHranaV2Exchange {
        async fn post_pipeline_json(
            &self,
            _endpoint: &str,
            _auth_header: &str,
            body: &Value,
            _cancel: CancellationToken,
        ) -> Result<Value, AppError> {
            self.handle_request(body)
        }

        async fn post_rollback_json(&self, _endpoint: &str, _auth_header: &str, body: &Value) {
            let _ = self.handle_request(body);
        }
    }

    #[tokio::test]
    async fn hrana_wire_mid_transaction_error_sends_rollback_and_never_commits() {
        let exchange = MockHranaV2Exchange::new(
            "CREATE TABLE tx_probe (id TEXT PRIMARY KEY NOT NULL, label TEXT NOT NULL);",
        );
        let creds = SyncCredentials {
            database_url: "libsql://vmarket-test.turso.io".to_string(),
            auth_token: "test-token".to_string(),
        };

        // 1. Tek batch icinde ortadaki komut hata verdiginde COMMIT hic gonderilmemeli ve 0 satir kalmali
        let stmts = vec![
            PipelineStatement::new(
                "INSERT INTO tx_probe (id, label) VALUES (?, ?)",
                vec![arg_text("r-1"), arg_text("first")],
            ),
            PipelineStatement::new(
                "INSERT INTO tx_probe (id, label) VALUES (?, ?)",
                vec![arg_text("r-2"), json!({ "type": "null" })],
            ),
            PipelineStatement::new(
                "INSERT INTO tx_probe (id, label) VALUES (?, ?)",
                vec![arg_text("r-3"), arg_text("third")],
            ),
        ];

        let err = execute_transaction_via(&exchange, &creds, &stmts, false, CancellationToken::new())
            .await
            .expect_err("ortadaki komut hatasi transaction'i dusurmeli");
        assert_eq!(err.code, ErrorCode::SyncDeferred);
        assert_eq!(
            exchange.row_count("tx_probe"),
            0,
            "ortada hata olustugunda uzak veritabaninda hicbir satir kalmamali"
        );

        let log = exchange.requests();
        assert!(
            !log.iter()
                .any(|batch| batch.iter().any(|sql| sql == "COMMIT")),
            "hatali transaction icin COMMIT kesinlikle gonderilmemeli: {log:?}"
        );
        assert!(
            log.last()
                .is_some_and(|batch| batch.iter().any(|sql| sql == "ROLLBACK")),
            "hatali transaction sonrasinda ROLLBACK gonderilmeli: {log:?}"
        );

        // 2. Coklu chunk (> 40 komut) icinde 2. chunk'ta ortadaki komut hata verdiginde de 0 satir kalmali
        let mut multi_stmts = Vec::new();
        for idx in 1..=45 {
            let label = if idx == 42 {
                json!({ "type": "null" })
            } else {
                arg_text(&format!("row-{idx}"))
            };
            multi_stmts.push(PipelineStatement::new(
                "INSERT INTO tx_probe (id, label) VALUES (?, ?)",
                vec![arg_text(&format!("m-{idx:02}")), label],
            ));
        }

        let multi_err = execute_transaction_via(
            &exchange,
            &creds,
            &multi_stmts,
            false,
            CancellationToken::new(),
        )
        .await
        .expect_err("2. chunk ortasindaki hata transaction'i dusurmeli");
        assert_eq!(multi_err.code, ErrorCode::SyncDeferred);
        assert_eq!(
            exchange.row_count("tx_probe"),
            0,
            "coklu chunk'ta hata olustugunda ilk chunk satirlari dahil hicbir sey kalmamali"
        );
    }

    #[tokio::test]
    async fn hrana_wire_commits_in_separate_request_after_verifying_all_statements() {
        let exchange = MockHranaV2Exchange::new(
            "CREATE TABLE tx_probe (id TEXT PRIMARY KEY NOT NULL, label TEXT NOT NULL);",
        );
        let creds = SyncCredentials {
            database_url: "libsql://vmarket-test.turso.io".to_string(),
            auth_token: "test-token".to_string(),
        };

        let stmts = vec![
            PipelineStatement::new(
                "INSERT INTO tx_probe (id, label) VALUES (?, ?)",
                vec![arg_text("ok-1"), arg_text("bir")],
            ),
            PipelineStatement::new(
                "INSERT INTO tx_probe (id, label) VALUES (?, ?)",
                vec![arg_text("ok-2"), arg_text("iki")],
            ),
        ];

        let results =
            execute_transaction_via(&exchange, &creds, &stmts, false, CancellationToken::new())
                .await
                .expect("basarili transaction commit edilmeli");
        assert_eq!(results.len(), 2);
        assert_eq!(exchange.row_count("tx_probe"), 2);

        let log = exchange.requests();
        assert!(
            log.len() >= 3,
            "BEGIN, veri komutlari ve COMMIT ayri isteklerde olmali: {log:?}"
        );
        assert_eq!(
            log.first(),
            Some(&vec!["BEGIN IMMEDIATE".to_string()]),
            "BEGIN IMMEDIATE veri komutlarindan once ayri istekte dogrulanmali"
        );
        let last_req = log.last().expect("son istek mevcut olmali");
        assert_eq!(
            last_req,
            &vec!["COMMIT".to_string(), "close".to_string()],
            "COMMIT yalnizca tum komutlar dogrulandiktan sonra ayri istekte gonderilmeli"
        );
        for earlier in &log[..log.len() - 1] {
            assert!(
                !earlier.iter().any(|sql| sql == "COMMIT"),
                "COMMIT onceki veri isteklerinin icinde yer almamali: {log:?}"
            );
        }
    }

    #[tokio::test]
    #[ignore = "Gercek Turso test veritabani icin VMARKET_TURSO_TEST_URL ve VMARKET_TURSO_TEST_TOKEN gerektirir"]
    async fn turso_live_mid_transaction_error_leaves_zero_rows_on_remote() {
        let database_url = std::env::var("VMARKET_TURSO_TEST_URL")
            .expect("VMARKET_TURSO_TEST_URL ortam degiskeni tanimli olmali");
        let auth_token = std::env::var("VMARKET_TURSO_TEST_TOKEN")
            .expect("VMARKET_TURSO_TEST_TOKEN ortam degiskeni tanimli olmali");

        let transport = TursoHttpTransport::new().expect("http transport");
        let creds = SyncCredentials {
            database_url,
            auth_token,
        };

        let table = format!(
            "_vmarket_tx_rollback_test_{}",
            ulid::Ulid::new().to_string().to_lowercase()
        );

        transport
            .execute_pipeline(
                &creds,
                &[PipelineStatement::new(
                    &format!(
                        "CREATE TABLE {table} (id TEXT PRIMARY KEY NOT NULL, label TEXT NOT NULL)"
                    ),
                    vec![],
                )],
                CancellationToken::new(),
            )
            .await
            .expect("test tablosu olusturulamadi");

        let tx_result = transport
            .execute_transaction(
                &creds,
                &[
                    PipelineStatement::new(
                        &format!("INSERT INTO {table} (id, label) VALUES (?, ?)"),
                        vec![arg_text("live-1"), arg_text("before-error")],
                    ),
                    PipelineStatement::new(
                        &format!("INSERT INTO {table} (id, label) VALUES (?, ?)"),
                        vec![arg_text("live-2"), json!({ "type": "null" })],
                    ),
                    PipelineStatement::new(
                        &format!("INSERT INTO {table} (id, label) VALUES (?, ?)"),
                        vec![arg_text("live-3"), arg_text("after-error")],
                    ),
                ],
                false,
                CancellationToken::new(),
            )
            .await;

        let count_after_fail_res = transport
            .execute_pipeline(
                &creds,
                &[PipelineStatement::new(
                    &format!("SELECT COUNT(*) FROM {table}"),
                    vec![],
                )],
                CancellationToken::new(),
            )
            .await;

        let ok_tx_result = transport
            .execute_transaction(
                &creds,
                &[
                    PipelineStatement::new(
                        &format!("INSERT INTO {table} (id, label) VALUES (?, ?)"),
                        vec![arg_text("live-ok-1"), arg_text("committed-1")],
                    ),
                    PipelineStatement::new(
                        &format!("INSERT INTO {table} (id, label) VALUES (?, ?)"),
                        vec![arg_text("live-ok-2"), arg_text("committed-2")],
                    ),
                ],
                false,
                CancellationToken::new(),
            )
            .await;

        let count_after_ok_res = transport
            .execute_pipeline(
                &creds,
                &[PipelineStatement::new(
                    &format!("SELECT COUNT(*) FROM {table}"),
                    vec![],
                )],
                CancellationToken::new(),
            )
            .await;

        let _ = transport
            .execute_pipeline(
                &creds,
                &[PipelineStatement::new(
                    &format!("DROP TABLE IF EXISTS {table}"),
                    vec![],
                )],
                CancellationToken::new(),
            )
            .await;

        let err = tx_result.expect_err("ortadaki NOT NULL hatasi transaction'i dusurmeli");
        assert_eq!(err.code, ErrorCode::SyncDeferred);

        let fail_rows = count_after_fail_res.expect("count sorgusu basarili olmali");
        let count_after_fail = fail_rows
            .first()
            .and_then(|r| r.rows.first())
            .and_then(|row| parse_cell_i64(row.first()))
            .expect("count degeri okunmali");
        assert_eq!(
            count_after_fail, 0,
            "gercek Turso test veritabaninda ortada hata veren transaction hicbir satir birakmamali"
        );

        let ok_rows = ok_tx_result.expect("basarili transaction ayri COMMIT istegiyle tamamlanmali");
        assert_eq!(ok_rows.len(), 2);

        let ok_count_rows = count_after_ok_res.expect("commit sonrasi count sorgusu basarili olmali");
        let count_after_ok = ok_count_rows
            .first()
            .and_then(|r| r.rows.first())
            .and_then(|row| parse_cell_i64(row.first()))
            .expect("commit sonrasi count degeri okunmali");
        assert_eq!(
            count_after_ok, 2,
            "gercek Turso test veritabaninda ayri COMMIT istegi 2 satiri kalici kaydetmeli"
        );
    }

    #[tokio::test]
    async fn backdated_price_history_syncs_after_prior_push_without_resyncing_clean_rows() {
        let dir_a = tempdir().expect("dir a");
        let dir_b = tempdir().expect("dir b");
        let repo_a = Arc::new(SqliteRepository::open_in_memory().expect("db a"));
        let repo_b = Arc::new(SqliteRepository::open_in_memory().expect("db b"));
        let remote = Arc::new(InMemoryRemoteTransport::new());

        let svc_a = configured_service(repo_a.clone(), dir_a.path(), remote.clone()).await;
        let svc_b = configured_service(repo_b.clone(), dir_b.path(), remote.clone()).await;

        let now = Utc::now();
        let t_init = (now - chrono::Duration::days(3)).to_rfc3339_opts(SecondsFormat::Secs, true);
        let t_backdated_new =
            (now - chrono::Duration::days(2)).to_rfc3339_opts(SecondsFormat::Secs, true);
        let t_backdated_touch =
            (now - chrono::Duration::days(1)).to_rfc3339_opts(SecondsFormat::Secs, true);

        repo_a
            .upsert_location_profile(LocationProfile {
                id: "loc-ph".to_string(),
                label: "Trabzon / Of".to_string(),
                city: "Trabzon".to_string(),
                district: "Of".to_string(),
                latitude: 40.94,
                longitude: 40.26,
                radius_km: 5.0,
                is_active: true,
                created_at: t_init.clone(),
                updated_at: t_init.clone(),
            })
            .await
            .expect("profile");
        repo_a
            .upsert_stores(&[Store {
                id: "bim-ph".to_string(),
                chain: MarketChain::Bim,
                branch_name: "BİM Of".to_string(),
                address: None,
                latitude: None,
                longitude: None,
                location_profile_id: Some("loc-ph".to_string()),
                source_adapter: "marketfiyati".to_string(),
                updated_at: t_init.clone(),
            }])
            .await
            .expect("store");
        repo_a
            .upsert_products(&[Product {
                product_key: "p-backdated".to_string(),
                barcode: None,
                title: "Teksüt Kaşar Peyniri 700 g".to_string(),
                brand: Some("Teksüt".to_string()),
                canonical_name: fold_turkish_ascii("Teksüt Kaşar Peyniri 700 g"),
                canonical_category: Some("Peynir".to_string()),
                unit_type: UnitType::Gram,
                net_quantity: Some(700.0),
                pack_count: 1,
                image_url: None,
                source_adapter: "marketfiyati".to_string(),
                first_seen_at: t_init.clone(),
                updated_at: t_init.clone(),
            }])
            .await
            .expect("product");
        repo_a
            .record_price_observations(&[PriceObservation {
                product_key: "p-backdated".to_string(),
                store_id: "bim-ph".to_string(),
                chain: MarketChain::Bim,
                price_try: 419.0,
                unit_price_try: Some(598.57),
                unit_price_basis: Some(UnitPriceBasis::Kg),
                is_discounted: false,
                observed_at: t_init.clone(),
                source_adapter: "marketfiyati".to_string(),
            }])
            .await
            .expect("initial price");

        // 1. Ilk sync: Cihaz A -> Turso -> Cihaz B
        let a_sync_1 = svc_a
            .sync_now(CancellationToken::new())
            .await
            .expect("a sync 1");
        assert!(a_sync_1.pushed_rows >= 1);
        svc_b
            .sync_now(CancellationToken::new())
            .await
            .expect("b sync 1");

        let b_hist_1 = repo_b
            .get_price_history("p-backdated", 30)
            .await
            .expect("b hist 1");
        assert_eq!(b_hist_1.len(), 1);
        assert!((b_hist_1[0].price_try - 419.0).abs() < 0.01);

        // 2. Degisiklik yokken tekrarli sync: temiz kayitlar tekrar push edilmemeli
        let a_state_1 = repo_a.get_sync_state().await.expect("a state 1");
        let a_idle_delta = repo_a
            .collect_sync_changes_since(a_state_1.last_pushed_at.as_deref())
            .await
            .expect("a idle delta");
        assert!(
            a_idle_delta.price_history.is_empty(),
            "temiz price_history satirlari tekrarli sync'te yeniden toplanmamali"
        );
        let a_sync_idle = svc_a
            .sync_now(CancellationToken::new())
            .await
            .expect("a idle sync");
        assert_eq!(
            a_sync_idle.pushed_rows, 0,
            "degisiklik yokken tekrarli sync hic satir gondermemeli"
        );

        // 3. last_pushed_at'ten 2 gun ONCE tarihli yeni fiyat kaydi (or. marketfiyati index_time)
        repo_a
            .record_price_observations(&[PriceObservation {
                product_key: "p-backdated".to_string(),
                store_id: "bim-ph".to_string(),
                chain: MarketChain::Bim,
                price_try: 399.0,
                unit_price_try: Some(570.0),
                unit_price_basis: Some(UnitPriceBasis::Kg),
                is_discounted: true,
                observed_at: t_backdated_new.clone(),
                source_adapter: "marketfiyati".to_string(),
            }])
            .await
            .expect("backdated new price");

        // Yalnizca yeni 1 dirty satir toplanmali (eski 419.0 satiri tekrar gitmemeli)
        let a_state_2 = repo_a.get_sync_state().await.expect("a state 2");
        let a_backdated_delta = repo_a
            .collect_sync_changes_since(a_state_2.last_pushed_at.as_deref())
            .await
            .expect("a backdated delta");
        assert_eq!(
            a_backdated_delta.price_history.len(),
            1,
            "yalnizca yeni eski-tarihli dirty satir push edilmeli"
        );
        assert!((a_backdated_delta.price_history[0].price_try - 399.0).abs() < 0.01);

        svc_a
            .sync_now(CancellationToken::new())
            .await
            .expect("a sync backdated new");
        svc_b
            .sync_now(CancellationToken::new())
            .await
            .expect("b sync backdated new");

        let b_hist_2 = repo_b
            .get_price_history("p-backdated", 30)
            .await
            .expect("b hist 2");
        assert_eq!(
            b_hist_2.len(),
            2,
            "eski tarihli yeni fiyat kaydi Cihaz B'ye eksiksiz ulasmali"
        );
        assert!((b_hist_2[1].price_try - 399.0).abs() < 0.01);
        assert!(b_hist_2[1].is_discounted);

        // 4. last_pushed_at'ten 1 gun ONCE tarihli ayni fiyat guncellemesi (touch + is_discounted degisimi)
        repo_a
            .record_price_observations(&[PriceObservation {
                product_key: "p-backdated".to_string(),
                store_id: "bim-ph".to_string(),
                chain: MarketChain::Bim,
                price_try: 399.0,
                unit_price_try: Some(570.0),
                unit_price_basis: Some(UnitPriceBasis::Kg),
                is_discounted: false,
                observed_at: t_backdated_touch.clone(),
                source_adapter: "marketfiyati".to_string(),
            }])
            .await
            .expect("backdated touch");

        svc_a
            .sync_now(CancellationToken::new())
            .await
            .expect("a sync backdated touch");
        svc_b
            .sync_now(CancellationToken::new())
            .await
            .expect("b sync backdated touch");

        let b_hist_3 = repo_b
            .get_price_history("p-backdated", 30)
            .await
            .expect("b hist 3");
        assert_eq!(b_hist_3.len(), 2);
        assert_eq!(b_hist_3[1].last_seen_at, t_backdated_touch);
        assert!(
            !b_hist_3[1].is_discounted,
            "eski tarihli touch guncellemesi last_seen_at ve is_discounted degisimini Cihaz B'ye iletmeli"
        );

        // 5. Sonrasinda hem Cihaz A hem Cihaz B (uzaktan cektigi satirlari geri yansitmadan) 0 satir gondermeli
        let a_final = svc_a
            .sync_now(CancellationToken::new())
            .await
            .expect("a final sync");
        let b_final = svc_b
            .sync_now(CancellationToken::new())
            .await
            .expect("b final sync");
        assert_eq!(a_final.pushed_rows, 0);
        assert_eq!(b_final.pushed_rows, 0);
    }
}
