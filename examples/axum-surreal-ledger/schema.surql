-- SurrealDB v4 schema for a small money ledger.
-- Money is always decimal; 1.5 is a float, 1.5dec is a decimal.
DEFINE TABLE IF NOT EXISTS account SCHEMAFULL;
DEFINE FIELD IF NOT EXISTS owner ON account TYPE string;
DEFINE FIELD IF NOT EXISTS balance ON account TYPE decimal;
DEFINE FIELD IF NOT EXISTS version ON account TYPE int DEFAULT 0;

DEFINE TABLE IF NOT EXISTS ledger SCHEMAFULL;
DEFINE FIELD IF NOT EXISTS idem ON ledger TYPE string;
DEFINE FIELD IF NOT EXISTS from_id ON ledger TYPE string;
DEFINE FIELD IF NOT EXISTS to_id ON ledger TYPE string;
DEFINE FIELD IF NOT EXISTS amount ON ledger TYPE decimal;

-- Idempotency key: a repeated transfer must not move money twice.
DEFINE INDEX IF NOT EXISTS ledger_idem ON ledger FIELDS idem UNIQUE;
