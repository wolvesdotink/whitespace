//! The C symbols that hand over the storage keys and the folder, and on
//! Android a file that a person picked. The
//! generated bindings leave them out, but a script that uses the player
//! directly can still call them: see "What a script in the app reaches" in
//! `packages/crypto/README.md`.

#![expect(
    unsafe_code,
    reason = "Swift and Kotlin call unmangled symbols, Swift passes pointers, and Kotlin gives away the number of an open file"
)]

/// Swift's entry. Returns whether it took the key of the device.
///
/// # Safety
///
/// `device` points to 32 readable bytes and `folder` to a C string; both stay
/// valid during the call.
#[cfg(not(target_os = "android"))]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ws_native_unlock(
    device: *const [u8; 32],
    folder: *const core::ffi::c_char,
) -> bool {
    if device.is_null() || folder.is_null() {
        return false;
    }
    // SAFETY: neither is null, and the caller keeps the contract above.
    let (device, folder) = unsafe { (&*device, core::ffi::CStr::from_ptr(folder)) };
    let Ok(folder) = folder.to_str() else {
        return false;
    };
    crate::unlock(device, folder.into());
    true
}

/// Swift's entry for the key that seals the root key, for one use. Returns
/// whether it took it.
///
/// # Safety
///
/// `root` points to 32 readable bytes that stay valid during the call.
#[cfg(not(target_os = "android"))]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ws_native_hand_root(root: *const [u8; 32]) -> bool {
    if root.is_null() {
        return false;
    }
    // SAFETY: it is not null, and the caller keeps the contract above.
    crate::hand_root(unsafe { &*root })
}

/// Kotlin's entry, `VaultModule.open`. Returns whether it took the key of the
/// device.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_ink_wolves_whitespace_vault_VaultModule_open<'local>(
    mut env: jni::EnvUnowned<'local>,
    _module: jni::objects::JObject<'local>,
    device: jni::objects::JByteArray<'local>,
    folder: jni::objects::JString<'local>,
) -> jni::sys::jboolean {
    env.with_env(|env| -> jni::errors::Result<_> {
        let device = zeroize::Zeroizing::new(env.convert_byte_array(&device)?);
        let Ok(device) = device.as_slice().try_into() else {
            return Ok(false);
        };
        crate::unlock(device, folder.try_to_string(env)?.into());
        Ok(true)
    })
    .resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}

/// Kotlin's entry, `VaultModule.hand`, for the key that seals the root key,
/// for one use. Returns whether it took it.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_ink_wolves_whitespace_vault_VaultModule_hand<'local>(
    mut env: jni::EnvUnowned<'local>,
    _module: jni::objects::JObject<'local>,
    root: jni::objects::JByteArray<'local>,
) -> jni::sys::jboolean {
    env.with_env(|env| -> jni::errors::Result<_> {
        let root = zeroize::Zeroizing::new(env.convert_byte_array(&root)?);
        Ok(root.as_slice().try_into().is_ok_and(crate::hand_root))
    })
    .resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}

/// Kotlin's entry, `PickedFileModule.hold`. Takes the open file with the
/// number `file` over from Kotlin, and answers its name for `CleanCopy`.
///
/// # Safety
///
/// `file` is the number of an open file that nothing else owns or closes, as
/// `ParcelFileDescriptor.detachFd` gives one away, or below 0.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_ink_wolves_whitespace_vault_PickedFileModule_hold<'local>(
    mut env: jni::EnvUnowned<'local>,
    _module: jni::objects::JObject<'local>,
    file: jni::sys::jint,
) -> jni::objects::JString<'local> {
    use std::os::fd::FromRawFd;
    env.with_env(|env| -> jni::errors::Result<_> {
        if file < 0 {
            return Err(jni::errors::Error::NullPtr("no open file"));
        }
        // SAFETY: it is no error number, and the caller keeps the contract
        // above. So this `File` is its only owner, also if what follows fails.
        let name = crate::hold_picked(unsafe { std::fs::File::from_raw_fd(file) });
        env.new_string(&name)
            .inspect_err(|_| crate::close_picked(&name))
    })
    .resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}
