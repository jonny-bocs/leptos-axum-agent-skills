---
name: axum-turnstile
description: "Add and review Cloudflare Turnstile server-side verification in an Axum app: client widget token flow, Siteverify request and checks, typed errors, safe secrets, rate limits, test keys or local mocks, and honest notes about availability and bot limits. Use when adding CAPTCHA or bot protection before email, login, registration, or other abusable actions."
---

# Cloudflare Turnstile in Axum

Use this skill when adding bot protection to an Axum endpoint for login, registration, password reset, email codes, or contact forms.

## 1. Security model

- The browser widget returns a short-lived, single-use **token**. The server must verify it with Cloudflare **Siteverify** before doing the protected action (sending an email, creating an account, etc.).
- Never trust a client-side "verified" flag or a token alone. A bot can call the endpoint directly without rendering the widget.
- Keep `TURNSTILE_SECRET_KEY` on the server only (environment variable or secret manager). Expose only `TURNSTILE_SITE_KEY` to the frontend via a config endpoint or server-rendered data.
- Fail closed: if the secret is missing or Siteverify is unreachable, return `503`/`502` and do not send the email or create the account. Do not log the token, secret, or raw provider response bodies.
- Do not add a second custom "I am not a robot" checkbox in front of Turnstile. Turnstile's Managed widget already shows its own checkbox/challenge when Cloudflare decides interaction is needed; forcing a custom checkbox creates double interaction and does not add real security.
- Turnstile cannot be configured to always show its checkbox/challenge. Managed mode adapts to risk. Do not promise a mandatory puzzle; if a product truly requires a visible challenge for everyone, that is a different provider or widget mode, not a Turnstile setting.
- Availability risk: loading `challenges.cloudflare.com` can fail on some networks/countries or with strict blockers. Decide consciously whether to fail closed or offer a documented fallback; never silently disable verification.

## 2. Axum endpoint flow

1. Parse the JSON request with `token: Option<String>` and the email/action fields.
2. Validate basic input (email shape, token non-empty, token length cap such as 4096) and reject bad input with `400` before calling external services.
3. Apply a rate limit (see the `axum-rate-limit` skill) before expensive work. Keep per-email and per-IP limits; do not rely on CAPTCHA alone.
4. Send the Siteverify POST with `secret` and `response` (optional `remoteip`). A JSON or form request body is accepted by Cloudflare; use `reqwest` with a timeout around 10 seconds.
5. Require the provider HTTP status to be success, parse `{"success": true, "action": "...", ...}`, and verify the `action` you configured on the widget if you use one.
6. Only after verification succeeds, send the email or continue the flow. A failed/expired/reused token must stop here.
7. Return typed JSON errors with safe messages:

- `400` missing/invalid/rejected token or action mismatch;
- `502` Siteverify network error or non-success HTTP response;
- `503` Turnstile is not configured on the server.

## 3. Frontend notes (Leptos/WASM or plain JS)

- Load the official script once (`https://challenges.cloudflare.com/turnstile/v0/api.js?render=explicit`), render into a stable element with `execution: "render"` and `appearance: "always"` for a visible Managed widget, and keep the token in component state via a callback/event.
- Disable the protected submit button until a token exists. Reset the widget after every submit attempt (success or failure) because tokens are single-use.
- If the modal is mounted/unmounted by the framework, keep the widget container in the DOM or re-render the widget when the modal opens; never leave a stale widget id.
- Pass the token in the request body as a separate field. Clear the token in memory after sending it.
- Test with Cloudflare test keys or a local Siteverify mock; test keys and current validation details are documented at <https://developers.cloudflare.com/turnstile/troubleshooting/testing/>.

## 4. Verification checklist

- Valid token → protected action runs once and provider receives the expected `secret` and `response`.
- Missing, malformed, rejected, expired, or reused token → no email/account created and a safe error is returned.
- Wrong `action` when an action is configured → rejected.
- Siteverify network failure/non-2xx → `502`/`503` and no side effect.
- Server logs/responses never contain the token, secret, or personal data.
- Add unit/integration tests with a local mock server plus a browser check that the widget renders before the email field and that the submit button is disabled until the token arrives.

See [`examples/axum-turnstile`](../../examples/axum-turnstile) for a compiling Axum state/router/handler implementation with mock-provider tests.
