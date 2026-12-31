pub mod adapters;
pub mod domain;
pub mod error;
pub mod logging;
pub mod services;
pub mod storage;

use adapters::bim_aktuel::BimAktuelAdapter;
use adapters::marketfiyati::MarketFiyatiAdapter;
use adapters::migros_aktuel::MigrosAktuelAdapter;
use adapters::sok_aktuel::SokAktuelAdapter;
use adapters::{AktuelSourceAdapter, MarketSourceAdapter};
use chrono::{SecondsFormat, Utc};
use domain::history::analyze_price_history;
use domain::models::{
    AktuelListResponse, AktuelRefreshSummary, BackupImportSummary, BackupSettings,
    BackupSnapshotMeta, BasketItem, BasketItemView, BasketOptimizationResult, BasketTemplateView,
    InteractionKind, LocationProfile, LocationProfileInput, MarketChain, OptimizerSettings,
    OptimizerSettingsInput, PriceHistorySummary, SearchResponse, SyncConfigInput, SyncReport,
    SyncStatus, TopQueryItem, UpdateBasketItemInput,
};
use domain::normalizer::fold_turkish_ascii;
use error::{AppError, ErrorCode};
use serde::{Deserialize, Serialize};
use services::aktuel::AktuelService;
use services::backup::BackupService;
use services::basket::BasketService;
use services::search::SearchService;
use services::sync::SyncService;
use std::sync::Arc;
use storage::sqlite::SqliteRepository;
use storage::StorageRepository;
use tauri::{Manager, State};
use tokio_util::sync::CancellationToken;
use ulid::Ulid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HealthStatus {
    pub status: String,
    pub version: String,
}

pub struct AppState {
    pub repo: Arc<dyn StorageRepository>,
    pub search: Arc<SearchService>,
    pub basket: Arc<BasketService>,
    pub aktuel: Arc<AktuelService>,
    pub sync: Arc<SyncService>,
    pub backup: Arc<BackupService>,
}

fn now_utc_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

#[tauri::command]
fn health_check() -> Result<HealthStatus, AppError> {
    Ok(HealthStatus {
        status: "ok".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
    })
}

#[tauri::command]
async fn list_location_profiles(state: State<'_, AppState>) -> Result<Vec<LocationProfile>, AppError> {
    state.repo.list_location_profiles().await
}

#[tauri::command]
async fn save_location_profile(
    input: LocationProfileInput,
    state: State<'_, AppState>,
) -> Result<LocationProfile, AppError> {
    let label = input.label.trim().to_string();
    let city = input.city.trim().to_string();
    let district = input.district.trim().to_string();

    if label.is_empty() || city.is_empty() || district.is_empty() {
        return Err(AppError::new(
            ErrorCode::LocationNoBranch,
            "Konum etiketi, il ve ilce bos olamaz",
            false,
        ));
    }

    if !input.latitude.is_finite()
        || !input.longitude.is_finite()
        || !(-90.0..=90.0).contains(&input.latitude)
        || !(-180.0..=180.0).contains(&input.longitude)
    {
        return Err(AppError::new(
            ErrorCode::LocationNoBranch,
            "Gecersiz enlem veya boylam degeri",
            false,
        ));
    }

    let now = now_utc_iso();
    let id = input
        .id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("loc-{}", Ulid::new()));

    let existing = state
        .repo
        .list_location_profiles()
        .await?
        .into_iter()
        .find(|p| p.id == id);

    let profile = LocationProfile {
        id,
        label,
        city,
        district,
        latitude: input.latitude,
        longitude: input.longitude,
        radius_km: input.radius_km.unwrap_or(5.0).clamp(1.0, 50.0),
        is_active: input
            .set_active
            .unwrap_or_else(|| existing.as_ref().map(|p| p.is_active).unwrap_or(false)),
        created_at: existing
            .map(|p| p.created_at)
            .unwrap_or_else(|| now.clone()),
        updated_at: now,
    };

    state.repo.upsert_location_profile(profile).await
}

#[tauri::command]
async fn set_active_location_profile(
    profile_id: String,
    state: State<'_, AppState>,
) -> Result<LocationProfile, AppError> {
    state.repo.set_active_location_profile(&profile_id).await
}

