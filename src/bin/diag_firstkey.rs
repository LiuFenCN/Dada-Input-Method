//! 【v374 诊断】首键误触纠错：第一个字母按成隔壁键时还能不能出词。
//!
//! 用独立 sid 连生产引擎，逐串打进去，打印最后的 preedit 与候选。
//!
//! 用法：cargo run --release --bin diag_firstkey

use ime_core::tsf_proto::*;
use std::io::{Read, Write};
use std::net::TcpStream;

const SID: u64 = 987_653;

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

fn type_input(stream: &mut TcpStream, input: &str) -> TsfResponse {
    let _ = send(stream, &TsfRequest::Reset { sid: SID });
    let mut last = send(stream, &TsfRequest::GetState { sid: SID });
    for ch in input.chars() {
        last = send(
            stream,
            &TsfRequest::KeyDown {
                sid: SID,
                vkey: ch.to_ascii_uppercase() as u32,
                ch,
                ctrl: false,
                shift: false,
                alt: false,
            },
        );
    }
    last
}

fn main() {
    let mut s = TcpStream::connect("127.0.0.1:5557").expect("engine not running");
    // 左列是「首键按错」的串，右列是用户本来想打的
    let cases = [
        ("bihao", "nihao"),
        ("vihao", "nihao"),
        ("gihao", "nihao"),
        ("nohao", "nihao"),
        ("bhia", "biha"),
        ("jintina", "jintian"),
        ("shaung", "shuang"),
    ];
    for (q, want) in cases {
        let r = type_input(&mut s, q);
        let cands: Vec<String> = r
            .candidates
            .iter()
            .zip(r.comments.iter().chain(std::iter::repeat(&String::new())))
            .take(12)
            .map(|(c, m)| if m.is_empty() { c.clone() } else { format!("{c}[{m}]") })
            .collect();
        println!(
            "{q:<10} -> 期望 {want:<10} preedit={:?} 候选={:?}",
            r.preedit, cands
        );
    }
    let _ = send(&mut s, &TsfRequest::Reset { sid: SID });
}
