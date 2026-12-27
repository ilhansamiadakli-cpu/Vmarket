import { describe, expect, it } from "vitest";
import { formatBasketShareText } from "../share";
import type {
  BasketItemView,
  BasketOptimizationResult,
  LocationProfile,
  Product,
} from "../types";

const profile: LocationProfile = {
  id: "loc-1",
  label: "Trabzon / Of",
  city: "Trabzon",
  district: "Of",
  latitude: 40.9476,
  longitude: 40.2694,
  radiusKm: 5,
  isActive: true,
  createdAt: "2026-12-27T00:00:00Z",
  updatedAt: "2026-12-27T00:00:00Z",
};

function makeProduct(key: string, title: string): Product {
  return {
    productKey: key,
    barcode: null,
    title,
    brand: null,
    canonicalName: title.toLowerCase(),
    canonicalCategory: "Süt",
    unitType: "MILLILITER",
    netQuantity: 1000,
    packCount: 1,
    imageUrl: null,
    sourceAdapter: "marketfiyati",
    firstSeenAt: "2026-12-27T00:00:00Z",
    updatedAt: "2026-12-27T00:00:00Z",
  };
}

function makeItem(
  id: string,
  key: string,
  title: string,
  quantity = 1,
  note: string | null = null,
  isChecked = false,
): BasketItemView {
  return {
    item: {
      id,
      productKey: key,
      quantity,
      note,
      isChecked,
      sortOrder: 0,
      createdAt: "2026-12-27T00:00:00Z",
      updatedAt: "2026-12-27T00:00:00Z",
    },
    product: makeProduct(key, title),
    offers: [],
    aktuelBadges: [],
  };
}

