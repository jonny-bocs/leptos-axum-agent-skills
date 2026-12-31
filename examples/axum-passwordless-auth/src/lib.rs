//! Passwordless email authentication for Axum with Cloudflare Turnstile.
//!
//! The example keeps users, pending challenges, sessions, and rate limits in
//! memory so it can be run and tested without external services. Replace the
//! in-memory state and `MailSink` with your database and mail provider in a
//! real application. Codes and tokens are stored only as SHA-256 hashes.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use axum::{
    Json, Router,
    extract::{Form, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use rand::{Rng, RngCore};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

const SESSION_COOKIE: &str = "exa_session";
const SESSION_TTL: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const CODE_TTL: Duration = Duration::from_secs(10 * 60);
const RESEND_COOLDOWN: Duration = Duration::from_secs(60);
const CODE_WINDOW: Duration = Duration::from_secs(60 * 60);
const MAX_CODES_PER_WINDOW: u8 = 5;
const MAX_CODE_ATTEMPTS: u8 = 5;
const IP_WINDOW: Duration = Duration::from_secs(10 * 60);
const MAX_IP_REQUESTS: usize = 10;
const MAX_TURNSTILE_TOKEN_LEN: usize = 4096;

/// Configures how the Turnstile token is checked.
#[derive(Clone, Debug)]
pub struct TurnstileConfig {
    secret: String,
    verify_url: String,
    expected_action: Option<String>,
}

impl TurnstileConfig {
    /// Creates a config using Cloudflare's Siteverify endpoint.
    pub fn new(secret: impl Into<String>) -> Self {
        Self {
            secret: secret.into(),
            verify_url: "https://challenges.cloudflare.com/turnstile/v0/siteverify".into(),
            expected_action: Some("login".into()),
        }
    }

    /// Overrides the Siteverify URL (useful for local tests or a proxy).
    pub fn with_verify_url(mut self, verify_url: impl Into<String>) -> Self {
        self.verify_url = verify_url.into();
        self
    }

    /// Disables the `action` check; not recommended when actions are configured.
    pub fn without_action_check(mut self) -> Self {
        self.expected_action = None;
        self
    }
}

/// Application configuration for the passwordless auth router.
#[derive(Clone, Debug)]
pub struct Config {
    turnstile: TurnstileConfig,
    public_base_url: String,
    cookie_secure: bool,
}

impl Config {
    /// Creates a secure-by-default config.
    pub fn new(turnstile: TurnstileConfig) -> Self {
        Self {
            turnstile,
            public_base_url: "https://example.test".into(),
            cookie_secure: true,
        }
    }

    /// Sets the public origin used in sign-in links.
    pub fn with_public_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.public_base_url = base_url.into().trim_end_matches('/').to_string();
        self
    }

    /// Controls the `Secure` cookie attribute.
    pub fn with_cookie_secure(mut self, secure: bool) -> Self {
        self.cookie_secure = secure;
        self
    }
}

/// One email prepared for delivery.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SentEmail {
    pub to: String,
    pub code: String,
    pub link: String,
}

/// Mail delivery error returned by a [`MailSink`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MailError;

/// Sends sign-in emails. Call it outside any state lock in production code.
pub trait MailSink: Send + Sync {
    fn send_login_email(&self, email: &str, code: &str, link: &str) -> Result<(), MailError>;
}

/// In-memory mail sink for examples and tests.
#[derive(Default)]
pub struct MemoryMailSink {
    sent: Mutex<Vec<SentEmail>>,
}

