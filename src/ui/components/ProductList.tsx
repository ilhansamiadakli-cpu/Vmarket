import { CHAIN_LABELS, formatPriceTry, formatUnitPrice } from "../../core";
import type { ProductWithOffers } from "../../core";
import { IconMinus, IconPlus } from "./Icons";

interface ProductListProps {
  products: ProductWithOffers[];
  selectedProductKey: string | null;
  basketQtyByKey: ReadonlyMap<string, number>;
  isLoading: boolean;
  hasSearched: boolean;
  onSelect: (productKey: string) => void;
  onAddToBasket: (productKey: string) => void;
  onDecrementBasket: (productKey: string) => void;
}

export function ProductList({
  products,
  selectedProductKey,
  basketQtyByKey,
  isLoading,
  hasSearched,
  onSelect,
  onAddToBasket,
  onDecrementBasket,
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
      {products.map(({ product, offers, aktuelBadges }) => {
        const bestOffer = offers[0] ?? null;
        const unitLabel = bestOffer
          ? formatUnitPrice(bestOffer.unitPriceTry, bestOffer.unitPriceBasis)
          : null;
        const isSelected = selectedProductKey === product.productKey;
        const inBasketQty = basketQtyByKey.get(product.productKey) ?? 0;
        const badges = aktuelBadges ?? [];

        return (
          <li key={product.productKey} data-product-key={product.productKey}>
            <div className={`product-card ${isSelected ? "is-selected" : ""}`}>
              <button
                type="button"
                className="product-row-main"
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
                  {badges.length > 0 && (
                    <div className="aktuel-badge-row">
                      {badges.slice(0, 1).map((badge) => (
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

              {inBasketQty > 0 ? (
                <div
                  className="card-qty-stepper"
                  role="group"
                  aria-label={`${product.title} sepet adedi`}
                >
                  <button
                    type="button"
                    className="card-stepper-btn"
                    aria-label={
                      inBasketQty <= 1
                        ? `${product.title} sepetten çıkar`
                        : `${product.title} adedini azalt`
                    }
                    onClick={() => onDecrementBasket(product.productKey)}
                  >
                    <IconMinus size={12} />
                  </button>
                  <span className="card-stepper-val">{inBasketQty}</span>
                  <button
                    type="button"
                    className="card-stepper-btn"
                    aria-label={`${product.title} bir adet daha ekle`}
                    disabled={inBasketQty >= 99}
                    onClick={() => onAddToBasket(product.productKey)}
                  >
                    <IconPlus size={12} />
                  </button>
                </div>
              ) : (
                <button
                  type="button"
                  className="add-basket-btn"
                  aria-label={`${product.title} listeye ekle`}
                  onClick={() => onAddToBasket(product.productKey)}
                >
                  <IconPlus size={12} />
                  <span>Ekle</span>
                </button>
              )}
            </div>
          </li>
        );
      })}
    </ul>
  );
}
