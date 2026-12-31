use crate::domain::models::{
    BasketItemView, BasketOptimizationResult, BasketPlan, MarketChain, MissingBasketItem,
    OptimizedLineItem, OptimizerSettings, Product, ProductWithOffers, RecommendedMode,
    StoreBreakdown, StoreOffer, UnitPriceBasis, UnitType,
};
use crate::domain::normalizer::fold_turkish_ascii;
use crate::error::{AppError, ErrorCode};
use std::collections::{HashMap, HashSet};

const SUBSTITUTE_TOLERANCE_LOW: f64 = 0.65;
const SUBSTITUTE_TOLERANCE_HIGH: f64 = 1.35;
const EXACT_QTY_REL_TOLERANCE: f64 = 0.005;

fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

fn format_try_tr(value: f64) -> String {
    let rounded = round2(value);
    let fixed = format!("{rounded:.2}");
    let mut parts = fixed.split('.');
    let int_part = parts.next().unwrap_or("0");
    let frac_part = parts.next().unwrap_or("00");
    format!("{int_part},{frac_part} ₺")
}

/// Turkce urun basligindan marka, sayilar, birim kelimeleri ve genel sifatlari cikararak
/// ayirt edici alt-tip cekirdek kelimelerini (or. "kasar", "lor", "ayran", "kefir") uretir.
pub fn extract_core_keywords(title: &str, brand: Option<&str>) -> HashSet<String> {
    let stop_words: HashSet<&'static str> = [
        "g", "gr", "gram", "kg", "kilo", "kilogram", "ml", "cl", "l", "lt", "litre", "liter",
        "adet", "ad", "yaprak", "rulo", "paket", "pak", "li", "lu", "x", "tam", "yarim", "yagli",
        "yagsiz", "az", "cok", "taze", "dogal", "klasik", "ozel", "ekstra", "extra", "light",
        "sade", "buyuk", "kucuk", "orta", "boy", "aile", "ekonomik", "jumbo", "mini", "mega",
        "ve", "ile", "icin", "cesitleri", "cesit", "markasiz", "geleneksel", "yoresel",
        "organik", "gunluk", "uht", "pastorize", "dilimli", "blok", "kavurmalik", "kahvaltilik",
        "premium", "orijinal", "sekersiz", "laktozsuz",
    ]
    .into_iter()
    .collect();

    let brand_tokens: HashSet<String> = brand
        .map(|b| {
            fold_turkish_ascii(b)
                .split_whitespace()
                .filter(|t| !t.is_empty())
                .map(normalize_tr_stem)
                .collect()
        })
        .unwrap_or_default();

    fold_turkish_ascii(title)
        .split_whitespace()
        .filter(|tok| {
            tok.len() >= 2
                && !tok.chars().all(|c| c.is_ascii_digit())
                && !stop_words.contains(*tok)
        })
        .map(normalize_tr_stem)
        .filter(|stem| {
            stem.len() >= 2
                && !stop_words.contains(stem.as_str())
                && !brand_tokens.contains(stem)
        })
        .collect()
}

/// Basit ve guvenli Turkce iyelik/cogul soneki normalizasyonu ("peyniri" -> "peynir", "sutu" -> "sut").
fn normalize_tr_stem(token: &str) -> String {
    if token.len() <= 3 {
        return token.to_string();
    }

    const SUFFIXES: &[&str] = &["lari", "leri", "lar", "ler", "ligi", "lik", "luk", "i", "u"];
    for suffix in SUFFIXES {
        if let Some(base) = token.strip_suffix(suffix) {
            if base.len() >= 3 {
                return base.to_string();
            }
        }
    }
    token.to_string()
}

/// Gunluk alisveriste birbirinin yerine gecmesi dogal olan alt-tip esdeger gruplari.
const SUBTYPE_EQUIVALENT_GROUPS: &[&[&str]] = &[
    &["kasar", "tost"],
    &["aycicek", "cicek"],
    &["toz", "kristal"],
    &["pilavlik", "baldo", "osmancik"],
];

fn specific_subtype_tokens<'a>(
    tokens: &'a HashSet<String>,
    category_tokens: &HashSet<String>,
) -> HashSet<&'a String> {
    tokens
        .iter()
        .filter(|t| !category_tokens.contains(*t))
        .collect()
}

fn expand_subtype_tokens(tokens: &HashSet<&String>) -> HashSet<String> {
    let mut expanded: HashSet<String> = tokens.iter().map(|s| (*s).clone()).collect();
    for group in SUBTYPE_EQUIVALENT_GROUPS {
        if tokens.iter().any(|t| group.contains(&t.as_str())) {
            for &member in *group {
                expanded.insert(member.to_string());
            }
        }
    }
    expanded
}

fn shares_subtype_keyword(
    target: &HashSet<String>,
    candidate: &HashSet<String>,
    category_tokens: &HashSet<String>,
) -> bool {
    // Genel kategori kelimesi disindaki (or. "peynir" disindaki "kasar") ayirt edici kelimelere bak.
    let target_specific = specific_subtype_tokens(target, category_tokens);
    let cand_specific = specific_subtype_tokens(candidate, category_tokens);

    if target_specific.is_empty() {
        // Hedef urun alt-tipsiz/genel ise (or. "Sut 1 L"), alt-tipsiz adaylar veya
        // ayni kategori cekirdek kelimesini paylasan adaylar uyumludur.
        return cand_specific.is_empty() || target.iter().any(|t| candidate.contains(t));
    }

    if cand_specific.is_empty() {
        return false;
    }

    let target_expanded = expand_subtype_tokens(&target_specific);
    let cand_expanded = expand_subtype_tokens(&cand_specific);
    target_expanded.iter().any(|t| cand_expanded.contains(t))
}

fn category_stems(category: Option<&str>) -> HashSet<String> {
    category
        .map(|c| {
            fold_turkish_ascii(c)
                .split_whitespace()
                .filter(|t| t.len() >= 2)
                .map(normalize_tr_stem)
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Debug, Clone)]
struct ChainProductEntry<'a> {
    product: &'a Product,
    offer: &'a StoreOffer,
    category_folded: Option<String>,
    brand_folded: Option<String>,
    keywords: HashSet<String>,
}

fn pick_cheapest_offer_for_chain<'a>(
    offers: &'a [StoreOffer],
    chain: MarketChain,
) -> Option<&'a StoreOffer> {
    offers
        .iter()
        .filter(|o| o.chain == chain && o.price_try.is_finite() && o.price_try >= 0.0)
        .min_by(|a, b| {
            a.price_try
                .total_cmp(&b.price_try)
                .then_with(|| a.branch_name.cmp(&b.branch_name))
                .then_with(|| a.store_id.cmp(&b.store_id))
        })
}

fn is_exact_product_match(target: &Product, candidate: &Product) -> bool {
    if target.product_key == candidate.product_key {
        return true;
    }

    if let (Some(tb), Some(cb)) = (target.barcode.as_deref(), candidate.barcode.as_deref()) {
        let tb = tb.trim();
        let cb = cb.trim();
        if !tb.is_empty() && tb == cb {
            return true;
        }
    }

    let brand_match = match (target.brand.as_deref(), candidate.brand.as_deref()) {
        (Some(tb), Some(cb)) => {
            let tf = fold_turkish_ascii(tb);
            let cf = fold_turkish_ascii(cb);
            !tf.is_empty() && tf == cf
        }
        _ => false,
    };

    if !brand_match || target.unit_type != candidate.unit_type {
        return false;
    }

    if target.canonical_name != candidate.canonical_name {
        return false;
    }

    match (target.net_quantity, candidate.net_quantity) {
        (Some(tq), Some(cq)) if tq > 0.0 => ((cq - tq).abs() / tq) <= EXACT_QTY_REL_TOLERANCE,
        (None, None) => true,
        _ => false,
    }
}

