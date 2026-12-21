//! External trading-bot plugin for TSE Telegram Mapper.
//!
//! Separate process speaking JSON-lines on stdin/stdout (see
//! bot_protocol.rs). Modes: paper (default, simulated), mofid_dry
//! (build real EasyTrader payloads, never submit), mofid_live (real
//! orders; every submission also needs confirm_live=true from the app
//! after the user's explicit confirmation).
//!
//! The EasyTrader session token is supplied by the user from their own
//! login, held in memory only, never persisted or logged. The MTS HTTP
//! endpoints/payload shape follow the MIT-licensed autotrade-mofid
//! project (github.com/hosseiin1993/AutoTrade-MofidBroker), which
//! documented them from EasyTrader web traffic. This is unofficial:
//! Mofid can change the API at any time, and automated access outside
//! the licensed algorithmic framework is monitored by SEO.

#[path = "../bot_protocol.rs"]
mod bot_protocol;

use bot_protocol::{BotEnvelope, BotMode, BotRequest, BotResponse};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const API_BASE: &str = "https://api-mts.orbis.easytrader.ir";
const MIN_NOTIONAL_RIAL: f64 = 5_000_000.0;
const SUBMIT_INTERVAL: Duration = Duration::from_millis(400); // above SEO 300ms rule
const BUY_COMMISSION: f64 = 0.003712;
const SELL_COMMISSION: f64 = 0.0088;

// ---------------- paper ledger ----------------

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PaperOrder {
    id: u64,
    symbol: String,
    side: String,
    quantity: u64,
    price_rial: f64,
    status: String,
    when: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PaperLedger {
    cash_rial: f64,
    positions: HashMap<String, i64>,
    orders: Vec<PaperOrder>,
    next_id: u64,
}

impl Default for PaperLedger {
    fn default() -> Self {
        Self {
            cash_rial: 1_000_000_000.0, // 100M Toman paper account
            positions: HashMap::new(),
            orders: Vec::new(),
            next_id: 0,
        }
    }
}

fn paper_path() -> PathBuf {
    if let Ok(p) = std::env::var("TSE_PAPER_FILE") {
        return PathBuf::from(p);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            return dir.join("paper-portfolio.json");
        }
    }
    PathBuf::from("paper-portfolio.json")
}

impl PaperLedger {
    fn load() -> Self {
        std::fs::read_to_string(paper_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }
    fn save(&self) {
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(paper_path(), s);
        }
    }
}

// ---------------- plugin state ----------------

struct Plugin {
    mode: BotMode,
    token: Option<String>,
    max_notional_rial: f64,
    killed: bool,
    last_submit: Option<Instant>,
    paper: PaperLedger,
    symbols_cache: Option<Vec<serde_json::Value>>,
    client: reqwest::Client,
}

impl Plugin {
    fn new() -> Self {
        Self {
            mode: BotMode::Paper,
            token: None,
            max_notional_rial: 500_000_000.0, // 50M Toman per order cap
            killed: false,
            last_submit: None,
            paper: PaperLedger::load(),
            symbols_cache: None,
            client: reqwest::Client::new(),
        }
    }

    fn status(&self) -> serde_json::Value {
        serde_json::json!({
            "mode": self.mode,
            "token_set": self.token.is_some(),
            "killed": self.killed,
            "max_notional_rial": self.max_notional_rial,
            "paper_cash_rial": self.paper.cash_rial,
            "paper_positions": self.paper.positions,
            "paper_orders": self.paper.orders.len(),
        })
    }

