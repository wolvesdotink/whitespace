//! The server that the platform's player reads a video or a sound from.
//!
//! `AVPlayer` and `ExoPlayer` play only what an address gives them, and an
//! address of a provider would give them bytes that nobody checked. So the
//! app downloads each piece, and this server gives it out on 127.0.0.1, under
//! an address that the app alone hands to the player.
//!
//! The other apps of the phone can reach the port. What keeps them out is a
//! path of 16 random bytes: whoever does not name it gets the same 404 as
//! for a request that makes no sense, and the app does not hear of it.
//! Another app can still take all the connections for a time, and then the
//! player waits.

use std::collections::{BTreeMap, VecDeque};
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use subtle::ConstantTimeEq;
use ws_ffi::ErrorCode;

use crate::Result;

/// Connections at a time. A player opens two or three.
const CONNECTIONS: usize = 16;

/// The longest request, and how long it may take to come.
const REQUEST: usize = 8 * 1024;
const PATIENCE: Duration = Duration::from_secs(2);

/// How often a connection that waits looks whether anybody still does.
const TICK: Duration = Duration::from_millis(250);

/// The bytes that stay in memory, or one piece if it is larger. Beyond them
/// the piece that was read the longest ago goes.
const HELD: usize = 64 * 1024 * 1024;

/// The pieces of one playback, on an address of this phone alone.
///
/// The app asks [`Self::wanted`] again and again while it plays, brings each
/// piece with [`Self::put`], and says with [`Self::fail`] that one does not
/// come. A piece that made room for others is wanted again like a new one.
/// The server ends with [`Self::close`] or with this object.
#[derive(uniffi::Object)]
pub struct PieceServer {
    at: SocketAddr,
    path: String,
    shared: Arc<Shared>,
}

struct Shared {
    /// The first segment of every path, in ASCII.
    secret: String,
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    closed: bool,
    connections: usize,
    /// By content id, the one read last at the end.
    pieces: VecDeque<(String, Arc<Vec<u8>>)>,
    /// The requests that wait for a piece, by their number.
    waiting: BTreeMap<u64, Waiting>,
    requests: u64,
}

struct Waiting {
    id: String,
    /// Its piece goes here, so that it cannot make room for others before.
    piece: Option<Arc<Vec<u8>>>,
}

impl State {
    fn piece(&mut self, id: &str) -> Option<Arc<Vec<u8>>> {
        let place = self.pieces.iter().position(|(held, _)| held == id)?;
        let found = self.pieces.remove(place)?;
        let bytes = Arc::clone(&found.1);
        self.pieces.push_back(found);
        Some(bytes)
    }

    /// Gives `bytes` to the requests that wait for them, and keeps them for
    /// the next.
    fn keep(&mut self, id: &str, bytes: Vec<u8>) {
        let bytes = Arc::new(bytes);
        for one in self.waiting.values_mut().filter(|one| one.id == id) {
            one.piece = Some(Arc::clone(&bytes));
        }
        self.pieces.retain(|(held, _)| held != id);
        self.pieces.push_back((id.to_owned(), bytes));
        let sizes = self.pieces.iter().map(|(_, bytes)| bytes.len());
        let mut held = sizes.fold(0, usize::saturating_add);
        while held > HELD && self.pieces.len() > 1 {
            let Some((_, oldest)) = self.pieces.pop_front() else {
                return;
            };
            held = held.saturating_sub(oldest.len());
        }
    }
}

#[uniffi::export]
impl PieceServer {
    /// Starts a server on a free port, with nothing to give out yet.
    #[uniffi::constructor]
    pub fn open() -> Result<Arc<Self>> {
        let secret = ws_crypto::random_bytes::<16>()?
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(crate::failed)?;
        let at = listener.local_addr().map_err(crate::failed)?;
        let path = format!("http://{at}/{secret}/");
        let shared = Arc::new(Shared {
            secret,
            state: Mutex::default(),
            changed: Condvar::new(),
        });
        let accepts = Arc::clone(&shared);
        thread::Builder::new()
            .spawn(move || accepts.accept(listener))
            .map_err(crate::failed)?;
        Ok(Arc::new(Self { at, path, shared }))
    }

