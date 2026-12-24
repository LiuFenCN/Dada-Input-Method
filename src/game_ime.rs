//! 游戏兼容输入通道（v218）
//!
//! 【为什么需要】游戏（DirectInput / RawInput / 独占全屏）根本不走 TSF：
//! `dada_tsf.dll` 注入不进去，`OnTestKeyDown` 不会触发，中文一个字也打不出。
//! 此前 `tsf.rs` 的做法是「检测到游戏就强制英文直通」——等于承认游戏里放弃中文。
//! 用户 2026-10-20 的诉求是「游戏里要能打字」。
//!
//! 【做法】标准游戏输入法套路：
//! 1. `WH_KEYBOARD_LL` 全局低级钩子（装在**引擎进程**里，不需要往游戏里注入代码）；
//! 2. 命中闸门时吞键，把 vkey 排队并用 `PostMessage` 唤醒本线程处理；
//! 3. 本线程调引擎会话解码，自带一个置顶候选窗（GDI 自绘）；
//! 4. 选词后用 `SendInput(KEYEVENTF_UNICODE)` 把文本打进前台窗口。
//!
//! 【闸门：为什么不能一进游戏就接管】游戏里字母是移动/技能键（WASD/QERF）。
//! 无脑接管会让玩家动不了 —— 这正是旧代码「游戏强制英文直通」存在的原因。
//!
//! 【v227：不占用任何游戏快捷键】旧版用 Ctrl+Space 开关通道，用户明确否掉了：
//! Ctrl+Space 是系统的中英切换键，又是大量游戏的动作键，我们一吞就等于
//! 「按一下就把整局操作打乱」。现在的规则：
//! - **未激活时一个键都不拦**（Ctrl+Space / Tab / F1… 全部透传，与没装钩子一致）；
//! - 进入输入态不用专用热键，跟着「用户本来就会按的 Enter」走：游戏里 Enter
//!   是开聊天框的通用键，我们**不吞**它（游戏行为完全不变），只把它当作
//!   「接下来可能要打字」的意图信号；此后 `ARM_WINDOW_MS` 内的第一个字母才被接管；
//! - 布防期内第一个键若不是字母/数字（标点、Esc…）⇒ 判定为在操作游戏，
//!   撤销布防、整段透传，绝不会"只吃半个词"；
//! - 闸门开着时按 Enter / Esc 结束（聊天框的常规收尾），或 60 秒无输入自动关闭；
//! - 切到别的进程立刻关闸（防止在桌面上继续吞字母）。
//!
//! 【为何要在钩子里排队而不是直接解码】低级键盘钩子运行在系统输入线程的
//! 调用栈上，阻塞过久（默认超时 300ms）系统会把这个钩子静默摘掉。所以钩子里
//! 只做原子量判断 + 入队 + PostMessage，真正的解码/上屏在消息循环里做。
//!
//! 【自身注入过滤】`SendInput` 产生的按键同样会进本钩子，必须放行，否则自己
//! 上屏的文字会被自己再吃一遍，成死循环。
//!
//! v220 起改用 **`dwExtraInfo` 魔数标记** 而不是 `LLKHF_INJECTED`：给自己发出的
//! 每个 INPUT 打上 `DADA_INJECT_TAG`，钩子只跳过带这个标记的按键。好处是
//! ① 窗口自动化/测试脚本用 `keybd_event` 发来的按键能正常进入闸门（可自动化回归）；
//! ② 不会顺手吃掉别的工具的模拟按键（旧写法把所有注入键都当自己的）。

use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::Mutex;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows::Win32::System::Diagnostics::Debug::{SetUnhandledExceptionFilter, EXCEPTION_POINTERS};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RRF_RT_REG_SZ};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, VIRTUAL_KEY, VK_CONTROL, VK_ESCAPE, VK_MENU, VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::tsf_proto::{TsfRequest, TsfResponse};

/// 总开关（注册表 GameMode != 0）：关时完全不装钩子
static ENABLED: AtomicBool = AtomicBool::new(false);
/// 闸门：游戏内中文输入接管中
static GATE: AtomicBool = AtomicBool::new(false);
/// 会话当前是否英文模式（由引擎响应回写）
static ENGINE_ASCII: AtomicBool = AtomicBool::new(false);
/// 闸门最后一次按键时间（ms）
static LAST_KEY_MS: AtomicU32 = AtomicU32::new(0);
/// 候选窗句柄（钩子向它 PostMessage）
static UI_HWND: AtomicIsize = AtomicIsize::new(0);
/// 开闸时锁定的前台进程名：进程一变立刻关闸
static GATE_PROC: Mutex<Option<String>> = Mutex::new(None);
/// 待处理按键队列（钩子写入、消息循环取走）
static KEY_Q: Mutex<VecDeque<u32>> = Mutex::new(VecDeque::new());
/// 组词中（有组字串/候选）：空闲超时不关闸，避免「停顿想词就被关掉」
static COMPOSING: AtomicBool = AtomicBool::new(false);
/// 刚开闸：待消息线程做一次「强制中文 + 清残留组词」初始化
static GATE_INIT_PENDING: AtomicBool = AtomicBool::new(false);
/// 崩溃定位用：当前正在执行的阶段（1=钩子 2=开闸初始化 3=解码 4=SendInput 5=候选窗 6=绘制）
static STAGE: AtomicU32 = AtomicU32::new(0);

fn stage(n: u32) {
    STAGE.store(n, Ordering::SeqCst);
}

fn stage_done() {
    STAGE.store(0, Ordering::SeqCst);
}

/// 兜底异常过滤器：把「哪个阶段崩的 + 异常码 + 地址」写进日志再让系统接管。
///
/// 背景（v224）：游戏通道里出现过 `dada_engine.exe / user32.dll / 0xc000041d`
/// （用户回调里抛出的异常）反复杀进程，而 Rust 的 panic hook 完全没记录 ——
/// 因为那是**访问违例**而不是 panic，`catch_unwind` 也接不住。没有这条日志，
/// 就只能靠猜是哪一段（钩子？绘制？注入？）出事。
unsafe extern "system" fn crash_filter(info: *const EXCEPTION_POINTERS) -> i32 {
    if !info.is_null() {
        let rec = (*info).ExceptionRecord;
        if !rec.is_null() {
            log::error!(
                "[Crash] code=0x{:X} addr={:?} stage={} (1=hook 2=gateinit 3=decode 4=sendinput 5=ui 6=paint)",
                (*rec).ExceptionCode.0,
                (*rec).ExceptionAddress,
                STAGE.load(Ordering::SeqCst)
            );
        }
    }
    1 // EXCEPTION_CONTINUE_SEARCH
}

const WM_DRAIN_KEYS: u32 = WM_APP + 22;
const TIMER_ID: usize = 0x9A11;
const TIMER_MS: u32 = 1500;
/// 闸门空闲自动关闭（ms）
///
/// 【v224】20s → 60s。游戏里打完一句要先切回视野看一眼、或者在聊天框里改字，
/// 20 秒一晃就过；关闸后下一个字母被当成移动键（人物跑起来），用户体感就是
/// 「刚才还能打字，怎么突然打不了了」。组词中（`COMPOSING`）永不计时。
const GATE_IDLE_MS: u32 = 60_000;
/// 「Enter 布防」有效期（ms）：按下 Enter（游戏开聊天框）后这么久内，第一个字母
/// 才被当成"开始打字"并接管。
///
/// 【v227】游戏通道不再用任何热键开关。用 Enter 的理由：它本来就是各游戏开聊天
/// 框的通用键，我们**不吞**它（游戏行为不变），只是借这个时机判断"接下来可能
/// 要输入"。窗口不能太长 —— 在菜单里按 Enter 确认后再回去操作，如果这个窗口
/// 还开着、第一个 W 就被当成拼音吃掉，那才是真的"影响操作"。
///
/// 【v390】8s → 15s：UE/Unity/Godot 的聊天框打开后玩家常常先看消息/挪手再打字，
/// 8 秒一到布防就失效，字母直接当移动键漏进游戏（用户实测就有「按了 Enter 没反应」）。
/// 同时布防期内的修饰键（Shift/Ctrl/Alt）、退格、空格等不再撤销布防，只有 Esc 或超时才撤销。
const ARM_WINDOW_MS: u32 = 15_000;
/// 最近一次 Enter 布防时间（ms，0 = 未布防；用 `wrapping_sub` 比较，不受 u32 回绕影响）
static ARM_MS: AtomicU32 = AtomicU32::new(0);
/// 本次布防是不是鼠标点击输入框（I-beam 光标）触发的：
/// 点击游戏画面别处时要撤销这种布防，避免点完菜单按钮后下一个字母被当拼音吃掉。
static ARMED_BY_CLICK: AtomicBool = AtomicBool::new(false);
/// 【v391】发完消息（Enter/Esc 关闸）后的“软恢复”时间戳（ms，0 = 无）：
/// 堡垒之夜按 Enter 发送后聊天框可能还开着；此时用户直接接着打字，不该被丢给游戏成生拼音。
/// 软恢复不直接开闸，而是在下一个字母到来时看**系统光标是否可见**：
/// 光标可见（聊天界面仍开着）→ 进入输入态；光标隐藏（已回到游戏操作）→ 取消软恢复并透传，
/// 这样既不会出现“发完消息再打字失效”，也不会在回到游戏后把 WASD 当拼音吃掉。
static RESUME_MS: AtomicU32 = AtomicU32::new(0);
/// 已经以“内联拼音”形式写进游戏输入框的内容（与引擎 preedit 保持同步）：
/// 游戏通道是进程外接管，不能像 TSF 那样直接把组字串塞进输入框，
/// 所以把拼音实时打进输入框、提交时先退格删掉再上屏中文 —— 观感与普通窗口一致（拼音在输入框）。
static INLINE_PREEDIT: Mutex<String> = Mutex::new(String::new());