fn compute_comparable_cost(
    target: &Product,
    offer: &StoreOffer,
    quantity: u32,
) -> f64 {
    let qty_f = f64::from(quantity.max(1));
    if let (Some(unit_price), Some(basis), Some(target_net)) =
        (offer.unit_price_try, offer.unit_price_basis, target.net_quantity)
    {
        if unit_price.is_finite() && unit_price >= 0.0 && target_net.is_finite() && target_net > 0.0
        {
            let compatible = matches!(
                (target.unit_type, basis),
                (UnitType::Gram, UnitPriceBasis::Kg)
                    | (UnitType::Milliliter, UnitPriceBasis::L)
                    | (UnitType::Piece, UnitPriceBasis::Piece)
            );
            if compatible {
                let multiplier = match basis {
                    UnitPriceBasis::Kg | UnitPriceBasis::L => target_net / 1000.0,
                    UnitPriceBasis::Piece => target_net,
                };
                return round2(unit_price * multiplier * qty_f);
            }
        }
    }

    round2(offer.price_try * qty_f)
}

fn compute_reference_unit_price(
    target: &Product,
    item_offers: &[StoreOffer],
    catalog: &[ProductWithOffers],
) -> Option<f64> {
    let mut best: Option<f64> = None;

    for offer in item_offers {
        if let Some(u) = offer.unit_price_try {
            if u.is_finite() && u >= 0.0 {
                best = Some(best.map_or(u, |cur| cur.min(u)));
            }
        }
    }

    if best.is_some() {
        return best;
    }

    for pwo in catalog {
        if is_exact_product_match(target, &pwo.product) {
            for offer in &pwo.offers {
                if let Some(u) = offer.unit_price_try {
                    if u.is_finite() && u >= 0.0 {
                        best = Some(best.map_or(u, |cur| cur.min(u)));
                    }
                }
            }
        }
    }
    best
}

fn match_item_in_chain(
    basket_item: &BasketItemView,
    chain: MarketChain,
    chain_entries: &[ChainProductEntry<'_>],
    reference_unit_price: Option<f64>,
) -> Option<OptimizedLineItem> {
    let target = &basket_item.product;
    let target_cat = target.canonical_category.as_deref().map(fold_turkish_ascii);
    let target_cat_stems = category_stems(target.canonical_category.as_deref());
    let target_keywords = extract_core_keywords(&target.title, target.brand.as_deref());

    // 1. Birebir eslesme (en ucuz teklif)
    let exact_match = chain_entries
        .iter()
        .filter(|entry| is_exact_product_match(target, entry.product))
        .min_by(|a, b| {
            let ac = compute_comparable_cost(target, a.offer, basket_item.item.quantity);
            let bc = compute_comparable_cost(target, b.offer, basket_item.item.quantity);
            ac.total_cmp(&bc)
                .then_with(|| a.offer.price_try.total_cmp(&b.offer.price_try))
                .then_with(|| a.product.product_key.cmp(&b.product.product_key))
        });

    if let Some(entry) = exact_match {
        return Some(build_line_item(
            basket_item,
            chain,
            entry,
            false,
            reference_unit_price,
        ));
    }

    // 2. Muadil eslesme: ayni canonical_category + ayni unit_type + ±%35 gramaj + birim fiyat
    let Some(t_cat) = target_cat.as_deref().filter(|s| !s.is_empty()) else {
        return None;
    };
    if target.unit_type == UnitType::Unknown {
        return None;
    }
    let Some(t_qty) = target.net_quantity.filter(|q| q.is_finite() && *q > 0.0) else {
        return None;
    };

    let low = t_qty * SUBSTITUTE_TOLERANCE_LOW;
    let high = t_qty * SUBSTITUTE_TOLERANCE_HIGH;

    let candidates: Vec<&ChainProductEntry<'_>> = chain_entries
        .iter()
        .filter(|entry| {
            if entry.product.unit_type != target.unit_type {
                return false;
            }
            if entry.category_folded.as_deref() != Some(t_cat) {
                return false;
            }
            let Some(c_qty) = entry.product.net_quantity.filter(|q| q.is_finite() && *q > 0.0) else {
                return false;
            };
            if c_qty + 1e-9 < low || c_qty - 1e-9 > high {
                return false;
            }
            entry
                .offer
                .unit_price_try
                .map(|u| u.is_finite() && u >= 0.0)
                .unwrap_or(false)
        })
        .collect();

    if candidates.is_empty() {
        return None;
    }

    // Alt-tip koruma:
    // - Hedef urunun ayirt edici alt-tipi varsa (or. Kasar), yalnizca uyumlu alt-tipler
    //   (or. Kasar / Tost) kabul edilir; yoksa Lor gibi alakasiz urunlere fallback YAPILMAZ.
    // - Hedef urun alt-tipsiz/genel ise (or. Sut 1 L), once alt-tipsiz adaylar tercih edilir.
    let target_specific = specific_subtype_tokens(&target_keywords, &target_cat_stems);
    let subtype_matches: Vec<&ChainProductEntry<'_>> = candidates
        .iter()
        .copied()
        .filter(|entry| shares_subtype_keyword(&target_keywords, &entry.keywords, &target_cat_stems))
        .collect();

    let generic_plain_matches: Vec<&ChainProductEntry<'_>> = if target_specific.is_empty() {
        subtype_matches
            .iter()
            .copied()
            .filter(|entry| specific_subtype_tokens(&entry.keywords, &target_cat_stems).is_empty())
            .collect()
    } else {
        Vec::new()
    };

    let pool: &[&ChainProductEntry<'_>] = if !target_specific.is_empty() {
        if subtype_matches.is_empty() {
            return None;
        }
        &subtype_matches
    } else if !generic_plain_matches.is_empty() {
        &generic_plain_matches
    } else if !subtype_matches.is_empty() {
        &subtype_matches
    } else {
        &candidates
    };

    let best_sub = pool.iter().copied().min_by(|a, b| {
        let au = a.offer.unit_price_try.unwrap_or(f64::INFINITY);
        let bu = b.offer.unit_price_try.unwrap_or(f64::INFINITY);
        let ad = a
            .product
            .net_quantity
            .map(|q| (q - t_qty).abs())
            .unwrap_or(f64::INFINITY);
        let bd = b
            .product
            .net_quantity
            .map(|q| (q - t_qty).abs())
            .unwrap_or(f64::INFINITY);
        au.total_cmp(&bu)
            .then_with(|| ad.total_cmp(&bd))
            .then_with(|| a.offer.price_try.total_cmp(&b.offer.price_try))
            .then_with(|| a.product.product_key.cmp(&b.product.product_key))
    })?;

    let _ = best_sub.brand_folded.as_deref();
    Some(build_line_item(
        basket_item,
        chain,
        best_sub,
        true,
        reference_unit_price,
    ))
}

