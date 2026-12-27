import { useEffect, useMemo, useRef, useState } from "react";
import {
  findMatchingProfile,
  LOCATION_PRESETS,
  searchDistricts,
  searchProvinces,
  TR_PROVINCES,
} from "../../core";
import type {
  LocationPreset,
  LocationProfile,
  LocationProfileInput,
  TrProvince,
} from "../../core";
import { IconClose, IconPin, IconPlus, IconTrash } from "./Icons";

interface LocationSwitcherProps {
  profiles: LocationProfile[];
  activeProfile: LocationProfile | null;
  disabled?: boolean;
  onSelect: (profileId: string) => Promise<void>;
  onSave: (input: LocationProfileInput) => Promise<LocationProfile | null>;
  onDelete: (profileId: string) => Promise<void>;
}

export function LocationSwitcher({
  profiles,
  activeProfile,
  disabled = false,
  onSelect,
  onSave,
  onDelete,
}: LocationSwitcherProps) {
  const [open, setOpen] = useState(false);
  const [locationFilter, setLocationFilter] = useState("");
  const [selectedProvinceCode, setSelectedProvinceCode] = useState<string>("");
  const [selectedDistrictName, setSelectedDistrictName] = useState<string>("");
  const [label, setLabel] = useState("");
  const [labelAutoValue, setLabelAutoValue] = useState("");
  const [latitude, setLatitude] = useState("");
  const [longitude, setLongitude] = useState("");
  const [radiusKm, setRadiusKm] = useState("5");
  const [showAdvanced, setShowAdvanced] = useState(false);
  const [saving, setSaving] = useState(false);
  const [formError, setFormError] = useState<string | null>(null);
  const containerRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!open) {
      return;
    }
    const handlePointerDown = (e: PointerEvent) => {
      if (containerRef.current && !containerRef.current.contains(e.target as Node)) {
        setOpen(false);
      }
    };
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setOpen(false);
      }
    };
    document.addEventListener("pointerdown", handlePointerDown);
    document.addEventListener("keydown", handleKeyDown);
    return () => {
      document.removeEventListener("pointerdown", handlePointerDown);
      document.removeEventListener("keydown", handleKeyDown);
    };
  }, [open]);

  const selectedProvince: TrProvince | null = useMemo(() => {
    const code = Number.parseInt(selectedProvinceCode, 10);
    if (!Number.isFinite(code)) {
      return null;
    }
    return TR_PROVINCES.find((p) => p.code === code) ?? null;
  }, [selectedProvinceCode]);

  const filteredProvinces = useMemo(() => {
    const matches = searchProvinces(locationFilter);
    if (selectedProvince && !matches.some((p) => p.code === selectedProvince.code)) {
      return [selectedProvince, ...matches];
    }
    return matches;
  }, [locationFilter, selectedProvince]);

  const filteredDistricts = useMemo(() => {
    if (!selectedProvince) {
      return [];
    }
    const trimmed = locationFilter.trim();
    if (!trimmed) {
      return selectedProvince.districts;
    }
    const distMatches = searchDistricts(selectedProvince, trimmed);
    return distMatches.length > 0 ? distMatches : selectedProvince.districts;
  }, [selectedProvince, locationFilter]);

  const handleProvinceChange = (nextCode: string) => {
    setSelectedProvinceCode(nextCode);
    setSelectedDistrictName("");
    setFormError(null);
    const prov = TR_PROVINCES.find((p) => String(p.code) === nextCode) ?? null;
    if (prov) {
      setLatitude(String(prov.lat));
      setLongitude(String(prov.lon));
      if (label.trim() === "" || label === labelAutoValue) {
        setLabel("");
        setLabelAutoValue("");
      }
    } else {
      setLatitude("");
      setLongitude("");
    }
  };

  const handleDistrictChange = (nextDistrict: string) => {
    setSelectedDistrictName(nextDistrict);
    setFormError(null);
    if (!selectedProvince) {
      return;
    }
    const dist = selectedProvince.districts.find((d) => d.name === nextDistrict);
    if (dist) {
      setLatitude(String(dist.lat));
      setLongitude(String(dist.lon));
      const autoLabel = `${selectedProvince.name} / ${dist.name}`;
      if (label.trim() === "" || label === labelAutoValue) {
        setLabel(autoLabel);
      }
      setLabelAutoValue(autoLabel);
    }
  };

  const handleAddPresetDirect = async (preset: LocationPreset) => {
    const existing = findMatchingProfile(profiles, preset.city, preset.district);
    if (existing) {
      setSaving(true);
      setFormError(null);
      await onSelect(existing.id);
      setSaving(false);
      setOpen(false);
      return;
    }

    setSaving(true);
    setFormError(null);
    const saved = await onSave({
      label: preset.label,
      city: preset.city,
      district: preset.district,
      latitude: preset.latitude,
      longitude: preset.longitude,
      radiusKm: preset.radiusKm,
      setActive: true,
    });
    setSaving(false);
    if (saved) {
      setOpen(false);
    }
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!selectedProvince || !selectedDistrictName) {
      setFormError("Lütfen bir il ve ilçe seçin.");
      return;
    }

    const lat = Number(latitude.replace(",", "."));
    const lon = Number(longitude.replace(",", "."));
    const rad = Number(radiusKm.replace(",", "."));
    const resolvedLabel = label.trim() || `${selectedProvince.name} / ${selectedDistrictName}`;

    if (!Number.isFinite(lat) || !Number.isFinite(lon)) {
      setFormError("Geçerli enlem ve boylam girin.");
      return;
    }

    const existing = findMatchingProfile(
      profiles,
      selectedProvince.name,
      selectedDistrictName,
    );

    setSaving(true);
    setFormError(null);
    const saved = await onSave({
      id: existing?.id ?? null,
      label: resolvedLabel,
      city: selectedProvince.name,
      district: selectedDistrictName,
      latitude: lat,
      longitude: lon,
      radiusKm: Number.isFinite(rad) && rad >= 1 ? rad : 5,
      setActive: true,
    });
    setSaving(false);
    if (saved) {
      setLocationFilter("");
      setSelectedProvinceCode("");
      setSelectedDistrictName("");
      setLabel("");
      setLabelAutoValue("");
      setLatitude("");
      setLongitude("");
      setRadiusKm("5");
      setShowAdvanced(false);
      setOpen(false);
    }
  };

  return (
    <div className="location-control" ref={containerRef}>
      <button
        type="button"
        className="location-trigger"
        disabled={disabled}
        aria-expanded={open}
        onClick={() => setOpen((prev) => !prev)}
      >
        <IconPin size={15} />
        <span>{activeProfile ? activeProfile.label : "Konum Seç"}</span>
      </button>

      {open && (
        <>
          <div
            className="popover-backdrop"
            aria-hidden="true"
            onClick={() => setOpen(false)}
          />
          <div className="location-popover" role="dialog" aria-label="Konum profilleri">
            <div className="popover-head">
              <h2 className="popover-title">Konum Profilleri</h2>
              <button
                type="button"
                className="icon-button"
                aria-label="Kapat"
                onClick={() => setOpen(false)}
              >
                <IconClose size={15} />
              </button>
            </div>

            {profiles.length > 0 && (
              <ul className="profile-list">
                {profiles.map((profile) => (
                  <li key={profile.id} className="profile-row">
                    <button
                      type="button"
                      className={`profile-select ${profile.isActive ? "is-active" : ""}`}
                      onClick={async () => {
                        await onSelect(profile.id);
                        setOpen(false);
                      }}
                    >
                      <span className="profile-label">{profile.label}</span>
                      <span className="profile-meta">{profile.radiusKm} km</span>
                    </button>
                    <button
                      type="button"
                      className="icon-button danger"
                      aria-label={`${profile.label} profilini sil`}
                      onClick={() => void onDelete(profile.id)}
                    >
                      <IconTrash size={14} />
                    </button>
                  </li>
                ))}
              </ul>
            )}

            <div className="preset-section">
              <span className="field-label">Hızlı ekle</span>
              <div className="preset-chips">
                {LOCATION_PRESETS.map((preset) => (
                  <button
                    key={preset.label}
                    type="button"
                    className="btn-secondary btn-compact"
                    disabled={saving}
                    onClick={() => void handleAddPresetDirect(preset)}
                  >
                    <IconPlus size={13} />
                    <span>{preset.label}</span>
                  </button>
                ))}
              </div>
            </div>

            <form className="profile-form" onSubmit={(e) => void handleSubmit(e)}>
              <span className="field-label">İl ve ilçe seç (81 il / 973 ilçe)</span>
              <input
                type="text"
                className="text-input"
                placeholder="İl veya ilçe filtrele…"
                aria-label="İl veya ilçe filtrele"
                value={locationFilter}
                onChange={(e) => setLocationFilter(e.target.value)}
              />
              <div className="form-row-2">
                <select
                  className="text-input"
                  aria-label="İl seçin"
                  value={selectedProvinceCode}
                  onChange={(e) => handleProvinceChange(e.target.value)}
                >
                  <option value="">İl seçin</option>
                  {filteredProvinces.map((prov) => (
                    <option key={prov.code} value={String(prov.code)}>
                      {prov.name}
                    </option>
                  ))}
                </select>
                <select
                  className="text-input"
                  aria-label="İlçe seçin"
                  value={selectedDistrictName}
                  disabled={!selectedProvince}
                  onChange={(e) => handleDistrictChange(e.target.value)}
                >
                  <option value="">İlçe seçin</option>
                  {filteredDistricts.map((dist) => (
                    <option key={dist.name} value={dist.name}>
                      {dist.name}
                    </option>
                  ))}
                </select>
              </div>
              <div className="form-row-label-rad">
                <input
                  type="text"
                  className="text-input"
                  placeholder="Etiket (ör. Ev)"
                  aria-label="Konum etiketi"
                  value={label}
                  onChange={(e) => setLabel(e.target.value)}
                />
                <input
                  type="text"
                  className="text-input"
                  placeholder="km"
                  aria-label="Arama yarıçapı (km)"
                  inputMode="decimal"
                  value={radiusKm}
                  onChange={(e) => setRadiusKm(e.target.value)}
                />
              </div>

              <button
                type="button"
                className="advanced-toggle"
                aria-expanded={showAdvanced}
                onClick={() => setShowAdvanced((prev) => !prev)}
              >
                <span>{showAdvanced ? "▾" : "▸"}</span>
                <span>Gelişmiş (Özel koordinat)</span>
              </button>

              {showAdvanced && (
                <div className="form-row-2">
                  <input
                    type="text"
                    className="text-input"
                    placeholder="Enlem"
                    aria-label="Enlem"
                    inputMode="decimal"
                    value={latitude}
                    onChange={(e) => setLatitude(e.target.value)}
                  />
                  <input
                    type="text"
                    className="text-input"
                    placeholder="Boylam"
                    aria-label="Boylam"
                    inputMode="decimal"
                    value={longitude}
                    onChange={(e) => setLongitude(e.target.value)}
                  />
                </div>
              )}

              {formError && <p className="form-error">{formError}</p>}
              <button type="submit" className="btn-primary" disabled={saving}>
                {saving ? "Kaydediliyor…" : "Profili Kaydet"}
              </button>
            </form>
          </div>
        </>
      )}
    </div>
  );
}