/// 【v393】游戏端候选导航状态（与桌面 TSF 候选窗 DLL 的 cand_expanded / cand_row / cand_col 对齐）。
/// 引擎一次响应最多给 `page_size × 5`（默认 45）个候选；桌面候选窗：
///   · 普通态单行显示前 `page_size` 个；
///   · 按 `=`/`-` 首次**展开成 5 行网格**（最多 45 个），之后 `=`/`-` 上下移动“当前行”，
///     越过首/末行才请引擎翻到上一块/下一块 45 条；
///   · 展开态方向键在 5×N 网格里移动高亮；数字键选“当前行”的第 N 个；空格选高亮项；
///   · 敲字母/退格/选词后收回单行，行/列归零。
/// 之前游戏端自行做成“单行每页 9 个翻页”，与桌面展开列表不一致；现在完整对齐桌面行为与画法。
#[derive(Default)]
struct CandNav {
    /// 当前这一块候选（引擎 resp.candidates，最多 45 条）
    words: Vec<String>,
    /// 与 words 对齐的注释（只透传 "译"）
    comments: Vec<String>,
    cand_gen: u64,
    page_size: usize,
    /// 展开态当前行 0..4（cand_row）
    row: usize,
    /// 当前列 0..cols-1（cand_col，单行态下就是高亮项）
    col: usize,
    /// 是否展开为 5 行网格（cand_expanded）
    expanded: bool,
    /// 联想态（上屏后的联想词）
    assoc: bool,
    /// 常用语触发态：数字可能是在续打触发词，数字交给引擎处理
    phrase: bool,
}

static CAND_NAV: Mutex<CandNav> = Mutex::new(CandNav {
    words: Vec::new(),
    comments: Vec::new(),
    cand_gen: 0,
    page_size: 9,
    row: 0,
    col: 0,
    expanded: false,
    assoc: false,
    phrase: false,
});

/// 本地候选层对一次按键的处理结果
enum LocalCand {
    /// 没接管，走引擎 KeyDown
    None,
    /// 只在本地展开/移动高亮（不打扰引擎），已重绘候选窗
    Repainted,
    /// 向引擎发了 SelectCandidate / PageUp / PageDown 并拿到新响应（nav 已同步）
    FromEngine(TsfResponse),
}

fn nav_clear() {
    if let Ok(mut n) = CAND_NAV.lock() {
        n.words.clear();
        n.comments.clear();
        n.expanded = false;
        n.row = 0;
        n.col = 0;
        n.assoc = false;
        n.phrase = false;
    }
}

/// 引擎给了新候选（打字/退格/选词后）：收回单行网格、行列归零（与桌面 DLL 一致）
fn nav_adopt(resp: &TsfResponse) {
    nav_update_words(resp);
    if let Ok(mut n) = CAND_NAV.lock() {
        n.expanded = false;
        n.row = 0;
        n.col = 0;
    }
}

/// 仅刷新候选块内容，保留展开态与行列（给翻块 PageUp/PageDown 用）
fn nav_update_words(resp: &TsfResponse) {
    let ps = crate::game_theme::Tokens::load().page_size.max(1);
    let mut n = CAND_NAV.lock().unwrap_or_else(|e| e.into_inner());
    n.words = resp.candidates.clone();
    let n_words = n.words.len();
    n.comments = resp.comments.clone();
    n.comments.resize(n_words, String::new());
    n.cand_gen = resp.cand_gen;
    n.page_size = ps;
    n.assoc = resp.assoc;
    n.phrase = resp.phrase;
}

/// 把当前要显示的候选（单行前 N 个 / 展开态整个 5 行块）与高亮下标交给候选窗
fn nav_show(ui: &GameUi) {
    let (words, comments, hl, expanded, cols) = {
        let n = CAND_NAV.lock().unwrap_or_else(|e| e.into_inner());
        let cols = n.page_size.clamp(3, 9);
        let vis_len = if n.expanded {
            n.words.len()
        } else {
            n.words.len().min(cols)
        };
        let words = n.words[..vis_len].to_vec();
        let comments = if n.comments.len() >= vis_len {
            n.comments[..vis_len].to_vec()
        } else {
            let mut c = n.comments.clone();
            c.resize(vis_len, String::new());
            c
        };
        let hl = if vis_len == 0 {
            0
        } else if n.expanded {
            (n.row * cols + n.col).min(vis_len - 1)
        } else {
            n.col.min(vis_len - 1)
        };
        (words, comments, hl, n.expanded, cols)
    };
    ui.show(&words, &comments, hl, expanded, cols);
}

/// 本地候选导航/选择：完全对齐桌面 TSF 候选窗的按键语义
///   · `=`/`-`：首次展开 5 行网格；展开后逐行上下移动，越界向引擎翻上/下一块；
///   · 方向键 / Tab：普通态左右移高亮，展开态在 5×N 网格移动；PgUp/PgDn 展开态上下移行；
///   · 数字 1–9：普通态选第 N 个，展开态选“当前行”第 N 个；Shift+数字是符号不选词；
///   · 空格：选当前高亮项。
fn local_candidate_key<F>(
    vkey: u32,
    shift: bool,
    ctrl: bool,
    alt: bool,
    handler: &mut F,
) -> LocalCand
where
    F: FnMut(TsfRequest) -> TsfResponse,
{
    if ctrl || alt {
        return LocalCand::None;
    }
    let mut n = CAND_NAV.lock().unwrap_or_else(|e| e.into_inner());
    if n.words.is_empty() {
        return LocalCand::None;
    }
    let cols = n.page_size.clamp(3, 9);
    let total = n.words.len();
    match vkey {
        // +/-：首次展开 5 行；之后上下移动当前行，越过 0/4 行才向引擎翻块
        0xBD | 0xBB => {
            if !n.expanded {
                n.expanded = true;
                n.row = 0;
                n.col = n.col.min(cols - 1);
                return LocalCand::Repainted;
            }
            let forward = vkey == 0xBB;
            let col = n.col.min(cols - 1);
            if forward {
                if n.row < 4 {
                    n.row += 1;
                    return LocalCand::Repainted;
                }
                drop(n);
                let resp = handler(TsfRequest::PageDown { sid: 0 });
                nav_update_words(&resp);
                if let Ok(mut n) = CAND_NAV.lock() {
                    if !n.words.is_empty() {
                        n.expanded = true;
                        n.row = 0;
                        n.col = col;
                    }
                }
                LocalCand::FromEngine(resp)
            } else {
                if n.row > 0 {
                    n.row -= 1;
                    return LocalCand::Repainted;
                }
                drop(n);
                let resp = handler(TsfRequest::PageUp { sid: 0 });
                nav_update_words(&resp);
                if let Ok(mut n) = CAND_NAV.lock() {
                    if !n.words.is_empty() {
                        n.expanded = true;
                        n.row = 4;
                        n.col = col;
                    }
                }
                LocalCand::FromEngine(resp)
            }
        }
        // 方向键 / Tab / PgUp / PgDn：与桌面一致（普通态只有左右生效；展开态 5×N 网格移动）
        0x25 | 0x26 | 0x27 | 0x28 | 0x09 | 0x21 | 0x22 => {
            if !n.expanded {
                match vkey {
                    0x25 => n.col = n.col.saturating_sub(1),
                    0x27 | 0x09 => n.col = (n.col + 1).min(cols - 1).min(total - 1),
                    _ => {}
                }
            } else {
                match vkey {
                    0x25 => n.col = n.col.saturating_sub(1),
                    0x27 | 0x09 => n.col = (n.col + 1).min(cols - 1),
                    0x26 | 0x21 => n.row = n.row.saturating_sub(1),
                    0x28 | 0x22 => n.row = (n.row + 1).min(4),
                    _ => {}
                }
            }
            LocalCand::Repainted
        }
        // 数字 1..9：选词（Shift+数字是符号、常用语触发态交给引擎续打触发词）
        0x31..=0x39 if !shift && !n.phrase => {
            let d = (vkey - 0x30) as usize; // 1..=9
            let pos = if n.expanded {
                n.row * cols + (d - 1)
            } else {
                d - 1
            };
            let avail = if n.expanded {
                total
            } else {
                total.min(cols)
            };
            if !n.expanded && d > avail {
                return LocalCand::None; // 超出本屏候选：按普通数字交给引擎
            }
            if pos >= total {
                return LocalCand::None;
            }
            n.col = d - 1;
            let word = n.words[pos].clone();
            let gen = n.cand_gen;
            drop(n);
            let resp = handler(TsfRequest::SelectCandidate {
                sid: 0,
                index: pos as u32,
                cand_gen: gen,
                expect: word,
            });
            nav_adopt(&resp);
            LocalCand::FromEngine(resp)
        }
        // 空格：选当前高亮项（与桌面 v284 一致：联想词也按空格选高亮项）
        0x20 if !shift => {
            let hl = if n.expanded {
                (n.row * cols + n.col).min(total - 1)
            } else {
                n.col.min(total.min(cols) - 1)
            };
            let word = n.words[hl].clone();
            let gen = n.cand_gen;
            drop(n);
            let resp = handler(TsfRequest::SelectCandidate {
                sid: 0,
                index: hl as u32,
                cand_gen: gen,
                expect: word,
            });
            nav_adopt(&resp);
            LocalCand::FromEngine(resp)
        }
        _ => LocalCand::None,
    }
}
/// 自己发出的按键标记（写进 `KEYBDINPUT.dwExtraInfo`，钩子据此跳过自身输入）
const DADA_INJECT_TAG: usize = 0x4441_4441; // "DADA"
/// 补发通道是否已记录过（只在第一次 passthrough 时写一条 info，之后走 debug，
/// 免得用户每按一个数字/退格都往日志里刷一行）
static PASSTHROUGH_LOGGED: AtomicBool = AtomicBool::new(false);

