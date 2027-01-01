---
name: surrealdb
description: "Use SurrealDB v4 safely from Rust/Axum: decimal money literals and bound parameters, schemafull tables and indexes, single-transaction money operations with idempotency and conflict retries, snapshot-isolation rules, LIVE SELECT pitfalls, and verifying stored types. Checks the exact version first because 3.x/4.x syntax differs."
---

# SurrealDB v4 with Rust and Axum

Use this skill when writing SurrealQL, schema files, database helpers, money/ledger code, or live queries for a Rust service backed by SurrealDB.

## 1. Check the version and target v4 syntax

1. Read the server version (`surreal version` or `GET /version`) and the Rust client version in `Cargo.toml` / `Cargo.lock` (this repository was checked against SurrealDB `4.1.x` and the `surrealdb` crate `4.1.x`).
2. Do not copy 2.x/3.x examples. In v4:
   - `type::thing(...)` is `type::record(...)`; `rand::guid()` is `rand::id()`; `::is::`/`::from::` are `::is_`/`::from_`.
   - `COMPUTED` fields replace `<future>`; `FULLTEXT`/`HNSW` replace older `SEARCH`/`MTREE` syntax.
   - `LET` cannot be a branch of `IF ... THEN ... END`; use a block: `IF cond { ... }`.
   - Without `ORDER BY`, result order is not defined. Add `ORDER BY` when order matters.
   - `RETURN` inside `BEGIN ... COMMIT` does not end the transaction in 4.0+; use a block `{ ... RETURN ...; }` or `THROW` to abort.
3. Verify syntax with `surreal validate` / `surreal db validate` against a file, or run it on a throwaway in-memory server before shipping.

## 2. Money, decimals and parameters

- `1.5` in SurrealQL is a **float**; `1.5dec` is a **decimal**. For prices, balances, volumes and rates use `decimal` fields and `dec` literals or `<decimal> $amount` casts.
- Prefer the `dec` suffix over `<decimal>3.8888` (the suffix parses directly; a cast first creates a float). A decimal holds up to 28 fractional digits; more is a parse error.
- Define schemafull fields: `DEFINE FIELD IF NOT EXISTS balance ON account TYPE decimal;` and keep currency next to the amount.
- Pass values as bound parameters (`$amount`, `$from_id`), never with `format!`/string interpolation. Bind record ids with `type::record('account', $id)` when the table is dynamic.
- In Rust, money is `rust_decimal::Decimal` (or integer minor units), never `f32`/`f64`. Reject zero, negative and over-limit amounts before touching the database.
- Over plain JSON RPC (`POST /rpc` with `application/json`) a JSON number may be guessed as int/float; cast with `<decimal> $amount` in the query or send CBOR decimals (tag 10 / string) like the official SDK does.
- Prove the stored type in a test: `SELECT type::of(balance) AS t FROM account;` must return `"decimal"`, not `"float"` or `"string"`.

## 3. One money operation = one transaction

Each statement is its own transaction by default. Group a transfer and its ledger entry explicitly:

```surql
BEGIN TRANSACTION;
LET $amt = <decimal> $amount;
LET $from = SELECT * FROM ONLY type::record('account', $from_id);
IF $from = NONE { THROW "account not found" };
IF $from.balance < $amt { THROW "insufficient funds" };
UPDATE type::record('account', $from_id) SET balance -= $amt, version += 1;
UPDATE type::record('account', $to_id) SET balance += $amt, version += 1;
CREATE ledger SET idem = $idem, from_id = $from_id, to_id = $to_id, amount = $amt;
COMMIT TRANSACTION;
```

- Check every statement result, not just the HTTP status: `/sql` and `/rpc` return HTTP 200 with per-statement `status: "ERR"` and a `kind`/`details` object. A failed statement aborts the transaction and later statements return `NotExecuted`/`Cancelled`; treat the whole call as failed.
- `THROW` rolls back the whole transaction; use it for business-rule failures (insufficient funds, missing account).
- A `UNIQUE` index is the idempotency key: `DEFINE INDEX IF NOT EXISTS ledger_idem ON ledger FIELDS idem UNIQUE;`. On retry the duplicate insert fails with `AlreadyExists`/`Index` (`Database index ... already contains ...`); return the original result or a conflict instead of applying the transfer twice.
- Snapshot isolation: concurrent transactions do not block; when two write the same record or unique index key, the later `COMMIT` fails with `TransactionConflict` (`-32009`, message contains `Transaction conflict ... can be retried`). Retry the **whole** transaction with bounded attempts and jitter; never retry only one statement. If the transaction also writes the account record (balance/version), the write itself participates in conflict detection.
- For read-then-decide invariants on records the transaction does not write, use `SELECT ... FOR UPDATE` inside the transaction (it registers the record for the commit-time conflict check). It takes no locks and fails at `COMMIT`, so retry the whole transaction.
- Call external services (payments, mail, broker) outside retried transactions. Keep transactions short and touch few keys.

