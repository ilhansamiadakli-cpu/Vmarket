import { describe, expect, it, vi } from "vitest";
import type { MarketRadarApi } from "../ipc";
import { MarketRadarStore } from "../store";
import type {
  AktuelDeal,
  AktuelListResponse,
  BasketItem,
  BasketItemView,
  BasketOptimizationResult,
  BasketTemplateView,
  LocationProfile,
  OptimizerSettings,
  ProductWithOffers,
  SearchResponse,
} from "../types";

const sampleProfile: LocationProfile = {
  id: "loc-of",
  label: "Trabzon / Of",
  city: "Trabzon",
  district: "Of",
  latitude: 40.9406,
  longitude: 40.2592,
  radiusKm: 5,
  isActive: true,
  createdAt: "2026-12-26T19:00:00Z",
  updatedAt: "2026-12-26T19:00:00Z",
};

const sampleProduct: ProductWithOffers = {
  product: {
    productKey: "src:marketfiyati:0B9I",
    barcode: null,
    title: "Teksüt Kaşar Peyniri 700 Gr",
    brand: "Teksüt",
    canonicalName: "teksut kasar peyniri 700 gr",
    canonicalCategory: "Peynir",
    unitType: "GRAM",
    netQuantity: 700,
    packCount: 1,
    imageUrl: null,
    sourceAdapter: "marketfiyati",
    firstSeenAt: "2026-12-26T19:00:00Z",
    updatedAt: "2026-12-26T19:00:00Z",
  },
  offers: [
    {
      storeId: "bim-O080",
      chain: "BIM",
      branchName: "Fatih Cad Of Trabzon",
      priceTry: 419,
      unitPriceTry: 598.57,
      unitPriceBasis: "KG",
      isDiscounted: false,
      observedAt: "2026-12-26T05:23:00Z",
      lastSeenAt: "2026-12-26T05:23:00Z",
      sourceAdapter: "marketfiyati",
    },
  ],
};

