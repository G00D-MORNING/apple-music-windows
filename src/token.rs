//! Developer token scraped from the music.apple.com web player bundle, cached on disk until it expires.

use std::{path::PathBuf, sync::Arc, time::SystemTime};

use anyhow::{Context as _, Result, anyhow};
use base64::Engine as _;
use futures::AsyncReadExt as _;
use gpui_kit::http_client::HttpClient;

pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("AppleMusicRust")
}

pub async fn dev_token(http: Arc<dyn HttpClient>) -> Result<String> {
    let cache = data_dir().join("devtoken.txt");
    if let Ok(token) = std::fs::read_to_string(&cache) {
        // Refresh a day early so a running session never hits an expired token.
        if expires_at(&token).is_some_and(|exp| exp > now() + 86_400) {
            return Ok(token);
        }
    }
    let html = get(&http, "https://music.apple.com/us/browse").await?;
    let path = find_between(&html, "/assets/index", ".js").context("web player bundle not found")?;
    let js = get(&http, &format!("https://music.apple.com/assets/index{path}.js")).await?;
    let token = find_token(&js).context("token not found in web player bundle")?;
    expires_at(&token).context("token has no exp claim")?;
    std::fs::create_dir_all(data_dir())?;
    std::fs::write(&cache, &token)?;
    Ok(token)
}

async fn get(http: &Arc<dyn HttpClient>, url: &str) -> Result<String> {
    let mut res = http.get(url, Default::default(), true).await?;
    if !res.status().is_success() {
        return Err(anyhow!("GET {url}: {}", res.status()));
    }
    let mut body = String::new();
    res.body_mut().read_to_string(&mut body).await?;
    Ok(body)
}

/// Text between `start` and the next `end`, for the hashed bundle name `/assets/index~XXXX.js`.
fn find_between<'a>(s: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let i = s.find(start)? + start.len();
    let j = s[i..].find(end)?;
    let name = &s[i..i + j];
    name.chars().all(|c| c.is_ascii_alphanumeric() || "~-_.".contains(c)).then_some(name)
}

/// First ES256 JWT in the bundle (header `{"typ":"JWT","alg":"ES256",...}`).
fn find_token(js: &str) -> Option<String> {
    let start = js.find("eyJ0eXAiOiJKV1QiLCJhbGciOiJFUzI1NiIs")?;
    let token: String =
        js[start..].chars().take_while(|c| c.is_ascii_alphanumeric() || "-_.".contains(*c)).collect();
    (token.split('.').count() == 3).then_some(token)
}

fn expires_at(token: &str) -> Option<u64> {
    let payload = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(payload).ok()?;
    serde_json::from_slice::<serde_json::Value>(&bytes).ok()?["exp"].as_u64()
}

fn now() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bundle() {
        let html = r#"<script src="/assets/index~BNq2E3hH4J.js"></script>"#;
        assert_eq!(find_between(html, "/assets/index", ".js"), Some("~BNq2E3hH4J"));
        // header {"typ":"JWT","alg":"ES256","kid":"X"} . payload {"exp":2000000000} . sig
        let js = r#"const $a="eyJ0eXAiOiJKV1QiLCJhbGciOiJFUzI1NiIsImtpZCI6IlgifQ.eyJleHAiOjIwMDAwMDAwMDB9.c2ln";"#;
        let token = find_token(js).unwrap();
        assert!(token.ends_with(".c2ln"));
        assert_eq!(expires_at(&token), Some(2_000_000_000));
    }
}
