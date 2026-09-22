//! DadaEngine：哒哒输入法桌面引擎 daemon
//!
//! 持有自研解码器（DecoderSession + 54 万词词库，单进程加载），监听 127.0.0.1，
//! 为所有进程的 dada_tsf.dll 提供按键解码服务（避免每进程加载词库）。
//!
//! 协议：ime_core::tsf_proto（长度前缀二进制帧）。
//! 端口：5557（固定，避免与 WeaselServer 配对服务冲突）。

// 后台服务进程：GUI 子系统，无控制台窗口（此前弹黑终端，用户关掉=杀引擎→打不了中文）
#![windows_subsystem = "windows"]

use ime_core::decoder::dict::Dict;
use ime_core::decoder::session::DecoderSession;
use ime_core::tsf_proto::*;
use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

const LISTEN_ADDR: &str = "127.0.0.1:5557";
const DICT_DIR: &str = r"D:\Program Files\DadaIME\data\decoder";
const USER_DICT: &str = r"D:\Program Files\DadaIME\data\user_dict.yaml";

struct Engine {
    sessions: HashMap<u64, DesktopSession>,
    next_sid: u64,
}

impl Engine {
    fn new(dict: Dict) -> Self {
        let mut dec = DecoderSession::new(dict);
        // 【v53】无条件 load：load_user_dict 同时记录 user_dict_path，
        // 文件不存在时 from_file 返回空词典但路径已设 → 首次选词 save 才能落盘。
        // 旧版 if exists 判断导致文件从未生成（桌面自学习全部丢失）。
        dec.load_user_dict(USER_DICT);
        let mut e = Self {
            sessions: HashMap::new(),
            next_sid: 1,
        };
        e.sessions.insert(0, DesktopSession::new(dec));
        e
    }

    fn create_session(&mut self) -> u64 {
        let sid = self.next_sid;
        self.next_sid += 1;
        // 新会话复用同一词库（DecoderSession 持有 Dict，clone 成本高——用共享?）
        // 当前实现：clone Dict（内存翻倍不可取）→ 改为所有会话共享同一 DecoderSession?
        // 简化：词库共享不可行（DecoderSession 含可变用户词典）。
        // 方案：单会话模型——所有窗口共享 sid=0（桌面输入天然串行）。
        let _ = sid;
        0
    }

    fn handle(&mut self, req: TsfRequest) -> TsfResponse {
        match req {
            TsfRequest::Ping => {
                let mut r = TsfResponse::default();
                r.handled = true;
                r
            }
            TsfRequest::CreateSession => {
                let mut r = TsfResponse::default();
                r.handled = true;
                r
            }
            TsfRequest::DestroySession { .. } => TsfResponse::default(),
            TsfRequest::KeyDown { sid, vkey, ch, ctrl, shift, alt } => {
                let s = self.sessions.get_mut(&sid);
                match s {
                    Some(s) => s.handle_key(vkey, ch, ctrl, shift, alt),
                    None => TsfResponse::default(),
                }
            }
            TsfRequest::KeyUp { sid, .. } => {
                let s = self.sessions.get_mut(&sid);
                match s {
                    // 【修复】KeyUp 返回会话真实状态而非空默认：
                    // 空默认(handled=false+composing=false)会让 TSF 误判"组词已结束"
                    // 而清掉 composition 引用（孤儿组词 → 组词文本漏进正文，如 w 后漏出 w+我）
                    Some(s) => s.build_response(),
                    None => TsfResponse::default(),
                }
            }
            TsfRequest::SelectCandidate { sid, index } => {
                let s = self.sessions.get_mut(&sid);
                match s {
                    Some(s) => {
                        s.select_candidate(s.page_offset + index as usize);
                        s.build_response()
                    }
                    None => TsfResponse::default(),
                }
            }
            TsfRequest::PageUp { sid } => {
                let s = self.sessions.get_mut(&sid);
                match s {
                    Some(s) => {
                        s.page_offset = s.page_offset.saturating_sub(10);
                        s.last_handled = true;
                        s.build_response()
                    }
                    None => TsfResponse::default(),
                }
            }
            TsfRequest::PageDown { sid } => {
                let s = self.sessions.get_mut(&sid);
                match s {
                    Some(s) => {
                        if s.page_offset + 10 < s.candidates.len() {
                            s.page_offset += 10;
                        }
                        s.last_handled = true;
                        s.build_response()
                    }
                    None => TsfResponse::default(),
                }
            }
            TsfRequest::Reset { sid } => {
                let s = self.sessions.get_mut(&sid);
                match s {
                    Some(s) => {
                        s.pinyin.clear();
                        s.dec.reset();
                        s.candidates.clear();
                        s.page_offset = 0;
                        s.pending_commit = None;
                        // 【v53】失焦复位前落盘自学习（限频 3s 内未写的脏数据不丢）
                        s.flush_user_dict();
                        s.last_handled = true;
                        s.build_response()
                    }
                    None => TsfResponse::default(),
                }
            }
            TsfRequest::Commit { sid } => {
                let s = self.sessions.get_mut(&sid);
                match s {
                    Some(s) => {
                        let text = std::mem::take(&mut s.pinyin);
                        s.dec.reset();
                        s.pending_commit = Some(text);
                        s.last_handled = true;
                        s.build_response()
                    }
                    None => TsfResponse::default(),
                }
            }
            TsfRequest::SetAsciiMode { sid, ascii } => {
                let s = self.sessions.get_mut(&sid);
                match s {
                    Some(s) => {
                        s.ascii_mode = ascii;
                        s.last_handled = true;
                        s.build_response()
                    }
                    None => TsfResponse::default(),
                }
            }
            TsfRequest::GetState { sid } => {
                let s = self.sessions.get_mut(&sid);
                match s {
                    Some(s) => s.build_response(),
                    None => TsfResponse::default(),
                }
            }
        }
    }
}

