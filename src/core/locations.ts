import rawLocations from "./data/tr-locations.json";
import type { LocationProfile } from "./types";

export interface TrDistrict {
  readonly name: string;
  readonly lat: number;
  readonly lon: number;
}

export interface TrProvince {
  readonly code: number;
  readonly name: string;
  readonly lat: number;
  readonly lon: number;
  readonly districts: readonly TrDistrict[];
}

export const TR_PROVINCES: readonly TrProvince[] = rawLocations as readonly TrProvince[];

export function foldTurkish(raw: string): string {
  return raw
    .replace(/İ/g, "i")
    .replace(/I/g, "i")
    .replace(/ı/g, "i")
    .replace(/Ş/g, "s")
    .replace(/ş/g, "s")
    .replace(/Ğ/g, "g")
    .replace(/ğ/g, "g")
    .replace(/Ü/g, "u")
    .replace(/ü/g, "u")
    .replace(/Ö/g, "o")
    .replace(/ö/g, "o")
    .replace(/Ç/g, "c")
    .replace(/ç/g, "c")
    .normalize("NFKD")
    .replace(/[\u0300-\u036f]/g, "")
    .toLowerCase()
    .trim()
    .replace(/\s+/g, " ");
}

export function findProvinceByName(name: string): TrProvince | null {
  const target = foldTurkish(name);
  if (!target) {
    return null;
  }
  return TR_PROVINCES.find((p) => foldTurkish(p.name) === target) ?? null;
}

export function findDistrict(
  provinceName: string,
  districtName: string,
): { province: TrProvince; district: TrDistrict } | null {
  const province = findProvinceByName(provinceName);
  if (!province) {
    return null;
  }
  const target = foldTurkish(districtName);
  if (!target) {
    return null;
  }
  const district = province.districts.find((d) => foldTurkish(d.name) === target) ?? null;
  return district ? { province, district } : null;
}

export function searchProvinces(query: string): readonly TrProvince[] {
  const q = foldTurkish(query);
  if (!q) {
    return TR_PROVINCES;
  }
  return TR_PROVINCES.filter((p) => foldTurkish(p.name).includes(q));
}

export function searchDistricts(
  province: TrProvince | null,
  query: string,
): readonly TrDistrict[] {
  if (!province) {
    return [];
  }
  const q = foldTurkish(query);
  if (!q) {
    return province.districts;
  }
  return province.districts.filter((d) => foldTurkish(d.name).includes(q));
}

export function findMatchingProfile(
  profiles: readonly LocationProfile[],
  city: string,
  district: string,
): LocationProfile | null {
  const targetCity = foldTurkish(city);
  const targetDistrict = foldTurkish(district);
  if (!targetCity || !targetDistrict) {
    return null;
  }
  return (
    profiles.find(
      (p) =>
        foldTurkish(p.city) === targetCity &&
        foldTurkish(p.district) === targetDistrict,
    ) ?? null
  );
}
