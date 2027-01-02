//! The network side: accepts connections, and hands out a web page if there is one.

use crate::config::Config;
use crate::connection;
use crate::hub::Hub;
use crate::limits::{network, Visitors};
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{Extension, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::middleware::{from_fn, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use online_protocol::MAX_MESSAGE;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::{watch, Semaphore};
use tower_http::services::ServeDir;
use tower_http::set_header::SetResponseHeaderLayer;

/// Time for the first lines of a request.
const HEADERS: Duration = Duration::from_secs(10);

/// A running server.
pub struct Server {
    pub address: SocketAddr,
    stop: watch::Sender<bool>,
    done: tokio::task::JoinHandle<()>,
}

impl Server {
    /// Lets all rooms save and say goodbye, and ends the server.
    pub async fn stop(self) {
        let _ = self.stop.send(true);
        let _ = self.done.await;
    }
}

#[derive(Clone)]
struct App {
    hub: Arc<Hub>,
    visitors: Arc<Visitors>,
}

/// Starts a server. It runs in the background until it is stopped.
pub async fn serve(config: Config) -> Result<Server, String> {
    let listener = TcpListener::bind(config.listen).await;
    let listener = listener.map_err(|e| format!("{}: {e}", config.listen))?;
    let address = listener.local_addr().map_err(|e| e.to_string())?;
    let (most, per_address, behind_proxy) = (config.max_connections, config.per_address, config.behind_proxy);
    let web = config.web.clone();
    let hub = Hub::new(config)?;
    if let Some(store) = hub.store() {
        store.tidy_up().await?;
    }
    let app = App {
        hub: hub.clone(),
        visitors: Arc::default(),
    };
    let mut router = Router::new()
        .route("/play", get(play))
        .route("/health", get(|| async { "ok\n" }))
        .with_state(app);
    if let Some(folder) = web {
        let root = std::fs::canonicalize(&folder).map_err(|e| format!("the folder {}: {e}", folder.display()))?;
        let root = Arc::new(root);
        let files = Router::new().fallback_service(ServeDir::new(folder));
        router = router.merge(files.layer(from_fn(move |request, next| only_public(root.clone(), request, next))));
    }
    for (name, value) in [
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::CONTENT_SECURITY_POLICY, "frame-ancestors 'self'"),
    ] {
        router = router.layer(SetResponseHeaderLayer::if_not_present(
            name,
            HeaderValue::from_static(value),
        ));
    }
    let (stop, stopped) = watch::channel(false);
    let most_sockets = most + 50;
    let per_address = if behind_proxy { most_sockets } else { per_address * 2 };
    let accept = accept(listener, router, stopped.clone(), most_sockets, per_address);
    let accepting = tokio::spawn(accept);
    let done = tokio::spawn(async move {
        let mut stopped = stopped;
        let mut tidy = tokio::time::interval(Duration::from_secs(24 * 3600));
        loop {
            tokio::select! {
                _ = stopped.changed() => break,
                _ = tidy.tick() => if let Some(store) = hub.store() {
                    if let Err(e) = store.tidy_up().await {
                        crate::note!("old rooms could not be deleted: {e}");
                    }
                }
            }
        }
        accepting.abort();
        hub.stop().await;
        // The last messages need a moment to leave.
        tokio::time::sleep(Duration::from_millis(300)).await;
    });
    Ok(Server { address, stop, done })
}

/// Accepts connections by hand, because that is the only way to limit how many there are
/// and how long somebody may take to ask for something.
async fn accept(
    listener: TcpListener,
    router: Router,
    stopped: watch::Receiver<bool>,
    most: usize,
    per_address: usize,
) {
    let sockets = Arc::new(Semaphore::new(most));
    let addresses: Arc<Mutex<HashMap<IpAddr, usize>>> = Arc::default();
    while !*stopped.borrow() {
        let Ok((stream, from)) = listener.accept().await else {
            // Too many open files, for example.
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        let Ok(permit) = sockets.clone().try_acquire_owned() else {
            continue;
        };
        let ip = network(from.ip());
        {
            let mut all = addresses.lock().unwrap();
            let count = all.entry(ip).or_default();
            if *count >= per_address {
                continue;
            }
            *count += 1;
        }
        let _ = stream.set_nodelay(true);
        let service = TowerToHyperService::new(router.clone().layer(Extension(from)));
        let addresses = addresses.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let served = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(HEADERS)
                .max_buf_size(32 * 1024)
                .serve_connection(TokioIo::new(stream), service)
                .with_upgrades();
            // Pages are small. Whoever reads them more slowly than this is up to something.
            let _ = tokio::time::timeout(Duration::from_secs(300), served).await;
            let mut all = addresses.lock().unwrap();
            if let Some(count) = all.get_mut(&ip) {
                *count -= 1;
                if *count == 0 {
                    all.remove(&ip);
                }
            }
        });
    }
}

