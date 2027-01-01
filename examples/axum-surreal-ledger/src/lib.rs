//! SurrealDB v4 money-ledger example for Axum.
//!
//! Money is passed to SurrealDB as a bound string and cast with
//! `<decimal> $amount`; the schema stores `decimal` fields. The transfer runs
//! in one transaction with an idempotency key (`ledger.idem` UNIQUE) and
//! retries the whole transaction on `TransactionConflict`.

use std::time::Duration;

use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const MAX_ATTEMPTS: u32 = 4;
const MAX_AMOUNT_LEN: usize = 40;
const MAX_ID_LEN: usize = 64;
const MAX_IDEM_LEN: usize = 128;

const TRANSFER_SQL: &str = r#"
BEGIN TRANSACTION;
LET $amt = <decimal> $amount;
LET $from = SELECT * FROM ONLY type::record('account', $from_id);
IF $from = NONE { THROW "account not found" };
IF $from.balance < $amt { THROW "insufficient funds" };
UPDATE type::record('account', $from_id) SET balance -= $amt, version += 1;
UPDATE type::record('account', $to_id) SET balance += $amt, version += 1;
CREATE ledger SET idem = $idem, from_id = $from_id, to_id = $to_id, amount = $amt;
COMMIT TRANSACTION;
"#;

const LEDGER_BY_IDEM_SQL: &str = r#"
SELECT idem, from_id, to_id, amount FROM ledger WHERE idem = $idem LIMIT 1;
"#;

/// Configuration for the SurrealDB HTTP RPC endpoint.
#[derive(Clone, Debug)]
pub struct DbConfig {
    pub url: String,
    pub namespace: String,
    pub database: String,
    pub user: String,
    pub password: String,
}

/// Client for SurrealDB's HTTP JSON-RPC endpoint.
#[derive(Clone, Debug)]
pub struct Db {
    http: Client,
    config: DbConfig,
}

#[derive(Debug)]
enum DbError {
    Conflict,
    Thrown(String),
    Duplicate,
    Other,
}

/// A validated transfer request.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct TransferRequest {
    pub idem: String,
    pub from: String,
    pub to: String,
    pub amount: String,
}

/// Result returned to the caller.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TransferResponse {
    pub idem: String,
    pub from: String,
    pub to: String,
    pub amount: String,
    pub replayed: bool,
}

#[derive(Clone)]
struct AppState {
    db: Db,
}

#[derive(Debug, Serialize)]
struct ErrorResponse {
    error: &'static str,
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
        (
            self.status,
            Json(ErrorResponse {
                error: self.message,
            }),
        )
            .into_response()
    }
}

impl Db {
    /// Creates a client with a bounded timeout.
    pub fn new(config: DbConfig) -> Result<Self, reqwest::Error> {
        let http = Client::builder().timeout(Duration::from_secs(10)).build()?;
        Ok(Self { http, config })
    }

    async fn query(&self, sql: &str, vars: Value) -> Result<Vec<Value>, DbError> {
        let body = json!({
            "id": 1,
            "method": "query",
            "params": [sql, vars],
        });
        let response = self
            .http
            .post(format!("{}/rpc", self.config.url))
            .basic_auth(&self.config.user, Some(&self.config.password))
            .header("surreal-ns", &self.config.namespace)
            .header("surreal-db", &self.config.database)
            .header("surreal-auth-ns", &self.config.namespace)
            .header("surreal-auth-db", &self.config.database)
            .json(&body)
            .send()
            .await
            .map_err(|_| DbError::Other)?;
        if !response.status().is_success() {
            return Err(DbError::Other);
        }
        let payload: Value = response.json().await.map_err(|_| DbError::Other)?;
        let statements = payload
            .get("result")
            .and_then(Value::as_array)
            .ok_or(DbError::Other)?;

        let mut conflict = false;
        let mut thrown: Option<String> = None;
        let mut duplicate = false;
        let mut other_error = false;
        let mut values = Vec::with_capacity(statements.len());
        for statement in statements {
            let status = statement.get("status").and_then(Value::as_str);
            if status == Some("OK") {
                values.push(statement.get("result").cloned().unwrap_or(Value::Null));
                continue;
            }
            let kind = statement
                .get("details")
                .and_then(|details| details.get("kind"))
                .and_then(Value::as_str)
                .or_else(|| statement.get("kind").and_then(Value::as_str))
                .unwrap_or_default();
            let message = statement
                .get("result")
                .and_then(Value::as_str)
                .unwrap_or_default();
            match kind {
                "TransactionConflict" => conflict = true,
                "Thrown" => {
                    thrown = Some(
                        message
                            .trim_start_matches("An error occurred: ")
                            .to_string(),
                    );
                }
                "AlreadyExists" | "Index" => duplicate = true,
                "NotExecuted" | "Cancelled" => {}
                _ => other_error = true,
            }
        }
        // A retryable conflict wins over the duplicate/abort messages that may
        // accompany it in the same failed transaction.
        if conflict {
            return Err(DbError::Conflict);
        }
        if let Some(message) = thrown {
            return Err(DbError::Thrown(message));
        }
        if duplicate {
            return Err(DbError::Duplicate);
        }
        if other_error || statements.len() != values.len() {
            return Err(DbError::Other);
        }
        Ok(values)
    }

