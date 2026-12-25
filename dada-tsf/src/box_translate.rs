//! 三空格整框在线翻译 —— weasel `weasel/WeaselTSF/Translate.cpp` 的 Rust 移植。
//!
//! 【触发】中文态、未组词、候选窗未激活时，300ms 内连按三次空格：
//! 前两次正常透传成正文空格，第三次触发「读取当前输入框全文 → 在线翻译 →
//! 整体替换」。与「候选内直翻」（`tsf_proto.rs::redecode` 把译文插到候选
//! 第 2 位）同受注册表 `QuickTranslate` 控制（`config::setting_on`）。
//!
//! 【weasel 原链路】KeyEventSink.cpp 的 `_space_count` 300ms 三连计数 →
//! CTranslateReadSession(TF_ES_READ) 读全文 → 后台线程
//! DadaTranslateText(MyMemory/Google) → 消息窗口 WM_DADA_TRANSLATE_DONE 回
//! TSF 线程 → CTranslateReplaceSession 替换全文、光标落尾。
//!
//! 【与 weasel 的差异（安全改进，勿随意改回）】
//! weasel 在触发时把 `ITfContext` 存成员变量跨后台线程持有（C++ 无 Send 检查）。
//! Rust 侧 COM 指针跨线程需要 unsafe Send，且「在线翻译耗时 1~10s 期间用户
//! 切走焦点」时向旧上下文写文本会改到别的应用/别的编辑框——真实数据风险。
//! 因此本实现**不跨线程持有任何 COM 对象**：
//!   1. 触发时记录焦点 DocumentMgr 身份（`current_focus_doc_id`，裸指针只作
//!      身份比对，不调用）；
//!   2. 读/替换两个编辑会话 dispatch 时都复核焦点未变；变了就放弃（保留原文），
//!      宁可功能不触发也绝不写错窗口；
//!   3. 后台线程只持有纯 String，完成后 `PostMessageW` 回消息窗口（HWND 以
//!      usize 传递，避开 HWND 非 Send）。
//!
//! 【阶段机】TRANSLATE_STAGE：0=空闲 1=读会话已派发 2=后台翻译中 3=替换会话
//! 已派发。非 0 时忽略新触发；任何失败路径都 `abort()` 回 0，防止卡死挡住
//! 后续触发。Deactivate 时 `shutdown_for_deactivate()` 直接作废飞行中流程。

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

