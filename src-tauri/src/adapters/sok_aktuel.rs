use crate::adapters::{
    format_tr_badge_price, parse_tr_price_parts, AktuelBatch, AktuelSourceAdapter,
    ADAPTER_CONNECT_TIMEOUT_SECS, ADAPTER_REQUEST_TIMEOUT_SECS,
};
use crate::domain::models::{AktuelDeal, MarketChain};
use crate::domain::normalizer::{compute_unit_price, fold_turkish_ascii, parse_quantity};
use crate::error::{AppError, ErrorCode};
use async_trait::async_trait;
use chrono::{Duration as ChronoDuration, NaiveDate, SecondsFormat, Utc};
use regex::Regex;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, USER_AGENT};
use reqwest::{Client, StatusCode};
use scraper::{ElementRef, Html, Selector};
use std::collections::HashSet;
use std::sync::OnceLock;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

pub const SOK_AKTUEL_SOURCE_ID: &str = "sok_aktuel";
const DEFAULT_SOK_DISCOUNT_URL: &str = "https://www.sokmarket.com.tr/indirimli-urunler-cms-pl1";
const BROWSER_USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Clone)]
pub struct SokAktuelAdapter {
    client: Client,
    base_url: String,
}

impl SokAktuelAdapter {
    pub fn new() -> Result<Self, AppError> {
        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT, HeaderValue::from_static("text/html,application/xhtml+xml"));
        headers.insert(USER_AGENT, HeaderValue::from_static(BROWSER_USER_AGENT));

        let client = Client::builder()
            .connect_timeout(Duration::from_secs(ADAPTER_CONNECT_TIMEOUT_SECS))
            .timeout(Duration::from_secs(ADAPTER_REQUEST_TIMEOUT_SECS))
            .default_headers(headers)
            .build()
            .map_err(|err| {
                AppError::new(
                    ErrorCode::NetOffline,
                    format!("ŞOK aktüel HTTP istemcisi oluşturulamadı: {err}"),
                    false,
                )
                .with_source(SOK_AKTUEL_SOURCE_ID)
            })?;

        Ok(Self {
            client,
            base_url: DEFAULT_SOK_DISCOUNT_URL.to_string(),
        })
    }

    async fn fetch_html(&self, cancel: CancellationToken) -> Result<String, AppError> {
        let response = tokio::select! {
            _ = cancel.cancelled() => {
                return Err(AppError::new(
                    ErrorCode::NetTimeout,
                    "ŞOK aktüel isteği iptal edildi",
                    true,
                ).with_source(SOK_AKTUEL_SOURCE_ID));
            }
            res = self.client.get(&self.base_url).send() => res.map_err(map_reqwest_error)?,
        };

        let status = response.status();
        if !status.is_success() {
            return Err(map_http_status(status));
        }

        tokio::select! {
            _ = cancel.cancelled() => {
                Err(AppError::new(
                    ErrorCode::NetTimeout,
                    "ŞOK aktüel yanıtı iptal edildi",
                    true,
                ).with_source(SOK_AKTUEL_SOURCE_ID))
            }
            res = response.text() => res.map_err(map_reqwest_error),
        }
    }
}

fn map_reqwest_error(err: reqwest::Error) -> AppError {
    if err.is_timeout() {
        AppError::new(
            ErrorCode::NetTimeout,
            "ŞOK aktüel isteği zaman aşımına uğradı",
            true,
        )
        .with_source(SOK_AKTUEL_SOURCE_ID)
    } else {
        AppError::new(
            ErrorCode::NetOffline,
            "ŞOK aktüel sayfasına bağlanılamadı",
            true,
        )
        .with_source(SOK_AKTUEL_SOURCE_ID)
    }
}

fn map_http_status(status: StatusCode) -> AppError {
    match status {
        StatusCode::TOO_MANY_REQUESTS | StatusCode::FORBIDDEN => AppError::new(
            ErrorCode::AdapterRateLimited,
            format!("ŞOK aktüel istek sınırı (HTTP {})", status.as_u16()),
            true,
        )
        .with_source(SOK_AKTUEL_SOURCE_ID),
        StatusCode::REQUEST_TIMEOUT | StatusCode::GATEWAY_TIMEOUT => AppError::new(
            ErrorCode::NetTimeout,
            format!("ŞOK aktüel zaman aşımı (HTTP {})", status.as_u16()),
            true,
        )
        .with_source(SOK_AKTUEL_SOURCE_ID),
        _ => AppError::new(
            ErrorCode::AdapterSchemaDrift,
            format!("Beklenmeyen ŞOK aktüel HTTP yanıtı: {}", status.as_u16()),
            true,
        )
        .with_source(SOK_AKTUEL_SOURCE_ID),
    }
}

fn compile_selector(css: &str) -> Option<Selector> {
    Selector::parse(css).ok()
}

