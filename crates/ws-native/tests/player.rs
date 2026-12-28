//! The server that the platform's player reads from, as a player and as
//! another app of the phone meet it.

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ws_native::PieceServer;

/// The port and the path of the pieces.
fn place(server: &PieceServer) -> (u16, String) {
    let address = server.address();
    let (at, path) = address
        .strip_prefix("http://127.0.0.1:")
        .and_then(|rest| rest.split_once('/'))
        .unwrap();
    (at.parse().unwrap(), format!("/{path}"))
}

fn send(port: u16, request: &str) -> TcpStream {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    // Only a mistake makes an answer take this long.
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    // It may have refused the connection already.
    let _ = stream.write_all(request.as_bytes());
    stream
}

/// The whole answer, up to where the server closed.
fn answer(mut stream: TcpStream) -> Vec<u8> {
    let mut answer = Vec::new();
    if let Err(error) = stream.read_to_end(&mut answer) {
        // A server that ends in the middle resets the connection.
        let ended = [ErrorKind::ConnectionReset, ErrorKind::ConnectionAborted];
        assert!(ended.contains(&error.kind()), "no end: {error}");
    }
    answer
}

fn get(path: &str) -> String {
    format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nRange: bytes=0-\r\n\r\n")
}

/// Asks for `id` as a player does, on a thread of its own.
fn ask(server: &PieceServer, id: &str) -> JoinHandle<Vec<u8>> {
    let (port, path) = place(server);
    let stream = send(port, &get(&format!("{path}{id}")));
    thread::spawn(move || answer(stream))
}

#[track_caller]
fn until(what: impl Fn() -> bool) {
    let begun = Instant::now();
    while !what() {
        assert!(begun.elapsed() < Duration::from_secs(10), "it never came");
        thread::sleep(Duration::from_millis(5));
    }
}

#[track_caller]
fn wanted(server: &PieceServer, ids: &[&str]) {
    until(|| server.wanted().unwrap() == ids);
}

fn starts(answer: &[u8], line: &str) {
    let text = String::from_utf8_lossy(answer);
    assert!(text.starts_with(line), "{text}");
}

#[test]
fn a_player_gets_a_piece_once_the_app_brought_it_and_never_other_bytes() {
    let server = PieceServer::open().unwrap();
    let list = b"#EXTM3U\n".to_vec();
    let [segment, list_id] = [&b"segment"[..], &list].map(ws_ffi::content_id_text);
    let early = ask(&server, &segment);
    wanted(&server, &[&segment]);
    let refused = server.put(&segment, b"segmenT".to_vec()).unwrap_err();
    assert_eq!(refused.to_string(), "invalid_input");
    wanted(&server, &[&segment]);
    server.put(&segment, b"segment".to_vec()).unwrap();

    for player in [early, ask(&server, &segment)] {
        let early = player.join().unwrap();
        starts(&early, "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\n");
        assert!(early.ends_with(
            b"\r\nContent-Length: 7\r\nCache-Control: no-store\r\nConnection: close\r\n\r\nsegment"
        ));
    }
    wanted(&server, &[]);
    server.put(&list_id, list).unwrap();
    let type_of_list = "HTTP/1.1 200 OK\r\nContent-Type: application/vnd.apple.mpegurl\r\n";
    starts(&ask(&server, &list_id).join().unwrap(), type_of_list);
}

#[test]
fn a_piece_that_does_not_come_ends_its_request_and_may_be_asked_for_again() {
    let server = PieceServer::open().unwrap();
    let [first, second] = [b"1", b"2"].map(|bytes| ws_ffi::content_id_text(bytes));
    let one = ask(&server, &first);
    wanted(&server, &[&first]);
    let two = ask(&server, &second);
    wanted(&server, &[&first, &second]);
    server.fail(&first);
    starts(&one.join().unwrap(), "HTTP/1.1 502 ");
    wanted(&server, &[&second]);
    let again = ask(&server, &first);
    wanted(&server, &[&second, &first]);
    for (bytes, player) in [(b"1", again), (b"2", two)] {
        server
            .put(&ws_ffi::content_id_text(bytes), bytes.to_vec())
            .unwrap();
        starts(&player.join().unwrap(), "HTTP/1.1 200 OK\r\n");
    }

    // The player jumped elsewhere, so nobody needs the piece.
    let third = ws_ffi::content_id_text(b"3");
    let (port, path) = place(&server);
    let left = send(port, &get(&format!("{path}{third}")));
    wanted(&server, &[&third]);
    drop(left);
    wanted(&server, &[]);
}

