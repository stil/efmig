//! An MCP server inside the app, so that agents can run the actions in the open window. Off unless
//! the user turns it on.

mod settings;
mod tools;

use std::{
    convert::Infallible,
    io,
    net::{Ipv4Addr, TcpListener},
    sync::{Arc, mpsc},
    thread::{self, JoinHandle},
    time::Duration,
};

use eframe::egui::Context;
use http_body_util::{BodyExt as _, Full, combinators::BoxBody};
use hyper::{
    Request, Response, StatusCode,
    body::{Bytes, Incoming},
    header::{AUTHORIZATION, WWW_AUTHENTICATE},
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::never::NeverSessionManager,
};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use crate::{
    actions::Action,
    profile::Profile,
    run::{Run, Runs},
};

pub use settings::{Settings, SettingsFile};

const PATH: &str = "/mcp";

/// What the server needs the window to do. Nobody waits for the answer any more once the sender for
/// it is closed.
pub enum Command {
    Profiles(oneshot::Sender<Vec<Profile>>),
    Start {
        /// The name of the profile.
        profile: String,
        action: Action,
        reply: oneshot::Sender<Result<Arc<Run>, String>>,
    },
}

/// Connects the server to the window.
#[derive(Clone)]
pub struct Window {
    pub ctx: Context,
    pub commands: mpsc::Sender<Command>,
    pub runs: Runs,
}

/// A running server. Stops when dropped.
pub struct Server {
    port: u16,
    stop: CancellationToken,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    /// Listens on `port`, or on any free one. Only programs on this computer can connect.
    pub fn start(port: Option<u16>, token: &str, window: Window) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port.unwrap_or(0)))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let stop = CancellationToken::new();
        let thread = thread::Builder::new().name("mcp".into()).spawn({
            let (stop, token) = (stop.clone(), token.to_owned());
            move || {
                // Dropping the runtime afterwards closes the connections.
                runtime.block_on(async {
                    tokio::select! {
                        () = stop.cancelled() => {}
                        () = serve(listener, token, window) => {}
                    }
                });
            }
        })?;
        Ok(Self {
            port,
            stop,
            thread: Some(thread),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}{PATH}", self.port)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.cancel();
        // Wait, so that the port is free again.
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

async fn serve(listener: TcpListener, token: String, window: Window) {
    let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
        return;
    };
    // Web pages can send requests to this computer too. They always have an origin, or a host that
    // is not local, and both are refused.
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .enforce_origin_validation();
    let mcp = StreamableHttpService::new(
        move || Ok(tools::Tools::new(window.clone())),
        Arc::new(NeverSessionManager::default()),
        config,
    );
    let token: Arc<str> = token.into();
    loop {
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(_) => {
                // For example too many open files.
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let (mcp, token) = (mcp.clone(), token.clone());
        let service = service_fn(move |request: Request<Incoming>| {
            let (mcp, token) = (mcp.clone(), token.clone());
            async move {
                Ok::<_, Infallible>(if !authorized(&request, &token) {
                    refuse(StatusCode::UNAUTHORIZED)
                } else if request.uri().path() != PATH {
                    refuse(StatusCode::NOT_FOUND)
                } else {
                    mcp.handle(request).await
                })
            }
        });
        tokio::spawn(async move {
            // Fails when the client goes away, which is up to the client.
            let _ = http1::Builder::new()
                .timer(TokioTimer::new())
                .serve_connection(TokioIo::new(stream), service)
                .await;
        });
    }
}

fn authorized<B>(request: &Request<B>, token: &str) -> bool {
    let Some((scheme, given)) = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split_once(' '))
    else {
        return false;
    };
    // Looks at every byte, so that the time it takes does not tell how many are right.
    scheme.eq_ignore_ascii_case("bearer")
        && !token.is_empty()
        && given.len() == token.len()
        && given
            .bytes()
            .zip(token.bytes())
            .fold(0, |difference, (a, b)| difference | (a ^ b))
            == 0
}

fn refuse(status: StatusCode) -> Response<BoxBody<Bytes, Infallible>> {
    let reason = status.canonical_reason().unwrap_or_default();
    let mut response = Response::new(Full::new(Bytes::from(reason)).boxed());
    *response.status_mut() = status;
    if status == StatusCode::UNAUTHORIZED {
        response.headers_mut().insert(
            WWW_AUTHENTICATE,
            hyper::header::HeaderValue::from_static("Bearer"),
        );
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needs_the_whole_token() {
        let check = |header: Option<&str>, token: &str| {
            let mut request = Request::new(());
            if let Some(header) = header {
                let header = header.parse().unwrap();
                request.headers_mut().insert(AUTHORIZATION, header);
            }
            authorized(&request, token)
        };
        assert!(check(Some("Bearer abc"), "abc"));
        assert!(check(Some("bearer abc"), "abc"));
        for wrong in [
            "Bearer abd",
            "Bearer ab",
            "Bearer abcd",
            "Basic abc",
            "abc",
            "Bearer ",
        ] {
            assert!(!check(Some(wrong), "abc"), "{wrong}");
        }
        assert!(!check(None, "abc"));
        assert!(!check(Some("Bearer "), ""), "no token set");
    }
}
