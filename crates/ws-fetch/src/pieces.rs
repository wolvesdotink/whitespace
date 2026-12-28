//! A request body on its way, piece by piece, so that a video is never in
//! memory whole: not in the hub and not in the fetch process.

use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use bytes::Bytes;
use hyper::body::{Body, Frame, SizeHint};
use tokio::sync::Semaphore;
use tokio::sync::mpsc::{self, Receiver, Sender};

use crate::request::FetchError;

/// The body of [`Fetcher::upload`](crate::Fetcher::upload): its size, and its
/// bytes in the order they come. The capacity of the channel is what waits in
/// memory, so keep it small.
pub struct Pieces {
    left: u64,
    from: Receiver<Bytes>,
    wanted: Arc<Semaphore>,
}

impl Pieces {
    /// The `size` bytes that `from` brings.
    pub fn new(size: u64, from: Receiver<Bytes>) -> Self {
        Self {
            left: size,
            from,
            wanted: Arc::new(Semaphore::new(0)),
        }
    }

    /// Has a permit more each time the upload asks for the next piece, the
    /// first time once it has a slot. It asks again once the piece before went
    /// on its way: to the node with [`Egress::Own`](crate::Egress::Own), and
    /// else to the fetch process, which holds a few pieces itself. So whoever
    /// reads a piece for each permit reads nothing while it waits for a slot.
    pub fn wanted(&self) -> Arc<Semaphore> {
        Arc::clone(&self.wanted)
    }

    /// A body that is in memory already.
    pub(crate) fn whole(body: Bytes) -> Result<Self, FetchError> {
        let left = u64::try_from(body.len()).map_err(|_| FetchError::InvalidRequest)?;
        let (sender, from) = mpsc::channel(1);
        // The channel has room for one.
        let _ = sender.try_send(body);
        Ok(Self::new(left, from))
    }

    /// How many bytes are still to come.
    pub fn left(&self) -> u64 {
        self.left
    }

    /// The next bytes, or `None` after the last.
    ///
    /// # Errors
    ///
    /// [`FetchError::BodyCut`] if they are not as many as the size says.
    pub async fn next(&mut self) -> Result<Option<Bytes>, FetchError> {
        if self.left == 0 {
            return Ok(None);
        }
        self.wanted.add_permits(1);
        let piece = self.from.recv().await.ok_or(FetchError::BodyCut)?;
        let len = u64::try_from(piece.len()).map_err(|_| FetchError::BodyCut)?;
        self.left = self.left.checked_sub(len).ok_or(FetchError::BodyCut)?;
        Ok(Some(piece))
    }
}

/// The body as hyper takes it, one piece at a time. It states its size, which
/// a node asks for.
pub(crate) struct Outgoing(Pieces);

impl Outgoing {
    /// A body of `size` bytes, and where its pieces go.
    pub(crate) fn new(size: u64) -> (Self, Sender<Bytes>) {
        let (sender, from) = mpsc::channel(1);
        (Self(Pieces::new(size, from)), sender)
    }
}

impl Body for Outgoing {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, io::Error>>> {
        if self.is_end_stream() {
            return Poll::Ready(None);
        }
        self.0.from.poll_recv(cx).map(|piece| {
            Some(match piece {
                Some(piece) => {
                    let len = u64::try_from(piece.len()).unwrap_or(u64::MAX);
                    self.0.left = self.0.left.saturating_sub(len);
                    Ok(Frame::data(piece))
                }
                None => Err(io::ErrorKind::UnexpectedEof.into()),
            })
        })
    }

    fn is_end_stream(&self) -> bool {
        self.0.left == 0
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.0.left)
    }
}
