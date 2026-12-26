import { useEffect, useMemo, useRef, useState } from "react";
import { isTauriRuntime, MarketRadarStore, tauriApi } from "../core";
import type { MarketRadarState } from "../core";
import { IconClose, IconMoon, IconRefresh, IconSearch, IconSun } from "./components/Icons";
import { LocationSwitcher } from "./components/LocationSwitcher";
import { ProductDetailPanel } from "./components/ProductDetailPanel";
import { ProductList } from "./components/ProductList";
import { StatusBanner } from "./components/StatusBanner";
import { TopQueriesGrid } from "./components/TopQueriesGrid";
import "./App.css";

type ThemeMode = "light" | "dark";

function detectInitialTheme(): ThemeMode {
  if (
    typeof window !== "undefined" &&
    window.matchMedia("(prefers-color-scheme: dark)").matches
  ) {
    return "dark";
  }
  return "light";
}

export function App() {
  const [theme, setTheme] = useState<ThemeMode>(detectInitialTheme);
  const [mobileDetailOpen, setMobileDetailOpen] = useState(false);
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
  }, [theme]);

  useEffect(() => {
    const unsubscribe = store.subscribe(setState);
    void store.bootstrap();
    return unsubscribe;
  }, [store]);

  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      const isInputFocused =
        target?.tagName === "INPUT" || target?.tagName === "TEXTAREA";

      if (e.key === "/" && !isInputFocused) {
        e.preventDefault();
        searchInputRef.current?.focus();
      } else if (e.key === "Escape") {
        if (state.query.length > 0) {
          store.clearSearch();
          setMobileDetailOpen(false);
        }
        searchInputRef.current?.blur();
      }
    };

    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [state.query, store]);

  const selectedItem = useMemo(
    () =>
      state.products.find((p) => p.product.productKey === state.selectedProductKey) ??
      null,
    [state.products, state.selectedProductKey],
  );

  const hasSearched = state.query.trim().length >= 2;
  const isBusy = state.isSearching || state.isBootstrapping;

  const handleSelectProduct = (productKey: string) => {
    void store.selectProduct(productKey);
    setMobileDetailOpen(true);
  };

  const handleSelectTopQuery = (q: string) => {
    void store.searchNow(q, false);
    setMobileDetailOpen(false);
  };

  const handleSearchSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    void store.searchNow(state.query, false);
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
          <h1 className="brand-title">Market Radar</h1>
          {state.isWebPreview && (
            <span className="cache-meta">Tarayıcı önizlemesi</span>
          )}
          {!state.isWebPreview && state.fromCache && hasSearched && (
            <span className="cache-meta">
              {state.isStale ? "Eski önbellek" : "Önbellek"}
            </span>
          )}
        </div>

        <div className="header-actions">
          <LocationSwitcher
            profiles={state.profiles}
            activeProfile={state.activeProfile}
            disabled={state.isWebPreview}
            onSelect={(id) => store.selectProfile(id)}
            onSave={(input) => store.saveProfile(input)}
            onDelete={(id) => store.deleteProfile(id)}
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

      <main className={`workspace ${mobileDetailOpen && selectedItem ? "has-mobile-detail" : ""}`}>
        <section className="left-pane" aria-label="Arama ve ürün listesi">
          <form className="search-bar-wrap" onSubmit={handleSearchSubmit}>
            <div className="search-bar">
              <IconSearch size={16} />
              <input
                ref={searchInputRef}
                type="search"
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
              <ProductList
                products={state.products}
                selectedProductKey={state.selectedProductKey}
                isLoading={state.isSearching}
                hasSearched={hasSearched}
                onSelect={handleSelectProduct}
              />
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
            onBackMobile={() => setMobileDetailOpen(false)}
          />
        </section>
      </main>
    </div>
  );
}
