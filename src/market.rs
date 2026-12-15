use anyhow::{Result, Context};
use reqwest::Client;
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Clone, Deserialize)]
pub struct InstrumentInfo {
    pub ins_code: String,
    pub symbol: String,
    pub name: String,
    pub last_price: Option<f64>,
    pub change_percent: Option<f64>,
    pub volume: Option<u64>,
    pub tsetmc_url: String,
    pub tradingview_url: Option<String>,
}

/// One daily OHLCV bar from TSETMC.
#[derive(Debug, Clone)]
pub struct Bar {
    pub date: String,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

pub struct MarketClient {
    client: Client,
}

impl MarketClient {
    pub fn new() -> Self {
        Self {
            client: Client::builder()
                .user_agent("TSE-Mapper/0.1")
                .build()
                .unwrap(),
        }
    }

    /// Search symbol on TSETMC and return basic info + mapping
    pub async fn lookup_symbol(&self, symbol: &str) -> Result<InstrumentInfo> {
        // Use public cdn.tsetmc.com search endpoint
        let encoded = urlencoding::encode(symbol);
        let search_url = format!(
            "https://cdn.tsetmc.com/api/Instrument/GetInstrumentSearch/{}",
            encoded
        );

        let resp: Value = self.client.get(&search_url).send().await?.json().await
            .context("Failed to parse TSETMC search response")?;

        let instruments = resp.get("instrumentSearch")
            .and_then(|v| v.as_array())
            .context("No instrumentSearch in response")?;

        let first = instruments.first().context("Symbol not found on TSETMC")?;

        let ins_code = first.get("insCode")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        let l18 = first.get("lVal18AFC")
            .and_then(|v| v.as_str())
            .unwrap_or(symbol)
            .to_string();

        let l30 = first.get("lVal30")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        // Try to get live price (best-effort)
        let price_url = format!(
            "https://cdn.tsetmc.com/api/ClosingPrice/GetClosingPriceInfo/{}",
            ins_code
        );
        let price_resp: Value = match self.client.get(&price_url).send().await {
            Ok(r) => r.json().await.unwrap_or(Value::Null),
            Err(_) => Value::Null,
        };

        let closing = price_resp.get("closingPriceInfo");
        let last_price = closing.and_then(|c| c.get("pDrCotVal")).and_then(|v| v.as_f64());
        let change = closing.and_then(|c| c.get("priceChange")).and_then(|v| v.as_f64());
        let volume = closing.and_then(|c| c.get("qTotTran5J")).and_then(|v| v.as_u64());

        let tsetmc_url = format!("https://www.tsetmc.com/InstInfo/{}", ins_code);

        // TradingView mapping (best-effort XTEH ticker)
        // Many Iranian stocks appear as XTEH:XXXX1 on TradingView / GuruFocus
        let tradingview_url = Some(format!(
            "https://www.tradingview.com/chart/?symbol=XTEH:{}",
            // Simple heuristic: take first 4-5 latin chars or leave Persian
            if l18.chars().all(|c| c.is_ascii_alphanumeric()) {
                format!("{}1", l18.to_uppercase())
            } else {
                // Fallback: search TradingView
                format!("search?q={}", urlencoding::encode(&l18))
            }
        ));

        Ok(InstrumentInfo {
            ins_code,
            symbol: l18,
            name: l30,
            last_price,
            change_percent: change,
            volume,
            tsetmc_url,
            tradingview_url,
        })
    }

    /// Fetch recent daily OHLCV bars (chronological order: oldest first).
    /// Returns up to `days` most recent bars.
    pub async fn get_history(&self, ins_code: &str, days: usize) -> Result<Vec<Bar>> {
        let url = format!(
            "https://cdn.tsetmc.com/api/ClosingPrice/GetClosingPriceDailyList/{}/0",
            ins_code
        );
        let resp: Value = self.client.get(&url).send().await?.json().await?;

        let list = resp.get("closingPriceDaily")
            .and_then(|v| v.as_array())
            .context("No history data")?;

        let mut history = Vec::new();
        for item in list {
            if let (Some(date), Some(close)) = (
                item.get("dEven").and_then(|v| v.as_i64()),
                item.get("pClosing").and_then(|v| v.as_f64()),
            ) {
                let get = |key: &str| item.get(key).and_then(|v| v.as_f64());
                // TSETMC reports priceFirst/priceMax/priceMin as 0 (not
                // missing) for many days; a zero open/low would draw the
                // candle body/wick all the way down to 0. Repair any
                // non-positive field to the close, and drop bars whose
                // close itself is invalid.
                if !(close > 0.0 && close.is_finite()) {
                    continue;
                }
                let valid = |v: Option<f64>| v.filter(|x| *x > 0.0 && x.is_finite());
                let open = valid(get("priceFirst")).unwrap_or(close);
                let high = valid(get("priceMax")).unwrap_or(close).max(open).max(close);
                let low = valid(get("priceMin")).unwrap_or(close).min(open).min(close);
                let volume = get("qTotTran5J")
                    .filter(|v| *v >= 0.0 && v.is_finite())
                    .unwrap_or(0.0);
                history.push(Bar {
                    date: date.to_string(),
                    open,
                    high,
                    low,
                    close,
                    volume,
                });
            }
        }

        // TSETMC usually returns newest first; reverse to chronological (oldest first)
        history.reverse();

        // Keep only the most recent `days` points
        if history.len() > days {
            history = history.split_off(history.len() - days);
        }

        Ok(history)
    }
}
