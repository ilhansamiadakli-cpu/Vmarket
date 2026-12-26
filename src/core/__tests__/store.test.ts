import { describe, expect, it, vi } from "vitest";
import type { MarketRadarApi } from "../ipc";
import { MarketRadarStore } from "../store";
import type { LocationProfile, ProductWithOffers, SearchResponse } from "../types";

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
});
