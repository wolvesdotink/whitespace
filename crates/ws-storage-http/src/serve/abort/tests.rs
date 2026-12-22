//! What a connection still sends once a download of it must end.

use axum::Router;
use axum::extract::Request;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::super::serve_connection;
use super::super::tests::read_answer;
use super::*;

#[tokio::test]
async fn an_abort_refuses_every_byte_after_it() {
    let (mut peer, io) = tokio::io::duplex(1024);
    let (abort, aborted, mut io) = ConnectionAbort::new(io);
    io.write_all(b"before").await.unwrap();
    abort.abort();
    // The wait ends for an abort that came before it.
    aborted.wait().await;
    let error = io.write_all(b"after").await.unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::ConnectionAborted);
    assert!(io.flush().await.is_err());
    assert!(io.read(&mut [0u8; 8]).await.is_err());
    drop(io);
    let mut got = Vec::new();
    peer.read_to_end(&mut got).await.unwrap();
    assert_eq!(got, b"before");
}

/// A ticket of a download whose object never ends, and the receiver
/// that ends when the connection drops what the download held.
fn ticket(abort: &ConnectionAbort) -> (DownloadTicket, tokio::sync::oneshot::Receiver<()>) {
    let (held, released) = tokio::sync::oneshot::channel::<()>();
    let ticket = abort.watch_download(
        |_| {},
        std::future::pending(),
        Duration::from_secs(3600),
        Box::new(held),
        || {},
    );
    (ticket, released)
}

type Callback = Box<dyn FnOnce() + Send>;

/// A stand-in for the end signal of a download, with the contract of
/// `ws_storage::Download::on_end`: setting it runs every registered
/// callback before `set` returns, and a callback registered after it
/// was set runs at once.
#[derive(Clone, Default)]
struct Signal(Arc<Mutex<(bool, Vec<Callback>)>>);

impl Signal {
    fn register(&self) -> impl FnOnce(Callback) + use<> {
        let signal = self.clone();
        move |callback| {
            let mut state = signal.0.lock().unwrap();
            if state.0 {
                drop(state);
                callback();
            } else {
                state.1.push(callback);
            }
        }
    }

    fn set(&self) {
        let mut state = self.0.lock().unwrap();
        state.0 = true;
        for callback in std::mem::take(&mut state.1) {
            callback();
        }
    }
}

/// A runtime that is never driven. A task spawned while it is entered
/// is never polled, so a watcher spawned there never runs.
fn never_driven() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

/// Counts how often the connection was closed for an ended object.
#[derive(Clone, Default)]
struct Resets(Arc<std::sync::atomic::AtomicUsize>);

