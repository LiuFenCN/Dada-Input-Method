//! 手写悬浮小窗（v387，运行在单例 UI 进程 `dada_ui.exe`）。
//!
//! 历史：v383 起手写窗住在加载了 `dada_tsf.dll` 的各个宿主进程里，热键靠每进程
//! 一份低级键盘钩子。v386（#41）统一搬到单例 UI 进程：
//!   · 热键 `Ctrl+Alt+H` 由 dada_ui.exe 用 `RegisterHotKey` 注册（全局唯一）；
//!   · 窗口也由 dada_ui.exe 创建（WS_EX_NOACTIVATE 不抢焦点）；
//!   · 点候选上屏时：先通过 WM_COPYDATA 交给「当前前台宿主进程」的 TSF 消息窗
//!     （走原有 commit_text，composition 替换/选区兜底不变）；找不到宿主再退回
//!     SendInput(KEYEVENTF_UNICODE) 直接注入字符。
//!
//! v387 手写板交互重做：
//!   · 圆角卡片窗口 + 自绘标题栏（可拖动、缩小为标题条 / 展开、关闭）；
//!   · 一笔一笔写：每笔抬起后识别的是「累计笔迹」，停顿不会清空已有笔画；
//!   · 撤销 / 前进（重做）/ 清空重写按钮；右键仍是清空；
//!   · 选择候选后只清空笔迹，不关闭面板，可以直接写下一个字。

use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::decoder::hw_ascii::HwAscii;
use crate::decoder::hw_nn::HwNet;
use crate::ui_protocol::{COPYDATA_COMMIT_MAGIC, HOST_MSG_WINDOW_CLASS, HW_WINDOW_CLASS};

// ---- 几何（逻辑像素，按显示器 DPI 统一缩放） ----
const PAD: i32 = 12;
const TITLE_H: i32 = 36;
const ROUND_R: i32 = 16;
const CANVAS_W: i32 = 300;
const CANVAS_H: i32 = 300;
const CANVAS_Y: i32 = TITLE_H + 8;
const TOOL_H: i32 = 34;
const TOOL_Y: i32 = CANVAS_Y + CANVAS_H + 8;
const BAR_H: i32 = 40;
const BAR_Y: i32 = TOOL_Y + TOOL_H + 8;
const WIN_W: i32 = CANVAS_W + PAD * 2;
const WIN_H: i32 = BAR_Y + BAR_H + PAD;

/// 候选条格数（与 `hw_net.recognize(.., N)` 一致）
const SLOTS: usize = 8;

// ---- 颜色（COLORREF = 0x00BBGGRR，注意是 BGR） ----
const C_CARD: COLORREF = COLORREF(0x00FAF8F6); // 近白卡片
const C_CANVAS: COLORREF = COLORREF(0x00FFFFFF);
const C_BORDER: COLORREF = COLORREF(0x00E2DED8);
const C_DIVIDER: COLORREF = COLORREF(0x00E5EAED);
const C_INK: COLORREF = COLORREF(0x00303030);
const C_INK_2: COLORREF = COLORREF(0x00444444);
const C_TITLE: COLORREF = COLORREF(0x003A3A3A);
const C_ICON: COLORREF = COLORREF(0x005F5F5F);
const C_HOVER: COLORREF = COLORREF(0x00E7ECF0);
const C_ACCENT: COLORREF = COLORREF(0x00F66C2B); // RGB(#2B6CF6)
const C_HINT: COLORREF = COLORREF(0x00907A6E);
const C_ERR: COLORREF = COLORREF(0x002B39C0); // RGB(#C0392B)
const C_TOOL_BG: COLORREF = COLORREF(0x00FFFFFF);
const C_TOOL_DIS: COLORREF = COLORREF(0x00ECF1F4);
const C_TOOL_DIS_BD: COLORREF = COLORREF(0x00E2E8EC);
const C_DISABLED_TXT: COLORREF = COLORREF(0x00ACB4B9);
const C_TOOL_HOVER: COLORREF = COLORREF(0x00FFF2EA); // RGB(#EAF2FF)
const C_TOOL_HOVER_BD: COLORREF = COLORREF(0x00FFD4BB); // RGB(#BBD4FF)

const BTN_NONE: u32 = 0;
const BTN_COLLAPSE: u32 = 1;
const BTN_CLOSE: u32 = 2;
const BTN_UNDO: u32 = 3;
const BTN_REDO: u32 = 4;
const BTN_CLEAR: u32 = 5;

static HW_HWND: AtomicIsize = AtomicIsize::new(0);
/// 是否有一个窗口线程正在建窗（模型首载 100~300ms，这期间窗口类还没注册、
/// `FindWindowW` 也找不到 —— 连按两次会各建一个窗叠在一起）。
static CREATING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const WM_HW_SHOW: u32 = WM_APP + 21;
const WM_MOUSELEAVE_MSG: u32 = 0x02A3;

/// 一个字的笔迹（客户区坐标，单位为像素，坐标原点在画板左上角）。
struct HwState {
    strokes: Vec<Vec<(f32, f32)>>,
    /// 被撤销掉、还能「前进」恢复的笔画（后进先出）。
    redo: Vec<Vec<(f32, f32)>>,
    cands: Vec<char>,
    busy: bool,
    err: String,
    /// 笔迹 / 识别请求的版本号：异步识别回来时版本不一致就丢弃旧结果。
    version: u64,
    drawing: bool,
    collapsed: bool,
    hover: u32,
    hover_tracked: bool,
    /// 标题栏拖动：(按下时鼠标屏幕 x/y, 窗口 x/y)
    drag: Option<(i32, i32, i32, i32)>,
}

impl Default for HwState {
    fn default() -> Self {
        Self {
            strokes: Vec::new(),
            redo: Vec::new(),
            cands: Vec::new(),
            busy: false,
            err: String::new(),
            version: 0,
            drawing: false,
            collapsed: false,
            hover: BTN_NONE,
            hover_tracked: false,
            drag: None,
        }
    }
}

impl HwState {
    fn reset_ink(&mut self) {
        self.strokes.clear();
        self.redo.clear();
        self.cands.clear();
        self.err.clear();
        self.busy = false;
        self.drawing = false;
        self.version = self.version.wrapping_add(1);
    }

    fn can_undo(&self) -> bool {
        !self.strokes.is_empty()
    }
    fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    fn can_clear(&self) -> bool {
        !self.strokes.is_empty() || !self.redo.is_empty() || !self.cands.is_empty()
    }
}

