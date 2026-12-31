import { getErrorLabelTr, isAppError } from "./errors";
import type { AppError } from "./errors";
import type { HealthStatus, MarketRadarApi } from "./ipc";
import { foldTurkish } from "./locations";
import type {
  ActiveTab,
  AktuelDeal,
  AktuelListResponse,
  AktuelSyncState,
  BackupImportSummary,
  BackupSettings,
  BackupSnapshotMeta,
  BasketItemView,
  BasketOptimizationResult,
  BasketTemplateView,
  LocationProfile,
  LocationProfileInput,
  OptimizerSettings,
  OptimizerSettingsInput,
  PriceHistorySummary,
  ProductWithOffers,
  SearchSortMode,
  SyncConfigInput,
  SyncStatus,
  TopQueryItem,
  UpdateBasketItemInput,
} from "./types";

export interface MarketRadarState {
  runtimeReady: boolean;
  isWebPreview: boolean;
  health: HealthStatus | null;
  profiles: LocationProfile[];
  activeProfile: LocationProfile | null;
  topQueries: TopQueryItem[];
  activeTab: ActiveTab;
  sortMode: SearchSortMode;
  query: string;
  normalizedQuery: string;
  products: ProductWithOffers[];
  selectedProductKey: string | null;
  selectedHistory: PriceHistorySummary | null;
  historyLoading: boolean;
  basketItems: BasketItemView[];
  templates: BasketTemplateView[];
  optimizerSettings: OptimizerSettings;
  optimization: BasketOptimizationResult | null;
  isOptimizing: boolean;
  isRefreshingBasket: boolean;
  aktuelDeals: AktuelDeal[];
  aktuelSyncStates: AktuelSyncState[];
  aktuelProductKeyByDealId: Record<string, string>;
  isLoadingAktuel: boolean;
  isRefreshingAktuel: boolean;
  aktuelError: string | null;
  aktuelNotice: string | null;
  syncStatus: SyncStatus | null;
  isSyncing: boolean;
  syncNotice: string | null;
  backupSnapshots: BackupSnapshotMeta[];
  backupSettings: BackupSettings;
  isSearching: boolean;
  isBootstrapping: boolean;
  fromCache: boolean;
  isStale: boolean;
  fetchedAt: string | null;
  warnings: AppError[];
  errorBanner: { code: string | null; message: string; retryable: boolean } | null;
}

export type StoreListener = (state: MarketRadarState) => void;

const DEBOUNCE_MS = 320;
const SYNC_DEBOUNCE_MS = 2500;

function toBanner(err: unknown): { code: string | null; message: string; retryable: boolean } {
  if (isAppError(err)) {
    return {
      code: err.code,
      message: getErrorLabelTr(err.code),
      retryable: err.retryable,
    };
  }
  return {
    code: null,
    message: err instanceof Error ? err.message : "Beklenmeyen bir hata oluştu",
    retryable: true,
  };
}

export function createInitialState(isWebPreview: boolean): MarketRadarState {
  return {
    runtimeReady: !isWebPreview,
    isWebPreview,
    health: null,
    profiles: [],
    activeProfile: null,
    topQueries: [],
    activeTab: "search",
    sortMode: "UNIT_PRICE_ASC",
    query: "",
    normalizedQuery: "",
    products: [],
    selectedProductKey: null,
    selectedHistory: null,
    historyLoading: false,
    basketItems: [],
    templates: [],
    optimizerSettings: {
      maxStores: 2,
      minSavingsTry: 50,
      updatedAt: "",
    },
    optimization: null,
    isOptimizing: false,
    isRefreshingBasket: false,
    aktuelDeals: [],
    aktuelSyncStates: [],
    aktuelProductKeyByDealId: {},
    isLoadingAktuel: false,
    isRefreshingAktuel: false,
    aktuelError: null,
    aktuelNotice: null,
    syncStatus: null,
    isSyncing: false,
    syncNotice: null,
    backupSnapshots: [],
    backupSettings: {
      autoBackupEnabled: true,
      maxSnapshots: 10,
    },
    isSearching: false,
    isBootstrapping: false,
    fromCache: false,
    isStale: false,
    fetchedAt: null,
    warnings: [],
    errorBanner: null,
  };
}