use windows::Win32::Foundation::{HWND, HINSTANCE, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::TextServices::{
    ITfContext, ITfRange, TF_ANCHOR_END, TF_AE_END, TF_DEFAULT_SELECTION, TF_SELECTION,
    TF_SELECTIONSTYLE, TF_TF_MOVESTART,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, KillTimer, PostMessageW, RegisterClassExW,
    SetTimer, HWND_MESSAGE, WNDCLASS_STYLES, WINDOW_EX_STYLE, WINDOW_STYLE, WNDCLASSEXW, WM_APP,
    WM_COPYDATA, WM_TIMER,
};

use crate::tsf::dlog;

/// 后台翻译完成 → TSF 线程（消息窗口 wndproc）执行替换。
const WM_DADA_TRANSLATE_DONE: u32 = WM_APP + 0x300;
/// 【v330】低级键盘钩子线程 → TSF 线程：重画语言栏中英图标。
const WM_DADA_LANGBAR_REFRESH: u32 = WM_APP + 0x301;
/// 【v389】ActivateEx 内联 AdviseKeyEventSink 失败 → TSF 线程异步自愈
/// （Unadvise 清坑 + 重注册）。必须在消息循环里做，不能留在 ActivateEx 栈内：
/// Deactivate 故意不 Unadvise（规避 Chromium 重入崩溃），再次激活时 msctf 里
/// 残留的旧注册占坑会让内联 Advise 撞 CONNECT_E_ADVISELIMIT (0x80040201)，
/// 旧代码只打日志不自愈 → 切回哒哒后按键永远进不了 TSF（中文模式打不出中文）。
const WM_DADA_HEAL_KEYSINK: u32 = WM_APP + 0x302;
/// 【v390】低级键盘钩子线程 → TSF 线程：组词中按 Ctrl+Space 切英文。
/// 组词要上屏/清掉、引擎要 SetAsciiMode，这些只能在 TSF 线程做（钩子线程只
/// 有一个纯原子标志，直接翻会留下"看着切了、组词还在"的半截状态）。
const WM_DADA_CSPACE_TOGGLE: u32 = WM_APP + 0x303;
/// 【v395】TSF 线程自己给自己投递：安排「残余拼音延迟写入」定时器。
const WM_DADA_RESIDUAL_SYNC: u32 = WM_APP + 0x304;
/// 残余拼音延迟写入定时器 id（消息窗专用）。
const RESIDUAL_TIMER_ID: usize = 0xDA7A;
/// 延迟毫秒数：足够让 commit1/commit2 两个异步编辑会话先收尾。
const RESIDUAL_DELAY_MS: u32 = 40;
/// 三连空格时间窗（ms）。weasel 同值。
const TRIPLE_WINDOW_MS: u64 = 300;
/// 同一次按键的重复 Test 调用去重窗口（ms）。Word 类宿主会对同一次按键多次
/// 调 OnTestKeyDown（weasel 时代实测 Word 2010 x64），两次调用间隔仅微秒级，
/// 但可能跨越毫秒边界——只按「同一毫秒」判定会漏。
///
/// 【v217】50ms 太宽：手快的人连按三下空格，相邻两次真实按压可落到 40~50ms，
/// 中间那一下会被误判成「重复 Test」丢掉 ⇒ 永远凑不满 3 次 = 三空格彻底失效。
/// 收窄到 15ms：仍远大于重复 Test 的微秒级间隔，又不会吃掉真实连按。
const DUP_TEST_WINDOW_MS: u64 = 15;

// ---------- 三连空格计数（OnTestKeyDown 路径，仅 TSF 线程触碰） ----------

/// 300ms 窗内的连续空格次数。
static SPACE_COUNT: AtomicU32 = AtomicU32::new(0);
/// 上一次空格时间戳（ms）。
static LAST_SPACE_MS: AtomicU64 = AtomicU64::new(0);
/// 上一次 OnTestKeyDown 的时间戳（ms）：同毫秒=同一次按键的重复 Test 调用
/// （Word 等宿主实测会对同一次按键多次调 OnTestKeyDown，不去重会把两次
/// 真实按压误计成三连）。
static LAST_TEST_MS: AtomicU64 = AtomicU64::new(0);
/// 同毫秒重复 Test 时沿用的认领决策。
static TEST_CLAIM_CACHED: AtomicBool = AtomicBool::new(false);
/// 第三次空格已认领、待 handle_key 消费（一次性）。
static TRIPLE_SPACE_ARMED: AtomicBool = AtomicBool::new(false);

// ---------- 翻译流程状态（阶段机） ----------

/// 0=空闲 1=读会话已派发 2=后台翻译中 3=替换会话已派发。
static TRANSLATE_STAGE: AtomicU32 = AtomicU32::new(0);
/// 触发时的焦点 DocumentMgr 身份（读写/替换时复核焦点未变）。
static TRIGGER_DOC_ID: AtomicU64 = AtomicU64::new(0);
/// 待翻译源文本 / 翻译结果（纯 String，可安全跨线程）。
static TRANSLATE_SOURCE: Mutex<String> = Mutex::new(String::new());
static TRANSLATE_RESULT: Mutex<String> = Mutex::new(String::new());
/// 消息窗口 HWND（.0 裸值）。仅 TSF 线程创建/销毁/读取。
static MSG_HWND: AtomicUsize = AtomicUsize::new(0);

/// OnTestKeyDown 的空格计数入口。
///
/// 返回 `Some(claim)` = 本键由三空格逻辑接管（`true` 认领并吞键 / `false`
/// 放行）；返回 `None` = 前两次空格，调用方走通用按键路径（未组词时空格
/// 本来就会被放行成正文空格）。
///
/// 【为何在 OnTestKeyDown 计数而不是 OnKeyDown】认领决策只能在 Test 阶段做
/// （msctf 只对 Test 认领的键调 OnKeyDown）；而重复 Test 调用靠 50ms 窗口
/// 去重（见 `DUP_TEST_WINDOW_MS`）——同一次按键的多次 Test 间隔仅微秒级，
/// 真实的人类两次按压不可能落在 50ms 内。
pub(crate) fn note_space_test(now: u64) -> Option<bool> {
    let last_test = LAST_TEST_MS.load(Ordering::SeqCst);
    if last_test != 0 && now >= last_test && now - last_test < DUP_TEST_WINDOW_MS {
        // 同一次按键的重复 Test：沿用首次决策，不重复计数
        return Some(TEST_CLAIM_CACHED.load(Ordering::SeqCst));
    }
    LAST_TEST_MS.store(now, Ordering::SeqCst);
    let last = LAST_SPACE_MS.load(Ordering::SeqCst);
    let count = if last != 0 && now.saturating_sub(last) < TRIPLE_WINDOW_MS {
        SPACE_COUNT.fetch_add(1, Ordering::SeqCst) + 1
    } else {
        SPACE_COUNT.store(1, Ordering::SeqCst);
        1
    };
    LAST_SPACE_MS.store(now, Ordering::SeqCst);
    if count < 3 {
        // 新的一次空格开始：作废可能残留的 armed（见 take_triple_space_armed）
        TRIPLE_SPACE_ARMED.store(false, Ordering::SeqCst);
        TEST_CLAIM_CACHED.store(false, Ordering::SeqCst);
        // 【v217 诊断】只记每次三连的第一下：用来区分「OnTestKeyDown 压根没收到
        // 空格」和「收到了但后面被去重/门控吃掉」——日志里没有这行就说明宿主
        // 没给我们 Test 回调（或用的是旧 DLL）。
        if count == 1 {
            dlog("space-test begin");
        }
        return None;
    }
    SPACE_COUNT.store(0, Ordering::SeqCst);
    let claim = crate::config::setting_on("QuickTranslate");
    TEST_CLAIM_CACHED.store(claim, Ordering::SeqCst);
    if claim {
        TRIPLE_SPACE_ARMED.store(true, Ordering::SeqCst);
        dlog("TRIPLE-SPACE armed: 3rd space claimed");
    } else {
        dlog("TRIPLE-SPACE: QuickTranslate off -> 3rd space passes through");
    }
    Some(claim)
}

/// 任何真实按键交付（OnKeyDown → handle_key）时调用。
/// 非空格键清掉可能残留的 armed：msctf 可能吞掉已认领的键却不送 OnKeyDown
/// （键盘开合翻转时实测存在），残留 armed 若被后续某个空格消费会莫名其妙
/// 触发翻译——任何其他键的交付都证明那一波空格事件已经结束。
pub(crate) fn note_key_delivered(vkey: u32) {
    if vkey != 0x20 {
        TRIPLE_SPACE_ARMED.store(false, Ordering::SeqCst);
    }
}

/// 消费 armed 标志（一次性）。仅 handle_key 在「无修饰键的空格」上调用。
pub(crate) fn take_triple_space_armed() -> bool {
    TRIPLE_SPACE_ARMED.swap(false, Ordering::SeqCst)
}

// ---------- 触发与阶段机 ----------

/// 第三次空格：启动「读全文 → 在线翻译 → 替换」流程。
/// 跑在 TSF 线程（handle_key 内）。已认领的键无论成败都由调用方吞掉。
pub(crate) fn on_triple_space(this: &crate::tsf::DadaTsf) {
    dlog("TRIPLE-SPACE trigger");
    if TRANSLATE_STAGE.load(Ordering::SeqCst) != 0 {
        dlog("TRIPLE-SPACE: in-flight, ignore");
        return;
    }
    let doc_id = crate::tsf::current_focus_doc_id();
    if doc_id == 0 {
        dlog("TRIPLE-SPACE FAIL: no focus context");
        return;
    }
    TRIGGER_DOC_ID.store(doc_id, Ordering::SeqCst);
    TRANSLATE_STAGE.store(1, Ordering::SeqCst);
    if ensure_msg_window().is_none() {
        dlog("TRIPLE-SPACE FAIL: msg window");
        TRANSLATE_STAGE.store(0, Ordering::SeqCst);
        return;
    }
    // 读会话（异步派发，闭包在 TSF 线程消息循环内执行）
    this.request_edit_session(|ec| {
        dlog(&format!("TRIPLE-SPACE read session ec={ec:#x}"));
        if !focus_unchanged() {
            abort("focus changed before read");
            return;
        }
        let Some(ctx) = crate::tsf::self_ctx() else {
            abort("no ctx (read)");
            return;
        };
        let start = match unsafe { ctx.GetStart(ec) } {
            Ok(r) => r,
            Err(e) => {
                abort(&format!("GetStart err {e:?}"));
                return;
            }
        };
        let end = match unsafe { ctx.GetEnd(ec) } {
            Ok(r) => r,
            Err(e) => {
                abort(&format!("GetEnd err {e:?}"));
                return;
            }
        };
        let full = start.clone();
        if let Err(e) = unsafe { full.ShiftEndToRange(ec, &end, TF_ANCHOR_END) } {
            abort(&format!("ShiftEndToRange err {e:?}"));
            return;
        }
        // 范围探针：full 两端还能否移动。0 = 已贴住文档边界（range 拼对了）；
        // 非 0 = full 并不是全文（ShiftEndToRange 在该宿主没生效）。
        {
            let mut fwd = 0i32;
            let mut back = 0i32;
            let c1 = full.clone();
            let _ = unsafe { c1.ShiftEnd(ec, 100000, &mut fwd, std::ptr::null()) };
            let c2 = full.clone();
            let _ = unsafe { c2.ShiftStart(ec, -100000, &mut back, std::ptr::null()) };
            dlog(&format!(
                "TRIPLE-SPACE range probe: end can fwd {fwd}, start can back {back}"
            ));
        }
        // 读法 A：TF_TF_MOVESTART 分块读（weasel 同法；MSDN 语义=读毕推起点）
        let mut text = read_range_text(&full, ec, TF_TF_MOVESTART, "A/movestart");
        // 读法 B：dwflags=0 单发（个别宿主文本存储不认 MOVESTART 直接报错）
        if text.trim().is_empty() {
            text = read_range_text(&full, ec, 0, "B/flags0");
        }
        // 读法 D：直接读 GetStart 的 range（MSDN 说是空 range，但个别宿主
        // 实现成全文 range；零成本，排在 C 前面）
        if text.trim().is_empty() {
            text = read_range_text(&start, ec, 0, "D/startrange");
        }
        // 读法 C：从当前选区（或上下文起点）向两侧 ±4096 扩展——Shift 会夹在
        // 上下文边界，等价全文；A/B 都空时兜底（GetStart/GetEnd 语义异常的宿主）
        if text.trim().is_empty() {
            let mut sel = [TF_SELECTION::default()];
            let mut fetched = 0u32;
            let base = match unsafe { ctx.GetSelection(ec, TF_DEFAULT_SELECTION, &mut sel, &mut fetched) } {
                Ok(_) if fetched > 0 => match (*sel[0].range).clone() {
                    Some(r) => r,
                    None => start.clone(),
                },
                _ => start.clone(),
            };
            let mut moved_s = 0i32;
            let mut moved_e = 0i32;
            let _ = unsafe { base.ShiftStart(ec, -4096, &mut moved_s, std::ptr::null()) };
            let _ = unsafe { base.ShiftEnd(ec, 4096, &mut moved_e, std::ptr::null()) };
            dlog(&format!(
                "TRIPLE-SPACE read[C] shift moved start={moved_s} end={moved_e}"
            ));
            text = read_range_text(&base, ec, 0, "C/shiftexpand");
        }
        dlog(&format!(
            "TRIPLE-SPACE raw read: {} chars [{}]",
            text.chars().count(),
            preview(&text)
        ));
        // 裁剪首尾空白：前两次空格已插入正文，不 trim 会把它们一起翻进去/上屏
        let text = text.trim().to_string();
        if text.is_empty() {
            abort("empty/whitespace content");
            return;
        }
        let tgt = target_lang_for(&text);
        dlog(&format!(
            "TRIPLE-SPACE read src chars={} tgt={}",
            text.chars().count(),
            tgt
        ));
        *TRANSLATE_SOURCE.lock().unwrap_or_else(|e| e.into_inner()) = text.clone();
        TRANSLATE_STAGE.store(2, Ordering::SeqCst);
        let hwnd_raw = MSG_HWND.load(Ordering::SeqCst);
        // 后台线程只持有纯数据；HWND 以 usize 传递（windows::HWND 非 Send）
        // 源语言：读注册表 TranslateSrcLang（设置页「源语言」下拉；auto=自动检测），
        // 未设置/读失败回落 auto。target_lang_for 已保证 tgt 与文本方向相反。
        let src = crate::config::string("TranslateSrcLang")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "auto".to_string());
        std::thread::spawn(move || {
            let result =
                ime_core::decoder::translate::translate_online(&text, &src, &tgt).unwrap_or_default();
            dlog(&format!(
                "TRIPLE-SPACE online done res chars={}",
                result.chars().count()
            ));
            *TRANSLATE_RESULT.lock().unwrap_or_else(|e| e.into_inner()) = result;
            let hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);
            let posted = unsafe {
                PostMessageW(Some(hwnd), WM_DADA_TRANSLATE_DONE, WPARAM(0), LPARAM(0))
            };
            if posted.is_err() {
                // 窗口已毁（Deactivate/切输入法）：直接收尾，别把 stage 卡在 2
                dlog("TRIPLE-SPACE: msg window gone before post -> finish");
                TRANSLATE_STAGE.store(0, Ordering::SeqCst);
            }
        });
    });
}

