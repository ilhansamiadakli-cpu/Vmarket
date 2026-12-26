use crate::adapters::{
    AdapterSearchBatch, MarketSourceAdapter, ADAPTER_CONNECT_TIMEOUT_SECS,
    ADAPTER_REQUEST_TIMEOUT_SECS,
};
use crate::domain::models::{
    LocationProfile, MarketChain, PriceObservation, Product, Store,
};
use crate::domain::normalizer::{compute_unit_price, fold_turkish_ascii, parse_quantity};
use crate::error::{AppError, ErrorCode};
use async_trait::async_trait;
use chrono::{FixedOffset, NaiveDateTime, SecondsFormat, TimeZone, Utc};
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, CONTENT_TYPE, ORIGIN, REFERER, USER_AGENT};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{HashMap, HashSet};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

pub const MARKETFIYATI_SOURCE_ID: &str = "marketfiyati";
const BASE_URL: &str = "https://api.marketfiyati.org.tr/api/v2";
const BROWSER_USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Clone)]
pub struct MarketFiyatiAdapter {
    client: Client,
    base_url: String,
}

impl MarketFiyatiAdapter {
    pub fn new() -> Result<Self, AppError> {
        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        headers.insert(
            ORIGIN,
            HeaderValue::from_static("https://marketfiyati.org.tr"),
        );
        headers.insert(
            REFERER,
            HeaderValue::from_static("https://marketfiyati.org.tr/"),
        );
        headers.insert(USER_AGENT, HeaderValue::from_static(BROWSER_USER_AGENT));

        let client = Client::builder()
            .connect_timeout(Duration::from_secs(ADAPTER_CONNECT_TIMEOUT_SECS))
            .timeout(Duration::from_secs(ADAPTER_REQUEST_TIMEOUT_SECS))
            .default_headers(headers)
            .build()
            .map_err(|err| {
                AppError::new(
                    ErrorCode::NetOffline,
                    format!("HTTP istemcisi olusturulamadi: {err}"),
                    false,
                )
                .with_source(MARKETFIYATI_SOURCE_ID)
            })?;

        Ok(Self {
            client,
            base_url: BASE_URL.to_string(),
        })
    }

    #[cfg(test)]
    pub fn with_base_url(base_url: impl Into<String>) -> Result<Self, AppError> {
        let mut adapter = Self::new()?;
        adapter.base_url = base_url.into();
        Ok(adapter)
    }
}

#[derive(Serialize)]
struct NearestRequest {
    latitude: f64,
    longitude: f64,
    distance: f64,
}

#[derive(Serialize)]
struct SearchRequest<'a> {
    keywords: &'a str,
    pages: u32,
    size: u32,
    depots: &'a [String],
}

#[derive(Debug, Deserialize)]
struct RawNearestLocation {
    lat: Option<f64>,
    lon: Option<f64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawNearestStore {
    id: Option<String>,
    seller_name: Option<String>,
    market_name: Option<String>,
    location: Option<RawNearestLocation>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawSearchEnvelope {
    #[allow(dead_code)]
    number_of_found: Option<u64>,
    content: Option<Vec<serde_json::Value>>,
}

#[derive(Debug, Deserialize)]
struct RawSearchItem {
    id: Option<String>,
    title: Option<String>,
    brand: Option<String>,
    #[serde(rename = "imageUrl")]
    image_url: Option<String>,
    #[serde(rename = "refinedVolumeOrWeight")]
    refined_volume_or_weight: Option<String>,
    main_category: Option<String>,
    menu_category: Option<String>,
    #[serde(rename = "productDepotInfoList")]
    product_depot_info_list: Option<Vec<serde_json::Value>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawDepotInfo {
    depot_id: Option<String>,
    depot_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_flexible_f64")]
    price: Option<f64>,
    market_adi: Option<String>,
    longitude: Option<f64>,
    latitude: Option<f64>,
    index_time: Option<String>,
    discount: Option<bool>,
    #[allow(dead_code)]
    #[serde(default, deserialize_with = "deserialize_flexible_f64")]
    discountless_price: Option<f64>,
    #[allow(dead_code)]
    #[serde(default, deserialize_with = "deserialize_flexible_f64")]
    discount_ratio: Option<f64>,
}

fn deserialize_flexible_f64<'de, D>(deserializer: D) -> Result<Option<f64>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    let Some(val) = value else {
        return Ok(None);
    };

    match val {
        serde_json::Value::Number(num) => Ok(num.as_f64().filter(|v| v.is_finite())),
        serde_json::Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Ok(None);
            }
            // Turkce binlik/ondalik temizligi: "1.249,50" -> "1249.50", "249,50" -> "249.50"
            let normalized = if trimmed.contains(',') && trimmed.contains('.') {
                trimmed.replace('.', "").replace(',', ".")
            } else {
                trimmed.replace(',', ".")
            };
            Ok(normalized.parse::<f64>().ok().filter(|v| v.is_finite()))
        }
        serde_json::Value::Null => Ok(None),
        _ => Ok(None),
    }
}

