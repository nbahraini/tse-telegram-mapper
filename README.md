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
- Icons panel with Emojis/Stickers/Icons tabs and category row; click an emoji then click the chart to place it
- Measure tool TradingView style: Shift+click anywhere (or Measure tool), blue box with change, percent and bars
- Forecasting menu: Long/Short position (entry/target/stop, R:R), Position forecast, Bars pattern, Ghost feed, Sector; Anchored VWAP, Fixed range/Anchored volume profile (POC highlighted); Price/Date/Date+price range measurers
- Brush menu: Brush, Highlighter, Arrow marker, Arrow, Arrow mark up/down; Rectangle, Rotated rectangle, Path, Circle, Ellipse, Polyline, Triangle, Arc, Curve, Double curve
- Text menu: Text, Note, Price note, Pin, Table, Callout, Comment, Price label, Signpost, Flag mark, Image, Post, Idea
- Patterns menu: XABCD, Cypher, Head and shoulders (neckline), ABCD, Triangle, Three drives; Elliott impulse/correction/triangle/double combo/triple combo with wave labels; Cyclic lines, Time cycles, Sine line
- Indicator sub-panels (Volume/RSI/MACD/Stochastic/CCI/OBV/ATR) auto-fit the window height with the price chart
- Drawings persist per symbol in `drawings.json` beside the app (date-anchored, restored on reopen; trash/eraser updates the file)
- Fibonacci/Gann menu: Fib retracement (Alt+F), trend-based extension, fib channel, fib time zone, speed resistance fan, trend-based fib time, fib circles, fib spiral, speed resistance arcs, fib wedge, pitchfan; Gann box, Gann square fixed, Gann square, Gann fan
- Lines/Channels/Pitchforks menu: Trendline (Alt+T), Ray, Info line, Extended, Trend angle, Horizontal line (Alt+H), Horizontal ray (Alt+J), Vertical line (Alt+V), Crossline (Alt+C); Parallel channel (3 clicks), Regression trend (±2σ least squares), Flat top/bottom, Disjoint channel (4 clicks); Pitchfork, Schiff, Modified Schiff, Inside pitchfork
- TradingView-style cursors menu: Crosshair, Horizontal/Vertical cursor, Dot, Arrow, Demonstration (highlight circle), Magic (spotlight), Eraser (click a drawing to delete it), values-tooltip toggle (date + OHLC at pointer)
- TradingView-style left drawing toolbar: crosshair, trend line, horizontal/vertical line, pitchfork, rectangle, Fibonacci, brush, text, icon marker, measure/ruler, zoom (drag a rectangle), magnet (snap to OHLC), lock drawings, undo, remove all. Groups with a chevron open a flyout submenu.
- Current price and RSI zone coloring
- Parallel markets (بازارهای موازی) view: TSE index vs free dollar, 18k gold, Emami coin, euro, gold ounce, Bitcoin — daily history from TGJU (unofficial, cached in `parallel-cache.json`), normalized cumulative-growth chart (1Y/3Y/5Y/10Y/All), rolling 3-month return cycle chart, returns table (1m–3y), daily-return correlations vs TSE and vs dollar, cycle-phase ranking (leading/rising/cooling/lagging), dollar→TSE lead-lag estimate, and per-market last-data dates. Housing/car excluded: no reliable daily series.
- Signal alerts (Alerts panel): price/RSI/SMA20-cross/volume-spike/daily-move conditions on any symbols, checked every 60s, fire on crossing and re-arm; optional new-symbol alert from channel scans; persisted in `alerts.json` beside the app
- Trading bot as an external plugin (`tse-bot-plugin`, keep it beside the app): separate process, JSON-lines protocol. Paper mode by default (simulated fills, `paper-portfolio.json`); Mofid dry-run builds real EasyTrader order payloads without submitting; Mofid LIVE submits real orders only after your explicit confirmation click per order. Alerts can create order tickets for manual confirmation — nothing auto-submits. Kill switch, per-order value cap (default 50M Toman), 5M Rial minimum, 400ms submit spacing. Your EasyTrader session token is pasted from your own login and held in plugin memory only, never saved or logged. The EasyTrader MTS endpoints are unofficial (documented by the MIT-licensed autotrade-mofid project) and can change; automated access outside the licensed algorithmic framework is monitored by SEO — use live mode at your own risk.

## Architecture

```
src/
├── main.rs       # CLI + default GUI launch
├── gui.rs        # egui desktop interface
├── telegram.rs   # Channel scraper
├── parser.rs     # Symbol extraction
├── market.rs     # TSETMC client
├── indicators.rs # RSI + indicator series
├── parallel.rs   # parallel-markets data + cycle analytics
├── alerts.rs     # signal alert engine + persistence
├── bot_protocol.rs # app <-> bot plugin JSON-lines protocol
├── bin/tse-bot-plugin.rs # external trading-bot plugin (paper / Mofid)
└── mapper.rs     # CLI text output
```

## Notes

- First run of the GUI may take a moment while crates compile.
- Requires a network connection to fetch TSETMC data and the Telegram channel page.
- For the best charting experience use the local GUI. CLI mode remains for scripting.

## Disclaimer

This tool is for educational/analysis purposes. Stock recommendations from any Telegram channel carry risk. Always do your own research. TSETMC public endpoints are unofficial and may change.
