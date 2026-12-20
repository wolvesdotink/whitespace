//! A staff key: what a staff member signs staff requests with.

use core::fmt;

use ws_crypto::SigningKey;
use ws_protocol::identity::{DEVICE_KEY_ALGORITHM, HttpRequest, RequestDomain, RequestSignature};
use ws_protocol::{KeyId, UnixTime};

use crate::encoding::{self, base64url, hex};
use crate::error::Result;
use crate::stored::{self, Kind};

/// A staff key: ML-DSA-65, the algorithm of a device key
/// (`docs/protocol/staff.md`, section 1).
///
/// It is a type of its own, apart from a [`Session`](crate::Session): it
/// signs staff requests under the staff context and nothing else, and a
/// session cannot sign one. Its stored form has its own kind tag, so it
/// does not load as a session or a root key, nor they as a staff key.
///
/// It names no staff id and no hub. The member makes it before an owner
/// enrols it, so the staff id the hub assigns comes later, and each
/// request names the hub it is for.
///
/// The secret stays inside the handle. Only
/// [`export_for_device_storage`](Self::export_for_device_storage) gives it
/// out, in the stored form of this crate.
pub struct StaffKey {
    key: SigningKey,
}

impl StaffKey {
    /// Generates a new staff key from the platform's secure random source.
    ///
    /// # Errors
    ///
    /// [`Randomness`](crate::ErrorCode::Randomness) if the source fails.
    pub fn generate() -> Result<Self> {
        Ok(Self {
            key: SigningKey::generate(DEVICE_KEY_ALGORITHM)?,
        })
    }

    /// Loads a staff key from the bytes that
    /// [`export_for_device_storage`](Self::export_for_device_storage)
    /// returned.
    ///
    /// # Errors
    ///
    /// [`WrongKeyKind`](crate::ErrorCode::WrongKeyKind) for the stored form
    /// of a root key or a session, and
    /// [`StateCorrupt`](crate::ErrorCode::StateCorrupt) for anything else
    /// that is not the stored form of a staff key.
    pub fn restore(stored: &[u8]) -> Result<Self> {
        let (_, seed) = stored::read(Kind::Staff, stored)?;
        Ok(Self {
            key: SigningKey::from_random_seed(DEVICE_KEY_ALGORITHM, &seed),
        })
    }

    /// The secret key in the stored form of this crate, for the device's
    /// protected storage and nowhere else. Anyone who holds these bytes
    /// acts as this staff member.
    ///
    /// The returned buffer is the caller's to wipe.
    pub fn export_for_device_storage(&self) -> Vec<u8> {
        stored::write(Kind::Staff, &[], self.key.export_seed()).to_vec()
    }

    /// The encoded verifying key as an owner sends it in
    /// `POST /staff/members` and puts it into `WS_STAFF_FIRST_OWNER_KEY`:
    /// base64url without padding of the tag byte `0x31` and the FIPS 204
    /// public key.
    pub fn verifying_key_text(&self) -> String {
        base64url(self.key.verifying_key().as_bytes())
    }

    /// The key id, 32 bytes.
    pub fn key_id(&self) -> Vec<u8> {
        KeyId::of(self.key.verifying_key()).as_bytes().to_vec()
    }

    /// Signs one staff request (`docs/protocol/staff.md`, section 2) for
    /// the staff member `staff`, 16 bytes, to the hub whose encoded
    /// ML-DSA-87 root key is `hub_root_key`, and returns the value of the
    /// `Whitespace-Signature` header.
    ///
    /// The other arguments are those of
    /// [`Session::sign_request`](crate::Session::sign_request). Each call
    /// draws a new nonce, so a retry must call this again.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](crate::ErrorCode::InvalidInput) for a staff id that
    /// is not 16 bytes or a hub root key that does not decode,
    /// [`UnsupportedAlgorithm`](crate::ErrorCode::UnsupportedAlgorithm) for
    /// a hub root key that is not ML-DSA-87, and the errors of
    /// [`Session::sign_request`](crate::Session::sign_request).
    #[expect(
        clippy::too_many_arguments,
        reason = "the hub, the staff id and one argument per part of the request the signature covers"
    )]
    pub fn sign_request(
        &self,
        hub_root_key: &[u8],
        staff: &[u8],
        method: &str,
        path: &str,
        query: &str,
        body: &[u8],
        device_time: u64,
    ) -> Result<String> {
        let audience = encoding::hub_audience(hub_root_key)?;
        // The staff id fills the account field (staff section 2).
        let staff = encoding::account(staff)?;
        let request = HttpRequest::new(method, path, query, body);
        Ok(RequestSignature::sign_in(
            RequestDomain::Staff,
            &self.key,
            staff,
            &audience,
            &request,
            UnixTime::from_secs(device_time),
            ws_protocol::identity::RequestNonce::generate()?,
        )?
        .to_header_value())
    }
}

impl fmt::Debug for StaffKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StaffKey")
            .field("key_id", &hex(&self.key_id()))
            .finish_non_exhaustive()
    }
}
