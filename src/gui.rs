use eframe::egui;
use egui_plot::{Bar, BarChart, HLine, Line, Plot, PlotBounds, PlotPoint, PlotPoints, Polygon, Text};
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
use crate::alerts::{AlertKind, AlertStore, Snapshot};
use crate::parallel::{self, ParallelCache};
use crate::bot_protocol::{BotEnvelope, BotMode, BotRequest, BotResponse};
use std::io::{BufRead, Write};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Mutex;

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
    // Emoji font from the OS when present (Segoe UI Emoji / Noto Color Emoji).
    for path in [
        "C:\\Windows\\Fonts\\seguiemj.ttf",
        "/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf",
        "/System/Library/Fonts/Apple Color Emoji.ttc",
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert(
                "emoji".to_owned(),
                egui::FontData::from_owned(bytes),
            );
            if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
                family.push("emoji".to_owned());
            }
            break;
        }
    }
    ctx.set_fonts(fonts);
}

#[derive(PartialEq, Clone, Copy)]
enum Tool {
    Cursor,
    Crosshair,
    HCursor,
    VCursor,
    Dot,
    Demonstration,
    Magic,
    Eraser,
    HLine,
    VLine,
    TrendLine,
    Ray,
    InfoLine,
    Extended,
    TrendAngle,
    HRay,
    Crossline,
    ParallelChannel,
    Regression,
    FlatTopBottom,
    Disjoint,
    Schiff,
    ModifiedSchiff,
    InsidePitchfork,
    Rectangle,
    Fib,
    Measure,
    Pitchfork,
    FibExt,
    FibChannel,
    FibTimeZone,
    SpeedFan,
    TrendFibTime,
    FibCircles,
    FibSpiral,
    SpeedArcs,
    FibWedge,
    Pitchfan,
    GannBox,
    GannSquareFixed,
    GannSquare,
    GannFan,
    Xabcd,
    Cypher,
    HeadShoulders,
    Abcd,
    TrianglePattern,
    ThreeDrives,
    ElliottImpulse,
    ElliottCorrection,
    ElliottTriangle,
    ElliottDoubleCombo,
    ElliottTripleCombo,
    CyclicLines,
    TimeCycles,
    SineLine,
    LongPosition,
    ShortPosition,
    PositionForecast,
    BarsPattern,
    GhostFeed,
    Sector,
    AnchoredVwap,
    FixedRangeVp,
    AnchoredVp,
    PriceRange,
    DateRange,
    DatePriceRange,
    VolumeRange,
    MultiMeasure,
    VolatilityMeasure,
    Highlighter,
    ArrowMarker,
    Arrow,
    ArrowMarkUp,
    ArrowMarkDown,
    RotatedRect,
    PathShape,
    CircleShape,
    EllipseShape,
    PolylineShape,
    TriangleShape,
    ArcShape,
    CurveShape,
    DoubleCurve,
    Note,
    PriceNote,
    Pin,
    TableNote,
    Callout,
    Comment,
    PriceLabel,
    Signpost,
    FlagMark,
    ImageMark,
    PostMark,
    IdeaMark,
    Brush,
    Text,
    Icon,
    Zoom,
}

#[derive(PartialEq, Clone, Copy)]
enum ChartType {
    Line,
    Area,
    Candles,
    HeikinAshi,
}

#[derive(PartialEq, Clone, Copy)]
enum RightPanel {
    None,
    Symbols,
    Indicators,
    Alerts,
    Bot,
}

#[derive(Clone)]
struct OrderTicket {
    symbol: String,
    side: String,
    quantity: u64,
    price_rial: f64,
    source: String,
    mode_at_creation: BotMode,
    created: std::time::Instant,
}

#[derive(PartialEq, Clone, Copy, serde::Serialize, serde::Deserialize)]
enum PitchforkKind {
    Andrews,
    Schiff,
    ModifiedSchiff,
    Inside,
}

#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
enum PatternKind {
    Xabcd,
    Cypher,
    HeadShoulders,
    Abcd,
    Triangle,
    ThreeDrives,
    ElliottImpulse,
    ElliottCorrection,
    ElliottTriangle,
    ElliottDoubleCombo,
    ElliottTripleCombo,
    CyclicLines,
    TimeCycles,
    SineLine,
}

impl PatternKind {
    fn labels(&self) -> &'static [&'static str] {
        match self {
            PatternKind::Xabcd | PatternKind::Cypher => &["X", "A", "B", "C", "D"],
            PatternKind::HeadShoulders => &["", "LS", "", "H", "", "RS", ""],
            PatternKind::Abcd => &["A", "B", "C", "D"],
            PatternKind::Triangle => &["A", "B", "C", "D", "E"],
            PatternKind::ThreeDrives => &["", "1", "", "2", "", "3", ""],
            PatternKind::ElliottImpulse => &["0", "1", "2", "3", "4", "5"],
            PatternKind::ElliottCorrection => &["0", "A", "B", "C"],
            PatternKind::ElliottTriangle => &["0", "A", "B", "C", "D", "E"],
            PatternKind::ElliottDoubleCombo => &["0", "W", "X", "Y"],
            PatternKind::ElliottTripleCombo => &["0", "W", "X", "Y", "X", "Z"],
            PatternKind::CyclicLines | PatternKind::TimeCycles | PatternKind::SineLine => &[],
        }
    }
    fn points_needed(&self) -> usize {
        match self {
            PatternKind::Xabcd | PatternKind::Cypher | PatternKind::Triangle => 5,
            PatternKind::HeadShoulders | PatternKind::ThreeDrives => 7,
            PatternKind::Abcd
            | PatternKind::ElliottCorrection
            | PatternKind::ElliottDoubleCombo => 4,
            PatternKind::ElliottImpulse
            | PatternKind::ElliottTriangle
            | PatternKind::ElliottTripleCombo => 6,
            PatternKind::CyclicLines | PatternKind::TimeCycles | PatternKind::SineLine => 2,
        }
    }
}

#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
enum ShapeKind {
    Arrow,
    RotatedRect,
    Path,
    Circle,
    Ellipse,
    Polyline,
    Triangle,
    Arc,
    Curve,
    DoubleCurve,
    Callout,
}
impl ShapeKind {
    fn points_needed(&self) -> usize {
        match self {
            ShapeKind::Arrow | ShapeKind::Circle | ShapeKind::Ellipse | ShapeKind::Callout => 2,
            ShapeKind::RotatedRect | ShapeKind::Triangle | ShapeKind::Arc | ShapeKind::Curve => 3,
            ShapeKind::Path | ShapeKind::DoubleCurve => 4,
            ShapeKind::Polyline => 5,
        }
    }
}
#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
enum MarkerKind {
    ArrowMarker,
    ArrowUp,
    ArrowDown,
    Note,
    PriceNote,
    Pin,
    Table,
    Comment,
    PriceLabel,
    Signpost,
    Flag,
    Image,
    Post,
    Idea,
}

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
enum Drawn {
    HLine(f64),
    VLine(f64),
    Trend([f64; 2], [f64; 2]),
    Ray([f64; 2], [f64; 2]),
    InfoLine([f64; 2], [f64; 2]),
    Extended([f64; 2], [f64; 2]),
    TrendAngle([f64; 2], [f64; 2]),
    HRay([f64; 2]),
    Crossline([f64; 2]),
    ParallelChannel([[f64; 2]; 3]),
    Regression([f64; 2], [f64; 2]),
    FlatTopBottom([[f64; 2]; 3]),
    Disjoint([[f64; 2]; 4]),
    Rect([f64; 2], [f64; 2]),
    Fib([f64; 2], [f64; 2]),
    Measure([f64; 2], [f64; 2]),
    Pitchfork([[f64; 2]; 3], PitchforkKind),
    FibExt([[f64; 2]; 3]),
    FibChannel([[f64; 2]; 3]),
    FibTimeZone([f64; 2], [f64; 2]),
    SpeedFan([f64; 2], [f64; 2]),
    TrendFibTime([[f64; 2]; 3]),
    FibCircles([f64; 2], [f64; 2]),
    FibSpiral([f64; 2], [f64; 2]),
    SpeedArcs([f64; 2], [f64; 2]),
    FibWedge([[f64; 2]; 3]),
    Pitchfan([[f64; 2]; 3]),
    GannBox([f64; 2], [f64; 2]),
    GannSquareFixed([f64; 2], [f64; 2]),
    GannSquare([f64; 2], [f64; 2]),
    GannFan([f64; 2], [f64; 2]),
    Pattern(Vec<[f64; 2]>, PatternKind),
    LongPosition([[f64; 2]; 3]),
    ShortPosition([[f64; 2]; 3]),
    PositionForecast([f64; 2], [f64; 2]),
    BarsPattern([f64; 2], [f64; 2]),
    GhostFeed([f64; 2], [f64; 2]),
    Sector([[f64; 2]; 3]),
    AnchoredVwap([f64; 2]),
    FixedRangeVp([f64; 2], [f64; 2]),
    AnchoredVp([f64; 2]),
    PriceRange([f64; 2], [f64; 2]),
    DateRange([f64; 2], [f64; 2]),
    DatePriceRange([f64; 2], [f64; 2]),
    Highlight(Vec<[f64; 2]>),
    Shape(Vec<[f64; 2]>, ShapeKind),
    Marker([f64; 2], MarkerKind, String),
    Emoji([f64; 2], String),
    MeasureMode([f64; 2], [f64; 2], u8),
    MultiMeasure(Vec<[f64; 2]>),
    Brush(Vec<[f64; 2]>),
    TextNote([f64; 2], String),
    Icon([f64; 2]),
}

enum DrawAction {
    AddHLine(f64),
    AddVLine(f64),
    Click([f64; 2]),
    AddBrush(Vec<[f64; 2]>),
    AddHighlight(Vec<[f64; 2]>),
    PlaceMarker([f64; 2], MarkerKind, bool),
    MeasureClick([f64; 2]),
    MeasureDragStart([f64; 2]),
    MeasureDragEnd([f64; 2]),
    PlaceText([f64; 2]),
    PlaceIcon([f64; 2], String),
    ZoomTo([f64; 2], [f64; 2]),
    EraseAt([f64; 2], f64, f64),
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
    pending_points: Vec<[f64; 2]>,
    brush_current: Vec<[f64; 2]>,
    zoom_start: Option<[f64; 2]>,
    zoom_bounds: Option<([f64; 2], [f64; 2])>,
    magnet: bool,
    lock_drawings: bool,
    flyout: Option<(&'static str, f32)>,
    text_popup: Option<[f64; 2]>,
    text_input: String,
    text_popup_marker: Option<MarkerKind>,
    icon_tab: usize,
    icon_category: usize,
    selected_emoji: String,
    pending_measure: Option<[f64; 2]>,
    undo_stack: Vec<Vec<Drawn>>,
    redo_stack: Vec<Vec<Drawn>>,
    prev_drawings: Vec<Drawn>,
    measure_dragging: bool,
    right_panel: RightPanel,
    range: Option<usize>,
    reset_view: bool,
    axis_drag: Option<(&'static str, ChartZone)>,
    // Backtester
    show_backtest: bool,
    bt_strategy: Strategy,
    bt_result: Option<BacktestResult>,
    // Signal alerts
    alert_store: AlertStore,
    alert_rx: Receiver<Snapshot>,
    watch_symbols: Arc<Mutex<Vec<String>>>,
    unacked_alerts: usize,
    alert_symbol: String,
    alert_kind: AlertKind,
    alert_threshold: String,
    alert_action_side: String,
    alert_action_qty: String,
    // Bot plugin (external process)
    bot_stdin: Option<std::process::ChildStdin>,
    bot_child: Option<std::process::Child>,
    bot_rx: Option<Receiver<BotResponse>>,
    bot_next_id: u64,
    bot_mode: BotMode,
    bot_token_input: String,
    bot_log: Vec<String>,
    bot_killed: bool,
    tickets: Vec<OrderTicket>,
    ticket_symbol: String,
    ticket_side: String,
    ticket_qty: String,
    ticket_price: String,
    // Parallel markets view
    values_tooltip: bool,
    drawings_snapshot: String,
    price_h: f32,
    sub_h: f32,
    show_parallel: bool,
    parallel_cache: Option<ParallelCache>,
    parallel_years: f64,
}


impl Default for AppState {
    fn default() -> Self {
        let alert_store = AlertStore::load();
        let watch_symbols = Arc::new(Mutex::new(alert_store.watched_symbols()));
        let (alert_tx, alert_rx) = channel::<Snapshot>();
        spawn_alert_poller(watch_symbols.clone(), alert_tx);
        let mut state = Self {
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
            pending_points: Vec::new(),
            brush_current: Vec::new(),
            zoom_start: None,
            zoom_bounds: None,
            magnet: false,
            lock_drawings: false,
            flyout: None,
            text_popup: None,
            text_input: String::new(),
            text_popup_marker: None,
            icon_tab: 0,
            icon_category: 0,
            selected_emoji: "😀".to_string(),
            pending_measure: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            prev_drawings: Vec::new(),
            measure_dragging: false,
            right_panel: RightPanel::None,
            range: None,
            reset_view: false,
            axis_drag: None,
            show_backtest: false,
            bt_strategy: Strategy::SmaCross,
            bt_result: None,
            alert_store,
            alert_rx,
            watch_symbols,
            unacked_alerts: 0,
            alert_symbol: String::new(),
            alert_kind: AlertKind::PriceAbove,
            alert_threshold: String::new(),
            alert_action_side: "none".to_string(),
            alert_action_qty: String::new(),
            bot_stdin: None,
            bot_child: None,
            bot_rx: None,
            bot_next_id: 0,
            bot_mode: BotMode::Paper,
            bot_token_input: String::new(),
            bot_log: Vec::new(),
            bot_killed: false,
            tickets: Vec::new(),
            ticket_symbol: String::new(),
            ticket_side: "buy".to_string(),
            ticket_qty: String::new(),
            ticket_price: String::new(),
            values_tooltip: true,
            drawings_snapshot: String::new(),
            price_h: 340.0,
            sub_h: 120.0,
            show_parallel: false,
            parallel_cache: ParallelCache::load(),
            parallel_years: 5.0,
        };
        // TSE_DEMO=1: synthetic bars so layout can be verified offline.
        if std::env::var("TSE_DEMO").is_ok() {
            let mut price = 500.0f64;
            for i in 0..200 {
                let drift = ((i as f64) * 0.11).sin() * 6.0 + 1.2;
                let open = price;
                let close = (price + drift).max(50.0);
                state.bars.push(OhlcvBar {
                    date: format!("2026{:04}", 101 + i),
                    open,
                    high: open.max(close) + 4.0,
                    low: open.min(close) - 4.0,
                    close,
                    volume: 1_000_000.0 + (i as f64 * 37_000.0) % 5_000_000.0,
                });
                price = close;
            }
            state.prices = state.bars.iter().map(|b| b.close).collect();
            state.dates = state.bars.iter().map(|b| b.date.clone()).collect();
            state.rsi = calculate_rsi(&state.prices, 14);
            state.current_symbol = "DEMO".to_string();
            state.name = "Demo".to_string();
            state.show_macd = true;
            state.reset_view = true;
        }
        state
    }
}

fn series_points(series: &[(usize, f64)]) -> PlotPoints {
    series.iter().map(|&(i, v)| [i as f64, v]).collect()
}

fn series_points_from(series: &[(usize, f64)], start: usize) -> PlotPoints {
    series
        .iter()
        .filter(|&&(i, _)| i >= start)
        .map(|&(i, v)| [i as f64, v])
        .collect()
}

/// Thousands-separated number, TradingView axis style (43,917).
fn fmt_num(v: f64) -> String {
    let neg = v < 0.0;
    let a = v.abs();
    let int_part = a.trunc() as i64;
    let digits = int_part.to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    let frac = a - int_part as f64;
    let body = if frac > 0.005 {
        format!("{}.{:02}", out, (frac * 100.0).round() as i64)
    } else {
        out
    };
    if neg {
        format!("-{body}")
    } else {
        body
    }
}

/// Which part of a chart the pointer is over. TradingView treats the price
/// scale (right strip) and the date/time scale (bottom strip) as scaling
/// controls in their own right, separate from the chart area.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ChartZone {
    Chart,
    PriceAxis,
    DateAxis,
}

fn chart_zone(
    pointer: egui::Pos2,
    plot_rect: egui::Rect,
    complete_rect: egui::Rect,
) -> Option<ChartZone> {
    if !complete_rect.contains(pointer) {
        return None;
    }
    if pointer.x > plot_rect.right() {
        // Right strip, including the bottom-right corner: price scale.
        Some(ChartZone::PriceAxis)
    } else if pointer.y > plot_rect.bottom() {
        // Bottom strip: date/time scale.
        Some(ChartZone::DateAxis)
    } else if plot_rect.contains(pointer) {
        Some(ChartZone::Chart)
    } else {
        None
    }
}

/// Mouse-wheel zoom factor. egui reports a positive scroll delta when the
/// wheel rolls up (content moves down), so wheel-up zooms in (factor > 1)
/// and wheel-down zooms out, matching TradingView.
fn wheel_factor(scroll_y: f32) -> f64 {
    (scroll_y as f64 / 320.0).exp().clamp(0.5, 2.0)
}

/// Scale one axis of `bounds` by `factor` (>1 zooms in, <1 zooms out),
/// keeping `anchor` fixed on that axis and clamping the visible span.
/// Price-axis scaling changes only Y; chart/date-axis scaling changes only X.
fn scale_bounds(
    bounds: PlotBounds,
    zone: ChartZone,
    factor: f64,
    anchor: PlotPoint,
    x_span_limits: (f64, f64),
    y_span_limits: (f64, f64),
) -> PlotBounds {
    let min = bounds.min();
    let max = bounds.max();
    if !factor.is_finite() || factor <= 0.0 {
        return bounds;
    }
    match zone {
        ChartZone::PriceAxis => {
            let old_span = max[1] - min[1];
            if old_span <= 0.0 || !old_span.is_finite() {
                return bounds;
            }
            let span = (old_span / factor).clamp(y_span_limits.0, y_span_limits.1);
            let ratio = ((anchor.y - min[1]) / old_span).clamp(0.0, 1.0);
            let new_min_y = anchor.y - ratio * span;
            PlotBounds::from_min_max([min[0], new_min_y], [max[0], new_min_y + span])
        }
        ChartZone::Chart | ChartZone::DateAxis => {
            let old_span = max[0] - min[0];
            if old_span <= 0.0 || !old_span.is_finite() {
                return bounds;
            }
            let span = (old_span / factor).clamp(x_span_limits.0, x_span_limits.1);
            let ratio = ((anchor.x - min[0]) / old_span).clamp(0.0, 1.0);
            let new_min_x = anchor.x - ratio * span;
            PlotBounds::from_min_max([new_min_x, min[1]], [new_min_x + span, max[1]])
        }
    }
}

/// TradingView-style axis scaling for one plot:
/// - wheel over the price axis scales the price (Y) axis only;
/// - wheel over the date axis or the chart scales the time (X) axis only;
/// - dragging the price/date axis scales that axis;
/// - double-clicking an axis resets that axis (double-click chart resets both).
/// Scroll over the chart/axes is consumed so the outer page does not scroll.
#[allow(clippy::too_many_arguments)]
fn handle_chart_scaling(
    plot_ui: &mut egui_plot::PlotUi,
    complete_rect: egui::Rect,
    plot_name: &'static str,
    axis_drag: &mut Option<(&'static str, ChartZone)>,
    reset_x: (f64, f64),
    reset_y: Option<(f64, f64)>,
    x_span_limits: (f64, f64),
    y_span_limits: (f64, f64),
    skip: bool,
) {
    if skip {
        return;
    }
    let plot_rect = plot_ui.response().rect;
    let input = plot_ui.ctx().input(|i| {
        (
            i.pointer.hover_pos().or_else(|| i.pointer.latest_pos()),
            i.smooth_scroll_delta,
            i.zoom_delta(),
            i.pointer.primary_pressed(),
            i.pointer.primary_down(),
            i.pointer.primary_released(),
            i.pointer.delta(),
            i.pointer.button_double_clicked(egui::PointerButton::Primary),
        )
    });
    let (pointer, scroll, zoom, pressed, down, released, pointer_delta, double_clicked) = input;
    let Some(pointer) = pointer else {
        return;
    };
    if released {
        if let Some((name, _)) = *axis_drag {
            if name == plot_name {
                *axis_drag = None;
            }
        }
    }
    let Some(zone) = chart_zone(pointer, plot_rect, complete_rect) else {
        return;
    };
    match zone {
        ChartZone::PriceAxis => plot_ui
            .ctx()
            .set_cursor_icon(egui::CursorIcon::ResizeVertical),
        ChartZone::DateAxis => plot_ui
            .ctx()
            .set_cursor_icon(egui::CursorIcon::ResizeHorizontal),
        ChartZone::Chart => {}
    }

    let bounds = plot_ui.plot_bounds();
    let min = bounds.min();
    let max = bounds.max();
    let anchor = plot_ui.plot_from_screen(pointer);
    let center = PlotPoint::new((min[0] + max[0]) / 2.0, (min[1] + max[1]) / 2.0);

    if double_clicked {
        let new_bounds = match zone {
            ChartZone::PriceAxis => match reset_y {
                Some((lo, hi)) => PlotBounds::from_min_max([min[0], lo], [max[0], hi]),
                None => {
                    plot_ui.set_auto_bounds(egui::Vec2b { x: false, y: true });
                    bounds
                }
            },
            ChartZone::DateAxis => {
                PlotBounds::from_min_max([reset_x.0, min[1]], [reset_x.1, max[1]])
            }
            ChartZone::Chart => match reset_y {
                Some((lo, hi)) => {
                    PlotBounds::from_min_max([reset_x.0, lo], [reset_x.1, hi])
                }
                None => {
                    plot_ui.set_auto_bounds(egui::Vec2b { x: false, y: true });
                    PlotBounds::from_min_max([reset_x.0, min[1]], [reset_x.1, max[1]])
                }
            },
        };
        if new_bounds.min() != min || new_bounds.max() != max {
            plot_ui.set_plot_bounds(new_bounds);
        }
        plot_ui
            .ctx()
            .input_mut(|i| i.smooth_scroll_delta = egui::Vec2::ZERO);
        return;
    }

    // Axis drag scaling (TradingView: drag the scale itself).
    if pressed && zone != ChartZone::Chart {
        *axis_drag = Some((plot_name, zone));
    }
    let dragging_axis = down
        && *axis_drag == Some((plot_name, zone))
        && zone != ChartZone::Chart;
    if dragging_axis && pointer_delta != egui::Vec2::ZERO {
        let factor = match zone {
            ChartZone::PriceAxis => (-pointer_delta.y as f64 / 180.0).exp(),
            ChartZone::DateAxis => (pointer_delta.x as f64 / 180.0).exp(),
            ChartZone::Chart => 1.0,
        };
        if factor != 1.0 {
            plot_ui.set_plot_bounds(scale_bounds(
                bounds,
                zone,
                factor,
                center,
                x_span_limits,
                y_span_limits,
            ));
        }
        return;
    }

    // Wheel / ctrl-wheel / pinch scaling.
    let effective_scroll = if scroll.y != 0.0 { scroll.y } else { -scroll.x };
    let factor = if zoom != 1.0 {
        (zoom as f64).clamp(0.5, 2.0)
    } else if effective_scroll != 0.0 {
        wheel_factor(effective_scroll)
    } else {
        return;
    };
    plot_ui.set_plot_bounds(scale_bounds(
        bounds,
        zone,
        factor,
        anchor,
        x_span_limits,
        y_span_limits,
    ));
    // Consume the scroll so the surrounding ScrollArea does not also move.
    plot_ui
        .ctx()
        .input_mut(|i| i.smooth_scroll_delta = egui::Vec2::ZERO);
}

const TV_BLACK: egui::Color32 = egui::Color32::from_rgb(13, 14, 19);
const TV_PANEL: egui::Color32 = egui::Color32::from_rgb(19, 23, 34);
const TV_BLUE: egui::Color32 = egui::Color32::from_rgb(41, 98, 255);
const TV_TEXT: egui::Color32 = egui::Color32::from_rgb(209, 212, 220);

fn install_tv_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = TV_PANEL;
    visuals.window_fill = TV_PANEL;
    visuals.extreme_bg_color = egui::Color32::from_rgb(42, 46, 57);
    visuals.faint_bg_color = egui::Color32::from_rgb(30, 34, 45);
    visuals.override_text_color = Some(TV_TEXT);
    visuals.selection.bg_fill = TV_BLUE;
    visuals.selection.stroke = egui::Stroke::new(1.0, TV_BLUE);
    visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(42, 46, 57);
    visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(54, 60, 78);
    visuals.widgets.active.bg_fill = TV_BLUE;
    ctx.set_visuals(visuals);
}

fn rail_button(ui: &mut egui::Ui, label: &str, selected: bool) -> bool {
    let mut btn = egui::Button::new(egui::RichText::new(label).size(15.0))
        .min_size(egui::vec2(42.0, 42.0));
    if selected {
        btn = btn.fill(TV_BLUE);
    }
    ui.add(btn).clicked()
}

/// TradingView-style line icons for the left drawing toolbar, drawn as
/// vector strokes (the bundled fonts have no suitable glyphs).
fn draw_tool_icon(painter: &egui::Painter, c: egui::Pos2, icon: &str, color: egui::Color32) {
    let st = egui::Stroke::new(1.6, color);
    let p = |x: f32, y: f32| egui::pos2(c.x + x, c.y + y);
    let line = |a: (f32, f32), b: (f32, f32)| painter.line_segment([p(a.0, a.1), p(b.0, b.1)], st);
    let circ = |x: f32, y: f32, r: f32| painter.circle_stroke(p(x, y), r, st);
    let dot = |x: f32, y: f32| painter.circle_filled(p(x, y), 1.7, color);
    match icon {
        "crosshair" => {
            line((-12.0, 0.0), (-4.0, 0.0));
            line((4.0, 0.0), (12.0, 0.0));
            line((0.0, -12.0), (0.0, -4.0));
            line((0.0, 4.0), (0.0, 12.0));
        }
        "trend" => {
            line((-9.0, 9.0), (9.0, -9.0));
            circ(-10.0, 10.0, 2.6);
            circ(10.0, -10.0, 2.6);
        }
        "hlines" => {
            for (y, x) in [(-8.0, -9.0), (0.0, 9.0), (8.0, -9.0)] {
                line((-11.0, y), (11.0, y));
                circ(x, y, 2.4);
            }
        }
        "pitchfork" => {
            let pts = [(-9.0, -7.0), (9.0, -10.0), (-6.0, 9.0), (8.0, 7.0)];
            line(pts[0], pts[1]);
            line(pts[0], pts[2]);
            line(pts[1], pts[3]);
            line(pts[2], pts[3]);
            line(pts[0], pts[3]);
            for (x, y) in pts {
                circ(x, y, 2.6);
            }
        }
        "fib" => {
            line((-11.0, -10.0), (11.0, -10.0));
            line((-11.0, -3.0), (7.0, -3.0));
            line((-11.0, 4.0), (11.0, 4.0));
            line((-11.0, 11.0), (4.0, 11.0));
            line((-11.0, -10.0), (-11.0, 11.0));
        }
        "brush" => {
            let pts = [(-11.0, 10.0), (-4.0, 2.0), (2.0, -4.0), (9.0, -9.0)];
            for w in pts.windows(2) {
                line(w[0], w[1]);
            }
            line((9.0, -9.0), (12.0, -12.0));
            line((6.0, -12.0), (12.0, -6.0));
            dot(-11.0, 10.0);
        }
        "text" => {
            line((-9.0, -10.0), (9.0, -10.0));
            line((0.0, -10.0), (0.0, 11.0));
        }
        "smiley" => {
            circ(0.0, 0.0, 11.0);
            dot(-4.0, -3.0);
            dot(4.0, -3.0);
            let mut prev = (-5.0f32, 3.0f32);
            for i in 1..=6 {
                let t = i as f32 / 6.0;
                let x = -5.0 + 10.0 * t;
                let y = 3.0 + 3.5 * (std::f32::consts::PI * t).sin();
                line(prev, (x, y));
                prev = (x, y);
            }
        }
        "measure_bars" => {
            line((-11.0, -11.0), (-11.0, 11.0));
            line((11.0, -11.0), (11.0, 11.0));
            line((0.0, -7.0), (0.0, 7.0));
            line((-7.0, 0.0), (7.0, 0.0));
            line((-4.0, -4.0), (4.0, 4.0));
            line((4.0, -4.0), (-4.0, 4.0));
        }
        "ruler" => {
            let pts = [(-12.0, 6.0), (6.0, -12.0), (12.0, -6.0), (-6.0, 12.0), (-12.0, 6.0)];
            for w in pts.windows(2) {
                line(w[0], w[1]);
            }
            for t in [0.25f32, 0.5, 0.75] {
                let x = -12.0 + 18.0 * t;
                let y = 6.0 - 18.0 * t;
                line((x, y), (x + 3.0, y + 3.0));
            }
        }
        "zoom" => {
            circ(-2.0, -2.0, 8.0);
            line((4.0, 4.0), (11.0, 11.0));
            line((-6.0, -2.0), (2.0, -2.0));
            line((-2.0, -6.0), (-2.0, 2.0));
        }
        "magnet" => {
            line((-8.0, -11.0), (-8.0, 3.0));
            line((8.0, -11.0), (8.0, 3.0));
            line((-11.0, -11.0), (-5.0, -11.0));
            line((5.0, -11.0), (11.0, -11.0));
            let mut prev = (-8.0f32, 3.0f32);
            for i in 1..=8 {
                let t = i as f32 / 8.0;
                let ang = std::f32::consts::PI * t;
                let x = -8.0 * ang.cos();
                let y = 3.0 + 8.0 * ang.sin();
                line(prev, (x, y));
                prev = (x, y);
            }
        }
        "lock_pencil" => {
            line((-11.0, 11.0), (4.0, -4.0));
            line((4.0, -4.0), (8.0, -8.0));
            line((8.0, -8.0), (11.0, -5.0));
            line((11.0, -5.0), (-4.0, 10.0));
            painter.rect_stroke(
                egui::Rect::from_min_max(p(2.0, 5.0), p(12.0, 13.0)),
                1.5,
                st,
            );
            let mut prev = (4.0f32, 5.0f32);
            for i in 1..=6 {
                let t = i as f32 / 6.0;
                let ang = std::f32::consts::PI * t;
                let x = 7.0 - 3.0 * ang.cos();
                let y = 5.0 - 3.5 * ang.sin();
                line(prev, (x, y));
                prev = (x, y);
            }
        }
        "undo" => {
            let mut prev = (8.0f32, 8.0f32);
            for i in 1..=8 {
                let t = i as f32 / 8.0;
                let ang = -0.4 + t * 3.6;
                let x = 8.5 * ang.cos();
                let y = 8.5 * ang.sin();
                line(prev, (x, y));
                prev = (x, y);
            }
            line(prev, (prev.0 + 1.0, prev.1 - 6.0));
            line(prev, (prev.0 + 6.0, prev.1 + 1.0));
        }
        "trash" => {
            line((-9.0, -7.0), (9.0, -7.0));
            line((-4.0, -7.0), (-4.0, -11.0));
            line((4.0, -7.0), (4.0, -11.0));
            line((-4.0, -11.0), (4.0, -11.0));
            line((-7.0, -7.0), (-6.0, 11.0));
            line((7.0, -7.0), (6.0, 11.0));
            line((-6.0, 11.0), (6.0, 11.0));
            line((0.0, -3.0), (0.0, 7.0));
        }
        _ => {}
    }
}

#[derive(PartialEq)]
enum RailClick {
    None,
    Main,
    Arrow,
}

/// One TradingView-style toolbar button: vector icon, dark-gray rounded
/// square when selected, optional flyout chevron on the right edge.
fn tool_button(
    ui: &mut egui::Ui,
    icon: &str,
    tooltip: &str,
    selected: bool,
    has_flyout: bool,
) -> RailClick {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(48.0, 42.0), egui::Sense::click());
    let resp = resp.on_hover_text(tooltip);
    let center = egui::pos2(rect.min.x + 22.0, rect.center().y);
    let painter = ui.painter();
    if selected {
        painter.rect_filled(
            egui::Rect::from_center_size(center, egui::vec2(38.0, 38.0)),
            8.0,
            egui::Color32::from_rgb(58, 58, 58),
        );
    } else if resp.hovered() {
        painter.rect_filled(
            egui::Rect::from_center_size(center, egui::vec2(38.0, 38.0)),
            8.0,
            egui::Color32::from_rgb(42, 42, 42),
        );
    }
    let color = if selected || resp.hovered() {
        egui::Color32::WHITE
    } else {
        egui::Color32::from_rgb(190, 190, 190)
    };
    draw_tool_icon(painter, center, icon, color);
    if has_flyout {
        let a = egui::pos2(rect.max.x - 2.0, rect.center().y);
        let st = egui::Stroke::new(2.0, egui::Color32::from_rgb(210, 210, 210));
        painter.line_segment([egui::pos2(a.x - 5.0, a.y - 6.0), a], st);
        painter.line_segment([a, egui::pos2(a.x - 5.0, a.y + 6.0)], st);
    }
    if has_flyout && resp.secondary_clicked() {
        return RailClick::Arrow;
    }
    if resp.clicked() {
        if has_flyout {
            if let Some(pos) = resp.interact_pointer_pos() {
                if pos.x > rect.min.x + 33.0 {
                    return RailClick::Arrow;
                }
            }
        }
        return RailClick::Main;
    }
    RailClick::None
}