fn now_ms() -> u32 {
    (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        & 0xFFFF_FFFF) as u32
}

// ---------------------------------------------------------------- 配置

fn reg_dword(name: &str) -> Option<u32> {
    let root: Vec<u16> = "Software\\Dadashurufa\\DadaIME"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut val: u32 = 0;
    let mut len = std::mem::size_of::<u32>() as u32;
    let ret = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(root.as_ptr()),
            PCWSTR(wide.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut val as *mut u32 as *mut _),
            Some(&mut len),
        )
    };
    ret.is_ok().then_some(val)
}

fn reg_string(name: &str) -> Option<String> {
    let root: Vec<u16> = "Software\\Dadashurufa\\DadaIME"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut buf = [0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    let ret = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(root.as_ptr()),
            PCWSTR(wide.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut len),
        )
    };
    if ret.is_ok() {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let s = String::from_utf16_lossy(&buf[..end]).trim().to_string();
        (!s.is_empty()).then_some(s)
    } else {
        None
    }
}

fn data_dir() -> std::path::PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join("data")
}

/// 游戏名单：注册表 `GameProcessList` + `data/game_procs.txt`
fn game_procs() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Some(list) = reg_string("GameProcessList") {
        for line in list.split(|c| c == ';' || c == ',' || c == '\n' || c == '\r') {
            let l = line.trim().to_lowercase();
            if !l.is_empty() {
                out.push(l);
            }
        }
    }
    if let Ok(content) = std::fs::read_to_string(data_dir().join("game_procs.txt")) {
        for line in content.lines() {
            // 记事本 / PowerShell 写出来的文件带 UTF-8 BOM，`trim()` 不去 BOM，
            // 首行注释会绕过 `starts_with('#')` 变成一条"进程名"（曾在日志里看到
            // procs=["\u{feff}# 游戏模式进程名单…"]，还会把 /f 之类的垃圾带进来）
            let l = line.trim().trim_start_matches('\u{feff}').trim().to_lowercase();
            if !l.is_empty() && !l.starts_with('#') {
                out.push(l);
            }
        }
    }
    out
}

fn foreground_proc() -> Option<(u32, String)> {
    unsafe {
        let hwnd = GetForegroundWindow();
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut sz = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            h,
            PROCESS_NAME_FORMAT(0),
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut sz,
        )
        .is_ok();
        let _ = windows::Win32::Foundation::CloseHandle(h);
        if !ok || sz == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..sz as usize]);
        Some((pid, path.rsplit('\\').next().unwrap_or("").to_lowercase()))
    }
}

/// 前台进程是否**已经加载了我们的 TSF DLL**。
///
/// 【为什么用这个判定代替游戏名单（v220）】名单法天生要"挨个适配"：用户窗口化
/// 跑的游戏（天涯明月刀 1920x1200 只占屏幕 75%）过不了全屏判定，名字又不在名单里，
/// 于是 Ctrl+Space 直接被放行，闸门永远开不了 —— 看起来就是"这个游戏又不行"。
///
/// 换成一个更本质的判据：**TSF DLL 只要被加载过，就说明它是普通应用**
/// （用户在该应用里用过哒哒）。于是：
///   - 加载了 → 普通应用，Ctrl+Space 该留给系统的中英切换，不接管
///   - 没加载 → 游戏 / 独占全屏 / 高权限程序，才走游戏通道
///
/// 这一条**同时覆盖管理员权限的游戏**：普通权限进程对高权限目标连模块快照都
/// 拿不到（`ERROR_PARTIAL_COPY`），按"没加载"处理 —— 而名单法对它们完全是盲的。
/// 不需要任何名单维护。
///
/// 代价：只在按下 Ctrl+Space 时调一次（一次模块快照，几十~几百微秒），
/// 不在打字热路径上。
unsafe fn foreground_has_our_tsf(pid: u32) -> bool {
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Module32FirstW, Module32NextW, MODULEENTRY32W, TH32CS_SNAPMODULE,
    };
    let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid) else {
        // 高权限/受保护进程 → 拿不到快照。这正是"该走游戏通道"的情形。
        return false;
    };
    let mut me = MODULEENTRY32W {
        dwSize: std::mem::size_of::<MODULEENTRY32W>() as u32,
        ..Default::default()
    };
    let mut found = false;
    if Module32FirstW(snap, &mut me).is_ok() {
        loop {
            let len = me.szModule.iter().position(|&c| c == 0).unwrap_or(me.szModule.len());
            let name = String::from_utf16_lossy(&me.szModule[..len]).to_lowercase();
            if name.starts_with("dada_tsf") {
                found = true;
                break;
            }
            if Module32NextW(snap, &mut me).is_err() {
                break;
            }
        }
    }
    let _ = windows::Win32::Foundation::CloseHandle(snap);
    found
}

/// 前台是不是「需要游戏通道」的程序。
///
/// 判据按优先级：① 查不到映像名（受保护/高权限）→ 走游戏通道；② 用户显式写进
/// 名单的强制走；③ 加载了我们的 TSF DLL 的就是普通应用（Ctrl+Space 该交给系统做
/// 中英切换）；④ 其余（含高权限游戏、独占全屏、从没用过哒哒的程序）都走游戏通道。
///
/// 【为什么不再用"全屏"判定】窗口化跑的游戏过不了它（天刀 1920x1200 只占屏幕
/// 75%），而全屏判据又不能放宽 —— 浏览器最大化 / F11 看视频都会误命中。
fn needs_game_channel(pid: u32, name: &str, has_tsf: bool) -> bool {
    if name.is_empty() {
        // 【v224】连映像名都拿不到（`OpenProcess`/`QueryFullProcessImageNameW` 被
        // 反作弊或更高完整性级别挡住）：这恰恰是**最需要**游戏通道的情形。
        // 旧实现这里直接 `return false` ⇒ Ctrl+Space 被当成普通应用放行，闸门永远
        // 开不了，用户看到的就是「这游戏里死活打不了字」，且毫无提示。
        return pid != 0;
    }
    if name == "explorer.exe" {
        return false;
    }
    if game_procs().iter().any(|p| p == name) {
        return true;
    }
    !has_tsf
}

/// 本进程是否以管理员身份运行。
///
/// 游戏通道（`WH_KEYBOARD_LL` + `SendInput`）受 **UIPI** 约束：引擎不是管理员时，
/// 高完整性级别的前台程序（部分游戏/带反作弊服务的游戏）的按键根本进不了钩子
/// —— 表现就是「Ctrl+Space 没反应、一个字也打不出」。桌面能用、游戏里不能用，
/// 基本就是权限问题，所以启动时把结论写进日志，排查时一眼看到。
fn is_elevated() -> bool {
    unsafe {
        let mut tok = Default::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok).is_err() {
            return false;
        }
        let mut elev = TOKEN_ELEVATION::default();
        let mut ret = 0u32;
        let ok = GetTokenInformation(
            tok,
            TokenElevation,
            Some(&mut elev as *mut _ as *mut _),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret,
        )
        .is_ok();
        let _ = CloseHandle(tok);
        ok && elev.TokenIsElevated != 0
    }
}

