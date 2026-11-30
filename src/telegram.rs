use anyhow::Result;
use reqwest::Client;
use scraper::{Html, Selector};
use chrono::{DateTime, Utc};

#[derive(Debug, Clone)]
pub struct ChannelMessage {
    pub text: String,
    pub timestamp: Option<DateTime<Utc>>,
    pub views: Option<u32>,
}

pub async fn fetch_channel_messages(channel: &str, limit: usize) -> Result<Vec<ChannelMessage>> {
    let url = format!("https://t.me/s/{}", channel);
    let client = Client::builder()
        .user_agent("Mozilla/5.0 (compatible; TSE-Mapper/0.1)")
        .build()?;

    let resp = client.get(&url).send().await?.text().await?;
    let document = Html::parse_document(&resp);

    // Telegram public channel HTML structure (t.me/s/...)
    let message_selector = Selector::parse("div.tgme_widget_message_wrap").unwrap();
    let text_selector = Selector::parse("div.tgme_widget_message_text").unwrap();
    let time_selector = Selector::parse("time").unwrap();

    let mut messages = Vec::new();

    for element in document.select(&message_selector).take(limit) {
        let text = element
            .select(&text_selector)
            .next()
            .map(|e| e.text().collect::<String>())
            .unwrap_or_default()
            .trim()
            .to_string();

        if text.is_empty() {
            continue;
        }

        let timestamp = element
            .select(&time_selector)
            .next()
            .and_then(|t| t.value().attr("datetime"))
            .and_then(|dt| DateTime::parse_from_rfc3339(dt).ok())
            .map(|dt| dt.with_timezone(&Utc));

        messages.push(ChannelMessage {
            text,
            timestamp,
            views: None, // can be extended
        });
    }

    if messages.is_empty() {
        anyhow::bail!("No messages parsed. Channel structure may have changed or channel is private.");
    }

    Ok(messages)
}