function makeApi(overrides?: Partial<MarketRadarApi>): MarketRadarApi {
  return {
    healthCheck: vi.fn(async () => ({ status: "ok", version: "0.1.0" })),
    listLocationProfiles: vi.fn(async () => [sampleProfile]),
    saveLocationProfile: vi.fn(async () => sampleProfile),
    setActiveLocationProfile: vi.fn(async () => sampleProfile),
    deleteLocationProfile: vi.fn(async () => undefined),
    searchProducts: vi.fn(
      async (query: string): Promise<SearchResponse> => ({
        query,
        normalizedQuery: query.toLowerCase(),
        locationProfileId: "loc-of",
        products: [sampleProduct],
        fromCache: false,
        isStale: false,
        fetchedAt: "2026-12-26T19:00:00Z",
        warnings: [],
      }),
    ),
    cancelSearch: vi.fn(async () => undefined),
    getTopQueries: vi.fn(async () => []),
    recordProductView: vi.fn(async () => undefined),
    getProductPriceHistory: vi.fn(async (productKey: string) => ({
      productKey,
      days: 30,
      min30d: 419,
      max30d: 419,
      avg30d: 419,
      latestPriceTry: 419,
      previousPriceTry: null,
      changePercent: null,
      isFakeDiscount: false,
      points: [],
    })),
    listBasketItems: vi.fn(async (): Promise<BasketItemView[]> => []),
    addBasketItem: vi.fn(
      async (productKey: string, quantity = 1, note = null): Promise<BasketItem> => ({
        id: "b-1",
        productKey,
        quantity,
        note,
        isChecked: false,
        sortOrder: 0,
        createdAt: "2026-12-26T19:00:00Z",
        updatedAt: "2026-12-26T19:00:00Z",
      }),
    ),
    updateBasketItem: vi.fn(
      async (input): Promise<BasketItem> => ({
        id: input.itemId,
        productKey: "src:marketfiyati:0B9I",
        quantity: input.quantity ?? 1,
        note: input.clearNote ? null : (input.note ?? null),
        isChecked: input.isChecked ?? false,
        sortOrder: 0,
        createdAt: "2026-12-26T19:00:00Z",
        updatedAt: "2026-12-26T19:00:00Z",
      }),
    ),
    removeBasketItem: vi.fn(async () => undefined),
    clearCheckedBasketItems: vi.fn(async () => 0),
    listBasketTemplates: vi.fn(async (): Promise<BasketTemplateView[]> => []),
    saveBasketAsTemplate: vi.fn(
      async (name: string): Promise<BasketTemplateView> => ({
        id: "tpl-1",
        name,
        sortOrder: 0,
        createdAt: "2026-12-27T00:00:00Z",
        updatedAt: "2026-12-27T00:00:00Z",
        items: [],
      }),
    ),
    applyBasketTemplate: vi.fn(async () => 0),
    addTemplateItem: vi.fn(
      async (templateId: string, productKey: string): Promise<BasketTemplateView> => ({
        id: templateId,
        name: "Şablon",
        sortOrder: 0,
        createdAt: "2026-12-27T00:00:00Z",
        updatedAt: "2026-12-27T00:00:00Z",
        items: [
          {
            id: "ti-added",
            templateId,
            productKey,
            title: sampleProduct.product.title,
            brand: "Teksüt",
            quantity: 1,
            note: null,
            sortOrder: 0,
          },
        ],
      }),
    ),
    removeTemplateItem: vi.fn(async () => undefined),
    deleteBasketTemplate: vi.fn(async () => undefined),
    getOptimizerSettings: vi.fn(
      async (): Promise<OptimizerSettings> => ({
        maxStores: 2,
        minSavingsTry: 50,
        updatedAt: "2026-12-26T19:00:00Z",
      }),
    ),
    saveOptimizerSettings: vi.fn(
      async (input): Promise<OptimizerSettings> => ({
        maxStores: input.maxStores,
        minSavingsTry: input.minSavingsTry,
        updatedAt: "2026-12-26T19:00:00Z",
      }),
    ),
    optimizeBasket: vi.fn(
      async (): Promise<BasketOptimizationResult> => ({
        locationProfileId: "loc-of",
        settings: { maxStores: 2, minSavingsTry: 50, updatedAt: "2026-12-26T19:00:00Z" },
        recommendedMode: "SINGLE",
        recommendationSummary: "Tek market: BİM (419,00 ₺)",
        recommendationReason: "Yeterli tasarruf yok",
        savingsTry: 0,
        commonItemsSavingsTry: null,
        bestSingleStore: null,
        singleStorePlans: [],
        bestSplitPlan: null,
        warnings: [],
      }),
    ),
    refreshBasketPrices: vi.fn(
      async (): Promise<BasketOptimizationResult> => ({
        locationProfileId: "loc-of",
        settings: { maxStores: 2, minSavingsTry: 50, updatedAt: "2026-12-26T19:00:00Z" },
        recommendedMode: "SINGLE",
        recommendationSummary: "Tek market: BİM (419,00 ₺)",
        recommendationReason: "Yeterli tasarruf yok",
        savingsTry: 0,
        commonItemsSavingsTry: null,
        bestSingleStore: null,
        singleStorePlans: [],
        bestSplitPlan: null,
        warnings: [],
      }),
    ),
    refreshAktuelDeals: vi.fn(async () => ({
      fetchedCount: 0,
      cachedCount: 0,
      fromCache: true,
      warnings: [],
    })),
    listAktuelDeals: vi.fn(
      async (): Promise<AktuelListResponse> => ({
        deals: [],
        syncStates: [],
      }),
    ),
    addAktuelDealToBasket: vi.fn(
      async (dealId: string, quantity = 1): Promise<BasketItem> => ({
        id: `b-${dealId}`,
        productKey: `aktuel:SOK:${dealId}`,
        quantity,
        note: null,
        isChecked: false,
        sortOrder: 0,
        createdAt: "2026-12-27T00:00:00Z",
        updatedAt: "2026-12-27T00:00:00Z",
      }),
    ),
    addAktuelDealToTemplate: vi.fn(
      async (templateId: string, dealId: string): Promise<BasketTemplateView> => ({
        id: templateId,
        name: "Fırsatlar",
        sortOrder: 0,
        createdAt: "2026-12-27T00:00:00Z",
        updatedAt: "2026-12-27T00:00:00Z",
        items: [
          {
            id: "ti-aktuel",
            templateId,
            productKey: `aktuel:SOK:${dealId}`,
            title: "Aktüel Ürün",
            brand: null,
            quantity: 1,
            note: null,
            sortOrder: 0,
          },
        ],
      }),
    ),
    getSyncStatus: vi.fn(async () => ({
      configured: false,
      databaseUrlMasked: null,
      lastSyncedAt: null,
      lastErrorCode: null,
      lastErrorMessage: null,
    })),
    saveSyncConfig: vi.fn(async (input) => ({
      configured: !input.clearConfig,
      databaseUrlMasked: input.clearConfig ? null : "https://vmarket-test.turso.io",
      lastSyncedAt: null,
      lastErrorCode: null,
      lastErrorMessage: null,
    })),
    triggerSync: vi.fn(async () => ({
      pushedRows: 0,
      pulledRows: 0,
      syncedAt: "2026-12-26T20:00:00Z",
      status: {
        configured: true,
        databaseUrlMasked: "https://vmarket-test.turso.io",
        lastSyncedAt: "2026-12-26T20:00:00Z",
        lastErrorCode: null,
        lastErrorMessage: null,
      },
    })),
    exportLocalBackupJson: vi.fn(async () => '{"schemaVersion":1,"app":"Vmarket"}'),
    importLocalBackupJson: vi.fn(async () => ({
      profiles: 0,
      basketItems: 0,
      templates: 0,
      topQueries: 0,
    })),
    listBackupSnapshots: vi.fn(async () => []),
    createBackupSnapshot: vi.fn(async () => ({
      id: "vmarket-snap-20261227-210000-manual.json",
      createdAt: "2026-12-27T21:00:00Z",
      kind: "manual",
      profilesCount: 1,
      basketItemsCount: 1,
      templatesCount: 0,
      sizeBytes: 512,
    })),
    restoreBackupSnapshot: vi.fn(async () => ({
      profiles: 0,
      basketItems: 0,
      templates: 0,
      topQueries: 0,
    })),
    deleteBackupSnapshot: vi.fn(async () => undefined),
    getBackupSettings: vi.fn(async () => ({
      autoBackupEnabled: true,
      maxSnapshots: 10,
    })),
    saveBackupSettings: vi.fn(async (autoBackupEnabled: boolean) => ({
      autoBackupEnabled,
      maxSnapshots: 10,
    })),
    maybeRunAutoBackup: vi.fn(async () => null),
    ...overrides,
  };
}

