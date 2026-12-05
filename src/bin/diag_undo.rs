//! 【v350 诊断】验证引擎侧「退格回溯」所需的数据是否真的下发。
//!
//! 用独立 sid（987654）连生产引擎，避碰 sid=0 / 各宿主会话。
//! 检查两件事：
//!   ① 选词响应里的 `full_pinyin` 是不是**提交前的整串**（zhenbucuo），
//!      而不是残余（cu）—— DLL 的退格回溯全靠它；
//!   ② 新增的 `SetPreedit` 能不能把整串放回引擎并重新解出候选。
//!
//! 用法：cargo run --release --bin diag_undo

use ime_core::tsf_proto::*;
use std::io::{Read, Write};
use std::net::TcpStream;

const SID: u64 = 987_654;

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

fn type_input(stream: &mut TcpStream, input: &str) {
    let _ = send(stream, &TsfRequest::Reset { sid: SID });
    for ch in input.chars() {
        let _ = send(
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
}

fn main() {
    let mut stream = TcpStream::connect("127.0.0.1:5557").expect("connect engine");
    let _ = send(&mut stream, &TsfRequest::Ping);

    // 场景 1：整词上屏 zhenbucuo
    type_input(&mut stream, "zhenbucuo");
    let r = send(&mut stream, &TsfRequest::GetState { sid: SID });
    println!("[1] preedit={:?} cand={:?}", r.preedit, &r.candidates[..r.candidates.len().min(5)]);
    let r = send(&mut stream, &TsfRequest::SelectCandidate { sid: SID, index: 0, cand_gen: 0, expect: String::new() });
    println!(
        "[2] commit={:?} preedit={:?} full_pinyin={:?}",
        r.commit_text, r.preedit, r.full_pinyin
    );
    assert!(!r.commit_text.is_empty(), "首选没上屏，前提不成立");
    assert_eq!(
        r.full_pinyin, "zhenbucuo",
        "full_pinyin 必须是提交前的整串，实得 {:?}",
        r.full_pinyin
    );

    // 场景 2：部分选词（选第 3 项，通常是单字），看残余 + full_pinyin
    type_input(&mut stream, "zhenbucuo");
    let r = send(&mut stream, &TsfRequest::SelectCandidate { sid: SID, index: 2, cand_gen: 0, expect: String::new() });
    println!(
        "[3] part commit={:?} preedit={:?} full_pinyin={:?}",
        r.commit_text, r.preedit, r.full_pinyin
    );
    assert_eq!(
        r.full_pinyin, "zhenbucuo",
        "部分选词也必须下发整串，实得 {:?}",
        r.full_pinyin
    );

    // 场景 3：SetPreedit 把整串放回去
    let r = send(
        &mut stream,
        &TsfRequest::SetPreedit {
            sid: SID,
            pinyin: "zhenbucuo".into(),
        },
    );
    println!(
        "[4] SetPreedit -> preedit={:?} composing={} cand={:?}",
        r.preedit,
        r.composing,
        &r.candidates[..r.candidates.len().min(5)]
    );
    assert!(!r.preedit.is_empty(), "SetPreedit 没有解出 preedit");
    assert!(!r.candidates.is_empty(), "SetPreedit 没有解出候选");

    let _ = send(&mut stream, &TsfRequest::Reset { sid: SID });
    println!("ALL OK");
}