export class MarketRadarStore {
  private state: MarketRadarState;
  private listeners = new Set<StoreListener>();
  private api: MarketRadarApi;
  private debounceTimer: ReturnType<typeof setTimeout> | null = null;
  private syncTimer: ReturnType<typeof setTimeout> | null = null;
  private searchSeq = 0;
  private historySeq = 0;
  private debounceMs: number;

  constructor(
    api: MarketRadarApi,
    options?: { isWebPreview?: boolean; debounceMs?: number },
  ) {
    this.api = api;
    this.debounceMs = options?.debounceMs ?? DEBOUNCE_MS;
    this.state = createInitialState(options?.isWebPreview ?? false);
  }

  getState(): MarketRadarState {
    return this.state;
  }

  subscribe(listener: StoreListener): () => void {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  }

  private emit(patch: Partial<MarketRadarState>): void {
    this.state = { ...this.state, ...patch };
    for (const listener of this.listeners) {
      listener(this.state);
    }
  }

  async bootstrap(): Promise<void> {
    if (this.state.isWebPreview) {
      return;
    }

    this.emit({ isBootstrapping: true, errorBanner: null });
    try {
      const [
        health,
        profiles,
        topQueries,
        basketItems,
        templates,
        optimizerSettings,
        syncStatus,
        backupSnapshots,
        backupSettings,
        aktuelResponse,
      ] = await Promise.all([
        this.api.healthCheck(),
        this.api.listLocationProfiles(),
        this.api.getTopQueries(20),
        this.api.listBasketItems().catch(() => [] as BasketItemView[]),
        this.api.listBasketTemplates().catch(() => [] as BasketTemplateView[]),
        this.api.getOptimizerSettings().catch(
          () =>
            ({
              maxStores: 2,
              minSavingsTry: 50,
              updatedAt: "",
            }) satisfies OptimizerSettings,
        ),
        this.api.getSyncStatus().catch(() => null),
        this.api.listBackupSnapshots().catch(() => [] as BackupSnapshotMeta[]),
        this.api.getBackupSettings().catch(
          () =>
            ({
              autoBackupEnabled: true,
              maxSnapshots: 10,
            }) satisfies BackupSettings,
        ),
        this.api.listAktuelDeals().catch(
          () =>
            ({
              deals: [],
              syncStates: [],
            }) satisfies AktuelListResponse,
        ),
      ]);
      const activeProfile = profiles.find((p) => p.isActive) ?? profiles[0] ?? null;
      this.emit({
        health,
        profiles,
        activeProfile,
        topQueries,
        basketItems,
        templates,
        optimizerSettings,
        syncStatus,
        backupSnapshots,
        backupSettings,
        aktuelDeals: aktuelResponse.deals,
        aktuelSyncStates: aktuelResponse.syncStates,
        isBootstrapping: false,
      });

      // Haftalik aktuel yenileme ve gunluk oto-yedek arka planda sessiz (UI bloklamaz)
      void this.refreshAktuelDeals(false);
      void this.runAutoBackupIfDue();
      if (activeProfile && basketItems.length > 0) {
        void this.optimizeBasket();
      }
      if (syncStatus?.configured) {
        void this.triggerSync(true);
      }
    } catch (err) {
      this.emit({
        isBootstrapping: false,
        errorBanner: toBanner(err),
      });
    }
  }

  setActiveTab(tab: ActiveTab): void {
    this.emit({ activeTab: tab });
    if (tab === "basket" && !this.state.isWebPreview && this.state.basketItems.length > 0) {
      void this.optimizeBasket();
      if (this.state.activeProfile) {
        void this.refreshBasketPrices(false, 6);
      }
    } else if (tab === "aktuel" && !this.state.isWebPreview) {
      void this.loadAktuelDeals(true);
    }
  }

  setSortMode(mode: SearchSortMode): void {
    this.emit({ sortMode: mode });
  }