/// Snap a chart point to the nearest bar's OHLC when the magnet is on.

/// Extend segment a->b to plot bounds (left/right as requested).
fn extend_segment(
    a: [f64; 2],
    b: [f64; 2],
    bounds: egui_plot::PlotBounds,
    left: bool,
    right: bool,
) -> ([f64; 2], [f64; 2]) {
    let dx = b[0] - a[0];
    if dx.abs() < 1e-9 {
        return (a, b);
    }
    let slope = (b[1] - a[1]) / dx;
    let at = |x: f64| [x, a[1] + slope * (x - a[0])];
    let start = if left { at(bounds.min()[0]) } else { a };
    let end = if right { at(bounds.max()[0]) } else { b };
    (start, end)
}

/// Pitchfork lines (median + parallels) for the four variants.
fn pitchfork_lines(
    pts: [[f64; 2]; 3],
    kind: PitchforkKind,
    bounds: egui_plot::PlotBounds,
) -> Vec<([f64; 2], [f64; 2])> {
    let [p0, p1, p2] = pts;
    let mid = [(p1[0] + p2[0]) / 2.0, (p1[1] + p2[1]) / 2.0];
    let origin = match kind {
        PitchforkKind::Andrews | PitchforkKind::Inside => p0,
        // Schiff: origin moved halfway toward the pivots' midpoint.
        PitchforkKind::Schiff => [(p0[0] + mid[0]) / 2.0, (p0[1] + mid[1]) / 2.0],
        // Modified Schiff: halfway in price only, same bar as origin.
        PitchforkKind::ModifiedSchiff => [p0[0], (p0[1] + mid[1]) / 2.0],
    };
    let dir = [mid[0] - origin[0], mid[1] - origin[1]];
    let ray = |from: [f64; 2]| {
        let to = [from[0] + dir[0] * 4.0, from[1] + dir[1] * 4.0];
        extend_segment(from, to, bounds, false, true)
    };
    let mut lines = vec![ray(origin)];
    match kind {
        PitchforkKind::Inside => {
            // Parallels through the quarter points between median and pivots.
            for p in [p1, p2] {
                let q = [(mid[0] + p[0]) / 2.0, (mid[1] + p[1]) / 2.0];
                lines.push(ray(q));
            }
        }
        _ => {
            lines.push(ray(p1));
            lines.push(ray(p2));
        }
    }
    lines
}

/// Least-squares regression over closes in [x1, x2]: (slope, intercept, sigma).
fn regression_fit(bars: &[OhlcvBar], x1: f64, x2: f64) -> Option<(f64, f64, f64)> {
    let (lo, hi) = (x1.min(x2).ceil() as i64, x1.max(x2).floor() as i64);
    let pts: Vec<(f64, f64)> = (lo..=hi)
        .filter(|i| *i >= 0 && (*i as usize) < bars.len())
        .map(|i| (i as f64, bars[i as usize].close))
        .collect();
    if pts.len() < 3 {
        return None;
    }
    let n = pts.len() as f64;
    let mx = pts.iter().map(|p| p.0).sum::<f64>() / n;
    let my = pts.iter().map(|p| p.1).sum::<f64>() / n;
    let sxx: f64 = pts.iter().map(|p| (p.0 - mx).powi(2)).sum();
    if sxx <= 0.0 {
        return None;
    }
    let slope = pts.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum::<f64>() / sxx;
    let intercept = my - slope * mx;
    let sigma = (pts
        .iter()
        .map(|p| (p.1 - (slope * p.0 + intercept)).powi(2))
        .sum::<f64>()
        / n)
        .sqrt();
    Some((slope, intercept, sigma))
}



#[derive(serde::Serialize, serde::Deserialize)]
struct SavedDrawings {
    /// Date of the last bar when saved + its index, so drawings can be
    /// re-anchored when the 200-bar window slides forward.
    anchor_date: String,
    anchor_index: f64,
    drawings: Vec<Drawn>,
}

fn shape_kind(tool: Tool) -> Option<ShapeKind> {
    Some(match tool {
        Tool::Arrow => ShapeKind::Arrow,
        Tool::RotatedRect => ShapeKind::RotatedRect,
        Tool::PathShape => ShapeKind::Path,
        Tool::CircleShape => ShapeKind::Circle,
        Tool::EllipseShape => ShapeKind::Ellipse,
        Tool::PolylineShape => ShapeKind::Polyline,
        Tool::TriangleShape => ShapeKind::Triangle,
        Tool::ArcShape => ShapeKind::Arc,
        Tool::CurveShape => ShapeKind::Curve,
        Tool::DoubleCurve => ShapeKind::DoubleCurve,
        Tool::Callout => ShapeKind::Callout,
        _ => return None,
    })
}
fn marker_kind(tool: Tool) -> Option<(MarkerKind, bool)> {
    Some(match tool {
        Tool::ArrowMarker => (MarkerKind::ArrowMarker, false),
        Tool::ArrowMarkUp => (MarkerKind::ArrowUp, false),
        Tool::ArrowMarkDown => (MarkerKind::ArrowDown, false),
        Tool::Note => (MarkerKind::Note, true),
        Tool::PriceNote => (MarkerKind::PriceNote, false),
        Tool::Pin => (MarkerKind::Pin, false),
        Tool::TableNote => (MarkerKind::Table, true),
        Tool::Comment => (MarkerKind::Comment, true),
        Tool::PriceLabel => (MarkerKind::PriceLabel, false),
        Tool::Signpost => (MarkerKind::Signpost, true),
        Tool::FlagMark => (MarkerKind::Flag, false),
        Tool::ImageMark => (MarkerKind::Image, false),
        Tool::PostMark => (MarkerKind::Post, true),
        Tool::IdeaMark => (MarkerKind::Idea, true),
        _ => return None,
    })
}
fn draw_measure(
    plot_ui: &mut egui_plot::PlotUi,
    a: [f64; 2],
    b: [f64; 2],
    bars: &[crate::market::Bar],
    mode: u8,
) {
    let change = b[1] - a[1];
    let blue = if change > 0.0 {
        egui::Color32::from_rgb(8, 153, 129)
    } else if change < 0.0 {
        egui::Color32::from_rgb(242, 54, 69)
    } else {
        egui::Color32::from_rgb(41, 98, 255)
    };
    let rect = vec![a, [b[0], a[1]], b, [a[0], b[1]]];
    plot_ui.polygon(
        egui_plot::Polygon::new(PlotPoints::from(rect))
            .fill_color(egui::Color32::from_rgba_unmultiplied(
                blue.r(),
                blue.g(),
                blue.b(),
                40,
            ))
            .stroke(egui::Stroke::new(1.0, blue)),
    );
    let cx = (a[0] + b[0]) / 2.0;
    let cy = (a[1] + b[1]) / 2.0;
    plot_ui.line(Line::new(PlotPoints::from(vec![[cx, a[1]], [cx, b[1]]])).color(blue));
    plot_ui.line(Line::new(PlotPoints::from(vec![[a[0], cy], [b[0], cy]])).color(blue));
    let pct = if a[1] != 0.0 { change / a[1] * 100.0 } else { 0.0 };
    let lo = (a[0].min(b[0]).round() as i64).max(0) as usize;
    let hi = ((a[0].max(b[0]).round() as i64).max(0) as usize).min(bars.len());
    let slice = if lo < hi { &bars[lo..hi] } else { &[] };
    let bars_n = slice.len();
    let mut label = format!(
        "{:+} ({:+.2}%)
{} bars",
        fmt_num(change),
        pct,
        bars_n
    );
    if mode == 1 {
        let total: f64 = slice.iter().map(|x| x.volume).sum();
        let avg = if bars_n > 0 { total / bars_n as f64 } else { 0.0 };
        let maxv = slice.iter().map(|x| x.volume).fold(0.0, f64::max);
        label = format!(
            "Volume {}
avg {} · max {}",
            fmt_num(total),
            fmt_num(avg),
            fmt_num(maxv)
        );
    } else if mode == 2 && bars_n > 1 {
        let hi_p = slice.iter().map(|x| x.high).fold(f64::MIN, f64::max);
        let lo_p = slice.iter().map(|x| x.low).fold(f64::MAX, f64::min);
        let atr: f64 = slice
            .windows(2)
            .map(|w| {
                (w[1].high - w[1].low)
                    .max((w[1].high - w[0].close).abs())
                    .max((w[1].low - w[0].close).abs())
            })
            .sum::<f64>()
            / (bars_n - 1) as f64;
        let rets: Vec<f64> = slice
            .windows(2)
            .filter(|w| w[0].close > 0.0)
            .map(|w| (w[1].close / w[0].close).ln())
            .collect();
        let mean = rets.iter().sum::<f64>() / rets.len().max(1) as f64;
        let sd = (rets.iter().map(|r| (r - mean).powi(2)).sum::<f64>()
            / rets.len().max(1) as f64)
            .sqrt()
            * 100.0;
        label = format!(
            "Range {} ({:.2}%)
ATR {} · σ {:.2}%/bar",
            fmt_num(hi_p - lo_p),
            if lo_p > 0.0 { (hi_p - lo_p) / lo_p * 100.0 } else { 0.0 },
            fmt_num(atr),
            sd
        );
    } else if bars_n > 0 {
        let hi_p = slice.iter().map(|x| x.high).fold(f64::MIN, f64::max);
        let lo_p = slice.iter().map(|x| x.low).fold(f64::MAX, f64::min);
        label = format!(
            "{:+} ({:+.2}%) {}
{} bars · H {} L {}",
            fmt_num(change),
            pct,
            fmt_num(change.abs()),
            bars_n,
            fmt_num(hi_p),
            fmt_num(lo_p)
        );
    }
    plot_ui.text(Text::new(
        PlotPoint::new(cx, a[1].max(b[1])),
        egui::RichText::new(label)
            .color(egui::Color32::WHITE)
            .background_color(blue)
            .strong(),
    ));
}

fn pattern_kind(tool: Tool) -> Option<PatternKind> {
    Some(match tool {
        Tool::Xabcd => PatternKind::Xabcd,
        Tool::Cypher => PatternKind::Cypher,
        Tool::HeadShoulders => PatternKind::HeadShoulders,
        Tool::Abcd => PatternKind::Abcd,
        Tool::TrianglePattern => PatternKind::Triangle,
        Tool::ThreeDrives => PatternKind::ThreeDrives,
        Tool::ElliottImpulse => PatternKind::ElliottImpulse,
        Tool::ElliottCorrection => PatternKind::ElliottCorrection,
        Tool::ElliottTriangle => PatternKind::ElliottTriangle,
        Tool::ElliottDoubleCombo => PatternKind::ElliottDoubleCombo,
        Tool::ElliottTripleCombo => PatternKind::ElliottTripleCombo,
        Tool::CyclicLines => PatternKind::CyclicLines,
        Tool::TimeCycles => PatternKind::TimeCycles,
        Tool::SineLine => PatternKind::SineLine,
        _ => return None,
    })
}

fn drawings_path() -> std::path::PathBuf {
    if let Ok(p) = std::env::var("TSE_DRAWINGS_FILE") {
        return std::path::PathBuf::from(p);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            return dir.join("drawings.json");
        }
    }
    std::path::PathBuf::from("drawings.json")
}

