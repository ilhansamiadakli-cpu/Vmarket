pub mod bim_aktuel;
pub mod marketfiyati;
pub mod migros_aktuel;
pub mod sok_aktuel;

use crate::domain::models::{AktuelDeal, LocationProfile, PriceObservation, Product, Store};
use crate::domain::normalizer::fold_turkish_ascii;
use crate::error::AppError;
use async_trait::async_trait;
use futures::future::join_all;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

pub const ADAPTER_REQUEST_TIMEOUT_SECS: u64 = 6;
pub const ADAPTER_CONNECT_TIMEOUT_SECS: u64 = 3;

#[derive(Debug, Clone, Default)]
pub struct AdapterSearchBatch {
    pub stores: Vec<Store>,
    pub products: Vec<Product>,
    pub observations: Vec<PriceObservation>,
    pub warnings: Vec<AppError>,
}

#[derive(Debug, Clone, Default)]
pub struct AktuelBatch {
    pub deals: Vec<AktuelDeal>,
    pub warnings: Vec<AppError>,
    pub succeeded_sources: HashSet<String>,
}

#[async_trait]
pub trait AktuelSourceAdapter: Send + Sync {
    fn source_id(&self) -> &'static str;

    async fn fetch_weekly_deals(
        &self,
        cancel: CancellationToken,
    ) -> Result<AktuelBatch, AppError>;
}

/// Birden fazla haftalik aktuel adaptorunu kismi basari destegiyle paralel sorgular.
pub async fn fetch_aktuel_partial(
    adapters: &[Arc<dyn AktuelSourceAdapter>],
    cancel: CancellationToken,
) -> (AktuelBatch, usize) {
    let futures_vec = adapters.iter().map(|adapter| {
        let adapter = Arc::clone(adapter);
        let child_cancel = cancel.child_token();

        async move {
            let source_id = adapter.source_id();
            let result = tokio::time::timeout(
                Duration::from_secs(ADAPTER_REQUEST_TIMEOUT_SECS),
                adapter.fetch_weekly_deals(child_cancel),
            )
            .await;

            let outcome = match result {
                Ok(inner) => inner,
                Err(_) => Err(AppError::new(
                    crate::error::ErrorCode::NetTimeout,
                    format!(
                        "{source_id} aktüel isteği {ADAPTER_REQUEST_TIMEOUT_SECS} sn içinde yanıt vermedi"
                    ),
                    true,
                )
                .with_source(source_id)),
            };
            (source_id, outcome)
        }
    });

    let results = join_all(futures_vec).await;
    let mut merged = AktuelBatch::default();
    let mut succeeded = 0_usize;

    for (source_id, res) in results {
        match res {
            Ok(batch) => {
                succeeded += 1;
                merged.succeeded_sources.insert(source_id.to_string());
                merged.deals.extend(batch.deals);
                merged.warnings.extend(batch.warnings);
            }
            Err(err) => {
                let err = if err.source.is_none() {
                    err.with_source(source_id)
                } else {
                    err
                };
                merged.warnings.push(err);
            }
        }
    }

    (merged, succeeded)
}

fn strip_currency_markers(raw: &str) -> String {
    raw.replace('₺', "")
        .replace("TL", "")
        .replace("tl", "")
        .replace("Tl", "")
        .replace("tL", "")
}

/// Turkce fiyat metnini (binlik `.` ve kurus `,` ayraci ile, or. `"1.299,00 ₺"` veya `"289"` + `"00"`)
/// guvenli bicimde `f64` TRY degerine donusturur.
pub(crate) fn parse_tr_price_parts(int_raw: &str, frac_raw: &str) -> Option<f64> {
    let int_clean = strip_currency_markers(int_raw);
    let int_trimmed = int_clean.trim();
    if int_trimmed.is_empty() {
        return None;
    }

    let frac_clean = strip_currency_markers(frac_raw);
    let fallback_frac: String = frac_clean
        .chars()
        .filter(|c| c.is_ascii_digit())
        .take(2)
        .collect();

    let (int_digits, frac_digits) = if let Some((left, right)) = int_trimmed.rsplit_once(',') {
        let left_digits: String = left.chars().filter(|c| c.is_ascii_digit()).collect();
        let inline_frac: String = right
            .chars()
            .filter(|c| c.is_ascii_digit())
            .take(2)
            .collect();
        let chosen_frac = if inline_frac.is_empty() {
            fallback_frac
        } else {
            inline_frac
        };
        (left_digits, chosen_frac)
    } else if let Some((left, right)) = int_trimmed.rsplit_once('.') {
        let right_trimmed = right.trim();
        let is_decimal_dot = fallback_frac.is_empty()
            && !right_trimmed.is_empty()
            && right_trimmed.len() <= 2
            && right_trimmed.chars().all(|c| c.is_ascii_digit());
        if is_decimal_dot {
            let left_digits: String = left.chars().filter(|c| c.is_ascii_digit()).collect();
            (left_digits, right_trimmed.to_string())
        } else {
            let whole_digits: String = int_trimmed
                .chars()
                .filter(|c| c.is_ascii_digit())
                .collect();
            (whole_digits, fallback_frac)
        }
    } else {
        let whole_digits: String = int_trimmed
            .chars()
            .filter(|c| c.is_ascii_digit())
            .collect();
        (whole_digits, fallback_frac)
    };

    if int_digits.is_empty() {
        return None;
    }

    let composed = if frac_digits.is_empty() {
        int_digits
    } else {
        format!("{int_digits}.{frac_digits:0<2}")
    };

    let price = composed.parse::<f64>().ok()?;
    if price.is_finite() && price > 0.0 {
        Some((price * 100.0).round() / 100.0)
    } else {
        None
    }
}