fn normalize_branch_name(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn now_utc_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// `"DD.MM.YYYY HH:MM"` bicimindeki `indexTime` degerini Turkiye saati (`UTC+3`) olarak parse edip
/// ISO-8601 UTC (`YYYY-MM-DDTHH:MM:SSZ`) string'ine cevirir. Parse edilemezse `fallback_now_utc` doner.
pub fn parse_index_time_tr_to_utc(raw: Option<&str>, fallback_now_utc: &str) -> String {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return fallback_now_utc.to_string();
    };

    let Ok(naive) = NaiveDateTime::parse_from_str(raw, "%d.%m.%Y %H:%M") else {
        tracing::warn!(index_time = raw, "indexTime parse edilemedi, mevcut UTC kullaniliyor");
        return fallback_now_utc.to_string();
    };

    let Some(tr_offset) = FixedOffset::east_opt(3 * 3600) else {
        return fallback_now_utc.to_string();
    };

    match tr_offset.from_local_datetime(&naive).single() {
        Some(dt) => dt.with_timezone(&Utc).to_rfc3339_opts(SecondsFormat::Secs, true),
        None => fallback_now_utc.to_string(),
    }
}

fn map_reqwest_error(err: reqwest::Error) -> AppError {
    if err.is_timeout() {
        AppError::new(
            ErrorCode::NetTimeout,
            "marketfiyati istegi zaman asimina ugradi",
            true,
        )
        .with_source(MARKETFIYATI_SOURCE_ID)
    } else if err.is_connect() {
        AppError::new(
            ErrorCode::NetOffline,
            "marketfiyati sunucusuna baglanilamadi",
            true,
        )
        .with_source(MARKETFIYATI_SOURCE_ID)
    } else {
        AppError::new(
            ErrorCode::NetOffline,
            format!("Ag hatasi: {err}"),
            true,
        )
        .with_source(MARKETFIYATI_SOURCE_ID)
    }
}

fn map_http_status(status: StatusCode) -> AppError {
    match status {
        StatusCode::TOO_MANY_REQUESTS | StatusCode::FORBIDDEN => AppError::new(
            ErrorCode::AdapterRateLimited,
            format!("marketfiyati istek sinirina ulasti (HTTP {})", status.as_u16()),
            true,
        )
        .with_source(MARKETFIYATI_SOURCE_ID),
        StatusCode::REQUEST_TIMEOUT | StatusCode::GATEWAY_TIMEOUT => AppError::new(
            ErrorCode::NetTimeout,
            format!("marketfiyati zaman asimi (HTTP {})", status.as_u16()),
            true,
        )
        .with_source(MARKETFIYATI_SOURCE_ID),
        _ => AppError::new(
            ErrorCode::AdapterSchemaDrift,
            format!("Beklenmeyen HTTP yaniti: {}", status.as_u16()),
            true,
        )
        .with_source(MARKETFIYATI_SOURCE_ID),
    }
}

