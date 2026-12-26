pub mod adapters;
pub mod domain;
pub mod error;
pub mod services;
pub mod storage;

use adapters::marketfiyati::MarketFiyatiAdapter;
use adapters::MarketSourceAdapter;
use chrono::{SecondsFormat, Utc};
use domain::history::analyze_price_history;
use domain::models::{
    InteractionKind, LocationProfile, LocationProfileInput, PriceHistorySummary, SearchResponse,
    TopQueryItem,
};
use domain::normalizer::fold_turkish_ascii;
use error::{AppError, ErrorCode};
use serde::{Deserialize, Serialize};
use services::search::SearchService;
use std::sync::Arc;
use storage::sqlite::SqliteRepository;
use storage::StorageRepository;
use tauri::{Manager, State};
use ulid::Ulid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HealthStatus {
    pub status: String,
    pub version: String,
}

pub struct AppState {
    pub repo: Arc<dyn StorageRepository>,
    pub search: Arc<SearchService>,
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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let app_data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&app_data_dir)?;
            let db_path = app_data_dir.join("vmarket.db");

            let repo: Arc<dyn StorageRepository> = Arc::new(
                SqliteRepository::open(&db_path)
                    .map_err(|err| std::io::Error::other(err.message))?,
            );

            let marketfiyati = MarketFiyatiAdapter::new()
                .map_err(|err| std::io::Error::other(err.message))?;
            let adapters: Vec<Arc<dyn MarketSourceAdapter>> = vec![Arc::new(marketfiyati)];
            let search = Arc::new(SearchService::new(Arc::clone(&repo), adapters));

            app.manage(AppState { repo, search });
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
            get_product_price_history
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