impl Resets {
    fn note(&self) -> impl FnOnce() + Send + 'static + use<> {
        let resets = Arc::clone(&self.0);
        move || {
            resets.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    fn get(&self) -> usize {
        self.0.load(std::sync::atomic::Ordering::SeqCst)
    }
}

/// Watches a download whose end signal is `signal`, with its watcher
/// on `idle`, where it never runs. Only the signal's callback can
/// close the connection then.
fn watched_with_idle_watcher(
    abort: &ConnectionAbort,
    signal: &Signal,
    idle: &tokio::runtime::Runtime,
    resets: &Resets,
) -> DownloadTicket {
    let _entered = idle.enter();
    abort.watch_download(
        signal.register(),
        std::future::pending(),
        Duration::from_secs(3600),
        Box::new(()),
        resets.note(),
    )
}

fn is_released(released: &mut tokio::sync::oneshot::Receiver<()>) -> bool {
    released.try_recv() == Err(tokio::sync::oneshot::error::TryRecvError::Closed)
}

#[tokio::test]
async fn what_a_download_holds_goes_at_a_flush_or_when_the_transport_closes() {
    let (_peer, io) = tokio::io::duplex(1024);
    let (abort, _aborted, mut io) = ConnectionAbort::new(io);
    let (download, mut released) = ticket(&abort);
    drop(download);
    assert!(!is_released(&mut released));
    io.flush().await.unwrap();
    assert!(is_released(&mut released));

    let (download, mut released) = ticket(&abort);
    drop(download);
    drop(io);
    assert!(is_released(&mut released));
    // After the transport closed, nothing is held any more.
    let (download, mut released) = ticket(&abort);
    drop(download);
    assert!(is_released(&mut released));
}

/// Completion and abort of a download: the first wins, the other does
/// nothing.
#[tokio::test]
async fn a_completed_download_closes_nothing_and_an_aborted_one_stays_aborted() {
    let (_peer, io) = tokio::io::duplex(1024);
    let (abort, _aborted, mut io) = ConnectionAbort::new(io);
    let (download, _released) = ticket(&abort);
    let cell = Arc::clone(&download.cell);
    drop(download);
    io.flush().await.unwrap();
    assert!(!abort.0.end_download(&cell));
    assert!(!abort.0.lock().admission.is_aborted());
    io.write_all(b"next").await.unwrap();

    let (download, _released) = ticket(&abort);
    assert!(download.abort());
    let cell = Arc::clone(&download.cell);
    // A stall after the end changes nothing.
    let (aborted, tail) = abort.0.lock().admission.stalled(&cell);
    assert!(!aborted && tail.is_none());
    drop(download);
    assert!(io.flush().await.is_err());
    drop(io);
    assert_eq!(cell.stage(), Stage::EndedBySignal);
}

/// Sets the object's end signal when it is dropped: its object ends
/// the moment the connection lets go of what the download held, that
/// is right after the download completed.
struct EndsWhenDropped(Signal, Option<tokio::sync::mpsc::UnboundedSender<()>>);

impl Drop for EndsWhenDropped {
    fn drop(&mut self) {
        self.0.set();
        if let Some(ended) = self.1.take() {
            let _ = ended.send(());
        }
    }
}

/// The download completes, and its object's end signal is set right
/// after, by the drop of what the download held: the signal finds the
/// download completed and closes nothing. The pipelined request after
/// the download is answered, and the connection stays open for one
/// more.
#[tokio::test]
async fn an_object_that_ends_right_after_its_download_completed_leaves_the_connection_open() {
    use axum::response::IntoResponse;

    let resets = Resets::default();
    let (observed, mut end_observed) = tokio::sync::mpsc::unbounded_channel::<()>();
    let download = {
        let resets = resets.clone();
        move |request: Request| async move {
            let abort = request.extensions().get::<ConnectionAbort>().unwrap();
            let signal = Signal::default();
            let ticket = abort.watch_download(
                signal.register(),
                std::future::pending(),
                Duration::from_secs(3600),
                Box::new(EndsWhenDropped(signal.clone(), Some(observed))),
                resets.note(),
            );
            // One chunk, then the end, which drops the ticket.
            let body = futures_util::stream::unfold(Some(ticket), |ticket| async move {
                ticket.map(|ticket| {
                    drop(ticket);
                    (
                        Ok::<_, std::io::Error>(bytes::Bytes::from_static(b"object")),
                        None,
                    )
                })
            });
            (
                [(axum::http::header::CONTENT_LENGTH, "6")],
                axum::body::Body::from_stream(body),
            )
                .into_response()
        }
    };
    let router = Router::new()
        .route("/download", axum::routing::get(download))
        .route("/other", axum::routing::get(|| async { "other" }));
    let (client, server) = tokio::io::duplex(1 << 16);
    tokio::spawn(serve_connection(server, router, Duration::from_secs(3600)));
    let mut client = tokio::io::BufReader::new(client);
    client
        .get_mut()
        .write_all(
            b"GET /download HTTP/1.1\r\nHost: provider\r\n\r\n\
              HEAD /other HTTP/1.1\r\nHost: provider\r\n\r\n",
        )
        .await
        .unwrap();
    let (status, body) = read_answer(&mut client, false).await;
    assert_eq!(
        (status.as_str(), body.as_slice()),
        ("HTTP/1.1 200 OK", &b"object"[..])
    );
    let (status, _) = read_answer(&mut client, true).await;
    assert_eq!(status, "HTTP/1.1 200 OK");
    // The signal was set, and its callback has returned.
    end_observed.recv().await.unwrap();
    client
        .get_mut()
        .write_all(b"GET /other HTTP/1.1\r\nHost: provider\r\n\r\n")
        .await
        .unwrap();
    let (status, body) = read_answer(&mut client, false).await;
    assert_eq!(
        (status.as_str(), body.as_slice()),
        ("HTTP/1.1 200 OK", &b"other"[..])
    );
    assert_eq!(resets.get(), 0);
}

/// What the paused transport and the aborting thread saw, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seen {
    WriteStarted,
    WriteEnded,
    AbortReturned,
    SignalReturned,
}

