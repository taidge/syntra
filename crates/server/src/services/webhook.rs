use std::net::{IpAddr, SocketAddr};
use std::result::Result;
use std::time::Duration;

use crate::database::RunQueryDsl;
use chrono::Utc;
use diesel::prelude::*;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use uuid::Uuid;

use crate::database::models::{NewWebhookDelivery, Webhook, WebhookDelivery};
use crate::database::schema::webhook_deliveries::dsl as wd;
use crate::database::schema::webhooks::dsl as w;

/// Backoff delays (in seconds) for each retry attempt after the initial try.
const RETRY_DELAYS: &[u64] = &[5, 30, 180];

/// Maximum number of delivery attempts (1 initial + 3 retries = 4 total).
const MAX_ATTEMPTS: usize = 4;

/// Bound untrusted webhook responses before buffering them in memory and
/// persisting them in SQLite.
const MAX_RESPONSE_BODY_BYTES: usize = 64 * 1024;
const ATTEMPT_TIMEOUT: Duration = Duration::from_secs(30);

// The webhook API stores comma-separated event names. A prefix or
// substring in a different event must never select a subscriber.
fn subscribes(events: &str, event: &str) -> bool {
    events
        .split(',')
        .map(str::trim)
        .any(|name| name == event || name == "*")
}

pub struct WebhookService;

impl WebhookService {
    /// Persist the delivery intent on the caller's transaction. A document
    /// version and its subscribed deliveries must commit or roll back together.
    pub(super) fn enqueue(
        conn: &mut diesel::SqliteConnection,
        event: &str,
        payload: &serde_json::Value,
    ) -> diesel::QueryResult<Vec<(Webhook, NewWebhookDelivery)>> {
        let hooks =
            diesel::RunQueryDsl::load::<Webhook>(w::webhooks.filter(w::is_active.eq(true)), conn)?;
        let mut pending = Vec::new();
        let now = Utc::now().to_rfc3339();
        let payload = payload.to_string();
        for hook in hooks {
            if !subscribes(&hook.events, event) {
                continue;
            }
            let delivery = NewWebhookDelivery {
                id: Uuid::new_v4().to_string(),
                webhook_id: hook.id.clone(),
                event: event.to_owned(),
                payload: payload.clone(),
                response_status: None,
                response_body: Some("Delivery in progress".into()),
                delivered_at: now.clone(),
                success: false,
            };
            let written = diesel::RunQueryDsl::execute(
                diesel::insert_into(wd::webhook_deliveries).values(&delivery),
                conn,
            )?;
            if written != 1 {
                return Err(diesel::result::Error::RollbackTransaction);
            }
            pending.push((hook, delivery));
        }
        Ok(pending)
    }

    pub(super) fn dispatch(
        runtime: &tokio::runtime::Handle,
        pool: &crate::state::DbPool,
        pending: Vec<(Webhook, NewWebhookDelivery)>,
    ) {
        for (hook, delivery) in pending {
            runtime.spawn(deliver_with_retry(
                pool.clone(),
                delivery.id,
                hook,
                delivery.event,
                delivery.payload,
            ));
        }
    }

    /// Standalone notifications remain best effort. No network I/O runs
    /// inside the transaction or on the SQLite connection's worker.
    pub async fn fire_event(pool: &crate::state::DbPool, event: &str, payload: &serde_json::Value) {
        let event = event.to_owned();
        let payload = payload.clone();
        let result = pool
            .run(move |conn| {
                conn.immediate_transaction(|conn| Self::enqueue(conn, &event, &payload))
            })
            .await;
        match result {
            Ok(pending) => Self::dispatch(&tokio::runtime::Handle::current(), pool, pending),
            Err(error) => tracing::error!("WebhookService: failed to queue deliveries: {error}"),
        }
    }

    /// Requeue one persisted failed delivery. The original event and payload
    /// are reused; webhook URL/secret are loaded fresh so configuration fixes
    /// take effect immediately.
    pub async fn retry_delivery(
        pool: &crate::state::DbPool,
        delivery_id: &str,
    ) -> Result<(), String> {
        let mut conn = pool.clone();
        let delivery = wd::webhook_deliveries
            .filter(wd::id.eq(delivery_id))
            .first::<WebhookDelivery>(&mut conn)
            .await
            .optional()
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "Webhook delivery not found".to_string())?;
        if delivery.success {
            return Err("Successful deliveries cannot be retried".into());
        }
        let hook = w::webhooks
            .filter(w::id.eq(&delivery.webhook_id))
            .first::<Webhook>(&mut conn)
            .await
            .optional()
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "Webhook not found".to_string())?;
        diesel::update(wd::webhook_deliveries.filter(wd::id.eq(delivery_id)))
            .set((
                wd::response_status.eq(None::<i32>),
                wd::response_body.eq(Some("Retry queued".to_string())),
                wd::success.eq(false),
                wd::delivered_at.eq(Utc::now().to_rfc3339()),
            ))
            .execute(&mut conn)
            .await
            .map_err(|error| error.to_string())?;
        let pool = pool.clone();
        let id = delivery.id;
        tokio::spawn(async move {
            deliver_with_retry(pool, id, hook, delivery.event, delivery.payload).await;
        });
        Ok(())
    }
}