    /// The address of a piece is this and its content id in hexadecimal. So a
    /// playlist names its segments as they are. It opens every piece, so it
    /// belongs in no log.
    pub fn address(&self) -> String {
        self.path.clone()
    }

    /// The content ids of the pieces that the player waits for, the one it
    /// asked for first at the beginning. `None` once the server ended, also
    /// when the system ended it, as iOS may in the background.
    pub fn wanted(&self) -> Option<Vec<String>> {
        let state = self.shared.state();
        let mut wanted: Vec<String> = Vec::new();
        for Waiting { id, piece } in state.waiting.values() {
            if piece.is_none() && !wanted.contains(id) {
                wanted.push(id.clone());
            }
        }
        (!state.closed).then_some(wanted)
    }

    /// Gives `bytes` to whoever asks for `content_id`. Fails with
    /// `invalid_input`, and gives out nothing, if they are not its bytes.
    pub fn put(&self, content_id: &str, bytes: Vec<u8>) -> Result<()> {
        if ws_ffi::content_id_text(&bytes) != content_id {
            return Err(ErrorCode::InvalidInput.into());
        }
        let mut state = self.shared.state();
        if !state.closed {
            state.keep(content_id, bytes);
        }
        self.shared.changed.notify_all();
        Ok(())
    }

    /// Ends the requests that wait for `content_id` with an error. The next
    /// one waits again.
    pub fn fail(&self, content_id: &str) {
        let other = |one: &Waiting| one.id != content_id || one.piece.is_some();
        self.shared.state().waiting.retain(|_, one| other(one));
        self.shared.changed.notify_all();
    }

    /// Ends the server and every answer it still gives, and frees the pieces.
    pub fn close(&self) {
        if !self.shared.end() {
            return;
        }
        // The server waits for a connection, and sees at the next one that it
        // ended. It then closes the port before this connection, which stays
        // until then, so that the server cannot miss it.
        if let Ok(mut last) = TcpStream::connect_timeout(&self.at, TICK) {
            let _ = last.set_read_timeout(Some(TICK));
            let _ = last.read(&mut [0]);
        }
    }
}

impl Drop for PieceServer {
    fn drop(&mut self) {
        self.close();
    }
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Returns whether it was open.
    fn end(&self) -> bool {
        let mut state = self.state();
        let open = !state.closed;
        state.closed = true;
        state.pieces.clear();
        self.changed.notify_all();
        open
    }

    fn accept(self: &Arc<Self>, listener: TcpListener) {
        let mut last = None;
        while !self.state().closed {
            let stream = match listener.accept() {
                Ok((stream, _)) => stream,
                // Of the one connection. Any other error is the port's.
                Err(error) if ended(&error) || error.kind() == ErrorKind::Interrupted => continue,
                Err(_) => break,
            };
            if let Some(connection) = Connection::new(self) {
                // Without a thread the connection ends here.
                let _ = thread::Builder::new().spawn(move || connection.0.answer(&stream));
            } else if self.state().closed {
                last = Some(stream);
            }
        }
        self.end();
        drop(listener);
        drop(last);
    }

    /// Answers one request. An error of the connection ends it.
    fn answer(&self, stream: &TcpStream) -> Option<()> {
        let request = self.read_request(stream)?;
        let Some(id) = self.asked(&request) else {
            return self.send(stream, "404 Not Found", "text/plain", &[]);
        };
        let Some(piece) = self.wait(stream, id) else {
            return self.send(stream, "502 Bad Gateway", "text/plain", &[]);
        };
        let kind = if piece.starts_with(b"#EXTM3U") {
            "application/vnd.apple.mpegurl"
        } else {
            "video/mp4"
        };
        self.send(stream, "200 OK", kind, &piece)
    }