async fn play(
    State(app): State<App>,
    Extension(from): Extension<SocketAddr>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    let config = &app.hub.config;
    if !may_connect(&headers, &config.origins) {
        return (StatusCode::FORBIDDEN, "this page may not connect here\n").into_response();
    }
    let ip = match config.behind_proxy {
        true => forwarded(&headers).unwrap_or(from.ip()),
        false => from.ip(),
    };
    let Some(ticket) = app
        .visitors
        .enter(ip, config.per_address, config.max_connections, config.tries)
    else {
        return (StatusCode::SERVICE_UNAVAILABLE, "too many connections\n").into_response();
    };
    let hub = app.hub.clone();
    upgrade
        .max_message_size(MAX_MESSAGE)
        .max_frame_size(MAX_MESSAGE)
        .on_upgrade(move |socket| connection::run(socket, hub, ticket))
}

/// Browsers say which page wants to connect. Other programs need not say anything true,
/// so this only keeps strange pages from using the browser of somebody near the server.
fn may_connect(headers: &HeaderMap, origins: &[String]) -> bool {
    let Some(origin) = headers.get(header::ORIGIN) else {
        return true;
    };
    let Ok(origin) = origin.to_str() else { return false };
    if !origins.is_empty() {
        return origins.iter().any(|o| o == origin);
    }
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok());
    let page = origin.split_once("://").map(|(_, host)| host);
    origin == "null" || origin == "file://" || (page.is_some() && page == host)
}

/// A folder can hold things that are not for everybody, such as `.git` or `.env`, and links
/// that lead out of it.
async fn only_public(root: Arc<PathBuf>, request: Request, next: Next) -> Response {
    let path = plain(request.uri().path());
    let public = !is_hidden(&path)
        && tokio::task::spawn_blocking(move || stays_inside(&root, &path))
            .await
            .unwrap_or(false);
    match public {
        true => next.run(request).await,
        false => StatusCode::NOT_FOUND.into_response(),
    }
}

/// The path without its percent signs.
fn plain(path: &str) -> Vec<u8> {
    let bytes = path.as_bytes();
    let mut plain = vec![];
    let mut i = 0;
    while i < bytes.len() {
        let hex = || std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok();
        let coded = (bytes[i] == b'%')
            .then(|| u8::from_str_radix(hex()?, 16).ok())
            .flatten();
        plain.push(coded.unwrap_or(bytes[i]));
        i += if coded.is_some() { 3 } else { 1 };
    }
    plain
}

fn is_hidden(plain: &[u8]) -> bool {
    plain.split(|b| b"/\\".contains(b)).any(|part| part.starts_with(b"."))
}

#[cfg(test)]
fn is_public(path: &str) -> bool {
    !is_hidden(&plain(path))
}

