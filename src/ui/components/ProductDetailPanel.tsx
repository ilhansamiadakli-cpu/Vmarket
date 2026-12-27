import { useEffect, useRef, useState } from "react";
import { CHAIN_LABELS, formatPriceTry, formatUnitPrice } from "../../core";
import type {
  BasketItemView,
  BasketTemplateView,
  PriceHistoryPoint,
  PriceHistorySummary,
  ProductWithOffers,
  UpdateBasketItemInput,
} from "../../core";
import { IconCheck, IconChevronLeft, IconMinus, IconPlus } from "./Icons";

interface ProductDetailPanelProps {
  item: ProductWithOffers | null;
  history: PriceHistorySummary | null;
  historyLoading: boolean;
  basketEntry: BasketItemView | null;
  templates: BasketTemplateView[];
  onAddToBasket: (productKey: string) => void;
  onUpdateBasketItem: (input: UpdateBasketItemInput) => void;
  onRemoveBasketItem: (itemId: string) => void;
  onAddToTemplate: (
    templateId: string,
    productKey: string,
  ) => Promise<BasketTemplateView | null>;
  onCreateTemplateWithProduct: (
    name: string,
    productKey: string,
  ) => Promise<BasketTemplateView | null>;
  onBackMobile?: () => void;
}

function formatDateShort(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) {
    return iso;
  }
  return date.toLocaleDateString("tr-TR", { day: "2-digit", month: "short" });
}

function PriceSparkline({ points }: { points: PriceHistoryPoint[] }) {
  if (points.length < 2) {
    return null;
  }

  const width = 280;
  const height = 56;
  const pad = 6;
  const values = points.map((p) => p.priceTry);
  const minVal = Math.min(...values);
  const maxVal = Math.max(...values);
  const span = Math.max(maxVal - minVal, 1);

  const coords = points.map((pt, idx) => {
    const x = pad + (idx / (points.length - 1)) * (width - pad * 2);
    const y = height - pad - ((pt.priceTry - minVal) / span) * (height - pad * 2);
    return `${x.toFixed(1)},${y.toFixed(1)}`;
  });

  return (
    <svg
      className="sparkline"
      viewBox={`0 0 ${width} ${height}`}
      role="img"
      aria-label="30 günlük fiyat değişim grafiği"
    >
      <polyline
        fill="none"
        stroke="currentColor"
        strokeWidth="2"
        strokeLinecap="round"
        strokeLinejoin="round"
        points={coords.join(" ")}
      />
    </svg>
  );
}

