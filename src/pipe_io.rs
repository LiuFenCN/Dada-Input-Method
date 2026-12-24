//! 【v385】按登录会话命名的引擎 IPC 命名管道（取代固定 TCP 127.0.0.1:5557）。
//!
//! 为什么要换：
//!   · 固定端口是全机唯一的 —— 两个登录会话（快速切换用户/远程桌面）会抢同一个
//!     5557，后起的引擎绑不上直接退出，前一个会话的 DLL 又连到了别人的引擎；
//!   · 命名管道天然按会话隔离（名字里带 session id），且文件系统 ACL 跟着用户走，
//!     不像 loopback 端口那样任何本机进程都能连；
//!   · 微信输入法也是全命名管道（`\\.\pipe\wetype.<hash>.*`），不监听端口。
//!
//! 管道名：`\\.\pipe\dada_ime_engine_s<session_id>`（session id 来自
//! `ProcessIdToSessionId`，服务进程与桌面进程在同一登录会话里拿到同一个值）。
//!
//! 超时语义对齐原 TCP 实现：客户端 `Read` 按 `read_timeout` 轮询 `PeekNamedPipe`，
//! 超时返回 `ErrorKind::TimedOut`；`Write` 走同步 `WriteFile`（帧都很小，不会写满）。
//! 服务端不设读超时 → 阻塞 `ReadFile`，客户端断开时以 `Ok(0)` 表示 EOF。

#![cfg(windows)]

use std::io::{self, Read, Write};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_ACCESS_DENIED, ERROR_BROKEN_PIPE,
    ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, GENERIC_READ, GENERIC_WRITE,
    HANDLE, HLOCAL, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenUser, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PeekNamedPipe, WaitNamedPipeW,
    PIPE_READMODE_BYTE, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// 当前进程所在登录会话 id（失败回退 0）。
pub fn session_id() -> u32 {
    let mut sid: u32 = 0;
    unsafe {
        let _ = ProcessIdToSessionId(std::process::id(), &mut sid);
    }
    sid
}

/// 本会话的引擎管道全名。
pub fn engine_pipe_name() -> String {
    format!(r"\\.\pipe\dada_ime_engine_s{}", session_id())
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn invalid(h: HANDLE) -> bool {
    h.is_null() || h == INVALID_HANDLE_VALUE
}

/// 当前登录用户的 SID 字符串（形如 `S-1-5-21-...`）。
fn current_user_sid_string() -> Option<String> {
    unsafe {
        let mut tok: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) == 0 {
            return None;
        }
        let mut len: u32 = 0;
        GetTokenInformation(tok, TokenUser, std::ptr::null_mut(), 0, &mut len);
        if len == 0 {
            let _ = CloseHandle(tok);
            return None;
        }
        let mut buf = vec![0usize; (len as usize + std::mem::size_of::<usize>() - 1) / std::mem::size_of::<usize>()];
        let mut got: u32 = 0;
        let ok = GetTokenInformation(
            tok,
            TokenUser,
            buf.as_mut_ptr() as *mut _,
            len,
            &mut got,
        );
        let _ = CloseHandle(tok);
        if ok == 0 {
            return None;
        }
        let tu = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut ws: windows_sys::core::PWSTR = std::ptr::null_mut();
        if ConvertSidToStringSidW(tu.User.Sid, &mut ws) == 0 {
            return None;
        }
        let mut n = 0usize;
        while *ws.add(n) != 0 {
            n += 1;
        }
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(ws, n));
        LocalFree(ws as HLOCAL);
        Some(s)
    }
}

/// 【v386 修复】命名管道安全描述符（SDDL）。
///
/// 为什么必须显式设置：引擎是由计划任务以**管理员（高完整性）**启动的，而
/// TSF DLL 跑在普通权限（中完整性）的宿主进程里。高完整性进程创建的命名管道
/// 默认继承创建者的完整性标签（High）且 DACL 不保证同用户的普通进程可读写，
/// 中完整性客户端 `CreateFileW` 直接得到 `ERROR_ACCESS_DENIED(5)` ⇒
/// 宿主连不上引擎、误判引擎不在线并反复拉起新引擎，表现为「中文打不出、
/// 切回来只能出英文」。
///
/// 这里给管道：① DACL 仅放行当前用户 + SYSTEM + Administrators（不是 Everyone，
/// 保持按用户隔离）；② 强制完整性标签 ME + NW（中完整性可读写，低完整性沙箱
/// 仍被挡）。只在创建管道实例时生效，创建完即可释放描述符。
fn pipe_sddl() -> &'static str {
    use std::sync::OnceLock;
    static SDDL: OnceLock<String> = OnceLock::new();
    SDDL.get_or_init(|| {
        let sid = current_user_sid_string().unwrap_or_else(|| "AU".to_string());
        format!("D:P(A;;GA;;;{sid})(A;;GA;;;SY)(A;;GA;;;BA)S:(ML;;NW;;;ME)")
    })
    .as_str()
}