/// 消息窗口收到 WM_DADA_TRANSLATE_DONE（TSF 线程）：派发替换会话。
fn on_translate_done() {
    if TRANSLATE_STAGE.load(Ordering::SeqCst) != 2 {
        return;
    }
    if !focus_unchanged() {
        abort("focus changed before replace");
        return;
    }
    let result = TRANSLATE_RESULT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    if result.trim().is_empty() {
        // 翻译失败：保留原文（weasel 同策略）
        abort("empty result, keep original");
        return;
    }
    TRANSLATE_STAGE.store(3, Ordering::SeqCst);
    let Some(tsf) = crate::tsf::current_dada() else {
        abort("no tsf (replace)");
        return;
    };
    tsf.request_edit_session(move |ec| {
        if !focus_unchanged() {
            abort("focus changed in replace");
            return;
        }
        let Some(ctx) = crate::tsf::self_ctx() else {
            abort("no ctx (replace)");
            return;
        };
        let Some(range) = full_context_range(&ctx, ec) else {
            abort("no range (replace)");
            return;
        };
        let wide: Vec<u16> = result.encode_utf16().collect();
        match unsafe { range.SetText(ec, 0, &wide) } {
            Ok(_) => dlog(&format!("TRIPLE-SPACE replace ok chars={}", wide.len())),
            Err(e) => {
                dlog(&format!("TRIPLE-SPACE SetText ERR {e:?}"));
                abort("SetText fail");
                return;
            }
        }
        // 光标落到替换内容末尾
        let _ = unsafe { range.Collapse(ec, TF_ANCHOR_END) };
        let new_sel = [TF_SELECTION {
            range: core::mem::ManuallyDrop::new(Some(range)),
            style: TF_SELECTIONSTYLE {
                ase: TF_AE_END,
                fInterimChar: false.into(),
            },
        }];
        let _ = unsafe { ctx.SetSelection(ec, &new_sel) };
        // 整框替换后不应再留候选/联想窗
        if let Some(cw) = tsf.cand.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            let _ = cw.hide();
        }
        TRANSLATE_STAGE.store(0, Ordering::SeqCst);
        dlog("TRIPLE-SPACE flow done");
    });
}