    async fn transfer(&self, request: &TransferRequest) -> Result<TransferResponse, DbError> {
        let vars = json!({
            "idem": request.idem,
            "from_id": request.from,
            "to_id": request.to,
            "amount": request.amount,
        });
        let mut attempt = 0_u32;
        loop {
            match self.query(TRANSFER_SQL, vars.clone()).await {
                Ok(_) => {
                    return Ok(TransferResponse {
                        idem: request.idem.clone(),
                        from: request.from.clone(),
                        to: request.to.clone(),
                        amount: request.amount.clone(),
                        replayed: false,
                    });
                }
                Err(DbError::Conflict) if attempt + 1 < MAX_ATTEMPTS => {
                    attempt += 1;
                    let delay_ms = 20_u64.saturating_mul(1_u64 << attempt.min(4));
                    tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                }
                Err(DbError::Conflict) => return Err(DbError::Conflict),
                Err(DbError::Duplicate) => return self.ledger_by_idem(&request.idem).await,
                Err(error) => return Err(error),
            }
        }
    }

    async fn ledger_by_idem(&self, idem: &str) -> Result<TransferResponse, DbError> {
        let values = self
            .query(LEDGER_BY_IDEM_SQL, json!({ "idem": idem }))
            .await?;
        let row = values
            .first()
            .and_then(Value::as_array)
            .and_then(|rows| rows.first())
            .ok_or(DbError::Other)?;
        let text = |key: &str| -> Result<String, DbError> {
            row.get(key)
                .and_then(Value::as_str)
                .map(str::to_string)
                .ok_or(DbError::Other)
        };
        Ok(TransferResponse {
            idem: text("idem")?,
            from: text("from_id")?,
            to: text("to_id")?,
            amount: text("amount")?,
            replayed: true,
        })
    }
}

/// Builds the Axum router.
pub fn app(db: Db) -> Router {
    Router::new()
        .route("/api/transfer", post(transfer))
        .with_state(AppState { db })
}

async fn transfer(
    State(state): State<AppState>,
    Json(request): Json<TransferRequest>,
) -> Result<Json<TransferResponse>, ApiError> {
    validate(&request).map_err(|_| ApiError::new(StatusCode::BAD_REQUEST, "invalid transfer"))?;
    match state.db.transfer(&request).await {
        Ok(result) => Ok(Json(result)),
        Err(DbError::Thrown(message)) if message == "insufficient funds" => Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "insufficient funds",
        )),
        Err(DbError::Thrown(_)) => Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "transfer rejected",
        )),
        Err(DbError::Conflict) => Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "transaction conflict, try again",
        )),
        Err(DbError::Duplicate | DbError::Other) => Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "database unavailable",
        )),
    }
}

fn validate(request: &TransferRequest) -> Result<(), ()> {
    if request.idem.is_empty()
        || request.idem.len() > MAX_IDEM_LEN
        || request
            .idem
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(());
    }
    for id in [&request.from, &request.to] {
        if !valid_id(id) {
            return Err(());
        }
    }
    if request.from == request.to || !valid_amount(&request.amount) {
        return Err(());
    }
    Ok(())
}

fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_ID_LEN
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Accepts a positive plain decimal string with at most 28 fractional digits.
fn valid_amount(value: &str) -> bool {
    if value.is_empty() || value.len() > MAX_AMOUNT_LEN || !value.is_ascii() {
        return false;
    }
    let (whole, fraction) = match value.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (value, None),
    };
    if whole.is_empty() || !whole.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    if whole.len() > 18 {
        return false;
    }
    if let Some(fraction) = fraction
        && (fraction.is_empty()
            || fraction.len() > 28
            || !fraction.bytes().all(|b| b.is_ascii_digit()))
    {
        return false;
    }
    value.bytes().any(|b| b.is_ascii_digit() && b != b'0')
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use axum::routing::post as axum_post;
    use std::sync::{Arc, Mutex};
    use tower::ServiceExt;

    type Handler = Arc<dyn Fn(Value) -> Value + Send + Sync>;

    async fn mock_db(handler: Handler) -> Db {
        let app = Router::new().route(
            "/rpc",
            axum_post(move |Json(body): Json<Value>| {
                let handler = handler.clone();
                async move { Json(handler(body)) }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock db");
        let addr = listener.local_addr().expect("mock db address");
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Db::new(DbConfig {
            url: format!("http://{addr}"),
            namespace: "test".into(),
            database: "test".into(),
            user: "root".into(),
            password: "test-password".into(),
        })
        .expect("build db client")
    }

    fn ok_response() -> Value {
        json!({"id": 1, "result": [{"status": "OK", "result": null}]})
    }

    fn statement_error(kind: &str, message: &str) -> Value {
        json!({
            "id": 1,
            "result": [
                {"status": "OK", "result": null},
                {"status": "ERR", "kind": "Query", "details": {"kind": kind}, "result": message}
            ]
        })
    }

    async fn send(app: &Router, body: Value) -> (StatusCode, Value) {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/transfer")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .expect("build request"),
            )
            .await
            .expect("router response");
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("read body");
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    fn request() -> Value {
        json!({
            "idem": "tx-1",
            "from": "alice",
            "to": "bob",
            "amount": "12.34"
        })
    }

    #[test]
    fn amount_validation_rejects_non_positive_and_malformed_values() {
        assert!(valid_amount("0.01"));
        assert!(valid_amount("12.34"));
        assert!(valid_amount("100"));
        assert!(!valid_amount("0"));
        assert!(!valid_amount("0.00"));
        assert!(!valid_amount("-1.00"));
        assert!(!valid_amount("+1.00"));
        assert!(!valid_amount("1e3"));
        assert!(!valid_amount("1."));
        assert!(!valid_amount(".5"));
        assert!(!valid_amount("1.123456789012345678901234567890"));
    }

    #[tokio::test]
    async fn transfer_retries_whole_transaction_on_conflict() {
        let calls = Arc::new(Mutex::new(Vec::<Value>::new()));
        let seen = calls.clone();
        let db = mock_db(Arc::new(move |body| {
            let mut calls = seen.lock().expect("lock calls");
            calls.push(body);
            if calls.len() == 1 {
                statement_error(
                    "TransactionConflict",
                    "Cannot COMMIT: Transaction conflict: Write conflict, retry the transaction",
                )
            } else {
                ok_response()
            }
        }))
        .await;

        let (status, body) = send(&app(db), request()).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["amount"], "12.34");
        assert_eq!(body["replayed"], false);

        let calls = calls.lock().expect("lock calls");
        assert_eq!(calls.len(), 2, "conflict must retry the transaction once");
        for call in calls.iter() {
            let sql = call["params"][0].as_str().expect("sql");
            assert!(sql.contains("BEGIN TRANSACTION"));
            assert!(sql.contains("COMMIT TRANSACTION"));
            assert!(sql.contains("LET $amt = <decimal> $amount"));
            assert!(
                !sql.contains("12.34"),
                "amount must be bound, not interpolated"
            );
            assert_eq!(call["params"][1]["amount"], "12.34");
        }
    }

    #[tokio::test]
    async fn duplicate_idempotency_key_returns_original_transfer() {
        let db = mock_db(Arc::new(|body| {
            let sql = body["params"][0].as_str().unwrap_or_default();
            if sql.contains("SELECT idem") {
                json!({
                    "id": 1,
                    "result": [{
                        "status": "OK",
                        "result": [{
                            "idem": "tx-1",
                            "from_id": "alice",
                            "to_id": "bob",
                            "amount": "12.34"
                        }]
                    }]
                })
            } else {
                statement_error(
                    "Index",
                    "Database index `ledger_idem` already contains 'tx-1'",
                )
            }
        }))
        .await;

        let (status, body) = send(&app(db), request()).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["replayed"], true);
        assert_eq!(body["amount"], "12.34");
    }

    #[tokio::test]
    async fn insufficient_funds_is_not_retried() {
        let calls = Arc::new(Mutex::new(0_u32));
        let counter = calls.clone();
        let db = mock_db(Arc::new(move |_| {
            *counter.lock().expect("lock counter") += 1;
            statement_error("Thrown", "An error occurred: insufficient funds")
        }))
        .await;

        let (status, body) = send(&app(db), request()).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body["error"], "insufficient funds");
        assert_eq!(*calls.lock().expect("lock counter"), 1);
    }

    #[tokio::test]
    async fn invalid_request_never_calls_database() {
        let calls = Arc::new(Mutex::new(0_u32));
        let counter = calls.clone();
        let db = mock_db(Arc::new(move |_| {
            *counter.lock().expect("lock counter") += 1;
            ok_response()
        }))
        .await;

        let mut bad = request();
        bad["amount"] = json!("-5.00");
        let (status, body) = send(&app(db), bad).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"], "invalid transfer");
        assert_eq!(*calls.lock().expect("lock counter"), 0);
    }
}
