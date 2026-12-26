use crate::domain::models::{UnitPriceBasis, UnitType};
use regex::Regex;
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NormalizedQuantity {
    pub unit_type: UnitType,
    pub net_quantity: Option<f64>,
    pub pack_count: u32,
}

impl NormalizedQuantity {
    pub const fn unknown() -> Self {
        Self {
            unit_type: UnitType::Unknown,
            net_quantity: None,
            pack_count: 1,
        }
    }
}

/// Turkce karakterleri ve diakritikleri ASCII kucuk harfe katlar:
/// i/I/İ/ı -> i, s/ş/Ş -> s, g/ğ/Ğ -> g, u/ü/Ü -> u, o/ö/Ö -> o, c/ç/Ç -> c.
/// SQLite FTS5 `unicode61 remove_diacritics 2` noktasiz `ı` harfini katlamadigi icin
/// hem `canonical_name` hem de FTS5 arama sorgulari bu fonksiyondan gecer.
pub fn fold_turkish_ascii(input: &str) -> String {
    let mut folded = String::with_capacity(input.len());
    let mut prev_space = true;

    for ch in input.chars() {
        // Combining dot above (İ -> i + \u{0307} normalizasyonu)
        if ch == '\u{0307}' {
            continue;
        }

        let mapped = match ch {
            'ı' | 'I' | 'İ' | 'i' => Some('i'),
            'ş' | 'Ş' | 's' | 'S' => Some('s'),
            'ğ' | 'Ğ' | 'g' | 'G' => Some('g'),
            'ü' | 'Ü' | 'u' | 'U' => Some('u'),
            'ö' | 'Ö' | 'o' | 'O' => Some('o'),
            'ç' | 'Ç' | 'c' | 'C' => Some('c'),
            'â' | 'Â' | 'à' | 'À' | 'á' | 'Á' | 'ä' | 'Ä' => Some('a'),
            'î' | 'Î' | 'í' | 'Í' | 'ì' | 'Ì' => Some('i'),
            'û' | 'Û' | 'ú' | 'Ú' | 'ù' | 'Ù' => Some('u'),
            c if c.is_ascii_alphanumeric() => Some(c.to_ascii_lowercase()),
            c if c.is_alphanumeric() => c.to_lowercase().next(),
            _ => None,
        };

        match mapped {
            Some(c) => {
                folded.push(c);
                prev_space = false;
            }
            None => {
                if !prev_space {
                    folded.push(' ');
                    prev_space = true;
                }
            }
        }
    }

    if folded.ends_with(' ') {
        folded.pop();
    }
    folded
}

/// FTS5 icin guvenli arama token'lari uretir (ASCII katlanmis).
pub fn tokenize_for_fts(query: &str) -> Vec<String> {
    fold_turkish_ascii(query)
        .split_whitespace()
        .filter(|tok| !tok.is_empty())
        .map(|tok| tok.to_string())
        .collect()
}

fn percent_prefix_re() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"%\s*\d+(?:[.,]\d+)?\s*(?:yagli|yag|sut|tam)?").ok()
    })
    .as_ref()
}

fn percent_suffix_re() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\d+(?:[.,]\d+)?\s*%").ok())
        .as_ref()
}

fn multipack_x_re() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)\b(\d{1,3})\s*[x×*]\s*(\d+(?:[.,]\d+)?)\s*(kg|kilo|kilogram|gr|gram|g|lt|litre|liter|l|cl|ml|mililitre|adet|yaprak|rulo)\b",
        )
        .ok()
    })
    .as_ref()
}

fn multipack_li_with_unit_re() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)\b(\d{1,3})\s*['’]?\s*(?:li|lu|pak|paket)\s+(\d+(?:[.,]\d+)?)\s*(kg|kilo|kilogram|gr|gram|g|lt|litre|liter|l|cl|ml|mililitre|adet|yaprak|rulo)\b",
        )
        .ok()
    })
    .as_ref()
}

fn single_unit_re() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)\b(\d+(?:[.,]\d+)?)\s*(kg|kilo|kilogram|gr|gram|g|lt|litre|liter|l|cl|ml|mililitre|adet|ad|yaprak|rulo)\b",
        )
        .ok()
    })
    .as_ref()
}

