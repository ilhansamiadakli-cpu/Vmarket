import type { SearchSortMode } from "../../core";

interface SortBarProps {
  mode: SearchSortMode;
  count: number;
  onChange: (mode: SearchSortMode) => void;
}

const OPTIONS: readonly { value: SearchSortMode; label: string }[] = [
  { value: "UNIT_PRICE_ASC", label: "Birim Fiyat ↑" },
  { value: "PACK_PRICE_ASC", label: "Paket Fiyatı ↑" },
  { value: "RELEVANCE", label: "Alaka" },
];

export function SortBar({ mode, count, onChange }: SortBarProps) {
  return (
    <div className="sort-bar" role="group" aria-label="Sonuç sıralaması">
      <div className="sort-pills">
        {OPTIONS.map((opt) => (
          <button
            key={opt.value}
            type="button"
            className={`sort-pill ${mode === opt.value ? "is-active" : ""}`}
            aria-pressed={mode === opt.value}
            onClick={() => onChange(opt.value)}
          >
            {opt.label}
          </button>
        ))}
      </div>
      <span className="sort-count">{count} ürün</span>
    </div>
  );
}