impl MemoryMailSink {
    /// Returns a copy of all messages sent so far.
    pub fn messages(&self) -> Vec<SentEmail> {
        self.sent
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

impl MailSink for MemoryMailSink {
    fn send_login_email(&self, email: &str, code: &str, link: &str) -> Result<(), MailError> {
        self.sent
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(SentEmail {
                to: email.to_string(),
                code: code.to_string(),
                link: link.to_string(),
            });
        Ok(())
    }
}

#[derive(Clone)]
struct AppState {
    inner: Arc<Mutex<Inner>>,
    http: Client,
    turnstile: TurnstileConfig,
    mail: Arc<dyn MailSink>,
    public_base_url: String,
    cookie_secure: bool,
}

#[derive(Default)]
struct Inner {
    users: HashSet<String>,
    pending: HashMap<String, PendingCode>,
    sessions: HashMap<String, Session>,
    ip_requests: HashMap<String, Vec<Instant>>,
}

struct PendingCode {
    code_hash: String,
    link_token_hash: String,
    expires_at: Instant,
    attempts: u8,
    last_sent_at: Instant,
    window_start: Instant,
    sent_count: u8,
}

struct Session {
    email: String,
    expires_at: Instant,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct UserInfo {
    pub email: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RequestCode {
    pub email: String,
    #[serde(default)]
    pub turnstile_token: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VerifyCode {
    pub email: String,
    pub code: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MessageResponse {
    pub message: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AuthResponse {
    pub message: String,
    pub user: UserInfo,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MeResponse {
    pub user: Option<UserInfo>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ErrorResponse {
    pub error: String,
}

#[derive(Debug)]
struct ApiError {
    status: StatusCode,
    message: &'static str,
}

impl ApiError {
    fn new(status: StatusCode, message: &'static str) -> Self {
        Self { status, message }
    }

    fn internal() -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "Internal server error")
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(ErrorResponse {
                error: self.message.to_string(),
            }),
        )
            .into_response()
    }
}

#[derive(Debug, Deserialize)]
struct LinkQuery {
    #[serde(default)]
    token: Option<String>,
}

#[derive(Debug, Deserialize)]
struct LinkVerifyRequest {
    token: String,
}

#[derive(Debug, Deserialize)]
struct SiteverifyResponse {
    success: bool,
    #[serde(default)]
    action: Option<String>,
}

/// Builds the passwordless authentication router.
pub fn app(config: Config, mail: Arc<dyn MailSink>) -> Router {
    let state = AppState {
        inner: Arc::new(Mutex::new(Inner::default())),
        http: Client::new(),
        turnstile: config.turnstile,
        mail,
        public_base_url: config.public_base_url,
        cookie_secure: config.cookie_secure,
    };
    Router::new()
        .route("/api/auth/request", post(request_code))
        .route("/api/auth/verify", post(verify_code))
        .route("/auth/link", get(link_page))
        .route("/auth/link/verify", post(link_verify))
        .route("/api/auth/me", get(me))
        .route("/api/auth/logout", post(logout))
        .with_state(state)
}

fn lock_state(state: &AppState) -> Result<MutexGuard<'_, Inner>, ApiError> {
    state.inner.lock().map_err(|_| ApiError::internal())
}

fn normalize_email(raw: &str) -> String {
    raw.trim().to_lowercase()
}

fn valid_email(email: &str) -> bool {
    if email.len() < 5 || email.len() > 254 || email.contains(char::is_whitespace) {
        return false;
    }
    let Some((local, domain)) = email.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && local.len() <= 64
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains("..")
        && domain
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

fn valid_code(code: &str) -> bool {
    code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit())
}

fn valid_link_token(token: &str) -> bool {
    token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit())
}

fn hash_hex(value: &str) -> String {
    hex::encode(Sha256::digest(value.as_bytes()))
}

fn code_hash(email: &str, code: &str) -> String {
    hash_hex(&format!("login:{email}:{code}"))
}

fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::rng().fill_bytes(&mut buf);
    hex::encode(buf)
}

fn random_code() -> String {
    format!("{:06}", rand::rng().random_range(0..1_000_000u32))
}

fn client_ip(headers: &HeaderMap) -> String {
    for name in ["cf-connecting-ip", "x-real-ip"] {
        if let Some(value) = headers.get(name).and_then(|v| v.to_str().ok())
            && !value.trim().is_empty()
        {
            return value.trim().to_string();
        }
    }
    headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(',').next())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or("unknown")
        .to_string()
}

fn cookie_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(';'))
        .find_map(|part| {
            let (key, value) = part.trim().split_once('=')?;
            (key == SESSION_COOKIE && !value.is_empty()).then(|| value.to_string())
        })
}