fn build_line_item(
    basket_item: &BasketItemView,
    chain: MarketChain,
    entry: &ChainProductEntry<'_>,
    is_substitute: bool,
    reference_unit_price: Option<f64>,
) -> OptimizedLineItem {
    let target = &basket_item.product;
    let qty = basket_item.item.quantity.max(1);
    let line_total_try = round2(entry.offer.price_try * f64::from(qty));
    let comparable_cost_try = compute_comparable_cost(target, entry.offer, qty);

    let (unit_price_diff_try, unit_price_diff_percent) =
        match (entry.offer.unit_price_try, reference_unit_price) {
            (Some(cand_u), Some(ref_u)) if ref_u > 0.0 => {
                let diff = round2(cand_u - ref_u);
                let pct = round2(((cand_u - ref_u) / ref_u) * 100.0);
                (Some(diff), Some(pct))
            }
            _ => (None, None),
        };

    OptimizedLineItem {
        basket_item_id: basket_item.item.id.clone(),
        requested_product_key: target.product_key.clone(),
        requested_title: target.title.clone(),
        requested_net_quantity: target.net_quantity,
        requested_unit_type: target.unit_type,
        quantity: qty,
        is_checked: basket_item.item.is_checked,
        note: basket_item.item.note.clone(),
        chain,
        store_id: entry.offer.store_id.clone(),
        branch_name: entry.offer.branch_name.clone(),
        matched_product_key: entry.product.product_key.clone(),
        matched_title: entry.product.title.clone(),
        matched_brand: entry.product.brand.clone(),
        matched_net_quantity: entry.product.net_quantity,
        matched_unit_type: entry.product.unit_type,
        is_substitute,
        pack_price_try: round2(entry.offer.price_try),
        line_total_try,
        comparable_cost_try,
        unit_price_try: entry.offer.unit_price_try.map(round2),
        unit_price_basis: entry.offer.unit_price_basis,
        reference_unit_price_try: reference_unit_price.map(round2),
        unit_price_diff_try,
        unit_price_diff_percent,
    }
}

fn generate_chain_combinations(chains: &[MarketChain], max_size: usize) -> Vec<Vec<MarketChain>> {
    let mut out = Vec::new();
    let max_k = max_size.min(chains.len());
    for k in 2..=max_k {
        let mut current = Vec::with_capacity(k);
        combine_recursive(chains, k, 0, &mut current, &mut out);
    }
    out
}

fn combine_recursive(
    chains: &[MarketChain],
    k: usize,
    start: usize,
    current: &mut Vec<MarketChain>,
    out: &mut Vec<Vec<MarketChain>>,
) {
    if current.len() == k {
        out.push(current.clone());
        return;
    }
    let remaining_needed = k - current.len();
    for i in start..=chains.len().saturating_sub(remaining_needed) {
        current.push(chains[i]);
        combine_recursive(chains, k, i + 1, current, out);
        current.pop();
    }
}

fn build_plan_from_assignments(
    basket_items: &[BasketItemView],
    assignments: Vec<OptimizedLineItem>,
    missing_items: Vec<MissingBasketItem>,
) -> BasketPlan {
    let mut by_chain: HashMap<MarketChain, StoreBreakdown> = HashMap::new();
    let mut total_try = 0.0_f64;
    let mut unchecked_total_try = 0.0_f64;
    let mut comparable_total_try = 0.0_f64;
    let mut exact_count = 0_usize;
    let mut substitute_count = 0_usize;

    for line in &assignments {
        total_try += line.line_total_try;
        comparable_total_try += line.comparable_cost_try;
        if !line.is_checked {
            unchecked_total_try += line.line_total_try;
        }
        if line.is_substitute {
            substitute_count += 1;
        } else {
            exact_count += 1;
        }

        let bd = by_chain.entry(line.chain).or_insert_with(|| StoreBreakdown {
            chain: line.chain,
            branch_name: Some(line.branch_name.clone()),
            item_count: 0,
            unchecked_item_count: 0,
            substitute_count: 0,
            subtotal_try: 0.0,
            unchecked_subtotal_try: 0.0,
        });
        bd.item_count += 1;
        bd.subtotal_try = round2(bd.subtotal_try + line.line_total_try);
        if !line.is_checked {
            bd.unchecked_item_count += 1;
            bd.unchecked_subtotal_try = round2(bd.unchecked_subtotal_try + line.line_total_try);
        }
        if line.is_substitute {
            bd.substitute_count += 1;
        }
    }

    let mut breakdowns: Vec<StoreBreakdown> = by_chain.into_values().collect();
    breakdowns.sort_by(|a, b| {
        b.item_count
            .cmp(&a.item_count)
            .then_with(|| a.chain.display_name().cmp(b.chain.display_name()))
    });

    let chains: Vec<MarketChain> = breakdowns.iter().map(|b| b.chain).collect();
    let covered_count = assignments.len();

    BasketPlan {
        chains,
        breakdowns,
        assignments,
        missing_items,
        covered_count,
        total_items: basket_items.len(),
        exact_count,
        substitute_count,
        total_try: round2(total_try),
        unchecked_total_try: round2(unchecked_total_try),
        comparable_total_try: round2(comparable_total_try),
    }
}

fn compare_single_plans(a: &BasketPlan, b: &BasketPlan) -> std::cmp::Ordering {
    b.covered_count
        .cmp(&a.covered_count)
        .then_with(|| a.comparable_total_try.total_cmp(&b.comparable_total_try))
        .then_with(|| a.substitute_count.cmp(&b.substitute_count))
        .then_with(|| a.total_try.total_cmp(&b.total_try))
}

fn compare_split_plans(a: &BasketPlan, b: &BasketPlan) -> std::cmp::Ordering {
    b.covered_count
        .cmp(&a.covered_count)
        .then_with(|| a.comparable_total_try.total_cmp(&b.comparable_total_try))
        .then_with(|| a.chains.len().cmp(&b.chains.len()))
        .then_with(|| a.substitute_count.cmp(&b.substitute_count))
        .then_with(|| a.total_try.total_cmp(&b.total_try))
}

fn common_items_savings(single: &BasketPlan, split: &BasketPlan) -> Option<f64> {
    let single_map: HashMap<&str, f64> = single
        .assignments
        .iter()
        .map(|l| (l.basket_item_id.as_str(), l.comparable_cost_try))
        .collect();
    let mut sum_single = 0.0_f64;
    let mut sum_split = 0.0_f64;
    let mut count = 0_usize;

    for line in &split.assignments {
        if let Some(sc) = single_map.get(line.basket_item_id.as_str()) {
            sum_single += *sc;
            sum_split += line.comparable_cost_try;
            count += 1;
        }
    }

    if count == 0 {
        None
    } else {
        Some(round2(sum_single - sum_split))
    }
}

