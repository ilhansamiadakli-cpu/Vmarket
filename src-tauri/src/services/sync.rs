use crate::domain::models::{
    BasketItem, LocationProfile, MarketChain, OptimizerSettings, PriceHistoryPoint, Product, Store,
    SyncChangeSet, SyncConfigInput, SyncReport, SyncStateRecord, SyncStatus, SyncTombstone,
    TopQueryItem, UnitPriceBasis, UnitType,
};
use crate::error::{AppError, ErrorCode};
use crate::storage::StorageRepository;
use async_trait::async_trait;
use chrono::{SecondsFormat, Utc};
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const SYNC_CONNECT_TIMEOUT_SECS: u64 = 3;
const SYNC_REQUEST_TIMEOUT_SECS: u64 = 6;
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
            let mut requests: Vec<Value> = chunk.iter().map(|s| s.to_request_json()).collect();
            requests.push(json!({ "type": "close" }));
            let body = json!({ "requests": requests });

            let response = tokio::select! {
                _ = cancel.cancelled() => {
                    return Err(AppError::new(
                        ErrorCode::SyncDeferred,
                        "Senkronizasyon istegi iptal edildi",
                        true,
                    ).with_source(SYNC_SOURCE_ID));
                }
                res = self.client
                    .post(&endpoint)
                    .header(CONTENT_TYPE, "application/json")
                    .header(AUTHORIZATION, &auth_header)
                    .json(&body)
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

            let json_body: Value = tokio::select! {
                _ = cancel.cancelled() => {
                    return Err(AppError::new(
                        ErrorCode::SyncDeferred,
                        "Senkronizasyon yaniti iptal edildi",
                        true,
                    ).with_source(SYNC_SOURCE_ID));
                }
                res = response.json() => {
                    res.map_err(|_| {
                        AppError::new(
                            ErrorCode::SyncDeferred,
                            "Turso yaniti cozumlenemedi",
                            true,
                        )
                        .with_source(SYNC_SOURCE_ID)
                    })?
                }
            };

            let Some(results) = json_body.get("results").and_then(Value::as_array) else {
                return Err(AppError::new(
                    ErrorCode::SyncDeferred,
                    "Turso yanitinda results alani bulunamadi",
                    true,
                )
                .with_source(SYNC_SOURCE_ID));
            };

            for res in results.iter().take(chunk.len()) {
                let rtype = res.get("type").and_then(Value::as_str).unwrap_or("");
                if rtype == "error" {
                    let raw_err = res
                        .get("error")
                        .and_then(|e| e.get("message"))
                        .and_then(Value::as_str)
                        .unwrap_or("Uzak veritabani sorgu hatasi");
                    let safe_err = redact_token_if_present(raw_err, &creds.auth_token);
                    tracing::warn!(error = %safe_err, "SYNC_DEFERRED: Turso pipeline sorgusu hata dondu");
                    return Err(AppError::new(
                        ErrorCode::SyncDeferred,
                        "Uzak veritabani senkronizasyonu ertelendi",
                        true,
                    )
                    .with_source(SYNC_SOURCE_ID));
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
                out.push(PipelineQueryResult { rows });
            }
        }

        Ok(out)
    }
}

fn remote_schema_statements() -> Vec<PipelineStatement> {
    vec![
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
                updated_at TEXT NOT NULL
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
                updated_at TEXT NOT NULL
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
                updated_at TEXT NOT NULL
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
                updated_at TEXT NOT NULL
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
                last_interacted_at TEXT NOT NULL
            )",
            vec![],
        ),
        PipelineStatement::new(
            "CREATE TABLE IF NOT EXISTS optimizer_settings (
                id TEXT PRIMARY KEY,
                max_stores INTEGER NOT NULL DEFAULT 2,
                min_savings_try REAL NOT NULL DEFAULT 50.0,
                updated_at TEXT NOT NULL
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
                source_adapter TEXT NOT NULL
            )",
            vec![],
        ),
        PipelineStatement::new(
            "CREATE TABLE IF NOT EXISTS sync_tombstones (
                entity_type TEXT NOT NULL,
                entity_id TEXT NOT NULL,
                deleted_at TEXT NOT NULL,
                PRIMARY KEY (entity_type, entity_id)
            )",
            vec![],
        ),
    ]
}