/// Whether an IP address points at a private/internal range that webhook
/// delivery must never reach (SSRF protection).
fn is_blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let octets = v4.octets();
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_documentation()
                || octets[0] == 0
                // Shared address space 100.64.0.0/10.
                || (octets[0] == 100 && (64..=127).contains(&octets[1]))
                // IETF protocol assignments and deprecated 6to4 relay anycast.
                || (octets[0] == 192 && octets[1] == 0 && octets[2] == 0)
                || (octets[0] == 192 && octets[1] == 88 && octets[2] == 99)
                // Benchmarking 198.18.0.0/15.
                || (octets[0] == 198 && (octets[1] == 18 || octets[1] == 19))
                // Reserved 240.0.0.0/4.
                || octets[0] >= 240
        }
        IpAddr::V6(v6) => {
            let seg = v6.segments();
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                // Only globally routed unicast space 2000::/3 is eligible.
                || (seg[0] & 0xe000) != 0x2000
                // IETF protocol assignments 2001::/23.
                || (seg[0] == 0x2001 && seg[1] < 0x0200)
                // Documentation 2001:db8::/32 and 3fff::/20.
                || (seg[0] == 0x2001 && seg[1] == 0x0db8)
                || (seg[0] == 0x3fff && (seg[1] & 0xf000) == 0)
                // Deprecated 6to4 2002::/16.
                || seg[0] == 0x2002
                // Unique-local fc00::/7
                || (v6.octets()[0] & 0xfe) == 0xfc
                // Link-local fe80::/10
                || (seg[0] & 0xffc0) == 0xfe80
                // IPv4-mapped — re-check the embedded v4 address
                || v6.to_ipv4_mapped().map(IpAddr::V4).is_some_and(is_blocked_ip)
        }
    }
}

/// Resolve and pin a webhook hostname to a validated public address. Every
/// resolved A/AAAA record must be public; accepting a mixed public/private set
/// would leave room for resolver ordering attacks. The returned client has
/// environment proxies disabled so the pinned destination cannot be bypassed.
async fn client_for_webhook(raw: &str) -> Result<(reqwest::Client, reqwest::Url), String> {
    if !is_safe_webhook_url(raw) {
        return Err("unsafe URL scheme or host".into());
    }

    let url = reqwest::Url::parse(raw).map_err(|e| format!("invalid URL: {e}"))?;
    let host = url
        .host_str()
        .ok_or_else(|| "webhook URL has no host".to_string())?;
    let port = url
        .port_or_known_default()
        .ok_or_else(|| "webhook URL has no usable port".to_string())?;

    let (pin_host, addresses) = match host.parse::<IpAddr>() {
        Ok(ip) => (None, vec![SocketAddr::new(ip, port)]),
        Err(_) => {
            let resolved: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
                .await
                .map_err(|e| format!("DNS resolution failed: {e}"))?
                .collect();
            (Some(host.to_string()), resolved)
        }
    };

    if addresses.is_empty() {
        return Err("DNS resolution returned no addresses".into());
    }
    if addresses.iter().any(|address| is_blocked_ip(address.ip())) {
        return Err("DNS resolution returned an internal or reserved address".into());
    }

    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none());
    if let Some(host) = pin_host {
        builder = builder.resolve(&host, addresses[0]);
    }
    let client = builder
        .build()
        .map_err(|e| format!("HTTP client setup failed: {e}"))?;
    Ok((client, url))
}

async fn read_bounded_response_body(response: &mut reqwest::Response) -> Result<String, String> {
    let mut body = Vec::with_capacity(
        response
            .content_length()
            .unwrap_or(0)
            .min(MAX_RESPONSE_BODY_BYTES as u64) as usize,
    );
    let mut truncated = response
        .content_length()
        .is_some_and(|length| length > MAX_RESPONSE_BODY_BYTES as u64);

    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                let remaining = MAX_RESPONSE_BODY_BYTES.saturating_sub(body.len());
                if chunk.len() > remaining {
                    body.extend_from_slice(&chunk[..remaining]);
                    truncated = true;
                    break;
                }
                body.extend_from_slice(&chunk);
                if body.len() == MAX_RESPONSE_BODY_BYTES {
                    // Stop without requesting another untrusted chunk. An
                    // exact-size body may receive the marker, which is safer
                    // than buffering beyond the hard limit to distinguish it.
                    truncated = true;
                    break;
                }
            }
            Ok(None) => break,
            Err(e) => return Err(format!("Failed to read response body: {e}")),
        }
    }

    let mut text = String::from_utf8_lossy(&body).into_owned();
    if truncated {
        text.push_str("\n[response truncated at 65536 bytes]");
    }
    Ok(text)
}

