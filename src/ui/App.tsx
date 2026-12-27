import { useEffect, useMemo, useRef, useState } from "react";
import {
  formatBasketShareText,
  isTauriRuntime,
  MarketRadarStore,
  sortProducts,
  tauriApi,
} from "../core";
import type { ActiveTab, MarketRadarState } from "../core";
import { AktuelView } from "./components/AktuelView";
import { BasketOptimizationPanel } from "./components/BasketOptimizationPanel";
import { BasketTemplatesBar } from "./components/BasketTemplatesBar";
import { BasketView } from "./components/BasketView";
import {
  IconBasket,
  IconClose,
  IconMoon,
  IconRefresh,
  IconSearch,
  IconSun,
  IconTag,
} from "./components/Icons";
import { LocationSwitcher } from "./components/LocationSwitcher";
import { ProductDetailPanel } from "./components/ProductDetailPanel";
import { ProductList } from "./components/ProductList";
import { SortBar } from "./components/SortBar";
import { StatusBanner } from "./components/StatusBanner";
import { SyncPopover } from "./components/SyncPopover";
import { TopQueriesGrid } from "./components/TopQueriesGrid";
import "./App.css";

type ThemeMode = "light" | "dark";
const THEME_STORAGE_KEY = "vmarket-theme";

function detectInitialTheme(): ThemeMode {
  if (typeof window !== "undefined") {
    try {
      const saved = window.localStorage.getItem(THEME_STORAGE_KEY);
      if (saved === "light" || saved === "dark") {
        return saved;
      }
    } catch {
      // Depolama erisilemiyorsa sistem temasini kullan.
    }
    if (window.matchMedia("(prefers-color-scheme: dark)").matches) {
      return "dark";
    }
  }
  return "light";
}

