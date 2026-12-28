---
name: leptos-axum-auth
description: "Add and review cookie-based authentication in a Leptos SSR/hydration + Axum app: Argon2id passwords, opaque session cookies, server-side guards for pages and APIs, logout, CSRF notes, and Playwright checks. Use for login/register/logout, session middleware, auth extractors, or protecting SSR routes and JSON endpoints."
---

# Cookie authentication for Leptos + Axum

Use this skill when adding login, registration, logout, sessions, or route protection to a Leptos SSR app served by Axum.

## 1. Model

- Browser holds only an opaque session token in a cookie. Never put user data, roles, password hashes, or JWTs with secrets in the cookie.
- Server stores the session: in production store a hash of the token (for example SHA-256) with user id, expiry, and revocation state in the database.
- Passwords are hashed with **Argon2id** (`argon2` crate, `Argon2::default()`), never stored or logged in plain text.
- Session cookie attributes: `HttpOnly`, `SameSite=Lax` (or stricter), `Path=/`, and `Secure` on HTTPS production. Add `Max-Age`/`Expires` consistently with server-side expiry.
- The example [`examples/axum-cookie-auth`](../../examples/axum-cookie-auth) shows an in-memory Axum version. It intentionally omits `Secure` so it works on localhost HTTP; production must set it and use a real database.

## 2. Axum routes and middleware

A small, clear API surface works well:

- `POST /api/register` — validate email/password on the server; hash password in `spawn_blocking` (Argon2 is CPU-heavy); reject duplicates without leaking internals.
- `POST /api/login` — verify password; create a random token from a CSPRNG; store session; set cookie; return the current user.
- `POST /api/logout` — revoke session server-side and clear the cookie with `Max-Age=0`.
- `GET /api/me` — return current user or `401 Unauthorized`.

Rules:

- Do not use `unwrap`/`expect`/`panic!` in handlers; return typed errors with safe messages.
- Use the same response for unknown email and wrong password (`invalid credentials`) to avoid account enumeration.
- Never log passwords, raw session tokens, cookies, or `Authorization` headers.
- Parse cookies carefully; treat malformed headers as unauthenticated.
- Use an extractor (`FromRequestParts`) or `axum::middleware::from_fn_with_state` for reusable auth; keep the authenticated user typed instead of reading tokens in every handler.
- Protect **every** `/api/*` handler that touches private data on the server. UI hiding is not authorization.
- Validate ownership server-side for each record; do not rely on IDs from the client.

## 3. Leptos SSR + hydration integration

- SSR page protection can run as Axum middleware before `leptos_routes`: unauthenticated page requests get `303 See Other` to the login page; API requests get `401 Unauthorized`.
- Pass the authenticated user to SSR via request extensions/context, not by embedding the session token in HTML.
- In hydrate/event handlers, call `/api/me` and `/api/login` with same-origin credentials so the browser sends the cookie; never read the session cookie from WASM (`HttpOnly` prevents it anyway).
- After login/logout, update the signal/store and navigate; do not assume a full page reload is required.
- Gate browser-only code (`web_sys`, `window`, `document`) behind `hydrate`; do not import server auth modules into the WASM build.
- Never import server secrets or session values into code compiled for `hydrate`: the WASM bundle is public.

## 4. CSRF and browser hardening

`SameSite=Lax` reduces cross-site POST risk but is not a complete CSRF defense. For state-changing cookie-authenticated routes:

- Verify `Origin`/`Referer` against the allowed app origin, or use a per-session CSRF token in a custom header/form field.
- Do not combine wildcard CORS with credentials; allow only known origins.
- Set a body size limit and timeouts for login/register requests; consider rate limiting login attempts.

## 5. Verification

Automated tests should cover:

1. Register → login with wrong password (`401`) → login with correct password (`200` + `Set-Cookie` with `HttpOnly` and `SameSite`).
2. `/api/me` without cookie → `401`; with cookie → `200` and the user's email.
3. Logout → cookie cleared (`Max-Age=0`) → old cookie rejected (`401`).
4. Response bodies and logs contain no password hashes, tokens, or secrets.
5. For UI: Playwright logs in through the real form, checks the protected page loads, reloads the page (session persists), logs out, and confirms the protected page redirects or returns `401`.

Run the workspace checks (`cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`) plus the Leptos hydrate check when UI code changes. `cargo check` alone does not prove cookies or hydration work; verify in a browser.
