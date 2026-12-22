//! Parallel markets (بازارهای موازی): TSE index vs dollar, gold, coin,
//! euro, gold ounce and Bitcoin, with cycle analytics over time.
//!
//! Data: TGJU's public summary-table endpoint (the same one tgju.org's
//! history pages use), daily closes back to ~2011. Unofficial; cached to
//! `parallel-cache.json` beside the app so the view works offline after
//! the first fetch. Housing/car have no reliable daily series and are
//! deliberately excluded rather than faked.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarketSeries {
    pub slug: String,
    pub label: String,
    /// (gregorian date "YYYY/MM/DD", close)
    pub points: Vec<(String, f64)>,
}

pub const MARKETS: &[(&str, &str)] = &[
    ("bourse", "شاخص کل بورس"),
    ("price_dollar_rl", "دلار آزاد"),
    ("geram18", "طلای ۱۸ عیار"),
    ("sekee", "سکه امامی"),
    ("price_eur", "یورو"),
    ("ons", "انس طلا"),
    ("crypto-bitcoin", "بیت‌کوین"),
];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ParallelCache {
    pub fetched_at: String,
    pub series: Vec<MarketSeries>,
}

fn cache_path() -> PathBuf {
    if let Ok(p) = std::env::var("TSE_PARALLEL_FILE") {
        return PathBuf::from(p);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            return dir.join("parallel-cache.json");
        }
    }
    PathBuf::from("parallel-cache.json")
}