#[tauri::command]
async fn delete_location_profile(
    profile_id: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.repo.delete_location_profile(&profile_id).await
}

#[tauri::command]
async fn search_products(
    query: String,
    force_refresh: Option<bool>,
    state: State<'_, AppState>,
) -> Result<SearchResponse, AppError> {
    state
        .search
        .search(&query, force_refresh.unwrap_or(false))
        .await
}

#[tauri::command]
fn cancel_search(state: State<'_, AppState>) -> Result<(), AppError> {
    state.search.cancel_active_search();
    Ok(())
}

#[tauri::command]
async fn get_top_queries(
    limit: Option<usize>,
    state: State<'_, AppState>,
) -> Result<Vec<TopQueryItem>, AppError> {
    let clamped = limit.unwrap_or(20).clamp(1, 50);
    state.repo.get_top_queries(clamped).await
}

#[tauri::command]
async fn record_product_view(
    product_key: String,
    display_label: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    let normalized = fold_turkish_ascii(&display_label);
    if normalized.is_empty() {
        return Ok(());
    }
    state
        .repo
        .record_query_interaction(&normalized, &display_label, Some(&product_key), InteractionKind::View)
        .await
}

#[tauri::command]
async fn get_product_price_history(
    product_key: String,
    days: Option<u32>,
    state: State<'_, AppState>,
) -> Result<PriceHistorySummary, AppError> {
    let window_days = days.unwrap_or(30).clamp(1, 365);
    let points = state.repo.get_price_history(&product_key, window_days).await?;
    Ok(analyze_price_history(&product_key, window_days, points))
}

#[tauri::command]
async fn list_basket_items(state: State<'_, AppState>) -> Result<Vec<BasketItemView>, AppError> {
    state.basket.list_items().await
}

#[tauri::command]
async fn add_basket_item(
    product_key: String,
    quantity: Option<u32>,
    note: Option<String>,
    state: State<'_, AppState>,
) -> Result<BasketItem, AppError> {
    state
        .basket
        .add_item(&product_key, quantity.unwrap_or(1), note.as_deref())
        .await
}

#[tauri::command]
async fn update_basket_item(
    input: UpdateBasketItemInput,
    state: State<'_, AppState>,
) -> Result<BasketItem, AppError> {
    state.basket.update_item(input).await
}

#[tauri::command]
async fn remove_basket_item(
    item_id: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.basket.remove_item(&item_id).await
}

#[tauri::command]
async fn clear_checked_basket_items(state: State<'_, AppState>) -> Result<usize, AppError> {
    state.basket.clear_checked().await
}

#[tauri::command]
async fn list_basket_templates(
    state: State<'_, AppState>,
) -> Result<Vec<BasketTemplateView>, AppError> {
    state.basket.list_templates().await
}

#[tauri::command]
async fn save_basket_as_template(
    name: String,
    product_keys: Option<Vec<String>>,
    state: State<'_, AppState>,
) -> Result<BasketTemplateView, AppError> {
    state
        .basket
        .save_as_template(&name, product_keys.as_deref())
        .await
}

#[tauri::command]
async fn apply_basket_template(
    template_id: String,
    product_keys: Option<Vec<String>>,
    state: State<'_, AppState>,
) -> Result<usize, AppError> {
    state
        .basket
        .apply_template(&template_id, product_keys.as_deref())
        .await
}

#[tauri::command]
async fn add_template_item(
    template_id: String,
    product_key: String,
    quantity: Option<u32>,
    note: Option<String>,
    state: State<'_, AppState>,
) -> Result<BasketTemplateView, AppError> {
    state
        .basket
        .add_template_item(
            &template_id,
            &product_key,
            quantity.unwrap_or(1),
            note.as_deref(),
        )
        .await
}

#[tauri::command]
async fn remove_template_item(
    template_id: String,
    product_key: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state
        .basket
        .remove_template_item(&template_id, &product_key)
        .await
}

#[tauri::command]
async fn delete_basket_template(
    template_id: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.basket.delete_template(&template_id).await
}