/// A transport whose first write tells the test that it started, and
/// then blocks its thread until the test lets it go on.
struct PausedWrite {
    seen: Arc<Mutex<Vec<Seen>>>,
    started: std::sync::mpsc::Sender<()>,
    go: std::sync::mpsc::Receiver<()>,
    pause: bool,
}

impl AsyncWrite for PausedWrite {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        self.seen.lock().unwrap().push(Seen::WriteStarted);
        if std::mem::take(&mut self.pause) {
            self.started.send(()).unwrap();
            // An error means the test gave up; the write ends then.
            let _ = self.go.recv();
        }
        self.seen.lock().unwrap().push(Seen::WriteEnded);
        Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

/// The abort starts on one thread while a write is inside the
/// transport on a worker thread of the runtime. It returns only after
/// that write returned, and no write starts after it returned.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_abort_waits_for_a_write_in_progress_and_no_write_starts_after_it() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (started, write_started) = std::sync::mpsc::channel();
    let (go, wait) = std::sync::mpsc::channel();
    let transport = PausedWrite {
        seen: Arc::clone(&seen),
        started,
        go: wait,
        pause: true,
    };
    let (abort, _aborted, mut io) = ConnectionAbort::new(transport);
    let (events, event) = std::sync::mpsc::channel::<&str>();
    let contended = std::sync::Mutex::new(events.clone());
    assert!(
        abort
            .0
            .contended
            .set(Box::new(move || {
                let _ = contended.lock().unwrap().send("contended");
            }))
            .is_ok()
    );
    let (again, write_again) = tokio::sync::oneshot::channel::<()>();
    let writing = tokio::spawn(async move {
        let first = io.write(b"first").await.map_err(|e| e.kind());
        write_again.await.unwrap();
        let second = io.write(b"second").await.map_err(|e| e.kind());
        (first, second)
    });
    let observed = Arc::clone(&seen);
    // The blocking waits run off the runtime's threads.
    tokio::task::spawn_blocking(move || {
        write_started.recv().unwrap();
        let aborting = std::thread::spawn(move || {
            abort.abort();
            observed.lock().unwrap().push(Seen::AbortReturned);
            let _ = events.send("returned");
        });
        assert_eq!(
            event.recv().unwrap(),
            "contended",
            "the abort returned while a write was inside the transport"
        );
        go.send(()).unwrap();
        aborting.join().unwrap();
        while event.recv().unwrap() != "returned" {}
    })
    .await
    .unwrap();
    // A write that starts after the abort returned is refused.
    again.send(()).unwrap();
    let (first, second) = writing.await.unwrap();
    assert_eq!(first, Ok(5));
    assert_eq!(second, Err(std::io::ErrorKind::ConnectionAborted));
    assert_eq!(
        *seen.lock().unwrap(),
        [Seen::WriteStarted, Seen::WriteEnded, Seen::AbortReturned]
    );
}

