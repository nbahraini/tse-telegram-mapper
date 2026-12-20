//! Signal alerts: user-defined conditions on watched symbols, evaluated
//! against periodic market snapshots. Alerts fire on *crossing* the
//! condition (not while it merely holds) and re-arm automatically once
//! the metric moves back to the other side.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AlertKind {
    PriceAbove,
    PriceBelow,
    RsiAbove,
    RsiBelow,
    PriceCrossSma20Up,
    PriceCrossSma20Down,
    VolumeSpike,
    DailyMoveAbs,
}

impl AlertKind {
    pub fn label(&self) -> &'static str {
        match self {
            AlertKind::PriceAbove => "Price crosses above",
            AlertKind::PriceBelow => "Price crosses below",
            AlertKind::RsiAbove => "RSI(14) crosses above",
            AlertKind::RsiBelow => "RSI(14) crosses below",
            AlertKind::PriceCrossSma20Up => "Price crosses up through SMA20",
            AlertKind::PriceCrossSma20Down => "Price crosses down through SMA20",
            AlertKind::VolumeSpike => "Volume > x average (20d)",
            AlertKind::DailyMoveAbs => "Daily move |%| above",
        }
    }

    pub fn needs_threshold(&self) -> bool {
        !matches!(
            self,
            AlertKind::PriceCrossSma20Up | AlertKind::PriceCrossSma20Down
        )
    }

    pub const ALL: [AlertKind; 8] = [
        AlertKind::PriceAbove,
        AlertKind::PriceBelow,
        AlertKind::RsiAbove,
        AlertKind::RsiBelow,
        AlertKind::PriceCrossSma20Up,
        AlertKind::PriceCrossSma20Down,
        AlertKind::VolumeSpike,
        AlertKind::DailyMoveAbs,
    ];
}

/// One market snapshot for a watched symbol, built from TSETMC data.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub symbol: String,
    pub last_price: Option<f64>,
    pub rsi: Option<f64>,
    pub sma20: Option<f64>,
    pub volume_ratio: Option<f64>,
    pub daily_change_pct: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Alert {
    pub id: u64,
    pub symbol: String,
    pub kind: AlertKind,
    pub threshold: f64,
    pub enabled: bool,
    /// Last metric value seen (for crossing detection).
    #[serde(default)]
    pub prev_metric: Option<f64>,
    /// False after firing until the metric returns to the other side.
    #[serde(default = "default_true")]
    pub armed: bool,
    #[serde(default)]
    pub last_triggered: Option<String>,
    /// Optional bot action when this alert fires: creates an order
    /// ticket for manual confirmation (never auto-submits).
    #[serde(default)]
    pub action_side: Option<String>,
    #[serde(default)]
    pub action_qty: u64,
}

fn default_true() -> bool {
    true
}

impl Alert {
    pub fn new(id: u64, symbol: String, kind: AlertKind, threshold: f64) -> Self {
        Self {
            id,
            symbol,
            kind,
            threshold,
            enabled: true,
            prev_metric: None,
            armed: true,
            last_triggered: None,
            action_side: None,
            action_qty: 0,
        }
    }

    pub fn describe(&self) -> String {
        if self.kind.needs_threshold() {
            format!("{} {} {}", self.symbol, self.kind.label(), fmt(self.threshold))
        } else {
            format!("{} {}", self.symbol, self.kind.label())
        }
    }

    /// The metric this alert watches, plus the level it must cross.
    /// For SMA crosses the metric is (price - SMA20) and the level is 0.
    fn metric_and_level(&self, snap: &Snapshot) -> Option<(f64, f64)> {
        match self.kind {
            AlertKind::PriceAbove | AlertKind::PriceBelow => {
                snap.last_price.map(|v| (v, self.threshold))
            }
            AlertKind::RsiAbove | AlertKind::RsiBelow => {
                snap.rsi.map(|v| (v, self.threshold))
            }
            AlertKind::PriceCrossSma20Up | AlertKind::PriceCrossSma20Down => {
                match (snap.last_price, snap.sma20) {
                    (Some(p), Some(s)) => Some((p - s, 0.0)),
                    _ => None,
                }
            }
            AlertKind::VolumeSpike => snap.volume_ratio.map(|v| (v, self.threshold)),
            AlertKind::DailyMoveAbs => {
                snap.daily_change_pct.map(|v| (v.abs(), self.threshold))
            }
        }
    }

    fn is_above_kind(&self) -> bool {
        matches!(
            self.kind,
            AlertKind::PriceAbove
                | AlertKind::RsiAbove
                | AlertKind::PriceCrossSma20Up
                | AlertKind::VolumeSpike
                | AlertKind::DailyMoveAbs
        )
    }

    /// Evaluate against a snapshot. Returns a message when the alert fires.
    /// First observation never fires (it only sets the baseline), so adding
    /// an alert whose condition already holds does not spam immediately;
    /// it fires on the next genuine crossing after re-arming.
    pub fn evaluate(&mut self, snap: &Snapshot) -> Option<String> {
        if !self.enabled || snap.symbol != self.symbol {
            return None;
        }
        let (metric, level) = self.metric_and_level(snap)?;
        let above = self.is_above_kind();
        let condition_holds = if above { metric > level } else { metric < level };
        let prev = self.prev_metric.replace(metric);

        if !condition_holds {
            self.armed = true;
            return None;
        }
        // Condition holds: fire only on a fresh crossing while armed.
        let crossed = match prev {
            Some(p) => {
                if above {
                    p <= level
                } else {
                    p >= level
                }
            }
            None => false,
        };
        if crossed && self.armed {
            self.armed = false;
            let when = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
            self.last_triggered = Some(when.clone());
            return Some(format!(
                "[{when}] {} — value {}",
                self.describe(),
                fmt(metric_display(self.kind, snap, metric))
            ));
        }
        None
    }
}

