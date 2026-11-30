/// Technical indicators module.
/// Implements Wilder's RSI (Relative Strength Index).

/// Calculate the most recent RSI value from a slice of closing prices.
///
/// Prices must be in chronological order (oldest first).
/// Period is typically 14.
///
/// Returns `None` if there are not enough data points.
pub fn calculate_rsi(prices: &[f64], period: usize) -> Option<f64> {
    if period == 0 || prices.len() <= period {
        return None;
    }

    let mut gains = Vec::with_capacity(prices.len() - 1);
    let mut losses = Vec::with_capacity(prices.len() - 1);

    for window in prices.windows(2) {
        let change = window[1] - window[0];
        if change > 0.0 {
            gains.push(change);
            losses.push(0.0);
        } else {
            gains.push(0.0);
            losses.push(-change);
        }
    }

    if gains.len() < period {
        return None;
    }

    // Initial averages (simple mean of the first `period` changes)
    let mut avg_gain = gains[..period].iter().sum::<f64>() / period as f64;
    let mut avg_loss = losses[..period].iter().sum::<f64>() / period as f64;

    // Wilder's smoothing for subsequent periods
    for i in period..gains.len() {
        avg_gain = (avg_gain * (period as f64 - 1.0) + gains[i]) / period as f64;
        avg_loss = (avg_loss * (period as f64 - 1.0) + losses[i]) / period as f64;
    }

    if avg_loss == 0.0 {
        return Some(100.0);
    }

    let rs = avg_gain / avg_loss;
    let rsi = 100.0 - (100.0 / (1.0 + rs));

    Some(rsi)
}

/// Helper to classify RSI zones (common interpretation).
pub fn rsi_zone(rsi: f64) -> &'static str {
    if rsi >= 70.0 {
        "Overbought"
    } else if rsi <= 30.0 {
        "Oversold"
    } else if rsi >= 50.0 {
        "Bullish"
    } else {
        "Bearish"
    }
}