## 4. Schema, indexes and verification

- Use idempotent DDL in `schema.surql`: `DEFINE TABLE IF NOT EXISTS ... SCHEMAFULL;`, `DEFINE FIELD IF NOT EXISTS ...`, `DEFINE INDEX IF NOT EXISTS ...`.
- Add indexes for the fields used in hot `WHERE`/`ORDER BY` queries (trader key, day/period, foreign ids). Check they exist with `INFO FOR TABLE account;`.
- Unique indexes are keys for conflict detection; `INSERT IGNORE` / `ON DUPLICATE KEY UPDATE` are concurrency-safe but may still raise a retryable conflict on concurrent commit.
- Tests should cover: stored decimal type (`type::of`), rejected zero/negative/over-limit amounts, rollback on insufficient funds, duplicate idempotency key rejected, and a retry after a simulated `TransactionConflict`.
- Local test DBs only (`127.0.0.1` on a temporary port or dev `:8001`); never point tests at production `:8000`.

## 5. LIVE SELECT and real-time updates

- `LIVE SELECT * FROM table;` requires the table to exist and only notifies after a transaction commits.
- Subscribe to a **small event/queue table** (for example `panel_event` written once per batch in the same transaction as the data), not to high-volume trade/position tables. A busy table can produce thousands of notifications per second; the WebSocket notification queue (`SURREAL_WEBSOCKET_RESPONSE_CHANNEL_SIZE`, default 100) overflows and the server closes the connection instead of dropping notifications (observed close code `1013`, `Notifications were produced faster than this connection read them`).
- Use `LIVE SELECT id FROM ...` or `LIVE SELECT VALUE ...` when the full record is not needed; filter with `WHERE` and `$event` (`'CREATE'|'UPDATE'|'DELETE'`) when appropriate.
- In the client, coalesce notifications (for example a 250–300 ms window), reconnect with backoff, and keep a periodic polling fallback. `LIVE SELECT` in Community works per node (single-node deployments).
- Do not send raw notification payloads to users who may not see them; filter by role on the server.

## 6. Rust client notes

- Official crate `surrealdb` 4.1.x (requires a recent Rust toolchain; check `Cargo.lock`). Enable only needed features: `default-features = false, features = ["protocol-http", "protocol-ws"]`, or `kv-mem` only for local tests.
- `db.query(sql).bind(("amount", amount)).await?` returns `IndexedResults`; `.check()?` surfaces per-statement errors, `.take(0)?` reads typed rows. Do not ignore an `Ok` response without checking statement errors.
- For lightweight services, raw HTTP `/rpc` (`{"id":1,"method":"query","params":[sql, vars]}`) with basic auth and `Surreal-NS`/`Surreal-DB` headers works without the SDK; still check every statement's `status`.
- Keep secrets in environment variables; never log passwords, tokens or raw personal data. Set connect and query timeouts.

## 7. Verification checklist

- [ ] Schema applies idempotently on a fresh in-memory server (`surreal db start --user root --pass root memory`).
- [ ] `type::of(amount)` is `"decimal"`; no float/string amounts.
- [ ] Transfer writes account balance/version and ledger row in one transaction; insufficient funds leaves balances unchanged.
- [ ] Duplicate idempotency key does not apply the transfer twice.
- [ ] Retry on `TransactionConflict` reruns the whole transaction; permanent errors are not retried.
- [ ] LIVE SELECT watches a small event table and the client coalesces/reconnects.

See [`examples/axum-surreal-ledger`](../../examples/axum-surreal-ledger) for a compiling Axum example with a `schema.surql`, an HTTP JSON-RPC helper, transaction retry on `TransactionConflict`, and mock-server tests.
