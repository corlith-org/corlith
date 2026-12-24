//! `serve`: build the application and serve it until a shutdown signal.

use std::future::Future;

use corlith_core::{Error, Result};
use tokio::net::TcpListener;

use crate::Environment;

/// Build the application, bind `http.bind` and serve until `shutdown` completes.
pub async fn run(
    env: &Environment,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<()> {
    let bind = env.settings.http.bind.clone();
    let listener = TcpListener::bind(&bind)
        .await
        .map_err(|error| Error::config(format!("cannot listen on {bind}: {error}")))?;
    serve(env, listener, shutdown).await
}

/// Build the application (migrating and installing as needed) and serve on `listener`
/// until `shutdown` completes; in-flight requests are allowed to finish.
pub async fn serve(
    env: &Environment,
    listener: TcpListener,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<()> {
    let app = env.builder().build().await?;
    if env.keep_ledger_key && !crate::setup::note(app.context(), env.settings_file()).await {
        let advice = Box::pin(crate::setup::advice(app.context(), env.settings_file())).await;
        tracing::warn!("{advice}");
    }
    serve_app(app, listener, shutdown).await
}

/// Serve `app` on `listener` until `shutdown` completes.
pub(crate) async fn serve_app(
    app: corlith_kernel::App,
    listener: TcpListener,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<()> {
    for migration in &app.report().migrations {
        tracing::info!(
            provider = migration.provider,
            name = migration.name,
            "applied migration"
        );
    }
    for module in &app.report().installed_modules {
        tracing::info!(module, "installed module");
    }
    let address = listener
        .local_addr()
        .map_err(|error| Error::internal(format!("listener address: {error}")))?;
    tracing::info!(
        %address,
        base_url = %app.context().settings.app.base_url,
        environment = ?app.context().settings.app.environment,
        "listening"
    );
    if corlith_kernel::browse::lacks_keys(&app.context().settings.plugins) {
        tracing::warn!("{}", corlith_kernel::browse::NO_KEYS);
    }
    // Warnings and errors this process logs go to the events page.
    let drain = tokio::spawn(corlith_kernel::events::drain_loop(
        app.context().downgrade(),
    ));
    app.serve_with_shutdown(listener, shutdown).await?;
    drain.abort();
    tracing::info!("server stopped");
    Ok(())
}

/// How long [`healthcheck`] waits for the server.
const HEALTHCHECK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// Where the server on `http.bind` is reached from this machine.
fn address(env: &Environment) -> Result<std::net::SocketAddr> {
    let bind = &env.settings.http.bind;
    let mut address: std::net::SocketAddr = bind
        .parse()
        .map_err(|_| Error::config(format!("http.bind `{bind}` is not a socket address")))?;
    if address.ip().is_unspecified() {
        address.set_ip(match address {
            std::net::SocketAddr::V4(_) => std::net::Ipv4Addr::LOCALHOST.into(),
            std::net::SocketAddr::V6(_) => std::net::Ipv6Addr::LOCALHOST.into(),
        });
    }
    Ok(address)
}

/// Whether something listens on `http.bind`: this site's server, unless it is told to be elsewhere.
pub(crate) async fn listens(env: &Environment) -> Result<bool> {
    let connecting = tokio::net::TcpStream::connect(address(env)?);
    let connected = tokio::time::timeout(HEALTHCHECK_TIMEOUT, connecting).await;
    Ok(matches!(connected, Ok(Ok(_))))
}

/// `healthcheck`: ask the server on `http.bind` (a wildcard address means this machine)
/// for [`HEALTH_PATH`](corlith_kernel::HEALTH_PATH); succeed only on `200`. Used as the
/// container health check, so the image needs no HTTP client.
pub async fn healthcheck(env: &Environment, io: &mut crate::Io<'_>) -> Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let address = address(env)?;
    let probe = async {
        let mut stream = tokio::net::TcpStream::connect(address).await?;
        let request = format!(
            "GET {} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n",
            corlith_kernel::HEALTH_PATH
        );
        stream.write_all(request.as_bytes()).await?;
        let mut response = Vec::new();
        stream.take(4096).read_to_end(&mut response).await?;
        Ok::<_, std::io::Error>(response)
    };
    let response = tokio::time::timeout(HEALTHCHECK_TIMEOUT, probe)
        .await
        .map_err(|_| Error::internal(format!("{address} did not answer in time")))?
        .map_err(|error| Error::internal(format!("{address}: {error}")))?;
    let response = String::from_utf8_lossy(&response);
    let status = response.lines().next().unwrap_or_default();
    if status.split_whitespace().nth(1) != Some("200") {
        return Err(Error::internal(format!("unhealthy: {status}")));
    }
    io.line("healthy")
}

/// Completes on Ctrl-C, or on SIGTERM where signals exist (containers send SIGTERM).
pub async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(error) = tokio::signal::ctrl_c().await {
            tracing::error!(%error, "cannot listen for Ctrl-C");
            std::future::pending::<()>().await;
        }
    };
    #[cfg(unix)]
    let terminate = async {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut stream) => {
                stream.recv().await;
            }
            Err(error) => {
                tracing::error!(%error, "cannot listen for SIGTERM");
                std::future::pending::<()>().await;
            }
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => tracing::info!("Ctrl-C received; shutting down"),
        () = terminate => tracing::info!("SIGTERM received; shutting down"),
    }
}
