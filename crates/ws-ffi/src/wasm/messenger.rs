//! What this module gives the one of the messenger.

use js_sys::{Uint8Array, WebAssembly};
use wasm_bindgen::prelude::*;
use zeroize::Zeroizing;

use super::{JsResult, Session, ViewerState, wrap};

/// The keys of the messenger. They stay in the memory of this module until
/// `free` wipes them.
#[wasm_bindgen]
pub struct MessengerKeys(Zeroizing<Vec<u8>>);

#[wasm_bindgen]
impl MessengerKeys {
    /// A view of the keys, not a copy: the other module copies them from here
    /// straight into its own memory. It is good until the next call into this
    /// module.
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "an address of this target has 32 bits"
    )]
    pub fn view(&self) -> Uint8Array {
        let memory: WebAssembly::Memory = wasm_bindgen::memory().unchecked_into();
        let (at, len) = (self.0.as_ptr() as u32, self.0.len() as u32);
        Uint8Array::new_with_byte_offset_and_length(&memory.buffer(), at, len)
    }
}

#[wasm_bindgen]
impl Session {
    /// The keys of the messenger, with a new MLS identity for a `new` state.
    #[wasm_bindgen(js_name = messengerKeys)]
    pub fn messenger_keys(&self, new: bool, now: u64) -> JsResult<MessengerKeys> {
        wrap(self.0.messenger_keys(new, now)).map(MessengerKeys)
    }
}

#[wasm_bindgen]
impl ViewerState {
    /// The verified standings of the device keys of `account`, in JSON.
    #[wasm_bindgen(js_name = keyStandings)]
    pub fn key_standings(
        &self,
        account: &[u8],
        standings: Vec<Uint8Array>,
        now: u64,
    ) -> JsResult<String> {
        let standings = standings.iter().map(Uint8Array::to_vec).collect();
        wrap(self.0.key_standings(account, standings, now))
    }
}
