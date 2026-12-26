import { CHAIN_LABELS, formatPriceTry, formatUnitPrice } from "../../core";
import type { ProductWithOffers } from "../../core";

interface ProductListProps {
  products: ProductWithOffers[];
  selectedProductKey: string | null;
  isLoading: boolean;
  hasSearched: boolean;
  onSelect: (productKey: string) => void;
}

export function ProductList({
  products,
  selectedProductKey,
  isLoading,
  hasSearched,
  onSelect,
}: ProductListProps) {
  if (isLoading && products.length === 0) {
    return (
      <div className="product-list" aria-busy="true" aria-label="Sonuçlar yükleniyor">
        {[1, 2, 3, 4, 5].map((i) => (
          <div key={i} className="product-skeleton">
            <div className="skeleton-thumb" />
            <div className="skeleton-lines">
              <div className="skeleton-line wide" />
              <div className="skeleton-line narrow" />
            </div>
            <div className="skeleton-price" />
          </div>
        ))}
      </div>
    );
  }

  if (hasSearched && products.length === 0) {
    return (
      <section className="empty-state" aria-label="Sonuç yok">
        <h2 className="empty-title">Eşleşen ürün bulunamadı</h2>
        <p className="empty-text">
          Farklı bir ürün adı deneyin veya konum profilindeki arama yarıçapını kontrol edin.
        </p>
      </section>
    );
  }

  return (
    <ul className="product-list" aria-label="Arama sonuçları">
      {products.map(({ product, offers }) => {
        const bestOffer = offers[0] ?? null;
        const unitLabel = bestOffer
          ? formatUnitPrice(bestOffer.unitPriceTry, bestOffer.unitPriceBasis)
          : null;
        const isSelected = selectedProductKey === product.productKey;

        return (
          <li key={product.productKey}>
            <button
              type="button"
              className={`product-row ${isSelected ? "is-selected" : ""}`}
              onClick={() => onSelect(product.productKey)}
            >
              <div className="product-thumb">
                {product.imageUrl ? (
                  <img
                    src={product.imageUrl}
                    alt={product.title}
                    loading="lazy"
                    referrerPolicy="no-referrer"
                  />
                ) : (
                  <span className="product-monogram" aria-hidden="true">
                    {(product.brand ?? product.title).slice(0, 2).toUpperCase()}
                  </span>
                )}
              </div>

              <div className="product-main">
                <div className="product-title">{product.title}</div>
                <div className="product-meta">
                  {bestOffer && (
                    <span className={`chain-pill chain-${bestOffer.chain.toLowerCase()}`}>
                      {CHAIN_LABELS[bestOffer.chain]}
                    </span>
                  )}
                  {offers.length > 1 && (
                    <span className="offer-count">{offers.length} şube</span>
                  )}
                  {bestOffer?.isDiscounted && (
                    <span className="discount-tag">İndirimli</span>
                  )}
                </div>
              </div>

              <div className="product-price-col">
                {bestOffer ? (
                  <>
                    <span className="pack-price">{formatPriceTry(bestOffer.priceTry)}</span>
                    {unitLabel && <span className="unit-price">{unitLabel}</span>}
                  </>
                ) : (
                  <span className="unit-price">Fiyat yok</span>
                )}
              </div>
            </button>
          </li>
        );
      })}
    </ul>
  );
}
