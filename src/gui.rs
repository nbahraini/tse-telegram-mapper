use eframe::egui;
use egui_plot::{Bar, BarChart, HLine, Legend, Line, Plot, PlotPoint, PlotPoints, Polygon, Text};
use std::sync::Arc;
use tokio::runtime::Runtime;

use crate::backtest::{run_backtest, BacktestResult, Strategy};
use crate::indicators::{
    atr_series, bollinger_series, calculate_rsi, cci_series, donchian_series, ema_series,
    macd_series, obv_series, pivot_points, rsi_zone, sma_series, stochastic_series,
    vwap_series, williams_r_series,
};
use crate::market::{Bar as OhlcvBar, MarketClient};
use crate::parser::extract_symbols;
use crate::rtl;
use crate::telegram::fetch_channel_messages;

/// Install Vazirmatn (open-source Persian font, SIL OFL) so Persian/Arabic
/// glyphs render instead of empty boxes. egui's bundled fonts have no
/// Arabic-script coverage, so without this every Persian symbol/name is tofu.
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "vazirmatn".to_owned(),
        egui::FontData::from_static(include_bytes!("../assets/Vazirmatn-Regular.ttf")),
    );
    fonts.font_data.insert(
        "vazirmatn_bold".to_owned(),
        egui::FontData::from_static(include_bytes!("../assets/Vazirmatn-Bold.ttf")),
    );
    if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        family.insert(0, "vazirmatn".to_owned());
        family.insert(1, "vazirmatn_bold".to_owned());
    }
    if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
        family.push("vazirmatn".to_owned());
    }
    ctx.set_fonts(fonts);
}

#[derive(PartialEq, Clone, Copy)]
enum Tool {
    Cursor,
    Crosshair,
    HLine,
    VLine,
    TrendLine,
    Rectangle,
    Fib,
    Measure,
}

#[derive(PartialEq, Clone, Copy)]
enum ChartType {
    Line,
    Area,
    Candles,
    HeikinAshi,
}

#[derive(Clone, Copy)]
enum Drawn {
    HLine(f64),
    VLine(f64),
    Trend([f64; 2], [f64; 2]),
    Rect([f64; 2], [f64; 2]),
    Fib([f64; 2], [f64; 2]),
    Measure([f64; 2], [f64; 2]),
}

enum DrawAction {
    AddHLine(f64),
    AddVLine(f64),
    Click([f64; 2]),
}

const GREEN: egui::Color32 = egui::Color32::from_rgb(38, 166, 154);
const RED: egui::Color32 = egui::Color32::from_rgb(239, 83, 80);
const DRAW_COLOR: egui::Color32 = egui::Color32::from_rgb(240, 210, 90);

pub struct AppState {
    rt: Arc<Runtime>,
    symbol_input: String,
    current_symbol: String,
    status: String,
    bars: Vec<OhlcvBar>,
    prices: Vec<f64>,
    dates: Vec<String>,
    rsi: Option<f64>,
    last_price: Option<f64>,
    name: String,
    channel_symbols: Vec<(String, usize)>,
    chart_type: ChartType,
    // Indicator toggles
    show_sma20: bool,
    show_sma50: bool,
    show_ema20: bool,
    show_bollinger: bool,
    show_vwap: bool,
    show_donchian: bool,
    show_pivots: bool,
    show_volume: bool,
    show_rsi: bool,
    show_macd: bool,
    show_stoch: bool,
    show_cci: bool,
    show_obv: bool,
    show_atr: bool,
    // Drawing tools state
    tool: Tool,
    drawings: Vec<Drawn>,
    pending: Option<[f64; 2]>,
    // Backtester
    show_backtest: bool,
    bt_strategy: Strategy,
    bt_result: Option<BacktestResult>,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            rt: Arc::new(Runtime::new().expect("tokio runtime")),
            symbol_input: String::new(),
            current_symbol: String::new(),
            status: "Ready. Enter a symbol or load channel suggestions.".to_string(),
            bars: Vec::new(),
            prices: Vec::new(),
            dates: Vec::new(),
            rsi: None,
            last_price: None,
            name: String::new(),
            channel_symbols: Vec::new(),
            chart_type: ChartType::Candles,
            show_sma20: true,
            show_sma50: false,
            show_ema20: false,
            show_bollinger: false,
            show_vwap: false,
            show_donchian: false,
            show_pivots: false,
            show_volume: true,
            show_rsi: true,
            show_macd: false,
            show_stoch: false,
            show_cci: false,
            show_obv: false,
            show_atr: false,
            tool: Tool::Cursor,
            drawings: Vec::new(),
            pending: None,
            show_backtest: false,
            bt_strategy: Strategy::SmaCross,
            bt_result: None,
        }
    }
}