/// 焦点仍是触发时那个 DocumentMgr（0=拿不到身份，一律视为"变了"，走安全侧）。
fn focus_unchanged() -> bool {
    let cur = crate::tsf::current_focus_doc_id();
    cur != 0 && cur == TRIGGER_DOC_ID.load(Ordering::SeqCst)
}

/// 放弃整个流程并回到空闲（保留原文，不写任何文本）。
fn abort(reason: &str) {
    dlog(&format!("TRIPLE-SPACE abort: {reason}"));
    TRANSLATE_STAGE.store(0, Ordering::SeqCst);
}

// ---------- 翻译方向 ----------

/// 语言码归一：小写、去区域后缀，cn→zh；空 → en。
fn norm_lang(code: &str) -> String {
    let s = code.trim().to_ascii_lowercase();
    let base = s.split(['-', '_']).next().unwrap_or("");
    match base {
        "" => "en".to_string(),
        "cn" | "zh" => "zh".to_string(),
        other => other.to_string(),
    }
}

/// 含 CJK（基本区 + 扩展 A）→ 中文，按设置页目标语言翻译（目标配成 zh 时
/// 兜底 en，避免 zh→zh 无意义）；不含 CJK（英文等）→ 翻成中文。
/// 与 weasel「自动判方向」一致，只是中文侧尊重用户的 TranslateTargetLang。
fn target_lang_for(text: &str) -> String {
    let has_cjk = text
        .chars()
        .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c) || ('\u{3400}'..='\u{4DBF}').contains(&c));
    if has_cjk {
        let tgt = norm_lang(&crate::config::string("TranslateTargetLang").unwrap_or_default());
        if tgt == "zh" {
            "en".to_string()
        } else {
            tgt
        }
    } else {
        "zh".to_string()
    }
}

