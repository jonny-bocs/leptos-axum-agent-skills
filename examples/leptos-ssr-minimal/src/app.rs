use leptos::prelude::*;
use leptos_meta::{MetaTags, Title, provide_meta_context};

pub fn shell(options: LeptosOptions) -> impl IntoView {
    view! {
        <!DOCTYPE html>
        <html lang="en">
            <head>
                <meta charset="utf-8"/>
                <meta name="viewport" content="width=device-width, initial-scale=1"/>
                <AutoReload options=options.clone() />
                <HydrationScripts options/>
                <MetaTags/>
            </head>
            <body>
                <App/>
            </body>
        </html>
    }
}

#[component]
pub fn App() -> impl IntoView {
    provide_meta_context();
    let count = RwSignal::new(0);

    view! {
        <Title text="Leptos + Axum minimal SSR"/>
        <main>
            <h1>"Leptos + Axum"</h1>
            <button
                type="button"
                on:click=move |_| count.update(|value| *value += 1)
            >
                {move || format!("Count: {}", count.get())}
            </button>
        </main>
    }
}