    /// Reads a request up to its empty line. `None` if it is too long, takes too
    /// long or goes on after that line, or if the server ends.
    fn read_request(&self, mut stream: &TcpStream) -> Option<Vec<u8>> {
        let until = Instant::now().checked_add(PATIENCE)?;
        let mut request = Vec::new();
        let mut block = [0; 1024];
        while !request.ends_with(b"\r\n\r\n") {
            if self.state().closed {
                return None;
            }
            let left = until.checked_duration_since(Instant::now())?;
            stream
                .set_read_timeout(Some(left.clamp(Duration::from_millis(1), TICK)))
                .ok()?;
            match stream.read(&mut block) {
                Ok(0) => return None,
                Ok(read) => request.extend_from_slice(block.get(..read)?),
                Err(error) if unfinished(&error) => {}
                Err(_) => return None,
            }
            if request.len() > REQUEST {
                return None;
            }
        }
        Some(request)
    }

    /// The content id that `request` asks for, if it names the secret path.
    fn asked<'a>(&self, request: &'a [u8]) -> Option<&'a str> {
        let line = str::from_utf8(request).ok()?.lines().next()?;
        let (path, version) = line.strip_prefix("GET /")?.split_once(' ')?;
        let (secret, id) = path.split_once('/')?;
        let known = secret.as_bytes().ct_eq(self.secret.as_bytes());
        let hexadecimal = |byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
        (bool::from(known)
            && version.starts_with("HTTP/1.")
            && id.len() == 66
            && id.bytes().all(hexadecimal))
        .then_some(id)
    }

    /// The piece `id`, once the app brought it. `None` if it does not come,
    /// if the server ends, or if nobody waits on `stream` any more.
    fn wait(&self, stream: &TcpStream, id: &str) -> Option<Arc<Vec<u8>>> {
        let mut state = self.state();
        let number = state.requests;
        state.requests = number.checked_add(1)?;
        let piece = state.piece(id);
        let id = id.to_owned();
        state.waiting.insert(number, Waiting { id, piece });
        let piece = loop {
            // It is not there any more once the app said that no piece comes.
            let piece = state.waiting.get(&number).map(|one| one.piece.clone());
            if state.closed || piece.is_none() || gone(stream) {
                break None;
            }
            if let Some(piece @ Some(_)) = piece {
                break piece;
            }
            (state, _) = self
                .changed
                .wait_timeout(state, TICK)
                .unwrap_or_else(PoisonError::into_inner);
        };
        state.waiting.remove(&number);
        piece
    }

    /// Sends an answer. It may take as long as the player likes, which reads
    /// no further while it holds enough, but ends with the server.
    fn send(&self, mut stream: &TcpStream, status: &str, kind: &str, body: &[u8]) -> Option<()> {
        let head = format!(
            "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\
             Cache-Control: no-store\r\nConnection: close\r\n\r\n",
            body.len()
        );
        stream.set_write_timeout(Some(TICK)).ok()?;
        for mut rest in [head.as_bytes(), body] {
            while !rest.is_empty() {
                if self.state().closed {
                    return None;
                }
                match stream.write(rest) {
                    Ok(0) => return None,
                    Ok(sent) => rest = rest.get(sent..)?,
                    Err(error) if unfinished(&error) => {}
                    Err(_) => return None,
                }
            }
        }
        Some(())
    }
}

/// One of the connections that may be open at a time.
struct Connection(Arc<Shared>);

impl Connection {
    fn new(shared: &Arc<Shared>) -> Option<Self> {
        let mut state = shared.state();
        let count = state.connections.checked_add(1)?;
        if state.closed || count > CONNECTIONS {
            return None;
        }
        state.connections = count;
        Some(Self(Arc::clone(shared)))
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        let mut state = self.0.state();
        state.connections = state.connections.saturating_sub(1);
    }
}

/// Whether the other end broke the connection off.
fn ended(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::ConnectionAborted | ErrorKind::ConnectionReset
    )
}

fn unfinished(error: &std::io::Error) -> bool {
    // A time limit is `WouldBlock` or `TimedOut`, by the system.
    matches!(
        error.kind(),
        ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
    )
}

/// Whether the other end closed the connection.
fn gone(stream: &TcpStream) -> bool {
    if stream.set_nonblocking(true).is_err() {
        return true;
    }
    let seen = stream.peek(&mut [0]);
    let alive = match seen {
        Ok(read) => read > 0,
        Err(error) => unfinished(&error),
    };
    stream.set_nonblocking(false).is_err() || !alive
}
