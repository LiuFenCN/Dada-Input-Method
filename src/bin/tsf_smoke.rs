//! DadaEngine 协议冒烟测试：模拟 TSF 按键序列 shijiaotu → 选候选 → 提交
use ime_core::tsf_proto::*;
use std::io::{Read, Write};
use std::net::TcpStream;

fn send(stream: &mut TcpStream, req: &TsfRequest) -> TsfResponse {
    let frame = encode_request(req);
    stream.write_all(&frame).unwrap();
    let mut buf = Vec::new();
    let mut tmp = [0u8; 65536];
    // 等待完整帧
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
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

fn main() {
    let mut stream = TcpStream::connect("127.0.0.1:5557").expect("connect");
    stream.set_nodelay(true).unwrap();

    // 0. 重置 daemon 会话（daemon 长驻，避免残留旧输入状态）
    let _ = send(&mut stream, &TsfRequest::Reset { sid: 0 });

    // 1. Ping
    let r = send(&mut stream, &TsfRequest::Ping);
    println!("ping: handled={}", r.handled);

    // 2. 模拟输入 shijiaotu
    for ch in "shijiaotu".chars() {
        let r = send(&mut stream, &TsfRequest::KeyDown {
            sid: 0,
            vkey: ch.to_ascii_uppercase() as u32,
            ch,
            ctrl: false,
            shift: false,
            alt: false,
        });
        if r.pending_commit_text().is_some() {
            let c = r.pending_commit_text().unwrap();
            println!("mid-commit: {}", c);
        }
    }
    // 3. 取状态
    let r = send(&mut stream, &TsfRequest::GetState { sid: 0 });
    println!("preedit: {:?}", r.preedit);
    println!("candidates[0..5]: {:?}", &r.candidates[..r.candidates.len().min(5)]);
    println!("comments[0..5]: {:?}", &r.comments[..r.comments.len().min(5)]);
    println!("show_candidates: {}, composing: {}", r.show_candidates, r.composing);

    // 4. 选候选 0（实际）
    let r = send(&mut stream, &TsfRequest::SelectCandidate { sid: 0, index: 0, cand_gen: 0, expect: String::new() });
    println!("after select 0: commit={:?} preedit={:?}", r.commit_text, r.preedit);
    println!("candidates[0..5]: {:?}", &r.candidates[..r.candidates.len().min(5)]);

    // 5. 空格提交剩余（或已结束则再按空格验证）
    let r = send(&mut stream, &TsfRequest::KeyDown { sid: 0, vkey: 0x20, ch: ' ', ctrl: false, shift: false, alt: false });
    println!("after space: commit={:?} preedit={:?} composing={}", r.commit_text, r.preedit, r.composing);

    // 6. 再输入 ni hao 验证常用流程
    for ch in "nihao".chars() {
        let r = send(&mut stream, &TsfRequest::KeyDown { sid: 0, vkey: ch.to_ascii_uppercase() as u32, ch, ctrl: false, shift: false, alt: false });
        let _ = r;
    }
    let r = send(&mut stream, &TsfRequest::GetState { sid: 0 });
    println!("nihao preedit: {:?} candidates[0..3]: {:?}", r.preedit, &r.candidates[..r.candidates.len().min(3)]);
}

trait RespExt {
    fn pending_commit_text(&self) -> Option<String>;
}
impl RespExt for TsfResponse {
    fn pending_commit_text(&self) -> Option<String> {
        if self.commit_text.is_empty() { None } else { Some(self.commit_text.clone()) }
    }
}