// ------------ 编辑会话工具 ------------

/// 取焦点上下文全文范围（GetStart..GetEnd，与 weasel CTranslateReadSession 同）。
fn full_context_range(ctx: &ITfContext, ec: u32) -> Option<ITfRange> {
    let start = unsafe { ctx.GetStart(ec) }.ok()?;
    let end = unsafe { ctx.GetEnd(ec) }.ok()?;
    let range = start.clone();
    unsafe { range.ShiftEndToRange(ec, &end, TF_ANCHOR_END) }.ok()?;
    Some(range)
}

/// 分块读范围文本（带诊断与翻车保护）。
///
/// `flags` 传 `TF_TF_MOVESTART` 时每读完一块 range 起点自动后移（MSDN 语义：
/// "Start anchor of the range is advanced to the position after the last
/// character returned"），循环直到不足一块——weasel 同款全文读法（cchMax=0
/// 查长度不可靠恒返回 0，weasel 实测）。个别宿主的文本存储不认 MOVESTART
/// （直接返回错误或压根不推起点），由调用方换 flags=0 单发读兜底。
///
/// 翻车保护：① 每块记录 HRESULT 与 got，失败即停；② 宿主忽略 MOVESTART 时
/// 本块与上一块完全相同 → 停且不入栈（否则死循环刷同一段）；③ 块数上限 8
/// （4096 字符，与 translate_online 的上限对齐）。
fn read_range_text(range: &ITfRange, ec: u32, flags: u32, tag: &str) -> String {
    let mut text = String::new();
    let mut buf = [0u16; 512];
    let mut prev_chunk = String::new();
    for round in 0..8 {
        // pcch 预设为容量：MSDN 说是纯出参，但个别宿主文本存储按 in/out 读
        // （初始 0 会被当成"容量 0"，一个字符都不写回——v213 实测三连读全 0）
        let mut got = buf.len() as u32;
        match unsafe { range.GetText(ec, flags, &mut buf, &mut got) } {
            Ok(_) => {}
            Err(e) => {
                dlog(&format!("TRIPLE-SPACE read[{tag}] round{round} GetText err {e:?}"));
                break;
            }
        }
        let n = (got as usize).min(buf.len());
        let chunk = String::from_utf16_lossy(&buf[..n]);
        dlog(&format!("TRIPLE-SPACE read[{tag}] round{round} got={n}"));
        if n == buf.len() && chunk == prev_chunk {
            // 同一段又读了一遍 = 宿主没推起点，再读也是重复
            dlog(&format!("TRIPLE-SPACE read[{tag}] host ignores MOVESTART, stop"));
            break;
        }
        prev_chunk = chunk.clone();
        text.push_str(&chunk);
        if n < buf.len() {
            break;
        }
    }
    text
}

