//! Bodies and headers of the HTTP binding of the storage protocol,
//! `docs/protocol/storage-http.md`.
//!
//! The signed structures travel as they are: a grant in the
//! `Whitespace-Grant` header of an upload, a lease inside a lease batch.
//! This module holds what the HTTP binding adds around them. None of it
//! is signed, and section 4 of the HTTP document says what a network
//! attacker can do with each.
//!
//! - [`LeaseBatch`]: the leases the hub delivers to a provider in one
//!   request.
//! - [`LeaseBatchAnswer`]: the provider's answer, one [`LeaseResult`] per
//!   lease: an acknowledgement or a refusal with a [`ProblemCode`].
//! - [`ProviderDescription`]: what a provider says about itself: the
//!   protocol versions it speaks and its limits.
//! - [`DelistPage`]: one page of the content ids the hub delisted for a
//!   provider.
//! - [`encode_grant_header`] and [`decode_grant_header`]: the grant
//!   envelope in the `Whitespace-Grant` header.
//!
//! Every body uses the fixed binary layout of section 6 of the storage
//! protocol: big-endian integers, explicit counts, an extension list at
//! the end and no trailing bytes. So each value has exactly one encoding,
//! and every parser checks each limit before it reads what the limit
//! applies to. The parsers never look at an HTTP header to decide how to
//! read a body.

mod code;
mod delist;
mod description;
mod grant_header;
mod lease_batch;

pub use code::ProblemCode;
pub use delist::{DELIST_PAGE_VERSION, DelistPage};
pub use description::{DESCRIPTION_VERSION, ProviderDescription};
pub use grant_header::{GRANT_HEADER, decode_grant_header, encode_grant_header};
pub use lease_batch::{
    LEASE_BATCH_ANSWER_VERSION, LEASE_BATCH_VERSION, LeaseBatch, LeaseBatchAnswer, LeaseResult,
};