fn build_push_statements(changes: &SyncChangeSet) -> Vec<PipelineStatement> {
    let mut stmts = Vec::new();

    for p in &changes.products {
        stmts.push(PipelineStatement::new(
            "INSERT INTO products (
                product_key, barcode, title, brand, canonical_name, canonical_category,
                unit_type, net_quantity, pack_count, image_url, source_adapter,
                first_seen_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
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
                 updated_at = excluded.updated_at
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

    for s in &changes.stores {
        stmts.push(PipelineStatement::new(
            "INSERT INTO stores (
                id, chain, branch_name, address, latitude, longitude,
                location_profile_id, source_adapter, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(id) DO UPDATE SET
                 chain = excluded.chain,
                 branch_name = excluded.branch_name,
                 address = COALESCE(excluded.address, stores.address),
                 latitude = COALESCE(excluded.latitude, stores.latitude),
                 longitude = COALESCE(excluded.longitude, stores.longitude),
                 location_profile_id = COALESCE(excluded.location_profile_id, stores.location_profile_id),
                 source_adapter = excluded.source_adapter,
                 updated_at = excluded.updated_at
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

    for lp in &changes.location_profiles {
        stmts.push(PipelineStatement::new(
            "INSERT INTO location_profiles (
                id, label, city, district, latitude, longitude, radius_km,
                is_active, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(id) DO UPDATE SET
                 label = excluded.label,
                 city = excluded.city,
                 district = excluded.district,
                 latitude = excluded.latitude,
                 longitude = excluded.longitude,
                 radius_km = excluded.radius_km,
                 is_active = excluded.is_active,
                 updated_at = excluded.updated_at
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

    for bi in &changes.basket_items {
        stmts.push(PipelineStatement::new(
            "INSERT INTO basket_items (
                id, product_key, quantity, note, is_checked, sort_order, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET
                 product_key = excluded.product_key,
                 quantity = excluded.quantity,
                 note = excluded.note,
                 is_checked = excluded.is_checked,
                 sort_order = excluded.sort_order,
                 updated_at = excluded.updated_at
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
                    search_count, view_count, is_pinned, last_interacted_at
                 ) VALUES (?1, ?2, ?3, 0, ?4, ?5, ?6)
                 ON CONFLICT(normalized_query) DO UPDATE SET
                     display_label = CASE WHEN excluded.last_interacted_at >= top_queries.last_interacted_at
                         THEN excluded.display_label ELSE top_queries.display_label END,
                     canonical_product_key = COALESCE(excluded.canonical_product_key, top_queries.canonical_product_key),
                     view_count = MAX(top_queries.view_count, excluded.view_count),
                     is_pinned = CASE WHEN excluded.last_interacted_at >= top_queries.last_interacted_at
                         THEN excluded.is_pinned ELSE top_queries.is_pinned END,
                     last_interacted_at = MAX(top_queries.last_interacted_at, excluded.last_interacted_at)",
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
            "INSERT INTO optimizer_settings (id, max_stores, min_savings_try, updated_at)
             VALUES ('default', ?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET
                 max_stores = excluded.max_stores,
                 min_savings_try = excluded.min_savings_try,
                 updated_at = excluded.updated_at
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
                observed_at, last_seen_at, source_adapter
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(id) DO UPDATE SET
                 last_seen_at = MAX(price_history.last_seen_at, excluded.last_seen_at)",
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

    for t in &changes.tombstones {
        stmts.push(PipelineStatement::new(
            "INSERT INTO sync_tombstones (entity_type, entity_id, deleted_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(entity_type, entity_id) DO UPDATE SET
                 deleted_at = MAX(sync_tombstones.deleted_at, excluded.deleted_at)",
            vec![
                arg_text(&t.entity_type),
                arg_text(&t.entity_id),
                arg_text(&t.deleted_at),
            ],
        ));
    }

    stmts
}

fn build_pull_statements(since_iso: &str) -> Vec<PipelineStatement> {
    let since = arg_text(since_iso);
    vec![
        PipelineStatement::new(
            "SELECT product_key, barcode, title, brand, canonical_name, canonical_category,
                    unit_type, net_quantity, pack_count, image_url, source_adapter,
                    first_seen_at, updated_at
             FROM products WHERE ?1 = '' OR updated_at >= ?1",
            vec![since.clone()],
        ),
        PipelineStatement::new(
            "SELECT id, chain, branch_name, address, latitude, longitude,
                    location_profile_id, source_adapter, updated_at
             FROM stores WHERE ?1 = '' OR updated_at >= ?1",
            vec![since.clone()],
        ),
        PipelineStatement::new(
            "SELECT id, label, city, district, latitude, longitude, radius_km,
                    is_active, created_at, updated_at
             FROM location_profiles WHERE ?1 = '' OR updated_at >= ?1",
            vec![since.clone()],
        ),
        PipelineStatement::new(
            "SELECT id, product_key, quantity, note, is_checked, sort_order, created_at, updated_at
             FROM basket_items WHERE ?1 = '' OR updated_at >= ?1",
            vec![since.clone()],
        ),
        PipelineStatement::new(
            "SELECT normalized_query, display_label, canonical_product_key,
                    search_count, view_count, is_pinned, last_interacted_at
             FROM top_queries
             WHERE canonical_product_key IS NOT NULL AND view_count > 0
               AND (?1 = '' OR last_interacted_at >= ?1)",
            vec![since.clone()],
        ),
        PipelineStatement::new(
            "SELECT max_stores, min_savings_try, updated_at
             FROM optimizer_settings WHERE id = 'default' AND (?1 = '' OR updated_at >= ?1)",
            vec![since.clone()],
        ),
        PipelineStatement::new(
            "SELECT id, product_key, store_id, chain, price_try,
                    unit_price_try, unit_price_basis, is_discounted,
                    observed_at, last_seen_at, source_adapter
             FROM price_history
             WHERE ?1 = '' OR last_seen_at >= ?1 OR observed_at >= ?1",
            vec![since.clone()],
        ),
        PipelineStatement::new(
            "SELECT entity_type, entity_id, deleted_at
             FROM sync_tombstones WHERE ?1 = '' OR deleted_at >= ?1",
            vec![since],
        ),
    ]
}

fn decode_pull_results(results: &[PipelineQueryResult]) -> SyncChangeSet {
    let mut cs = SyncChangeSet::default();

    if let Some(res) = results.first() {
        for r in &res.rows {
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

    cs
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

        let result: Result<(usize, usize), AppError> = async {
            // 1. Uzak tablo semasini guvenli sekilde hazirla
            self.transport
                .execute_pipeline(&creds, &remote_schema_statements(), cancel.child_token())
                .await?;

            // 2. Yerel delta degisikliklerini gonder
            let local_changes = self
                .repo
                .collect_sync_changes_since(state.last_pushed_at.as_deref())
                .await?;
            let pushed_rows = local_changes.total_rows();
            let push_stmts = build_push_statements(&local_changes);
            if !push_stmts.is_empty() {
                self.transport
                    .execute_pipeline(&creds, &push_stmts, cancel.child_token())
                    .await?;
            }

            // 3. Uzak delta degisikliklerini cek ve uygula
            let pull_since = state.last_pulled_at.as_deref().unwrap_or("");
            let pull_stmts = build_pull_statements(pull_since);
            let pull_results = self
                .transport
                .execute_pipeline(&creds, &pull_stmts, cancel.child_token())
                .await?;
            let remote_changes = decode_pull_results(&pull_results);
            let pulled_rows = self.repo.apply_remote_sync_changes(&remote_changes).await?;

            Ok((pushed_rows, pulled_rows))
        }
        .await;

        match result {
            Ok((pushed_rows, pulled_rows)) => {
                state.last_pushed_at = Some(now_iso.clone());
                state.last_pulled_at = Some(now_iso.clone());
                state.last_synced_at = Some(now_iso.clone());
                state.last_error_code = None;
                state.last_error_message = None;
                self.repo.put_sync_state(&state).await?;
                Ok(SyncReport {
                    pushed_rows,
                    pulled_rows,
                    synced_at: now_iso,
                    status: build_status(Some(&creds), &state),
                })
            }
            Err(err) => {
                let safe_msg = redact_token_if_present(&err.message, &creds.auth_token);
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
    use std::sync::Mutex;
    use tempfile::tempdir;

    struct InMemoryRemoteTransport {
        remote_db: Arc<SqliteRepository>,
        fail_with_token_leak: Mutex<Option<String>>,
    }

    impl InMemoryRemoteTransport {
        fn new() -> Self {
            Self {
                remote_db: Arc::new(SqliteRepository::open_in_memory().expect("remote db")),
                fail_with_token_leak: Mutex::new(None),
            }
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
            // Testte remote_db uzerinden dogrudan SyncChangeSet tasimasi yerine
            // push/pull ifadelerini dogrudan calistirmak icin basit kontrol:
            // remote_schema_statements bos args ve CREATE TABLE ile baslar.
            let mut results = Vec::with_capacity(statements.len());
            for stmt in statements {
                if stmt.sql.trim_start().starts_with("SELECT") {
                    let since = stmt
                        .args
                        .first()
                        .and_then(|v| v.get("value"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let changes = self
                        .remote_db
                        .collect_sync_changes_since(if since.is_empty() { None } else { Some(since) })
                        .await?;
                    let rows = encode_select_rows(&stmt.sql, &changes);
                    results.push(PipelineQueryResult { rows });
                } else {
                    results.push(PipelineQueryResult { rows: Vec::new() });
                }
            }
            Ok(results)
        }
    }

    fn val_text(s: &str) -> Value {
        json!({ "type": "text", "value": s })
    }
    fn val_opt_text(s: &Option<String>) -> Value {
        match s {
            Some(v) => val_text(v),
            None => json!({ "type": "null" }),
        }
    }
    fn val_int(v: i64) -> Value {
        json!({ "type": "integer", "value": v.to_string() })
    }
    fn val_float(v: f64) -> Value {
        json!({ "type": "float", "value": v })
    }
    fn val_opt_float(v: Option<f64>) -> Value {
        match v {
            Some(f) => val_float(f),
            None => json!({ "type": "null" }),
        }
    }

    fn encode_select_rows(sql: &str, cs: &SyncChangeSet) -> Vec<Vec<Value>> {
        if sql.contains("FROM products") {
            cs.products
                .iter()
                .map(|p| {
                    vec![
                        val_text(&p.product_key),
                        val_opt_text(&p.barcode),
                        val_text(&p.title),
                        val_opt_text(&p.brand),
                        val_text(&p.canonical_name),
                        val_opt_text(&p.canonical_category),
                        val_text(p.unit_type.as_db_str()),
                        val_opt_float(p.net_quantity),
                        val_int(i64::from(p.pack_count)),
                        val_opt_text(&p.image_url),
                        val_text(&p.source_adapter),
                        val_text(&p.first_seen_at),
                        val_text(&p.updated_at),
                    ]
                })
                .collect()
        } else if sql.contains("FROM stores") {
            cs.stores
                .iter()
                .map(|s| {
                    vec![
                        val_text(&s.id),
                        val_text(s.chain.as_db_str()),
                        val_text(&s.branch_name),
                        val_opt_text(&s.address),
                        val_opt_float(s.latitude),
                        val_opt_float(s.longitude),
                        val_opt_text(&s.location_profile_id),
                        val_text(&s.source_adapter),
                        val_text(&s.updated_at),
                    ]
                })
                .collect()
        } else if sql.contains("FROM location_profiles") {
            cs.location_profiles
                .iter()
                .map(|lp| {
                    vec![
                        val_text(&lp.id),
                        val_text(&lp.label),
                        val_text(&lp.city),
                        val_text(&lp.district),
                        val_float(lp.latitude),
                        val_float(lp.longitude),
                        val_float(lp.radius_km),
                        val_int(if lp.is_active { 1 } else { 0 }),
                        val_text(&lp.created_at),
                        val_text(&lp.updated_at),
                    ]
                })
                .collect()
        } else if sql.contains("FROM basket_items") {
            cs.basket_items
                .iter()
                .map(|bi| {
                    vec![
                        val_text(&bi.id),
                        val_text(&bi.product_key),
                        val_int(i64::from(bi.quantity)),
                        val_opt_text(&bi.note),
                        val_int(if bi.is_checked { 1 } else { 0 }),
                        val_int(bi.sort_order),
                        val_text(&bi.created_at),
                        val_text(&bi.updated_at),
                    ]
                })
                .collect()
        } else if sql.contains("FROM top_queries") {
            cs.top_queries
                .iter()
                .map(|tq| {
                    vec![
                        val_text(&tq.normalized_query),
                        val_text(&tq.display_label),
                        val_opt_text(&tq.canonical_product_key),
                        val_int(tq.search_count as i64),
                        val_int(tq.view_count as i64),
                        val_int(if tq.is_pinned { 1 } else { 0 }),
                        val_text(&tq.last_interacted_at),
                    ]
                })
                .collect()
        } else if sql.contains("FROM optimizer_settings") {
            cs.optimizer_settings
                .iter()
                .map(|o| {
                    vec![
                        val_int(i64::from(o.max_stores)),
                        val_float(o.min_savings_try),
                        val_text(&o.updated_at),
                    ]
                })
                .collect()
        } else if sql.contains("FROM price_history") {
            cs.price_history
                .iter()
                .map(|ph| {
                    vec![
                        val_text(&ph.id),
                        val_text(&ph.product_key),
                        val_text(&ph.store_id),
                        val_text(ph.chain.as_db_str()),
                        val_float(ph.price_try),
                        val_opt_float(ph.unit_price_try),
                        val_opt_text(&ph.unit_price_basis.map(|b| b.as_db_str().to_string())),
                        val_int(if ph.is_discounted { 1 } else { 0 }),
                        val_text(&ph.observed_at),
                        val_text(&ph.last_seen_at),
                        val_text(&ph.source_adapter),
                    ]
                })
                .collect()
        } else if sql.contains("FROM sync_tombstones") {
            cs.tombstones
                .iter()
                .map(|t| {
                    vec![
                        val_text(&t.entity_type),
                        val_text(&t.entity_id),
                        val_text(&t.deleted_at),
                    ]
                })
                .collect()
        } else {
            Vec::new()
        }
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
}