    async fn mofid_request(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> Result<serde_json::Value, String> {
        let token = self
            .token
            .as_deref()
            .ok_or("no EasyTrader session token set (Bot panel -> paste token)")?;
        let mut req = self
            .client
            .request(method, format!("{API_BASE}{path}"))
            .header("authorization", format!("Bearer {token}"))
            .header("accept", "application/json, text/plain, */*")
            .header("accept-language", "fa")
            .header("origin", "https://d.easytrader.ir")
            .header("referer", "https://d.easytrader.ir/")
            .timeout(Duration::from_secs(15));
        if let Some(b) = body {
            req = req.json(&b);
        }
        let resp = req.send().await.map_err(|e| format!("request failed: {e}"))?;
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        if status.as_u16() == 401 {
            return Err("401 Unauthorized — session token expired, log in again and paste a fresh token".into());
        }
        if !status.is_success() {
            let snippet: String = text.chars().take(150).collect();
            return Err(format!("HTTP {status}: {snippet}"));
        }
        serde_json::from_str(&text).map_err(|e| format!("non-JSON response: {e}"))
    }

    async fn resolve_symbol(
        &mut self,
        symbol: &str,
    ) -> Result<(String, String, f64, f64), String> {
        // (isin, symbol_name, buy_commission, sell_commission)
        if self.symbols_cache.is_none() {
            let data = self
                .mofid_request(
                    reqwest::Method::POST,
                    "/symbols/api/symbols/all",
                    Some(serde_json::json!({"hash": "null"})),
                )
                .await?;
            let symbols = data
                .get("symbols")
                .and_then(|v| v.as_array())
                .cloned()
                .ok_or("symbols/all response has no 'symbols' list")?;
            self.symbols_cache = Some(symbols);
        }
        let target = normalize_symbol(symbol);
        let found = self
            .symbols_cache
            .as_ref()
            .unwrap()
            .iter()
            .find(|s| {
                s.get("symbolName")
                    .and_then(|v| v.as_str())
                    .map(normalize_symbol)
                    .as_deref()
                    == Some(&target)
                    || s.get("title")
                        .and_then(|v| v.as_str())
                        .map(normalize_symbol)
                        .as_deref()
                        == Some(&target)
            })
            .cloned()
            .ok_or_else(|| format!("symbol {symbol:?} not found in EasyTrader symbol list"))?;
        let isin = found
            .get("symbolIsin")
            .and_then(|v| v.as_str())
            .ok_or("symbol has no ISIN")?
            .to_string();
        let name = found
            .get("symbolName")
            .and_then(|v| v.as_str())
            .unwrap_or(symbol.trim())
            .to_string();
        // Commission ratios from market data; fall back to defaults.
        let (mut buy_c, mut sell_c) = (BUY_COMMISSION, SELL_COMMISSION);
        if let Ok(md) = self
            .mofid_request(
                reqwest::Method::POST,
                "/symbols/api/marketdata/v2",
                Some(serde_json::json!([isin])),
            )
            .await
        {
            if let Some(row) = md.as_array().and_then(|rows| {
                rows.iter()
                    .find(|r| r.get("symbolIsin").and_then(|v| v.as_str()) == Some(&isin))
            }) {
                if let Some(v) = row.get("buyRatio").and_then(|v| v.as_f64()) {
                    buy_c = v;
                }
                if let Some(v) = row
                    .get("sellRatio")
                    .or_else(|| row.get("sellCommission"))
                    .and_then(|v| v.as_f64())
                {
                    sell_c = v;
                }
            }
        }
        Ok((isin, name, buy_c, sell_c))
    }

    fn build_payload(
        side: &str,
        isin: &str,
        symbol_name: &str,
        quantity: u64,
        price_rial: f64,
        commission: f64,
    ) -> serde_json::Value {
        let price = price_rial.round() as i64;
        let total = if side == "buy" {
            (price as f64 * quantity as f64 * (1.0 + commission)).round() as i64
        } else {
            (price as f64 * quantity as f64 * (1.0 - commission)).round() as i64
        };
        serde_json::json!({
            "order": {
                "price": price,
                "quantity": quantity,
                "side": if side == "buy" { 0 } else { 1 },
                "validityType": 0,
                "createDateTime": create_datetime_tehran(),
                "commission": commission,
                "symbolIsin": isin,
                "symbolName": symbol_name,
                "orderModelType": 1,
                "totalValue": total,
                "orderFrom": 34
            }
        })
    }

    async fn place_order(
        &mut self,
        symbol: String,
        side: String,
        quantity: u64,
        price_rial: f64,
        dry_run: bool,
        confirm_live: bool,
    ) -> Result<serde_json::Value, String> {
        if self.killed {
            return Err("kill switch is ON — order placement blocked".into());
        }
        if side != "buy" && side != "sell" {
            return Err(format!("side must be buy or sell, got {side:?}"));
        }
        if quantity == 0 || price_rial <= 0.0 {
            return Err("quantity and price must be positive".into());
        }
        let notional = quantity as f64 * price_rial;
        if notional < MIN_NOTIONAL_RIAL {
            return Err(format!(
                "order value {notional:.0} Rial is below the 5,000,000 Rial minimum"
            ));
        }
        if notional > self.max_notional_rial {
            return Err(format!(
                "order value {notional:.0} Rial exceeds your per-order cap {:.0} Rial",
                self.max_notional_rial
            ));
        }

        match self.mode {
            BotMode::Paper => {
                let commission_rate = if side == "buy" {
                    BUY_COMMISSION
                } else {
                    SELL_COMMISSION
                };
                let total = if side == "buy" {
                    notional * (1.0 + commission_rate)
                } else {
                    notional * (1.0 - commission_rate)
                };
                if side == "sell" {
                    let held = self.paper.positions.get(&symbol).copied().unwrap_or(0);
                    if held < quantity as i64 {
                        return Err(format!(
                            "paper account: cannot sell {quantity} x {symbol}, you hold {held} (no short selling on TSE)"
                        ));
                    }
                }
                if side == "buy" && total > self.paper.cash_rial {
                    return Err(format!(
                        "paper account: need {total:.0} Rial, cash is {:.0}",
                        self.paper.cash_rial
                    ));
                }
                self.paper.next_id += 1;
                let id = self.paper.next_id;
                if side == "buy" {
                    self.paper.cash_rial -= total;
                    *self.paper.positions.entry(symbol.clone()).or_insert(0) +=
                        quantity as i64;
                } else {
                    self.paper.cash_rial += total;
                    *self.paper.positions.entry(symbol.clone()).or_insert(0) -=
                        quantity as i64;
                }
                let when = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
                self.paper.orders.push(PaperOrder {
                    id,
                    symbol: symbol.clone(),
                    side: side.clone(),
                    quantity,
                    price_rial,
                    status: "filled (paper)".into(),
                    when,
                });
                self.paper.save();
                Ok(serde_json::json!({
                    "paper": true, "order_id": id, "symbol": symbol, "side": side,
                    "quantity": quantity, "price_rial": price_rial,
                    "total_rial": total, "cash_rial": self.paper.cash_rial,
                    "status": "filled (paper)"
                }))
            }
            BotMode::MofidDry | BotMode::MofidLive => {
                let live = self.mode == BotMode::MofidLive && !dry_run;
                if live && !confirm_live {
                    return Err(
                        "live submission requires confirm_live=true (explicit user confirmation)"
                            .into(),
                    );
                }
                let (isin, name, buy_c, sell_c) = self.resolve_symbol(&symbol).await?;
                let commission = if side == "buy" { buy_c } else { sell_c };
                let payload =
                    Self::build_payload(&side, &isin, &name, quantity, price_rial, commission);
                if !live {
                    return Ok(serde_json::json!({
                        "dry_run": true, "symbol": name, "isin": isin,
                        "payload": payload,
                        "note": "payload built and symbol resolved; nothing submitted"
                    }));
                }
                if let Some(last) = self.last_submit {
                    let gap = last.elapsed();
                    if gap < SUBMIT_INTERVAL {
                        tokio::time::sleep(SUBMIT_INTERVAL - gap).await;
                    }
                }
                self.last_submit = Some(Instant::now());
                let resp = match self
                    .mofid_request(
                        reqwest::Method::POST,
                        "/core/api/v2/order",
                        Some(payload),
                    )
                    .await
                {
                    Ok(r) => r,
                    Err(e) => {
                        // A timeout/connection error is ambiguous: the order
                        // may have reached the broker. Check the order list
                        // for a matching open order before reporting, so the
                        // user does not retry into a duplicate.
                        let mut note = String::from(
                            "DO NOT retry blindly — press List orders and check first.",
                        );
                        if let Ok(list) = self
                            .mofid_request(reqwest::Method::GET, "/core/api/order", None)
                            .await
                        {
                            if let Some(orders) =
                                list.get("orders").and_then(|v| v.as_array())
                            {
                                let side_code = if side == "buy" { 0 } else { 1 };
                                let matches: Vec<String> = orders
                                    .iter()
                                    .map(|item| item.get("order").unwrap_or(item))
                                    .filter(|o: &&serde_json::Value| {
                                        o.get("symbolIsin").and_then(|v| v.as_str())
                                            == Some(&isin)
                                            && o.get("side").and_then(|v| v.as_i64())
                                                == Some(side_code)
                                            && o.get("quantity").and_then(|v| v.as_u64())
                                                == Some(quantity)
                                    })
                                    .filter_map(|o| {
                                        o.get("id").map(|id| id.to_string())
                                    })
                                    .collect();
                                if !matches.is_empty() {
                                    note = format!(
                                        "possible matching order(s) already on the book: id {} — check List orders before any retry.",
                                        matches.join(", ")
                                    );
                                }
                            }
                        }
                        return Err(format!("live submit failed: {e}. {note}"));
                    }
                };
                Ok(serde_json::json!({
                    "live": true, "symbol": name, "isin": isin, "broker_response": resp
                }))
            }
        }
    }

    async fn handle(&mut self, req: BotRequest) -> Result<serde_json::Value, String> {
        match req {
            BotRequest::Hello => Ok(serde_json::json!({
                "plugin": "tse-bot-plugin",
                "version": env!("CARGO_PKG_VERSION"),
                "modes": ["paper", "mofid_dry", "mofid_live"],
                "status": self.status(),
            })),
            BotRequest::Status => Ok(self.status()),
            BotRequest::SetMode { mode } => {
                self.mode = mode;
                Ok(self.status())
            }
            BotRequest::SetToken { token } => {
                let token = token.trim().trim_start_matches("Bearer ").trim().to_string();
                if token.len() < 64 {
                    return Err("token looks too short — paste the full EasyTrader session token".into());
                }
                self.token = Some(token);
                self.symbols_cache = None;
                Ok(serde_json::json!({"token_set": true}))
            }
            BotRequest::SetLimits { max_notional_rial } => {
                if max_notional_rial < MIN_NOTIONAL_RIAL {
                    return Err("cap must be at least the 5,000,000 Rial minimum order".into());
                }
                self.max_notional_rial = max_notional_rial;
                Ok(self.status())
            }
            BotRequest::PlaceOrder {
                symbol,
                side,
                quantity,
                price_rial,
                dry_run,
                confirm_live,
            } => {
                self.place_order(symbol, side, quantity, price_rial, dry_run, confirm_live)
                    .await
            }
            BotRequest::ListOrders => match self.mode {
                BotMode::Paper => Ok(serde_json::json!({
                    "paper": true,
                    "orders": serde_json::to_value(&self.paper.orders).unwrap_or_default(),
                    "cash_rial": self.paper.cash_rial,
                    "positions": self.paper.positions,
                })),
                _ => {
                    let data = self
                        .mofid_request(reqwest::Method::GET, "/core/api/order", None)
                        .await?;
                    Ok(data)
                }
            },
            BotRequest::CancelOrder {
                order_id,
                confirm_live,
            } => match self.mode {
                BotMode::Paper => Err("paper orders fill immediately; nothing to cancel".into()),
                BotMode::MofidDry => Ok(serde_json::json!({
                    "dry_run": true, "would_cancel": order_id
                })),
                BotMode::MofidLive => {
                    if !confirm_live {
                        return Err("live cancel requires confirm_live=true".into());
                    }
                    let resp = self
                        .mofid_request(
                            reqwest::Method::DELETE,
                            "/core/api/v2/delete-order",
                            Some(serde_json::json!({"orderId": order_id, "orderFrom": 34})),
                        )
                        .await?;
                    Ok(serde_json::json!({"live": true, "broker_response": resp}))
                }
            },
            BotRequest::Kill { enabled } => {
                self.killed = enabled;
                Ok(self.status())
            }
            BotRequest::Shutdown => Ok(serde_json::json!({"bye": true})),
        }
    }
}

/// Normalize Persian/Arabic letter variants so symbol matching does not
/// fail on ي/ی, ك/ک, ة/ه, ZWNJ or spacing differences.
fn normalize_symbol(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(c, '\u{200c}' | '\u{200d}' | ' ' | '\t'))
        .map(|c| match c {
            '\u{064a}' => '\u{06cc}', // ي -> ی
            '\u{0643}' => '\u{06a9}', // ك -> ک
            '\u{0629}' => '\u{0647}', // ة -> ه
            '\u{0624}' => '\u{0648}', // ؤ -> و
            '\u{0625}' | '\u{0623}' => '\u{0627}', // إ/أ -> ا
            other => other,
        })
        .collect()
}