fn session_cookie_header(token: &str, secure: bool) -> String {
    format!(
        "{SESSION_COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={}{}",
        SESSION_TTL.as_secs(),
        if secure { "; Secure" } else { "" }
    )
}

fn clear_cookie_header(secure: bool) -> String {
    format!(
        "{SESSION_COOKIE}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0{}",
        if secure { "; Secure" } else { "" }
    )
}

fn attach_cookie(mut response: Response, cookie: Option<String>) -> Response {
    if let Some(cookie) = cookie
        && let Ok(value) = HeaderValue::from_str(&cookie)
    {
        response.headers_mut().insert(header::SET_COOKIE, value);
    }
    response
}

fn check_ip_limit(state: &AppState, headers: &HeaderMap) -> Result<(), ApiError> {
    let mut inner = lock_state(state)?;
    let now = Instant::now();
    let ip = client_ip(headers);
    let requests = inner.ip_requests.entry(ip).or_default();
    requests.retain(|sent| now.duration_since(*sent) < IP_WINDOW);
    if requests.len() >= MAX_IP_REQUESTS {
        return Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "Too many requests, try again later",
        ));
    }
    requests.push(now);
    Ok(())
}

async fn verify_turnstile(state: &AppState, token: Option<&str>) -> Result<(), ApiError> {
    if state.turnstile.secret.trim().is_empty() {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "Turnstile is not configured",
        ));
    }
    let token = token.unwrap_or_default().trim();
    if token.is_empty() || token.len() > MAX_TURNSTILE_TOKEN_LEN {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "Turnstile verification is required",
        ));
    }

    let response = state
        .http
        .post(&state.turnstile.verify_url)
        .timeout(Duration::from_secs(10))
        .json(&json!({
            "secret": &state.turnstile.secret,
            "response": token,
        }))
        .send()
        .await
        .map_err(|_| ApiError::new(StatusCode::BAD_GATEWAY, "Could not verify Turnstile token"))?;

    if !response.status().is_success() {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "Could not verify Turnstile token",
        ));
    }

    let verification: SiteverifyResponse = response
        .json()
        .await
        .map_err(|_| ApiError::new(StatusCode::BAD_GATEWAY, "Could not verify Turnstile token"))?;

    if !verification.success {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "Turnstile verification failed",
        ));
    }
    if let Some(expected) = state.turnstile.expected_action.as_deref()
        && verification.action.as_deref() != Some(expected)
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "Turnstile verification failed",
        ));
    }
    Ok(())
}

fn create_session(inner: &mut Inner, email: &str, now: Instant) -> String {
    let token = random_hex(32);
    inner.sessions.insert(
        hash_hex(&token),
        Session {
            email: email.to_string(),
            expires_at: now + SESSION_TTL,
        },
    );
    token
}

fn current_email(state: &AppState, headers: &HeaderMap) -> Result<Option<String>, ApiError> {
    let Some(token) = cookie_token(headers) else {
        return Ok(None);
    };
    let token_hash = hash_hex(&token);
    let mut inner = lock_state(state)?;
    let now = Instant::now();
    let Some(session) = inner.sessions.get(&token_hash) else {
        return Ok(None);
    };
    if session.expires_at <= now {
        inner.sessions.remove(&token_hash);
        return Ok(None);
    }
    Ok(Some(session.email.clone()))
}