enum DeliveryError {
    Refused(String),
    Request(String),
}

async fn post_webhook(
    client: &reqwest::Client,
    target_url: reqwest::Url,
    event: &str,
    payload: &str,
    secret: Option<&str>,
) -> Result<(i32, String), String> {
    let mut request = client
        .post(target_url)
        .header("Content-Type", "application/json")
        .header("X-Webhook-Event", event);
    if let Some(secret) = secret.filter(|secret| !secret.is_empty()) {
        request = request.header("X-Webhook-Signature", compute_signature(secret, payload));
    }
    let mut response = request
        .body(payload.to_owned())
        .send()
        .await
        .map_err(|error| error.to_string())?;
    let status = response.status().as_u16() as i32;
    let body = read_bounded_response_body(&mut response).await?;
    Ok((status, body))
}

/// Validate that a webhook target URL is safe to call: an http(s) URL whose
/// host is not localhost or an internal/private IP. This is a best-effort SSRF
/// guard for the static URL shape. IP-literal hosts are checked directly and
/// hostnames are checked against obvious internal suffixes; `client_for_webhook`
/// performs the authoritative DNS validation and connection pinning.
fn is_safe_webhook_url(raw: &str) -> bool {
    let url = match reqwest::Url::parse(raw) {
        Ok(u) => u,
        Err(_) => return false,
    };
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    let host = match url.host_str() {
        Some(h) => h,
        None => return false,
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = host.parse::<IpAddr>() {
        return !is_blocked_ip(ip);
    }
    let lower = host.to_ascii_lowercase();
    !(lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
        || lower.ends_with(".internal"))
}

/// Compute an RFC 2104 HMAC-SHA256 signature for the payload.
fn compute_signature(secret: &str, payload: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes())
        .expect("HMAC accepts keys of every length");
    mac.update(payload.as_bytes());
    let result = mac.finalize().into_bytes();
    let hex: String = result.iter().map(|b| format!("{b:02x}")).collect();
    format!("sha256={hex}")
}

/// Attempt to deliver the webhook payload with exponential backoff retry.
async fn deliver_with_retry(
    pool: crate::state::DbPool,
    delivery_id: String,
    hook: Webhook,
    event: String,
    payload: String,
) {
    // Reject internal/private targets before issuing any request (SSRF guard),
    // and never follow redirects that could bounce into internal hosts.
    if !is_safe_webhook_url(&hook.url) {
        let msg = format!("Refused delivery to unsafe webhook URL: {}", hook.url);
        tracing::warn!("WebhookService: {msg}");
        update_delivery(&pool, &delivery_id, None, Some(&msg), false).await;
        return;
    }

    for attempt in 0..MAX_ATTEMPTS {
        // Resolve again for every retry and pin the connection to the checked
        // address. This closes the DNS-rebinding gap between validation and
        // connection establishment.
        tracing::info!(
            "WebhookService: POST attempt {}/{} event={} to url={} (webhook={})",
            attempt + 1,
            MAX_ATTEMPTS,
            event,
            hook.url,
            hook.id,
        );

        // Cover DNS validation, connection establishment and the complete body,
        // so slow or never-ending responses still reach the existing retry path.
        let result = tokio::time::timeout(ATTEMPT_TIMEOUT, async {
            let (client, target_url) = client_for_webhook(&hook.url)
                .await
                .map_err(DeliveryError::Refused)?;
            post_webhook(
                &client,
                target_url,
                &event,
                &payload,
                hook.secret.as_deref(),
            )
            .await
            .map_err(DeliveryError::Request)
        })
        .await
        .unwrap_or_else(|_| Err(DeliveryError::Request("Webhook attempt timed out".into())));

        match result {
            Ok((status, body)) => {
                let success = (200..300).contains(&status);

                update_delivery(&pool, &delivery_id, Some(status), Some(&body), success).await;

                if success {
                    tracing::info!(
                        "WebhookService: delivery {} succeeded (status={status})",
                        delivery_id,
                    );
                    return;
                }

                tracing::warn!(
                    "WebhookService: delivery {} attempt {}/{} failed (status={status})",
                    delivery_id,
                    attempt + 1,
                    MAX_ATTEMPTS,
                );
            }
            Err(DeliveryError::Refused(error)) => {
                let message = format!("Refused webhook target: {error}");
                update_delivery(&pool, &delivery_id, None, Some(&message), false).await;
                tracing::warn!("WebhookService: {message}");
                return;
            }
            Err(DeliveryError::Request(e)) => {
                let error_msg = format!("Request error: {e}");
                update_delivery(&pool, &delivery_id, None, Some(&error_msg), false).await;

                tracing::warn!(
                    "WebhookService: delivery {} attempt {}/{} error: {e}",
                    delivery_id,
                    attempt + 1,
                    MAX_ATTEMPTS,
                );
            }
        }

        // Wait before retrying (skip sleep after the last attempt).
        if attempt < MAX_ATTEMPTS - 1 {
            let delay_secs = RETRY_DELAYS.get(attempt).copied().unwrap_or(180);
            tokio::time::sleep(std::time::Duration::from_secs(delay_secs)).await;
        }
    }

    tracing::error!(
        "WebhookService: delivery {} exhausted all {} attempts",
        delivery_id,
        MAX_ATTEMPTS,
    );
}

