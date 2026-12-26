use crate::domain::models::{
    BasketItem, BasketItemView, BasketOptimizationResult, MarketChain, OptimizerSettings,
    OptimizerSettingsInput, UpdateBasketItemInput,
};
use crate::domain::optimizer::optimize_basket_pure;
use crate::error::{AppError, ErrorCode};
use crate::services::aktuel::AktuelService;
use crate::services::search::SearchService;
use crate::storage::StorageRepository;
use chrono::{SecondsFormat, Utc};
use std::collections::HashSet;
use std::sync::Arc;

pub struct BasketService {
    repo: Arc<dyn StorageRepository>,
    search: Arc<SearchService>,
    aktuel: Option<Arc<AktuelService>>,
}

impl BasketService {
    pub fn new(repo: Arc<dyn StorageRepository>, search: Arc<SearchService>) -> Self {
        Self {
            repo,
            search,
            aktuel: None,
        }
    }

    pub fn with_aktuel(mut self, aktuel: Arc<AktuelService>) -> Self {
        self.aktuel = Some(aktuel);
        self
    }

    pub async fn list_items(&self) -> Result<Vec<BasketItemView>, AppError> {
        let profile_id = self
            .repo
            .get_active_location_profile()
            .await?
            .map(|p| p.id);
        let mut items = self.repo.list_basket_items(profile_id.as_deref()).await?;
        if let Some(aktuel) = &self.aktuel {
            aktuel.attach_badges_to_basket(&mut items).await;
        }
        Ok(items)
    }

    pub async fn add_item(
        &self,
        product_key: &str,
        quantity: u32,
        note: Option<&str>,
    ) -> Result<BasketItem, AppError> {
        if product_key.trim().is_empty() {
            return Err(AppError::new(
                ErrorCode::OptPartialStock,
                "Ürün anahtarı boş olamaz",
                false,
            ));
        }
        self.repo.add_basket_item(product_key, quantity, note).await
    }

    pub async fn update_item(&self, input: UpdateBasketItemInput) -> Result<BasketItem, AppError> {
        let note_update = if input.clear_note.unwrap_or(false) {
            Some(None)
        } else {
            input.note.map(Some)
        };
        self.repo
            .update_basket_item(&input.item_id, input.quantity, note_update, input.is_checked)
            .await
    }

    pub async fn remove_item(&self, item_id: &str) -> Result<(), AppError> {
        self.repo.remove_basket_item(item_id).await
    }

    pub async fn clear_checked(&self) -> Result<usize, AppError> {
        self.repo.clear_checked_basket_items().await
    }

    pub async fn get_settings(&self) -> Result<OptimizerSettings, AppError> {
        self.repo.get_optimizer_settings().await
    }

    pub async fn save_settings(
        &self,
        input: OptimizerSettingsInput,
    ) -> Result<OptimizerSettings, AppError> {
        let now = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
        let settings = OptimizerSettings {
            max_stores: input.max_stores.clamp(1, 4),
            min_savings_try: if input.min_savings_try.is_finite() {
                input.min_savings_try.max(0.0)
            } else {
                50.0
            },
            updated_at: now,
        };
        self.repo.save_optimizer_settings(settings).await
    }

    pub async fn optimize(&self) -> Result<BasketOptimizationResult, AppError> {
        let profile = self
            .repo
            .get_active_location_profile()
            .await?
            .ok_or_else(|| {
                AppError::new(
                    ErrorCode::LocationNoBranch,
                    "Sepet optimizasyonu için önce bir konum profili seçin",
                    false,
                )
            })?;

        let settings = self.repo.get_optimizer_settings().await?;
        let basket_items = self.repo.list_basket_items(Some(&profile.id)).await?;

        if basket_items.is_empty() {
            return Ok(optimize_basket_pure(
                &profile.id,
                &[],
                &[],
                &[],
                &settings,
            ));
        }

        let mut categories = Vec::new();
        let mut seen_cats = HashSet::new();
        let mut product_keys = Vec::with_capacity(basket_items.len());

        for bitem in &basket_items {
            product_keys.push(bitem.product.product_key.clone());
            if let Some(cat) = bitem.product.canonical_category.as_deref() {
                let trimmed = cat.trim();
                if !trimmed.is_empty() && seen_cats.insert(trimmed.to_string()) {
                    categories.push(trimmed.to_string());
                }
            }
        }

        let catalog = self
            .repo
            .get_profile_catalog_offers(&profile.id, &categories, &product_keys)
            .await?;

        let mut available_chains: Vec<MarketChain> = Vec::new();
        let cached_stores = self
            .repo
            .get_cached_stores_for_profile(&profile.id, 24 * 7)
            .await
            .unwrap_or_default();
        for store in cached_stores {
            if !available_chains.contains(&store.chain) {
                available_chains.push(store.chain);
            }
        }

        Ok(optimize_basket_pure(
            &profile.id,
            &basket_items,
            &catalog,
            &available_chains,
            &settings,
        ))
    }

    pub async fn refresh_prices(&self) -> Result<BasketOptimizationResult, AppError> {
        let profile = self
            .repo
            .get_active_location_profile()
            .await?
            .ok_or_else(|| {
                AppError::new(
                    ErrorCode::LocationNoBranch,
                    "Fiyat güncellemek için önce bir konum profili seçin",
                    false,
                )
            })?;

        let basket_items = self.repo.list_basket_items(Some(&profile.id)).await?;
        let mut refresh_warnings = Vec::new();
        let mut seen_queries = HashSet::new();

        for bitem in &basket_items {
            let query = bitem.product.canonical_name.clone();
            if query.is_empty() || !seen_queries.insert(query) {
                continue;
            }
            if let Err(err) = self.search.search(&bitem.product.title, true).await {
                refresh_warnings.push(err);
            }
        }

        let mut result = self.optimize().await?;
        for w in refresh_warnings {
            if !result.warnings.iter().any(|existing| existing.code == w.code && existing.source == w.source) {
                result.warnings.push(w);
            }
        }
        Ok(result)
    }
}