async fn request_code(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<RequestCode>,
) -> Result<Response, ApiError> {
    let email = normalize_email(&req.email);
    if !valid_email(&email) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "Invalid email address",
        ));
    }
    // Enforce the per-IP budget before calling Siteverify so a single client
    // cannot trigger unbounded outbound provider requests.
    check_ip_limit(&state, &headers)?;
    verify_turnstile(&state, req.turnstile_token.as_deref()).await?;

    let (code, link) = {
        let mut inner = lock_state(&state)?;
        let now = Instant::now();

        if let Some(old) = inner.pending.get(&email) {
            if now.duration_since(old.last_sent_at) < RESEND_COOLDOWN {
                return Err(ApiError::new(
                    StatusCode::TOO_MANY_REQUESTS,
                    "Email already sent, try again in a minute",
                ));
            }
            if now.duration_since(old.window_start) < CODE_WINDOW
                && old.sent_count >= MAX_CODES_PER_WINDOW
            {
                return Err(ApiError::new(
                    StatusCode::TOO_MANY_REQUESTS,
                    "Too many emails, try again later",
                ));
            }
        }

        let same_window = inner
            .pending
            .get(&email)
            .is_some_and(|old| now.duration_since(old.window_start) < CODE_WINDOW);
        let (window_start, sent_count) = match (inner.pending.get(&email), same_window) {
            (Some(old), true) => (old.window_start, old.sent_count.saturating_add(1)),
            _ => (now, 1),
        };

        let code = random_code();
        let link_token = random_hex(32);
        let link = format!("{}/auth/link?token={link_token}", state.public_base_url);
        inner.pending.insert(
            email.clone(),
            PendingCode {
                code_hash: code_hash(&email, &code),
                link_token_hash: hash_hex(&link_token),
                expires_at: now + CODE_TTL,
                attempts: 0,
                last_sent_at: now,
                window_start,
                sent_count,
            },
        );
        (code, link)
    };

    if state.mail.send_login_email(&email, &code, &link).is_err() {
        let mut inner = lock_state(&state)?;
        inner.pending.remove(&email);
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "Could not send email",
        ));
    }

    Ok(Json(MessageResponse {
        message: "If the address is valid, a sign-in email has been sent.".into(),
    })
    .into_response())
}

async fn verify_code(
    State(state): State<AppState>,
    Json(req): Json<VerifyCode>,
) -> Result<Response, ApiError> {
    let email = normalize_email(&req.email);
    let code = req.code.trim();
    if !valid_email(&email) || !valid_code(code) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "Invalid or expired code",
        ));
    }

    let (token, user) = {
        let mut inner = lock_state(&state)?;
        let now = Instant::now();
        let Some(pending) = inner.pending.get(&email) else {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "Invalid or expired code",
            ));
        };
        if pending.expires_at <= now || pending.attempts >= MAX_CODE_ATTEMPTS {
            inner.pending.remove(&email);
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "Invalid or expired code",
            ));
        }
        if pending.code_hash != code_hash(&email, code) {
            if let Some(pending) = inner.pending.get_mut(&email) {
                pending.attempts = pending.attempts.saturating_add(1);
            }
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "Invalid or expired code",
            ));
        }
        inner.pending.remove(&email);
        inner.users.insert(email.clone());
        let token = create_session(&mut inner, &email, now);
        (token, UserInfo { email })
    };

    let cookie = session_cookie_header(&token, state.cookie_secure);
    Ok(attach_cookie(
        Json(AuthResponse {
            message: "Signed in".into(),
            user,
        })
        .into_response(),
        Some(cookie),
    ))
}

async fn link_page(Query(query): Query<LinkQuery>) -> Response {
    let Some(token) = query.token.as_deref().map(str::trim) else {
        return (StatusCode::BAD_REQUEST, "Invalid sign-in link").into_response();
    };
    if !valid_link_token(token) {
        return (StatusCode::BAD_REQUEST, "Invalid sign-in link").into_response();
    }
    let html = format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"/><title>Sign in</title></head><body><main><h1>Sign in</h1><form id=\"link-form\" method=\"post\" action=\"/auth/link/verify\"><input type=\"hidden\" name=\"token\" value=\"{token}\"/><button type=\"submit\">Continue</button></form></main><script>document.getElementById(\"link-form\").submit()</script></body></html>"
    );
    Html(html).into_response()
}

