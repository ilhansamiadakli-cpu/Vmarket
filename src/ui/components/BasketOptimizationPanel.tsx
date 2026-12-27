import { Fragment, useEffect, useState } from "react";
import { CHAIN_LABELS, formatPriceTry, formatUnitPrice } from "../../core";
import type {
  BasketOptimizationResult,
  BasketPlan,
  OptimizerSettings,
  OptimizerSettingsInput,
} from "../../core";
import { IconAlert } from "./Icons";

interface BasketOptimizationPanelProps {
  optimization: BasketOptimizationResult | null;
  settings: OptimizerSettings;
  isOptimizing: boolean;
  hasActiveProfile: boolean;
  onSaveSettings: (input: OptimizerSettingsInput) => Promise<void>;
}

function formatQty(unitType: string, qty: number | null): string | null {
  if (qty === null || !Number.isFinite(qty) || qty <= 0) {
    return null;
  }
  if (unitType === "GRAM") {
    return qty >= 1000 && qty % 1000 === 0 ? `${qty / 1000} kg` : `${qty} g`;
  }
  if (unitType === "MILLILITER") {
    return qty >= 1000 && qty % 1000 === 0 ? `${qty / 1000} L` : `${qty} ml`;
  }
  if (unitType === "PIECE") {
    return `${qty} adet`;
  }
  return null;
}

function formatDiffLabel(diffTry: number | null, basis: string | null): string | null {
  if (diffTry === null || basis === null) {
    return null;
  }
  const suffix = basis === "KG" ? "kg" : basis === "L" ? "L" : "adet";
  const sign = diffTry > 0 ? "+" : "";
  return `${sign}${diffTry.toLocaleString("tr-TR", {
    minimumFractionDigits: 2,
    maximumFractionDigits: 2,
  })} ₺/${suffix}`;
}

function PlanBreakdown({ plan }: { plan: BasketPlan }) {
  return (
    <div className="plan-breakdowns">
      {plan.breakdowns.map((bd) => {
        const lines = plan.assignments.filter((a) => a.chain === bd.chain);
        return (
          <div key={bd.chain} className="store-plan-card">
            <div className="store-plan-head">
              <div className="store-plan-title">
                <span className={`chain-pill chain-${bd.chain.toLowerCase()}`}>
                  {CHAIN_LABELS[bd.chain]}
                </span>
                {bd.branchName && (
                  <span className="store-branch-name">{bd.branchName}</span>
                )}
              </div>
              <div className="store-plan-totals">
                <span className="pack-price">{formatPriceTry(bd.subtotalTry)}</span>
                <span className="offer-count">
                  {bd.itemCount} kalem
                  {bd.uncheckedItemCount < bd.itemCount
                    ? ` · Kalan ${formatPriceTry(bd.uncheckedSubtotalTry)}`
                    : ""}
                </span>
              </div>
            </div>

            <ul className="plan-line-list">
              {lines.map((line) => {
                const diffLabel = line.isSubstitute
                  ? formatDiffLabel(line.unitPriceDiffTry, line.unitPriceBasis)
                  : null;
                const reqQty = formatQty(line.requestedUnitType, line.requestedNetQuantity);
                const matchQty = formatQty(line.matchedUnitType, line.matchedNetQuantity);
                const unitLabel = formatUnitPrice(line.unitPriceTry, line.unitPriceBasis);

                return (
                  <li
                    key={line.basketItemId}
                    className={`plan-line-row ${line.isChecked ? "is-checked" : ""}`}
                  >
                    <div className="plan-line-copy">
                      <div className="plan-line-title">
                        <span>
                          {line.quantity > 1 ? `${line.quantity}× ` : ""}
                          {line.matchedTitle}
                        </span>
                        {line.isSubstitute && (
                          <span className="substitute-badge">Muadil</span>
                        )}
                      </div>
                      {line.isSubstitute && (
                        <div className="substitute-detail">
                          İstenen: {line.requestedTitle}
                          {reqQty && matchQty && reqQty !== matchQty
                            ? ` (${reqQty} → ${matchQty})`
                            : ""}
                          {diffLabel ? ` · ${diffLabel}` : ""}
                        </div>
                      )}
                    </div>
                    <div className="plan-line-price">
                      <span>{formatPriceTry(line.lineTotalTry)}</span>
                      {unitLabel && <span className="offer-count">{unitLabel}</span>}
                    </div>
                  </li>
                );
              })}
            </ul>
          </div>
        );
      })}
    </div>
  );
}

