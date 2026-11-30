/// Minimal long-only backtesting engine over daily closes.
///
/// Signals are computed at bar `i` and executed at bar `i + 1`'s close, so
/// there is no look-ahead. No commission/slippage is modelled (v1); results
/// are gross. One position at a time, all-in / all-out.
use crate::indicators::{calculate_rsi, sma_series};

#[derive(PartialEq, Clone, Copy)]
pub enum Strategy {
    /// Buy when SMA(fast) crosses above SMA(slow); sell on the opposite cross.
    SmaCross,
    /// Buy when RSI crosses up out of oversold; sell when it enters overbought.
    RsiReversion,
}

pub struct BacktestResult {
    pub trades: usize,
    pub wins: usize,
    pub net_return_pct: f64,
    pub buy_hold_pct: f64,
    pub profit_factor: f64,
    pub max_drawdown_pct: f64,
    pub equity: Vec<f64>,
}

pub fn run_backtest(closes: &[f64], strategy: Strategy) -> Option<BacktestResult> {
    if closes.len() < 60 {
        return None;
    }

    // Build a boolean "should be long" series (signal known at bar i).
    let want_long: Vec<bool> = match strategy {
        Strategy::SmaCross => {
            let fast = sma_series(closes, 20);
            let slow = sma_series(closes, 50);
            let mut state = vec![false; closes.len()];
            let slow_map: std::collections::HashMap<usize, f64> = slow.into_iter().collect();
            for (i, f) in fast {
                if let Some(s) = slow_map.get(&i) {
                    state[i] = f > *s;
                }
            }
            // Carry the last known state forward.
            for i in 1..state.len() {
                if !slow_map.contains_key(&i) {
                    state[i] = state[i - 1];
                }
            }
            state
        }
        Strategy::RsiReversion => {
            let mut state = vec![false; closes.len()];
            let mut long = false;
            for i in 14..closes.len() {
                if let Some(r) = calculate_rsi(&closes[..=i], 14) {
                    if r < 30.0 {
                        long = true;
                    } else if r > 70.0 {
                        long = false;
                    }
                }
                state[i] = long;
            }
            state
        }
    };

    let mut equity = Vec::with_capacity(closes.len());
    let mut cash = 1.0_f64;
    let mut shares = 0.0_f64;
    let mut in_position = false;
    let mut entry_price = 0.0_f64;
    let mut trades = 0usize;
    let mut wins = 0usize;
    let mut gross_win = 0.0_f64;
    let mut gross_loss = 0.0_f64;

    for i in 0..closes.len() {
        // Execute yesterday's signal at today's close.
        if i > 0 {
            let target = want_long[i - 1];
            if target && !in_position {
                shares = cash / closes[i];
                cash = 0.0;
                in_position = true;
                entry_price = closes[i];
            } else if !target && in_position {
                cash = shares * closes[i];
                shares = 0.0;
                in_position = false;
                trades += 1;
                let pnl = closes[i] / entry_price - 1.0;
                if pnl > 0.0 {
                    wins += 1;
                    gross_win += pnl;
                } else {
                    gross_loss += -pnl;
                }
            }
        }
        equity.push(cash + shares * closes[i]);
    }
    // Close any open position at the end for reporting.
    if in_position {
        let pnl = closes[closes.len() - 1] / entry_price - 1.0;
        trades += 1;
        if pnl > 0.0 {
            wins += 1;
            gross_win += pnl;
        } else {
            gross_loss += -pnl;
        }
    }

    let net_return_pct = (equity[equity.len() - 1] - 1.0) * 100.0;
    let buy_hold_pct = (closes[closes.len() - 1] / closes[0] - 1.0) * 100.0;
    let profit_factor = if gross_loss > 0.0 {
        gross_win / gross_loss
    } else if gross_win > 0.0 {
        f64::INFINITY
    } else {
        0.0
    };
    let mut peak = equity[0];
    let mut max_dd = 0.0_f64;
    for &e in &equity {
        peak = peak.max(e);
        if peak > 0.0 {
            max_dd = max_dd.max((peak - e) / peak);
        }
    }

    Some(BacktestResult {
        trades,
        wins,
        net_return_pct,
        buy_hold_pct,
        profit_factor,
        max_drawdown_pct: max_dd * 100.0,
        equity,
    })
}
