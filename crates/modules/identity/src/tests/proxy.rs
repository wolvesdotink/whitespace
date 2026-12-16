//! A TCP proxy between a test hub and Postgres that can stop forwarding,
//! so a test can make the database stop answering without touching the
//! server.
//!
//! While the proxy is frozen, it keeps every socket open and moves no byte
//! in either direction, on connections it already forwards and on new
//! ones. The hub sees a database that accepts what it writes and never
//! answers; the server sees a client that went quiet. Dropping the proxy
//! closes every socket it holds.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use sqlx::PgPool;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

use super::common::SINGLE_POOL_ACQUIRE;

pub(crate) struct Proxy {
    addr: SocketAddr,
    frozen: Arc<Mutex<watch::Sender<bool>>>,
    accept: tokio::task::JoinHandle<()>,
}

impl Proxy {
    /// A proxy in front of the server that `pool` connects to.
    pub(crate) async fn start(pool: &PgPool) -> Self {
        let options = pool.connect_options();
        let upstream = format!("{}:{}", options.get_host(), options.get_port());
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let addr = listener.local_addr().unwrap_or_else(|err| panic!("{err}"));
        let (frozen, _) = watch::channel(false);
        let frozen = Arc::new(Mutex::new(frozen));
        let accept = tokio::spawn({
            let frozen = Arc::clone(&frozen);
            async move {
                while let Ok((client, _)) = listener.accept().await {
                    let state = frozen
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .subscribe();
                    let upstream = upstream.clone();
                    tokio::spawn(async move {
                        if let Ok(server) = TcpStream::connect(&upstream).await {
                            pump(client, server, state).await;
                        }
                    });
                }
            }
        });
        Self {
            addr,
            frozen,
            accept,
        }
    }

    /// Connect options of `pool` that go through this proxy.
    pub(crate) fn options(&self, pool: &PgPool) -> PgConnectOptions {
        (*pool.connect_options())
            .clone()
            .host(&self.addr.ip().to_string())
            .port(self.addr.port())
    }

    /// A pool of one connection, through this proxy, to the database of
    /// `pool`. Close it before the test ends.
    pub(crate) async fn single_connection_pool(&self, pool: &PgPool) -> PgPool {
        PgPoolOptions::new()
            .max_connections(1)
            .acquire_timeout(SINGLE_POOL_ACQUIRE)
            .connect_with(self.options(pool))
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }

    /// Stops forwarding on every connection, present and future.
    pub(crate) fn freeze(&self) {
        self.frozen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .send_replace(true);
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.accept.abort();
        // Every pump sees the sender go and closes its sockets.
        let (gone, _) = watch::channel(true);
        drop(std::mem::replace(
            &mut *self
                .frozen
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
            gone,
        ));
    }
}

/// Moves bytes between `client` and `server` until either side closes,
/// and none while `frozen` is true. Returns, closing both sockets, once
/// the proxy is dropped.
async fn pump(mut client: TcpStream, mut server: TcpStream, mut frozen: watch::Receiver<bool>) {
    let (mut client_read, mut client_write) = client.split();
    let (mut server_read, mut server_write) = server.split();
    let mut up = vec![0u8; 16 * 1024];
    let mut down = vec![0u8; 16 * 1024];
    loop {
        if *frozen.borrow_and_update() {
            if frozen.changed().await.is_err() {
                return;
            }
            continue;
        }
        tokio::select! {
            read = client_read.read(&mut up) => match read {
                Ok(0) | Err(_) => {
                    let _ = server_write.shutdown().await;
                    return;
                }
                Ok(n) => {
                    if server_write.write_all(&up[..n]).await.is_err() {
                        return;
                    }
                }
            },
            read = server_read.read(&mut down) => match read {
                Ok(0) | Err(_) => {
                    let _ = client_write.shutdown().await;
                    return;
                }
                Ok(n) => {
                    if client_write.write_all(&down[..n]).await.is_err() {
                        return;
                    }
                }
            },
            changed = frozen.changed() => {
                if changed.is_err() {
                    return;
                }
            }
        }
    }
}
