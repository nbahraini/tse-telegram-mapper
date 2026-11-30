use anyhow::Result;
use crate::market::{MarketClient, InstrumentInfo};
use crate::indicators::{calculate_rsi, rsi_zone};

pub async fn map_and_display(symbol: &str) -> Result<()> {
    let client = MarketClient::new();
    println!("Looking up symbol: #{}", symbol);

    match client.lookup_symbol(symbol).await {
        Ok(info) => {
            print_instrument(&info);

            // Fetch enough history for RSI (need > period + some buffer)
            const RSI_PERIOD: usize = 14;
            const HISTORY_DAYS: usize = 50;

            if let Ok(hist) = client.get_history(&info.ins_code, HISTORY_DAYS).await {
                if !hist.is_empty() {
                    println!("\nRecent closing prices (last {} days):", hist.len().min(10));
                    for bar in hist.iter().rev().take(10) {
                        println!("  {} : {:.0}", bar.date, bar.close);
                    }

                    // Calculate RSI
                    let prices: Vec<f64> = hist.iter().map(|b| b.close).collect();
                    if let Some(rsi) = calculate_rsi(&prices, RSI_PERIOD) {
                        println!("\n=== Technical Indicators ===");
                        println!("RSI({}) : {:.2}  [{}]", RSI_PERIOD, rsi, rsi_zone(rsi));
                        if rsi >= 70.0 {
                            println!("  → Overbought zone (potential resistance / pullback risk)");
                        } else if rsi <= 30.0 {
                            println!("  → Oversold zone (potential support / bounce opportunity)");
                        }
                    } else {
                        println!("\nNot enough historical data to calculate RSI({}).", RSI_PERIOD);
                    }
                }
            }

            println!("\n=== How to use for Technical Analysis ===");
            println!("1. Open TSETMC chart (recommended for Iranian market):");
            println!("   {}", info.tsetmc_url);
            println!("2. TradingView (if symbol is listed under XTEH):");
            if let Some(tv) = &info.tradingview_url {
                println!("   {}", tv);
            }
            println!("3. On tse.ir the official TradingView widget is available per instrument.");
            println!("4. Combine the channel's targets/support with the RSI and chart above.");
        }
        Err(e) => {
            eprintln!("Could not map symbol '{}': {}", symbol, e);
            println!("Try searching manually on https://www.tsetmc.com or https://www.tse.ir");
        }
    }
    Ok(())
}

fn print_instrument(info: &InstrumentInfo) {
    println!("Symbol     : {}", info.symbol);
    println!("Full Name  : {}", info.name);
    println!("InsCode    : {}", info.ins_code);
    if let Some(p) = info.last_price {
        println!("Last Price : {:.0}", p);
    }
    if let Some(c) = info.change_percent {
        println!("Change     : {:.2}%", c);
    }
    if let Some(v) = info.volume {
        println!("Volume     : {}", v);
    }
    println!("TSETMC     : {}", info.tsetmc_url);
    if let Some(tv) = &info.tradingview_url {
        println!("TradingView: {}", tv);
    }
}