  async saveProfile(input: LocationProfileInput): Promise<LocationProfile | null> {
    if (this.state.isWebPreview) {
      return null;
    }
    try {
      const saved = await this.api.saveLocationProfile(input);
      const profiles = await this.api.listLocationProfiles();
      const activeProfile = profiles.find((p) => p.isActive) ?? saved;
      this.emit({ profiles, activeProfile, errorBanner: null });
      if (this.state.query.trim().length >= 2) {
        await this.executeSearch(this.state.query, false);
      }
      await this.refreshBasketAndOptimize();
      if (this.state.activeProfile && this.state.basketItems.length > 0) {
        void this.refreshBasketPrices(false, 6);
      }
      this.scheduleBackgroundSync();
      return saved;
    } catch (err) {
      this.emit({ errorBanner: toBanner(err) });
      return null;
    }
  }

  async selectProfile(profileId: string): Promise<void> {
    if (this.state.isWebPreview) {
      return;
    }
    try {
      const activeProfile = await this.api.setActiveLocationProfile(profileId);
      const profiles = await this.api.listLocationProfiles();
      this.emit({ profiles, activeProfile, errorBanner: null });
      if (this.state.query.trim().length >= 2) {
        await this.executeSearch(this.state.query, false);
      }
      await this.refreshBasketAndOptimize();
      if (this.state.activeProfile && this.state.basketItems.length > 0) {
        void this.refreshBasketPrices(false, 6);
      }
      this.scheduleBackgroundSync();
    } catch (err) {
      this.emit({ errorBanner: toBanner(err) });
    }
  }

  async deleteProfile(profileId: string): Promise<void> {
    if (this.state.isWebPreview) {
      return;
    }
    const prevActiveId = this.state.activeProfile?.id ?? null;
    try {
      await this.api.deleteLocationProfile(profileId);
      const profiles = await this.api.listLocationProfiles();
      const activeProfile = profiles.find((p) => p.isActive) ?? profiles[0] ?? null;
      const activeChanged = prevActiveId !== (activeProfile?.id ?? null);
      this.emit({ profiles, activeProfile, errorBanner: null });
      if (activeChanged) {
        if (activeProfile && this.state.query.trim().length >= 2) {
          await this.executeSearch(this.state.query, false);
        }
        await this.refreshBasketAndOptimize();
        if (this.state.activeProfile && this.state.basketItems.length > 0) {
          void this.refreshBasketPrices(false, 6);
        }
      }
      this.scheduleBackgroundSync();
    } catch (err) {
      this.emit({ errorBanner: toBanner(err) });
    }
  }

  setQuery(rawQuery: string): void {
    this.emit({ query: rawQuery });

    if (this.debounceTimer !== null) {
      clearTimeout(this.debounceTimer);
      this.debounceTimer = null;
    }

    const trimmed = rawQuery.trim();
    if (trimmed.length === 0) {
      this.clearSearch();
      return;
    }
    if (trimmed.length < 2) {
      return;
    }

    this.debounceTimer = setTimeout(() => {
      this.debounceTimer = null;
      void this.executeSearch(trimmed, false);
    }, this.debounceMs);
  }

  async searchNow(rawQuery?: string, forceRefresh = false): Promise<void> {
    if (this.debounceTimer !== null) {
      clearTimeout(this.debounceTimer);
      this.debounceTimer = null;
    }

    const target = (rawQuery ?? this.state.query).trim();
    if (target.length === 0) {
      this.clearSearch();
      return;
    }
    this.emit({ query: target });
    await this.executeSearch(target, forceRefresh);
  }

  async retrySearch(): Promise<void> {
    const target = this.state.query.trim();
    if (target.length === 0) {
      await this.bootstrap();
      return;
    }
    await this.executeSearch(target, true);
  }

  clearSearch(): void {
    if (this.debounceTimer !== null) {
      clearTimeout(this.debounceTimer);
      this.debounceTimer = null;
    }
    this.searchSeq += 1;
    if (!this.state.isWebPreview) {
      void this.api.cancelSearch();
    }
    this.emit({
      query: "",
      normalizedQuery: "",
      products: [],
      selectedProductKey: null,
      selectedHistory: null,
      historyLoading: false,
      isSearching: false,
      fromCache: false,
      isStale: false,
      fetchedAt: null,
      warnings: [],
      errorBanner: null,
    });
  }