type Shared = Arc<Mutex<HwState>>;

// ---- 路径 / 日志 ----

/// dada_ui.exe 所在目录（安装目录）。测试/开发时回退到仓库目录。
fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// 日志写到 `<安装目录>/data/dada_ui.log`（安装目录只读时退回临时目录）。
pub fn dlog(msg: &str) {
    use std::io::Write;
    let line = format!("[{}] {}\n", chrono_like_now(), msg);
    for dir in [exe_dir().join("data"), std::env::temp_dir()] {
        let p = dir.join("dada_ui.log");
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&p)
        {
            let _ = f.write_all(line.as_bytes());
            return;
        }
    }
}

fn chrono_like_now() -> String {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    format!("{}.{:03}", d.as_secs(), d.subsec_millis())
}

/// 模型目录探测顺序：环境变量 → exe 同级 `models/` → exe 上级 `models/` → 开发机仓库。
fn model_dir() -> Option<PathBuf> {
    let mut cands: Vec<PathBuf> = Vec::new();
    if let Ok(p) = std::env::var("DADA_MODELS_DIR") {
        if !p.trim().is_empty() {
            cands.push(PathBuf::from(p));
        }
    }
    cands.push(exe_dir().join("models"));
    if let Some(parent) = exe_dir().parent() {
        cands.push(parent.join("models"));
    }
    cands.push(PathBuf::from(r"F:\work\vswin\dadashurufa\models"));
    cands
        .into_iter()
        .find(|d| d.join("hw_mbv2_int8.bin").is_file())
}

/// 全局唯一网络实例（4.4 MB，首次识别时加载，之后复用）。
fn net() -> Option<&'static HwNet> {
    static NET: OnceLock<Option<HwNet>> = OnceLock::new();
    NET.get_or_init(|| {
        let dir = match model_dir() {
            Some(d) => d,
            None => {
                dlog("hw: 找不到 models 目录（看 DADA_MODELS_DIR / exe_dir/models）");
                return None;
            }
        };
        let read = |p: PathBuf| {
            std::fs::read_to_string(&p).ok().or_else(|| {
                dlog(&format!("hw: 读不到 {}", p.display()));
                None
            })
        };
        let json = read(dir.join("hw_mbv2_int8.json"))?;
        let blob = std::fs::read(dir.join("hw_mbv2_int8.bin")).ok().or_else(|| {
            dlog("hw: 读不到 hw_mbv2_int8.bin");
            None
        })?;
        let cs = read(dir.join("handwritten-ncnn").join("charset.json"))
            .or_else(|| read(dir.join("charset.json")))?;
        match HwNet::new(&json, blob, &cs) {
            Some(n) => {
                dlog(&format!(
                    "hw: 模型就绪 {} 类（{}）",
                    n.num_classes(),
                    dir.display()
                ));
                Some(n)
            }
            None => {
                dlog("hw: HwNet::new 失败（模型/字集不匹配？）");
                None
            }
        }
    })
    .as_ref()
}

// ---- 对外入口 ----

/// 自测入口：直接把一组笔迹跑一遍识别（不走窗口/鼠标）。
pub fn recognize_for_test(strokes: &[Vec<(f32, f32)>], k: usize) -> Vec<char> {
    recognize_all(strokes, k).0
}

/// 中文 NN + 英数符号模板库的组合候选。
/// 返回 (候选字符, 错误信息)。英数高分且中文模型并不确信时，把英数候选放到前面；
/// 否则中文优先、英数候选（如 + / = / 数字）插在后面。
fn recognize_all(strokes: &[Vec<(f32, f32)>], k: usize) -> (Vec<char>, String) {
    let (cn, mut err) = match net() {
        Some(n) => (n.recognize_scored(strokes, k + 2), String::new()),
        None => (Vec::new(), "模型未加载".to_string()),
    };
    let asc: Vec<(char, f32)> = HwAscii::embedded()
        .filter(|a| !a.is_empty())
        .map(|a| a.recognize(strokes, 12))
        .unwrap_or_default();
    if asc.is_empty() {
        let out: Vec<char> = cn.iter().take(k).map(|(c, _)| *c).collect();
        return (out, err);
    }
    if !cn.is_empty() {
        err.clear();
    }
    (merge_candidates(&cn, &asc, k), err)
}

/// 把中文候选与英数/符号候选合并成 k 个，去重并按展示顺序排列。
fn merge_candidates(cn: &[(char, f32)], asc: &[(char, f32)], k: usize) -> Vec<char> {
    const ASCII_MIN: f32 = 0.70;
    const CN_VERY_LOW: f32 = -8.5;
    const CN_STRONG_LOGIT: f32 = -4.2;
    const CN_MIN_MARGIN: f32 = 1.0;
    const GAP_PROMOTE: f32 = 0.15;
    // 这些符号与常见汉字（一 / 二 / 十）笔画几乎相同，不抢中文首选位
    const NO_PROMOTE: &[char] = &['-', '_', '=', '+', '~', '—', '…', '|', '/', '\\'];
    // 括号类在最近邻里常是数字的形近误配，不放进英数优先前缀
    const NO_PREFIX: &[char] = &['[', ']', '{', '}', '(', ')', '<', '>', '【', '】', '《', '》', '（', '）'];

    let mut out: Vec<char> = Vec::with_capacity(k);
    let push = |c: char, out: &mut Vec<char>| {
        if out.len() < k && !out.contains(&c) {
            out.push(c);
        }
    };

    let top_score = asc.first().map(|x| x.1).unwrap_or(f32::MIN);
    let second_score = asc.get(1).map(|x| x.1).unwrap_or(f32::MIN);
    let gap = if second_score == f32::MIN {
        top_score
    } else {
        top_score - second_score
    };
    let cn_logit = cn.first().map(|x| x.1).unwrap_or(f32::NEG_INFINITY);
    let cn_margin = match (cn.first(), cn.get(1)) {
        (Some(a), Some(b)) => a.1 - b.1,
        (Some(_), None) => 99.0,
        _ => 0.0,
    };
    let cn_uncertain = !cn.is_empty()
        && (cn_logit < CN_VERY_LOW
            || (cn_logit < -6.5 && cn_margin >= 0.4)
            || (cn_logit < CN_STRONG_LOGIT && cn_margin >= CN_MIN_MARGIN));
    let cn_confident = !cn.is_empty() && !cn_uncertain;
    let promote = match asc.first() {
        Some(&(ch, _)) => {
            top_score >= ASCII_MIN
                && !NO_PROMOTE.contains(&ch)
                && (!cn_confident || gap >= GAP_PROMOTE)
        }
        None => false,
    };

    if promote {
        // 只把"接近首选分"的英数字符一起放到前面；低分的形近字母不要挤占中文候选
        let cutoff = (top_score - 0.13).max(0.60);
        let mut taken = 0usize;
        for &(ch, sc) in asc.iter() {
            if taken >= 3 || sc < cutoff {
                break;
            }
            if NO_PREFIX.contains(&ch) {
                continue;
            }
            push(ch, &mut out);
            taken += 1;
        }
        for &(ch, _) in cn.iter() {
            push(ch, &mut out);
        }
        for &(ch, _) in asc.iter() {
            push(ch, &mut out);
        }
    } else {
        for &(ch, _) in cn.iter() {
            push(ch, &mut out);
            break;
        }
        // 中文首选保留后，紧跟着插入高分的英数/符号（例如写 + 时给出 +）
        if top_score >= ASCII_MIN {
            let cutoff = top_score - 0.05;
            let mut taken = 0usize;
            for &(ch, sc) in asc.iter() {
                if taken >= 2 || sc < cutoff {
                    break;
                }
                push(ch, &mut out);
                taken += 1;
            }
        }
        for &(ch, _) in cn.iter() {
            push(ch, &mut out);
        }
        for &(ch, sc) in asc.iter() {
            if sc >= 0.60 {
                push(ch, &mut out);
            }
        }
        // 极端情况（中文候选极少）用英数补满
        for &(ch, _) in asc.iter() {
            push(ch, &mut out);
        }
    }
    out.truncate(k);
    out
}

