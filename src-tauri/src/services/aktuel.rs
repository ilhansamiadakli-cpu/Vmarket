use crate::adapters::{fetch_aktuel_partial, AktuelSourceAdapter};
use crate::domain::models::{
    AktuelBadge, AktuelDeal, AktuelListResponse, AktuelRefreshSummary, AktuelSyncState,
    BasketItemView, MarketChain, Product, ProductWithOffers, UnitType,
};
use crate::domain::normalizer::fold_turkish_ascii;
use crate::domain::optimizer::extract_core_keywords;
use crate::error::{AppError, ErrorCode};
use crate::storage::StorageRepository;
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub const AKTUEL_CACHE_TTL_HOURS: i64 = 6;
pub const AKTUEL_RETRY_COOLDOWN_MINS: i64 = 10;
const MAX_BADGES_PER_PRODUCT: usize = 2;

pub fn aktuel_synthetic_product_key(chain: MarketChain, external_ref: &str) -> String {
    let slug_ref = fold_turkish_ascii(external_ref)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("-");
    format!("aktuel:{}:{}", chain.as_db_str(), slug_ref)
}

pub struct AktuelService {
    repo: Arc<dyn StorageRepository>,
    adapters: Vec<Arc<dyn AktuelSourceAdapter>>,
}

impl AktuelService {
    pub fn new(
        repo: Arc<dyn StorageRepository>,
        adapters: Vec<Arc<dyn AktuelSourceAdapter>>,
    ) -> Self {
        Self { repo, adapters }
    }

    pub async fn refresh_if_needed(&self, force: bool) -> Result<AktuelRefreshSummary, AppError> {
        let now = Utc::now();
        let today_str = now.date_naive().format("%Y-%m-%d").to_string();

        if !force {
            let mut all_fresh = !self.adapters.is_empty();
            for adapter in &self.adapters {
                let fresh = self
                    .repo
                    .get_aktuel_sync_state(adapter.source_id())
                    .await?
                    .map(|state| {
                        DateTime::parse_from_rfc3339(&state.expires_at)
                            .map(|exp| exp.with_timezone(&Utc) > now)
                            .unwrap_or(false)
                    })
                    .unwrap_or(false);
                if !fresh {
                    all_fresh = false;
                    break;
                }
            }
            if all_fresh {
                let cached = self.repo.list_active_aktuel_deals(&today_str).await?;
                return Ok(AktuelRefreshSummary {
                    fetched_count: 0,
                    cached_count: cached.len(),
                    from_cache: true,
                    warnings: Vec::new(),
                });
            }
        }

        let cancel = CancellationToken::new();
        let (batch, succeeded) = fetch_aktuel_partial(&self.adapters, cancel).await;
        let now_iso = now.to_rfc3339_opts(SecondsFormat::Secs, true);
        let expires_iso = (now + Duration::hours(AKTUEL_CACHE_TTL_HOURS))
            .to_rfc3339_opts(SecondsFormat::Secs, true);
        let retry_expires_iso = (now + Duration::minutes(AKTUEL_RETRY_COOLDOWN_MINS))
            .to_rfc3339_opts(SecondsFormat::Secs, true);

        let mut fetched_count = 0_usize;
        for adapter in &self.adapters {
            let source_id = adapter.source_id();
            let adapter_succeeded = batch.succeeded_sources.contains(source_id);
            let owned: Vec<AktuelDeal> = batch
                .deals
                .iter()
                .filter(|d| d.source_adapter == source_id)
                .cloned()
                .collect();
            let last_error_code = batch
                .warnings
                .iter()
                .find(|w| w.source.as_deref() == Some(source_id))
                .map(|w| format!("{:?}", w.code));

            if adapter_succeeded && !(owned.is_empty() && last_error_code.is_some()) {
                if !owned.is_empty() {
                    fetched_count += self.repo.upsert_aktuel_deals(source_id, &owned).await?;
                }
                let _ = self
                    .repo
                    .put_aktuel_sync_state(&AktuelSyncState {
                        source_adapter: source_id.to_string(),
                        last_fetched_at: now_iso.clone(),
                        expires_at: expires_iso.clone(),
                        item_count: owned.len(),
                        last_error_code,
                    })
                    .await;
            } else {
                tracing::warn!(
                    source = source_id,
                    error_code = ?last_error_code,
                    "Aktuel adaptoru basarisiz, kisa yeniden deneme beklemesi ayarlandi"
                );
                let _ = self
                    .repo
                    .put_aktuel_sync_state(&AktuelSyncState {
                        source_adapter: source_id.to_string(),
                        last_fetched_at: now_iso.clone(),
                        expires_at: retry_expires_iso.clone(),
                        item_count: 0,
                        last_error_code,
                    })
                    .await;
            }
        }

        let cached = self.repo.list_active_aktuel_deals(&today_str).await?;
        Ok(AktuelRefreshSummary {
            fetched_count,
            cached_count: cached.len(),
            from_cache: succeeded == 0,
            warnings: batch.warnings,
        })
    }