  async selectProduct(productKey: string): Promise<void> {
    const item = this.state.products.find((p) => p.product.productKey === productKey);
    if (!item) {
      return;
    }

    this.historySeq += 1;
    const seq = this.historySeq;
    this.emit({
      selectedProductKey: productKey,
      selectedHistory: null,
      historyLoading: true,
    });

    if (this.state.isWebPreview) {
      this.emit({ historyLoading: false });
      return;
    }

    try {
      const [history] = await Promise.all([
        this.api.getProductPriceHistory(productKey, 30),
        this.api.recordProductView(productKey, item.product.title).catch(() => undefined),
      ]);
      if (seq !== this.historySeq) {
        return;
      }
      this.emit({ selectedHistory: history, historyLoading: false });
      void this.refreshTopQueries();
      this.scheduleBackgroundSync();
    } catch (err) {
      if (seq !== this.historySeq) {
        return;
      }
      this.emit({ historyLoading: false, errorBanner: toBanner(err) });
    }
  }

  async refreshTopQueries(): Promise<void> {
    if (this.state.isWebPreview) {
      return;
    }
    try {
      const topQueries = await this.api.getTopQueries(20);
      this.emit({ topQueries });
    } catch {
      // İlk 20 yenilemesi ikincildir; mevcut veriyi silmez.
    }
  }

  async addToBasket(
    productKey: string,
    quantity = 1,
    note?: string | null,
  ): Promise<void> {
    if (this.state.isWebPreview) {
      return;
    }
    try {
      await this.api.addBasketItem(productKey, quantity, note ?? null);
      await this.refreshBasketAndOptimize();
      void this.refreshTopQueries();
      this.scheduleBackgroundSync();
    } catch (err) {
      this.emit({ errorBanner: toBanner(err) });
    }
  }

  async decrementBasketProduct(productKey: string): Promise<void> {
    if (this.state.isWebPreview) {
      return;
    }
    const entry = this.state.basketItems.find((b) => b.product.productKey === productKey);
    if (!entry) {
      return;
    }
    if (entry.item.quantity <= 1) {
      await this.removeBasketItem(entry.item.id);
    } else {
      await this.updateBasketItem({
        itemId: entry.item.id,
        quantity: entry.item.quantity - 1,
      });
    }
  }

  async updateBasketItem(input: UpdateBasketItemInput): Promise<void> {
    if (this.state.isWebPreview) {
      return;
    }
    try {
      await this.api.updateBasketItem(input);
      await this.refreshBasketAndOptimize();
      this.scheduleBackgroundSync();
    } catch (err) {
      this.emit({ errorBanner: toBanner(err) });
    }
  }

  async removeBasketItem(itemId: string): Promise<void> {
    if (this.state.isWebPreview) {
      return;
    }
    try {
      await this.api.removeBasketItem(itemId);
      await this.refreshBasketAndOptimize();
      this.scheduleBackgroundSync();
    } catch (err) {
      this.emit({ errorBanner: toBanner(err) });
    }
  }

  async clearCheckedBasketItems(): Promise<void> {
    if (this.state.isWebPreview) {
      return;
    }
    try {
      await this.api.clearCheckedBasketItems();
      await this.refreshBasketAndOptimize();
      this.scheduleBackgroundSync();
    } catch (err) {
      this.emit({ errorBanner: toBanner(err) });
    }
  }

  async saveBasketAsTemplate(
    name: string,
    productKeys?: string[],
  ): Promise<BasketTemplateView | null> {
    if (this.state.isWebPreview) {
      return null;
    }
    try {
      const saved = await this.api.saveBasketAsTemplate(name, productKeys);
      const templates = await this.api.listBasketTemplates();
      this.emit({ templates, errorBanner: null });
      this.scheduleBackgroundSync();
      return saved;
    } catch (err) {
      this.emit({ errorBanner: toBanner(err) });
      return null;
    }
  }

  async addTemplateItem(
    templateId: string,
    productKey: string,
    quantity = 1,
    note?: string | null,
  ): Promise<BasketTemplateView | null> {
    if (this.state.isWebPreview) {
      return null;
    }
    try {
      const updated = await this.api.addTemplateItem(
        templateId,
        productKey,
        quantity,
        note ?? null,
      );
      const templates = await this.api.listBasketTemplates();
      this.emit({ templates, errorBanner: null });
      this.scheduleBackgroundSync();
      return updated;
    } catch (err) {
      this.emit({ errorBanner: toBanner(err) });
      return null;
    }
  }

