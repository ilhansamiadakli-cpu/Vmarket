import type { TopQueryItem } from "../../core";

interface TopQueriesGridProps {
  items: TopQueryItem[];
  hasActiveProfile: boolean;
  onSelectQuery: (query: string) => void;
}

export function TopQueriesGrid({
  items,
  hasActiveProfile,
  onSelectQuery,
}: TopQueriesGridProps) {
  if (!hasActiveProfile) {
    return (
      <section className="empty-state" aria-label="Konum gerekli">
        <h2 className="empty-title">Önce bir konum profili ekleyin</h2>
        <p className="empty-text">
          Üstteki konum menüsünden Trabzon / Of, Kahramanmaraş / Andırın veya kendi koordinatınızı
          kaydettiğinizde yakın şube fiyatları listelenir.
        </p>
      </section>
    );
  }

  if (items.length === 0) {
    return (
      <section className="empty-state" aria-label="İlk 20 boş">
        <h2 className="empty-title">İlk 20 hızlı erişim henüz boş</h2>
        <p className="empty-text">
          İncelediğiniz veya listeye eklediğiniz ürünler burada otomatik toplanır. Başlamak için
          arama çubuğuna bir ürün yazın (ör. kaşar peyniri).
        </p>
      </section>
    );
  }

  return (
    <section className="top-queries" aria-label="Sık aranan İlk 20 ürün">
      <div className="section-head">
        <h2 className="section-title">İlk 20 hızlı erişim</h2>
        <span className="section-count">{items.length}</span>
      </div>
      <div className="top-queries-grid">
        {items.map((item) => (
          <button
            key={item.normalizedQuery}
            type="button"
            className="quick-tile"
            onClick={() => onSelectQuery(item.displayLabel)}
          >
            <span className="quick-tile-label">{item.displayLabel}</span>
            <span className="quick-tile-count">{item.viewCount}</span>
          </button>
        ))}
      </div>
    </section>
  );
}
