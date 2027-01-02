//! Waking a device: the interface a push service implements, so that the
//! notifications module can wake a device without knowing which service
//! reaches it, and the binaries can hand it one per kind.

use std::any::Any;
use std::future::Future;
use std::pin::Pin;

use sqlx::PgConnection;
use ws_protocol::{AccountId, KeyId};

use crate::LookupFuture;

/// The kind of a push service, which says what an address of it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PushKind {
    /// A browser's push service (RFC 8030). The address is the `https`
    /// endpoint the browser gave the page.
    Web,
    /// Apple's push service, for the app on an iPhone. The address is the
    /// device token in lowercase hex.
    Apple,
    /// Firebase Cloud Messaging, for the app on an Android phone. The
    /// address is the Firebase installation id.
    Google,
    /// A distributor that the person picked on an Android phone, by
    /// UnifiedPush. The address is an `https` endpoint at any server.
    UnifiedPush,
}

impl PushKind {
    /// Every kind.
    pub const ALL: [Self; 4] = [Self::Web, Self::Apple, Self::Google, Self::UnifiedPush];

    /// The stable name the hub stores.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Web => "web",
            Self::Apple => "apple",
            Self::Google => "google",
            Self::UnifiedPush => "unified_push",
        }
    }

    /// The kind with the name `code`, or `None`.
    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.code() == code)
    }
}

/// Which text a phone shows for a wake-up. It follows from what the account
/// chose, never from the cause, so a push service cannot tell a sign-in from
/// something else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushText {
    /// The account gets a push for its keys alone.
    SignIn,
    /// The account also gets pushes for something new in its list, or for
    /// messages.
    News,
}

/// What a push service said of a wake-up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wake {
    /// It took the wake-up and delivers it when it can.
    Taken,
    /// The address reaches no device any more, and never will.
    Gone,
}

/// A wake-up the push service did not take. The detail is for the log, so
/// it names neither the address nor anything the service wrote. The caller
/// tries again later.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the push failed: {0}")]
pub struct PushError(pub String);

/// The future [`PushProvider::wake`] returns.
pub type WakeFuture<'a> = Pin<Box<dyn Future<Output = Result<Wake, PushError>> + Send + 'a>>;

/// Sends wake-ups through the push services of one [`PushKind`].
///
/// A wake-up carries nothing, so [`wake`](Self::wake) takes only the
/// address and the text the phone shows: no caller can hand it a name, a time
/// or a reason. The
/// notifications module calls it outside any request and transaction,
/// bounds its time by dropping the future, and may call it again for a
/// wake-up the service took. A binary without a provider for a kind leaves
/// it out of the state, and the hub refuses registrations of that kind.
pub trait PushProvider: Any + Send + Sync + 'static {
    /// The kind of the addresses it takes.
    fn kind(&self) -> PushKind;

    /// The public key a client must name to its push service to get an
    /// address this provider can use, if the kind has one: for
    /// [`PushKind::Web`] and [`PushKind::UnifiedPush`] the application server
    /// key of RFC 8292, in base64url.
    fn public_key(&self) -> Option<&str>;

    /// Whether the hub may send to `address`, which a client chose.
    fn accepts(&self, address: &str) -> bool;

    /// Wakes the device at `address`, which shows `text`. A browser has its
    /// own texts, and so has an app that a distributor woke, so their pushes
    /// carry none.
    fn wake<'a>(&'a self, address: &'a str, text: PushText) -> WakeFuture<'a>;
}

/// Wakes devices for private messages, if their account chose that.
///
/// The notifications module implements it, and the messaging module calls it
/// on the connection of its own transaction. So a message that is not kept
/// wakes nobody, and no event names who got one.
pub trait MessagePushes: Any + Send + Sync + 'static {
    /// The account `sender` sent an application message, which now waits in
    /// the queues of `devices`. What wakes nobody: the sender's own devices, an
    /// account behind a block and a closed one. Locks the push targets of the
    /// devices it wakes.
    fn arrived<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        sender: &'a AccountId,
        devices: &'a [KeyId],
    ) -> LookupFuture<'a, ()>;

    /// `device` read its queue, so a push that waits for a message is not
    /// needed, and the next message may wake it. Writes nothing for a device
    /// that no message woke since it last read.
    fn read<'a>(&'a self, conn: &'a mut PgConnection, device: &'a KeyId) -> LookupFuture<'a, ()>;
}
