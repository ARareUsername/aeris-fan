use fan_core::{IpcRequest, IpcResponse, PIPE_NAME};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_BROKEN_PIPE, ERROR_PIPE_BUSY,
    ERROR_PIPE_CONNECTED, HANDLE, HLOCAL,
};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FlushFileBuffers, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ,
    FILE_GENERIC_WRITE, FILE_SHARE_NONE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, WaitNamedPipeW, PIPE_READMODE_BYTE,
    PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};

const MAX_LINE_BYTES: usize = 256 * 1024;
const PIPE_BUFFER_BYTES: u32 = 64 * 1024;
// Grant read/write to Authenticated Users so non-elevated tray/UI/CLI can talk to the SYSTEM service.
const PIPE_SDDL: &str = "D:(A;;GRGW;;;AU)(A;;GA;;;SY)(A;;GA;;;BA)";

struct PipeHandle(HANDLE);

impl Drop for PipeHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

fn write_all(handle: HANDLE, mut data: &[u8]) -> Result<(), String> {
    while !data.is_empty() {
        let mut written = 0u32;
        unsafe {
            WriteFile(handle, Some(data), Some(&mut written), None)
                .map_err(|e| format!("pipe write failed: {e}"))?;
        }
        if written == 0 {
            return Err("pipe write returned 0 bytes".into());
        }
        data = &data[written as usize..];
    }
    Ok(())
}

fn read_line(handle: HANDLE) -> Result<String, String> {
    let mut buf = Vec::with_capacity(1024);
    let mut byte = [0u8; 1];
    loop {
        let mut read = 0u32;
        let res = unsafe { ReadFile(handle, Some(&mut byte), Some(&mut read), None) };
        if let Err(e) = res {
            if unsafe { GetLastError() } == ERROR_BROKEN_PIPE && !buf.is_empty() {
                break;
            }
            return Err(format!("pipe read failed: {e}"));
        }
        if read == 0 {
            break;
        }
        if byte[0] == b'\n' {
            break;
        }
        buf.push(byte[0]);
        if buf.len() >= MAX_LINE_BYTES {
            return Err("IPC message exceeded max line size".into());
        }
    }
    String::from_utf8(buf).map_err(|e| format!("invalid UTF-8 from pipe: {e}"))
}

pub fn send_request(req: &IpcRequest) -> Result<IpcResponse, String> {
    let pipe_w = to_wide(PIPE_NAME);
    let mut last_err = String::new();
    let mut handle = None;

    for _ in 0..5 {
        let res = unsafe {
            CreateFileW(
                PCWSTR(pipe_w.as_ptr()),
                (FILE_GENERIC_READ | FILE_GENERIC_WRITE).0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
        };
        match res {
            Ok(h) => {
                handle = Some(PipeHandle(h));
                break;
            }
            Err(e) => {
                let err = unsafe { GetLastError() };
                last_err = format!("cannot connect to {PIPE_NAME}: {e}");
                if err == ERROR_PIPE_BUSY {
                    unsafe {
                        let _ = WaitNamedPipeW(PCWSTR(pipe_w.as_ptr()), 500);
                    }
                    continue;
                }
                return Err(last_err);
            }
        }
    }

    let handle = handle.ok_or(last_err)?;
    let mut payload =
        serde_json::to_vec(req).map_err(|e| format!("serialize request failed: {e}"))?;
    payload.push(b'\n');

    write_all(handle.0, &payload)?;
    unsafe {
        let _ = FlushFileBuffers(handle.0);
    }

    let line = read_line(handle.0)?;
    if line.trim().is_empty() {
        return Err("empty response from service".into());
    }
    serde_json::from_str(&line).map_err(|e| format!("parse response failed: {e}"))
}

/// Briefly connects to unblock a server thread waiting in `ConnectNamedPipe` during shutdown.
pub fn wake_server() {
    let pipe_w = to_wide(PIPE_NAME);
    unsafe {
        if let Ok(h) = CreateFileW(
            PCWSTR(pipe_w.as_ptr()),
            (FILE_GENERIC_READ | FILE_GENERIC_WRITE).0,
            FILE_SHARE_NONE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        ) {
            let _ = CloseHandle(h);
        }
    }
}

pub fn spawn_server(
    handler: Arc<dyn Fn(IpcRequest) -> IpcResponse + Send + Sync>,
    shutdown: Arc<AtomicBool>,
) {
    std::thread::Builder::new()
        .name("aeris-ipc".into())
        .spawn(move || {
            let pipe_w = to_wide(PIPE_NAME);
            let sddl_w = to_wide(PIPE_SDDL);

            let mut sd = PSECURITY_DESCRIPTOR::default();
            let sd_ok = unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    PCWSTR(sddl_w.as_ptr()),
                    SDDL_REVISION_1,
                    &mut sd,
                    None,
                )
                .is_ok()
            };

            let mut sa = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: if sd_ok { sd.0 } else { std::ptr::null_mut() },
                bInheritHandle: false.into(),
            };

            let sa_ptr = if sd_ok { Some(&mut sa as *mut _ as *const _) } else { None };

            while !shutdown.load(Ordering::Relaxed) {
                let raw = unsafe {
                    CreateNamedPipeW(
                        PCWSTR(pipe_w.as_ptr()),
                        PIPE_ACCESS_DUPLEX,
                        PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                        PIPE_UNLIMITED_INSTANCES,
                        PIPE_BUFFER_BYTES,
                        PIPE_BUFFER_BYTES,
                        500,
                        sa_ptr,
                    )
                };
                if raw.is_invalid() {
                    std::thread::sleep(std::time::Duration::from_millis(200));
                    continue;
                }
                let pipe = PipeHandle(raw);

                let connected = unsafe { ConnectNamedPipe(pipe.0, None) }.is_ok()
                    || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;

                if shutdown.load(Ordering::Relaxed) {
                    unsafe {
                        let _ = DisconnectNamedPipe(pipe.0);
                    }
                    break;
                }
                if !connected {
                    continue;
                }

                let response = match read_line(pipe.0) {
                    Ok(line) if !line.trim().is_empty() => match serde_json::from_str::<IpcRequest>(&line) {
                        Ok(req) => handler(req),
                        Err(e) => IpcResponse::Error {
                            message: format!("invalid request JSON: {e}"),
                        },
                    },
                    Ok(_) => {
                        unsafe {
                            let _ = DisconnectNamedPipe(pipe.0);
                        }
                        continue;
                    }
                    Err(e) => IpcResponse::Error { message: e },
                };

                if let Ok(mut out) = serde_json::to_vec(&response) {
                    out.push(b'\n');
                    let _ = write_all(pipe.0, &out);
                    unsafe {
                        let _ = FlushFileBuffers(pipe.0);
                    }
                }
                unsafe {
                    let _ = DisconnectNamedPipe(pipe.0);
                }
            }

            if sd_ok && !sd.0.is_null() {
                unsafe {
                    let _ = LocalFree(HLOCAL(sd.0));
                }
            }
        })
        .ok();
}