pub fn parse_nearest_response(
    raw_json: &str,
    profile_id: &str,
    now_utc: &str,
) -> Result<Vec<Store>, AppError> {
    let rows: Vec<serde_json::Value> = serde_json::from_str(raw_json).map_err(|err| {
        AppError::new(
            ErrorCode::AdapterSchemaDrift,
            format!("nearest yaniti gecersiz JSON: {err}"),
            false,
        )
        .with_source(MARKETFIYATI_SOURCE_ID)
    })?;

    let mut stores = Vec::new();
    let mut seen_ids = HashSet::new();

    for row in rows {
        let parsed: RawNearestStore = match serde_json::from_value(row) {
            Ok(item) => item,
            Err(err) => {
                tracing::warn!(error = %err, "ADAPTER_SCHEMA_DRIFT: nearest sube satiri atlandi");
                continue;
            }
        };

        let Some(market_raw) = parsed.market_name.as_deref() else {
            continue;
        };
        let Some(chain) = MarketChain::from_marketfiyati_name(market_raw) else {
            // Hedef 4 zincir disi (tarim_kredi, carrefour, hakmar vb.)
            continue;
        };

        let Some(id) = parsed.id.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) else {
            tracing::warn!("ADAPTER_SCHEMA_DRIFT: nearest sube id eksik, satir atlandi");
            continue;
        };

        if !seen_ids.insert(id.clone()) {
            continue;
        }

        let branch_name = parsed
            .seller_name
            .as_deref()
            .map(normalize_branch_name)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("{} Sube", chain.display_name()));

        let (latitude, longitude) = match parsed.location {
            Some(loc) => (loc.lat, loc.lon),
            None => (None, None),
        };

        stores.push(Store {
            id,
            chain,
            branch_name,
            address: None,
            latitude,
            longitude,
            location_profile_id: Some(profile_id.to_string()),
            source_adapter: MARKETFIYATI_SOURCE_ID.to_string(),
            updated_at: now_utc.to_string(),
        });
    }

    if stores.is_empty() {
        return Err(AppError::new(
            ErrorCode::LocationNoBranch,
            "Secili konumda hedef 4 markete ait sube bulunamadi",
            false,
        )
        .with_source(MARKETFIYATI_SOURCE_ID));
    }

    Ok(stores)
}

