import type { AppError } from "./errors";

export type MarketChain = "A101" | "BIM" | "SOK" | "MIGROS";
export type UnitType = "GRAM" | "MILLILITER" | "PIECE" | "UNKNOWN";
export type UnitPriceBasis = "KG" | "L" | "PIECE";
export type SearchSortMode = "UNIT_PRICE_ASC" | "PACK_PRICE_ASC" | "RELEVANCE";
export type ActiveTab = "search" | "basket" | "aktuel";
export type RecommendedMode = "SINGLE" | "SPLIT";

export interface LocationProfile {
  id: string;
  label: string;
  city: string;
  district: string;
  latitude: number;
  longitude: number;
  radiusKm: number;
  isActive: boolean;
  createdAt: string;
  updatedAt: string;
}

export interface LocationProfileInput {
  id?: string | null;
  label: string;
  city: string;
  district: string;
  latitude: number;
  longitude: number;
  radiusKm?: number;
  setActive?: boolean;
}

export interface Product {
  productKey: string;
  barcode: string | null;
  title: string;
  brand: string | null;
  canonicalName: string;
  canonicalCategory: string | null;
  unitType: UnitType;
  netQuantity: number | null;
  packCount: number;
  imageUrl: string | null;
  sourceAdapter: string;
  firstSeenAt: string;
  updatedAt: string;
}

export interface StoreOffer {
  storeId: string;
  chain: MarketChain;
  branchName: string;
  priceTry: number;
  unitPriceTry: number | null;
  unitPriceBasis: UnitPriceBasis | null;
  isDiscounted: boolean;
  observedAt: string;
  lastSeenAt: string;
  sourceAdapter: string;
}

export interface AktuelBadge {
  id: string;
  chain: MarketChain;
  title: string;
  promoPriceTry: number;
  unitPriceTry: number | null;
  unitPriceBasis: UnitPriceBasis | null;
  validFrom: string;
  dateLabel: string;
  badgeLabel: string;
}

export interface ProductWithOffers {
  product: Product;
  offers: StoreOffer[];
  aktuelBadges?: AktuelBadge[];
}

export interface BasketItem {
  id: string;
  productKey: string;
  quantity: number;
  note: string | null;
  isChecked: boolean;
  sortOrder: number;
  createdAt: string;
  updatedAt: string;
}

export interface UpdateBasketItemInput {
  itemId: string;
  quantity?: number;
  note?: string;
  clearNote?: boolean;
  isChecked?: boolean;
}

export interface BasketItemView {
  item: BasketItem;
  product: Product;
  offers: StoreOffer[];
  aktuelBadges: AktuelBadge[];
}

export interface BasketTemplateItemView {
  id: string;
  templateId: string;
  productKey: string;
  title: string;
  brand: string | null;
  quantity: number;
  note: string | null;
  sortOrder: number;
}

export interface BasketTemplateView {
  id: string;
  name: string;
  sortOrder: number;
  createdAt: string;
  updatedAt: string;
  items: BasketTemplateItemView[];
}

export interface OptimizerSettings {
  maxStores: number;
  minSavingsTry: number;
  updatedAt: string;
}

export interface OptimizerSettingsInput {
  maxStores: number;
  minSavingsTry: number;
}

export interface OptimizedLineItem {
  basketItemId: string;
  requestedProductKey: string;
  requestedTitle: string;
  requestedNetQuantity: number | null;
  requestedUnitType: UnitType;
  quantity: number;
  isChecked: boolean;
  note: string | null;
  chain: MarketChain;
  storeId: string;
  branchName: string;
  matchedProductKey: string;
  matchedTitle: string;
  matchedBrand: string | null;
  matchedNetQuantity: number | null;
  matchedUnitType: UnitType;
  isSubstitute: boolean;
  packPriceTry: number;
  lineTotalTry: number;
  comparableCostTry: number;
  unitPriceTry: number | null;
  unitPriceBasis: UnitPriceBasis | null;
  referenceUnitPriceTry: number | null;
  unitPriceDiffTry: number | null;
  unitPriceDiffPercent: number | null;
}

export interface MissingBasketItem {
  basketItemId: string;
  productKey: string;
  title: string;
  quantity: number;
  isChecked: boolean;
  reason: string;
}

export interface StoreBreakdown {
  chain: MarketChain;
  branchName: string | null;
  itemCount: number;
  uncheckedItemCount: number;
  substituteCount: number;
  subtotalTry: number;
  uncheckedSubtotalTry: number;
}

export interface BasketPlan {
  chains: MarketChain[];
  breakdowns: StoreBreakdown[];
  assignments: OptimizedLineItem[];
  missingItems: MissingBasketItem[];
  coveredCount: number;
  totalItems: number;
  exactCount: number;
  substituteCount: number;
  totalTry: number;
  uncheckedTotalTry: number;
  comparableTotalTry: number;
}

