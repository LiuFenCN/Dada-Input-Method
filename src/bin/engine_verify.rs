//! 端到端验证【已部署的引擎】：连 127.0.0.1:5557。
//! ① 打 l / meil 读候选（l→了 首位 / meil→没来非首位）
//! ② 中文态打 comfyui/photoshop 按 Enter 原文上屏；乱按串继续丢弃
//! 用于部署后确认新代码真在跑（端口能连上 ≠ 新代码在跑，必须看候选内容）。
//! 用法：engine_verify [轮数]
use ime_core::tsf_proto::*;
use std::io::{Read, Write};
use std::net::TcpStream;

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

fn type_input(stream: &mut TcpStream, input: &str) -> Vec<String> {
    let _ = send(stream, &TsfRequest::Reset { sid: 0 });
    for ch in input.chars() {
        let _ = send(
            stream,
            &TsfRequest::KeyDown {
                sid: 0,
                vkey: ch.to_ascii_uppercase() as u32,
                ch,
                ctrl: false,
                shift: false,
                alt: false,
            },
        );
    }
    let r = send(stream, &TsfRequest::GetState { sid: 0 });
    let _ = send(stream, &TsfRequest::Reset { sid: 0 });
    r.candidates
}

/// 打一串字母后按终止键，返回上屏文本（commit_text）
fn type_then_key(stream: &mut TcpStream, input: &str, vkey: u32, ch: char) -> String {
    let _ = send(stream, &TsfRequest::Reset { sid: 0 });
    for c in input.chars() {
        let _ = send(
            stream,
            &TsfRequest::KeyDown {
                sid: 0,
                vkey: c.to_ascii_uppercase() as u32,
                ch: c,
                ctrl: false,
                shift: false,
                alt: false,
            },
        );
    }
    let r = send(
        stream,
        &TsfRequest::KeyDown {
            sid: 0,
            vkey,
            ch,
            ctrl: false,
            shift: false,
            alt: false,
        },
    );
    let _ = send(stream, &TsfRequest::Reset { sid: 0 });
    r.commit_text
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    // `engine_verify --type <拼音>...`：只把串打给**正在运行的引擎**并打印候选，
    // 用于复现「离线诊断正常、实机却出垃圾词」这类差异（词库开关/模糊音位/个人词库
    // 都是引擎启动时读的，离线进程未必一样）。
    if argv.first().map(|s| s.as_str()) == Some("--type") {
        let mut stream = TcpStream::connect("127.0.0.1:5557").expect("connect engine");
        stream.set_nodelay(true).unwrap();
        for input in &argv[1..] {
            let c = type_input(&mut stream, input);
            println!("{input} -> {:?}", &c[..c.len().min(9)]);
        }
        return;
    }
    let rounds: u32 = argv.first().and_then(|s| s.parse().ok()).unwrap_or(1);
    let mut stream = TcpStream::connect("127.0.0.1:5557").expect("connect engine");
    stream.set_nodelay(true).unwrap();
    let mut fail = 0u32;
    for i in 1..=rounds {
        let l = type_input(&mut stream, "l");
        let meil = type_input(&mut stream, "meil");
        println!("[round {i}] l    -> {:?}", &l[..l.len().min(6)]);
        println!("[round {i}] meil -> {:?}", &meil[..meil.len().min(6)]);
        let ok_l = l.first().map(String::as_str) == Some("了");
        let ok_meil = meil.first().map(String::as_str) != Some("没来")
            && meil
                .iter()
                .position(|w| w == "没了")
                .zip(meil.iter().position(|w| w == "没来"))
                .map_or(true, |(a, b)| a < b);
        if !ok_l || !ok_meil {
            fail += 1;
            println!("[round {i}] FAIL l_first={:?} meil_ok={}", l.first(), ok_meil);
        }
        // 英文上屏：中文态打 comfyui/photoshop 按 Enter 必须原文上屏（用户 2026-10-13 报）
        for (word, vk, ch) in [("comfyui", 0x0Du32, '\r'), ("photoshop", 0x0Du32, '\r')] {
            let commit = type_then_key(&mut stream, word, vk, ch);
            println!("[round {i}] {word} +Enter -> {:?}", commit);
            if commit != word {
                fail += 1;
                println!("[round {i}] FAIL {word} 未上屏原文");
            }
        }
        // 乱按串必须继续丢弃（v51 保护）
        for junk in ["zxcvbnm", "qazwsxedc"] {
            let commit = type_then_key(&mut stream, junk, 0x0D, '\r');
            if !commit.is_empty() {
                fail += 1;
                println!("[round {i}] FAIL 乱码 {junk} 上屏了 {:?}", commit);
            }
        }
    }
    if fail == 0 {
        println!("ALL OK ({} rounds)", rounds);
    } else {
        println!("FAILED {}/{}", fail, rounds);
        std::process::exit(1);
    }
}