fn series_points(series: &[(usize, f64)]) -> PlotPoints {
    series.iter().map(|&(i, v)| [i as f64, v]).collect()
}

/// A text field for the symbol input that renders Persian correctly.
/// egui's built-in TextEdit lays text out left-to-right with no shaping or
/// bidi, so Persian typed into it appears as separate, reversed letters.
/// This field keeps the buffer in logical order, displays it through
/// `rtl::visual`, right-aligns Arabic text with the caret on its left, and
/// edits at the end of the text (type / backspace / paste) — all a short
/// symbol field needs. Returns true when Enter is pressed.
fn symbol_text_edit(ui: &mut egui::Ui, text: &mut String) -> bool {
    let id = ui.make_persistent_id("symbol_input_rtl");
    // Register focus interest every frame: egui's dead-man's switch drops
    // keyboard focus from any widget that doesn't.
    ui.memory_mut(|m| m.interested_in_focus(id));
    let height = ui.spacing().interact_size.y + 4.0;
    // Allocate space, then interact under OUR id: egui's dead-man's switch
    // only keeps focus for ids that the interaction system saw this frame.
    let rect = ui
        .allocate_exact_size(egui::vec2(230.0, height), egui::Sense::hover())
        .0;
    let response = ui.interact(rect, id, egui::Sense::click());
    if response.clicked() {
        ui.memory_mut(|m| m.request_focus(id));
    }
    let focused = ui.memory(|m| m.focused()) == Some(id);

    let mut submitted = false;
    if focused {
        let events = ui.input(|i| i.events.clone());
        for event in &events {
            match event {
                egui::Event::Text(t) | egui::Event::Paste(t) => {
                    for c in t.chars() {
                        if !c.is_control() {
                            text.push(c);
                        }
                    }
                }
                egui::Event::Key {
                    key: egui::Key::Backspace,
                    pressed: true,
                    ..
                } => {
                    text.pop();
                }
                egui::Event::Key {
                    key: egui::Key::Enter,
                    pressed: true,
                    ..
                } => {
                    submitted = true;
                }
                _ => {}
            }
        }
    }

    let visuals = ui.visuals();
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, visuals.extreme_bg_color);
    let stroke = if focused {
        visuals.selection.stroke
    } else {
        visuals.widgets.inactive.bg_stroke
    };
    painter.rect_stroke(rect, 4.0, stroke);

    let display = rtl::visual(text);
    let rtl_text = rtl::has_arabic(text);
    let font = egui::TextStyle::Body.resolve(ui.style());
    let color = visuals.text_color();
    let galley = painter.layout_no_wrap(display, font, color);
    let margin = 8.0;
    let text_y = rect.center().y - galley.size().y / 2.0;
    let text_x = if rtl_text {
        rect.right() - margin - galley.size().x
    } else {
        rect.left() + margin
    };
    painter.galley(egui::pos2(text_x, text_y), galley.clone(), color);

    if focused {
        let cursor_x = if rtl_text {
            text_x - 3.0
        } else {
            text_x + galley.size().x + 2.0
        };
        painter.line_segment(
            [
                egui::pos2(cursor_x, rect.top() + 5.0),
                egui::pos2(cursor_x, rect.bottom() - 5.0),
            ],
            egui::Stroke::new(1.5, color),
        );
        ui.ctx().request_repaint();
    }
    submitted
}

impl AppState {
    fn highs(&self) -> Vec<f64> {
        self.bars.iter().map(|b| b.high).collect()
    }
    fn lows(&self) -> Vec<f64> {
        self.bars.iter().map(|b| b.low).collect()
    }
    fn volumes(&self) -> Vec<f64> {
        self.bars.iter().map(|b| b.volume).collect()
    }
}