fn load_all_drawings() -> std::collections::BTreeMap<String, SavedDrawings> {
    std::fs::read_to_string(drawings_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn shift_drawings(drawings: &mut [Drawn], dx: f64) {
    if dx == 0.0 {
        return;
    }
    fn shift_pt(p: &mut [f64; 2], dx: f64) {
        p[0] += dx;
    }
    for d in drawings {
        match d {
            Drawn::HLine(_) | Drawn::HRay(_) => {}
            Drawn::VLine(x) => *x += dx,
            Drawn::Trend(a, b)
            | Drawn::Ray(a, b)
            | Drawn::InfoLine(a, b)
            | Drawn::Extended(a, b)
            | Drawn::TrendAngle(a, b)
            | Drawn::Rect(a, b)
            | Drawn::Fib(a, b)
            | Drawn::Measure(a, b)
            | Drawn::Regression(a, b)
            | Drawn::FibTimeZone(a, b)
            | Drawn::SpeedFan(a, b)
            | Drawn::FibCircles(a, b)
            | Drawn::FibSpiral(a, b)
            | Drawn::SpeedArcs(a, b)
            | Drawn::GannBox(a, b)
            | Drawn::GannSquareFixed(a, b)
            | Drawn::GannSquare(a, b)
            | Drawn::GannFan(a, b)
            | Drawn::PositionForecast(a, b)
            | Drawn::BarsPattern(a, b)
            | Drawn::GhostFeed(a, b)
            | Drawn::FixedRangeVp(a, b)
            | Drawn::PriceRange(a, b)
            | Drawn::DateRange(a, b)
            | Drawn::DatePriceRange(a, b) => {
                shift_pt(a, dx);
                shift_pt(b, dx);
            }
            Drawn::AnchoredVwap(at) | Drawn::AnchoredVp(at) => shift_pt(at, dx),
            Drawn::Crossline(at) | Drawn::Icon(at) => shift_pt(at, dx),
            Drawn::TextNote(at, _) => shift_pt(at, dx),
            Drawn::Marker(at, _, _) => shift_pt(at, dx),
            Drawn::Emoji(at, _) => shift_pt(at, dx),
            Drawn::MeasureMode(a, b, _) => {
                shift_pt(a, dx);
                shift_pt(b, dx);
            }
            Drawn::MultiMeasure(pts) => {
                for p in pts.iter_mut() {
                    shift_pt(p, dx);
                }
            }
            Drawn::Pitchfork(pts, _)
            | Drawn::ParallelChannel(pts)
            | Drawn::FlatTopBottom(pts)
            | Drawn::FibExt(pts)
            | Drawn::FibChannel(pts)
            | Drawn::TrendFibTime(pts)
            | Drawn::FibWedge(pts)
            | Drawn::Pitchfan(pts)
            | Drawn::LongPosition(pts)
            | Drawn::ShortPosition(pts)
            | Drawn::Sector(pts) => {
                for p in pts {
                    shift_pt(p, dx);
                }
            }
            Drawn::Disjoint(pts) => {
                for p in pts {
                    shift_pt(p, dx);
                }
            }
            Drawn::Brush(pts)
            | Drawn::Highlight(pts)
            | Drawn::Pattern(pts, _)
            | Drawn::Shape(pts, _) => {
                for p in pts {
                    shift_pt(p, dx);
                }
            }
        }
    }
}


fn snap_point(bars: &[OhlcvBar], p: [f64; 2], magnet: bool) -> [f64; 2] {
    if !magnet || bars.is_empty() {
        return p;
    }
    let idx = (p[0].round() as i64).clamp(0, bars.len() as i64 - 1) as usize;
    let b = &bars[idx];
    let y = [b.open, b.high, b.low, b.close]
        .into_iter()
        .min_by(|a, b| (a - p[1]).abs().partial_cmp(&(b - p[1]).abs()).unwrap())
        .unwrap_or(p[1]);
    [idx as f64, y]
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


/// Background poller: every TSE_ALERT_POLL_SECS (default 60) fetch a
/// snapshot for each watched symbol and send it to the UI thread.
fn spawn_alert_poller(watch: Arc<Mutex<Vec<String>>>, tx: Sender<Snapshot>) {
    std::thread::spawn(move || {
        let rt = match Runtime::new() {
            Ok(r) => r,
            Err(_) => return,
        };
        let poll_secs: u64 = std::env::var("TSE_ALERT_POLL_SECS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(60)
            .max(5);
        loop {
            let symbols = watch.lock().map(|w| w.clone()).unwrap_or_default();
            for symbol in symbols {
                let snap = rt.block_on(async {
                    let client = MarketClient::new();
                    let info = client.lookup_symbol(&symbol).await.ok()?;
                    let hist = client.get_history(&info.ins_code, 60).await.ok()?;
                    let prices: Vec<f64> = hist.iter().map(|b| b.close).collect();
                    let sma20 = sma_series(&prices, 20).last().map(|&(_, v)| v);
                    let vol_ratio = if hist.len() > 20 {
                        let prev: f64 =
                            hist[hist.len() - 21..hist.len() - 1].iter().map(|b| b.volume).sum::<f64>()
                                / 20.0;
                        if prev > 0.0 {
                            Some(hist.last().unwrap().volume / prev)
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    let change_pct = if prices.len() >= 2 {
                        let prev = prices[prices.len() - 2];
                        if prev > 0.0 {
                            Some((prices[prices.len() - 1] - prev) / prev * 100.0)
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    Some(Snapshot {
                        symbol: symbol.clone(),
                        last_price: info.last_price.or_else(|| prices.last().copied()),
                        rsi: calculate_rsi(&prices, 14),
                        sma20,
                        volume_ratio: vol_ratio,
                        daily_change_pct: change_pct,
                    })
                });
                if let Some(snap) = snap {
                    if tx.send(snap).is_err() {
                        return;
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_secs(poll_secs));
        }
    });
}

fn bot_plugin_path() -> std::path::PathBuf {
    if let Ok(p) = std::env::var("TSE_BOT_PLUGIN") {
        return std::path::PathBuf::from(p);
    }
    let name = if cfg!(windows) {
        "tse-bot-plugin.exe"
    } else {
        "tse-bot-plugin"
    };
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            return dir.join(name);
        }
    }
    std::path::PathBuf::from(name)
}

impl AppState {
    fn view_start(&self) -> usize {
        match self.range {
            Some(n) => self.bars.len().saturating_sub(n),
            None => 0,
        }
    }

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


impl AppState {
    fn sync_watch_symbols(&self) {
        if let Ok(mut w) = self.watch_symbols.lock() {
            *w = self.alert_store.watched_symbols();
        }
    }

    fn bot_running(&self) -> bool {
        self.bot_stdin.is_some()
    }

    fn bot_start(&mut self) {
        if self.bot_running() {
            return;
        }
        let path = bot_plugin_path();
        match std::process::Command::new(&path)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            Ok(mut child) => {
                let stdout = child.stdout.take();
                self.bot_stdin = child.stdin.take();
                self.bot_child = Some(child);
                let (tx, rx) = channel::<BotResponse>();
                if let Some(out) = stdout {
                    std::thread::spawn(move || {
                        for line in std::io::BufReader::new(out).lines() {
                            if let Ok(line) = line {
                                if let Ok(resp) = serde_json::from_str::<BotResponse>(&line) {
                                    if tx.send(resp).is_err() {
                                        break;
                                    }
                                }
                            }
                        }
                    });
                }
                self.bot_rx = Some(rx);
                self.bot_log
                    .push(format!("bot plugin started: {}", path.display()));
                self.bot_send(BotRequest::Hello);
                self.bot_send(BotRequest::SetMode { mode: self.bot_mode });
                if self.bot_killed {
                    self.bot_send(BotRequest::Kill { enabled: true });
                    self.bot_log
                        .push("kill switch re-applied to restarted plugin".to_string());
                }
            }
            Err(e) => {
                self.bot_log.push(format!(
                    "cannot start bot plugin {}: {e} (keep tse-bot-plugin beside the app)",
                    path.display()
                ));
            }
        }
    }

    fn bot_stop(&mut self) {
        if self.bot_running() {
            self.bot_send(BotRequest::Shutdown);
        }
        self.bot_stdin = None;
        if let Some(mut child) = self.bot_child.take() {
            let _ = child.wait();
        }
        self.bot_rx = None;
        self.bot_log.push("bot plugin stopped".to_string());
    }

    fn bot_send(&mut self, request: BotRequest) {
        self.bot_next_id += 1;
        let env = BotEnvelope {
            id: self.bot_next_id,
            request,
        };
        if let Some(stdin) = self.bot_stdin.as_mut() {
            if let Ok(line) = serde_json::to_string(&env) {
                if writeln!(stdin, "{line}").is_err() || stdin.flush().is_err() {
                    self.bot_log.push("bot plugin pipe broken — restart it".to_string());
                    self.bot_stdin = None;
                }
            }
        } else {
            self.bot_log
                .push("bot plugin not running — start it first".to_string());
        }
    }

    /// Drain alert snapshots + bot responses. Called every frame.
    fn poll_alerts_and_bot(&mut self, ctx: &egui::Context) {
        let mut fired_any = false;
        while let Ok(snap) = self.alert_rx.try_recv() {
            let fired = self.alert_store.evaluate_detailed(&snap);
            for (alert, msg) in fired {
                fired_any = true;
                self.unacked_alerts += 1;
                self.status = format!("ALERT: {msg}");
                if let (Some(side), true) = (&alert.action_side, alert.action_qty > 0) {
                    if let Some(price) = snap.last_price {
                        self.tickets.push(OrderTicket {
                            symbol: alert.symbol.clone(),
                            side: side.clone(),
                            quantity: alert.action_qty,
                            price_rial: price,
                            source: msg.clone(),
                            mode_at_creation: self.bot_mode,
                            created: std::time::Instant::now(),
                        });
                    }
                }
            }
        }
        if fired_any {
            self.alert_store.save();
        }
        if let Some(rx) = &self.bot_rx {
            while let Ok(resp) = rx.try_recv() {
                if resp.ok {
                    let text = resp
                        .result
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "ok".to_string());
                    let text: String = text.chars().take(300).collect();
                    self.bot_log.push(format!("#{} {text}", resp.id));
                } else {
                    self.bot_log.push(format!(
                        "#{} ERROR: {}",
                        resp.id,
                        resp.error.unwrap_or_default()
                    ));
                }
                if self.bot_log.len() > 100 {
                    let excess = self.bot_log.len() - 100;
                    self.bot_log.drain(..excess);
                }
            }
        }
        if !self.alert_store.alerts.is_empty() || self.bot_running() {
            ctx.request_repaint_after(std::time::Duration::from_secs(2));
        }
    }
}

impl eframe::App for AppState {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Persist drawings per symbol whenever they change.
        if !self.current_symbol.is_empty() && !self.dates.is_empty() {
            let snapshot = serde_json::to_string(&self.drawings).unwrap_or_default();
            if snapshot != self.drawings_snapshot {
                self.drawings_snapshot = snapshot;
                let mut all = load_all_drawings();
                if self.drawings.is_empty() {
                    all.remove(&self.current_symbol);
                } else {
                    all.insert(
                        self.current_symbol.clone(),
                        SavedDrawings {
                            anchor_date: self.dates.last().cloned().unwrap_or_default(),
                            anchor_index: (self.dates.len() - 1) as f64,
                            drawings: self.drawings.clone(),
                        },
                    );
                }
                if let Ok(text) = serde_json::to_string(&all) {
                    let _ = std::fs::write(drawings_path(), text);
                }
            }
        }
        // Undo/redo: snapshot drawings whenever they change.
        if self.drawings != self.prev_drawings {
            if !self.prev_drawings.is_empty() || !self.undo_stack.is_empty() {
                self.undo_stack.push(self.prev_drawings.clone());
                if self.undo_stack.len() > 100 {
                    self.undo_stack.remove(0);
                }
            }
            self.prev_drawings = self.drawings.clone();
        }
        let (ctrl_z, ctrl_y) = ctx.input(|i| {
            (
                i.modifiers.command && i.key_pressed(egui::Key::Z) && !i.modifiers.shift,
                (i.modifiers.command && i.key_pressed(egui::Key::Y))
                    || (i.modifiers.command
                        && i.modifiers.shift
                        && i.key_pressed(egui::Key::Z)),
            )
        });
        if ctrl_z && !self.lock_drawings {
            if let Some(prev) = self.undo_stack.pop() {
                self.redo_stack.push(self.drawings.clone());
                self.drawings = prev;
                self.prev_drawings = self.drawings.clone();
                self.pending = None;
                self.pending_points.clear();
                self.pending_measure = None;
            }
        }
        if ctrl_y && !self.lock_drawings {
            if let Some(next) = self.redo_stack.pop() {
                self.undo_stack.push(self.drawings.clone());
                self.drawings = next;
                self.prev_drawings = self.drawings.clone();
            }
        }
        if self.tool == Tool::MultiMeasure
            && ctx.input(|i| i.key_pressed(egui::Key::Enter))
            && self.pending_points.len() >= 2
        {
            let pts = std::mem::take(&mut self.pending_points);
            self.drawings.push(Drawn::MultiMeasure(pts));
        }
        // TradingView Alt shortcuts for line tools.
        ctx.input(|i| {
            if i.modifiers.alt {
                let tool = if i.key_pressed(egui::Key::T) {
                    Some(Tool::TrendLine)
                } else if i.key_pressed(egui::Key::H) {
                    Some(Tool::HLine)
                } else if i.key_pressed(egui::Key::J) {
                    Some(Tool::HRay)
                } else if i.key_pressed(egui::Key::V) {
                    Some(Tool::VLine)
                } else if i.key_pressed(egui::Key::C) {
                    Some(Tool::Crossline)
                } else if i.key_pressed(egui::Key::F) {
                    Some(Tool::Fib)
                } else {
                    None
                };
                if let Some(t) = tool {
                    self.tool = t;
                    self.pending = None;
                    self.pending_points.clear();
                }
            }
        });

        self.poll_alerts_and_bot(ctx);
        let black_frame = egui::Frame::none()
            .fill(TV_BLACK)
            .inner_margin(egui::Margin::symmetric(8.0, 5.0));

        // ---------- top bar (black, TradingView style) ----------
        egui::TopBottomPanel::top("top_panel")
            .frame(black_frame)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let submitted = symbol_text_edit(ui, &mut self.symbol_input);
                    if submitted
                        || ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new("Load").strong(),
                                )
                                .fill(TV_BLUE),
                            )
                            .clicked()
                    {
                        let sym = self.symbol_input.trim().to_string();
                        if !sym.is_empty() {
                            self.load_symbol(sym);
                        }
                    }
                    ui.separator();
                    ui.label(egui::RichText::new("1D").strong());
                    ui.label(match self.chart_type {
                        ChartType::Candles => "Candles",
                        ChartType::HeikinAshi => "Heikin Ashi",
                        ChartType::Line => "Line",
                        ChartType::Area => "Area",
                    });
                    ui.separator();
                    if ui.button("Indicators").clicked() {
                        self.right_panel = if self.right_panel == RightPanel::Indicators {
                            RightPanel::None
                        } else {
                            RightPanel::Indicators
                        };
                    }
                    if ui.button("Scan Channel").clicked() {
                        self.scan_channel();
                        self.right_panel = RightPanel::Symbols;
                    }
                    ui.toggle_value(&mut self.show_backtest, "Strategy Tester");
                    let alerts_label = if self.unacked_alerts > 0 {
                        format!("Alerts ({})", self.unacked_alerts)
                    } else {
                        "Alerts".to_string()
                    };
                    if ui.button(alerts_label).clicked() {
                        self.right_panel = if self.right_panel == RightPanel::Alerts {
                            RightPanel::None
                        } else {
                            RightPanel::Alerts
                        };
                        self.unacked_alerts = 0;
                    }
                    if ui
                        .selectable_label(self.show_parallel, rtl::visual("بازارهای موازی"))
                        .clicked()
                    {
                        self.show_parallel = !self.show_parallel;
                        if self.show_parallel && self.parallel_cache.is_none() {
                            self.refresh_parallel();
                        }
                    }
                    if ui.button("Bot").clicked() {
                        self.right_panel = if self.right_panel == RightPanel::Bot {
                            RightPanel::None
                        } else {
                            RightPanel::Bot
                        };
                    }
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            if let Some(p) = self.last_price {
                                ui.label(
                                    egui::RichText::new(fmt_num(p))
                                        .strong()
                                        .color(egui::Color32::WHITE),
                                );
                            }
                            if !self.current_symbol.is_empty() {
                                ui.label(rtl::visual(&format!(
                                    "{} — {}",
                                    self.current_symbol, self.name
                                )));
                            }
                        },
                    );
                });
            });

        // ---------- left rail: TradingView drawing toolbar ----------
        egui::SidePanel::left("tool_rail")
            .frame(egui::Frame::none().fill(egui::Color32::BLACK).inner_margin(3.0))
            .resizable(false)
            .exact_width(54.0)
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                // (icon, tooltip, tool, flyout group)
                let groups: [(&str, &str, Tool, Option<&'static str>); 13] = [
                    ("crosshair", "Cursor / Crosshair", Tool::Crosshair, Some("cursor")),
                    ("trend", "Trend line", Tool::TrendLine, Some("trend")),
                    ("hlines", "Horizontal / Vertical line", Tool::HLine, Some("lines")),
                    ("pitchfork", "Pitchfork / Rectangle", Tool::Pitchfork, Some("shapes")),
                    ("fib", "Fibonacci / Gann", Tool::Fib, Some("fib")),
                    ("pitchfork", "Patterns", Tool::Xabcd, Some("patterns")),
                    ("measure_bars", "Forecasting and measurement tools", Tool::LongPosition, Some("forecast")),
                    ("brush", "Brushes / Arrows / Shapes", Tool::Brush, Some("brush")),
                    ("text", "Text and notes", Tool::Text, Some("text")),
                    ("smiley", "Icons", Tool::Icon, Some("icons")),
                    ("measure_bars", "Measure", Tool::Measure, None),
                    ("ruler", "Ruler (measure)", Tool::Measure, None),
                    ("zoom", "Zoom (drag a rectangle)", Tool::Zoom, None),
                ];
                for (i, (icon, tip, tool, group)) in groups.iter().enumerate() {
                    if i == 8 {
                        ui.separator();
                    }
                    let selected = self.tool == *tool
                        || (i == 0
                            && matches!(
                                self.tool,
                                Tool::Cursor
                                    | Tool::HCursor
                                    | Tool::VCursor
                                    | Tool::Dot
                                    | Tool::Demonstration
                                    | Tool::Magic
                                    | Tool::Eraser
                            ))
                        || (i == 1
                            && matches!(
                                self.tool,
                                Tool::Ray
                                    | Tool::InfoLine
                                    | Tool::Extended
                                    | Tool::TrendAngle
                                    | Tool::HLine
                                    | Tool::HRay
                                    | Tool::VLine
                                    | Tool::Crossline
                                    | Tool::ParallelChannel
                                    | Tool::Regression
                                    | Tool::FlatTopBottom
                                    | Tool::Disjoint
                                    | Tool::Pitchfork
                                    | Tool::Schiff
                                    | Tool::ModifiedSchiff
                                    | Tool::InsidePitchfork
                            ))
                        || (i == 2 && matches!(self.tool, Tool::VLine | Tool::HRay | Tool::Crossline))
                        || (i == 7
                            && matches!(
                                self.tool,
                                Tool::Highlighter
                                    | Tool::ArrowMarker
                                    | Tool::Arrow
                                    | Tool::ArrowMarkUp
                                    | Tool::ArrowMarkDown
                                    | Tool::RotatedRect
                                    | Tool::PathShape
                                    | Tool::CircleShape
                                    | Tool::EllipseShape
                                    | Tool::PolylineShape
                                    | Tool::TriangleShape
                                    | Tool::ArcShape
                                    | Tool::CurveShape
                                    | Tool::DoubleCurve
                            ))
                        || (i == 8
                            && matches!(
                                self.tool,
                                Tool::Note
                                    | Tool::PriceNote
                                    | Tool::Pin
                                    | Tool::TableNote
                                    | Tool::Callout
                                    | Tool::Comment
                                    | Tool::PriceLabel
                                    | Tool::Signpost
                                    | Tool::FlagMark
                                    | Tool::ImageMark
                                    | Tool::PostMark
                                    | Tool::IdeaMark
                            ))
                        || (i == 6
                            && matches!(
                                self.tool,
                                Tool::LongPosition
                                    | Tool::ShortPosition
                                    | Tool::PositionForecast
                                    | Tool::BarsPattern
                                    | Tool::GhostFeed
                                    | Tool::Sector
                                    | Tool::AnchoredVwap
                                    | Tool::FixedRangeVp
                                    | Tool::AnchoredVp
                                    | Tool::PriceRange
                                    | Tool::DateRange
                                    | Tool::DatePriceRange
                            ))
                        || (i == 5
                            && matches!(
                                self.tool,
                                Tool::Xabcd
                                    | Tool::Cypher
                                    | Tool::HeadShoulders
                                    | Tool::Abcd
                                    | Tool::TrianglePattern
                                    | Tool::ThreeDrives
                                    | Tool::ElliottImpulse
                                    | Tool::ElliottCorrection
                                    | Tool::ElliottTriangle
                                    | Tool::ElliottDoubleCombo
                                    | Tool::ElliottTripleCombo
                                    | Tool::CyclicLines
                                    | Tool::TimeCycles
                                    | Tool::SineLine
                            ))
                        || (i == 4
                            && matches!(
                                self.tool,
                                Tool::FibExt
                                    | Tool::FibChannel
                                    | Tool::FibTimeZone
                                    | Tool::SpeedFan
                                    | Tool::TrendFibTime
                                    | Tool::FibCircles
                                    | Tool::FibSpiral
                                    | Tool::SpeedArcs
                                    | Tool::FibWedge
                                    | Tool::Pitchfan
                                    | Tool::GannBox
                                    | Tool::GannSquareFixed
                                    | Tool::GannSquare
                                    | Tool::GannFan
                            ))
                        || (i == 3 && self.tool == Tool::Rectangle);
                    match tool_button(ui, icon, tip, selected, group.is_some()) {
                        RailClick::Main => {
                            self.tool = *tool;
                            self.pending = None;
                            self.pending_points.clear();
                            self.flyout = None;
                        }
                        RailClick::Arrow => {
                            let y = ui.cursor().min.y - 44.0;
                            self.flyout = if self.flyout.map(|f| f.0) == *group {
                                None
                            } else {
                                group.map(|g| (g, y))
                            };
                        }
                        RailClick::None => {}
                    }
                }
                ui.separator();
                if tool_button(ui, "magnet", "Magnet (snap to OHLC)", self.magnet, false)
                    == RailClick::Main
                {
                    self.magnet = !self.magnet;
                }
                if tool_button(
                    ui,
                    "lock_pencil",
                    "Lock drawings",
                    self.lock_drawings,
                    false,
                ) == RailClick::Main
                {
                    self.lock_drawings = !self.lock_drawings;
                }
                ui.separator();
                if tool_button(ui, "undo", "Undo last drawing", false, false) == RailClick::Main
                    && !self.lock_drawings
                {
                    self.drawings.pop();
                    self.pending = None;
                    self.pending_points.clear();
                }
                if tool_button(ui, "trash", "Remove all drawings", false, false)
                    == RailClick::Main
                    && !self.lock_drawings
                {
                    self.drawings.clear();
                    self.pending = None;
                    self.pending_points.clear();
                }
            });

        // Flyout submenu for toolbar groups.
        if let Some((group, y)) = self.flyout {
            // (section header or "", label, tool, shortcut)
            let items: &[(&str, &str, Tool, &str)] = match group {
                "cursor" => &[
                    ("", "+  Crosshair", Tool::Crosshair, ""),
                    ("", "- -  Horizontal cursor", Tool::HCursor, ""),
                    ("", "|  Vertical cursor", Tool::VCursor, ""),
                    ("", "•  Dot", Tool::Dot, ""),
                    ("", "↖  Arrow", Tool::Cursor, ""),
                    ("", "◎  Demonstration", Tool::Demonstration, ""),
                    ("", "*  Magic", Tool::Magic, ""),
                    ("", "x  Eraser", Tool::Eraser, ""),
                ],
                "trend" => &[
                    ("LINES", "Trendline", Tool::TrendLine, "Alt + T"),
                    ("", "Ray", Tool::Ray, ""),
                    ("", "Info line", Tool::InfoLine, ""),
                    ("", "Extended line", Tool::Extended, ""),
                    ("", "Trend angle", Tool::TrendAngle, ""),
                    ("", "Horizontal line", Tool::HLine, "Alt + H"),
                    ("", "Horizontal ray", Tool::HRay, "Alt + J"),
                    ("", "Vertical line", Tool::VLine, "Alt + V"),
                    ("", "Crossline", Tool::Crossline, "Alt + C"),
                    ("CHANNELS", "Parallel channel", Tool::ParallelChannel, ""),
                    ("", "Regression trend", Tool::Regression, ""),
                    ("", "Flat top/bottom", Tool::FlatTopBottom, ""),
                    ("", "Disjoint channel", Tool::Disjoint, ""),
                    ("PITCHFORKS", "Pitchfork", Tool::Pitchfork, ""),
                    ("", "Schiff pitchfork", Tool::Schiff, ""),
                    ("", "Modified Schiff pitchfork", Tool::ModifiedSchiff, ""),
                    ("", "Inside pitchfork", Tool::InsidePitchfork, ""),
                ],
                "fib" => &[
                    ("FIBONACCI", "Fib retracement", Tool::Fib, "Alt + F"),
                    ("", "Trend-based fib extension", Tool::FibExt, ""),
                    ("", "Fib channel", Tool::FibChannel, ""),
                    ("", "Fib time zone", Tool::FibTimeZone, ""),
                    ("", "Fib speed resistance fan", Tool::SpeedFan, ""),
                    ("", "Trend-based fib time", Tool::TrendFibTime, ""),
                    ("", "Fib circles", Tool::FibCircles, ""),
                    ("", "Fib spiral", Tool::FibSpiral, ""),
                    ("", "Fib speed resistance arcs", Tool::SpeedArcs, ""),
                    ("", "Fib wedge", Tool::FibWedge, ""),
                    ("", "Pitchfan", Tool::Pitchfan, ""),
                    ("GANN", "Gann box", Tool::GannBox, ""),
                    ("", "Gann square fixed", Tool::GannSquareFixed, ""),
                    ("", "Gann square", Tool::GannSquare, ""),
                    ("", "Gann fan", Tool::GannFan, ""),
                ],
                "patterns" => &[
                    ("CHART PATTERNS", "XABCD pattern", Tool::Xabcd, ""),
                    ("", "Cypher pattern", Tool::Cypher, ""),
                    ("", "Head and shoulders", Tool::HeadShoulders, ""),
                    ("", "ABCD pattern", Tool::Abcd, ""),
                    ("", "Triangle pattern", Tool::TrianglePattern, ""),
                    ("", "Three drives pattern", Tool::ThreeDrives, ""),
                    ("ELLIOTT WAVES", "Elliott impulse wave (1-2-3-4-5)", Tool::ElliottImpulse, ""),
                    ("", "Elliott correction wave (A-B-C)", Tool::ElliottCorrection, ""),
                    ("", "Elliott triangle wave (A-B-C-D-E)", Tool::ElliottTriangle, ""),
                    ("", "Elliott double combo wave (W-X-Y)", Tool::ElliottDoubleCombo, ""),
                    ("", "Elliott triple combo wave (W-X-Y-X-Z)", Tool::ElliottTripleCombo, ""),
                    ("CYCLES", "Cyclic lines", Tool::CyclicLines, ""),
                    ("", "Time cycles", Tool::TimeCycles, ""),
                    ("", "Sine line", Tool::SineLine, ""),
                ],
                "forecast" => &[
                    ("FORECASTING", "Long position", Tool::LongPosition, ""),
                    ("", "Short position", Tool::ShortPosition, ""),
                    ("", "Position forecast", Tool::PositionForecast, ""),
                    ("", "Bars pattern", Tool::BarsPattern, ""),
                    ("", "Ghost feed", Tool::GhostFeed, ""),
                    ("", "Sector", Tool::Sector, ""),
                    ("VOLUME-BASED", "Anchored VWAP", Tool::AnchoredVwap, ""),
                    ("", "Fixed range volume profile", Tool::FixedRangeVp, ""),
                    ("", "Anchored volume profile", Tool::AnchoredVp, ""),
                    ("MEASURERS", "Price range", Tool::PriceRange, ""),
                    ("", "Date range", Tool::DateRange, ""),
                    ("", "Date and price range", Tool::DatePriceRange, ""),
                ],
                "brush" => &[
                    ("BRUSHES", "Brush", Tool::Brush, ""),
                    ("", "Highlighter", Tool::Highlighter, ""),
                    ("ARROWS", "Arrow marker", Tool::ArrowMarker, ""),
                    ("", "Arrow", Tool::Arrow, ""),
                    ("", "Arrow mark up", Tool::ArrowMarkUp, ""),
                    ("", "Arrow mark down", Tool::ArrowMarkDown, ""),
                    ("SHAPES", "Rectangle", Tool::Rectangle, "Alt + Shift + R"),
                    ("", "Rotated rectangle", Tool::RotatedRect, ""),
                    ("", "Path", Tool::PathShape, ""),
                    ("", "Circle", Tool::CircleShape, ""),
                    ("", "Ellipse", Tool::EllipseShape, ""),
                    ("", "Polyline", Tool::PolylineShape, ""),
                    ("", "Triangle", Tool::TriangleShape, ""),
                    ("", "Arc", Tool::ArcShape, ""),
                    ("", "Curve", Tool::CurveShape, ""),
                    ("", "Double curve", Tool::DoubleCurve, ""),
                ],
                "text" => &[
                    ("TEXT AND NOTES", "Text", Tool::Text, ""),
                    ("", "Note", Tool::Note, ""),
                    ("", "Price note", Tool::PriceNote, ""),
                    ("", "Pin", Tool::Pin, ""),
                    ("", "Table", Tool::TableNote, ""),
                    ("", "Callout", Tool::Callout, ""),
                    ("", "Comment", Tool::Comment, ""),
                    ("", "Price label", Tool::PriceLabel, ""),
                    ("", "Signpost", Tool::Signpost, ""),
                    ("", "Flag mark", Tool::FlagMark, ""),
                    ("CONTENT", "Image", Tool::ImageMark, ""),
                    ("", "Post", Tool::PostMark, ""),
                    ("", "Idea", Tool::IdeaMark, ""),
                ],
                "measure" => &[
                    ("MEASURE", "Ruler / Measure", Tool::Measure, "Shift + Click"),
                    ("", "Price range", Tool::PriceRange, ""),
                    ("", "Date range", Tool::DateRange, ""),
                    ("", "Date and price range", Tool::DatePriceRange, ""),
                    ("", "Volume range", Tool::VolumeRange, ""),
                    ("", "Volatility measure", Tool::VolatilityMeasure, ""),
                    ("", "Multi-point measure (Enter to finish)", Tool::MultiMeasure, ""),
                ],
                "lines" => &[
                    ("", "Horizontal line", Tool::HLine, "Alt + H"),
                    ("", "Horizontal ray", Tool::HRay, "Alt + J"),
                    ("", "Vertical line", Tool::VLine, "Alt + V"),
                    ("", "Crossline", Tool::Crossline, "Alt + C"),
                ],
                "shapes" => &[
                    ("", "Pitchfork", Tool::Pitchfork, ""),
                    ("", "Schiff pitchfork", Tool::Schiff, ""),
                    ("", "Modified Schiff pitchfork", Tool::ModifiedSchiff, ""),
                    ("", "Inside pitchfork", Tool::InsidePitchfork, ""),
                    ("", "Rectangle", Tool::Rectangle, ""),
                ],
                _ => &[],
            };
            egui::Area::new(egui::Id::new("tool_flyout"))
                .fixed_pos(egui::pos2(58.0, y.min(40.0)))
                .order(egui::Order::Foreground)
                .show(ctx, |ui| {
                    egui::Frame::none()
                        .fill(egui::Color32::from_rgb(30, 30, 30))
                        .rounding(6.0)
                        .inner_margin(6.0)
                        .show(ui, |ui| {
                            ui.set_min_width(if group == "trend" || group == "fib" || group == "patterns" || group == "forecast" || group == "brush" || group == "text" || group == "icons" { 340.0 } else { 250.0 });
                            if group == "trend" || group == "fib" || group == "patterns" || group == "forecast" || group == "brush" || group == "text" || group == "icons" {
                                ui.set_min_height(560.0);
                            }
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.spacing_mut().button_padding = egui::vec2(6.0, 2.0);
                            egui::ScrollArea::vertical()
                                .max_height(920.0)
                                .show(ui, |ui| {
                                    if group == "icons" {
                                        // Category row (like TradingView).
                                        let cats = ["😀", "🦄", "🍔", "🏀", "🚀", "💡", "❤", "🚩"];
                                        ui.horizontal(|ui| {
                                            for (i, c) in cats.iter().enumerate() {
                                                if ui
                                                    .selectable_label(
                                                        self.icon_category == i,
                                                        egui::RichText::new(*c).size(18.0),
                                                    )
                                                    .clicked()
                                                {
                                                    self.icon_category = i;
                                                }
                                            }
                                        });
                                        ui.separator();
                                        let emojis: &[&str] = match self.icon_tab {
                                            1 => &[
                                                "🚀🌕", "📈🔥", "🐂💪", "🐻📉", "💎🙌", "🎯💰",
                                                "⚡📊", "🏆🥇", "🔥🔥", "💸💸", "🧲💵", "🌋📈",
                                            ],
                                            2 => &[
                                                "★", "☆", "▲", "▼", "●", "◆", "■", "♥",
                                                "⚑", "✚", "✖", "✔", "➜", "⬆", "⬇", "⬅",
                                                "➡", "⬢", "⬣", "✦", "☀", "☾", "⚡", "♞",
                                            ],
                                            _ => match self.icon_category {
                                                1 => &["🦄","🐂","🐻","🐋","🦅","🐺","🦁","🐯","🐸","🐵","🦉","🐢","🦈","🐙","🦋","🐝"],
                                                2 => &["🍔","🍕","🍣","🍺","☕","🍎","🍇","🍓","🧀","🍦","🍩","🌮","🍜","🥑","🍉","🍒"],
                                                3 => &["🏀","⚽","🎾","🏈","⚾","🏆","🥇","🎯","🏋","🚴","🏊","⛳","🎣","🏄","🥊","🎮"],
                                                4 => &["🚀","✈","🚗","🚢","🚁","🛸","🚂","🏍","🚲","⛵","🛰","🌕","⭐","☄","🌍","🔭"],
                                                5 => &["💡","🔥","⚡","💎","🔑","🧲","🔔","📣","🎁","🧠","👀","✋","👍","👎","👏","🙏"],
                                                6 => &["❤","🧡","💛","💚","💙","💜","🖤","🤍","💔","💖","💯","💢","💥","💫","💦","💨"],
                                                7 => &["🚩","🏁","🏳","🏴","⚑","🎌","🏴‍☠","🚨","⚠","⛔","🚫","✅","❌","❓","❗","🔴"],
                                                _ => &[
                                                    "😀","😁","😂","🤣","😊","😍","😘","😎",
                                                    "🤔","😐","😴","🤯","😱","😡","🥳","😇",
                                                    "🙂","😉","😋","😜","🤪","😏","😒","🙄",
                                                    "😬","🤥","😌","😔","😪","🤤","😷","🤒",
                                                    "👽","🤖","💀","👻","🎃","😺","😻","🙀",
                                                ],
                                            },
                                        };
                                        ui.label(
                                            egui::RichText::new(match self.icon_tab {
                                                1 => "STICKERS",
                                                2 => "ICONS",
                                                _ => "SMILES & PEOPLE",
                                            })
                                            .small()
                                            .color(egui::Color32::from_rgb(150, 150, 150)),
                                        );
                                        egui::Grid::new("icon_grid")
                                            .num_columns(8)
                                            .spacing([4.0, 4.0])
                                            .show(ui, |ui| {
                                                for (i, e) in emojis.iter().enumerate() {
                                                    if ui
                                                        .button(
                                                            egui::RichText::new(*e).size(20.0),
                                                        )
                                                        .clicked()
                                                    {
                                                        self.selected_emoji =
                                                            e.to_string();
                                                        self.tool = Tool::Icon;
                                                        self.flyout = None;
                                                    }
                                                    if (i + 1) % 8 == 0 {
                                                        ui.end_row();
                                                    }
                                                }
                                            });
                                        ui.separator();
                                        // Bottom tabs, exactly like TradingView.
                                        ui.horizontal(|ui| {
                                            for (i, name) in
                                                ["Emojis", "Stickers", "Icons"]
                                                    .iter()
                                                    .enumerate()
                                            {
                                                let label = if self.icon_tab == i {
                                                    egui::RichText::new(*name)
                                                        .color(egui::Color32::from_rgb(
                                                            41, 98, 255,
                                                        ))
                                                        .strong()
                                                } else {
                                                    egui::RichText::new(*name)
                                                };
                                                if ui
                                                    .selectable_label(
                                                        self.icon_tab == i,
                                                        label,
                                                    )
                                                    .clicked()
                                                {
                                                    self.icon_tab = i;
                                                }
                                            }
                                        });
                                    }
                                    for (section, label, tool, shortcut) in items {
                                        if !section.is_empty() {
                                            ui.add_space(4.0);
                                            ui.label(
                                                egui::RichText::new(*section)
                                                    .small()
                                                    .color(egui::Color32::from_rgb(150, 150, 150)),
                                            );
                                        }
                                        let resp = ui.selectable_label(
                                            self.tool == *tool,
                                            if shortcut.is_empty() {
                                                label.to_string()
                                            } else {
                                                format!("{label}    {shortcut}")
                                            },
                                        );
                                        if resp.clicked() {
                                            self.tool = *tool;
                                            self.pending = None;
                                            self.pending_points.clear();
                                            self.flyout = None;
                                        }
                                    }
                                    if group == "cursor" {
                                        ui.separator();
                                        ui.horizontal(|ui| {
                                            ui.label("Values tooltip");
                                            let label =
                                                if self.values_tooltip { "On" } else { "Off" };
                                            if ui
                                                .selectable_label(self.values_tooltip, label)
                                                .clicked()
                                            {
                                                self.values_tooltip = !self.values_tooltip;
                                            }
                                        });
                                    }
                                });
                        });
                });
        }

        // Text annotation popup.
        if let Some(at) = self.text_popup {
            let mut open = true;
            egui::Window::new("Text")
                .collapsible(false)
                .resizable(false)
                .open(&mut open)
                .show(ctx, |ui| {
                    ui.text_edit_singleline(&mut self.text_input);
                    ui.horizontal(|ui| {
                        if ui.button("Add").clicked() && !self.text_input.trim().is_empty() {
                            if let Some(kind) = self.text_popup_marker.take() {
                                self.drawings.push(Drawn::Marker(
                                    at,
                                    kind,
                                    self.text_input.trim().to_string(),
                                ));
                            } else {
                                self.drawings.push(Drawn::TextNote(
                                    at,
                                    self.text_input.trim().to_string(),
                                ));
                            }
                            self.text_input.clear();
                            self.text_popup = None;
                        }
                        if ui.button("Cancel").clicked() {
                            self.text_popup = None;
                        }
                    });
                });
            if !open {
                self.text_popup = None;
            }
        }

        // ---------- right rail: panel toggles ----------
        egui::SidePanel::right("right_rail")
            .frame(egui::Frame::none().fill(TV_BLACK).inner_margin(6.0))
            .resizable(false)
            .exact_width(54.0)
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    if rail_button(ui, "\u{2630}", self.right_panel == RightPanel::Symbols) {
                        self.right_panel = if self.right_panel == RightPanel::Symbols {
                            RightPanel::None
                        } else {
                            RightPanel::Symbols
                        };
                    }
                    if rail_button(ui, "fx", self.right_panel == RightPanel::Indicators) {
                        self.right_panel = if self.right_panel == RightPanel::Indicators {
                            RightPanel::None
                        } else {
                            RightPanel::Indicators
                        };
                    }
                    if rail_button(ui, "BT", self.show_backtest) {
                        self.show_backtest = !self.show_backtest;
                    }
                    if rail_button(ui, "AL", self.right_panel == RightPanel::Alerts) {
                        self.right_panel = if self.right_panel == RightPanel::Alerts {
                            RightPanel::None
                        } else {
                            RightPanel::Alerts
                        };
                        self.unacked_alerts = 0;
                    }
                    if rail_button(ui, "BOT", self.right_panel == RightPanel::Bot) {
                        self.right_panel = if self.right_panel == RightPanel::Bot {
                            RightPanel::None
                        } else {
                            RightPanel::Bot
                        };
                    }
                });
            });

        // ---------- right content panel ----------
        if self.right_panel != RightPanel::None {
            egui::SidePanel::right("content_panel")
                .resizable(true)
                .default_width(225.0)
                .show(ctx, |ui| match self.right_panel {
                    RightPanel::Symbols => {
                        ui.heading("Channel Symbols");
                        ui.separator();
                        if ui.button("Scan Channel").clicked() {
                            self.scan_channel();
                        }
                        ui.separator();
                        if self.channel_symbols.is_empty() {
                            ui.label("No symbols yet — scan @crypto0commander to load recent symbols.");
                        } else {
                            let mut to_load: Option<String> = None;
                            egui::ScrollArea::vertical().show(ui, |ui| {
                                for (sym, count) in &self.channel_symbols {
                                    if ui
                                        .selectable_label(
                                            false,
                                            format!("#{} ({})", rtl::visual(sym), count),
                                        )
                                        .clicked()
                                    {
                                        to_load = Some(sym.clone());
                                    }
                                }
                            });
                            if let Some(sym) = to_load {
                                self.symbol_input = sym.clone();
                                self.load_symbol(sym);
                            }
                        }
                    }
                    RightPanel::Indicators => {
                        ui.heading("Chart");
                        ui.separator();
                        ui.selectable_value(&mut self.chart_type, ChartType::Candles, "Candlestick");
                        ui.selectable_value(&mut self.chart_type, ChartType::HeikinAshi, "Heikin Ashi");
                        ui.selectable_value(&mut self.chart_type, ChartType::Line, "Line");
                        ui.selectable_value(&mut self.chart_type, ChartType::Area, "Area");
                        ui.checkbox(&mut self.show_volume, "Volume");
                        ui.separator();
                        ui.heading("Indicators");
                        ui.separator();
                        ui.checkbox(&mut self.show_sma20, "SMA 20");
                        ui.checkbox(&mut self.show_sma50, "SMA 50");
                        ui.checkbox(&mut self.show_ema20, "EMA 20");
                        ui.checkbox(&mut self.show_bollinger, "Bollinger Bands (20, 2)");
                        ui.checkbox(&mut self.show_vwap, "VWAP (cumulative)");
                        ui.checkbox(&mut self.show_donchian, "Donchian Channels (20)");
                        ui.checkbox(&mut self.show_pivots, "Pivot Points (prev. day)");
                        ui.checkbox(&mut self.show_rsi, "RSI (14)");
                        ui.checkbox(&mut self.show_macd, "MACD (12, 26, 9)");
                        ui.checkbox(&mut self.show_stoch, "Stochastic (14, 3)");
                        ui.checkbox(&mut self.show_cci, "CCI (20) + Williams %R (14)");
                        ui.checkbox(&mut self.show_obv, "OBV");
                        ui.checkbox(&mut self.show_atr, "ATR (14)");
                        ui.separator();
                        ui.label("Wheel on chart/date axis scales time; wheel on price axis scales price. Drag an axis to scale it; double-click an axis to reset it.");
                        ui.label("Pick a tool on the left rail, then click the chart to draw.");
                    }

                    RightPanel::Alerts => {
                        ui.heading("Signal Alerts");
                        ui.label("Checked every 60s while the app runs. Fires on crossing, re-arms automatically.");
                        ui.separator();
                        ui.label("Symbol");
                        ui.text_edit_singleline(&mut self.alert_symbol);
                        if ui.button("Use current symbol").clicked() {
                            self.alert_symbol = self.current_symbol.clone();
                        }
                        egui::ComboBox::from_label("Condition")
                            .selected_text(self.alert_kind.label())
                            .show_ui(ui, |ui| {
                                for kind in AlertKind::ALL {
                                    ui.selectable_value(&mut self.alert_kind, kind, kind.label());
                                }
                            });
                        if self.alert_kind.needs_threshold() {
                            ui.label("Threshold (price Rial / RSI / ratio / %)");
                            ui.text_edit_singleline(&mut self.alert_threshold);
                        }
                        ui.separator();
                        ui.label("Bot action on fire (optional ticket, manual confirm)");
                        egui::ComboBox::from_label("Action")
                            .selected_text(self.alert_action_side.clone())
                            .show_ui(ui, |ui| {
                                for side in ["none", "buy", "sell"] {
                                    ui.selectable_value(
                                        &mut self.alert_action_side,
                                        side.to_string(),
                                        side,
                                    );
                                }
                            });
                        if self.alert_action_side != "none" {
                            ui.label("Quantity");
                            ui.text_edit_singleline(&mut self.alert_action_qty);
                        }
                        if ui.button("Add alert").clicked() {
                            let symbol = self.alert_symbol.trim().to_string();
                            let threshold: f64 =
                                self.alert_threshold.trim().parse().unwrap_or(0.0);
                            if !symbol.is_empty()
                                && (!self.alert_kind.needs_threshold() || threshold > 0.0)
                            {
                                let id = self.alert_store.add(symbol, self.alert_kind, threshold);
                                if self.alert_action_side != "none" {
                                    let qty: u64 =
                                        self.alert_action_qty.trim().parse().unwrap_or(0);
                                    if let Some(a) =
                                        self.alert_store.alerts.iter_mut().find(|a| a.id == id)
                                    {
                                        a.action_side = Some(self.alert_action_side.clone());
                                        a.action_qty = qty;
                                    }
                                }
                                self.alert_store.save();
                                self.sync_watch_symbols();
                                self.status = "Alert added".to_string();
                            } else {
                                self.status =
                                    "Alert needs a symbol and a positive threshold".to_string();
                            }
                        }
                        ui.separator();
                        let mut changed = false;
                        let mut remove_id: Option<u64> = None;
                        egui::ScrollArea::vertical()
                            .id_salt("alerts_list")
                            .max_height(260.0)
                            .show(ui, |ui| {
                                for alert in &mut self.alert_store.alerts {
                                    ui.horizontal(|ui| {
                                        if ui.checkbox(&mut alert.enabled, "").changed() {
                                            changed = true;
                                        }
                                        ui.label(rtl::visual(&alert.describe()));
                                        if ui.small_button("x").clicked() {
                                            remove_id = Some(alert.id);
                                        }
                                    });
                                    if let Some(t) = &alert.last_triggered {
                                        ui.label(format!("  last fired {t}"));
                                    }
                                }
                            });
                        if let Some(id) = remove_id {
                            self.alert_store.alerts.retain(|a| a.id != id);
                            changed = true;
                        }
                        if changed {
                            self.alert_store.save();
                            self.sync_watch_symbols();
                        }
                        ui.separator();
                        if ui
                            .checkbox(
                                &mut self.alert_store.channel_new_symbol,
                                "Alert on new symbol in channel scan",
                            )
                            .changed()
                        {
                            self.alert_store.save();
                        }
                        ui.separator();
                        ui.heading("Alert log");
                        if ui.button("Clear log").clicked() {
                            self.alert_store.log.clear();
                            self.alert_store.save();
                        }
                        egui::ScrollArea::vertical()
                            .id_salt("alert_log")
                            .show(ui, |ui| {
                                for line in self.alert_store.log.iter().rev().take(50) {
                                    ui.label(rtl::visual(line));
                                }
                            });
                    }
                    RightPanel::Bot => {
                        ui.heading("Trading Bot (external plugin)");
                        ui.label("Separate tse-bot-plugin process. Paper by default; live orders always need your confirmation click.");
                        ui.separator();
                        if self.bot_running() {
                            if ui.button("Stop plugin").clicked() {
                                self.bot_stop();
                            }
                        } else if ui.button("Start plugin").clicked() {
                            self.bot_start();
                        }
                        ui.separator();
                        ui.label("Mode");
                        for mode in [BotMode::Paper, BotMode::MofidDry, BotMode::MofidLive] {
                            if ui
                                .radio(self.bot_mode == mode, mode.label())
                                .clicked()
                            {
                                self.bot_mode = mode;
                                if self.bot_running() {
                                    self.bot_send(BotRequest::SetMode { mode });
                                }
                            }
                        }
                        if self.bot_mode == BotMode::MofidLive {
                            ui.colored_label(
                                RED,
                                "LIVE: confirmed orders trade real money on your Mofid account.",
                            );
                        }
                        ui.separator();
                        ui.label("EasyTrader session token (from your own login; kept in plugin memory only, never saved)");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.bot_token_input)
                                .password(true),
                        );
                        if ui.button("Send token to plugin").clicked() {
                            let token = std::mem::take(&mut self.bot_token_input);
                            self.bot_send(BotRequest::SetToken { token });
                        }
                        ui.horizontal(|ui| {
                            if ui.button("Status").clicked() {
                                self.bot_send(BotRequest::Status);
                            }
                            if ui.button("List orders").clicked() {
                                self.bot_send(BotRequest::ListOrders);
                            }
                        });
                        if ui
                            .checkbox(&mut self.bot_killed, "KILL SWITCH (block all orders)")
                            .changed()
                        {
                            let killed = self.bot_killed;
                            self.bot_send(BotRequest::Kill { enabled: killed });
                        }
                        ui.separator();
                        ui.heading("Manual order ticket");
                        ui.label("Symbol");
                        ui.text_edit_singleline(&mut self.ticket_symbol);
                        egui::ComboBox::from_label("Side")
                            .selected_text(self.ticket_side.clone())
                            .show_ui(ui, |ui| {
                                for side in ["buy", "sell"] {
                                    ui.selectable_value(
                                        &mut self.ticket_side,
                                        side.to_string(),
                                        side,
                                    );
                                }
                            });
                        ui.label("Quantity");
                        ui.text_edit_singleline(&mut self.ticket_qty);
                        ui.label("Price (Rial)");
                        ui.text_edit_singleline(&mut self.ticket_price);
                        if ui.button("Add ticket").clicked() {
                            let qty: u64 = self.ticket_qty.trim().parse().unwrap_or(0);
                            let price: f64 = self.ticket_price.trim().parse().unwrap_or(0.0);
                            if !self.ticket_symbol.trim().is_empty() && qty > 0 && price > 0.0 {
                                self.tickets.push(OrderTicket {
                                    symbol: self.ticket_symbol.trim().to_string(),
                                    side: self.ticket_side.clone(),
                                    quantity: qty,
                                    price_rial: price,
                                    source: "manual ticket".to_string(),
                                    mode_at_creation: self.bot_mode,
                                    created: std::time::Instant::now(),
                                });
                            }
                        }
                        ui.separator();
                        ui.heading(format!("Pending tickets ({})", self.tickets.len()));
                        let mut act: Option<(usize, bool)> = None;
                        for (i, t) in self.tickets.iter().enumerate() {
                            ui.label(rtl::visual(&format!(
                                "{} {} x {} @ {} Rial",
                                t.side, t.symbol, t.quantity, fmt_num(t.price_rial)
                            )));
                            ui.label(rtl::visual(&t.source));
                            ui.horizontal(|ui| {
                                let confirm_label = if self.bot_mode == BotMode::MofidLive {
                                    "CONFIRM LIVE ORDER"
                                } else {
                                    "Confirm order"
                                };
                                if ui.button(confirm_label).clicked() {
                                    act = Some((i, true));
                                }
                                if ui.button("Reject").clicked() {
                                    act = Some((i, false));
                                }
                            });
                            ui.separator();
                        }
                        if let Some((i, confirm)) = act {
                            let t = self.tickets[i].clone();
                            let stale = t.created.elapsed()
                                > std::time::Duration::from_secs(30 * 60);
                            if confirm && (t.mode_at_creation != self.bot_mode || stale) {
                                self.bot_log.push(format!(
                                    "ticket blocked: created in {} mode {} min ago, current mode is {} — reject it and create a fresh ticket at a current price",
                                    t.mode_at_creation.label(),
                                    t.created.elapsed().as_secs() / 60,
                                    self.bot_mode.label()
                                ));
                                self.status =
                                    "Ticket blocked (mode changed or stale) — see Bot log"
                                        .to_string();
                            } else {
                                self.tickets.remove(i);
                                if confirm {
                                self.bot_send(BotRequest::PlaceOrder {
                                    symbol: t.symbol,
                                    side: t.side,
                                    quantity: t.quantity,
                                    price_rial: t.price_rial,
                                    dry_run: self.bot_mode == BotMode::MofidDry,
                                    confirm_live: self.bot_mode == BotMode::MofidLive,
                                });
                                }
                            }
                        }
                        ui.separator();
                        ui.heading("Bot log");
                        egui::ScrollArea::vertical()
                            .id_salt("bot_log")
                            .show(ui, |ui| {
                                for line in self.bot_log.iter().rev().take(60) {
                                    ui.label(rtl::visual(line));
                                }
                            });
                    }
                    RightPanel::None => {}
                });
        }

        // ---------- bottom bar: ranges + status ----------
        egui::TopBottomPanel::bottom("bottom_bar")
            .frame(black_frame)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    for (label, range) in [
                        ("1M", Some(22usize)),
                        ("3M", Some(66)),
                        ("6M", Some(132)),
                        ("All", None),
                    ] {
                        let selected = self.range == range;
                        let mut btn = egui::Button::new(label);
                        if selected {
                            btn = btn.fill(TV_BLUE);
                        }
                        if ui.add(btn).clicked() {
                            self.range = range;
                            self.reset_view = true;
                        }
                    }
                    ui.separator();
                    ui.label(egui::RichText::new(rtl::visual(&self.status)).small());
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            if let Some(d) = self.dates.last() {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{} bars · last {}",
                                        self.bars.len(),
                                        d
                                    ))
                                    .small(),
                                );
                            }
                        },
                    );
                });
            });

        // ---------- central chart area (white, TradingView style) ----------
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(egui::Color32::WHITE).inner_margin(8.0))
            .show(ctx, |ui| {
                // Light visuals for the chart area only.
                let v = ui.visuals_mut();
                v.override_text_color = Some(egui::Color32::from_rgb(19, 23, 34));
                v.panel_fill = egui::Color32::WHITE;
                v.extreme_bg_color = egui::Color32::WHITE;
                v.faint_bg_color = egui::Color32::from_rgb(240, 243, 250);
                v.widgets.noninteractive.bg_stroke =
                    egui::Stroke::new(1.0, egui::Color32::from_rgb(224, 227, 235));
                v.widgets.noninteractive.fg_stroke =
                    egui::Stroke::new(1.0, egui::Color32::from_rgb(120, 126, 140));

                if self.show_parallel {
                    self.parallel_view(ui);
                } else if !self.current_symbol.is_empty() {
                    // TradingView-style legend header
                    if let Some(last) = self.bars.last() {
                        ui.label(
                            egui::RichText::new(rtl::visual(&format!(
                                "{} · 1D · TSE — {}",
                                self.current_symbol, self.name
                            )))
                            .size(15.0)
                            .strong(),
                        );
                        let prev_close = if self.bars.len() >= 2 {
                            self.bars[self.bars.len() - 2].close
                        } else {
                            last.open
                        };
                        let change = last.close - prev_close;
                        let pct = if prev_close != 0.0 {
                            change / prev_close * 100.0
                        } else {
                            0.0
                        };
                        let chg_color = if change >= 0.0 { GREEN } else { RED };
                        ui.horizontal(|ui| {
                            ui.label(format!("O {}", fmt_num(last.open)));
                            ui.label(format!("H {}", fmt_num(last.high)));
                            ui.label(format!("L {}", fmt_num(last.low)));
                            ui.label(format!("C {}", fmt_num(last.close)));
                            ui.colored_label(
                                chg_color,
                                format!("{} ({:+.2}%)", fmt_num(change), pct),
                            );
                            ui.label(
                                egui::RichText::new(format!(
                                    "Vol {}",
                                    fmt_num(last.volume)
                                ))
                                .color(egui::Color32::from_rgb(120, 126, 140)),
                            );
                            if let Some(rsi) = self.rsi {
                                ui.colored_label(
                                    egui::Color32::from_rgb(126, 87, 194),
                                    format!("RSI(14) {:.1} [{}]", rsi, rsi_zone(rsi)),
                                );
                            }
                        });
                    }

                    if !self.prices.is_empty() {
                        // Fit price + every enabled sub-panel in the window,
                        // TradingView style — nothing below the fold.
                        let subs = [
                            self.show_volume,
                            self.show_rsi,
                            self.show_stoch,
                            self.show_cci,
                            self.show_macd,
                            self.show_obv,
                            self.show_atr,
                        ]
                        .iter()
                        .filter(|b| **b)
                        .count() as f32;
                        let avail = ui.available_height();
                        self.sub_h = if subs > 0.0 {
                            ((avail * 0.48) / subs).clamp(64.0, 130.0)
                        } else {
                            120.0
                        };
                        self.price_h =
                            (avail - subs * (self.sub_h + 24.0) - 6.0).max(200.0);
                        {
                            let ui = ui;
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

        self.reset_view = false;
        self.backtest_window(ctx);
    }
}

fn fix_x_bounds(plot_ui: &mut egui_plot::PlotUi, start: usize, end: usize, reset: bool) {
    if !reset {
        return;
    }
    let b = plot_ui.plot_bounds();
    plot_ui.set_plot_bounds(PlotBounds::from_min_max(
        [start as f64 - 1.0, b.min()[1]],
        [end as f64 + 0.5, b.max()[1]],
    ));
    // set_plot_bounds disables auto-bounds for both axes; the pane's own
    // Y scale (volume, RSI, ...) must keep auto-scaling.
    plot_ui.set_auto_bounds(egui::Vec2b { x: false, y: true });
}

fn draw_candles(
    plot_ui: &mut egui_plot::PlotUi,
    candles: &[(f64, f64, f64, f64)],
    start: usize,
) {
    for (j, &(o, h, l, c)) in candles.iter().enumerate() {
        // Defensive: never draw a candle from/to a non-positive price
        // (bad feed fields); repair to the close like the data layer does.
        if !(c > 0.0 && c.is_finite()) {
            continue;
        }
        let o = if o > 0.0 && o.is_finite() { o } else { c };
        let h = if h > 0.0 && h.is_finite() { h.max(o).max(c) } else { o.max(c) };
        let l = if l > 0.0 && l.is_finite() { l.min(o).min(c) } else { o.min(c) };
        let x = (start + j) as f64;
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

    fn refresh_parallel(&mut self) {
        self.status = "Fetching parallel markets from TGJU...".to_string();
        let rt = self.rt.clone();
        match rt.block_on(parallel::fetch_all()) {
            Ok(cache) => {
                self.status = format!(
                    "Parallel markets updated {} ({} markets)",
                    cache.fetched_at,
                    cache.series.len()
                );
                self.parallel_cache = Some(cache);
            }
            Err(e) => {
                self.status = format!("Parallel markets fetch failed: {e}");
            }
        }
    }

    fn parallel_view(&mut self, ui: &mut egui::Ui) {
        const COLORS: [egui::Color32; 7] = [
            egui::Color32::from_rgb(41, 98, 255),   // bourse blue
            egui::Color32::from_rgb(38, 166, 154),  // dollar teal
            egui::Color32::from_rgb(240, 180, 40),  // gold
            egui::Color32::from_rgb(255, 140, 0),   // coin orange
            egui::Color32::from_rgb(126, 87, 194),  // euro purple
            egui::Color32::from_rgb(200, 160, 60),  // ounce
            egui::Color32::from_rgb(239, 83, 80),   // bitcoin red
        ];
        ui.horizontal(|ui| {
            ui.heading(rtl::visual("بازارهای موازی — چرخه نقدینگی"));
            ui.separator();
            for (label, years) in [
                ("1Y", 1.0),
                ("3Y", 3.0),
                ("5Y", 5.0),
                ("10Y", 10.0),
                ("All", 0.0),
            ] {
                let selected = (self.parallel_years - years).abs() < 0.01;
                if ui.selectable_label(selected, label).clicked() {
                    self.parallel_years = years;
                }
            }
            ui.separator();
            if ui.button("Refresh data").clicked() {
                self.refresh_parallel();
            }
            if let Some(cache) = &self.parallel_cache {
                ui.label(format!("data: TGJU, fetched {}", cache.fetched_at));
            }
        });
        let Some(cache) = self.parallel_cache.clone() else {
            ui.label("No data yet — press Refresh data (needs internet; TGJU).");
            return;
        };
        let years = if self.parallel_years > 0.0 {
            Some(self.parallel_years)
        } else {
            None
        };
        let aligned = parallel::align(&cache.series, years);
        if aligned.dates.len() < 30 {
            ui.label("Not enough data in this range.");
            return;
        }
        // date-based trailing return helper
        let trailing = |col: &[Option<f64>], days: i64| -> Option<f64> {
            let last_date = aligned.dates.last()?;
            let last = chrono::NaiveDate::parse_from_str(last_date, "%Y/%m/%d").ok()?;
            let target = (last - chrono::Duration::days(days))
                .format("%Y/%m/%d")
                .to_string();
            let idx = aligned
                .dates
                .iter()
                .rposition(|d| d.as_str() <= target.as_str())?;
            let now = col.iter().flatten().last().copied()?;
            let then = col[idx]?;
            if then > 0.0 {
                Some((now / then - 1.0) * 100.0)
            } else {
                None
            }
        };

        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.label(rtl::visual(
                "رشد تجمعی (شروع بازه = ۱۰۰) — هر بازار از کجا به کجا رسیده",
            ));
            Plot::new("parallel_normalized")
                .height(300.0)
                .legend(egui_plot::Legend::default())
                .show(ui, |plot_ui| {
                    for (i, series) in cache.series.iter().enumerate() {
                        let pts: Vec<[f64; 2]> = parallel::normalized(&aligned.values[i])
                            .into_iter()
                            .map(|(x, y)| [x as f64, y])
                            .collect();
                        plot_ui.line(
                            Line::new(PlotPoints::from(pts))
                                .name(rtl::visual(&series.label))
                                .color(COLORS[i % COLORS.len()])
                                .width(1.8),
                        );
                    }
                });
            ui.separator();
            ui.label(rtl::visual(
                "چرخه‌ها: بازده غلتان سه‌ماهه (٪) — موج هر بازار و ترتیب حرکتشان",
            ));
            Plot::new("parallel_cycles")
                .height(240.0)
                .legend(egui_plot::Legend::default())
                .show(ui, |plot_ui| {
                    plot_ui.hline(HLine::new(0.0).color(egui::Color32::GRAY));
                    for (i, series) in cache.series.iter().enumerate() {
                        let pts: Vec<[f64; 2]> =
                            parallel::rolling_return(&aligned.values[i], 66)
                                .into_iter()
                                .map(|(x, y)| [x as f64, y])
                                .collect();
                        plot_ui.line(
                            Line::new(PlotPoints::from(pts))
                                .name(rtl::visual(&series.label))
                                .color(COLORS[i % COLORS.len()])
                                .width(1.5),
                        );
                    }
                });
            ui.separator();

            // ranking by 3-month return for cycle phase
            let r3: Vec<Option<f64>> = aligned
                .values
                .iter()
                .map(|c| trailing(c, 90))
                .collect();
            let mut order: Vec<usize> = (0..cache.series.len()).collect();
            order.sort_by(|&a, &b| {
                r3[b]
                    .unwrap_or(f64::MIN)
                    .partial_cmp(&r3[a].unwrap_or(f64::MIN))
                    .unwrap()
            });
            let mut rank = vec![0usize; cache.series.len()];
            for (r, &i) in order.iter().enumerate() {
                rank[i] = r;
            }
            let bourse_i = cache.series.iter().position(|s| s.slug == "bourse");
            let dollar_i = cache
                .series
                .iter()
                .position(|s| s.slug == "price_dollar_rl");

            egui::Grid::new("parallel_table")
                .striped(true)
                .num_columns(10)
                .show(ui, |ui| {
                    for h in [
                        "بازار", "آخرین", "۱ ماه", "۳ ماه", "۶ ماه", "۱ سال", "۳ سال",
                        "همبستگی با بورس", "همبستگی با دلار", "فاز چرخه",
                    ] {
                        ui.strong(rtl::visual(h));
                    }
                    ui.end_row();
                    for (i, series) in cache.series.iter().enumerate() {
                        let col = &aligned.values[i];
                        ui.colored_label(COLORS[i % COLORS.len()], rtl::visual(&series.label));
                        let last = col.iter().flatten().last().copied().unwrap_or(0.0);
                        ui.label(fmt_num(last));
                        for days in [30, 90, 180, 365, 1095] {
                            match trailing(col, days) {
                                Some(r) => {
                                    let c = if r >= 0.0 { GREEN } else { RED };
                                    ui.colored_label(c, format!("{r:+.1}%"));
                                }
                                None => {
                                    ui.label("—");
                                }
                            }
                        }
                        let corr_b = bourse_i
                            .and_then(|b| parallel::correlation(col, &aligned.values[b]));
                        let corr_d = dollar_i
                            .and_then(|d| parallel::correlation(col, &aligned.values[d]));
                        ui.label(
                            corr_b
                                .map(|c| format!("{c:.2}"))
                                .unwrap_or_else(|| "—".into()),
                        );
                        ui.label(
                            corr_d
                                .map(|c| format!("{c:.2}"))
                                .unwrap_or_else(|| "—".into()),
                        );
                        ui.label(rtl::visual(parallel::phase_label(
                            rank[i],
                            cache.series.len(),
                        )));
                        ui.end_row();
                    }
                });
            ui.separator();
            // classic liquidity cycle order + current leader
            let leader = order
                .first()
                .map(|&i| cache.series[i].label.clone())
                .unwrap_or_default();
            ui.label(rtl::visual(&format!(
                "ترتیب کلاسیک چرخه: دلار ← طلا/سکه ← بورس ← خودرو ← مسکن | پیشتاز سه ماه اخیر: {leader}"
            )));
            if let (Some(b), Some(d)) = (bourse_i, dollar_i) {
                if let Some((lag, corr)) =
                    parallel::best_lag(&aligned.values[d], &aligned.values[b], 60)
                {
                    ui.label(rtl::visual(&format!(
                        "وقفه دلار→بورس در این بازه: بهترین همبستگی ({corr:.2}) با {lag} روز معاملاتی تأخیر بورس نسبت به دلار"
                    )));
                }
            }
            ui.label(rtl::visual(
                "مسکن و خودرو سری روزانه قابل اعتماد ندارند و عمداً نمایش داده نمی‌شوند. داده TGJU غیررسمی است.",
            ));
            let last_dates: Vec<String> = cache
                .series
                .iter()
                .map(|s| {
                    format!(
                        "{}: {}",
                        s.label,
                        s.points.last().map(|p| p.0.as_str()).unwrap_or("—")
                    )
                })
                .collect();
            ui.label(rtl::visual(&format!(
                "آخرین داده هر بازار — {}",
                last_dates.join(" | ")
            )));
        });
    }

    fn price_chart(&mut self, ui: &mut egui::Ui) {
        let tool = self.tool;
        let pending = self.pending;
        let pending_points = self.pending_points.clone();
        let magnet = self.magnet;
        let locked = self.lock_drawings;
        let zoom_bounds = self.zoom_bounds.take();
        let mut action: Option<DrawAction> = None;

        let start = self.view_start();
        let reset = self.reset_view;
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
        let selected_emoji = self.selected_emoji.clone();
        let pending_measure = self.pending_measure;
        let measure_dragging = self.measure_dragging;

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

        // TradingView-style axis scaling needs the complete widget rect
        // (plot area + price strip on the right + date strip at the bottom).
        let complete_rect = egui::Rect::from_min_size(
            ui.available_rect_before_wrap().min,
            egui::vec2(ui.available_width(), 340.0),
        );
        let axis_drag = &mut self.axis_drag;
        let brush_current = &mut self.brush_current;
        let mut icon_positions: Vec<egui::Pos2> = Vec::new();
        let icon_positions_ref = &mut icon_positions;
        let mut cursor_overlay: Option<(egui::Pos2, Tool, egui::Rect)> = None;
        let cursor_overlay_ref = &mut cursor_overlay;
        let values_tooltip = self.values_tooltip;
        let zoom_start = &mut self.zoom_start;
        let reset_x = (start as f64 - 1.0, bars.len() as f64);
        let reset_y = if bars.is_empty() {
            None
        } else {
            let lo = bars[start..].iter().map(|b| b.low).fold(f64::MAX, f64::min);
            let hi = bars[start..].iter().map(|b| b.high).fold(f64::MIN, f64::max);
            let pad = (hi - lo) * 0.06 + 1.0;
            Some((lo - pad, hi + pad))
        };
        let data_range = if bars.is_empty() {
            0.0
        } else {
            let lo = bars.iter().map(|b| b.low).fold(f64::MAX, f64::min);
            let hi = bars.iter().map(|b| b.high).fold(f64::MIN, f64::max);
            (hi - lo).abs()
        };
        let x_span_limits = (
            (bars.len() as f64).min(5.0).max(1.0),
            bars.len() as f64 * 2.0 + 20.0,
        );
        let y_span_limits = (
            (data_range * 0.005).max(0.01),
            (data_range * 50.0).max(1_000.0),
        );

        Plot::new("price_plot")
            .height(self.price_h)
            .allow_scroll(false)
            .allow_zoom(false)
            .allow_drag(
                !ui.ctx().input(|i| i.modifiers.shift)
                    && matches!(
                        tool,
                Tool::Cursor
                    | Tool::Crosshair
                    | Tool::HCursor
                    | Tool::VCursor
                    | Tool::Dot
                    | Tool::Demonstration
                        | Tool::Magic
                    ),
            )
            // Drawings/crosshair must never rescale the chart (TradingView
            // behaviour); bounds come from reset/wheel/drag/zoom only.
            .auto_bounds(egui::Vec2b { x: false, y: false })
            .allow_double_click_reset(false)
            .y_axis_position(egui_plot::HPlacement::Right)
            .link_axis("tse-time-axis", true, false)
            .link_cursor("tse-time-cursor", true, false)
            .x_axis_formatter(move |mark, _| {
                let i = mark.value.round() as i64;
                if i >= 0 && (i as usize) < dates.len() {
                    dates[i as usize].clone()
                } else {
                    String::new()
                }
            })
            .y_axis_formatter(|mark, _| fmt_num(mark.value))
            .show(ui, |plot_ui| {
                handle_chart_scaling(
                    plot_ui,
                    complete_rect,
                    "price_plot",
                    axis_drag,
                    reset_x,
                    reset_y,
                    x_span_limits,
                    y_span_limits,
                    reset,
                );
                if reset && !bars.is_empty() {
                    if let Some((lo, hi)) = reset_y {
                        plot_ui.set_plot_bounds(PlotBounds::from_min_max(
                            [reset_x.0, lo],
                            [reset_x.1, hi],
                        ));
                    }
                }
                if let Some((a, b)) = zoom_bounds {
                    plot_ui.set_plot_bounds(PlotBounds::from_min_max(
                        [a[0].min(b[0]), a[1].min(b[1])],
                        [a[0].max(b[0]), a[1].max(b[1])],
                    ));
                }
                match chart_type {
                    ChartType::Line | ChartType::Area => {
                        let points: PlotPoints = prices
                            .iter()
                            .enumerate()
                            .filter(|(i, _)| *i >= start)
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
                        let from = start.min(candles.len());
                        draw_candles(plot_ui, &candles[from..], from);
                    }
                }

                if let Some(last) = bars.last() {
                    let dir = if last.close >= last.open { GREEN } else { RED };
                    plot_ui.hline(HLine::new(last.close).color(dir).width(1.0));
                }

                if show_sma20 {
                    plot_ui.line(
                        Line::new(series_points_from(&sma_series(prices, 20), start))
                            .name("SMA 20")
                            .color(egui::Color32::from_rgb(240, 170, 40)),
                    );
                }
                if show_sma50 {
                    plot_ui.line(
                        Line::new(series_points_from(&sma_series(prices, 50), start))
                            .name("SMA 50")
                            .color(egui::Color32::from_rgb(170, 110, 230)),
                    );
                }
                if show_ema20 {
                    plot_ui.line(
                        Line::new(series_points_from(&ema_series(prices, 20), start))
                            .name("EMA 20")
                            .color(egui::Color32::from_rgb(60, 180, 220)),
                    );
                }
                if show_bollinger {
                    let (upper, mid, lower) = bollinger_series(prices, 20, 2.0);
                    let band_color = egui::Color32::from_rgb(110, 140, 190);
                    plot_ui.line(Line::new(series_points_from(&upper, start)).name("BB Upper").color(band_color));
                    plot_ui.line(Line::new(series_points_from(&mid, start)).name("BB Mid").color(band_color));
                    plot_ui.line(Line::new(series_points_from(&lower, start)).name("BB Lower").color(band_color));
                }
                if show_vwap {
                    plot_ui.line(
                        Line::new(series_points_from(&vwap_series(&highs, &lows, prices, &volumes), start))
                            .name("VWAP")
                            .color(egui::Color32::from_rgb(230, 120, 200)),
                    );
                }
                if show_donchian {
                    let (up, lo, mid) = donchian_series(&highs, &lows, 20);
                    let col = egui::Color32::from_rgb(120, 200, 160);
                    plot_ui.line(Line::new(series_points_from(&up, start)).name("Donchian Upper").color(col));
                    plot_ui.line(Line::new(series_points_from(&mid, start)).name("Donchian Mid").color(col));
                    plot_ui.line(Line::new(series_points_from(&lo, start)).name("Donchian Lower").color(col));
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
                    match d {
                        Drawn::HLine(y) => {
                            plot_ui.hline(HLine::new(*y).color(DRAW_COLOR).width(1.2));
                        }
                        Drawn::VLine(x) => {
                            plot_ui.vline(egui_plot::VLine::new(*x).color(DRAW_COLOR).width(1.2));
                        }
                        Drawn::Trend(a, b) => {
                            plot_ui.line(
                                Line::new(PlotPoints::from(vec![*a, *b]))
                                    .color(DRAW_COLOR)
                                    .width(1.2),
                            );
                        }
                        Drawn::Ray(a, b) => {
                            let (p, q) = extend_segment(*a, *b, plot_ui.plot_bounds(), false, true);
                            plot_ui.line(Line::new(PlotPoints::from(vec![p, q])).color(DRAW_COLOR).width(1.2));
                        }
                        Drawn::Extended(a, b) => {
                            let (p, q) = extend_segment(*a, *b, plot_ui.plot_bounds(), true, true);
                            plot_ui.line(Line::new(PlotPoints::from(vec![p, q])).color(DRAW_COLOR).width(1.2));
                        }
                        Drawn::InfoLine(a, b) | Drawn::TrendAngle(a, b) => {
                            plot_ui.line(
                                Line::new(PlotPoints::from(vec![*a, *b]))
                                    .color(DRAW_COLOR)
                                    .width(1.2),
                            );
                            let bounds = plot_ui.plot_bounds();
                            let x_span = (bounds.max()[0] - bounds.min()[0]).abs().max(1.0);
                            let y_span = (bounds.max()[1] - bounds.min()[1]).abs().max(1.0);
                            let angle = ((b[1] - a[1]) / y_span)
                                .atan2((b[0] - a[0]) / x_span)
                                .to_degrees();
                            let pct = if a[1] != 0.0 { (b[1] - a[1]) / a[1] * 100.0 } else { 0.0 };
                            let bars_n = (b[0] - a[0]).abs().round() as i64;
                            let label = if matches!(d, Drawn::InfoLine(_, _)) {
                                format!(
                                    "{} bars · {:+.0} ({:+.2}%) · {:.1}°",
                                    bars_n,
                                    b[1] - a[1],
                                    pct,
                                    angle
                                )
                            } else {
                                // horizontal reference + angle
                                plot_ui.line(
                                    Line::new(PlotPoints::from(vec![*a, [b[0], a[1]]]))
                                        .color(egui::Color32::GRAY)
                                        .width(1.0),
                                );
                                format!("{:.1}°", angle)
                            };
                            plot_ui.text(Text::new(
                                PlotPoint::new(b[0], b[1]),
                                egui::RichText::new(label).color(DRAW_COLOR),
                            ));
                        }
                        Drawn::HRay(at) => {
                            let bounds = plot_ui.plot_bounds();
                            plot_ui.line(
                                Line::new(PlotPoints::from(vec![
                                    *at,
                                    [bounds.max()[0], at[1]],
                                ]))
                                .color(DRAW_COLOR)
                                .width(1.2),
                            );
                        }
                        Drawn::Crossline(at) => {
                            plot_ui.hline(HLine::new(at[1]).color(DRAW_COLOR).width(1.2));
                            plot_ui.vline(egui_plot::VLine::new(at[0]).color(DRAW_COLOR).width(1.2));
                        }
                        Drawn::ParallelChannel(pts) => {
                            let [a, b, c] = *pts;
                            let offset = [c[0] - a[0], c[1] - a[1]];
                            let d2 = [b[0] + offset[0], b[1] + offset[1]];
                            let bounds = plot_ui.plot_bounds();
                            for (p, q) in [(a, b), (c, d2)] {
                                let (p, q) = extend_segment(p, q, bounds, false, true);
                                plot_ui.line(
                                    Line::new(PlotPoints::from(vec![p, q]))
                                        .color(egui::Color32::from_rgb(90, 170, 250))
                                        .width(1.2),
                                );
                            }
                            let mid_a = [(a[0] + c[0]) / 2.0, (a[1] + c[1]) / 2.0];
                            let mid_b = [(b[0] + d2[0]) / 2.0, (b[1] + d2[1]) / 2.0];
                            let (p, q) = extend_segment(mid_a, mid_b, bounds, false, true);
                            plot_ui.line(
                                Line::new(PlotPoints::from(vec![p, q]))
                                    .color(egui::Color32::from_rgba_unmultiplied(90, 170, 250, 140))
                                    .width(1.0),
                            );
                        }
                        Drawn::Regression(a, b) => {
                            if let Some((slope, intercept, sigma)) =
                                regression_fit(bars, a[0], b[0])
                            {
                                let (x1, x2) = (a[0].min(b[0]), a[0].max(b[0]));
                                for (k, width) in [(-2.0, 1.2), (0.0, 1.4), (2.0, 1.2)] {
                                    let y = |x: f64| slope * x + intercept + k * sigma;
                                    plot_ui.line(
                                        Line::new(PlotPoints::from(vec![
                                            [x1, y(x1)],
                                            [x2, y(x2)],
                                        ]))
                                        .color(egui::Color32::from_rgb(120, 200, 160))
                                        .width(width),
                                    );
                                }
                            }
                        }
                        Drawn::FlatTopBottom(pts) => {
                            let [a, b, c] = *pts;
                            let bounds = plot_ui.plot_bounds();
                            let (p, q) = extend_segment(a, b, bounds, false, true);
                            plot_ui.line(
                                Line::new(PlotPoints::from(vec![p, q]))
                                    .color(egui::Color32::from_rgb(90, 170, 250))
                                    .width(1.2),
                            );
                            plot_ui.line(
                                Line::new(PlotPoints::from(vec![
                                    [a[0], c[1]],
                                    [bounds.max()[0], c[1]],
                                ]))
                                .color(egui::Color32::from_rgb(90, 170, 250))
                                .width(1.2),
                            );
                        }
                        Drawn::Disjoint(pts) => {
                            let [a, b, c, d2] = *pts;
                            let bounds = plot_ui.plot_bounds();
                            for (p, q) in [(a, b), (c, d2)] {
                                let (p, q) = extend_segment(p, q, bounds, false, true);
                                plot_ui.line(
                                    Line::new(PlotPoints::from(vec![p, q]))
                                        .color(egui::Color32::from_rgb(90, 170, 250))
                                        .width(1.2),
                                );
                            }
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
                        Drawn::Pitchfork(pts, kind) => {
                            let bounds = plot_ui.plot_bounds();
                            for (p, q) in pitchfork_lines(*pts, *kind, bounds) {
                                plot_ui.line(
                                    Line::new(PlotPoints::from(vec![p, q]))
                                        .color(egui::Color32::from_rgb(170, 120, 230))
                                        .width(1.2),
                                );
                            }
                            plot_ui.line(
                                Line::new(PlotPoints::from(vec![pts[1], pts[2]]))
                                    .color(egui::Color32::from_rgb(170, 120, 230)),
                            );
                        }
                        Drawn::FibExt(pts) => {
                            let [a, b, c] = *pts;
                            let bounds = plot_ui.plot_bounds();
                            plot_ui.line(
                                Line::new(PlotPoints::from(vec![a, b, c]))
                                    .color(egui::Color32::from_rgb(80, 190, 200)),
                            );
                            for r in [0.0, 0.382, 0.5, 0.618, 0.786, 1.0, 1.272, 1.414, 1.618, 2.0, 2.618] {
                                let y = c[1] + (b[1] - a[1]) * r;
                                plot_ui.line(
                                    Line::new(PlotPoints::from(vec![
                                        [c[0], y],
                                        [bounds.max()[0], y],
                                    ]))
                                    .color(egui::Color32::from_rgb(80, 190, 200)),
                                );
                                plot_ui.text(Text::new(
                                    PlotPoint::new(c[0], y),
                                    egui::RichText::new(format!("{:.3}  {:.0}", r, y))
                                        .color(egui::Color32::from_rgb(80, 190, 200)),
                                ));
                            }
                        }
                        Drawn::FibChannel(pts) => {
                            let [a, b, c] = *pts;
                            let bounds = plot_ui.plot_bounds();
                            for r in [0.0, 0.236, 0.382, 0.5, 0.618, 0.786, 1.0, 1.618] {
                                let off = [(c[0] - a[0]) * r, (c[1] - a[1]) * r];
                                let p = [a[0] + off[0], a[1] + off[1]];
                                let q = [b[0] + off[0], b[1] + off[1]];
                                let (p, q) = extend_segment(p, q, bounds, false, true);
                                plot_ui.line(
                                    Line::new(PlotPoints::from(vec![p, q]))
                                        .color(egui::Color32::from_rgb(80, 190, 200)),
                                );
                                plot_ui.text(Text::new(
                                    PlotPoint::new(p[0], p[1]),
                                    egui::RichText::new(format!("{:.3}", r))
                                        .color(egui::Color32::from_rgb(80, 190, 200)),
                                ));
                            }
                        }
                        Drawn::FibTimeZone(a, b) => {
                            let unit = b[0] - a[0];
                            for n in [0.0, 1.0, 2.0, 3.0, 5.0, 8.0, 13.0, 21.0, 34.0, 55.0, 89.0] {
                                let x = a[0] + unit * n;
                                plot_ui.vline(
                                    egui_plot::VLine::new(x)
                                        .color(egui::Color32::from_rgb(80, 190, 200)),
                                );
                                plot_ui.text(Text::new(
                                    PlotPoint::new(x, a[1]),
                                    egui::RichText::new(format!("{:.0}", n))
                                        .color(egui::Color32::from_rgb(80, 190, 200)),
                                ));
                            }
                        }
                        Drawn::TrendFibTime(pts) => {
                            let [a, b, c] = *pts;
                            let unit = b[0] - a[0];
                            plot_ui.line(
                                Line::new(PlotPoints::from(vec![a, b, c]))
                                    .color(egui::Color32::from_rgb(80, 190, 200)),
                            );
                            for r in [0.382, 0.5, 0.618, 0.786, 1.0, 1.272, 1.414, 1.618, 2.0, 2.618] {
                                let x = c[0] + unit * r;
                                plot_ui.vline(
                                    egui_plot::VLine::new(x)
                                        .color(egui::Color32::from_rgb(80, 190, 200)),
                                );
                                plot_ui.text(Text::new(
                                    PlotPoint::new(x, c[1]),
                                    egui::RichText::new(format!("{:.3}", r))
                                        .color(egui::Color32::from_rgb(80, 190, 200)),
                                ));
                            }
                        }
                        Drawn::SpeedFan(a, b) => {
                            let bounds = plot_ui.plot_bounds();
                            for r in [0.25, 0.382, 0.5, 0.618, 0.75, 1.0] {
                                let target = [b[0], a[1] + (b[1] - a[1]) * r];
                                let (p, q) = extend_segment(*a, target, bounds, false, true);
                                plot_ui.line(
                                    Line::new(PlotPoints::from(vec![p, q]))
                                        .color(egui::Color32::from_rgb(80, 190, 200)),
                                );
                                plot_ui.text(Text::new(
                                    PlotPoint::new(target[0], target[1]),
                                    egui::RichText::new(format!("{:.3}", r))
                                        .color(egui::Color32::from_rgb(80, 190, 200)),
                                ));
                            }
                            plot_ui.vline(
                                egui_plot::VLine::new(b[0])
                                    .color(egui::Color32::from_rgba_unmultiplied(80, 190, 200, 120)),
                            );
                        }
                        Drawn::FibCircles(a, b) | Drawn::SpeedArcs(a, b) => {
                            let rx = (b[0] - a[0]).abs();
                            let ry = (b[1] - a[1]).abs();
                            for r in [0.382, 0.5, 0.618, 0.786, 1.0, 1.618] {
                                let pts: Vec<[f64; 2]> = (0..=72)
                                    .map(|i| {
                                        let t = i as f64 / 72.0 * std::f64::consts::TAU;
                                        [a[0] + rx * r * t.cos(), a[1] + ry * r * t.sin()]
                                    })
                                    .collect();
                                plot_ui.line(
                                    Line::new(PlotPoints::from(pts))
                                        .color(egui::Color32::from_rgb(80, 190, 200)),
                                );
                                plot_ui.text(Text::new(
                                    PlotPoint::new(a[0] + rx * r, a[1]),
                                    egui::RichText::new(format!("{:.3}", r))
                                        .color(egui::Color32::from_rgb(80, 190, 200)),
                                ));
                            }
                        }
                        Drawn::FibSpiral(a, b) => {
                            let rx = (b[0] - a[0]).abs().max(1.0);
                            let ry = (b[1] - a[1]).abs().max(1.0);
                            // Golden spiral: radius grows by phi every quarter turn.
                            let pts: Vec<[f64; 2]> = (0..=240)
                                .map(|i| {
                                    let t = i as f64 / 240.0 * std::f64::consts::TAU * 2.5;
                                    let grow = 1.618f64.powf(t / (std::f64::consts::FRAC_PI_2));
                                    let scale = grow / 1.618f64.powf(10.0);
                                    [
                                        a[0] + rx * scale * t.cos(),
                                        a[1] + ry * scale * t.sin(),
                                    ]
                                })
                                .collect();
                            plot_ui.line(
                                Line::new(PlotPoints::from(pts))
                                    .color(egui::Color32::from_rgb(80, 190, 200))
                                    .width(1.4),
                            );
                        }
                        Drawn::FibWedge(pts) => {
                            let [center, p1, p2] = *pts;
                            let bounds = plot_ui.plot_bounds();
                            let a1 = (p1[1] - center[1]).atan2(p1[0] - center[0]);
                            let a2 = (p2[1] - center[1]).atan2(p2[0] - center[0]);
                            let radius = ((p1[0] - center[0]).powi(2)
                                + (p1[1] - center[1]).powi(2))
                            .sqrt();
                            for r in [0.0, 0.236, 0.382, 0.5, 0.618, 0.786, 1.0] {
                                let ang = a1 + (a2 - a1) * r;
                                let target = [
                                    center[0] + radius * ang.cos(),
                                    center[1] + radius * ang.sin(),
                                ];
                                let (p, q) =
                                    extend_segment(center, target, bounds, false, true);
                                plot_ui.line(
                                    Line::new(PlotPoints::from(vec![p, q]))
                                        .color(egui::Color32::from_rgb(80, 190, 200)),
                                );
                            }
                            let arc: Vec<[f64; 2]> = (0..=48)
                                .map(|i| {
                                    let ang = a1 + (a2 - a1) * i as f64 / 48.0;
                                    [
                                        center[0] + radius * ang.cos(),
                                        center[1] + radius * ang.sin(),
                                    ]
                                })
                                .collect();
                            plot_ui.line(
                                Line::new(PlotPoints::from(arc))
                                    .color(egui::Color32::from_rgb(80, 190, 200)),
                            );
                        }
                        Drawn::Pitchfan(pts) => {
                            let bounds = plot_ui.plot_bounds();
                            for (p, q) in
                                pitchfork_lines(*pts, PitchforkKind::Andrews, bounds)
                            {
                                plot_ui.line(
                                    Line::new(PlotPoints::from(vec![p, q]))
                                        .color(egui::Color32::from_rgb(170, 120, 230)),
                                );
                            }
                            // Fan from origin through fib fractions of pivot span.
                            let [origin, p1, p2] = *pts;
                            for r in [0.236, 0.382, 0.5, 0.618, 0.786] {
                                let target = [
                                    p1[0] + (p2[0] - p1[0]) * r,
                                    p1[1] + (p2[1] - p1[1]) * r,
                                ];
                                let (p, q) =
                                    extend_segment(origin, target, bounds, false, true);
                                plot_ui.line(
                                    Line::new(PlotPoints::from(vec![p, q]))
                                        .color(egui::Color32::from_rgb(80, 190, 200)),
                                );
                            }
                        }
                        Drawn::GannBox(a, b) | Drawn::GannSquare(a, b) => {
                            let (x1, x2) = (a[0].min(b[0]), a[0].max(b[0]));
                            let (y1, y2) = (a[1].min(b[1]), a[1].max(b[1]));
                            let col = egui::Color32::from_rgb(200, 170, 90);
                            for r in [0.0, 0.125, 0.25, 0.382, 0.5, 0.618, 0.75, 0.875, 1.0] {
                                let x = x1 + (x2 - x1) * r;
                                let y = y1 + (y2 - y1) * r;
                                plot_ui.line(
                                    Line::new(PlotPoints::from(vec![[x, y1], [x, y2]]))
                                        .color(col),
                                );
                                plot_ui.line(
                                    Line::new(PlotPoints::from(vec![[x1, y], [x2, y]]))
                                        .color(col),
                                );
                            }
                            // Diagonals (1x1 and corners).
                            for (p, q) in [
                                ([x1, y1], [x2, y2]),
                                ([x1, y2], [x2, y1]),
                            ] {
                                plot_ui.line(
                                    Line::new(PlotPoints::from(vec![p, q]))
                                        .color(col)
                                        .width(1.3),
                                );
                            }
                        }
                        Drawn::GannSquareFixed(a, b) => {
                            // Fixed square: side = bar distance, price side equal
                            // in data units from the anchor.
                            let side_x = (b[0] - a[0]).abs().max(1.0);
                            let dir_y = if b[1] >= a[1] { 1.0 } else { -1.0 };
                            let corner = [a[0] + side_x, a[1] + dir_y * side_x];
                            let col = egui::Color32::from_rgb(200, 170, 90);
                            let (x1, x2) = (a[0], corner[0]);
                            let (y1, y2) = (a[1].min(corner[1]), a[1].max(corner[1]));
                            for i in 0..=8 {
                                let r = i as f64 / 8.0;
                                let x = x1 + (x2 - x1) * r;
                                let y = y1 + (y2 - y1) * r;
                                plot_ui.line(
                                    Line::new(PlotPoints::from(vec![[x, y1], [x, y2]]))
                                        .color(col),
                                );
                                plot_ui.line(
                                    Line::new(PlotPoints::from(vec![[x1, y], [x2, y]]))
                                        .color(col),
                                );
                            }
                            for (p, q) in [([x1, y1], [x2, y2]), ([x1, y2], [x2, y1])] {
                                plot_ui.line(
                                    Line::new(PlotPoints::from(vec![p, q]))
                                        .color(col)
                                        .width(1.3),
                                );
                            }
                        }
                        Drawn::GannFan(a, b) => {
                            let bounds = plot_ui.plot_bounds();
                            let dx = b[0] - a[0];
                            let dy = b[1] - a[1];
                            for (label, ratio) in [
                                ("1x8", 0.125),
                                ("1x4", 0.25),
                                ("1x3", 1.0 / 3.0),
                                ("1x2", 0.5),
                                ("1x1", 1.0),
                                ("2x1", 2.0),
                                ("3x1", 3.0),
                                ("4x1", 4.0),
                                ("8x1", 8.0),
                            ] {
                                let target = [a[0] + dx, a[1] + dy * ratio];
                                let (p, q) =
                                    extend_segment(*a, target, bounds, false, true);
                                plot_ui.line(
                                    Line::new(PlotPoints::from(vec![p, q]))
                                        .color(egui::Color32::from_rgb(200, 170, 90))
                                        .width(if label == "1x1" { 1.6 } else { 1.1 }),
                                );
                                plot_ui.text(Text::new(
                                    PlotPoint::new(target[0], target[1]),
                                    egui::RichText::new(label)
                                        .color(egui::Color32::from_rgb(200, 170, 90)),
                                ));
                            }
                        }
                        Drawn::Pattern(pts, kind) => {
                            let col = egui::Color32::from_rgb(240, 160, 60);
                            match kind {
                                PatternKind::CyclicLines => {
                                    if pts.len() >= 2 {
                                        let unit = pts[1][0] - pts[0][0];
                                        for i in 0..=20 {
                                            let x = pts[0][0] + unit * i as f64;
                                            plot_ui.vline(
                                                egui_plot::VLine::new(x).color(col),
                                            );
                                        }
                                    }
                                }
                                PatternKind::TimeCycles => {
                                    if pts.len() >= 2 {
                                        let rx = ((pts[1][0] - pts[0][0]) / 2.0).abs();
                                        let ry = (pts[1][1] - pts[0][1]).abs();
                                        let cy = pts[0][1];
                                        for k in 0..8 {
                                            let cx = pts[0][0] + rx + k as f64 * rx * 2.0;
                                            let arc: Vec<[f64; 2]> = (0..=36)
                                                .map(|i| {
                                                    let t = i as f64 / 36.0
                                                        * std::f64::consts::PI;
                                                    [cx + rx * t.cos(), cy + ry * t.sin()]
                                                })
                                                .collect();
                                            plot_ui.line(
                                                Line::new(PlotPoints::from(arc)).color(col),
                                            );
                                        }
                                    }
                                }
                                PatternKind::SineLine => {
                                    if pts.len() >= 2 {
                                        let period = (pts[1][0] - pts[0][0]).abs().max(1.0);
                                        let amp = (pts[1][1] - pts[0][1]).abs();
                                        let wave: Vec<[f64; 2]> = (0..=200)
                                            .map(|i| {
                                                let x = pts[0][0]
                                                    + period * 4.0 * i as f64 / 200.0;
                                                let y = pts[0][1]
                                                    + amp
                                                        * ((x - pts[0][0]) / period
                                                            * std::f64::consts::TAU)
                                                            .sin();
                                                [x, y]
                                            })
                                            .collect();
                                        plot_ui.line(
                                            Line::new(PlotPoints::from(wave)).color(col),
                                        );
                                    }
                                }
                                _ => {
                                    plot_ui.line(
                                        Line::new(PlotPoints::from(pts.clone()))
                                            .color(col)
                                            .width(1.4),
                                    );
                                    // Harmonic diagonals X-B, B-D.
                                    if matches!(
                                        kind,
                                        PatternKind::Xabcd | PatternKind::Cypher
                                    ) && pts.len() >= 5
                                    {
                                        for (a, b) in [(pts[0], pts[2]), (pts[2], pts[4])] {
                                            plot_ui.line(
                                                Line::new(PlotPoints::from(vec![a, b]))
                                                    .color(egui::Color32::from_rgba_unmultiplied(
                                                        240, 160, 60, 130,
                                                    )),
                                            );
                                        }
                                    }
                                    // Head & shoulders neckline through the troughs.
                                    if *kind == PatternKind::HeadShoulders && pts.len() >= 7 {
                                        let bounds = plot_ui.plot_bounds();
                                        let (p, q) = extend_segment(
                                            pts[2], pts[4], bounds, true, true,
                                        );
                                        plot_ui.line(
                                            Line::new(PlotPoints::from(vec![p, q]))
                                                .color(egui::Color32::from_rgb(220, 80, 80)),
                                        );
                                    }
                                    for (p, label) in
                                        pts.iter().zip(kind.labels().iter())
                                    {
                                        if !label.is_empty() {
                                            plot_ui.text(Text::new(
                                                PlotPoint::new(p[0], p[1]),
                                                egui::RichText::new(*label)
                                                    .color(col)
                                                    .strong(),
                                            ));
                                        }
                                    }
                                }
                            }
                        }
                        Drawn::LongPosition(pts) | Drawn::ShortPosition(pts) => {
                            let long = matches!(d, Drawn::LongPosition(_));
                            let [entry, target, stop] = *pts;
                            let x2 = entry[0] + 30.0;
                            let (profit_y, loss_y) = (target[1], stop[1]);
                            // Profit zone (green) and loss zone (red).
                            for (y1, y2, col) in [
                                (entry[1], profit_y, egui::Color32::from_rgba_unmultiplied(38, 166, 154, 70)),
                                (entry[1], loss_y, egui::Color32::from_rgba_unmultiplied(239, 83, 80, 70)),
                            ] {
                                let rect = vec![
                                    [entry[0], y1],
                                    [x2, y1],
                                    [x2, y2],
                                    [entry[0], y2],
                                ];
                                plot_ui.polygon(
                                    egui_plot::Polygon::new(PlotPoints::from(rect))
                                        .fill_color(col)
                                        .stroke(egui::Stroke::new(1.0, col)),
                                );
                            }
                            let reward = (profit_y - entry[1]).abs();
                            let risk = (entry[1] - loss_y).abs().max(1e-9);
                            let pct = |y: f64| {
                                (y - entry[1]) / entry[1] * 100.0
                            };
                            plot_ui.text(Text::new(
                                PlotPoint::new(entry[0], profit_y),
                                egui::RichText::new(format!(
                                    "Target {:.0} ({:+.2}%)  R:R {:.2}",
                                    profit_y,
                                    pct(profit_y),
                                    reward / risk
                                ))
                                .color(egui::Color32::from_rgb(38, 166, 154))
                                .strong(),
                            ));
                            plot_ui.text(Text::new(
                                PlotPoint::new(entry[0], entry[1]),
                                egui::RichText::new(format!(
                                    "{} entry {:.0}",
                                    if long { "Long" } else { "Short" },
                                    entry[1]
                                ))
                                .strong(),
                            ));
                            plot_ui.text(Text::new(
                                PlotPoint::new(entry[0], loss_y),
                                egui::RichText::new(format!(
                                    "Stop {:.0} ({:+.2}%)",
                                    loss_y,
                                    pct(loss_y)
                                ))
                                .color(egui::Color32::from_rgb(239, 83, 80))
                                .strong(),
                            ));
                        }
                        Drawn::PositionForecast(a, b) => {
                            let col = egui::Color32::from_rgb(120, 140, 240);
                            plot_ui.line(
                                Line::new(PlotPoints::from(vec![*a, *b]))
                                    .color(col)
                                    .width(1.4),
                            );
                            // Forecast cone widening past the target point.
                            let dx = (b[0] - a[0]).max(1.0);
                            let spread = (b[1] - a[1]).abs() * 0.35 + 1.0;
                            for sgn in [1.0, -1.0] {
                                plot_ui.line(
                                    Line::new(PlotPoints::from(vec![
                                        *b,
                                        [b[0] + dx * 0.6, b[1] + sgn * spread],
                                    ]))
                                    .color(egui::Color32::from_rgba_unmultiplied(
                                        120, 140, 240, 140,
                                    )),
                                );
                            }
                            let pct = (b[1] - a[1]) / a[1] * 100.0;
                            plot_ui.text(Text::new(
                                PlotPoint::new(b[0], b[1]),
                                egui::RichText::new(format!(
                                    "Forecast {:.0} ({:+.2}%, {:.0} bars)",
                                    b[1],
                                    pct,
                                    b[0] - a[0]
                                ))
                                .color(col)
                                .strong(),
                            ));
                        }
                        Drawn::BarsPattern(a, b) => {
                            // Ghost-copy the selected bars' closes after the range.
                            let i1 = (a[0].round() as i64).clamp(0, bars.len() as i64 - 1) as usize;
                            let i2 = (b[0].round() as i64).clamp(0, bars.len() as i64 - 1) as usize;
                            let (lo, hi) = (i1.min(i2), i1.max(i2));
                            if hi > lo && !bars.is_empty() {
                                let base = bars[hi].close;
                                let ghost: Vec<[f64; 2]> = (lo..=hi)
                                    .map(|i| {
                                        [
                                            hi as f64 + (i - lo) as f64,
                                            base + (bars[i].close - bars[lo].close),
                                        ]
                                    })
                                    .collect();
                                plot_ui.line(
                                    Line::new(PlotPoints::from(ghost))
                                        .color(egui::Color32::from_rgba_unmultiplied(
                                            160, 120, 220, 200,
                                        ))
                                        .width(1.4),
                                );
                                plot_ui.text(Text::new(
                                    PlotPoint::new(hi as f64, base),
                                    egui::RichText::new("Bars pattern")
                                        .color(egui::Color32::from_rgb(160, 120, 220)),
                                ));
                            }
                        }
                        Drawn::GhostFeed(a, b) => {
                            // Deterministic simulated path from anchor to target.
                            let steps = 60;
                            let path: Vec<[f64; 2]> = (0..=steps)
                                .map(|i| {
                                    let t = i as f64 / steps as f64;
                                    let x = a[0] + (b[0] - a[0]) * t;
                                    let trend = a[1] + (b[1] - a[1]) * t;
                                    let wiggle = ((t * 21.0).sin() * 0.6
                                        + (t * 47.0).sin() * 0.4)
                                        * (b[1] - a[1]).abs()
                                        * 0.08
                                        * (1.0 - t);
                                    [x, trend + wiggle]
                                })
                                .collect();
                            plot_ui.line(
                                Line::new(PlotPoints::from(path))
                                    .color(egui::Color32::from_rgba_unmultiplied(
                                        150, 150, 170, 220,
                                    ))
                                    .width(1.3),
                            );
                            plot_ui.text(Text::new(
                                PlotPoint::new(b[0], b[1]),
                                egui::RichText::new("Ghost feed")
                                    .color(egui::Color32::from_rgb(150, 150, 170)),
                            ));
                        }
                        Drawn::Sector(pts) => {
                            let [center, p1, p2] = *pts;
                            let col = egui::Color32::from_rgb(90, 180, 160);
                            let radius = ((p1[0] - center[0]).powi(2)
                                + (p1[1] - center[1]).powi(2))
                            .sqrt();
                            let a1 = (p1[1] - center[1]).atan2(p1[0] - center[0]);
                            let a2 = (p2[1] - center[1]).atan2(p2[0] - center[0]);
                            let mut fan = vec![center];
                            for i in 0..=40 {
                                let ang = a1 + (a2 - a1) * i as f64 / 40.0;
                                fan.push([
                                    center[0] + radius * ang.cos(),
                                    center[1] + radius * ang.sin(),
                                ]);
                            }
                            plot_ui.polygon(
                                egui_plot::Polygon::new(PlotPoints::from(fan))
                                    .fill_color(egui::Color32::from_rgba_unmultiplied(
                                        90, 180, 160, 60,
                                    ))
                                    .stroke(egui::Stroke::new(1.2, col)),
                            );
                        }
                        Drawn::AnchoredVwap(anchor) => {
                            let i0 = (anchor[0].round() as i64)
                                .clamp(0, bars.len() as i64 - 1)
                                as usize;
                            let mut cum_pv = 0.0;
                            let mut cum_v = 0.0;
                            let mut pts = Vec::new();
                            for (i, bar) in bars.iter().enumerate().skip(i0) {
                                let typical = (bar.high + bar.low + bar.close) / 3.0;
                                cum_pv += typical * bar.volume;
                                cum_v += bar.volume;
                                if cum_v > 0.0 {
                                    pts.push([i as f64, cum_pv / cum_v]);
                                }
                            }
                            plot_ui.line(
                                Line::new(PlotPoints::from(pts))
                                    .color(egui::Color32::from_rgb(240, 180, 60))
                                    .width(1.4),
                            );
                            plot_ui.vline(
                                egui_plot::VLine::new(anchor[0])
                                    .color(egui::Color32::from_rgba_unmultiplied(
                                        240, 180, 60, 120,
                                    )),
                            );
                        }
                        Drawn::FixedRangeVp(a, _) | Drawn::AnchoredVp(a) => {
                            let (i1, i2) = if let Drawn::FixedRangeVp(_, bb) = d {
                                (
                                    (a[0].round() as i64).clamp(0, bars.len() as i64 - 1)
                                        as usize,
                                    (bb[0].round() as i64).clamp(0, bars.len() as i64 - 1)
                                        as usize,
                                )
                            } else {
                                (
                                    (a[0].round() as i64).clamp(0, bars.len() as i64 - 1)
                                        as usize,
                                    bars.len().saturating_sub(1),
                                )
                            };
                            let (lo_i, hi_i) = (i1.min(i2), i1.max(i2));
                            if hi_i >= lo_i && !bars.is_empty() {
                                let slice = &bars[lo_i..=hi_i];
                                let pmin = slice
                                    .iter()
                                    .map(|x| x.low)
                                    .fold(f64::MAX, f64::min);
                                let pmax = slice
                                    .iter()
                                    .map(|x| x.high)
                                    .fold(f64::MIN, f64::max);
                                let bins = 24usize;
                                let mut vol = vec![0.0f64; bins];
                                for bar in slice {
                                    let t = if pmax > pmin {
                                        ((bar.close - pmin) / (pmax - pmin)
                                            * bins as f64)
                                            as usize
                                    } else {
                                        0
                                    };
                                    vol[t.min(bins - 1)] += bar.volume;
                                }
                                let vmax = vol.iter().cloned().fold(0.0f64, f64::max);
                                let poc = vol
                                    .iter()
                                    .enumerate()
                                    .max_by(|x, y| x.1.partial_cmp(y.1).unwrap())
                                    .map(|(i, _)| i)
                                    .unwrap_or(0);
                                let width = ((hi_i - lo_i) as f64 * 0.35).max(4.0);
                                for (i, v) in vol.iter().enumerate() {
                                    if *v <= 0.0 || vmax <= 0.0 {
                                        continue;
                                    }
                                    let y1 = pmin + (pmax - pmin) * i as f64 / bins as f64;
                                    let y2 = pmin
                                        + (pmax - pmin) * (i + 1) as f64 / bins as f64;
                                    let w = width * v / vmax;
                                    let col = if i == poc {
                                        egui::Color32::from_rgba_unmultiplied(
                                            240, 120, 60, 200,
                                        )
                                    } else {
                                        egui::Color32::from_rgba_unmultiplied(
                                            90, 140, 220, 140,
                                        )
                                    };
                                    let rect = vec![
                                        [lo_i as f64, y1],
                                        [lo_i as f64 + w, y1],
                                        [lo_i as f64 + w, y2],
                                        [lo_i as f64, y2],
                                    ];
                                    plot_ui.polygon(
                                        egui_plot::Polygon::new(PlotPoints::from(rect))
                                            .fill_color(col)
                                            .stroke(egui::Stroke::new(0.5, col)),
                                    );
                                }
                            }
                        }
                        Drawn::PriceRange(a, b)
                        | Drawn::DateRange(a, b)
                        | Drawn::DatePriceRange(a, b) => {
                            let col = egui::Color32::from_rgb(200, 200, 210);
                            plot_ui.line(
                                Line::new(PlotPoints::from(vec![*a, [a[0], b[1]], *b]))
                                    .color(col),
                            );
                            let label = match d {
                                Drawn::PriceRange(_, _) => format!(
                                    "{:.0} ({:+.2}%)",
                                    b[1] - a[1],
                                    (b[1] - a[1]) / a[1] * 100.0
                                ),
                                Drawn::DateRange(_, _) => {
                                    format!("{:.0} bars", (b[0] - a[0]).abs())
                                }
                                _ => format!(
                                    "{:.0} bars, {:.0} ({:+.2}%)",
                                    (b[0] - a[0]).abs(),
                                    b[1] - a[1],
                                    (b[1] - a[1]) / a[1] * 100.0
                                ),
                            };
                            plot_ui.text(Text::new(
                                PlotPoint::new(b[0], b[1]),
                                egui::RichText::new(label).color(col).strong(),
                            ));
                        }
                        Drawn::Highlight(pts) => {
                            plot_ui.line(
                                Line::new(PlotPoints::from(pts.clone()))
                                    .color(egui::Color32::from_rgba_unmultiplied(
                                        250, 220, 60, 110,
                                    ))
                                    .width(9.0),
                            );
                        }
                        Drawn::Shape(pts, kind) => {
                            let col = egui::Color32::from_rgb(90, 170, 250);
                            match kind {
                                ShapeKind::Arrow => {
                                    if pts.len() >= 2 {
                                        plot_ui.line(
                                            Line::new(PlotPoints::from(pts.clone()))
                                                .color(col)
                                                .width(1.6),
                                        );
                                        let (a, b) = (pts[0], pts[1]);
                                        let ang = (b[1] - a[1]).atan2(b[0] - a[0]);
                                        let len = ((b[0] - a[0]).powi(2)
                                            + (b[1] - a[1]).powi(2))
                                        .sqrt()
                                            * 0.18;
                                        for da in [2.7, -2.7] {
                                            plot_ui.line(
                                                Line::new(PlotPoints::from(vec![
                                                    b,
                                                    [
                                                        b[0] + len * (ang + da).cos(),
                                                        b[1] + len * (ang + da).sin(),
                                                    ],
                                                ]))
                                                .color(col)
                                                .width(1.6),
                                            );
                                        }
                                    }
                                }
                                ShapeKind::Circle | ShapeKind::Ellipse => {
                                    if pts.len() >= 2 {
                                        let (a, b) = (pts[0], pts[1]);
                                        let rx = (b[0] - a[0]).abs();
                                        let ry = if *kind == ShapeKind::Circle {
                                            rx * (a[1].abs() * 0.01).max(1.0)
                                        } else {
                                            (b[1] - a[1]).abs()
                                        };
                                        let ring: Vec<[f64; 2]> = (0..=72)
                                            .map(|i| {
                                                let t = i as f64 / 72.0
                                                    * std::f64::consts::TAU;
                                                [a[0] + rx * t.cos(), a[1] + ry * t.sin()]
                                            })
                                            .collect();
                                        plot_ui.line(
                                            Line::new(PlotPoints::from(ring)).color(col),
                                        );
                                    }
                                }
                                ShapeKind::RotatedRect => {
                                    if pts.len() >= 3 {
                                        let (a, b, c) = (pts[0], pts[1], pts[2]);
                                        let d = [a[0] + (c[0] - b[0]), a[1] + (c[1] - b[1])];
                                        plot_ui.line(
                                            Line::new(PlotPoints::from(vec![
                                                a, b, c, d, a,
                                            ]))
                                            .color(col),
                                        );
                                    }
                                }
                                ShapeKind::Triangle => {
                                    if pts.len() >= 3 {
                                        let mut p = pts.clone();
                                        p.push(pts[0]);
                                        plot_ui.polygon(
                                            egui_plot::Polygon::new(PlotPoints::from(p))
                                                .fill_color(
                                                    egui::Color32::from_rgba_unmultiplied(
                                                        90, 170, 250, 50,
                                                    ),
                                                )
                                                .stroke(egui::Stroke::new(1.2, col)),
                                        );
                                    }
                                }
                                ShapeKind::Arc | ShapeKind::Curve => {
                                    if pts.len() >= 3 {
                                        // Quadratic bezier a -> control b -> c.
                                        let curve: Vec<[f64; 2]> = (0..=48)
                                            .map(|i| {
                                                let t = i as f64 / 48.0;
                                                let u = 1.0 - t;
                                                [
                                                    u * u * pts[0][0]
                                                        + 2.0 * u * t * pts[1][0]
                                                        + t * t * pts[2][0],
                                                    u * u * pts[0][1]
                                                        + 2.0 * u * t * pts[1][1]
                                                        + t * t * pts[2][1],
                                                ]
                                            })
                                            .collect();
                                        plot_ui.line(
                                            Line::new(PlotPoints::from(curve)).color(col),
                                        );
                                    }
                                }
                                ShapeKind::DoubleCurve => {
                                    if pts.len() >= 4 {
                                        // Cubic bezier a, controls b/c, end d.
                                        let curve: Vec<[f64; 2]> = (0..=64)
                                            .map(|i| {
                                                let t = i as f64 / 64.0;
                                                let u = 1.0 - t;
                                                [
                                                    u.powi(3) * pts[0][0]
                                                        + 3.0 * u * u * t * pts[1][0]
                                                        + 3.0 * u * t * t * pts[2][0]
                                                        + t.powi(3) * pts[3][0],
                                                    u.powi(3) * pts[0][1]
                                                        + 3.0 * u * u * t * pts[1][1]
                                                        + 3.0 * u * t * t * pts[2][1]
                                                        + t.powi(3) * pts[3][1],
                                                ]
                                            })
                                            .collect();
                                        plot_ui.line(
                                            Line::new(PlotPoints::from(curve)).color(col),
                                        );
                                    }
                                }
                                ShapeKind::Callout => {
                                    if pts.len() >= 2 {
                                        plot_ui.line(
                                            Line::new(PlotPoints::from(pts.clone()))
                                                .color(col),
                                        );
                                        plot_ui.text(Text::new(
                                            PlotPoint::new(pts[1][0], pts[1][1]),
                                            egui::RichText::new("Callout").color(col),
                                        ));
                                    }
                                }
                                ShapeKind::Path | ShapeKind::Polyline => {
                                    plot_ui.line(
                                        Line::new(PlotPoints::from(pts.clone()))
                                            .color(col)
                                            .width(1.4),
                                    );
                                }
                            }
                        }
                        Drawn::Marker(at, kind, text) => {
                            let (glyph, col) = match kind {
                                MarkerKind::ArrowMarker => {
                                    (">", egui::Color32::from_rgb(90, 170, 250))
                                }
                                MarkerKind::ArrowUp => {
                                    ("^", egui::Color32::from_rgb(38, 166, 154))
                                }
                                MarkerKind::ArrowDown => {
                                    ("v", egui::Color32::from_rgb(239, 83, 80))
                                }
                                MarkerKind::Pin => {
                                    ("P", egui::Color32::from_rgb(240, 120, 60))
                                }
                                MarkerKind::Flag => {
                                    ("F", egui::Color32::from_rgb(240, 120, 60))
                                }
                                MarkerKind::Idea => {
                                    ("!", egui::Color32::from_rgb(250, 200, 60))
                                }
                                MarkerKind::Image => {
                                    ("IMG", egui::Color32::from_rgb(150, 150, 170))
                                }
                                MarkerKind::Post => {
                                    ("X", egui::Color32::from_rgb(150, 150, 170))
                                }
                                _ => ("", egui::Color32::from_rgb(220, 220, 230)),
                            };
                            let label = match kind {
                                MarkerKind::PriceNote | MarkerKind::PriceLabel => {
                                    format!("{:.0}", at[1])
                                }
                                MarkerKind::Table => {
                                    if text.is_empty() {
                                        "Table".to_string()
                                    } else {
                                        text.clone()
                                    }
                                }
                                _ => {
                                    if glyph.is_empty() {
                                        text.clone()
                                    } else if text.is_empty() {
                                        glyph.to_string()
                                    } else {
                                        format!("{} {}", glyph, text)
                                    }
                                }
                            };
                            plot_ui.text(Text::new(
                                PlotPoint::new(at[0], at[1]),
                                egui::RichText::new(label).color(col).strong().size(15.0),
                            ));
                        }
                        Drawn::Brush(pts) => {
                            if pts.len() > 1 {
                                plot_ui.line(
                                    Line::new(PlotPoints::from(pts.clone()))
                                        .color(DRAW_COLOR)
                                        .width(1.6),
                                );
                            }
                        }
                        Drawn::TextNote(at, text) => {
                            plot_ui.text(Text::new(
                                PlotPoint::new(at[0], at[1]),
                                egui::RichText::new(text.clone())
                                    .size(15.0)
                                    .color(DRAW_COLOR),
                            ));
                        }
                        Drawn::Emoji(at, glyph) => {
                            plot_ui.text(Text::new(
                                PlotPoint::new(at[0], at[1]),
                                egui::RichText::new(glyph.clone()).size(22.0),
                            ));
                        }
                        Drawn::Icon(at) => {
                            icon_positions_ref
                                .push(plot_ui.screen_from_plot(PlotPoint::new(at[0], at[1])));
                        }
                        Drawn::Measure(a, b) => {
                            draw_measure(plot_ui, *a, *b, bars, 0);
                        }
                        Drawn::MeasureMode(a, b, mode) => {
                            draw_measure(plot_ui, *a, *b, bars, *mode);
                        }
                        Drawn::MultiMeasure(pts) => {
                            plot_ui.line(
                                Line::new(PlotPoints::from(pts.clone()))
                                    .color(egui::Color32::from_rgb(41, 98, 255))
                                    .width(1.6),
                            );
                            let mut total_pct = 0.0;
                            for w in pts.windows(2) {
                                if w[0][1] != 0.0 {
                                    total_pct +=
                                        (w[1][1] - w[0][1]) / w[0][1] * 100.0;
                                }
                            }
                            if let Some(last) = pts.last() {
                                plot_ui.text(Text::new(
                                    PlotPoint::new(last[0], last[1]),
                                    egui::RichText::new(format!(
                                        "{} points · {:+.2}% cumulative",
                                        pts.len(),
                                        total_pct
                                    ))
                                    .color(egui::Color32::WHITE)
                                    .background_color(egui::Color32::from_rgb(
                                        41, 98, 255,
                                    )),
                                ));
                            }
                        }
                    }
                }

                // Pointer-driven tools
                if let Some(coord) = plot_ui.pointer_coordinate() {
                    let raw = [coord.x, coord.y];
                    let snapped = snap_point(bars, raw, magnet);
                    // Press-and-hold drag measure (Shift+drag or Measure tool).
                    {
                        let (shift, down, released) = plot_ui.ctx().input(|i| {
                            (
                                i.modifiers.shift,
                                i.pointer.primary_down(),
                                i.pointer.primary_released(),
                            )
                        });
                        if (shift || tool == Tool::Measure) && down && !measure_dragging {
                            action = Some(DrawAction::MeasureDragStart(snapped));
                        } else if measure_dragging && released {
                            action = Some(DrawAction::MeasureDragEnd(snapped));
                        }
                    }
                    match tool {
                        Tool::Crosshair
                        | Tool::HCursor
                        | Tool::VCursor
                        | Tool::Dot
                        | Tool::Demonstration
                        | Tool::Magic
                        | Tool::Eraser => {
                            if matches!(tool, Tool::Crosshair | Tool::VCursor) {
                                plot_ui
                                    .vline(egui_plot::VLine::new(coord.x).color(egui::Color32::GRAY));
                            }
                            if matches!(tool, Tool::Crosshair | Tool::HCursor) {
                                plot_ui.hline(HLine::new(coord.y).color(egui::Color32::GRAY));
                            }
                            if matches!(
                                tool,
                                Tool::Dot | Tool::Demonstration | Tool::Magic | Tool::Eraser
                            ) {
                                *cursor_overlay_ref = Some((
                                    plot_ui.screen_from_plot(coord),
                                    tool,
                                    plot_ui.response().rect,
                                ));
                            }
                            if values_tooltip && tool != Tool::Eraser {
                                let idx = coord.x.round() as i64;
                                let label =
                                    if idx >= 0 && (idx as usize) < dates.len() && (idx as usize) < bars.len() {
                                        let b = &bars[idx as usize];
                                        format!(
                                            "{}  O {:.0} H {:.0} L {:.0} C {:.0}",
                                            dates[idx as usize], b.open, b.high, b.low, b.close
                                        )
                                    } else {
                                        format!("{:.0}", coord.y)
                                    };
                                plot_ui.text(Text::new(
                                    PlotPoint::new(coord.x, coord.y),
                                    egui::RichText::new(label)
                                        .color(egui::Color32::from_rgb(19, 23, 34))
                                        .background_color(egui::Color32::from_rgba_unmultiplied(
                                            255, 255, 255, 210,
                                        )),
                                ));
                            }
                        }
                        _ if pending_measure.is_some() => {
                            draw_measure(
                                plot_ui,
                                pending_measure.unwrap(),
                                snapped,
                                bars,
                                0,
                            );
                        }
                        Tool::TrendLine
                        | Tool::Ray
                        | Tool::InfoLine
                        | Tool::Extended
                        | Tool::TrendAngle
                        | Tool::Rectangle
                        | Tool::Fib
                        | Tool::Measure
                        | Tool::Regression
                        | Tool::FibTimeZone
                        | Tool::SpeedFan
                        | Tool::FibCircles
                        | Tool::FibSpiral
                        | Tool::SpeedArcs
                        | Tool::GannBox
                        | Tool::GannSquareFixed
                        | Tool::GannSquare
                        | Tool::GannFan
                        | Tool::PositionForecast
                        | Tool::BarsPattern
                        | Tool::GhostFeed
                        | Tool::FixedRangeVp
                        | Tool::PriceRange
                        | Tool::DateRange
                        | Tool::DatePriceRange => {
                            if let Some(start) = pending {
                                plot_ui.line(
                                    Line::new(PlotPoints::from(vec![start, snapped]))
                                        .color(DRAW_COLOR),
                                );
                            }
                        }
                        Tool::Pitchfork
                        | Tool::Schiff
                        | Tool::ModifiedSchiff
                        | Tool::InsidePitchfork
                        | Tool::ParallelChannel
                        | Tool::FlatTopBottom
                        | Tool::Disjoint
                        | Tool::FibExt
                        | Tool::FibChannel
                        | Tool::TrendFibTime
                        | Tool::FibWedge
                        | Tool::Pitchfan
                        | Tool::Xabcd
                        | Tool::Cypher
                        | Tool::HeadShoulders
                        | Tool::Abcd
                        | Tool::TrianglePattern
                        | Tool::ThreeDrives
                        | Tool::ElliottImpulse
                        | Tool::ElliottCorrection
                        | Tool::ElliottTriangle
                        | Tool::ElliottDoubleCombo
                        | Tool::ElliottTripleCombo
                        | Tool::CyclicLines
                        | Tool::TimeCycles
                        | Tool::SineLine
                        | Tool::LongPosition
                        | Tool::ShortPosition
                        | Tool::Sector
                        | Tool::Arrow
                        | Tool::RotatedRect
                        | Tool::PathShape
                        | Tool::CircleShape
                        | Tool::EllipseShape
                        | Tool::PolylineShape
                        | Tool::TriangleShape
                        | Tool::ArcShape
                        | Tool::CurveShape
                        | Tool::DoubleCurve
                        | Tool::Callout => {
                            let mut pts = pending_points.clone();
                            pts.push(snapped);
                            if pts.len() > 1 {
                                plot_ui.line(
                                    Line::new(PlotPoints::from(pts))
                                        .color(egui::Color32::from_rgb(170, 120, 230)),
                                );
                            }
                        }
                        _ if pending_measure.is_some() => {
                            draw_measure(plot_ui, pending_measure.unwrap(), snapped, bars, 0);
                        }
                        Tool::Brush | Tool::Highlighter => {
                            if brush_current.len() > 1 {
                                plot_ui.line(
                                    Line::new(PlotPoints::from(brush_current.clone()))
                                        .color(DRAW_COLOR)
                                        .width(1.6),
                                );
                            }
                        }
                        Tool::Zoom => {
                            if let Some(start) = *zoom_start {
                                let pts = vec![
                                    start,
                                    [raw[0], start[1]],
                                    raw,
                                    [start[0], raw[1]],
                                    start,
                                ];
                                plot_ui.line(
                                    Line::new(PlotPoints::from(pts))
                                        .color(egui::Color32::from_rgb(90, 170, 250)),
                                );
                            }
                        }
                        _ => {}
                    }

                    if !locked {
                        let (pressed, down, released, clicked) = plot_ui.ctx().input(|i| {
                            (
                                i.pointer.primary_pressed(),
                                i.pointer.primary_down(),
                                i.pointer.primary_released(),
                                i.pointer.primary_clicked(),
                            )
                        });
                        match tool {
                            Tool::Brush | Tool::Highlighter => {
                                if pressed {
                                    brush_current.clear();
                                    brush_current.push(snapped);
                                } else if down && !brush_current.is_empty() {
                                    let last = *brush_current.last().unwrap();
                                    if (snapped[0] - last[0]).abs() > 0.15
                                        || (snapped[1] - last[1]).abs() > 0.0
                                    {
                                        brush_current.push(snapped);
                                    }
                                }
                                if released && brush_current.len() > 1 {
                                    action = Some(if tool == Tool::Highlighter {
                                        DrawAction::AddHighlight(brush_current.clone())
                                    } else {
                                        DrawAction::AddBrush(brush_current.clone())
                                    });
                                    brush_current.clear();
                                }
                            }
                            Tool::Zoom => {
                                if pressed {
                                    *zoom_start = Some(raw);
                                }
                                if released {
                                    if let Some(start) = zoom_start.take() {
                                        if (raw[0] - start[0]).abs() > 1.0
                                            && (raw[1] - start[1]).abs() > 0.0
                                        {
                                            action = Some(DrawAction::ZoomTo(start, raw));
                                        }
                                    }
                                }
                            }
                            _ => {
                                if clicked {
                                    let shift = plot_ui
                                        .ctx()
                                        .input(|i| i.modifiers.shift);
                                    if shift || tool == Tool::Measure {
                                        action =
                                            Some(DrawAction::MeasureClick(snapped));
                                    } else { match tool {
                                        Tool::HLine => {
                                            action = Some(DrawAction::AddHLine(snapped[1]))
                                        }
                                        Tool::HRay => {
                                            action = Some(DrawAction::Click(snapped))
                                        }
                                        Tool::Crossline => {
                                            action = Some(DrawAction::Click(snapped))
                                        }
                                        Tool::VLine => {
                                            action = Some(DrawAction::AddVLine(snapped[0]))
                                        }
                                        Tool::TrendLine
                                        | Tool::Ray
                                        | Tool::InfoLine
                                        | Tool::Extended
                                        | Tool::TrendAngle
                                        | Tool::Rectangle
                                        | Tool::Fib
                                        | Tool::Measure
                                        | Tool::Regression
                                        | Tool::ParallelChannel
                                        | Tool::FlatTopBottom
                                        | Tool::Disjoint
                                        | Tool::Pitchfork
                                        | Tool::Schiff
                                        | Tool::ModifiedSchiff
                                        | Tool::InsidePitchfork
                                        | Tool::FibExt
                                        | Tool::FibChannel
                                        | Tool::FibTimeZone
                                        | Tool::SpeedFan
                                        | Tool::TrendFibTime
                                        | Tool::FibCircles
                                        | Tool::FibSpiral
                                        | Tool::SpeedArcs
                                        | Tool::FibWedge
                                        | Tool::Pitchfan
                                        | Tool::GannBox
                                        | Tool::GannSquareFixed
                                        | Tool::GannSquare
                                        | Tool::GannFan
                                        | Tool::Xabcd
                                        | Tool::Cypher
                                        | Tool::HeadShoulders
                                        | Tool::Abcd
                                        | Tool::TrianglePattern
                                        | Tool::ThreeDrives
                                        | Tool::ElliottImpulse
                                        | Tool::ElliottCorrection
                                        | Tool::ElliottTriangle
                                        | Tool::ElliottDoubleCombo
                                        | Tool::ElliottTripleCombo
                                        | Tool::CyclicLines
                                        | Tool::TimeCycles
                                        | Tool::SineLine
                                        | Tool::LongPosition
                                        | Tool::ShortPosition
                                        | Tool::PositionForecast
                                        | Tool::BarsPattern
                                        | Tool::GhostFeed
                                        | Tool::Sector
                                        | Tool::AnchoredVwap
                                        | Tool::FixedRangeVp
                                        | Tool::AnchoredVp
                                        | Tool::PriceRange
                                        | Tool::DateRange
                                        | Tool::DatePriceRange
                                        | Tool::VolumeRange
                                        | Tool::VolatilityMeasure
                                        | Tool::MultiMeasure
                                        | Tool::Arrow
                                        | Tool::RotatedRect
                                        | Tool::PathShape
                                        | Tool::CircleShape
                                        | Tool::EllipseShape
                                        | Tool::PolylineShape
                                        | Tool::TriangleShape
                                        | Tool::ArcShape
                                        | Tool::CurveShape
                                        | Tool::DoubleCurve
                                        | Tool::Callout => {
                                            action = Some(DrawAction::Click(snapped))
                                        }
                                        Tool::Text => {
                                            action = Some(DrawAction::PlaceText(snapped))
                                        }
                                        Tool::ArrowMarker
                                        | Tool::ArrowMarkUp
                                        | Tool::ArrowMarkDown
                                        | Tool::Note
                                        | Tool::PriceNote
                                        | Tool::Pin
                                        | Tool::TableNote
                                        | Tool::Comment
                                        | Tool::PriceLabel
                                        | Tool::Signpost
                                        | Tool::FlagMark
                                        | Tool::ImageMark
                                        | Tool::PostMark
                                        | Tool::IdeaMark => {
                                            if let Some((kind, needs_text)) =
                                                marker_kind(tool)
                                            {
                                                action = Some(DrawAction::PlaceMarker(
                                                    snapped, kind, needs_text,
                                                ));
                                            }
                                        }
                                        Tool::Icon => {
                                            action = Some(DrawAction::PlaceIcon(snapped, selected_emoji.clone()))
                                        }
                                        Tool::Eraser => {
                                            let b = plot_ui.plot_bounds();
                                            action = Some(DrawAction::EraseAt(
                                                raw,
                                                (b.max()[0] - b.min()[0]).abs().max(1.0),
                                                (b.max()[1] - b.min()[1]).abs().max(1.0),
                                            ));
                                        }
                                        _ => {}
                                    }
                                    }
                                }
                            }
                        }
                    }
                }
            });

        for c in icon_positions {
            draw_tool_icon(ui.painter(), c, "smiley", DRAW_COLOR);
        }
        if let Some((pos, mode, rect)) = cursor_overlay {
            let painter = ui.painter();
            match mode {
                Tool::Dot => {
                    painter.circle_filled(pos, 4.0, egui::Color32::from_rgb(41, 98, 255));
                    painter.circle_stroke(
                        pos,
                        4.0,
                        egui::Stroke::new(1.5, egui::Color32::WHITE),
                    );
                }
                Tool::Demonstration => {
                    painter.circle_filled(
                        pos,
                        42.0,
                        egui::Color32::from_rgba_unmultiplied(250, 200, 60, 70),
                    );
                    painter.circle_stroke(
                        pos,
                        42.0,
                        egui::Stroke::new(2.0, egui::Color32::from_rgb(250, 170, 40)),
                    );
                    painter.circle_filled(pos, 3.0, egui::Color32::from_rgb(250, 170, 40));
                }
                Tool::Magic => {
                    // Spotlight: dim everything except a circle at the pointer.
                    let dim = egui::Color32::from_rgba_unmultiplied(10, 10, 20, 165);
                    let r = 80.0;
                    painter.rect_filled(
                        egui::Rect::from_min_max(rect.min, egui::pos2(rect.max.x, pos.y - r)),
                        0.0,
                        dim,
                    );
                    painter.rect_filled(
                        egui::Rect::from_min_max(egui::pos2(rect.min.x, pos.y + r), rect.max),
                        0.0,
                        dim,
                    );
                    painter.rect_filled(
                        egui::Rect::from_min_max(
                            egui::pos2(rect.min.x, pos.y - r),
                            egui::pos2(pos.x - r, pos.y + r),
                        ),
                        0.0,
                        dim,
                    );
                    painter.rect_filled(
                        egui::Rect::from_min_max(
                            egui::pos2(pos.x + r, pos.y - r),
                            egui::pos2(rect.max.x, pos.y + r),
                        ),
                        0.0,
                        dim,
                    );
                    painter.circle_stroke(
                        pos,
                        r,
                        egui::Stroke::new(1.5, egui::Color32::from_rgb(160, 200, 255)),
                    );
                }
                Tool::Eraser => {
                    painter.rect_stroke(
                        egui::Rect::from_center_size(pos, egui::vec2(22.0, 22.0)),
                        3.0,
                        egui::Stroke::new(1.8, egui::Color32::from_rgb(239, 83, 80)),
                    );
                }
                _ => {}
            }
        }

        match action {
            Some(DrawAction::AddHLine(y)) => self.drawings.push(Drawn::HLine(y)),
            Some(DrawAction::AddVLine(x)) => self.drawings.push(Drawn::VLine(x)),
            Some(DrawAction::AddBrush(pts)) => self.drawings.push(Drawn::Brush(pts)),
            Some(DrawAction::AddHighlight(pts)) => {
                self.drawings.push(Drawn::Highlight(pts))
            }
            Some(DrawAction::PlaceMarker(at, kind, needs_text)) => {
                if needs_text {
                    self.text_popup = Some(at);
                    self.text_popup_marker = Some(kind);
                } else {
                    self.drawings
                        .push(Drawn::Marker(at, kind, String::new()));
                }
            }
            Some(DrawAction::PlaceText(at)) => {
                self.text_popup = Some(at);
            }
            Some(DrawAction::PlaceIcon(at, glyph)) => {
                self.drawings.push(Drawn::Emoji(at, glyph))
            }
            Some(DrawAction::EraseAt(p, x_span, y_span)) => {
                // Remove the nearest drawing (distance normalized by span).
                let dist = |q: [f64; 2]| {
                    ((q[0] - p[0]) / x_span).powi(2) + ((q[1] - p[1]) / y_span).powi(2)
                };
                let mut best: Option<(usize, f64)> = None;
                for (i, d) in self.drawings.iter().enumerate() {
                    let pts: Vec<[f64; 2]> = match d {
                        Drawn::HLine(y) => vec![[p[0], *y]],
                        Drawn::VLine(x) => vec![[*x, p[1]]],
                        Drawn::Trend(a, b)
                        | Drawn::Rect(a, b)
                        | Drawn::Fib(a, b)
                        | Drawn::Measure(a, b) => vec![*a, *b],
                        Drawn::Pitchfork(pts, _) => pts.to_vec(),
                        Drawn::Ray(a, b)
                        | Drawn::InfoLine(a, b)
                        | Drawn::Extended(a, b)
                        | Drawn::TrendAngle(a, b)
                        | Drawn::Regression(a, b) => vec![*a, *b],
                        Drawn::HRay(at) | Drawn::Crossline(at) => vec![*at],
                        Drawn::ParallelChannel(pts) | Drawn::FlatTopBottom(pts) => pts.to_vec(),
                        Drawn::Disjoint(pts) => pts.to_vec(),
                        Drawn::FibExt(pts)
                        | Drawn::FibChannel(pts)
                        | Drawn::TrendFibTime(pts)
                        | Drawn::FibWedge(pts)
                        | Drawn::Pitchfan(pts) => pts.to_vec(),
                        Drawn::FibTimeZone(a, b)
                        | Drawn::SpeedFan(a, b)
                        | Drawn::FibCircles(a, b)
                        | Drawn::FibSpiral(a, b)
                        | Drawn::SpeedArcs(a, b)
                        | Drawn::GannBox(a, b)
                        | Drawn::GannSquareFixed(a, b)
                        | Drawn::GannSquare(a, b)
                        | Drawn::GannFan(a, b) => vec![*a, *b],
                        Drawn::Pattern(pts, _) => pts.clone(),
                        Drawn::Shape(pts, _) => pts.clone(),
                        Drawn::Highlight(pts) => pts.clone(),
                        Drawn::Marker(at, _, _) => vec![*at],
                        Drawn::Emoji(at, _) => vec![*at],
                        Drawn::MeasureMode(a, b, _) => vec![*a, *b],
                        Drawn::MultiMeasure(pts) => pts.clone(),
                        Drawn::LongPosition(pts)
                        | Drawn::ShortPosition(pts)
                        | Drawn::Sector(pts) => pts.to_vec(),
                        Drawn::PositionForecast(a, b)
                        | Drawn::BarsPattern(a, b)
                        | Drawn::GhostFeed(a, b)
                        | Drawn::FixedRangeVp(a, b)
                        | Drawn::PriceRange(a, b)
                        | Drawn::DateRange(a, b)
                        | Drawn::DatePriceRange(a, b) => vec![*a, *b],
                        Drawn::AnchoredVwap(a) | Drawn::AnchoredVp(a) => vec![*a],
                        Drawn::Brush(pts) => pts.clone(),
                        Drawn::TextNote(at, _) => vec![*at],
                        Drawn::Icon(at) => vec![*at],
                    };
                    if let Some(m) = pts.iter().map(|q| dist(*q)).fold(None, |acc: Option<f64>, v| {
                        Some(acc.map(|a| a.min(v)).unwrap_or(v))
                    }) {
                        if best.map(|(_, bd)| m < bd).unwrap_or(true) {
                            best = Some((i, m));
                        }
                    }
                }
                if let Some((i, d)) = best {
                    if d < 0.02 {
                        self.drawings.remove(i);
                        self.status = "Drawing erased".to_string();
                    }
                }
            }
            Some(DrawAction::MeasureClick(p)) => match self.pending_measure.take() {
                None => self.pending_measure = Some(p),
                Some(start) => self.drawings.push(Drawn::Measure(start, p)),
            },
            Some(DrawAction::MeasureDragStart(p)) => {
                self.pending_measure = Some(p);
                self.measure_dragging = true;
            }
            Some(DrawAction::MeasureDragEnd(p)) => {
                self.measure_dragging = false;
                if let Some(start) = self.pending_measure.take() {
                    if (p[0] - start[0]).abs() > 0.5 || (p[1] - start[1]).abs() > 0.0 {
                        self.drawings.push(Drawn::Measure(start, p));
                    }
                }
            }
            Some(DrawAction::ZoomTo(a, b)) => {
                self.zoom_bounds = Some((a, b));
            }
            Some(DrawAction::Click(p)) => {
                let multi: Option<usize> = match tool {
                    Tool::Pitchfork
                    | Tool::Schiff
                    | Tool::ModifiedSchiff
                    | Tool::InsidePitchfork
                    | Tool::ParallelChannel
                    | Tool::FlatTopBottom
                    | Tool::FibExt
                    | Tool::FibChannel
                    | Tool::TrendFibTime
                    | Tool::FibWedge
                    | Tool::Pitchfan
                    | Tool::LongPosition
                    | Tool::ShortPosition
                    | Tool::Sector => Some(3),
                    Tool::Disjoint => Some(4),
                    other => pattern_kind(other)
                        .map(|k| k.points_needed())
                        .or_else(|| shape_kind(other).map(|k| k.points_needed())),
                };
                if tool == Tool::AnchoredVwap {
                    self.drawings.push(Drawn::AnchoredVwap(p));
                } else if tool == Tool::AnchoredVp {
                    self.drawings.push(Drawn::AnchoredVp(p));
                } else if tool == Tool::HRay {
                    self.drawings.push(Drawn::HRay(p));
                } else if tool == Tool::Crossline {
                    self.drawings.push(Drawn::Crossline(p));
                } else if let Some(needed) = multi {
                    self.pending_points.push(p);
                    if self.pending_points.len() >= needed {
                        let pts = self.pending_points.clone();
                        let drawn = match tool {
                            Tool::ParallelChannel => {
                                Drawn::ParallelChannel([pts[0], pts[1], pts[2]])
                            }
                            Tool::FlatTopBottom => {
                                Drawn::FlatTopBottom([pts[0], pts[1], pts[2]])
                            }
                            Tool::FibExt => Drawn::FibExt([pts[0], pts[1], pts[2]]),
                            Tool::FibChannel => {
                                Drawn::FibChannel([pts[0], pts[1], pts[2]])
                            }
                            Tool::TrendFibTime => {
                                Drawn::TrendFibTime([pts[0], pts[1], pts[2]])
                            }
                            Tool::FibWedge => Drawn::FibWedge([pts[0], pts[1], pts[2]]),
                            Tool::Pitchfan => Drawn::Pitchfan([pts[0], pts[1], pts[2]]),
                            Tool::LongPosition => {
                                Drawn::LongPosition([pts[0], pts[1], pts[2]])
                            }
                            Tool::ShortPosition => {
                                Drawn::ShortPosition([pts[0], pts[1], pts[2]])
                            }
                            Tool::Sector => Drawn::Sector([pts[0], pts[1], pts[2]]),
                            Tool::Disjoint => {
                                Drawn::Disjoint([pts[0], pts[1], pts[2], pts[3]])
                            }
                            Tool::Schiff => Drawn::Pitchfork(
                                [pts[0], pts[1], pts[2]],
                                PitchforkKind::Schiff,
                            ),
                            Tool::ModifiedSchiff => Drawn::Pitchfork(
                                [pts[0], pts[1], pts[2]],
                                PitchforkKind::ModifiedSchiff,
                            ),
                            Tool::InsidePitchfork => Drawn::Pitchfork(
                                [pts[0], pts[1], pts[2]],
                                PitchforkKind::Inside,
                            ),
                            other => match pattern_kind(other) {
                                Some(kind) => Drawn::Pattern(pts.clone(), kind),
                                None => match shape_kind(other) {
                                    Some(kind) => Drawn::Shape(pts.clone(), kind),
                                    None => Drawn::Pitchfork(
                                        [pts[0], pts[1], pts[2]],
                                        PitchforkKind::Andrews,
                                    ),
                                },
                            },
                        };
                        self.drawings.push(drawn);
                        self.pending_points.clear();
                    }
                } else {
                    match self.pending {
                        None => self.pending = Some(p),
                        Some(start) => {
                            let drawn = match tool {
                                Tool::Ray => Drawn::Ray(start, p),
                                Tool::InfoLine => Drawn::InfoLine(start, p),
                                Tool::Extended => Drawn::Extended(start, p),
                                Tool::TrendAngle => Drawn::TrendAngle(start, p),
                                Tool::Rectangle => Drawn::Rect(start, p),
                                Tool::Fib => Drawn::Fib(start, p),
                                Tool::Measure => Drawn::Measure(start, p),
                                Tool::Regression => Drawn::Regression(start, p),
                                Tool::FibTimeZone => Drawn::FibTimeZone(start, p),
                                Tool::SpeedFan => Drawn::SpeedFan(start, p),
                                Tool::FibCircles => Drawn::FibCircles(start, p),
                                Tool::FibSpiral => Drawn::FibSpiral(start, p),
                                Tool::SpeedArcs => Drawn::SpeedArcs(start, p),
                                Tool::GannBox => Drawn::GannBox(start, p),
                                Tool::GannSquareFixed => Drawn::GannSquareFixed(start, p),
                                Tool::GannSquare => Drawn::GannSquare(start, p),
                                Tool::GannFan => Drawn::GannFan(start, p),
                                Tool::PositionForecast => {
                                    Drawn::PositionForecast(start, p)
                                }
                                Tool::BarsPattern => Drawn::BarsPattern(start, p),
                                Tool::GhostFeed => Drawn::GhostFeed(start, p),
                                Tool::FixedRangeVp => Drawn::FixedRangeVp(start, p),
                                Tool::PriceRange => Drawn::PriceRange(start, p),
                                Tool::DateRange => Drawn::DateRange(start, p),
                                Tool::DatePriceRange => {
                                    Drawn::DatePriceRange(start, p)
                                }
                                Tool::VolumeRange => {
                                    Drawn::MeasureMode(start, p, 1)
                                }
                                Tool::VolatilityMeasure => {
                                    Drawn::MeasureMode(start, p, 2)
                                }
                                _ => Drawn::Trend(start, p),
                            };
                            self.drawings.push(drawn);
                            self.pending = None;
                        }
                    }
                }
            }
            None => {}
        }
    }

    fn volume_chart(&mut self, ui: &mut egui::Ui) {
        let start = self.view_start();
        let reset = self.reset_view;
        let n_bars = self.bars.len();
        let up: Vec<Bar> = self
            .bars
            .iter()
            .enumerate()
            .filter(|(i, _)| *i >= start)
            .filter(|(_, b)| b.close >= b.open)
            .map(|(i, b)| Bar::new(i as f64, b.volume).width(0.8).fill(GREEN))
            .collect();
        let down: Vec<Bar> = self
            .bars
            .iter()
            .enumerate()
            .filter(|(i, _)| *i >= start)
            .filter(|(_, b)| b.close < b.open)
            .map(|(i, b)| Bar::new(i as f64, b.volume).width(0.8).fill(RED))
            .collect();
        if up.is_empty() && down.is_empty() {
            return;
        }
        ui.label("Volume");
        let complete_rect = egui::Rect::from_min_size(
            ui.available_rect_before_wrap().min,
            egui::vec2(ui.available_width(), 80.0),
        );
        let axis_drag = &mut self.axis_drag;
        let reset_x = (start as f64 - 1.0, n_bars as f64 + 0.5);
        let x_span_limits = (
            (n_bars as f64).min(5.0).max(1.0),
            n_bars as f64 * 2.0 + 20.0,
        );
        Plot::new("volume_plot")
            .height(self.sub_h)
            .allow_scroll(false)
            .allow_zoom(false)
            .allow_double_click_reset(false)
            .y_axis_position(egui_plot::HPlacement::Right)
            .link_axis("tse-time-axis", true, false)
            .link_cursor("tse-time-cursor", true, false)
            .show(ui, |plot_ui| {
            handle_chart_scaling(
                plot_ui,
                complete_rect,
                "volume_plot",
                axis_drag,
                reset_x,
                None,
                x_span_limits,
                (1e-9, f64::MAX / 4.0),
                reset,
            );
            fix_x_bounds(plot_ui, start, n_bars, reset);
            plot_ui.bar_chart(BarChart::new(up).name("Volume up"));
            plot_ui.bar_chart(BarChart::new(down).name("Volume down"));
        });
    }

    fn rsi_chart(&mut self, ui: &mut egui::Ui) {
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
        let start = self.view_start();
        let reset = self.reset_view;
        let n_bars = self.prices.len();
        let rsi_points: Vec<[f64; 2]> = rsi_points
            .into_iter()
            .filter(|p| p[0] >= start as f64)
            .collect();
        ui.label("RSI(14)");
        let complete_rect = egui::Rect::from_min_size(
            ui.available_rect_before_wrap().min,
            egui::vec2(ui.available_width(), 120.0),
        );
        let axis_drag = &mut self.axis_drag;
        let reset_x = (start as f64 - 1.0, n_bars as f64 + 0.5);
        let x_span_limits = (
            (n_bars as f64).min(5.0).max(1.0),
            n_bars as f64 * 2.0 + 20.0,
        );
        Plot::new("rsi_plot")
            .height(self.sub_h)
            .allow_scroll(false)
            .allow_zoom(false)
            .allow_double_click_reset(false)
            .y_axis_position(egui_plot::HPlacement::Right)
            .link_axis("tse-time-axis", true, false)
            .link_cursor("tse-time-cursor", true, false)
            .show(ui, |plot_ui| {
            handle_chart_scaling(
                plot_ui,
                complete_rect,
                "rsi_plot",
                axis_drag,
                reset_x,
                None,
                x_span_limits,
                (1e-9, f64::MAX / 4.0),
                reset,
            );
            fix_x_bounds(plot_ui, start, n_bars, reset);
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

    fn stoch_chart(&mut self, ui: &mut egui::Ui) {
        let highs = self.highs();
        let lows = self.lows();
        let (k, d) = stochastic_series(&highs, &lows, &self.prices, 14, 3);
        if k.is_empty() {
            return;
        }
        let start = self.view_start();
        let reset = self.reset_view;
        let n_bars = self.prices.len();
        ui.label("Stochastic (14, 3)");
        let complete_rect = egui::Rect::from_min_size(
            ui.available_rect_before_wrap().min,
            egui::vec2(ui.available_width(), 120.0),
        );
        let axis_drag = &mut self.axis_drag;
        let reset_x = (start as f64 - 1.0, n_bars as f64 + 0.5);
        let x_span_limits = (
            (n_bars as f64).min(5.0).max(1.0),
            n_bars as f64 * 2.0 + 20.0,
        );
        Plot::new("stoch_plot")
            .height(self.sub_h)
            .allow_scroll(false)
            .allow_zoom(false)
            .allow_double_click_reset(false)
            .y_axis_position(egui_plot::HPlacement::Right)
            .link_axis("tse-time-axis", true, false)
            .link_cursor("tse-time-cursor", true, false)
            .show(ui, |plot_ui| {
            handle_chart_scaling(
                plot_ui,
                complete_rect,
                "stoch_plot",
                axis_drag,
                reset_x,
                None,
                x_span_limits,
                (1e-9, f64::MAX / 4.0),
                reset,
            );
            fix_x_bounds(plot_ui, start, n_bars, reset);
            plot_ui.line(
                Line::new(series_points_from(&k, start))
                    .name("%K")
                    .color(egui::Color32::from_rgb(70, 140, 240)),
            );
            plot_ui.line(
                Line::new(series_points_from(&d, start))
                    .name("%D")
                    .color(egui::Color32::from_rgb(240, 170, 40)),
            );
            plot_ui.hline(HLine::new(80.0).color(egui::Color32::RED));
            plot_ui.hline(HLine::new(20.0).color(egui::Color32::GREEN));
        });
    }

    fn cci_chart(&mut self, ui: &mut egui::Ui) {
        let highs = self.highs();
        let lows = self.lows();
        let cci = cci_series(&highs, &lows, &self.prices, 20);
        let wr = williams_r_series(&highs, &lows, &self.prices, 14);
        if cci.is_empty() {
            return;
        }
        let start = self.view_start();
        let reset = self.reset_view;
        let n_bars = self.prices.len();
        ui.label("CCI (20) / Williams %R (14) — separate scales");
        let complete_rect = egui::Rect::from_min_size(
            ui.available_rect_before_wrap().min,
            egui::vec2(ui.available_width(), 120.0),
        );
        let axis_drag = &mut self.axis_drag;
        let reset_x = (start as f64 - 1.0, n_bars as f64 + 0.5);
        let x_span_limits = (
            (n_bars as f64).min(5.0).max(1.0),
            n_bars as f64 * 2.0 + 20.0,
        );
        Plot::new("cci_plot")
            .height(self.sub_h)
            .allow_scroll(false)
            .allow_zoom(false)
            .allow_double_click_reset(false)
            .y_axis_position(egui_plot::HPlacement::Right)
            .link_axis("tse-time-axis", true, false)
            .link_cursor("tse-time-cursor", true, false)
            .show(ui, |plot_ui| {
            handle_chart_scaling(
                plot_ui,
                complete_rect,
                "cci_plot",
                axis_drag,
                reset_x,
                None,
                x_span_limits,
                (1e-9, f64::MAX / 4.0),
                reset,
            );
            fix_x_bounds(plot_ui, start, n_bars, reset);
            plot_ui.line(
                Line::new(series_points_from(&cci, start))
                    .name("CCI")
                    .color(egui::Color32::from_rgb(240, 200, 90)),
            );
            plot_ui.line(
                Line::new(series_points_from(&wr, start))
                    .name("Williams %R")
                    .color(egui::Color32::from_rgb(120, 200, 230)),
            );
            plot_ui.hline(HLine::new(100.0).color(egui::Color32::RED));
            plot_ui.hline(HLine::new(0.0).color(egui::Color32::DARK_GRAY));
            plot_ui.hline(HLine::new(-100.0).color(egui::Color32::GREEN));
        });
    }

    fn macd_chart(&mut self, ui: &mut egui::Ui) {
        let (macd, signal, hist) = macd_series(&self.prices, 12, 26, 9);
        if macd.is_empty() {
            return;
        }
        let start = self.view_start();
        let reset = self.reset_view;
        let n_bars = self.prices.len();
        ui.label("MACD (12, 26, 9)");
        let complete_rect = egui::Rect::from_min_size(
            ui.available_rect_before_wrap().min,
            egui::vec2(ui.available_width(), 130.0),
        );
        let axis_drag = &mut self.axis_drag;
        let reset_x = (start as f64 - 1.0, n_bars as f64 + 0.5);
        let x_span_limits = (
            (n_bars as f64).min(5.0).max(1.0),
            n_bars as f64 * 2.0 + 20.0,
        );
        Plot::new("macd_plot")
            .height(self.sub_h)
            .allow_scroll(false)
            .allow_zoom(false)
            .allow_double_click_reset(false)
            .y_axis_position(egui_plot::HPlacement::Right)
            .link_axis("tse-time-axis", true, false)
            .link_cursor("tse-time-cursor", true, false)
            .show(ui, |plot_ui| {
            handle_chart_scaling(
                plot_ui,
                complete_rect,
                "macd_plot",
                axis_drag,
                reset_x,
                None,
                x_span_limits,
                (1e-9, f64::MAX / 4.0),
                reset,
            );
            fix_x_bounds(plot_ui, start, n_bars, reset);
            let pos: Vec<Bar> = hist
                .iter()
                .filter(|&&(i, v)| i >= start && v >= 0.0)
                .map(|&(i, v)| Bar::new(i as f64, v).width(0.8).fill(GREEN))
                .collect();
            let neg: Vec<Bar> = hist
                .iter()
                .filter(|&&(i, v)| i >= start && v < 0.0)
                .map(|&(i, v)| Bar::new(i as f64, v).width(0.8).fill(RED))
                .collect();
            plot_ui.bar_chart(BarChart::new(pos).name("Histogram +"));
            plot_ui.bar_chart(BarChart::new(neg).name("Histogram -"));
            plot_ui.line(
                Line::new(series_points_from(&macd, start))
                    .name("MACD")
                    .color(egui::Color32::from_rgb(70, 140, 240)),
            );
            plot_ui.line(
                Line::new(series_points_from(&signal, start))
                    .name("Signal")
                    .color(egui::Color32::from_rgb(240, 170, 40)),
            );
            plot_ui.hline(HLine::new(0.0).color(egui::Color32::DARK_GRAY));
        });
    }

    fn obv_chart(&mut self, ui: &mut egui::Ui) {
        let volumes = self.volumes();
        let obv = obv_series(&self.prices, &volumes);
        if obv.is_empty() {
            return;
        }
        let start = self.view_start();
        let reset = self.reset_view;
        let n_bars = self.prices.len();
        ui.label("OBV");
        let complete_rect = egui::Rect::from_min_size(
            ui.available_rect_before_wrap().min,
            egui::vec2(ui.available_width(), 110.0),
        );
        let axis_drag = &mut self.axis_drag;
        let reset_x = (start as f64 - 1.0, n_bars as f64 + 0.5);
        let x_span_limits = (
            (n_bars as f64).min(5.0).max(1.0),
            n_bars as f64 * 2.0 + 20.0,
        );
        Plot::new("obv_plot")
            .height(self.sub_h)
            .allow_scroll(false)
            .allow_zoom(false)
            .allow_double_click_reset(false)
            .y_axis_position(egui_plot::HPlacement::Right)
            .link_axis("tse-time-axis", true, false)
            .link_cursor("tse-time-cursor", true, false)
            .show(ui, |plot_ui| {
            handle_chart_scaling(
                plot_ui,
                complete_rect,
                "obv_plot",
                axis_drag,
                reset_x,
                None,
                x_span_limits,
                (1e-9, f64::MAX / 4.0),
                reset,
            );
            fix_x_bounds(plot_ui, start, n_bars, reset);
            plot_ui.line(
                Line::new(series_points_from(&obv, start))
                    .name("OBV")
                    .color(egui::Color32::from_rgb(150, 220, 160)),
            );
        });
    }

    fn atr_chart(&mut self, ui: &mut egui::Ui) {
        let highs = self.highs();
        let lows = self.lows();
        let atr = atr_series(&highs, &lows, &self.prices, 14);
        if atr.is_empty() {
            return;
        }
        let start = self.view_start();
        let reset = self.reset_view;
        let n_bars = self.prices.len();
        ui.label("ATR (14)");
        let complete_rect = egui::Rect::from_min_size(
            ui.available_rect_before_wrap().min,
            egui::vec2(ui.available_width(), 110.0),
        );
        let axis_drag = &mut self.axis_drag;
        let reset_x = (start as f64 - 1.0, n_bars as f64 + 0.5);
        let x_span_limits = (
            (n_bars as f64).min(5.0).max(1.0),
            n_bars as f64 * 2.0 + 20.0,
        );
        Plot::new("atr_plot")
            .height(self.sub_h)
            .allow_scroll(false)
            .allow_zoom(false)
            .allow_double_click_reset(false)
            .y_axis_position(egui_plot::HPlacement::Right)
            .link_axis("tse-time-axis", true, false)
            .link_cursor("tse-time-cursor", true, false)
            .show(ui, |plot_ui| {
            handle_chart_scaling(
                plot_ui,
                complete_rect,
                "atr_plot",
                axis_drag,
                reset_x,
                None,
                x_span_limits,
                (1e-9, f64::MAX / 4.0),
                reset,
            );
            fix_x_bounds(plot_ui, start, n_bars, reset);
            plot_ui.line(
                Line::new(series_points_from(&atr, start))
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
        self.range = None;
        self.reset_view = true;
        self.status = format!("Loading {}...", symbol);
        self.current_symbol = symbol.clone();
        self.drawings.clear();
        self.drawings_snapshot.clear();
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
                // Restore this symbol's saved drawings, re-anchored by date.
                if let Some(saved) = load_all_drawings().remove(&symbol) {
                    let dx = self
                        .dates
                        .iter()
                        .position(|d| d == &saved.anchor_date)
                        .map(|pos| pos as f64 - saved.anchor_index)
                        .unwrap_or(0.0);
                    self.drawings = saved.drawings;
                    shift_drawings(&mut self.drawings, dx);
                }
                self.drawings_snapshot =
                    serde_json::to_string(&self.drawings).unwrap_or_default();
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
                if self.alert_store.channel_new_symbol && !self.channel_symbols.is_empty() {
                    let old: std::collections::HashSet<&String> =
                        self.channel_symbols.iter().map(|(s, _)| s).collect();
                    for sym in map.keys() {
                        if !old.contains(sym) {
                            let when =
                                chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
                            self.alert_store
                                .log
                                .push(format!("[{when}] new channel symbol: {sym}"));
                            self.unacked_alerts += 1;
                        }
                    }
                    self.alert_store.save();
                }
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
            .with_inner_size([1400.0, 860.0])
            .with_title("TSE Telegram Mapper — TradingView-style Charts"),
        ..Default::default()
    };
    eframe::run_native(
        "tse-telegram-mapper",
        options,
        Box::new(|cc| {
            install_fonts(&cc.egui_ctx);
            install_tv_theme(&cc.egui_ctx);
            Ok(Box::new(AppState::default()))
        }),
    )
}

#[cfg(test)]
mod axis_scaling_tests {
    use super::*;

    #[test]
    fn zones_split_price_date_and_chart() {
        let plot = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(900.0, 300.0));
        let complete =
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(980.0, 330.0));
        assert_eq!(
            chart_zone(egui::pos2(950.0, 150.0), plot, complete),
            Some(ChartZone::PriceAxis)
        );
        assert_eq!(
            chart_zone(egui::pos2(450.0, 315.0), plot, complete),
            Some(ChartZone::DateAxis)
        );
        assert_eq!(
            chart_zone(egui::pos2(450.0, 150.0), plot, complete),
            Some(ChartZone::Chart)
        );
        assert_eq!(chart_zone(egui::pos2(1200.0, 150.0), plot, complete), None);
    }

    #[test]
    fn wheel_up_zooms_in_wheel_down_zooms_out() {
        assert!(wheel_factor(40.0) > 1.0);
        assert!(wheel_factor(-40.0) < 1.0);
        assert!((wheel_factor(0.0) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn price_scaling_changes_only_y_and_keeps_anchor() {
        let bounds = PlotBounds::from_min_max([0.0, 100.0], [200.0, 300.0]);
        let scaled = scale_bounds(
            bounds,
            ChartZone::PriceAxis,
            2.0,
            PlotPoint::new(50.0, 200.0),
            (5.0, 420.0),
            (1.0, 10_000.0),
        );
        assert_eq!(scaled.min()[0], 0.0);
        assert_eq!(scaled.max()[0], 200.0);
        assert!((scaled.max()[1] - scaled.min()[1] - 100.0).abs() < 1e-9);
        // Anchor price 200 stays at the same relative position (middle).
        assert!((scaled.min()[1] - 150.0).abs() < 1e-9);
        assert!((scaled.max()[1] - 250.0).abs() < 1e-9);
    }

    #[test]
    fn date_scaling_changes_only_x_and_clamps_span() {
        let bounds = PlotBounds::from_min_max([0.0, 100.0], [200.0, 300.0]);
        let scaled = scale_bounds(
            bounds,
            ChartZone::DateAxis,
            100.0,
            PlotPoint::new(200.0, 200.0),
            (5.0, 420.0),
            (1.0, 10_000.0),
        );
        assert_eq!(scaled.min()[1], 100.0);
        assert_eq!(scaled.max()[1], 300.0);
        // Span clamped to the 5-bar minimum, anchored at the right edge.
        assert!((scaled.max()[0] - scaled.min()[0] - 5.0).abs() < 1e-9);
        assert!((scaled.max()[0] - 200.0).abs() < 1e-9);
    }


    #[test]
    fn regression_and_pitchfork_math() {
        let bars: Vec<OhlcvBar> = (0..50)
            .map(|i| OhlcvBar {
                date: String::new(),
                open: 100.0 + i as f64,
                high: 101.0 + i as f64,
                low: 99.0 + i as f64,
                close: 100.0 + i as f64,
                volume: 0.0,
            })
            .collect();
        let (slope, intercept, sigma) = regression_fit(&bars, 0.0, 49.0).unwrap();
        assert!((slope - 1.0).abs() < 1e-9);
        assert!((intercept - 100.0).abs() < 1e-9);
        assert!(sigma < 1e-9);
        let bounds = egui_plot::PlotBounds::from_min_max([0.0, 0.0], [100.0, 200.0]);
        let lines = pitchfork_lines(
            [[0.0, 50.0], [10.0, 80.0], [10.0, 20.0]],
            PitchforkKind::Andrews,
            bounds,
        );
        assert_eq!(lines.len(), 3);
        // median ends at right bound, price stays 50 (midpoint price = 50)
        assert!((lines[0].1[1] - 50.0).abs() < 1e-9);
        let (p, q) = extend_segment([10.0, 10.0], [20.0, 20.0], bounds, true, true);
        assert_eq!(p, [0.0, 0.0]);
        assert_eq!(q[0], 100.0);
    }


    #[test]
    fn drawings_persist_roundtrip_and_shift() {
        let mut drawings = vec![
            Drawn::Trend([10.0, 100.0], [20.0, 120.0]),
            Drawn::Pitchfork(
                [[0.0, 50.0], [10.0, 80.0], [10.0, 20.0]],
                PitchforkKind::Schiff,
            ),
            Drawn::HLine(99.0),
        ];
        let text = serde_json::to_string(&drawings).unwrap();
        let back: Vec<Drawn> = serde_json::from_str(&text).unwrap();
        assert_eq!(back.len(), 3);
        shift_drawings(&mut drawings, -5.0);
        match &drawings[0] {
            Drawn::Trend(a, b) => {
                assert_eq!(a[0], 5.0);
                assert_eq!(b[0], 15.0);
            }
            _ => panic!("trend expected"),
        }
        match &drawings[2] {
            Drawn::HLine(y) => assert_eq!(*y, 99.0),
            _ => panic!("hline expected"),
        }
    }

    #[test]
    fn magnet_snaps_to_nearest_bar_ohlc() {
        let bars = vec![
            OhlcvBar { date: "d1".into(), open: 100.0, high: 110.0, low: 90.0, close: 105.0, volume: 1.0 },
            OhlcvBar { date: "d2".into(), open: 105.0, high: 120.0, low: 95.0, close: 115.0, volume: 1.0 },
        ];
        assert_eq!(snap_point(&bars, [0.4, 108.0], true), [0.0, 110.0]);
        assert_eq!(snap_point(&bars, [1.6, 96.0], true), [1.0, 95.0]);
        assert_eq!(snap_point(&bars, [0.4, 108.0], false), [0.4, 108.0]);
    }
}
