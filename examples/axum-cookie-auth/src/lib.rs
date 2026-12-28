use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use argon2::{
    Argon2,
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
};
use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use rand::RngCore;
use serde::{Deserialize, Serialize};

const SESSION_COOKIE: &str = "session";

#[derive(Clone, Default)]
pub struct AppState {
    users: Arc<RwLock<HashMap<String, StoredUser>>>,
    sessions: Arc<RwLock<HashMap<String, String>>>,
}

#[derive(Clone)]
struct StoredUser {
    email: String,
    password_hash: String,
}

#[derive(Deserialize)]
pub struct AuthRequest {
    email: String,
    password: String,
}

#[derive(Serialize)]
struct MessageResponse {
    message: &'static str,
}

#[derive(Serialize)]
struct MeResponse {
    email: String,
}

pub fn app(state: AppState) -> Router {
    Router::new()
        .route("/api/register", post(register))
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/me", get(me))
        .with_state(state)
}

async fn register(
    State(state): State<AppState>,
    Json(input): Json<AuthRequest>,
) -> Result<(StatusCode, Json<MessageResponse>), ApiError> {
    let email = normalize_email(&input.email)?;
    validate_password(&input.password)?;

    {
        let users = state
            .users
            .read()
            .map_err(|_| ApiError::Internal(InternalError::State))?;
        if users.contains_key(&email) {
            return Err(ApiError::Conflict);
        }
    }

    let password = input.password;
    let password_hash = tokio::task::spawn_blocking(move || hash_password(&password))
        .await
        .map_err(|_| ApiError::Internal(InternalError::Hash))??;

    {
        let mut users = state
            .users
            .write()
            .map_err(|_| ApiError::Internal(InternalError::State))?;
        if users.contains_key(&email) {
            return Err(ApiError::Conflict);
        }
        users.insert(
            email.clone(),
            StoredUser {
                email,
                password_hash,
            },
        );
    }

    Ok((
        StatusCode::CREATED,
        Json(MessageResponse {
            message: "registered",
        }),
    ))
}

async fn login(
    State(state): State<AppState>,
    Json(input): Json<AuthRequest>,
) -> Result<Response, ApiError> {
    let email = normalize_email(&input.email)?;
    let stored = {
        let users = state
            .users
            .read()
            .map_err(|_| ApiError::Internal(InternalError::State))?;
        users.get(&email).cloned()
    }
    .ok_or(ApiError::InvalidCredentials)?;

    let password = input.password;
    let hash = stored.password_hash;
    let valid = tokio::task::spawn_blocking(move || verify_password(&password, &hash))
        .await
        .map_err(|_| ApiError::Internal(InternalError::Hash))??;
    if !valid {
        return Err(ApiError::InvalidCredentials);
    }

    let token = random_token();
    {
        let mut sessions = state
            .sessions
            .write()
            .map_err(|_| ApiError::Internal(InternalError::State))?;
        sessions.insert(token.clone(), stored.email.clone());
    }

    let cookie = format!("{SESSION_COOKIE}={token}; HttpOnly; SameSite=Lax; Path=/");
    let mut response = Json(MeResponse {
        email: stored.email,
    })
    .into_response();
    response.headers_mut().insert(
        header::SET_COOKIE,
        cookie
            .parse()
            .map_err(|_| ApiError::Internal(InternalError::Cookie))?,
    );
    Ok(response)
}

async fn logout(State(state): State<AppState>, headers: HeaderMap) -> Result<Response, ApiError> {
    let token = session_token(&headers).ok_or(ApiError::Unauthorized)?;
    let removed = {
        let mut sessions = state
            .sessions
            .write()
            .map_err(|_| ApiError::Internal(InternalError::State))?;
        sessions.remove(token).is_some()
    };
    if !removed {
        return Err(ApiError::Unauthorized);
    }

    let cookie = format!("{SESSION_COOKIE}=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0");
    let mut response = StatusCode::NO_CONTENT.into_response();
    response.headers_mut().insert(
        header::SET_COOKIE,
        cookie
            .parse()
            .map_err(|_| ApiError::Internal(InternalError::Cookie))?,
    );
    Ok(response)
}

