//! A fake hub on 127.0.0.1 that serves the delist endpoint of section 7.1
//! from a script of answers, and records every request.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

/// One answer of the fake hub.
#[derive(Debug, Clone)]
pub enum Reply {
    /// 200 with a delist page envelope.
    Page(Vec<u8>),
    /// Another status, with a `Retry-After` value if given.
    Status(u16, Option<&'static str>),
    /// No answer until the request gives up.
    Hang,
}

#[derive(Default)]
struct Script {
    replies: VecDeque<Reply>,
    requests: Vec<(String, u64)>,
}

/// The fake hub, until dropped.
pub struct FakeHub {
    pub addr: SocketAddr,
    script: Arc<Mutex<Script>>,
    _stop: oneshot::Sender<()>,
}

async fn delistings(
    State(script): State<Arc<Mutex<Script>>>,
    Path(provider): Path<String>,
    uri: Uri,
) -> Response {
    let Some(after) = uri
        .query()
        .and_then(|query| query.strip_prefix("after="))
        .and_then(|after| after.parse::<u64>().ok())
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let reply = {
        let mut script = script.lock().unwrap();
        script.requests.push((provider, after));
        script
            .replies
            .pop_front()
            .unwrap_or(Reply::Status(503, None))
    };
    let mut response = match reply {
        Reply::Page(page) => (
            [(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/vnd.whitespace.delist-page"),
            )],
            page,
        )
            .into_response(),
        Reply::Status(status, retry_after) => {
            let mut response = StatusCode::from_u16(status).unwrap().into_response();
            if let Some(value) = retry_after {
                response
                    .headers_mut()
                    .insert(header::RETRY_AFTER, HeaderValue::from_static(value));
            }
            response
        }
        Reply::Hang => std::future::pending().await,
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

impl FakeHub {
    pub async fn start() -> Self {
        let script = Arc::new(Mutex::new(Script::default()));
        let router = Router::new()
            .route(
                "/storage/v1/providers/{provider}/delistings",
                axum::routing::get(delistings),
            )
            .with_state(Arc::clone(&script));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, stopped) = oneshot::channel::<()>();
        tokio::spawn(ws_storage_http::serve(
            listener,
            router,
            ws_storage_http::Limits::default(),
            async move {
                let _ = stopped.await;
            },
        ));
        Self {
            addr,
            script,
            _stop: stop,
        }
    }

    /// The base URL of the hub.
    pub fn base(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// Queues answers, served in order. With none queued, the hub answers
    /// 503.
    pub fn reply(&self, replies: impl IntoIterator<Item = Reply>) {
        self.script.lock().unwrap().replies.extend(replies);
    }

    /// Every request so far: the provider id in the path and the cursor.
    pub fn requests(&self) -> Vec<(String, u64)> {
        self.script.lock().unwrap().requests.clone()
    }
}
