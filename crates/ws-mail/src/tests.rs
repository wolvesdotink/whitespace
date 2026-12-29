use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::SystemTime;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use lettre::transport::smtp::client::{Certificate, CertificateStore};
use rustls::pki_types::PrivateKeyDer;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;

use super::*;

const ADDRESS: &str = "Jemand@mail.example";
const SECRET: &str = "p\u{e4}ss \"word\"";

const MAIL: Mail<'_> = Mail {
    to: ADDRESS,
    subject: "Best\u{e4}tige diese Adresse",
    text: "Dein Code f\u{fc}r diese Adresse ist 12345678.\n",
    id: [7; 16],
    written_at: SystemTime::UNIX_EPOCH,
};

/// What the provider on 127.0.0.1 does other than a good one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fault {
    None,
    NoStartTls,
    RefusesStartTls,
    /// Another line in the packet that begins the encryption: what somebody
    /// on the way puts in, to have it read as the provider's.
    SpeaksAhead,
    /// A certificate the system does not trust.
    Stranger,
    /// A trusted certificate of another name.
    OtherName,
    NoLogin,
    RefusesLogin,
    RefusesAddress,
    SilentAtEnd,
    SilentAtGoodbye,
}

/// What the provider read: before the encryption, and after it.
#[derive(Default)]
struct Read {
    open: String,
    encrypted: String,
}

/// Starts the provider for one connection. Gives the sender that reaches
/// it, and what the provider will have read.
async fn provider(fault: Fault) -> (Smtp, JoinHandle<Read>) {
    let name = if fault == Fault::OtherName {
        "mail.example.org"
    } else {
        "127.0.0.1"
    };
    let issued = rcgen::generate_simple_self_signed([name.to_owned()]).unwrap();
    let key = PrivateKeyDer::try_from(issued.signing_key.serialize_der()).unwrap();
    let crypto = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(crypto)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![issued.cert.der().clone()], key)
        .unwrap();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let mut tls = TlsParameters::builder("127.0.0.1".to_owned());
    if fault != Fault::Stranger {
        let trusted = Certificate::from_der(issued.cert.der().to_vec()).unwrap();
        tls = tls
            .certificate_store(CertificateStore::None)
            .add_root_certificate(trusted);
    }
    let sender = Smtp {
        port,
        tls: tls.build().unwrap(),
        patience: if matches!(fault, Fault::SilentAtEnd | Fault::SilentAtGoodbye) {
            Duration::from_millis(500)
        } else {
            PATIENCE
        },
        ..Smtp::from_vars(good).unwrap().unwrap()
    };
    let task = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        serve(tcp, TlsAcceptor::from(Arc::new(config)), fault).await
    });
    (sender, task)
}

async fn serve(mut tcp: TcpStream, tls: TlsAcceptor, fault: Fault) -> Read {
    let mut read = Read::default();
    tcp.write_all(b"220 ready\r\n").await.unwrap();
    if !talk(&mut tcp, fault, false, &mut read.open).await {
        return read;
    }
    if let Ok(mut stream) = tls.accept(tcp).await {
        talk(&mut stream, fault, true, &mut read.encrypted).await;
    }
    read
}

/// Answers until the sender is gone, or asks for the encryption and gets it.
async fn talk(
    stream: &mut (impl AsyncRead + AsyncWrite + Unpin),
    fault: Fault,
    encrypted: bool,
    read: &mut String,
) -> bool {
    let mut stream = BufReader::new(stream);
    let mut content = false;
    loop {
        let start = read.len();
        if !matches!(stream.read_line(read).await, Ok(1..)) {
            return false;
        }
        let line = read[start..].trim_end();
        let answer = match line.split(' ').next().unwrap() {
            "." if fault == Fault::SilentAtEnd => continue,
            "." => {
                content = false;
                "250 taken"
            }
            _ if content => continue,
            "EHLO" if encrypted && fault == Fault::NoLogin => "250 hello",
            "EHLO" if encrypted => "250-hello\r\n250 AUTH LOGIN PLAIN",
            "EHLO" if fault == Fault::NoStartTls => "250-hello\r\n250 AUTH LOGIN PLAIN",
            "EHLO" => "250-hello\r\n250-AUTH LOGIN PLAIN\r\n250 STARTTLS",
            "STARTTLS" if fault == Fault::RefusesStartTls => "454 not now",
            "STARTTLS" if fault == Fault::SpeaksAhead => "220 go\r\n250 AUTH LOGIN PLAIN",
            "STARTTLS" => "220 go",
            "AUTH" if fault == Fault::RefusesLogin => "535 wrong password",
            "AUTH" => "235 welcome",
            "RCPT" if fault == Fault::RefusesAddress => "550 no mailbox Jemand@mail.example",
            "DATA" => {
                content = true;
                "354 go on"
            }
            "QUIT" if fault == Fault::SilentAtGoodbye => continue,
            _ => "250 fine",
        };
        let begins = line == "STARTTLS" && answer.starts_with("220");
        let answer = format!("{answer}\r\n");
        if stream.write_all(answer.as_bytes()).await.is_err() {
            return false;
        }
        if begins {
            return true;
        }
    }
}

fn good(var: &str) -> Option<String> {
    let value = match var {
        HOST => "127.0.0.1",
        USER => "hub",
        PASSWORD => SECRET,
        FROM => "hub@hub.example",
        _ => return None,
    };
    Some(value.to_owned())
}