/// Whether the file that this path means is really in the folder, and no link to something
/// outside of it. `root` is the folder without any links in it. What does not exist is
/// nobody's secret.
fn stays_inside(root: &Path, plain: &[u8]) -> bool {
    let Ok(path) = std::str::from_utf8(plain) else {
        return false;
    };
    let mut file = root.to_path_buf();
    for part in Path::new(path).components() {
        match part {
            Component::Normal(part) => file.push(part),
            Component::RootDir | Component::CurDir => {}
            _ => return false,
        }
    }
    // A folder is answered with its index.html.
    [file.join("index.html"), file]
        .iter()
        .all(|file| std::fs::canonicalize(file).map_or(true, |real| real.starts_with(root)))
}

/// The client as the proxy saw it. Earlier entries come from the client, who can write anything.
fn forwarded(headers: &HeaderMap) -> Option<IpAddr> {
    let last = headers.get_all("x-forwarded-for").iter().next_back()?;
    last.to_str().ok()?.rsplit(',').next()?.trim().parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(all: &[(&'static str, &str)]) -> HeaderMap {
        all.iter()
            .map(|(n, v)| (header::HeaderName::from_static(n), v.parse().unwrap()))
            .collect()
    }

    #[test]
    fn strange_pages_may_not_connect() {
        let from = |origin: &str| headers(&[("host", "table.example:7777"), ("origin", origin)]);
        let none = &[][..];
        assert!(may_connect(&headers(&[("host", "x")]), none));
        assert!(may_connect(&from("http://table.example:7777"), none));
        assert!(may_connect(&from("null"), none));
        assert!(!may_connect(&from("https://evil.example"), none));
        assert!(!may_connect(&from("http://table.example"), none));
        let only = &["https://good.example".to_string()][..];
        assert!(may_connect(&from("https://good.example"), only));
        assert!(!may_connect(&from("null"), only));
    }

    #[test]
    fn only_the_last_forwarded_address_counts() {
        let h = headers(&[("x-forwarded-for", "9.9.9.9, 1.2.3.4")]);
        assert_eq!(forwarded(&h), Some("1.2.3.4".parse().unwrap()));
        assert_eq!(forwarded(&headers(&[("x-forwarded-for", "what")])), None);
    }

    #[test]
    fn hidden_files_stay_hidden() {
        for path in ["/", "/index.html", "/a.b/c%20d.js", "/100%", "/a%zz"] {
            assert!(is_public(path), "{path}");
        }
        for path in [
            "/.git/config",
            "/a/.env",
            "/%2egit/config",
            "/a%2F.env",
            "/a%5c%2Eenv",
            "/../x",
        ] {
            assert!(!is_public(path), "{path}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn links_do_not_lead_out_of_the_folder() {
        let all = std::env::temp_dir().join(format!("online-server-links-{}", std::process::id()));
        let web = all.join("web");
        std::fs::create_dir_all(web.join("more")).unwrap();
        std::fs::create_dir_all(all.join("secret")).unwrap();
        std::fs::write(all.join("secret/index.html"), "secret").unwrap();
        std::fs::write(web.join("more/page.html"), "page").unwrap();
        let link = std::os::unix::fs::symlink;
        link(all.join("secret/index.html"), web.join("file.html")).unwrap();
        link(all.join("secret"), web.join("folder")).unwrap();
        link(all.join("secret/index.html"), web.join("more/index.html")).unwrap();
        link(web.join("more/page.html"), web.join("same.html")).unwrap();
        let root = std::fs::canonicalize(&web).unwrap();
        for path in ["/", "/more/page.html", "/same.html", "/nothing.html", "/more/nothing/"] {
            assert!(stays_inside(&root, &plain(path)), "{path}");
        }
        for path in [
            "/file.html",
            "/folder",
            "/folder/",
            "/folder/index.html",
            "/more",
            "/more/",
            "/more/index.html",
        ] {
            assert!(!stays_inside(&root, &plain(path)), "{path}");
        }
        std::fs::remove_dir_all(all).unwrap();
    }
}
