//! 主题化弹出菜单：语言栏右键用的「输入方案」选择器
//!
//! 【为什么不用 TrackPopupMenu】系统菜单用主题色板（菜单白/系统蓝高亮），
//! 与候选窗的主题配色完全无关 —— 用户在设置里改了配色、字号、字体、背景样式，
//! 只有候选窗跟着变，菜单仍是系统长相，观感割裂。这里改为自绘置顶窗口，
//! 底色/文字/高亮/边框/字体全部经 `theme::Tokens::from_config` 取同一套值，
//! 画底经 `theme::paint_surface`，与候选窗、提示气泡共用同一视觉语言。
//!
//! 【线程模型】OnClick 跑在输入指示器（ctfmon/宿主）线程上，菜单是模态的，
//! 所以整套东西起独立线程：建窗 → SetCapture → 自带消息循环 → 选完/关掉退线程。
//! 与候选窗线程同构（v57 铁律：TSF/回调线程零阻塞）。
//!
//! 【不抢焦点】窗口带 WS_EX_NOACTIVATE：显示与交互都不激活，宿主编辑框焦点不动，
//! 菜单关掉后用户继续打字。代价是收不到键盘，因此 Esc 靠定时器轮询 GetAsyncKeyState，
//! 点别处/切窗口靠 SetCapture + WM_CAPTURECHANGED 兜底关闭。

use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetCapture, ReleaseCapture, SetCapture, VK_ESCAPE, VK_LBUTTON, VK_MBUTTON,
    VK_RBUTTON,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::theme::{self, Tokens};

/// 菜单行：标题（不可点）/ 条目 / 分隔线
#[derive(Clone)]
pub enum Row {
    Header(String),
    Item { label: String, checked: bool },
    Sep,
}

const MENU_CLASS: &str = "DadaIME.ThemeMenu";
/// 定时器 id：Esc 轮询 + 外部点击轮询 + 硬超时
const MENU_TIMER: usize = 0x5ADC;
/// 轮询周期。40ms 而非 120ms 的理由见 `tick()`：菜单的「点哪儿」判定改由轮询兜底，
/// 采样太稀会漏掉快速点击（按下→抬起 < 周期），表现为"点了菜单项没反应"。
const MENU_TICK_MS: u32 = 40;
/// 菜单最长驻留（防任何意外让置顶窗一直挡在屏幕上）
const MENU_MAX_MS: u64 = 60_000;

/// 当前活着的菜单窗口（0 = 无）。
///
/// 【为什么必须有单例】每次右键都 `spawn` 一个新线程建一个新窗口，旧窗口不会自己
/// 退。用户 2026-10-20 反馈「一直点右键就一直出窗口」——`dada_tsf.log` 实测：
/// 连续 14 次右键 → 14 个窗口**同时存活**（彼此位置只差几像素，叠在一起看起来像
/// 一个），而且全部活满 `MENU_MAX_MS` 60 秒才退。没有单例，窗口只会越点越多。
static ACTIVE_MENU: AtomicIsize = AtomicIsize::new(0);

/// 关掉当前活动的菜单（跨线程安全：只投递 `WM_CLOSE`，不直接 DestroyWindow——
/// 窗口属于别的线程，跨线程销毁会阻塞且可能死锁）。
pub fn close_active() {
    let h = ACTIVE_MENU.swap(0, Ordering::SeqCst);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(h as *mut core::ffi::c_void)),
                WM_CLOSE,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

const PAD_X: i32 = 8;
const PAD_Y: i32 = 6;
/// 左侧勾选标记预留列宽
const GUTTER: i32 = 22;
const MIN_WIDTH: i32 = 188;
/// 菜单专用字号上限（px）。
///
/// 【为什么要单独钉死】此前菜单直接吃候选窗的 `font_px`（设置 → 外观 →
/// 候选字号）。用户把候选字号调大后，右键菜单每行高度 `line+12` 跟着一起膨胀，
/// 三项就占掉小半屏（用户 2026-10-20 反馈「这个右键菜单太大了」）。
/// 菜单是低频操作面板，不该跟候选字号联动：固定 14px、行高更紧，观感也更像
/// 系统菜单。候选窗/提示气泡仍按设置走。
const MENU_FONT_PX: i32 = 14;

