//! 【v374 诊断】通用拼音探测：把命令行给的串逐串打进去，打印候选。
//!
//! 用法：cargo run --release --bin diag_pinyin -- nv nu lv lu jv ju qv qu xv xu

use ime_core::tsf_proto::*;
use std::io::{Read, Write};
use std::net::TcpStream;

const SID: u64 = 987_652;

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
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    // 【v382】`--wubi`：切到五笔方案(2)再输入，跑完立刻切回全拼(0)。
    // SetSchema 在 daemon 里是广播，会短暂影响用户会话 —— 测试窗口只有几秒。
    let wubi = raw_args.iter().any(|a| a == "--wubi");
    let args: Vec<String> = raw_args.into_iter().filter(|a| a != "--wubi").collect();
    let cases = if args.is_empty() {
        vec![
            "nv".to_string(), "nu".to_string(), "lv".to_string(), "lu".to_string(),
            "jv".to_string(), "ju".to_string(), "qv".to_string(), "qu".to_string(),
            "xv".to_string(), "xu".to_string(), "yv".to_string(), "yu".to_string(),
            "nve".to_string(), "nue".to_string(), "lve".to_string(), "lue".to_string(),
        ]
    } else {
        args
    };
    let mut s = TcpStream::connect("127.0.0.1:5557").expect("engine not running");
    if wubi {
        let _ = send(&mut s, &TsfRequest::SetSchema { sid: SID, schema: 2 });
    }
    for q in cases {
        let r = type_input(&mut s, &q);
        let cands: Vec<String> = r.candidates.iter().take(8).cloned().collect();
        println!(
            "{q:<8} preedit={:?} commit={:?} 候选={:?}",
            r.preedit, r.commit_text, cands
        );
    }
    if wubi {
        let _ = send(&mut s, &TsfRequest::SetSchema { sid: SID, schema: 0 });
    }
    let _ = send(&mut s, &TsfRequest::Reset { sid: SID });
}
