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

#[derive(Clone, Debug, PartialEq, Eq)]
struct Item {
    id: u32,
    label: String,
}

#[component]
pub fn App() -> impl IntoView {
    provide_meta_context();
    let count = RwSignal::new(0);
    let items = RwSignal::new(vec![
        Item {
            id: 1,
            label: "First item".to_string(),
        },
        Item {
            id: 2,
            label: "Second item".to_string(),
        },
    ]);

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
            <button
                type="button"
                on:click=move |_| {
                    items.update(|list| {
                        let next_id = list.iter().map(|item| item.id).max().unwrap_or(0) + 1;
                        list.push(Item {
                            id: next_id,
                            label: format!("Item {next_id}"),
                        });
                    });
                }
            >
                "Add item"
            </button>
            <ul>
                <For each=move || items.get() key=|item| item.id let:item>
                    <li>{item.label}</li>
                </For>
            </ul>
        </main>
    }
}