/// 菜单专用 Apple 设计语言令牌：不跟随候选窗配色（候选窗可被用户换成任意主题色），
/// 固定走 macOS 式中性浅/深菜单底 + 系统蓝高亮，只随明暗主题切换。
/// 背景样式强制为纯色（`bg_style = 0`），表面渐变由本文件的 `apple_surface` 单独画。
fn apple_tokens(mut t: Tokens) -> Tokens {
    let dark = crate::config::is_dark_theme();
    if dark {
        t.bg = theme::rgb(44, 44, 46);       // #2C2C2E 深色菜单底
        t.fg = theme::rgb(245, 245, 247);    // #F5F5F7
        t.hl_bg = theme::rgb(10, 132, 255);  // #0A84FF Apple dark 系统蓝
        t.hl_fg = theme::rgb(255, 255, 255);
        t.comment = theme::rgb(152, 152, 157);
        t.label = t.comment;
        t.border = theme::rgb(86, 86, 91);
    } else {
        t.bg = theme::rgb(248, 248, 250);    // #F8F8FA 浅色菜单底
        t.fg = theme::rgb(29, 29, 31);       // #1D1D1F Apple 墨色
        t.hl_bg = theme::rgb(0, 113, 227);   // #0071E3 Apple light 系统蓝
        t.hl_fg = theme::rgb(255, 255, 255);
        t.comment = theme::rgb(110, 110, 115);
        t.label = t.comment;
        t.border = theme::rgb(209, 209, 214);
    }
    t.font_px = MENU_FONT_PX;
    t.font_face = "Microsoft YaHei UI".to_string();
    t.bg_style = 0;
    t
}

fn is_light_bg(c: u32) -> bool {
    let (r, g, b) = theme::channels(c);
    (299 * r + 587 * g + 114 * b) / 1000 >= 128
}

struct Geometry {
    /// 每行 [top, bottom)（客户区坐标）
    spans: Vec<(i32, i32)>,
    /// 行号 → 条目序号（标题/分隔线为 None）
    item_ordinal: Vec<Option<usize>>,
    width: i32,
    height: i32,
}

#[derive(Clone)]
struct Snapshot {
    t: Tokens,
    rows: Vec<Row>,
    spans: Vec<(i32, i32)>,
    item_ordinal: Vec<Option<usize>>,
    width: i32,
    hover: Option<usize>,
}

struct Model {
    t: Tokens,
    rows: Vec<Row>,
    g: Geometry,
    hover: Option<usize>,
    /// 鼠标在菜单内按下过（标准菜单语义：按下与抬起都落在条目上才算选中）
    lbtn_down: bool,
    picked: Option<usize>,
    shown_ms: u64,
    closing: bool,
    /// 弹出瞬间的前台窗口。变了说明用户切走了 → 菜单必须让路。
    /// 【为什么要记这个】菜单是 `WS_EX_NOACTIVATE`，自身永远不会变成前台，
    /// 所以"前台窗口不是自己"不能当判据，只能看它有没有被别人换掉。
    fg_at_show: isize,
    /// 上一 tick 的左/右键物理状态（做按下沿检测）
    prev_lb: bool,
    prev_rb: bool,
    /// 见过一次「左中右全松开」。弹出那一下的右键/左键还没抬起时不算外部点击，
    /// 否则菜单刚出现就被自己的这次点击关掉。
    all_up_seen: bool,
    /// 关闭原因（日志用，定位"到底是哪条路关的"）
    why: &'static str,
}

impl Model {
    /// 命中测试：客户区坐标 → 条目序号（命中标题/分隔线返回 None）
    fn hit(&self, x: i32, y: i32) -> Option<usize> {
        if !self.contains(x, y) {
            return None;
        }
        self.g
            .spans
            .iter()
            .position(|(t, b)| y >= *t && y < *b)
            .and_then(|row| self.g.item_ordinal[row])
    }

    fn contains(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && x < self.g.width && y < self.g.height
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            t: self.t.clone(),
            rows: clone_rows(&self.rows),
            spans: self.g.spans.clone(),
            item_ordinal: self.g.item_ordinal.clone(),
            width: self.g.width,
            hover: self.hover,
        }
    }
}

fn clone_rows(rows: &[Row]) -> Vec<Row> {
    rows.iter()
        .map(|r| match r {
            Row::Header(s) => Row::Header(s.clone()),
            Row::Item { label, checked } => Row::Item {
                label: label.clone(),
                checked: *checked,
            },
            Row::Sep => Row::Sep,
        })
        .collect()
}

