use crate::adapters::{
    format_tr_badge_price, parse_tr_price_parts, tr_month_number, tr_month_short, AktuelBatch,
    AktuelSourceAdapter, ADAPTER_CONNECT_TIMEOUT_SECS, ADAPTER_REQUEST_TIMEOUT_SECS,
};
use crate::domain::models::{AktuelDeal, MarketChain};
use crate::domain::normalizer::{compute_unit_price, fold_turkish_ascii, parse_quantity};
use crate::error::{AppError, ErrorCode};
use async_trait::async_trait;
use chrono::{Datelike, Duration as ChronoDuration, NaiveDate, SecondsFormat, Utc};
use regex::Regex;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, USER_AGENT};
use reqwest::{Client, StatusCode};
use scraper::{ElementRef, Html, Selector};
use std::collections::HashSet;
use std::sync::OnceLock;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

pub const BIM_AKTUEL_SOURCE_ID: &str = "bim_aktuel";
const DEFAULT_AKTUEL_URL: &str = "https://www.bim.com.tr/Categories/100/aktuel-urunler.aspx";
const BROWSER_USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const MAX_TABS_TO_FETCH: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BimDateTab {
    pub key: String,
    pub label: String,
    pub valid_from: NaiveDate,
    pub valid_until: NaiveDate,
    pub short_day_label: String,
}

#[derive(Clone)]
pub struct BimAktuelAdapter {
    client: Client,
    base_url: String,
}

impl BimAktuelAdapter {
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
                    format!("BİM aktüel HTTP istemcisi oluşturulamadı: {err}"),
                    false,
                )
                .with_source(BIM_AKTUEL_SOURCE_ID)
            })?;

        Ok(Self {
            client,
            base_url: DEFAULT_AKTUEL_URL.to_string(),
        })
    }

    async fn fetch_html(&self, url: &str, cancel: CancellationToken) -> Result<String, AppError> {
        let response = tokio::select! {
            _ = cancel.cancelled() => {
                return Err(AppError::new(
                    ErrorCode::NetTimeout,
                    "BİM aktüel isteği iptal edildi",
                    true,
                ).with_source(BIM_AKTUEL_SOURCE_ID));
            }
            res = self.client.get(url).send() => res.map_err(map_reqwest_error)?,
        };

        let status = response.status();
        if !status.is_success() {
            return Err(map_http_status(status));
        }

        tokio::select! {
            _ = cancel.cancelled() => {
                Err(AppError::new(
                    ErrorCode::NetTimeout,
                    "BİM aktüel yanıtı iptal edildi",
                    true,
                ).with_source(BIM_AKTUEL_SOURCE_ID))
            }
            res = response.text() => res.map_err(map_reqwest_error),
        }
    }
}

fn map_reqwest_error(err: reqwest::Error) -> AppError {
    if err.is_timeout() {
        AppError::new(
            ErrorCode::NetTimeout,
            "BİM aktüel isteği zaman aşımına uğradı",
            true,
        )
        .with_source(BIM_AKTUEL_SOURCE_ID)
    } else {
        AppError::new(
            ErrorCode::NetOffline,
            "BİM aktüel sayfasına bağlanılamadı",
            true,
        )
        .with_source(BIM_AKTUEL_SOURCE_ID)
    }
}

fn map_http_status(status: StatusCode) -> AppError {
    match status {
        StatusCode::TOO_MANY_REQUESTS | StatusCode::FORBIDDEN => AppError::new(
            ErrorCode::AdapterRateLimited,
            format!("BİM aktüel istek sınırı (HTTP {})", status.as_u16()),
            true,
        )
        .with_source(BIM_AKTUEL_SOURCE_ID),
        StatusCode::REQUEST_TIMEOUT | StatusCode::GATEWAY_TIMEOUT => AppError::new(
            ErrorCode::NetTimeout,
            format!("BİM aktüel zaman aşımı (HTTP {})", status.as_u16()),
            true,
        )
        .with_source(BIM_AKTUEL_SOURCE_ID),
        _ => AppError::new(
            ErrorCode::AdapterSchemaDrift,
            format!("Beklenmeyen BİM aktüel HTTP yanıtı: {}", status.as_u16()),
            true,
        )
        .with_source(BIM_AKTUEL_SOURCE_ID),
    }
}