export function ProductDetailPanel({
  item,
  history,
  historyLoading,
  basketEntry,
  templates,
  onAddToBasket,
  onUpdateBasketItem,
  onRemoveBasketItem,
  onAddToTemplate,
  onCreateTemplateWithProduct,
  onBackMobile,
}: ProductDetailPanelProps) {
  const [tplMenuOpen, setTplMenuOpen] = useState(false);
  const [newTplName, setNewTplName] = useState("");
  const [tplBusy, setTplBusy] = useState(false);
  const [tplNotice, setTplNotice] = useState<string | null>(null);
  const tplMenuRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    setTplMenuOpen(false);
    setNewTplName("");
  }, [item?.product.productKey]);

  useEffect(() => {
    if (!tplMenuOpen) {
      return;
    }
    const handlePointerDown = (e: PointerEvent) => {
      if (tplMenuRef.current && !tplMenuRef.current.contains(e.target as Node)) {
        setTplMenuOpen(false);
      }
    };
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setTplMenuOpen(false);
      }
    };
    document.addEventListener("pointerdown", handlePointerDown);
    document.addEventListener("keydown", handleKeyDown);
    return () => {
      document.removeEventListener("pointerdown", handlePointerDown);
      document.removeEventListener("keydown", handleKeyDown);
    };
  }, [tplMenuOpen]);

  useEffect(() => {
    if (!tplNotice) {
      return;
    }
    const timer = window.setTimeout(() => setTplNotice(null), 2200);
    return () => window.clearTimeout(timer);
  }, [tplNotice]);

  if (!item) {
    return (
      <section className="detail-empty" aria-label="Ürün detayı">
        <p className="empty-text">
          Karşılaştırma tablosu ve 30 günlük fiyat geçmişini görmek için soldan bir ürün seçin.
        </p>
      </section>
    );
  }

  const { product, offers, aktuelBadges } = item;
  const badges = aktuelBadges ?? [];

  return (
    <article className="detail-panel" aria-label={product.title}>
      {onBackMobile && (
        <button type="button" className="detail-back" onClick={onBackMobile}>
          <IconChevronLeft size={16} />
          <span>Listeye dön</span>
        </button>
      )}

      <header className="detail-header">
        <div className="detail-thumb">
          {product.imageUrl ? (
            <img
              src={product.imageUrl}
              alt={product.title}
              referrerPolicy="no-referrer"
            />
          ) : (
            <span className="product-monogram" aria-hidden="true">
              {(product.brand ?? product.title).slice(0, 2).toUpperCase()}
            </span>
          )}
        </div>
        <div className="detail-head-copy">
          <h2 className="detail-title">{product.title}</h2>
          <div className="detail-meta">
            {product.brand && <span>{product.brand}</span>}
            {product.canonicalCategory && <span>{product.canonicalCategory}</span>}
            {history?.isFakeDiscount && (
              <span className="fake-discount-badge">Sahte İndirim</span>
            )}
          </div>
          {badges.length > 0 && (
            <div className="aktuel-detail-list">
              {badges.map((badge) => (
                <div key={badge.id} className="aktuel-detail-item">
                  <span className="aktuel-badge">{badge.badgeLabel}</span>
                  <span className="aktuel-detail-title">{badge.title}</span>
                </div>
              ))}
            </div>
          )}
          <div className="detail-actions">
            {basketEntry ? (
              <div className="qty-stepper" role="group" aria-label="Sepet adedi">
                <button
                  type="button"
                  className="stepper-btn"
                  aria-label="Adet azalt"
                  onClick={() => {
                    if (basketEntry.item.quantity <= 1) {
                      onRemoveBasketItem(basketEntry.item.id);
                    } else {
                      onUpdateBasketItem({
                        itemId: basketEntry.item.id,
                        quantity: basketEntry.item.quantity - 1,
                      });
                    }
                  }}
                >
                  <IconMinus size={13} />
                </button>
                <span className="stepper-value">
                  Listede: {basketEntry.item.quantity}
                </span>
                <button
                  type="button"
                  className="stepper-btn"
                  aria-label="Adet artır"
                  onClick={() =>
                    onUpdateBasketItem({
                      itemId: basketEntry.item.id,
                      quantity: Math.min(99, basketEntry.item.quantity + 1),
                    })
                  }
                >
                  <IconPlus size={13} />
                </button>
              </div>
            ) : (
              <button
                type="button"
                className="btn-primary btn-compact"
                onClick={() => onAddToBasket(product.productKey)}
              >
                <IconPlus size={14} />
                <span>Listeye Ekle</span>
              </button>
            )}

            <div className="template-add-control" ref={tplMenuRef}>
              <button
                type="button"
                className="btn-secondary btn-compact"
                aria-expanded={tplMenuOpen}
                onClick={() => setTplMenuOpen((prev) => !prev)}
              >
                <span>Şablona ekle ▾</span>
              </button>

              {tplMenuOpen && (
                <div className="template-add-menu" role="menu" aria-label="Şablona ekle">
                  {templates.length > 0 ? (
                    <div className="template-add-list">
                      {templates.map((tpl) => {
                        const alreadyIn = tpl.items.some(
                          (ti) => ti.productKey === product.productKey,
                        );
                        return (
                          <button
                            key={tpl.id}
                            type="button"
                            role="menuitem"
                            className="template-add-option"
                            disabled={tplBusy}
                            onClick={async () => {
                              setTplBusy(true);
                              const updated = await onAddToTemplate(
                                tpl.id,
                                product.productKey,
                              );
                              setTplBusy(false);
                              if (updated) {
                                setTplMenuOpen(false);
                                setTplNotice(`"${tpl.name}" şablonuna eklendi`);
                              }
                            }}
                          >
                            <span className="template-add-option-name">{tpl.name}</span>
                            {alreadyIn && (
                              <span className="template-add-check" aria-label="Şablonda var">
                                <IconCheck size={13} />
                              </span>
                            )}
                          </button>
                        );
                      })}
                    </div>
                  ) : (
                    <p className="template-add-empty">Henüz şablon yok.</p>
                  )}

                  <form
                    className="template-add-create"
                    onSubmit={async (e) => {
                      e.preventDefault();
                      const trimmed = newTplName.trim();
                      if (!trimmed || tplBusy) {
                        return;
                      }
                      setTplBusy(true);
                      const created = await onCreateTemplateWithProduct(
                        trimmed,
                        product.productKey,
                      );
                      setTplBusy(false);
                      if (created) {
                        setNewTplName("");
                        setTplMenuOpen(false);
                        setTplNotice(`"${created.name}" oluşturuldu ve eklendi`);
                      }
                    }}
                  >
                    <input
                      type="text"
                      className="text-input"
                      placeholder="+ Yeni şablon oluştur ve ekle"
                      maxLength={48}
                      value={newTplName}
                      onChange={(e) => setNewTplName(e.target.value)}
                    />
                    <button
                      type="submit"
                      className="btn-primary btn-compact"
                      disabled={tplBusy || newTplName.trim().length === 0}
                    >
                      Ekle
                    </button>
                  </form>
                </div>
              )}
            </div>

            {tplNotice && (
              <span className="templates-feedback" role="status" aria-live="polite">
                {tplNotice}
              </span>
            )}
          </div>
        </div>
      </header>

      <section className="detail-section">
        <h3 className="section-title">Market karşılaştırması</h3>
        <div className="offer-table-wrap">
          <table className="offer-table">
            <thead>
              <tr>
                <th>Market</th>
                <th>Şube</th>
                <th className="num">Paket</th>
                <th className="num">Birim</th>
              </tr>
            </thead>
            <tbody>
              {offers.map((offer, idx) => (
                <tr key={offer.storeId} className={idx === 0 ? "is-cheapest" : ""}>
                  <td>
                    <span className={`chain-pill chain-${offer.chain.toLowerCase()}`}>
                      {CHAIN_LABELS[offer.chain]}
                    </span>
                  </td>
                  <td className="branch-cell">{offer.branchName}</td>
                  <td className="num">{formatPriceTry(offer.priceTry)}</td>
                  <td className="num muted">
                    {formatUnitPrice(offer.unitPriceTry, offer.unitPriceBasis) ?? "—"}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </section>

      <section className="detail-section">
        <div className="section-head">
          <h3 className="section-title">30 günlük fiyat geçmişi</h3>
          {history?.changePercent !== null && history?.changePercent !== undefined && (
            <span
              className={`change-pill ${
                history.changePercent > 0
                  ? "is-up"
                  : history.changePercent < 0
                    ? "is-down"
                    : ""
              }`}
            >
              {history.changePercent > 0 ? "+" : ""}
              {history.changePercent.toLocaleString("tr-TR")}%
            </span>
          )}
        </div>

        {historyLoading && !history ? (
          <div className="history-skeleton" aria-busy="true" />
        ) : history && history.points.length === 1 ? (
          <p className="history-single-note">
            İlk fiyat kaydı: <strong>{formatPriceTry(history.points[0].priceTry)}</strong> (
            {formatDateShort(history.points[0].observedAt)}) — fiyat değiştikçe 30 günlük grafik
            oluşacak.
          </p>
        ) : history && history.points.length >= 2 ? (
          <>
            <div className="history-metrics">
              <div className="metric-box">
                <span className="metric-label">En düşük</span>
                <span className="metric-value">
                  {history.min30d !== null ? formatPriceTry(history.min30d) : "—"}
                </span>
              </div>
              <div className="metric-box">
                <span className="metric-label">Ortalama</span>
                <span className="metric-value">
                  {history.avg30d !== null ? formatPriceTry(history.avg30d) : "—"}
                </span>
              </div>
              <div className="metric-box">
                <span className="metric-label">En yüksek</span>
                <span className="metric-value">
                  {history.max30d !== null ? formatPriceTry(history.max30d) : "—"}
                </span>
              </div>
            </div>

            <PriceSparkline points={history.points} />

            <ul className="history-log">
              {[...history.points]
                .reverse()
                .slice(0, 8)
                .map((pt) => (
                  <li key={pt.id} className="history-log-row">
                    <span className={`chain-pill chain-${pt.chain.toLowerCase()}`}>
                      {CHAIN_LABELS[pt.chain]}
                    </span>
                    <span className="history-date">{formatDateShort(pt.observedAt)}</span>
                    <span className="history-price">{formatPriceTry(pt.priceTry)}</span>
                  </li>
                ))}
            </ul>
          </>
        ) : (
          <p className="empty-text">Bu ürün için henüz yeterli zaman serisi kaydı yok.</p>
        )}
      </section>
    </article>
  );
}