/// 命名管道流（客户端/服务端共用同一结构：读写 + 超时设置）。
pub struct PipeStream {
    handle: HANDLE,
    read_timeout: Option<Duration>,
    write_timeout: Option<Duration>,
}

// HANDLE 本身不是 Send，但命名管道句柄可以跨线程使用（独占读写）
unsafe impl Send for PipeStream {}

impl Drop for PipeStream {
    fn drop(&mut self) {
        if !invalid(self.handle) {
            unsafe {
                let _ = CloseHandle(self.handle);
            }
        }
    }
}

impl PipeStream {
    /// 连接本会话的引擎管道；最多等 `timeout`（管道忙时 `WaitNamedPipeW` 重试）。
    pub fn connect(timeout: Duration) -> io::Result<PipeStream> {
        Self::connect_name(&engine_pipe_name(), timeout)
    }

    /// 连接指定名字的管道（供测试/诊断使用）。
    pub fn connect_name(name: &str, timeout: Duration) -> io::Result<PipeStream> {
        let w = to_wide(name);
        let deadline = Instant::now() + timeout;
        loop {
            let h = unsafe {
                CreateFileW(
                    w.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    std::ptr::null_mut(),
                )
            };
            if !invalid(h) {
                return Ok(PipeStream {
                    handle: h,
                    // 客户端默认给 500ms 读超时，防止某个调用方忘了设置把宿主 UI 挂死
                    read_timeout: Some(Duration::from_millis(500)),
                    write_timeout: Some(Duration::from_millis(500)),
                });
            }
            let err = unsafe { GetLastError() };
            if err == ERROR_PIPE_BUSY {
                let remain = deadline.saturating_duration_since(Instant::now());
                if remain.is_zero() {
                    return Err(io::Error::new(io::ErrorKind::TimedOut, "pipe busy"));
                }
                let wait_ms = remain.as_millis().clamp(1, 20) as u32;
                unsafe {
                    let _ = WaitNamedPipeW(w.as_ptr(), wait_ms);
                }
                continue;
            }
            if err == ERROR_FILE_NOT_FOUND {
                return Err(io::Error::new(io::ErrorKind::NotFound, "engine pipe not found"));
            }
            if err == ERROR_ACCESS_DENIED {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "engine pipe access denied",
                ));
            }
            return Err(io::Error::from_raw_os_error(err as i32));
        }
    }

    /// 引擎是否在监听（60ms 内能连上即视为在跑）。只探测、不发送任何请求。
    pub fn probe() -> bool {
        match Self::connect(Duration::from_millis(60)) {
            Ok(s) => {
                drop(s);
                true
            }
            Err(_) => false,
        }
    }

    /// 服务端：创建一个命名管道实例（监听态，尚未 accept）。
    pub fn create_instance(name: &str) -> io::Result<PipeStream> {
        let w = to_wide(name);
        // 显式安全描述符：让同用户的普通权限（中完整性）宿主也能读写本管道，
        // 详见 `pipe_sddl` 的注释。
        let sddl_w = to_wide(pipe_sddl());
        let mut sd: *mut core::ffi::c_void = std::ptr::null_mut();
        let sd_ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl_w.as_ptr(),
                1, // SDDL_REVISION_1
                &mut sd,
                std::ptr::null_mut(),
            )
        };
        let mut sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: if sd_ok != 0 { sd } else { std::ptr::null_mut() },
            bInheritHandle: 0,
        };
        let h = unsafe {
            CreateNamedPipeW(
                w.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                PIPE_UNLIMITED_INSTANCES,
                64 * 1024,
                64 * 1024,
                0,
                if sd_ok != 0 { &sa as *const _ } else { std::ptr::null() },
            )
        };
        let err = if invalid(h) { Some(io::Error::last_os_error()) } else { None };
        unsafe {
            if sd_ok != 0 && !sd.is_null() {
                LocalFree(sd as HLOCAL);
            }
            let _ = &mut sa;
        }
        if let Some(e) = err {
            return Err(e);
        }
        Ok(PipeStream {
            handle: h,
            // 服务端不设读超时 → 阻塞 ReadFile（空闲客户端不占 CPU）
            read_timeout: None,
            write_timeout: None,
        })
    }

    /// 服务端：阻塞等待一个客户端连上来。
    pub fn accept(&self) -> io::Result<()> {
        let ok = unsafe { ConnectNamedPipe(self.handle, std::ptr::null_mut()) };
        if ok != 0 {
            return Ok(());
        }
        let err = unsafe { GetLastError() };
        if err == ERROR_PIPE_CONNECTED {
            return Ok(());
        }
        Err(io::Error::from_raw_os_error(err as i32))
    }

    /// 服务端：主动断开当前客户端（下次可复用到新客户端；本实现用完即关）。
    pub fn disconnect(&self) {
        unsafe {
            let _ = DisconnectNamedPipe(self.handle);
        }
    }

    /// 与原 `TcpStream::set_read_timeout` 同形，方便调用方平滑迁移。
    pub fn set_read_timeout(&mut self, d: Option<Duration>) -> io::Result<()> {
        self.read_timeout = d;
        Ok(())
    }

    pub fn set_write_timeout(&mut self, d: Option<Duration>) -> io::Result<()> {
        self.write_timeout = d;
        Ok(())
    }

    /// 兼容 TCP 调用点：管道没有 Nagle 算法，空操作。
    pub fn set_nodelay(&self, _on: bool) -> io::Result<()> {
        Ok(())
    }

    pub fn write_timeout(&self) -> Option<Duration> {
        self.write_timeout
    }
}