fn compile_selector(css: &str) -> Option<Selector> {
    Selector::parse(css).ok()
}

fn tab_link_selector() -> Option<&'static Selector> {
    static SEL: OnceLock<Option<Selector>> = OnceLock::new();
    SEL.get_or_init(|| compile_selector(".subButtonArea-1 a.subButton, .subButtonArea-3 a.subButton"))
        .as_ref()
}

fn aktuel_area_selector() -> Option<&'static Selector> {
    static SEL: OnceLock<Option<Selector>> = OnceLock::new();
    SEL.get_or_init(|| compile_selector(".aktuelArea .productArea"))
        .as_ref()
}

fn product_card_selector() -> Option<&'static Selector> {
    static SEL: OnceLock<Option<Selector>> = OnceLock::new();
    SEL.get_or_init(|| compile_selector("div.product:not(.justImage)"))
        .as_ref()
}

fn subtitle_selector() -> Option<&'static Selector> {
    static SEL: OnceLock<Option<Selector>> = OnceLock::new();
    SEL.get_or_init(|| compile_selector("h2.subTitle"))
        .as_ref()
}

fn title_selector() -> Option<&'static Selector> {
    static SEL: OnceLock<Option<Selector>> = OnceLock::new();
    SEL.get_or_init(|| compile_selector("h2.title"))
        .as_ref()
}

fn gramaj_selector() -> Option<&'static Selector> {
    static SEL: OnceLock<Option<Selector>> = OnceLock::new();
    SEL.get_or_init(|| compile_selector(".gramajadet"))
        .as_ref()
}

fn price_int_selector() -> Option<&'static Selector> {
    static SEL: OnceLock<Option<Selector>> = OnceLock::new();
    SEL.get_or_init(|| compile_selector(".priceArea .quantify"))
        .as_ref()
}

fn price_frac_selector() -> Option<&'static Selector> {
    static SEL: OnceLock<Option<Selector>> = OnceLock::new();
    SEL.get_or_init(|| compile_selector(".priceArea .kusurArea .number"))
        .as_ref()
}

fn image_selector() -> Option<&'static Selector> {
    static SEL: OnceLock<Option<Selector>> = OnceLock::new();
    SEL.get_or_init(|| compile_selector(".imageArea img"))
        .as_ref()
}

fn detail_link_selector() -> Option<&'static Selector> {
    static SEL: OnceLock<Option<Selector>> = OnceLock::new();
    SEL.get_or_init(|| compile_selector("a[href*='aktuel.aspx']"))
        .as_ref()
}

fn key_param_re() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)Bim_AktuelTarihKey=(\d+)").ok())
        .as_ref()
}

fn single_date_re() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)^\s*(\d{1,2})\s+([a-zA-ZçğıöşüÇĞİÖŞÜ]+)(?:\s+([a-zA-ZçğıöşüÇĞİÖŞÜ]+))?\s*$").ok())
        .as_ref()
}

fn range_same_month_re() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)^\s*(\d{1,2})\s*-\s*(\d{1,2})\s+([a-zA-ZçğıöşüÇĞİÖŞÜ]+)\s*$").ok())
        .as_ref()
}

fn range_cross_month_re() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)^\s*(\d{1,2})\s+([a-zA-ZçğıöşüÇĞİÖŞÜ]+)\s*-\s*(\d{1,2})\s+([a-zA-ZçğıöşüÇĞİÖŞÜ]+)\s*$",
        )
        .ok()
    })
    .as_ref()
}

