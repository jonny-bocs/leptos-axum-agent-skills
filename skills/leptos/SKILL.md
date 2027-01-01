---
name: leptos
description: "Write, review, and debug Leptos web apps with Axum, especially SSR + hydration (WASM) projects. Use when working with Leptos components, signals, reactivity, routing, server functions, feature flags, hydration, or cargo-leptos builds. Checks the exact Leptos version first because 0.9 release candidates change APIs quickly."
---

# Leptos (SSR + hydration with Axum)

Use this checklist before changing Leptos code in a full-stack Rust project.

## 1. Check the version first

Leptos changed APIs significantly between 0.6, 0.7, 0.8, and 0.9-rc releases. Before writing code:

1. Read the pinned version in `Cargo.toml` / `Cargo.lock` (`leptos`, `leptos_axum`, `leptos_meta`, `leptos_router`).
2. Verify the API against current docs (Context7 or official Leptos docs). Do not copy patterns from older blog posts.
3. Keep all Leptos crates on the same version. In this repository the examples pin `=0.9.0-rc2`.

## 2. Project layout for SSR + hydration

A typical project has:

- `Cargo.toml` with `crate-type = ["cdylib", "rlib"]`, `ssr` and `hydrate` features, and `[package.metadata.leptos]`.
- `src/lib.rs` exporting the app and a `hydrate()` WASM entry point:
  - `console_error_panic_hook::set_once();`
  - `leptos::mount::hydrate_body(App);`
- `src/main.rs` compiled only with `ssr`: Axum server, `get_configuration`, `generate_route_list(App)`, `leptos_routes`, fallback file handler.
- `src/app.rs` with `shell(options: LeptosOptions)` including `AutoReload`, `HydrationScripts`, `MetaTags`, and `<App/>`.

Keep server-only dependencies optional and enabled only by `ssr`; keep WASM/browser dependencies behind `hydrate`. Never import a server-only crate into code compiled for WASM.

## 3. Components, signals, and reactivity

- Components are `#[component] pub fn Name(...) -> impl IntoView` and use the `view!` macro.
- Prefer `RwSignal::new(...)` / `signal(...)` from `leptos::prelude::*`; derive values with closures or memos instead of recomputing heavy work in the view.
- Call `.get()`, `.set(...)`, `.update(...)` on signals. For async browser work use `leptos::task::spawn_local` inside `#[cfg(feature = "hydrate")]` code or event handlers.
- Event handlers use `on:click=move |_| ...`; avoid blocking the browser thread.
- Render dynamic lists with the keyed `<For>` component so unchanged rows keep their DOM nodes instead of being rebuilt on every update:

```rust
view! {
    <ul>
        <For each=move || items.get() key=|item| item.id let:item>
            <li>{item.label}</li>
        </For>
    </ul>
}
```

  Use a stable key (database id), not the array index, or rows will be reused for the wrong item when the list is reordered. `key` must implement `Eq + Hash + SerializableKey` (IDs, strings, numbers).
- Provide shared state with `provide_context` / `use_context` rather than global mutable statics.
- Global `window`/`document` listeners added in hydrate code must be removed when the component is cleaned up; otherwise they leak and fire on every navigation:

```rust
#[cfg(feature = "hydrate")]
{
    let handle = window_event_listener_untyped("app:refresh", move |_event| {
        // update signals here
    });
    on_cleanup(move || handle.remove());
}
```

  `window_event_listener` / `window_event_listener_untyped` come from the Leptos prelude and return a handle with `.remove()`. Do not call `.forget()` on listeners attached from a component that can unmount.

## 4. Routing and SSR

- `leptos_router` routes use typed segments such as `StaticSegment("ops")`; check the current router API for dynamic/param segments.
- `generate_route_list(App)` runs on the server; pass `leptos_options` and routes to `.leptos_routes(...)`.
- Add a fallback (`fallback_router`/file handler as appropriate) so unknown UI paths do not panic.
- In SSR handlers, do not assume browser APIs exist. Code that uses `web_sys`, `window`, or `document` must be gated behind `hydrate`.

## 5. Security and correctness

- Secrets never enter the WASM bundle: anything compiled into `hydrate` ships to the browser.
- Authentication and authorization checks belong on the server (Axum handlers, middleware, or `#[server]` functions), not only in UI conditionals.
- Session cookies should be `HttpOnly`, `SameSite=Lax` or stricter, and `Secure` in production.
- Do not interpolate untrusted data into raw HTML or JavaScript interop; Leptos escapes text, but raw HTML needs review.
- Handle loading and error states explicitly. Do not unwrap network/DB results in UI code.
- Avoid holding locks or DB guards across `.await`.

## 6. Verification

Before claiming a Leptos UI change works, run:

```bash
cargo check
cargo check --target wasm32-unknown-unknown --no-default-features --features hydrate
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test
```

For real UI confirmation, run the app and check it with a browser (Playwright): page renders, hydration works (click handlers update), console has no errors, and server routes return expected status codes. `cargo check` alone does not prove hydration works.

## 7. Common pitfalls

- Forgetting `HydrationScripts` in the HTML shell, so buttons render but do nothing.
- Using an API from a different Leptos minor/RC version.
- Enabling `ssr` and `hydrate` together in a single build or leaking server dependencies into WASM.
- Mutating state during render instead of inside events/effects.
- Testing only SSR HTML without checking browser hydration.
- Treating `cargo check` success as proof that the UI works.
- Using `.iter().map(...)` for large or reorderable lists instead of keyed `<For>`.
- Adding `window` listeners without `on_cleanup`, or calling `.forget()` on closures that belong to a component.
