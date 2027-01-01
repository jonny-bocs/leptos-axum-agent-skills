# Leptos + Axum Agent Skills

Community [Agent Skills](https://agentskills.io/) for building full-stack Rust web apps with **Leptos** (SSR + hydration/WASM) and **Axum** (HTTP API, middleware, testing).

> **Community project.** These skills are not official Leptos or Axum documentation. They are practical checklists written while building a real Rust web application, with working examples kept compiling in CI.

## What is inside

| Skill | Use it when |
| --- | --- |
| [`skills/leptos/SKILL.md`](skills/leptos/SKILL.md) | You write or debug Leptos SSR/hydration code, routes, signals, server functions, or feature flags. |
| [`skills/axum/SKILL.md`](skills/axum/SKILL.md) | You build Axum routers, handlers, middleware, state, graceful shutdown, or loopback HTTP tests. |
| [`skills/leptos-axum-auth/SKILL.md`](skills/leptos-axum-auth/SKILL.md) | You add cookie login/sessions, protect SSR pages and API routes, or review auth security. |
| [`skills/axum-turnstile/SKILL.md`](skills/axum-turnstile/SKILL.md) | You add Cloudflare Turnstile or another server-verified captcha before email, login, or registration. |
| [`skills/axum-rate-limit/SKILL.md`](skills/axum-rate-limit/SKILL.md) | You add per-IP, per-email, or global limits for login, OTP, email-code, or registration endpoints. |
| [`skills/axum-passwordless-auth/SKILL.md`](skills/axum-passwordless-auth/SKILL.md) | You add passwordless email code/magic-link login, hashed codes and tokens, persistent sessions, or Turnstile-protected email sending. |
| [`skills/surrealdb/SKILL.md`](skills/surrealdb/SKILL.md) | You write SurrealDB v4 schemas, decimal money queries, transactions with idempotency/retry, or LIVE SELECT streams from Rust/Axum. |

## Tested versions

The examples pin the versions they were tested with:

- Rust 1.101, edition 2024
- Leptos `0.9.0-rc2` (`leptos`, `leptos_axum`, `leptos_meta`)
- Axum `0.8.x`
- Tokio `1.x`
- SurrealDB `4.1.x` (the `surrealdb` example and schema were checked against server `4.1.5`)

Leptos 0.9 is a release candidate and its API can change. The `leptos` skill tells the agent to read the version from `Cargo.toml` / `Cargo.lock` and verify APIs in current docs before writing code.

## Installation

### OpenChamber / OpenCode

Copy the folders under `skills/` into `~/.config/opencode/skills/`, or install the repository as a skill source:

```text
source: jonny-bocs/leptos-axum-agent-skills
selections:
  - skillDir: skills/leptos
  - skillDir: skills/axum
  - skillDir: skills/leptos-axum-auth
  - skillDir: skills/axum-turnstile
  - skillDir: skills/axum-rate-limit
  - skillDir: skills/axum-passwordless-auth
  - skillDir: skills/surrealdb
```

### Skills CLI

```bash
npx skills add jonny-bocs/leptos-axum-agent-skills --skill leptos
npx skills add jonny-bocs/leptos-axum-agent-skills --skill axum
npx skills add jonny-bocs/leptos-axum-agent-skills --skill leptos-axum-auth
npx skills add jonny-bocs/leptos-axum-agent-skills --skill axum-passwordless-auth
npx skills add jonny-bocs/leptos-axum-agent-skills --skill surrealdb
```

### Manual

Copy the `skills` folder into the skills directory used by your coding agent. Each skill is a plain Markdown file with YAML frontmatter (`name` and `description`).

## Examples

- [`examples/axum-health`](examples/axum-health) — minimal Axum server with a loopback bind guard, `/healthz`, graceful shutdown, and an in-process router test.
- [`examples/axum-cookie-auth`](examples/axum-cookie-auth) — in-memory registration/login/logout with Argon2id, opaque `HttpOnly` session cookies, and a full flow test.
- [`examples/axum-turnstile`](examples/axum-turnstile) — Axum endpoint that verifies a Cloudflare Turnstile token before continuing, with a local mock-provider test suite for accepted, rejected, wrong-action, and provider-error cases.
- [`examples/axum-passwordless-auth`](examples/axum-passwordless-auth) — in-memory passwordless email login/registration with code and magic-link flows, hashed codes/tokens, 30-day sessions, Turnstile verification, per-email and per-IP limits, and mock-provider tests.
- [`examples/axum-surreal-ledger`](examples/axum-surreal-ledger) — Axum money transfer over SurrealDB v4 HTTP JSON-RPC: decimal money bound as `<decimal> $amount`, one transaction with a `UNIQUE` idempotency key, retry on `TransactionConflict`, schema in `schema.surql`, and mock-database tests.
- [`examples/leptos-ssr-minimal`](examples/leptos-ssr-minimal) — minimal Leptos SSR + hydration app served by Axum, with a keyed `<For>` list.

Run the checks locally:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo check --manifest-path examples/leptos-ssr-minimal/Cargo.toml
cargo check --manifest-path examples/leptos-ssr-minimal/Cargo.toml \
  --target wasm32-unknown-unknown --no-default-features --features hydrate
```

## How this repository is maintained

- CI runs formatting, Clippy, tests, and both SSR and WASM checks for the examples.
- `scripts/check_skills.py` checks that each skill has valid frontmatter and referenced paths exist.
- The repository is maintained primarily for AI coding agents: concise skills, explicit tested versions, and compiling examples that CI checks.
- A scheduled daily maintenance task (if there is something useful to publish) checks open issues and pull requests, upstream Leptos/Axum releases, makes at most one small useful improvement on a branch, runs the full check suite, and opens a PR. It may squash-merge its own small safe PR after CI passes, but never pushes directly to `main`, force-pushes, deletes the repository, or creates paid resources.
- A weekly GitHub Actions workflow runs `cargo update`, verifies the examples, and opens a pull request with dependency updates. A human reviews and merges dependency updates; automation never pushes to `main`.

## Contributing

See [`CONTRIBUTING.md`](CONTRIBUTING.md). Please keep every claim testable, every code sample compiling if possible, and every version reference honest.

## License

MIT — see [`LICENSE`](LICENSE).
