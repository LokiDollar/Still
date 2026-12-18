//! Synchronous WinHTTP on the short-lived updater thread. No browser state,
//! automatic credentials or automatic redirects.
use anyhow::{Result, ensure};
use std::{
    ffi::c_void,
    io::{self, Read},
    ptr::{null, null_mut},
};
use windows_sys::{Win32::Networking::WinHttp::*, core::w};

struct Handle(*mut c_void);

impl Handle {
    fn new(raw: *mut c_void) -> io::Result<Self> {
        if raw.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(raw))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

// Close the request before its parent handles.
pub(super) struct Response {
    request: Handle,
    _connection: Handle,
    _session: Handle,
    status: u32,
}

impl Response {
    fn request(host: &str, path: &str, head: bool) -> Result<Self> {
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
        let host = wide(host);
        let path = wide(path);
        // All buffers remain live for these synchronous calls. The request
        // uses Windows certificate and hostname verification on port 443.
        unsafe {
            let session = Handle::new(WinHttpOpen(
                w!("Still Windows updater"),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                null(),
                null(),
                0,
            ))?;
            check(WinHttpSetTimeouts(session.0, 5000, 8000, 10000, 20000))?;
            let connection = Handle::new(WinHttpConnect(session.0, host.as_ptr(), 443, 0))?;
            let method = if head { w!("HEAD") } else { w!("GET") };
            let request = Handle::new(WinHttpOpenRequest(
                connection.0,
                method,
                path.as_ptr(),
                null(),
                null(),
                null(),
                WINHTTP_FLAG_SECURE | WINHTTP_FLAG_REFRESH,
            ))?;
            let disable = WINHTTP_DISABLE_REDIRECTS
                | WINHTTP_DISABLE_COOKIES
                | WINHTTP_DISABLE_AUTHENTICATION;
            check(WinHttpSetOption(
                request.0,
                WINHTTP_OPTION_DISABLE_FEATURE,
                (&raw const disable).cast(),
                size_of::<u32>() as u32,
            ))?;
            check(WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0))?;
            check(WinHttpReceiveResponse(request.0, null_mut()))?;
            let mut status = 0u32;
            let mut len = size_of::<u32>() as u32;
            check(WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                (&raw mut status).cast(),
                &mut len,
                null_mut(),
            ))?;
            Ok(Self {
                request,
                _connection: connection,
                _session: session,
                status,
            })
        }
    }

    fn redirect(&self) -> Result<String> {
        ensure!(
            matches!(self.status, 301 | 302 | 303 | 307 | 308),
            "Unexpected GitHub response {}",
            self.status
        );
        let mut buf = [0u16; 8192];
        let mut len = size_of_val(&buf) as u32;
        unsafe {
            check(WinHttpQueryHeaders(
                self.request.0,
                WINHTTP_QUERY_LOCATION,
                null(),
                buf.as_mut_ptr().cast(),
                &mut len,
                null_mut(),
            ))?;
        }
        Ok(String::from_utf16(&buf[..len as usize / 2])?)
    }
}

impl Read for Response {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut count = 0;
        let len = buf.len().min(u32::MAX as usize) as u32;
        unsafe {
            check(WinHttpReadData(
                self.request.0,
                buf.as_mut_ptr().cast(),
                len,
                &mut count,
            ))?;
        }
        Ok(count as usize)
    }
}

const RELEASES: &str = "/LokiDollar/Still/releases";

pub(super) fn latest() -> Result<String> {
    Response::request("github.com", &format!("{RELEASES}/latest"), true)?.redirect()
}

pub(super) fn asset(tag: &str, name: &str) -> Result<Response> {
    let path = format!("{RELEASES}/download/{tag}/{name}");
    let first = Response::request("github.com", &path, false)?;
    if first.status == 200 {
        return Ok(first);
    }
    let location = first.redirect()?;
    let path = location
        .strip_prefix("https://release-assets.githubusercontent.com")
        .filter(|p| p.starts_with('/'))
        .ok_or_else(|| anyhow::anyhow!("Unexpected download host"))?;
    let response = Response::request("release-assets.githubusercontent.com", path, false)?;
    ensure!(
        response.status == 200,
        "Download failed ({})",
        response.status
    );
    Ok(response)
}