/// 热键入口（dada_ui 消息循环里调用）：已开着 → 关；没开 → 起线程建窗。
pub fn toggle() {
    let h = HW_HWND.load(Ordering::SeqCst);
    if h != 0 {
        unsafe {
            let hwnd = HWND(h as *mut core::ffi::c_void);
            if IsWindow(hwnd).as_bool() {
                if IsWindowVisible(hwnd).as_bool() {
                    let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                } else {
                    let _ = PostMessageW(hwnd, WM_HW_SHOW, WPARAM(0), LPARAM(0));
                }
                return;
            }
        }
        HW_HWND.store(0, Ordering::SeqCst);
    }
    if CREATING.swap(true, Ordering::SeqCst) {
        return; // 上一个正在建窗，别再建第二个
    }
    let spawned = std::thread::Builder::new()
        .name("dada-hw-window".into())
        .spawn(|| {
            run_window();
            CREATING.store(false, Ordering::SeqCst);
        });
    if spawned.is_err() {
        CREATING.store(false, Ordering::SeqCst);
    }
}

// ---- 上屏：UI 进程 → 前台宿主 TSF ----

/// 手写候选上屏：优先交给前台宿主进程的 TSF `commit_text`；拿不到宿主就退回
/// `SendInput(KEYEVENTF_UNICODE)` 直接注入。
pub fn commit_text(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    if send_to_host(text) {
        dlog(&format!("hw: 上屏(TSF 宿主) {text}"));
        return true;
    }
    if inject_unicode(text) {
        dlog(&format!("hw: 上屏(SendInput 回退) {text}"));
        return true;
    }
    dlog("hw: 上屏失败（无宿主消息窗，SendInput 也被拒）");
    false
}

/// 向所有宿主进程的 TSF 线程消息窗发送 WM_COPYDATA（UTF-8 文字）。
/// 每个宿主 wndproc 自己判断「前台是不是我 / 我有没有焦点上下文」，只有对的那个
/// 返回成功（wndproc 返回 1），我们收到成功即停。
fn send_to_host(text: &str) -> bool {
    use windows::Win32::System::DataExchange::COPYDATASTRUCT;
    unsafe {
        let class = to_wide(HOST_MSG_WINDOW_CLASS);
        let bytes = text.as_bytes();
        let cds = COPYDATASTRUCT {
            dwData: COPYDATA_COMMIT_MAGIC,
            cbData: bytes.len() as u32,
            lpData: bytes.as_ptr() as *mut core::ffi::c_void,
        };
        let mut after = HWND::default();
        loop {
            let hwnd = match FindWindowExW(
                HWND_MESSAGE,
                after,
                PCWSTR(class.as_ptr()),
                PCWSTR::null(),
            ) {
                Ok(h) if !h.0.is_null() => h,
                _ => break,
            };
            after = hwnd;
            let mut result: usize = 0;
            let _ = SendMessageTimeoutW(
                hwnd,
                WM_COPYDATA,
                WPARAM(std::process::id() as usize),
                LPARAM(&cds as *const _ as isize),
                SMTO_ABORTIFHUNG,
                200,
                Some(&mut result),
            );
            if result != 0 {
                return true;
            }
        }
        false
    }
}

/// 回退路径：把文字按 UTF-16 码元直接注入键盘队列（不经过 IME 组字）。
fn inject_unicode(text: &str) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
        KEYEVENTF_UNICODE, VIRTUAL_KEY,
    };
    let mut inputs: Vec<INPUT> = Vec::new();
    for u in text.encode_utf16() {
        for flags in [
            KEYEVENTF_UNICODE,
            KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
        ] {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: u,
                        dwFlags: KEYBD_EVENT_FLAGS(flags.0),
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }
    }
    if inputs.is_empty() {
        return false;
    }
    let n = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    n == inputs.len() as u32
}

// ---- 窗口线程 ----