/// A person gets the text with its umlauts, from the hub, and a mail that is
/// sent again is the same mail.
#[tokio::test]
async fn hands_over_a_mail_and_the_same_one_again() {
    let mut contents = Vec::new();
    for _ in 0..2 {
        let (sender, task) = provider(Fault::None).await;
        sender.send(MAIL).await.unwrap();
        let read = task.await.unwrap();
        let login = STANDARD.encode(format!("\0hub\0{SECRET}"));
        assert!(read.encrypted.contains(&format!("AUTH PLAIN {login}\r\n")));
        assert!(read.encrypted.contains("MAIL FROM:<hub@hub.example>"));
        assert!(read.encrypted.contains(&format!("RCPT TO:<{ADDRESS}>")));
        let (_, content) = read.encrypted.split_once("DATA\r\n").unwrap();
        contents.push(content.to_owned());
    }
    assert_eq!(contents[0], contents[1]);
    for part in [
        "From: Whitespace <hub@hub.example>\r\n",
        &format!("To: {ADDRESS}\r\n"),
        // "Bestätige", as RFC 2047 writes it.
        "Subject: =?utf-8?b?QmVzdMOkdGlnZQ==?= diese Adresse\r\n",
        "Date: Thu, 01 Jan 1970 00:00:00 +0000\r\n",
        "Message-ID: <07070707070707070707070707070707@hub.example>\r\n",
        "Auto-Submitted: auto-generated\r\n",
        "Content-Type: text/plain; charset=utf-8\r\n",
        "\r\n\r\nDein Code f=C3=BCr diese Adresse ist 12345678.\r\n",
    ] {
        assert!(contents[0].contains(part), "{part} in {}", contents[0]);
    }
}

/// Whoever stands between the hub and the provider, or takes its place,
/// learns neither the address nor the password.
#[tokio::test]
async fn nothing_goes_out_without_encryption_to_the_provider_itself() {
    for (fault, status) in [
        (Fault::NoStartTls, None),
        (Fault::RefusesStartTls, Some(454)),
        (Fault::SpeaksAhead, None),
        (Fault::Stranger, None),
        (Fault::OtherName, None),
    ] {
        let (sender, task) = provider(fault).await;
        let step = "encrypting";
        assert_eq!(sender.send(MAIL).await, Err(MailError { step, status }));
        let read = task.await.unwrap();
        assert!(read.open.starts_with("EHLO hub.example\r\n"));
        assert!(!read.open.contains("AUTH"), "{}", read.open);
        assert!(!read.open.contains("MAIL"), "{}", read.open);
        assert_eq!(read.encrypted, "");
    }
}

#[tokio::test]
async fn an_error_names_the_step_and_the_status_and_no_address() {
    for (fault, error) in [
        (Fault::NoLogin, "the mail failed at signing in"),
        (
            Fault::RefusesLogin,
            "the mail failed at signing in, status 535",
        ),
        (
            Fault::RefusesAddress,
            "the mail failed at handing over, status 550",
        ),
        (
            Fault::SilentAtEnd,
            "the mail failed at waiting for the provider",
        ),
    ] {
        let (sender, task) = provider(fault).await;
        assert_eq!(sender.send(MAIL).await.unwrap_err().to_string(), error);
        drop(sender);
        let read = task.await.unwrap();
        let named = read.encrypted.contains(ADDRESS);
        assert_eq!(named, !error.contains("signing in"));
    }
}

/// Otherwise the hub would send it again.
#[tokio::test]
async fn a_mail_the_provider_took_is_sent_although_it_says_no_goodbye() {
    let (sender, _task) = provider(Fault::SilentAtGoodbye).await;
    assert_eq!(sender.send(MAIL).await, Ok(()));
}

#[test]
fn reads_the_settings_and_refuses_what_it_cannot_use() {
    let with = |var: &'static str, value: Option<&'static str>| {
        Smtp::from_vars(move |name| {
            if name == var {
                value.map(str::to_owned)
            } else {
                good(name)
            }
        })
    };
    assert!(Smtp::from_vars(|_| None).unwrap().is_none());
    assert_eq!(with(PORT, None).unwrap().unwrap().port, 587);
    assert_eq!(with(PORT, Some("2525")).unwrap().unwrap().port, 2525);
    let shown = format!("{:?}", with(PORT, None).unwrap().unwrap());
    assert!(!shown.contains(SECRET), "{shown}");

    for (var, value) in [
        (HOST, None),
        (USER, None),
        (PASSWORD, None),
        (FROM, None),
        (PORT, Some("25")),
        (PORT, Some("465")),
        (PORT, Some("0")),
        (PORT, Some("submission")),
        (HOST, Some("smtp://mail.example.org")),
        (HOST, Some("mail.example.org:587")),
        (PASSWORD, Some("two\nlines")),
        (FROM, Some("hub.example")),
        (FROM, Some("Hub <hub@hub.example>")),
        (FROM, Some("hub@h\u{fc}b.example")),
    ] {
        assert_eq!(with(var, value).unwrap_err().var, var, "{value:?}");
    }
    let port_alone = Smtp::from_vars(|name| (name == PORT).then(|| "587".to_owned()));
    assert_eq!(port_alone.unwrap_err().var, HOST);
}
