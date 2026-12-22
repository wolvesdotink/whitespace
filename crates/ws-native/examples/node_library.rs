//! The library as the tests of `packages/crypto` load it in Node: the one of
//! the phone app, with an entry that needs no Keychain. It takes
//! random keys and a folder named after the process in the system's temporary folder.

#![expect(unsafe_code, reason = "the Node player looks symbols up by name")]

/// Unlocks the storage. Returns 1, or 0 if that failed.
#[unsafe(no_mangle)]
pub extern "C" fn ws_native_test_unlock() -> u8 {
    let folder = std::env::temp_dir().join(format!("ws-native-{}", std::process::id()));
    let (Ok(device), Ok(root)) = (ws_crypto::random_bytes(), ws_crypto::random_bytes()) else {
        return 0;
    };
    if std::fs::create_dir_all(&folder).is_err() {
        return 0;
    }
    ws_native::unlock(&device, &root, folder);
    1
}
