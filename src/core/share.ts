import { CHAIN_LABELS, formatPriceTry } from "./types";
import type {
  BasketItemView,
  BasketOptimizationResult,
  BasketPlan,
  LocationProfile,
} from "./types";

export interface BasketShareInput {
  items: readonly BasketItemView[];
  optimization: BasketOptimizationResult | null;
  activeProfile: LocationProfile | null;
}

function getActivePlan(optimization: BasketOptimizationResult | null): BasketPlan | null {
  if (!optimization) {
    return null;
  }
  return optimization.recommendedMode === "SPLIT"
    ? (optimization.bestSplitPlan ?? optimization.bestSingleStore)
    : (optimization.bestSingleStore ?? optimization.bestSplitPlan ?? null);
}

export function formatBasketShareText({
  items,
  optimization,
  activeProfile,
}: BasketShareInput): string {
  const header = activeProfile
    ? `Vmarket Alışveriş Listesi — ${activeProfile.label}`
    : "Vmarket Alışveriş Listesi";

  if (items.length === 0) {
    return header;
  }

  const hasUnchecked = items.some((entry) => !entry.item.isChecked);
  const onlyUnchecked = hasUnchecked;
  const plan = getActivePlan(optimization);

  if (!plan) {
    const selected = onlyUnchecked ? items.filter((e) => !e.item.isChecked) : items;
    const lines: string[] = [header, ""];
    for (const entry of selected) {
      const qtyPrefix = entry.item.quantity > 1 ? `${entry.item.quantity}× ` : "";
      const noteSuffix = entry.item.note ? ` (Not: ${entry.item.note})` : "";
      lines.push(`• ${qtyPrefix}${entry.product.title}${noteSuffix}`);
    }
    return lines.join("\n");
  }

  const lines: string[] = [header];

  for (const bd of plan.breakdowns) {
    const chainLines = plan.assignments.filter(
      (a) => a.chain === bd.chain && (!onlyUnchecked || !a.isChecked),
    );
    if (chainLines.length === 0) {
      continue;
    }
    const subtotal = onlyUnchecked ? bd.uncheckedSubtotalTry : bd.subtotalTry;
    lines.push("");
    lines.push(`${CHAIN_LABELS[bd.chain]} (~${formatPriceTry(subtotal)})`);

    for (const line of chainLines) {
      const qtyPrefix = line.quantity > 1 ? `${line.quantity}× ` : "";
      const extras: string[] = [];
      if (line.isSubstitute) {
        extras.push(`Muadil: ${line.matchedTitle}`);
      }
      if (line.note) {
        extras.push(`Not: ${line.note}`);
      }
      const extraSuffix = extras.length > 0 ? ` (${extras.join(" · ")})` : "";
      const displayTitle = line.isSubstitute ? line.requestedTitle : line.matchedTitle;
      lines.push(`• ${qtyPrefix}${displayTitle}${extraSuffix}`);
    }
  }

  const missing = plan.missingItems.filter((m) => !onlyUnchecked || !m.isChecked);
  if (missing.length > 0) {
    lines.push("");
    lines.push("Eksik:");
    for (const m of missing) {
      const qtyPrefix = m.quantity > 1 ? `${m.quantity}× ` : "";
      lines.push(`• ${qtyPrefix}${m.title} (${m.reason})`);
    }
  }

  lines.push("");
  if (onlyUnchecked && plan.uncheckedTotalTry < plan.totalTry) {
    lines.push(
      `Kalan tutar: ~${formatPriceTry(plan.uncheckedTotalTry)} (Toplam: ~${formatPriceTry(plan.totalTry)})`,
    );
  } else {
    lines.push(`Toplam: ~${formatPriceTry(plan.totalTry)}`);
  }

  return lines.join("\n");
}