fn run_window() {
    unsafe {
        let hinst = match GetModuleHandleW(PCWSTR::null()) {
            Ok(h) => h,
            Err(_) => return,
        };
        let class = to_wide(HW_WINDOW_CLASS);
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: WNDCLASS_STYLES(CS_HREDRAW.0 | CS_VREDRAW.0),
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: HINSTANCE(hinst.0),
            hIcon: HICON::default(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: HBRUSH::default(),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: PCWSTR(class.as_ptr()),
            hIconSm: HICON::default(),
        };
        // 同类已注册（上一次窗还活着）—— 继续建窗即可
        let _ = RegisterClassExW(&wc);

        let state: Shared = Arc::new(Mutex::new(HwState::default()));
        // 位置：光标上方（不遮住正在写的字），越界则夹回屏幕内
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let scr_w = GetSystemMetrics(SM_CXSCREEN);
        let scr_h = GetSystemMetrics(SM_CYSCREEN);
        let x = (pt.x - WIN_W / 2).clamp(0, (scr_w - WIN_W).max(0));
        let y = (pt.y - WIN_H - 48).clamp(0, (scr_h - WIN_H).max(0));

        let hwnd = match CreateWindowExW(
            // NOACTIVATE：绝不抢焦点（抢焦会让宿主丢选区，commit 拿不到 range）
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            PCWSTR(class.as_ptr()),
            PCWSTR(to_wide("哒哒手写").as_ptr()),
            WS_POPUP,
            x,
            y,
            WIN_W,
            WIN_H,
            None,
            None,
            None,
            Some(Box::into_raw(Box::new(Arc::clone(&state)) as Box<Shared>) as *const _),
        ) {
            Ok(h) => h,
            Err(e) => {
                dlog(&format!("hw: CreateWindowExW 失败 {}", e.message()));
                return;
            }
        };
        HW_HWND.store(hwnd.0 as isize, Ordering::SeqCst);
        dlog("hw: 窗口已建");

        // DPI：Win32 坐标是物理像素，而几何常量是**逻辑**尺寸。
        let sc = dpi_scale(hwnd);
        if sc > 1.01 {
            let w = p(WIN_W, sc);
            let h = p(WIN_H, sc);
            let nx = (pt.x - w / 2).clamp(0, (scr_w - w).max(0));
            let ny = (pt.y - h - 48).clamp(0, (scr_h - h).max(0));
            let _ = SetWindowPos(
                hwnd,
                None,
                nx,
                ny,
                w,
                h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            dlog(&format!("hw: DPI 缩放 {sc:.2} -> {w}x{h}"));
        }
        apply_round_region(hwnd, sc, false);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            let _ = DispatchMessageW(&msg);
        }
        HW_HWND.store(0, Ordering::SeqCst);
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn p(v: i32, sc: f32) -> i32 {
    (v as f32 * sc).round() as i32
}

/// 窗口所在显示器的缩放（96 → 1.0）。
fn dpi_scale(hwnd: HWND) -> f32 {
    unsafe {
        let mut d = GetDpiForWindow(hwnd);
        if d < 96 {
            d = GetDpiForSystem();
        }
        if d >= 96 {
            d as f32 / 96.0
        } else {
            1.0
        }
    }
}

fn lp_x(l: isize) -> i32 {
    (l & 0xFFFF) as u16 as i16 as i32
}
fn lp_y(l: isize) -> i32 {
    ((l >> 16) & 0xFFFF) as u16 as i16 as i32
}

unsafe fn state_of(hwnd: HWND) -> Option<Shared> {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Shared;
    if ptr.is_null() {
        None
    } else {
        Some((*ptr).clone())
    }
}

unsafe fn invalidate(hwnd: HWND) {
    let _ = InvalidateRect(hwnd, None, false);
    let _ = UpdateWindow(hwnd);
}

/// 给无边框窗口套圆角裁剪区域（SetWindowRgn 接管 HRGN 所有权）。
unsafe fn apply_round_region(hwnd: HWND, sc: f32, collapsed: bool) {
    let w = p(WIN_W, sc);
    let h = p(if collapsed { TITLE_H } else { WIN_H }, sc);
    let r = p(ROUND_R, sc).max(6);
    let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, r * 2, r * 2);
    if !rgn.is_invalid() {
        let _ = SetWindowRgn(hwnd, rgn, true);
    }
}

unsafe fn set_collapsed(hwnd: HWND, st: &Shared, collapsed: bool) {
    {
        let mut s = st.lock().unwrap_or_else(|e| e.into_inner());
        if s.collapsed == collapsed {
            return;
        }
        s.collapsed = collapsed;
        s.drag = None;
        s.hover = BTN_NONE;
        s.hover_tracked = false;
    }
    let sc = dpi_scale(hwnd);
    let w = p(WIN_W, sc);
    let h = p(if collapsed { TITLE_H } else { WIN_H }, sc);
    let _ = ReleaseCapture();
    let _ = SetWindowPos(
        hwnd,
        None,
        0,
        0,
        w,
        h,
        SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
    );
    apply_round_region(hwnd, sc, collapsed);
    invalidate(hwnd);
    dlog(if collapsed { "hw: 已缩小" } else { "hw: 已展开" });
}

// ---- 几何辅助（客户区物理坐标） ----

fn pt_in(x: i32, y: i32, r: (i32, i32, i32, i32)) -> bool {
    x >= r.0 && x < r.2 && y >= r.1 && y < r.3
}

fn collapse_rect(sc: f32) -> (i32, i32, i32, i32) {
    (
        p(WIN_W - 68, sc),
        p(3, sc),
        p(WIN_W - 36, sc),
        p(TITLE_H - 3, sc),
    )
}

fn close_rect(sc: f32) -> (i32, i32, i32, i32) {
    (
        p(WIN_W - 36, sc),
        p(3, sc),
        p(WIN_W - 4, sc),
        p(TITLE_H - 3, sc),
    )
}

fn tool_rects(sc: f32) -> [(i32, i32, i32, i32); 3] {
    let y0 = p(TOOL_Y + 2, sc);
    let y1 = p(TOOL_Y + TOOL_H - 2, sc);
    [
        (p(PAD, sc), y0, p(PAD + 84, sc), y1),
        (p(PAD + 92, sc), y0, p(PAD + 176, sc), y1),
        (p(PAD + 184, sc), y0, p(PAD + 300, sc), y1),
    ]
}

fn canvas_rect(sc: f32) -> (i32, i32, i32, i32) {
    (
        p(PAD, sc),
        p(CANVAS_Y, sc),
        p(PAD + CANVAS_W, sc),
        p(CANVAS_Y + CANVAS_H, sc),
    )
}

fn bar_rect(sc: f32) -> (i32, i32, i32, i32) {
    (
        p(PAD, sc),
        p(BAR_Y, sc),
        p(PAD + CANVAS_W, sc),
        p(BAR_Y + BAR_H, sc),
    )
}

/// 第 i 个候选格的水平区间（客户区 x 坐标，已按 DPI 缩放）
fn slot_rect(i: usize, sc: f32) -> (i32, i32) {
    let x0 = PAD + (i as i32 * CANVAS_W) / SLOTS as i32;
    let x1 = PAD + ((i as i32 + 1) * CANVAS_W) / SLOTS as i32;
    (p(x0, sc), p(x1, sc))
}

fn slot_at(x: i32, sc: f32) -> Option<usize> {
    (0..SLOTS).find(|i| {
        let (a, b) = slot_rect(*i, sc);
        x >= a && x < b
    })
}

/// 当前鼠标位置对应的可交互按钮；禁用按钮不返回高亮。
fn button_at(s: &HwState, x: i32, y: i32, sc: f32) -> u32 {
    if pt_in(x, y, collapse_rect(sc)) {
        return BTN_COLLAPSE;
    }
    if pt_in(x, y, close_rect(sc)) {
        return BTN_CLOSE;
    }
    if !s.collapsed {
        let tr = tool_rects(sc);
        let enabled = [s.can_undo(), s.can_redo(), s.can_clear()];
        let ids = [BTN_UNDO, BTN_REDO, BTN_CLEAR];
        for (i, r) in tr.iter().enumerate() {
            if enabled[i] && pt_in(x, y, *r) {
                return ids[i];
            }
        }
    }
    BTN_NONE
}

// ---- 异步识别与撤销/前进 ----

/// 起后台线程识别，结果写回共享状态再重绘；版本号不匹配（期间又写/撤了）就丢弃。
fn recognize_async(hwnd: HWND, state: Shared, strokes: Vec<Vec<(f32, f32)>>, version: u64) {
    let raw = hwnd.0 as isize;
    std::thread::Builder::new()
        .name("dada-hw-nn".into())
        .spawn(move || {
            let (cands, err) = recognize_all(&strokes, SLOTS);
            let n = cands.len();
            let applied = {
                let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
                if s.version == version {
                    s.busy = false;
                    s.err = err;
                    s.cands = cands;
                    true
                } else {
                    false
                }
            };
            if applied {
                unsafe {
                    let h = HWND(raw as *mut _);
                    if IsWindow(h).as_bool() {
                        invalidate(h);
                    }
                }
                dlog(&format!("hw: 识别出 {n} 个候选 (v{version})"));
            }
        })
        .ok();
}

/// 笔迹变化后发起一次识别（调用前已把 busy 设好）。
unsafe fn start_recognition(hwnd: HWND, st: &Shared, strokes: Vec<Vec<(f32, f32)>>, version: u64) {
    invalidate(hwnd);
    recognize_async(hwnd, Arc::clone(st), strokes, version);
}

unsafe fn do_undo(hwnd: HWND, st: &Shared) {
    let snap = {
        let mut s = st.lock().unwrap_or_else(|e| e.into_inner());
        let Some(last) = s.strokes.pop() else {
            return;
        };
        s.redo.push(last);
        s.version = s.version.wrapping_add(1);
        s.cands.clear();
        s.err.clear();
        if s.strokes.is_empty() {
            s.busy = false;
            None
        } else {
            s.busy = true;
            Some((s.strokes.clone(), s.version))
        }
    };
    match snap {
        Some((strokes, ver)) => start_recognition(hwnd, st, strokes, ver),
        None => invalidate(hwnd),
    }
}

unsafe fn do_redo(hwnd: HWND, st: &Shared) {
    let snap = {
        let mut s = st.lock().unwrap_or_else(|e| e.into_inner());
        let Some(stroke) = s.redo.pop() else {
            return;
        };
        s.strokes.push(stroke);
        s.version = s.version.wrapping_add(1);
        s.cands.clear();
        s.err.clear();
        s.busy = true;
        Some((s.strokes.clone(), s.version))
    };
    if let Some((strokes, ver)) = snap {
        start_recognition(hwnd, st, strokes, ver);
    }
}

// ---- 窗口过程 ----

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCCREATE => {
            let cs = lparam.0 as *const CREATESTRUCTW;
            if !cs.is_null() {
                let p = (*cs).lpCreateParams as *mut Shared;
                if !p.is_null() {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, p as isize);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_HW_SHOW => {
            if let Some(st) = state_of(hwnd) {
                {
                    let mut s = st.lock().unwrap_or_else(|e| e.into_inner());
                    s.reset_ink();
                    s.collapsed = false;
                    s.hover = BTN_NONE;
                    s.drag = None;
                }
                let sc = dpi_scale(hwnd);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    0,
                    0,
                    p(WIN_W, sc),
                    p(WIN_H, sc),
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
                apply_round_region(hwnd, sc, false);
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            if let Some(st) = state_of(hwnd) {
                let s = st.lock().unwrap_or_else(|e| e.into_inner());
                let sc = dpi_scale(hwnd);
                let mut cr = RECT::default();
                let _ = GetClientRect(hwnd, &mut cr);
                if cr.right > 0 && cr.bottom > 0 {
                    let mem = CreateCompatibleDC(hdc);
                    if !mem.is_invalid() {
                        let bmp = CreateCompatibleBitmap(hdc, cr.right, cr.bottom);
                        if !bmp.is_invalid() {
                            let ob = SelectObject(mem, HGDIOBJ(bmp.0));
                            paint(mem, &s, sc);
                            let _ = BitBlt(
                                hdc,
                                0,
                                0,
                                cr.right,
                                cr.bottom,
                                mem,
                                0,
                                0,
                                SRCCOPY,
                            );
                            let _ = SelectObject(mem, ob);
                            let _ = DeleteObject(HGDIOBJ(bmp.0));
                        }
                        let _ = DeleteDC(mem);
                    }
                }
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSELEAVE_MSG => {
            if let Some(st) = state_of(hwnd) {
                let mut s = st.lock().unwrap_or_else(|e| e.into_inner());
                s.hover = BTN_NONE;
                s.hover_tracked = false;
            }
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            if let Some(st) = state_of(hwnd) {
                let mut s = st.lock().unwrap_or_else(|e| e.into_inner());
                s.drag = None;
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = (lp_x(lparam.0), lp_y(lparam.0));
            let sc = dpi_scale(hwnd);
            if let Some(st) = state_of(hwnd) {
                let mut collapse_toggle = false;
                {
                    let mut s = st.lock().unwrap_or_else(|e| e.into_inner());

                    if pt_in(x, y, collapse_rect(sc)) {
                        collapse_toggle = true;
                    } else if pt_in(x, y, close_rect(sc)) {
                        drop(s);
                        let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                        return LRESULT(0);
                    } else if !s.collapsed {
                        let tr = tool_rects(sc);
                        if pt_in(x, y, tr[0]) && s.can_undo() {
                            drop(s);
                            do_undo(hwnd, &st);
                            return LRESULT(0);
                        } else if pt_in(x, y, tr[1]) && s.can_redo() {
                            drop(s);
                            do_redo(hwnd, &st);
                            return LRESULT(0);
                        } else if pt_in(x, y, tr[2]) && s.can_clear() {
                            s.reset_ink();
                            drop(s);
                            invalidate(hwnd);
                            return LRESULT(0);
                        } else if pt_in(x, y, canvas_rect(sc)) {
                            // 在手写板上落笔：保留已有笔画，只清掉上一轮候选 / 重做栈。
                            let (cl, ct, cr, cb) = canvas_rect(sc);
                            let cx = x.clamp(cl, cr - 1);
                            let cy = y.clamp(ct, cb - 1);
                            s.drawing = true;
                            s.redo.clear();
                            s.cands.clear();
                            s.err.clear();
                            s.busy = false;
                            s.version = s.version.wrapping_add(1);
                            s.strokes.push(vec![(cx as f32, cy as f32)]);
                            drop(s);
                            let _ = SetCapture(hwnd);
                            invalidate(hwnd);
                            return LRESULT(0);
                        } else if pt_in(x, y, bar_rect(sc)) && !s.cands.is_empty() {
                            let idx = slot_at(x, sc);
                            if let Some(ch) = idx.and_then(|i| s.cands.get(i).copied()) {
                                let text = ch.to_string();
                                // 选字后只清空笔迹，不关闭面板：可以直接写下一个字。
                                s.reset_ink();
                                drop(s);
                                invalidate(hwnd);
                                std::thread::spawn(move || {
                                    commit_text(&text);
                                });
                                return LRESULT(0);
                            }
                        }
                    }

                    // 标题栏空白处：开始拖动（不激活窗口的轻量拖动）
                    if !collapse_toggle && y < p(TITLE_H, sc) {
                        let mut pt = POINT::default();
                        let _ = GetCursorPos(&mut pt);
                        let mut wr = RECT::default();
                        let _ = GetWindowRect(hwnd, &mut wr);
                        s.drag = Some((pt.x, pt.y, wr.left, wr.top));
                        drop(s);
                        let _ = SetCapture(hwnd);
                        return LRESULT(0);
                    }
                }
                if collapse_toggle {
                    let now = {
                        let s = st.lock().unwrap_or_else(|e| e.into_inner());
                        s.collapsed
                    };
                    set_collapsed(hwnd, &st, !now);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = (lp_x(lparam.0), lp_y(lparam.0));
            let sc = dpi_scale(hwnd);
            if let Some(st) = state_of(hwnd) {
                let mut redraw = false;
                {
                    let mut s = st.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some((sx, sy, wx, wy)) = s.drag {
                        let mut pt = POINT::default();
                        let _ = GetCursorPos(&mut pt);
                        let _ = SetWindowPos(
                            hwnd,
                            None,
                            wx + (pt.x - sx),
                            wy + (pt.y - sy),
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                    } else if s.drawing {
                        let (cl, ct, cr, cb) = canvas_rect(sc);
                        let cx = x.clamp(cl, cr - 1) as f32;
                        let cy = y.clamp(ct, cb - 1) as f32;
                        if let Some(cur) = s.strokes.last_mut() {
                            let skip = cur.last().map(|(lx, ly)| {
                                (cx - lx).abs() < 1.5 && (cy - ly).abs() < 1.5
                            });
                            if !skip.unwrap_or(false) {
                                cur.push((cx, cy));
                                redraw = true;
                            }
                        }
                    } else {
                        let hit = button_at(&s, x, y, sc);
                        if hit != s.hover {
                            s.hover = hit;
                            redraw = true;
                        }
                        if !s.hover_tracked {
                            let mut tme = TRACKMOUSEEVENT {
                                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                                dwFlags: TME_LEAVE,
                                hwndTrack: hwnd,
                                dwHoverTime: 0,
                            };
                            if TrackMouseEvent(&mut tme).is_ok() {
                                s.hover_tracked = true;
                            }
                        }
                    }
                }
                if redraw {
                    invalidate(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if let Some(st) = state_of(hwnd) {
                let was_drag = {
                    let mut s = st.lock().unwrap_or_else(|e| e.into_inner());
                    let d = s.drag.take();
                    (d.is_some(), s.drawing)
                };
                if was_drag.0 {
                    let _ = ReleaseCapture();
                    return LRESULT(0);
                }
                if !was_drag.1 {
                    return LRESULT(0);
                }
                let _ = ReleaseCapture();
                let sc = dpi_scale(hwnd);
                let (cl, ct, cr, cb) = canvas_rect(sc);
                let snap = {
                    let mut s = st.lock().unwrap_or_else(|e| e.into_inner());
                    s.drawing = false;
                    // 只点了一下没有拖出线段：不算一笔
                    if let Some(last) = s.strokes.last() {
                        if last.len() < 2 {
                            s.strokes.pop();
                        }
                    }
                    s.version = s.version.wrapping_add(1);
                    s.cands.clear();
                    s.err.clear();
                    if s.strokes.is_empty() {
                        s.busy = false;
                        None
                    } else {
                        // 确保所有点都在画板内
                        for stroke in s.strokes.iter_mut() {
                            for pt in stroke.iter_mut() {
                                pt.0 = pt.0.clamp(cl as f32, (cr - 1) as f32);
                                pt.1 = pt.1.clamp(ct as f32, (cb - 1) as f32);
                            }
                        }
                        s.busy = true;
                        Some((s.strokes.clone(), s.version))
                    }
                };
                match snap {
                    Some((strokes, ver)) => start_recognition(hwnd, &st, strokes, ver),
                    None => invalidate(hwnd),
                }
            }
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            if let Some(st) = state_of(hwnd) {
                st.lock().unwrap_or_else(|e| e.into_inner()).reset_ink();
            }
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Shared;
            if !ptr.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(ptr));
            }
            HW_HWND.store(0, Ordering::SeqCst);
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// ---- 绘制 ----

unsafe fn round_rect(
    hdc: HDC,
    l: i32,
    t: i32,
    r: i32,
    b: i32,
    radius: i32,
    fill: COLORREF,
    border: COLORREF,
    pen_w: i32,
) {
    let br = CreateSolidBrush(fill);
    let pen = CreatePen(PS_SOLID, pen_w.max(1), border);
    let ob = SelectObject(hdc, HGDIOBJ(br.0));
    let op = SelectObject(hdc, HGDIOBJ(pen.0));
    let _ = RoundRect(hdc, l, t, r, b, radius * 2, radius * 2);
    let _ = SelectObject(hdc, op);
    let _ = SelectObject(hdc, ob);
    let _ = DeleteObject(HGDIOBJ(pen.0));
    let _ = DeleteObject(HGDIOBJ(br.0));
}

unsafe fn line(hdc: HDC, x0: i32, y0: i32, x1: i32, y1: i32) {
    let _ = MoveToEx(hdc, x0, y0, None);
    let _ = LineTo(hdc, x1, y1);
}

/// 在 [top, bottom) 内垂直居中画左对齐文本，返回文本右边界 x。
unsafe fn draw_text_vcenter(
    hdc: HDC,
    x: i32,
    top: i32,
    bottom: i32,
    text: &str,
    color: COLORREF,
) -> i32 {
    let _ = SetTextColor(hdc, color);
    let wide: Vec<u16> = text.encode_utf16().collect();
    let mut sz = SIZE::default();
    if !GetTextExtentPoint32W(hdc, &wide, &mut sz).as_bool() {
        return x;
    }
    let mut tm = TEXTMETRICW::default();
    let y = if GetTextMetricsW(hdc, &mut tm).as_bool() {
        top + ((bottom - top) - tm.tmHeight) / 2
    } else {
        top + 4
    };
    let _ = TextOutW(hdc, x, y, &wide);
    x + sz.cx
}

unsafe fn draw_text_center(
    hdc: HDC,
    l: i32,
    t: i32,
    r: i32,
    b: i32,
    text: &str,
    color: COLORREF,
) {
    let _ = SetTextColor(hdc, color);
    let wide: Vec<u16> = text.encode_utf16().collect();
    let mut sz = SIZE::default();
    if !GetTextExtentPoint32W(hdc, &wide, &mut sz).as_bool() {
        return;
    }
    let mut tm = TEXTMETRICW::default();
    let y = if GetTextMetricsW(hdc, &mut tm).as_bool() {
        t + ((b - t) - tm.tmHeight) / 2
    } else {
        t + 4
    };
    let _ = TextOutW(hdc, l + ((r - l) - sz.cx) / 2, y, &wide);
}

unsafe fn paint_title(hdc: HDC, s: &HwState, sc: f32) {
    let top = 0;
    let bottom = p(TITLE_H, sc);

    let f_title = make_font(p(14, sc), 600);
    let f_small = make_font(p(11, sc), 400);
    if !f_title.is_invalid() {
        SelectObject(hdc, HGDIOBJ(f_title.0));
    }
    let title_end = draw_text_vcenter(hdc, p(16, sc), top, bottom, "手写输入", C_TITLE);
    if !f_small.is_invalid() {
        SelectObject(hdc, HGDIOBJ(f_small.0));
    }
    let sub = if s.collapsed {
        "已缩小，点 + 展开"
    } else {
        "一笔一笔写"
    };
    let _ = draw_text_vcenter(hdc, title_end + p(10, sc), top, bottom, sub, C_HINT);

    // 标题栏两个自绘按钮：缩小/展开、关闭
    let cr = collapse_rect(sc);
    let xr = close_rect(sc);
    let icon_pen = CreatePen(PS_SOLID, ((1.6 * sc).round() as i32).max(1), C_ICON);
    let old_pen = SelectObject(hdc, HGDIOBJ(icon_pen.0));

    if s.hover == BTN_COLLAPSE {
        round_rect(
            hdc,
            cr.0,
            cr.1,
            cr.2,
            cr.3,
            p(9, sc),
            C_HOVER,
            C_HOVER,
            p(1, sc),
        );
    } else if s.hover == BTN_CLOSE {
        round_rect(
            hdc,
            xr.0,
            xr.1,
            xr.2,
            xr.3,
            p(9, sc),
            C_HOVER,
            C_HOVER,
            p(1, sc),
        );
    }

    // 缩小 / 展开图标
    let ccx = (cr.0 + cr.2) / 2;
    let ccy = (cr.1 + cr.3) / 2;
    let half = p(5, sc);
    line(hdc, ccx - half, ccy, ccx + half, ccy);
    if s.collapsed {
        line(hdc, ccx, ccy - half, ccx, ccy + half);
    }
    // 关闭 ×
    let xcx = (xr.0 + xr.2) / 2;
    let xcy = (xr.1 + xr.3) / 2;
    let xh = p(4, sc);
    line(hdc, xcx - xh, xcy - xh, xcx + xh, xcy + xh);
    line(hdc, xcx + xh, xcy - xh, xcx - xh, xcy + xh);

    let _ = SelectObject(hdc, old_pen);
    let _ = DeleteObject(HGDIOBJ(icon_pen.0));
    if !f_small.is_invalid() {
        let _ = DeleteObject(HGDIOBJ(f_small.0));
    }
    if !f_title.is_invalid() {
        let _ = DeleteObject(HGDIOBJ(f_title.0));
    }

    if !s.collapsed {
        let div_pen = CreatePen(PS_SOLID, 1, C_DIVIDER);
        let op = SelectObject(hdc, HGDIOBJ(div_pen.0));
        line(
            hdc,
            p(PAD, sc),
            p(TITLE_H, sc),
            p(WIN_W - PAD, sc),
            p(TITLE_H, sc),
        );
        let _ = SelectObject(hdc, op);
        let _ = DeleteObject(HGDIOBJ(div_pen.0));
    }
}

unsafe fn paint_toolbar(hdc: HDC, s: &HwState, sc: f32) {
    let labels = ["撤销", "前进", "清空重写"];
    let enabled = [s.can_undo(), s.can_redo(), s.can_clear()];
    let ids = [BTN_UNDO, BTN_REDO, BTN_CLEAR];
    let rects = tool_rects(sc);
    let font = make_font(p(13, sc), 500);
    let old_font = if !font.is_invalid() {
        SelectObject(hdc, HGDIOBJ(font.0))
    } else {
        HGDIOBJ::default()
    };
    for i in 0..3 {
        let r = rects[i];
        let hovered = enabled[i] && s.hover == ids[i];
        let (fill, border, color) = if !enabled[i] {
            (C_TOOL_DIS, C_TOOL_DIS_BD, C_DISABLED_TXT)
        } else if hovered {
            (C_TOOL_HOVER, C_TOOL_HOVER_BD, C_ACCENT)
        } else {
            (C_TOOL_BG, C_BORDER, C_INK_2)
        };
        round_rect(hdc, r.0, r.1, r.2, r.3, p(14, sc), fill, border, p(1, sc));
        draw_text_center(hdc, r.0, r.1, r.2, r.3, labels[i], color);
    }
    if !old_font.is_invalid() && !font.is_invalid() {
        let _ = SelectObject(hdc, old_font);
    }
    if !font.is_invalid() {
        let _ = DeleteObject(HGDIOBJ(font.0));
    }
}

unsafe fn paint(hdc: HDC, s: &HwState, sc: f32) {
    let _ = SetBkMode(hdc, TRANSPARENT);

    let win_h = if s.collapsed { TITLE_H } else { WIN_H };

    // 卡片底 + 一圈圆角描边（窗口本身由 SetWindowRgn 裁成圆角）
    let full = RECT {
        left: 0,
        top: 0,
        right: p(WIN_W, sc),
        bottom: p(win_h, sc),
    };
    let card = CreateSolidBrush(C_CARD);
    FillRect(hdc, &full, card);
    let _ = DeleteObject(HGDIOBJ(card.0));
    round_rect(
        hdc,
        0,
        0,
        p(WIN_W, sc),
        p(win_h, sc),
        p(ROUND_R, sc),
        C_CARD,
        C_BORDER,
        p(1, sc),
    );

    paint_title(hdc, s, sc);
    if s.collapsed {
        return;
    }

    // ---- 画板（圆角白底） ----
    let (cl, ct, cr, cb) = canvas_rect(sc);
    round_rect(
        hdc,
        cl,
        ct,
        cr,
        cb,
        p(12, sc),
        C_CANVAS,
        C_BORDER,
        p(1, sc),
    );

    // 笔迹
    let pen = CreatePen(PS_SOLID, ((3.0 * sc) as i32).max(2), C_INK);
    let old_pen = SelectObject(hdc, HGDIOBJ(pen.0));
    for stroke in &s.strokes {
        if stroke.len() < 2 {
            continue;
        }
        let pts: Vec<POINT> = stroke
            .iter()
            .map(|(x, y)| POINT {
                x: *x as i32,
                y: *y as i32,
            })
            .collect();
        let _ = Polyline(hdc, &pts);
    }
    let _ = SelectObject(hdc, old_pen);
    let _ = DeleteObject(HGDIOBJ(pen.0));

    // 提示 / 识别中 / 错误
    let f_hint = make_font(p(12, sc), 400);
    let old_font = if !f_hint.is_invalid() {
        SelectObject(hdc, HGDIOBJ(f_hint.0))
    } else {
        HGDIOBJ::default()
    };
    if s.strokes.is_empty() && !s.busy {
        let _ = draw_text_vcenter(
            hdc,
            p(PAD + 14, sc),
            p(CANVAS_Y + CANVAS_H - 32, sc),
            p(CANVAS_Y + CANVAS_H - 10, sc),
            "停顿不清空 · 右键清空 · 选字后继续写",
            C_HINT,
        );
    }
    if s.busy {
        let _ = draw_text_vcenter(
            hdc,
            p(PAD + 14, sc),
            p(CANVAS_Y + 8, sc),
            p(CANVAS_Y + 28, sc),
            "识别中…",
            C_HINT,
        );
    } else if !s.err.is_empty() {
        let msg = s.err.clone();
        let _ = draw_text_vcenter(
            hdc,
            p(PAD + 14, sc),
            p(CANVAS_Y + 8, sc),
            p(CANVAS_Y + 28, sc),
            &msg,
            C_ERR,
        );
    }
    if !old_font.is_invalid() && !f_hint.is_invalid() {
        let _ = SelectObject(hdc, old_font);
    }
    if !f_hint.is_invalid() {
        let _ = DeleteObject(HGDIOBJ(f_hint.0));
    }

    // ---- 撤销 / 前进 / 清空重写 ----
    paint_toolbar(hdc, s, sc);

    // ---- 候选条（8 格） ----
    let big = make_font(p(24, sc), 600);
    let old_big = if !big.is_invalid() {
        SelectObject(hdc, HGDIOBJ(big.0))
    } else {
        HGDIOBJ::default()
    };
    let (_, bt, _, bb) = bar_rect(sc);
    for i in 0..SLOTS {
        let (x0, x1) = slot_rect(i, sc);
        let r = RECT {
            left: x0,
            top: bt,
            right: x1,
            bottom: bb,
        };
        let filled = i < s.cands.len();
        let fill_color = if i == 0 && filled { C_ACCENT } else { C_CARD };
        let edge_color = if i == 0 && filled { C_ACCENT } else { C_BORDER };
        let fill = CreateSolidBrush(fill_color);
        FillRect(hdc, &r, fill);
        let _ = DeleteObject(HGDIOBJ(fill.0));
        let bd = CreateSolidBrush(edge_color);
        FrameRect(hdc, &r, bd);
        let _ = DeleteObject(HGDIOBJ(bd.0));

        if let Some(ch) = s.cands.get(i) {
            let wide: Vec<u16> = ch.to_string().encode_utf16().collect();
            let mut sz = SIZE::default();
            if GetTextExtentPoint32W(hdc, &wide, &mut sz).as_bool() {
                let mut tm = TEXTMETRICW::default();
                let cv = if GetTextMetricsW(hdc, &mut tm).as_bool() {
                    bt + ((bb - bt) - tm.tmHeight) / 2
                } else {
                    bt + p(6, sc)
                };
                let _ = SetTextColor(hdc, if i == 0 { C_CARD } else { C_INK });
                let _ = TextOutW(hdc, x0 + ((x1 - x0) - sz.cx) / 2, cv, &wide);
            }
        }
    }
    if !old_big.is_invalid() && !big.is_invalid() {
        let _ = SelectObject(hdc, old_big);
    }
    if !big.is_invalid() {
        let _ = DeleteObject(HGDIOBJ(big.0));
    }
}

unsafe fn make_font(height: i32, weight: i32) -> HFONT {
    CreateFontW(
        -height,
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        134u32,
        0u32,
        0u32,
        5u32,
        0,
        PCWSTR(to_wide("Microsoft YaHei UI").as_ptr()),
    )
}