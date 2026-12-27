import { useEffect, useRef, useState } from "react";
import { isAppError } from "../../core";
import type {
  BackupImportSummary,
  BackupSettings,
  BackupSnapshotMeta,
  SyncConfigInput,
  SyncStatus,
} from "../../core";
import { IconClose, IconCloud, IconRefresh, IconTrash } from "./Icons";

interface SyncPopoverProps {
  status: SyncStatus | null;
  isSyncing: boolean;
  notice: string | null;
  disabled?: boolean;
  backupSnapshots: BackupSnapshotMeta[];
  backupSettings: BackupSettings;
  onSave: (input: SyncConfigInput) => Promise<SyncStatus | null>;
  onSyncNow: () => Promise<void>;
  onCreateSnapshot: () => Promise<BackupSnapshotMeta>;
  onRestoreSnapshot: (snapshotId: string) => Promise<BackupImportSummary>;
  onDeleteSnapshot: (snapshotId: string) => Promise<void>;
  onToggleAutoBackup: (enabled: boolean) => Promise<BackupSettings>;
  onExportBackup: () => Promise<string>;
  onImportBackup: (jsonStr: string) => Promise<BackupImportSummary>;
}

function extractErrorMessage(err: unknown): string {
  if (isAppError(err)) {
    return err.message;
  }
  if (err instanceof Error && err.message) {
    return err.message;
  }
  if (typeof err === "string" && err.trim().length > 0) {
    return err;
  }
  return "İşlem sırasında beklenmeyen bir hata oluştu.";
}

