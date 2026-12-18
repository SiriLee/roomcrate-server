use std::error::Error;
use std::net::SocketAddr;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::middleware;
use axum::routing::get;
use clap::Parser;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use tracing::{error, info};

use roomcrate::admin::{self, AdminServer};
use roomcrate::api;
use roomcrate::cli::{Cli, Command};
use roomcrate::clock::{Clock, SystemClock};
use roomcrate::config::Config;
use roomcrate::context::AppContext;
use roomcrate::logging;
use roomcrate::state::AppState;
use roomcrate::store::DataStore;
use roomcrate::web::{self, StaticSite};

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn run(cli: Cli) -> Result<(), Box<dyn Error>> {
    let config = Config::load(cli.config_path())?;
    match cli.command {
        Command::Serve(_) => serve(config).await,
        Command::Admin(args) => admin::run_cli(&config, args.json, args.command)
            .await
            .map_err(|error| -> Box<dyn Error> { Box::new(error) }),
    }
}

async fn serve(config: Config) -> Result<(), Box<dyn Error>> {
    config.validate_serve_paths()?;
    logging::init(&config.log_level);
    let store = DataStore::prepare(&config.data_dir)?;
    let static_site = match &config.static_dir {
        Some(dir) => Some(Arc::new(StaticSite::new(dir)?)),
        None => None,
    };
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let state = AppState::new(config.clone(), store, clock);
    let ctx = AppContext {
        state: state.clone(),
        static_site,
    };
    let app = Router::<AppContext>::new()
        .route("/healthz", get(web::healthz))
        .nest("/api", api::router())
        .fallback(web::static_fallback)
        .layer(middleware::from_fn_with_state(
            ctx.clone(),
            api::middleware::request_middleware,
        ))
        .with_state(ctx);
    let listener = TcpListener::bind(config.listen).await?;
    let shutdown = CancellationToken::new();
    let admin_server = match AdminServer::bind(&state).await {
        Ok(server) => server,
        Err(error) => {
            let _ = state.store.clear_managed_dirs();
            return Err(error.into());
        }
    };

    let sweeper_state = state.clone();
    let sweeper_shutdown = shutdown.clone();
    let sweeper = tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(1));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = sweeper_shutdown.cancelled() => break,
                _ = interval.tick() => sweeper_state.sweep_expired().await,
            }
        }
    });

    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
    });
    let admin_state = state.clone();
    let admin_shutdown = shutdown.clone();
    let mut admin_task = tokio::spawn(async move {
        if let Err(error) = admin_server.run(admin_state, admin_shutdown).await {
            error!(%error, "admin server stopped with an error");
        }
    });
    info!(address = %config.listen, "roomcrate listening");

    shutdown_signal().await;
    info!("shutdown signal received");
    shutdown.cancel();
    server.abort();
    let _ = server.await;
    if tokio::time::timeout(Duration::from_secs(2), &mut admin_task)
        .await
        .is_err()
    {
        admin_task.abort();
        let _ = admin_task.await;
    }
    let _ = sweeper.await;
    if let Err(error) = state.store.clear_managed_dirs() {
        error!(%error, "failed to clean managed data directories on shutdown");
    }
    info!("roomcrate stopped");
    Ok(())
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
