use std::{env, fmt, time::Duration};

use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::json;

const DEFAULT_VERIFY_URL: &str = "https://challenges.cloudflare.com/turnstile/v0/siteverify";
const DEFAULT_ACTION: &str = "login";
const MAX_TOKEN_LEN: usize = 4096;
const VERIFY_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug)]
pub struct TurnstileConfig {
    secret: String,
    verify_url: String,
    expected_action: Option<String>,
}

impl TurnstileConfig {
    pub fn new(secret: impl Into<String>) -> Self {
        Self {
            secret: secret.into(),
            verify_url: DEFAULT_VERIFY_URL.to_string(),
            expected_action: Some(DEFAULT_ACTION.to_string()),
        }
    }

    pub fn with_verify_url(mut self, verify_url: impl Into<String>) -> Self {
        self.verify_url = verify_url.into();
        self
    }

    pub fn without_action_check(mut self) -> Self {
        self.expected_action = None;
        self
    }

    pub fn from_env() -> Result<Self, ConfigError> {
        let secret = env::var("TURNSTILE_SECRET_KEY")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .ok_or(ConfigError::MissingSecret)?;
        let mut config = Self::new(secret);
        if let Ok(url) = env::var("TURNSTILE_VERIFY_URL")
            && !url.trim().is_empty()
        {
            config.verify_url = url.trim().to_string();
        }
        if let Ok(action) = env::var("TURNSTILE_EXPECTED_ACTION") {
            let action = action.trim();
            config.expected_action = (!action.is_empty()).then(|| action.to_string());
        }
        Ok(config)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ConfigError {
    MissingSecret,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("TURNSTILE_SECRET_KEY is required")
    }
}

impl std::error::Error for ConfigError {}

#[derive(Clone)]
struct AppState {
    config: TurnstileConfig,
    http: Client,
}

#[derive(Debug, Deserialize)]
pub struct VerifyRequest {
    #[serde(default)]
    pub token: Option<String>,
    pub email: String,
}

#[derive(Debug, Serialize)]
pub struct VerifyResponse {
    pub message: String,
}

#[derive(Debug, Deserialize)]
struct SiteverifyResponse {
    success: bool,
    #[serde(rename = "error-codes", default)]
    error_codes: Vec<String>,
    action: Option<String>,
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
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({ "error": self.message }))).into_response()
    }
}

pub fn app(config: TurnstileConfig) -> Router {
    Router::new()
        .route("/api/auth/request", post(request_email))
        .with_state(AppState {
            config,
            http: Client::new(),
        })
}

async fn request_email(
    State(state): State<AppState>,
    Json(request): Json<VerifyRequest>,
) -> Result<Json<VerifyResponse>, ApiError> {
    let email = request.email.trim().to_lowercase();
    if email.len() < 5 || !email.contains('@') || email.contains(char::is_whitespace) {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "invalid email"));
    }

    let token = request.token.as_deref().map(str::trim).unwrap_or_default();
    if token.is_empty() || token.len() > MAX_TOKEN_LEN {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "complete the captcha",
        ));
    }

    verify_turnstile(&state, token).await?;

    // Only after verification succeeds: send the login code, create the account, etc.
    Ok(Json(VerifyResponse {
        message: "Captcha accepted; email would be sent now.".to_string(),
    }))
}

async fn verify_turnstile(state: &AppState, token: &str) -> Result<(), ApiError> {
    if state.config.secret.is_empty() {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "captcha is not configured",
        ));
    }

    let response = state
        .http
        .post(&state.config.verify_url)
        .timeout(VERIFY_TIMEOUT)
        .json(&json!({
            "secret": &state.config.secret,
            "response": token,
        }))
        .send()
        .await
        .map_err(|_| ApiError::new(StatusCode::BAD_GATEWAY, "captcha provider unavailable"))?;

    if !response.status().is_success() {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "captcha provider unavailable",
        ));
    }

    let verification: SiteverifyResponse = response
        .json()
        .await
        .map_err(|_| ApiError::new(StatusCode::BAD_GATEWAY, "invalid captcha response"))?;

    if !verification.success {
        eprintln!("turnstile rejected: {:?}", verification.error_codes);
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "captcha verification failed",
        ));
    }

    if let Some(expected) = state.config.expected_action.as_deref()
        && verification.action.as_deref() != Some(expected)
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "captcha verification failed",
        ));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{Body, to_bytes},
        http::Request,
        routing::post,
    };
    use serde_json::{Value, json};
    use tokio::net::TcpListener;
    use tower::ServiceExt;

    async fn mock_siteverify(State(secret): State<String>, Json(body): Json<Value>) -> Json<Value> {
        let secret_ok = body.get("secret").and_then(Value::as_str) == Some(secret.as_str());
        let token = body
            .get("response")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !secret_ok {
            return Json(json!({"success": false, "error-codes": ["invalid-input-secret"]}));
        }
        match token {
            "valid-token" => Json(json!({"success": true, "action": "login"})),
            "wrong-action" => Json(json!({"success": true, "action": "register"})),
            "missing-action" => Json(json!({"success": true})),
            _ => Json(json!({"success": false, "error-codes": ["invalid-input-response"]})),
        }
    }

    async fn spawn_provider() -> String {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock provider");
        let addr = listener.local_addr().expect("mock address");
        let router = Router::new()
            .route("/siteverify", post(mock_siteverify))
            .with_state("test-secret".to_string());
        tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        format!("http://{addr}/siteverify")
    }

    async fn post_request(config: TurnstileConfig, body: Value) -> (StatusCode, Value) {
        let response = app(config)
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/auth/request")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .expect("request must build"),
            )
            .await
            .expect("router must respond");
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 4096)
            .await
            .expect("body must be readable");
        let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, json)
    }

    #[tokio::test]
    async fn valid_token_is_accepted_once_verified() {
        let url = spawn_provider().await;
        let config = TurnstileConfig::new("test-secret").with_verify_url(url);
        let (status, body) = post_request(
            config,
            json!({"email": "user@example.test", "token": "valid-token"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            body["message"]
                .as_str()
                .unwrap_or_default()
                .contains("accepted")
        );
    }

    #[tokio::test]
    async fn missing_token_is_rejected_before_provider_call() {
        let config =
            TurnstileConfig::new("test-secret").with_verify_url("http://127.0.0.1:1/unreachable");
        let (status, body) = post_request(config, json!({"email": "user@example.test"})).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"], "complete the captcha");
    }

    #[tokio::test]
    async fn rejected_token_does_not_continue_flow() {
        let url = spawn_provider().await;
        let config = TurnstileConfig::new("test-secret").with_verify_url(url);
        let (status, body) = post_request(
            config,
            json!({"email": "user@example.test", "token": "rejected-token"}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"], "captcha verification failed");
    }

    #[tokio::test]
    async fn wrong_or_missing_action_is_rejected() {
        let url = spawn_provider().await;
        for token in ["wrong-action", "missing-action"] {
            let config = TurnstileConfig::new("test-secret").with_verify_url(url.clone());
            let (status, _) = post_request(
                config,
                json!({"email": "user@example.test", "token": token}),
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "token {token}");
        }
    }

    #[tokio::test]
    async fn provider_failure_returns_502() {
        let config =
            TurnstileConfig::new("test-secret").with_verify_url("http://127.0.0.1:1/siteverify");
        let (status, body) = post_request(
            config,
            json!({"email": "user@example.test", "token": "valid-token"}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_GATEWAY);
        assert_eq!(body["error"], "captcha provider unavailable");
    }
}
