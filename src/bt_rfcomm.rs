//! 蓝牙 RFCOMM 同步隧道（跨端）
//!
//! 设计目标：不重写整套同步协议，把现有 HTTP 同步请求透明地跑在蓝牙上。
//! - 每一端都监听一个自定义 UUID 的 RFCOMM 服务；收到连接后，把字节流接到本机
//!   127.0.0.1:15987 的同步 HTTP 服务。
//! - 给某个已系统配对的蓝牙设备建立隧道时，在本机起一个 127.0.0.1 的临时 TCP
//!   监听端口；每条连接自动转成到对端的 RFCOMM 连接。
//! - `SyncService` 里已配对设备的 `addr` 记为 `bt:AA:BB:CC:DD:EE:FF`，
//!   HTTP 客户端发送前通过本模块解析为 `(127.0.0.1, 隧道端口)`。
//!
//! Android 端由 Kotlin 侧实现 RFCOMM（BluetoothSocket），通过 JNI 注册隧道端口；
//! Windows 端由本模块的 `win` 子模块实现（Winsock AF_BTH + SDP）。

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// 蓝牙服务 UUID（Android 与 Windows 两端必须一致）。
pub const BT_SYNC_UUID_STR: &str = "d1a4e5f0-6b2c-4e3d-9a1f-0dada1e50001";
pub const BT_SYNC_UUID_BYTES: [u8; 16] = [
    0xd1, 0xa4, 0xe5, 0xf0, 0x6b, 0x2c, 0x4e, 0x3d, 0x9a, 0x1f, 0x0d, 0xad, 0xa1, 0xe5, 0x00, 0x01,
];

/// 请求头：发起方通过蓝牙隧道配对时携带自己的蓝牙地址，供对端回传时走同一条蓝牙通道。
pub const BT_ADDR_HEADER: &str = "X-Dada-Bt-Addr";

fn registry() -> &'static Mutex<HashMap<String, u16>> {
    static REG: OnceLock<Mutex<HashMap<String, u16>>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(HashMap::new()))
}

fn local_mac_slot() -> &'static Mutex<Option<String>> {
    static LOCAL: OnceLock<Mutex<Option<String>>> = OnceLock::new();
    LOCAL.get_or_init(|| Mutex::new(None))
}

/// 本机蓝牙地址（Android 由 Kotlin 注册；Windows 启动 RFCOMM 服务时自动获取）。
pub fn local_mac() -> Option<String> {
    local_mac_slot().lock().ok().and_then(|g| g.clone())
}

pub fn set_local_mac(mac: &str) {
    if let Some(n) = normalize_mac(mac) {
        if let Ok(mut g) = local_mac_slot().lock() {
            *g = Some(n);
        }
    }
}

/// 规范化蓝牙 MAC 为 `AA:BB:CC:DD:EE:FF`。
pub fn normalize_mac(input: &str) -> Option<String> {
    let raw: String = input
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .collect::<String>()
        .to_ascii_uppercase();
    if raw.len() != 12 {
        return None;
    }
    Some(
        (0..6)
            .map(|i| raw[i * 2..i * 2 + 2].to_string())
            .collect::<Vec<_>>()
            .join(":"),
    )
}

pub fn mac_addr_string(mac: &str) -> Option<String> {
    normalize_mac(mac).map(|m| format!("bt:{m}"))
}

pub fn is_bt_addr(addr: &str) -> bool {
    addr.starts_with("bt:")
}

pub fn bt_mac(addr: &str) -> Option<String> {
    if is_bt_addr(addr) {
        normalize_mac(addr.trim_start_matches("bt:"))
    } else {
        None
    }
}

/// Kotlin / 原生层登记：某蓝牙 MAC 在本机的本地 TCP 隧道端口。
pub fn register_tunnel(mac: &str, port: u16) {
    if let Some(m) = normalize_mac(mac) {
        if let Ok(mut g) = registry().lock() {
            g.insert(m, port);
        }
    }
}

pub fn registered_port(mac: &str) -> Option<u16> {
    let m = normalize_mac(mac)?;
    registry().lock().ok().and_then(|g| g.get(&m).copied())
}

