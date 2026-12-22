use clap::{Parser, Subcommand};
use anyhow::Result;

mod telegram;
mod parser;
mod market;
mod mapper;
mod indicators;
mod gui;
mod rtl;
mod backtest;
mod alerts;
mod parallel;
mod bot_protocol;

#[derive(Parser)]
#[command(name = "tse-mapper", about = "Monitor @crypto0commander and map Iranian stock symbols to TSE / TradingView analysis")]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Launch local desktop GUI (TradingView-style charts)
    Gui,
    /// Fetch latest symbols from the Telegram channel
    Fetch {
        /// Number of recent messages to scan (default: 50)
        #[arg(short, long, default_value = "50")]
        limit: usize,
    },
    /// Get market data and mapping for a specific symbol
    Map {
        /// Persian or Latin symbol (e.g. خودرو or فملی)
        symbol: String,
    },
    /// Continuous watch mode: poll channel and alert on new symbols
    Watch {
        /// Poll interval in seconds
        #[arg(short, long, default_value = "300")]
        interval: u64,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Some(Commands::Gui) | None => {
            // Default to GUI if no command given.
            // The GUI runs on the main thread, OUTSIDE any tokio runtime:
            // the GUI creates its own runtime for network calls. Running the
            // GUI from inside #[tokio::main] panics with
            // "Cannot start a runtime from within a runtime".
            if let Err(e) = gui::run_gui() {
                eprintln!("GUI error: {}", e);
            }
            Ok(())
        }
        Some(command) => {
            // CLI commands are async: drive them on a runtime created here,
            // at the top level (not nested inside another runtime).
            let rt = tokio::runtime::Runtime::new()?;
            rt.block_on(run_cli(command))
        }
    }
}

async fn run_cli(command: Commands) -> Result<()> {
    match command {
        Commands::Gui => unreachable!("GUI is handled in main"),
        Commands::Fetch { limit } => {
            let messages = telegram::fetch_channel_messages("crypto0commander", limit).await?;
            let symbols = parser::extract_symbols(&messages);
            println!("Found {} unique symbols in last {} messages:", symbols.len(), limit);
            for (sym, count) in &symbols {
                println!("  #{} (mentioned {} times)", sym, count);
            }
            if let Some((top, _)) = symbols.iter().next() {
                println!("\n--- Mapping top symbol: {} ---", top);
                mapper::map_and_display(top).await?;
            }
        }
        Commands::Map { symbol } => {
            mapper::map_and_display(&symbol).await?;
        }
        Commands::Watch { interval } => {
            println!("Watching channel every {}s (Ctrl+C to stop)...", interval);
            let mut seen = std::collections::HashSet::new();
            loop {
                match telegram::fetch_channel_messages("crypto0commander", 20).await {
                    Ok(msgs) => {
                        let symbols = parser::extract_symbols(&msgs);
                        for (sym, _) in symbols {
                            if seen.insert(sym.clone()) {
                                println!("\n[NEW] Symbol detected: #{}", sym);
                                let _ = mapper::map_and_display(&sym).await;
                            }
                        }
                    }
                    Err(e) => eprintln!("Fetch error: {}", e),
                }
                tokio::time::sleep(std::time::Duration::from_secs(interval)).await;
            }
        }
    }
    Ok(())
}