/// 在 `(x, y)`（屏幕坐标）弹出主题菜单。立即返回；选完在菜单线程回调
/// `on_pick(Some(条目序号))`，用户直接关掉则 `on_pick(None)`。
pub fn show(x: i32, y: i32, rows: Vec<Row>, on_pick: impl FnOnce(Option<usize>) + Send + 'static) {
    // 【单例 + 再点即收起】
    // 每次右键都 spawn 一个线程建一个窗口，若不管旧的，窗口只会越点越多
    // （实测 14 次右键 = 14 个窗口同时存活，见 ACTIVE_MENU 注释）。
    // 进一步：已有菜单时这次的右键**只负责收起**，不再新开一个 —— 否则观感是
    // "关一个又开一个"的闪烁，用户会以为菜单一直在弹。
    let h = ACTIVE_MENU.swap(0, Ordering::SeqCst);
    if h != 0 {
        let alive = unsafe { IsWindow(Some(HWND(h as *mut core::ffi::c_void))).as_bool() };
        if alive {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(h as *mut core::ffi::c_void)),
                    WM_CLOSE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
            crate::tsf::dlog("theme menu toggle-close (右键再点收起)");
            on_pick(None);
            return;
        }
    }
    std::thread::spawn(move || unsafe {
        // 菜单统一走 Apple 设计语言（中性底 + 系统蓝高亮），不再套用候选窗配色；
        // 候选窗配色仍可任意自定义，菜单只跟随候选主题的明暗。
        let t = apple_tokens(Tokens::from_config(&crate::config::refresh_force()));
        let g = measure(&t, &rows);
        // 弹在按钮/鼠标位置，但不越出工作区（副屏、屏角、任务栏遮挡都钳回来；
        // 语言栏在屏幕底部，钳制会把菜单整体翻到锚点上方，与 TrackPopupMenu
        // 的 TPM_BOTTOMALIGN 同效）
        let (nx, ny) = theme::clamp_to_workarea(x, y, g.width, g.height, 4);
        let model = Arc::new(Mutex::new(Model {
            t,
            rows,
            g,
            hover: None,
            lbtn_down: false,
            picked: None,
            shown_ms: theme::now_ms(),
            closing: false,
            fg_at_show: GetForegroundWindow().0 as isize,
            prev_lb: false,
            prev_rb: false,
            all_up_seen: false,
            why: "",
        }));
        run(nx, ny, model.clone());
        let (picked, why) = {
            let m = model.lock().unwrap_or_else(|e| e.into_inner());
            (m.picked, m.why)
        };
        crate::tsf::dlog(&format!("theme menu closed by={why}"));
        on_pick(picked);
    });
}

/// 量尺寸：与绘制共用同一套度量，避免"窗口够高但文字贴边"
unsafe fn measure(t: &Tokens, rows: &[Row]) -> Geometry {
    let hdc = CreateCompatibleDC(None);
    let font = t.make_font(400);
    let old = SelectObject(hdc, HGDIOBJ(font.0));
    let line = theme::line_h(hdc, t.font_px.max(13));
    let mut small = t.clone();
    small.font_px = 12;
    let header_font = small.make_font(600);
    let mut spans = Vec::with_capacity(rows.len());
    let mut item_ordinal = Vec::with_capacity(rows.len());
    let mut y = PAD_Y;
    let mut next_item = 0usize;
    let mut text_w = 0i32;
    for row in rows {
        match row {
            Row::Header(s) => {
                let _ = SelectObject(hdc, HGDIOBJ(header_font.0));
                let h = theme::line_h(hdc, 12) + 2;
                spans.push((y, y + h));
                item_ordinal.push(None);
                y += h + 4;
                text_w = text_w.max(theme::text_width(hdc, s));
                let _ = SelectObject(hdc, HGDIOBJ(font.0));
            }
            Row::Item { label, .. } => {
                let h = line + 6;
                spans.push((y, y + h));
                item_ordinal.push(Some(next_item));
                next_item += 1;
                y += h;
                text_w = text_w.max(theme::text_width(hdc, label));
            }
            Row::Sep => {
                let h = 9;
                spans.push((y, y + h));
                item_ordinal.push(None);
                y += h;
            }
        }
    }
    let width = (PAD_X * 2 + GUTTER + text_w + 20).max(MIN_WIDTH);
    let height = y + PAD_Y;
    let _ = SelectObject(hdc, old);
    let _ = DeleteObject(HGDIOBJ(font.0));
    let _ = DeleteObject(HGDIOBJ(header_font.0));
    let _ = DeleteDC(hdc);
    Geometry {
        spans,
        item_ordinal,
        width,
        height,
    }
}

