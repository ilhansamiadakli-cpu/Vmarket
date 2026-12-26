import { getErrorLabelTr, isAppError } from "./errors";
import type { AppError } from "./errors";
import type { HealthStatus, MarketRadarApi } from "./ipc";
import type {
  LocationProfile,
  LocationProfileInput,
  PriceHistorySummary,
  ProductWithOffers,
  TopQueryItem,
} from "./types";

export interface MarketRadarState {
  runtimeReady: boolean;
  isWebPreview: boolean;
  health: HealthStatus | null;
  profiles: LocationProfile[];
  activeProfile: LocationProfile | null;
  topQueries: TopQueryItem[];
  query: string;
  normalizedQuery: string;
  products: ProductWithOffers[];
  selectedProductKey: string | null;
  selectedHistory: PriceHistorySummary | null;
  historyLoading: boolean;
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
    query: "",
    normalizedQuery: "",
    products: [],
    selectedProductKey: null,
    selectedHistory: null,
    historyLoading: false,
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
      const [health, profiles, topQueries] = await Promise.all([
        this.api.healthCheck(),
        this.api.listLocationProfiles(),
        this.api.getTopQueries(20),
      ]);
      const activeProfile = profiles.find((p) => p.isActive) ?? profiles[0] ?? null;
      this.emit({
        health,
        profiles,
        activeProfile,
        topQueries,
        isBootstrapping: false,
      });
    } catch (err) {
      this.emit({
        isBootstrapping: false,
        errorBanner: toBanner(err),
      });
    }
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
    } catch (err) {
      this.emit({ errorBanner: toBanner(err) });
    }
  }

  async deleteProfile(profileId: string): Promise<void> {
    if (this.state.isWebPreview) {
      return;
    }
    try {
      await this.api.deleteLocationProfile(profileId);
      const profiles = await this.api.listLocationProfiles();
      const activeProfile = profiles.find((p) => p.isActive) ?? profiles[0] ?? null;
      this.emit({ profiles, activeProfile, errorBanner: null });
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