#[tauri::command]
async fn get_optimizer_settings(state: State<'_, AppState>) -> Result<OptimizerSettings, AppError> {
    state.basket.get_settings().await
}

#[tauri::command]
async fn save_optimizer_settings(
    input: OptimizerSettingsInput,
    state: State<'_, AppState>,
) -> Result<OptimizerSettings, AppError> {
    state.basket.save_settings(input).await
}

#[tauri::command]
async fn optimize_basket(
    state: State<'_, AppState>,
) -> Result<BasketOptimizationResult, AppError> {
    state.basket.optimize().await
}

#[tauri::command]
async fn refresh_basket_prices(
    force: Option<bool>,
    max_age_hours: Option<i64>,
    state: State<'_, AppState>,
) -> Result<BasketOptimizationResult, AppError> {
    state
        .basket
        .refresh_prices_with_options(force.unwrap_or(true), max_age_hours.unwrap_or(6))
        .await
}

#[tauri::command]
async fn refresh_aktuel_deals(
    force: Option<bool>,
    state: State<'_, AppState>,
) -> Result<AktuelRefreshSummary, AppError> {
    state.aktuel.refresh_if_needed(force.unwrap_or(false)).await
}

#[tauri::command]
async fn list_aktuel_deals(
    chain: Option<MarketChain>,
    state: State<'_, AppState>,
) -> Result<AktuelListResponse, AppError> {
    state.aktuel.list_deals(chain).await
}

#[tauri::command]
async fn add_aktuel_deal_to_basket(
    deal_id: String,
    quantity: Option<u32>,
    state: State<'_, AppState>,
) -> Result<BasketItem, AppError> {
    let product_key = state
        .aktuel
        .resolve_or_upsert_aktuel_product(&deal_id)
        .await?;
    state
        .basket
        .add_item(&product_key, quantity.unwrap_or(1), None)
        .await
}

#[tauri::command]
async fn add_aktuel_deal_to_template(
    template_id: String,
    deal_id: String,
    quantity: Option<u32>,
    state: State<'_, AppState>,
) -> Result<BasketTemplateView, AppError> {
    let product_key = state
        .aktuel
        .resolve_or_upsert_aktuel_product(&deal_id)
        .await?;
    state
        .basket
        .add_template_item(&template_id, &product_key, quantity.unwrap_or(1), None)
        .await
}

#[tauri::command]
async fn get_sync_status(state: State<'_, AppState>) -> Result<SyncStatus, AppError> {
    state.sync.get_status().await
}

#[tauri::command]
async fn save_sync_config(
    input: SyncConfigInput,
    state: State<'_, AppState>,
) -> Result<SyncStatus, AppError> {
    state.sync.save_config(input).await
}

#[tauri::command]
async fn trigger_sync(state: State<'_, AppState>) -> Result<SyncReport, AppError> {
    state.sync.sync_now(CancellationToken::new()).await
}

#[tauri::command]
async fn export_local_backup_json(state: State<'_, AppState>) -> Result<String, AppError> {
    state.backup.export_json().await
}

#[tauri::command]
async fn import_local_backup_json(
    json_str: String,
    state: State<'_, AppState>,
) -> Result<BackupImportSummary, AppError> {
    state.backup.import_json(&json_str).await
}

#[tauri::command]
async fn list_backup_snapshots(
    state: State<'_, AppState>,
) -> Result<Vec<BackupSnapshotMeta>, AppError> {
    state.backup.list_snapshots().await
}

#[tauri::command]
async fn create_backup_snapshot(
    kind: Option<String>,
    state: State<'_, AppState>,
) -> Result<BackupSnapshotMeta, AppError> {
    state.backup.create_snapshot(kind.as_deref()).await
}

#[tauri::command]
async fn restore_backup_snapshot(
    snapshot_id: String,
    state: State<'_, AppState>,
) -> Result<BackupImportSummary, AppError> {
    state.backup.restore_snapshot(&snapshot_id).await
}

#[tauri::command]
async fn delete_backup_snapshot(
    snapshot_id: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.backup.delete_snapshot(&snapshot_id).await
}