async fn me(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<MeResponse>, ApiError> {
    let email = authenticate(&state, &headers)?;
    Ok(Json(MeResponse { email }))
}

fn authenticate(state: &AppState, headers: &HeaderMap) -> Result<String, ApiError> {
    let token = session_token(headers).ok_or(ApiError::Unauthorized)?;
    let sessions = state
        .sessions
        .read()
        .map_err(|_| ApiError::Internal(InternalError::State))?;
    sessions.get(token).cloned().ok_or(ApiError::Unauthorized)
}

fn session_token(headers: &HeaderMap) -> Option<&str> {
    let cookies = headers.get(header::COOKIE)?.to_str().ok()?;
    cookies.split(';').find_map(|part| {
        let (name, value) = part.trim().split_once('=')?;
        (name == SESSION_COOKIE && !value.is_empty()).then_some(value)
    })
}

fn normalize_email(value: &str) -> Result<String, ApiError> {
    let email = value.trim().to_lowercase();
    if email.len() < 5
        || email.len() > 254
        || !email.contains('@')
        || email.contains(char::is_whitespace)
    {
        return Err(ApiError::InvalidInput);
    }
    Ok(email)
}

fn validate_password(value: &str) -> Result<(), ApiError> {
    if value.len() < 12 || value.len() > 256 {
        return Err(ApiError::InvalidInput);
    }
    Ok(())
}

fn hash_password(password: &str) -> Result<String, ApiError> {
    let mut salt_bytes = [0_u8; 16];
    rand::rng().fill_bytes(&mut salt_bytes);
    let salt =
        SaltString::encode_b64(&salt_bytes).map_err(|_| ApiError::Internal(InternalError::Hash))?;
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|_| ApiError::Internal(InternalError::Hash))
}

fn verify_password(password: &str, hash: &str) -> Result<bool, ApiError> {
    let parsed = PasswordHash::new(hash).map_err(|_| ApiError::Internal(InternalError::Hash))?;
    Ok(Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok())
}

fn random_token() -> String {
    let mut bytes = [0_u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[derive(Debug)]
enum InternalError {
    State,
    Hash,
    Cookie,
}

impl std::fmt::Display for InternalError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::State => "state",
            Self::Hash => "hash",
            Self::Cookie => "cookie",
        })
    }
}

#[derive(Debug)]
enum ApiError {
    InvalidInput,
    Conflict,
    InvalidCredentials,
    Unauthorized,
    Internal(InternalError),
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            Self::InvalidInput => (StatusCode::BAD_REQUEST, "invalid input"),
            Self::Conflict => (StatusCode::CONFLICT, "user already exists"),
            Self::InvalidCredentials => (StatusCode::UNAUTHORIZED, "invalid credentials"),
            Self::Unauthorized => (StatusCode::UNAUTHORIZED, "authentication required"),
            Self::Internal(error) => {
                eprintln!("internal auth error: {error}");
                (StatusCode::INTERNAL_SERVER_ERROR, "internal error")
            }
        };
        (status, Json(MessageResponse { message })).into_response()
    }
}

#[cfg(test)]
mod tests {
    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode, header},
    };
    use tower::ServiceExt;

    use super::{AppState, app};

    fn json_request(method: &str, uri: &str, body: &str) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(uri)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_owned()))
            .expect("request must build")
    }

    async fn request(
        app: &axum::Router,
        request: Request<Body>,
    ) -> (StatusCode, axum::http::HeaderMap, String) {
        let response = app
            .clone()
            .oneshot(request)
            .await
            .expect("router must respond");
        let status = response.status();
        let headers = response.headers().clone();
        let body = to_bytes(response.into_body(), 4096)
            .await
            .expect("body must be readable");
        (status, headers, String::from_utf8_lossy(&body).into_owned())
    }

    #[tokio::test]
    async fn register_login_me_logout_flow() {
        let app = app(AppState::default());

        let (status, _, _) = request(
            &app,
            json_request(
                "POST",
                "/api/register",
                r#"{"email":"owner@example.test","password":"correct horse battery staple"}"#,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);

        let (status, _, _) = request(
            &app,
            json_request(
                "POST",
                "/api/login",
                r#"{"email":"owner@example.test","password":"wrong password"}"#,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        let (status, headers, body) = request(
            &app,
            json_request(
                "POST",
                "/api/login",
                r#"{"email":"Owner@Example.Test","password":"correct horse battery staple"}"#,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("owner@example.test"));
        let cookie = headers
            .get(header::SET_COOKIE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next())
            .expect("session cookie must be set")
            .to_owned();
        assert!(
            headers[header::SET_COOKIE]
                .to_str()
                .unwrap()
                .contains("HttpOnly")
        );
        assert!(
            headers[header::SET_COOKIE]
                .to_str()
                .unwrap()
                .contains("SameSite=Lax")
        );

        let (status, _, _) = request(
            &app,
            Request::builder()
                .uri("/api/me")
                .body(Body::empty())
                .expect("request must build"),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        let (status, _, body) = request(
            &app,
            Request::builder()
                .uri("/api/me")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .expect("request must build"),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("owner@example.test"));

        let (status, headers, _) = request(
            &app,
            Request::builder()
                .method("POST")
                .uri("/api/logout")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .expect("request must build"),
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        assert!(
            headers[header::SET_COOKIE]
                .to_str()
                .unwrap()
                .contains("Max-Age=0")
        );

        let (status, _, _) = request(
            &app,
            Request::builder()
                .uri("/api/me")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .expect("request must build"),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
}
