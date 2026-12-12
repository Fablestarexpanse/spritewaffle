//! A provider's key, kept in Windows Credential Manager under "SpriteWaffle agent: <provider>": never
//! in a file, a log or the settings. The app reads it only to send it to that provider.

/// The name the key is kept under; a person can see and delete it in Credential Manager.
pub fn target(provider: &str) -> String {
    format!("SpriteWaffle agent: {provider}")
}

#[cfg(windows)]
mod store {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_NOT_FOUND};
    use windows_sys::Win32::Security::Credentials::{CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC};

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    pub fn get(target: &str) -> Option<String> {
        let name = wide(target);
        let mut found: *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: `name` ends in a 0; on success `found` points at a credential the system made, freed below.
        if unsafe { CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &mut found) } == 0 {
            return None;
        }
        // SAFETY: the blob is `CredentialBlobSize` bytes the system owns until CredFree.
        let key = unsafe {
            let c = &*found;
            let bytes = std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec();
            CredFree(found as *const _);
            bytes
        };
        String::from_utf8(key).ok()
    }

    pub fn set(target: &str, key: &str) -> Result<(), String> {
        let mut name = wide(target);
        let mut user = wide("api key");
        let mut blob = key.as_bytes().to_vec();
        let credential = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: name.as_mut_ptr(),
            UserName: user.as_mut_ptr(),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        // SAFETY: every pointer in `credential` points at a buffer that lives to the end of this function.
        if unsafe { CredWriteW(&credential, 0) } == 0 {
            // SAFETY: plain call.
            return Err(format!("Windows Credential Manager did not keep the key (error {})", unsafe { GetLastError() }));
        }
        Ok(())
    }

    pub fn forget(target: &str) -> Result<(), String> {
        let name = wide(target);
        // SAFETY: `name` ends in a 0.
        if unsafe { CredDeleteW(name.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
            // SAFETY: plain call.
            let error = unsafe { GetLastError() };
            if error != ERROR_NOT_FOUND {
                return Err(format!("Windows Credential Manager did not forget the key (error {error})"));
            }
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod store {
    pub fn get(_: &str) -> Option<String> {
        None
    }
    pub fn set(_: &str, _: &str) -> Result<(), String> {
        Err("keys are kept only on Windows so far".into())
    }
    pub fn forget(_: &str) -> Result<(), String> {
        Ok(())
    }
}

/// The key saved for `provider`, if there is one.
pub fn get(provider: &str) -> Option<String> {
    store::get(&target(provider)).filter(|k| !k.is_empty())
}

/// Keep `key` for `provider`, in place of one kept before. Refuses an empty key and one with a space
/// or a line break (a paste that took more than the key).
pub fn set(provider: &str, key: &str) -> Result<(), String> {
    let key = key.trim();
    if key.is_empty() {
        return Err("paste the key first".into());
    }
    if key.chars().any(|c| c.is_control() || c.is_whitespace()) || key.len() > 1024 {
        return Err("that is not one key: it has a space or a line break in it, or is far too long".into());
    }
    store::set(&target(provider), key)
}

/// Forget the key of `provider`. Nothing kept is not an error.
pub fn forget(provider: &str) -> Result<(), String> {
    store::forget(&target(provider))
}
