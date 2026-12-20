//! JSON-lines protocol between the app and the external bot plugin
//! (`tse-bot-plugin`). One request object per line on stdin, one response
//! object per line on stdout. The plugin is a separate process so broker
//! credentials/session tokens and order execution stay isolated from the
//! charting app; the token is held in plugin memory only, never persisted
//! or logged.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BotMode {
    /// Simulated fills, local ledger. Default.
    Paper,
    /// Resolve symbols and build real Mofid payloads, never submit.
    MofidDry,
    /// Real order submission (each order also needs confirm_live=true).
    MofidLive,
}

impl BotMode {
    pub fn label(&self) -> &'static str {
        match self {
            BotMode::Paper => "Paper (simulated)",
            BotMode::MofidDry => "Mofid dry-run (no submit)",
            BotMode::MofidLive => "Mofid LIVE (real money)",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum BotRequest {
    Hello,
    Status,
    SetMode {
        mode: BotMode,
    },
    /// Session token from the user's own EasyTrader login. Memory only.
    SetToken {
        token: String,
    },
    SetLimits {
        max_notional_rial: f64,
    },
    PlaceOrder {
        symbol: String,
        side: String, // "buy" | "sell"
        quantity: u64,
        price_rial: f64,
        #[serde(default)]
        dry_run: bool,
        /// Must be true for a live submission; the app sets it only after
        /// the user's explicit confirmation click.
        #[serde(default)]
        confirm_live: bool,
    },
    ListOrders,
    CancelOrder {
        order_id: String,
        #[serde(default)]
        confirm_live: bool,
    },
    /// Kill switch: blocks all order placement until released.
    Kill {
        enabled: bool,
    },
    Shutdown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BotEnvelope {
    pub id: u64,
    #[serde(flatten)]
    pub request: BotRequest,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BotResponse {
    pub id: u64,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl BotResponse {
    pub fn ok(id: u64, result: serde_json::Value) -> Self {
        Self {
            id,
            ok: true,
            result: Some(result),
            error: None,
        }
    }
    pub fn err(id: u64, error: impl Into<String>) -> Self {
        Self {
            id,
            ok: false,
            result: None,
            error: Some(error.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_roundtrip() {
        let line = r#"{"id":7,"cmd":"place_order","symbol":"فولاد","side":"buy","quantity":100,"price_rial":54370,"dry_run":true}"#;
        let env: BotEnvelope = serde_json::from_str(line).unwrap();
        assert_eq!(env.id, 7);
        match env.request {
            BotRequest::PlaceOrder {
                quantity,
                dry_run,
                confirm_live,
                ..
            } => {
                assert_eq!(quantity, 100);
                assert!(dry_run);
                assert!(!confirm_live);
            }
            _ => panic!("wrong request"),
        }
    }
}