  async applyBasketTemplate(
    templateId: string,
    productKeys?: string[],
  ): Promise<number> {
    if (this.state.isWebPreview) {
      return 0;
    }
    try {
      const count = await this.api.applyBasketTemplate(templateId, productKeys);
      await this.refreshBasketAndOptimize();
      if (this.state.activeProfile && this.state.basketItems.length > 0) {
        void this.refreshBasketPrices(false, 6);
      }
      this.scheduleBackgroundSync();
      return count;
    } catch (err) {
      this.emit({ errorBanner: toBanner(err) });
      return 0;
    }
  }

  async removeTemplateItem(templateId: string, productKey: string): Promise<void> {
    if (this.state.isWebPreview) {
      return;
    }
    try {
      await this.api.removeTemplateItem(templateId, productKey);
      const templates = await this.api.listBasketTemplates();
      this.emit({ templates, errorBanner: null });
      this.scheduleBackgroundSync();
    } catch (err) {
      this.emit({ errorBanner: toBanner(err) });
    }
  }

  async deleteBasketTemplate(templateId: string): Promise<void> {
    if (this.state.isWebPreview) {
      return;
    }
    try {
      await this.api.deleteBasketTemplate(templateId);
      const templates = await this.api.listBasketTemplates();
      this.emit({ templates, errorBanner: null });
      this.scheduleBackgroundSync();
    } catch (err) {
      this.emit({ errorBanner: toBanner(err) });
    }
  }

  async saveOptimizerSettings(input: OptimizerSettingsInput): Promise<void> {
    if (this.state.isWebPreview) {
      return;
    }
    try {
      const optimizerSettings = await this.api.saveOptimizerSettings(input);
      this.emit({ optimizerSettings, errorBanner: null });
      if (this.state.basketItems.length > 0 && this.state.activeProfile) {
        await this.optimizeBasket();
      }
      this.scheduleBackgroundSync();
    } catch (err) {
      this.emit({ errorBanner: toBanner(err) });
    }
  }

  async optimizeBasket(): Promise<void> {
    if (this.state.isWebPreview) {
      return;
    }
    if (!this.state.activeProfile) {
      this.emit({ optimization: null, isOptimizing: false });
      return;
    }
    this.emit({ isOptimizing: true });
    try {
      const optimization = await this.api.optimizeBasket();
      this.emit({ optimization, isOptimizing: false });
    } catch (err) {
      this.emit({ isOptimizing: false, errorBanner: toBanner(err) });
    }
  }

  async refreshBasketPrices(force = true, maxAgeHours = 6): Promise<void> {
    if (this.state.isWebPreview || this.state.isRefreshingBasket) {
      return;
    }
    this.emit(
      force
        ? { isRefreshingBasket: true, errorBanner: null }
        : { isRefreshingBasket: true },
    );
    try {
      const optimization = await this.api.refreshBasketPrices({
        force,
        maxAgeHours,
      });
      const basketItems = await this.api.listBasketItems();
      this.emit({ basketItems, optimization, isRefreshingBasket: false });
    } catch (err) {
      this.emit(
        force
          ? { isRefreshingBasket: false, errorBanner: toBanner(err) }
          : { isRefreshingBasket: false },
      );
    }
  }

  async loadAktuelDeals(refreshIfEmpty = false): Promise<void> {
    if (this.state.isWebPreview) {
      return;
    }
    this.emit({ isLoadingAktuel: true, aktuelError: null });
    try {
      const response = await this.api.listAktuelDeals();
      this.emit({
        aktuelDeals: response.deals,
        aktuelSyncStates: response.syncStates,
        isLoadingAktuel: false,
      });
      if (refreshIfEmpty && response.deals.length === 0 && !this.state.isRefreshingAktuel) {
        void this.refreshAktuelDeals(false);
      }
    } catch (err) {
      const banner = toBanner(err);
      this.emit({
        isLoadingAktuel: false,
        aktuelError: banner.message,
      });
    }
  }