/// 诊断用：文本前 48 字符预览（空白/控制字符转义可见）。
fn preview(s: &str) -> String {
    s.chars()
        .take(48)
        .map(|c| {
            if c.is_control() || c.is_whitespace() {
                format!("\\u{{{:x}}}", c as u32)
            } else {
                c.to_string()
            }
        })
        .collect()
}

// ------------ 消息窗口（后台线程 → TSF 线程的回跳） ------------

unsafe extern "system" fn translate_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_DADA_TRANSLATE_DONE {
        on_translate_done();
        return LRESULT(0);
    }
    // 【v386】单例 UI 进程 dada_ui.exe 发来的手写上屏文字（WM_COPYDATA）。
    // 会在每个宿主进程的消息窗各走一遍；只有当前前台宿主（foreground_is_ime_host
    // 且持有焦点上下文）返回 1，UI 进程收到成功即停。
    if msg == WM_COPYDATA {
        if lparam.0 == 0 {
            return LRESULT(0);
        }
        let cds = &*(lparam.0 as *const windows::Win32::System::DataExchange::COPYDATASTRUCT);
        if cds.dwData != ime_core::ui_protocol::COPYDATA_COMMIT_MAGIC {
            return LRESULT(0);
        }
        if cds.lpData.is_null() || cds.cbData == 0 || cds.cbData > 4096 {
            return LRESULT(0);
        }
        let bytes = std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize);
        let Ok(text) = std::str::from_utf8(bytes) else {
            return LRESULT(0);
        };
        let ok = crate::tsf::commit_from_ui_bridge(text);
        dlog(&format!("v386 WM_COPYDATA ui commit ok={ok} text={text:?}"));
        return LRESULT(if ok { 1 } else { 0 });
    }
    // 【v330】钩子线程发来的「重画语言栏」请求：这里在 TSF 线程上，
    // `refresh_text()` 拿 ITfLangBarItemSink 指针调 OnUpdate 才是安全的。
    if msg == WM_DADA_LANGBAR_REFRESH {
        crate::lang_bar::refresh_text();
        return LRESULT(0);
    }
    // 【v389】ActivateEx 内联注册 KeyEventSink 失败的延迟自愈：此刻已退出
    // ActivateEx 调用栈，走与焦点回调同一条「Unadvise 清坑 + 重试」路径。
    if msg == WM_DADA_HEAL_KEYSINK {
        crate::tsf::heal_key_sink_posted();
        return LRESULT(0);
    }
    // 【v390】钩子线程按下的组词中 Ctrl+Space：在 TSF 线程上提交残余拼音 + 切英文。
    if msg == WM_DADA_CSPACE_TOGGLE {
        crate::tsf::cspace_toggle_from_hook_posted();
        return LRESULT(0);
    }
    // 【v395】残余拼音延迟写入：先用 40ms 单次定时器等 commit1/commit2 收尾。
    if msg == WM_DADA_RESIDUAL_SYNC {
        let _ = SetTimer(Some(hwnd), RESIDUAL_TIMER_ID, RESIDUAL_DELAY_MS, None);
        return LRESULT(0);
    }
    if msg == WM_TIMER && wparam.0 == RESIDUAL_TIMER_ID {
        let _ = KillTimer(Some(hwnd), RESIDUAL_TIMER_ID);
        crate::tsf::run_pending_residual_sync();
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// 确保消息窗口存在（HWND_MESSAGE 型，创建在 TSF 线程上，由宿主消息循环派发）。
fn ensure_msg_window() -> Option<HWND> {
    let cur = MSG_HWND.load(Ordering::SeqCst);
    if cur != 0 {
        return Some(HWND(cur as *mut core::ffi::c_void));
    }
    unsafe {
        // GetModuleHandleW 给 HMODULE，WNDCLASSEXW/CreateWindowExW 要 HINSTANCE（同底层值）
        let hinst = HINSTANCE(GetModuleHandleW(None).unwrap_or_default().0);
        let class_name: Vec<u16> = "DadaTranslateMessageWindow"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: WNDCLASS_STYLES(0),
            lpfnWndProc: Some(translate_wnd_proc),
            hInstance: hinst,
            lpszClassName: windows::core::PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        // 同类重复注册返回 0（ERROR_CLASS_ALREADY_EXISTS）：进程内多 TSF 实例
        // 共享同一窗口类（候选窗 v45 同款处理），不当失败，继续建窗。
        let _ = RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            windows::core::PCWSTR(class_name.as_ptr()),
            windows::core::PCWSTR::null(),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(hinst),
            None,
        )
        .ok()?;
        MSG_HWND.store(hwnd.0 as isize as usize, Ordering::SeqCst);
        dlog("TRIPLE-SPACE msg window created");
        Some(hwnd)
    }
}

