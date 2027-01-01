//! OS credential store wrapper (Windows Credential Manager, Linux `secret-tool`)
//! for remote gateway tokens. Never logs secrets or writes new plaintext files;
//! legacy Linux plaintext files are still read.

pub fn credential_target(connection_id: &str) -> String {
    format!("Tinklight:conn:{connection_id}")
}

pub fn encode_wide_nul(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Persists a new Linux secret through `keyring`. `legacy` is the old plaintext
/// file for the same target.
#[cfg(any(not(windows), test))]
fn store_with_keyring(
    secret: &str,
    legacy: &std::path::Path,
    keyring: impl FnOnce(&str) -> bool,
) -> Result<(), String> {
    if keyring(secret) {
        let _ = std::fs::remove_file(legacy);
        return Ok(());
    }
    // Never fall back to plaintext; any legacy file stays for read-only access.
    Err("secure keyring unavailable: install secret-tool (libsecret) and unlock your keyring".to_string())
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
        let mut user_w = encode_wide_nul("tinklight");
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
    use std::fs;
    use std::io::Write;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};

    fn fallback_secret_path(target: &str) -> PathBuf {
        let safe: String = target
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
            .collect();
        crate::paths::desktop_state_dir().join("secrets").join(safe)
    }

    pub fn store_secret(target: &str, secret: &str) -> Result<(), String> {
        super::store_with_keyring(secret, &fallback_secret_path(target), |secret| {
            let Ok(mut child) = Command::new("secret-tool")
                .args([
                    "store",
                    "--label",
                    target,
                    "service",
                    "tinklight",
                    "target",
                    target,
                ])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            else {
                return false;
            };
            // Dropping stdin after the write closes the pipe; always reap the child.
            let written = child
                .stdin
                .take()
                .is_some_and(|mut stdin| stdin.write_all(secret.as_bytes()).is_ok());
            let exited_ok = child.wait().is_ok_and(|s| s.success());
            written && exited_ok
        })
    }

    pub fn load_secret(target: &str) -> Option<String> {
        if let Ok(out) = Command::new("secret-tool")
            .args(["lookup", "service", "tinklight", "target", target])
            .output()
            && out.status.success()
        {
            let s = String::from_utf8_lossy(&out.stdout)
                .trim_end_matches(['\r', '\n'])
                .to_string();
            if !s.is_empty() {
                return Some(s);
            }
        }
        let path = fallback_secret_path(target);
        fs::read_to_string(path)
            .ok()
            .map(|s| s.trim_end_matches(['\r', '\n']).to_string())
    }

    pub fn delete_secret(target: &str) {
        let _ = Command::new("secret-tool")
            .args(["clear", "service", "tinklight", "target", target])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let path = fallback_secret_path(target);
        if path.exists() {
            let _ = fs::remove_file(path);
        }
    }
}

pub use imp::{delete_secret, load_secret, store_secret};

/// Human-readable name of the active OS credential backend.
pub fn credential_backend_name() -> &'static str {
    #[cfg(windows)]
    {
        "Windows Credential Manager"
    }
    #[cfg(not(windows))]
    {
        if which::which("secret-tool").is_ok() {
            "GNOME Keyring (secret-tool)"
        } else {
            "Unavailable (install secret-tool)"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credential_target_formats_expected_prefix() {
        assert_eq!(
            credential_target("remote-abc123"),
            "Tinklight:conn:remote-abc123"
        );
    }

    #[test]
    fn keyring_failure_never_writes_plaintext_or_touches_legacy() {
        let dir = std::env::temp_dir().join(format!("tl-cred-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let legacy = dir.join("legacy");

        assert!(store_with_keyring("synthetic-new", &legacy, |_| false).is_err());
        assert!(!legacy.exists());

        std::fs::write(&legacy, "synthetic-old").unwrap();
        assert!(store_with_keyring("synthetic-new", &legacy, |_| false).is_err());
        assert_eq!(std::fs::read_to_string(&legacy).unwrap(), "synthetic-old");

        assert!(store_with_keyring("synthetic-new", &legacy, |_| true).is_ok());
        assert!(!legacy.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn encode_wide_nul_terminates_string() {
        assert_eq!(encode_wide_nul("hi"), vec![b'h' as u16, b'i' as u16, 0]);
        assert_eq!(encode_wide_nul(""), vec![0]);
    }
}
