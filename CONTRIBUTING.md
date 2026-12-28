# Contributing

Thanks for helping improve these community skills.

## Rules for skill changes

1. **Verify against the real version.** Check the crate version in `Cargo.toml` / `Cargo.lock` and confirm APIs in current documentation before adding a rule or snippet. Leptos release candidates change quickly.
2. **Keep examples compiling.** Update `examples/` when a snippet demonstrates an API. CI runs `cargo fmt`, `cargo clippy`, `cargo test`, and the SSR/WASM checks.
3. **Be explicit about versions.** If a rule is version-specific, say so and link to the upstream source (documentation, release notes, or issue).
4. **Do not claim official status.** These skills are community-maintained and not affiliated with the Leptos or Axum maintainers.
5. **No secrets, personal data, or business logic.** Examples must use synthetic data and local addresses only.
6. **Security first.** Do not suggest `unwrap`/`expect` in production request code, disabled TLS checks, wildcard CORS with credentials, or other unsafe defaults.

## Pull requests

- Keep one logical change per PR.
- Describe what was verified and how (`cargo test`, `cargo check`, browser check, or docs link).
- Make sure `python3 scripts/check_skills.py` passes.
- By contributing, you agree that your changes are licensed under the MIT License.
