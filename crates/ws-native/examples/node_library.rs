//! The library as the tests of `packages/crypto` load it in Node: the one of
//! the phone app, with an entry that needs no Keychain. It takes random keys
//! of this process and a folder named after it in the system's temporary
//! folder.

#![expect(unsafe_code, reason = "the Node player looks symbols up by name")]

use std::sync::Mutex;

/// The storage keys, device and root, as the Keychain would keep them.
static KEYS: Mutex<Option<([u8; 32], [u8; 32])>> = Mutex::new(None);

/// Unlocks the storage, for `new_root` other than 0 with a new key kept for
/// the root key. Returns 1, or 0 if that failed.
#[unsafe(no_mangle)]
pub extern "C" fn ws_native_test_unlock(new_root: u8) -> u8 {
    let folder = std::env::temp_dir().join(format!("ws-native-{}", std::process::id()));
    let (Ok(device), Ok(root), Ok(mut keys)) = (
        ws_crypto::random_bytes(),
        ws_crypto::random_bytes(),
        KEYS.lock(),
    ) else {
        return 0;
    };
    let keys = keys.get_or_insert((device, root));
    if new_root != 0 {
        keys.1 = root;
    }
    if std::fs::create_dir_all(&folder).is_err() {
        return 0;
    }
    ws_native::unlock(&keys.0, folder);
    1
}

/// Hands over the key for the root key, for one use. Returns 1, or 0 if the
/// storage is not open.
#[unsafe(no_mangle)]
pub extern "C" fn ws_native_test_hand_root() -> u8 {
    let Ok(keys) = KEYS.lock() else { return 0 };
    u8::from(
        keys.as_ref()
            .is_some_and(|(_, root)| ws_native::hand_root(root)),
    )
}