fn ctrl_down() -> bool {
    unsafe { (GetAsyncKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 }
}

fn alt_down() -> bool {
    unsafe { (GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0 }
}

fn shift_down() -> bool {
    unsafe { (GetAsyncKeyState(0x10) as u16 & 0x8000) != 0 }
}

// ---------------------------------------------------------------- 钩子

unsafe extern "system" fn ll_key_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && lparam.0 != 0 {
        // 【v224】钩子内部一律兜住 panic。低级钩子跑在系统输入线程的调用栈上，
        // Rust 的 panic 穿过 `extern "system"` 边界 = 整个引擎进程被杀
        // （事件日志实测：dada_engine.exe / user32.dll / 0xc000041d，21:36 崩了两次）。
        // 引擎一死，桌面上所有窗口的输入法全部失效，游戏里更是彻底没救 ——
        // 一次坏按键不该换来「输入法整体消失」。
        stage(1);
        let decided = catch_unwind(AssertUnwindSafe(|| {
            let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
            // 只放行**自己**发的按键（魔数标记）；别人的注入键（自动化/测试脚本）照常处理
            let mine = kb.dwExtraInfo == DADA_INJECT_TAG;
            let is_down = wparam.0 == WM_KEYDOWN as usize || wparam.0 == WM_SYSKEYDOWN as usize;
            !mine && is_down && predecide(kb.vkCode)
        }));
        stage_done();
        match decided {
            Ok(true) => return LRESULT(1),
            Ok(false) => {}
            Err(_) => log::error!("[GameIME] hook panicked, key passed through"),
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

/// 全局鼠标钩子（只有“点击文本输入框”一种情况会做事，其余一律直通）：
/// 用户不按 Enter、直接**用鼠标点游戏聊天框**时，点击瞬间系统光标是 I-beam（“工”字），
/// 借此判断“接下来可能要打字”，给游戏通道布防；之后敲字母就能出中文。
/// 没点文本框（游戏里射击/转视角/点按钮）光标不是 I-beam，完全不动。
unsafe extern "system" fn ll_mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && wparam.0 == WM_LBUTTONDOWN as usize && ENABLED.load(Ordering::SeqCst) {
        stage(1);
        let _ = catch_unwind(AssertUnwindSafe(|| on_global_lbutton_down()));
        stage_done();
    }
    CallNextHookEx(None, code, wparam, lparam)
}

/// 系统光标当前是否可见（游戏正常游玩时鼠标被捕获/隐藏 → false；聊天界面打开 → true）
fn cursor_visible() -> bool {
    unsafe {
        let mut ci = CURSORINFO {
            cbSize: core::mem::size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        GetCursorInfo(&mut ci).is_ok() && (ci.flags.0 & CURSOR_SHOWING.0) != 0
    }
}

/// 左键按下：光标是标准 I-beam 且前台是游戏/非 TSF 进程 → 布防（15s 内字母进入输入态）；
/// 点到了别处（非 I-beam）→ 撤销“点击布防”，免得点完菜单按钮后的下一个字母被吃。
/// 注意：只在低层鼠标钩子里执行，必须足够快，所以这里不读 `game_procs.txt` 以外的东西
///（`needs_game_channel` 内部最多读一次小文件/注册表，毫秒级）。
unsafe fn on_global_lbutton_down() {
    if GATE.load(Ordering::SeqCst) {
        return;
    }
    let mut ci = CURSORINFO {
        cbSize: core::mem::size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    if GetCursorInfo(&mut ci).is_err() {
        return;
    }
    if (ci.flags.0 & CURSOR_SHOWING.0) == 0 {
        return;
    }
    let ibeam = LoadCursorW(HINSTANCE::default(), IDC_IBEAM).unwrap_or_default();
    if ci.hCursor != ibeam || ibeam.is_invalid() {
        RESUME_MS.store(0, Ordering::SeqCst);
        if ARMED_BY_CLICK.swap(false, Ordering::SeqCst) {
            ARM_MS.store(0, Ordering::SeqCst);
            log::info!("[GameIME] click-armed cancelled (clicked non-text area)");
        }
        return;
    }
    let fg = GetForegroundWindow();
    if fg.is_invalid() {
        return;
    }
    let mut pid: u32 = 0;
    GetWindowThreadProcessId(fg, Some(&mut pid));
    if pid == 0 {
        return;
    }
    let (pid, name) = foreground_proc().unwrap_or((pid, String::new()));
    let has_tsf = foreground_has_our_tsf(pid);
    if !needs_game_channel(pid, &name, has_tsf) {
        return;
    }
    ARM_MS.store(now_ms().max(1), Ordering::SeqCst);
    ARMED_BY_CLICK.store(true, Ordering::SeqCst);
    RESUME_MS.store(0, Ordering::SeqCst);
    log::info!(
        "[GameIME] armed by click(I-beam) proc={name} pid={pid} has_tsf={has_tsf} ({}ms 内的字母进入输入态)",
        ARM_WINDOW_MS
    );
}

/// 钩子内的同步决策：true = 吞键（已入队），false = 放行
unsafe fn predecide(vkey: u32) -> bool {
    if !ENABLED.load(Ordering::SeqCst) {
        return false;
    }
    // ---------------- 未激活：一个键都不拦 ----------------
    //
    // 【v227】旧实现用 Ctrl+Space 开关游戏通道，用户明确否掉了：
    // Ctrl+Space 是系统的中英切换键，而且大量游戏把它绑成动作键 —— 我们一吞，
    // 游戏收不到这个组合，同时还顺手把通道打开，接下来的字母全被吃进输入法，
    // 体感就是「按一下 Ctrl+Space 整局操作都乱了」。
    //
    // 现在的规则：**未激活时任何键都原样透传**（Ctrl+Space、Tab、F1… 一个不动），
    // 进入输入态不靠专用热键，只跟着「用户本来就会按的 Enter」走 ——
    // 游戏里的聊天框普遍用 Enter 打开，Enter 我们不吞（游戏行为完全不变），
    // 只把它当成「接下来可能要打字」的信号，随后几秒内的字母才开始接管。
    if !GATE.load(Ordering::SeqCst) {
        return try_arm_or_engage(vkey);
    }
    let (_, name) = foreground_proc().unwrap_or((0, String::new()));
    // 切出游戏 → 立刻关闸并放行本键；空闲超时只在**没有组词**时才关。
    // 【v224】旧实现无脑 20s 关闸：用户打个括号想词 / 切回去看一眼就没了，
    // 下一个字母直接被当移动键，体感是"刚才明明能打字"。
    let same_proc = GATE_PROC
        .lock()
        .map(|g| g.as_deref().map(|p| p == name).unwrap_or(false))
        .unwrap_or(false);
    let idle_out = !COMPOSING.load(Ordering::SeqCst)
        && now_ms().saturating_sub(LAST_KEY_MS.load(Ordering::SeqCst)) > GATE_IDLE_MS;
    if !same_proc || idle_out {
        GATE.store(false, Ordering::SeqCst);
        ARMED_BY_CLICK.store(false, Ordering::SeqCst);
        // 空闲关闸（还在同一游戏里）留一个软恢复：聊天框可能还开着，用户回来接着打字能自动接管
        if idle_out && same_proc {
            RESUME_MS.store(now_ms().max(1), Ordering::SeqCst);
        } else {
            RESUME_MS.store(0, Ordering::SeqCst);
        }
        if let Ok(mut g) = GATE_PROC.lock() {
            *g = None;
        }
        log::info!(
            "[GameIME] gate auto-off ({} proc={name})",
            if !same_proc { "proc-changed" } else { "idle" }
        );
        return false;
    }
    // Ctrl / Alt 组合键留给游戏
    //
    // 【v224】不再看 `ENGINE_ASCII`：会话是桌面共用的 sid=0，桌面上开成英文后
    // 这个标志会被写死成 true，而闸门内的字母在这里就被放行、根本走不到会话层，
    // 于是它**永远刷新不回来** —— 用户看到的就是「闸门开着却一个字都打不进」。
    // 游戏里要中文是明确诉求，开闸时统一强制中文（见 GATE_INIT_PENDING）。
    if ctrl_down() || alt_down() {
        return false;
    }
    // 组词中接管候选导航键（方向键/Tab/PgUp/PgDn）：TSF 侧导航是 DLL 自己处理的，
    // 游戏通道走引擎 `KeyDown` 时引擎也支持这些 vkey（见 tsf_proto.rs），
    // 但旧白名单只放行字母/数字/标点，导致游戏里候选高亮动不了。
    // 只在正在组词时接管，避免平时吃掉游戏里的方向键。
    let nav = COMPOSING.load(Ordering::SeqCst) && is_nav_key(vkey);
    if !is_input_key(vkey) && !nav {
        return false;
    }
    LAST_KEY_MS.store(now_ms(), Ordering::SeqCst);
    queue_key(vkey);
    wake();
    true
}

/// 候选导航键：方向键 / Tab / PgUp / PgDn（只在组词中接管）
fn is_nav_key(vkey: u32) -> bool {
    matches!(vkey, 0x21 | 0x22 | 0x25 | 0x26 | 0x27 | 0x28 | 0x09)
}

/// 修饰键（Shift/Ctrl/Alt/Win/CapsLock）：布防期内按到它们不算"放弃打字"，
/// 不能撤销布防 —— 用户打开聊天框后常先按 Shift 切中英/打大写，旧实现会在这里
/// 把布防悄悄清掉，接着的字母就全部漏进游戏当移动键。
fn is_modifier_key(vkey: u32) -> bool {
    matches!(vkey, 0x10 | 0x11 | 0x12 | 0x14 | 0x5B | 0x5C | 0x5D | 0xA0..=0xA5)
}

/// 可输入键：字母 / 数字 / 编辑与标点键。闸门内外共用同一套判定，
/// 避免两处各写一份后逐渐跑偏。
fn is_input_key(vkey: u32) -> bool {
    (0x41..=0x5A).contains(&vkey)
        || (0x30..=0x39).contains(&vkey)
        || matches!(
            vkey,
            0x20 | 0x08 | 0x0D | 0x1B | 0xBD | 0xBB | 0xBE | 0xBC | 0xBA | 0xDE | 0xDB | 0xDD
                | 0xDC | 0xBF
        )
}

fn queue_key(vkey: u32) {
    if let Ok(mut q) = KEY_Q.lock() {
        if q.len() < 64 {
            q.push_back(vkey);
        }
    }
}

/// 唤醒消息线程去排空按键队列
fn wake() {
    let h = UI_HWND.load(Ordering::SeqCst);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(HWND(h as *mut _), WM_DRAIN_KEYS, WPARAM(0), LPARAM(0));
        }
    }
}

fn armed() -> bool {
    let t = ARM_MS.load(Ordering::SeqCst);
    t != 0 && now_ms().wrapping_sub(t) <= ARM_WINDOW_MS
}

/// 进入输入态：锁进程 + 置初始化标志（强制中文、清桌面残留组词）+ 唤醒消息线程
unsafe fn engage(name: &str, pid: u32) {
    GATE.store(true, Ordering::SeqCst);
    GATE_INIT_PENDING.store(true, Ordering::SeqCst);
    if let Ok(mut g) = GATE_PROC.lock() {
        *g = Some(name.to_string());
    }
    ARM_MS.store(0, Ordering::SeqCst);
    ARMED_BY_CLICK.store(false, Ordering::SeqCst);
    RESUME_MS.store(0, Ordering::SeqCst);
    log::info!("[GameIME] auto-engage (typing after Enter/click) proc={name} pid={pid}");
    wake();
}

/// 未激活状态下**唯一**会做的事：Enter 布防、字母自动进入输入态。
/// 返回值 true = 本键已被吞（已进入输入态并入队）。
///
/// 为什么用 Enter 而不是热键：游戏里开聊天框本来就是按 Enter，这一下我们**不吞**
/// （游戏行为完全不变），只把它当作"接下来可能要打字"的意图信号。
/// 布防期内如果第一个键不是字母/数字（标点、Esc、空格…），一律判定为
/// "用户其实在操作游戏" ⇒ 撤销布防、整段透传，不会出现"只吃半个词"的乱象。
unsafe fn try_arm_or_engage(vkey: u32) -> bool {
    // 【性能】这是全系统每个按键的必经之路（GameMode 开着但没在打字时）。
    // 绝大多数情况只是两次原子读就返回，不能在这里调 GetAsyncKeyState /
    // OpenProcess —— 那会让桌面上每一次敲键都变慢。
    let is_enter = vkey == VK_RETURN.0 as u32;
    let is_esc = vkey == VK_ESCAPE.0 as u32;
    let letter_or_digit = (0x41..=0x5A).contains(&vkey) || (0x30..=0x39).contains(&vkey);
    // 软恢复：发完消息后聊天框可能还开着。只有“字母/数字 + 系统光标可见（聊天界面还在）”
    // 才继续进入输入态；否则（游戏里光标隐藏）取消软恢复并放行，避免吃掉 WASD。
    let mut via_resume = false;
    if !is_enter && !armed() {
        let rt = RESUME_MS.load(Ordering::SeqCst);
        if rt == 0 || now_ms().wrapping_sub(rt) > ARM_WINDOW_MS {
            if rt != 0 {
                RESUME_MS.store(0, Ordering::SeqCst);
            }
            return false;
        }
        if !letter_or_digit || !cursor_visible() {
            RESUME_MS.store(0, Ordering::SeqCst);
            log::info!("[GameIME] soft-resume dropped (key not typing or cursor hidden)");
            return false;
        }
        via_resume = true;
    }

    // Ctrl / Alt 组合永远留给游戏（Ctrl+Space 也走这条，完全透传）
    if ctrl_down() || alt_down() {
        return false;
    }

    if is_enter {
        let (pid, name) = foreground_proc().unwrap_or((0, String::new()));
        let has_tsf = pid != 0 && foreground_has_our_tsf(pid);
        if needs_game_channel(pid, &name, has_tsf) {
            ARM_MS.store(now_ms().max(1), Ordering::SeqCst);
            ARMED_BY_CLICK.store(false, Ordering::SeqCst);
            RESUME_MS.store(0, Ordering::SeqCst);
            let listed = game_procs().iter().any(|p| p == &name);
            log::info!(
                "[GameIME] armed by Enter proc={name} pid={pid} has_tsf={has_tsf} listed={listed} ({}ms 内的字母进入输入态)",
                ARM_WINDOW_MS
            );
        } else {
            ARM_MS.store(0, Ordering::SeqCst);
            ARMED_BY_CLICK.store(false, Ordering::SeqCst);
            RESUME_MS.store(0, Ordering::SeqCst);
        }
        // Enter 一律透传：游戏该开聊天框就开，我们只借这个时机布防
        return false;
    }

    if !via_resume {
        if !armed() {
            return false;
        }
        // 修饰键不撤销布防；只有 Esc 撤销，其它非字母键（空格/标点/方向键/退格）
        // 原样透传给游戏、保留布防 —— 用户在聊天框里先按退格/空格/切换中英都很常见。
        if is_modifier_key(vkey) {
            return false;
        }

        // 第一个可输入键必须是字母/数字才算"开始打字"；Esc 撤销布防
        if !letter_or_digit {
            if is_esc {
                ARM_MS.store(0, Ordering::SeqCst);
                ARMED_BY_CLICK.store(false, Ordering::SeqCst);
            }
            return false;
        }
    }

    let (pid, name) = foreground_proc().unwrap_or((0, String::new()));
    let has_tsf = pid != 0 && foreground_has_our_tsf(pid);
    if !needs_game_channel(pid, &name, has_tsf) {
        ARM_MS.store(0, Ordering::SeqCst);
        ARMED_BY_CLICK.store(false, Ordering::SeqCst);
        RESUME_MS.store(0, Ordering::SeqCst);
        log::info!(
            "[GameIME] armed letter released: proc={name} pid={pid} has_tsf={has_tsf}（该进程已由 TSF 承载，不抢键）"
        );
        return false;
    }
    if via_resume {
        log::info!("[GameIME] soft-resume engage proc={name} pid={pid}");
    }
    engage(&name, pid);
    LAST_KEY_MS.store(now_ms(), Ordering::SeqCst);
    queue_key(vkey);
    true
}

// ---------------------------------------------------------------- 对外入口

/// 启动游戏输入通道线程。`handler` 由引擎提供（锁住 Engine 调 `handle`），
/// 这样本模块不依赖引擎内部结构，也不需要第二份词库。
pub fn spawn<F>(mut handler: F)
where
    F: FnMut(TsfRequest) -> TsfResponse + Send + 'static,
{
    std::thread::spawn(move || unsafe {
        // 崩溃定位：先装兜底异常过滤器，再建窗口/装钩子
        SetUnhandledExceptionFilter(Some(crash_filter));
        let mut ui = GameUi::new();
        if ui.hwnd.is_invalid() {
            log::error!("[GameIME] 候选窗创建失败，通道未启动");
            return;
        }
        UI_HWND.store(ui.hwnd.0 as isize, Ordering::SeqCst);
        let _ = SetTimer(ui.hwnd, TIMER_ID, TIMER_MS, None);

        let hinst = HINSTANCE(GetModuleHandleW(None).unwrap_or_default().0);
        let mut hook: Option<HHOOK> = None;
        let mut mouse_hook: Option<HHOOK> = None;

        // 首次按配置装钩子
        ENABLED.store(reg_dword("GameMode").unwrap_or(0) != 0, Ordering::SeqCst);
        // 【v224】权限自查：不是管理员时，高完整性级别的前台程序按键进不了钩子，
        // 「桌面能打、游戏里打不了」的根因往往就是这个。结论写进日志备查。
        let elevated = is_elevated();
        if ENABLED.load(Ordering::SeqCst) && !elevated {
            log::warn!(
                "[GameIME] NOT ELEVATED: 高权限/带反作弊的游戏里将无法接管按键（请用计划任务 DadaIME Engine 启动）"
            );
        }
        if ENABLED.load(Ordering::SeqCst) {
            match SetWindowsHookExW(WINDOWS_HOOK_ID(13), Some(ll_key_proc), hinst, 0) {
                Ok(h) => {
                    hook = Some(h);
                    log::info!(
                        "[GameIME] WH_KEYBOARD_LL installed, elevated={elevated}, procs={:?}",
                        game_procs()
                    );
                }
                Err(e) => log::error!("[GameIME] SetWindowsHookEx FAILED: {e:?}"),
            }
            // 鼠标低级钩子：鼠标点击聊天框（I-beam 光标）时布防（见 ll_mouse_proc）
            match SetWindowsHookExW(WINDOWS_HOOK_ID(14), Some(ll_mouse_proc), hinst, 0) {
                Ok(h) => {
                    mouse_hook = Some(h);
                    log::info!("[GameIME] WH_MOUSE_LL installed");
                }
                Err(e) => log::error!("[GameIME] WH_MOUSE_LL SetWindowsHookEx FAILED: {e:?}"),
            }
        } else {
            log::info!("[GameIME] GameMode=0, 钩子未安装");
        }

        let mut last_cfg_check = now_ms();
        let mut msg = MSG::default();
        loop {
            let r = GetMessageW(&mut msg, HWND(std::ptr::null_mut()), 0, 0);
            if r.0 <= 0 {
                break;
            }
            let _ = TranslateMessage(&msg);
            let _ = DispatchMessageW(&msg);

            // 定时器消息在 GameUi 的 wnd_proc 里只负责唤醒；配置检查放这里，
            // 避免在 wnd_proc 里装/卸钩子（同线程允许，但集中一处更好排查）
            if msg.message == WM_TIMER && msg.hwnd == ui.hwnd && msg.wParam.0 != ANIM_TIMER {
                // 【v343】残留候选窗治理（用户截图：切回游戏/桌面后，两排候选还压在
                // 画面上，不点不消失）。这个窗是 WS_EX_TOPMOST + 不激活的，一旦亮着
                // 就永远是最上层，唯一的收拾机会就在这里（1.5s 一跳的定时器）：
                //   · 闸门已经关了（Esc/回车/空闲/GameMode 关了）——没人会再管它；
                //   · 或者前台已经不是开闸时锁定的那款游戏（Alt-Tab 走了）。
                // 只在**窗口真的可见**时才付这几次系统调用的钱，平时零成本。
                if IsWindowVisible(ui.hwnd).as_bool() {
                    let gate_on = GATE.load(Ordering::SeqCst);
                    let engaged = GATE_PROC
                        .lock()
                        .map(|g| g.clone())
                        .unwrap_or(None);
                    let fg_same = match (&engaged, foreground_proc()) {
                        (Some(g), Some((_, name))) => *g == name,
                        _ => false,
                    };
                    if !gate_on || !fg_same {
                        ui.hide();
                        log::info!(
                            "[GameIME] v343 cand hidden (gate_on={gate_on} same_proc={fg_same})"
                        );
                    }
                }
                if now_ms().saturating_sub(last_cfg_check) >= TIMER_MS {
                    last_cfg_check = now_ms();
                    // 提示逻辑已按用户要求整体移除；定时器只做配置检查
                    let now_on = reg_dword("GameMode").unwrap_or(0) != 0;
                    if now_on != ENABLED.load(Ordering::SeqCst) {
                        ENABLED.store(now_on, Ordering::SeqCst);
                        if now_on {
                            if hook.is_none() {
                                if let Ok(h) = SetWindowsHookExW(
                                    WINDOWS_HOOK_ID(13),
                                    Some(ll_key_proc),
                                    hinst,
                                    0,
                                ) {
                                    hook = Some(h);
                                    log::info!("[GameIME] 钩子已安装（GameMode 开启）");
                                }
                            }
                            if mouse_hook.is_none() {
                                if let Ok(h) = SetWindowsHookExW(
                                    WINDOWS_HOOK_ID(14),
                                    Some(ll_mouse_proc),
                                    hinst,
                                    0,
                                ) {
                                    mouse_hook = Some(h);
                                    log::info!("[GameIME] WH_MOUSE_LL 已安装（GameMode 开启）");
                                }
                            }
                        } else if !now_on {
                            if let Some(h) = hook.take() {
                                let _ = UnhookWindowsHookEx(h);
                            }
                            if let Some(h) = mouse_hook.take() {
                                let _ = UnhookWindowsHookEx(h);
                            }
                            GATE.store(false, Ordering::SeqCst);
                            ARM_MS.store(0, Ordering::SeqCst);
                            ARMED_BY_CLICK.store(false, Ordering::SeqCst);
                            RESUME_MS.store(0, Ordering::SeqCst);
                            ui.hide();
                            log::info!("[GameIME] 钩子已卸载（GameMode 关闭）");
                        }
                    }
                }
                continue;
            }
            if msg.message == WM_DRAIN_KEYS {
                // 【v224】开闸首帧：强制中文 + 清掉桌面残留组词。
                // 会话是桌面共用 sid=0，桌面上打了一半的拼音 / 英文模式会原封不动
                // 带进游戏，第一次输入就变成乱码或被直接放行。
                if GATE_INIT_PENDING.swap(false, Ordering::SeqCst) {
                    stage(2);
                    let _ = handler(TsfRequest::SetAsciiMode { sid: 0, ascii: false });
                    let _ = handler(TsfRequest::Reset { sid: 0 });
                    ENGINE_ASCII.store(false, Ordering::SeqCst);
                    COMPOSING.store(false, Ordering::SeqCst);
                    if let Ok(mut p) = INLINE_PREEDIT.lock() {
                        p.clear();
                    }
                    nav_clear();
                    stage_done();
                    log::info!("[GameIME] gate init: ascii=false, composition cleared");
                }
                let keys: Vec<u32> = KEY_Q
                    .lock()
                    .map(|mut q| q.drain(..).collect())
                    .unwrap_or_default();
                for vk in keys {
                    // 单个按键处理失败不能拖死整条通道（panic 会走到这里）
                    if catch_unwind(AssertUnwindSafe(|| handle_key(vk, &mut handler, &mut ui)))
                        .is_err()
                    {
                        log::error!("[GameIME] handle_key panicked, vk={vk} dropped");
                        COMPOSING.store(false, Ordering::SeqCst);
                        let _ = handler(TsfRequest::Reset { sid: 0 });
                    }
                }
            }
        }
        if let Some(h) = hook.take() {
            let _ = UnhookWindowsHookEx(h);
        }
        if let Some(h) = mouse_hook.take() {
            let _ = UnhookWindowsHookEx(h);
        }
    });
}

// ---------------------------------------------------------------- 内联拼音（拼音显示在游戏输入框）

/// 把游戏输入框里的拼音同步到引擎 preedit：只退格删掉变化的后缀，再补打新增的字符
/// （逐字符算公共前缀，避免整段删了重打导致闪烁/丢字）。
fn sync_inline(cur: &mut String, desired: &str) {
    if cur == desired {
        return;
    }
    let old: Vec<char> = cur.chars().collect();
    let new: Vec<char> = desired.chars().collect();
    let mut common = 0;
    while common < old.len() && common < new.len() && old[common] == new[common] {
        common += 1;
    }
    let del = old.len() - common;
    for _ in 0..del {
        send_vk(0x08); // Backspace
    }
    if common < new.len() {
        let ins: String = new[common..].iter().collect();
        send_unicode(&ins);
    }
    *cur = desired.to_string();
}

/// 处理一次引擎响应：先完成“提交”（必要时撤销内联拼音再上屏提交文本），
/// 再同步新的内联拼音（resp.preedit）。`resp.preedit` 为空 → 输入框里的拼音被删干净。
fn apply_inline(commit_text: &str, new_preedit: &str) {
    let mut cur = INLINE_PREEDIT
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default();
    if !commit_text.is_empty() {
        if !cur.is_empty() && cur == commit_text {
            // 回车吐原文 / 常用语字面：输入框里已经就是这串字，直接认领，不再退格重打
            cur.clear();
        } else {
            let n = cur.chars().count();
            for _ in 0..n {
                send_vk(0x08);
            }
            cur.clear();
            send_unicode(commit_text);
        }
    }
    sync_inline(&mut cur, new_preedit);
    if let Ok(mut g) = INLINE_PREEDIT.lock() {
        *g = cur;
    }
}

/// 关闸（Enter 发送 / Esc 关闭聊天框之后）：清空内联拼音状态，并留下“软恢复”
/// —— 聊天框若还开着，用户直接接着打字时由光标可见性判定自动重新进入输入态。
fn close_gate_with_resume() {
    ui_close_gate_cleanup();
    RESUME_MS.store(now_ms().max(1), Ordering::SeqCst);
}

fn ui_close_gate_cleanup() {
    GATE.store(false, Ordering::SeqCst);
    ARM_MS.store(0, Ordering::SeqCst);
    ARMED_BY_CLICK.store(false, Ordering::SeqCst);
    COMPOSING.store(false, Ordering::SeqCst);
    if let Ok(mut p) = INLINE_PREEDIT.lock() {
        p.clear();
    }
    nav_clear();
    if let Ok(mut g) = GATE_PROC.lock() {
        *g = None;
    }
}

fn handle_key<F>(vkey: u32, handler: &mut F, ui: &mut GameUi)
where
    F: FnMut(TsfRequest) -> TsfResponse,
{
    let shift = shift_down();
    let ctrl = ctrl_down();
    let alt = alt_down();
    let was_composing = COMPOSING.load(Ordering::SeqCst);
    // 【v392】先走游戏端本地候选层（页内翻页/高亮/数字与空格选词），没接管才走引擎 KeyDown
    let mut from_local = false;
    let resp = match local_candidate_key(vkey, shift, ctrl, alt, handler) {
        LocalCand::Repainted => {
            stage(5);
            nav_show(ui);
            stage_done();
            if let Ok(n) = CAND_NAV.lock() {
                log::info!(
                    "[GameIME] cand view expanded={} row={} col={} chunk={} assoc={}",
                    n.expanded,
                    n.row,
                    n.col,
                    n.words.len(),
                    n.assoc
                );
            }
            return;
        }
        LocalCand::FromEngine(r) => {
            from_local = true;
            r
        }
        LocalCand::None => {
            let ch = vkey_to_char(vkey, shift);
            stage(3);
            let r = handler(TsfRequest::KeyDown {
                sid: 0,
                vkey,
                ch,
                ctrl,
                shift,
                alt,
            });
            stage_done();
            r
        }
    };
    ENGINE_ASCII.store(resp.ascii_mode, Ordering::SeqCst);
    COMPOSING.store(resp.composing, Ordering::SeqCst);
    stage(4);
    apply_inline(&resp.commit_text, &resp.preedit);
    stage_done();
    if !from_local {
        nav_adopt(&resp);
    }
    stage(5);
    nav_show(ui);
    stage_done();

    if vkey == VK_RETURN.0 as u32 {
        // Enter 永远透传给游戏（发送消息）。上屏文本已由 apply_inline 处理（内联拼音也先撤掉了）。
        send_vk(vkey);
        ui.hide();
        close_gate_with_resume();
        log::info!("[GameIME] gate closed by Enter (sent), key forwarded; soft-resume armed");
        return;
    }
    if vkey == VK_ESCAPE.0 as u32 {
        if was_composing && resp.commit_text.is_empty() {
            // 组词中按 Esc：只取消组词（内联拼音已由 apply_inline 删掉），聊天框和闸门保持不动
            log::info!("[GameIME] Esc cancelled composition, chat stays open");
            return;
        }
        // 非组词态 Esc：原样交给游戏关闭聊天框
        send_vk(vkey);
        ui.hide();
        close_gate_with_resume();
        log::info!("[GameIME] gate closed by Esc, key forwarded; soft-resume armed");
        return;
    }

    // 【v228】引擎没接管这个键（`handled=false`）⇒ 必须把键原样还给游戏。
    //
    // TSF 侧这个标志的语义是「本键我不处理，放行给应用」（见 dada-tsf 里
    // `if !resp.handled { ... return false }`）。可游戏通道**没有"放行"这条路**：
    // 低级钩子早就把这个键吞掉了（返回 1），键到这儿如果也不补发，就等于凭空消失。
    // 用户实测的两个症状都出自这里：
    //   · 数字键 —— 拼音缓冲为空且没有候选时引擎不接管 ⇒ 游戏里一个数字都打不出来；
    //   · 退格   —— 拼音缓冲为空时同样不接管 ⇒ 删不掉聊天框里已经上屏的字。
    // （空格、`-`、`=` 等也是同一批：只要引擎说没处理，就必须还回去。）
    //
    // 用原始 vk 而不是字符补发：shift 状态、键盘布局、游戏的 keydown 逻辑都跟
    // 用户亲手按的那一下完全一致；注入键带 DADA_INJECT_TAG，钩子会认出来并放行，
    // 不会自己吞自己造成死循环。
    if !from_local && !resp.handled && resp.commit_text.is_empty() {
        if !PASSTHROUGH_LOGGED.swap(true, Ordering::SeqCst) {
            log::info!(
                "[GameIME] passthrough active: engine left vk=0x{vkey:02X} to the app, replaying it to the game"
            );
        } else {
            log::debug!("[GameIME] engine passed key through, replay vk=0x{vkey:02X}");
        }
        send_vk(vkey);
    }
}

/// vkey → 字符（与 `predecide` 的接管集合一致）
fn vkey_to_char(vkey: u32, shift: bool) -> char {
    if (0x41..=0x5A).contains(&vkey) {
        let c = (b'a' + (vkey - 0x41) as u8) as char;
        return if shift { c.to_ascii_uppercase() } else { c };
    }
    const TABLE: &[(u32, char, char)] = &[
        (0x20, ' ', ' '),
        (0xBE, '.', '>'),
        (0xBC, ',', '<'),
        (0xBA, ';', ':'),
        (0xDE, '\'', '"'),
        (0xDB, '[', '{'),
        (0xDD, ']', '}'),
        (0xDC, '\\', '|'),
        (0xBF, '/', '?'),
        (0xBD, '-', '_'),
        (0xBB, '=', '+'),
    ];
    for (vk, plain, shifted) in TABLE {
        if *vk == vkey {
            return if shift { *shifted } else { *plain };
        }
    }
    if (0x30..=0x39).contains(&vkey) {
        return if shift {
            match vkey {
                0x31 => '!',
                0x32 => '@',
                0x33 => '#',
                0x34 => '$',
                0x35 => '%',
                0x36 => '^',
                0x37 => '&',
                0x38 => '*',
                0x39 => '(',
                _ => ')',
            }
        } else {
            (b'0' + (vkey - 0x30) as u8) as char
        };
    }
    '\0'
}

/// 前台窗口的焦点 HWND（优先 GUI 焦点子窗口；取不到退回前台顶层窗口）
fn foreground_focus_hwnd() -> HWND {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return fg;
        }
        let tid = GetWindowThreadProcessId(fg, None);
        let mut gti = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if GetGUIThreadInfo(tid, &mut gti).is_ok() && !gti.hwndFocus.0.is_null() {
            gti.hwndFocus
        } else {
            fg
        }
    }
}

/// SendInput 被 UIPI / 反作弊挡住时的兜底：把 UTF-16 字符以 WM_CHAR 直接投递到
/// 前台焦点窗口。UE Slate、Unity InputField、Godot 的文本输入最终都落到 WM_CHAR，
/// 所以这条兜底对三类主流引擎都有效，且不走系统输入注入。
fn post_unicode_chars(units: &[u16]) -> usize {
    unsafe {
        let target = foreground_focus_hwnd();
        if target.0.is_null() {
            return 0;
        }
        let mut ok = 0usize;
        for &u in units {
            if PostMessageW(target, WM_CHAR, WPARAM(u as usize), LPARAM(1)).is_ok() {
                ok += 1;
            }
        }
        ok
    }
}

/// 以 Unicode 按键注入整段文本（不依赖键盘布局，中文/emoji 均可）
fn send_unicode(text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    if units.is_empty() {
        return;
    }
    let mut inputs: Vec<INPUT> = Vec::with_capacity(units.len() * 2);
    for &u in &units {
        for up in [false, true] {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: u,
                        dwFlags: KEYBD_EVENT_FLAGS(
                            KEYEVENTF_UNICODE.0 | if up { KEYEVENTF_KEYUP.0 } else { 0 },
                        ),
                        time: 0,
                        dwExtraInfo: DADA_INJECT_TAG,
                    },
                },
            });
        }
    }
    unsafe {
        let n = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
        // 【v224】SendInput 被 UIPI / 反作弊挡住时返回 0，上屏就"没反应"。
        // 旧实现丢返回值 ⇒ 用户说"候选出来了但字打不进去"，日志里啥也没有。
        if n != inputs.len() as u32 {
            // 【v390】兜底：反作弊（EAC）可能屏蔽 SendInput 注入，但 WM_CHAR 走的是
            // 窗口消息队列；UE / Unity / Godot 的文本框最终都从 WM_CHAR 收字符。
            let posted = post_unicode_chars(&units);
            log::error!(
                "[GameIME] SendInput(unicode) blocked: sent={n}/{} chars={} -> WM_CHAR fallback posted={posted}",
                inputs.len(),
                text.chars().count()
            );
        }
    }
}

