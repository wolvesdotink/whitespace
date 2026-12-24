//! A server on 127.0.0.1 that answers as Stripe's reference says.

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use ws_stripe::{SecretKey, Stripe};

pub const SECRET: &str = "sk_test_made_up";

/// A request as it came in.
pub struct Asked {
    /// The method and the path.
    pub line: String,
    pub head: String,
    pub body: String,
}

/// A client whose requests get one of the answers each, in their order.
pub struct Stub {
    pub stripe: Stripe,
    served: JoinHandle<Vec<Asked>>,
}

impl Stub {
    pub async fn new(answers: Vec<Vec<u8>>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let served = tokio::spawn(async move {
            let mut asked = Vec::new();
            for answer in answers {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut head = Vec::new();
                while !head.ends_with(b"\r\n\r\n") {
                    head.push(socket.read_u8().await.unwrap());
                }
                let head = String::from_utf8(head).unwrap();
                let line = head.split(" HTTP/1.1").next().unwrap().to_owned();
                let length = head.split("\r\ncontent-length: ").nth(1);
                let length = length.map_or(0, |rest| {
                    rest.split("\r\n").next().unwrap().parse().unwrap()
                });
                let mut body = vec![0; length];
                socket.read_exact(&mut body).await.unwrap();
                let body = String::from_utf8(body).unwrap();
                asked.push(Asked { line, head, body });
                // The client may stop reading at its bound and close.
                let _ = socket.write_all(&answer).await;
            }
            asked
        });
        let stripe = Stripe::with_base(&base, SecretKey::new(SECRET).unwrap(), Vec::new()).unwrap();
        Self { stripe, served }
    }

    /// The requests, once there was one for each answer.
    pub async fn asked(self) -> Vec<Asked> {
        self.served.await.unwrap()
    }
}

/// The example `name` of Stripe's reference, with `change` applied.
pub fn example(name: &str, change: impl FnOnce(&mut Value)) -> Value {
    let path = format!("{}/tests/bodies/{name}.json", env!("CARGO_MANIFEST_DIR"));
    let mut sent = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    change(&mut sent);
    sent
}

/// A page of a list, as `api/pagination` shows it.
pub fn list(data: Vec<Value>, has_more: bool) -> Value {
    json!({"object": "list", "url": "/v1/things", "has_more": has_more, "data": data})
}

fn answer(status: u16, body: &str, length: usize) -> Vec<u8> {
    let kind = "content-type: application/json";
    let head = format!("HTTP/1.1 {status} X\r\n{kind}\r\ncontent-length: {length}\r\n\r\n");
    [head.as_bytes(), body.as_bytes()].concat()
}

/// The answer that holds `body`.
pub fn body(status: u16, body: &Value) -> Vec<u8> {
    let body = body.to_string();
    answer(status, &body, body.len())
}

/// One whose connection ends in the middle of `body`.
pub fn cut_off(body: &Value) -> Vec<u8> {
    let body = body.to_string();
    answer(200, &body[..body.len() / 2], body.len())
}