/// Referans gune gore yil devrini (Aralik -> Ocak) dogru cozer.
fn resolve_year_for_month(month: u32, today: NaiveDate) -> i32 {
    let cur_month = today.month();
    if cur_month >= 11 && month <= 2 {
        today.year() + 1
    } else if cur_month <= 2 && month >= 11 {
        today.year() - 1
    } else {
        today.year()
    }
}

fn parse_bim_date_label(label: &str, today: NaiveDate) -> Option<(NaiveDate, NaiveDate, String)> {
    let clean = label.split_whitespace().collect::<Vec<_>>().join(" ");

    if let Some(re) = range_cross_month_re() {
        if let Some(caps) = re.captures(&clean) {
            let d1 = caps.get(1)?.as_str().parse::<u32>().ok()?;
            let m1 = tr_month_number(caps.get(2)?.as_str())?;
            let d2 = caps.get(3)?.as_str().parse::<u32>().ok()?;
            let m2 = tr_month_number(caps.get(4)?.as_str())?;
            let start = NaiveDate::from_ymd_opt(resolve_year_for_month(m1, today), m1, d1)?;
            let end = NaiveDate::from_ymd_opt(resolve_year_for_month(m2, today), m2, d2)?;
            return Some((start, end, format!("{} {}–{} {}", d1, tr_month_short(m1), d2, tr_month_short(m2))));
        }
    }

    if let Some(re) = range_same_month_re() {
        if let Some(caps) = re.captures(&clean) {
            let d1 = caps.get(1)?.as_str().parse::<u32>().ok()?;
            let d2 = caps.get(2)?.as_str().parse::<u32>().ok()?;
            let m = tr_month_number(caps.get(3)?.as_str())?;
            let year = resolve_year_for_month(m, today);
            let start = NaiveDate::from_ymd_opt(year, m, d1)?;
            let end = NaiveDate::from_ymd_opt(year, m, d2)?;
            return Some((start, end, format!("{d1}–{d2} {}", tr_month_short(m))));
        }
    }

    if let Some(re) = single_date_re() {
        if let Some(caps) = re.captures(&clean) {
            let d = caps.get(1)?.as_str().parse::<u32>().ok()?;
            let m = tr_month_number(caps.get(2)?.as_str())?;
            let year = resolve_year_for_month(m, today);
            let start = NaiveDate::from_ymd_opt(year, m, d)?;
            let end = start + ChronoDuration::days(6);
            let weekday = caps
                .get(3)
                .map(|w| w.as_str().to_string())
                .filter(|w| !w.is_empty());
            let short = match weekday {
                Some(w) if (start - today).num_days() <= 7 => w,
                Some(w) => format!("{d} {} {w}", tr_month_short(m)),
                None => format!("{d} {}", tr_month_short(m)),
            };
            return Some((start, end, short));
        }
    }

    None
}

/// HTML icindeki tarih sekmelerini (`Bim_AktuelTarihKey`) parse eder ve
/// bugunden -3..+14 gun araligindaki en fazla `MAX_TABS_TO_FETCH` sekmeyi secer.
pub fn parse_bim_date_tabs(html: &str, today: NaiveDate) -> Vec<BimDateTab> {
    let doc = Html::parse_document(html);
    let Some(sel) = tab_link_selector() else {
        return Vec::new();
    };
    let Some(re) = key_param_re() else {
        return Vec::new();
    };

    let min_date = today - ChronoDuration::days(3);
    let max_date = today + ChronoDuration::days(14);
    let mut seen = HashSet::new();
    let mut tabs = Vec::new();

    for el in doc.select(sel) {
        let Some(href) = el.value().attr("href") else {
            continue;
        };
        let Some(key) = re
            .captures(href)
            .and_then(|caps| caps.get(1))
            .map(|m| m.as_str().to_string())
        else {
            continue;
        };
        if !seen.insert(key.clone()) {
            continue;
        }
        let label = el.text().collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
        let Some((valid_from, valid_until, short_day_label)) = parse_bim_date_label(&label, today) else {
            continue;
        };
        if valid_until < min_date || valid_from > max_date {
            continue;
        }
        tabs.push(BimDateTab {
            key,
            label,
            valid_from,
            valid_until,
            short_day_label,
        });
    }

    tabs.sort_by_key(|t| (t.valid_from, t.key.clone()));
    tabs.truncate(MAX_TABS_TO_FETCH);
    tabs
}

