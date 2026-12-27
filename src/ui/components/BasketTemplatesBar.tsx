import { useEffect, useState } from "react";
import type { BasketItemView, BasketTemplateView } from "../../core";
import { IconClose, IconPlus } from "./Icons";

interface BasketTemplatesBarProps {
  templates: BasketTemplateView[];
  basketItems: BasketItemView[];
  onSaveTemplate: (
    name: string,
    productKeys?: string[],
  ) => Promise<BasketTemplateView | null>;
  onApplyTemplate: (templateId: string, productKeys?: string[]) => Promise<number>;
  onRemoveTemplateItem: (templateId: string, productKey: string) => Promise<void>;
  onDeleteTemplate: (templateId: string) => Promise<void>;
}

export function BasketTemplatesBar({
  templates,
  basketItems,
  onSaveTemplate,
  onApplyTemplate,
  onRemoveTemplateItem,
  onDeleteTemplate,
}: BasketTemplatesBarProps) {
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [showSaveForm, setShowSaveForm] = useState(false);
  const [nameDraft, setNameDraft] = useState("");
  const [selectedKeys, setSelectedKeys] = useState<Set<string>>(() => new Set());
  const [saving, setSaving] = useState(false);
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);
  const [feedback, setFeedback] = useState<string | null>(null);

  const selectedTemplate = templates.find((t) => t.id === selectedId) ?? null;

  useEffect(() => {
    if (selectedId && !templates.some((t) => t.id === selectedId)) {
      setSelectedId(null);
    }
  }, [selectedId, templates]);

  useEffect(() => {
    if (!confirmDeleteId) {
      return;
    }
    const timer = window.setTimeout(() => {
      setConfirmDeleteId(null);
    }, 4000);
    return () => window.clearTimeout(timer);
  }, [confirmDeleteId]);

  useEffect(() => {
    if (!feedback) {
      return;
    }
    const timer = window.setTimeout(() => {
      setFeedback(null);
    }, 2200);
    return () => window.clearTimeout(timer);
  }, [feedback]);

  useEffect(() => {
    if (!showSaveForm) {
      return;
    }
    const validKeys = new Set(basketItems.map((entry) => entry.product.productKey));
    setSelectedKeys((prev) => {
      let changed = false;
      const next = new Set<string>();
      for (const key of prev) {
        if (validKeys.has(key)) {
          next.add(key);
        } else {
          changed = true;
        }
      }
      return changed ? next : prev;
    });
  }, [showSaveForm, basketItems]);

  const openSaveForm = () => {
    setSelectedKeys(new Set(basketItems.map((entry) => entry.product.productKey)));
    setShowSaveForm(true);
  };

  const toggleProductKey = (key: string) => {
    setSelectedKeys((prev) => {
      const next = new Set(prev);
      if (next.has(key)) {
        next.delete(key);
      } else {
        next.add(key);
      }
      return next;
    });
  };

  const handleSave = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = nameDraft.trim();
    if (!trimmed || saving) {
      return;
    }
    setSaving(true);
    const keys = basketItems.length > 0 ? Array.from(selectedKeys) : [];
    const saved = await onSaveTemplate(trimmed, keys);
    setSaving(false);
    if (saved) {
      setNameDraft("");
      setShowSaveForm(false);
      setSelectedId(saved.id);
      setFeedback(`"${saved.name}" kaydedildi`);
    }
  };

  const handleApplyAll = async (tpl: BasketTemplateView) => {
    setBusyAction(`all:${tpl.id}`);
    const count = await onApplyTemplate(tpl.id);
    setBusyAction(null);
    if (count > 0) {
      setFeedback(`${count} ürün sepete eklendi`);
    }
  };

  const handleApplySingle = async (tplId: string, productKey: string) => {
    setBusyAction(`item:${productKey}`);
    const count = await onApplyTemplate(tplId, [productKey]);
    setBusyAction(null);
    if (count > 0) {
      setFeedback("Sepete eklendi");
    }
  };

  const handleRemoveItem = async (tplId: string, productKey: string) => {
    setBusyAction(`rm:${productKey}`);
    await onRemoveTemplateItem(tplId, productKey);
    setBusyAction(null);
  };

  const handleDeleteTemplate = async (tplId: string) => {
    setConfirmDeleteId(null);
    setBusyAction(`del:${tplId}`);
    await onDeleteTemplate(tplId);
    setBusyAction(null);
  };

  return (
    <section className="templates-bar" aria-label="Sepet şablonları">
      <div className="templates-bar-head">
        <span className="section-title">Şablonlar</span>
        <div className="templates-bar-meta">
          {feedback && (
            <span className="templates-feedback" role="status" aria-live="polite">
              {feedback}
            </span>
          )}
          {!showSaveForm && (
            <button
              type="button"
              className="btn-secondary btn-compact"
              onClick={openSaveForm}
            >
              <IconPlus size={12} />
              <span>Yeni Şablon</span>
            </button>
          )}
        </div>
      </div>

      {showSaveForm && (
        <form className="template-save-box" onSubmit={(e) => void handleSave(e)}>
          <div className="template-save-form">
            <input
              type="text"
              className="text-input"
              placeholder="Şablon adı (ör. Haftalık Temel)"
              maxLength={48}
              value={nameDraft}
              onChange={(e) => setNameDraft(e.target.value)}
              autoFocus
            />
            <button
              type="submit"
              className="btn-primary btn-compact"
              disabled={saving || nameDraft.trim().length === 0}
            >
              {saving ? "Kaydediliyor..." : "Kaydet"}
            </button>
            <button
              type="button"
              className="btn-secondary btn-compact"
              onClick={() => {
                setShowSaveForm(false);
                setNameDraft("");
              }}
            >
              İptal
            </button>
          </div>

          {basketItems.length > 0 ? (
            <div className="template-pick-wrap">
              <div className="template-pick-head">
                <span className="offer-count">
                  Dahil edilecek ürünler ({selectedKeys.size}/{basketItems.length})
                </span>
                <div className="template-pick-links">
                  <button
                    type="button"
                    className="link-inline-btn"
                    onClick={() =>
                      setSelectedKeys(
                        new Set(basketItems.map((entry) => entry.product.productKey)),
                      )
                    }
                  >
                    Tümünü seç
                  </button>
                  <button
                    type="button"
                    className="link-inline-btn"
                    onClick={() => setSelectedKeys(new Set())}
                  >
                    Temizle
                  </button>
                </div>
              </div>
              <ul className="template-pick-list">
                {basketItems.map((entry) => {
                  const key = entry.product.productKey;
                  const checked = selectedKeys.has(key);
                  return (
                    <li key={entry.item.id}>
                      <label className="template-pick-item">
                        <input
                          type="checkbox"
                          checked={checked}
                          onChange={() => toggleProductKey(key)}
                        />
                        <span className="template-pick-title">
                          {entry.item.quantity > 1 ? `${entry.item.quantity}× ` : ""}
                          {entry.product.title}
                        </span>
                      </label>
                    </li>
                  );
                })}
              </ul>
            </div>
          ) : (
            <p className="offer-count">
              Boş şablon oluşturulacak; arama sonuçlarından doğrudan ürün ekleyebilirsiniz.
            </p>
          )}
        </form>
      )}

      {templates.length > 0 && (
        <div className="templates-chip-row" role="list">
          {templates.map((tpl) => {
            const isActive = selectedId === tpl.id;
            return (
              <button
                key={tpl.id}
                type="button"
                role="listitem"
                aria-expanded={isActive}
                className={`template-chip ${isActive ? "is-active" : ""}`}
                onClick={() => {
                  setConfirmDeleteId(null);
                  setSelectedId((prev) => (prev === tpl.id ? null : tpl.id));
                }}
              >
                <span className="template-chip-name">{tpl.name}</span>
                <span className="template-chip-count">{tpl.items.length}</span>
              </button>
            );
          })}
        </div>
      )}

      {selectedTemplate && (
        <div className="template-panel">
          <div className="template-panel-head">
            <div className="template-panel-title">
              <strong>{selectedTemplate.name}</strong>
              <span className="offer-count">{selectedTemplate.items.length} ürün</span>
            </div>
            <div className="template-panel-actions">
              <button
                type="button"
                className="btn-primary btn-compact"
                disabled={
                  selectedTemplate.items.length === 0 ||
                  busyAction === `all:${selectedTemplate.id}`
                }
                onClick={() => void handleApplyAll(selectedTemplate)}
              >
                <IconPlus size={12} />
                <span>Tümünü Sepete Ekle</span>
              </button>
              {confirmDeleteId === selectedTemplate.id ? (
                <div className="clear-confirm-group" role="group" aria-label="Şablon silme onayı">
                  <button
                    type="button"
                    className="btn-danger btn-compact"
                    disabled={busyAction === `del:${selectedTemplate.id}`}
                    onClick={() => void handleDeleteTemplate(selectedTemplate.id)}
                  >
                    Emin misin? Sil
                  </button>
                  <button
                    type="button"
                    className="btn-secondary btn-compact"
                    onClick={() => setConfirmDeleteId(null)}
                  >
                    Vazgeç
                  </button>
                </div>
              ) : (
                <button
                  type="button"
                  className="btn-secondary btn-compact"
                  onClick={() => setConfirmDeleteId(selectedTemplate.id)}
                >
                  Sil
                </button>
              )}
            </div>
          </div>

          {selectedTemplate.items.length === 0 ? (
            <p className="offer-count">
              Bu şablonda henüz ürün yok. Arama ekranından ürün detayındaki &ldquo;Şablona ekle&rdquo; menüsüyle ekleyebilirsiniz.
            </p>
          ) : (
            <ul className="template-item-list">
              {selectedTemplate.items.map((item) => (
                <li key={item.id} className="template-item-row">
                  <div className="template-item-copy">
                    <span className="template-item-title">
                      {item.quantity > 1 ? `${item.quantity}× ` : ""}
                      {item.title}
                    </span>
                    {item.note && <span className="offer-count">Not: {item.note}</span>}
                  </div>
                  <div className="template-item-actions">
                    <button
                      type="button"
                      className="btn-secondary btn-compact"
                      disabled={busyAction === `item:${item.productKey}`}
                      onClick={() =>
                        void handleApplySingle(selectedTemplate.id, item.productKey)
                      }
                    >
                      + Ekle
                    </button>
                    <button
                      type="button"
                      className="icon-button template-item-remove"
                      aria-label={`${item.title} ürününü şablondan çıkar`}
                      disabled={busyAction === `rm:${item.productKey}`}
                      onClick={() =>
                        void handleRemoveItem(selectedTemplate.id, item.productKey)
                      }
                    >
                      <IconClose size={13} />
                    </button>
                  </div>
                </li>
              ))}
            </ul>
          )}
        </div>
      )}
    </section>
  );
}