impl eframe::App for AppState {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        egui::TopBottomPanel::top("top_panel").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("TSE Telegram Mapper — Local TradingView-style");
                ui.separator();
                ui.label("Symbol:");
                let submitted = symbol_text_edit(ui, &mut self.symbol_input);
                if submitted || ui.button("Load Chart").clicked() {
                    let sym = self.symbol_input.trim().to_string();
                    if !sym.is_empty() {
                        self.load_symbol(sym);
                    }
                }
                if ui.button("Scan Channel").clicked() {
                    self.scan_channel();
                }
                ui.separator();
                ui.toggle_value(&mut self.show_backtest, "Strategy Tester");
            });
            ui.label(rtl::visual(&self.status));
        });

        egui::SidePanel::left("side_panel").resizable(true).show(ctx, |ui| {
            ui.heading("Channel Symbols");
            ui.separator();
            if self.channel_symbols.is_empty() {
                ui.label("Click 'Scan Channel' to load recent symbols from @crypto0commander");
            } else {
                let mut to_load: Option<String> = None;
                for (sym, count) in &self.channel_symbols {
                    if ui
                        .selectable_label(false, format!("#{} ({})", rtl::visual(sym), count))
                        .clicked()
                    {
                        to_load = Some(sym.clone());
                    }
                }
                if let Some(sym) = to_load {
                    self.symbol_input = sym.clone();
                    self.load_symbol(sym);
                }
            }
        });

        // TradingView-style right panel: chart type, drawing tools, indicators.
        egui::SidePanel::right("tools_panel")
            .resizable(true)
            .default_width(215.0)
            .show(ctx, |ui| {
                ui.heading("Chart");
                ui.separator();
                ui.selectable_value(&mut self.chart_type, ChartType::Candles, "Candlestick");
                ui.selectable_value(&mut self.chart_type, ChartType::HeikinAshi, "Heikin Ashi");
                ui.selectable_value(&mut self.chart_type, ChartType::Line, "Line");
                ui.selectable_value(&mut self.chart_type, ChartType::Area, "Area");
                ui.checkbox(&mut self.show_volume, "Volume");
                ui.separator();
                ui.heading("Tools");
                ui.separator();
                ui.selectable_value(&mut self.tool, Tool::Cursor, "Cursor");
                ui.selectable_value(&mut self.tool, Tool::Crosshair, "Crosshair");
                ui.selectable_value(&mut self.tool, Tool::HLine, "Horizontal Line");
                ui.selectable_value(&mut self.tool, Tool::VLine, "Vertical Line");
                ui.selectable_value(&mut self.tool, Tool::TrendLine, "Trend Line");
                ui.selectable_value(&mut self.tool, Tool::Rectangle, "Rectangle");
                ui.selectable_value(&mut self.tool, Tool::Fib, "Fibonacci Retracement");
                ui.selectable_value(&mut self.tool, Tool::Measure, "Measure (price / bars)");
                ui.horizontal(|ui| {
                    if ui.button("Undo").clicked() {
                        self.drawings.pop();
                        self.pending = None;
                    }
                    if ui.button("Clear drawings").clicked() {
                        self.drawings.clear();
                        self.pending = None;
                    }
                });
                ui.separator();
                ui.heading("Indicators");
                ui.separator();
                ui.checkbox(&mut self.show_sma20, "SMA 20");
                ui.checkbox(&mut self.show_sma50, "SMA 50");
                ui.checkbox(&mut self.show_ema20, "EMA 20");
                ui.checkbox(&mut self.show_bollinger, "Bollinger Bands (20, 2)");
                ui.checkbox(&mut self.show_vwap, "VWAP (session-less, cumulative)");
                ui.checkbox(&mut self.show_donchian, "Donchian Channels (20)");
                ui.checkbox(&mut self.show_pivots, "Pivot Points (prev. day)");
                ui.checkbox(&mut self.show_rsi, "RSI (14)");
                ui.checkbox(&mut self.show_macd, "MACD (12, 26, 9)");
                ui.checkbox(&mut self.show_stoch, "Stochastic (14, 3)");
                ui.checkbox(&mut self.show_cci, "CCI (20) + Williams %R (14)");
                ui.checkbox(&mut self.show_obv, "OBV");
                ui.checkbox(&mut self.show_atr, "ATR (14)");
                ui.separator();
                ui.label("Drag the chart to pan, scroll to zoom.");
                ui.label("With a drawing tool selected, click on the chart to draw.");
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            if !self.current_symbol.is_empty() {
                ui.horizontal(|ui| {
                    ui.heading(rtl::visual(&format!(
                        "{} — {}",
                        self.current_symbol, self.name
                    )));
                    if let Some(p) = self.last_price {
                        ui.label(format!("Last: {:.0}", p));
                    }
                    if let Some(rsi) = self.rsi {
                        ui.colored_label(
                            if rsi >= 70.0 {
                                egui::Color32::RED
                            } else if rsi <= 30.0 {
                                egui::Color32::GREEN
                            } else {
                                egui::Color32::YELLOW
                            },
                            format!("RSI(14): {:.1} [{}]", rsi, rsi_zone(rsi)),
                        );
                    }
                });
                ui.separator();

                if !self.prices.is_empty() {
                    self.price_chart(ui);
                    if self.show_volume {
                        self.volume_chart(ui);
                    }
                    if self.show_rsi {
                        self.rsi_chart(ui);
                    }
                    if self.show_stoch {
                        self.stoch_chart(ui);
                    }
                    if self.show_cci {
                        self.cci_chart(ui);
                    }
                    if self.show_macd {
                        self.macd_chart(ui);
                    }
                    if self.show_obv {
                        self.obv_chart(ui);
                    }
                    if self.show_atr {
                        self.atr_chart(ui);
                    }
                } else {
                    ui.label("No price data loaded yet.");
                }
            } else {
                ui.centered_and_justified(|ui| {
                    ui.label(rtl::visual(
                        "Enter a symbol (e.g. خودرو or فملی) or scan the Telegram channel.",
                    ));
                });
            }
        });

        self.backtest_window(ctx);
    }
}

