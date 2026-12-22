//! The C symbols that hand over the storage keys and the folder. The
//! generated bindings leave them out, but a script that uses the player
//! directly can still call them: see "What a script in the app reaches" in
//! `packages/crypto/README.md`.

#![expect(
    unsafe_code,
    reason = "Swift and Kotlin call unmangled symbols, and Swift passes pointers"
)]

/// Swift's entry. Returns whether it took the keys.
///
/// # Safety
///
/// `device` and `root` point to 32 readable bytes each and `folder` to a C
/// string; all stay valid during the call.
#[cfg(not(target_os = "android"))]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ws_native_unlock(
    device: *const [u8; 32],
    root: *const [u8; 32],
    folder: *const core::ffi::c_char,
) -> bool {
    if device.is_null() || root.is_null() || folder.is_null() {
        return false;
    }
    // SAFETY: none is null, and the caller keeps the contract above.
    let (device, root, folder) = unsafe { (&*device, &*root, core::ffi::CStr::from_ptr(folder)) };
    let Ok(folder) = folder.to_str() else {
        return false;
    };
    crate::unlock(device, root, folder.into());
    true
}

/// Kotlin's entry, `VaultModule.open`. Returns whether it took the keys.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_ink_wolves_whitespace_vault_VaultModule_open<'local>(
    mut env: jni::EnvUnowned<'local>,
    _module: jni::objects::JObject<'local>,
    device: jni::objects::JByteArray<'local>,
    root: jni::objects::JByteArray<'local>,
    folder: jni::objects::JString<'local>,
) -> jni::sys::jboolean {
    env.with_env(|env| -> jni::errors::Result<_> {
        let device = zeroize::Zeroizing::new(env.convert_byte_array(&device)?);
        let root = zeroize::Zeroizing::new(env.convert_byte_array(&root)?);
        let (Ok(device), Ok(root)) = (device.as_slice().try_into(), root.as_slice().try_into())
        else {
            return Ok(false);
        };
        crate::unlock(device, root, folder.try_to_string(env)?.into());
        Ok(true)
    })
    .resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}