fn handle_client(mut stream: TcpStream, engine: Arc<Mutex<Engine>>) {
    stream
        .set_nodelay(true)
        .unwrap_or_default();
    // 【v50】新连接建立即复位共享会话：桌面输入天然串行，一个连接断开（进程退出、
    // 测试脚本、崩溃）时若残留拼音缓冲，下一个连接首键会在旧缓冲上追加 →
    // 「首次输入有乱七八糟的东西」（实测残留 unguowo + 用户 wo → 上屏 unguowowowowo）。
    {
        let mut eng = engine.lock().unwrap();
        if let Some(s) = eng.sessions.get_mut(&0u64) {
            s.flush_user_dict();
            s.pinyin.clear();
            s.dec.reset();
            s.candidates.clear();
            s.page_offset = 0;
            s.pending_commit = None;
        }
    }
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    loop {
        match stream.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                // 处理缓冲中所有完整帧
                loop {
                    match decode_request(&buf) {
                        Some((req, consumed)) => {
                            buf.drain(..consumed);
                            let resp = {
                                let mut eng = engine.lock().unwrap();
                                eng.handle(req.clone())
                            };
                            let frame = encode_response(&resp);
                            if stream.write_all(&frame).is_err() {
                                return;
                            }
                            // 【v47 性能】请求日志移到响应写回之后——原先它在 write_all 前
                            // 做文件 open/append/close，直接串进"收到键→发出回复"的延迟里。
                            // 回复先走，日志后补，按键路径少一次同步文件 I/O。
                            use std::io::Write as _IoWrite;
                            if let Ok(mut lf) = std::fs::OpenOptions::new().create(true).append(true).open(r"D:\Program Files\DadaIME\data\dada_req.log") {
                                let commit_show: String = resp.commit_text.chars().take(24).collect();
                                let _ = writeln!(lf, "{} req={} handled={} composing={} preedit={:?} candidates={} commit={:?}", chrono_lite(), req_name(&req), resp.handled, resp.composing, resp.preedit, resp.candidates.len(), commit_show);
                            }
                        }
                        None => break,
                    }
                }
            }
            Err(_) => break,
        }
    }
}