fn summarize_breakdowns(plan: &BasketPlan) -> String {
    plan.breakdowns
        .iter()
        .map(|b| format!("{} ürün {}", b.item_count, b.chain.display_name()))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Saf, deterministik sepet optimizasyon motoru.
/// SQLite ve agdan bagimsizdir; tum testler offline calisir.
pub fn optimize_basket_pure(
    location_profile_id: &str,
    basket_items: &[BasketItemView],
    catalog: &[ProductWithOffers],
    available_chains: &[MarketChain],
    settings: &OptimizerSettings,
) -> BasketOptimizationResult {
    let normalized_settings = OptimizerSettings {
        max_stores: settings.max_stores.clamp(1, 4),
        min_savings_try: if settings.min_savings_try.is_finite() {
            settings.min_savings_try.max(0.0)
        } else {
            50.0
        },
        updated_at: settings.updated_at.clone(),
    };

    if basket_items.is_empty() {
        return BasketOptimizationResult {
            location_profile_id: location_profile_id.to_string(),
            settings: normalized_settings,
            recommended_mode: RecommendedMode::Single,
            recommendation_summary: "Sepetiniz boş".to_string(),
            recommendation_reason: "Arama ekranından ürün ekleyerek karşılaştırmayı başlatın."
                .to_string(),
            savings_try: 0.0,
            common_items_savings_try: None,
            best_single_store: None,
            single_store_plans: Vec::new(),
            best_split_plan: None,
            warnings: Vec::new(),
        };
    }

    // Zincir listesini benzersiz ve stabil sirali tut.
    let mut chains: Vec<MarketChain> = Vec::new();
    for ch in available_chains {
        if !chains.contains(ch) {
            chains.push(*ch);
        }
    }
    for pwo in catalog {
        for offer in &pwo.offers {
            if !chains.contains(&offer.chain) {
                chains.push(offer.chain);
            }
        }
    }
    chains.sort_by_key(|c| c.display_name());

    // Zincir bazli katalog indeksi: her (product, chain) icin en ucuz sube teklifi.
    let mut entries_by_chain: HashMap<MarketChain, Vec<ChainProductEntry<'_>>> = HashMap::new();
    for chain in &chains {
        let mut list = Vec::new();
        for pwo in catalog {
            if let Some(offer) = pick_cheapest_offer_for_chain(&pwo.offers, *chain) {
                list.push(ChainProductEntry {
                    product: &pwo.product,
                    offer,
                    category_folded: pwo
                        .product
                        .canonical_category
                        .as_deref()
                        .map(fold_turkish_ascii),
                    brand_folded: pwo.product.brand.as_deref().map(fold_turkish_ascii),
                    keywords: extract_core_keywords(
                        &pwo.product.title,
                        pwo.product.brand.as_deref(),
                    ),
                });
            }
        }
        entries_by_chain.insert(*chain, list);
    }

    // (item_idx, chain) -> eslesen OptimizedLineItem
    let mut matrix: HashMap<(usize, MarketChain), OptimizedLineItem> = HashMap::new();
    for (idx, bitem) in basket_items.iter().enumerate() {
        let ref_unit = compute_reference_unit_price(&bitem.product, &bitem.offers, catalog);
        for chain in &chains {
            if let Some(entries) = entries_by_chain.get(chain) {
                if let Some(matched) = match_item_in_chain(bitem, *chain, entries, ref_unit) {
                    matrix.insert((idx, *chain), matched);
                }
            }
        }
    }

    // Adim 1: Tek market planlari
    let mut single_store_plans: Vec<BasketPlan> = Vec::with_capacity(chains.len());
    for chain in &chains {
        let mut assignments = Vec::new();
        let mut missing_items = Vec::new();
        for (idx, bitem) in basket_items.iter().enumerate() {
            if let Some(line) = matrix.get(&(idx, *chain)) {
                assignments.push(line.clone());
            } else {
                missing_items.push(MissingBasketItem {
                    basket_item_id: bitem.item.id.clone(),
                    product_key: bitem.product.product_key.clone(),
                    title: bitem.product.title.clone(),
                    quantity: bitem.item.quantity,
                    is_checked: bitem.item.is_checked,
                    reason: format!("{} stok veya ±%35 muadil bulunamadı", chain.display_name()),
                });
            }
        }
        if !assignments.is_empty() {
            let mut plan = build_plan_from_assignments(basket_items, assignments, missing_items);
            if plan.chains.is_empty() {
                plan.chains.push(*chain);
            }
            single_store_plans.push(plan);
        }
    }
    single_store_plans.sort_by(compare_single_plans);
    let best_single_store = single_store_plans.first().cloned();

    // Adim 2: 2..=max_stores kombinasyonlari
    let mut best_split_plan: Option<BasketPlan> = None;
    if normalized_settings.max_stores >= 2 && chains.len() >= 2 {
        let combos = generate_chain_combinations(&chains, normalized_settings.max_stores as usize);
        for combo in combos {
            let mut assignments = Vec::new();
            let mut missing_items = Vec::new();
            let mut used_chains: HashSet<MarketChain> = HashSet::new();

            for (idx, bitem) in basket_items.iter().enumerate() {
                let best_for_item = combo
                    .iter()
                    .filter_map(|chain| matrix.get(&(idx, *chain)))
                    .min_by(|a, b| {
                        a.comparable_cost_try
                            .total_cmp(&b.comparable_cost_try)
                            .then_with(|| a.is_substitute.cmp(&b.is_substitute))
                            .then_with(|| a.line_total_try.total_cmp(&b.line_total_try))
                            .then_with(|| a.chain.display_name().cmp(b.chain.display_name()))
                    });

                if let Some(line) = best_for_item {
                    used_chains.insert(line.chain);
                    assignments.push(line.clone());
                } else {
                    missing_items.push(MissingBasketItem {
                        basket_item_id: bitem.item.id.clone(),
                        product_key: bitem.product.product_key.clone(),
                        title: bitem.product.title.clone(),
                        quantity: bitem.item.quantity,
                        is_checked: bitem.item.is_checked,
                        reason: "Seçili marketlerde stok veya ±%35 muadil bulunamadı".to_string(),
                    });
                }
            }

            // Fiilen tek markete yigilan dejenere ikilileri bolunmus aday sayma.
            if used_chains.len() < 2 {
                continue;
            }

            let candidate_plan =
                build_plan_from_assignments(basket_items, assignments, missing_items);
            match &best_split_plan {
                None => best_split_plan = Some(candidate_plan),
                Some(current) => {
                    if compare_split_plans(&candidate_plan, current) == std::cmp::Ordering::Less {
                        best_split_plan = Some(candidate_plan);
                    }
                }
            }
        }
    }

    // Adim 3: Tek Market vs. Bolunmus Sepet karari
    let (
        recommended_mode,
        recommendation_summary,
        recommendation_reason,
        savings_try,
        common_items_savings_try,
        active_missing_count,
    ) = match (&best_single_store, &best_split_plan) {
        (None, None) => (
            RecommendedMode::Single,
            "Seçili konumda fiyat verisi yok".to_string(),
            "Sepet fiyatlarını güncellemek için 'Fiyatları Güncelle' butonuna basın.".to_string(),
            0.0,
            None,
            basket_items.len(),
        ),
        (Some(single), None) => {
            let chain_label = single
                .chains
                .first()
                .map(|c| c.display_name())
                .unwrap_or("Market");
            let reason = if normalized_settings.max_stores <= 1 {
                format!(
                    "Maks. market ayarı 1 olarak seçili; {} ile {}/{} ürün karşılanıyor.",
                    chain_label, single.covered_count, single.total_items
                )
            } else {
                format!(
                    "{} tek başına en avantajlı seçenek ({}/{} ürün).",
                    chain_label, single.covered_count, single.total_items
                )
            };
            (
                RecommendedMode::Single,
                format!("Tek market: {} ({})", chain_label, format_try_tr(single.total_try)),
                reason,
                0.0,
                None,
                single.missing_items.len(),
            )
        }
        (None, Some(split)) => (
            RecommendedMode::Split,
            format!("Bölünmüş sepet: {}", summarize_breakdowns(split)),
            format!(
                "Seçili marketlerde {}/{} ürün karşılanıyor.",
                split.covered_count, split.total_items
            ),
            0.0,
            None,
            split.missing_items.len(),
        ),
        (Some(single), Some(split)) => {
            let single_label = single
                .chains
                .first()
                .map(|c| c.display_name())
                .unwrap_or("Market");
            let common = common_items_savings(single, split);

            if split.covered_count > single.covered_count {
                let split_names = split
                    .chains
                    .iter()
                    .map(|c| c.display_name())
                    .collect::<Vec<_>>()
                    .join(" + ");
                let missing_in_single = single.total_items.saturating_sub(single.covered_count);
                let save_val = common.unwrap_or(0.0).max(0.0);
                let summary = if save_val > 0.0 {
                    format!("{} — {} tasarruf", summarize_breakdowns(split), format_try_tr(save_val))
                } else {
                    format!("{} ({}/{})", summarize_breakdowns(split), split.covered_count, split.total_items)
                };
                let reason = format!(
                    "Tek markette ({}) {} ürün eksik; {} {}/{} ürünü kapsıyor.",
                    single_label,
                    missing_in_single,
                    split_names,
                    split.covered_count,
                    split.total_items
                );
                (
                    RecommendedMode::Split,
                    summary,
                    reason,
                    save_val,
                    common,
                    split.missing_items.len(),
                )
            } else {
                let raw_savings = round2(single.comparable_total_try - split.comparable_total_try);
                let effective_savings = raw_savings.max(0.0);
                if effective_savings + 1e-9 >= normalized_settings.min_savings_try {
                    (
                        RecommendedMode::Split,
                        format!(
                            "{} — {} tasarruf",
                            summarize_breakdowns(split),
                            format_try_tr(effective_savings)
                        ),
                        format!(
                            "Bölünmüş sepet eşiği ({}) aşıldı; en ucuz tek market olan {} yerine {} market öneriliyor.",
                            format_try_tr(normalized_settings.min_savings_try),
                            single_label,
                            split.chains.len()
                        ),
                        effective_savings,
                        common,
                        split.missing_items.len(),
                    )
                } else {
                    (
                        RecommendedMode::Single,
                        format!(
                            "Tek market: {} ({})",
                            single_label,
                            format_try_tr(single.total_try)
                        ),
                        format!(
                            "Bölünmüş sepet tasarrufu {} (< {} eşiği); tek market ({}) öneriliyor.",
                            format_try_tr(effective_savings),
                            format_try_tr(normalized_settings.min_savings_try),
                            single_label
                        ),
                        effective_savings,
                        common,
                        single.missing_items.len(),
                    )
                }
            }
        }
    };

    let mut warnings = Vec::new();
    if active_missing_count > 0 {
        warnings.push(
            AppError::new(
                ErrorCode::OptPartialStock,
                format!(
                    "{active_missing_count} ürün seçili marketlerde bulunamadı veya ±%35 muadil eşleşmedi"
                ),
                false,
            )
            .with_source("optimizer"),
        );
    }

    BasketOptimizationResult {
        location_profile_id: location_profile_id.to_string(),
        settings: normalized_settings,
        recommended_mode,
        recommendation_summary,
        recommendation_reason,
        savings_try,
        common_items_savings_try,
        best_single_store,
        single_store_plans,
        best_split_plan,
        warnings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::models::BasketItem;

    fn mk_settings(max_stores: u32, min_savings_try: f64) -> OptimizerSettings {
        OptimizerSettings {
            max_stores,
            min_savings_try,
            updated_at: "2026-12-26T20:00:00Z".to_string(),
        }
    }

    fn mk_product(
        key: &str,
        title: &str,
        brand: &str,
        category: &str,
        unit_type: UnitType,
        net_qty: f64,
    ) -> Product {
        Product {
            product_key: key.to_string(),
            barcode: None,
            title: title.to_string(),
            brand: Some(brand.to_string()),
            canonical_name: fold_turkish_ascii(title),
            canonical_category: Some(category.to_string()),
            unit_type,
            net_quantity: Some(net_qty),
            pack_count: 1,
            image_url: None,
            source_adapter: "marketfiyati".to_string(),
            first_seen_at: "2026-12-26T10:00:00Z".to_string(),
            updated_at: "2026-12-26T10:00:00Z".to_string(),
        }
    }

    fn mk_offer(
        chain: MarketChain,
        store_id: &str,
        price: f64,
        unit_type: UnitType,
        net_qty: f64,
    ) -> StoreOffer {
        let (unit_price_try, unit_price_basis) = match unit_type {
            UnitType::Gram => (Some(round2(price / (net_qty / 1000.0))), Some(UnitPriceBasis::Kg)),
            UnitType::Milliliter => (
                Some(round2(price / (net_qty / 1000.0))),
                Some(UnitPriceBasis::L),
            ),
            UnitType::Piece => (Some(round2(price / net_qty)), Some(UnitPriceBasis::Piece)),
            UnitType::Unknown => (None, None),
        };
        StoreOffer {
            store_id: store_id.to_string(),
            chain,
            branch_name: format!("{} Merkez", chain.display_name()),
            price_try: price,
            unit_price_try,
            unit_price_basis,
            is_discounted: false,
            observed_at: "2026-12-26T10:00:00Z".to_string(),
            last_seen_at: "2026-12-26T10:00:00Z".to_string(),
            source_adapter: "marketfiyati".to_string(),
        }
    }

    fn mk_basket_item(id: &str, product: Product, quantity: u32, is_checked: bool) -> BasketItemView {
        BasketItemView {
            item: BasketItem {
                id: id.to_string(),
                product_key: product.product_key.clone(),
                quantity,
                note: None,
                is_checked,
                sort_order: 0,
                created_at: "2026-12-26T10:00:00Z".to_string(),
                updated_at: "2026-12-26T10:00:00Z".to_string(),
            },
            product,
            offers: Vec::new(),
            aktuel_badges: Vec::new(),
        }
    }

    fn build_15_item_scenario(a101_discount_per_item: f64) -> (Vec<BasketItemView>, Vec<ProductWithOffers>) {
        let mut basket = Vec::new();
        let mut catalog = Vec::new();
        for i in 1..=15 {
            let key = format!("p-{i}");
            let prod = mk_product(
                &key,
                &format!("Urun {i} 1000 Gr"),
                "Marka",
                &format!("Kat-{i}"),
                UnitType::Gram,
                1000.0,
            );
            basket.push(mk_basket_item(&format!("b-{i}"), prod.clone(), 1, false));
            // Ilk 8 urunde BIM ucuz (100 TL vs A101 112 TL), son 7 urunde A101 daha ucuz
            let (bim_p, a101_p, migros_p, sok_p) = if i <= 8 {
                (100.0, 112.0, 120.0, 115.0)
            } else {
                (100.0, 100.0 - a101_discount_per_item, 120.0, 110.0)
            };
            catalog.push(ProductWithOffers {
                product: prod,
                offers: vec![
                    mk_offer(MarketChain::Bim, "bim-1", bim_p, UnitType::Gram, 1000.0),
                    mk_offer(MarketChain::A101, "a101-1", a101_p, UnitType::Gram, 1000.0),
                    mk_offer(MarketChain::Migros, "migros-1", migros_p, UnitType::Gram, 1000.0),
                    mk_offer(MarketChain::Sok, "sok-1", sok_p, UnitType::Gram, 1000.0),
                ],
                aktuel_badges: Vec::new(),
            });
        }
        (basket, catalog)
    }

    #[test]
    fn recommends_split_two_stores_when_savings_exceeds_50_try() {
        // 7 urun * 12 TL = 84 TL tasarruf
        let (basket, catalog) = build_15_item_scenario(12.0);
        let result = optimize_basket_pure(
            "prof-of",
            &basket,
            &catalog,
            &[MarketChain::A101, MarketChain::Bim, MarketChain::Sok, MarketChain::Migros],
            &mk_settings(2, 50.0),
        );
        assert_eq!(result.recommended_mode, RecommendedMode::Split);
        assert_eq!(result.savings_try, 84.0);
        let split = result.best_split_plan.expect("split plan");
        assert_eq!(split.chains.len(), 2);
        assert_eq!(split.covered_count, 15);
        assert!(result.warnings.is_empty());
    }

    #[test]
    fn recommends_single_store_when_savings_below_50_try() {
        // 7 urun * 4 TL = 28 TL tasarruf (< 50 TL)
        let (basket, catalog) = build_15_item_scenario(4.0);
        let result = optimize_basket_pure(
            "prof-of",
            &basket,
            &catalog,
            &[MarketChain::A101, MarketChain::Bim, MarketChain::Sok, MarketChain::Migros],
            &mk_settings(2, 50.0),
        );
        assert_eq!(result.recommended_mode, RecommendedMode::Single);
        assert_eq!(result.savings_try, 28.0);
        assert!(result.recommendation_reason.contains("50,00"));
    }

    #[test]
    fn recommends_split_at_exact_50_try_boundary() {
        let mut basket = Vec::new();
        let mut catalog = Vec::new();
        for i in 1..=15 {
            let key = format!("e-{i}");
            let prod = mk_product(
                &key,
                &format!("Urun {i} 1000 Gr"),
                "Marka",
                &format!("EKat-{i}"),
                UnitType::Gram,
                1000.0,
            );
            basket.push(mk_basket_item(&format!("eb-{i}"), prod.clone(), 1, false));
            // Ilk 10 urun BIM'de ucuz (100 vs 112), son 5 urun A101'de tam 10 TL ucuz (5 * 10 = 50.00 TL)
            let (bim_p, a101_p) = if i <= 10 { (100.0, 112.0) } else { (100.0, 90.0) };
            catalog.push(ProductWithOffers {
                product: prod,
                offers: vec![
                    mk_offer(MarketChain::Bim, "bim-1", bim_p, UnitType::Gram, 1000.0),
                    mk_offer(MarketChain::A101, "a101-1", a101_p, UnitType::Gram, 1000.0),
                ],
                aktuel_badges: Vec::new(),
            });
        }
        let result = optimize_basket_pure(
            "prof-of",
            &basket,
            &catalog,
            &[MarketChain::A101, MarketChain::Bim],
            &mk_settings(2, 50.0),
        );
        assert_eq!(result.savings_try, 50.0);
        assert_eq!(result.recommended_mode, RecommendedMode::Split);
    }

    #[test]
    fn respects_custom_max_stores_and_min_savings_settings() {
        let (basket, catalog) = build_15_item_scenario(4.0); // 28 TL
        let single_only = optimize_basket_pure(
            "prof-of",
            &basket,
            &catalog,
            &[MarketChain::A101, MarketChain::Bim],
            &mk_settings(1, 10.0),
        );
        assert_eq!(single_only.recommended_mode, RecommendedMode::Single);
        assert!(single_only.best_split_plan.is_none());

        let low_threshold = optimize_basket_pure(
            "prof-of",
            &basket,
            &catalog,
            &[MarketChain::A101, MarketChain::Bim],
            &mk_settings(2, 25.0),
        );
        assert_eq!(low_threshold.recommended_mode, RecommendedMode::Split);
    }

    #[test]
    fn enforces_substitute_plus_minus_35_percent_bounds() {
        let target = mk_product("t", "Marka A Kaşar Peyniri 1000 Gr", "Marka A", "Peynir", UnitType::Gram, 1000.0);
        let basket = vec![mk_basket_item("b1", target.clone(), 1, false)];

        let p_low_ok = mk_product("ok-low", "Marka B Kaşar Peyniri 650 Gr", "Marka B", "Peynir", UnitType::Gram, 650.0);
        let p_high_ok = mk_product("ok-high", "Marka C Kaşar Peyniri 1350 Gr", "Marka C", "Peynir", UnitType::Gram, 1350.0);
        let p_low_bad = mk_product("bad-low", "Marka D Kaşar Peyniri 640 Gr", "Marka D", "Peynir", UnitType::Gram, 640.0);
        let p_high_bad = mk_product("bad-high", "Marka E Kaşar Peyniri 1360 Gr", "Marka E", "Peynir", UnitType::Gram, 1360.0);

        let catalog_ok = vec![
            ProductWithOffers { product: p_low_ok, offers: vec![mk_offer(MarketChain::A101, "a1", 260.0, UnitType::Gram, 650.0)], aktuel_badges: Vec::new() },
            ProductWithOffers { product: p_high_ok, offers: vec![mk_offer(MarketChain::Bim, "b1", 526.5, UnitType::Gram, 1350.0)], aktuel_badges: Vec::new() },
        ];
        let res_ok = optimize_basket_pure("p", &basket, &catalog_ok, &[MarketChain::A101, MarketChain::Bim], &mk_settings(2, 50.0));
        assert_eq!(res_ok.single_store_plans.len(), 2);
        assert!(res_ok.single_store_plans.iter().all(|pl| pl.assignments[0].is_substitute));

        let catalog_bad = vec![
            ProductWithOffers { product: p_low_bad, offers: vec![mk_offer(MarketChain::A101, "a1", 100.0, UnitType::Gram, 640.0)], aktuel_badges: Vec::new() },
            ProductWithOffers { product: p_high_bad, offers: vec![mk_offer(MarketChain::Bim, "b1", 100.0, UnitType::Gram, 1360.0)], aktuel_badges: Vec::new() },
        ];
        let res_bad = optimize_basket_pure("p", &basket, &catalog_bad, &[MarketChain::A101, MarketChain::Bim], &mk_settings(2, 50.0));
        assert!(res_bad.best_single_store.is_none());
        assert_eq!(res_bad.warnings[0].code, ErrorCode::OptPartialStock);
    }

    #[test]
    fn shrinkflation_guard_prefers_cheaper_unit_price_over_smaller_pack() {
        let target = mk_product("t", "Teksüt Kaşar Peyniri 700 Gr", "Teksüt", "Peynir", UnitType::Gram, 700.0);
        let small_expensive = mk_product("s", "Marka B Kaşar Peyniri 500 Gr", "Marka B", "Peynir", UnitType::Gram, 500.0);
        let basket = vec![mk_basket_item("b1", target.clone(), 1, false)];
        let catalog = vec![
            // BIM birebir 700g = 419 TL -> 598.57 TL/kg (comparable = 419.00)
            ProductWithOffers { product: target, offers: vec![mk_offer(MarketChain::Bim, "bim-1", 419.0, UnitType::Gram, 700.0)], aktuel_badges: Vec::new() },
            // A101 muadil 500g = 320 TL -> 640.00 TL/kg (comparable = 448.00)
            ProductWithOffers { product: small_expensive, offers: vec![mk_offer(MarketChain::A101, "a101-1", 320.0, UnitType::Gram, 500.0)], aktuel_badges: Vec::new() },
        ];

        let res = optimize_basket_pure("p", &basket, &catalog, &[MarketChain::Bim, MarketChain::A101], &mk_settings(2, 50.0));
        let best = res.best_single_store.expect("best single");
        assert_eq!(best.chains[0], MarketChain::Bim);
        assert!(!best.assignments[0].is_substitute);
        assert_eq!(best.assignments[0].comparable_cost_try, 419.0);
    }

    #[test]
    fn subtype_guard_picks_kasar_substitute_instead_of_cheaper_lor() {
        let target = mk_product("t", "Sütaş Kaşar Peyniri 500 Gr", "Sütaş", "Peynir", UnitType::Gram, 500.0);
        let lor = mk_product("lor", "Ekici Lor Peyniri 500 Gr", "Ekici", "Peynir", UnitType::Gram, 500.0);
        let kasar_sub = mk_product("ksub", "Teksüt Taze Kaşar Peyniri 500 Gr", "Teksüt", "Peynir", UnitType::Gram, 500.0);
        let basket = vec![mk_basket_item("b1", target, 1, false)];
        let catalog = vec![
            ProductWithOffers { product: lor, offers: vec![mk_offer(MarketChain::A101, "a1", 90.0, UnitType::Gram, 500.0)], aktuel_badges: Vec::new() },
            ProductWithOffers { product: kasar_sub, offers: vec![mk_offer(MarketChain::A101, "a1", 280.0, UnitType::Gram, 500.0)], aktuel_badges: Vec::new() },
        ];

        let res = optimize_basket_pure("p", &basket, &catalog, &[MarketChain::A101], &mk_settings(2, 50.0));
        let assigned = &res.best_single_store.expect("plan").assignments[0];
        assert!(assigned.is_substitute);
        assert_eq!(assigned.matched_product_key, "ksub");
    }

    #[test]
    fn emits_opt_partial_stock_and_keeps_missing_items_explicit() {
        let p1 = mk_product("p1", "Süt 1 L", "Sütaş", "Süt", UnitType::Milliliter, 1000.0);
        let p2 = mk_product("p2", "Özel Kahve 250 Gr", "X", "Kahve", UnitType::Gram, 250.0);
        let basket = vec![
            mk_basket_item("b1", p1.clone(), 1, false),
            mk_basket_item("b2", p2, 1, false),
        ];
        let catalog = vec![ProductWithOffers {
            product: p1,
            offers: vec![mk_offer(MarketChain::Bim, "b1", 40.0, UnitType::Milliliter, 1000.0)],
            aktuel_badges: Vec::new(),
        }];

        let res = optimize_basket_pure("p", &basket, &catalog, &[MarketChain::Bim], &mk_settings(2, 50.0));
        let best = res.best_single_store.expect("plan");
        assert_eq!(best.covered_count, 1);
        assert_eq!(best.missing_items.len(), 1);
        assert_eq!(best.missing_items[0].product_key, "p2");
        assert!(res.warnings.iter().any(|w| w.code == ErrorCode::OptPartialStock));
    }

    #[test]
    fn recommends_split_when_two_stores_cover_more_items_than_single_store() {
        let p1 = mk_product("p1", "Ürün 1 1000 Gr", "M", "K1", UnitType::Gram, 1000.0);
        let p2 = mk_product("p2", "Ürün 2 1000 Gr", "M", "K2", UnitType::Gram, 1000.0);
        let basket = vec![
            mk_basket_item("b1", p1.clone(), 1, false),
            mk_basket_item("b2", p2.clone(), 1, false),
        ];
        let catalog = vec![
            ProductWithOffers {
                product: p1,
                offers: vec![mk_offer(MarketChain::Bim, "b1", 100.0, UnitType::Gram, 1000.0)],
                aktuel_badges: Vec::new(),
            },
            ProductWithOffers {
                product: p2,
                offers: vec![mk_offer(MarketChain::Migros, "m1", 120.0, UnitType::Gram, 1000.0)],
                aktuel_badges: Vec::new(),
            },
        ];

        let res = optimize_basket_pure("p", &basket, &catalog, &[MarketChain::Bim, MarketChain::Migros], &mk_settings(2, 50.0));
        assert_eq!(res.recommended_mode, RecommendedMode::Split);
        assert_eq!(res.best_split_plan.expect("split").covered_count, 2);
        assert!(res.recommendation_reason.contains("eksik"));
    }

    #[test]
    fn blocks_cross_unit_type_substitute_and_tracks_unchecked_total_without_jumping_plan() {
        let gram_target = mk_product("g", "Peynir 500 Gr", "A", "Peynir", UnitType::Gram, 500.0);
        let ml_wrong = mk_product("m", "Peynir Sosu 500 Ml", "B", "Peynir", UnitType::Milliliter, 500.0);
        let piece_wrong = mk_product("pc", "Peynir 500 Adet", "C", "Peynir", UnitType::Piece, 500.0);

        let basket_mismatch = vec![mk_basket_item("b1", gram_target.clone(), 1, false)];
        let catalog_mismatch = vec![
            ProductWithOffers { product: ml_wrong, offers: vec![mk_offer(MarketChain::A101, "a1", 50.0, UnitType::Milliliter, 500.0)], aktuel_badges: Vec::new() },
            ProductWithOffers { product: piece_wrong, offers: vec![mk_offer(MarketChain::Bim, "b1", 50.0, UnitType::Piece, 500.0)], aktuel_badges: Vec::new() },
        ];
        let res_mm = optimize_basket_pure("p", &basket_mismatch, &catalog_mismatch, &[MarketChain::A101, MarketChain::Bim], &mk_settings(2, 50.0));
        assert!(res_mm.best_single_store.is_none());

        // is_checked = true toplam plani bozmaz, unchecked_total_try degerini dusurur
        let p1 = mk_product("p1", "Süt 1 L", "S", "Süt", UnitType::Milliliter, 1000.0);
        let p2 = mk_product("p2", "Yoğurt 1000 Gr", "S", "Yoğurt", UnitType::Gram, 1000.0);
        let basket_chk = vec![
            mk_basket_item("b1", p1.clone(), 2, true),
            mk_basket_item("b2", p2.clone(), 1, false),
        ];
        let catalog_chk = vec![
            ProductWithOffers { product: p1, offers: vec![mk_offer(MarketChain::Bim, "b1", 40.0, UnitType::Milliliter, 1000.0)], aktuel_badges: Vec::new() },
            ProductWithOffers { product: p2, offers: vec![mk_offer(MarketChain::Bim, "b1", 70.0, UnitType::Gram, 1000.0)], aktuel_badges: Vec::new() },
        ];
        let res_chk = optimize_basket_pure("p", &basket_chk, &catalog_chk, &[MarketChain::Bim], &mk_settings(2, 50.0));
        let best = res_chk.best_single_store.expect("plan");
        assert_eq!(best.total_try, 150.0);
        assert_eq!(best.unchecked_total_try, 70.0);
        assert_eq!(best.breakdowns[0].item_count, 2);
        assert_eq!(best.breakdowns[0].unchecked_item_count, 1);
    }

    #[test]
    fn split_recommendation_reason_reports_actual_store_count_for_three_stores() {
        let p1 = mk_product("p1", "Ürün 1 1000 Gr", "M1", "K1", UnitType::Gram, 1000.0);
        let p2 = mk_product("p2", "Ürün 2 1000 Gr", "M2", "K2", UnitType::Gram, 1000.0);
        let p3 = mk_product("p3", "Ürün 3 1000 Gr", "M3", "K3", UnitType::Gram, 1000.0);
        let basket = vec![
            mk_basket_item("b1", p1.clone(), 1, false),
            mk_basket_item("b2", p2.clone(), 1, false),
            mk_basket_item("b3", p3.clone(), 1, false),
        ];
        // Her zincir 1 urunde 40 TL daha ucuz: en ucuz tek market = 260 TL, 3 market = 180 TL (80 TL tasarruf)
        let catalog = vec![
            ProductWithOffers {
                product: p1,
                offers: vec![
                    mk_offer(MarketChain::A101, "a1", 60.0, UnitType::Gram, 1000.0),
                    mk_offer(MarketChain::Bim, "b1", 100.0, UnitType::Gram, 1000.0),
                    mk_offer(MarketChain::Migros, "m1", 100.0, UnitType::Gram, 1000.0),
                ],
                aktuel_badges: Vec::new(),
            },
            ProductWithOffers {
                product: p2,
                offers: vec![
                    mk_offer(MarketChain::A101, "a1", 100.0, UnitType::Gram, 1000.0),
                    mk_offer(MarketChain::Bim, "b1", 60.0, UnitType::Gram, 1000.0),
                    mk_offer(MarketChain::Migros, "m1", 100.0, UnitType::Gram, 1000.0),
                ],
                aktuel_badges: Vec::new(),
            },
            ProductWithOffers {
                product: p3,
                offers: vec![
                    mk_offer(MarketChain::A101, "a1", 100.0, UnitType::Gram, 1000.0),
                    mk_offer(MarketChain::Bim, "b1", 100.0, UnitType::Gram, 1000.0),
                    mk_offer(MarketChain::Migros, "m1", 60.0, UnitType::Gram, 1000.0),
                ],
                aktuel_badges: Vec::new(),
            },
        ];

        let res = optimize_basket_pure(
            "p",
            &basket,
            &catalog,
            &[MarketChain::A101, MarketChain::Bim, MarketChain::Migros],
            &mk_settings(3, 50.0),
        );
        assert_eq!(res.recommended_mode, RecommendedMode::Split);
        let split = res.best_split_plan.expect("3-store split plan");
        assert_eq!(split.chains.len(), 3);
        assert!(
            res.recommendation_reason.contains("3 market öneriliyor"),
            "3 marketli planda gercek market sayisi yazmali, gelen: {}",
            res.recommendation_reason
        );
        assert!(
            !res.recommendation_reason.contains("2 market öneriliyor"),
            "3 marketli planda sabit '2 market' metni kalmamali"
        );
    }

    #[test]
    fn subtype_guard_rejects_unrelated_lor_when_chain_has_no_kasar() {
        let target = mk_product(
            "t-kasar",
            "Sütaş Kaşar Peyniri 500 Gr",
            "Sütaş",
            "Peynir",
            UnitType::Gram,
            500.0,
        );
        let lor = mk_product(
            "c-lor",
            "Ekici Lor Peyniri 500 Gr",
            "Ekici",
            "Peynir",
            UnitType::Gram,
            500.0,
        );
        let beyaz = mk_product(
            "c-beyaz",
            "İçim Beyaz Peynir 500 Gr",
            "İçim",
            "Peynir",
            UnitType::Gram,
            500.0,
        );
        let basket = vec![mk_basket_item("b1", target, 1, false)];
        let catalog = vec![
            ProductWithOffers {
                product: lor,
                offers: vec![mk_offer(MarketChain::A101, "a1", 90.0, UnitType::Gram, 500.0)],
                aktuel_badges: Vec::new(),
            },
            ProductWithOffers {
                product: beyaz,
                offers: vec![mk_offer(MarketChain::A101, "a1", 180.0, UnitType::Gram, 500.0)],
                aktuel_badges: Vec::new(),
            },
        ];

        let res = optimize_basket_pure(
            "p",
            &basket,
            &catalog,
            &[MarketChain::A101],
            &mk_settings(2, 50.0),
        );
        assert!(
            res.best_single_store.is_none(),
            "zincirde Kasar yokken Lor veya Beyaz Peynir muadil olarak secilmemeli"
        );
        assert!(
            res.warnings
                .iter()
                .any(|w| w.code == ErrorCode::OptPartialStock),
            "uyumsuz alt-tipler elendiginde urun eksik olarak raporlanmali"
        );
    }

    #[test]
    fn subtype_guard_allows_tost_peyniri_for_kasar_and_generic_milk_substitutes() {
        // 1. Kasar <-> Tost Peyniri esdeger muadil
        let target_kasar = mk_product(
            "t-kasar",
            "Sütaş Kaşar Peyniri 700 Gr",
            "Sütaş",
            "Peynir",
            UnitType::Gram,
            700.0,
        );
        let tost_sub = mk_product(
            "c-tost",
            "Teksüt Tost Peyniri 700 Gr",
            "Teksüt",
            "Peynir",
            UnitType::Gram,
            700.0,
        );
        let lor_only = mk_product(
            "c-lor",
            "Ekici Lor Peyniri 700 Gr",
            "Ekici",
            "Peynir",
            UnitType::Gram,
            700.0,
        );
        let basket_cheese = vec![mk_basket_item("b1", target_kasar, 1, false)];
        let catalog_cheese = vec![
            ProductWithOffers {
                product: lor_only,
                offers: vec![mk_offer(MarketChain::Bim, "b1", 110.0, UnitType::Gram, 700.0)],
                aktuel_badges: Vec::new(),
            },
            ProductWithOffers {
                product: tost_sub,
                offers: vec![mk_offer(MarketChain::Bim, "b1", 295.0, UnitType::Gram, 700.0)],
                aktuel_badges: Vec::new(),
            },
        ];
        let res_cheese = optimize_basket_pure(
            "p",
            &basket_cheese,
            &catalog_cheese,
            &[MarketChain::Bim],
            &mk_settings(2, 50.0),
        );
        let cheese_line = &res_cheese
            .best_single_store
            .expect("tost peyniri kasar muadili olmali")
            .assignments[0];
        assert!(cheese_line.is_substitute);
        assert_eq!(cheese_line.matched_product_key, "c-tost");

        // 2. Alt-tipsiz genel urun (Sut 1 L) -> sade sut, daha ucuz kakaolu sute tercih edilmeli
        let target_milk = mk_product(
            "t-sut",
            "Sütaş Tam Yağlı Süt 1 L",
            "Sütaş",
            "Süt",
            UnitType::Milliliter,
            1000.0,
        );
        let plain_milk = mk_product(
            "c-sut",
            "Dost Tam Yağlı Süt 1 L",
            "Dost",
            "Süt",
            UnitType::Milliliter,
            1000.0,
        );
        let choco_milk = mk_product(
            "c-kakaolu",
            "İçim Kakaolu Süt 1 L",
            "İçim",
            "Süt",
            UnitType::Milliliter,
            1000.0,
        );
        let basket_milk = vec![mk_basket_item("b2", target_milk, 1, false)];
        let catalog_milk = vec![
            ProductWithOffers {
                product: choco_milk,
                offers: vec![mk_offer(
                    MarketChain::Bim,
                    "b1",
                    32.0,
                    UnitType::Milliliter,
                    1000.0,
                )],
                aktuel_badges: Vec::new(),
            },
            ProductWithOffers {
                product: plain_milk,
                offers: vec![mk_offer(
                    MarketChain::Bim,
                    "b1",
                    39.0,
                    UnitType::Milliliter,
                    1000.0,
                )],
                aktuel_badges: Vec::new(),
            },
        ];
        let res_milk = optimize_basket_pure(
            "p",
            &basket_milk,
            &catalog_milk,
            &[MarketChain::Bim],
            &mk_settings(2, 50.0),
        );
        let milk_line = &res_milk
            .best_single_store
            .expect("genel sut muadili bulunmali")
            .assignments[0];
        assert!(milk_line.is_substitute);
        assert_eq!(milk_line.matched_product_key, "c-sut");
    }
}