function buildBackupFilename(): string {
  const now = new Date();
  const y = now.getFullYear();
  const m = String(now.getMonth() + 1).padStart(2, "0");
  const d = String(now.getDate()).padStart(2, "0");
  return `vmarket-yedek-${y}-${m}-${d}.json`;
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
  backupSnapshots,
  backupSettings,
  onSave,
  onSyncNow,
  onCreateSnapshot,
  onRestoreSnapshot,
  onDeleteSnapshot,
  onToggleAutoBackup,
  onExportBackup,
  onImportBackup,
}: SyncPopoverProps) {
  const [open, setOpen] = useState(false);
  const [databaseUrl, setDatabaseUrl] = useState("");
  const [authToken, setAuthToken] = useState("");
  const [saving, setSaving] = useState(false);
  const [formError, setFormError] = useState<string | null>(null);
  const [backupBusy, setBackupBusy] = useState(false);
  const [backupNotice, setBackupNotice] = useState<string | null>(null);
  const [backupError, setBackupError] = useState<string | null>(null);
  const [confirmRestoreId, setConfirmRestoreId] = useState<string | null>(null);
  const containerRef = useRef<HTMLDivElement | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    if (!confirmRestoreId) {
      return;
    }
    const timer = window.setTimeout(() => {
      setConfirmRestoreId(null);
    }, 4000);
    return () => window.clearTimeout(timer);
  }, [confirmRestoreId]);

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

  const handleCreateSnapshot = async () => {
    setBackupBusy(true);
    setBackupNotice(null);
    setBackupError(null);
    try {
      await onCreateSnapshot();
      setBackupNotice("Yedek kaydedildi.");
    } catch (err) {
      setBackupError(extractErrorMessage(err));
    } finally {
      setBackupBusy(false);
    }
  };

  const handleRestoreSnapshot = async (snapshotId: string) => {
    setConfirmRestoreId(null);
    setBackupBusy(true);
    setBackupNotice(null);
    setBackupError(null);
    try {
      const summary = await onRestoreSnapshot(snapshotId);
      setBackupNotice(
        `${summary.profiles} konum, ${summary.basketItems} ürün, ${summary.templates} şablon geri yüklendi`,
      );
    } catch (err) {
      setBackupError(extractErrorMessage(err));
    } finally {
      setBackupBusy(false);
    }
  };

  const handleDeleteSnapshot = async (snapshotId: string) => {
    setBackupBusy(true);
    setBackupNotice(null);
    setBackupError(null);
    try {
      await onDeleteSnapshot(snapshotId);
    } catch (err) {
      setBackupError(extractErrorMessage(err));
    } finally {
      setBackupBusy(false);
    }
  };

  const handleToggleAutoBackup = async (enabled: boolean) => {
    setBackupError(null);
    try {
      await onToggleAutoBackup(enabled);
    } catch (err) {
      setBackupError(extractErrorMessage(err));
    }
  };

  const handleExportBackup = async () => {
    setBackupBusy(true);
    setBackupNotice(null);
    setBackupError(null);
    try {
      const json = await onExportBackup();
      let downloaded = false;
      try {
        const blob = new Blob([json], { type: "application/json;charset=utf-8" });
        const url = URL.createObjectURL(blob);
        const link = document.createElement("a");
        link.href = url;
        link.download = buildBackupFilename();
        document.body.appendChild(link);
        link.click();
        document.body.removeChild(link);
        window.setTimeout(() => URL.revokeObjectURL(url), 1000);
        downloaded = true;
      } catch {
        downloaded = false;
      }

      if (downloaded) {
        setBackupNotice("Yedek dosyası indirildi.");
      } else if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(json);
        setBackupNotice("İndirme engellendi; yedek JSON panoya kopyalandı.");
      } else {
        setBackupError("Yedek dosyası indirilemedi.");
      }
    } catch (err) {
      setBackupError(extractErrorMessage(err));
    } finally {
      setBackupBusy(false);
    }
  };

  const handleImportFile = async (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (!file) {
      return;
    }
    setBackupBusy(true);
    setBackupNotice(null);
    setBackupError(null);
    try {
      const text = await file.text();
      const summary = await onImportBackup(text);
      setBackupNotice(
        `${summary.profiles} konum, ${summary.basketItems} ürün, ${summary.templates} şablon içe aktarıldı`,
      );
    } catch (err) {
      setBackupError(extractErrorMessage(err));
    } finally {
      setBackupBusy(false);
    }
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

          <div className="backup-section">
            <h3 className="backup-section-title">Yerel Yedekler</h3>
            <div className="backup-top-row">
              <button
                type="button"
                className="btn-primary btn-compact"
                disabled={backupBusy}
                onClick={() => void handleCreateSnapshot()}
              >
                Şimdi Yedekle
              </button>
              <label className="backup-auto-toggle">
                <input
                  type="checkbox"
                  checked={backupSettings.autoBackupEnabled}
                  disabled={backupBusy}
                  onChange={(e) => void handleToggleAutoBackup(e.target.checked)}
                />
                <span>Otomatik yedek (günlük)</span>
              </label>
            </div>

            {backupNotice && (
              <p className="backup-notice" role="status" aria-live="polite">
                {backupNotice}
              </p>
            )}
            {backupError && <p className="form-error">{backupError}</p>}

            {backupSnapshots.length === 0 ? (
              <p className="offer-count">
                Henüz kayıtlı yedek yok. İlk yedeğinizi alabilirsiniz.
              </p>
            ) : (
              <ul className="backup-snapshot-list">
                {backupSnapshots.map((snap) => (
                  <li key={snap.id} className="backup-snapshot-row">
                    <div className="backup-snapshot-meta">
                      <div className="backup-snapshot-head">
                        <span className="backup-snapshot-time">
                          {formatSyncTime(snap.createdAt) ?? snap.createdAt}
                        </span>
                        <span
                          className={`backup-kind-tag ${
                            snap.kind === "auto" ? "is-auto" : "is-manual"
                          }`}
                        >
                          {snap.kind === "auto" ? "Oto" : "Elle"}
                        </span>
                      </div>
                      <span className="offer-count">
                        {snap.basketItemsCount} ürün · {snap.templatesCount} şablon
                      </span>
                    </div>
                    <div className="backup-snapshot-actions">
                      {confirmRestoreId === snap.id ? (
                        <button
                          type="button"
                          className="btn-danger btn-compact"
                          disabled={backupBusy}
                          onClick={() => void handleRestoreSnapshot(snap.id)}
                        >
                          Onayla?
                        </button>
                      ) : (
                        <button
                          type="button"
                          className="btn-secondary btn-compact"
                          disabled={backupBusy}
                          onClick={() => setConfirmRestoreId(snap.id)}
                        >
                          Geri Yükle
                        </button>
                      )}
                      <button
                        type="button"
                        className="icon-button danger backup-snapshot-del"
                        aria-label="Yedeği sil"
                        disabled={backupBusy}
                        onClick={() => void handleDeleteSnapshot(snap.id)}
                      >
                        <IconTrash size={13} />
                      </button>
                    </div>
                  </li>
                ))}
              </ul>
            )}

            <details className="backup-transfer-details">
              <summary className="backup-transfer-summary">
                Başka cihaza taşı (.json)
              </summary>
              <div className="backup-actions">
                <button
                  type="button"
                  className="btn-secondary btn-compact"
                  disabled={backupBusy}
                  onClick={() => void handleExportBackup()}
                >
                  Yedeği indir (.json)
                </button>
                <button
                  type="button"
                  className="btn-secondary btn-compact"
                  disabled={backupBusy}
                  onClick={() => fileInputRef.current?.click()}
                >
                  Dosyadan geri yükle
                </button>
                <input
                  ref={fileInputRef}
                  type="file"
                  accept=".json,application/json"
                  className="sr-only"
                  onChange={(e) => void handleImportFile(e)}
                />
              </div>
            </details>
          </div>
        </div>
        </>
      )}
    </div>
  );
}
