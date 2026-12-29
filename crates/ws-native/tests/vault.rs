//! The storage under its two keys.

use ws_native::write_file;
use ws_native::{
    hand_root, open_root_key, open_session, read_file, seal_root_key, seal_session, unlock,
};

/// One test, because the storage is one per process.
#[test]
fn the_root_storage_key_serves_one_use_and_a_new_one_ends_the_sealed_root_key_and_nothing_else() {
    let folder = std::env::temp_dir().join(format!("ws-native-vault-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let locked = read_file("account").unwrap_err();
    assert_eq!(locked.to_string(), "unexpected", "before unlock");
    assert!(!hand_root(&[2; 32]), "before unlock");

    unlock(&[1; 32], folder.clone());
    let root = ws_ffi::RootKey::generate().unwrap();
    let hub = root.verifying_key();
    let session = ws_ffi::Session::generate(&[7; 16], &hub).unwrap();
    let unhanded = seal_root_key(&root).unwrap_err();
    assert_eq!(unhanded.to_string(), "unexpected");
    assert!(hand_root(&[2; 32]));
    let sealed_root = seal_root_key(&root).unwrap();
    let sealed_session = seal_session(&session).unwrap();
    write_file("account", Some(b"record".to_vec())).unwrap();
    let used_up = open_root_key(&sealed_root).unwrap_err();
    assert_eq!(used_up.to_string(), "unexpected");
    assert!(hand_root(&[2; 32]));
    assert!(open_root_key(&sealed_root).is_ok());

    unlock(&[1; 32], folder.clone());
    for _ in 0..2 {
        assert!(hand_root(&[3; 32]));
        let gone = open_root_key(&sealed_root).unwrap_err();
        assert_eq!(gone.to_string(), "state_corrupt");
    }
    let used_up = open_root_key(&sealed_root).unwrap_err();
    assert_eq!(used_up.to_string(), "unexpected");
    let again = open_session(&sealed_session, &hub).unwrap();
    assert_eq!(again.device_key_id(), session.device_key_id());
    assert_eq!(read_file("account").unwrap().unwrap(), b"record");

    // A file is sealed under its name, and a name stays in the folder.
    std::fs::rename(folder.join("account"), folder.join("viewer-state")).unwrap();
    let moved = read_file("viewer-state").unwrap_err();
    assert_eq!(moved.to_string(), "state_corrupt");
    for name in ["", ".account", "../account", "a/b"] {
        let refused = write_file(name, None).unwrap_err();
        assert_eq!(refused.to_string(), "invalid_input", "{name:?}");
    }
    std::fs::remove_dir_all(folder).unwrap();
}
