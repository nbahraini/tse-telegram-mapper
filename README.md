# TSE Telegram Mapper

Modular Rust tool that monitors the Telegram channel [@crypto0commander](https://t.me/crypto0commander), extracts suggested Iranian stock symbols, fetches live data from the Tehran Stock Exchange (TSETMC), calculates RSI, and provides a **local desktop GUI** with TradingView-style charts.

## Features

- **Local GUI** (egui) — native desktop app with price chart + RSI subplot
- **Telegram Module**: Scrapes public channel messages
- **Parser Module**: Extracts `#SYMBOL` hashtags and ranks by frequency
- **Market Module**: TSETMC CDN API for prices and history
- **Indicators Module**: Wilder's RSI (14) with zone classification
- Runs completely on your local system (no cloud, no browser required)

## Build & Run (Local System)

```bash
cd tse-telegram-mapper
cargo build --release
```

### Launch the GUI (recommended)

```bash
# Opens the desktop chart window
./target/release/tse-telegram-mapper
# or explicitly:
./target/release/tse-telegram-mapper gui
```

### CLI commands still available

```bash
./target/release/tse-telegram-mapper fetch --limit 40
./target/release/tse-telegram-mapper map خودرو
./target/release/tse-telegram-mapper watch --interval 300
```

## GUI Features

- Symbol search box (type Persian symbols like `خودرو`, `فملی`)
- "Scan Channel" button — loads recent symbols suggested by @crypto0commander
- Click any symbol in the sidebar to load its chart
- Price line chart + RSI(14) chart with 30/70 levels
- TradingView-style scaling: wheel over the chart or date axis scales time, wheel over the price axis scales price; drag an axis to scale it, double-click an axis to reset it. Indicator panes share the time axis.
- TradingView-style left drawing toolbar: crosshair, trend line, horizontal/vertical line, pitchfork, rectangle, Fibonacci, brush, text, icon marker, measure/ruler, zoom (drag a rectangle), magnet (snap to OHLC), lock drawings, undo, remove all. Groups with a chevron open a flyout submenu.
- Current price and RSI zone coloring

## Architecture

```
src/
├── main.rs       # CLI + default GUI launch
├── gui.rs        # egui desktop interface
├── telegram.rs   # Channel scraper
├── parser.rs     # Symbol extraction
├── market.rs     # TSETMC client
├── indicators.rs # RSI
└── mapper.rs     # CLI text output
```

## Notes

- First run of the GUI may take a moment while crates compile.
- Requires a network connection to fetch TSETMC data and the Telegram channel page.
- For the best charting experience use the local GUI. CLI mode remains for scripting.

## Disclaimer

This tool is for educational/analysis purposes. Stock recommendations from any Telegram channel carry risk. Always do your own research. TSETMC public endpoints are unofficial and may change.