pub fn parse_search_response(
    raw_json: &str,
    profile_id: &str,
    now_utc: &str,
) -> Result<AdapterSearchBatch, AppError> {
    let envelope: RawSearchEnvelope = serde_json::from_str(raw_json).map_err(|err| {
        AppError::new(
            ErrorCode::AdapterSchemaDrift,
            format!("search yaniti gecersiz JSON: {err}"),
            false,
        )
        .with_source(MARKETFIYATI_SOURCE_ID)
    })?;

    let Some(content) = envelope.content else {
        return Err(AppError::new(
            ErrorCode::AdapterSchemaDrift,
            "search yanitinda 'content' dizisi eksik",
            false,
        )
        .with_source(MARKETFIYATI_SOURCE_ID));
    };

    let mut batch = AdapterSearchBatch::default();
    let mut stores_by_id: HashMap<String, Store> = HashMap::new();
    let mut seen_products = HashSet::new();
    let mut skipped_rows = 0_usize;

    for raw_item in content {
        let item: RawSearchItem = match serde_json::from_value(raw_item) {
            Ok(it) => it,
            Err(err) => {
                skipped_rows += 1;
                tracing::warn!(error = %err, "ADAPTER_SCHEMA_DRIFT: bozuk urun satiri atlandi");
                continue;
            }
        };

        let Some(raw_id) = item.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            skipped_rows += 1;
            tracing::warn!("ADAPTER_SCHEMA_DRIFT: urun id eksik, satir atlandi");
            continue;
        };

        let Some(title) = item.title.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            skipped_rows += 1;
            tracing::warn!(product_id = raw_id, "ADAPTER_SCHEMA_DRIFT: urun basligi eksik, satir atlandi");
            continue;
        };

        let depots = item.product_depot_info_list.unwrap_or_default();
        if depots.is_empty() {
            continue;
        }

        let qty = parse_quantity(item.refined_volume_or_weight.as_deref(), title);
        let product_key = format!("src:{MARKETFIYATI_SOURCE_ID}:{raw_id}");
        let mut kept_any_offer = false;

        for raw_depot in depots {
            let depot: RawDepotInfo = match serde_json::from_value(raw_depot) {
                Ok(d) => d,
                Err(err) => {
                    skipped_rows += 1;
                    tracing::warn!(product_id = raw_id, error = %err, "ADAPTER_SCHEMA_DRIFT: bozuk sube teklifi atlandi");
                    continue;
                }
            };

            let Some(market_raw) = depot.market_adi.as_deref() else {
                continue;
            };
            let Some(chain) = MarketChain::from_marketfiyati_name(market_raw) else {
                continue;
            };

            let Some(store_id) = depot.depot_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
                skipped_rows += 1;
                tracing::warn!(product_id = raw_id, "ADAPTER_SCHEMA_DRIFT: depotId eksik, teklif atlandi");
                continue;
            };

            let Some(price_try) = depot.price.filter(|p| p.is_finite() && *p >= 0.0) else {
                skipped_rows += 1;
                tracing::warn!(product_id = raw_id, store_id, "ADAPTER_SCHEMA_DRIFT: gecersiz veya bos fiyat, teklif atlandi");
                continue;
            };

            let branch_name = depot
                .depot_name
                .as_deref()
                .map(normalize_branch_name)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("{} Sube", chain.display_name()));

            stores_by_id.entry(store_id.to_string()).or_insert_with(|| Store {
                id: store_id.to_string(),
                chain,
                branch_name,
                address: None,
                latitude: depot.latitude,
                longitude: depot.longitude,
                location_profile_id: Some(profile_id.to_string()),
                source_adapter: MARKETFIYATI_SOURCE_ID.to_string(),
                updated_at: now_utc.to_string(),
            });

            let (unit_price_try, unit_price_basis) = compute_unit_price(price_try, &qty);
            let observed_at = parse_index_time_tr_to_utc(depot.index_time.as_deref(), now_utc);

            batch.observations.push(PriceObservation {
                product_key: product_key.clone(),
                store_id: store_id.to_string(),
                chain,
                price_try,
                unit_price_try,
                unit_price_basis,
                is_discounted: depot.discount.unwrap_or(false),
                observed_at,
                source_adapter: MARKETFIYATI_SOURCE_ID.to_string(),
            });

            kept_any_offer = true;
        }

        if kept_any_offer && seen_products.insert(product_key.clone()) {
            let brand = item
                .brand
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let canonical_category = item
                .main_category
                .as_deref()
                .or(item.menu_category.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let image_url = item
                .image_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);

            batch.products.push(Product {
                product_key,
                barcode: None,
                title: title.to_string(),
                brand,
                canonical_name: fold_turkish_ascii(title),
                canonical_category,
                unit_type: qty.unit_type,
                net_quantity: qty.net_quantity,
                pack_count: qty.pack_count,
                image_url,
                source_adapter: MARKETFIYATI_SOURCE_ID.to_string(),
                first_seen_at: now_utc.to_string(),
                updated_at: now_utc.to_string(),
            });
        }
    }

    batch.stores = stores_by_id.into_values().collect();
    if skipped_rows > 0 {
        batch.warnings.push(
            AppError::new(
                ErrorCode::AdapterSchemaDrift,
                format!("{skipped_rows} eksik veya bozuk kayit atlandi"),
                false,
            )
            .with_source(MARKETFIYATI_SOURCE_ID),
        );
    }

    Ok(batch)
}