/// EasyTrader createDateTime format (en-US, Tehran time): "MM/DD/YYYY, h:mm:ss AM"
fn create_datetime_tehran() -> String {
    let now = chrono::Utc::now() + chrono::Duration::minutes(210);
    now.format("%m/%d/%Y, %-I:%M:%S %p").to_string()
}

fn main() {
    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    let mut plugin = Plugin::new();
    for line in stdin.lock().lines() {
        let line = match line {
            Ok(l) if !l.trim().is_empty() => l,
            _ => continue,
        };
        let env: BotEnvelope = match serde_json::from_str(&line) {
            Ok(e) => e,
            Err(e) => {
                let resp = BotResponse::err(0, format!("bad request: {e}"));
                let _ = writeln!(stdout, "{}", serde_json::to_string(&resp).unwrap());
                let _ = stdout.flush();
                continue;
            }
        };
        let shutdown = matches!(env.request, BotRequest::Shutdown);
        let resp = match rt.block_on(plugin.handle(env.request)) {
            Ok(result) => BotResponse::ok(env.id, result),
            Err(e) => BotResponse::err(env.id, e),
        };
        let _ = writeln!(stdout, "{}", serde_json::to_string(&resp).unwrap());
        let _ = stdout.flush();
        if shutdown {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::normalize_symbol;

    #[test]
    fn normalizes_arabic_variants() {
        assert_eq!(normalize_symbol("فولاد"), normalize_symbol("فولاد"));
        assert_eq!(normalize_symbol("\u{0643}گل"), normalize_symbol("کگل"));
        assert_eq!(normalize_symbol("خودرو\u{200c}"), normalize_symbol("خودرو"));
    }
}
