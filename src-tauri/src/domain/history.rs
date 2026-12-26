use crate::domain::models::{PriceHistoryPoint, PriceHistorySummary};

fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

/// Son `days` gunluk fiyat gecmisi noktalarindan ozet ve sahte indirim tespiti uretir.
/// Girdi noktalarinin `observed_at` alanina gore eskiden yeniye veya yeniden eskiye gelmesi fark etmez;
/// iceride en yeni kaydi `last_seen_at` ve `observed_at` sirasiyla belirler.
pub fn analyze_price_history(
    product_key: &str,
    days: u32,
    mut points: Vec<PriceHistoryPoint>,
) -> PriceHistorySummary {
    if points.is_empty() {
        return PriceHistorySummary {
            product_key: product_key.to_string(),
            days,
            min_30d: None,
            max_30d: None,
            avg_30d: None,
            latest_price_try: None,
            previous_price_try: None,
            change_percent: None,
            is_fake_discount: false,
            points,
        };
    }

    points.sort_by(|a, b| {
        a.observed_at
            .cmp(&b.observed_at)
            .then_with(|| a.last_seen_at.cmp(&b.last_seen_at))
            .then_with(|| a.id.cmp(&b.id))
    });

    let mut min_price = f64::INFINITY;
    let mut max_price = f64::NEG_INFINITY;
    let mut sum = 0.0_f64;

    for pt in &points {
        if pt.price_try < min_price {
            min_price = pt.price_try;
        }
        if pt.price_try > max_price {
            max_price = pt.price_try;
        }
        sum += pt.price_try;
    }

    let avg_price = sum / points.len() as f64;
    let latest = &points[points.len() - 1];
    let previous = if points.len() >= 2 {
        Some(&points[points.len() - 2])
    } else {
        None
    };

    let change_percent = previous.and_then(|prev| {
        if prev.price_try > 0.0 {
            Some(round2(((latest.price_try - prev.price_try) / prev.price_try) * 100.0))
        } else {
            None
        }
    });

    let is_above_avg = latest.price_try > avg_price + 0.005;
    let is_above_prev = previous
        .map(|prev| latest.price_try > prev.price_try + 0.005)
        .unwrap_or(false);
    let is_fake_discount = latest.is_discounted && (is_above_avg || is_above_prev);

    PriceHistorySummary {
        product_key: product_key.to_string(),
        days,
        min_30d: Some(round2(min_price)),
        max_30d: Some(round2(max_price)),
        avg_30d: Some(round2(avg_price)),
        latest_price_try: Some(round2(latest.price_try)),
        previous_price_try: previous.map(|p| round2(p.price_try)),
        change_percent,
        is_fake_discount,
        points,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::models::MarketChain;

    fn mk_point(id: &str, price: f64, is_discounted: bool, observed_at: &str) -> PriceHistoryPoint {
        PriceHistoryPoint {
            id: id.to_string(),
            product_key: "src:marketfiyati:0B9I".to_string(),
            store_id: "bim-O080".to_string(),
            chain: MarketChain::Bim,
            price_try: price,
            unit_price_try: None,
            unit_price_basis: None,
            is_discounted,
            observed_at: observed_at.to_string(),
            last_seen_at: observed_at.to_string(),
            source_adapter: "marketfiyati".to_string(),
        }
    }

    #[test]
    fn detects_fake_discount_when_discounted_price_exceeds_average_or_previous() {
        let summary = analyze_price_history(
            "src:marketfiyati:0B9I",
            30,
            vec![
                mk_point("1", 100.0, false, "2026-12-01T08:00:00Z"),
                mk_point("2", 120.0, true, "2026-12-10T08:00:00Z"),
            ],
        );
        assert_eq!(summary.min_30d, Some(100.0));
        assert_eq!(summary.max_30d, Some(120.0));
        assert_eq!(summary.avg_30d, Some(110.0));
        assert_eq!(summary.latest_price_try, Some(120.0));
        assert_eq!(summary.previous_price_try, Some(100.0));
        assert_eq!(summary.change_percent, Some(20.0));
        assert!(summary.is_fake_discount);
    }

    #[test]
    fn marks_genuine_discount_as_not_fake() {
        let summary = analyze_price_history(
            "src:marketfiyati:0B9I",
            30,
            vec![
                mk_point("1", 120.0, false, "2026-12-01T08:00:00Z"),
                mk_point("2", 110.0, false, "2026-12-05T08:00:00Z"),
                mk_point("3", 95.0, true, "2026-12-10T08:00:00Z"),
            ],
        );
        assert!(!summary.is_fake_discount);
        assert_eq!(summary.change_percent, Some(-13.64));
    }

    #[test]
    fn handles_empty_and_single_point_history() {
        let empty = analyze_price_history("p", 30, vec![]);
        assert_eq!(empty.min_30d, None);
        assert!(!empty.is_fake_discount);

        let single = analyze_price_history(
            "p",
            30,
            vec![mk_point("1", 89.9, true, "2026-12-10T08:00:00Z")],
        );
        assert_eq!(single.latest_price_try, Some(89.9));
        assert_eq!(single.previous_price_try, None);
        assert_eq!(single.change_percent, None);
        assert!(!single.is_fake_discount);
    }
}
