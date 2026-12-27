use crate::adapters::{
    format_tr_badge_price, tr_month_number, tr_month_short, AktuelBatch, AktuelSourceAdapter,
    ADAPTER_CONNECT_TIMEOUT_SECS, ADAPTER_REQUEST_TIMEOUT_SECS,
};
use crate::domain::models::{AktuelDeal, MarketChain};
use crate::domain::normalizer::{compute_unit_price, fold_turkish_ascii, parse_quantity};
use crate::error::{AppError, ErrorCode};
use async_trait::async_trait;
use chrono::{Datelike, Duration as ChronoDuration, NaiveDate, SecondsFormat, Utc};
use regex::Regex;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, USER_AGENT};
use reqwest::{Client, StatusCode};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

pub const MIGROS_AKTUEL_SOURCE_ID: &str = "migros_aktuel";
const DEFAULT_MIGROS_DISCOUNT_URL: &str =
    "https://www.migros.com.tr/rest/search/screens/indirimli-urunler-dt-0";
const BROWSER_USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const MAX_PAGES_TO_FETCH: usize = 2;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MigrosScreenEnvelope {
    data: Option<MigrosScreenData>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MigrosScreenData {
    search_info: Option<MigrosSearchInfo>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MigrosSearchInfo {
    #[serde(default)]
    store_product_infos: Vec<MigrosProductInfo>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MigrosProductInfo {
    id: Option<u64>,
    sku: Option<String>,
    name: Option<String>,
    brand: Option<MigrosBrand>,
    status: Option<String>,
    regular_price: Option<i64>,
    shown_price: Option<i64>,
    #[serde(default)]
    images: Vec<MigrosImage>,
    #[serde(default)]
    badges: Vec<MigrosSimpleBadge>,
    #[serde(default)]
    crm_discount_tags: Vec<MigrosCrmTag>,
    #[serde(default)]
    group_badge_map: HashMap<String, Vec<MigrosGroupBadge>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MigrosBrand {
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MigrosImage {
    #[serde(default)]
    urls: HashMap<String, String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MigrosSimpleBadge {
    name: Option<String>,
    value: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MigrosCrmTag {
    tag: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MigrosGroupBadge {
    name: Option<String>,
    validity_period: Option<String>,
}

#[derive(Clone)]
pub struct MigrosAktuelAdapter {
    client: Client,
    base_url: String,
}

impl MigrosAktuelAdapter {
    pub fn new() -> Result<Self, AppError> {
        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        headers.insert(USER_AGENT, HeaderValue::from_static(BROWSER_USER_AGENT));

        let client = Client::builder()
            .connect_timeout(Duration::from_secs(ADAPTER_CONNECT_TIMEOUT_SECS))
            .timeout(Duration::from_secs(ADAPTER_REQUEST_TIMEOUT_SECS))
            .default_headers(headers)
            .build()
            .map_err(|err| {
                AppError::new(
                    ErrorCode::NetOffline,
                    format!("Migros aktüel HTTP istemcisi oluşturulamadı: {err}"),
                    false,
                )
                .with_source(MIGROS_AKTUEL_SOURCE_ID)
            })?;

        Ok(Self {
            client,
            base_url: DEFAULT_MIGROS_DISCOUNT_URL.to_string(),
        })
    }

    async fn fetch_page(
        &self,
        page: usize,
        cancel: CancellationToken,
    ) -> Result<String, AppError> {
        let url = format!("{}?sayfa={page}", self.base_url);
        let response = tokio::select! {
            _ = cancel.cancelled() => {
                return Err(AppError::new(
                    ErrorCode::NetTimeout,
                    "Migros aktüel isteği iptal edildi",
                    true,
                ).with_source(MIGROS_AKTUEL_SOURCE_ID));
            }
            res = self.client.get(&url).send() => res.map_err(map_reqwest_error)?,
        };

        let status = response.status();
        if !status.is_success() {
            return Err(map_http_status(status));
        }

        tokio::select! {
            _ = cancel.cancelled() => {
                Err(AppError::new(
                    ErrorCode::NetTimeout,
                    "Migros aktüel yanıtı iptal edildi",
                    true,
                ).with_source(MIGROS_AKTUEL_SOURCE_ID))
            }
            res = response.text() => res.map_err(map_reqwest_error),
        }
    }
}

fn map_reqwest_error(err: reqwest::Error) -> AppError {
    if err.is_timeout() {
        AppError::new(
            ErrorCode::NetTimeout,
            "Migros aktüel isteği zaman aşımına uğradı",
            true,
        )
        .with_source(MIGROS_AKTUEL_SOURCE_ID)
    } else {
        AppError::new(
            ErrorCode::NetOffline,
            "Migros aktüel API bağlantısı kurulamadı",
            true,
        )
        .with_source(MIGROS_AKTUEL_SOURCE_ID)
    }
}

fn map_http_status(status: StatusCode) -> AppError {
    match status {
        StatusCode::TOO_MANY_REQUESTS | StatusCode::FORBIDDEN => AppError::new(
            ErrorCode::AdapterRateLimited,
            format!("Migros aktüel istek sınırı (HTTP {})", status.as_u16()),
            true,
        )
        .with_source(MIGROS_AKTUEL_SOURCE_ID),
        StatusCode::REQUEST_TIMEOUT | StatusCode::GATEWAY_TIMEOUT => AppError::new(
            ErrorCode::NetTimeout,
            format!("Migros aktüel zaman aşımı (HTTP {})", status.as_u16()),
            true,
        )
        .with_source(MIGROS_AKTUEL_SOURCE_ID),
        _ => AppError::new(
            ErrorCode::AdapterSchemaDrift,
            format!("Beklenmeyen Migros aktüel HTTP yanıtı: {}", status.as_u16()),
            true,
        )
        .with_source(MIGROS_AKTUEL_SOURCE_ID),
    }
}

fn validity_range_re() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)(\d{1,2})\s+([a-zA-ZçğıöşüÇĞİÖŞÜ]+)\s+(\d{4})\s*-\s*(\d{1,2})\s+([a-zA-ZçğıöşüÇĞİÖŞÜ]+)\s+(\d{4})",
        )
        .ok()
    })
    .as_ref()
}

pub(crate) fn parse_migros_validity_period(raw: &str) -> Option<(NaiveDate, NaiveDate, String)> {
    let re = validity_range_re()?;
    let caps = re.captures(raw)?;
    let d1 = caps.get(1)?.as_str().parse::<u32>().ok()?;
    let m1 = tr_month_number(caps.get(2)?.as_str())?;
    let y1 = caps.get(3)?.as_str().parse::<i32>().ok()?;
    let d2 = caps.get(4)?.as_str().parse::<u32>().ok()?;
    let m2 = tr_month_number(caps.get(5)?.as_str())?;
    let y2 = caps.get(6)?.as_str().parse::<i32>().ok()?;

    let start = NaiveDate::from_ymd_opt(y1, m1, d1)?;
    let end = NaiveDate::from_ymd_opt(y2, m2, d2)?;
    let label = if start.month() == end.month() && start.year() == end.year() {
        format!("{d1}–{d2} {}", tr_month_short(m1))
    } else {
        format!("{d1} {}–{d2} {}", tr_month_short(m1), tr_month_short(m2))
    };
    Some((start, end, label))
}

fn truncate_short_tag(tag: &str, max_chars: usize) -> String {
    let clean = tag.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = clean.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}…")
    } else {
        collected
    }
}

pub fn parse_migros_aktuel_json(
    json_str: &str,
    today: NaiveDate,
    fetched_at_iso: &str,
) -> Result<AktuelBatch, AppError> {
    let envelope: MigrosScreenEnvelope = serde_json::from_str(json_str).map_err(|err| {
        AppError::new(
            ErrorCode::AdapterSchemaDrift,
            format!("Migros aktüel JSON ayrıştırılamadı: {err}"),
            false,
        )
        .with_source(MIGROS_AKTUEL_SOURCE_ID)
    })?;

    let Some(search_info) = envelope.data.and_then(|d| d.search_info) else {
        return Err(AppError::new(
            ErrorCode::AdapterSchemaDrift,
            "Migros aktüel yanıtında data.searchInfo alanı eksik",
            false,
        )
        .with_source(MIGROS_AKTUEL_SOURCE_ID));
    };

    let mut batch = AktuelBatch::default();
    let mut seen_refs = HashSet::new();
    let mut skipped_broken = 0_usize;

    for item in search_info.store_product_infos {
        if item.status.as_deref() != Some("IN_SALE") {
            continue;
        }

        let Some(title) = item
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
        else {
            skipped_broken += 1;
            continue;
        };

        let Some(shown_kurus) = item.shown_price.filter(|&p| p > 0) else {
            skipped_broken += 1;
            continue;
        };
        let promo_price_try = ((shown_kurus as f64) / 100.0 * 100.0).round() / 100.0;
        if !promo_price_try.is_finite() || promo_price_try <= 0.0 {
            skipped_broken += 1;
            continue;
        }

        let external_ref = item
            .sku
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| item.id.map(|id| id.to_string()))
            .unwrap_or_else(|| fold_turkish_ascii(&title).replace(' ', "-"));

        if !seen_refs.insert(external_ref.clone()) {
            continue;
        }

        let brand = item
            .brand
            .and_then(|b| b.name)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let image_url = item.images.first().and_then(|img| {
            img.urls
                .get("PRODUCT_DETAIL")
                .or_else(|| img.urls.get("PRODUCT_LIST"))
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        });

        let has_migroskop_badge = item.badges.iter().any(|b| {
            b.name
                .as_deref()
                .map(|n| n.eq_ignore_ascii_case("MIGROSKOP"))
                .unwrap_or(false)
                || b.value
                    .as_deref()
                    .map(|v| fold_turkish_ascii(v).contains("migroskop"))
                    .unwrap_or(false)
        }) || item
            .group_badge_map
            .get("MARKETING")
            .map(|list| {
                list.iter().any(|b| {
                    b.name
                        .as_deref()
                        .map(|n| fold_turkish_ascii(n).contains("migroskop"))
                        .unwrap_or(false)
                })
            })
            .unwrap_or(false);

        let validity = item
            .group_badge_map
            .get("MARKETING")
            .and_then(|list| {
                list.iter()
                    .filter_map(|b| b.validity_period.as_deref())
                    .find_map(parse_migros_validity_period)
            });

        let (valid_from_date, valid_until_date, date_label) = match validity {
            Some((start, end, label)) => (start, end, label),
            None => (
                today,
                today + ChronoDuration::days(6),
                "Migros İndirim".to_string(),
            ),
        };

        let valid_from = valid_from_date.format("%Y-%m-%d").to_string();
        let valid_until = Some(valid_until_date.format("%Y-%m-%d").to_string());

        let price_str = format_tr_badge_price(promo_price_try);
        let is_direct_discount = item
            .regular_price
            .map(|reg| shown_kurus < reg)
            .unwrap_or(false);
        let crm_tag = item
            .crm_discount_tags
            .iter()
            .filter_map(|t| t.tag.as_deref())
            .map(str::trim)
            .find(|s| !s.is_empty());

        let badge_label = if is_direct_discount {
            if has_migroskop_badge {
                format!("Migroskop {price_str} ₺")
            } else {
                format!("Migros {price_str} ₺")
            }
        } else if let Some(tag) = crm_tag {
            format!("Migros {price_str} ₺ · {}", truncate_short_tag(tag, 28))
        } else if has_migroskop_badge {
            format!("Migroskop {price_str} ₺")
        } else {
            format!("Migros {price_str} ₺")
        };

        let qty = parse_quantity(None, &title);
        let (unit_price_try, unit_price_basis) = compute_unit_price(promo_price_try, &qty);

        batch.deals.push(AktuelDeal {
            id: format!("migros:{valid_from}:{external_ref}"),
            chain: MarketChain::Migros,
            source_adapter: MIGROS_AKTUEL_SOURCE_ID.to_string(),
            external_ref,
            canonical_name: fold_turkish_ascii(&title),
            title,
            brand,
            unit_type: qty.unit_type,
            net_quantity: qty.net_quantity,
            pack_count: qty.pack_count,
            promo_price_try,
            unit_price_try,
            unit_price_basis,
            valid_from,
            valid_until,
            date_label,
            badge_label,
            image_url,
            fetched_at: fetched_at_iso.to_string(),
        });
    }

    if skipped_broken > 0 {
        batch.warnings.push(
            AppError::new(
                ErrorCode::AdapterSchemaDrift,
                format!("Migros aktüelde {skipped_broken} eksik/bozuk ürün satırı atlandı"),
                false,
            )
            .with_source(MIGROS_AKTUEL_SOURCE_ID),
        );
    }

    Ok(batch)
}

