import { invoke } from "@tauri-apps/api/core";
import type {
  AktuelListResponse,
  AktuelRefreshSummary,
  BackupImportSummary,
  BackupSettings,
  BackupSnapshotMeta,
  BasketItem,
  BasketItemView,
  BasketOptimizationResult,
  BasketTemplateView,
  LocationProfile,
  LocationProfileInput,
  MarketChain,
  OptimizerSettings,
  OptimizerSettingsInput,
  PriceHistorySummary,
  SearchResponse,
  SyncConfigInput,
  SyncReport,
  SyncStatus,
  TopQueryItem,
  UpdateBasketItemInput,
} from "./types";

export interface HealthStatus {
  status: string;
  version: string;
}

export interface MarketRadarApi {
  healthCheck: () => Promise<HealthStatus>;
  listLocationProfiles: () => Promise<LocationProfile[]>;
  saveLocationProfile: (input: LocationProfileInput) => Promise<LocationProfile>;
  setActiveLocationProfile: (profileId: string) => Promise<LocationProfile>;
  deleteLocationProfile: (profileId: string) => Promise<void>;
  searchProducts: (query: string, forceRefresh?: boolean) => Promise<SearchResponse>;
  cancelSearch: () => Promise<void>;
  getTopQueries: (limit?: number) => Promise<TopQueryItem[]>;
  recordProductView: (productKey: string, displayLabel: string) => Promise<void>;
  getProductPriceHistory: (
    productKey: string,
    days?: number,
  ) => Promise<PriceHistorySummary>;
  listBasketItems: () => Promise<BasketItemView[]>;
  addBasketItem: (
    productKey: string,
    quantity?: number,
    note?: string | null,
  ) => Promise<BasketItem>;
  updateBasketItem: (input: UpdateBasketItemInput) => Promise<BasketItem>;
  removeBasketItem: (itemId: string) => Promise<void>;
  clearCheckedBasketItems: () => Promise<number>;
  listBasketTemplates: () => Promise<BasketTemplateView[]>;
  saveBasketAsTemplate: (
    name: string,
    productKeys?: string[],
  ) => Promise<BasketTemplateView>;
  applyBasketTemplate: (templateId: string, productKeys?: string[]) => Promise<number>;
  addTemplateItem: (
    templateId: string,
    productKey: string,
    quantity?: number,
    note?: string | null,
  ) => Promise<BasketTemplateView>;
  removeTemplateItem: (templateId: string, productKey: string) => Promise<void>;
  deleteBasketTemplate: (templateId: string) => Promise<void>;
  getOptimizerSettings: () => Promise<OptimizerSettings>;
  saveOptimizerSettings: (input: OptimizerSettingsInput) => Promise<OptimizerSettings>;
  optimizeBasket: () => Promise<BasketOptimizationResult>;
  refreshBasketPrices: (options?: {
    force?: boolean;
    maxAgeHours?: number;
  }) => Promise<BasketOptimizationResult>;
  refreshAktuelDeals: (force?: boolean) => Promise<AktuelRefreshSummary>;
  listAktuelDeals: (chain?: MarketChain) => Promise<AktuelListResponse>;
  addAktuelDealToBasket: (dealId: string, quantity?: number) => Promise<BasketItem>;
  addAktuelDealToTemplate: (
    templateId: string,
    dealId: string,
    quantity?: number,
  ) => Promise<BasketTemplateView>;
  getSyncStatus: () => Promise<SyncStatus>;
  saveSyncConfig: (input: SyncConfigInput) => Promise<SyncStatus>;
  triggerSync: () => Promise<SyncReport>;
  exportLocalBackupJson: () => Promise<string>;
  importLocalBackupJson: (jsonStr: string) => Promise<BackupImportSummary>;
  listBackupSnapshots: () => Promise<BackupSnapshotMeta[]>;
  createBackupSnapshot: (kind?: string) => Promise<BackupSnapshotMeta>;
  restoreBackupSnapshot: (snapshotId: string) => Promise<BackupImportSummary>;
  deleteBackupSnapshot: (snapshotId: string) => Promise<void>;
  getBackupSettings: () => Promise<BackupSettings>;
  saveBackupSettings: (autoBackupEnabled: boolean) => Promise<BackupSettings>;
  maybeRunAutoBackup: () => Promise<BackupSnapshotMeta | null>;
}

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export async function checkBackendHealth(): Promise<HealthStatus> {
  return invoke<HealthStatus>("health_check");
}

