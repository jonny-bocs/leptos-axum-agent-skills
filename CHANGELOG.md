# Changelog

## Unreleased

- Added `SIGTERM` handling to graceful shutdown in `examples/axum-surreal-ledger`, matching the documented Axum shutdown pattern.
- Added `surrealdb` skill for SurrealDB v4: decimal money literals and parameters, schemafull tables/indexes, single-transaction transfers with `UNIQUE` idempotency keys and `TransactionConflict` retries, `FOR UPDATE`, and LIVE SELECT notification-queue pitfalls.
- Added `examples/axum-surreal-ledger` with `schema.surql`, an HTTP JSON-RPC helper, whole-transaction conflict retries, duplicate-key replay, and tests; schema validated with SurrealDB 4.1.5.
- Extended the `leptos` skill with keyed `<For>` lists and `on_cleanup` for `window_event_listener`; added a keyed list to `examples/leptos-ssr-minimal`.
- Enforced the per-IP rate limit before Turnstile Siteverify in `examples/axum-passwordless-auth`, added a regression test, and clarified the order in `axum-passwordless-auth` skill.
- Added `SIGTERM` handling to graceful shutdown in `examples/axum-health` and `examples/leptos-ssr-minimal`, and documented the pattern in the `axum` skill.

## 0.4.0 — 2026-12-28

- Added `axum-passwordless-auth` skill: passwordless email code and magic-link login, hashed codes/tokens, short-lived single-use challenges, 30-day sessions, Turnstile verification, enumeration-safe responses, and per-IP/per-email limits.
- Added `examples/axum-passwordless-auth` with an in-memory Axum router, mock Turnstile Siteverify server, memory mail sink, and flow/rate-limit tests.
- Changed the scheduled maintenance task to run daily when there is a useful change to publish.

## 0.3.0 — 2026-12-28

- Added `axum-turnstile` skill and `examples/axum-turnstile` with mock-provider tests for server-side captcha verification.
- Added `axum-rate-limit` skill covering per-IP, per-email, and global limits, proxy IP trust, and verification.
- Added GitHub issue forms, a pull request template, and updated maintenance documentation.

## 0.2.0 — 2026-12-28

- Added `leptos-axum-auth` skill: cookie sessions, Argon2id, SSR/API guards, CSRF notes, and browser checks.
- Added `examples/axum-cookie-auth` covering register, login, logout, `/api/me`, cookie flags, and tests.

## 0.1.0 — 2026-12-28

- Initial release: `leptos` and `axum` community skills.
- Added minimal Axum health example with loopback guard and test.
- Added minimal Leptos SSR + hydration example.
- Added CI, skill validation, and weekly dependency update workflow.