describe("formatBasketShareText", () => {
  it("formats split plan grouped by store with substitutes, notes, missing items, and remaining total", () => {
    const items = [
      makeItem("b1", "p1", "Sütaş Süt 1 L", 2, "Günlük", false),
      makeItem("b2", "p2", "Teksüt Kaşar 700 g", 1, null, false),
      makeItem("b3", "p3", "Alınmış Ekmek", 1, null, true),
      makeItem("b4", "p4", "Özel Baharat", 1, null, false),
    ];

    const optimization: BasketOptimizationResult = {
      locationProfileId: "loc-1",
      settings: { maxStores: 2, minSavingsTry: 50, updatedAt: "2026-12-27T00:00:00Z" },
      recommendedMode: "SPLIT",
      recommendationSummary: "Bölünmüş sepet: BİM + A101",
      recommendationReason: "65 TL tasarruf",
      savingsTry: 65,
      commonItemsSavingsTry: 65,
      bestSingleStore: null,
      singleStorePlans: [],
      bestSplitPlan: {
        chains: ["BIM", "A101"],
        breakdowns: [
          {
            chain: "BIM",
            branchName: "Of BİM",
            itemCount: 2,
            uncheckedItemCount: 1,
            substituteCount: 0,
            subtotalTry: 110,
            uncheckedSubtotalTry: 90,
          },
          {
            chain: "A101",
            branchName: "Of A101",
            itemCount: 1,
            uncheckedItemCount: 1,
            substituteCount: 1,
            subtotalTry: 350,
            uncheckedSubtotalTry: 350,
          },
        ],
        assignments: [
          {
            basketItemId: "b1",
            requestedProductKey: "p1",
            requestedTitle: "Sütaş Süt 1 L",
            requestedNetQuantity: 1000,
            requestedUnitType: "MILLILITER",
            quantity: 2,
            isChecked: false,
            note: "Günlük",
            chain: "BIM",
            storeId: "s1",
            branchName: "Of BİM",
            matchedProductKey: "p1",
            matchedTitle: "Sütaş Süt 1 L",
            matchedBrand: "Sütaş",
            matchedNetQuantity: 1000,
            matchedUnitType: "MILLILITER",
            isSubstitute: false,
            packPriceTry: 45,
            lineTotalTry: 90,
            comparableCostTry: 90,
            unitPriceTry: 45,
            unitPriceBasis: "L",
            referenceUnitPriceTry: 45,
            unitPriceDiffTry: null,
            unitPriceDiffPercent: null,
          },
          {
            basketItemId: "b3",
            requestedProductKey: "p3",
            requestedTitle: "Alınmış Ekmek",
            requestedNetQuantity: 1,
            requestedUnitType: "PIECE",
            quantity: 1,
            isChecked: true,
            note: null,
            chain: "BIM",
            storeId: "s1",
            branchName: "Of BİM",
            matchedProductKey: "p3",
            matchedTitle: "Alınmış Ekmek",
            matchedBrand: null,
            matchedNetQuantity: 1,
            matchedUnitType: "PIECE",
            isSubstitute: false,
            packPriceTry: 20,
            lineTotalTry: 20,
            comparableCostTry: 20,
            unitPriceTry: 20,
            unitPriceBasis: "PIECE",
            referenceUnitPriceTry: 20,
            unitPriceDiffTry: null,
            unitPriceDiffPercent: null,
          },
          {
            basketItemId: "b2",
            requestedProductKey: "p2",
            requestedTitle: "Teksüt Kaşar 700 g",
            requestedNetQuantity: 700,
            requestedUnitType: "GRAM",
            quantity: 1,
            isChecked: false,
            note: null,
            chain: "A101",
            storeId: "s2",
            branchName: "Of A101",
            matchedProductKey: "p2-sub",
            matchedTitle: "Tarabya Kaşar 700 g",
            matchedBrand: "Tarabya",
            matchedNetQuantity: 700,
            matchedUnitType: "GRAM",
            isSubstitute: true,
            packPriceTry: 350,
            lineTotalTry: 350,
            comparableCostTry: 350,
            unitPriceTry: 500,
            unitPriceBasis: "KG",
            referenceUnitPriceTry: 550,
            unitPriceDiffTry: -50,
            unitPriceDiffPercent: -9,
          },
        ],
        missingItems: [
          {
            basketItemId: "b4",
            productKey: "p4",
            title: "Özel Baharat",
            quantity: 1,
            isChecked: false,
            reason: "Şubede fiyat yok",
          },
        ],
        coveredCount: 3,
        totalItems: 4,
        exactCount: 2,
        substituteCount: 1,
        totalTry: 460,
        uncheckedTotalTry: 440,
        comparableTotalTry: 460,
      },
      warnings: [],
    };

    const text = formatBasketShareText({ items, optimization, activeProfile: profile });
    expect(text).toContain("Vmarket Alışveriş Listesi — Trabzon / Of");
    expect(text).toContain("BİM (~90,00 ₺)");
    expect(text).toContain("• 2× Sütaş Süt 1 L (Not: Günlük)");
    expect(text).not.toContain("Alınmış Ekmek");
    expect(text).toContain("A101 (~350,00 ₺)");
    expect(text).toContain("• Teksüt Kaşar 700 g (Muadil: Tarabya Kaşar 700 g)");
    expect(text).toContain("Eksik:\n• Özel Baharat (Şubede fiyat yok)");
    expect(text).toContain("Kalan tutar: ~440,00 ₺ (Toplam: ~460,00 ₺)");
  });

  it("includes all items when every item is checked and supports single-store or no optimization", () => {
    const allChecked = [makeItem("b1", "p1", "Oba Makarna 500 g", 3, "Burgu", true)];
    const plain = formatBasketShareText({
      items: allChecked,
      optimization: null,
      activeProfile: null,
    });
    expect(plain).toBe("Vmarket Alışveriş Listesi\n\n• 3× Oba Makarna 500 g (Not: Burgu)");

    const singleOpt: BasketOptimizationResult = {
      locationProfileId: "loc-1",
      settings: { maxStores: 2, minSavingsTry: 50, updatedAt: "" },
      recommendedMode: "SINGLE",
      recommendationSummary: "Tek market: ŞOK",
      recommendationReason: "Eşik altı",
      savingsTry: 12,
      commonItemsSavingsTry: 12,
      bestSingleStore: {
        chains: ["SOK"],
        breakdowns: [
          {
            chain: "SOK",
            branchName: "Of ŞOK",
            itemCount: 1,
            uncheckedItemCount: 0,
            substituteCount: 0,
            subtotalTry: 75,
            uncheckedSubtotalTry: 0,
          },
        ],
        assignments: [
          {
            basketItemId: "b1",
            requestedProductKey: "p1",
            requestedTitle: "Oba Makarna 500 g",
            requestedNetQuantity: 500,
            requestedUnitType: "GRAM",
            quantity: 3,
            isChecked: true,
            note: "Burgu",
            chain: "SOK",
            storeId: "s3",
            branchName: "Of ŞOK",
            matchedProductKey: "p1",
            matchedTitle: "Oba Makarna 500 g",
            matchedBrand: "Oba",
            matchedNetQuantity: 500,
            matchedUnitType: "GRAM",
            isSubstitute: false,
            packPriceTry: 25,
            lineTotalTry: 75,
            comparableCostTry: 75,
            unitPriceTry: 50,
            unitPriceBasis: "KG",
            referenceUnitPriceTry: 50,
            unitPriceDiffTry: null,
            unitPriceDiffPercent: null,
          },
        ],
        missingItems: [],
        coveredCount: 1,
        totalItems: 1,
        exactCount: 1,
        substituteCount: 0,
        totalTry: 75,
        uncheckedTotalTry: 0,
        comparableTotalTry: 75,
      },
      singleStorePlans: [],
      bestSplitPlan: null,
      warnings: [],
    };

    const singleText = formatBasketShareText({
      items: allChecked,
      optimization: singleOpt,
      activeProfile: profile,
    });
    expect(singleText).toContain("ŞOK (~75,00 ₺)");
    expect(singleText).toContain("• 3× Oba Makarna 500 g (Not: Burgu)");
    expect(singleText).toContain("Toplam: ~75,00 ₺");
  });
});