impl Read for PipeStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        // 服务端/阻塞模式：直接 ReadFile，有数据即返回，客户端断开返回 Ok(0)
        if self.read_timeout.is_none() {
            let mut got: u32 = 0;
            let ok = unsafe {
                ReadFile(
                    self.handle,
                    buf.as_mut_ptr(),
                    buf.len().min(u32::MAX as usize) as u32,
                    &mut got,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                if err == ERROR_BROKEN_PIPE {
                    return Ok(0);
                }
                return Err(io::Error::from_raw_os_error(err as i32));
            }
            return Ok(got as usize);
        }
        // 客户端带超时：PeekNamedPipe 轮询，有数据才 ReadFile 取走
        let start = Instant::now();
        let mut rounds: u32 = 0;
        loop {
            let mut avail: u32 = 0;
            let ok = unsafe {
                PeekNamedPipe(
                    self.handle,
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null_mut(),
                    &mut avail,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                if err == ERROR_BROKEN_PIPE {
                    return Ok(0);
                }
                return Err(io::Error::from_raw_os_error(err as i32));
            }
            if avail > 0 {
                let want = (avail as usize).min(buf.len()) as u32;
                let mut got: u32 = 0;
                let ok2 = unsafe {
                    ReadFile(
                        self.handle,
                        buf.as_mut_ptr(),
                        want,
                        &mut got,
                        std::ptr::null_mut(),
                    )
                };
                if ok2 == 0 {
                    let err = unsafe { GetLastError() };
                    if err == ERROR_BROKEN_PIPE {
                        return Ok(0);
                    }
                    return Err(io::Error::from_raw_os_error(err as i32));
                }
                return Ok(got as usize);
            }
            if let Some(t) = self.read_timeout {
                if start.elapsed() >= t {
                    return Err(io::Error::new(io::ErrorKind::TimedOut, "pipe read timeout"));
                }
            }
            rounds += 1;
            if rounds <= 64 {
                std::thread::yield_now();
            } else {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }
}

impl Write for PipeStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let mut wrote: u32 = 0;
        let ok = unsafe {
            WriteFile(
                self.handle,
                buf.as_ptr(),
                buf.len().min(u32::MAX as usize) as u32,
                &mut wrote,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            let err = unsafe { GetLastError() };
            return Err(io::Error::from_raw_os_error(err as i32));
        }
        Ok(wrote as usize)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pipe_roundtrip() {
        let name = format!(r"\\.\pipe\dada_ime_test_{}", std::process::id());
        let name_s = name.clone();
        let srv = std::thread::spawn(move || {
            let inst = PipeStream::create_instance(&name_s).expect("inst");
            inst.accept().expect("accept");
            let mut inst = inst;
            let mut buf = [0u8; 4];
            let n = inst.read(&mut buf).unwrap_or(0);
            let _ = inst.write_all(b"pong");
            // 注意：不能马上 DisconnectNamedPipe —— 它会丢弃尚未被客户端读走的缓冲数据；
            // 直接 drop（CloseHandle）会保留已写入的数据直到客户端读走。
            n
        });
        let mut cli = {
            // 服务端线程建实例可能稍晚一点；NotFound 是快速失败语义，测试里自己小轮询
            let mut last_err = None;
            let mut c = None;
            for _ in 0..100 {
                match PipeStream::connect_name(&name, Duration::from_millis(200)) {
                    Ok(s) => { c = Some(s); break; }
                    Err(e) => { last_err = Some(e); std::thread::sleep(Duration::from_millis(5)); }
                }
            }
            c.unwrap_or_else(|| panic!("client connect failed: {:?}", last_err))
        };
        cli.write_all(b"ping").unwrap();
        let mut r = [0u8; 4];
        cli.set_read_timeout(Some(Duration::from_millis(800))).unwrap();
        let mut got = 0;
        while got < 4 {
            let n = cli.read(&mut r[got..]).unwrap();
            if n == 0 {
                break;
            }
            got += n;
        }
        assert_eq!(&r[..got], b"pong");
        assert_eq!(srv.join().unwrap(), 4);
    }

    #[test]
    fn test_pipe_name_has_session_id() {
        let n = engine_pipe_name();
        assert!(n.starts_with(r"\\.\pipe\dada_ime_engine_s"));
    }
}