mod cli;
mod config;
mod docker;
mod palette;
mod script;
mod term;
mod view;
mod widgets;

use std::convert::Infallible;
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;

use axum::Router;
use axum::extract::OriginalUri;
use axum::extract::State;
use axum::http::HeaderValue;
use axum::http::StatusCode;
use axum::http::header;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::response::sse::Event;
use axum::response::sse::KeepAlive;
use axum::response::sse::Sse;
use axum::routing::get;
use futures_util::Stream;
use rust_embed::RustEmbed;
use tokio::net::TcpListener;
use tokio::signal;
use tokio::sync::RwLock;
use tokio::sync::mpsc;
use tokio::sync::watch;

use cli::Action;
use docker::ContainerDelta;
use docker::ContainerInfo;
use docker::ContainerState;
use palette::FOREGROUND;
use term::Term;

// ── Types ────────────────────────────────────────────────────────────────────
#[derive(RustEmbed)]
#[folder = "frontend/build"]
struct Assets;

#[rustfmt::skip]
struct AppState {
    runtime:    Arc<RwLock<widgets::Runtime>>,
    version:    watch::Sender<u64>,
    assets:     Arc<script::host::asset::AssetStore>,
    http_agent: ureq::Agent,
}

// ── Functions ────────────────────────────────────────────────────────────────
#[rustfmt::skip]
fn content_type(path: &str) -> &'static str {
    match path.rsplit('.').next() {
        Some("html") =>       "text/html; charset=utf-8",
        Some("js" | "mjs") => "application/javascript; charset=utf-8",
        Some("css") =>        "text/css; charset=utf-8",
        Some("svg") =>        "image/svg+xml",
        Some("png") =>        "image/png",
        Some("ico") =>        "image/x-icon",
        Some("json") =>       "application/json",
        Some("woff2") =>      "font/woff2",
        _ =>                  "application/octet-stream",
    }
}

async fn serve_asset(OriginalUri(uri): OriginalUri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };

    let Some(file) = Assets::get(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };

    let mut response = (StatusCode::OK, file.data.into_owned()).into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(content_type(path)),
    );
    response
}

async fn events(
    State(state): State<Arc<AppState>>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let version = state.version.subscribe();
    let stream = futures_util::stream::unfold(
        (true, state, version),
        |(first, state, mut version)| async move {
            if !first && version.changed().await.is_err() {
                return None;
            }
            let payload = {
                let guard = state.runtime.read().await;
                widgets::payload(&guard)
            };
            let Ok(json) = serde_json::to_string(&payload) else {
                return None;
            };
            Some((Ok(Event::default().data(json)), (false, state, version)))
        },
    );

    Sse::new(stream).keep_alive(KeepAlive::default())
}

async fn serve_asset_file(
    axum::extract::Path((widget, file)): axum::extract::Path<(String, String)>,
    State(state): State<Arc<AppState>>,
) -> Response {
    let Some(hash) = script::host::asset::parse_file(&file) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Some(entry) = state.assets.lookup(&widget, &hash) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let agent = state.http_agent.clone();
    let assets = Arc::clone(&state.assets);
    let fetched = tokio::task::spawn_blocking(move || {
        script::host::asset::fetch(&agent, &entry, &widget, assets)
    })
    .await;
    let Ok(Ok(asset)) = fetched else {
        return StatusCode::BAD_GATEWAY.into_response();
    };
    let mut response = Response::new(axum::body::Body::from(asset.bytes));
    if let Ok(value) = HeaderValue::from_str(&asset.content_type) {
        response.headers_mut().insert(header::CONTENT_TYPE, value);
    }
    response.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    response.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=86400, immutable"),
    );
    response
}

// ── Helpers ──────────────────────────────────────────────────────────────────
fn startup_failed(term: &Term, message: &str) -> ! {
    let mut stderr = io::stderr().lock();
    term.error(&mut stderr, "startup failed", Some(message), None);
    std::process::exit(1);
}

fn report_error(term: &Term, title: &str, detail: &str) {
    let mut stderr = io::stderr().lock();
    if term.is_tty() {
        term.rule(&mut stderr, "Error");
        term.error(&mut stderr, title, Some(detail), None);
    } else {
        term.event(&mut stderr, "error", &format!("{title}: {detail}"));
    }
}

fn print_startup(term: &Term, url: &str) {
    let mut stderr = io::stderr().lock();
    if term.is_tty() {
        term.rule(&mut stderr, "Startup");
        term.row(&mut stderr, "url", url, FOREGROUND);
        term.done(&mut stderr, "serve", "listening");
    } else {
        term.event(&mut stderr, "startup", &format!("listening on {url}"));
    }
}

