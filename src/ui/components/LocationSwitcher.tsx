import { useEffect, useRef, useState } from "react";
import { LOCATION_PRESETS } from "../../core";
import type { LocationPreset, LocationProfile, LocationProfileInput } from "../../core";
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
  const [label, setLabel] = useState("");
  const [city, setCity] = useState("");
  const [district, setDistrict] = useState("");
  const [latitude, setLatitude] = useState("");
  const [longitude, setLongitude] = useState("");
  const [radiusKm, setRadiusKm] = useState("5");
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

  const applyPreset = (preset: LocationPreset) => {
    setLabel(preset.label);
    setCity(preset.city);
    setDistrict(preset.district);
    setLatitude(String(preset.latitude));
    setLongitude(String(preset.longitude));
    setRadiusKm(String(preset.radiusKm));
    setFormError(null);
  };

  const handleAddPresetDirect = async (preset: LocationPreset) => {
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
    const lat = Number(latitude.replace(",", "."));
    const lon = Number(longitude.replace(",", "."));
    const rad = Number(radiusKm.replace(",", "."));

    if (!label.trim() || !city.trim() || !district.trim()) {
      setFormError("Etiket, il ve ilçe zorunludur.");
      return;
    }
    if (!Number.isFinite(lat) || !Number.isFinite(lon)) {
      setFormError("Geçerli enlem ve boylam girin.");
      return;
    }

    setSaving(true);
    setFormError(null);
    const saved = await onSave({
      label: label.trim(),
      city: city.trim(),
      district: district.trim(),
      latitude: lat,
      longitude: lon,
      radiusKm: Number.isFinite(rad) && rad >= 1 ? rad : 5,
      setActive: true,
    });
    setSaving(false);
    if (saved) {
      setLabel("");
      setCity("");
      setDistrict("");
      setLatitude("");
      setLongitude("");
      setRadiusKm("5");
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
                  onDoubleClick={() => applyPreset(preset)}
                >
                  <IconPlus size={13} />
                  <span>{preset.label}</span>
                </button>
              ))}
            </div>
          </div>

          <form className="profile-form" onSubmit={(e) => void handleSubmit(e)}>
            <span className="field-label">Özel konum profili</span>
            <input
              type="text"
              className="text-input"
              placeholder="Etiket (ör. Ev)"
              value={label}
              onChange={(e) => setLabel(e.target.value)}
            />
            <div className="form-row-2">
              <input
                type="text"
                className="text-input"
                placeholder="İl"
                value={city}
                onChange={(e) => setCity(e.target.value)}
              />
              <input
                type="text"
                className="text-input"
                placeholder="İlçe"
                value={district}
                onChange={(e) => setDistrict(e.target.value)}
              />
            </div>
            <div className="form-row-3">
              <input
                type="text"
                className="text-input"
                placeholder="Enlem"
                inputMode="decimal"
                value={latitude}
                onChange={(e) => setLatitude(e.target.value)}
              />
              <input
                type="text"
                className="text-input"
                placeholder="Boylam"
                inputMode="decimal"
                value={longitude}
                onChange={(e) => setLongitude(e.target.value)}
              />
              <input
                type="text"
                className="text-input"
                placeholder="km"
                inputMode="decimal"
                value={radiusKm}
                onChange={(e) => setRadiusKm(e.target.value)}
              />
            </div>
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