    pub async fn list_deals(
        &self,
        chain: Option<MarketChain>,
    ) -> Result<AktuelListResponse, AppError> {
        let today = Utc::now().date_naive().format("%Y-%m-%d").to_string();
        let mut deals = self.repo.list_active_aktuel_deals(&today).await?;
        if let Some(target_chain) = chain {
            deals.retain(|d| d.chain == target_chain);
        }
        let sync_states = self.repo.list_aktuel_sync_states().await?;
        Ok(AktuelListResponse { deals, sync_states })
    }

    /// Secenek A: Bir aktuel firsati once yerel katalogda yuksek guvenli eslesen bir urune baglar;
    /// eslesme yoksa `aktuel:<chain>:<ref>` anahtariyla `products` tablosuna ekler.
    pub async fn resolve_or_upsert_aktuel_product(
        &self,
        deal_id: &str,
    ) -> Result<String, AppError> {
        let deal = self
            .repo
            .get_aktuel_deal_by_id(deal_id)
            .await?
            .ok_or_else(|| {
                AppError::new(
                    ErrorCode::OptPartialStock,
                    "Aktüel fırsat bulunamadı",
                    false,
                )
                .with_source("aktuel")
            })?;

        let active_profile_id = self
            .repo
            .get_active_location_profile()
            .await?
            .map(|p| p.id)
            .unwrap_or_default();

        let d_brand = deal
            .brand
            .as_deref()
            .map(fold_turkish_ascii)
            .filter(|b| !b.is_empty());
        let d_keywords = extract_core_keywords(&deal.title, deal.brand.as_deref());

        let mut query_terms: Vec<String> = Vec::new();
        if let Some(ref b) = d_brand {
            query_terms.push(b.clone());
        }
        let mut sorted_kw: Vec<&String> = d_keywords.iter().collect();
        sorted_kw.sort();
        for kw in sorted_kw.into_iter().take(3) {
            if !query_terms.iter().any(|t| t == kw) {
                query_terms.push(kw.clone());
            }
        }
        let fts_query = if query_terms.is_empty() {
            deal.title.clone()
        } else {
            query_terms.join(" ")
        };

        let candidates = self
            .repo
            .search_local_products_fts(&fts_query, &active_profile_id, 20)
            .await
            .unwrap_or_default();

        let mut best_match: Option<(bool, f64, f64, String)> = None;
        for cand in candidates {
            let p = &cand.product;
            if deal.unit_type != UnitType::Unknown
                && p.unit_type != UnitType::Unknown
                && p.unit_type != deal.unit_type
            {
                continue;
            }

            let qty_diff_ratio = match (deal.net_quantity, p.net_quantity) {
                (Some(dq), Some(pq)) if dq > 0.0 && pq > 0.0 => {
                    let ratio = (dq - pq).abs() / dq;
                    if ratio > 0.10 {
                        continue;
                    }
                    ratio
                }
                (None, None) => 0.0,
                _ => continue,
            };

            let p_brand = p
                .brand
                .as_deref()
                .map(fold_turkish_ascii)
                .filter(|b| !b.is_empty());

            let brand_matched = match (&d_brand, &p_brand) {
                (Some(db), Some(pb)) => {
                    if db != pb {
                        continue;
                    }
                    true
                }
                _ => false,
            };

            let p_keywords = extract_core_keywords(&p.title, p.brand.as_deref());
            if d_keywords.is_empty() || p_keywords.is_empty() {
                continue;
            }
            let overlap = d_keywords.intersection(&p_keywords).count();
            let denom = d_keywords.len().max(p_keywords.len()).max(1) as f64;
            let coverage = overlap as f64 / denom;

            let high_confidence = if brand_matched {
                overlap >= 2 || (overlap >= 1 && coverage >= 0.65)
            } else {
                overlap >= 2 && coverage >= 0.75
            };
            if !high_confidence {
                continue;
            }

            let is_real_catalog = !p.product_key.starts_with("aktuel:");
            let replace = match &best_match {
                None => true,
                Some((best_real, best_cov, best_qdiff, _)) => {
                    (is_real_catalog, coverage, -qty_diff_ratio)
                        > (*best_real, *best_cov, -*best_qdiff)
                }
            };
            if replace {
                best_match = Some((
                    is_real_catalog,
                    coverage,
                    qty_diff_ratio,
                    p.product_key.clone(),
                ));
            }
        }

        if let Some((_, _, _, matched_key)) = best_match {
            return Ok(matched_key);
        }

        let product_key = aktuel_synthetic_product_key(deal.chain, &deal.external_ref);
        let now_iso = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);

