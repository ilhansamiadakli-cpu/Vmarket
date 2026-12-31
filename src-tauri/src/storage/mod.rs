pub mod sqlite;

use crate::domain::models::{
    AktuelDeal, AktuelSyncState, BackupImportMode, BackupImportSummary, BasketItem,
    BasketItemView, BasketTemplateView, DeltaWriteSummary, InteractionKind, LocalBackupPayload,
    LocationProfile, OptimizerSettings, PriceHistoryPoint, PriceObservation, Product,
    ProductWithOffers, SearchCacheEntry, Store, SyncChangeSet, SyncStateRecord, TopQueryItem,
};
use crate::error::AppError;
use async_trait::async_trait;

#[async_trait]
pub trait StorageRepository: Send + Sync {
    // Konum Profilleri
    async fn list_location_profiles(&self) -> Result<Vec<LocationProfile>, AppError>;
    async fn get_active_location_profile(&self) -> Result<Option<LocationProfile>, AppError>;
    async fn upsert_location_profile(
        &self,
        profile: LocationProfile,
    ) -> Result<LocationProfile, AppError>;
    async fn set_active_location_profile(
        &self,
        profile_id: &str,
    ) -> Result<LocationProfile, AppError>;
    async fn delete_location_profile(&self, profile_id: &str) -> Result<(), AppError>;

    // Subeler ve 24 Saat Onbellek
    async fn get_cached_stores_for_profile(
        &self,
        profile_id: &str,
        max_age_hours: i64,
    ) -> Result<Vec<Store>, AppError>;
    async fn upsert_stores(&self, stores: &[Store]) -> Result<(), AppError>;

    // Katalog ve FTS5 Yerel Arama
    async fn upsert_products(&self, products: &[Product]) -> Result<(), AppError>;
    async fn search_local_products_fts(
        &self,
        query: &str,
        location_profile_id: &str,
        limit: usize,
    ) -> Result<Vec<ProductWithOffers>, AppError>;

    // Delta Append-Only Fiyat Gecmisi
    async fn record_price_observations(
        &self,
        observations: &[PriceObservation],
    ) -> Result<DeltaWriteSummary, AppError>;
    async fn get_latest_offers_for_products(
        &self,
        product_keys: &[String],
        location_profile_id: &str,
    ) -> Result<Vec<ProductWithOffers>, AppError>;
    async fn get_price_history(
        &self,
        product_key: &str,
        days: u32,
    ) -> Result<Vec<PriceHistoryPoint>, AppError>;

    // Hibrit Arama TTL Onbellegi & Ilk 20
    async fn get_search_cache(
        &self,
        location_profile_id: &str,
        normalized_query: &str,
    ) -> Result<Option<SearchCacheEntry>, AppError>;
    async fn put_search_cache(&self, entry: &SearchCacheEntry) -> Result<(), AppError>;
    async fn record_query_interaction(
        &self,
        normalized_query: &str,
        display_label: &str,
        product_key: Option<&str>,
        kind: InteractionKind,
    ) -> Result<(), AppError>;
    async fn get_top_queries(&self, limit: usize) -> Result<Vec<TopQueryItem>, AppError>;

    // Market Defteri / Sepet
    async fn list_basket_items(
        &self,
        location_profile_id: Option<&str>,
    ) -> Result<Vec<BasketItemView>, AppError>;
    async fn add_basket_item(
        &self,
        product_key: &str,
        quantity: u32,
        note: Option<&str>,
    ) -> Result<BasketItem, AppError>;
    async fn update_basket_item(
        &self,
        item_id: &str,
        quantity: Option<u32>,
        note: Option<Option<String>>,
        is_checked: Option<bool>,
    ) -> Result<BasketItem, AppError>;
    async fn remove_basket_item(&self, item_id: &str) -> Result<(), AppError>;
    async fn clear_checked_basket_items(&self) -> Result<usize, AppError>;

    // Market Defteri Sablonlari
    async fn list_basket_templates(&self) -> Result<Vec<BasketTemplateView>, AppError>;
    async fn save_basket_as_template(
        &self,
        name: &str,
        product_keys: Option<&[String]>,
    ) -> Result<BasketTemplateView, AppError>;
    async fn apply_basket_template(
        &self,
        template_id: &str,
        product_keys: Option<&[String]>,
    ) -> Result<usize, AppError>;
    async fn add_template_item(
        &self,
        template_id: &str,
        product_key: &str,
        quantity: u32,
        note: Option<&str>,
    ) -> Result<BasketTemplateView, AppError>;
    async fn remove_template_item(
        &self,
        template_id: &str,
        product_key: &str,
    ) -> Result<(), AppError>;
    async fn delete_basket_template(&self, template_id: &str) -> Result<(), AppError>;

    // Optimizasyon Ayarlari ve Muadil Aday Havuzu
    async fn get_optimizer_settings(&self) -> Result<OptimizerSettings, AppError>;
    async fn save_optimizer_settings(
        &self,
        settings: OptimizerSettings,
    ) -> Result<OptimizerSettings, AppError>;
    async fn get_profile_catalog_offers(
        &self,
        location_profile_id: &str,
        categories: &[String],
        product_keys: &[String],
    ) -> Result<Vec<ProductWithOffers>, AppError>;

    // Haftalik Aktuel Firsatlar
    async fn upsert_aktuel_deals(
        &self,
        source_adapter: &str,
        deals: &[AktuelDeal],
    ) -> Result<usize, AppError>;
    async fn list_active_aktuel_deals(
        &self,
        as_of_date: &str,
    ) -> Result<Vec<AktuelDeal>, AppError>;
    async fn get_aktuel_deal_by_id(
        &self,
        deal_id: &str,
    ) -> Result<Option<AktuelDeal>, AppError>;
    async fn get_aktuel_sync_state(
        &self,
        source_adapter: &str,
    ) -> Result<Option<AktuelSyncState>, AppError>;
    async fn list_aktuel_sync_states(&self) -> Result<Vec<AktuelSyncState>, AppError>;
    async fn put_aktuel_sync_state(&self, state: &AktuelSyncState) -> Result<(), AppError>;

    // Cihazlar Arasi Senkronizasyon (Turso HTTP /v2/pipeline)
    async fn get_sync_state(&self) -> Result<SyncStateRecord, AppError>;
    async fn put_sync_state(&self, state: &SyncStateRecord) -> Result<(), AppError>;
    async fn collect_sync_changes_since(
        &self,
        since_iso: Option<&str>,
    ) -> Result<SyncChangeSet, AppError>;
    async fn mark_price_history_synced(
        &self,
        synced: &[PriceHistoryPoint],
    ) -> Result<usize, AppError>;
    async fn apply_remote_sync_changes(&self, changes: &SyncChangeSet) -> Result<usize, AppError>;

    // Yerel JSON Yedekleme ve Geri Yukleme
    async fn export_local_backup(&self) -> Result<LocalBackupPayload, AppError>;
    async fn import_local_backup(
        &self,
        payload: LocalBackupPayload,
        mode: BackupImportMode,
    ) -> Result<BackupImportSummary, AppError>;
}