#[test]
fn another_app_of_the_phone_learns_nothing_and_asks_for_nothing() {
    let server = PieceServer::open().unwrap();
    let id = ws_ffi::content_id_text(b"piece");
    server.put(&id, b"piece".to_vec()).unwrap();
    let (port, path) = place(&server);
    let guess = format!("/{}/{id}", "0".repeat(32));
    let refused: Vec<_> = [
        get(&guess),
        get(&format!("//{id}")),
        get(&format!("/{id}")),
        get("/"),
        get(&path),
        get(&format!("{path}{}", id.to_uppercase())),
        get(&format!("{path}{id}/")),
        get(&format!("{path}{id}")).replace("GET", "HEAD"),
        get(&format!("{path}{id}")).replace("HTTP/1.1", "HTTP/2"),
        "\r\n\r\n".to_owned(),
    ]
    .iter()
    .map(|request| answer(send(port, request)))
    .collect();
    starts(&refused[0], "HTTP/1.1 404 Not Found\r\n");
    for (place, one) in refused.iter().enumerate() {
        assert_eq!(one, &refused[0], "request {place}");
    }
    assert_eq!(server.wanted().unwrap(), Vec::<String>::new());

    // Too long, and one that does not end: no answer.
    let long = get(&format!("{path}{id}")).replace("Range", &"R".repeat(9000));
    assert_eq!(answer(send(port, &long)), b"");
    let idle: Vec<_> = (0..16).map(|_| send(port, "GET /")).collect();
    let one_more = answer(send(port, &get(&format!("{path}{id}"))));
    assert_eq!(one_more, b"", "one connection too many");
    for one in idle {
        assert_eq!(answer(one), b"");
    }
    starts(&ask(&server, &id).join().unwrap(), "HTTP/1.1 200 OK\r\n");
}

#[test]
fn a_server_that_ended_answers_nobody() {
    let end: [fn(Arc<PieceServer>); 2] = [|server| server.close(), drop];
    for end in end {
        let server = PieceServer::open().unwrap();
        let (port, _) = place(&server);
        let large = vec![7; 32 * 1024 * 1024];
        let id = ws_ffi::content_id_text(&large);
        server.put(&id, large).unwrap();
        let (_, path) = place(&server);
        let mut reads = send(port, &get(&format!("{path}{id}")));
        reads.read_exact(&mut [0; 1000]).unwrap();
        let waits = ask(&server, &ws_ffi::content_id_text(b"late"));
        until(|| !server.wanted().unwrap().is_empty());
        end(server);
        assert_eq!(waits.join().unwrap(), b"");
        assert!(answer(reads).len() < 32 * 1024 * 1024);
        // To connect would wake the server, so this asks for its port. Another
        // program may take it in between, and give it back.
        until(|| TcpListener::bind(("127.0.0.1", port)).is_ok());
    }
    let server = PieceServer::open().unwrap();
    server.close();
    assert_eq!(server.wanted(), None);
}

#[test]
fn the_piece_read_the_longest_ago_makes_room() {
    let server = PieceServer::open().unwrap();
    let pieces: Vec<_> = (0..3).map(|byte| vec![byte; 24 * 1024 * 1024]).collect();
    let ids: Vec<_> = pieces
        .iter()
        .map(|one| ws_ffi::content_id_text(one))
        .collect();
    let mut pieces = ids.iter().zip(pieces);
    for (id, bytes) in pieces.by_ref().take(2) {
        server.put(id, bytes).unwrap();
    }
    starts(
        &ask(&server, &ids[0]).join().unwrap(),
        "HTTP/1.1 200 OK\r\n",
    );
    let (id, bytes) = pieces.next().unwrap();
    server.put(id, bytes).unwrap();
    starts(
        &ask(&server, &ids[0]).join().unwrap(),
        "HTTP/1.1 200 OK\r\n",
    );
    let gone = ask(&server, &ids[1]);
    wanted(&server, &[&ids[1]]);
    drop(server);
    assert_eq!(gone.join().unwrap(), b"");
}

#[test]
fn a_piece_reaches_who_waits_for_it_however_many_come_after_it() {
    let server = PieceServer::open().unwrap();
    let pieces: Vec<_> = (0..4).map(|byte| vec![byte; 40 * 1024 * 1024]).collect();
    let ids: Vec<_> = pieces
        .iter()
        .map(|one| ws_ffi::content_id_text(one))
        .collect();
    let players: Vec<_> = ids.iter().map(|id| ask(&server, id)).collect();
    until(|| server.wanted().unwrap().len() == 4);
    for (id, bytes) in ids.iter().zip(pieces) {
        server.put(id, bytes).unwrap();
        assert!(!server.wanted().unwrap().contains(id));
    }
    for player in players {
        starts(&player.join().unwrap(), "HTTP/1.1 200 OK\r\n");
    }
}