describe("MarketRadarStore", () => {
  it("loads profile and top queries on bootstrap", async () => {
    const api = makeApi();
    const store = new MarketRadarStore(api, { debounceMs: 5 });
    await store.bootstrap();

    const state = store.getState();
    expect(state.activeProfile?.id).toBe("loc-of");
    expect(state.health?.status).toBe("ok");
    expect(state.isBootstrapping).toBe(false);
  });

  it("debounces rapid typing and cancels previous query", async () => {
    vi.useFakeTimers();
    const api = makeApi();
    const store = new MarketRadarStore(api, { debounceMs: 100 });

    store.setQuery("ka");
    store.setQuery("kaş");
    store.setQuery("kaşar");

    expect(api.searchProducts).not.toHaveBeenCalled();

    await vi.advanceTimersByTimeAsync(120);
    expect(api.searchProducts).toHaveBeenCalledTimes(1);
    expect(api.searchProducts).toHaveBeenCalledWith("kaşar", false);
    vi.useRealTimers();
  });

  it("preserves cached results when a refresh fails with NET_OFFLINE", async () => {
    const searchProducts = vi
      .fn<MarketRadarApi["searchProducts"]>()
      .mockResolvedValueOnce({
        query: "kaşar",
        normalizedQuery: "kasar",
        locationProfileId: "loc-of",
        products: [sampleProduct],
        fromCache: false,
        isStale: false,
        fetchedAt: "2026-12-26T19:00:00Z",
        warnings: [],
      })
      .mockRejectedValueOnce({
        code: "NET_OFFLINE",
        message: "offline",
        retryable: true,
      });

    const store = new MarketRadarStore(makeApi({ searchProducts }), {
      debounceMs: 10,
    });

    await store.searchNow("kaşar");
    expect(store.getState().products).toHaveLength(1);

    await store.retrySearch();
    const state = store.getState();
    expect(state.products).toHaveLength(1);
    expect(state.errorBanner?.code).toBe("NET_OFFLINE");
    expect(state.errorBanner?.retryable).toBe(true);
  });

  it("defaults sort mode to UNIT_PRICE_ASC and updates basket + optimization on add", async () => {
    const basketView: BasketItemView = {
      item: {
        id: "b-1",
        productKey: sampleProduct.product.productKey,
        quantity: 1,
        note: null,
        isChecked: false,
        sortOrder: 0,
        createdAt: "2026-12-26T19:00:00Z",
        updatedAt: "2026-12-26T19:00:00Z",
      },
      product: sampleProduct.product,
      offers: sampleProduct.offers,
      aktuelBadges: [],
    };
    const api = makeApi({
      listBasketItems: vi.fn(async () => [basketView]),
    });
    const store = new MarketRadarStore(api, { debounceMs: 5 });
    expect(store.getState().sortMode).toBe("UNIT_PRICE_ASC");

    await store.bootstrap();
    await store.addToBasket(sampleProduct.product.productKey, 1);

    expect(api.addBasketItem).toHaveBeenCalledWith(sampleProduct.product.productKey, 1, null);
    expect(api.optimizeBasket).toHaveBeenCalled();
    expect(store.getState().basketItems).toHaveLength(1);

    await store.selectProfile("loc-of");
    expect(api.optimizeBasket).toHaveBeenCalledTimes(3);
  });

  it("triggers background sync on bootstrap when configured and keeps local data on SYNC_DEFERRED", async () => {
    const getSyncStatus = vi.fn(async () => ({
      configured: true,
      databaseUrlMasked: "https://vmarket-test.turso.io",
      lastSyncedAt: null,
      lastErrorCode: null,
      lastErrorMessage: null,
    }));
    const triggerSync = vi.fn().mockRejectedValueOnce({
      code: "SYNC_DEFERRED",
      message: "offline",
      retryable: true,
    });
    const api = makeApi({ getSyncStatus, triggerSync });
    const store = new MarketRadarStore(api, { debounceMs: 5 });

    await store.bootstrap();
    await Promise.resolve();
    await Promise.resolve();

    expect(triggerSync).toHaveBeenCalledTimes(1);
    const state = store.getState();
    expect(state.activeProfile?.id).toBe("loc-of");
    expect(state.errorBanner).toBeNull();
    expect(state.syncNotice).toBe("Senkronizasyon ertelendi");
  });

  it("refreshes search and basket optimization when deleteProfile changes active profile", async () => {
    const secondProfile: LocationProfile = {
      ...sampleProfile,
      id: "loc-andirin",
      label: "Kahramanmaraş / Andırın",
      isActive: true,
    };
    const listLocationProfiles = vi
      .fn<MarketRadarApi["listLocationProfiles"]>()
      .mockResolvedValueOnce([sampleProfile, { ...secondProfile, isActive: false }])
      .mockResolvedValueOnce([secondProfile]);
    const basketView: BasketItemView = {
      item: {
        id: "b-1",
        productKey: sampleProduct.product.productKey,
        quantity: 2,
        note: null,
        isChecked: false,
        sortOrder: 0,
        createdAt: "2026-12-26T19:00:00Z",
        updatedAt: "2026-12-26T19:00:00Z",
      },
      product: sampleProduct.product,
      offers: sampleProduct.offers,
      aktuelBadges: [],
    };
    const api = makeApi({
      listLocationProfiles,
      listBasketItems: vi.fn(async () => [basketView]),
    });
    const store = new MarketRadarStore(api, { debounceMs: 5 });

    await store.bootstrap();
    await store.searchNow("kaşar");
    const searchesBefore = vi.mocked(api.searchProducts).mock.calls.length;
    const optBefore = vi.mocked(api.optimizeBasket).mock.calls.length;

    await store.deleteProfile("loc-of");

    expect(store.getState().activeProfile?.id).toBe("loc-andirin");
    expect(vi.mocked(api.searchProducts).mock.calls.length).toBe(searchesBefore + 1);
    expect(vi.mocked(api.optimizeBasket).mock.calls.length).toBe(optBefore + 1);

    await store.decrementBasketProduct(sampleProduct.product.productKey);
    expect(api.updateBasketItem).toHaveBeenCalledWith({ itemId: "b-1", quantity: 1 });
  });

  it("triggers silent force=false basket refresh when opening basket tab without surfacing errors", async () => {
    const basketView: BasketItemView = {
      item: {
        id: "b-1",
        productKey: sampleProduct.product.productKey,
        quantity: 1,
        note: null,
        isChecked: false,
        sortOrder: 0,
        createdAt: "2026-12-26T19:00:00Z",
        updatedAt: "2026-12-26T19:00:00Z",
      },
      product: sampleProduct.product,
      offers: sampleProduct.offers,
      aktuelBadges: [],
    };
    const refreshBasketPrices = vi
      .fn<MarketRadarApi["refreshBasketPrices"]>()
      .mockRejectedValueOnce({
        code: "NET_OFFLINE",
        message: "offline",
        retryable: true,
      });
    const api = makeApi({
      listBasketItems: vi.fn(async () => [basketView]),
      refreshBasketPrices,
    });
    const store = new MarketRadarStore(api, { debounceMs: 5 });

    await store.bootstrap();
    store.setActiveTab("basket");
    await Promise.resolve();
    await Promise.resolve();

    expect(refreshBasketPrices).toHaveBeenCalledWith({
      force: false,
      maxAgeHours: 6,
    });
    expect(store.getState().errorBanner).toBeNull();
    expect(store.getState().basketItems).toHaveLength(1);
    expect(store.getState().isRefreshingBasket).toBe(false);
  });

  it("saves basket as template and applies template with silent refresh", async () => {
    const sampleTpl: BasketTemplateView = {
      id: "tpl-haftalik",
      name: "Haftalık Temel",
      sortOrder: 0,
      createdAt: "2026-12-27T00:00:00Z",
      updatedAt: "2026-12-27T00:00:00Z",
      items: [
        {
          id: "ti-1",
          templateId: "tpl-haftalik",
          productKey: sampleProduct.product.productKey,
          title: sampleProduct.product.title,
          brand: "Teksüt",
          quantity: 1,
          note: null,
          sortOrder: 0,
        },
      ],
    };
    const basketView: BasketItemView = {
      item: {
        id: "b-1",
        productKey: sampleProduct.product.productKey,
        quantity: 1,
        note: null,
        isChecked: false,
        sortOrder: 0,
        createdAt: "2026-12-27T00:00:00Z",
        updatedAt: "2026-12-27T00:00:00Z",
      },
      product: sampleProduct.product,
      offers: sampleProduct.offers,
      aktuelBadges: [],
    };
    const listBasketTemplates = vi
      .fn<MarketRadarApi["listBasketTemplates"]>()
      .mockResolvedValueOnce([])
      .mockResolvedValueOnce([sampleTpl]);
    const api = makeApi({
      listBasketTemplates,
      saveBasketAsTemplate: vi.fn(async () => sampleTpl),
      applyBasketTemplate: vi.fn(async () => 1),
      listBasketItems: vi.fn(async () => [basketView]),
    });
    const store = new MarketRadarStore(api, { debounceMs: 5 });

    await store.bootstrap();
    const saved = await store.saveBasketAsTemplate("Haftalık Temel");
    expect(saved?.id).toBe("tpl-haftalik");
    expect(store.getState().templates).toHaveLength(1);

    const applied = await store.applyBasketTemplate("tpl-haftalik");
    expect(applied).toBe(1);
    expect(api.applyBasketTemplate).toHaveBeenCalledWith("tpl-haftalik", undefined);
    expect(api.optimizeBasket).toHaveBeenCalled();
    expect(api.refreshBasketPrices).toHaveBeenCalledWith({
      force: false,
      maxAgeHours: 6,
    });
  });

  it("reloads profiles, basket, templates, settings, top queries, and optimization after importBackupJson", async () => {
    const importedProfile: LocationProfile = {
      ...sampleProfile,
      id: "loc-imported",
      label: "Ankara / Çankaya",
    };
    const importedBasket: BasketItemView = {
      item: {
        id: "b-imp",
        productKey: sampleProduct.product.productKey,
        quantity: 2,
        note: "Yedek",
        isChecked: false,
        sortOrder: 0,
        createdAt: "2026-12-27T00:00:00Z",
        updatedAt: "2026-12-27T00:00:00Z",
      },
      product: sampleProduct.product,
      offers: sampleProduct.offers,
      aktuelBadges: [],
    };
    const importedTemplate: BasketTemplateView = {
      id: "tpl-imp",
      name: "Kahvaltılık",
      sortOrder: 0,
      createdAt: "2026-12-27T00:00:00Z",
      updatedAt: "2026-12-27T00:00:00Z",
      items: [],
    };
    const api = makeApi({
      importLocalBackupJson: vi.fn(async () => ({
        profiles: 1,
        basketItems: 1,
        templates: 1,
        topQueries: 1,
      })),
      listLocationProfiles: vi.fn(async () => [importedProfile]),
      listBasketItems: vi.fn(async () => [importedBasket]),
      listBasketTemplates: vi.fn(async () => [importedTemplate]),
      getOptimizerSettings: vi.fn(async () => ({
        maxStores: 3,
        minSavingsTry: 75,
        updatedAt: "2026-12-27T00:00:00Z",
      })),
      getTopQueries: vi.fn(async () => [
        {
          normalizedQuery: "kasar",
          displayLabel: "Kaşar",
          canonicalProductKey: sampleProduct.product.productKey,
          searchCount: 2,
          viewCount: 3,
          isPinned: true,
          lastInteractedAt: "2026-12-27T00:00:00Z",
        },
      ]),
    });
    const store = new MarketRadarStore(api, { debounceMs: 5 });

    const summary = await store.importBackupJson('{"schemaVersion":1,"app":"Vmarket"}');
    expect(summary).toEqual({
      profiles: 1,
      basketItems: 1,
      templates: 1,
      topQueries: 1,
    });

    const state = store.getState();
    expect(state.activeProfile?.id).toBe("loc-imported");
    expect(state.basketItems).toHaveLength(1);
    expect(state.templates).toHaveLength(1);
    expect(state.optimizerSettings.maxStores).toBe(3);
    expect(state.topQueries).toHaveLength(1);
    expect(api.optimizeBasket).toHaveBeenCalledTimes(1);
  });

  it("adds product directly to template via addTemplateItem and restores snapshot via restoreBackupSnapshot", async () => {
    const updatedTpl: BasketTemplateView = {
      id: "tpl-temizlik",
      name: "Temizlik",
      sortOrder: 0,
      createdAt: "2026-12-27T00:00:00Z",
      updatedAt: "2026-12-27T00:00:00Z",
      items: [
        {
          id: "ti-1",
          templateId: "tpl-temizlik",
          productKey: sampleProduct.product.productKey,
          title: sampleProduct.product.title,
          brand: "Teksüt",
          quantity: 1,
          note: null,
          sortOrder: 0,
        },
      ],
    };
    const restoredBasket: BasketItemView = {
      item: {
        id: "b-snap",
        productKey: sampleProduct.product.productKey,
        quantity: 1,
        note: null,
        isChecked: false,
        sortOrder: 0,
        createdAt: "2026-12-27T00:00:00Z",
        updatedAt: "2026-12-27T00:00:00Z",
      },
      product: sampleProduct.product,
      offers: sampleProduct.offers,
      aktuelBadges: [],
    };
    const api = makeApi({
      addTemplateItem: vi.fn(async () => updatedTpl),
      listBasketTemplates: vi.fn(async () => [updatedTpl]),
      restoreBackupSnapshot: vi.fn(async () => ({
        profiles: 1,
        basketItems: 1,
        templates: 1,
        topQueries: 0,
      })),
      listBasketItems: vi.fn(async () => [restoredBasket]),
    });
    const store = new MarketRadarStore(api, { debounceMs: 5 });

    const resTpl = await store.addTemplateItem("tpl-temizlik", sampleProduct.product.productKey);
    expect(resTpl?.items).toHaveLength(1);
    expect(api.addBasketItem).not.toHaveBeenCalled();
    expect(store.getState().templates[0].id).toBe("tpl-temizlik");

    const summary = await store.restoreBackupSnapshot("vmarket-snap-20261227-210000-manual.json");
    expect(summary.basketItems).toBe(1);
    expect(store.getState().basketItems).toHaveLength(1);
    expect(api.optimizeBasket).toHaveBeenCalledTimes(1);
  });

  it("switches to aktuel tab, loads cached deals, and refreshes when empty or forced", async () => {
    const sampleDeal: AktuelDeal = {
      id: "migros:2026-12-27:11550470",
      chain: "MIGROS",
      sourceAdapter: "migros_aktuel",
      externalRef: "11550470",
      title: "Sütaş Pratik Şişe Ayran 1 L",
      brand: "Sütaş",
      canonicalName: "sutas pratik sise ayran 1 l",
      unitType: "MILLILITER",
      netQuantity: 1000,
      packCount: 1,
      promoPriceTry: 54.95,
      unitPriceTry: 54.95,
      unitPriceBasis: "L",
      validFrom: "2026-12-27",
      validUntil: "2027-01-02",
      dateLabel: "Migros İndirim",
      badgeLabel: "Migroskop 54,95 ₺",
      imageUrl: null,
      fetchedAt: "2026-12-27T12:00:00Z",
    };

    let listCalls = 0;
    const api = makeApi({
      listAktuelDeals: vi.fn(async (): Promise<AktuelListResponse> => {
        listCalls += 1;
        if (listCalls === 1) {
          return { deals: [], syncStates: [] };
        }
        return {
          deals: [sampleDeal],
          syncStates: [
            {
              sourceAdapter: "migros_aktuel",
              lastFetchedAt: "2026-12-27T12:00:00Z",
              expiresAt: "2026-12-27T18:00:00Z",
              itemCount: 1,
              lastErrorCode: null,
            },
          ],
        };
      }),
      refreshAktuelDeals: vi.fn(async () => ({
        fetchedCount: 1,
        cachedCount: 1,
        fromCache: false,
        warnings: [
          {
            code: "NET_TIMEOUT" as const,
            message: "sok timeout",
            retryable: true,
            source: "sok_aktuel",
          },
        ],
      })),
    });

    const store = new MarketRadarStore(api, { debounceMs: 5 });
    store.setActiveTab("aktuel");
    expect(store.getState().activeTab).toBe("aktuel");

    // Ilk bos okuma ardindan otomatik refreshAktuelDeals(false) tetiklenir
    await vi.waitFor(() => {
      expect(store.getState().aktuelDeals).toHaveLength(1);
    });
    expect(api.refreshAktuelDeals).toHaveBeenCalledWith(false);
    expect(store.getState().aktuelSyncStates).toHaveLength(1);
    expect(store.getState().aktuelNotice).toContain("Bazı aktüel kaynakları");

    // Zorla yenileme
    await store.refreshAktuelDeals(true);
    expect(api.refreshAktuelDeals).toHaveBeenCalledWith(true);
    expect(store.getState().isRefreshingAktuel).toBe(false);
  });

  it("updates basket and optimization after addAktuelDealToBasket", async () => {
    const basketEntry: BasketItemView = {
      item: {
        id: "b-aktuel-1",
        productKey: "aktuel:SOK:867144",
        quantity: 1,
        note: null,
        isChecked: false,
        sortOrder: 0,
        createdAt: "2026-12-27T12:00:00Z",
        updatedAt: "2026-12-27T12:00:00Z",
      },
      product: {
        ...sampleProduct.product,
        productKey: "aktuel:SOK:867144",
        title: "Bahs. Whey Protein Tozu 406 g",
      },
      offers: [],
      aktuelBadges: [],
    };
    const api = makeApi({
      listBasketItems: vi.fn(async () => [basketEntry]),
    });
    const store = new MarketRadarStore(api, { debounceMs: 5 });
    await store.bootstrap();

    const ok = await store.addAktuelDealToBasket("sok:2026-12-27:867144", 2);
    expect(ok).toBe(true);
    expect(api.addAktuelDealToBasket).toHaveBeenCalledWith("sok:2026-12-27:867144", 2);
    expect(store.getState().basketItems).toHaveLength(1);
    expect(store.getState().aktuelProductKeyByDealId["sok:2026-12-27:867144"]).toBe(
      "aktuel:SOK:sok:2026-12-27:867144",
    );
    expect(api.optimizeBasket).toHaveBeenCalled();
  });

  it("updates templates list after addAktuelDealToTemplate", async () => {
    const updatedTpl: BasketTemplateView = {
      id: "tpl-haftalik",
      name: "Haftalık",
      sortOrder: 0,
      createdAt: "2026-12-27T12:00:00Z",
      updatedAt: "2026-12-27T12:00:00Z",
      items: [
        {
          id: "ti-akt-1",
          templateId: "tpl-haftalik",
          productKey: "aktuel:MIGROS:11550470",
          title: "Sütaş Pratik Şişe Ayran 1 L",
          brand: "Sütaş",
          quantity: 1,
          note: null,
          sortOrder: 0,
        },
      ],
    };
    const api = makeApi({
      addAktuelDealToTemplate: vi.fn(async () => updatedTpl),
      listBasketTemplates: vi.fn(async () => [updatedTpl]),
    });
    const store = new MarketRadarStore(api, { debounceMs: 5 });

    const res = await store.addAktuelDealToTemplate(
      "tpl-haftalik",
      "migros:2026-12-27:11550470",
      1,
    );
    expect(res?.id).toBe("tpl-haftalik");
    expect(api.addAktuelDealToTemplate).toHaveBeenCalledWith(
      "tpl-haftalik",
      "migros:2026-12-27:11550470",
      1,
    );
    expect(store.getState().templates).toHaveLength(1);
    expect(store.getState().templates[0].items[0].productKey).toBe("aktuel:MIGROS:11550470");
    expect(store.getState().aktuelProductKeyByDealId["migros:2026-12-27:11550470"]).toBe(
      "aktuel:MIGROS:11550470",
    );
  });

  it("schedules background sync on all template mutations when sync is configured", async () => {
    vi.useFakeTimers();
    const triggerSync = vi.fn(async () => ({
      pushedRows: 1,
      pulledRows: 0,
      syncedAt: "2026-12-31T15:00:00Z",
      status: {
        configured: true,
        databaseUrlMasked: "https://vmarket-test.turso.io",
        lastSyncedAt: "2026-12-31T15:00:00Z",
        lastErrorCode: null,
        lastErrorMessage: null,
      },
    }));
    const api = makeApi({
      getSyncStatus: vi.fn(async () => ({
        configured: true,
        databaseUrlMasked: "https://vmarket-test.turso.io",
        lastSyncedAt: null,
        lastErrorCode: null,
        lastErrorMessage: null,
      })),
      triggerSync,
    });
    const store = new MarketRadarStore(api, { debounceMs: 5 });

    await store.bootstrap();
    await vi.runAllTimersAsync();
    const baselineCalls = triggerSync.mock.calls.length;

    await store.saveBasketAsTemplate("Haftalık");
    await vi.advanceTimersByTimeAsync(2600);
    expect(triggerSync).toHaveBeenCalledTimes(baselineCalls + 1);

    await store.addTemplateItem("tpl-1", sampleProduct.product.productKey);
    await vi.advanceTimersByTimeAsync(2600);
    expect(triggerSync).toHaveBeenCalledTimes(baselineCalls + 2);

    await store.removeTemplateItem("tpl-1", sampleProduct.product.productKey);
    await vi.advanceTimersByTimeAsync(2600);
    expect(triggerSync).toHaveBeenCalledTimes(baselineCalls + 3);

    await store.deleteBasketTemplate("tpl-1");
    await vi.advanceTimersByTimeAsync(2600);
    expect(triggerSync).toHaveBeenCalledTimes(baselineCalls + 4);

    await store.addAktuelDealToTemplate("tpl-1", "migros:2026-12-27:11550470", 1);
    await vi.advanceTimersByTimeAsync(2600);
    expect(triggerSync).toHaveBeenCalledTimes(baselineCalls + 5);

    vi.useRealTimers();
  });

  it("reloads templates and clears stale optimization after triggerSync", async () => {
    const remoteTemplate: BasketTemplateView = {
      id: "tpl-remote",
      name: "Diğer Cihaz Şablonu",
      sortOrder: 0,
      createdAt: "2026-12-31T15:00:00Z",
      updatedAt: "2026-12-31T15:00:00Z",
      items: [],
    };
    const initialBasket: BasketItemView = {
      item: {
        id: "b-1",
        productKey: sampleProduct.product.productKey,
        quantity: 1,
        note: null,
        isChecked: false,
        sortOrder: 0,
        createdAt: "2026-12-31T14:00:00Z",
        updatedAt: "2026-12-31T14:00:00Z",
      },
      product: sampleProduct.product,
      offers: sampleProduct.offers,
      aktuelBadges: [],
    };

    let synced = false;
    const api = makeApi({
      getSyncStatus: vi.fn(async () => ({
        configured: true,
        databaseUrlMasked: "https://vmarket-test.turso.io",
        lastSyncedAt: null,
        lastErrorCode: null,
        lastErrorMessage: null,
      })),
      triggerSync: vi.fn(async () => {
        synced = true;
        return {
          pushedRows: 0,
          pulledRows: 2,
          syncedAt: "2026-12-31T15:05:00Z",
          status: {
            configured: true,
            databaseUrlMasked: "https://vmarket-test.turso.io",
            lastSyncedAt: "2026-12-31T15:05:00Z",
            lastErrorCode: null,
            lastErrorMessage: null,
          },
        };
      }),
      listBasketTemplates: vi.fn(async () => (synced ? [remoteTemplate] : [])),
      listBasketItems: vi.fn(async () => (synced ? [] : [initialBasket])),
    });

    const store = new MarketRadarStore(api, { debounceMs: 5 });
    await store.bootstrap();
    await vi.waitFor(() => {
      expect(store.getState().isSyncing).toBe(false);
      expect(store.getState().templates).toHaveLength(1);
    });

    expect(store.getState().templates[0].id).toBe("tpl-remote");
    expect(store.getState().basketItems).toHaveLength(0);
    expect(store.getState().optimization).toBeNull();
  });
});