fn draw_candles(plot_ui: &mut egui_plot::PlotUi, candles: &[(f64, f64, f64, f64)]) {
    for (i, &(o, h, l, c)) in candles.iter().enumerate() {
        let x = i as f64;
        let color = if c >= o { GREEN } else { RED };
        plot_ui.line(
            Line::new(PlotPoints::from(vec![[x, l], [x, h]]))
                .color(color)
                .width(1.0),
        );
        let (bot, top) = (o.min(c), o.max(c));
        if top > bot {
            plot_ui.polygon(
                Polygon::new(PlotPoints::from(vec![
                    [x - 0.32, bot],
                    [x + 0.32, bot],
                    [x + 0.32, top],
                    [x - 0.32, top],
                ]))
                .fill_color(color),
            );
        } else {
            plot_ui.line(
                Line::new(PlotPoints::from(vec![[x - 0.32, c], [x + 0.32, c]]))
                    .color(color)
                    .width(1.6),
            );
        }
    }
}

fn heikin_ashi(bars: &[OhlcvBar]) -> Vec<(f64, f64, f64, f64)> {
    let mut out = Vec::with_capacity(bars.len());
    let mut prev: Option<(f64, f64)> = None;
    for b in bars {
        let ha_close = (b.open + b.high + b.low + b.close) / 4.0;
        let ha_open = match prev {
            Some((po, pc)) => (po + pc) / 2.0,
            None => (b.open + b.close) / 2.0,
        };
        let ha_high = b.high.max(ha_open).max(ha_close);
        let ha_low = b.low.min(ha_open).min(ha_close);
        out.push((ha_open, ha_high, ha_low, ha_close));
        prev = Some((ha_open, ha_close));
    }
    out
}