fn count_pack_re() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\b(\d{1,3})\s*(?:['’]\s*)?(?:li|lu)\b").ok()
    })
    .as_ref()
}

fn clean_text_for_quantity(input: &str) -> String {
    let mut s = fold_turkish_ascii_preserve_markers(input);
    if let Some(re) = percent_prefix_re() {
        s = re.replace_all(&s, " ").into_owned();
    }
    if let Some(re) = percent_suffix_re() {
        s = re.replace_all(&s, " ").into_owned();
    }
    s
}

/// Sayisal ayristirma icin ondalik nokta/virgul, carpi ve % isaretlerini koruyarak Turkce katlama yapar.
fn fold_turkish_ascii_preserve_markers(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if ch == '\u{0307}' {
            continue;
        }
        match ch {
            'ı' | 'I' | 'İ' | 'i' => out.push('i'),
            'ş' | 'Ş' => out.push('s'),
            'ğ' | 'Ğ' => out.push('g'),
            'ü' | 'Ü' => out.push('u'),
            'ö' | 'Ö' => out.push('o'),
            'ç' | 'Ç' => out.push('c'),
            '×' => out.push('x'),
            '’' => out.push('\''),
            c => {
                for lc in c.to_lowercase() {
                    out.push(lc);
                }
            }
        }
    }
    out
}

fn parse_tr_number(raw: &str) -> Option<f64> {
    let cleaned = raw.trim().replace(',', ".");
    let value = cleaned.parse::<f64>().ok()?;
    if value.is_finite() && value > 0.0 {
        Some(value)
    } else {
        None
    }
}

fn convert_unit(value: f64, raw_unit: &str) -> (UnitType, f64) {
    match raw_unit.trim().to_ascii_lowercase().as_str() {
        "kg" | "kilo" | "kilogram" => (UnitType::Gram, value * 1000.0),
        "g" | "gr" | "gram" => (UnitType::Gram, value),
        "l" | "lt" | "litre" | "liter" => (UnitType::Milliliter, value * 1000.0),
        "cl" => (UnitType::Milliliter, value * 10.0),
        "ml" | "mililitre" => (UnitType::Milliliter, value),
        "adet" | "ad" | "yaprak" | "rulo" => (UnitType::Piece, value),
        _ => (UnitType::Unknown, value),
    }
}

fn parse_single_source(raw: &str) -> Option<NormalizedQuantity> {
    let cleaned = clean_text_for_quantity(raw);
    if cleaned.trim().is_empty() {
        return None;
    }

    // 1. "2x250 gr", "4 x 1 L", "3x131 g"
    if let Some(re) = multipack_x_re() {
        if let Some(caps) = re.captures(&cleaned) {
            let count = caps.get(1)?.as_str().parse::<u32>().ok()?;
            let each = parse_tr_number(caps.get(2)?.as_str())?;
            let unit_raw = caps.get(3)?.as_str();
            let (unit_type, each_base) = convert_unit(each, unit_raw);
            if count > 0 && unit_type != UnitType::Unknown {
                return Some(NormalizedQuantity {
                    unit_type,
                    net_quantity: Some(round_qty(each_base * f64::from(count))),
                    pack_count: count,
                });
            }
        }
    }

    // 2. "6'lı 200 ml", "4 lu 1 L"
    if let Some(re) = multipack_li_with_unit_re() {
        if let Some(caps) = re.captures(&cleaned) {
            let count = caps.get(1)?.as_str().parse::<u32>().ok()?;
            let each = parse_tr_number(caps.get(2)?.as_str())?;
            let unit_raw = caps.get(3)?.as_str();
            let (unit_type, each_base) = convert_unit(each, unit_raw);
            if count > 0 && unit_type != UnitType::Unknown {
                return Some(NormalizedQuantity {
                    unit_type,
                    net_quantity: Some(round_qty(each_base * f64::from(count))),
                    pack_count: count,
                });
            }
        }
    }

    // 3. Tekil miktar + opsiyonel paket adedi ("12'li rulo", "16 rulo", "700 gr", "1,5 L")
    if let Some(re) = single_unit_re() {
        if let Some(caps) = re.captures(&cleaned) {
            let amount = parse_tr_number(caps.get(1)?.as_str())?;
            let unit_raw = caps.get(2)?.as_str();
            let (unit_type, base_amount) = convert_unit(amount, unit_raw);
            if unit_type != UnitType::Unknown {
                let pack_count = if unit_type == UnitType::Piece {
                    1
                } else {
                    1
                };
                return Some(NormalizedQuantity {
                    unit_type,
                    net_quantity: Some(round_qty(base_amount)),
                    pack_count,
                });
            }
        }
    }

    // 4. Yalnızca "'lı/'li/'lu/'lü" ("30'lu yumurta", "12'li")
    if let Some(re) = count_pack_re() {
        if let Some(caps) = re.captures(&cleaned) {
            let count = caps.get(1)?.as_str().parse::<u32>().ok()?;
            if count > 0 {
                return Some(NormalizedQuantity {
                    unit_type: UnitType::Piece,
                    net_quantity: Some(f64::from(count)),
                    pack_count: count,
                });
            }
        }
    }

    None
}

