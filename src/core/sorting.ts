import type { ProductWithOffers, SearchSortMode } from "./types";

function bestPackPrice(item: ProductWithOffers): number | null {
  let min: number | null = null;
  for (const offer of item.offers) {
    if (Number.isFinite(offer.priceTry) && offer.priceTry >= 0) {
      min = min === null ? offer.priceTry : Math.min(min, offer.priceTry);
    }
  }
  return min;
}

function bestUnitPrice(item: ProductWithOffers): number | null {
  let min: number | null = null;
  for (const offer of item.offers) {
    if (
      offer.unitPriceTry !== null &&
      Number.isFinite(offer.unitPriceTry) &&
      offer.unitPriceTry >= 0
    ) {
      min = min === null ? offer.unitPriceTry : Math.min(min, offer.unitPriceTry);
    }
  }
  return min;
}

export function sortProducts(
  products: readonly ProductWithOffers[],
  mode: SearchSortMode,
): ProductWithOffers[] {
  if (mode === "RELEVANCE") {
    return [...products];
  }

  return products
    .map((item, idx) => ({ item, idx }))
    .sort((a, b) => {
      if (mode === "PACK_PRICE_ASC") {
        const ap = bestPackPrice(a.item);
        const bp = bestPackPrice(b.item);
        if (ap === null && bp === null) return a.idx - b.idx;
        if (ap === null) return 1;
        if (bp === null) return -1;
        if (ap !== bp) return ap - bp;
        return a.idx - b.idx;
      }

      // UNIT_PRICE_ASC (varsayilan): birim fiyati olmayanlar sona, kendi aralarinda paket fiyatina gore
      const au = bestUnitPrice(a.item);
      const bu = bestUnitPrice(b.item);
      if (au !== null && bu !== null) {
        if (au !== bu) return au - bu;
        const ap = bestPackPrice(a.item) ?? Number.POSITIVE_INFINITY;
        const bp = bestPackPrice(b.item) ?? Number.POSITIVE_INFINITY;
        if (ap !== bp) return ap - bp;
        return a.idx - b.idx;
      }
      if (au !== null) return -1;
      if (bu !== null) return 1;

      const ap = bestPackPrice(a.item);
      const bp = bestPackPrice(b.item);
      if (ap === null && bp === null) return a.idx - b.idx;
      if (ap === null) return 1;
      if (bp === null) return -1;
      if (ap !== bp) return ap - bp;
      return a.idx - b.idx;
    })
    .map((entry) => entry.item);
}