        let synthetic = Product {
            product_key: product_key.clone(),
            barcode: None,
            title: deal.title,
            brand: deal.brand,
            canonical_name: deal.canonical_name,
            canonical_category: None,
            unit_type: deal.unit_type,
            net_quantity: deal.net_quantity,
            pack_count: deal.pack_count.max(1),
            image_url: deal.image_url,
            source_adapter: deal.source_adapter,
            first_seen_at: now_iso.clone(),
            updated_at: now_iso,
        };
        self.repo.upsert_products(&[synthetic]).await?;
        Ok(product_key)
    }

    pub async fn attach_badges_to_products(
        &self,
        products: &mut [ProductWithOffers],
    ) {
        if products.is_empty() {
            return;
        }
        let today = Utc::now().date_naive().format("%Y-%m-%d").to_string();
        let Ok(deals) = self.repo.list_active_aktuel_deals(&today).await else {
            return;
        };
        if deals.is_empty() {
            return;
        }
        for item in products.iter_mut() {
            item.aktuel_badges = match_aktuel_badges(
                &item.product.title,
                item.product.brand.as_deref(),
                item.product.unit_type,
                item.product.net_quantity,
                &deals,
            );
        }
    }

    pub async fn attach_badges_to_basket(&self, items: &mut [BasketItemView]) {
        if items.is_empty() {
            return;
        }
        let today = Utc::now().date_naive().format("%Y-%m-%d").to_string();
        let Ok(deals) = self.repo.list_active_aktuel_deals(&today).await else {
            return;
        };
        if deals.is_empty() {
            return;
        }
        for entry in items.iter_mut() {
            entry.aktuel_badges = match_aktuel_badges(
                &entry.product.title,
                entry.product.brand.as_deref(),
                entry.product.unit_type,
                entry.product.net_quantity,
                &deals,
            );
        }
    }
}

fn format_qty_suffix(unit_type: UnitType, net_qty: Option<f64>) -> Option<String> {
    let q = net_qty.filter(|v| v.is_finite() && *v > 0.0)?;
    match unit_type {
        UnitType::Gram => {
            if q >= 1000.0 && (q % 1000.0).abs() < 0.01 {
                Some(format!("{:.0} kg", q / 1000.0))
            } else {
                Some(format!("{:.0} g", q))
            }
        }
        UnitType::Milliliter => {
            if q >= 1000.0 && (q % 1000.0).abs() < 0.01 {
                Some(format!("{:.0} L", q / 1000.0))
            } else {
                Some(format!("{:.0} ml", q))
            }
        }
        UnitType::Piece => Some(format!("{:.0} adet", q)),
        UnitType::Unknown => None,
    }
}