impl ParallelCache {
    pub fn load() -> Option<Self> {
        std::fs::read_to_string(cache_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
    }
    pub fn save(&self) {
        if let Ok(s) = serde_json::to_string(self) {
            let _ = std::fs::write(cache_path(), s);
        }
    }
}

fn parse_number(s: &str) -> Option<f64> {
    let cleaned: String = s
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
        .collect();
    cleaned.parse().ok()
}

/// Parse one TGJU summary-table response into (date, close) points.
/// Row shape: [open, low, high, close, change, change%, gregorian, jalali]
pub fn parse_tgju(data: &serde_json::Value) -> Vec<(String, f64)> {
    let mut out = Vec::new();
    if let Some(rows) = data.get("data").and_then(|v| v.as_array()) {
        for row in rows {
            if let Some(cells) = row.as_array() {
                if cells.len() >= 7 {
                    if let (Some(close_s), Some(date)) = (
                        cells[3].as_str(),
                        cells[6].as_str(),
                    ) {
                        if let Some(close) = parse_number(close_s) {
                            if close > 0.0 {
                                out.push((date.to_string(), close));
                            }
                        }
                    }
                }
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out.dedup_by(|a, b| a.0 == b.0);
    out
}

pub async fn fetch_all() -> Result<ParallelCache> {
    let client = reqwest::Client::builder()
        .user_agent("Mozilla/5.0 (TSE-Telegram-Mapper parallel markets)")
        .build()?;
    let mut series = Vec::new();
    let mut errors = Vec::new();
    for (slug, label) in MARKETS {
        let url = format!(
            "https://api.tgju.org/v1/market/indicator/summary-table-data/{slug}?lang=fa&order_dir=asc"
        );
        match client.get(&url).send().await {
            Ok(resp) => match resp.json::<serde_json::Value>().await {
                Ok(json) => {
                    let points = parse_tgju(&json);
                    if points.len() > 50 {
                        series.push(MarketSeries {
                            slug: slug.to_string(),
                            label: label.to_string(),
                            points,
                        });
                    } else {
                        errors.push(format!("{slug}: only {} points", points.len()));
                    }
                }
                Err(e) => errors.push(format!("{slug}: {e}")),
            },
            Err(e) => errors.push(format!("{slug}: {e}")),
        }
    }
    if series.is_empty() {
        anyhow::bail!("TGJU fetch failed for all markets: {}", errors.join("; "));
    }
    let cache = ParallelCache {
        fetched_at: chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(),
        series,
    };
    cache.save();
    Ok(cache)
}

/// Aligned view: union of dates in range, forward-filled closes.
pub struct Aligned {
    pub dates: Vec<String>,
    /// values[market][date_index]
    pub values: Vec<Vec<Option<f64>>>,
}

pub fn align(series: &[MarketSeries], years: Option<f64>) -> Aligned {
    let cutoff = years.map(|y| {
        let days = (y * 365.25) as i64;
        (chrono::Local::now().date_naive() - chrono::Duration::days(days))
            .format("%Y/%m/%d")
            .to_string()
    });
    let mut date_set = std::collections::BTreeSet::new();
    for s in series {
        for (d, _) in &s.points {
            if cutoff.as_deref().map(|c| d.as_str() >= c).unwrap_or(true) {
                date_set.insert(d.clone());
            }
        }
    }
    let dates: Vec<String> = date_set.into_iter().collect();
    let mut values = Vec::new();
    for s in series {
        let map: BTreeMap<&str, f64> =
            s.points.iter().map(|(d, v)| (d.as_str(), *v)).collect();
        // seed forward-fill with last value before the window
        let mut last: Option<f64> = None;
        if let Some(first) = dates.first() {
            for (d, v) in &s.points {
                if d < first {
                    last = Some(*v);
                } else {
                    break;
                }
            }
        }
        let mut col = Vec::with_capacity(dates.len());
        for d in &dates {
            if let Some(v) = map.get(d.as_str()) {
                last = Some(*v);
            }
            col.push(last);
        }
        values.push(col);
    }
    Aligned { dates, values }
}

/// Normalized to 100 at first available value.
pub fn normalized(col: &[Option<f64>]) -> Vec<(usize, f64)> {
    let base = col.iter().flatten().next().copied();
    match base {
        Some(b) if b > 0.0 => col
            .iter()
            .enumerate()
            .filter_map(|(i, v)| v.map(|v| (i, v / b * 100.0)))
            .collect(),
        _ => Vec::new(),
    }
}

/// Rolling return % over `window` aligned steps.
pub fn rolling_return(col: &[Option<f64>], window: usize) -> Vec<(usize, f64)> {
    let mut out = Vec::new();
    for i in window..col.len() {
        if let (Some(now), Some(then)) = (col[i], col[i - window]) {
            if then > 0.0 {
                out.push((i, (now / then - 1.0) * 100.0));
            }
        }
    }
    out
}

/// Return % over the last `steps` aligned points.
pub fn trailing_return(col: &[Option<f64>], steps: usize) -> Option<f64> {
    let vals: Vec<f64> = col.iter().flatten().copied().collect();
    if vals.len() <= steps {
        return None;
    }
    let now = *vals.last()?;
    let then = vals[vals.len() - 1 - steps];
    if then > 0.0 {
        Some((now / then - 1.0) * 100.0)
    } else {
        None
    }
}

fn daily_log_returns(col: &[Option<f64>]) -> Vec<Option<f64>> {
    let mut out = vec![None; col.len()];
    for i in 1..col.len() {
        if let (Some(now), Some(prev)) = (col[i], col[i - 1]) {
            if now > 0.0 && prev > 0.0 && now != prev {
                out[i] = Some((now / prev).ln());
            }
        }
    }
    out
}

/// Pearson correlation of daily log returns (only days both moved).
pub fn correlation(a: &[Option<f64>], b: &[Option<f64>]) -> Option<f64> {
    let ra = daily_log_returns(a);
    let rb = daily_log_returns(b);
    let pairs: Vec<(f64, f64)> = ra
        .iter()
        .zip(rb.iter())
        .filter_map(|(x, y)| match (x, y) {
            (Some(x), Some(y)) => Some((*x, *y)),
            _ => None,
        })
        .collect();
    pearson(&pairs)
}

fn pearson(pairs: &[(f64, f64)]) -> Option<f64> {
    if pairs.len() < 30 {
        return None;
    }
    let n = pairs.len() as f64;
    let mx = pairs.iter().map(|p| p.0).sum::<f64>() / n;
    let my = pairs.iter().map(|p| p.1).sum::<f64>() / n;
    let (mut sxy, mut sxx, mut syy) = (0.0, 0.0, 0.0);
    for (x, y) in pairs {
        sxy += (x - mx) * (y - my);
        sxx += (x - mx).powi(2);
        syy += (y - my).powi(2);
    }
    if sxx <= 0.0 || syy <= 0.0 {
        return None;
    }
    Some(sxy / (sxx.sqrt() * syy.sqrt()))
}

/// Best lead-lag: correlation of `leader` returns with `follower`
/// returns shifted by lag steps (positive lag = leader moves first).
pub fn best_lag(
    leader: &[Option<f64>],
    follower: &[Option<f64>],
    max_lag: usize,
) -> Option<(usize, f64)> {
    let rl = daily_log_returns(leader);
    let rf = daily_log_returns(follower);
    let mut best: Option<(usize, f64)> = None;
    for lag in 0..=max_lag {
        let pairs: Vec<(f64, f64)> = (0..rl.len().saturating_sub(lag))
            .filter_map(|i| match (rl[i], rf[i + lag]) {
                (Some(x), Some(y)) => Some((x, y)),
                _ => None,
            })
            .collect();
        if let Some(c) = pearson(&pairs) {
            if best.map(|(_, bc)| c > bc).unwrap_or(true) {
                best = Some((lag, c));
            }
        }
    }
    best
}

/// Cycle phase label from 3-month return rank among markets.
pub fn phase_label(rank: usize, total: usize) -> &'static str {
    if total <= 1 {
        return "—";
    }
    let frac = rank as f64 / (total - 1) as f64;
    if frac <= 0.2 {
        "Leading (پیشتاز)"
    } else if frac <= 0.45 {
        "Rising (در حال رشد)"
    } else if frac <= 0.7 {
        "Cooling (در حال سرد شدن)"
    } else {
        "Lagging (عقب‌مانده)"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tgju_rows() {
        let json = serde_json::json!({"data": [
            ["100","90","110","105","5","1%","2026/01/02","1404/10/12"],
            ["105","100","115","112","7","1%","2026/01/03","1404/10/13"],
            ["bad","x","x","x","-","-","2026/01/04","1404/10/14"]
        ]});
        let pts = parse_tgju(&json);
        assert_eq!(pts.len(), 2);
        assert_eq!(pts[1].1, 112.0);
    }

    #[test]
    fn correlation_and_lag() {
        // follower = leader shifted by 3 steps
        let leader: Vec<Option<f64>> = (0..200)
            .map(|i| Some(100.0 * (1.0 + 0.01 * ((i as f64) * 0.7).sin())))
            .collect();
        let mut follower = vec![Some(100.0); 3];
        follower.extend(leader[..197].iter().copied());
        let (lag, corr) = best_lag(&leader, &follower, 10).unwrap();
        assert_eq!(lag, 3);
        assert!(corr > 0.99);
    }

    #[test]
    fn trailing_and_rolling() {
        let col: Vec<Option<f64>> = (0..100).map(|i| Some(100.0 + i as f64)).collect();
        let r = trailing_return(&col, 10).unwrap();
        assert!((r - (199.0 / 189.0 - 1.0) * 100.0).abs() < 0.01);
        assert_eq!(rolling_return(&col, 90).len(), 10);
    }
}
