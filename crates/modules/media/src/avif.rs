//! The process that encodes the smaller versions of photos as AVIF.
//!
//! The encoder is C. systemd starts it for each connection to a Unix socket,
//! cut off from the hub, its keys and every network
//! (`deploy/files/ws-avif@.service`): a picture without its container goes in,
//! an AV1 stream comes out, and the process ends. See
//! `docs/decisions/0017-modern-photo-formats.md`.

use std::io::{self, ErrorKind};
use std::path::PathBuf;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::time::timeout;

/// How long the hub waits for one picture. The larger version takes 1.2
/// seconds of one core, so this is for a machine with no time left.
/// `RuntimeMaxSec` of the unit is the same.
const PATIENCE: Duration = Duration::from_secs(60);

/// Where the hub has photos encoded as AVIF. Without one in the state, and
/// when it fails, the hub makes its smaller versions JPEG.
#[derive(Debug, Clone)]
pub struct AvifEncoder(PathBuf);

impl AvifEncoder {
    /// The encoder behind the Unix socket at `socket`.
    pub const fn new(socket: PathBuf) -> Self {
        Self(socket)
    }

    /// What the encoder makes of `picture`, at most `most` bytes of it.
    pub(crate) async fn encode(&self, picture: &[u8], most: u64) -> io::Result<Vec<u8>> {
        let exchange = async {
            let mut stream = UnixStream::connect(&self.0).await?;
            let (from, mut to) = stream.split();
            let sent = async {
                to.write_all(picture).await?;
                to.shutdown().await
            };
            let mut made = Vec::new();
            let mut from = from.take(most);
            tokio::try_join!(sent, from.read_to_end(&mut made))?;
            Ok(made)
        };
        timeout(PATIENCE, exchange)
            .await
            .map_err(|_| ErrorKind::TimedOut)?
    }
}
