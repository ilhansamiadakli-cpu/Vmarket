import { describe, expect, it } from "vitest";
import { sortProducts } from "../sorting";
import type { ProductWithOffers } from "../types";

function mkProduct(
  key: string,
  priceTry: number | null,
  unitPriceTry: number | null,
): ProductWithOffers {
  return {
    product: {
      productKey: key,
      barcode: null,
      title: key,
      brand: null,
      canonicalName: key,
      canonicalCategory: "Peynir",
      unitType: unitPriceTry !== null ? "GRAM" : "UNKNOWN",
      netQuantity: unitPriceTry !== null ? 500 : null,
      packCount: 1,
      imageUrl: null,
      sourceAdapter: "marketfiyati",
      firstSeenAt: "2026-12-26T10:00:00Z",
      updatedAt: "2026-12-26T10:00:00Z",
    },
    offers:
      priceTry === null
        ? []
        : [
            {
              storeId: "bim-1",
              chain: "BIM",
              branchName: "Merkez",
              priceTry,
              unitPriceTry,
              unitPriceBasis: unitPriceTry !== null ? "KG" : null,
              isDiscounted: false,
              observedAt: "2026-12-26T10:00:00Z",
              lastSeenAt: "2026-12-26T10:00:00Z",
              sourceAdapter: "marketfiyati",
            },
          ],
    aktuelBadges: [],
  };
}

describe("sortProducts", () => {
  const items = [
    mkProduct("expensive-unit-small-pack", 250, 625),
    mkProduct("no-unit", 120, null),
    mkProduct("cheapest-unit-big-pack", 449, 449),
    mkProduct("no-offer", null, null),
    mkProduct("mid-unit", 350, 500),
  ];

  it("sorts by unit price ascending and pushes null unit prices to end", () => {
    const sorted = sortProducts(items, "UNIT_PRICE_ASC").map((i) => i.product.productKey);
    expect(sorted).toEqual([
      "cheapest-unit-big-pack",
      "mid-unit",
      "expensive-unit-small-pack",
      "no-unit",
      "no-offer",
    ]);
  });

  it("sorts by pack price ascending", () => {
    const sorted = sortProducts(items, "PACK_PRICE_ASC").map((i) => i.product.productKey);
    expect(sorted).toEqual([
      "no-unit",
      "expensive-unit-small-pack",
      "mid-unit",
      "cheapest-unit-big-pack",
      "no-offer",
    ]);
  });

  it("preserves original order in RELEVANCE mode", () => {
    const sorted = sortProducts(items, "RELEVANCE").map((i) => i.product.productKey);
    expect(sorted).toEqual([
      "expensive-unit-small-pack",
      "no-unit",
      "cheapest-unit-big-pack",
      "no-offer",
      "mid-unit",
    ]);
  });
});