impl AppState {
    fn price_chart(&mut self, ui: &mut egui::Ui) {
        let tool = self.tool;
        let pending = self.pending;
        let mut action: Option<DrawAction> = None;

        let bars = &self.bars;
        let prices = &self.prices;
        let dates = &self.dates;
        let chart_type = self.chart_type;
        let show_sma20 = self.show_sma20;
        let show_sma50 = self.show_sma50;
        let show_ema20 = self.show_ema20;
        let show_bollinger = self.show_bollinger;
        let show_vwap = self.show_vwap;
        let show_donchian = self.show_donchian;
        let show_pivots = self.show_pivots;
        let drawings = &self.drawings;

        let highs = self.highs();
        let lows = self.lows();
        let volumes = self.volumes();
        let candles: Vec<(f64, f64, f64, f64)> = match chart_type {
            ChartType::Candles => bars
                .iter()
                .map(|b| (b.open, b.high, b.low, b.close))
                .collect(),
            ChartType::HeikinAshi => heikin_ashi(bars),
            _ => Vec::new(),
        };
        let min_price = prices.iter().cloned().fold(f64::MAX, f64::min);

        Plot::new("price_plot")
            .height(300.0)
            .legend(Legend::default())
            .show(ui, |plot_ui| {
                match chart_type {
                    ChartType::Line | ChartType::Area => {
                        let points: PlotPoints = prices
                            .iter()
                            .enumerate()
                            .map(|(i, p)| [i as f64, *p])
                            .collect();
                        let mut line = Line::new(points)
                            .name("Close")
                            .color(egui::Color32::from_rgb(210, 90, 70))
                            .width(1.6);
                        if chart_type == ChartType::Area {
                            line = line.fill(min_price as f32);
                        }
                        plot_ui.line(line);
                    }
                    ChartType::Candles | ChartType::HeikinAshi => {
                        draw_candles(plot_ui, &candles);
                    }
                }

                if show_sma20 {
                    plot_ui.line(
                        Line::new(series_points(&sma_series(prices, 20)))
                            .name("SMA 20")
                            .color(egui::Color32::from_rgb(240, 170, 40)),
                    );
                }
                if show_sma50 {
                    plot_ui.line(
                        Line::new(series_points(&sma_series(prices, 50)))
                            .name("SMA 50")
                            .color(egui::Color32::from_rgb(170, 110, 230)),
                    );
                }
                if show_ema20 {
                    plot_ui.line(
                        Line::new(series_points(&ema_series(prices, 20)))
                            .name("EMA 20")
                            .color(egui::Color32::from_rgb(60, 180, 220)),
                    );
                }
                if show_bollinger {
                    let (upper, mid, lower) = bollinger_series(prices, 20, 2.0);
                    let band_color = egui::Color32::from_rgb(110, 140, 190);
                    plot_ui.line(Line::new(series_points(&upper)).name("BB Upper").color(band_color));
                    plot_ui.line(Line::new(series_points(&mid)).name("BB Mid").color(band_color));
                    plot_ui.line(Line::new(series_points(&lower)).name("BB Lower").color(band_color));
                }
                if show_vwap {
                    plot_ui.line(
                        Line::new(series_points(&vwap_series(&highs, &lows, prices, &volumes)))
                            .name("VWAP")
                            .color(egui::Color32::from_rgb(230, 120, 200)),
                    );
                }
                if show_donchian {
                    let (up, lo, mid) = donchian_series(&highs, &lows, 20);
                    let col = egui::Color32::from_rgb(120, 200, 160);
                    plot_ui.line(Line::new(series_points(&up)).name("Donchian Upper").color(col));
                    plot_ui.line(Line::new(series_points(&mid)).name("Donchian Mid").color(col));
                    plot_ui.line(Line::new(series_points(&lo)).name("Donchian Lower").color(col));
                }
                if show_pivots && bars.len() >= 2 {
                    let prev = &bars[bars.len() - 2];
                    let pp = pivot_points(prev.high, prev.low, prev.close);
                    let col = egui::Color32::from_rgb(150, 150, 150);
                    for (label, y) in [
                        ("R3", pp.r3), ("R2", pp.r2), ("R1", pp.r1), ("P", pp.p),
                        ("S1", pp.s1), ("S2", pp.s2), ("S3", pp.s3),
                    ] {
                        plot_ui.hline(HLine::new(y).name(label).color(col));
                    }
                }

                // Saved drawings
                for d in drawings {
                    match *d {
                        Drawn::HLine(y) => {
                            plot_ui.hline(HLine::new(y).color(DRAW_COLOR).width(1.2));
                        }
                        Drawn::VLine(x) => {
                            plot_ui.vline(egui_plot::VLine::new(x).color(DRAW_COLOR).width(1.2));
                        }
                        Drawn::Trend(a, b) => {
                            plot_ui.line(
                                Line::new(PlotPoints::from(vec![a, b]))
                                    .color(DRAW_COLOR)
                                    .width(1.2),
                            );
                        }
                        Drawn::Rect(a, b) => {
                            let pts = vec![
                                [a[0], a[1]],
                                [b[0], a[1]],
                                [b[0], b[1]],
                                [a[0], b[1]],
                                [a[0], a[1]],
                            ];
                            plot_ui.line(Line::new(PlotPoints::from(pts)).color(DRAW_COLOR).width(1.2));
                        }
                        Drawn::Fib(a, b) => {
                            let (x1, x2) = (a[0].min(b[0]), a[0].max(b[0]));
                            for r in [0.0, 0.236, 0.382, 0.5, 0.618, 0.786, 1.0] {
                                let y = a[1] + (b[1] - a[1]) * r;
                                plot_ui.line(
                                    Line::new(PlotPoints::from(vec![[x1, y], [x2, y]]))
                                        .color(egui::Color32::from_rgb(80, 190, 200)),
                                );
                                plot_ui.text(Text::new(
                                    PlotPoint::new(x1, y),
                                    egui::RichText::new(format!("{:.3}  {:.0}", r, y))
                                        .color(egui::Color32::from_rgb(80, 190, 200)),
                                ));
                            }
                        }
                        Drawn::Measure(a, b) => {
                            plot_ui.line(
                                Line::new(PlotPoints::from(vec![a, b]))
                                    .color(egui::Color32::from_rgb(250, 150, 60))
                                    .width(1.4),
                            );
                            let pct = if a[1] != 0.0 { (b[1] - a[1]) / a[1] * 100.0 } else { 0.0 };
                            let bars_n = (b[0] - a[0]).abs().round() as i64;
                            plot_ui.text(Text::new(
                                PlotPoint::new((a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0),
                                egui::RichText::new(format!("{:+.2}% · {} bars", pct, bars_n))
                                    .color(egui::Color32::from_rgb(250, 150, 60)),
                            ));
                        }
                    }
                }

                // Pointer-driven tools
                if let Some(coord) = plot_ui.pointer_coordinate() {
                    match tool {
                        Tool::Crosshair => {
                            plot_ui.vline(egui_plot::VLine::new(coord.x).color(egui::Color32::GRAY));
                            plot_ui.hline(HLine::new(coord.y).color(egui::Color32::GRAY));
                            let idx = coord.x.round() as i64;
                            let label = if idx >= 0 && (idx as usize) < dates.len() {
                                format!("{}  {:.0}", dates[idx as usize], coord.y)
                            } else {
                                format!("{:.0}", coord.y)
                            };
                            plot_ui.text(Text::new(
                                PlotPoint::new(coord.x, coord.y),
                                egui::RichText::new(label).color(egui::Color32::WHITE),
                            ));
                        }
                        Tool::TrendLine | Tool::Rectangle | Tool::Fib | Tool::Measure => {
                            if let Some(start) = pending {
                                plot_ui.line(
                                    Line::new(PlotPoints::from(vec![start, [coord.x, coord.y]]))
                                        .color(DRAW_COLOR),
                                );
                            }
                        }
                        _ => {}
                    }

                    if plot_ui.ctx().input(|i| i.pointer.primary_clicked()) {
                        match tool {
                            Tool::HLine => action = Some(DrawAction::AddHLine(coord.y)),
                            Tool::VLine => action = Some(DrawAction::AddVLine(coord.x)),
                            Tool::TrendLine | Tool::Rectangle | Tool::Fib | Tool::Measure => {
                                action = Some(DrawAction::Click([coord.x, coord.y]))
                            }
                            _ => {}
                        }
                    }
                }
            });

        match action {
            Some(DrawAction::AddHLine(y)) => self.drawings.push(Drawn::HLine(y)),
            Some(DrawAction::AddVLine(x)) => self.drawings.push(Drawn::VLine(x)),
            Some(DrawAction::Click(p)) => match self.pending {
                None => self.pending = Some(p),
                Some(start) => {
                    let drawn = match tool {
                        Tool::TrendLine => Drawn::Trend(start, p),
                        Tool::Rectangle => Drawn::Rect(start, p),
                        Tool::Fib => Drawn::Fib(start, p),
                        Tool::Measure => Drawn::Measure(start, p),
                        _ => Drawn::Trend(start, p),
                    };
                    self.drawings.push(drawn);
                    self.pending = None;
                }
            },
            None => {}
        }
    }

    fn volume_chart(&self, ui: &mut egui::Ui) {
        let up: Vec<Bar> = self
            .bars
            .iter()
            .enumerate()
            .filter(|(_, b)| b.close >= b.open)
            .map(|(i, b)| Bar::new(i as f64, b.volume).width(0.8).fill(GREEN))
            .collect();
        let down: Vec<Bar> = self
            .bars
            .iter()
            .enumerate()
            .filter(|(_, b)| b.close < b.open)
            .map(|(i, b)| Bar::new(i as f64, b.volume).width(0.8).fill(RED))
            .collect();
        if up.is_empty() && down.is_empty() {
            return;
        }
        ui.label("Volume");
        Plot::new("volume_plot").height(80.0).show(ui, |plot_ui| {
            plot_ui.bar_chart(BarChart::new(up).name("Volume up"));
            plot_ui.bar_chart(BarChart::new(down).name("Volume down"));
        });
    }

    fn rsi_chart(&self, ui: &mut egui::Ui) {
        if self.prices.len() <= 14 {
            return;
        }
        let mut rsi_points = Vec::new();
        for i in 14..self.prices.len() {
            if let Some(r) = calculate_rsi(&self.prices[..=i], 14) {
                rsi_points.push([i as f64, r]);
            }
        }
        if rsi_points.is_empty() {
            return;
        }
        ui.label("RSI(14)");
        Plot::new("rsi_plot").height(120.0).show(ui, |plot_ui| {
            plot_ui.line(
                Line::new(PlotPoints::from(rsi_points))
                    .name("RSI")
                    .color(egui::Color32::from_rgb(200, 160, 240)),
            );
            plot_ui.hline(HLine::new(70.0).color(egui::Color32::RED));
            plot_ui.hline(HLine::new(50.0).color(egui::Color32::DARK_GRAY));
            plot_ui.hline(HLine::new(30.0).color(egui::Color32::GREEN));
        });
    }

    fn stoch_chart(&self, ui: &mut egui::Ui) {
        let highs = self.highs();
        let lows = self.lows();
        let (k, d) = stochastic_series(&highs, &lows, &self.prices, 14, 3);
        if k.is_empty() {
            return;
        }
        ui.label("Stochastic (14, 3)");
        Plot::new("stoch_plot").height(120.0).show(ui, |plot_ui| {
            plot_ui.line(
                Line::new(series_points(&k))
                    .name("%K")
                    .color(egui::Color32::from_rgb(70, 140, 240)),
            );
            plot_ui.line(
                Line::new(series_points(&d))
                    .name("%D")
                    .color(egui::Color32::from_rgb(240, 170, 40)),
            );
            plot_ui.hline(HLine::new(80.0).color(egui::Color32::RED));
            plot_ui.hline(HLine::new(20.0).color(egui::Color32::GREEN));
        });
    }

    fn cci_chart(&self, ui: &mut egui::Ui) {
        let highs = self.highs();
        let lows = self.lows();
        let cci = cci_series(&highs, &lows, &self.prices, 20);
        let wr = williams_r_series(&highs, &lows, &self.prices, 14);
        if cci.is_empty() {
            return;
        }
        ui.label("CCI (20) / Williams %R (14) — separate scales");
        Plot::new("cci_plot").height(120.0).show(ui, |plot_ui| {
            plot_ui.line(
                Line::new(series_points(&cci))
                    .name("CCI")
                    .color(egui::Color32::from_rgb(240, 200, 90)),
            );
            plot_ui.line(
                Line::new(series_points(&wr))
                    .name("Williams %R")
                    .color(egui::Color32::from_rgb(120, 200, 230)),
            );
            plot_ui.hline(HLine::new(100.0).color(egui::Color32::RED));
            plot_ui.hline(HLine::new(0.0).color(egui::Color32::DARK_GRAY));
            plot_ui.hline(HLine::new(-100.0).color(egui::Color32::GREEN));
        });
    }

    fn macd_chart(&self, ui: &mut egui::Ui) {
        let (macd, signal, hist) = macd_series(&self.prices, 12, 26, 9);
        if macd.is_empty() {
            return;
        }
        ui.label("MACD (12, 26, 9)");
        Plot::new("macd_plot").height(130.0).show(ui, |plot_ui| {
            let pos: Vec<Bar> = hist
                .iter()
                .filter(|&&(_, v)| v >= 0.0)
                .map(|&(i, v)| Bar::new(i as f64, v).width(0.8).fill(GREEN))
                .collect();
            let neg: Vec<Bar> = hist
                .iter()
                .filter(|&&(_, v)| v < 0.0)
                .map(|&(i, v)| Bar::new(i as f64, v).width(0.8).fill(RED))
                .collect();
            plot_ui.bar_chart(BarChart::new(pos).name("Histogram +"));
            plot_ui.bar_chart(BarChart::new(neg).name("Histogram -"));
            plot_ui.line(
                Line::new(series_points(&macd))
                    .name("MACD")
                    .color(egui::Color32::from_rgb(70, 140, 240)),
            );
            plot_ui.line(
                Line::new(series_points(&signal))
                    .name("Signal")
                    .color(egui::Color32::from_rgb(240, 170, 40)),
            );
            plot_ui.hline(HLine::new(0.0).color(egui::Color32::DARK_GRAY));
        });
    }

    fn obv_chart(&self, ui: &mut egui::Ui) {
        let volumes = self.volumes();
        let obv = obv_series(&self.prices, &volumes);
        if obv.is_empty() {
            return;
        }
        ui.label("OBV");
        Plot::new("obv_plot").height(110.0).show(ui, |plot_ui| {
            plot_ui.line(
                Line::new(series_points(&obv))
                    .name("OBV")
                    .color(egui::Color32::from_rgb(150, 220, 160)),
            );
        });
    }

    fn atr_chart(&self, ui: &mut egui::Ui) {
        let highs = self.highs();
        let lows = self.lows();
        let atr = atr_series(&highs, &lows, &self.prices, 14);
        if atr.is_empty() {
            return;
        }
        ui.label("ATR (14)");
        Plot::new("atr_plot").height(110.0).show(ui, |plot_ui| {
            plot_ui.line(
                Line::new(series_points(&atr))
                    .name("ATR")
                    .color(egui::Color32::from_rgb(230, 160, 110)),
            );
        });
    }

    fn backtest_window(&mut self, ctx: &egui::Context) {
        if !self.show_backtest {
            return;
        }
        let mut open = self.show_backtest;
        let mut run_clicked = false;
        let mut strategy = self.bt_strategy;
        egui::Window::new("Strategy Tester")
            .open(&mut open)
            .default_width(520.0)
            .show(ctx, |ui| {
                if self.prices.len() < 60 {
                    ui.label("Load a symbol first (needs at least 60 daily bars).");
                    return;
                }
                egui::ComboBox::from_label("Strategy")
                    .selected_text(match strategy {
                        Strategy::SmaCross => "SMA Cross (20 / 50)",
                        Strategy::RsiReversion => "RSI Mean Reversion (30 / 70)",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut strategy, Strategy::SmaCross, "SMA Cross (20 / 50)");
                        ui.selectable_value(
                            &mut strategy,
                            Strategy::RsiReversion,
                            "RSI Mean Reversion (30 / 70)",
                        );
                    });
                if ui.button("Run backtest").clicked() {
                    run_clicked = true;
                }
                ui.separator();
                if let Some(r) = &self.bt_result {
                    let win_rate = if r.trades > 0 {
                        r.wins as f64 / r.trades as f64 * 100.0
                    } else {
                        0.0
                    };
                    ui.label(format!("Trades: {}   Wins: {}   Win rate: {:.1}%", r.trades, r.wins, win_rate));
                    ui.label(format!("Net return: {:+.2}%   (buy & hold: {:+.2}%)", r.net_return_pct, r.buy_hold_pct));
                    ui.label(format!(
                        "Profit factor: {}   Max drawdown: {:.2}%",
                        if r.profit_factor.is_infinite() {
                            "∞".to_string()
                        } else {
                            format!("{:.2}", r.profit_factor)
                        },
                        r.max_drawdown_pct
                    ));
                    ui.label("Gross results: no commission or slippage modelled. Signals execute at the next bar's close.");
                    let points: PlotPoints = r
                        .equity
                        .iter()
                        .enumerate()
                        .map(|(i, e)| [i as f64, *e])
                        .collect();
                    Plot::new("equity_plot").height(150.0).show(ui, |plot_ui| {
                        plot_ui.line(
                            Line::new(points)
                                .name("Equity")
                                .color(egui::Color32::from_rgb(80, 200, 140)),
                        );
                        plot_ui.hline(HLine::new(1.0).color(egui::Color32::DARK_GRAY));
                    });
                } else {
                    ui.label("No results yet — choose a strategy and run.");
                }
            });
        self.show_backtest = open;
        self.bt_strategy = strategy;
        if run_clicked {
            self.bt_result = run_backtest(&self.prices, self.bt_strategy);
        }
    }

