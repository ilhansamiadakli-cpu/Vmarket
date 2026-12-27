import { describe, expect, it } from "vitest";
import {
  findDistrict,
  findMatchingProfile,
  findProvinceByName,
  searchDistricts,
  searchProvinces,
  TR_PROVINCES,
} from "../locations";
import type { LocationProfile } from "../types";

describe("Turkey offline locations dataset", () => {
  it("contains all 81 provinces and 973 districts within Turkey coordinate bounds", () => {
    expect(TR_PROVINCES).toHaveLength(81);

    let totalDistricts = 0;
    for (const province of TR_PROVINCES) {
      expect(province.code).toBeGreaterThanOrEqual(1);
      expect(province.code).toBeLessThanOrEqual(81);
      expect(province.name.length).toBeGreaterThan(0);
      expect(province.lat).toBeGreaterThanOrEqual(35.8);
      expect(province.lat).toBeLessThanOrEqual(42.2);
      expect(province.lon).toBeGreaterThanOrEqual(25.6);
      expect(province.lon).toBeLessThanOrEqual(45.0);
      expect(province.districts.length).toBeGreaterThan(0);

      for (const district of province.districts) {
        totalDistricts += 1;
        expect(district.name.length).toBeGreaterThan(0);
        expect(district.lat).toBeGreaterThanOrEqual(35.8);
        expect(district.lat).toBeLessThanOrEqual(42.2);
        expect(district.lon).toBeGreaterThanOrEqual(25.6);
        expect(district.lon).toBeLessThanOrEqual(45.0);
      }
    }

    expect(totalDistricts).toBeGreaterThanOrEqual(970);
    expect(totalDistricts).toBe(973);
  });

  it("finds Trabzon / Of and Kahramanmaraş / Andırın with Turkish-insensitive lookup", () => {
    const ofHit = findDistrict("trabzon", "of");
    expect(ofHit).not.toBeNull();
    expect(ofHit?.province.name).toBe("Trabzon");
    expect(ofHit?.district.name).toBe("Of");

    const andirinHit = findDistrict("kahramanmaras", "andirin");
    expect(andirinHit).not.toBeNull();
    expect(andirinHit?.province.name).toBe("Kahramanmaraş");
    expect(andirinHit?.district.name).toBe("Andırın");

    const istanbul = findProvinceByName("ISTANBUL");
    expect(istanbul?.name).toBe("İstanbul");
    expect(searchProvinces("sanliurfa").some((p) => p.name === "Şanlıurfa")).toBe(true);
    expect(searchDistricts(istanbul, "kadikoy").some((d) => d.name === "Kadıköy")).toBe(true);
  });

  it("detects duplicate profiles by city + district case/Turkish-insensitively", () => {
    const profiles: LocationProfile[] = [
      {
        id: "loc-1",
        label: "Ev",
        city: "Kahramanmaraş",
        district: "Andırın",
        latitude: 37.575,
        longitude: 36.3552,
        radiusKm: 5,
        isActive: true,
        createdAt: "2026-12-27T00:00:00Z",
        updatedAt: "2026-12-27T00:00:00Z",
      },
    ];

    const match = findMatchingProfile(profiles, "KAHRAMANMARAS", "andirin");
    expect(match?.id).toBe("loc-1");
    expect(findMatchingProfile(profiles, "Trabzon", "Of")).toBeNull();
  });
});
