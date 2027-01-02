use std::net::SocketAddr;

use axum_surreal_ledger::{Db, DbConfig, app};
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let bind = std::env::var("BIND").unwrap_or_else(|_| "127.0.0.1:4010".to_owned());
    let address: SocketAddr = bind.parse()?;
    if !address.ip().is_loopback() {
        return Err("BIND must be a loopback address".into());
    }

    let config = DbConfig {
        url: std::env::var("SURREAL_URL").unwrap_or_else(|_| "http://127.0.0.1:8001".to_owned()),
        namespace: std::env::var("SURREAL_NS").unwrap_or_else(|_| "trading".to_owned()),
        database: std::env::var("SURREAL_DB").unwrap_or_else(|_| "ledger".to_owned()),
        user: std::env::var("SURREAL_USER")?,
        password: std::env::var("SURREAL_PASS")?,
    };
    let db = Db::new(config)?;
    let listener = TcpListener::bind(address).await?;
    println!("listening on http://{address}");
    axum::serve(listener, app(db))
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};

        match signal(SignalKind::terminate()) {
            Ok(mut terminate) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = terminate.recv() => {}
                }
            }
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