export interface BasketOptimizationResult {
  locationProfileId: string;
  settings: OptimizerSettings;
  recommendedMode: RecommendedMode;
  recommendationSummary: string;
  recommendationReason: string;
  savingsTry: number;
  commonItemsSavingsTry: number | null;
  bestSingleStore: BasketPlan | null;
  singleStorePlans: BasketPlan[];
  bestSplitPlan: BasketPlan | null;
  warnings: AppError[];
}

export interface AktuelDeal {
  id: string;
  chain: MarketChain;
  sourceAdapter: string;
  externalRef: string;
  title: string;
  brand: string | null;
  canonicalName: string;
  unitType: UnitType;
  netQuantity: number | null;
  packCount: number;
  promoPriceTry: number;
  unitPriceTry: number | null;
  unitPriceBasis: UnitPriceBasis | null;
  validFrom: string;
  validUntil: string | null;
  dateLabel: string;
  badgeLabel: string;
  imageUrl: string | null;
  fetchedAt: string;
}

export interface AktuelSyncState {
  sourceAdapter: string;
  lastFetchedAt: string;
  expiresAt: string;
  itemCount: number;
  lastErrorCode: string | null;
}

export interface AktuelListResponse {
  deals: AktuelDeal[];
  syncStates: AktuelSyncState[];
}

export interface AktuelRefreshSummary {
  fetchedCount: number;
  cachedCount: number;
  fromCache: boolean;
  warnings: AppError[];
}

export interface SyncConfigInput {
  databaseUrl: string;
  authToken?: string | null;
  clearConfig?: boolean;
}

export interface SyncStatus {
  configured: boolean;
  databaseUrlMasked: string | null;
  lastSyncedAt: string | null;
  lastErrorCode: string | null;
  lastErrorMessage: string | null;
}

export interface SyncReport {
  pushedRows: number;
  pulledRows: number;
  syncedAt: string;
  status: SyncStatus;
}

export interface BackupImportSummary {
  profiles: number;
  basketItems: number;
  templates: number;
  topQueries: number;
}

export interface BackupSnapshotMeta {
  id: string;
  createdAt: string;
  kind: string;
  profilesCount: number;
  basketItemsCount: number;
  templatesCount: number;
  sizeBytes: number;
}

export interface BackupSettings {
  autoBackupEnabled: boolean;
  maxSnapshots: number;
}

export interface PriceHistoryPoint {
  id: string;
  productKey: string;
  storeId: string;
  chain: MarketChain;
  priceTry: number;
  unitPriceTry: number | null;
  unitPriceBasis: UnitPriceBasis | null;
  isDiscounted: boolean;
  observedAt: string;
  lastSeenAt: string;
  sourceAdapter: string;
}

export interface PriceHistorySummary {
  productKey: string;
  days: number;
  min30d: number | null;
  max30d: number | null;
  avg30d: number | null;
  latestPriceTry: number | null;
  previousPriceTry: number | null;
  changePercent: number | null;
  isFakeDiscount: boolean;
  points: PriceHistoryPoint[];
}

export interface SearchResponse {
  query: string;
  normalizedQuery: string;
  locationProfileId: string;
  products: ProductWithOffers[];
  fromCache: boolean;
  isStale: boolean;
  fetchedAt: string | null;
  warnings: AppError[];
}

export interface TopQueryItem {
  normalizedQuery: string;
  displayLabel: string;
  canonicalProductKey: string | null;
  searchCount: number;
  viewCount: number;
  isPinned: boolean;
  lastInteractedAt: string;
}

export interface LocationPreset {
  label: string;
  city: string;
  district: string;
  latitude: number;
  longitude: number;
  radiusKm: number;
}

export const LOCATION_PRESETS: readonly LocationPreset[] = [
  {
    label: "Trabzon / Of",
    city: "Trabzon",
    district: "Of",
    latitude: 40.9406,
    longitude: 40.2592,
    radiusKm: 5,
  },
  {
    label: "Kahramanmaraş / Andırın",
    city: "Kahramanmaraş",
    district: "Andırın",
    latitude: 37.5758,
    longitude: 36.3519,
    radiusKm: 5,
  },
];

export const CHAIN_LABELS: Record<MarketChain, string> = {
  A101: "A101",
  BIM: "BİM",
  SOK: "ŞOK",
  MIGROS: "Migros",
};

export function formatPriceTry(value: number): string {
  return `${value.toLocaleString("tr-TR", {
    minimumFractionDigits: 2,
    maximumFractionDigits: 2,
  })} ₺`;
}

export function formatUnitPrice(
  unitPriceTry: number | null,
  basis: UnitPriceBasis | null,
): string | null {
  if (unitPriceTry === null || basis === null) {
    return null;
  }
  const suffix = basis === "KG" ? "kg" : basis === "L" ? "L" : "adet";
  return `${unitPriceTry.toLocaleString("tr-TR", {
    minimumFractionDigits: 2,
    maximumFractionDigits: 2,
  })} ₺/${suffix}`;
}
