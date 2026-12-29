use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MarketChain {
    A101,
    Bim,
    Sok,
    Migros,
}

impl MarketChain {
    pub fn as_db_str(self) -> &'static str {
        match self {
            Self::A101 => "A101",
            Self::Bim => "BIM",
            Self::Sok => "SOK",
            Self::Migros => "MIGROS",
        }
    }

    pub fn from_db_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "A101" => Some(Self::A101),
            "BIM" => Some(Self::Bim),
            "SOK" => Some(Self::Sok),
            "MIGROS" => Some(Self::Migros),
            _ => None,
        }
    }

    /// Yalnizca 4 hedef zinciri kabul eder; digerlerini (tarim_kredi, carrefour, hakmar vb.) eler.
    pub fn from_marketfiyati_name(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "a101" => Some(Self::A101),
            "bim" => Some(Self::Bim),
            "sok" | "şok" => Some(Self::Sok),
            "migros" => Some(Self::Migros),
            _ => None,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::A101 => "A101",
            Self::Bim => "BİM",
            Self::Sok => "ŞOK",
            Self::Migros => "Migros",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UnitType {
    Gram,
    Milliliter,
    Piece,
    Unknown,
}

impl UnitType {
    pub fn as_db_str(self) -> &'static str {
        match self {
            Self::Gram => "GRAM",
            Self::Milliliter => "MILLILITER",
            Self::Piece => "PIECE",
            Self::Unknown => "UNKNOWN",
        }
    }

    pub fn from_db_str(raw: &str) -> Self {
        match raw.trim().to_ascii_uppercase().as_str() {
            "GRAM" => Self::Gram,
            "MILLILITER" => Self::Milliliter,
            "PIECE" => Self::Piece,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UnitPriceBasis {
    Kg,
    L,
    Piece,
}

impl UnitPriceBasis {
    pub fn as_db_str(self) -> &'static str {
        match self {
            Self::Kg => "KG",
            Self::L => "L",
            Self::Piece => "PIECE",
        }
    }

    pub fn from_db_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "KG" => Some(Self::Kg),
            "L" => Some(Self::L),
            "PIECE" => Some(Self::Piece),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LocationProfile {
    pub id: String,
    pub label: String,
    pub city: String,
    pub district: String,
    pub latitude: f64,
    pub longitude: f64,
    pub radius_km: f64,
    pub is_active: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LocationProfileInput {
    pub id: Option<String>,
    pub label: String,
    pub city: String,
    pub district: String,
    pub latitude: f64,
    pub longitude: f64,
    pub radius_km: Option<f64>,
    pub set_active: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Store {
    pub id: String,
    pub chain: MarketChain,
    pub branch_name: String,
    pub address: Option<String>,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub location_profile_id: Option<String>,
    pub source_adapter: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Product {
    pub product_key: String,
    pub barcode: Option<String>,
    pub title: String,
    pub brand: Option<String>,
    pub canonical_name: String,
    pub canonical_category: Option<String>,
    pub unit_type: UnitType,
    pub net_quantity: Option<f64>,
    pub pack_count: u32,
    pub image_url: Option<String>,
    pub source_adapter: String,
    pub first_seen_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StoreOffer {
    pub store_id: String,
    pub chain: MarketChain,
    pub branch_name: String,
    pub price_try: f64,
    pub unit_price_try: Option<f64>,
    pub unit_price_basis: Option<UnitPriceBasis>,
    pub is_discounted: bool,
    pub observed_at: String,
    pub last_seen_at: String,
    pub source_adapter: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AktuelBadge {
    pub id: String,
    pub chain: MarketChain,
    pub title: String,
    pub promo_price_try: f64,
    pub unit_price_try: Option<f64>,
    pub unit_price_basis: Option<UnitPriceBasis>,
    pub valid_from: String,
    pub date_label: String,
    pub badge_label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProductWithOffers {
    pub product: Product,
    pub offers: Vec<StoreOffer>,
    #[serde(default)]
    pub aktuel_badges: Vec<AktuelBadge>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BasketItem {
    pub id: String,
    pub product_key: String,
    pub quantity: u32,
    pub note: Option<String>,
    pub is_checked: bool,
    pub sort_order: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateBasketItemInput {
    pub item_id: String,
    pub quantity: Option<u32>,
    pub note: Option<String>,
    pub clear_note: Option<bool>,
    pub is_checked: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BasketItemView {
    pub item: BasketItem,
    pub product: Product,
    pub offers: Vec<StoreOffer>,
    #[serde(default)]
    pub aktuel_badges: Vec<AktuelBadge>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BasketTemplateItemView {
    pub id: String,
    pub template_id: String,
    pub product_key: String,
    pub title: String,
    pub brand: Option<String>,
    pub quantity: u32,
    pub note: Option<String>,
    pub sort_order: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BasketTemplateView {
    pub id: String,
    pub name: String,
    pub sort_order: i64,
    pub created_at: String,
    pub updated_at: String,
    pub items: Vec<BasketTemplateItemView>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LocalBackupPayload {
    pub schema_version: u32,
    pub app: String,
    pub exported_at: String,
    #[serde(default)]
    pub location_profiles: Vec<LocationProfile>,
    #[serde(default)]
    pub products: Vec<Product>,
    #[serde(default)]
    pub basket_items: Vec<BasketItem>,
    #[serde(default)]
    pub basket_templates: Vec<BasketTemplateView>,
    pub optimizer_settings: Option<OptimizerSettings>,
    #[serde(default)]
    pub top_queries: Vec<TopQueryItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupImportMode {
    Merge,
    ReplaceBasketAndTemplates,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BackupImportSummary {
    pub profiles: usize,
    pub basket_items: usize,
    pub templates: usize,
    pub top_queries: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BackupSnapshotMeta {
    pub id: String,
    pub created_at: String,
    pub kind: String,
    pub profiles_count: usize,
    pub basket_items_count: usize,
    pub templates_count: usize,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BackupSettings {
    pub auto_backup_enabled: bool,
    pub max_snapshots: usize,
}

impl Default for BackupSettings {
    fn default() -> Self {
        Self {
            auto_backup_enabled: true,
            max_snapshots: 10,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OptimizerSettings {
    pub max_stores: u32,
    pub min_savings_try: f64,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OptimizerSettingsInput {
    pub max_stores: u32,
    pub min_savings_try: f64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RecommendedMode {
    Single,
    Split,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OptimizedLineItem {
    pub basket_item_id: String,
    pub requested_product_key: String,
    pub requested_title: String,
    pub requested_net_quantity: Option<f64>,
    pub requested_unit_type: UnitType,
    pub quantity: u32,
    pub is_checked: bool,
    pub note: Option<String>,
    pub chain: MarketChain,
    pub store_id: String,
    pub branch_name: String,
    pub matched_product_key: String,
    pub matched_title: String,
    pub matched_brand: Option<String>,
    pub matched_net_quantity: Option<f64>,
    pub matched_unit_type: UnitType,
    pub is_substitute: bool,
    pub pack_price_try: f64,
    pub line_total_try: f64,
    pub comparable_cost_try: f64,
    pub unit_price_try: Option<f64>,
    pub unit_price_basis: Option<UnitPriceBasis>,
    pub reference_unit_price_try: Option<f64>,
    pub unit_price_diff_try: Option<f64>,
    pub unit_price_diff_percent: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MissingBasketItem {
    pub basket_item_id: String,
    pub product_key: String,
    pub title: String,
    pub quantity: u32,
    pub is_checked: bool,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StoreBreakdown {
    pub chain: MarketChain,
    pub branch_name: Option<String>,
    pub item_count: usize,
    pub unchecked_item_count: usize,
    pub substitute_count: usize,
    pub subtotal_try: f64,
    pub unchecked_subtotal_try: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BasketPlan {
    pub chains: Vec<MarketChain>,
    pub breakdowns: Vec<StoreBreakdown>,
    pub assignments: Vec<OptimizedLineItem>,
    pub missing_items: Vec<MissingBasketItem>,
    pub covered_count: usize,
    pub total_items: usize,
    pub exact_count: usize,
    pub substitute_count: usize,
    pub total_try: f64,
    pub unchecked_total_try: f64,
    pub comparable_total_try: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BasketOptimizationResult {
    pub location_profile_id: String,
    pub settings: OptimizerSettings,
    pub recommended_mode: RecommendedMode,
    pub recommendation_summary: String,
    pub recommendation_reason: String,
    pub savings_try: f64,
    pub common_items_savings_try: Option<f64>,
    pub best_single_store: Option<BasketPlan>,
    pub single_store_plans: Vec<BasketPlan>,
    pub best_split_plan: Option<BasketPlan>,
    pub warnings: Vec<crate::error::AppError>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AktuelDeal {
    pub id: String,
    pub chain: MarketChain,
    pub source_adapter: String,
    pub external_ref: String,
    pub title: String,
    pub brand: Option<String>,
    pub canonical_name: String,
    pub unit_type: UnitType,
    pub net_quantity: Option<f64>,
    pub pack_count: u32,
    pub promo_price_try: f64,
    pub unit_price_try: Option<f64>,
    pub unit_price_basis: Option<UnitPriceBasis>,
    pub valid_from: String,
    pub valid_until: Option<String>,
    pub date_label: String,
    pub badge_label: String,
    pub image_url: Option<String>,
    pub fetched_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AktuelSyncState {
    pub source_adapter: String,
    pub last_fetched_at: String,
    pub expires_at: String,
    pub item_count: usize,
    pub last_error_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AktuelRefreshSummary {
    pub fetched_count: usize,
    pub cached_count: usize,
    pub from_cache: bool,
    pub warnings: Vec<crate::error::AppError>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AktuelListResponse {
    pub deals: Vec<AktuelDeal>,
    pub sync_states: Vec<AktuelSyncState>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PriceObservation {
    pub product_key: String,
    pub store_id: String,
    pub chain: MarketChain,
    pub price_try: f64,
    pub unit_price_try: Option<f64>,
    pub unit_price_basis: Option<UnitPriceBasis>,
    pub is_discounted: bool,
    pub observed_at: String,
    pub source_adapter: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct DeltaWriteSummary {
    pub inserted: usize,
    pub touched: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PriceHistoryPoint {
    pub id: String,
    pub product_key: String,
    pub store_id: String,
    pub chain: MarketChain,
    pub price_try: f64,
    pub unit_price_try: Option<f64>,
    pub unit_price_basis: Option<UnitPriceBasis>,
    pub is_discounted: bool,
    pub observed_at: String,
    pub last_seen_at: String,
    pub source_adapter: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PriceHistorySummary {
    pub product_key: String,
    pub days: u32,
    pub min_30d: Option<f64>,
    pub max_30d: Option<f64>,
    pub avg_30d: Option<f64>,
    pub latest_price_try: Option<f64>,
    pub previous_price_try: Option<f64>,
    pub change_percent: Option<f64>,
    pub is_fake_discount: bool,
    pub points: Vec<PriceHistoryPoint>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SearchCacheEntry {
    pub cache_key: String,
    pub location_profile_id: String,
    pub normalized_query: String,
    pub result_product_keys: Vec<String>,
    pub partial_errors_json: Option<String>,
    pub fetched_at: String,
    pub expires_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SearchResponse {
    pub query: String,
    pub normalized_query: String,
    pub location_profile_id: String,
    pub products: Vec<ProductWithOffers>,
    pub from_cache: bool,
    pub is_stale: bool,
    pub fetched_at: Option<String>,
    pub warnings: Vec<crate::error::AppError>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TopQueryItem {
    pub normalized_query: String,
    pub display_label: String,
    pub canonical_product_key: Option<String>,
    pub search_count: u64,
    pub view_count: u64,
    pub is_pinned: bool,
    pub last_interacted_at: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum InteractionKind {
    Search,
    View,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SyncConfigInput {
    pub database_url: String,
    pub auth_token: Option<String>,
    pub clear_config: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatus {
    pub configured: bool,
    pub database_url_masked: Option<String>,
    pub last_synced_at: Option<String>,
    pub last_error_code: Option<String>,
    pub last_error_message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SyncReport {
    pub pushed_rows: usize,
    pub pulled_rows: usize,
    pub synced_at: String,
    pub status: SyncStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct SyncStateRecord {
    pub last_pushed_at: Option<String>,
    pub last_pulled_at: Option<String>,
    pub last_pulled_rev: i64,
    pub last_synced_at: Option<String>,
    pub last_error_code: Option<String>,
    pub last_error_message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SyncTombstone {
    pub entity_type: String,
    pub entity_id: String,
    pub deleted_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BasketTemplateSyncItem {
    pub id: String,
    pub template_id: String,
    pub product_key: String,
    pub quantity: u32,
    pub note: Option<String>,
    pub sort_order: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BasketTemplateSyncRecord {
    pub id: String,
    pub name: String,
    pub sort_order: i64,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub items: Vec<BasketTemplateSyncItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct SyncChangeSet {
    pub location_profiles: Vec<LocationProfile>,
    pub stores: Vec<Store>,
    pub products: Vec<Product>,
    pub basket_items: Vec<BasketItem>,
    #[serde(default)]
    pub basket_templates: Vec<BasketTemplateSyncRecord>,
    pub top_queries: Vec<TopQueryItem>,
    pub optimizer_settings: Option<OptimizerSettings>,
    pub price_history: Vec<PriceHistoryPoint>,
    pub tombstones: Vec<SyncTombstone>,
}

impl SyncChangeSet {
    pub fn total_rows(&self) -> usize {
        self.location_profiles.len()
            + self.stores.len()
            + self.products.len()
            + self.basket_items.len()
            + self.basket_templates.len()
            + self.top_queries.len()
            + usize::from(self.optimizer_settings.is_some())
            + self.price_history.len()
            + self.tombstones.len()
    }
}
