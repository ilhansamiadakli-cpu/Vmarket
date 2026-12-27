import { useEffect, useState } from "react";
import { CHAIN_LABELS, formatPriceTry, formatUnitPrice } from "../../core";
import type { BasketItemView, UpdateBasketItemInput } from "../../core";
import { IconCheck, IconMinus, IconPlus, IconRefresh, IconShare, IconTrash } from "./Icons";

interface BasketViewProps {
  items: BasketItemView[];
  isRefreshing: boolean;
  shareText: string;
  onUpdate: (input: UpdateBasketItemInput) => Promise<void>;
  onRemove: (itemId: string) => Promise<void>;
  onClearChecked: () => Promise<void>;
  onRefreshPrices: () => Promise<void>;
  onGoSearch: () => void;
}

export function BasketView({
  items,
  isRefreshing,
  shareText,
  onUpdate,
  onRemove,
  onClearChecked,
  onRefreshPrices,
  onGoSearch,
}: BasketViewProps) {
  const [editingNoteId, setEditingNoteId] = useState<string | null>(null);
  const [noteDraft, setNoteDraft] = useState("");
  const [confirmClearChecked, setConfirmClearChecked] = useState(false);
  const [copiedNotice, setCopiedNotice] = useState(false);

  const checkedCount = items.filter((entry) => entry.item.isChecked).length;

  useEffect(() => {
    if (!copiedNotice) {
      return;
    }
    const timer = window.setTimeout(() => {
      setCopiedNotice(false);
    }, 2500);
    return () => window.clearTimeout(timer);
  }, [copiedNotice]);

  const handleShare = async () => {
    if (!shareText.trim()) {
      return;
    }
    if (typeof navigator !== "undefined" && typeof navigator.share === "function") {
      try {
        await navigator.share({
          title: "Vmarket Alışveriş Listesi",
          text: shareText,
        });
        return;
      } catch (err) {
        if (err instanceof Error && err.name === "AbortError") {
          return;
        }
        // WebView veya desteklenmeyen ortamda pano yedegine dus.
      }
    }

    try {
      if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(shareText);
        setCopiedNotice(true);
        return;
      }
    } catch {
      // Asagidaki textarea yedegini dene.
    }

    try {
      const ta = document.createElement("textarea");
      ta.value = shareText;
      ta.setAttribute("readonly", "");
      ta.style.position = "fixed";
      ta.style.opacity = "0";
      document.body.appendChild(ta);
      ta.select();
      document.execCommand("copy");
      document.body.removeChild(ta);
      setCopiedNotice(true);
    } catch {
      // Sessizce atla.
    }
  };

  useEffect(() => {
    if (!confirmClearChecked) {
      return;
    }
    if (checkedCount === 0) {
      setConfirmClearChecked(false);
      return;
    }
    const timer = window.setTimeout(() => {
      setConfirmClearChecked(false);
    }, 4000);
    return () => window.clearTimeout(timer);
  }, [confirmClearChecked, checkedCount]);

  const startEditNote = (entry: BasketItemView) => {
    setEditingNoteId(entry.item.id);
    setNoteDraft(entry.item.note ?? "");
  };

  const commitNote = async (itemId: string) => {
    const trimmed = noteDraft.trim();
    setEditingNoteId(null);
    await onUpdate({
      itemId,
      note: trimmed.length > 0 ? trimmed : undefined,
      clearNote: trimmed.length === 0,
    });
  };

  if (items.length === 0) {
    return (
      <section className="empty-state" aria-label="Boş market defteri">
        <h2 className="empty-title">Market defteriniz boş</h2>
        <p className="empty-text">
          Arama sonuçlarından &ldquo;+ Ekle&rdquo; butonuna basarak 15+ kalemlik alışveriş listenizi oluşturun.
        </p>
        <div className="empty-actions">
          <button type="button" className="btn-primary" onClick={onGoSearch}>
            Ürün aramaya dön
          </button>
        </div>
      </section>
    );
  }

  return (
    <section className="basket-list-wrap" aria-label="Market defteri kalemleri">
      <div className="basket-toolbar">
        <span className="section-title">
          Sepetim ({items.length} kalem{checkedCount > 0 ? `, ${checkedCount} alındı` : ""})
        </span>
        <div className="basket-toolbar-actions">
          <button
            type="button"
            className="btn-secondary btn-compact"
            onClick={() => void handleShare()}
            aria-label="Alışveriş listesini paylaş veya kopyala"
          >
            {copiedNotice ? <IconCheck size={13} /> : <IconShare size={13} />}
            <span>{copiedNotice ? "Kopyalandı" : "Paylaş"}</span>
          </button>
          <button
            type="button"
            className="btn-secondary btn-compact"
            onClick={() => void onRefreshPrices()}
            disabled={isRefreshing}
          >
            <IconRefresh size={13} />
            <span>{isRefreshing ? "Güncelleniyor..." : "Fiyatları güncelle"}</span>
          </button>
          {checkedCount > 0 &&
            (confirmClearChecked ? (
              <div className="clear-confirm-group" role="group" aria-label="Alınanları temizleme onayı">
                <button
                  type="button"
                  className="btn-danger btn-compact"
                  onClick={() => {
                    setConfirmClearChecked(false);
                    void onClearChecked();
                  }}
                >
                  Emin misin? Sil
                </button>
                <button
                  type="button"
                  className="btn-secondary btn-compact"
                  onClick={() => setConfirmClearChecked(false)}
                >
                  Vazgeç
                </button>
              </div>
            ) : (
              <button
                type="button"
                className="btn-secondary btn-compact"
                onClick={() => setConfirmClearChecked(true)}
              >
                Alınanları temizle
              </button>
            ))}
        </div>
      </div>

      <ul className="basket-list">
        {items.map((entry) => {
          const { item, product, offers, aktuelBadges } = entry;
          const bestOffer = offers[0] ?? null;
          const unitLabel = bestOffer
            ? formatUnitPrice(bestOffer.unitPriceTry, bestOffer.unitPriceBasis)
            : null;
          const isEditingNote = editingNoteId === item.id;

          return (
            <li
              key={item.id}
              className={`basket-row ${item.isChecked ? "is-checked" : ""}`}
            >
              <button
                type="button"
                className={`check-toggle ${item.isChecked ? "is-checked" : ""}`}
                role="checkbox"
                aria-checked={item.isChecked}
                aria-label={item.isChecked ? "Alındı işaretini kaldır" : "Markette alındı işaretle"}
                onClick={() =>
                  void onUpdate({ itemId: item.id, isChecked: !item.isChecked })
                }
              >
                <span className="check-toggle-box" aria-hidden="true">
                  {item.isChecked && <IconCheck size={13} />}
                </span>
              </button>

              <div className="basket-row-main">
                <div className="basket-row-title">{product.title}</div>
                <div className="product-meta">
                  {bestOffer ? (
                    <>
                      <span className={`chain-pill chain-${bestOffer.chain.toLowerCase()}`}>
                        {CHAIN_LABELS[bestOffer.chain]}
                      </span>
                      <span className="basket-price-inline">
                        {formatPriceTry(bestOffer.priceTry)}
                      </span>
                      {unitLabel && <span className="offer-count">{unitLabel}</span>}
                    </>
                  ) : (
                    <span className="offer-count">Konumda fiyat yok</span>
                  )}
                </div>

                {aktuelBadges.length > 0 && (
                  <div className="aktuel-badge-row">
                    {aktuelBadges.slice(0, 1).map((badge) => (
                      <span
                        key={badge.id}
                        className="aktuel-badge"
                        title={`${badge.badgeLabel} — ${badge.title}`}
                      >
                        <span className="aktuel-badge-price">{badge.badgeLabel}</span>
                        <span className="aktuel-badge-title">· {badge.title}</span>
                      </span>
                    ))}
                  </div>
                )}

                {isEditingNote ? (
                  <div className="note-editor">
                    <input
                      type="text"
                      className="text-input note-input"
                      placeholder="Kısa not (ör. olgunlaşmış)"
                      value={noteDraft}
                      maxLength={80}
                      onChange={(e) => setNoteDraft(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") {
                          void commitNote(item.id);
                        } else if (e.key === "Escape") {
                          setEditingNoteId(null);
                        }
                      }}
                      autoFocus
                    />
                    <button
                      type="button"
                      className="btn-primary btn-compact"
                      onClick={() => void commitNote(item.id)}
                    >
                      Kaydet
                    </button>
                  </div>
                ) : (
                  <button
                    type="button"
                    className="note-trigger"
                    onClick={() => startEditNote(entry)}
                  >
                    {item.note ? `Not: ${item.note}` : "+ Not ekle"}
                  </button>
                )}
              </div>

              <div className="basket-row-controls">
                <div className="qty-stepper" role="group" aria-label="Adet">
                  <button
                    type="button"
                    className="stepper-btn"
                    aria-label="Adet azalt"
                    disabled={item.quantity <= 1}
                    onClick={() =>
                      void onUpdate({
                        itemId: item.id,
                        quantity: Math.max(1, item.quantity - 1),
                      })
                    }
                  >
                    <IconMinus size={12} />
                  </button>
                  <span className="stepper-value">{item.quantity}</span>
                  <button
                    type="button"
                    className="stepper-btn"
                    aria-label="Adet artır"
                    disabled={item.quantity >= 99}
                    onClick={() =>
                      void onUpdate({
                        itemId: item.id,
                        quantity: Math.min(99, item.quantity + 1),
                      })
                    }
                  >
                    <IconPlus size={12} />
                  </button>
                </div>

                <button
                  type="button"
                  className="icon-button danger"
                  aria-label="Listeden sil"
                  onClick={() => void onRemove(item.id)}
                >
                  <IconTrash size={14} />
                </button>
              </div>
            </li>
          );
        })}
      </ul>
    </section>
  );
}