fn round_qty(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

fn round_price(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

/// Oncelikli kaynak (or. API `refinedVolumeOrWeight`) ve urun basligindan normalize miktar cikarir.
/// Baslikta coklu paket bilgisi (`2x250 gr`, `6'lı 200 ml`) varsa ve birincil alan sadece tekil
/// veya bos geldiyse basliktaki coklu pakete oncelik verilir.
pub fn parse_quantity(primary: Option<&str>, fallback_title: &str) -> NormalizedQuantity {
    let from_title = parse_single_source(fallback_title);
    let from_primary = primary.and_then(parse_single_source);

    match (from_primary, from_title) {
        (Some(p), Some(t)) if p.pack_count == 1 && t.pack_count > 1 && p.unit_type == t.unit_type => t,
        (Some(p), Some(t))
            if p.unit_type == UnitType::Piece && t.unit_type != UnitType::Piece && t.unit_type != UnitType::Unknown =>
        {
            t
        }
        (Some(p), _) => p,
        (None, Some(t)) => t,
        (None, None) => NormalizedQuantity::unknown(),
    }
}

/// Paket fiyati ve normalize miktardan birim fiyati (`TL/kg`, `TL/L`, `TL/adet`) hesaplar.
pub fn compute_unit_price(
    price_try: f64,
    qty: &NormalizedQuantity,
) -> (Option<f64>, Option<UnitPriceBasis>) {
    if !price_try.is_finite() || price_try < 0.0 {
        return (None, None);
    }

    let Some(net) = qty.net_quantity else {
        return (None, None);
    };
    if !net.is_finite() || net <= 0.0 {
        return (None, None);
    }

    match qty.unit_type {
        UnitType::Gram => (Some(round_price(price_try / (net / 1000.0))), Some(UnitPriceBasis::Kg)),
        UnitType::Milliliter => (
            Some(round_price(price_try / (net / 1000.0))),
            Some(UnitPriceBasis::L),
        ),
        UnitType::Piece => (Some(round_price(price_try / net)), Some(UnitPriceBasis::Piece)),
        UnitType::Unknown => (None, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_turkish_characters_and_diacritics_to_ascii() {
        assert_eq!(fold_turkish_ascii("Kaşar Peyniri"), "kasar peyniri");
        assert_eq!(fold_turkish_ascii("Ispanak"), "ispanak");
        assert_eq!(fold_turkish_ascii("İncir & Üzüm"), "incir uzum");
        assert_eq!(fold_turkish_ascii("SÜT 1L"), "sut 1l");
        assert_eq!(fold_turkish_ascii("ÇİĞ KÖFTE"), "cig kofte");
        assert_eq!(fold_turkish_ascii("Yoğurt / Şeker"), "yogurt seker");
        assert_eq!(tokenize_for_fts("Tam Yağlı Kaşar!"), vec!["tam", "yagli", "kasar"]);
    }

    #[test]
    fn golden_turkish_product_labels_22_cases() {
        struct Case {
            primary: Option<&'static str>,
            title: &'static str,
            price: f64,
            unit_type: UnitType,
            net_qty: f64,
            pack_count: u32,
            unit_price: f64,
            basis: UnitPriceBasis,
        }

        let cases = [
            Case {
                primary: Some("700 GR"),
                title: "Teksüt Kaşar Peyniri 700 Gr",
                price: 419.0,
                unit_type: UnitType::Gram,
                net_qty: 700.0,
                pack_count: 1,
                unit_price: 598.57,
                basis: UnitPriceBasis::Kg,
            },
            Case {
                primary: Some("1 KG"),
                title: "Yörsan Tam Yağlı Taze Kaşar Peyniri 1 Kg",
                price: 449.0,
                unit_type: UnitType::Gram,
                net_qty: 1000.0,
                pack_count: 1,
                unit_price: 449.0,
                basis: UnitPriceBasis::Kg,
            },
            Case {
                primary: None,
                title: "Sütaş %3,3 Yağlı UHT Süt 1 L",
                price: 42.5,
                unit_type: UnitType::Milliliter,
                net_qty: 1000.0,
                pack_count: 1,
                unit_price: 42.5,
                basis: UnitPriceBasis::L,
            },
            Case {
                primary: None,
                title: "Pınar Yarım Yağlı %1,5 Süt 4 x 1 L",
                price: 148.0,
                unit_type: UnitType::Milliliter,
                net_qty: 4000.0,
                pack_count: 4,
                unit_price: 37.0,
                basis: UnitPriceBasis::L,
            },
            Case {
                primary: None,
                title: "İçim %45 Yağlı Tam Yağlı Beyaz Peynir 2x250 gr",
                price: 165.0,
                unit_type: UnitType::Gram,
                net_qty: 500.0,
                pack_count: 2,
                unit_price: 330.0,
                basis: UnitPriceBasis::Kg,
            },
            Case {
                primary: Some("200 ML"),
                title: "Sek Kakaolu Süt 6'lı 200 ml",
                price: 96.0,
                unit_type: UnitType::Milliliter,
                net_qty: 1200.0,
                pack_count: 6,
                unit_price: 80.0,
                basis: UnitPriceBasis::L,
            },
            Case {
                primary: None,
                title: "Eti Burçak Bisküvi 3x131 g",
                price: 45.0,
                unit_type: UnitType::Gram,
                net_qty: 393.0,
                pack_count: 3,
                unit_price: 114.5,
                basis: UnitPriceBasis::Kg,
            },
            Case {
                primary: None,
                title: "Çaykur Rize Turist Çayı 1000 gr",
                price: 215.0,
                unit_type: UnitType::Gram,
                net_qty: 1000.0,
                pack_count: 1,
                unit_price: 215.0,
                basis: UnitPriceBasis::Kg,
            },
            Case {
                primary: None,
                title: "Yudum Ayçiçek Yağı 2 Lt",
                price: 189.9,
                unit_type: UnitType::Milliliter,
                net_qty: 2000.0,
                pack_count: 1,
                unit_price: 94.95,
                basis: UnitPriceBasis::L,
            },
            Case {
                primary: None,
                title: "Tariş Sızma Zeytinyağı 1,5 L",
                price: 480.0,
                unit_type: UnitType::Milliliter,
                net_qty: 1500.0,
                pack_count: 1,
                unit_price: 320.0,
                basis: UnitPriceBasis::L,
            },
            Case {
                primary: None,
                title: "Sırma Maden Suyu 6 li 200 ml",
                price: 36.0,
                unit_type: UnitType::Milliliter,
                net_qty: 1200.0,
                pack_count: 6,
                unit_price: 30.0,
                basis: UnitPriceBasis::L,
            },
            Case {
                primary: None,
                title: "Solo Bambu Katkılı Tuvalet Kağıdı 16 Rulo",
                price: 160.0,
                unit_type: UnitType::Piece,
                net_qty: 16.0,
                pack_count: 1,
                unit_price: 10.0,
                basis: UnitPriceBasis::Piece,
            },
            Case {
                primary: None,
                title: "Sleepy Yüzey Temizlik Havlusu 100 Yaprak",
                price: 75.0,
                unit_type: UnitType::Piece,
                net_qty: 100.0,
                pack_count: 1,
                unit_price: 0.75,
                basis: UnitPriceBasis::Piece,
            },
            Case {
                primary: None,
                title: "Gezen Tavuk M Boy Yumurta 15'li",
                price: 90.0,
                unit_type: UnitType::Piece,
                net_qty: 15.0,
                pack_count: 15,
                unit_price: 6.0,
                basis: UnitPriceBasis::Piece,
            },
            Case {
                primary: None,
                title: "Klasik Yumurta L Boy 30 Adet",
                price: 150.0,
                unit_type: UnitType::Piece,
                net_qty: 30.0,
                pack_count: 1,
                unit_price: 5.0,
                basis: UnitPriceBasis::Piece,
            },
            Case {
                primary: None,
                title: "Öncü Domates Salçası 830 gr",
                price: 49.5,
                unit_type: UnitType::Gram,
                net_qty: 830.0,
                pack_count: 1,
                unit_price: 59.64,
                basis: UnitPriceBasis::Kg,
            },
            Case {
                primary: None,
                title: "Barilla Burgu Makarna 500 g",
                price: 39.9,
                unit_type: UnitType::Gram,
                net_qty: 500.0,
                pack_count: 1,
                unit_price: 79.8,
                basis: UnitPriceBasis::Kg,
            },
            Case {
                primary: Some("500 GR"),
                title: "Sütaş Kaşar Peyniri 500 Gr",
                price: 360.0,
                unit_type: UnitType::Gram,
                net_qty: 500.0,
                pack_count: 1,
                unit_price: 720.0,
                basis: UnitPriceBasis::Kg,
            },
            Case {
                primary: None,
                title: "Coca-Cola Zero Sugar 33 cl",
                price: 33.0,
                unit_type: UnitType::Milliliter,
                net_qty: 330.0,
                pack_count: 1,
                unit_price: 100.0,
                basis: UnitPriceBasis::L,
            },
            Case {
                primary: None,
                title: "Nescafe Classic Kahve 2x100 gr",
                price: 240.0,
                unit_type: UnitType::Gram,
                net_qty: 200.0,
                pack_count: 2,
                unit_price: 1200.0,
                basis: UnitPriceBasis::Kg,
            },
            Case {
                primary: None,
                title: "Kızılay Erzincan Doğal %100 Kaynak Suyu 5 L",
                price: 25.0,
                unit_type: UnitType::Milliliter,
                net_qty: 5000.0,
                pack_count: 1,
                unit_price: 5.0,
                basis: UnitPriceBasis::L,
            },
            Case {
                primary: None,
                title: "İçim Rahat Laktozsuz 3,3% Yağlı Süt 500 ml",
                price: 29.0,
                unit_type: UnitType::Milliliter,
                net_qty: 500.0,
                pack_count: 1,
                unit_price: 58.0,
                basis: UnitPriceBasis::L,
            },
        ];

        assert!(cases.len() >= 20);
        for case in cases {
            let qty = parse_quantity(case.primary, case.title);
            assert_eq!(qty.unit_type, case.unit_type, "unit_type mismatch: {}", case.title);
            assert_eq!(qty.net_quantity, Some(case.net_qty), "net_qty mismatch: {}", case.title);
            assert_eq!(qty.pack_count, case.pack_count, "pack_count mismatch: {}", case.title);

            let (unit_price, basis) = compute_unit_price(case.price, &qty);
            assert_eq!(unit_price, Some(case.unit_price), "unit_price mismatch: {}", case.title);
            assert_eq!(basis, Some(case.basis), "basis mismatch: {}", case.title);
        }
    }

    #[test]
    fn ignores_fat_percentage_when_no_weight_present() {
        let qty = parse_quantity(None, "Özel Peynir %45 Yağlı");
        assert_eq!(qty.unit_type, UnitType::Unknown);
        assert_eq!(qty.net_quantity, None);
    }
}