fn send_vk(vk: u32) {
    let mut inputs: Vec<INPUT> = Vec::with_capacity(2);
    for up in [false, true] {
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(vk as u16),
                    wScan: 0,
                    dwFlags: KEYBD_EVENT_FLAGS(if up { KEYEVENTF_KEYUP.0 } else { 0 }),
                    time: 0,
                    dwExtraInfo: DADA_INJECT_TAG,
                },
            },
        });
    }
    unsafe {
        let n = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
        if n != inputs.len() as u32 {
            // 兜底：直接向焦点窗口投递 keydown/keyup
            let target = foreground_focus_hwnd();
            if !target.0.is_null() {
                let _ = PostMessageW(target, WM_KEYDOWN, WPARAM(vk as usize), LPARAM(0));
                let _ = PostMessageW(target, WM_KEYUP, WPARAM(vk as usize), LPARAM(0));
            }
            log::warn!("[GameIME] SendInput(vk=0x{vk:02X}) blocked: sent={n}/{} -> posted key msgs", inputs.len());
        }
    }
}

// ---------------------------------------------------------------- 候选窗

/// 游戏候选窗：置顶、不激活、点击穿透，画在前台窗口底部居中。
///
/// 【为何不复用 dada-tsf 的候选窗】那是 cdylib crate，ime-core 不能反向依赖它
/// （会成环）；游戏里只需要「组字串 + 一行候选」，200 行 GDI 足够。
struct GameUi {
    hwnd: HWND,
    state: std::sync::Arc<Mutex<UiState>>,
}