export function BasketOptimizationPanel({
  optimization,
  settings,
  isOptimizing,
  hasActiveProfile,
  onSaveSettings,
}: BasketOptimizationPanelProps) {
  const [maxStores, setMaxStores] = useState(String(settings.maxStores));
  const [minSavings, setMinSavings] = useState(String(settings.minSavingsTry));
  const [saving, setSaving] = useState(false);
  const [expandedChain, setExpandedChain] = useState<string | null>(null);

  useEffect(() => {
    setMaxStores(String(settings.maxStores));
    setMinSavings(String(settings.minSavingsTry));
  }, [settings.maxStores, settings.minSavingsTry]);

  const handleSave = async (e: React.FormEvent) => {
    e.preventDefault();
    const parsedMax = Number.parseInt(maxStores, 10);
    const parsedMin = Number.parseFloat(minSavings.replace(",", "."));
    setSaving(true);
    await onSaveSettings({
      maxStores: Number.isFinite(parsedMax) ? Math.min(4, Math.max(1, parsedMax)) : 2,
      minSavingsTry: Number.isFinite(parsedMin) ? Math.max(0, parsedMin) : 50,
    });
    setSaving(false);
  };

  if (!hasActiveProfile) {
    return (
      <section className="detail-empty" aria-label="Konum gerekli">
        <h2 className="empty-title">Önce bir konum profili seçin</h2>
        <p className="empty-text">
          Sepet optimizasyonu aktif konum profilindeki şubelere göre hesaplanır.
        </p>
      </section>
    );
  }

  const activePlan =
    optimization?.recommendedMode === "SPLIT"
      ? (optimization.bestSplitPlan ?? optimization.bestSingleStore)
      : (optimization?.bestSingleStore ?? optimization?.bestSplitPlan ?? null);

  return (
    <div className="detail-panel" aria-label="Sepet optimizasyon özeti">
      {isOptimizing && !optimization ? (
        <div className="history-skeleton" aria-busy="true" />
      ) : optimization ? (
        <>
          <section
            className={`opt-summary-card ${
              optimization.recommendedMode === "SPLIT" ? "is-split" : "is-single"
            }`}
          >
            <div className="opt-summary-head">
              <span className="opt-mode-tag">
                {optimization.recommendedMode === "SPLIT"
                  ? "Bölünmüş sepet önerisi"
                  : "Tek market önerisi"}
              </span>
              {activePlan && (
                <span className="offer-count">
                  {activePlan.coveredCount}/{activePlan.totalItems} ürün
                  {activePlan.substituteCount > 0
                    ? ` · ${activePlan.substituteCount} muadil`
                    : ""}
                </span>
              )}
            </div>
            <h2 className="opt-summary-title">{optimization.recommendationSummary}</h2>
            <p className="opt-summary-reason">{optimization.recommendationReason}</p>

            {activePlan && (
              <div className="opt-metrics-row">
                <div className="metric-box">
                  <span className="metric-label">Toplam sepet</span>
                  <span className="metric-value">
                    {formatPriceTry(activePlan.totalTry)}
                  </span>
                </div>
                <div className="metric-box">
                  <span className="metric-label">Kalan tutar</span>
                  <span className="metric-value">
                    {formatPriceTry(activePlan.uncheckedTotalTry)}
                  </span>
                </div>
                <div className="metric-box">
                  <span className="metric-label">
                    {optimization.recommendedMode === "SPLIT"
                      ? "Tasarruf"
                      : "Bölersen kazanç"}
                  </span>
                  <span className="metric-value">
                    {optimization.savingsTry > 0
                      ? formatPriceTry(optimization.savingsTry)
                      : "—"}
                  </span>
                </div>
              </div>
            )}
          </section>

          {optimization.warnings.length > 0 && (
            <section className="opt-warning-box" role="status">
              <IconAlert size={15} />
              <div className="opt-warning-copy">
                {optimization.warnings.map((w, idx) => (
                  <div key={`${w.code}-${idx}`} className="opt-warning-line">
                    <span className="error-code-tag">{w.code}</span>
                    <span>{w.message}</span>
                  </div>
                ))}
              </div>
            </section>
          )}

          {activePlan && <PlanBreakdown plan={activePlan} />}

          {activePlan && activePlan.missingItems.length > 0 && (
            <section className="detail-section">
              <h3 className="section-title">
                Eksik ürünler ({activePlan.missingItems.length})
              </h3>
              <ul className="missing-list">
                {activePlan.missingItems.map((m) => (
                  <li key={m.basketItemId} className="missing-row">
                    <span className="missing-title">
                      {m.quantity > 1 ? `${m.quantity}× ` : ""}
                      {m.title}
                    </span>
                    <span className="offer-count">{m.reason}</span>
                  </li>
                ))}
              </ul>
            </section>
          )}

          {optimization.singleStorePlans.length > 1 && (
            <section className="detail-section">
              <h3 className="section-title">Tek market kıyası</h3>
              <div className="offer-table-wrap">
                <table className="offer-table">
                  <thead>
                    <tr>
                      <th>Market</th>
                      <th className="num">Kapsam</th>
                      <th className="num">Muadil</th>
                      <th className="num">Toplam</th>
                    </tr>
                  </thead>
                  <tbody>
                    {optimization.singleStorePlans.map((pl, idx) => {
                      const chain = pl.chains[0];
                      const rowKey = chain ?? String(idx);
                      const missingCount = Math.max(0, pl.totalItems - pl.coveredCount);
                      const isPartial = pl.coveredCount < pl.totalItems;
                      const substitutes = pl.assignments.filter((a) => a.isSubstitute);
                      const isExpandable =
                        pl.substituteCount > 0 || pl.missingItems.length > 0;
                      const isExpanded = isExpandable && expandedChain === rowKey;

                      return (
                        <Fragment key={rowKey}>
                          <tr
                            className={`${idx === 0 ? "is-cheapest" : ""} ${
                              isExpandable ? "is-expandable" : ""
                            } ${isExpanded ? "is-expanded" : ""}`}
                            onClick={
                              isExpandable
                                ? () =>
                                    setExpandedChain((prev) =>
                                      prev === rowKey ? null : rowKey,
                                    )
                                : undefined
                            }
                          >
                            <td>
                              {isExpandable ? (
                                <button
                                  type="button"
                                  className="table-expand-trigger"
                                  aria-expanded={isExpanded}
                                  onClick={(e) => {
                                    e.stopPropagation();
                                    setExpandedChain((prev) =>
                                      prev === rowKey ? null : rowKey,
                                    );
                                  }}
                                >
                                  {chain && (
                                    <span
                                      className={`chain-pill chain-${chain.toLowerCase()}`}
                                    >
                                      {CHAIN_LABELS[chain]}
                                    </span>
                                  )}
                                  <span className="expand-chevron" aria-hidden="true">
                                    {isExpanded ? "▾" : "▸"}
                                  </span>
                                </button>
                              ) : (
                                chain && (
                                  <span
                                    className={`chain-pill chain-${chain.toLowerCase()}`}
                                  >
                                    {CHAIN_LABELS[chain]}
                                  </span>
                                )
                              )}
                            </td>
                            <td className="num">
                              {isPartial ? (
                                <span className="coverage-partial">
                                  {pl.coveredCount}/{pl.totalItems} ({missingCount} eksik)
                                </span>
                              ) : (
                                `${pl.coveredCount}/${pl.totalItems}`
                              )}
                            </td>
                            <td className="num muted">{pl.substituteCount}</td>
                            <td
                              className={`num ${isPartial ? "muted" : ""}`}
                              title={isPartial ? "Eksik ürünler dahil değil" : undefined}
                            >
                              {formatPriceTry(pl.totalTry)}
                            </td>
                          </tr>
                          {isExpanded && (
                            <tr className="single-plan-detail-row">
                              <td colSpan={4}>
                                <div className="single-plan-detail">
                                  {substitutes.length > 0 && (
                                    <div className="single-detail-block">
                                      <span className="single-detail-heading">
                                        Muadil eşleşmeler ({substitutes.length})
                                      </span>
                                      <ul className="single-detail-list">
                                        {substitutes.map((line) => {
                                          const reqQty = formatQty(
                                            line.requestedUnitType,
                                            line.requestedNetQuantity,
                                          );
                                          const matchQty = formatQty(
                                            line.matchedUnitType,
                                            line.matchedNetQuantity,
                                          );
                                          const diffLabel = formatDiffLabel(
                                            line.unitPriceDiffTry,
                                            line.unitPriceBasis,
                                          );
                                          return (
                                            <li
                                              key={line.basketItemId}
                                              className="single-detail-item"
                                            >
                                              <span>
                                                {line.requestedTitle} →{" "}
                                                <strong>{line.matchedTitle}</strong>
                                                {reqQty && matchQty && reqQty !== matchQty
                                                  ? ` (${reqQty} → ${matchQty})`
                                                  : ""}
                                                {diffLabel ? ` · ${diffLabel}` : ""}
                                              </span>
                                            </li>
                                          );
                                        })}
                                      </ul>
                                    </div>
                                  )}
                                  {pl.missingItems.length > 0 && (
                                    <div className="single-detail-block">
                                      <span className="single-detail-heading">
                                        Eksik ürünler ({pl.missingItems.length})
                                      </span>
                                      <ul className="single-detail-list">
                                        {pl.missingItems.map((m) => (
                                          <li
                                            key={m.basketItemId}
                                            className="single-detail-item"
                                          >
                                            <span>
                                              {m.quantity > 1 ? `${m.quantity}× ` : ""}
                                              {m.title}
                                            </span>
                                            <span className="offer-count">{m.reason}</span>
                                          </li>
                                        ))}
                                      </ul>
                                    </div>
                                  )}
                                </div>
                              </td>
                            </tr>
                          )}
                        </Fragment>
                      );
                    })}
                  </tbody>
                </table>
              </div>
            </section>
          )}
        </>
      ) : (
        <section className="detail-empty">
          <p className="empty-text">
            Optimizasyon sonucunu görmek için sepetinize ürün ekleyin.
          </p>
        </section>
      )}

      <form className="opt-settings-card" onSubmit={(e) => void handleSave(e)}>
        <h3 className="section-title">Optimizasyon eşikleri</h3>
        <div className="opt-settings-row">
          <label className="field-group">
            <span className="field-label">Maks. market</span>
            <select
              className="text-input"
              value={maxStores}
              onChange={(e) => setMaxStores(e.target.value)}
            >
              <option value="1">1 market</option>
              <option value="2">2 market</option>
              <option value="3">3 market</option>
              <option value="4">4 market</option>
            </select>
          </label>
          <label className="field-group">
            <span className="field-label">Min. tasarruf (₺)</span>
            <input
              type="number"
              min="0"
              step="5"
              className="text-input"
              value={minSavings}
              onChange={(e) => setMinSavings(e.target.value)}
            />
          </label>
          <button
            type="submit"
            className="btn-secondary"
            disabled={saving}
          >
            {saving ? "Kaydediliyor" : "Uygula"}
          </button>
        </div>
      </form>
    </div>
  );
}
