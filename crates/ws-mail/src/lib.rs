//! Hands the hub's emails to a mail provider: [`Smtp`], a
//! [`MailSender`](ws_core::MailSender).
//!
//! The provider's server reads each mail, so nothing in it may be worth
//! reading for others. On the way there, neither the address, the text nor
//! the password leaves this process unencrypted: a provider that offers no
//! `STARTTLS`, or proves its name with no certificate the system trusts,
//! gets no more than the hub's own domain. No setting turns that off.

// Bytes from strangers reach this crate. In code outside tests, no index,
// slice, arithmetic, cast or call in the lists of clippy.toml may panic or
// wrap: use get, checked_*, try_from and iterators. See docs/engineering.md,
// "Types that refuse wrong states".
#![cfg_attr(
    not(test),
    warn(
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::string_slice,
        clippy::disallowed_methods,
        clippy::disallowed_macros
    )
)]

#[cfg(test)]
mod tests;

use std::fmt;
use std::time::Duration;

use lettre::Address;
use lettre::message::header::{ContentType, HeaderName, HeaderValue};
use lettre::message::{Mailbox, Message};
use lettre::transport::smtp::Error;
use lettre::transport::smtp::authentication::{Credentials, Mechanism};
use lettre::transport::smtp::client::{AsyncSmtpConnection, TlsParameters};
use lettre::transport::smtp::extension::ClientId;
use rustls_pki_types::ServerName;
use tokio::time::timeout;
use ws_core::{Mail, MailError, MailFuture, MailSender};

const HOST: &str = "WS_MAIL_HOST";
const PORT: &str = "WS_MAIL_PORT";
const USER: &str = "WS_MAIL_USER";
const PASSWORD: &str = "WS_MAIL_PASSWORD";
const FROM: &str = "WS_MAIL_FROM";

/// The port on which providers take mail from their customers (RFC 6409).
const SUBMISSION: u16 = 587;

/// The name beside the hub's address, which a mailbox shows in its list.
const NAME: &str = "Whitespace";

/// How long one address of the provider may take to answer. After it, the
/// next one gets its turn.
const CONNECT: Duration = Duration::from_secs(10);

/// How long a mail may take until the provider has it.
const PATIENCE: Duration = Duration::from_secs(30);

/// How long the goodbye may take after it. Both together end before a worker
/// that stops gives up on its tasks: the mail has gone out by then, and a
/// caller that never hears so sends it again.
const GOODBYE: Duration = Duration::from_secs(5);

/// A setting the sender cannot use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidSetting {
    /// The environment variable.
    pub var: &'static str,
    /// What is wrong with it, without its value.
    pub reason: &'static str,
}

/// Hands mails to the server of a provider, each over a connection of its
/// own.
pub struct Smtp {
    host: String,
    port: u16,
    credentials: Credentials,
    from: Address,
    tls: TlsParameters,
    patience: Duration,
}

impl fmt::Debug for Smtp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Smtp")
            .field("host", &self.host)
            .field("port", &self.port)
            .finish_non_exhaustive()
    }
}