/// The end signal of a download is set on one thread while a write
/// of its connection is inside the transport on a worker thread of the
/// runtime. The download's watcher is on a runtime that never runs, so
/// only the signal's own callback can close the connection. The
/// setter returns only after that write returned, and no write starts
/// after it returned.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_signal_waits_for_a_write_in_progress_and_no_write_starts_after_it() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (started, write_started) = std::sync::mpsc::channel();
    let (go, wait) = std::sync::mpsc::channel();
    let transport = PausedWrite {
        seen: Arc::clone(&seen),
        started,
        go: wait,
        pause: true,
    };
    let (abort, _aborted, mut io) = ConnectionAbort::new(transport);
    let (events, event) = std::sync::mpsc::channel::<&str>();
    let contended = std::sync::Mutex::new(events.clone());
    assert!(
        abort
            .0
            .contended
            .set(Box::new(move || {
                let _ = contended.lock().unwrap().send("contended");
            }))
            .is_ok()
    );
    let signal = Signal::default();
    let idle = never_driven();
    let resets = Resets::default();
    let ticket = watched_with_idle_watcher(&abort, &signal, &idle, &resets);
    let (again, write_again) = tokio::sync::oneshot::channel::<()>();
    let writing = tokio::spawn(async move {
        let first = io.write(b"first").await.map_err(|e| e.kind());
        write_again.await.unwrap();
        let second = io.write(b"second").await.map_err(|e| e.kind());
        (first, second)
    });
    let observed = Arc::clone(&seen);
    // The blocking waits run off the runtime's threads.
    tokio::task::spawn_blocking(move || {
        write_started.recv().unwrap();
        let setting = std::thread::spawn(move || {
            signal.set();
            observed.lock().unwrap().push(Seen::SignalReturned);
            let _ = events.send("returned");
        });
        assert_eq!(
            event.recv().unwrap(),
            "contended",
            "the signal returned while a write was inside the transport"
        );
        go.send(()).unwrap();
        setting.join().unwrap();
        while event.recv().unwrap() != "returned" {}
    })
    .await
    .unwrap();
    // A write that starts after the setter returned is refused.
    again.send(()).unwrap();
    let (first, second) = writing.await.unwrap();
    assert_eq!(first, Ok(5));
    assert_eq!(second, Err(std::io::ErrorKind::ConnectionAborted));
    assert_eq!(
        *seen.lock().unwrap(),
        [Seen::WriteStarted, Seen::WriteEnded, Seen::SignalReturned]
    );
    assert_eq!(resets.get(), 1);
    drop(ticket);
    idle.shutdown_background();
}

/// A write passed admission and has not entered the transport when the
/// end signal is set. The request to end comes after the admission, so
/// the call runs to completion, as section 8.3 of the binding allows:
/// admission is the cut-off, not the entry into the transport. The
/// setter waits for that call, and the next call is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_admitted_before_the_request_runs_and_the_next_is_refused() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (started, _write_started) = std::sync::mpsc::channel();
    let (_go, wait) = std::sync::mpsc::channel();
    let transport = PausedWrite {
        seen: Arc::clone(&seen),
        started,
        go: wait,
        pause: false,
    };
    let (abort, _aborted, mut io) = ConnectionAbort::new(transport);
    let (events, event) = std::sync::mpsc::channel::<&str>();
    let contended = std::sync::Mutex::new(events.clone());
    assert!(
        abort
            .0
            .contended
            .set(Box::new(move || {
                let _ = contended.lock().unwrap().send("contended");
            }))
            .is_ok()
    );
    // The first admission tells the test and waits with the gate held,
    // before the call enters the transport.
    let (admitted, was_admitted) = std::sync::mpsc::channel::<()>();
    let (enter, may_enter) = std::sync::mpsc::channel::<()>();
    let pause = std::sync::Mutex::new(Some((admitted, may_enter)));
    assert!(
        abort
            .0
            .granted
            .set(Box::new(move || {
                let paused = pause.lock().unwrap().take();
                if let Some((admitted, may_enter)) = paused {
                    admitted.send(()).unwrap();
                    // An error means the test gave up; the call goes on.
                    let _ = may_enter.recv();
                }
            }))
            .is_ok()
    );
    let signal = Signal::default();
    let idle = never_driven();
    let resets = Resets::default();
    let ticket = watched_with_idle_watcher(&abort, &signal, &idle, &resets);
    let (again, write_again) = tokio::sync::oneshot::channel::<()>();
    let writing = tokio::spawn(async move {
        let first = io.write(b"first").await.map_err(|e| e.kind());
        write_again.await.unwrap();
        let second = io.write(b"second").await.map_err(|e| e.kind());
        (first, second)
    });
    let observed = Arc::clone(&seen);
    let before_entry = Arc::clone(&seen);
    // The blocking waits run off the runtime's threads.
    tokio::task::spawn_blocking(move || {
        was_admitted.recv().unwrap();
        let setting = std::thread::spawn(move || {
            signal.set();
            observed.lock().unwrap().push(Seen::SignalReturned);
            let _ = events.send("returned");
        });
        // The setter stored its request and waits for the gate.
        assert_eq!(
            event.recv().unwrap(),
            "contended",
            "the signal returned while an admitted call had not returned"
        );
        assert!(
            before_entry.lock().unwrap().is_empty(),
            "the call entered the transport before the test let it"
        );
        enter.send(()).unwrap();
        setting.join().unwrap();
        while event.recv().unwrap() != "returned" {}
    })
    .await
    .unwrap();
    again.send(()).unwrap();
    let (first, second) = writing.await.unwrap();
    assert_eq!(first, Ok(5));
    assert_eq!(second, Err(std::io::ErrorKind::ConnectionAborted));
    assert_eq!(
        *seen.lock().unwrap(),
        [Seen::WriteStarted, Seen::WriteEnded, Seen::SignalReturned]
    );
    assert_eq!(resets.get(), 1);
    drop(ticket);
    idle.shutdown_background();
}