pub fn match_aktuel_badges(
    product_title: &str,
    product_brand: Option<&str>,
    product_unit_type: UnitType,
    product_net_qty: Option<f64>,
    deals: &[AktuelDeal],
) -> Vec<AktuelBadge> {
    let p_brand = product_brand
        .map(fold_turkish_ascii)
        .filter(|b| !b.is_empty());
    let p_keywords = extract_core_keywords(product_title, product_brand);
    if p_keywords.is_empty() {
        return Vec::new();
    }

    let mut matched = Vec::new();
    for deal in deals {
        if product_unit_type != UnitType::Unknown
            && deal.unit_type != UnitType::Unknown
            && deal.unit_type != product_unit_type
        {
            continue;
        }

        let d_brand = deal
            .brand
            .as_deref()
            .map(fold_turkish_ascii)
            .filter(|b| !b.is_empty());
        let brand_match = matches!((&p_brand, &d_brand), (Some(pb), Some(db)) if pb == db);

        let d_keywords = extract_core_keywords(&deal.title, deal.brand.as_deref());
        if d_keywords.is_empty() {
            continue;
        }

        let overlap = p_keywords.intersection(&d_keywords).count();
        let coverage = overlap as f64 / p_keywords.len().min(d_keywords.len()) as f64;

        let is_match = if brand_match {
            overlap >= 1
        } else {
            overlap >= 2 && coverage >= 0.60
        };

        if !is_match {
            continue;
        }

        let qty_differs = match (product_net_qty, deal.net_quantity) {
            (Some(pq), Some(dq)) if pq > 0.0 => ((dq - pq).abs() / pq) > 0.05,
            _ => false,
        };

        let badge_label = if qty_differs {
            match format_qty_suffix(deal.unit_type, deal.net_quantity) {
                Some(suffix) => format!("{} · {suffix}", deal.badge_label),
                None => deal.badge_label.clone(),
            }
        } else {
            deal.badge_label.clone()
        };

        matched.push(AktuelBadge {
            id: deal.id.clone(),
            chain: deal.chain,
            title: deal.title.clone(),
            promo_price_try: deal.promo_price_try,
            unit_price_try: deal.unit_price_try,
            unit_price_basis: deal.unit_price_basis,
            valid_from: deal.valid_from.clone(),
            date_label: deal.date_label.clone(),
            badge_label,
        });

        if matched.len() >= MAX_BADGES_PER_PRODUCT {
            break;
        }
    }

    matched
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::models::{MarketChain, UnitPriceBasis};

    #[test]
    fn matches_brand_and_keyword_and_appends_qty_when_different() {
        let deal = AktuelDeal {
            id: "bim:2026-12-25:kasar".to_string(),
            chain: MarketChain::Bim,
            source_adapter: "bim_aktuel".to_string(),
            external_ref: "kasar".to_string(),
            title: "TEKSÜT TAM YAĞLI TAZE KAŞAR PEYNİRİ 1000 G".to_string(),
            brand: Some("TEKSÜT".to_string()),
            canonical_name: fold_turkish_ascii("TEKSÜT TAM YAĞLI TAZE KAŞAR PEYNİRİ 1000 G"),
            unit_type: UnitType::Gram,
            net_quantity: Some(1000.0),
            pack_count: 1,
            promo_price_try: 499.0,
            unit_price_try: Some(499.0),
            unit_price_basis: Some(UnitPriceBasis::Kg),
            valid_from: "2026-12-25".to_string(),
            valid_until: Some("2026-12-31".to_string()),
            date_label: "25 Aralık Cuma".to_string(),
            badge_label: "Cuma BİM 499 ₺".to_string(),
            image_url: None,
            fetched_at: "2026-12-26T10:00:00Z".to_string(),
        };

        let same_size = match_aktuel_badges(
            "Teksüt Kaşar Peyniri 1 Kg",
            Some("Teksüt"),
            UnitType::Gram,
            Some(1000.0),
            &[deal.clone()],
        );
        assert_eq!(same_size.len(), 1);
        assert_eq!(same_size[0].badge_label, "Cuma BİM 499 ₺");

        let diff_size = match_aktuel_badges(
            "Teksüt Kaşar Peyniri 700 Gr",
            Some("Teksüt"),
            UnitType::Gram,
            Some(700.0),
            &[deal.clone()],
        );
        assert_eq!(diff_size.len(), 1);
        assert_eq!(diff_size[0].badge_label, "Cuma BİM 499 ₺ · 1 kg");

        let unrelated = match_aktuel_badges(
            "Sütaş Tam Yağlı Süt 1 L",
            Some("Sütaş"),
            UnitType::Milliliter,
            Some(1000.0),
            &[deal],
        );
        assert!(unrelated.is_empty());
    }

    struct OkAktuelAdapter {
        deal: AktuelDeal,
    }

    #[async_trait::async_trait]
    impl AktuelSourceAdapter for OkAktuelAdapter {
        fn source_id(&self) -> &'static str {
            "ok_aktuel"
        }

        async fn fetch_weekly_deals(
            &self,
            _cancel: CancellationToken,
        ) -> Result<crate::adapters::AktuelBatch, AppError> {
            let mut batch = crate::adapters::AktuelBatch::default();
            batch.deals.push(self.deal.clone());
            Ok(batch)
        }
    }

    struct ErrAktuelAdapter;

    #[async_trait::async_trait]
    impl AktuelSourceAdapter for ErrAktuelAdapter {
        fn source_id(&self) -> &'static str {
            "err_aktuel"
        }

        async fn fetch_weekly_deals(
            &self,
            _cancel: CancellationToken,
        ) -> Result<crate::adapters::AktuelBatch, AppError> {
            Err(AppError::new(
                crate::error::ErrorCode::NetTimeout,
                "aktuel zaman asimi",
                true,
            )
            .with_source("err_aktuel"))
        }
    }

    #[tokio::test]
    async fn refresh_sets_short_retry_cooldown_only_for_failed_adapter() {
        use crate::storage::sqlite::SqliteRepository;

        let repo: Arc<dyn StorageRepository> =
            Arc::new(SqliteRepository::open_in_memory().expect("in-memory db"));
        let today = Utc::now().date_naive().format("%Y-%m-%d").to_string();
        let deal = AktuelDeal {
            id: "ok:deal:1".to_string(),
            chain: MarketChain::Bim,
            source_adapter: "ok_aktuel".to_string(),
            external_ref: "deal-1".to_string(),
            title: "TEKSÜT KAŞAR 1000 G".to_string(),
            brand: Some("TEKSÜT".to_string()),
            canonical_name: fold_turkish_ascii("TEKSÜT KAŞAR 1000 G"),
            unit_type: UnitType::Gram,
            net_quantity: Some(1000.0),
            pack_count: 1,
            promo_price_try: 499.0,
            unit_price_try: Some(499.0),
            unit_price_basis: Some(UnitPriceBasis::Kg),
            valid_from: today.clone(),
            valid_until: Some(today),
            date_label: "Cuma".to_string(),
            badge_label: "Cuma BİM 499 ₺".to_string(),
            image_url: None,
            fetched_at: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
        };

        let adapters: Vec<Arc<dyn AktuelSourceAdapter>> = vec![
            Arc::new(OkAktuelAdapter { deal }),
            Arc::new(ErrAktuelAdapter),
        ];
        let service = AktuelService::new(Arc::clone(&repo), adapters);

        let before = Utc::now();
        let summary = service.refresh_if_needed(false).await.expect("refresh");
        assert_eq!(summary.fetched_count, 1);
        assert!(!summary.from_cache);
        assert_eq!(summary.warnings.len(), 1);

        let ok_state = repo
            .get_aktuel_sync_state("ok_aktuel")
            .await
            .expect("ok state query")
            .expect("ok state present");
        let ok_exp = DateTime::parse_from_rfc3339(&ok_state.expires_at)
            .expect("ok expires_at")
            .with_timezone(&Utc);
        assert!(
            ok_exp >= before + Duration::hours(AKTUEL_CACHE_TTL_HOURS) - Duration::seconds(5),
            "basarili adaptor 6 saat TTL almali"
        );
        assert_eq!(ok_state.item_count, 1);
        assert!(ok_state.last_error_code.is_none());

        let err_state = repo
            .get_aktuel_sync_state("err_aktuel")
            .await
            .expect("err state query")
            .expect("err state present");
        let err_exp = DateTime::parse_from_rfc3339(&err_state.expires_at)
            .expect("err expires_at")
            .with_timezone(&Utc);
        assert!(
            err_exp <= before + Duration::minutes(AKTUEL_RETRY_COOLDOWN_MINS + 1),
            "basarisiz adaptor 6 saat ileriye kilitlenmemeli"
        );
        assert_eq!(err_state.item_count, 0);
        assert_eq!(err_state.last_error_code.as_deref(), Some("NetTimeout"));
    }

    #[tokio::test]
    async fn resolve_or_upsert_links_existing_catalog_product_and_creates_synthetic_when_missing() {
        use crate::storage::sqlite::SqliteRepository;

        let repo: Arc<dyn StorageRepository> =
            Arc::new(SqliteRepository::open_in_memory().expect("in-memory db"));
        let now = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
        let today = Utc::now().date_naive().format("%Y-%m-%d").to_string();

        // Yerel katalogda mevcut urun: Teksut Tam Yagli Taze Kasar Peyniri 1 Kg
        repo.upsert_products(&[Product {
            product_key: "p-teksut-kasar-1kg".to_string(),
            barcode: None,
            title: "Teksüt Tam Yağlı Taze Kaşar Peyniri 1 Kg".to_string(),
            brand: Some("Teksüt".to_string()),
            canonical_name: fold_turkish_ascii("Teksüt Tam Yağlı Taze Kaşar Peyniri 1 Kg"),
            canonical_category: Some("Peynir".to_string()),
            unit_type: UnitType::Gram,
            net_quantity: Some(1000.0),
            pack_count: 1,
            image_url: None,
            source_adapter: "marketfiyati".to_string(),
            first_seen_at: now.clone(),
            updated_at: now.clone(),
        }])
        .await
        .expect("seed catalog");

        let matching_deal = AktuelDeal {
            id: "bim:2026-12-27:kasar-1".to_string(),
            chain: MarketChain::Bim,
            source_adapter: "bim_aktuel".to_string(),
            external_ref: "kasar-1".to_string(),
            title: "TEKSÜT TAM YAĞLI TAZE KAŞAR PEYNİRİ 1000 G".to_string(),
            brand: Some("TEKSÜT".to_string()),
            canonical_name: fold_turkish_ascii("TEKSÜT TAM YAĞLI TAZE KAŞAR PEYNİRİ 1000 G"),
            unit_type: UnitType::Gram,
            net_quantity: Some(1000.0),
            pack_count: 1,
            promo_price_try: 499.0,
            unit_price_try: Some(499.0),
            unit_price_basis: Some(UnitPriceBasis::Kg),
            valid_from: today.clone(),
            valid_until: Some(today.clone()),
            date_label: "Cuma".to_string(),
            badge_label: "Cuma BİM 499 ₺".to_string(),
            image_url: None,
            fetched_at: now.clone(),
        };

        let unmatched_deal = AktuelDeal {
            id: "sok:2026-12-27:867144".to_string(),
            chain: MarketChain::Sok,
            source_adapter: "sok_aktuel".to_string(),
            external_ref: "867144".to_string(),
            title: "Bahs. Whey Protein Tozu 406 g".to_string(),
            brand: None,
            canonical_name: fold_turkish_ascii("Bahs. Whey Protein Tozu 406 g"),
            unit_type: UnitType::Gram,
            net_quantity: Some(406.0),
            pack_count: 1,
            promo_price_try: 899.0,
            unit_price_try: Some(2214.29),
            unit_price_basis: Some(UnitPriceBasis::Kg),
            valid_from: today.clone(),
            valid_until: Some(today),
            date_label: "ŞOK İndirim".to_string(),
            badge_label: "ŞOK 899 ₺".to_string(),
            image_url: None,
            fetched_at: now,
        };

        repo.upsert_aktuel_deals("bim_aktuel", &[matching_deal])
            .await
            .expect("upsert bim");
        repo.upsert_aktuel_deals("sok_aktuel", &[unmatched_deal])
            .await
            .expect("upsert sok");

        let service = AktuelService::new(Arc::clone(&repo), Vec::new());

        // 1. Mevcut katalog urunune baglanmali
        let linked_key = service
            .resolve_or_upsert_aktuel_product("bim:2026-12-27:kasar-1")
            .await
            .expect("resolve existing");
        assert_eq!(linked_key, "p-teksut-kasar-1kg");

        // 2. Katalogda olmayan firsat aktuel:SOK:867144 olarak eklenip sepete ve sablona eklenebilmeli
        let created_key = service
            .resolve_or_upsert_aktuel_product("sok:2026-12-27:867144")
            .await
            .expect("resolve new");
        assert_eq!(created_key, "aktuel:SOK:867144");

        let basket_item = repo
            .add_basket_item(&created_key, 2, None)
            .await
            .expect("add synthetic to basket");
        assert_eq!(basket_item.product_key, "aktuel:SOK:867144");
        assert_eq!(basket_item.quantity, 2);

        let empty_keys: Vec<String> = Vec::new();
        let tpl = repo
            .save_basket_as_template("Firsatlar", Some(&empty_keys))
            .await
            .expect("create empty template");
        let updated_tpl = repo
            .add_template_item(&tpl.id, &created_key, 1, None)
            .await
            .expect("add synthetic to template");
        assert_eq!(updated_tpl.items.len(), 1);
        assert_eq!(updated_tpl.items[0].product_key, "aktuel:SOK:867144");

        // 3. list_deals zincir filtresiyle calismali
        let sok_only = service
            .list_deals(Some(MarketChain::Sok))
            .await
            .expect("list sok");
        assert_eq!(sok_only.deals.len(), 1);
        assert_eq!(sok_only.deals[0].chain, MarketChain::Sok);
    }
}