unsafe fn run(x: i32, y: i32, model: Arc<Mutex<Model>>) {
    // GetModuleHandleW 给 HMODULE，WNDCLASSEXW/CreateWindowExW 要 HINSTANCE（同底层值）
    let hinst = HINSTANCE(GetModuleHandleW(None).unwrap_or_default().0);
    let cls: Vec<u16> = MENU_CLASS.encode_utf16().chain(std::iter::once(0)).collect();
    static CLASS_ONCE: std::sync::Once = std::sync::Once::new();
    CLASS_ONCE.call_once(|| {
        let wc = WNDCLASSEXW {
            cbSize: core::mem::size_of::<WNDCLASSEXW>() as u32,
            style: WNDCLASS_STYLES(CS_HREDRAW.0 | CS_VREDRAW.0),
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: PCWSTR(cls.as_ptr()),
            ..Default::default()
        };
        // 同类重复注册返回 0（ERROR_CLASS_ALREADY_EXISTS）：进程内多实例共享同一类，
        // 与候选窗 v45 同款处理 —— 不把它当失败，继续建窗。
        let _ = RegisterClassExW(&wc);
    });
    let (w, h) = {
        let m = model.lock().unwrap_or_else(|e| e.into_inner());
        (m.g.width, m.g.height)
    };
    let title: Vec<u16> = "哒哒输入法".encode_utf16().chain(std::iter::once(0)).collect();
    let Ok(hwnd) = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
        PCWSTR(cls.as_ptr()),
        PCWSTR(title.as_ptr()),
        WS_POPUP,
        x,
        y,
        w,
        h,
        None,
        None,
        Some(hinst),
        Some(Box::into_raw(Box::new(model.clone())) as *const _),
    ) else {
        crate::tsf::dlog("theme menu CreateWindowExW FAIL");
        return;
    };
    theme::apply_round_corners(hwnd);
    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    // 登记为唯一活动菜单（keyboard/cursor 轮询要靠它做跨线程关闭）
    ACTIVE_MENU.store(hwnd.0 as isize, Ordering::SeqCst);
    // 捕获只为「吃掉落在菜单外的点击」，不作为关闭判据 —— 实测本场景下
    // GetCapture() 是按线程返回的，14 个线程各自都以为自己持有捕获，
    // 于是 lost_capture 永不成立，窗口全活到 60s 硬超时（详见 tick()）。
    let _ = SetCapture(hwnd);
    let _ = SetTimer(Some(hwnd), MENU_TIMER, MENU_TICK_MS, None);
    crate::tsf::dlog(&format!("theme menu shown @({x},{y}) {w}x{h}"));

    let mut msg = MSG::default();
    loop {
        let r = GetMessageW(&mut msg, None, 0, 0);
        // 0 = WM_QUIT（本窗口 WM_DESTROY 里 PostQuitMessage），-1 = 出错
        if r.0 <= 0 {
            break;
        }
        let _ = TranslateMessage(&msg);
        let _ = DispatchMessageW(&msg);
    }
    if GetCapture().0 == hwnd.0 {
        let _ = ReleaseCapture();
    }
    if IsWindow(Some(hwnd)).as_bool() {
        let _ = DestroyWindow(hwnd);
    }
    crate::tsf::dlog("theme menu thread exit");
}

/// 从鼠标消息 LPARAM 取客户区坐标（低 16 位 x、高 16 位 y，均带符号）
fn lp_point(lparam: LPARAM) -> (i32, i32) {
    let raw = lparam.0 as u32;
    ((raw & 0xFFFF) as u16 as i16 as i32, ((raw >> 16) as u16 as i16) as i32)
}

/// 关闭菜单：先解锁再 DestroyWindow。
/// 【为何强调顺序】DestroyWindow 在同线程同步派发 WM_DESTROY → wnd_proc 里要
/// 再抢同一把 std::sync::Mutex，持锁调用会自死锁（候选窗 v45 同款教训）。
unsafe fn close(hwnd: HWND, shared: &Arc<Mutex<Model>>, why: &'static str) {
    let go = {
        let mut m = shared.lock().unwrap_or_else(|e| e.into_inner());
        if m.closing {
            false
        } else {
            m.closing = true;
            m.lbtn_down = false;
            m.why = why;
            true
        }
    };
    if go {
        let _ = DestroyWindow(hwnd);
    }
}