async fn link_verify(
    State(state): State<AppState>,
    Form(req): Form<LinkVerifyRequest>,
) -> Response {
    let token = req.token.trim();
    if !valid_link_token(token) {
        return Redirect::to("/?auth=link_invalid").into_response();
    }
    let token_hash = hash_hex(token);
    let cookie = {
        let Ok(mut inner) = lock_state(&state) else {
            return Redirect::to("/?auth=link_error").into_response();
        };
        let now = Instant::now();
        let email = inner
            .pending
            .iter()
            .find(|(_, pending)| pending.link_token_hash == token_hash)
            .map(|(email, _)| email.clone());
        let Some(email) = email else {
            return Redirect::to("/?auth=link_invalid").into_response();
        };
        if inner
            .pending
            .get(&email)
            .is_none_or(|pending| pending.expires_at <= now)
        {
            inner.pending.remove(&email);
            return Redirect::to("/?auth=link_invalid").into_response();
        }
        inner.pending.remove(&email);
        inner.users.insert(email.clone());
        let token = create_session(&mut inner, &email, now);
        session_cookie_header(&token, state.cookie_secure)
    };
    attach_cookie(Redirect::to("/").into_response(), Some(cookie))
}

async fn me(State(state): State<AppState>, headers: HeaderMap) -> Response {
    match current_email(&state, &headers) {
        Ok(Some(email)) => Json(MeResponse {
            user: Some(UserInfo { email }),
        })
        .into_response(),
        Ok(None) => (StatusCode::UNAUTHORIZED, Json(MeResponse { user: None })).into_response(),
        Err(error) => error.into_response(),
    }
}