    fn load_symbol(&mut self, symbol: String) {
        self.status = format!("Loading {}...", symbol);
        self.current_symbol = symbol.clone();
        self.drawings.clear();
        self.pending = None;
        self.bt_result = None;
        let rt = self.rt.clone();
        let symbol_clone = symbol.clone();

        let result = rt.block_on(async {
            let client = MarketClient::new();
            let info = client.lookup_symbol(&symbol_clone).await?;
            let hist = client.get_history(&info.ins_code, 200).await?;
            Ok::<_, anyhow::Error>((info, hist))
        });

        match result {
            Ok((info, hist)) => {
                self.name = info.name;
                self.last_price = info.last_price;
                self.dates = hist.iter().map(|b| b.date.clone()).collect();
                self.prices = hist.iter().map(|b| b.close).collect();
                self.bars = hist;
                self.rsi = calculate_rsi(&self.prices, 14);
                self.status = format!("Loaded {} — {} bars", symbol, self.prices.len());
            }
            Err(e) => {
                self.status = format!("Error loading {}: {}", symbol, e);
                self.bars.clear();
                self.prices.clear();
                self.rsi = None;
            }
        }
    }

    fn scan_channel(&mut self) {
        self.status = "Scanning Telegram channel...".to_string();
        let rt = self.rt.clone();
        let result = rt.block_on(async {
            let msgs = fetch_channel_messages("crypto0commander", 60).await?;
            Ok::<_, anyhow::Error>(extract_symbols(&msgs))
        });

        match result {
            Ok(map) => {
                self.channel_symbols = map.into_iter().collect();
                self.status = format!("Found {} symbols from channel", self.channel_symbols.len());
            }
            Err(e) => {
                self.status = format!("Channel scan failed: {}", e);
            }
        }
    }
}

pub fn run_gui() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1320.0, 820.0])
            .with_title("TSE Telegram Mapper — Local Charts"),
        ..Default::default()
    };
    eframe::run_native(
        "tse-telegram-mapper",
        options,
        Box::new(|cc| {
            install_fonts(&cc.egui_ctx);
            Ok(Box::new(AppState::default()))
        }),
    )
}