/// A transport whose first write tells the test that it started,
/// blocks its thread until the test lets it go on, and then takes only
/// two bytes. It records every byte it takes, and counts flushes.
struct PartialWrite {
    taken: Arc<Mutex<Vec<u8>>>,
    flushes: Arc<std::sync::atomic::AtomicUsize>,
    started: std::sync::mpsc::Sender<()>,
    go: std::sync::mpsc::Receiver<()>,
    pause: bool,
}

impl AsyncWrite for PartialWrite {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let mut len = buf.len();
        if std::mem::take(&mut self.pause) {
            self.started.send(()).unwrap();
            // An error means the test gave up; the write ends then.
            let _ = self.go.recv();
            len = len.min(2);
        }
        self.taken.lock().unwrap().extend_from_slice(&buf[..len]);
        Poll::Ready(Ok(len))
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        self.flushes
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

/// The schedule of S28: a write is inside the transport with the gate
/// held, the end signal is set on another thread and its setter
/// blocks on the gate, the write returns having taken part of its
/// bytes, and the server tries again, with a flush first if
/// `flush_between`, while the setter still waits. The setter is held
/// in the hook that runs when it finds the gate taken, so the server's
/// next call takes the gate before it. That call must be refused, and
/// no byte of it may reach the transport.
async fn the_call_after_a_partial_write_is_refused_while_the_setter_waits(flush_between: bool) {
    let taken = Arc::new(Mutex::new(Vec::new()));
    let flushes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (started, write_started) = std::sync::mpsc::channel();
    let (go, wait) = std::sync::mpsc::channel();
    let transport = PartialWrite {
        taken: Arc::clone(&taken),
        flushes: Arc::clone(&flushes),
        started,
        go: wait,
        pause: true,
    };
    let (abort, _aborted, mut io) = ConnectionAbort::new(transport);
    let (events, event) = std::sync::mpsc::channel::<&str>();
    let (setter_go, setter_wait) = std::sync::mpsc::channel::<()>();
    let contended = std::sync::Mutex::new((events.clone(), setter_wait));
    assert!(
        abort
            .0
            .contended
            .set(Box::new(move || {
                let hold = contended.lock().unwrap();
                let _ = hold.0.send("contended");
                // Holds the setter until the test lets it take the
                // gate.
                let _ = hold.1.recv();
            }))
            .is_ok()
    );
    let signal = Signal::default();
    let idle = never_driven();
    let resets = Resets::default();
    let ticket = watched_with_idle_watcher(&abort, &signal, &idle, &resets);
    let (first_returned, first) = tokio::sync::oneshot::channel();
    let (next, try_next) = tokio::sync::oneshot::channel::<()>();
    let writing = tokio::spawn(async move {
        first_returned
            .send(io.write(b"first").await.map_err(|e| e.kind()))
            .unwrap();
        try_next.await.unwrap();
        let flushed = if flush_between {
            Some(io.flush().await.map_err(|e| e.kind()))
        } else {
            None
        };
        let second = io.write(b"rst").await.map_err(|e| e.kind());
        (flushed, second, io)
    });
    // The blocking waits run off the runtime's threads.
    let (setting, event) = tokio::task::spawn_blocking(move || {
        write_started.recv().unwrap();
        let setting = std::thread::spawn(move || {
            signal.set();
            let _ = events.send("returned");
        });
        assert_eq!(
            event.recv().unwrap(),
            "contended",
            "the setter returned while a write was inside the transport"
        );
        // The setter has made its request and waits for the gate. The
        // write goes on and takes two bytes.
        go.send(()).unwrap();
        (setting, event)
    })
    .await
    .unwrap();
    assert_eq!(first.await.unwrap(), Ok(2));
    // The server tries again while the setter still waits.
    next.send(()).unwrap();
    let (flushed, second, io) = writing.await.unwrap();
    if flush_between {
        assert_eq!(flushed, Some(Err(std::io::ErrorKind::ConnectionAborted)));
    }
    assert_eq!(second, Err(std::io::ErrorKind::ConnectionAborted));
    assert_eq!(*taken.lock().unwrap(), b"fi");
    assert_eq!(flushes.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert_eq!(
        event.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Empty),
        "the setter returned before the test let it take the gate"
    );
    // The setter takes the gate now, and returns.
    setter_go.send(()).unwrap();
    tokio::task::spawn_blocking(move || {
        setting.join().unwrap();
        assert_eq!(event.recv().unwrap(), "returned");
    })
    .await
    .unwrap();
    assert_eq!(resets.get(), 1);
    assert_eq!(ticket.cell.stage(), Stage::EndedBySignal);
    assert!(abort.0.lock().admission.is_aborted());
    drop(io);
    drop(ticket);
    idle.shutdown_background();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_write_after_a_partial_write_is_refused_while_the_setter_waits() {
    the_call_after_a_partial_write_is_refused_while_the_setter_waits(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_flush_after_a_partial_write_is_refused_while_the_setter_waits() {
    the_call_after_a_partial_write_is_refused_while_the_setter_waits(true).await;
}

/// The end signal is set between two writes, with the watcher on a
/// runtime that never runs: the next write is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_signal_between_two_writes_refuses_the_next_one() {
    let (mut peer, io) = tokio::io::duplex(1024);
    let (abort, aborted, mut io) = ConnectionAbort::new(io);
    let signal = Signal::default();
    let idle = never_driven();
    let resets = Resets::default();
    let ticket = watched_with_idle_watcher(&abort, &signal, &idle, &resets);
    io.write_all(b"first").await.unwrap();
    signal.set();
    let error = io.write(b"second").await.unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::ConnectionAborted);
    assert_eq!(resets.get(), 1);
    assert_eq!(ticket.cell.stage(), Stage::EndedBySignal);
    aborted.wait().await;
    drop(io);
    let mut got = Vec::new();
    peer.read_to_end(&mut got).await.unwrap();
    assert_eq!(got, b"first");
    drop(ticket);
    idle.shutdown_background();
}

/// A download watched after its end signal was set closes the
/// connection at once, in the registration, with the watcher on a
/// runtime that never runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_download_whose_signal_was_set_before_it_was_watched_aborts_at_once() {
    let (_peer, io) = tokio::io::duplex(1024);
    let (abort, aborted, mut io) = ConnectionAbort::new(io);
    let signal = Signal::default();
    signal.set();
    let idle = never_driven();
    let resets = Resets::default();
    let ticket = watched_with_idle_watcher(&abort, &signal, &idle, &resets);
    assert!(abort.0.lock().admission.is_aborted());
    assert_eq!(ticket.cell.stage(), Stage::EndedBySignal);
    assert_eq!(resets.get(), 1);
    let error = io.write(b"x").await.unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::ConnectionAborted);
    aborted.wait().await;
    drop(ticket);
    idle.shutdown_background();
}

