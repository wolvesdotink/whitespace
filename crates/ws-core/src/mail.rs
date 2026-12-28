//! Sending an email: the interface a mail provider implements, so that a
//! module can write to a person without knowing who carries the mail.

use std::any::Any;
use std::future::Future;
use std::pin::Pin;
use std::time::SystemTime;

/// An email of the hub to one person: plain text, no picture, no
/// attachment.
///
/// It has no `Debug`, so that no log line shows the address or the text.
#[derive(Clone, Copy)]
pub struct Mail<'a> {
    /// The address it goes to.
    pub to: &'a str,
    /// The subject, on one line.
    pub subject: &'a str,
    /// The text.
    pub text: &'a str,
    /// Names the mail. One that is sent again keeps its id, so that a
    /// mailbox can drop the second copy.
    pub id: [u8; 16],
    /// When the hub wrote it. It stays the same when the mail is sent again.
    pub written_at: SystemTime,
}

/// A mail that did not go out, or of which nobody knows whether it did.
///
/// It holds no text, since a provider's answer often repeats the address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the mail failed at {step}{}", .status.map(|status| format!(", status {status}")).unwrap_or_default())]
pub struct MailError {
    /// The step that failed.
    pub step: &'static str,
    /// The provider's status, if it answered with one.
    pub status: Option<u16>,
}

/// The future [`MailSender::send`] returns.
pub type MailFuture<'a> = Pin<Box<dyn Future<Output = Result<(), MailError>> + Send + 'a>>;

/// Hands mails to the provider that delivers them.
///
/// The caller calls it outside any transaction, and tries again later
/// with the same mail after an error. A binary without a sender leaves it
/// out of the state, and the hub then offers nothing that needs a mail.
pub trait MailSender: Any + Send + Sync + 'static {
    /// Hands `mail` over. `Ok` means that the provider took it, not that it
    /// arrived. It ends by itself, also when the provider says nothing.
    fn send<'a>(&'a self, mail: Mail<'a>) -> MailFuture<'a>;
}