/// Update the webhook_delivery record with the latest attempt results.
async fn update_delivery(
    pool: &crate::state::DbPool,
    delivery_id: &str,
    response_status: Option<i32>,
    response_body: Option<&str>,
    success: bool,
) {
    let mut conn = pool.clone();
    let now = Utc::now().to_rfc3339();
    if let Err(error) = diesel::update(wd::webhook_deliveries.filter(wd::id.eq(delivery_id)))
        .set((
            wd::response_status.eq(response_status),
            wd::response_body.eq(response_body),
            wd::success.eq(success),
            wd::delivered_at.eq(&now),
        ))
        .execute(&mut conn)
        .await
    {
        tracing::error!(delivery_id, %error, "Failed to update webhook delivery status");
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_RESPONSE_BODY_BYTES, compute_signature, is_blocked_ip, is_safe_webhook_url};
    use std::net::IpAddr;

    #[tokio::test(flavor = "current_thread")]
    async fn incomplete_success_response_is_a_retryable_body_error() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut connection, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 4096];
            assert!(connection.read(&mut request).await.unwrap() > 0);
            connection
                .write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nok\r\n")
                .await
                .unwrap();
            // Intentionally omit the final chunk. A 200 status alone must not
            // turn a response that stalls forever into a successful delivery.
            std::future::pending::<()>().await;
        });
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(std::time::Duration::from_millis(150))
            .build()
            .unwrap();
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            super::post_webhook(
                &client,
                format!("http://{address}/hook").parse().unwrap(),
                "test.event",
                "{}",
                None,
            ),
        )
        .await
        .unwrap();
        server.abort();
        assert!(
            result
                .unwrap_err()
                .starts_with("Failed to read response body:")
        );
    }

    #[test]
    fn subscriptions_match_complete_api_event_names() {
        assert!(super::subscribes(
            "file.added, document.updated",
            "document.updated"
        ));
        assert!(super::subscribes("*", "document.updated"));
        assert!(!super::subscribes(
            "document.updated.extra,other.document.updated",
            "document.updated"
        ));
    }

    #[test]
    fn webhook_signature_matches_hmac_sha256_test_vector() {
        assert_eq!(
            compute_signature("key", "The quick brown fox jumps over the lazy dog"),
            "sha256=f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8"
        );
    }

    #[test]
    fn webhook_url_filter_rejects_literal_internal_targets() {
        assert!(!is_safe_webhook_url("http://127.0.0.1/hook"));
        assert!(!is_safe_webhook_url("http://[::1]/hook"));
        assert!(!is_safe_webhook_url(
            "http://169.254.169.254/latest/meta-data"
        ));
        assert!(!is_safe_webhook_url("file:///etc/passwd"));
        assert!(is_safe_webhook_url("https://hooks.example.com/events"));
    }

    #[test]
    fn webhook_ip_filter_rejects_non_public_ranges() {
        for value in [
            "10.0.0.1",
            "100.64.0.1",
            "127.0.0.1",
            "169.254.169.254",
            "192.0.2.1",
            "192.88.99.1",
            "198.18.0.1",
            "198.51.100.1",
            "203.0.113.1",
            "224.0.0.1",
            "240.0.0.1",
            "::1",
            "100::1",
            "2001:db8::1",
            "2002::1",
            "3fff::1",
            "fc00::1",
            "fe80::1",
            "ff02::1",
            "::ffff:127.0.0.1",
        ] {
            assert!(is_blocked_ip(value.parse::<IpAddr>().unwrap()), "{value}");
        }
        assert!(!is_blocked_ip("8.8.8.8".parse().unwrap()));
        assert_eq!(MAX_RESPONSE_BODY_BYTES, 65_536);
    }
}
