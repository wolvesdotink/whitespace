//! HTTPS for a hub and its storage nodes: the guarded fetcher for an address
//! a stranger named, and [`HubClient`], the way back from a node to the hub
//! its operator named.
//!
//! The hub fetches from a storage node or an organisation's website, whose
//! address a stranger chose. [`Fetcher::fetch`]
//! makes one `GET` or `POST` under the rules of
//! `docs/decisions/0005-connect-a-node.md`, "Fetcher rules for the hub":
//! [`check_address`] takes only `https`, a DNS name and port 443, every
//! address the name resolves to must be global unicast, the connection
//! goes to a checked address, TLS verifies the name, no redirect is
//! followed, and size, time and [`Slots`] are bounded.
//!
//! With [`Egress::Process`] the fetch runs in a process of its own, which
//! the system keeps off the hub's private network: the hub asks it over a
//! local socket, and the program `ws-fetch` answers with [`serve`].
//!
//! The organisations module checks a website with the fetcher, and with
//! [`Fetcher::has_txt`] a record of its name.
//! [`check_node`] runs the hub's check of a node through it at connect
//! time, and [`confirm_provider`] the daily one after. The media module
//! calls both, and scans what [`fetch_object`] brings and keeps it with
//! [`deliver_lease`]. `ws-web-push` sends wake-ups through
//! [`Fetcher::push`], and `ws-phone-push` through [`Http2Client`] and
//! [`HubClient`], to the hosts of Apple and Google that its code names.
//! [`OperatorClient`] is for a service that the operator of this process
//! names, such as a storage bucket.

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

mod address;
mod http2;
mod hub;
mod node_check;
mod operator;
mod pieces;
mod process;
mod ranges;
mod request;
mod slots;
mod trial;
mod txt;

pub use address::{AddressError, CheckedAddress, check_address};
pub use http2::Http2Client;
pub use hub::HubClient;
pub use hyper::Method;
pub use node_check::{
    NODE_CHECK_TIME, NodeCheckError, NodeObject, Step, Upload, check_node, confirm_provider,
    deliver_lease, fetch_object, upload_object,
};
pub use operator::OperatorClient;
pub use pieces::Pieces;
pub use process::{Egress, serve};
pub use request::{Answer, FetchError, FetchRequest, Fetcher, deadline_for_size};
pub use slots::Slots;
pub use trial::{Trial, lease_result};