export const tauriApi: MarketRadarApi = {
  healthCheck: checkBackendHealth,
  listLocationProfiles: () => invoke<LocationProfile[]>("list_location_profiles"),
  saveLocationProfile: (input) =>
    invoke<LocationProfile>("save_location_profile", { input }),
  setActiveLocationProfile: (profileId) =>
    invoke<LocationProfile>("set_active_location_profile", { profileId }),
  deleteLocationProfile: (profileId) =>
    invoke<void>("delete_location_profile", { profileId }),
  searchProducts: (query, forceRefresh = false) =>
    invoke<SearchResponse>("search_products", { query, forceRefresh }),
  cancelSearch: () => invoke<void>("cancel_search"),
  getTopQueries: (limit = 20) =>
    invoke<TopQueryItem[]>("get_top_queries", { limit }),
  recordProductView: (productKey, displayLabel) =>
    invoke<void>("record_product_view", { productKey, displayLabel }),
  getProductPriceHistory: (productKey, days = 30) =>
    invoke<PriceHistorySummary>("get_product_price_history", { productKey, days }),
  listBasketItems: () => invoke<BasketItemView[]>("list_basket_items"),
  addBasketItem: (productKey, quantity = 1, note = null) =>
    invoke<BasketItem>("add_basket_item", { productKey, quantity, note }),
  updateBasketItem: (input) =>
    invoke<BasketItem>("update_basket_item", { input }),
  removeBasketItem: (itemId) =>
    invoke<void>("remove_basket_item", { itemId }),
  clearCheckedBasketItems: () => invoke<number>("clear_checked_basket_items"),
  listBasketTemplates: () => invoke<BasketTemplateView[]>("list_basket_templates"),
  saveBasketAsTemplate: (name, productKeys) =>
    invoke<BasketTemplateView>("save_basket_as_template", {
      name,
      productKeys: productKeys ?? null,
    }),
  applyBasketTemplate: (templateId, productKeys) =>
    invoke<number>("apply_basket_template", {
      templateId,
      productKeys: productKeys ?? null,
    }),
  addTemplateItem: (templateId, productKey, quantity = 1, note = null) =>
    invoke<BasketTemplateView>("add_template_item", {
      templateId,
      productKey,
      quantity,
      note,
    }),
  removeTemplateItem: (templateId, productKey) =>
    invoke<void>("remove_template_item", { templateId, productKey }),
  deleteBasketTemplate: (templateId) =>
    invoke<void>("delete_basket_template", { templateId }),
  getOptimizerSettings: () => invoke<OptimizerSettings>("get_optimizer_settings"),
  saveOptimizerSettings: (input) =>
    invoke<OptimizerSettings>("save_optimizer_settings", { input }),
  optimizeBasket: () => invoke<BasketOptimizationResult>("optimize_basket"),
  refreshBasketPrices: (options) =>
    invoke<BasketOptimizationResult>("refresh_basket_prices", {
      force: options?.force ?? true,
      maxAgeHours: options?.maxAgeHours ?? 6,
    }),
  refreshAktuelDeals: (force = false) =>
    invoke<AktuelRefreshSummary>("refresh_aktuel_deals", { force }),
  listAktuelDeals: (chain) =>
    invoke<AktuelListResponse>("list_aktuel_deals", { chain: chain ?? null }),
  addAktuelDealToBasket: (dealId, quantity = 1) =>
    invoke<BasketItem>("add_aktuel_deal_to_basket", { dealId, quantity }),
  addAktuelDealToTemplate: (templateId, dealId, quantity = 1) =>
    invoke<BasketTemplateView>("add_aktuel_deal_to_template", {
      templateId,
      dealId,
      quantity,
    }),
  getSyncStatus: () => invoke<SyncStatus>("get_sync_status"),
  saveSyncConfig: (input) => invoke<SyncStatus>("save_sync_config", { input }),
  triggerSync: () => invoke<SyncReport>("trigger_sync"),
  exportLocalBackupJson: () => invoke<string>("export_local_backup_json"),
  importLocalBackupJson: (jsonStr) =>
    invoke<BackupImportSummary>("import_local_backup_json", { jsonStr }),
  listBackupSnapshots: () => invoke<BackupSnapshotMeta[]>("list_backup_snapshots"),
  createBackupSnapshot: (kind) =>
    invoke<BackupSnapshotMeta>("create_backup_snapshot", { kind: kind ?? null }),
  restoreBackupSnapshot: (snapshotId) =>
    invoke<BackupImportSummary>("restore_backup_snapshot", { snapshotId }),
  deleteBackupSnapshot: (snapshotId) =>
    invoke<void>("delete_backup_snapshot", { snapshotId }),
  getBackupSettings: () => invoke<BackupSettings>("get_backup_settings"),
  saveBackupSettings: (autoBackupEnabled) =>
    invoke<BackupSettings>("save_backup_settings", { autoBackupEnabled }),
  maybeRunAutoBackup: () =>
    invoke<BackupSnapshotMeta | null>("maybe_run_auto_backup"),
};

export interface RequestController {
  nextSignal: () => AbortSignal;
  cancel: () => void;
}

export function createRequestController(): RequestController {
  let active: AbortController | null = null;

  return {
    nextSignal(): AbortSignal {
      if (active !== null) {
        active.abort();
      }
      active = new AbortController();
      return active.signal;
    },
    cancel(): void {
      if (active !== null) {
        active.abort();
        active = null;
      }
    },
  };
}