fn print_initial_snapshot(term: &Term, list: &[ContainerInfo]) {
    let mut stderr = io::stderr().lock();
    if term.is_tty() {
        let _ = io::Write::write_all(&mut stderr, b"\n");
        term.rule(&mut stderr, "Containers");
        term.container_header(&mut stderr);
        for c in list {
            term.container_row(&mut stderr, &c.name, c.state.as_str(), &c.detail);
        }
        let _ = io::Write::write_all(&mut stderr, b"\n");
        term.rule(&mut stderr, "Live");
    } else {
        let running = list
            .iter()
            .filter(|c| c.state == ContainerState::Running)
            .count();
        let other = list.len() - running;
        term.event(
            &mut stderr,
            "containers",
            &format!("{running} running, {other} other"),
        );
    }
}

fn print_delta(term: &Term, delta: &ContainerDelta) {
    let mut stderr = io::stderr().lock();
    match delta {
        ContainerDelta::Added(name) => {
            if term.is_tty() {
                term.container_change(&mut stderr, true, name);
            } else {
                term.event(&mut stderr, "containers", &format!("{name} added"));
            }
        }
        ContainerDelta::Removed(name) => {
            if term.is_tty() {
                term.container_change(&mut stderr, false, name);
            } else {
                term.event(&mut stderr, "containers", &format!("{name} removed"));
            }
        }
    }
}

#[tokio::main]
async fn main() {
    let config = match cli::parse() {
        Action::Run(c) => c,
        Action::Exit(code) => std::process::exit(code),
    };

    let term = Term::stderr(config.no_color);
    let loaded = match config::load(&config.config) {
        Ok(loaded) => loaded,
        Err(message) => startup_failed(&term, &message),
    };

    let (snapshot_tx, mut cli_snapshot_rx) = watch::channel(Vec::new());
    let assets = match script::host::asset::AssetStore::new() {
        Ok(store) => Arc::new(store),
        Err(message) => startup_failed(&term, &message),
    };
    let http_agent = script::host::http::build_agent();
    let running = match widgets::start(
        &loaded,
        &config.widgets_dir,
        config.pool_size,
        config.script_timeout,
        snapshot_tx.subscribe(),
        Arc::clone(&assets),
    ) {
        Ok(running) => running,
        Err(message) => startup_failed(&term, &message),
    };

    let app_state = Arc::new(AppState {
        runtime: Arc::clone(&running.runtime),
        version: running.version.clone(),
        assets,
        http_agent,
    });
    let app = Router::new()
        .route("/api/events", get(events))
        .route("/api/{widget}/{file}", get(serve_asset_file))
        .with_state(app_state)
        .fallback(get(serve_asset));

    let addr = SocketAddr::new(config.bind, config.port);
    let url = format!("http://{addr}");
    let listener = match TcpListener::bind(addr).await {
        Ok(listener) => listener,
        Err(err) => {
            report_error(&term, &format!("failed to bind {addr}"), &err.to_string());
            std::process::exit(1);
        }
    };

    print_startup(&term, &url);

    let term = Arc::new(term);
    let (delta_tx, mut delta_rx) = mpsc::unbounded_channel();

    let watcher_term = Arc::clone(&term);
    tokio::spawn(async move {
        if let Err(err) = docker::watch(snapshot_tx, delta_tx).await {
            report_error(&watcher_term, "docker connection failed", &err.to_string());
        }
    });

    let cli_term = Arc::clone(&term);
    tokio::spawn(async move {
        if cli_snapshot_rx.changed().await.is_ok() {
            let list = cli_snapshot_rx.borrow_and_update().clone();
            print_initial_snapshot(&cli_term, &list);
        }

        while let Some(delta) = delta_rx.recv().await {
            print_delta(&cli_term, &delta);
        }
    });

    let serve = axum::serve(listener, app);
    tokio::select! {
        result = serve => {
            if let Err(err) = result {
                report_error(&term, "server error", &err.to_string());
                std::process::exit(1);
            }
        }
        () = shutdown_signal() => {}
    }

    let mut stderr = io::stderr().lock();
    if term.is_tty() {
        term.rule(&mut stderr, "Shutdown");
        term.done(&mut stderr, "serve", "shutting down");
    } else {
        term.event(&mut stderr, "shutdown", "shutting down");
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) = signal::unix::signal(signal::unix::SignalKind::terminate()) {
            sig.recv().await;
        } else {
            std::future::pending::<()>().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
}