/// Simple Moving Average series.
/// Returns (index, value) pairs; the first value is at index `period - 1`.
pub fn sma_series(prices: &[f64], period: usize) -> Vec<(usize, f64)> {
    if period == 0 || prices.len() < period {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(prices.len() - period + 1);
    let mut sum: f64 = prices[..period].iter().sum();
    out.push((period - 1, sum / period as f64));
    for i in period..prices.len() {
        sum += prices[i] - prices[i - period];
        out.push((i, sum / period as f64));
    }
    out
}

/// Exponential Moving Average series, seeded with the SMA of the first
/// `period` prices. Returns (index, value) pairs starting at index `period - 1`.
pub fn ema_series(prices: &[f64], period: usize) -> Vec<(usize, f64)> {
    if period == 0 || prices.len() < period {
        return Vec::new();
    }
    let k = 2.0 / (period as f64 + 1.0);
    let mut ema: f64 = prices[..period].iter().sum::<f64>() / period as f64;
    let mut out = Vec::with_capacity(prices.len() - period + 1);
    out.push((period - 1, ema));
    for i in period..prices.len() {
        ema = prices[i] * k + ema * (1.0 - k);
        out.push((i, ema));
    }
    out
}

/// Bollinger Bands series: (upper, middle, lower), each (index, value) pairs.
/// Middle is the SMA(period); bands are `mult` population standard deviations away.
pub fn bollinger_series(
    prices: &[f64],
    period: usize,
    mult: f64,
) -> (Vec<(usize, f64)>, Vec<(usize, f64)>, Vec<(usize, f64)>) {
    let mid = sma_series(prices, period);
    let mut upper = Vec::with_capacity(mid.len());
    let mut lower = Vec::with_capacity(mid.len());
    for &(i, m) in &mid {
        let window = &prices[i + 1 - period..=i];
        let var = window.iter().map(|p| (p - m) * (p - m)).sum::<f64>() / period as f64;
        let sd = var.sqrt();
        upper.push((i, m + mult * sd));
        lower.push((i, m - mult * sd));
    }
    (upper, mid, lower)
}

/// MACD series: (macd, signal, histogram), each (index, value) pairs aligned
/// to price indexes. MACD = EMA(fast) - EMA(slow); signal = EMA of MACD.
pub fn macd_series(
    prices: &[f64],
    fast: usize,
    slow: usize,
    signal_period: usize,
) -> (Vec<(usize, f64)>, Vec<(usize, f64)>, Vec<(usize, f64)>) {
    if fast == 0 || slow <= fast || prices.len() < slow {
        return (Vec::new(), Vec::new(), Vec::new());
    }
    let ema_fast = ema_series(prices, fast);
    let ema_slow = ema_series(prices, slow);
    // Align: ema_slow starts at index slow-1; ema_fast covers it from there.
    let fast_offset = slow - fast; // position in ema_fast of index slow-1
    let mut macd = Vec::with_capacity(ema_slow.len());
    for (j, &(i, s)) in ema_slow.iter().enumerate() {
        let f = ema_fast[fast_offset + j].1;
        macd.push((i, f - s));
    }
    // Signal: EMA over the MACD values, seeded by their SMA.
    let macd_values: Vec<f64> = macd.iter().map(|&(_, v)| v).collect();
    let sig_ema = ema_series(&macd_values, signal_period);
    let mut signal = Vec::with_capacity(sig_ema.len());
    let mut hist = Vec::with_capacity(sig_ema.len());
    for (pos, v) in sig_ema {
        let price_idx = macd[pos].0;
        signal.push((price_idx, v));
        hist.push((price_idx, macd[pos].1 - v));
    }
    (macd, signal, hist)
}

/// Average True Range (Wilder smoothing). (index, value) pairs.
pub fn atr_series(highs: &[f64], lows: &[f64], closes: &[f64], period: usize) -> Vec<(usize, f64)> {
    let n = closes.len();
    if period == 0 || n <= period {
        return Vec::new();
    }
    let mut trs = Vec::with_capacity(n - 1);
    for i in 1..n {
        let hl = highs[i] - lows[i];
        let hc = (highs[i] - closes[i - 1]).abs();
        let lc = (lows[i] - closes[i - 1]).abs();
        trs.push(hl.max(hc).max(lc));
    }
    let mut atr: f64 = trs[..period].iter().sum::<f64>() / period as f64;
    let mut out = vec![(period, atr)];
    for i in period..trs.len() {
        atr = (atr * (period as f64 - 1.0) + trs[i]) / period as f64;
        out.push((i + 1, atr));
    }
    out
}

/// Stochastic oscillator: (%K, %D) series, %D is the SMA of %K.
pub fn stochastic_series(
    highs: &[f64],
    lows: &[f64],
    closes: &[f64],
    k_period: usize,
    d_period: usize,
) -> (Vec<(usize, f64)>, Vec<(usize, f64)>) {
    let n = closes.len();
    if k_period == 0 || n < k_period {
        return (Vec::new(), Vec::new());
    }
    let mut k = Vec::new();
    for i in (k_period - 1)..n {
        let hh = highs[i + 1 - k_period..=i].iter().cloned().fold(f64::MIN, f64::max);
        let ll = lows[i + 1 - k_period..=i].iter().cloned().fold(f64::MAX, f64::min);
        let v = if hh > ll { (closes[i] - ll) / (hh - ll) * 100.0 } else { 50.0 };
        k.push((i, v));
    }
    let k_vals: Vec<f64> = k.iter().map(|&(_, v)| v).collect();
    let d_sma = sma_series(&k_vals, d_period);
    let d = d_sma
        .into_iter()
        .map(|(pos, v)| (k[pos].0, v))
        .collect();
    (k, d)
}

/// Commodity Channel Index series.
pub fn cci_series(highs: &[f64], lows: &[f64], closes: &[f64], period: usize) -> Vec<(usize, f64)> {
    let n = closes.len();
    if period == 0 || n < period {
        return Vec::new();
    }
    let tp: Vec<f64> = (0..n).map(|i| (highs[i] + lows[i] + closes[i]) / 3.0).collect();
    let sma = sma_series(&tp, period);
    sma.into_iter()
        .map(|(i, m)| {
            let window = &tp[i + 1 - period..=i];
            let mean_dev = window.iter().map(|v| (v - m).abs()).sum::<f64>() / period as f64;
            let v = if mean_dev > 0.0 { (tp[i] - m) / (0.015 * mean_dev) } else { 0.0 };
            (i, v)
        })
        .collect()
}

/// Williams %R series (values in [-100, 0]).
pub fn williams_r_series(
    highs: &[f64],
    lows: &[f64],
    closes: &[f64],
    period: usize,
) -> Vec<(usize, f64)> {
    let n = closes.len();
    if period == 0 || n < period {
        return Vec::new();
    }
    let mut out = Vec::new();
    for i in (period - 1)..n {
        let hh = highs[i + 1 - period..=i].iter().cloned().fold(f64::MIN, f64::max);
        let ll = lows[i + 1 - period..=i].iter().cloned().fold(f64::MAX, f64::min);
        let v = if hh > ll { (hh - closes[i]) / (hh - ll) * -100.0 } else { -50.0 };
        out.push((i, v));
    }
    out
}

/// Rate of Change series, in percent.
pub fn roc_series(closes: &[f64], period: usize) -> Vec<(usize, f64)> {
    if period == 0 || closes.len() <= period {
        return Vec::new();
    }
    (period..closes.len())
        .map(|i| {
            let prev = closes[i - period];
            let v = if prev != 0.0 { (closes[i] - prev) / prev * 100.0 } else { 0.0 };
            (i, v)
        })
        .collect()
}

/// On-Balance Volume series (cumulative).
pub fn obv_series(closes: &[f64], volumes: &[f64]) -> Vec<(usize, f64)> {
    let n = closes.len().min(volumes.len());
    if n == 0 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(n);
    let mut obv = 0.0;
    out.push((0, obv));
    for i in 1..n {
        if closes[i] > closes[i - 1] {
            obv += volumes[i];
        } else if closes[i] < closes[i - 1] {
            obv -= volumes[i];
        }
        out.push((i, obv));
    }
    out
}

/// Cumulative VWAP over the loaded window (typical price × volume).
pub fn vwap_series(
    highs: &[f64],
    lows: &[f64],
    closes: &[f64],
    volumes: &[f64],
) -> Vec<(usize, f64)> {
    let n = closes.len().min(volumes.len());
    let mut out = Vec::with_capacity(n);
    let mut pv = 0.0;
    let mut vol = 0.0;
    for i in 0..n {
        let tp = (highs[i] + lows[i] + closes[i]) / 3.0;
        pv += tp * volumes[i];
        vol += volumes[i];
        if vol > 0.0 {
            out.push((i, pv / vol));
        }
    }
    out
}

/// Donchian Channels: (upper, lower, mid) over `period`.
pub fn donchian_series(
    highs: &[f64],
    lows: &[f64],
    period: usize,
) -> (Vec<(usize, f64)>, Vec<(usize, f64)>, Vec<(usize, f64)>) {
    let n = highs.len().min(lows.len());
    if period == 0 || n < period {
        return (Vec::new(), Vec::new(), Vec::new());
    }
    let mut up = Vec::new();
    let mut lo = Vec::new();
    let mut mid = Vec::new();
    for i in (period - 1)..n {
        let hh = highs[i + 1 - period..=i].iter().cloned().fold(f64::MIN, f64::max);
        let ll = lows[i + 1 - period..=i].iter().cloned().fold(f64::MAX, f64::min);
        up.push((i, hh));
        lo.push((i, ll));
        mid.push((i, (hh + ll) / 2.0));
    }
    (up, lo, mid)
}

/// Classic floor-trader pivot points from a previous period's high/low/close.
#[derive(Debug, Clone, Copy)]
pub struct PivotPoints {
    pub p: f64,
    pub r1: f64,
    pub r2: f64,
    pub r3: f64,
    pub s1: f64,
    pub s2: f64,
    pub s3: f64,
}

pub fn pivot_points(prev_high: f64, prev_low: f64, prev_close: f64) -> PivotPoints {
    let p = (prev_high + prev_low + prev_close) / 3.0;
    let range = prev_high - prev_low;
    PivotPoints {
        p,
        r1: 2.0 * p - prev_low,
        r2: p + range,
        r3: prev_high + 2.0 * (p - prev_low),
        s1: 2.0 * p - prev_high,
        s2: p - range,
        s3: prev_low - 2.0 * (prev_high - p),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rsi_insufficient_data() {
        let prices = vec![100.0, 101.0, 102.0];
        assert!(calculate_rsi(&prices, 14).is_none());
    }

    #[test]
    fn test_rsi_all_gains() {
        // Strong uptrend should produce high RSI
        let prices: Vec<f64> = (0..20).map(|i| 100.0 + i as f64).collect();
        let rsi = calculate_rsi(&prices, 14).unwrap();
        assert!(rsi > 90.0, "Expected high RSI, got {}", rsi);
    }

    #[test]
    fn test_rsi_all_losses() {
        // Strong downtrend should produce low RSI
        let prices: Vec<f64> = (0..20).map(|i| 120.0 - i as f64).collect();
        let rsi = calculate_rsi(&prices, 14).unwrap();
        assert!(rsi < 10.0, "Expected low RSI, got {}", rsi);
    }
}