/// 【v330】Activate 时在 TSF 线程上预建消息窗口。
///
/// 这条窗口是「钩子线程 → TSF 线程」的唯一回跳通道。必须**在 TSF 线程上**建：
/// 若等钩子线程来建，wndproc 就绑在钩子线程的消息循环上，跨单元调
/// `ITfLangBarItemSink` 反而更危险。
pub(crate) fn prepare_msg_window() {
    let _ = ensure_msg_window();
}

/// 【v330】低级键盘钩子线程：请求 TSF 线程重画语言栏中英图标。
///
/// 窗口不存在（未 Activate / 已 Deactivate）就直接放弃 —— 绝不在钩子线程
/// 现建窗口，也不直接摸 sink 指针。下次焦点变化时语言栏本来就会重画。
pub(crate) fn post_langbar_refresh() {
    let raw = MSG_HWND.load(Ordering::SeqCst);
    if raw == 0 {
        return;
    }
    unsafe {
        let _ = PostMessageW(
            Some(HWND(raw as *mut core::ffi::c_void)),
            WM_DADA_LANGBAR_REFRESH,
            WPARAM(0),
            LPARAM(0),
        );
    }
}

/// 【v389】投递「自愈 KeyEventSink 注册」请求（TSF 线程，ActivateEx 栈内调用）。
/// 窗口不存在（未 Activate / 已 Deactivate）返回 false，由调用方决定是否兜底。
pub(crate) fn post_heal_key_sink() -> bool {
    let raw = MSG_HWND.load(Ordering::SeqCst);
    if raw == 0 {
        return false;
    }
    unsafe {
        PostMessageW(
            Some(HWND(raw as *mut core::ffi::c_void)),
            WM_DADA_HEAL_KEYSINK,
            WPARAM(0),
            LPARAM(0),
        )
        .is_ok()
    }
}

/// 【v390】钩子线程：请求 TSF 线程处理「组词中按 Ctrl+Space」。
/// 返回 false = 消息窗不存在（未 Activate），调用方自行兜底。
pub(crate) fn post_cspace_toggle() -> bool {
    let raw = MSG_HWND.load(Ordering::SeqCst);
    if raw == 0 {
        return false;
    }
    unsafe {
        PostMessageW(
            Some(HWND(raw as *mut core::ffi::c_void)),
            WM_DADA_CSPACE_TOGGLE,
            WPARAM(0),
            LPARAM(0),
        )
        .is_ok()
    }
}

/// 【v395】请求 TSF 线程在 commit 收尾后延迟写入残余拼音。
/// 返回 false = 消息窗不存在（未 Activate），调用方走立即写入兜底。
pub(crate) fn post_residual_sync() -> bool {
    let raw = MSG_HWND.load(Ordering::SeqCst);
    if raw == 0 {
        return false;
    }
    unsafe {
        PostMessageW(
            Some(HWND(raw as *mut core::ffi::c_void)),
            WM_DADA_RESIDUAL_SYNC,
            WPARAM(0),
            LPARAM(0),
        )
        .is_ok()
    }
}

