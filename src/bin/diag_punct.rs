//! 【v379 诊断】标点探测：在「空状态」和「组词中」两种状态下按标点键，
//! 打印引擎实际要上屏的文本。
//!
//! 用法：cargo run --release --bin diag_punct
//! 期望：空状态 `,` → 「，」；`!` → 「！」；组词中 `hao` + `,` → 「好，」。

use ime_core::tsf_proto::*;
use std::io::{Read, Write};
use std::net::TcpStream;

const SID: u64 = 987_655;

fn send(stream: &mut TcpStream, req: &TsfRequest) -> TsfResponse {
    let frame = encode_request(req);
    stream.write_all(&frame).unwrap();
    let mut buf = Vec::new();
    let mut tmp = [0u8; 65536];
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        if buf.len() >= 12 {
            let magic = u32::from_le_bytes(buf[0..4].try_into().unwrap());
            let len = u32::from_le_bytes(buf[8..12].try_into().unwrap()) as usize;
            if buf.len() >= 12 + len && magic == PROTO_MAGIC {
                let (resp, _) = decode_response(&buf).unwrap();
                return resp;
            }
        }
        if deadline < std::time::Instant::now() {
            panic!("timeout waiting response");
        }
        let n = stream.read(&mut tmp).unwrap();
        if n == 0 {
            panic!("connection closed");
        }
        buf.extend_from_slice(&tmp[..n]);
    }
}

fn key(stream: &mut TcpStream, vkey: u32, ch: char, shift: bool) -> TsfResponse {
    send(
        stream,
        &TsfRequest::KeyDown { sid: SID, vkey, ch, ctrl: false, shift, alt: false },
    )
}

fn main() {
    let mut s = TcpStream::connect("127.0.0.1:5557").expect("engine not running");
    let _ = send(&mut s, &TsfRequest::Reset { sid: SID });
    let st = send(&mut s, &TsfRequest::GetState { sid: SID });
    println!("初始: punct_mode={} ascii={} schema={}", st.punct_mode, st.ascii_mode, st.schema);
    if !st.punct_mode {
        println!("!! punct_mode 是关的（Ctrl+. 切过），下面的全角预期不成立");
    }

    // 1) 空状态逐个符号
    let punct_cases: [(u32, char, bool); 9] = [
        (0xBC, ',', false),
        (0xBE, '.', false),
        (0xBF, '?', true),
        (0x31, '!', true),
        (0x39, '(', true),
        (0x30, ')', true),
        (0xBA, ':', true),
        (0xBB, '+', true),
        (0xC0, '~', true),
    ];
    println!("--- 空状态 ---");
    for (vkey, ch, shift) in punct_cases {
        let _ = send(&mut s, &TsfRequest::Reset { sid: SID });
        let r = key(&mut s, vkey, ch, shift);
        println!("  {ch:?}  handled={} commit={:?}", r.handled, r.commit_text);
    }

    // 2) 组词中 hao + 逗号
    println!("--- 组词中 hao + ',' ---");
    let _ = send(&mut s, &TsfRequest::Reset { sid: SID });
    let _ = key(&mut s, 0x48, 'h', false);
    let _ = key(&mut s, 0x41, 'a', false);
    let _ = key(&mut s, 0x4F, 'o', false);
    let r = key(&mut s, 0xBC, ',', false);
    println!("  handled={} commit={:?}", r.handled, r.commit_text);

    // 3) 英文标点模式：关掉 punct 后空状态逗号应原样/放行
    println!("--- 英文标点模式（TogglePunctMode 后）---");
    let _ = send(&mut s, &TsfRequest::TogglePunctMode { sid: SID });
    let _ = send(&mut s, &TsfRequest::Reset { sid: SID });
    let r = key(&mut s, 0xBC, ',', false);
    println!("  ','  handled={} commit={:?}", r.handled, r.commit_text);
    let _ = send(&mut s, &TsfRequest::TogglePunctMode { sid: SID });

    let _ = send(&mut s, &TsfRequest::Reset { sid: SID });
}
