---
name: axum-rate-limit
description: "Design and review rate limiting for Axum endpoints: per-IP, per-email, and global limits, safe proxy IP extraction, in-memory versus shared storage, typed 429 errors, lock discipline, and tests. Use for login, OTP/email-code, registration, password-reset, and other abusable endpoints."
---

# Rate limiting in Axum

Use this skill when an endpoint sends email/SMS, creates accounts, checks codes, or is otherwise worth abusing.

## 1. Pick the keys and budgets

- Limit **multiple dimensions**: per IP (stops one host spraying many emails), per target (email/account, stops targeting one inbox or brute-forcing a code), and a sensible global ceiling if email/API costs matter.
- Separate tighter limits for expensive or security-sensitive actions: e.g. one request-code email per address per 60 seconds, a small hourly cap per address, and a short code lifetime with limited verification attempts.
- Return `429 Too Many Requests` with a generic safe message (optionally `Retry-After`). Do not reveal whether an email exists; use the same wording for unknown and known addresses.
- Rate limits are not a captcha replacement and a captcha is not a rate-limit replacement. Use both for public email/login flows.

## 2. Getting the client IP safely in Axum

- If Axum is bound to loopback behind a trusted reverse proxy (pingap/nginx/Cloudflare), it may forward `CF-Connecting-IP`, `X-Real-IP`, or `X-Forwarded-For`. Read them only when the proxy overwrites/cleans client-supplied copies and the origin is not directly reachable.
- If Axum is directly exposed, do **not** trust forwarding headers; use `ConnectInfo<SocketAddr>` (`into_make_service_with_connect_info`) or a trusted proxy layer.
- Validate/normalize the extracted value, cap its length, and never use it as a filesystem path or log raw personal data unnecessarily.
- Add tests for header precedence and spoofing assumptions.

## 3. In-memory limiter shape

A small single-process limiter is enough for one instance:

- Store `Mutex<HashMap<String, Vec<Instant>>>` or `VecDeque<Instant>`; prune expired timestamps on every check and drop empty keys so memory is bounded.
- Compute with `Instant::now()` and `saturating_duration_since`; avoid wall-clock time for windows.
- Keep the lock scope tiny and never hold a `MutexGuard` across `.await`.
- Do not call `unwrap()` on `lock()` in handlers; treat a poisoned lock as unavailable (`503`/fail closed) or handle it explicitly.
- Clone the key string only when storing; check limits **before** calling captcha verification or external services to reduce abuse cost.
- For multi-instance deployments, move counters to shared storage (database/Redis) with atomic increment/expiry; in-memory limits reset on restart and are per process.

## 4. Database-backed limits (OTP/email)

- For per-email code requests, storing timestamps/counters alongside the pending code lets you enforce cooldown and hourly caps atomically.
- Use unique keys and clear expiry checks; delete or expire old pending records so abandoned requests cannot lock an address forever (or keep a separate rolling counter record).
- Verification attempts must be incremented atomically on failure and capped; never allow unlimited guesses.

## 5. Verification checklist

- Test the boundary: exactly N requests allowed, N+1 returns `429`, and requests pass again after the window advances.
- Test different keys do not block each other, and test concurrency/parallel requests for critical limits.
- Verify proxy headers are only trusted in the intended deployment topology.
- Include a unit test for limiter pruning/window behavior and an integration test for the endpoint's `429` response.
- Document the limits and storage choice near the endpoint; if limits reset on restart or are per-instance, say so.

Related skill: [`axum-turnstile`](../axum-turnstile/SKILL.md) for the server-verified captcha layer.
