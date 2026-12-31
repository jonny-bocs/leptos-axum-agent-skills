---
name: axum-passwordless-auth
description: "Add and review passwordless email authentication in an Axum app: email codes and magic links, SHA-256 hashes instead of stored secrets, short-lived single-use challenges, 30-day sessions, Turnstile verification, per-email and per-IP limits, enumeration-safe responses, and end-to-end tests. Use when removing passwords or adding code/link sign-in for login and registration."
---

# Passwordless email auth in Axum

Use this skill when login and registration should work with an email code or magic link instead of a password.

## 1. Security model

- One flow handles both login and signup: user enters email, receives a 6-digit code and a link, and proves email ownership with either one.
- **Never store raw codes, magic-link tokens, or session tokens.** Store only SHA-256 hashes (or keyed hashes) in the database. The raw value exists only in the email or the user's cookie.
- Codes and links are single-use, expire quickly (10 minutes is a good default), and have an attempt limit for codes (for example 5 tries).
- Magic links are **POST-verified** on a small confirmation page with a POST form, not consumed by a naked `GET`. Email scanners and link preview bots prefetch GET URLs and can burn one-time tokens or sign people in unexpectedly.
- Return the same generic response for existing and unknown emails: "If the address is valid, a sign-in email has been sent." Do not reveal whether an account exists.
- Keep admin approval or other authorization gates separate from authentication: proving an email address does not automatically grant access to a private panel.
- No `unwrap`/`expect`/`panic!` in request code; return typed `4xx/5xx` errors. Never log raw codes, tokens, cookies, secrets, or personal data.
- If Turnstile/captcha protects sending email, verify the token server-side before creating a challenge or calling the mail provider (see the `axum-turnstile` skill). Do not add a duplicate custom checkbox in front of Turnstile.

## 2. Challenge lifecycle

1. `POST /api/auth/request` receives `{ email, turnstile_token? }`.
2. Validate/normalize email (`trim().to_lowercase()`), enforce per-IP and per-email rate limits (for example 10 requests per IP per 10 minutes, 60-second resend cooldown, 5 emails per hour per address), and verify Turnstile. Check the rate limit **before** calling Siteverify so one client cannot generate unbounded outbound provider requests.
3. Generate a random 6-digit code and a 32-byte random hex link token. Store `code_hash`, `link_token_hash`, `expires_at`, `attempts: 0`, and resend-window counters.
4. Send the email outside locks and outbound transactions. If the mail provider fails, delete the pending challenge so the user can retry; never leave an unsent code active.
5. `POST /api/auth/verify` accepts `{ email, code }`: check expiry and attempts, compare hashes, consume the challenge once, then create/find the user and a session.
6. `GET /auth/link?token=...` validates the token shape and returns an HTML page with a POST form to `/auth/link/verify`; the POST consumes the hash, creates the session, and redirects.
7. Reject reused, expired, malformed, and already-consumed links/codes with the same generic error. If either code or link succeeds, invalidate the whole pending challenge.

## 3. Sessions and cookies

- Generate a random 32-byte session token (hex/base64url); store only its hash as the session key.
- Session lifetime: 30 days for a convenient persistent login, or 7 days for a shorter window. Use one constant and the same value in the database expiry and cookie `Max-Age`.
- Cookie attributes: `HttpOnly; SameSite=Lax; Path=/; Max-Age=2592000; Secure` in production. Only omit `Secure` for local HTTP tests.
- `POST /api/auth/logout` deletes the session record and returns a clearing cookie (`Max-Age=0`).
- Middleware/guards protect private routes and API endpoints server-side; do not rely on hiding UI.

## 4. Hashing and tokens checklist

- Email code: `SHA-256("login:" + email + ":" + code)` or an HMAC with a server secret; store the hex hash.
- Magic link token: random 256-bit hex; store `SHA-256(token)`. Validate token format (64 hex chars) before HTML embedding to prevent XSS.
- Session token: random 256-bit hex; store `SHA-256(token)`; look up by hash on each request and expire it.
- Turnstile token: short-lived single-use provider token; verify with Siteverify on the server; never store it.
- Use parameterized queries in a real database, bind values, and keep hashing/verification code small and tested.

## 5. Verification checklist

- Missing/invalid Turnstile token → no email sent; valid token → one email with code and link.
- Generic response does not reveal whether the email exists.
- Wrong code increments attempts; expired/reused code is rejected; correct code creates a 30-day `HttpOnly`/`SameSite=Lax`/`Secure` cookie.
- `GET /auth/link` returns a POST form; POST succeeds once; reusing the link fails without a new cookie.
- Logout clears the cookie and invalidates the session server-side.
- Resend cooldown and per-IP limit return `429`; rate limits are tested with mock providers on loopback ports only.
- Browser/API tests cover both code and link flows before claiming done.

See [`examples/axum-passwordless-auth`](../../examples/axum-passwordless-auth) for a compiling in-memory Axum implementation with a mock Siteverify server, a memory mail sink, and flow/rate-limit tests.
