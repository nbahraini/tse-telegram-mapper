use std::collections::HashMap;
use regex::Regex;
use crate::telegram::ChannelMessage;

/// Extract Iranian stock symbols from messages.
/// Looks for #SYMBOL patterns (Persian or Latin, 2-15 chars).
pub fn extract_symbols(messages: &[ChannelMessage]) -> HashMap<String, usize> {
    let re = Regex::new(r"#([آ-یa-zA-Z0-9۰-۹]{2,15})").unwrap();
    let mut counts: HashMap<String, usize> = HashMap::new();

    for msg in messages {
        for cap in re.captures_iter(&msg.text) {
            if let Some(sym) = cap.get(1) {
                let symbol = sym.as_str().to_string();
                // Filter out common non-stock hashtags
                if is_likely_stock_symbol(&symbol) {
                    *counts.entry(symbol).or_insert(0) += 1;
                }
            }
        }
    }

    // Sort by frequency
    let mut sorted: Vec<_> = counts.into_iter().collect();
    sorted.sort_by(|a, b| b.1.cmp(&a.1));
    sorted.into_iter().collect()
}

fn is_likely_stock_symbol(sym: &str) -> bool {
    // Exclude common non-stock tags
    let blacklist = ["شاخص", "بورس", "دلار", "تتر", "بیت", "طلا", "نقره", "خبر", "سیگنال", "تحلیل"];
    !blacklist.iter().any(|b| sym.contains(b)) && sym.len() >= 2
}