fn format_badge_price(price: f64) -> String {
    format_tr_badge_price(price)
}

fn clean_text(el: &ElementRef<'_>, sel: Option<&Selector>) -> Option<String> {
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

pub(crate) fn parse_bim_price_parts(int_raw: &str, frac_raw: &str) -> Option<f64> {
    parse_tr_price_parts(int_raw, frac_raw)
}

fn parse_bim_price(card: &ElementRef<'_>) -> Option<f64> {
    let int_raw = clean_text(card, price_int_selector())?;
    let frac_raw = clean_text(card, price_frac_selector()).unwrap_or_default();
    parse_bim_price_parts(&int_raw, &frac_raw)
}

/// Bir BİM aktüel HTML sayfasindaki urun kartlarini parse eder.
/// `.product.justImage` banner kartlari otomatik elenir; tekil bozuk kartlar atlanip
/// `ADAPTER_SCHEMA_DRIFT` uyarisi eklenir.
pub fn parse_bim_aktuel_page(
    html: &str,
    date_tab: Option<&BimDateTab>,
    today: NaiveDate,
    now_utc: &str,
) -> Result<AktuelBatch, AppError> {
    let doc = Html::parse_document(html);
    let Some(area_sel) = aktuel_area_selector() else {
        return Err(AppError::new(
            ErrorCode::AdapterSchemaDrift,
            "BİM HTML seçicisi hazırlanamadı",
            false,
        )
        .with_source(BIM_AKTUEL_SOURCE_ID));
    };

    if doc.select(area_sel).next().is_none() {
        return Err(AppError::new(
            ErrorCode::AdapterSchemaDrift,
            "BİM aktüel sayfa yapısı değişti (.aktuelArea .productArea bulunamadı)",
            false,
        )
        .with_source(BIM_AKTUEL_SOURCE_ID));
    }

    let Some(card_sel) = product_card_selector() else {
        return Ok(AktuelBatch::default());
    };

    let valid_from_date = date_tab.map(|t| t.valid_from).unwrap_or(today);
    let valid_until_date = date_tab
        .map(|t| t.valid_until)
        .unwrap_or(today + ChronoDuration::days(6));
    let date_label = date_tab
        .map(|t| t.label.clone())
        .unwrap_or_else(|| valid_from_date.format("%d.%m.%Y").to_string());
    let short_day = date_tab
        .map(|t| t.short_day_label.clone())
        .unwrap_or_else(|| "Aktüel".to_string());

    let valid_from_str = valid_from_date.format("%Y-%m-%d").to_string();
    let valid_until_str = valid_until_date.format("%Y-%m-%d").to_string();

    let mut batch = AktuelBatch::default();
    let mut skipped_rows = 0_usize;
    let mut seen_refs = HashSet::new();

    for card in doc.select(card_sel) {
        let Some(title) = clean_text(&card, title_selector()) else {
            skipped_rows += 1;
            tracing::warn!("ADAPTER_SCHEMA_DRIFT: BİM aktüel kart başlığı eksik, satır atlandı");
            continue;
        };

        let Some(promo_price_try) = parse_bim_price(&card) else {
            skipped_rows += 1;
            tracing::warn!(title = %title, "ADAPTER_SCHEMA_DRIFT: BİM aktüel kart fiyatı geçersiz/sıfır, satır atlandı");
            continue;
        };

        let brand = clean_text(&card, subtitle_selector());
        let gramaj_raw = clean_text(&card, gramaj_selector())
            .map(|g| g.trim_start_matches(['•', '-', ' ']).trim().to_string())
            .filter(|g| !g.is_empty());

        let full_title = match &brand {
            Some(b) if !fold_turkish_ascii(&title).starts_with(&fold_turkish_ascii(b)) => {
                format!("{b} {title}")
            }
            _ => title.clone(),
        };

        let qty = parse_quantity(gramaj_raw.as_deref(), &full_title);
        let (unit_price_try, unit_price_basis) = compute_unit_price(promo_price_try, &qty);

        let image_url = image_selector()
            .and_then(|sel| card.select(sel).next())
            .and_then(|img| {
                img.value()
                    .attr("src")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        img.value()
                            .attr("data-src")
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                    })
            })
            .and_then(normalize_bim_image_url);

        let external_ref = detail_link_selector()
            .and_then(|sel| card.select(sel).next())
            .and_then(|a| a.value().attr("href"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|href| href.to_string())
            .unwrap_or_else(|| fold_turkish_ascii(&full_title).replace(' ', "-"));

        if !seen_refs.insert(external_ref.clone()) {
            continue;
        }

        let id = format!(
            "bim:{}:{}",
            valid_from_str,
            fold_turkish_ascii(&external_ref).replace(' ', "-")
        );
        let badge_label = format!("{short_day} BİM {} ₺", format_badge_price(promo_price_try));

        batch.deals.push(AktuelDeal {
            id,
            chain: MarketChain::Bim,
            source_adapter: BIM_AKTUEL_SOURCE_ID.to_string(),
            external_ref,
            title: full_title.clone(),
            brand,
            canonical_name: fold_turkish_ascii(&full_title),
            unit_type: qty.unit_type,
            net_quantity: qty.net_quantity,
            pack_count: qty.pack_count,
            promo_price_try,
            unit_price_try,
            unit_price_basis,
            valid_from: valid_from_str.clone(),
            valid_until: Some(valid_until_str.clone()),
            date_label: date_label.clone(),
            badge_label,
            image_url,
            fetched_at: now_utc.to_string(),
        });
    }

    if skipped_rows > 0 {
        batch.warnings.push(
            AppError::new(
                ErrorCode::AdapterSchemaDrift,
                format!("BİM aktüel yanıtında {skipped_rows} eksik veya bozuk kart atlandı"),
                false,
            )
            .with_source(BIM_AKTUEL_SOURCE_ID),
        );
    }

    Ok(batch)
}