/// Deactivate 时调用：销毁消息窗口并作废飞行中的流程。
/// 飞行中（读/翻译/替换）必须显式收尾——否则 stage 卡在非 0，之后所有三连
/// 空格都被「in-flight」挡掉；且焦点马上要变，替换阶段的复核必失败。
pub(crate) fn shutdown_for_deactivate() {
    let raw = MSG_HWND.swap(0, Ordering::SeqCst);
    if raw != 0 {
        let hwnd = HWND(raw as *mut core::ffi::c_void);
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        dlog("TRIPLE-SPACE msg window destroyed");
    }
    if TRANSLATE_STAGE.swap(0, Ordering::SeqCst) != 0 {
        dlog("TRIPLE-SPACE: deactivate aborts in-flight");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 计数静态是进程级共享的：测试必须串行（cargo 默认多线程并行跑）。
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    fn reset() {
        SPACE_COUNT.store(0, Ordering::SeqCst);
        LAST_SPACE_MS.store(0, Ordering::SeqCst);
        LAST_TEST_MS.store(0, Ordering::SeqCst);
        TEST_CLAIM_CACHED.store(false, Ordering::SeqCst);
        TRIPLE_SPACE_ARMED.store(false, Ordering::SeqCst);
        TRANSLATE_STAGE.store(0, Ordering::SeqCst);
        TRIGGER_DOC_ID.store(0, Ordering::SeqCst);
    }

    #[test]
    fn triple_space_arms_third_press() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let t = 1_000_000u64;
        assert_eq!(note_space_test(t), None, "第 1 次");
        assert_eq!(note_space_test(t + 120), None, "第 2 次");
        let third = note_space_test(t + 240);
        // QuickTranslate 注册表默认开；若用户关了三空格逻辑这里应为 Some(false)
        assert_eq!(third, Some(true), "第 3 次应认领（QuickTranslate 默认开）");
        assert!(take_triple_space_armed(), "第 3 次必须 armed");
        assert!(!take_triple_space_armed(), "armed 一次性");
    }

    #[test]
    fn slow_presses_never_trigger() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let t = 2_000_000u64;
        assert_eq!(note_space_test(t), None);
        assert_eq!(note_space_test(t + 400), None, "超 300ms 窗 → 重新计数");
        assert_eq!(note_space_test(t + 800), None);
        assert!(!TRIPLE_SPACE_ARMED.load(Ordering::SeqCst));
    }

    #[test]
    fn duplicate_test_calls_do_not_double_count() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let t = 3_000_000u64;
        assert_eq!(note_space_test(t), None, "第 1 次真实按下");
        assert_eq!(
            note_space_test(t + 5),
            Some(false),
            "5ms 后的重复 Test（Word 类宿主）不得重复计数，沿用不认领"
        );
        assert_eq!(note_space_test(t + 100), None, "第 2 次真实按下");
        assert_eq!(note_space_test(t + 105), Some(false), "重复 Test");
        assert_eq!(note_space_test(t + 200), Some(true), "第 3 次真实按下才触发");
    }

    #[test]
    fn stale_armed_cleared_by_other_key() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let t = 4_000_000u64;
        note_space_test(t);
        note_space_test(t + 50);
        note_space_test(t + 100);
        assert!(TRIPLE_SPACE_ARMED.load(Ordering::SeqCst));
        note_key_delivered(0x41); // 用户改按 A：陈旧 armed 必须清掉
        assert!(!TRIPLE_SPACE_ARMED.load(Ordering::SeqCst));
        assert!(!take_triple_space_armed());
    }

    #[test]
    fn fresh_space_clears_stale_armed() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let t = 5_000_000u64;
        note_space_test(t);
        note_space_test(t + 50);
        note_space_test(t + 100);
        assert!(TRIPLE_SPACE_ARMED.load(Ordering::SeqCst));
        // armed 未被消费（msctf 吞键不送 OnKeyDown），很久后用户又按空格
        let t2 = t + 60_000;
        assert_eq!(note_space_test(t2), None, "新时间窗重新计数");
        assert!(
            !TRIPLE_SPACE_ARMED.load(Ordering::SeqCst),
            "新空格必须清掉陈旧 armed"
        );
    }

    #[test]
    fn target_lang_direction() {
        // 中文 → 设置页目标语言（且绝不可能是 zh，避免 zh→zh）
        let zh = target_lang_for("你好世界");
        assert!(!zh.is_empty(), "中文目标语言不能为空");
        assert_ne!(zh, "zh", "中文输入的目标语言不能是 zh 自身");
        // 英文 → 中文
        assert_eq!(target_lang_for("hello world"), "zh");
        assert_eq!(target_lang_for("comfyui workflow"), "zh");
    }

    #[test]
    fn norm_lang_maps_regions() {
        assert_eq!(norm_lang("EN"), "en");
        assert_eq!(norm_lang("zh-CN"), "zh");
        assert_eq!(norm_lang("cn"), "zh");
        assert_eq!(norm_lang("ja"), "ja");
        assert_eq!(norm_lang(""), "en");
    }
}