  async refreshAktuelDeals(force = false): Promise<void> {
    if (this.state.isWebPreview || this.state.isRefreshingAktuel) {
      return;
    }
    this.emit({
      isRefreshingAktuel: true,
      aktuelError: null,
      aktuelNotice: null,
    });
    try {
      const summary = await this.api.refreshAktuelDeals(force);
      const response = await this.api.listAktuelDeals();
      const notice =
        summary.warnings.length > 0
          ? "Bazı aktüel kaynakları yanıt vermedi; ulaşılabilen fırsatlar güncellendi."
          : null;
      this.emit({
        aktuelDeals: response.deals,
        aktuelSyncStates: response.syncStates,
        isRefreshingAktuel: false,
        aktuelNotice: notice,
      });
    } catch (err) {
      const banner = toBanner(err);
      this.emit({
        isRefreshingAktuel: false,
        aktuelError: force ? banner.message : null,
      });
    }
  }

  async refreshAktuel(force = false): Promise<void> {
    return this.refreshAktuelDeals(force);
  }

  async addAktuelDealToBasket(dealId: string, quantity = 1): Promise<boolean> {
    if (this.state.isWebPreview) {
      return false;
    }
    try {
      const added = await this.api.addAktuelDealToBasket(dealId, quantity);
      this.emit({
        aktuelProductKeyByDealId: {
          ...this.state.aktuelProductKeyByDealId,
          [dealId]: added.productKey,
        },
      });
      await this.refreshBasketAndOptimize();
      void this.refreshTopQueries();
      this.scheduleBackgroundSync();
      return true;
    } catch (err) {
      this.emit({ errorBanner: toBanner(err) });
      return false;
    }
  }

  async addAktuelDealToTemplate(
    templateId: string,
    dealId: string,
    quantity = 1,
  ): Promise<BasketTemplateView | null> {
    if (this.state.isWebPreview) {
      return null;
    }
    const prevTpl = this.state.templates.find((t) => t.id === templateId);
    const prevKeys = new Set((prevTpl?.items ?? []).map((i) => i.productKey));
    try {
      const updated = await this.api.addAktuelDealToTemplate(templateId, dealId, quantity);
      const templates = await this.api.listBasketTemplates();
      const deal = this.state.aktuelDeals.find((d) => d.id === dealId);
      const syntheticKey = deal
        ? `aktuel:${deal.chain}:${foldTurkish(deal.externalRef).replace(/\s+/g, "-")}`
        : null;
      const matchedItem =
        updated.items.find((i) => !prevKeys.has(i.productKey)) ??
        (syntheticKey ? updated.items.find((i) => i.productKey === syntheticKey) : undefined) ??
        (deal
          ? updated.items.find((i) => foldTurkish(i.title) === deal.canonicalName)
          : undefined);

      const aktuelProductKeyByDealId = matchedItem
        ? {
            ...this.state.aktuelProductKeyByDealId,
            [dealId]: matchedItem.productKey,
          }
        : this.state.aktuelProductKeyByDealId;

      this.emit({ templates, aktuelProductKeyByDealId, errorBanner: null });
      this.scheduleBackgroundSync();
      return updated;
    } catch (err) {
      this.emit({ errorBanner: toBanner(err) });
      return null;
    }
  }

  async saveSyncConfig(input: SyncConfigInput): Promise<SyncStatus | null> {
    if (this.state.isWebPreview) {
      return null;
    }
    try {
      const syncStatus = await this.api.saveSyncConfig(input);
      this.emit({ syncStatus, syncNotice: null, errorBanner: null });
      if (syncStatus.configured) {
        void this.triggerSync(true);
      }
      return syncStatus;
    } catch (err) {
      const banner = toBanner(err);
      this.emit({ syncNotice: banner.message });
      return null;
    }
  }