pub(crate) fn format_tr_badge_price(price: f64) -> String {
    let rounded = (price * 100.0).round() / 100.0;
    if (rounded.fract()).abs() < 0.005 {
        format!("{:.0}", rounded)
    } else {
        format!("{rounded:.2}").replace('.', ",")
    }
}

pub(crate) fn tr_month_number(raw: &str) -> Option<u32> {
    match fold_turkish_ascii(raw).as_str() {
        "ocak" | "oca" => Some(1),
        "subat" | "sub" => Some(2),
        "mart" | "mar" => Some(3),
        "nisan" | "nis" => Some(4),
        "mayis" | "may" => Some(5),
        "haziran" | "haz" => Some(6),
        "temmuz" | "tem" => Some(7),
        "agustos" | "agu" => Some(8),
        "eylul" | "eyl" => Some(9),
        "ekim" | "eki" => Some(10),
        "kasim" | "kas" => Some(11),
        "aralik" | "ara" => Some(12),
        _ => None,
    }
}

pub(crate) fn tr_month_short(month: u32) -> &'static str {
    match month {
        1 => "Oca",
        2 => "Şub",
        3 => "Mar",
        4 => "Nis",
        5 => "May",
        6 => "Haz",
        7 => "Tem",
        8 => "Ağu",
        9 => "Eyl",
        10 => "Eki",
        11 => "Kas",
        _ => "Ara",
    }
}

#[async_trait]
pub trait MarketSourceAdapter: Send + Sync {
    fn source_id(&self) -> &'static str;

    async fn fetch_nearest_stores(
        &self,
        profile: &LocationProfile,
        cancel: CancellationToken,
    ) -> Result<Vec<Store>, AppError>;

    async fn search_by_depots(
        &self,
        query: &str,
        profile: &LocationProfile,
        depot_ids: &[String],
        cancel: CancellationToken,
    ) -> Result<AdapterSearchBatch, AppError>;
}

/// Birden fazla adaptoru kismi basari (partial degradation) destegiyle paralel sorgular.
/// Tek bir kaynagin zaman asimi veya cokmesi diger kaynaklarin sonucunu iptal etmez.
pub async fn search_adapters_partial(
    adapters: &[Arc<dyn MarketSourceAdapter>],
    query: &str,
    profile: &LocationProfile,
    depot_ids: &[String],
    cancel: CancellationToken,
) -> (AdapterSearchBatch, usize) {
    let futures_vec = adapters.iter().map(|adapter| {
        let adapter = Arc::clone(adapter);
        let query = query.to_string();
        let profile = profile.clone();
        let depot_ids = depot_ids.to_vec();
        let child_cancel = cancel.child_token();

        async move {
            let source_id = adapter.source_id();
            let result = tokio::time::timeout(
                Duration::from_secs(ADAPTER_REQUEST_TIMEOUT_SECS),
                adapter.search_by_depots(&query, &profile, &depot_ids, child_cancel),
            )
            .await;

            match result {
                Ok(inner) => inner,
                Err(_) => Err(AppError::new(
                    crate::error::ErrorCode::NetTimeout,
                    format!("{source_id} istegi {ADAPTER_REQUEST_TIMEOUT_SECS} sn icinde yanit vermedi"),
                    true,
                )
                .with_source(source_id)),
            }
        }
    });

    let results = join_all(futures_vec).await;
    let mut merged = AdapterSearchBatch::default();
    let mut succeeded = 0_usize;

    for res in results {
        match res {
            Ok(batch) => {
                succeeded += 1;
                merged.stores.extend(batch.stores);
                merged.products.extend(batch.products);
                merged.observations.extend(batch.observations);
                merged.warnings.extend(batch.warnings);
            }
            Err(err) => {
                merged.warnings.push(err);
            }
        }
    }

    (merged, succeeded)
}
