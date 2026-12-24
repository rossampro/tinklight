//! Windows Credential Manager wrapper for remote gateway bearer tokens.
//! Never logs or persists plaintext secrets to disk.

pub fn credential_target(connection_id: &str) -> String {
    format!("HermesDesktopRs:conn:{connection_id}")
}

pub fn encode_wide_nul(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
#[allow(clippy::upper_case_acronyms)]
mod imp {
    use super::encode_wide_nul;

    const CRED_TYPE_GENERIC: u32 = 1;
    const CRED_PERSIST_LOCAL_MACHINE: u32 = 2;

    #[repr(C)]
    struct FILETIME {
        dw_low_date_time: u32,
        dw_high_date_time: u32,
    }

    #[repr(C)]
    struct CREDENTIALW {
        flags: u32,
        cred_type: u32,
        target_name: *mut u16,
        comment: *mut u16,
        last_written: FILETIME,
        credential_blob_size: u32,
        credential_blob: *mut u8,
        persist: u32,
        attribute_count: u32,
        attributes: *mut std::ffi::c_void,
        target_alias: *mut u16,
        user_name: *mut u16,
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn CredWriteW(credential: *const CREDENTIALW, flags: u32) -> i32;
        fn CredReadW(
            target_name: *const u16,
            cred_type: u32,
            flags: u32,
            credential: *mut *mut CREDENTIALW,
        ) -> i32;
        fn CredDeleteW(target_name: *const u16, cred_type: u32, flags: u32) -> i32;
        fn CredFree(buffer: *mut std::ffi::c_void);
    }

    pub fn store_secret(target: &str, secret: &str) -> Result<(), String> {
        let mut target_w = encode_wide_nul(target);
        let mut user_w = encode_wide_nul("hermes-desktop-rs");
        let bytes = secret.as_bytes();
        let cred = CREDENTIALW {
            flags: 0,
            cred_type: CRED_TYPE_GENERIC,
            target_name: target_w.as_mut_ptr(),
            comment: std::ptr::null_mut(),
            last_written: FILETIME {
                dw_low_date_time: 0,
                dw_high_date_time: 0,
            },
            credential_blob_size: u32::try_from(bytes.len())
                .map_err(|_| "secret exceeds Credential Manager size limit".to_string())?,
            credential_blob: bytes.as_ptr().cast_mut(),
            persist: CRED_PERSIST_LOCAL_MACHINE,
            attribute_count: 0,
            attributes: std::ptr::null_mut(),
            target_alias: std::ptr::null_mut(),
            user_name: user_w.as_mut_ptr(),
        };
        // SAFETY: all pointers reference live buffers for the duration of CredWriteW.
        let ok = unsafe { CredWriteW(&cred, 0) };
        if ok == 0 {
            return Err("Windows Credential Manager write failed".to_string());
        }
        Ok(())
    }

    pub fn load_secret(target: &str) -> Option<String> {
        let target_w = encode_wide_nul(target);
        let mut cred_ptr: *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: target_w is NUL-terminated and outlives CredReadW.
        let ok = unsafe { CredReadW(target_w.as_ptr(), CRED_TYPE_GENERIC, 0, &mut cred_ptr) };
        if ok == 0 || cred_ptr.is_null() {
            return None;
        }
        // SAFETY: CredReadW returned a valid CREDENTIALW owned until CredFree.
        let result = unsafe {
            let cred = &*cred_ptr;
            if cred.credential_blob.is_null() || cred.credential_blob_size == 0 {
                None
            } else {
                let slice = std::slice::from_raw_parts(
                    cred.credential_blob,
                    cred.credential_blob_size as usize,
                );
                std::str::from_utf8(slice).ok().map(ToString::to_string)
            }
        };
        // SAFETY: frees the buffer allocated by CredReadW.
        unsafe { CredFree(cred_ptr.cast()) };
        result
    }

    pub fn delete_secret(target: &str) {
        let target_w = encode_wide_nul(target);
        // SAFETY: target_w is NUL-terminated; missing entries are ignored.
        unsafe {
            let _ = CredDeleteW(target_w.as_ptr(), CRED_TYPE_GENERIC, 0);
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn store_secret(_target: &str, _secret: &str) -> Result<(), String> {
        Err("Credential Manager unavailable on this platform".to_string())
    }
    pub fn load_secret(_target: &str) -> Option<String> {
        None
    }
    pub fn delete_secret(_target: &str) {}
}

pub use imp::{delete_secret, load_secret, store_secret};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credential_target_formats_expected_prefix() {
        assert_eq!(
            credential_target("remote-abc123"),
            "HermesDesktopRs:conn:remote-abc123"
        );
    }

    #[test]
    fn encode_wide_nul_terminates_string() {
        assert_eq!(encode_wide_nul("hi"), vec![b'h' as u16, b'i' as u16, 0]);
        assert_eq!(encode_wide_nul(""), vec![0]);
    }
}