  async triggerSync(silent = false): Promise<void> {
    if (this.state.isWebPreview || this.state.isSyncing) {
      return;
    }
    if (!this.state.syncStatus?.configured) {
      if (!silent) {
        this.emit({ syncNotice: "Önce Turso URL ve token ayarlayın." });
      }
      return;
    }
    this.emit({ isSyncing: true, syncNotice: null });
    try {
      const report = await this.api.triggerSync();
      const [profiles, topQueries, basketItems, templates, optimizerSettings] =
        await Promise.all([
          this.api.listLocationProfiles().catch(() => this.state.profiles),
          this.api.getTopQueries(20).catch(() => this.state.topQueries),
          this.api.listBasketItems().catch(() => this.state.basketItems),
          this.api.listBasketTemplates().catch(() => this.state.templates),
          this.api.getOptimizerSettings().catch(() => this.state.optimizerSettings),
        ]);
      const activeProfile = profiles.find((p) => p.isActive) ?? profiles[0] ?? null;
      const shouldClearOptimization = !activeProfile || basketItems.length === 0;
      this.emit({
        isSyncing: false,
        syncStatus: report.status,
        syncNotice: silent
          ? null
          : `Senkronize edildi (${report.pushedRows}↑ / ${report.pulledRows}↓)`,
        profiles,
        activeProfile,
        topQueries,
        basketItems,
        templates,
        optimizerSettings,
        ...(shouldClearOptimization ? { optimization: null } : {}),
      });
      if (!shouldClearOptimization && report.pulledRows > 0) {
        void this.optimizeBasket();
      }
    } catch (err) {
      const banner = toBanner(err);
      const nextStatus = await this.api.getSyncStatus().catch(() => this.state.syncStatus);
      this.emit({
        isSyncing: false,
        syncStatus: nextStatus,
        syncNotice: banner.message,
        errorBanner: silent ? this.state.errorBanner : banner,
      });
    }
  }

  async exportBackupJson(): Promise<string> {
    if (this.state.isWebPreview) {
      throw new Error("Yedekleme yalnızca Tauri uygulamasında kullanılabilir.");
    }
    return this.api.exportLocalBackupJson();
  }

  async importBackupJson(jsonStr: string): Promise<BackupImportSummary> {
    if (this.state.isWebPreview) {
      throw new Error("Geri yükleme yalnızca Tauri uygulamasında kullanılabilir.");
    }
    const summary = await this.api.importLocalBackupJson(jsonStr);
    await this.reloadAfterBackupRestore();
    return summary;
  }

  async createBackupSnapshot(): Promise<BackupSnapshotMeta> {
    if (this.state.isWebPreview) {
      throw new Error("Yedekleme yalnızca Tauri uygulamasında kullanılabilir.");
    }
    const created = await this.api.createBackupSnapshot("manual");
    const backupSnapshots = await this.api
      .listBackupSnapshots()
      .catch(() => [created, ...this.state.backupSnapshots]);
    this.emit({ backupSnapshots });
    return created;
  }

  async restoreBackupSnapshot(snapshotId: string): Promise<BackupImportSummary> {
    if (this.state.isWebPreview) {
      throw new Error("Geri yükleme yalnızca Tauri uygulamasında kullanılabilir.");
    }
    const summary = await this.api.restoreBackupSnapshot(snapshotId);
    await this.reloadAfterBackupRestore();
    return summary;
  }

  async deleteBackupSnapshot(snapshotId: string): Promise<void> {
    if (this.state.isWebPreview) {
      return;
    }
    await this.api.deleteBackupSnapshot(snapshotId);
    const backupSnapshots = await this.api
      .listBackupSnapshots()
      .catch(() => this.state.backupSnapshots.filter((s) => s.id !== snapshotId));
    this.emit({ backupSnapshots });
  }

  async setAutoBackupEnabled(enabled: boolean): Promise<BackupSettings> {
    if (this.state.isWebPreview) {
      return this.state.backupSettings;
    }
    const backupSettings = await this.api.saveBackupSettings(enabled);
    this.emit({ backupSettings });
    return backupSettings;
  }

  private async runAutoBackupIfDue(): Promise<void> {
    if (this.state.isWebPreview) {
      return;
    }
    try {
      const created = await this.api.maybeRunAutoBackup();
      if (created) {
        const backupSnapshots = await this.api
          .listBackupSnapshots()
          .catch(() => [created, ...this.state.backupSnapshots]);
        this.emit({ backupSnapshots });
      }
    } catch {
      // Oto-yedek ikincildir; hata banner'iyla kullaniciyi bolmez.
    }
  }