async fn logout(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Some(token) = cookie_token(&headers) {
        let token_hash = hash_hex(&token);
        if let Ok(mut inner) = lock_state(&state) {
            inner.sessions.remove(&token_hash);
        }
    }
    attach_cookie(
        Json(MessageResponse {
            message: "Signed out".into(),
        })
        .into_response(),
        Some(clear_cookie_header(state.cookie_secure)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use axum::routing::post as axum_post;
    use serde_json::Value;
    use tower::ServiceExt;

    async fn mock_turnstile() -> String {
        let app = Router::new().route(
            "/siteverify",
            axum_post(|Json(body): Json<Value>| async move {
                let secret = body["secret"].as_str().unwrap_or_default();
                let response = body["response"].as_str().unwrap_or_default();
                if secret != "test-secret" {
                    return Json(
                        json!({"success": false, "error-codes": ["invalid-input-secret"]}),
                    );
                }
                match response {
                    "valid-token" => Json(json!({"success": true, "action": "login"})),
                    "wrong-action" => Json(json!({"success": true, "action": "signup"})),
                    _ => Json(json!({"success": false, "error-codes": ["invalid-input-response"]})),
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock turnstile");
        let addr = listener.local_addr().expect("mock turnstile address");
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        format!("http://{addr}/siteverify")
    }

    async fn setup() -> (Router, Arc<MemoryMailSink>) {
        let verify_url = mock_turnstile().await;
        let config = Config::new(TurnstileConfig::new("test-secret").with_verify_url(verify_url))
            .with_public_base_url("http://example.test")
            .with_cookie_secure(true);
        let mail = Arc::new(MemoryMailSink::default());
        (app(config, mail.clone()), mail)
    }

    async fn send(
        app: &Router,
        method: &str,
        uri: &str,
        body: String,
        content_type: &str,
        cookie: Option<&str>,
        forwarded_for: &str,
    ) -> (StatusCode, HeaderMap, Vec<u8>) {
        let mut builder = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", content_type)
            .header("x-forwarded-for", forwarded_for);
        if let Some(cookie) = cookie {
            builder = builder.header("cookie", cookie);
        }
        let response = app
            .clone()
            .oneshot(builder.body(Body::from(body)).expect("build test request"))
            .await
            .expect("send test request");
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("read test response");
        (status, headers, bytes.to_vec())
    }

    async fn post_json(
        app: &Router,
        uri: &str,
        body: Value,
        forwarded_for: &str,
    ) -> (StatusCode, HeaderMap, Vec<u8>) {
        send(
            app,
            "POST",
            uri,
            body.to_string(),
            "application/json",
            None,
            forwarded_for,
        )
        .await
    }

    async fn request_code(app: &Router, email: &str, ip: &str) -> (StatusCode, Value) {
        let (status, _, body) = post_json(
            app,
            "/api/auth/request",
            json!({"email": email, "turnstile_token": "valid-token"}),
            ip,
        )
        .await;
        let value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        (status, value)
    }

    fn session_cookie(headers: &HeaderMap) -> String {
        headers
            .get(header::SET_COOKIE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next())
            .map(str::to_string)
            .expect("session cookie")
    }

    fn token_from_link(link: &str) -> String {
        link.split_once("token=")
            .expect("token query")
            .1
            .to_string()
    }

    #[tokio::test]
    async fn request_requires_valid_turnstile_and_sends_code() {
        let (app, mail) = setup().await;

        let (status, _, _) = post_json(
            &app,
            "/api/auth/request",
            json!({"email": "user@example.test"}),
            "203.0.113.1",
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(mail.messages().is_empty());

        let (status, _, _) = post_json(
            &app,
            "/api/auth/request",
            json!({"email": "user@example.test", "turnstile_token": "wrong-action"}),
            "203.0.113.1",
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(mail.messages().is_empty());

        let (status, _, _) = post_json(
            &app,
            "/api/auth/request",
            json!({"email": "user@example.test", "turnstile_token": "bad-token"}),
            "203.0.113.1",
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(mail.messages().is_empty());

        let (status, value) = request_code(&app, "User@Example.Test", "203.0.113.1").await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            value["message"]
                .as_str()
                .is_some_and(|message| message.contains("sign-in email"))
        );
        let messages = mail.messages();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].to, "user@example.test");
        assert!(valid_code(&messages[0].code));
        assert!(
            messages[0]
                .link
                .starts_with("http://example.test/auth/link?token=")
        );
        assert!(valid_link_token(&token_from_link(&messages[0].link)));
    }

    #[tokio::test]
    async fn code_verification_creates_session_and_logout() {
        let (app, mail) = setup().await;
        assert_eq!(
            request_code(&app, "user@example.test", "203.0.113.2")
                .await
                .0,
            StatusCode::OK
        );
        let sent = mail.messages().remove(0);

        let (status, headers, _) = post_json(
            &app,
            "/api/auth/verify",
            json!({"email": "user@example.test", "code": "000000"}),
            "203.0.113.2",
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(headers.get(header::SET_COOKIE).is_none());

        let (status, headers, body) = post_json(
            &app,
            "/api/auth/verify",
            json!({"email": "user@example.test", "code": sent.code}),
            "203.0.113.2",
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let cookie_header = headers
            .get(header::SET_COOKIE)
            .and_then(|value| value.to_str().ok())
            .expect("set-cookie");
        assert!(cookie_header.contains("HttpOnly"));
        assert!(cookie_header.contains("SameSite=Lax"));
        assert!(cookie_header.contains("Secure"));
        assert!(cookie_header.contains("Max-Age=2592000"));
        let payload: Value = serde_json::from_slice(&body).expect("auth json");
        assert_eq!(payload["user"]["email"], "user@example.test");
        let cookie = session_cookie(&headers);

        let (status, _, body) = send(
            &app,
            "GET",
            "/api/auth/me",
            String::new(),
            "text/plain",
            Some(&cookie),
            "203.0.113.2",
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let me: Value = serde_json::from_slice(&body).expect("me json");
        assert_eq!(me["user"]["email"], "user@example.test");

        let (status, _, _) = post_json(
            &app,
            "/api/auth/verify",
            json!({"email": "user@example.test", "code": sent.code}),
            "203.0.113.2",
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let (status, logout_headers, _) = send(
            &app,
            "POST",
            "/api/auth/logout",
            String::new(),
            "application/json",
            Some(&cookie),
            "203.0.113.2",
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let clear_cookie = logout_headers
            .get(header::SET_COOKIE)
            .and_then(|value| value.to_str().ok())
            .expect("clear cookie");
        assert!(clear_cookie.contains("Max-Age=0"));

        let (status, _, _) = send(
            &app,
            "GET",
            "/api/auth/me",
            String::new(),
            "text/plain",
            Some(&cookie),
            "203.0.113.2",
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn magic_link_requires_form_post_and_is_single_use() {
        let (app, mail) = setup().await;
        assert_eq!(
            request_code(&app, "link@example.test", "203.0.113.3")
                .await
                .0,
            StatusCode::OK
        );
        let token = token_from_link(&mail.messages().remove(0).link);
        let path = format!("/auth/link?token={token}");

        let (status, _, body) = send(
            &app,
            "GET",
            &path,
            String::new(),
            "text/plain",
            None,
            "203.0.113.3",
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let html = String::from_utf8(body).expect("html");
        assert!(html.contains("action=\"/auth/link/verify\""));
        assert!(html.contains("method=\"post\""));
        assert!(html.contains(&token));

        let form = format!("token={token}");
        let (status, headers, _) = send(
            &app,
            "POST",
            "/auth/link/verify",
            form.clone(),
            "application/x-www-form-urlencoded",
            None,
            "203.0.113.3",
        )
        .await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(
            headers.get(header::LOCATION).and_then(|v| v.to_str().ok()),
            Some("/")
        );
        let cookie = session_cookie(&headers);

        let (status, _, _) = send(
            &app,
            "GET",
            "/api/auth/me",
            String::new(),
            "text/plain",
            Some(&cookie),
            "203.0.113.3",
        )
        .await;
        assert_eq!(status, StatusCode::OK);

        let (status, headers, _) = send(
            &app,
            "POST",
            "/auth/link/verify",
            form,
            "application/x-www-form-urlencoded",
            None,
            "203.0.113.3",
        )
        .await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(
            headers.get(header::LOCATION).and_then(|v| v.to_str().ok()),
            Some("/?auth=link_invalid")
        );
        assert!(headers.get(header::SET_COOKIE).is_none());

        let (status, _, _) = send(
            &app,
            "GET",
            "/auth/link?token=bad",
            String::new(),
            "text/plain",
            None,
            "203.0.113.3",
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn resend_cooldown_and_ip_limit_are_enforced() {
        let (app, mail) = setup().await;
        assert_eq!(
            request_code(&app, "limit@example.test", "203.0.113.4")
                .await
                .0,
            StatusCode::OK
        );
        assert_eq!(
            request_code(&app, "limit@example.test", "203.0.113.4")
                .await
                .0,
            StatusCode::TOO_MANY_REQUESTS
        );
        assert_eq!(mail.messages().len(), 1);

        for index in 0..MAX_IP_REQUESTS {
            let email = format!("ip{index}@example.test");
            assert_eq!(
                request_code(&app, &email, "198.51.100.7").await.0,
                StatusCode::OK
            );
        }
        let (status, _) = request_code(&app, "ip-over@example.test", "198.51.100.7").await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    }

    #[tokio::test]
    async fn ip_limit_is_checked_before_turnstile() {
        let (app, _mail) = setup().await;
        for index in 0..MAX_IP_REQUESTS {
            let email = format!("pre{index}@example.test");
            assert_eq!(
                request_code(&app, &email, "198.51.100.8").await.0,
                StatusCode::OK
            );
        }

        let (status, _, _) = post_json(
            &app,
            "/api/auth/request",
            json!({"email": "over@example.test"}),
            "198.51.100.8",
        )
        .await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    }
}