/// 把逻辑地址解析成实际可访问的本地 TCP 端点。
/// 非蓝牙地址原样返回；蓝牙地址优先查已登记隧道，Windows 下缺失时即时建立隧道。
pub fn resolve_endpoint(addr: &str, port: u16) -> (String, u16) {
    if let Some(mac) = bt_mac(addr) {
        if let Some(p) = registered_port(&mac) {
            return ("127.0.0.1".to_string(), p);
        }
        #[cfg(windows)]
        {
            if let Some(p) = win::ensure_proxy(&mac) {
                return ("127.0.0.1".to_string(), p);
            }
        }
        return ("127.0.0.1".to_string(), 0);
    }
    (addr.to_string(), port)
}

fn incoming_peers() -> &'static Mutex<std::collections::VecDeque<(String, std::time::Instant)>> {
    static Q: OnceLock<Mutex<std::collections::VecDeque<(String, std::time::Instant)>>> = OnceLock::new();
    Q.get_or_init(|| Mutex::new(std::collections::VecDeque::new()))
}

/// RFCOMM 服务端每收到一条蓝牙连接时登记来源设备 MAC（每条隧道只承载一个 HTTP 请求）。
pub fn push_incoming_peer(mac: &str) {
    if let Some(m) = normalize_mac(mac) {
        if let Ok(mut q) = incoming_peers().lock() {
            let now = std::time::Instant::now();
            q.retain(|(_, t)| now.duration_since(*t).as_secs() < 30);
            q.push_back((m, now));
        }
    }
}

/// HTTP 层处理 `/sync/pair`、`/sync/pair_response` 时取走最近一条蓝牙连接的来源 MAC。
pub fn take_incoming_peer() -> Option<String> {
    let mut q = incoming_peers().lock().ok()?;
    let now = std::time::Instant::now();
    while let Some((m, t)) = q.pop_front() {
        if now.duration_since(t).as_secs() < 30 {
            return Some(m);
        }
    }
    None
}

/// 启动蓝牙 RFCOMM 接入服务（Windows 自动启用；Android 由 Kotlin 侧启动）。
pub fn start_server() {
    #[cfg(windows)]
    {
        win::start_server();
    }
}