export function App() {
  const [theme, setTheme] = useState<ThemeMode>(detectInitialTheme);
  const [mobileDetailOpen, setMobileDetailOpen] = useState(false);
  const [basketMobileView, setBasketMobileView] = useState<"list" | "summary">("list");
  const searchInputRef = useRef<HTMLInputElement | null>(null);

  const store = useMemo(
    () =>
      new MarketRadarStore(tauriApi, {
        isWebPreview: !isTauriRuntime(),
      }),
    [],
  );

  const [state, setState] = useState<MarketRadarState>(() => store.getState());

  useEffect(() => {
    document.documentElement.setAttribute("data-theme", theme);
    try {
      window.localStorage.setItem(THEME_STORAGE_KEY, theme);
    } catch {
      // Sessizce atla.
    }
  }, [theme]);

  useEffect(() => {
    const unsubscribe = store.subscribe(setState);
    void store.bootstrap();
    return unsubscribe;
  }, [store]);

  const sortedProducts = useMemo(
    () => sortProducts(state.products, state.sortMode),
    [state.products, state.sortMode],
  );

  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      const isInputFocused =
        target?.tagName === "INPUT" ||
        target?.tagName === "TEXTAREA" ||
        target?.tagName === "SELECT";

      if ((e.metaKey || e.ctrlKey) && e.key === "1") {
        e.preventDefault();
        store.setActiveTab("search");
        setMobileDetailOpen(false);
        return;
      }
      if ((e.metaKey || e.ctrlKey) && e.key === "2") {
        e.preventDefault();
        store.setActiveTab("basket");
        setMobileDetailOpen(false);
        return;
      }
      if ((e.metaKey || e.ctrlKey) && e.key === "3") {
        e.preventDefault();
        store.setActiveTab("aktuel");
        setMobileDetailOpen(false);
        return;
      }

      if (e.key === "/" && !isInputFocused) {
        e.preventDefault();
        if (state.activeTab !== "search") {
          store.setActiveTab("search");
        }
        requestAnimationFrame(() => searchInputRef.current?.focus());
      } else if (e.key === "Escape") {
        if (state.activeTab === "search" && state.query.length > 0 && isInputFocused) {
          store.clearSearch();
          setMobileDetailOpen(false);
        }
        searchInputRef.current?.blur();
      } else if (
        !isInputFocused &&
        state.activeTab === "search" &&
        sortedProducts.length > 0 &&
        (e.key === "ArrowDown" || e.key === "ArrowUp")
      ) {
        e.preventDefault();
        const curIdx = sortedProducts.findIndex(
          (p) => p.product.productKey === state.selectedProductKey,
        );
        const nextIdx =
          e.key === "ArrowDown"
            ? Math.min(sortedProducts.length - 1, curIdx + 1)
            : Math.max(0, curIdx <= 0 ? 0 : curIdx - 1);
        const nextKey = sortedProducts[nextIdx]?.product.productKey;
        if (nextKey && nextKey !== state.selectedProductKey) {
          void store.selectProduct(nextKey);
          requestAnimationFrame(() => {
            const node = document.querySelector(`[data-product-key="${CSS.escape(nextKey)}"]`);
            node?.scrollIntoView({ block: "nearest" });
          });
        }
      }
    };

    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [state.activeTab, state.query, state.selectedProductKey, sortedProducts, store]);

  const basketQtyByKey = useMemo(() => {
    const map = new Map<string, number>();
    for (const entry of state.basketItems) {
      map.set(entry.product.productKey, entry.item.quantity);
    }
    return map;
  }, [state.basketItems]);

  const selectedItem = useMemo(
    () =>
      sortedProducts.find((p) => p.product.productKey === state.selectedProductKey) ??
      null,
    [sortedProducts, state.selectedProductKey],
  );

  const selectedBasketEntry = useMemo(
    () =>
      selectedItem
        ? (state.basketItems.find(
            (b) => b.product.productKey === selectedItem.product.productKey,
          ) ?? null)
        : null,
    [selectedItem, state.basketItems],
  );

  const basketShareText = useMemo(
    () =>
      formatBasketShareText({
        items: state.basketItems,
        optimization: state.optimization,
        activeProfile: state.activeProfile,
      }),
    [state.basketItems, state.optimization, state.activeProfile],
  );

  const hasSearched = state.query.trim().length >= 2;
  const isBusy =
    state.isSearching ||
    state.isBootstrapping ||
    state.isOptimizing ||
    state.isRefreshingBasket ||
    state.isRefreshingAktuel ||
    state.isLoadingAktuel ||
    state.isSyncing;

  const basketCount = state.basketItems.length;
  const aktuelCount = state.aktuelDeals.length;

  const handleSelectProduct = (productKey: string) => {
    void store.selectProduct(productKey);
    setMobileDetailOpen(true);
  };

  const handleSelectTopQuery = (q: string) => {
    store.setActiveTab("search");
    void store.searchNow(q, false);
    setMobileDetailOpen(false);
  };

  const handleSearchSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    store.setActiveTab("search");
    void store.searchNow(state.query, false);
    setMobileDetailOpen(false);
  };

  const handleSwitchTab = (tab: ActiveTab) => {
    store.setActiveTab(tab);
    setMobileDetailOpen(false);
  };

  return (
    <div className="app-shell">
      <div
        className={`top-progress ${isBusy ? "is-active" : ""}`}
        aria-hidden="true"
      />

      <header className="app-header">
        <div className="brand-group">
          <h1 className="brand-title">Vmarket</h1>
          {state.isWebPreview && (
            <span className="cache-meta">Tarayıcı önizlemesi</span>
          )}
          {!state.isWebPreview &&
            state.activeTab === "search" &&
            state.fromCache &&
            hasSearched && (
              <span className="cache-meta">
                {state.isStale ? "Eski önbellek" : "Önbellek"}
              </span>
            )}
        </div>

        <nav className="desktop-nav" aria-label="Ana görünüm">
          <button
            type="button"
            className={`nav-tab ${state.activeTab === "search" ? "is-active" : ""}`}
            aria-current={state.activeTab === "search" ? "page" : undefined}
            onClick={() => handleSwitchTab("search")}
          >
            <IconSearch size={14} />
            <span>Arama</span>
          </button>
          <button
            type="button"
            className={`nav-tab ${state.activeTab === "basket" ? "is-active" : ""}`}
            aria-current={state.activeTab === "basket" ? "page" : undefined}
            onClick={() => handleSwitchTab("basket")}
          >
            <IconBasket size={14} />
            <span>Market Defteri</span>
            {basketCount > 0 && <span className="nav-count">{basketCount}</span>}
          </button>
          <button
            type="button"
            className={`nav-tab ${state.activeTab === "aktuel" ? "is-active" : ""}`}
            aria-current={state.activeTab === "aktuel" ? "page" : undefined}
            onClick={() => handleSwitchTab("aktuel")}
          >
            <IconTag size={14} />
            <span>Aktüel</span>
            {aktuelCount > 0 && <span className="nav-count">{aktuelCount}</span>}
          </button>
        </nav>

        <div className="header-actions">
          <LocationSwitcher
            profiles={state.profiles}
            activeProfile={state.activeProfile}
            disabled={state.isWebPreview}
            onSelect={(id) => store.selectProfile(id)}
            onSave={(input) => store.saveProfile(input)}
            onDelete={(id) => store.deleteProfile(id)}
          />
          <SyncPopover
            status={state.syncStatus}
            isSyncing={state.isSyncing}
            notice={state.syncNotice}
            disabled={state.isWebPreview}
            backupSnapshots={state.backupSnapshots}
            backupSettings={state.backupSettings}
            onSave={(input) => store.saveSyncConfig(input)}
            onSyncNow={() => store.triggerSync(false)}
            onCreateSnapshot={() => store.createBackupSnapshot()}
            onRestoreSnapshot={(snapshotId) => store.restoreBackupSnapshot(snapshotId)}
            onDeleteSnapshot={(snapshotId) => store.deleteBackupSnapshot(snapshotId)}
            onToggleAutoBackup={(enabled) => store.setAutoBackupEnabled(enabled)}
            onExportBackup={() => store.exportBackupJson()}
            onImportBackup={(jsonStr) => store.importBackupJson(jsonStr)}
          />
          <button
            type="button"
            className="icon-button"
            aria-label={theme === "dark" ? "Açık temaya geç" : "Koyu temaya geç"}
            onClick={() => setTheme((prev) => (prev === "dark" ? "light" : "dark"))}
          >
            {theme === "dark" ? <IconSun size={16} /> : <IconMoon size={16} />}
          </button>
        </div>
      </header>

      {state.errorBanner && (
        <StatusBanner
          code={state.errorBanner.code}
          message={state.errorBanner.message}
          retryable={state.errorBanner.retryable}
          onRetry={() => void store.retrySearch()}
        />
      )}

      {state.activeTab === "search" ? (
        <main
          className={`workspace ${mobileDetailOpen && selectedItem ? "has-mobile-detail" : ""}`}
        >
          <section className="left-pane" aria-label="Arama ve ürün listesi">
            <form className="search-bar-wrap" onSubmit={handleSearchSubmit}>
              <div className="search-bar">
                <IconSearch size={16} />
                <input
                  ref={searchInputRef}
                  type="text"
                  role="searchbox"
                  inputMode="search"
                  enterKeyHint="search"
                  autoComplete="off"
                  spellCheck={false}
                  className="search-input"
                  placeholder="Ürün ara (ör. kaşar peyniri)"
                  aria-label="Ürün ara"
                  value={state.query}
                  onChange={(e) => store.setQuery(e.target.value)}
                  disabled={state.isWebPreview}
                />
                {state.query.length > 0 ? (
                  <>
                    <button
                      type="button"
                      className="icon-button"
                      aria-label="Fiyatları yenile"
                      onClick={() => void store.searchNow(state.query, true)}
                      disabled={state.isSearching}
                    >
                      <IconRefresh size={14} />
                    </button>
                    <button
                      type="button"
                      className="icon-button"
                      aria-label="Aramayı temizle"
                      onClick={() => {
                        store.clearSearch();
                        setMobileDetailOpen(false);
                      }}
                    >
                      <IconClose size={15} />
                    </button>
                  </>
                ) : (
                  <span className="kbd-hint" aria-hidden="true">
                    /
                  </span>
                )}
              </div>
            </form>

            <div className="left-content">
              {state.isWebPreview ? (
                <section className="empty-state">
                  <h2 className="empty-title">Tauri masaüstü veya Android içinde açın</h2>
                  <p className="empty-text">
                    Canlı market araması ve yerel SQLite önbelleği Tauri çekirdeği üzerinden çalışır.
                  </p>
                </section>
              ) : hasSearched ? (
                <>
                  {sortedProducts.length > 0 && (
                    <SortBar
                      mode={state.sortMode}
                      count={sortedProducts.length}
                      onChange={(mode) => store.setSortMode(mode)}
                    />
                  )}
                  <ProductList
                    products={sortedProducts}
                    selectedProductKey={state.selectedProductKey}
                    basketQtyByKey={basketQtyByKey}
                    isLoading={state.isSearching}
                    hasSearched={hasSearched}
                    onSelect={handleSelectProduct}
                    onAddToBasket={(key) => void store.addToBasket(key, 1)}
                    onDecrementBasket={(key) => void store.decrementBasketProduct(key)}
                  />
                </>
              ) : (
                <TopQueriesGrid
                  items={state.topQueries}
                  hasActiveProfile={state.activeProfile !== null}
                  onSelectQuery={handleSelectTopQuery}
                />
              )}
            </div>
          </section>

          <section className="right-pane" aria-label="Seçili ürün detayı">
            <ProductDetailPanel
              item={selectedItem}
              history={state.selectedHistory}
              historyLoading={state.historyLoading}
              basketEntry={selectedBasketEntry}
              templates={state.templates}
              onAddToBasket={(key) => void store.addToBasket(key, 1)}
              onUpdateBasketItem={(input) => void store.updateBasketItem(input)}
              onRemoveBasketItem={(id) => void store.removeBasketItem(id)}
              onAddToTemplate={(templateId, productKey) =>
                store.addTemplateItem(templateId, productKey)
              }
              onCreateTemplateWithProduct={async (name, productKey) => {
                const created = await store.saveBasketAsTemplate(name, []);
                if (!created) {
                  return null;
                }
                return store.addTemplateItem(created.id, productKey);
              }}
              onBackMobile={() => setMobileDetailOpen(false)}
            />
          </section>
        </main>
      ) : state.activeTab === "basket" ? (
        <main className={`workspace workspace-basket mobile-view-${basketMobileView}`}>
          <div className="mobile-basket-toggle" role="tablist" aria-label="Market Defteri görünümü">
            <button
              type="button"
              role="tab"
              aria-selected={basketMobileView === "list"}
              className={`mobile-segment-btn ${basketMobileView === "list" ? "is-active" : ""}`}
              onClick={() => setBasketMobileView("list")}
            >
              Liste{basketCount > 0 ? ` (${basketCount})` : ""}
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={basketMobileView === "summary"}
              className={`mobile-segment-btn ${basketMobileView === "summary" ? "is-active" : ""}`}
              onClick={() => setBasketMobileView("summary")}
            >
              Özet
            </button>
          </div>

          <section className="left-pane basket-left-pane" aria-label="Alışveriş listesi">
            <div className="left-content">
              <BasketTemplatesBar
                templates={state.templates}
                basketItems={state.basketItems}
                onSaveTemplate={(name, productKeys) =>
                  store.saveBasketAsTemplate(name, productKeys)
                }
                onApplyTemplate={(templateId, productKeys) =>
                  store.applyBasketTemplate(templateId, productKeys)
                }
                onRemoveTemplateItem={(templateId, productKey) =>
                  store.removeTemplateItem(templateId, productKey)
                }
                onDeleteTemplate={(templateId) => store.deleteBasketTemplate(templateId)}
              />
              <BasketView
                items={state.basketItems}
                isRefreshing={state.isRefreshingBasket}
                shareText={basketShareText}
                onUpdate={(input) => store.updateBasketItem(input)}
                onRemove={(id) => store.removeBasketItem(id)}
                onClearChecked={() => store.clearCheckedBasketItems()}
                onRefreshPrices={() => store.refreshBasketPrices(true)}
                onGoSearch={() => handleSwitchTab("search")}
              />
            </div>
          </section>

          <section className="right-pane basket-right-pane" aria-label="Sepet optimizasyonu">
            <BasketOptimizationPanel
              optimization={state.optimization}
              settings={state.optimizerSettings}
              isOptimizing={state.isOptimizing}
              hasActiveProfile={state.activeProfile !== null}
              onSaveSettings={(input) => store.saveOptimizerSettings(input)}
            />
          </section>
        </main>
      ) : (
        <AktuelView
          deals={state.aktuelDeals}
          syncStates={state.aktuelSyncStates}
          basketItems={state.basketItems}
          templates={state.templates}
          aktuelProductKeyByDealId={state.aktuelProductKeyByDealId}
          isLoading={state.isLoadingAktuel}
          isRefreshing={state.isRefreshingAktuel}
          isWebPreview={state.isWebPreview}
          error={state.aktuelError}
          notice={state.aktuelNotice}
          onRefresh={() => store.refreshAktuelDeals(true)}
          onAddToBasket={(dealId) => store.addAktuelDealToBasket(dealId, 1)}
          onUpdateBasketItem={(input) => store.updateBasketItem(input)}
          onRemoveBasketItem={(itemId) => store.removeBasketItem(itemId)}
          onAddToTemplate={(templateId, dealId) =>
            store.addAktuelDealToTemplate(templateId, dealId, 1)
          }
          onRemoveTemplateItem={(templateId, productKey) =>
            store.removeTemplateItem(templateId, productKey)
          }
        />
      )}

      <nav className="mobile-bottom-nav" aria-label="Alt gezinme">
        <button
          type="button"
          className={`mobile-nav-btn ${state.activeTab === "search" ? "is-active" : ""}`}
          aria-current={state.activeTab === "search" ? "page" : undefined}
          onClick={() => handleSwitchTab("search")}
        >
          <IconSearch size={16} />
          <span>Arama</span>
        </button>
        <button
          type="button"
          className={`mobile-nav-btn ${state.activeTab === "basket" ? "is-active" : ""}`}
          aria-current={state.activeTab === "basket" ? "page" : undefined}
          onClick={() => handleSwitchTab("basket")}
        >
          <IconBasket size={16} />
          <span>Defter{basketCount > 0 ? ` (${basketCount})` : ""}</span>
        </button>
        <button
          type="button"
          className={`mobile-nav-btn ${state.activeTab === "aktuel" ? "is-active" : ""}`}
          aria-current={state.activeTab === "aktuel" ? "page" : undefined}
          onClick={() => handleSwitchTab("aktuel")}
        >
          <IconTag size={15} />
          <span>Aktüel{aktuelCount > 0 ? ` (${aktuelCount})` : ""}</span>
        </button>
      </nav>
    </div>
  );
}