#[async_trait]
impl AktuelSourceAdapter for MigrosAktuelAdapter {
    fn source_id(&self) -> &'static str {
        MIGROS_AKTUEL_SOURCE_ID
    }

    async fn fetch_weekly_deals(
        &self,
        cancel: CancellationToken,
    ) -> Result<AktuelBatch, AppError> {
        let now = Utc::now();
        let today = now.date_naive();
        let fetched_at_iso = now.to_rfc3339_opts(SecondsFormat::Secs, true);

        let page1_raw = self.fetch_page(1, cancel.child_token()).await?;
        let mut merged = parse_migros_aktuel_json(&page1_raw, today, &fetched_at_iso)?;
        let mut seen_refs: HashSet<String> =
            merged.deals.iter().map(|d| d.external_ref.clone()).collect();

        for page in 2..=MAX_PAGES_TO_FETCH {
            match self.fetch_page(page, cancel.child_token()).await {
                Ok(raw) => match parse_migros_aktuel_json(&raw, today, &fetched_at_iso) {
                    Ok(part) => {
                        for deal in part.deals {
                            if seen_refs.insert(deal.external_ref.clone()) {
                                merged.deals.push(deal);
                            }
                        }
                        merged.warnings.extend(part.warnings);
                    }
                    Err(err) => merged.warnings.push(err),
                },
                Err(err) => {
                    merged.warnings.push(err);
                    break;
                }
            }
        }

        Ok(merged)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::models::{UnitPriceBasis, UnitType};

    const FIXTURE_VALID: &str =
        include_str!("../../tests/fixtures/migros_aktuel/valid.json");
    const FIXTURE_NULL_FIELDS: &str =
        include_str!("../../tests/fixtures/migros_aktuel/null_fields.json");
    const FIXTURE_MALFORMED: &str =
        include_str!("../../tests/fixtures/migros_aktuel/malformed.json");
    const FIXTURE_EMPTY_STOCK: &str =
        include_str!("../../tests/fixtures/migros_aktuel/empty_stock.json");

    #[test]
    fn parses_real_migros_valid_fixture_prices_badges_and_unit_prices() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 27).expect("today");
        let batch = parse_migros_aktuel_json(FIXTURE_VALID, today, "2026-12-27T12:00:00Z")
            .expect("valid migros fixture");

        assert_eq!(batch.deals.len(), 8);
        assert!(batch.warnings.is_empty());

        // 1. Komili Aycicek Yagi 5 L (CRM tag)
        let komili = batch
            .deals
            .iter()
            .find(|d| d.external_ref == "04110062")
            .expect("komili");
        assert_eq!(komili.chain, MarketChain::Migros);
        assert_eq!(komili.brand.as_deref(), Some("Komili"));
        assert!((komili.promo_price_try - 499.95).abs() < 0.01);
        assert_eq!(komili.unit_type, UnitType::Milliliter);
        assert_eq!(komili.unit_price_basis, Some(UnitPriceBasis::L));
        assert!(komili.badge_label.contains("2'li alımda 425 TL"));
        assert_eq!(
            komili.image_url.as_deref(),
            Some("https://images.migrosone.com/sanalmarket/product/04110062/4110062_1-5f2b02.jpg")
        );

        // 2. Sutas Ayran 1 L (direct discount + MIGROSKOP)
        let ayran = batch
            .deals
            .iter()
            .find(|d| d.external_ref == "11550470")
            .expect("ayran");
        assert!((ayran.promo_price_try - 54.95).abs() < 0.01);
        assert_eq!(ayran.badge_label, "Migroskop 54,95 ₺");
    }

    #[test]
    fn parses_validity_period_and_skips_null_or_out_of_sale_rows_with_warning() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 27).expect("today");
        let batch = parse_migros_aktuel_json(FIXTURE_NULL_FIELDS, today, "2026-12-27T12:00:00Z")
            .expect("null_fields fixture");

        assert_eq!(batch.deals.len(), 1);
        assert_eq!(batch.warnings.len(), 1);
        assert_eq!(batch.warnings[0].code, ErrorCode::AdapterSchemaDrift);

        let item = &batch.deals[0];
        assert_eq!(item.external_ref, "990011");
        assert_eq!(item.valid_from, "2026-12-25");
        assert_eq!(item.valid_until.as_deref(), Some("2027-01-07"));
        assert_eq!(item.date_label, "25 Ara–7 Oca");
        assert_eq!(item.brand, None);
        assert_eq!(item.image_url, None);
        assert!((item.promo_price_try - 89.50).abs() < 0.01);
    }

    #[test]
    fn returns_schema_drift_on_malformed_fixture() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 27).expect("today");
        let err = parse_migros_aktuel_json(FIXTURE_MALFORMED, today, "2026-12-27T12:00:00Z")
            .expect_err("malformed should fail");
        assert_eq!(err.code, ErrorCode::AdapterSchemaDrift);
    }

    #[test]
    fn returns_empty_batch_on_empty_stock_fixture() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 27).expect("today");
        let batch = parse_migros_aktuel_json(FIXTURE_EMPTY_STOCK, today, "2026-12-27T12:00:00Z")
            .expect("empty_stock fixture");
        assert!(batch.deals.is_empty());
        assert!(batch.warnings.is_empty());
    }
}