/// 已与本机系统蓝牙配对的设备（名称, `bt:MAC`）。供配对页「已发现设备」展示。
pub fn bonded_devices() -> Vec<(String, String)> {
    #[cfg(windows)]
    {
        win::bonded_devices()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mac_address_helpers() {
        assert_eq!(normalize_mac("aa:bb:cc:dd:ee:ff").as_deref(), Some("AA:BB:CC:DD:EE:FF"));
        assert_eq!(normalize_mac("aa-bb-cc-dd-ee-ff").as_deref(), Some("AA:BB:CC:DD:EE:FF"));
        assert_eq!(mac_addr_string("AABBCCDDEEFF").as_deref(), Some("bt:AA:BB:CC:DD:EE:FF"));
        assert_eq!(bt_mac("bt:AA:BB:CC:DD:EE:FF").as_deref(), Some("AA:BB:CC:DD:EE:FF"));
        register_tunnel("AA:BB:CC:DD:EE:FF", 45678);
        assert_eq!(resolve_endpoint("bt:AA:BB:CC:DD:EE:FF", 0), ("127.0.0.1".to_string(), 45678));
        assert_eq!(resolve_endpoint("192.168.1.9", 15987), ("192.168.1.9".to_string(), 15987));
        push_incoming_peer("AA:BB:CC:DD:EE:FF");
        assert_eq!(take_incoming_peer().as_deref(), Some("AA:BB:CC:DD:EE:FF"));
    }

    #[cfg(windows)]
    #[test]
    fn test_windows_bt_server_smoke() {
        start_server();
        std::thread::sleep(std::time::Duration::from_millis(800));
        eprintln!("BT local_mac={:?} bonded={:?}", local_mac(), bonded_devices());
        // 本机有蓝牙适配器时，本地地址应能从 radio 读取到
        assert!(local_mac().is_some(), "未读取到本机蓝牙地址（可能无适配器或蓝牙服务未启动）");
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::io::{Read, Write};
    use std::mem::size_of;
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;
    use std::time::Duration;
    use windows_sys::Win32::Devices::Bluetooth::*;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Networking::WinSock::*;
    use windows_sys::Win32::System::Com::BLOB;

    fn wsa_init() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| unsafe {
            let mut data: WSADATA = std::mem::zeroed();
            WSAStartup(0x0202, &mut data);
        });
    }

    fn mac_to_u64(mac: &str) -> Option<u64> {
        let norm = normalize_mac(mac)?;
        let mut v: u64 = 0;
        for part in norm.split(':') {
            v = (v << 8) | u64::from_str_radix(part, 16).ok()?;
        }
        Some(v)
    }

    fn u64_to_mac(v: u64) -> String {
        (0..6)
            .rev()
            .map(|i| format!("{:02X}", ((v >> (i * 8)) & 0xff) as u8))
            .collect::<Vec<_>>()
            .join(":")
    }

    fn uuid_guid() -> windows_sys::core::GUID {
        let b = BT_SYNC_UUID_BYTES;
        windows_sys::core::GUID {
            data1: u32::from_be_bytes([b[0], b[1], b[2], b[3]]),
            data2: u16::from_be_bytes([b[4], b[5]]),
            data3: u16::from_be_bytes([b[6], b[7]]),
            data4: [b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]],
        }
    }

    fn new_rfcomm_socket() -> SOCKET {
        wsa_init();
        unsafe { socket(AF_BTH as i32, SOCK_STREAM, BTHPROTO_RFCOMM as i32) }
    }

    fn bth_sockaddr(mac: u64, port: u32) -> SOCKADDR_BTH {
        let mut a: SOCKADDR_BTH = unsafe { std::mem::zeroed() };
        a.addressFamily = AF_BTH;
        a.btAddr = mac;
        a.port = port;
        a
    }

    fn connect_addr(sock: SOCKET, addr: &SOCKADDR_BTH) -> bool {
        unsafe {
            connect(
                sock,
                addr as *const SOCKADDR_BTH as *const SOCKADDR,
                size_of::<SOCKADDR_BTH>() as i32,
            ) == 0
        }
    }

    /// 向对端做 SDP 查询，拿到我们 UUID 对应的 RFCOMM 通道号。
    fn lookup_remote_channel(mac: u64) -> Option<u32> {
        unsafe {
            let mut guid = uuid_guid();
            let mut qs: WSAQUERYSETW = std::mem::zeroed();
            qs.dwSize = size_of::<WSAQUERYSETW>() as u32;
            qs.lpServiceClassId = &mut guid;
            qs.dwNameSpace = NS_BTH;
            // 限制只查指定设备：蓝牙 SDP 查询会把 btAddr 放在 lpszContext 以外的字段并不可靠，
            // 这里先查本机可见的该服务，再按返回地址里的蓝牙地址过滤。
            let mut handle: HANDLE = std::ptr::null_mut();
            let rc = WSALookupServiceBeginW(&qs, LUP_RETURN_ADDR, &mut handle);
            if rc != 0 {
                return None;
            }
            let mut found: Option<u32> = None;
            let mut buf = vec![0u8; 4096usize];
            loop {
                let mut len = buf.len() as u32;
                let prc = WSALookupServiceNextW(
                    handle,
                    LUP_RETURN_ADDR,
                    &mut len,
                    buf.as_mut_ptr() as *mut WSAQUERYSETW,
                );
                if prc != 0 {
                    break;
                }
                let res = &*(buf.as_ptr() as *const WSAQUERYSETW);
                if res.lpcsaBuffer.is_null() || res.dwNumberOfCsAddrs == 0 {
                    continue;
                }
                let csa = &*res.lpcsaBuffer;
                if csa.RemoteAddr.lpSockaddr.is_null() {
                    continue;
                }
                let sa = &*(csa.RemoteAddr.lpSockaddr as *const SOCKADDR_BTH);
                if sa.btAddr == mac {
                    found = Some(sa.port);
                    break;
                }
            }
            WSALookupServiceEnd(handle);
            found
        }
    }

    fn connect_rfcomm(mac: &str) -> Option<SOCKET> {
        let mac_u64 = mac_to_u64(mac)?;
        let mut channels: Vec<u32> = Vec::new();
        if let Some(ch) = lookup_remote_channel(mac_u64) {
            if ch > 0 && ch <= 30 {
                channels.push(ch);
            }
        }
        // SDP 查询不可用时兜底尝试常见通道（服务端会在 8..=30 里挑第一个空闲通道）
        for ch in 8..=30u32 {
            if !channels.contains(&ch) {
                channels.push(ch);
            }
        }
        for ch in channels {
            let sock = new_rfcomm_socket();
            if sock == INVALID_SOCKET {
                continue;
            }
            let addr = bth_sockaddr(mac_u64, ch);
            if connect_addr(sock, &addr) {
                log::info!("[BT] RFCOMM 已连接 {} 通道 {}", mac, ch);
                return Some(sock);
            }
            unsafe { closesocket(sock) };
        }
        log::warn!("[BT] RFCOMM 连接 {} 失败", mac);
        None
    }

    fn recv_some(sock: SOCKET, buf: &mut [u8]) -> i32 {
        unsafe { recv(sock, buf.as_mut_ptr(), buf.len() as i32, 0) }
    }

    fn send_all(sock: SOCKET, data: &[u8]) -> bool {
        let mut off = 0usize;
        while off < data.len() {
            let n = unsafe {
                send(
                    sock,
                    data[off..].as_ptr(),
                    (data.len() - off) as i32,
                    0,
                )
            };
            if n <= 0 {
                return false;
            }
            off += n as usize;
        }
        true
    }

    /// 双向转发 RFCOMM socket 与本机 TCP 流。
    fn pipe_rfcomm_tcp(sock: SOCKET, tcp: TcpStream) {
        let _ = tcp.set_nodelay(true);
        let (mut tr, mut tw) = match tcp.try_clone() {
            Ok(c) => (tcp, c),
            Err(_) => {
                unsafe { closesocket(sock) };
                return;
            }
        };
        let sock_usize = sock;
        let t1 = thread::spawn(move || {
            let mut buf = [0u8; 8192];
            loop {
                let n = recv_some(sock_usize, &mut buf);
                if n <= 0 {
                    break;
                }
                if tw.write_all(&buf[..n as usize]).is_err() {
                    break;
                }
            }
            let _ = tw.shutdown(std::net::Shutdown::Both);
        });
        let mut buf = [0u8; 8192];
        loop {
            match tr.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if !send_all(sock_usize, &buf[..n]) {
                        break;
                    }
                }
            }
        }
        let _ = tr.shutdown(std::net::Shutdown::Both);
        let _ = t1.join();
        unsafe { closesocket(sock_usize) };
    }

    fn sdp_len(out: &mut Vec<u8>, tag: u8, len: usize) {
        out.push(tag);
        if len < 256 {
            out.push(len as u8);
        } else {
            out.push(0x82);
            out.push((len >> 8) as u8);
            out.push((len & 0xff) as u8);
        }
    }

    fn sdp_seq(items: &[Vec<u8>]) -> Vec<u8> {
        let body: Vec<u8> = items.iter().flatten().copied().collect();
        let mut out = Vec::with_capacity(body.len() + 4);
        sdp_len(&mut out, 0x35, body.len());
        out.extend_from_slice(&body);
        out
    }

    fn sdp_attr(id: u16, value: Vec<u8>) -> Vec<u8> {
        let mut out = vec![0x09, (id >> 8) as u8, (id & 0xff) as u8];
        out.extend_from_slice(&value);
        out
    }

    /// 生成 SPP 风格的 SDP 记录（自定义 128-bit UUID + 指定 RFCOMM 通道）。
    fn build_sdp_record(channel: u8) -> Vec<u8> {
        // ServiceClassIDList: UUID128
        let mut uuid_desc = vec![0x1c];
        uuid_desc.extend_from_slice(&BT_SYNC_UUID_BYTES);
        let class_list = sdp_seq(&[uuid_desc]);

        // ProtocolDescriptorList: [ L2CAP(UUID 0x0100), RFCOMM(UUID 0x0003, channel) ]
        let l2cap = sdp_seq(&[vec![0x19, 0x01, 0x00]]);
        let rfcomm = sdp_seq(&[vec![0x19, 0x00, 0x03], vec![0x08, channel]]);
        let proto_list = sdp_seq(&[l2cap, rfcomm]);

        // BrowseGroupList: PublicBrowseRoot(0x1002)
        let browse = sdp_seq(&[vec![0x19, 0x10, 0x02]]);

        // ServiceName: "DadaIME Sync"
        let name = b"DadaIME Sync";
        let mut name_val = vec![0x25, name.len() as u8];
        name_val.extend_from_slice(name);

        sdp_seq(&[
            sdp_attr(0x0001, class_list),
            sdp_attr(0x0004, proto_list),
            sdp_attr(0x0005, browse),
            sdp_attr(0x0100, name_val),
        ])
    }

    /// ws2bth.h 的 BTH_SET_SERVICE（别名 BTHNS_SETBLOB），pRecord 是柔性数组。
    #[repr(C)]
    struct BthSetService {
        p_sdp_version: *mut u32,
        p_record_handle: *mut HANDLE,
        f_cod_service: u32,
        reserved: [u32; 5],
        ul_record_length: u32,
        p_record: [u8; 1],
    }

    /// 通过 WSASetService 发布 SDP 记录（蓝牙服务注册只需要 lpBlob + NS_BTH）。
    fn register_sdp(_sock: SOCKET, _local_addr: &SOCKADDR_BTH, channel: u8) -> bool {
        unsafe {
            let record = build_sdp_record(channel);
            let total = size_of::<BthSetService>() + record.len() - 1;
            let mut raw = vec![0u8; total];
            let p = raw.as_mut_ptr() as *mut BthSetService;
            let mut sdp_version: u32 = BTH_SDP_VERSION;
            let mut record_handle: HANDLE = std::ptr::null_mut();
            (*p).p_sdp_version = &mut sdp_version;
            (*p).p_record_handle = &mut record_handle;
            (*p).f_cod_service = 0;
            (*p).reserved = [0; 5];
            (*p).ul_record_length = record.len() as u32;
            std::ptr::copy_nonoverlapping(record.as_ptr(), (*p).p_record.as_mut_ptr(), record.len());

            let mut blob = BLOB {
                cbSize: total as u32,
                pBlobData: raw.as_mut_ptr(),
            };
            let mut qs: WSAQUERYSETW = std::mem::zeroed();
            qs.dwSize = size_of::<WSAQUERYSETW>() as u32;
            qs.dwNameSpace = NS_BTH;
            qs.lpBlob = &mut blob;
            let rc = WSASetServiceW(&qs, RNRSERVICE_REGISTER, 0);
            if rc != 0 {
                log::warn!("[BT] WSASetService 注册 SDP 失败: {}", WSAGetLastError());
            } else {
                log::info!("[BT] SDP 记录已注册，通道 {} handle={:?}", channel, record_handle);
            }
            rc == 0
        }
    }

    pub fn start_server() {
        static STARTED: AtomicBool = AtomicBool::new(false);
        if STARTED.swap(true, Ordering::SeqCst) {
            return;
        }
        thread::Builder::new()
            .name("dadabt-server".into())
            .spawn(|| {
                // 本机蓝牙地址
                unsafe {
                    let mut params: BLUETOOTH_FIND_RADIO_PARAMS = std::mem::zeroed();
                    params.dwSize = size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32;
                    let mut radio: HANDLE = std::ptr::null_mut();
                    let hfind = BluetoothFindFirstRadio(&params, &mut radio);
                    if !hfind.is_null() {
                        let mut info: BLUETOOTH_RADIO_INFO = std::mem::zeroed();
                        info.dwSize = size_of::<BLUETOOTH_RADIO_INFO>() as u32;
                        if BluetoothGetRadioInfo(radio, &mut info) == 0 {
                            let addr = info.address.Anonymous.ullLong;
                            set_local_mac(&u64_to_mac(addr));
                            log::info!("[BT] 本机蓝牙地址: {}", u64_to_mac(addr));
                        }
                        if !radio.is_null() {
                            let _ = windows_sys::Win32::Foundation::CloseHandle(radio);
                        }
                        BluetoothFindRadioClose(hfind);
                    }
                }
                let sock = new_rfcomm_socket();
                if sock == INVALID_SOCKET {
                    log::warn!("[BT] 创建 RFCOMM 服务 socket 失败: {}", unsafe { WSAGetLastError() });
                    return;
                }
                let mut bound_channel: Option<u32> = None;
                for ch in 8..=30u32 {
                    let addr = bth_sockaddr(0, ch);
                    let ok = unsafe {
                        bind(
                            sock,
                            &addr as *const SOCKADDR_BTH as *const SOCKADDR,
                            size_of::<SOCKADDR_BTH>() as i32,
                        ) == 0
                    };
                    if ok {
                        bound_channel = Some(ch);
                        break;
                    }
                }
                let ch = match bound_channel {
                    Some(c) => c,
                    None => {
                        log::warn!("[BT] RFCOMM bind 失败: {}", unsafe { WSAGetLastError() });
                        unsafe { closesocket(sock) };
                        return;
                    }
                };
                let addr = bth_sockaddr(0, ch);
                if !register_sdp(sock, &addr, ch as u8) {
                    // SDP 注册失败仍尝试监听（本地调试/已有缓存），但远端可能查不到
                }
                if unsafe { listen(sock, 4) } != 0 {
                    log::warn!("[BT] RFCOMM listen 失败: {}", unsafe { WSAGetLastError() });
                    unsafe { closesocket(sock) };
                    return;
                }
                log::info!("[BT] RFCOMM 服务已启动，通道 {}", ch);
                loop {
                    let mut from: SOCKADDR_BTH = unsafe { std::mem::zeroed() };
                    let mut from_len = size_of::<SOCKADDR_BTH>() as i32;
                    let client = unsafe {
                        accept(
                            sock,
                            &mut from as *mut SOCKADDR_BTH as *mut SOCKADDR,
                            &mut from_len,
                        )
                    };
                    if client == INVALID_SOCKET {
                        thread::sleep(Duration::from_millis(200));
                        continue;
                    }
                    log::info!("[BT] 收到 RFCOMM 连接");
                    unsafe {
                        if from.btAddr != 0 {
                            push_incoming_peer(&u64_to_mac(from.btAddr));
                        }
                    }
                    thread::spawn(move || {
                        match TcpStream::connect_timeout(
                            &"127.0.0.1:15987".parse().unwrap(),
                            Duration::from_secs(2),
                        ) {
                            Ok(tcp) => pipe_rfcomm_tcp(client, tcp),
                            Err(e) => {
                                log::warn!("[BT] 连接本机同步 HTTP 失败: {}", e);
                                unsafe { closesocket(client) };
                            }
                        }
                    });
                }
            })
            .ok();
    }

    /// 为一个蓝牙设备建立（或复用）本地 TCP 隧道端口。
    pub fn ensure_proxy(mac: &str) -> Option<u16> {
        let norm = normalize_mac(mac)?;
        if let Some(p) = registered_port(&norm) {
            return Some(p);
        }
        let listener = TcpListener::bind("127.0.0.1:0").ok()?;
        let port = listener.local_addr().ok()?.port();
        register_tunnel(&norm, port);
        let mac_owned = norm.clone();
        thread::Builder::new()
            .name("dadabt-proxy".into())
            .spawn(move || {
                for tcp in listener.incoming() {
                    let tcp = match tcp {
                        Ok(t) => t,
                        Err(_) => continue,
                    };
                    let mac = mac_owned.clone();
                    thread::spawn(move || {
                        match connect_rfcomm(&mac) {
                            Some(sock) => pipe_rfcomm_tcp(sock, tcp),
                            None => {
                                drop(tcp);
                            }
                        }
                    });
                }
            })
            .ok()?;
        Some(port)
    }

    /// 枚举本机系统蓝牙已配对（已记住/已认证）的设备。
    pub fn bonded_devices() -> Vec<(String, String)> {
        let mut out = Vec::new();
        unsafe {
            let mut params: BLUETOOTH_DEVICE_SEARCH_PARAMS = std::mem::zeroed();
            params.dwSize = size_of::<BLUETOOTH_DEVICE_SEARCH_PARAMS>() as u32;
            params.fReturnAuthenticated = 1;
            params.fReturnRemembered = 1;
            params.fReturnConnected = 1;
            params.fIssueInquiry = 0;
            params.hRadio = std::ptr::null_mut();
            let mut info: BLUETOOTH_DEVICE_INFO = std::mem::zeroed();
            info.dwSize = size_of::<BLUETOOTH_DEVICE_INFO>() as u32;
            let h = BluetoothFindFirstDevice(&params, &mut info);
            if h.is_null() {
                return out;
            }
            loop {
                let is_bonded = info.fRemembered != 0 || info.fAuthenticated != 0;
                if is_bonded {
                    let name = String::from_utf16_lossy(&info.szName)
                        .trim_matches('\0')
                        .trim()
                        .to_string();
                    let addr = info.Address.Anonymous.ullLong;
                    if addr != 0 {
                        let name = if name.is_empty() {
                            u64_to_mac(addr)
                        } else {
                            name
                        };
                        out.push((name, format!("bt:{}", u64_to_mac(addr))));
                    }
                }
                info.dwSize = size_of::<BLUETOOTH_DEVICE_INFO>() as u32;
                if BluetoothFindNextDevice(h, &mut info) == 0 {
                    break;
                }
            }
            BluetoothFindDeviceClose(h);
        }
        out
    }
}