fn listing_grid_selector() -> Option<&'static Selector> {
    static SEL: OnceLock<Option<Selector>> = OnceLock::new();
    SEL.get_or_init(|| compile_selector(r#"[class*="PLPProductListing_PLPGrid"]"#))
        .as_ref()
}

fn card_parent_selector() -> Option<&'static Selector> {
    static SEL: OnceLock<Option<Selector>> = OnceLock::new();
    SEL.get_or_init(|| compile_selector(r#"[class*="PLPProductListing_PLPCardParent"]"#))
        .as_ref()
}

fn fallback_card_link_selector() -> Option<&'static Selector> {
    static SEL: OnceLock<Option<Selector>> = OnceLock::new();
    SEL.get_or_init(|| compile_selector(r#"a[href*="-p-"]"#))
        .as_ref()
}

fn title_selector() -> Option<&'static Selector> {
    static SEL: OnceLock<Option<Selector>> = OnceLock::new();
    SEL.get_or_init(|| compile_selector("h2")).as_ref()
}

fn discounted_price_selector() -> Option<&'static Selector> {
    static SEL: OnceLock<Option<Selector>> = OnceLock::new();
    SEL.get_or_init(|| compile_selector(r#"[data-testid="discountedPrice"]"#))
        .as_ref()
}

fn regular_price_selector() -> Option<&'static Selector> {
    static SEL: OnceLock<Option<Selector>> = OnceLock::new();
    SEL.get_or_init(|| compile_selector(r#"[data-testid="price"]"#))
        .as_ref()
}

fn image_selector() -> Option<&'static Selector> {
    static SEL: OnceLock<Option<Selector>> = OnceLock::new();
    SEL.get_or_init(|| compile_selector("img[src]")).as_ref()
}

fn product_id_re() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"-p-(\d+)").ok()).as_ref()
}