impl Smtp {
    /// The sender with the settings `get` finds by the name of their
    /// environment variable, or `None` without any of them.
    ///
    /// # Errors
    ///
    /// If only a part of the settings is there, or one cannot be used.
    pub fn from_vars(get: impl Fn(&str) -> Option<String>) -> Result<Option<Self>, InvalidSetting> {
        let refused = |var, reason| InvalidSetting { var, reason };
        let port = get(PORT);
        let needed = [HOST, USER, PASSWORD, FROM].map(|var| (var, get(var)));
        if port.is_none() && needed.iter().all(|(_, value)| value.is_none()) {
            return Ok(None);
        }
        let [host, user, password, from] = needed.map(|(var, value)| {
            let value = value.ok_or(refused(var, "is not set, and another WS_MAIL setting is"))?;
            if value.chars().any(char::is_control) {
                return Err(refused(
                    var,
                    "holds a line break or another control character",
                ));
            }
            Ok(value)
        });
        let (host, user, password, from) = (host?, user?, password?, from?);
        let port = match port.map(|port| port.parse()) {
            None => SUBMISSION,
            Some(Ok(25)) => {
                return Err(refused(PORT, "is 25, which is for mail between providers"));
            }
            Some(Ok(465)) => {
                let reason = "is 465, where TLS comes first: use the provider's port with STARTTLS";
                return Err(refused(PORT, reason));
            }
            Some(Ok(0) | Err(_)) => return Err(refused(PORT, "is no port, such as 587")),
            Some(Ok(port)) => port,
        };
        if ServerName::try_from(host.as_str()).is_err() {
            return Err(refused(
                HOST,
                "is no name of a server, such as mail.example.org",
            ));
        }
        let from = Some(from)
            .filter(|from| from.is_ascii())
            .and_then(|from| from.parse::<Address>().ok())
            .ok_or(refused(FROM, "is no email address"))?;
        let tls = TlsParameters::new(host.clone())
            .map_err(|_| refused(HOST, "cannot be reached with TLS on this system"))?;
        Ok(Some(Self {
            host,
            port,
            credentials: Credentials::new(user, password),
            from,
            tls,
            patience: PATIENCE,
        }))
    }

    /// `mail` as the provider gets it: the same bytes each time.
    fn written(&self, mail: Mail<'_>) -> Option<Message> {
        let from = Mailbox::new(Some(NAME.to_owned()), self.from.clone());
        let id = format!(
            "<{:032x}@{}>",
            u128::from_be_bytes(mail.id),
            self.from.domain()
        );
        // So that no mailbox answers with a note about a holiday (RFC 3834).
        let automatic = HeaderName::new_from_ascii_str("Auto-Submitted");
        Message::builder()
            .from(from)
            .to(Mailbox::new(None, mail.to.parse().ok()?))
            .subject(mail.subject)
            .date(mail.written_at)
            .message_id(Some(id))
            .raw_header(HeaderValue::new(automatic, "auto-generated".to_owned()))
            .header(ContentType::TEXT_PLAIN)
            .body(mail.text.to_owned())
            .ok()
    }

    /// Everything until the provider has `mail`. Gives back the open
    /// connection.
    async fn hand_over(&self, mail: Mail<'_>) -> Result<AsyncSmtpConnection, MailError> {
        let message = self.written(mail).ok_or(failed("writing"))?;
        let hello = ClientId::Domain(self.from.domain().to_owned());
        let place = (self.host.as_str(), self.port);
        let mut server =
            AsyncSmtpConnection::connect_tokio1(place, Some(CONNECT), &hello, None, None)
                .await
                .map_err(at("connecting"))?;
        server
            .starttls(self.tls.clone(), &hello)
            .await
            .map_err(at("encrypting"))?;
        server
            .auth(&[Mechanism::Plain, Mechanism::Login], &self.credentials)
            .await
            .map_err(at("signing in"))?;
        server
            .send(message.envelope(), &message.formatted())
            .await
            .map_err(at("handing over"))?;
        Ok(server)
    }
}

impl MailSender for Smtp {
    fn send<'a>(&'a self, mail: Mail<'a>) -> MailFuture<'a> {
        Box::pin(async move {
            let mut server = timeout(self.patience, self.hand_over(mail))
                .await
                .map_err(|_| failed("waiting for the provider"))??;
            // The provider has the mail, whatever it says to the goodbye.
            let _ = timeout(GOODBYE.min(self.patience), server.quit()).await;
            Ok(())
        })
    }
}

const fn failed(step: &'static str) -> MailError {
    MailError { step, status: None }
}

/// What failed at `step`. Never the text of `err`: a provider's answer
/// often repeats the address.
fn at(step: &'static str) -> impl Fn(Error) -> MailError {
    move |err| MailError {
        step,
        status: err.status().map(u16::from),
    }
}