/// 全局物理按键是否按下。
///
/// 【为什么不用鼠标捕获判关闭】`GetCapture()` 是按**线程**返回的：每个菜单在自己的
/// 线程里都读到自己那把捕获，于是 `GetCapture() != hwnd` 这条兜底永不成立。
/// 2026-10-20 实测 14 个菜单窗口全部活到 60s 硬超时、点屏幕任何地方都不关，
/// 根因就在这里。`GetAsyncKeyState` 读的是整机物理状态，与本线程捕获无关。
unsafe fn key_down(vk: u16) -> bool {
    (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0
}

/// 一次轮询：判断菜单是否该关、以及在菜单内按下时该选哪一项。
///
/// 四条关闭路径，全部不依赖窗口消息（NOACTIVATE 窗口一旦拿不到捕获就什么都收不到）：
/// 1. Esc
/// 2. 硬超时
/// 3. 前台窗口被换掉（用户切走应用）
/// 4. 左/右/中键「按下沿」且光标在菜单外 —— 这条才是「点别处关掉」的真正实现
unsafe fn tick(hwnd: HWND, shared: &Arc<Mutex<Model>>) {
    if key_down(VK_ESCAPE.0) {
        close(hwnd, shared, "esc");
        return;
    }
    let lb = key_down(VK_LBUTTON.0);
    let rb = key_down(VK_RBUTTON.0);
    let mb = key_down(VK_MBUTTON.0);

    let mut p = POINT::default();
    let _ = GetCursorPos(&mut p);
    let mut rc = RECT::default();
    let _ = GetWindowRect(hwnd, &mut rc);
    let inside = p.x >= rc.left && p.x < rc.right && p.y >= rc.top && p.y < rc.bottom;

    let mut verdict = "";
    {
        let mut m = shared.lock().unwrap_or_else(|e| e.into_inner());
        if m.closing {
            return;
        }
        if !lb && !rb && !mb {
            m.all_up_seen = true;
        }
        let pressed = (lb && !m.prev_lb) || (rb && !m.prev_rb);
        m.prev_lb = lb;
        m.prev_rb = rb;

        if theme::now_ms().saturating_sub(m.shown_ms) > MENU_MAX_MS {
            verdict = "timeout";
        } else if (GetForegroundWindow().0 as isize) != m.fg_at_show {
            verdict = "foreground-changed";
        } else if m.all_up_seen && pressed {
            if inside {
                // 在菜单内按下：以「按下」定点，不等抬起 —— 若捕获失效就收不到
                // WM_LBUTTONUP，等抬起等于永远等不到
                if lb {
                    m.picked = m.hit(p.x - rc.left, p.y - rc.top);
                }
                verdict = "picked";
            } else {
                verdict = "click-outside";
            }
        }
    }
    if !verdict.is_empty() {
        close(hwnd, shared, verdict);
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = lparam.0 as *const CREATESTRUCTW;
        let shared = (*cs).lpCreateParams as *const Arc<Mutex<Model>>;
        let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, shared as isize as _);
        return LRESULT(1);
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Arc<Mutex<Model>>;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let model = &*ptr;
    match msg {
        WM_MOUSEMOVE => {
            let (x, y) = lp_point(lparam);
            let changed = {
                let mut m = model.lock().unwrap_or_else(|e| e.into_inner());
                let hit = m.hit(x, y);
                if m.hover == hit {
                    false
                } else {
                    m.hover = hit;
                    true
                }
            };
            if changed {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = lp_point(lparam);
            let mut m = model.lock().unwrap_or_else(|e| e.into_inner());
            if m.contains(x, y) {
                m.lbtn_down = true;
                LRESULT(0)
            } else {
                drop(m);
                close(hwnd, model, "lbtn-outside");
                LRESULT(0)
            }
        }
        WM_LBUTTONUP => {
            let (x, y) = lp_point(lparam);
            {
                let mut m = model.lock().unwrap_or_else(|e| e.into_inner());
                // 标准菜单语义：按下与抬起都落在同一条目才算选中；空按只关闭
                if m.lbtn_down {
                    m.picked = m.hit(x, y);
                }
            }
            close(hwnd, model, "lbtn-picked");
            LRESULT(0)
        }
        WM_RBUTTONDOWN | WM_RBUTTONUP => {
            let ready = {
                let m = model.lock().unwrap_or_else(|e| e.into_inner());
                m.all_up_seen
            };
            if ready {
                close(hwnd, model, "rbtn");
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            // 别处抢走鼠标捕获（切窗口/别的模态 UI）→ 菜单必须让路。
            // 注意：这条**不能**当作主关闭路径（见 tick() 的说明），只做补充。
            close(hwnd, model, "capture-lost");
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == MENU_TIMER {
                tick(hwnd, model);
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            // 锁内克隆、锁外绘制：与候选窗同款防自死锁约定
            let snap = model.lock().unwrap_or_else(|e| e.into_inner()).snapshot();
            let mut full = RECT::default();
            let _ = GetClientRect(hwnd, &mut full);
            paint(hdc, &snap, &full);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_CLOSE => {
            close(hwnd, model, "close-msg");
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(Some(hwnd), MENU_TIMER);
            // 只注销自己：新的菜单可能已经把自己登记进去了
            let _ = ACTIVE_MENU.compare_exchange(
                hwnd.0 as isize,
                0,
                Ordering::SeqCst,
                Ordering::SeqCst,
            );
            drop(Box::from_raw(ptr));
            let _ = PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Apple 菜单表面：中性竖向微渐变 + 细描边。浅色像 macOS 浅色菜单，
/// 深色像 macOS 深色菜单；四角圆角由 `theme::apply_round_corners` 的 DWM 圆角负责。
unsafe fn apple_surface(hdc: HDC, rect: &RECT, t: &Tokens) {
    let w = (rect.right - rect.left).max(1);
    let h = (rect.bottom - rect.top).max(1);
    let light = is_light_bg(t.bg);
    let (top, bottom) = if light {
        (theme::rgb(253, 253, 254), theme::rgb(244, 244, 247))
    } else {
        (theme::rgb(52, 52, 55), theme::rgb(38, 38, 41))
    };
    let brush = HBRUSH(GetStockObject(DC_BRUSH).0);
    let old_color = GetDCBrushColor(hdc);
    let strips = 24i32;
    for i in 0..strips {
        let y0 = rect.top + h * i / strips;
        let y1 = rect.top + h * (i + 1) / strips;
        let k = i as f32 / (strips - 1).max(1) as f32;
        let color = theme::mix(top, bottom, k);
        SetDCBrushColor(hdc, COLORREF(color));
        let _ = FillRect(
            hdc,
            &RECT { left: rect.left, top: y0, right: rect.right, bottom: y1 },
            brush,
        );
    }
    SetDCBrushColor(hdc, old_color);
    let edge = CreateSolidBrush(COLORREF(t.border));
    let _ = FrameRect(hdc, rect, edge);
    let _ = DeleteObject(HGDIOBJ(edge.0));
    // 顶部 1px 内高光（浅色）/ 外沿提亮（深色），让边缘有微弱的材质感
    let hi_color = if light { theme::rgb(255, 255, 255) } else { theme::rgb(68, 68, 72) };
    let hi = CreateSolidBrush(COLORREF(hi_color));
    let _ = FillRect(
        hdc,
        &RECT {
            left: rect.left + 1,
            top: rect.top + 1,
            right: rect.right - 1,
            bottom: rect.top + 2,
        },
        hi,
    );
    let _ = DeleteObject(HGDIOBJ(hi.0));
}

unsafe fn paint(hdc: HDC, m: &Snapshot, rect: &RECT) {
    let t = &m.t;
    apple_surface(hdc, rect, t);
    let font = t.make_font(400);
    let mut small = t.clone();
    small.font_px = 12;
    let header_font = small.make_font(600);
    let _ = SetBkMode(hdc, TRANSPARENT);
    for (i, row) in m.rows.iter().enumerate() {
        let (top, bottom) = m.spans[i];
        match row {
            Row::Header(s) => {
                let _ = SelectObject(hdc, HGDIOBJ(header_font.0));
                let _ = SetTextColor(hdc, COLORREF(t.comment));
                let mut rc = RECT {
                    left: PAD_X,
                    top,
                    right: m.width - PAD_X,
                    bottom,
                };
                let mut w: Vec<u16> = s.encode_utf16().collect();
                let _ = theme::draw_text(
                    hdc,
                    &mut w,
                    &mut rc,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
            }
            Row::Sep => {
                let mid = (top + bottom) / 2;
                let br = CreateSolidBrush(COLORREF(theme::mix(t.border, t.bg, 0.45)));
                let _ = FillRect(
                    hdc,
                    &RECT {
                        left: PAD_X + 4,
                        top: mid,
                        right: m.width - PAD_X - 4,
                        bottom: mid + 1,
                    },
                    br,
                );
                let _ = DeleteObject(HGDIOBJ(br.0));
            }
            Row::Item { label, checked } => {
                let is_hover = m.hover == m.item_ordinal[i];
                if is_hover {
                    // Apple 菜单高亮：圆角小矩形（不是大胶囊），普通字重不变粗，避免文字抖动
                    theme::pill(hdc, 5, top + 2, m.width - 5, bottom - 2, 10, t.hl_bg);
                }
                let _ = SelectObject(hdc, HGDIOBJ(font.0));
                let fg = if is_hover { t.hl_fg } else { t.fg };
                let _ = SetTextColor(hdc, COLORREF(fg));
                let mut rc = RECT {
                    left: PAD_X + GUTTER,
                    top,
                    right: m.width - PAD_X,
                    bottom,
                };
                let mut w: Vec<u16> = label.encode_utf16().collect();
                let _ = theme::draw_text(
                    hdc,
                    &mut w,
                    &mut rc,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
                if *checked {
                    let cy = (top + bottom) / 2;
                    let color = if is_hover { fg } else { t.hl_bg };
                    checkmark(hdc, PAD_X + GUTTER / 2, cy, color);
                }
            }
        }
    }
    let _ = SelectObject(hdc, HGDIOBJ(font.0));
    let _ = DeleteObject(HGDIOBJ(font.0));
    let _ = DeleteObject(HGDIOBJ(header_font.0));
}

/// 矢量勾选标记：不依赖「✓」字体码位（个别中文字体缺字会显示方块）
unsafe fn checkmark(hdc: HDC, cx: i32, cy: i32, color: u32) {
    let pen = CreatePen(PS_SOLID, 2, COLORREF(color));
    let op = SelectObject(hdc, HGDIOBJ(pen.0));
    let _ = MoveToEx(hdc, cx - 4, cy, None);
    let _ = LineTo(hdc, cx - 1, cy + 3);
    let _ = LineTo(hdc, cx + 4, cy - 4);
    let _ = SelectObject(hdc, op);
    let _ = DeleteObject(HGDIOBJ(pen.0));
}

/// 屏幕锚点：少数宿主不给坐标（返回 0,0）时退到鼠标位置
pub fn anchor(pt: POINT) -> (i32, i32) {
    if pt.x != 0 || pt.y != 0 {
        return (pt.x, pt.y);
    }
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    (p.x, p.y)
}

/// 开发自测入口：在鼠标位置弹方案菜单。
///
/// 主路径是语言栏右键；隐藏热键只是让我能用脚本自己触发一次、截图核对样式，
/// 不把"看不见/看不见"的验证再外包给用户。
pub fn show_schema_menu_at_cursor() {
    // anchor 收到 (0,0) 会退到 GetCursorPos，正是"弹在鼠标处"
    let (x, y) = anchor(POINT::default());
    show_schema_menu(x, y);
}

/// 弹出「输入方案」菜单：条目序号与 schema id 一致（0 全拼 / 1 双拼 / 2 五笔86），3 = 设置
pub fn show_schema_menu(x: i32, y: i32) {
    let cur = crate::tsf::daemon_query_schema();
    let dp_name = crate::config::double_pinyin_scheme_name();
    crate::tsf::dlog(&format!(
        "theme menu open cur={cur} v={}",
        crate::tsf::DLL_VERSION
    ));
    let rows = vec![
        // 不再画「哒哒输入法」标题行：tooltip 里已有完整名字+版本，菜单里再顶一行
        // 只是把面板撑高（用户反馈菜单太大）。方案项直接用勾选表示当前状态。
        Row::Item {
            label: "全拼".to_string(),
            checked: cur == 0,
        },
        Row::Item {
            label: format!("双拼（{dp_name}）"),
            checked: cur == 1,
        },
        Row::Item {
            label: "五笔86".to_string(),
            checked: cur == 2,
        },
        Row::Sep,
        Row::Item {
            label: "设置哒哒输入法…".to_string(),
            checked: false,
        },
    ];
    show(x, y, rows, move |pick| {
        crate::tsf::dlog(&format!("theme menu pick={pick:?}"));
        match pick {
            Some(0) => {
                crate::tsf::set_schema_fire_and_forget(0);
                show_toast(x, y, "已切换：全拼");
            }
            Some(1) => {
                crate::tsf::set_schema_fire_and_forget(1);
                show_toast(x, y, &format!("已切换：双拼（{dp_name}）"));
            }
            Some(2) => {
                crate::tsf::set_schema_fire_and_forget(2);
                show_toast(x, y, "已切换：五笔86");
            }
            Some(3) => crate::tsf::launch_settings(),
            _ => {}
        }
    });
}

// ---- 主题提示气泡（菜单线程专用） ---------------------------------------------
//
// 【为什么菜单选中后要自己冒一个气泡】切换方案这类操作没有别的可见反馈：语言栏
// 图标是占位色块（见 lang_bar::icon_for 的 v187 注释），改状态要等下一次打字才
// 从候选窗里露出来。而组词态的提示气泡走的是候选窗（`DadaTsf::show_mode_toast`，
// 跟随光标），那是 TSF 线程的资产 —— 菜单跑在自己的线程上，`current_tsf()` 是
// thread_local，取不到实例，硬引用实例指针会在 DLL 卸载后悬空。所以这里用同一套
// theme 令牌自绘一枚点击穿透的气泡，画底/配色/字体与候选窗完全一致。
const TOAST_CLASS: &str = "DadaIME.ThemeToast";
/// 气泡停留时长
const TOAST_SHOW_MS: u32 = 1400;
const TOAST_TIMER: usize = 0x5ADD;

/// 在 `(x, y)` 显示一枚主题提示气泡，`TOAST_SHOW_MS` 后自动消失（点击穿透，不抢焦点）。
pub fn show_toast(x: i32, y: i32, text: &str) {
    let text = text.to_string();
    std::thread::spawn(move || unsafe {
        let t = Tokens::from_config(&crate::config::refresh_force());
        let hdc = CreateCompatibleDC(None);
        let font = t.make_font(700);
        let old = SelectObject(hdc, HGDIOBJ(font.0));
        let line = theme::line_h(hdc, t.font_px.max(13));
        let tw = theme::text_width(hdc, &text);
        let _ = SelectObject(hdc, old);
        let _ = DeleteObject(HGDIOBJ(font.0));
        let _ = DeleteDC(hdc);
        let (w, h) = (tw + 28, line + 14);
        let (nx, ny) = theme::clamp_to_workarea(x, y - h - 8, w, h, 4);

        // GetModuleHandleW 给 HMODULE，WNDCLASSEXW/CreateWindowExW 要 HINSTANCE（同底层值）
    let hinst = HINSTANCE(GetModuleHandleW(None).unwrap_or_default().0);
        let cls: Vec<u16> = TOAST_CLASS.encode_utf16().chain(std::iter::once(0)).collect();
        static TOAST_CLASS_ONCE: std::sync::Once = std::sync::Once::new();
        TOAST_CLASS_ONCE.call_once(|| {
            let wc = WNDCLASSEXW {
                cbSize: core::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(toast_wnd_proc),
                hInstance: hinst,
                lpszClassName: PCWSTR(cls.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
        });
        let payload = Box::into_raw(Box::new(ToastState { t, text }));
        let Ok(hwnd) = CreateWindowExW(
            // TRANSPARENT：气泡不吃点击，用户点它下面照样能操作原文档
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            PCWSTR(cls.as_ptr()),
            PCWSTR::null(),
            WS_POPUP,
            nx,
            ny,
            w,
            h,
            None,
            None,
            Some(hinst),
            Some(payload as *const _),
        ) else {
            crate::tsf::dlog("theme toast CreateWindowExW FAIL");
            drop(Box::from_raw(payload));
            return;
        };
        theme::apply_round_corners(hwnd);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = SetTimer(Some(hwnd), TOAST_TIMER, TOAST_SHOW_MS, None);
        crate::tsf::dlog(&format!("theme toast shown @({nx},{ny}) {w}x{h}"));
        let mut msg = MSG::default();
        loop {
            let r = GetMessageW(&mut msg, None, 0, 0);
            if r.0 <= 0 {
                break;
            }
            let _ = TranslateMessage(&msg);
            let _ = DispatchMessageW(&msg);
        }
        if IsWindow(Some(hwnd)).as_bool() {
            let _ = DestroyWindow(hwnd);
        }
    });
}

struct ToastState {
    t: Tokens,
    text: String,
}

unsafe extern "system" fn toast_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = lparam.0 as *const CREATESTRUCTW;
        let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, (*cs).lpCreateParams as isize as _);
        return LRESULT(1);
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ToastState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let st = &*ptr;
            let mut full = RECT::default();
            let _ = GetClientRect(hwnd, &mut full);
            theme::paint_surface(hdc, &full, &st.t);
            let font = st.t.make_font(700);
            let old = SelectObject(hdc, HGDIOBJ(font.0));
            let _ = SetBkMode(hdc, TRANSPARENT);
            let _ = SetTextColor(hdc, COLORREF(st.t.fg));
            let mut rc = RECT {
                left: 14,
                top: 0,
                right: full.right - 14,
                bottom: full.bottom,
            };
            let mut w: Vec<u16> = st.text.encode_utf16().collect();
            let _ = theme::draw_text(
                hdc,
                &mut w,
                &mut rc,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            let _ = SelectObject(hdc, old);
            let _ = DeleteObject(HGDIOBJ(font.0));
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_TIMER => {
            if wparam.0 == TOAST_TIMER {
                let _ = KillTimer(Some(hwnd), TOAST_TIMER);
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(Some(hwnd), TOAST_TIMER);
            drop(Box::from_raw(ptr));
            let _ = PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
