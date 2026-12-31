---
name: axum
description: "Build, review, and test Axum 0.8 HTTP services in Rust: routers, handlers, extractors, state, middleware, errors, graceful shutdown, and loopback tests. Use when working with Axum routes, tower layers, JSON APIs, health checks, or Tokio servers."
---

# Axum 0.8 HTTP services

Use this checklist when writing or reviewing an Axum service.

## 1. Version and basic shape

Check the `axum` version in `Cargo.toml` / `Cargo.lock` first. In Axum 0.8:

- Path parameters use braces: `/users/{id}`, not `/users/:id`.
- Build the app as `Router::new().route("/healthz", get(healthz)).with_state(state)`.
- Serve with `axum::serve(listener, app)` and add `.with_graceful_shutdown(...)`.
- Bind to loopback by default (`127.0.0.1:...`); require an explicit decision before exposing a public address.

## 2. State and extractors

- Shared state must be `Clone + Send + Sync + 'static`; use `State<T>` and `.with_state(...)`.
- Handlers return `impl IntoResponse` or a typed `Result<Json<T>, ApiError>`.
- Extractors that consume the request body (`Json`, `Form`, `Bytes`, `String`) must be last in the argument list.
- Validate input on the server and return a typed error with the correct status code (for example `400`, `401`, `403`, `404`, `409`, `422`).
- Reject zero, negative, over-limit, and malformed amounts before touching the database.
- Prefer checking required headers/cookies in middleware or extractors; do not repeat ad-hoc parsing in every handler.

## 3. Errors and secrets

- Do not use `unwrap`, `expect`, or `panic!` in request handlers. Return typed errors.
- Convert internal errors into a generic `500` response. Never include database errors, SQL, tokens, passwords, or SDK debug output in HTTP responses or logs.
- Do not leak whether a record exists to a user who is not allowed to see it: return `404` or `403` consistently with the service policy.
- Every handler that reads or changes a user's record must verify server-side that the authenticated user owns or may access it.

## 4. Middleware and limits

- Use `axum::middleware::from_fn` / `from_fn_with_state` for auth, request IDs, and access checks.
- Use `tower-http` layers for tracing, timeouts, request body limits, compression, and security headers as needed. Check the exact feature flags in `Cargo.toml`.
- Set `DefaultBodyLimit` explicitly for JSON/upload endpoints; never accept unbounded bodies.
- CORS: allow only known origins; never combine wildcard origins with credentials.
- Do not hold locks, DB transactions, or open streams across unrelated `.await` points if avoidable.

## 5. Health checks and startup

- `/healthz` should return an empty `200 OK` when ready and an empty `503 Service Unavailable` when a dependency is unavailable; do not expose internal error text in the response.
- Fail fast on invalid configuration before binding the socket.
- Shut down gracefully on `Ctrl+C` and `SIGTERM`; give in-flight requests a bounded drain. `tokio::signal::ctrl_c()` alone misses `SIGTERM`, which is what systemd/Docker send on stop:

```rust
#[cfg(unix)]
async fn shutdown_signal() {
    use tokio::signal::unix::{SignalKind, signal};

    match signal(SignalKind::terminate()) {
        Ok(mut terminate) => {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = terminate.recv() => {}
            }
        }
        Err(_) => {
            let _ = tokio::signal::ctrl_c().await;
        }
    }
}
```

- Keep startup logs free of secrets.

## 6. Testing HTTP handlers

- Test routers in-process when possible, or start a real server on `127.0.0.1:0` and stop it with a `oneshot` shutdown signal.
- Always await server shutdown and leave no stray processes or bound ports.
- Use `.no_proxy()` with `reqwest::Client` in local tests if proxy environment variables are present.
- Assert both status code and response body; verify error bodies contain no secrets.
- Use a stub/fake database or temporary loopback service instead of a shared dev/prod database when testing failure paths.

Minimal test shape:

```rust
use axum::{body::Body, http::{Request, StatusCode}};
use tower::ServiceExt;

#[tokio::test]
async fn healthz_returns_ok() {
    let response = crate::app()
        .oneshot(Request::builder().uri("/healthz").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}
```

## 7. Verification

Run `cargo check`, `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace`. Confirm no test server is left running and no production ports or databases were touched.