#[derive(Clone, Default)]
struct UiState {
    candidates: Vec<String>,
    comments: Vec<String>,
    highlight: usize,
    /// 是否 5 行网格展开态
    expanded: bool,
    /// 展开态每行列数（page_size）
    cols: usize,
}

const UI_CLASS: &str = "DadaGameCandWnd";
/// 流光/星点背景动画的刷新定时器（仅可见且 BgStyle=2/3 时运行）
const ANIM_TIMER: usize = 0x9A12;

impl GameUi {
    fn new() -> Self {
        let state = std::sync::Arc::new(Mutex::new(UiState::default()));
        let state2 = state.clone();
        let hwnd = unsafe {
            let hinst = HINSTANCE(GetModuleHandleW(None).unwrap_or_default().0);
            let cls: Vec<u16> = UI_CLASS.encode_utf16().chain(std::iter::once(0)).collect();
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| {
                let wc = WNDCLASSEXW {
                    cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                    lpfnWndProc: Some(ui_proc),
                    hInstance: hinst,
                    lpszClassName: PCWSTR(cls.as_ptr()),
                    ..Default::default()
                };
                let _ = RegisterClassExW(&wc);
            });
            let h = CreateWindowExW(
                // WS_EX_LAYERED：与 TSF 候选窗一样支持 GlassAlpha 整窗透明度
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED,
                PCWSTR(cls.as_ptr()),
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                10,
                10,
                HWND(std::ptr::null_mut()),
                HMENU(std::ptr::null_mut()),
                hinst,
                Some(Box::into_raw(Box::new(state2)) as *const _),
            )
            .unwrap_or_default();
            if !h.is_invalid() {
                // Win11 圆角，与 TSF 候选窗一致
                crate::game_theme::apply_round_corners(h);
            }
            h
        };
        Self { hwnd, state }
    }

    fn hide(&self) {
        unsafe {
            if !self.hwnd.is_invalid() {
                let _ = KillTimer(self.hwnd, ANIM_TIMER);
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }

    /// 【v393】显示候选：`visible` 为本次要画的候选（普通态前 N 个 / 展开态整个 5 行块），
/// `hl` 为可见列表内高亮下标，`expanded/cols` 决定单行还是 5 行网格。
    /// 组字串（拼音）已内联在游戏输入框里，候选窗只负责候选；空列表就藏窗。
    fn show(&self, visible: &[String], comments: &[String], hl: usize, expanded: bool, cols: usize) {
        if visible.is_empty() {
            self.hide();
            return;
        }
        if let Ok(mut s) = self.state.lock() {
            s.candidates = visible.to_vec();
            s.comments = comments.to_vec();
            s.comments.resize(visible.len(), String::new());
            s.highlight = hl.min(visible.len().saturating_sub(1));
            s.expanded = expanded;
            s.cols = cols.clamp(3, 9);
        }
        if self.hwnd.is_invalid() {
            return;
        }
        unsafe {
            let t = crate::game_theme::Tokens::load();
            self.place(&t);
            let _ = InvalidateRect(self.hwnd, None, true);
            // 与 TSF 候选窗一样：毛玻璃样式用 GlassAlpha 控制整窗不透明度，其它样式不透明
            let alpha = if t.bg_style == 1 { t.glass_alpha } else { 255 };
            let _ = SetLayeredWindowAttributes(self.hwnd, COLORREF(0), alpha, LWA_ALPHA);
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            if t.bg_style == 2 || t.bg_style == 3 {
                let _ = SetTimer(self.hwnd, ANIM_TIMER, 60, None);
            } else {
                let _ = KillTimer(self.hwnd, ANIM_TIMER);
            }
        }
    }

    /// 位置：前台窗口客户区底部居中（聊天框一般在那附近），并抬回屏内
    unsafe fn place(&self, t: &crate::game_theme::Tokens) {
        let st = self.state.lock().map(|s| s.clone()).unwrap_or_default();
        let (w, h) = measure(&st, t);
        let mut rc = RECT::default();
        let fg = GetForegroundWindow();
        if !fg.is_invalid() && GetClientRect(fg, &mut rc).is_ok() {
            let mut tl = POINT {
                x: (rc.right - rc.left) / 2,
                y: rc.bottom,
            };
            let _ = ClientToScreen(fg, &mut tl);
            let (x, y) = crate::game_theme::clamp_to_workarea(tl.x - w / 2, tl.y - h - 120, w, h, 8);
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                x,
                y,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            return;
        }
        let _ = SetWindowPos(
            self.hwnd,
            HWND_TOPMOST,
            400,
            600,
            w,
            h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
}

unsafe extern "system" fn ui_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // 【v224】窗口过程同样不能放 panic 出去（GDI 路径 + 裸指针，AV/panic 都会
    // 变成 `0xc000041d` 把整个引擎干掉）。真出事就画白/吞掉这条消息，进程活着。
    match catch_unwind(AssertUnwindSafe(|| ui_proc_inner(hwnd, msg, wparam, lparam))) {
        Ok(r) => r,
        Err(_) => {
            log::error!("[GameIME] ui_proc panicked, msg=0x{msg:X}");
            LRESULT(0)
        }
    }
}

unsafe fn ui_proc_inner(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = lparam.0 as *const CREATESTRUCTW;
        let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, (*cs).lpCreateParams as isize);
        return LRESULT(1);
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const std::sync::Arc<Mutex<UiState>>;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    match msg {
        WM_PAINT => {
            stage(6);
            let st = (*ptr).lock().map(|s| s.clone()).unwrap_or_default();
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut full = RECT::default();
            let _ = GetClientRect(hwnd, &mut full);
            paint(hdc, &full, &st);
            let _ = EndPaint(hwnd, &ps);
            stage_done();
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_TIMER => {
            if wparam.0 == ANIM_TIMER {
                // 流光/星点背景：60ms 重绘一帧
                let _ = InvalidateRect(hwnd, None, false);
                return LRESULT(0);
            }
            // 其余定时器回传给主循环做配置检查（见 spawn 里的 WM_TIMER 分支）
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_DESTROY => {
            drop(Box::from_raw(ptr as *mut std::sync::Arc<Mutex<UiState>>));
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// 候选标签：与 `dada-tsf/src/cand_window.rs::item_label` 一致
/// （列号循环 1..9；译文候选显示成 `N.译:xxx`）
fn item_label(word: &str, comment: &str, col_idx: usize) -> String {
    let n = (col_idx % 9) + 1;
    if comment == "译" {
        format!("{n}.译:{word}")
    } else {
        format!("{n}.{word}")
    }
}

/// 展开态 5 行网格列几何：与 `cand_window::make_layout` 的 expanded 分支一致
/// （每列宽取该列最宽标签、最小 24；列间距 12）。返回 (每列左边界, 内容总宽)。
unsafe fn grid_geometry(hdc: HDC, st: &UiState, cols: usize, rows: usize) -> (Vec<i32>, i32) {
    let mut col_w = vec![0i32; cols];
    for i in 0..st.candidates.len().min(cols * rows) {
        let col = i % cols;
        let comment = st.comments.get(i).map(|s| s.as_str()).unwrap_or("");
        let label = item_label(&st.candidates[i], comment, col);
        let w = crate::game_theme::text_width(hdc, &label);
        if w > col_w[col] {
            col_w[col] = w;
        }
    }
    for w in col_w.iter_mut() {
        *w = (*w).max(24);
    }
    let mut col_x = Vec::with_capacity(cols);
    let mut x = 0i32;
    for ci in 0..cols {
        if ci > 0 {
            x += 12;
        }
        col_x.push(x);
        x += col_w[ci];
    }
    (col_x, x)
}

/// 按当前候选（单行前 N 个 / 展开 5 行网格）与主题字号算候选窗尺寸；
/// 边距、间距、列宽算法与 `dada-tsf/src/cand_window.rs::make_layout` 一致。
unsafe fn measure(st: &UiState, t: &crate::game_theme::Tokens) -> (i32, i32) {
    let hdc = CreateCompatibleDC(None);
    if hdc.0.is_null() {
        return (180, 40);
    }
    let font = t.make_font(400);
    let old = SelectObject(hdc, HGDIOBJ(font.0));
    let lh = crate::game_theme::line_h(hdc, t.font_px);
    let (pad_x, pad_y) = (12i32, 7i32);
    let cols = st.cols.clamp(3, 9).max(1);
    let n = st.candidates.len();
    let (w, h) = if st.expanded {
        let rows = ((n + cols - 1) / cols).clamp(1, 5);
        let (_, content_w) = grid_geometry(hdc, st, cols, rows);
        (
            pad_x * 2 + content_w.max(80),
            pad_y * 2 + lh * rows as i32,
        )
    } else {
        let mut content_w = 0i32;
        for i in 0..n.min(cols) {
            let comment = st.comments.get(i).map(|s| s.as_str()).unwrap_or("");
            let label = item_label(&st.candidates[i], comment, i);
            if i > 0 {
                content_w += 12;
            }
            content_w += crate::game_theme::text_width(hdc, &label);
        }
        (pad_x * 2 + content_w.max(80), pad_y * 2 + lh)
    };
    let _ = SelectObject(hdc, old);
    let _ = DeleteObject(HGDIOBJ(font.0));
    let _ = DeleteDC(hdc);
    (w, h)
}

/// 画候选窗：与 `dada-tsf/src/cand_window.rs::paint` 同一套视觉语言与布局 ——
/// `game_theme::paint_surface` 画主题背景 + 描边；普通态单行候选，展开态 5 行 × page_size 网格
/// （每行重复 1..N 序号，数键选“当前行”的第 N 个），高亮用圆角胶囊 pill。
/// 组字串（拼音）已内联显示在游戏输入框里，这里不再画拼音行。
unsafe fn paint(hdc: HDC, rc: &RECT, st: &UiState) {
    let t = crate::game_theme::Tokens::load();
    stage(61);
    crate::game_theme::paint_surface(hdc, rc, &t);
    let font = t.make_font(400);
    if font.is_invalid() {
        return;
    }
    let old = SelectObject(hdc, HGDIOBJ(font.0));
    let _ = SetBkMode(hdc, TRANSPARENT);
    let mut tm = TEXTMETRICW::default();
    let th = if GetTextMetricsW(hdc, &mut tm).as_bool() { tm.tmHeight } else { t.font_px };
    let lh = th + 6;
    let (pad_x, pad_y) = (12i32, 7i32);
    let cols = st.cols.clamp(3, 9).max(1);
    let n = st.candidates.len();

    if st.expanded {
        let rows = ((n + cols - 1) / cols).clamp(1, 5);
        let (col_x, _) = grid_geometry(hdc, st, cols, rows);
        let max_n = cols * 5;
        stage(62);
        for row in 0..rows {
            let row_y = rc.top + pad_y + row as i32 * lh;
            for col in 0..cols {
                let i = row * cols + col;
                if i >= max_n || i >= n {
                    break;
                }
                let comment = st.comments.get(i).map(|s| s.as_str()).unwrap_or("");
                let label = item_label(&st.candidates[i], comment, col);
                let tw = crate::game_theme::text_width(hdc, &label);
                let x = rc.left + pad_x + col_x.get(col).copied().unwrap_or(0);
                let y = row_y + ((lh - th) / 2).max(0);
                let hl = i == st.highlight;
                if hl {
                    stage(63);
                    crate::game_theme::pill(hdc, x - 4, row_y + 2, x + tw + 10, row_y + lh - 2, 8, t.hl_bg);
                }
                stage(64);
                let wide: Vec<u16> = label.encode_utf16().collect();
                let _ = SetTextColor(hdc, COLORREF(if hl { t.hl_fg } else { t.fg }));
                let _ = TextOutW(hdc, x, y, &wide);
            }
        }
    } else {
        let row_y = rc.top + pad_y;
        let y = row_y + ((lh - th) / 2).max(0);
        stage(62);
        let mut x = rc.left + pad_x;
        for i in 0..n.min(cols) {
            let comment = st.comments.get(i).map(|s| s.as_str()).unwrap_or("");
            let label = item_label(&st.candidates[i], comment, i);
            let tw = crate::game_theme::text_width(hdc, &label);
            if x + tw > rc.right - pad_x {
                break;
            }
            let hl = i == st.highlight;
            if hl {
                stage(63);
                crate::game_theme::pill(hdc, x - 5, row_y + 1, x + tw + 8, row_y + lh - 1, 10, t.hl_bg);
            }
            stage(64);
            let wide: Vec<u16> = label.encode_utf16().collect();
            let _ = SetTextColor(hdc, COLORREF(if hl { t.hl_fg } else { t.fg }));
            let _ = TextOutW(hdc, x, y, &wide);
            x += tw + 12;
        }
    }
    let _ = SelectObject(hdc, old);
    let _ = DeleteObject(HGDIOBJ(font.0));
}
