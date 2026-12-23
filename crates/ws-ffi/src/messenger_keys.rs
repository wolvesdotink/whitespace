//! What the messenger gets of a device key.

use ws_crypto::{SignatureAlgorithm, SigningKey, derive_key};
use ws_protocol::{UnixTime, identity::MlsKeyCertificate};
use zeroize::Zeroizing;

use crate::error::{ErrorCode, Result};
use crate::{Session, encoding};

/// The context strings of the two keys that a device key gives.
const STATE_KEY: &str = "whitespace/messaging/v1/device-state";
const ROW_KEY: &str = "whitespace/messaging/v1/device-row";

impl Session {
    /// The keys that seal the state of the messenger and the app's rows beside
    /// it, 32 bytes each. For a `new` state the seed of a new MLS key follows,
    /// 32 bytes, and the certificate by which the device key vouches for it.
    ///
    /// The device key itself is not in there and cannot be computed from it.
    pub(crate) fn messenger_keys(&self, new: bool, now: u64) -> Result<Zeroizing<Vec<u8>>> {
        self.with_key(|key| {
            // Room for all of it, so that no part stays behind in a buffer that grew.
            let mut keys = Zeroizing::new(Vec::with_capacity(8192));
            for context in [STATE_KEY, ROW_KEY] {
                keys.extend_from_slice(derive_key(context, &[key.export_seed()]).export_bytes());
            }
            if new {
                let mls = SigningKey::generate(SignatureAlgorithm::MlDsa87)
                    .map_err(|_| ErrorCode::Randomness)?;
                let account = encoding::account(&self.account())?;
                let now = UnixTime::from_secs(now);
                let certificate =
                    MlsKeyCertificate::new(account, mls.verifying_key(), now)?.sign(key)?;
                keys.extend_from_slice(mls.export_seed());
                keys.extend_from_slice(certificate.as_bytes());
            }
            Ok(keys)
        })
    }
}
