//! What JavaScript opens a [`Messenger`] with. The rest of it needs no
//! adapter: its methods take and return what both bindings know, so
//! `wasm-bindgen` is on them as UniFFI is.

use js_sys::Uint8Array;
use wasm_bindgen::prelude::*;
use zeroize::Zeroizing;

use super::{Messenger, Result};
use crate::ClientError;

impl From<ClientError> for JsValue {
    fn from(error: ClientError) -> Self {
        JsError::new(error.code().as_str()).into()
    }
}

#[wasm_bindgen]
impl Messenger {
    /// The conversations of the device whose session made `keys`, a
    /// `MessengerKeys` of the other module. The copy of the keys that this gets
    /// is wiped. They are the last argument, as in `Session::restore`.
    #[wasm_bindgen(constructor)]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "bindings pass lists by value"
    )]
    pub fn from_keys(
        account: &[u8],
        names: Vec<String>,
        values: Vec<Uint8Array>,
        keys: Vec<u8>,
    ) -> Result<Messenger> {
        let keys = Zeroizing::new(keys);
        let values = values.iter().map(Uint8Array::to_vec).collect();
        Self::with_keys(account, &keys, &names, values)
    }
}
