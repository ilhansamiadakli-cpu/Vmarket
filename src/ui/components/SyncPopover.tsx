import { useEffect, useRef, useState } from "react";
import type { SyncConfigInput, SyncStatus } from "../../core";
import { IconClose, IconCloud, IconRefresh, IconTrash } from "./Icons";

interface SyncPopoverProps {
  status: SyncStatus | null;
  isSyncing: boolean;
  notice: string | null;
  disabled?: boolean;
  onSave: (input: SyncConfigInput) => Promise<SyncStatus | null>;
  onSyncNow: () => Promise<void>;
}

function formatSyncTime(iso: string | null): string | null {
  if (!iso) {
    return null;
  }
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) {
    return iso;
  }
  return date.toLocaleString("tr-TR", {
    day: "2-digit",
    month: "short",
    hour: "2-digit",
    minute: "2-digit",
  });
}

export function SyncPopover({
  status,
  isSyncing,
  notice,
  disabled = false,
  onSave,
  onSyncNow,
}: SyncPopoverProps) {
  const [open, setOpen] = useState(false);
  const [databaseUrl, setDatabaseUrl] = useState("");
  const [authToken, setAuthToken] = useState("");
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

  useEffect(() => {
    if (open && status?.databaseUrlMasked && !databaseUrl) {
      setDatabaseUrl(status.databaseUrlMasked);
    }
  }, [open, status?.databaseUrlMasked, databaseUrl]);

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    const url = databaseUrl.trim();
    const tok = authToken.trim();
    if (!url) {
      setFormError("Turso veritabanı URL adresi zorunludur.");
      return;
    }
    if (!status?.configured && !tok) {
      setFormError("İlk kurulum için Auth Token gereklidir.");
      return;
    }
    setSaving(true);
    setFormError(null);
    const saved = await onSave({
      databaseUrl: url,
      authToken: tok.length > 0 ? tok : null,
    });
    setSaving(false);
    if (saved) {
      setAuthToken("");
    }
  };

  const handleClear = async () => {
    setSaving(true);
    setFormError(null);
    await onSave({ databaseUrl: "", authToken: null, clearConfig: true });
    setDatabaseUrl("");
    setAuthToken("");
    setSaving(false);
  };

  const hasError = Boolean(status?.lastErrorCode);
  const lastSyncLabel = formatSyncTime(status?.lastSyncedAt ?? null);
  const dotClass = !status?.configured
    ? "sync-dot is-idle"
    : hasError
      ? "sync-dot is-warn"
      : "sync-dot is-ok";

  return (
    <div className="location-control sync-control" ref={containerRef}>
      <button
        type="button"
        className="icon-button sync-trigger"
        disabled={disabled}
        aria-label="Cihaz senkronizasyonu ayarları"
        aria-expanded={open}
        onClick={() => setOpen((prev) => !prev)}
      >
        <IconCloud size={16} />
        <span className={dotClass} aria-hidden="true" />
      </button>

      {open && (
        <>
          <div
            className="popover-backdrop"
            aria-hidden="true"
            onClick={() => setOpen(false)}
          />
          <div className="location-popover" role="dialog" aria-label="Senkronizasyon ayarları">
          <div className="popover-head">
            <h2 className="popover-title">Bulut Senkronizasyonu</h2>
            <button
              type="button"
              className="icon-button"
              aria-label="Kapat"
              onClick={() => setOpen(false)}
            >
              <IconClose size={15} />
            </button>
          </div>

          <div className="sync-status-row">
            <span className={dotClass} aria-hidden="true" />
            <span className="sync-status-copy">
              {status?.configured
                ? status.databaseUrlMasked ?? "Bağlı"
                : "Yerel mod (isteğe bağlı)"}
            </span>
          </div>

          {lastSyncLabel && (
            <p className="profile-meta sync-meta-line">Son eşitleme: {lastSyncLabel}</p>
          )}
          {(notice || status?.lastErrorMessage) && (
            <p className="form-error">{notice ?? status?.lastErrorMessage}</p>
          )}

          {status?.configured && (
            <button
              type="button"
              className="btn-secondary"
              disabled={isSyncing}
              onClick={() => void onSyncNow()}
            >
              <IconRefresh size={14} />
              <span>{isSyncing ? "Eşitleniyor…" : "Şimdi Senkronize Et"}</span>
            </button>
          )}

          <form className="profile-form" onSubmit={(e) => void handleSubmit(e)}>
            <label className="field-group">
              <span className="field-label">Turso Veritabanı URL</span>
              <input
                type="url"
                className="text-input"
                placeholder="libsql://ornek.turso.io"
                autoComplete="off"
                spellCheck={false}
                value={databaseUrl}
                onChange={(e) => setDatabaseUrl(e.target.value)}
              />
            </label>
            <label className="field-group">
              <span className="field-label">
                Auth Token{status?.configured ? " (değiştirmek için girin)" : ""}
              </span>
              <input
                type="password"
                className="text-input"
                placeholder="••••••••"
                autoComplete="new-password"
                spellCheck={false}
                value={authToken}
                onChange={(e) => setAuthToken(e.target.value)}
              />
            </label>
            {formError && <p className="form-error">{formError}</p>}
            <div className="sync-form-actions">
              <button type="submit" className="btn-primary" disabled={saving}>
                {saving ? "Kaydediliyor…" : "Kaydet"}
              </button>
              {status?.configured && (
                <button
                  type="button"
                  className="icon-button danger"
                  aria-label="Senkronizasyon ayarını kaldır"
                  disabled={saving}
                  onClick={() => void handleClear()}
                >
                  <IconTrash size={14} />
                </button>
              )}
            </div>
          </form>
        </div>
        </>
      )}
    </div>
  );
}