fn main() {
    // 简易日志到文件
    let log_path = r"D:\Program Files\DadaIME\data\dada_engine.log";
    if let Ok(f) = std::fs::OpenOptions::new().create(true).append(true).open(log_path) {
        let _ = f;
    }
    env_logger_maybe_init();

    // 自更新 watchdog：检测同目录 dada_engine.new.exe（更新器放置的新版本）→
    // 重命名旧 exe → 新 exe 就位 → 启动新进程 → 退出。TSF 断线后自动拉起，免重启。
    if let Ok(exe) = std::env::current_exe() {
        self_update_watchdog(exe);
    }

    // 加载词库（单进程一次性）
    println!("[DadaEngine] loading dict from {}", DICT_DIR);
    let t = std::time::Instant::now();
    let dict = Dict::from_rime_dict_dir(std::path::Path::new(DICT_DIR));
    println!("[DadaEngine] dict loaded in {:?}", t.elapsed());

    let engine = Arc::new(Mutex::new(Engine::new(dict)));
    let listener = match TcpListener::bind(LISTEN_ADDR) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("[DadaEngine] bind {} failed: {}", LISTEN_ADDR, e);
            // 已有一个 daemon 在跑：直接退出（TSF 连已存在的即可）
            std::process::exit(0);
        }
    };
    println!("[DadaEngine] listening on {}", LISTEN_ADDR);

    for stream in listener.incoming() {
        match stream {
            Ok(s) => {
                let eng = engine.clone();
                std::thread::spawn(move || handle_client(s, eng));
            }
            Err(_) => break,
        }
    }
}

fn env_logger_maybe_init() {
    // 无 env_logger 依赖时静默（ime-core 用 log，可忽略）
    let _ = log::set_logger(&SimpleLogger);
    log::set_max_level(log::LevelFilter::Info);
}

struct SimpleLogger;
impl log::Log for SimpleLogger {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, record: &log::Record) {
        let msg = format!("[{}] {}\n", record.level(), record.args());
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(r"D:\Program Files\DadaIME\data\dada_engine.log")
        {
            use std::io::Write;
            let _ = f.write_all(msg.as_bytes());
        }
    }
    fn flush(&self) {}
}

/// 自更新 watchdog：每 2s 检查同目录 `dada_engine.new.exe`。
/// 更新流程（更新器自动执行，用户无感）：
///   1. 把新版本复制为 `dada_engine.new.exe`
///   2. 本线程检测到后：rename 自身 exe -> `dada_engine.old.exe`（Windows 允许重命名运行中 exe），
///      rename `new.exe` -> `dada_engine.exe`（正式名）
///   3. 启动新 exe，然后退出本进程
/// TSF 的 dada_tsf.dll 在连接失败时会自动拉起 `dada_engine.exe`，因此打字进程无需重启。
fn self_update_watchdog(exe: std::path::PathBuf) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(2));
            let new_exe = exe.with_extension("new.exe");
            if !new_exe.exists() {
                continue;
            }
            // 等更新器写完（大小稳定）
            let sz = std::fs::metadata(&new_exe).map(|m| m.len()).unwrap_or(0);
            let mut stable = 0;
            while stable < 3 {
                std::thread::sleep(std::time::Duration::from_millis(400));
                let s2 = std::fs::metadata(&new_exe).map(|m| m.len()).unwrap_or(0);
                if s2 == sz { stable += 1; } else { stable = 0; }
            }
            let old = exe.with_extension("old.exe");
            let _ = std::fs::rename(&exe, &old);
            if std::fs::rename(&new_exe, &exe).is_ok() {
                let _ = std::process::Command::new(&exe).creation_flags(0x08000000).spawn();
            } else {
                // 新文件移入失败：尝试恢复旧 exe
                let _ = std::fs::rename(&old, &exe);
            }
            std::process::exit(0);
        }
    });
}

fn req_name(req: &TsfRequest) -> &'static str {
    match req {
        TsfRequest::Ping => "Ping",
        TsfRequest::CreateSession => "CreateSession",
        TsfRequest::DestroySession { .. } => "DestroySession",
        TsfRequest::KeyDown { .. } => "KeyDown",
        TsfRequest::KeyUp { .. } => "KeyUp",
        TsfRequest::SelectCandidate { .. } => "Select",
        TsfRequest::PageUp { .. } => "PageUp",
        TsfRequest::PageDown { .. } => "PageDown",
        TsfRequest::Reset { .. } => "Reset",
        TsfRequest::Commit { .. } => "Commit",
        TsfRequest::SetAsciiMode { .. } => "SetAscii",
        TsfRequest::GetState { .. } => "GetState",
    }
}
fn chrono_lite() -> String {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    format!("{:.3}", t.as_secs_f64())
}
