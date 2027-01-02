//! The processes that encode the smaller versions of photos as AVIF, and that
//! decode the photos that come as one.
//!
//! Both are C. systemd starts one for each connection to a Unix socket, cut off
//! from the hub, its keys and every network (`deploy/files/ws-avif@.service` and
//! `ws-avif-decoder@.service`): a picture without its container goes in, an AV1
//! stream comes out, or the other way round, and the process ends. See
//! `docs/decisions/0017-modern-photo-formats.md`.

use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::runtime::Handle;
use tokio::time::timeout;
use tracing::warn;
use ws_imaging::Av1Decoder;

/// How long the hub waits for one picture to be encoded. The larger version takes 1.2
/// seconds of one core, so this is for a machine with no time left.
/// `RuntimeMaxSec` of the unit is the same.
const PATIENCE: Duration = Duration::from_secs(60);

/// How long the hub waits for one picture to be decoded, for a photo that comes
/// inside the request that registers it. The largest takes 0.2 seconds of one core.
/// `RuntimeMaxSec` of the unit is the same.
const DECODER_PATIENCE: Duration = Duration::from_secs(15);

/// Where the hub has photos encoded as AVIF. Without one in the state, and
/// when it fails, the hub makes its smaller versions JPEG.
#[derive(Debug, Clone)]
pub struct AvifEncoder {
    socket: PathBuf,
    pub(crate) decoder: AvifDecoder,
}

impl AvifEncoder {
    /// The encoder behind the Unix socket at `socket`. The hub stores nothing of
    /// it before `decoder` showed the same picture, so there is none without.
    pub const fn new(socket: PathBuf, decoder: AvifDecoder) -> Self {
        Self { socket, decoder }
    }

    /// What the encoder makes of `picture`, at most `most` bytes of it.
    pub(crate) async fn encode(&self, picture: &[u8], most: u64) -> io::Result<Vec<u8>> {
        exchange(&self.socket, picture, most, PATIENCE).await
    }
}

/// Where the hub has a photo decoded that comes as AVIF, and what its own
/// encoder wrote. Without one it takes none and writes none.
#[derive(Debug, Clone)]
pub struct AvifDecoder(PathBuf);

impl AvifDecoder {
    /// The decoder behind the Unix socket at `socket`.
    pub const fn new(socket: PathBuf) -> Self {
        Self(socket)
    }
}

impl Av1Decoder for AvifDecoder {
    /// Runs on a blocking thread of the runtime, as every scan does.
    fn decode(&self, stream: &[u8], most: usize) -> io::Result<Vec<u8>> {
        // One byte more shows an answer that is too long.
        let most = u64::try_from(most).unwrap_or(u64::MAX).saturating_add(1);
        let runtime = Handle::try_current().map_err(io::Error::other)?;
        runtime
            .block_on(exchange(&self.0, stream, most, DECODER_PATIENCE))
            .inspect_err(|why| warn!(%why, "media: an AVIF was not decoded"))
    }
}

/// What the process behind `socket` answers to `asked`, at most `most` bytes of
/// it.
async fn exchange(
    socket: &Path,
    asked: &[u8],
    most: u64,
    patience: Duration,
) -> io::Result<Vec<u8>> {
    let exchange = async {
        let mut stream = UnixStream::connect(socket).await?;
        let (from, mut to) = stream.split();
        let sent = async {
            to.write_all(asked).await?;
            to.shutdown().await
        };
        let mut made = Vec::new();
        let mut from = from.take(most);
        tokio::try_join!(sent, from.read_to_end(&mut made))?;
        Ok(made)
    };
    timeout(patience, exchange)
        .await
        .map_err(|_| ErrorKind::TimedOut)?
}
