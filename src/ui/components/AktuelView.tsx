import { useEffect, useMemo, useRef, useState } from "react";
import {
  CHAIN_LABELS,
  foldTurkish,
  formatPriceTry,
  formatUnitPrice,
} from "../../core";
import type {
  AktuelDeal,
  AktuelSyncState,
  BasketItemView,
  BasketTemplateView,
  MarketChain,
  UpdateBasketItemInput,
} from "../../core";
import {
  IconAlert,
  IconCheck,
  IconClose,
  IconMinus,
  IconPlus,
  IconRefresh,
  IconSearch,
} from "./Icons";

interface AktuelViewProps {
  deals: AktuelDeal[];
  syncStates: AktuelSyncState[];
  basketItems: BasketItemView[];
  templates: BasketTemplateView[];
  aktuelProductKeyByDealId: Record<string, string>;
  isLoading: boolean;
  isRefreshing: boolean;
  isWebPreview: boolean;
  error: string | null;
  notice: string | null;
  onRefresh: () => Promise<void>;
  onAddToBasket: (dealId: string) => Promise<boolean>;
  onUpdateBasketItem: (input: UpdateBasketItemInput) => Promise<void>;
  onRemoveBasketItem: (itemId: string) => Promise<void>;
  onAddToTemplate: (
    templateId: string,
    dealId: string,
  ) => Promise<BasketTemplateView | null>;
  onRemoveTemplateItem: (templateId: string, productKey: string) => Promise<void>;
}

const ACTIVE_AKTUEL_CHAINS: readonly MarketChain[] = ["BIM", "MIGROS", "SOK"];

const SOURCE_LABELS: Record<string, string> = {
  bim_aktuel: "BİM",
  migros_aktuel: "Migros",
  sok_aktuel: "ŞOK",
};

function formatSyncShort(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) {
    return "";
  }
  return date.toLocaleTimeString("tr-TR", {
    hour: "2-digit",
    minute: "2-digit",
  });
}

function extractConditionNote(badgeLabel: string): string | null {
  const sepIdx = badgeLabel.indexOf("·");
  if (sepIdx === -1) {
    return null;
  }
  const note = badgeLabel.slice(sepIdx + 1).trim();
  return note.length > 0 ? note : null;
}

function buildSyntheticProductKey(deal: AktuelDeal): string {
  const slugRef = foldTurkish(deal.externalRef).trim().replace(/\s+/g, "-");
  return `aktuel:${deal.chain}:${slugRef}`;
}