/// A completed download's signal closes nothing, also with no task
/// between the completion and the signal.
#[tokio::test]
async fn a_signal_after_completion_closes_nothing() {
    let (_peer, io) = tokio::io::duplex(1024);
    let (abort, _aborted, mut io) = ConnectionAbort::new(io);
    let signal = Signal::default();
    let idle = never_driven();
    let resets = Resets::default();
    let ticket = watched_with_idle_watcher(&abort, &signal, &idle, &resets);
    let cell = Arc::clone(&ticket.cell);
    drop(ticket);
    io.flush().await.unwrap();
    signal.set();
    assert_eq!(cell.stage(), Stage::Completed);
    assert!(!abort.0.lock().admission.is_aborted());
    assert_eq!(resets.get(), 0);
    io.write_all(b"next").await.unwrap();
    idle.shutdown_background();
}

/// A transport that takes every byte while open and none while shut.
#[derive(Clone, Default)]
struct Valve(Arc<std::sync::atomic::AtomicBool>);

impl Valve {
    fn set(&self, open: bool) {
        self.0.store(open, std::sync::atomic::Ordering::SeqCst);
    }
}

impl AsyncWrite for Valve {
    fn poll_write(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        if self.0.load(std::sync::atomic::Ordering::SeqCst) {
            Poll::Ready(Ok(buf.len()))
        } else {
            Poll::Pending
        }
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

/// One write of the server, as hyper makes it.
fn write_once<I: AsyncWrite + Unpin>(io: &mut TrackedIo<I>) -> Poll<std::io::Result<usize>> {
    let mut cx = Context::from_waker(std::task::Waker::noop());
    Pin::new(io).poll_write(&mut cx, b"x")
}

/// Polls `future` once.
async fn poll_once<F: Future + Unpin>(future: &mut F) -> Poll<F::Output> {
    std::future::poll_fn(|cx| Poll::Ready(Pin::new(&mut *future).poll(cx))).await
}

const LIMIT: Duration = Duration::from_secs(10);

/// The transport takes bytes just before the deadline, and the
/// watcher runs only after it, when both its timer and the news of the
/// progress are ready. Each round gives its select another chance to
/// take the timer first.
#[tokio::test(start_paused = true)]
async fn progress_just_before_the_write_deadline_keeps_the_connection() {
    for _ in 0..32 {
        let valve = Valve::default();
        let (abort, _aborted, mut io) = ConnectionAbort::new(valve.clone());
        assert!(write_once(&mut io).is_pending());
        let cell = abort.0.lock().admission.watch();
        let mut stalled = Box::pin(abort.0.abort_when_stalled(&cell, LIMIT));
        assert!(poll_once(&mut stalled).await.is_pending());
        tokio::time::advance(LIMIT - Duration::from_millis(1)).await;
        valve.set(true);
        assert!(write_once(&mut io).is_ready());
        // Nothing waits for the transport now, as while the body
        // waits on storage.
        valve.set(false);
        tokio::time::advance(Duration::from_millis(2)).await;
        assert!(
            poll_once(&mut stalled).await.is_pending(),
            "an obsolete deadline closed the connection"
        );
        assert!(!abort.0.lock().admission.is_aborted());
        tokio::time::advance(LIMIT * 3).await;
        assert!(poll_once(&mut stalled).await.is_pending());
        assert!(!abort.0.lock().admission.is_aborted());
    }
}

/// Bytes that wait the whole deadline without progress close the
/// connection, also when the server tries again meanwhile.
#[tokio::test(start_paused = true)]
async fn bytes_that_wait_the_whole_write_deadline_close_the_connection() {
    let valve = Valve::default();
    let (abort, aborted, mut io) = ConnectionAbort::new(valve.clone());
    assert!(write_once(&mut io).is_pending());
    let cell = abort.0.lock().admission.watch();
    let mut stalled = Box::pin(abort.0.abort_when_stalled(&cell, LIMIT));
    assert!(poll_once(&mut stalled).await.is_pending());
    tokio::time::advance(LIMIT - Duration::from_millis(1)).await;
    assert!(write_once(&mut io).is_pending());
    assert!(poll_once(&mut stalled).await.is_pending());
    tokio::time::advance(Duration::from_millis(1)).await;
    assert!(poll_once(&mut stalled).await.is_ready());
    aborted.wait().await;
    valve.set(true);
    assert!(matches!(write_once(&mut io), Poll::Ready(Err(_))));
}
