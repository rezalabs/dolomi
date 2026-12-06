mod api;
mod assets;
mod auth;
mod config;
mod error;
mod healthcheck;
mod runtime;
mod state;
#[cfg(test)]
mod test_support;

use std::sync::Arc;
use std::time::Duration;

use clap::Parser;
use tower::Service;
use tracing_subscriber::EnvFilter;

use crate::auth::AuthService;
use crate::config::Config;
use crate::runtime::ContainerRuntime;
use crate::runtime::docker::DockerRuntime;
use crate::state::{AppState, ContainerCatalog, ShutdownHandle, StatsHub, run_catalog, run_stats};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let config = Arc::new(Config::parse());
    if config.healthcheck {
        return healthcheck::run(&config).await;
    }
    init_tracing(&config.log_level);
    config.validate()?;

    let runtime: Arc<dyn ContainerRuntime> = Arc::new(DockerRuntime::connect(
        config.docker_host.as_deref(),
        config.docker_timeout,
    )?);

    if let Err(error) = runtime.ping().await {
        anyhow::bail!("could not reach the container runtime: {error}");
    }
    tracing::info!(
        runtime = runtime.runtime_name(),
        "connected to the container runtime"
    );

    if let Some(host) = config.docker_host.as_deref() {
        let host = host.trim().to_ascii_lowercase();
        if host.starts_with("tcp://") || host.starts_with("http://") {
            tracing::warn!(
                "the Docker endpoint is not encrypted; reach a remote daemon through an SSH tunnel or put TLS in front of it"
            );
        }
    }

    let auth = Arc::new(AuthService::new(&config)?);
    match auth.provider_name() {
        "none" => tracing::warn!(
            "authentication is disabled; anyone who can reach this port can read container logs"
        ),
        "simple" => tracing::info!("password authentication is enabled"),
        "proxy" => tracing::info!(
            header = %config.auth_proxy_header.trim(),
            "forward-proxy authentication is enabled"
        ),
        _ => {}
    }

    let mut initial = runtime
        .list_containers()
        .await
        .map_err(|error| anyhow::anyhow!("could not list containers: {error}"))?;
    initial.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));

    let catalog = Arc::new(ContainerCatalog::new(initial));
    let stats = Arc::new(StatsHub::new());

    let state = AppState {
        config: config.clone(),
        runtime: runtime.clone(),
        auth,
        catalog: catalog.clone(),
        stats: stats.clone(),
    };

    let (shutdown_handle, shutdown) = ShutdownHandle::new();
    let catalog_task = tokio::spawn(run_catalog(
        runtime.clone(),
        catalog.clone(),
        shutdown.clone(),
    ));
    let stats_task = tokio::spawn(run_stats(
        runtime.clone(),
        stats.clone(),
        catalog.subscribe(),
        shutdown.clone(),
    ));

    let app = api::router(state);
    // Validation trims the configured address before deciding whether it is
    // loopback, so bind the same trimmed value the decision was made about.
    let listener = tokio::net::TcpListener::bind((config.host.trim(), config.port)).await?;
    let local_address = listener.local_addr()?;
    tracing::info!("Dolomi is listening on http://{local_address}");

    serve(listener, app, shutdown_signal()).await?;

    tracing::info!("shutting down");
    shutdown_handle.trigger();
    let _ = tokio::time::timeout(Duration::from_secs(3), async {
        let _ = catalog_task.await;
        let _ = stats_task.await;
    })
    .await;

    Ok(())
}

/// How long a client has to send the complete request headers before the
/// connection is dropped. `axum::serve` does not install a hyper timer, so
/// hyper's default header read timeout does not take effect there and a client
/// that stalls mid-header can hold a connection open; serving through the
/// builder directly applies it.
const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(10);

/// Serve the application through a hyper connection builder so a header read
/// timeout can be set. `ConnectInfo` is injected per request so the login
/// throttle still sees the peer address.
async fn serve(
    listener: tokio::net::TcpListener,
    app: axum::Router,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
    tokio::spawn(async move {
        shutdown.await;
        let _ = stop_tx.send(true);
    });

    let mut stop = stop_rx.clone();
    loop {
        let (stream, remote_addr) = tokio::select! {
            _ = stop.wait_for(|stop| *stop) => break,
            accepted = listener.accept() => accepted?,
        };
        let router = app.clone();
        let mut connection_stop = stop_rx.clone();
        tokio::spawn(async move {
            let service = hyper::service::service_fn(
                move |request: hyper::Request<hyper::body::Incoming>| {
                    let mut router = router.clone();
                    let mut request = request.map(axum::body::Body::new);
                    request
                        .extensions_mut()
                        .insert(axum::extract::ConnectInfo(remote_addr));
                    async move { router.call(request).await }
                },
            );
            let mut builder = hyper::server::conn::http1::Builder::new();
            builder
                .timer(hyper_util::rt::TokioTimer::new())
                .header_read_timeout(Some(HEADER_READ_TIMEOUT));
            let connection =
                builder.serve_connection(hyper_util::rt::TokioIo::new(stream), service);
            let mut connection = std::pin::pin!(connection);
            let mut shutting_down = false;
            loop {
                tokio::select! {
                    result = connection.as_mut() => {
                        if let Err(error) = result {
                            tracing::debug!(error = %error, "connection ended");
                        }
                        break;
                    }
                    _ = connection_stop.wait_for(|stop| *stop), if !shutting_down => {
                        shutting_down = true;
                        connection.as_mut().graceful_shutdown();
                    }
                }
            }
        });
    }
    Ok(())
}

fn init_tracing(level: &str) {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(level));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .compact()
        .init();
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
}