fn normalize_bim_image_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with("https://") {
        return Some(trimmed.to_string());
    }
    if let Some(rest) = trimmed.strip_prefix("http://") {
        return Some(format!("https://{rest}"));
    }
    if let Some(rest) = trimmed.strip_prefix("//") {
        return Some(format!("https://{rest}"));
    }
    if trimmed.starts_with('/') {
        return Some(format!("https://www.bim.com.tr{trimmed}"));
    }
    None
}

#[async_trait]
impl AktuelSourceAdapter for BimAktuelAdapter {
    fn source_id(&self) -> &'static str {
        BIM_AKTUEL_SOURCE_ID
    }

    async fn fetch_weekly_deals(
        &self,
        cancel: CancellationToken,
    ) -> Result<AktuelBatch, AppError> {
        let today = Utc::now().date_naive();
        let now_utc = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
        let root_html = self.fetch_html(&self.base_url, cancel.child_token()).await?;
        let tabs = parse_bim_date_tabs(&root_html, today);

        if tabs.is_empty() {
            return parse_bim_aktuel_page(&root_html, None, today, &now_utc);
        }

        let mut merged = AktuelBatch::default();
        let mut succeeded = 0_usize;

        for tab in tabs {
            let url = format!("{}?Bim_AktuelTarihKey={}", self.base_url, tab.key);
            match self.fetch_html(&url, cancel.child_token()).await {
                Ok(html) => match parse_bim_aktuel_page(&html, Some(&tab), today, &now_utc) {
                    Ok(batch) => {
                        succeeded += 1;
                        merged.deals.extend(batch.deals);
                        merged.warnings.extend(batch.warnings);
                    }
                    Err(err) => merged.warnings.push(err),
                },
                Err(err) => merged.warnings.push(err),
            }
        }

        if succeeded == 0 {
            return Err(merged.warnings.into_iter().next().unwrap_or_else(|| {
                AppError::new(
                    ErrorCode::NetOffline,
                    "BİM aktüel sekmeleri alınamadı",
                    true,
                )
                .with_source(BIM_AKTUEL_SOURCE_ID)
            }));
        }

        Ok(merged)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::models::{UnitPriceBasis, UnitType};

    const FIXTURE_VALID: &str = include_str!("../../tests/fixtures/bim_aktuel/valid.html");
    const FIXTURE_NULL: &str = include_str!("../../tests/fixtures/bim_aktuel/null_fields.html");
    const FIXTURE_MALFORMED: &str = include_str!("../../tests/fixtures/bim_aktuel/malformed.html");
    const FIXTURE_EMPTY: &str = include_str!("../../tests/fixtures/bim_aktuel/empty_stock.html");
    const FIXED_NOW: &str = "2026-12-26T19:00:00Z";

    #[test]
    fn parses_date_tabs_with_year_rollover_from_real_fixture() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 26).expect("valid date");
        let tabs = parse_bim_date_tabs(FIXTURE_VALID, today);
        assert!(!tabs.is_empty());
        assert!(tabs.len() <= MAX_TABS_TO_FETCH);

        // Yil devri kontrolu: 01 Ocak Cuma -> 2027-01-01 olmali
        let jan_tab = parse_bim_date_label("01 Ocak Cuma", today).expect("jan tab");
        assert_eq!(jan_tab.0, NaiveDate::from_ymd_opt(2027, 1, 1).expect("2027-01-01"));
        assert_eq!(jan_tab.2, "Cuma");
    }

    #[test]
    fn parses_valid_fixture_skipping_just_image_cards() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 26).expect("valid date");
        let tab = BimDateTab {
            key: "1739".to_string(),
            label: "25 Aralık Cuma".to_string(),
            valid_from: NaiveDate::from_ymd_opt(2026, 12, 25).expect("d"),
            valid_until: NaiveDate::from_ymd_opt(2026, 12, 31).expect("d2"),
            short_day_label: "Cuma".to_string(),
        };

        let batch = parse_bim_aktuel_page(FIXTURE_VALID, Some(&tab), today, FIXED_NOW)
            .expect("valid fixture gecmeli");
        // 6 gercek urun + 1 justImage elenmis olmali
        assert_eq!(batch.deals.len(), 6);
        assert!(batch.warnings.is_empty());

        let kasar = &batch.deals[0];
        assert_eq!(kasar.chain, MarketChain::Bim);
        assert_eq!(kasar.brand.as_deref(), Some("TEKSÜT"));
        assert_eq!(kasar.promo_price_try, 499.0);
        assert_eq!(kasar.unit_type, UnitType::Gram);
        assert_eq!(kasar.net_quantity, Some(1000.0));
        assert_eq!(kasar.unit_price_try, Some(499.0));
        assert_eq!(kasar.unit_price_basis, Some(UnitPriceBasis::Kg));
        assert_eq!(kasar.badge_label, "Cuma BİM 499 ₺");

        let milk = &batch.deals[1];
        assert_eq!(milk.promo_price_try, 49.5);
        assert_eq!(milk.badge_label, "Cuma BİM 49,50 ₺");
    }

    #[test]
    fn parses_null_fields_fixture_skipping_bad_prices_with_warning() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 26).expect("valid date");
        let batch = parse_bim_aktuel_page(FIXTURE_NULL, None, today, FIXED_NOW)
            .expect("null_fields tum sayfayi dusurmemeli");
        assert_eq!(batch.deals.len(), 2);
        assert!(batch.deals[1].brand.is_none());
        assert_eq!(batch.deals[1].unit_type, UnitType::Unknown);
        assert_eq!(batch.warnings.len(), 1);
        assert_eq!(batch.warnings[0].code, ErrorCode::AdapterSchemaDrift);
    }

    #[test]
    fn returns_schema_drift_on_malformed_fixture() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 26).expect("valid date");
        let err = parse_bim_aktuel_page(FIXTURE_MALFORMED, None, today, FIXED_NOW)
            .expect_err("malformed hata donmeli");
        assert_eq!(err.code, ErrorCode::AdapterSchemaDrift);
        assert_eq!(err.source.as_deref(), Some(BIM_AKTUEL_SOURCE_ID));
    }

    #[test]
    fn returns_empty_batch_on_empty_stock_fixture() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 26).expect("valid date");
        let batch = parse_bim_aktuel_page(FIXTURE_EMPTY, None, today, FIXED_NOW)
            .expect("empty_stock hata vermemeli");
        assert!(batch.deals.is_empty());
        assert!(batch.warnings.is_empty());
    }

    #[test]
    fn parses_turkish_kurus_without_multiplying_by_100() {
        assert_eq!(parse_bim_price_parts("289,00", ""), Some(289.0));
        assert_eq!(format_badge_price(289.0), "289");
        assert_ne!(parse_bim_price_parts("289,00", ""), Some(28900.0));

        assert_eq!(parse_bim_price_parts("245,00", "00"), Some(245.0));
        assert_ne!(parse_bim_price_parts("245,00", "00"), Some(24500.0));

        assert_eq!(parse_bim_price_parts("289,", "90"), Some(289.9));
        assert_eq!(format_badge_price(289.9), "289,90");

        assert_eq!(parse_bim_price_parts("1.249,50", ""), Some(1249.5));
        assert_eq!(parse_bim_price_parts("1.249,", "00"), Some(1249.0));
        assert_eq!(parse_bim_price_parts("289.50", ""), Some(289.5));
        assert_eq!(parse_bim_price_parts("289,00 ₺", "00"), Some(289.0));
    }

    #[test]
    fn parses_inline_and_nested_price_markup_correctly() {
        let html = r#"
        <div class="aktuelArea"><div class="productArea">
          <div class="product">
            <h2 class="subTitle">TEST</h2>
            <h2 class="title">Tereyağı</h2>
            <div class="gramajadet">• 500 g</div>
            <div class="priceArea">
              <div class="text quantify">289,00</div>
              <span class="curr">₺</span>
            </div>
            <a href="/aktuel-urunler/tereyagi/aktuel.aspx">Detay</a>
          </div>
          <div class="product">
            <h2 class="subTitle">TEST</h2>
            <h2 class="title">Kaşar Peyniri</h2>
            <div class="gramajadet">• 700 g</div>
            <div class="priceArea">
              <div class="text quantify">245,<span class="kusurArea"><span class="number">00</span></span></div>
              <span class="curr">₺</span>
            </div>
            <a href="/aktuel-urunler/kasar/aktuel.aspx">Detay</a>
          </div>
        </div></div>"#;

        let today = NaiveDate::from_ymd_opt(2026, 12, 26).expect("valid date");
        let tab = BimDateTab {
            key: "1739".to_string(),
            label: "25 Aralık Cuma".to_string(),
            valid_from: NaiveDate::from_ymd_opt(2026, 12, 25).expect("d"),
            valid_until: NaiveDate::from_ymd_opt(2026, 12, 31).expect("d2"),
            short_day_label: "Cuma".to_string(),
        };

        let batch = parse_bim_aktuel_page(html, Some(&tab), today, FIXED_NOW)
            .expect("html parse edilmeli");
        assert_eq!(batch.deals.len(), 2);
        assert_eq!(batch.deals[0].promo_price_try, 289.0);
        assert_eq!(batch.deals[0].badge_label, "Cuma BİM 289 ₺");
        assert_eq!(batch.deals[1].promo_price_try, 245.0);
        assert_eq!(batch.deals[1].badge_label, "Cuma BİM 245 ₺");
    }
}