fn metric_display(kind: AlertKind, snap: &Snapshot, metric: f64) -> f64 {
    // For SMA crosses show the price, not the difference.
    if matches!(
        kind,
        AlertKind::PriceCrossSma20Up | AlertKind::PriceCrossSma20Down
    ) {
        snap.last_price.unwrap_or(metric)
    } else {
        metric
    }
}

pub fn fmt(v: f64) -> String {
    if v.abs() >= 1000.0 {
        let s = format!("{:.0}", v);
        let mut out = String::new();
        for (i, c) in s.chars().enumerate() {
            if i > 0 && (s.len() - i) % 3 == 0 && c.is_ascii_digit() {
                out.push(',');
            }
            out.push(c);
        }
        out
    } else {
        format!("{:.2}", v)
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct AlertStore {
    pub alerts: Vec<Alert>,
    #[serde(default)]
    pub log: Vec<String>,
    #[serde(default)]
    pub channel_new_symbol: bool,
    #[serde(default)]
    pub next_id: u64,
}

pub fn store_path() -> PathBuf {
    if let Ok(p) = std::env::var("TSE_ALERTS_FILE") {
        return PathBuf::from(p);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            return dir.join("alerts.json");
        }
    }
    PathBuf::from("alerts.json")
}

impl AlertStore {
    pub fn load() -> Self {
        let path = store_path();
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let path = store_path();
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, s);
        }
    }

    pub fn add(&mut self, symbol: String, kind: AlertKind, threshold: f64) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.alerts.push(Alert::new(id, symbol, kind, threshold));
        id
    }

    pub fn watched_symbols(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for a in &self.alerts {
            if a.enabled && !out.contains(&a.symbol) {
                out.push(a.symbol.clone());
            }
        }
        out
    }

    /// Evaluate all alerts against one snapshot; returns fired messages
    /// (also appended to the log).
    pub fn evaluate(&mut self, snap: &Snapshot) -> Vec<String> {
        self.evaluate_detailed(snap)
            .into_iter()
            .map(|(_, msg)| msg)
            .collect()
    }

    pub fn evaluate_detailed(&mut self, snap: &Snapshot) -> Vec<(Alert, String)> {
        let mut fired: Vec<(Alert, String)> = Vec::new();
        for alert in &mut self.alerts {
            if let Some(msg) = alert.evaluate(snap) {
                fired.push((alert.clone(), msg));
            }
        }
        let fired_msgs: Vec<String> = fired.iter().map(|(_, m)| m.clone()).collect();
        for msg in &fired_msgs {
            self.log.push(msg.clone());
        }
        if self.log.len() > 200 {
            let excess = self.log.len() - 200;
            self.log.drain(..excess);
        }
        fired
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(price: f64, rsi: f64) -> Snapshot {
        Snapshot {
            symbol: "TEST".into(),
            last_price: Some(price),
            rsi: Some(rsi),
            sma20: Some(100.0),
            volume_ratio: Some(1.0),
            daily_change_pct: Some(0.5),
        }
    }

    #[test]
    fn price_above_fires_on_crossing_only_and_rearms() {
        let mut a = Alert::new(1, "TEST".into(), AlertKind::PriceAbove, 110.0);
        assert!(a.evaluate(&snap(100.0, 50.0)).is_none());
        assert!(a.evaluate(&snap(115.0, 50.0)).is_some()); // cross up: fire
        assert!(a.evaluate(&snap(120.0, 50.0)).is_none()); // still above: silent
        assert!(a.evaluate(&snap(105.0, 50.0)).is_none()); // back below: re-arm
        assert!(a.evaluate(&snap(111.0, 50.0)).is_some()); // cross again: fire
    }

    #[test]
    fn first_observation_never_fires() {
        let mut a = Alert::new(1, "TEST".into(), AlertKind::RsiBelow, 30.0);
        assert!(a.evaluate(&snap(100.0, 20.0)).is_none());
        assert!(a.evaluate(&snap(100.0, 25.0)).is_none());
        assert!(a.evaluate(&snap(100.0, 40.0)).is_none());
        assert!(a.evaluate(&snap(100.0, 28.0)).is_some());
    }

    #[test]
    fn sma_cross_up() {
        let mut a = Alert::new(1, "TEST".into(), AlertKind::PriceCrossSma20Up, 0.0);
        assert!(a.evaluate(&snap(95.0, 50.0)).is_none());
        assert!(a.evaluate(&snap(105.0, 50.0)).is_some());
    }

    #[test]
    fn store_roundtrip_and_watchlist() {
        let mut store = AlertStore::default();
        store.add("AAA".into(), AlertKind::PriceAbove, 10.0);
        store.add("AAA".into(), AlertKind::RsiAbove, 70.0);
        store.add("BBB".into(), AlertKind::VolumeSpike, 3.0);
        assert_eq!(store.watched_symbols(), vec!["AAA".to_string(), "BBB".to_string()]);
        let json = serde_json::to_string(&store).unwrap();
        let back: AlertStore = serde_json::from_str(&json).unwrap();
        assert_eq!(back.alerts.len(), 3);
        assert_eq!(back.next_id, 3);
    }
}