fn extract_node_text(el: &ElementRef<'_>, sel: Option<&Selector>) -> Option<String> {
    let sel = sel?;
    let node = el.select(sel).next()?;
    let text = node
        .text()
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

fn extract_price_text(el: &ElementRef<'_>, sel: Option<&Selector>) -> Option<String> {
    let sel = sel?;
    let node = el.select(sel).next()?;
    let raw: String = node.text().collect();
    let trimmed = raw.trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

pub fn parse_sok_aktuel_html(
    html: &str,
    today: NaiveDate,
    fetched_at_iso: &str,
) -> Result<AktuelBatch, AppError> {
    let doc = Html::parse_document(html);

    let mut cards: Vec<ElementRef<'_>> = card_parent_selector()
        .map(|sel| doc.select(sel).collect())
        .unwrap_or_default();

    if cards.is_empty() {
        cards = fallback_card_link_selector()
            .map(|sel| doc.select(sel).collect())
            .unwrap_or_default();
    }

    if cards.is_empty() {
        let has_listing_container = listing_grid_selector()
            .map(|sel| doc.select(sel).next().is_some())
            .unwrap_or(false);
        if has_listing_container {
            return Ok(AktuelBatch::default());
        }
        return Err(AppError::new(
            ErrorCode::AdapterSchemaDrift,
            "ŞOK aktüel sayfasında ürün listesi yapısı bulunamadı",
            false,
        )
        .with_source(SOK_AKTUEL_SOURCE_ID));
    }

    let valid_from = today.format("%Y-%m-%d").to_string();
    let valid_until = Some((today + ChronoDuration::days(6)).format("%Y-%m-%d").to_string());

    let mut batch = AktuelBatch::default();
    let mut seen_refs = HashSet::new();
    let mut skipped_broken = 0_usize;

    for card in cards {
        let Some(title) = extract_node_text(&card, title_selector()) else {
            skipped_broken += 1;
            continue;
        };

        let price_raw = extract_price_text(&card, discounted_price_selector())
            .or_else(|| extract_price_text(&card, regular_price_selector()));

        let Some(promo_price_try) = price_raw
            .as_deref()
            .and_then(|raw| parse_tr_price_parts(raw, ""))
        else {
            skipped_broken += 1;
            continue;
        };

        let href = card
            .value()
            .attr("href")
            .or_else(|| {
                fallback_card_link_selector()
                    .and_then(|sel| card.select(sel).next())
                    .and_then(|a| a.value().attr("href"))
            })
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let external_ref = href
            .and_then(|h| {
                product_id_re()
                    .and_then(|re| re.captures(h))
                    .and_then(|caps| caps.get(1))
                    .map(|m| m.as_str().to_string())
            })
            .or_else(|| href.map(str::to_string))
            .unwrap_or_else(|| fold_turkish_ascii(&title).replace(' ', "-"));

        if !seen_refs.insert(external_ref.clone()) {
            continue;
        }

        let image_url = image_selector()
            .and_then(|sel| card.select(sel).next())
            .and_then(|img| img.value().attr("src"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let qty = parse_quantity(None, &title);
        let (unit_price_try, unit_price_basis) = compute_unit_price(promo_price_try, &qty);

        let price_str = format_tr_badge_price(promo_price_try);
        let badge_label = format!("ŞOK {price_str} ₺");

        batch.deals.push(AktuelDeal {
            id: format!("sok:{valid_from}:{external_ref}"),
            chain: MarketChain::Sok,
            source_adapter: SOK_AKTUEL_SOURCE_ID.to_string(),
            external_ref,
            canonical_name: fold_turkish_ascii(&title),
            title,
            brand: None,
            unit_type: qty.unit_type,
            net_quantity: qty.net_quantity,
            pack_count: qty.pack_count,
            promo_price_try,
            unit_price_try,
            unit_price_basis,
            valid_from: valid_from.clone(),
            valid_until: valid_until.clone(),
            date_label: "ŞOK İndirim".to_string(),
            badge_label,
            image_url,
            fetched_at: fetched_at_iso.to_string(),
        });
    }

    if skipped_broken > 0 {
        batch.warnings.push(
            AppError::new(
                ErrorCode::AdapterSchemaDrift,
                format!("ŞOK aktüelde {skipped_broken} eksik/bozuk ürün kartı atlandı"),
                false,
            )
            .with_source(SOK_AKTUEL_SOURCE_ID),
        );
    }

    Ok(batch)
}

#[async_trait]
impl AktuelSourceAdapter for SokAktuelAdapter {
    fn source_id(&self) -> &'static str {
        SOK_AKTUEL_SOURCE_ID
    }

    async fn fetch_weekly_deals(
        &self,
        cancel: CancellationToken,
    ) -> Result<AktuelBatch, AppError> {
        let now = Utc::now();
        let today = now.date_naive();
        let fetched_at_iso = now.to_rfc3339_opts(SecondsFormat::Secs, true);
        let html = self.fetch_html(cancel).await?;
        parse_sok_aktuel_html(&html, today, &fetched_at_iso)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::models::{UnitPriceBasis, UnitType};

    const FIXTURE_VALID: &str =
        include_str!("../../tests/fixtures/sok_aktuel/valid.html");
    const FIXTURE_NULL_FIELDS: &str =
        include_str!("../../tests/fixtures/sok_aktuel/null_fields.html");
    const FIXTURE_MALFORMED: &str =
        include_str!("../../tests/fixtures/sok_aktuel/malformed.html");
    const FIXTURE_EMPTY_STOCK: &str =
        include_str!("../../tests/fixtures/sok_aktuel/empty_stock.html");

    #[test]
    fn parses_real_sok_valid_fixture_with_discounted_price_priority_and_tr_thousands() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 27).expect("today");
        let batch = parse_sok_aktuel_html(FIXTURE_VALID, today, "2026-12-27T12:00:00Z")
            .expect("valid sok fixture");

        assert_eq!(batch.deals.len(), 8);
        assert!(batch.warnings.is_empty());

        let whey = batch
            .deals
            .iter()
            .find(|d| d.external_ref == "867144")
            .expect("whey");
        assert_eq!(whey.chain, MarketChain::Sok);
        assert_eq!(whey.title, "Bahs. Whey Protein Tozu 406 g");
        assert_eq!(whey.brand, None);
        assert!((whey.promo_price_try - 899.0).abs() < 0.01);
        assert_eq!(whey.badge_label, "ŞOK 899 ₺");
        assert_eq!(whey.unit_type, UnitType::Gram);
        assert_eq!(whey.unit_price_basis, Some(UnitPriceBasis::Kg));
        assert!(whey.image_url.is_some());
    }

    #[test]
    fn parses_tr_thousands_fallback_price_and_skips_broken_card_with_warning() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 27).expect("today");
        let batch = parse_sok_aktuel_html(FIXTURE_NULL_FIELDS, today, "2026-12-27T12:00:00Z")
            .expect("null_fields fixture");

        assert_eq!(batch.deals.len(), 1);
        assert_eq!(batch.warnings.len(), 1);
        assert_eq!(batch.warnings[0].code, ErrorCode::AdapterSchemaDrift);

        let item = &batch.deals[0];
        assert_eq!(item.external_ref, "555001");
        assert!((item.promo_price_try - 1299.0).abs() < 0.01);
        assert_eq!(item.image_url, None);
        assert_eq!(item.badge_label, "ŞOK 1299 ₺");
    }

    #[test]
    fn returns_schema_drift_on_malformed_fixture() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 27).expect("today");
        let err = parse_sok_aktuel_html(FIXTURE_MALFORMED, today, "2026-12-27T12:00:00Z")
            .expect_err("malformed should fail");
        assert_eq!(err.code, ErrorCode::AdapterSchemaDrift);
    }

    #[test]
    fn returns_empty_batch_on_empty_stock_fixture() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 27).expect("today");
        let batch = parse_sok_aktuel_html(FIXTURE_EMPTY_STOCK, today, "2026-12-27T12:00:00Z")
            .expect("empty_stock fixture");
        assert!(batch.deals.is_empty());
        assert!(batch.warnings.is_empty());
    }
}
