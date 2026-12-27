use std::path::Path;
#[cfg(windows)]
use std::time::{Duration, Instant};

#[cfg(windows)]
use hermes_protocol::GatewayEndpoint;
use sha2::{Digest, Sha256};

#[cfg(windows)]
use crate::tickets::{Ticket, TicketError, TicketPurpose};

/// Compute the exact Windows named-pipe path matching `gateway/control_socket.py::windows_pipe_name`.
pub fn windows_pipe_name(home: &Path) -> String {
    let resolved = home.canonicalize().unwrap_or_else(|_| home.to_path_buf());
    let raw = resolved.to_string_lossy();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let normcase = stripped.replace('/', "\\").to_ascii_lowercase();
    let digest = Sha256::digest(normcase.as_bytes());
    let hex: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!(r"\\.\pipe\hermes-gateway-{hex}")
}

#[cfg(windows)]
pub fn mint_win32_pipe(
    endpoint: &GatewayEndpoint,
    purpose: TicketPurpose,
    timeout: Duration,
) -> Result<Ticket, TicketError> {
    let control_home = endpoint
        .control_home
        .as_deref()
        .unwrap_or(&endpoint.profile_id);
    let mut params = serde_json::json!({
        "profile_id": endpoint.profile_id,
        "instance_id": endpoint.instance_id,
        "purpose": purpose.as_str(),
    });
    if purpose == TicketPurpose::Interactive
        && let Some(obj) = params.as_object_mut()
    {
        obj.insert("scope".to_string(), serde_json::Value::String("host".to_string()));
    }
    let request = serde_json::json!({
        "protocol": 1,
        "id": 1,
        "verb": "session-ticket",
        "params": params,
    });
    let mut line = serde_json::to_vec(&request)
        .map_err(|e| TicketError::Failed(e.to_string()))?;
    line.push(b'\n');

    let reply_line = query_runtime_control_win32(Path::new(control_home), &line, timeout)?;
    let reply: serde_json::Value = serde_json::from_str(&reply_line)
        .map_err(|_| TicketError::Failed("Invalid gateway ticket response".to_string()))?;

    if reply.get("ok").and_then(|v| v.as_bool()) == Some(false) {
        let err = reply
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("ticket_failed");
        if err.contains("bootstrap binding rejected") || err == "ticket_binding_rejected" {
            return Err(TicketError::BindingRejected(endpoint.profile_id.clone()));
        }
        return Err(TicketError::Failed(err.to_string()));
    }

    let ok = reply.get("ok").and_then(|v| v.as_bool()) == Some(true)
        && reply.get("protocol").and_then(|v| v.as_u64()) == Some(1)
        && reply.get("id").and_then(|v| v.as_u64()) == Some(1);
    let result = reply.get("result");
    let inst_ok = result
        .and_then(|r| r.get("instance_id"))
        .and_then(|v| v.as_str())
        == Some(endpoint.instance_id.as_str());
    let prof_ok = result
        .and_then(|r| r.get("profile_id"))
        .and_then(|v| v.as_str())
        == Some(endpoint.profile_id.as_str());
    let ticket = result
        .and_then(|r| r.get("ticket"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty());

    if !ok || !inst_ok || !prof_ok {
        return Err(TicketError::Failed(
            "Invalid gateway ticket response".to_string(),
        ));
    }
    let Some(t) = ticket else {
        return Err(TicketError::Failed(
            "Invalid gateway ticket response".to_string(),
        ));
    };
    Ok(Ticket::new(t.to_string()))
}

#[cfg(windows)]
fn query_runtime_control_win32(
    home: &Path,
    request: &[u8],
    timeout: Duration,
) -> Result<String, TicketError> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, GENERIC_READ, GENERIC_WRITE,
        GetLastError, INVALID_HANDLE_VALUE, LocalFree,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, OPEN_EXISTING, ReadFile, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
        WriteFile,
    };
    use windows_sys::Win32::System::Pipes::WaitNamedPipeW;

    let pipe_name = windows_pipe_name(home);
    let wide: Vec<u16> = OsStr::new(&pipe_name)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let deadline = Instant::now() + timeout;

    let handle = loop {
        // SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION prevents server impersonating beyond identification.
        // SAFETY: `wide` is NUL-terminated and outlives the call.
        let h = unsafe {
            CreateFileW(
                wide.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                std::ptr::null(),
                OPEN_EXISTING,
                SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                std::ptr::null_mut(),
            )
        };
        if h != INVALID_HANDLE_VALUE {
            break h;
        }
        // SAFETY: reads thread-local error immediately after CreateFileW.
        let err = unsafe { GetLastError() };
        if err == ERROR_FILE_NOT_FOUND {
            return Err(TicketError::Failed(
                "Gateway ticket control pipe missing".to_string(),
            ));
        }
        if err != ERROR_PIPE_BUSY {
            return Err(TicketError::Failed(format!(
                "Gateway ticket pipe open failed (winerror {err})"
            )));
        }
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            return Err(TicketError::Timeout);
        }
        let wait_ms = rem.as_millis().min(u32::MAX as u128).max(1) as u32;
        // SAFETY: `wide` is NUL-terminated.
        unsafe {
            WaitNamedPipeW(wide.as_ptr(), wait_ms);
        }
    };

    struct HandleGuard(windows_sys::Win32::Foundation::HANDLE);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            // SAFETY: valid handle owned by this guard.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
    let _guard = HandleGuard(handle);

    // Verify pipe server owner SID equals current process user SID (same security boundary as Python).
    if let Err(e) = verify_pipe_owner_matches_self(handle) {
        return Err(TicketError::Failed(e));
    }

    // Write full request line.
    let mut written_total = 0usize;
    while written_total < request.len() {
        let mut written = 0u32;
        let chunk = &request[written_total..];
        // SAFETY: valid pipe handle and slice buffer.
        let ok = unsafe {
            WriteFile(
                handle,
                chunk.as_ptr(),
                chunk.len() as u32,
                &mut written,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 || written == 0 {
            return Err(TicketError::Failed("pipe write failed".to_string()));
        }
        written_total += written as usize;
    }

    // Read response until newline (capped at 512 KiB).
    const MAX_REPLY: usize = 512 * 1024;
    let mut buf = Vec::with_capacity(512);
    let mut chunk = [0u8; 4096];
    loop {
        if Instant::now() >= deadline {
            return Err(TicketError::Timeout);
        }
        let mut read = 0u32;
        // SAFETY: valid pipe handle and writable chunk buffer.
        let ok = unsafe {
            ReadFile(
                handle,
                chunk.as_mut_ptr(),
                chunk.len() as u32,
                &mut read,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 || read == 0 {
            return Err(TicketError::Failed(
                "Gateway ticket pipe closed before response".to_string(),
            ));
        }
        buf.extend_from_slice(&chunk[..read as usize]);
        if buf.len() > MAX_REPLY {
            return Err(TicketError::Failed(
                "Oversized gateway ticket response".to_string(),
            ));
        }
        if let Some(pos) = buf.iter().position(|&b| b == b'\n') {
            buf.truncate(pos);
            return String::from_utf8(buf)
                .map_err(|_| TicketError::Failed("Invalid gateway ticket response".to_string()));
        }
    }

    #[allow(unreachable_code)]
    {
        let _ = LocalFree;
        unreachable!()
    }
}

#[cfg(windows)]
fn verify_pipe_owner_matches_self(
    pipe_handle: windows_sys::Win32::Foundation::HANDLE,
) -> Result<(), String> {
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree};
    use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_KERNEL_OBJECT};
    use windows_sys::Win32::Security::{
        EqualSid, GetTokenInformation, OWNER_SECURITY_INFORMATION, PSID, TOKEN_QUERY, TOKEN_USER,
        TokenUser,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    let mut owner_sid: PSID = std::ptr::null_mut();
    let mut sd: *mut core::ffi::c_void = std::ptr::null_mut();
    // SAFETY: GetSecurityInfo populates owner_sid inside descriptor `sd`, which we free via LocalFree.
    let status = unsafe {
        GetSecurityInfo(
            pipe_handle,
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner_sid,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut sd,
        )
    };
    struct SdGuard(*mut core::ffi::c_void);
    impl Drop for SdGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `sd` was allocated by GetSecurityInfo.
                unsafe {
                    LocalFree(self.0);
                }
            }
        }
    }
    let _sd_guard = SdGuard(sd);
    if status != 0 || owner_sid.is_null() {
        return Err("cannot read named-pipe owner SID".to_string());
    }

    let mut token: windows_sys::Win32::Foundation::HANDLE = std::ptr::null_mut();
    // SAFETY: opens current process token with read-only TOKEN_QUERY.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err("cannot open current process token".to_string());
    }
    struct TokenGuard(windows_sys::Win32::Foundation::HANDLE);
    impl Drop for TokenGuard {
        fn drop(&mut self) {
            // SAFETY: valid token handle.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
    let _tok_guard = TokenGuard(token);

    let mut needed = 0u32;
    // SAFETY: probes required buffer size.
    unsafe {
        GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut needed);
    }
    if needed == 0 {
        return Err("cannot query token user size".to_string());
    }
    let mut info_buf = vec![0u8; needed as usize];
    // SAFETY: `info_buf` has size `needed`.
    if unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            info_buf.as_mut_ptr().cast(),
            needed,
            &mut needed,
        )
    } == 0
    {
        return Err("cannot read current process user SID".to_string());
    }
    // SAFETY: buffer holds a valid TOKEN_USER header initialized by GetTokenInformation.
    let my_sid = unsafe { (*(info_buf.as_ptr().cast::<TOKEN_USER>())).User.Sid };
    if my_sid.is_null() {
        return Err("empty current user SID".to_string());
    }
    // SAFETY: both SIDs are valid while `_sd_guard` and `info_buf` live.
    if unsafe { EqualSid(owner_sid, my_sid) } == 0 {
        return Err("named-pipe owner belongs to another user".to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_pipe_name_matches_python_control_socket() {
        // Matches Python: hashlib.sha256(os.path.normcase(r"C:\Users\Alice\AppData\Local\hermes").encode()).hexdigest()[:16]
        let name = windows_pipe_name(Path::new(r"C:\Users\Alice\AppData\Local\hermes"));
        assert_eq!(name, r"\\.\pipe\hermes-gateway-c61547334f6498e0");
    }
}