#[tauri::command]
async fn get_backup_settings(state: State<'_, AppState>) -> Result<BackupSettings, AppError> {
    state.backup.get_settings().await
}

#[tauri::command]
async fn save_backup_settings(
    auto_backup_enabled: bool,
    state: State<'_, AppState>,
) -> Result<BackupSettings, AppError> {
    state.backup.save_settings(auto_backup_enabled).await
}

#[tauri::command]
async fn maybe_run_auto_backup(
    state: State<'_, AppState>,
) -> Result<Option<BackupSnapshotMeta>, AppError> {
    state.backup.maybe_run_auto_backup().await
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let app_data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&app_data_dir)?;
            logging::init_logging(Some(&app_data_dir));
            tracing::info!(
                version = env!("CARGO_PKG_VERSION"),
                "Vmarket cekirdek baslatiliyor"
            );
            let db_path = app_data_dir.join("vmarket.db");

            let repo: Arc<dyn StorageRepository> = Arc::new(
                SqliteRepository::open(&db_path)
                    .map_err(|err| std::io::Error::other(err.message))?,
            );

            let bim_aktuel = BimAktuelAdapter::new()
                .map_err(|err| std::io::Error::other(err.message))?;
            let migros_aktuel = MigrosAktuelAdapter::new()
                .map_err(|err| std::io::Error::other(err.message))?;
            let sok_aktuel = SokAktuelAdapter::new()
                .map_err(|err| std::io::Error::other(err.message))?;
            let aktuel_adapters: Vec<Arc<dyn AktuelSourceAdapter>> = vec![
                Arc::new(bim_aktuel),
                Arc::new(migros_aktuel),
                Arc::new(sok_aktuel),
            ];
            let aktuel = Arc::new(AktuelService::new(Arc::clone(&repo), aktuel_adapters));

            let marketfiyati = MarketFiyatiAdapter::new()
                .map_err(|err| std::io::Error::other(err.message))?;
            let adapters: Vec<Arc<dyn MarketSourceAdapter>> = vec![Arc::new(marketfiyati)];
            let search = Arc::new(
                SearchService::new(Arc::clone(&repo), adapters).with_aktuel(Arc::clone(&aktuel)),
            );
            let basket = Arc::new(
                BasketService::new(Arc::clone(&repo), Arc::clone(&search))
                    .with_aktuel(Arc::clone(&aktuel)),
            );
            let sync = Arc::new(
                SyncService::new(Arc::clone(&repo), &app_data_dir)
                    .map_err(|err| std::io::Error::other(err.message))?,
            );
            let backup = Arc::new(BackupService::new(Arc::clone(&repo), &app_data_dir));

            app.manage(AppState {
                repo,
                search,
                basket,
                aktuel,
                sync,
                backup,
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            health_check,
            list_location_profiles,
            save_location_profile,
            set_active_location_profile,
            delete_location_profile,
            search_products,
            cancel_search,
            get_top_queries,
            record_product_view,
            get_product_price_history,
            list_basket_items,
            add_basket_item,
            update_basket_item,
            remove_basket_item,
            clear_checked_basket_items,
            list_basket_templates,
            save_basket_as_template,
            apply_basket_template,
            add_template_item,
            remove_template_item,
            delete_basket_template,
            get_optimizer_settings,
            save_optimizer_settings,
            optimize_basket,
            refresh_basket_prices,
            refresh_aktuel_deals,
            list_aktuel_deals,
            add_aktuel_deal_to_basket,
            add_aktuel_deal_to_template,
            get_sync_status,
            save_sync_config,
            trigger_sync,
            export_local_backup_json,
            import_local_backup_json,
            list_backup_snapshots,
            create_backup_snapshot,
            restore_backup_snapshot,
            delete_backup_snapshot,
            get_backup_settings,
            save_backup_settings,
            maybe_run_auto_backup
        ])
        .run(tauri::generate_context!())
        .expect("Tauri uygulamasi baslatilamadi");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_check_returns_ok_and_crate_version() {
        let result = health_check();
        assert_eq!(
            result,
            Ok(HealthStatus {
                status: "ok".to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
            })
        );
    }
}