  private async reloadAfterBackupRestore(): Promise<void> {
    const [
      profiles,
      basketItems,
      templates,
      optimizerSettings,
      topQueries,
      backupSnapshots,
    ] = await Promise.all([
      this.api.listLocationProfiles().catch(() => this.state.profiles),
      this.api.listBasketItems().catch(() => this.state.basketItems),
      this.api.listBasketTemplates().catch(() => this.state.templates),
      this.api.getOptimizerSettings().catch(() => this.state.optimizerSettings),
      this.api.getTopQueries(20).catch(() => this.state.topQueries),
      this.api.listBackupSnapshots().catch(() => this.state.backupSnapshots),
    ]);
    const activeProfile = profiles.find((p) => p.isActive) ?? profiles[0] ?? null;
    this.emit({
      profiles,
      activeProfile,
      basketItems,
      templates,
      optimizerSettings,
      topQueries,
      backupSnapshots,
      errorBanner: null,
    });
    if (activeProfile && basketItems.length > 0) {
      await this.optimizeBasket();
    } else {
      this.emit({ optimization: null });
    }
    this.scheduleBackgroundSync();
  }

  private scheduleBackgroundSync(): void {
    if (this.state.isWebPreview || !this.state.syncStatus?.configured) {
      return;
    }
    if (this.syncTimer !== null) {
      clearTimeout(this.syncTimer);
    }
    this.syncTimer = setTimeout(() => {
      this.syncTimer = null;
      void this.triggerSync(true);
    }, SYNC_DEBOUNCE_MS);
  }

  private async refreshBasketAndOptimize(): Promise<void> {
    try {
      const basketItems = await this.api.listBasketItems();
      this.emit({ basketItems });
      if (this.state.activeProfile && basketItems.length > 0) {
        const optimization = await this.api.optimizeBasket();
        this.emit({ optimization });
      } else {
        this.emit({ optimization: null });
      }
    } catch (err) {
      this.emit({ errorBanner: toBanner(err) });
    }
  }

  private async executeSearch(query: string, forceRefresh: boolean): Promise<void> {
    if (this.state.isWebPreview) {
      return;
    }

    this.searchSeq += 1;
    const seq = this.searchSeq;
    void this.api.cancelSearch();
    this.emit({ isSearching: true, errorBanner: null });

    try {
      const response = await this.api.searchProducts(query, forceRefresh);
      if (seq !== this.searchSeq) {
        return;
      }

      const nextSelectedKey =
        response.products.find((p) => p.product.productKey === this.state.selectedProductKey)
          ?.product.productKey ??
        response.products[0]?.product.productKey ??
        null;

      const primaryWarning = response.warnings[0];
      const banner =
        response.isStale && primaryWarning
          ? {
              code: primaryWarning.code,
              message: `${getErrorLabelTr(primaryWarning.code)} — yerel önbellek gösteriliyor`,
              retryable: primaryWarning.retryable,
            }
          : null;

      this.emit({
        normalizedQuery: response.normalizedQuery,
        products: response.products,
        selectedProductKey: nextSelectedKey,
        isSearching: false,
        fromCache: response.fromCache,
        isStale: response.isStale,
        fetchedAt: response.fetchedAt,
        warnings: response.warnings,
        errorBanner: banner,
      });

      void this.refreshTopQueries();
      if (nextSelectedKey) {
        await this.loadHistorySilent(nextSelectedKey);
      } else {
        this.emit({ selectedHistory: null, historyLoading: false });
      }
    } catch (err) {
      if (seq !== this.searchSeq) {
        return;
      }
      // Onbellek sonuclari silinmez; hata banner'i ile korunur.
      this.emit({
        isSearching: false,
        errorBanner: toBanner(err),
      });
    }
  }

  private async loadHistorySilent(productKey: string): Promise<void> {
    this.historySeq += 1;
    const seq = this.historySeq;
    this.emit({ historyLoading: true });
    try {
      const history = await this.api.getProductPriceHistory(productKey, 30);
      if (seq !== this.historySeq) {
        return;
      }
      this.emit({ selectedHistory: history, historyLoading: false });
    } catch {
      if (seq !== this.historySeq) {
        return;
      }
      this.emit({ historyLoading: false });
    }
  }
}