export function AktuelView({
  deals,
  syncStates,
  basketItems,
  templates,
  aktuelProductKeyByDealId,
  isLoading,
  isRefreshing,
  isWebPreview,
  error,
  notice,
  onRefresh,
  onAddToBasket,
  onUpdateBasketItem,
  onRemoveBasketItem,
  onAddToTemplate,
  onRemoveTemplateItem,
}: AktuelViewProps) {
  const [selectedChain, setSelectedChain] = useState<MarketChain | "ALL">("ALL");
  const [selectedDateLabel, setSelectedDateLabel] = useState<string>("ALL");
  const [searchText, setSearchText] = useState("");
  const [busyDealId, setBusyDealId] = useState<string | null>(null);
  const [openTplMenuDealId, setOpenTplMenuDealId] = useState<string | null>(null);
  const tplMenuWrapRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!openTplMenuDealId) {
      return;
    }
    const handlePointerDown = (e: PointerEvent) => {
      if (
        tplMenuWrapRef.current &&
        !tplMenuWrapRef.current.contains(e.target as Node)
      ) {
        setOpenTplMenuDealId(null);
      }
    };
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setOpenTplMenuDealId(null);
      }
    };
    document.addEventListener("pointerdown", handlePointerDown);
    document.addEventListener("keydown", handleKeyDown);
    return () => {
      document.removeEventListener("pointerdown", handlePointerDown);
      document.removeEventListener("keydown", handleKeyDown);
    };
  }, [openTplMenuDealId]);

  const basketByProductKey = useMemo(() => {
    const map = new Map<string, BasketItemView>();
    for (const entry of basketItems) {
      map.set(entry.product.productKey, entry);
    }
    return map;
  }, [basketItems]);

  const chainCounts = useMemo(() => {
    const counts: Record<MarketChain, number> = {
      A101: 0,
      BIM: 0,
      SOK: 0,
      MIGROS: 0,
    };
    for (const deal of deals) {
      counts[deal.chain] += 1;
    }
    return counts;
  }, [deals]);

  const visibleChains = useMemo(() => {
    const set = new Set<MarketChain>(ACTIVE_AKTUEL_CHAINS);
    for (const deal of deals) {
      set.add(deal.chain);
    }
    return Array.from(set);
  }, [deals]);

  const dateLabels = useMemo(() => {
    const scoped =
      selectedChain === "ALL"
        ? deals
        : deals.filter((d) => d.chain === selectedChain);
    const seen = new Set<string>();
    const list: string[] = [];
    for (const deal of scoped) {
      const lbl = deal.dateLabel.trim();
      if (lbl && !seen.has(lbl)) {
        seen.add(lbl);
        list.push(lbl);
      }
    }
    return list;
  }, [deals, selectedChain]);

  useEffect(() => {
    if (selectedDateLabel !== "ALL" && !dateLabels.includes(selectedDateLabel)) {
      setSelectedDateLabel("ALL");
    }
  }, [dateLabels, selectedDateLabel]);

  const filteredDeals = useMemo(() => {
    const needle = foldTurkish(searchText.trim());
    return deals.filter((deal) => {
      if (selectedChain !== "ALL" && deal.chain !== selectedChain) {
        return false;
      }
      if (selectedDateLabel !== "ALL" && deal.dateLabel.trim() !== selectedDateLabel) {
        return false;
      }
      if (needle.length > 0) {
        const haystack = foldTurkish(
          `${deal.title} ${deal.brand ?? ""} ${deal.badgeLabel} ${deal.dateLabel}`,
        );
        if (!haystack.includes(needle)) {
          return false;
        }
      }
      return true;
    });
  }, [deals, selectedChain, selectedDateLabel, searchText]);

  const syncSummaryLabel = useMemo(() => {
    if (syncStates.length === 0) {
      return null;
    }
    const latest = syncStates.reduce((acc, cur) =>
      cur.lastFetchedAt > acc.lastFetchedAt ? cur : acc,
    );
    const names = syncStates
      .map((s) => SOURCE_LABELS[s.sourceAdapter] ?? s.sourceAdapter)
      .join(" · ");
    const timeStr = formatSyncShort(latest.lastFetchedAt);
    return timeStr ? `${names} · ${timeStr}` : names;
  }, [syncStates]);

  const hasActiveFilters =
    selectedChain !== "ALL" ||
    selectedDateLabel !== "ALL" ||
    searchText.trim().length > 0;

  const findBasketEntryForDeal = (deal: AktuelDeal): BasketItemView | null => {
    const mappedKey = aktuelProductKeyByDealId[deal.id];
    if (mappedKey) {
      const byMapped = basketByProductKey.get(mappedKey);
      if (byMapped) {
        return byMapped;
      }
    }
    const syntheticKey = buildSyntheticProductKey(deal);
    const bySynthetic = basketByProductKey.get(syntheticKey);
    if (bySynthetic) {
      return bySynthetic;
    }
    return (
      basketItems.find(
        (entry) =>
          entry.aktuelBadges.some((badge) => badge.id === deal.id) ||
          entry.product.canonicalName === deal.canonicalName,
      ) ?? null
    );
  };

  const findMatchingTemplatesForDeal = (
    deal: AktuelDeal,
    basketEntry: BasketItemView | null,
  ): Map<string, string> => {
    const matched = new Map<string, string>();
    const candidateKeys = new Set<string>();
    const mappedKey = aktuelProductKeyByDealId[deal.id];
    if (mappedKey) {
      candidateKeys.add(mappedKey);
    }
    if (basketEntry) {
      candidateKeys.add(basketEntry.product.productKey);
    }
    candidateKeys.add(buildSyntheticProductKey(deal));

    for (const tpl of templates) {
      const hit = tpl.items.find(
        (ti) =>
          candidateKeys.has(ti.productKey) ||
          foldTurkish(ti.title) === deal.canonicalName,
      );
      if (hit) {
        matched.set(tpl.id, hit.productKey);
      }
    }
    return matched;
  };

  const handleAddBasketClick = async (dealId: string) => {
    if (busyDealId) {
      return;
    }
    setBusyDealId(dealId);
    await onAddToBasket(dealId);
    setBusyDealId(null);
  };

  const handleStepBasketQty = async (
    dealId: string,
    entry: BasketItemView,
    delta: number,
  ) => {
    if (busyDealId) {
      return;
    }
    setBusyDealId(dealId);
    const nextQty = entry.item.quantity + delta;
    if (nextQty <= 0) {
      await onRemoveBasketItem(entry.item.id);
    } else {
      await onUpdateBasketItem({
        itemId: entry.item.id,
        quantity: Math.min(99, nextQty),
      });
    }
    setBusyDealId(null);
  };

  const handleToggleTemplateItem = async (
    dealId: string,
    templateId: string,
    existingProductKey: string | undefined,
  ) => {
    if (busyDealId) {
      return;
    }
    setBusyDealId(dealId);
    if (existingProductKey) {
      await onRemoveTemplateItem(templateId, existingProductKey);
    } else {
      await onAddToTemplate(templateId, dealId);
    }
    setBusyDealId(null);
  };

  if (isWebPreview) {
    return (
      <main className="workspace-aktuel">
        <div className="aktuel-container">
          <section className="empty-state">
            <h2 className="empty-title">Tauri masaüstü veya Android içinde açın</h2>
            <p className="empty-text">
              BİM, Migros ve ŞOK haftalık aktüel fırsatları yerel SQLite önbelleği üzerinden çalışır.
            </p>
          </section>
        </div>
      </main>
    );
  }

  return (
    <main className="workspace-aktuel" aria-label="Haftalık aktüel fırsatlar">
      <div className="aktuel-container">
        <div className="aktuel-controls">
          <div className="aktuel-controls-top">
            <div className="aktuel-chain-chips" role="tablist" aria-label="Market filtresi">
              <button
                type="button"
                role="tab"
                aria-selected={selectedChain === "ALL"}
                className={`sort-pill ${selectedChain === "ALL" ? "is-active" : ""}`}
                onClick={() => setSelectedChain("ALL")}
              >
                Tümü ({deals.length})
              </button>
              {visibleChains.map((chain) => (
                <button
                  key={chain}
                  type="button"
                  role="tab"
                  aria-selected={selectedChain === chain}
                  className={`sort-pill ${selectedChain === chain ? "is-active" : ""}`}
                  onClick={() => setSelectedChain(chain)}
                >
                  {CHAIN_LABELS[chain]} ({chainCounts[chain]})
                </button>
              ))}
            </div>

            <div className="aktuel-refresh-group">
              {syncSummaryLabel && (
                <span className="aktuel-sync-meta">{syncSummaryLabel}</span>
              )}
              <button
                type="button"
                className="btn-secondary btn-compact"
                disabled={isRefreshing}
                onClick={() => void onRefresh()}
              >
                <span className={isRefreshing ? "is-spinning" : ""} aria-hidden="true">
                  <IconRefresh size={14} />
                </span>
                <span>{isRefreshing ? "Yenileniyor…" : "Yenile"}</span>
              </button>
            </div>
          </div>

          <div className="aktuel-controls-sub">
            <div className="aktuel-filter-input-wrap">
              <IconSearch size={14} />
              <input
                type="text"
                role="searchbox"
                className="aktuel-filter-input"
                placeholder="Fırsatlarda ara (ör. kaşar, yağ, süt)"
                aria-label="Aktüel fırsatları süz"
                value={searchText}
                onChange={(e) => setSearchText(e.target.value)}
              />
              {searchText.length > 0 && (
                <button
                  type="button"
                  className="icon-button aktuel-clear-btn"
                  aria-label="Arama filtresini temizle"
                  onClick={() => setSearchText("")}
                >
                  <IconClose size={13} />
                </button>
              )}
            </div>

            {dateLabels.length >= 2 && (
              <div className="aktuel-date-chips" role="group" aria-label="Tarih ve kampanya filtresi">
                <button
                  type="button"
                  className={`aktuel-date-chip ${selectedDateLabel === "ALL" ? "is-active" : ""}`}
                  onClick={() => setSelectedDateLabel("ALL")}
                >
                  Tüm tarihler
                </button>
                {dateLabels.map((label) => (
                  <button
                    key={label}
                    type="button"
                    className={`aktuel-date-chip ${selectedDateLabel === label ? "is-active" : ""}`}
                    onClick={() => setSelectedDateLabel(label)}
                  >
                    {label}
                  </button>
                ))}
              </div>
            )}
          </div>

          {error && (
            <div className="aktuel-notice is-error" role="alert">
              <IconAlert size={14} />
              <span>{error}</span>
            </div>
          )}
          {!error && notice && (
            <div className="aktuel-notice" role="status" aria-live="polite">
              <span>{notice}</span>
            </div>
          )}
        </div>

        {(isLoading || isRefreshing) && deals.length === 0 ? (
          <div className="aktuel-grid" aria-busy="true" aria-label="Aktüel fırsatlar yükleniyor">
            {Array.from({ length: 6 }).map((_, idx) => (
              <div key={idx} className="aktuel-card is-skeleton">
                <div className="aktuel-card-head">
                  <span className="skeleton-line is-xs" />
                  <span className="skeleton-line is-xs" />
                </div>
                <div className="aktuel-card-body">
                  <div className="skeleton-thumb" />
                  <div className="aktuel-card-copy">
                    <div className="skeleton-line is-long" />
                    <div className="skeleton-line is-short" />
                    <div className="skeleton-price" />
                  </div>
                </div>
              </div>
            ))}
          </div>
        ) : filteredDeals.length === 0 ? (
          <section className="empty-state aktuel-empty">
            {hasActiveFilters ? (
              <>
                <h2 className="empty-title">Eşleşen aktüel fırsat yok</h2>
                <p className="empty-text">
                  Seçili market, tarih veya arama filtresiyle eşleşen ürün bulunamadı.
                </p>
                <div className="empty-actions">
                  <button
                    type="button"
                    className="btn-secondary"
                    onClick={() => {
                      setSelectedChain("ALL");
                      setSelectedDateLabel("ALL");
                      setSearchText("");
                    }}
                  >
                    Filtreleri temizle
                  </button>
                </div>
              </>
            ) : (
              <>
                <h2 className="empty-title">Henüz kayıtlı aktüel fırsat yok</h2>
                <p className="empty-text">
                  BİM, Migros ve ŞOK haftalık kampanyalarını çekmek için yenile butonuna basın.
                </p>
                <div className="empty-actions">
                  <button
                    type="button"
                    className="btn-primary"
                    disabled={isRefreshing}
                    onClick={() => void onRefresh()}
                  >
                    <IconRefresh size={14} />
                    <span>Fırsatları Yükle</span>
                  </button>
                </div>
              </>
            )}
          </section>
        ) : (
          <div className="aktuel-grid" role="list" aria-label="Aktüel fırsat kartları">
            {filteredDeals.map((deal) => {
              const unitLabel = formatUnitPrice(deal.unitPriceTry, deal.unitPriceBasis);
              const conditionNote = extractConditionNote(deal.badgeLabel);
              const isBusyCard = busyDealId === deal.id;
              const isTplOpen = openTplMenuDealId === deal.id;
              const basketEntry = findBasketEntryForDeal(deal);
              const matchingTemplates = findMatchingTemplatesForDeal(deal, basketEntry);
              const inTemplatesCount = matchingTemplates.size;

              return (
                <article key={deal.id} className="aktuel-card" role="listitem">
                  <div className="aktuel-card-head">
                    <span className={`chain-badge chain-${deal.chain.toLowerCase()}`}>
                      {CHAIN_LABELS[deal.chain]}
                    </span>
                    <span className="aktuel-card-date">{deal.dateLabel}</span>
                  </div>

                  <div className="aktuel-card-body">
                    <div className="aktuel-card-thumb">
                      {deal.imageUrl ? (
                        <img
                          src={deal.imageUrl}
                          alt={deal.title}
                          loading="lazy"
                          referrerPolicy="no-referrer"
                        />
                      ) : (
                        <span className="product-monogram" aria-hidden="true">
                          {(deal.brand ?? deal.title).slice(0, 2).toUpperCase()}
                        </span>
                      )}
                    </div>

                    <div className="aktuel-card-copy">
                      <h3 className="aktuel-card-title">{deal.title}</h3>
                      {deal.brand && (
                        <span className="aktuel-card-brand">{deal.brand}</span>
                      )}
                      <div className="aktuel-card-pricing">
                        <span className="aktuel-card-price">
                          {formatPriceTry(deal.promoPriceTry)}
                        </span>
                        {unitLabel && (
                          <span className="aktuel-card-unit">{unitLabel}</span>
                        )}
                      </div>
                      {conditionNote && (
                        <span className="aktuel-card-condition">{conditionNote}</span>
                      )}
                    </div>
                  </div>

                  <div className="aktuel-card-actions">
                    {basketEntry ? (
                      <div className="aktuel-in-basket-control">
                        <span className="aktuel-in-basket-pill">
                          <IconCheck size={12} />
                          <span>Defterde</span>
                        </span>
                        <div className="qty-stepper" role="group" aria-label="Defter adedi">
                          <button
                            type="button"
                            className="stepper-btn"
                            aria-label="Adet azalt"
                            disabled={isBusyCard}
                            onClick={() =>
                              void handleStepBasketQty(deal.id, basketEntry, -1)
                            }
                          >
                            <IconMinus size={12} />
                          </button>
                          <span className="stepper-value">
                            {basketEntry.item.quantity}
                          </span>
                          <button
                            type="button"
                            className="stepper-btn"
                            aria-label="Adet artır"
                            disabled={isBusyCard || basketEntry.item.quantity >= 99}
                            onClick={() =>
                              void handleStepBasketQty(deal.id, basketEntry, 1)
                            }
                          >
                            <IconPlus size={12} />
                          </button>
                        </div>
                      </div>
                    ) : (
                      <button
                        type="button"
                        className="btn-primary btn-compact aktuel-add-btn"
                        disabled={isBusyCard}
                        onClick={() => void handleAddBasketClick(deal.id)}
                      >
                        <IconPlus size={13} />
                        <span>Deftere Ekle</span>
                      </button>
                    )}

                    {templates.length > 0 && (
                      <div
                        className="template-add-control"
                        ref={isTplOpen ? tplMenuWrapRef : undefined}
                      >
                        <button
                          type="button"
                          className={`btn-secondary btn-compact aktuel-tpl-btn ${
                            inTemplatesCount > 0 ? "is-in-template" : ""
                          }`}
                          aria-expanded={isTplOpen}
                          disabled={isBusyCard}
                          onClick={() =>
                            setOpenTplMenuDealId((prev) =>
                              prev === deal.id ? null : deal.id,
                            )
                          }
                        >
                          {inTemplatesCount > 0 ? (
                            <>
                              <IconCheck size={12} />
                              <span>Şablonda ({inTemplatesCount}) ▾</span>
                            </>
                          ) : (
                            <span>Şablona Ekle ▾</span>
                          )}
                        </button>

                        {isTplOpen && (
                          <div
                            className="template-add-menu aktuel-tpl-menu"
                            role="menu"
                            aria-label="Şablona ekle veya çıkar"
                          >
                            <div className="template-add-list">
                              {templates.map((tpl) => {
                                const existingKey = matchingTemplates.get(tpl.id);
                                const isInTpl = existingKey !== undefined;
                                return (
                                  <button
                                    key={tpl.id}
                                    type="button"
                                    role="menuitemcheckbox"
                                    aria-checked={isInTpl}
                                    className={`template-add-option ${
                                      isInTpl ? "is-selected" : ""
                                    }`}
                                    disabled={isBusyCard}
                                    onClick={() =>
                                      void handleToggleTemplateItem(
                                        deal.id,
                                        tpl.id,
                                        existingKey,
                                      )
                                    }
                                  >
                                    <span className="aktuel-tpl-option-label">
                                      {isInTpl && (
                                        <span className="aktuel-tpl-check" aria-hidden="true">
                                          <IconCheck size={13} />
                                        </span>
                                      )}
                                      <span>{tpl.name}</span>
                                    </span>
                                    <span className="offer-count">{tpl.items.length}</span>
                                  </button>
                                );
                              })}
                            </div>
                          </div>
                        )}
                      </div>
                    )}
                  </div>
                </article>
              );
            })}
          </div>
        )}
      </div>
    </main>
  );
}