#[async_trait]
impl MarketSourceAdapter for MarketFiyatiAdapter {
    fn source_id(&self) -> &'static str {
        MARKETFIYATI_SOURCE_ID
    }

    async fn fetch_nearest_stores(
        &self,
        profile: &LocationProfile,
        cancel: CancellationToken,
    ) -> Result<Vec<Store>, AppError> {
        let url = format!("{}/nearest", self.base_url);
        let payload = NearestRequest {
            latitude: profile.latitude,
            longitude: profile.longitude,
            distance: profile.radius_km.max(1.0),
        };

        let response = tokio::select! {
            _ = cancel.cancelled() => {
                return Err(AppError::new(
                    ErrorCode::NetTimeout,
                    "Sorgu iptal edildi",
                    true,
                ).with_source(MARKETFIYATI_SOURCE_ID));
            }
            res = self.client.post(&url).json(&payload).send() => {
                res.map_err(map_reqwest_error)?
            }
        };

        let status = response.status();
        if !status.is_success() {
            return Err(map_http_status(status));
        }

        let body = tokio::select! {
            _ = cancel.cancelled() => {
                return Err(AppError::new(
                    ErrorCode::NetTimeout,
                    "Sorgu iptal edildi",
                    true,
                ).with_source(MARKETFIYATI_SOURCE_ID));
            }
            res = response.text() => res.map_err(map_reqwest_error)?
        };

        parse_nearest_response(&body, &profile.id, &now_utc_iso())
    }

    async fn search_by_depots(
        &self,
        query: &str,
        profile: &LocationProfile,
        depot_ids: &[String],
        cancel: CancellationToken,
    ) -> Result<AdapterSearchBatch, AppError> {
        if depot_ids.is_empty() {
            return Err(AppError::new(
                ErrorCode::LocationNoBranch,
                "Secili konumda arama yapilacak sube listesi bos",
                false,
            )
            .with_source(MARKETFIYATI_SOURCE_ID));
        }

        let url = format!("{}/search", self.base_url);
        let payload = SearchRequest {
            keywords: query,
            pages: 0,
            size: 24,
            depots: depot_ids,
        };

        let response = tokio::select! {
            _ = cancel.cancelled() => {
                return Err(AppError::new(
                    ErrorCode::NetTimeout,
                    "Arama iptal edildi",
                    true,
                ).with_source(MARKETFIYATI_SOURCE_ID));
            }
            res = self.client.post(&url).json(&payload).send() => {
                res.map_err(map_reqwest_error)?
            }
        };

        let status = response.status();
        if !status.is_success() {
            return Err(map_http_status(status));
        }

        let body = tokio::select! {
            _ = cancel.cancelled() => {
                return Err(AppError::new(
                    ErrorCode::NetTimeout,
                    "Arama iptal edildi",
                    true,
                ).with_source(MARKETFIYATI_SOURCE_ID));
            }
            res = response.text() => res.map_err(map_reqwest_error)?
        };

        parse_search_response(&body, &profile.id, &now_utc_iso())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE_VALID: &str = include_str!("../../tests/fixtures/marketfiyati/valid.json");
    const FIXTURE_NULL_FIELDS: &str =
        include_str!("../../tests/fixtures/marketfiyati/null_fields.json");
    const FIXTURE_MALFORMED: &str = include_str!("../../tests/fixtures/marketfiyati/malformed.json");
    const FIXTURE_EMPTY: &str = include_str!("../../tests/fixtures/marketfiyati/empty_stock.json");
    const FIXTURE_NEAREST: &str =
        include_str!("../../tests/fixtures/marketfiyati/nearest_valid.json");
    const FIXED_NOW: &str = "2026-12-26T19:00:00Z";

    #[test]
    fn converts_turkey_index_time_to_iso_utc_with_fallback() {
        assert_eq!(
            parse_index_time_tr_to_utc(Some("26.12.2026 08:23"), FIXED_NOW),
            "2026-12-26T05:23:00Z"
        );
        assert_eq!(
            parse_index_time_tr_to_utc(Some("bozuk tarih"), FIXED_NOW),
            FIXED_NOW
        );
        assert_eq!(parse_index_time_tr_to_utc(None, FIXED_NOW), FIXED_NOW);
    }

    #[test]
    fn parses_nearest_valid_fixture_and_filters_target_chains() {
        let stores = parse_nearest_response(FIXTURE_NEAREST, "prof-of", FIXED_NOW)
            .expect("nearest fixture gecmeli");
        // tarim_kredi elenmeli, sadece a101, bim, migros, sok kalmali
        assert_eq!(stores.len(), 5);
        assert!(stores
            .iter()
            .all(|s| matches!(
                s.chain,
                MarketChain::A101 | MarketChain::Bim | MarketChain::Sok | MarketChain::Migros
            )));
        assert!(stores.iter().any(|s| s.id == "migros-8617"));
        assert!(!stores.iter().any(|s| s.id.starts_with("tarim_kredi")));
    }

    #[test]
    fn parses_valid_fixture_with_multi_depot_discounts_and_chain_filter() {
        let batch =
            parse_search_response(FIXTURE_VALID, "prof-of", FIXED_NOW).expect("valid gecmeli");

        // 0KXD sadece tarim_kredi oldugu icin elenmeli -> 5 urun kalir
        assert_eq!(batch.products.len(), 5);
        assert!(batch
            .products
            .iter()
            .all(|p| p.product_key.starts_with("src:marketfiyati:") && p.barcode.is_none()));
        assert!(!batch
            .products
            .iter()
            .any(|p| p.product_key == "src:marketfiyati:0KXD"));

        // 0B9I (1) + 1N24 (2) + 08ID (2) + 1IS6 (1) + 02QT (1) = 7 teklif
        assert_eq!(batch.observations.len(), 7);
        assert!(batch.warnings.is_empty());

        let teksut = batch
            .observations
            .iter()
            .find(|o| o.product_key == "src:marketfiyati:0B9I")
            .expect("teksut teklifi var");
        assert_eq!(teksut.price_try, 419.0);
        assert_eq!(teksut.unit_price_try, Some(598.57));
        assert_eq!(teksut.observed_at, "2026-12-26T05:23:00Z");

        let discounted = batch
            .observations
            .iter()
            .find(|o| o.product_key == "src:marketfiyati:1IS6")
            .expect("torku indirimli teklifi var");
        assert!(discounted.is_discounted);
        assert_eq!(discounted.chain, MarketChain::Migros);

        let yorsan = batch
            .products
            .iter()
            .find(|p| p.product_key == "src:marketfiyati:02QT")
            .expect("yorsan urunu var");
        assert!(yorsan.image_url.is_none());
    }

    #[test]
    fn parses_null_fields_fixture_skipping_bad_rows_and_parsing_string_price() {
        let batch = parse_search_response(FIXTURE_NULL_FIELDS, "prof-of", FIXED_NOW)
            .expect("null_fields tum yaniti dusurmemeli");

        // 0B9I (1 teklif) + EDGE-NULL-PRICE (1 saglam sok teklifi) + EDGE-STR-PRICE (249,50)
        assert_eq!(batch.products.len(), 3);
        assert_eq!(batch.observations.len(), 3);
        assert!(!batch.warnings.is_empty());
        assert_eq!(batch.warnings[0].code, ErrorCode::AdapterSchemaDrift);

        let str_obs = batch
            .observations
            .iter()
            .find(|o| o.product_key == "src:marketfiyati:EDGE-STR-PRICE")
            .expect("string fiyatli teklif parse edilmeli");
        assert_eq!(str_obs.price_try, 249.5);
    }

    #[test]
    fn returns_schema_drift_on_malformed_fixture() {
        let err = parse_search_response(FIXTURE_MALFORMED, "prof-of", FIXED_NOW)
            .expect_err("malformed hata donmeli");
        assert_eq!(err.code, ErrorCode::AdapterSchemaDrift);
        assert_eq!(err.source.as_deref(), Some(MARKETFIYATI_SOURCE_ID));
    }

    #[test]
    fn returns_empty_batch_on_empty_stock_fixture() {
        let batch =
            parse_search_response(FIXTURE_EMPTY, "prof-of", FIXED_NOW).expect("empty gecmeli");
        assert!(batch.products.is_empty());
        assert!(batch.observations.is_empty());
        assert!(batch.warnings.is_empty());
    }
}
