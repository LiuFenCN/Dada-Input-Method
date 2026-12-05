//! 系统语言栏「中/英」状态按钮（ITfLangBarItemButton）— v73 weasel 式重写
//!
//! 【v73 根因修复】按钮 guidItem 必须用系统保留 GUID_LBI_INPUTMODE
//! {2C77A81E-41CC-4178-A3A7-5F8A987568E6}（weasel Globals.cpp 同款）：
//! Win8+ 任务栏「输入指示」只渲染该 GUID 的 item；自定义 GUID 只进
//! Win10/11 默认隐藏的旧式浮动语言栏（v63-v72 按钮不可见的根因）。
//! 对照 PIME/LibIME2 复刻（Win11 实测稳定；weasel 同写法自身也消失 issue #1682）：
//! - dwStyle = BTN_BUTTON（无 BTN_MENU/SHOWNINTRAY，v94）
//! - GetIcon 返回真 HICON，且每次 CopyIcon（MSDN：调用方负责 DestroyIcon；
//!   weasel 用 LR_SHARED 让 DestroyIcon 变 no-op。v104：缓存原句柄直接返回
//!   会被系统销毁 → 后续 GetIcon 悬空 → 按钮图标渲染失败被任务栏丢掉）
//! - Activate 新建+AddItem / Deactivate RemoveItem（v95 正统生命周期，
//!   重新 AddItem 才能重建 ctfmon 订阅；reuse Show 翻转有死缓存不渲染）
//! - 中英状态写 GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION 的 NATIVE 位
//!   （weasel _UpdateLanguageBar 同款，任务栏状态显示的另一半真相）
//! - v104: weasel _InitCompartment 同款 —— 常驻 OPENCLOSE / CONVERSION
//!   compartment sink。切走再切回时微软拼音/英文会把共享 OPENCLOSE 写成 0，
//!   任务栏输入指示器随即隐藏 INPUTMODE 项；sink 收到变更立刻强写回 1
//!   并 OnUpdate，是「按钮能保持」的另一半真相（仅 Activate 期写一次不够）。
//! - 左键翻转 SHARED_ASCII + fire-and-forget 通知 daemon（v57 铁律：回调线程零阻塞 I/O）
//! - 右键 ITfMenu「设置…」→ 启动 ime_settings.exe

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::Mutex;
use windows::core::{implement, BSTR, ComObject, GUID, HRESULT, IUnknown, Interface, PCWSTR, Ref, BOOL, Result};
use windows::Win32::Foundation::{COLORREF, E_FAIL, E_POINTER, POINT, RECT};
// 【修复切窗口变英文】需要 GetAsyncKeyState 判断 Ctrl 是否物理按住
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL};
use windows::Win32::Graphics::Gdi::{
    self, CreateBitmap, CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject,
    DrawTextW, GetDC, ReleaseDC, SelectObject, SetBkMode, SetTextColor, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH,
    DIB_RGB_COLORS, DT_CENTER, DT_SINGLELINE, DT_VCENTER, HBITMAP, HDC,
    NONANTIALIASED_QUALITY, OUT_DEFAULT_PRECIS, TRANSPARENT,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::System::Variant::{VARIANT, VT_I4};
use windows::Win32::UI::TextServices::*;
use windows::Win32::UI::WindowsAndMessaging::{
    CopyIcon, CreateIconIndirect, GetForegroundWindow, GetWindowThreadProcessId, HICON,
    ICONINFO, IMAGE_ICON, LR_DEFAULTCOLOR, LR_LOADFROMFILE, LoadImageW,
};

use crate::register::CLSID_TEXT_SERVICE;
use crate::tsf::{dlog, send_ascii_fire_and_forget};

/// 语言栏项 guidItem（v91：回归 weasel 正统 GUID_LBI_INPUTMODE）。
///
/// 【v91 铁律（推翻 v86/v89 假说）】任务栏「输入指示」对声明
/// SYSTRAYSUPPORT 的 TIP，只渲染 guidItem == GUID_LBI_INPUTMODE 的
/// 语言栏项（微软拼音/weasel 同款，动态中英图标靠它）。v86「INPUTMODE
/// 不渲染」是在脏环境（十几进程驻留 8 版旧 DLL、全部注册同一
/// (CLSID, INPUTMODE)，ctfmon 跨进程聚合冲突）下的误判；v89 随机
/// GUID + 干净环境仍不显示，恰证系统只认 INPUTMODE——「干净环境 +
/// 固定 INPUTMODE」此前从未测过，v91 补测。多进程各自 AddItem 同一
/// (CLSID, INPUTMODE) 由 ctfmon 聚合，与 weasel 实际行为一致。
unsafe fn fresh_item_guid() -> GUID {
    GUID_LBI_INPUTMODE
}

/// AdviseSink 固定 cookie（weasel LANGBARITEMSINK_COOKIE 同款）
const LBI_SINK_COOKIE: u32 = 0x42424242;
/// 右键菜单项 id
const MENU_ID_SETTINGS: u32 = 1;
/// CONNECT_E_* 系列 HRESULT
const CONNECT_E_CANNOTCONNECT: HRESULT = HRESULT(-2147220990); // 0x80040202
const CONNECT_E_ADVISELIMIT: HRESULT = HRESULT(-2147221164); // 0x80040154
const CONNECT_E_NOCONNECTION: HRESULT = HRESULT(-2147221163); // 0x80040155

/// 进程级中英状态（True=英文直通）。所有 DadaTsf 实例的 set_ascii 镜像写入，
/// 按钮 GetIcon/GetText 读它，OnClick 翻转它；daemon 是真值源，按键响应会持续同步。
pub static SHARED_ASCII: AtomicBool = AtomicBool::new(false);
/// OPENCLOSE 强制写失败后的待重试标志（见 ensure_keyboard_open 的说明）
pub static OPENCLOSE_PENDING: AtomicBool = AtomicBool::new(false);
/// OPENCLOSE 补写最近一次尝试时刻（ms）：键路径补写限频，避免每键都付 TSF 调用
static OPENCLOSE_LAST_TRY_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// OPENCLOSE 写失败累计次数（仅用于日志去重）
pub static OPENCLOSE_FAIL_LOG: AtomicU32 = AtomicU32::new(0);
/// 所有活跃实例的系统刷新回调（AdviseSink 存入 / UnadviseSink 移除）。
/// ITfLangBarItemSink 非 Send，存泄漏副本的裸指针（v63 同款防悬挂策略）。
static ACTIVE_SINKS: Mutex<Vec<usize>> = Mutex::new(Vec::new());
// 【v187】图标缓存移入 icon_for 内部（4 槽 = 中/英 × 深/浅），此处不再需要
// 原来的 ICON_ZH/ICON_EN 两枚 OnceLock —— 它们无法区分主题，且切主题后
// 缓存也不会失效。

/// 【v87】进程内长期持有的按钮接口。接口非 Send，但只在 TSF 回调线程被
/// Activate/Deactivate 触碰，断言安全。
/// 元素为 (线程 id, 语言栏项)：同一线程复用同一枚，绝不重复 AddItem。
struct SendItems(Vec<(u32, ITfLangBarItem)>);
unsafe impl Send for SendItems {}
static CURRENT: Mutex<SendItems> = Mutex::new(SendItems(Vec::new()));

/// Activate 期调用。
///
/// 【v95 生命周期：weasel/PIME 正统 Add/Remove】
///
/// v94 日志实证 reuse 路径死因：切回时 Show(true) + 系统完整查询
/// GetInfo/GetIcon/GetText 且 GetStatus=0 却不渲染——ctfmon 对
/// Show(false)→Show(true) 翻转有死缓存，且不再重新 AdviseSink（首次
/// AddItem 才订阅）。重新 AddItem 才能重建订阅与渲染状态。
/// v91 的 Add/Remove「失败」结论系多版本驻留污染（未重启电脑，旧版
/// DLL 驻留其他进程同名项干扰聚合），作废；weasel/PIME 正统即此路径。
/// 失活时 RemoveItem + 主动 UnadviseSink（系统 RemoveItem 不调它，
/// 需自行清理，否则 refresh_text 广播到死 sink）。
pub fn activate(tm: &ITfThreadMgr, cid: u32) -> bool {
    // 【v103 weasel 忠实复刻 _InitLanguageBar】
    // 用户实证：weasel（同为 in-proc DLL）在本机该功能是正常的 → in-proc
    // langbar button 路径在 Win11 是通的，此前 v89-v102 全部测试均在
    // 九版旧 DLL 驻留的污染环境下进行，结论作废。本版回到 weasel 原版
    // 生命周期：每激活 new 按钮 + AddItem + Show(TRUE)，失活 RemoveItem。
    unsafe {
        let tid = GetCurrentThreadId();
        set_conversion_compartment(tm, cid, SHARED_ASCII.load(Ordering::SeqCst));
        ensure_keyboard_open(tm, cid);
        // 同线程已有残留项（理论上 deactivate 已清，防御）：先移除
        deactivate(tm);
        let Ok(mgr) = tm.cast::<ITfLangBarItemMgr>() else {
            dlog("langbar activate: cast ITfLangBarItemMgr FAIL");
            return false;
        };
        let obj: ComObject<LangBarButton> = LangBarButton {
            sink: Mutex::new(None),
            leaked_raw: AtomicUsize::new(0),
            tm: Mutex::new(Some(tm.clone())),
            cid: AtomicU32::new(cid),
            status: AtomicU32::new(0),
            guid: fresh_item_guid(),
            tag: "哒哒",
        }
        .into();
        let com: ITfLangBarItem = obj.to_interface();
        match mgr.AddItem(&com) {
            Ok(()) => {
                // weasel: _pLangBarButton->Show(TRUE) —— 清 HIDDEN 位
                let _ = com.Show(true);
                CURRENT
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .0
                    .push((tid, com.clone()));
                // weasel _InitCompartment：挂 OPENCLOSE/CONVERSION 常驻 sink
                advise_compartment_sinks(tm, cid);
                dlog(&format!("langbar[v104 weasel-faithful] AddItem ok tid={tid}"));
                true
            }
            Err(e) => {
                dlog(&format!("langbar[v103] AddItem FAIL {e:?} tid={tid}"));
                false
            }
        }
    }
}

/// Deactivate 期调用：weasel _UninitLanguageBar 同款 —— RemoveItem + 释放对象。
pub fn deactivate(tm: &ITfThreadMgr) {
    unsafe {
        let tid = GetCurrentThreadId();
        let mut items = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
        let mine: Vec<ITfLangBarItem> = items
            .0
            .iter()
            .filter(|(t, _)| *t == tid)
            .map(|(_, i)| i.clone())
            .collect();
        items.0.retain(|(t, _)| *t != tid);
        drop(items);
        // 先摘 compartment sink（与按钮项独立，空列表也要摘，防重复 Advise 泄漏）
        unadvise_compartment_sinks(tm);
        if mine.is_empty() {
            return;
        }
        let Ok(mgr) = tm.cast::<ITfLangBarItemMgr>() else {
            return;
        };
        for it in mine {
            let _ = mgr.RemoveItem(&it);
            // v95 实证：系统 RemoveItem 时不调 UnadviseSink，需自行清理，
            // 否则 refresh_text 广播到死 sink。
            if let Ok(src) = it.cast::<ITfSource>() {
                let _ = src.UnadviseSink(LBI_SINK_COOKIE);
            }
        }
        dlog(&format!("langbar[v104] RemoveItem tid={tid}"));
    }
}

/// 写中英状态到 conversion compartment（weasel _UpdateLanguageBar 的 compartment 部分）。
/// 任务栏「输入指示」/系统 UI 读该值显示 中/英 状态。
pub fn set_conversion_compartment(tm: &ITfThreadMgr, cid: u32, ascii: bool) {
    unsafe {
        let Ok(cmgr) = tm.cast::<ITfCompartmentMgr>() else {
            return;
        };
        let Ok(comp) =
            cmgr.GetCompartment(&GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION)
        else {
            return;
        };
        // 读现值，只动 NATIVE 位（weasel 同款，不碰 FULLSHAPE 等其它位）
        let mut flags: u32 = TF_CONVERSIONMODE_NATIVE;
        if let Ok(cur) = comp.GetValue() {
            unsafe {
                if cur.Anonymous.Anonymous.vt == VT_I4 {
                    flags = cur.Anonymous.Anonymous.Anonymous.lVal as u32;
                }
            }
        }
        let next = if ascii {
            flags & !TF_CONVERSIONMODE_NATIVE
        } else {
            flags | TF_CONVERSIONMODE_NATIVE
        };
        if next == flags {
            return; // 值未变：不写，防 OnChange 自激
        }
        let mut v = VARIANT::default();
        unsafe {
            (*v.Anonymous.Anonymous).vt = VT_I4;
            (*v.Anonymous.Anonymous).Anonymous.lVal = next as i32;
        }
        match comp.SetValue(cid, &v) {
            Ok(()) => dlog(&format!(
                "conversion compartment -> native={} ({next:#x})",
                !ascii
            )),
            Err(e) => dlog(&format!("conversion compartment FAIL {e:?}")),
        }
    }
}

/// v92: 强制键盘「打开」状态（weasel Activate 的 _SetKeyboardOpen(TRUE) 同款）。
///
/// 【根因】任务栏输入指示器在线程 OPENCLOSE=0（键盘关闭）时隐藏
/// INPUTMODE 语言栏项。切走再切回时途经微软拼音/英文键盘会改写共享
/// compartment 把它写成 0 —— 首次激活（默认 1）能看到按钮，切走再
/// 切回后永不恢复。weasel 在 Activate 期强制写 1（WeaselTSF.cpp L156）
/// 并用 compartment sink 长期监视；此处先补 Activate 期强制打开。
///
/// 【v210 根因修复】本函数**绝不能在 OPENCLOSE 自己的 OnChange 回调里写**：
/// 实测该写约 4% 失败（E_UNEXPECTED，与系统并发写竞争），而失败后 msctf 对
/// 该线程的按键路由会 wedge——OnTestKeyDown 照常到、OnKeyDown 再也不来，
/// 用户表现为"突然打不出字（符号/字母全灭）"，只能重切输入法才恢复
/// （2026-10-19 Marvis 实测：toggle → write FAIL → 其后全量 testkdown-only）。
/// 因此 OnChange 里只标记待重试（见 handle_change），真正补写移到键路径的
/// `sync_keyboard_open`（非 compartment 回调，可安全写）。
pub fn ensure_keyboard_open(tm: &ITfThreadMgr, cid: u32) {
    if keyboard_open_value(tm) == Some(1) {
        // 已是打开状态：无需写，顺带清掉待重试标志
        OPENCLOSE_PENDING.store(false, Ordering::SeqCst);
        return;
    }
    force_keyboard_open(tm, cid);
}

/// 读线程 OPENCLOSE compartment 当前值（读失败/类型异常返回 None）。
fn keyboard_open_value(tm: &ITfThreadMgr) -> Option<i32> {
    unsafe {
        let cmgr = tm.cast::<ITfCompartmentMgr>().ok()?;
        let comp = cmgr.GetCompartment(&GUID_COMPARTMENT_KEYBOARD_OPENCLOSE).ok()?;
        let v = comp.GetValue().ok()?;
        if v.Anonymous.Anonymous.vt == VT_I4 {
            Some(v.Anonymous.Anonymous.Anonymous.lVal)
        } else {
            None
        }
    }
}

/// 强制写 OPENCLOSE=1。成功/失败都会更新 PENDING 与日志；返回是否写成功。
/// 限频由调用方负责（本函数不做限频）。
fn force_keyboard_open(tm: &ITfThreadMgr, cid: u32) -> bool {
    unsafe {
        let Ok(cmgr) = tm.cast::<ITfCompartmentMgr>() else {
            return false;
        };
        let Ok(comp) = cmgr.GetCompartment(&GUID_COMPARTMENT_KEYBOARD_OPENCLOSE) else {
            return false;
        };
        let mut v = VARIANT::default();
        (*v.Anonymous.Anonymous).vt = VT_I4;
        (*v.Anonymous.Anonymous).Anonymous.lVal = 1;
        match comp.SetValue(cid, &v) {
            Ok(()) => {
                OPENCLOSE_PENDING.store(false, Ordering::SeqCst);
                dlog("openclose compartment forced open");
                true
            }
            Err(e) => {
                // 【v192 附】此处 SetValue 会偶发 E_UNEXPECTED(0x8000FFFF)。
                // 实测成功 1867 次 / 失败 81 次（约 4%），且集中于**焦点切换附近**
                // —— 系统自己正在改写 OPENCLOSE，我们的写与之竞争被拒。
                // v210 起失败不再有放大效应（OnChange 不再重入写、键路径限频补写），
                // 只置待重试标志。
                OPENCLOSE_PENDING.store(true, Ordering::SeqCst);
                let n = OPENCLOSE_FAIL_LOG.fetch_add(1, Ordering::SeqCst) + 1;
                if n == 1 || n % 50 == 0 {
                    dlog(&format!(
                        "openclose compartment write FAIL (第 {n} 次，已置待重试) {e:?}"
                    ));
                }
                false
            }
        }
    }
}

/// 【v210】键路径（OnTestKeyDown）调用：核对键盘开合状态，关闭则限频补写。
///
/// 为什么认领前必须核对：OPENCLOSE=0（系统认为键盘关闭）时，msctf 会把
/// OnTestKeyDown 已认领的键**直接吞掉且不再调 OnKeyDown** —— 此时我方
/// 「中文态认领字母/符号」等于把键送进黑洞（Marvis 实测全键灭）。
/// 返回 true=键盘打开（可正常认领）；false=仍关闭（调用方应放行）。
///
/// 读值每键都做（廉价 GetValue）；写只在关闭态且距上次尝试 ≥300ms 时做。
pub fn sync_keyboard_open(tm: &ITfThreadMgr, cid: u32) -> bool {
    if keyboard_open_value(tm) == Some(1) {
        OPENCLOSE_PENDING.store(false, Ordering::SeqCst);
        return true;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let last = OPENCLOSE_LAST_TRY_MS.load(Ordering::SeqCst);
    if last != 0 && now.saturating_sub(last) < 300 {
        return false; // 距上次补写太近：本轮不写，直接按关闭处理
    }
    OPENCLOSE_LAST_TRY_MS.store(now, Ordering::SeqCst);
    if force_keyboard_open(tm, cid) {
        return true;
    }
    // 补写失败：再读一次，系统可能已自行恢复
    keyboard_open_value(tm) == Some(1)
}

/// 焦点回到本 TIP 窗口时：强制 Show+刷新（修复中英图标点走再点回消失）。
pub fn reshow_for_focus(tm: &ITfThreadMgr, cid: u32) {
    unsafe {
        // 【v369】前台不属于本进程 ⇒ 什么都不做，直接返回。
        //
        // 实测（Win11 记事本，pid=29000，2026-12-06 07:18:54）：
        //   用户点正文 → 正常获得焦点
        //   0.6s 后 前台变成 explorer 的 `TopLevelWindowForOverflowXamlIsland`
        //   （任务栏托盘溢出面板），记事本失焦，用户看到「等一下就丢输入状态」
        // 同一时刻本进程日志里正是 `CB[哒哒] Show(true)` + `langbar reshow_for_focus`。
        //
        // 机制：前台已切到任务栏时我们仍对语言栏项 Show(true)+OnUpdate，
        // 任务栏的 XAML 溢出面板被重新唤起并**再次抢前台** —— 正反馈，
        // 面板弹一次、我们 reshow 一次，直到用户手动点走。
        // 前台不是本进程的窗口时，语言栏状态本来也不该由我们刷新。
        let fg = GetForegroundWindow();
        if !fg.0.is_null() {
            let mut fgpid = 0u32;
            let _ = GetWindowThreadProcessId(fg, Some(&mut fgpid));
            if fgpid != 0 && fgpid != std::process::id() {
                dlog(&format!(
                    "langbar reshow_for_focus SKIPPED (foreground pid={fgpid} not ours)"
                ));
                return;
            }
        }
        let tid = GetCurrentThreadId();
        ensure_keyboard_open(tm, cid);
        set_conversion_compartment(tm, cid, SHARED_ASCII.load(Ordering::SeqCst));
        let items = CURRENT.lock().unwrap_or_else(|e| e.into_inner()).0.clone();
        for (t, it) in items.iter() {
            if *t == tid {
                let _ = it.Show(true);
            }
        }
        refresh_text();
        dlog(&format!("langbar reshow_for_focus tid={tid}"));
    }
}

/// 通知系统重取图标/文字/状态（中英变化、Show 变化时调用）。
pub fn refresh_text() {
    let sinks = ACTIVE_SINKS.lock().unwrap_or_else(|e| e.into_inner());
    for &raw in sinks.iter() {
        if raw == 0 {
            continue;
        }
        unsafe {
            let s = &*(raw as *const ITfLangBarItemSink);
            // weasel OnUpdate 同款 flags：STATUS|ICON（不用 TEXT，任务栏输入
            // 指示器不读 GetText 当标签，多带 TEXT 无收益）
            let _ = s.OnUpdate(TF_LBI_STATUS | TF_LBI_ICON);
        }
    }
}

// ============ weasel _InitCompartment 同款：OPENCLOSE / CONVERSION 常驻 sink ============
/// 防 OnChange → SetValue → OnChange 重入（只在值真正变化时写）
static COMPARTMENT_REENTER: AtomicBool = AtomicBool::new(false);
/// 持有 compartment sink：(线程 id, (ITfSource, cookie, 对象))。
/// 按线程隔离（ITfThreadMgr 线程私有），与 CURRENT 同款；接口非 Send 存裸指针。
struct SendPtrs(Vec<(u32, usize)>);
unsafe impl Send for SendPtrs {}
static COMP_SINKS: Mutex<SendPtrs> = Mutex::new(SendPtrs(Vec::new()));
type CompSinkRec = (ITfSource, u32, ComObject<CompartmentSink>);

/// weasel CCompartmentEventSink：ITfCompartmentEventSink 单方法。
/// tm/cid 存对象自身（多线程各挂各的，不共用全局）。
#[implement(ITfCompartmentEventSink)]
struct CompartmentSink {
    tm: Mutex<Option<ITfThreadMgr>>,
    cid: AtomicU32,
}

impl ITfCompartmentEventSink_Impl for CompartmentSink_Impl {
    fn OnChange(&self, rguid: *const GUID) -> Result<()> {
        if rguid.is_null() {
            return Ok(());
        }
        let g = unsafe { *rguid };
        if COMPARTMENT_REENTER.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        let result = self.handle_change(g);
        COMPARTMENT_REENTER.store(false, Ordering::SeqCst);
        result
    }
}

impl CompartmentSink_Impl {
    fn handle_change(&self, g: GUID) -> Result<()> {
        let tm = self.tm.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let Some(tm) = tm else { return Ok(()) };
        let cid = self.cid.load(Ordering::SeqCst);
        if g == GUID_COMPARTMENT_KEYBOARD_OPENCLOSE {
            // 任务栏输入指示器在 OPENCLOSE=0 时隐藏 INPUTMODE 项。
            // 切走再切回途经微软拼音/英文会把它写成 0 —— weasel 在此强写回 1
            //（Compartment.cpp _HandleCompartment 默认分支 _SetKeyboardOpen(true)）。
            //
            // 【v105】weasel 默认路径还把 OPENCLOSE 变化当成中英切换（Ctrl+Space
            // 系统热键改 OPENCLOSE，TIP 键钩子可能根本收不到）。设置 ShortcutCnEn
            // 开启时翻转 SHARED_ASCII；若 800ms 内键路径刚处理过 Ctrl/Shift+Space，
            // 跳过翻转防双触发切回去。
            // Windows 把 Ctrl+Space 做成 OPENCLOSE，键钩子收不到 Space。
            // 仅在「非组词」时切换中英；组词中只保键盘打开，避免打断输入。
            let shortcut_on = crate::tsf::setting_on("ShortcutCnEn");
            let last = crate::tsf::LAST_CSPACE_MS.load(Ordering::SeqCst);
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            let suppressed = now.saturating_sub(last) < 500;
            let composing = crate::tsf::is_any_composing();
            // 【修复「切换窗口就变英文」】原实现把**任何** OPENCLOSE 变化都当成
            // 用户按了 Ctrl+Space 而翻转中英。但 Windows/TSF 在**焦点与线程切换**
            // 时同样会改写 OPENCLOSE 隔间，于是每次离开再回到窗口就白翻一次。
            // 日志实测：每条 `clear_composition`（失焦清组词）之后必跟一条
            // `OPENCLOSE -> toggle_ascii_via_openclose`，来回震荡。
            //
            // 判别办法：Ctrl+Space 触发时 **Ctrl 一定还物理按着**，而焦点切换时没有。
            // `GetAsyncKeyState` 读的是**系统全局**按键状态（不同于 GetKeyState 的
            // 线程快照，故不受"TSF 回调线程状态陈旧"问题影响），正合此用途。
            let ctrl_down = unsafe {
                GetAsyncKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000 != 0
            };
            if shortcut_on && ctrl_down && !suppressed && !composing {
                crate::tsf::toggle_ascii_via_openclose();
                dlog("OPENCLOSE(Ctrl held) -> toggle_ascii_via_openclose");
            }
            // 【v210】这里只做**只读**核对，绝不在自己的 OnChange 回调里写
            // compartment——重入写约 4% 失败（E_UNEXPECTED），且失败会 wedge
            // msctf 对该线程的按键路由（OnKeyDown 不再被调 → 全键灭，
            // 2026-10-19 Marvis 实测）。关闭态仅置待重试标志，真正补写由
            // 键路径 sync_keyboard_open（OnTestKeyDown）限频执行。
            if keyboard_open_value(&tm) == Some(1) {
                OPENCLOSE_PENDING.store(false, Ordering::SeqCst);
            } else {
                OPENCLOSE_PENDING.store(true, Ordering::SeqCst);
            }
            // 顺手把 conversion 也钉回当前中英状态（weasel _UpdateLanguageBar）
            set_conversion_compartment(&tm, cid, SHARED_ASCII.load(Ordering::SeqCst));
            refresh_text();
        } else if g == GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION {
            // 外部改写 conversion（输入指示器切换等）→ 钉回 SHARED_ASCII 并刷新
            set_conversion_compartment(&tm, cid, SHARED_ASCII.load(Ordering::SeqCst));
            refresh_text();
            dlog("compartment CONVERSION -> resync + refresh");
        }
        Ok(())
    }
}

/// Activate 期：挂 OPENCLOSE / CONVERSION 两个 compartment sink（weasel _InitCompartment）。
fn advise_compartment_sinks(tm: &ITfThreadMgr, cid: u32) {
    unsafe {
        let tid = GetCurrentThreadId();
        let Ok(cmgr) = tm.cast::<ITfCompartmentMgr>() else {
            dlog("compartment sink: cast ITfCompartmentMgr FAIL");
            return;
        };
        // 同线程残留先清（防御，与 activate 的 deactivate 对齐）
        unadvise_compartment_sinks(tm);
        for guid in [
            GUID_COMPARTMENT_KEYBOARD_OPENCLOSE,
            GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION,
        ] {
            let Ok(comp) = cmgr.GetCompartment(&guid) else {
                dlog("compartment sink: GetCompartment FAIL");
                continue;
            };
            let Ok(src) = comp.cast::<ITfSource>() else {
                dlog("compartment sink: cast ITfSource FAIL");
                continue;
            };
            let obj: ComObject<CompartmentSink> = CompartmentSink {
                tm: Mutex::new(Some(tm.clone())),
                cid: AtomicU32::new(cid),
            }
            .into();
            let sink: ITfCompartmentEventSink = obj.to_interface();
            match src.AdviseSink(&ITfCompartmentEventSink::IID, &sink) {
                Ok(cookie) => {
                    let rec: CompSinkRec = (src.clone(), cookie, obj);
                    let raw = Box::leak(Box::new(rec)) as *mut CompSinkRec as usize;
                    COMP_SINKS
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .0
                        .push((tid, raw));
                    dlog(&format!("compartment sink advise ok tid={tid} cookie={cookie}"));
                }
                Err(e) => dlog(&format!("compartment sink AdviseSink FAIL {e:?}")),
            }
        }
    }
}

/// Deactivate 期：Unadvise 本线程的 compartment sink（weasel _UninitCompartment）。
fn unadvise_compartment_sinks(_tm: &ITfThreadMgr) {
    unsafe {
        let tid = GetCurrentThreadId();
        let raws: Vec<usize> = {
            let mut g = COMP_SINKS.lock().unwrap_or_else(|e| e.into_inner());
            let mine: Vec<usize> = g.0.iter().filter(|(t, _)| *t == tid).map(|(_, r)| *r).collect();
            g.0.retain(|(t, _)| *t != tid);
            mine
        };
        if raws.is_empty() {
            return;
        }
        for raw in raws {
            let boxed: Box<CompSinkRec> = Box::from_raw(raw as *mut CompSinkRec);
            let (src, cookie, _obj) = *boxed;
            let _ = src.UnadviseSink(cookie);
        }
        dlog(&format!("compartment sinks unadvised tid={tid}"));
    }
}

/// v94: 图标优先从 DLL 同目录 .ico 文件加载（PIME LoadImageW 同款），
/// 失败回退 GDI 自绘纯文字图标。
///
/// 【v187 主题适配】原先固定加载 `dada_zh.ico` / `dada_en.ico`，安装目录里
/// 明明备好了 `_light` / `_dark` 两套却从不用 —— 且实测这 6 个 .ico 像素完全
/// 相同（RGB 三色方块占位图，不是"中/英"字），深色任务栏上直接看不清。
/// 现按当前主题挑对应的一套，并缺省回退到无后缀版本，保证任何环境下都有图可显。
fn icon_for(ascii: bool) -> Option<HICON> {
    // 每个 (中/英 × 深/浅) 组合独立缓存：主题切换后仍能取到对应那套
    static ICON_CACHE: std::sync::OnceLock<
        [std::sync::atomic::AtomicUsize; 4],
    > = std::sync::OnceLock::new();
    let cache = ICON_CACHE.get_or_init(Default::default);
    // 索引：bit0=ascii, bit1=dark
    //
    // 【v221 主题依据改成任务栏，不再是候选窗】图标画在任务栏上，就得跟任务栏配色。
    // 原来用 `is_dark_theme()`（候选窗背景）—— 用户候选窗深色、任务栏也深色时方向
    // 恰好对，但一旦两者不一致就会挑错（深色任务栏配深色字 → 整块看不见）。
    //
    // 【文件名语义】（v221 已把内容改对，见 `_regen_zh_icons.py`）
    //   `_dark.ico`  = 给**深色任务栏**用 = **白字**
    //   `_light.ico` = 给**浅色任务栏**用 = **深字**
    // 之前正好装反了（`_dark` 里是深色字），所以深色任务栏上「中」等于隐形。
    let (light, src) = crate::config::taskbar_theme();
    let dark = !light;
    let idx = (ascii as usize) | ((dark as usize) << 1);
    let cached = cache[idx].load(Ordering::SeqCst);
    if cached != 0 {
        return Some(HICON(cached as *mut core::ffi::c_void));
    }
    let base = if ascii { "dada_en" } else { "dada_zh" };
    let themed = if dark { format!("{base}_dark.ico") } else { format!("{base}_light.ico") };
    let plain = format!("{base}.ico");
    // 先试主题版，再退回无后缀版
    let mut used = themed.as_str();
    let mut raw = unsafe { load_icon(&themed) };
    if raw == 0 {
        used = plain.as_str();
        raw = unsafe { load_icon(&plain) };
    }
    if raw == 0 {
        // 回退：GDI 自绘纯文字图标
        used = "gdi";
        let mut text: Vec<u16> = if ascii { "英" } else { "中" }.encode_utf16().collect();
        raw = match unsafe { build_text_icon(&mut text) } {
            Some(h) => h.0 as usize,
            None => 0,
        };
    }
    cache[idx].store(raw, Ordering::SeqCst);
    // 【v241 取证】语言栏图标由**前台进程内加载的 TIP 实例**提供，每个进程各算一遍。
    // 用户报「点任务栏/别的应用是黑图标，点火狐突然变白」= 某进程算出了 dark=true。
    // 这行日志把 (pid, 结论, 判定来源, 实际用到的文件) 钉在一起，下次一眼定位。
    // 只在该 (中/英 × 深/浅) 组合**首次加载**时打，正常打字不会刷屏。
    dlog(&format!(
        "[Icon] pid={} ascii={} dark={} src={} file={} raw={:#x}",
        std::process::id(),
        ascii as u8,
        dark as u8,
        src,
        used,
        raw
    ));
    if raw == 0 {
        None
    } else {
        Some(HICON(raw as *mut core::ffi::c_void))
    }
}

/// v94: 从 DLL 同目录加载 .ico 文件（PIME LangBarButton::LoadIcon 同款
/// LR_LOADFROMFILE）。返回 HICON 原始值（0=失败）。
unsafe fn load_icon(file_name: &str) -> usize {
    unsafe {
        let dll = crate::register::dll_path();
        let Some(pos) = dll.rfind('\\') else {
            return 0;
        };
        let full = format!("{}{file_name}", &dll[..=pos]);
        let wide: Vec<u16> = full.encode_utf16().chain(std::iter::once(0)).collect();
        // 【v187】按系统实际需要的小图标尺寸加载，而不是写死 48。
        // 托盘语言栏在 100% DPI 下只要 16px，200% 下 32px；写死 48 会让
        // 系统把大图缩到 16/32，缩放后发虚（"图标样式有问题"的另一半原因）。
        // .ico 已内置 16/20/24/32/40/48/64/128/256 全套尺寸，
        // LoadImageW 会挑最接近且不低于请求值的条目，等于拿到原始像素。
        let (cx, cy) = small_icon_size();
        match LoadImageW(
            None,
            PCWSTR(wide.as_ptr()),
            IMAGE_ICON,
            cx,
            cy,
            LR_DEFAULTCOLOR | LR_LOADFROMFILE,
        ) {
            Ok(h) => {
                dlog(&format!("langbar load_icon ok: {full} @{cx}x{cy}"));
                h.0 as usize
            }
            Err(e) => {
                dlog(&format!("langbar load_icon FAIL {e:?}: {full} @{cx}x{cy}"));
                0
            }
        }
    }
}

/// 当前进程的小图标尺寸（随 DPI/主题缩放，100% DPI 通常 16×16）。
/// 优先用系统 small icon metric（宿主已按其缩放设置好）；取不到则退回 32。
fn small_icon_size() -> (i32, i32) {
    unsafe {
        let cx = windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
            windows::Win32::UI::WindowsAndMessaging::SM_CXSMICON,
        );
        let cy = windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
            windows::Win32::UI::WindowsAndMessaging::SM_CYSMICON,
        );
        if cx > 0 && cy > 0 {
            (cx, cy)
        } else {
            (32, 32)
        }
    }
}

/// GDI 绘制文字图标：32bpp DIB（洋红做色键抠透明）→ CreateIconIndirect。
unsafe fn build_text_icon(text: &mut [u16]) -> Option<HICON> {
    unsafe {
        // 【v187】同 load_icon：按系统实际小图标尺寸绘制，避免先画大再缩小发虚
        let (cx, cy) = small_icon_size();
        let hdc_screen: HDC = GetDC(None);
        if hdc_screen.is_invalid() {
            return None;
        }
        let mem = CreateCompatibleDC(Some(hdc_screen));
        if mem.is_invalid() {
            let _ = ReleaseDC(None, hdc_screen);
            return None;
        }
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader.biSize = core::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = cx;
        bmi.bmiHeader.biHeight = -cy; // top-down
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB.0;
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let hbmp = match CreateDIBSection(
            Some(hdc_screen),
            &bmi,
            DIB_RGB_COLORS,
            &mut bits,
            None,
            0,
        ) {
            Ok(h) => h,
            Err(_) => {
                let _ = DeleteDC(mem);
                let _ = ReleaseDC(None, hdc_screen);
                return None;
            }
        };
        let old_bmp = SelectObject(mem, Gdi::HGDIOBJ(hbmp.0));
        // 背景填洋红色键（B=FF G=00 R=FF A=00）
        if !bits.is_null() {
            let p = bits as *mut u32;
            let n = (cx * cy) as usize;
            for i in 0..n {
                *p.add(i) = 0x00FF00FF;
            }
        }
        let font_name: Vec<u16> = "Microsoft YaHei UI"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let font = CreateFontW(
            -(cy * 3 / 4),
            0,
            0,
            0,
            700i32,
            0u32,
            0u32,
            0u32,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            NONANTIALIASED_QUALITY,
            DEFAULT_PITCH.0 as u32,
            PCWSTR(font_name.as_ptr()),
        );
        let old_font = SelectObject(mem, Gdi::HGDIOBJ(font.0));
        let _ = SetBkMode(mem, TRANSPARENT);
        // 白描边（四向偏移）+ 黑色主字：深浅任务栏都清晰
        let white = COLORREF(0x00FFFFFF);
        let black = COLORREF(0x00000000);
        for (dx, dy, col) in [
            (-1i32, 0i32, white),
            (1, 0, white),
            (0, -1, white),
            (0, 1, white),
            (0, 0, black),
        ] {
            let _ = SetTextColor(mem, col);
            let mut rc = RECT {
                left: dx,
                top: dy,
                right: cx + dx,
                bottom: cy + dy,
            };
            crate::theme::draw_text(mem, text, &mut rc, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        }
        // 色键转 alpha：洋红→全透明，其余→不透明（二值 alpha，无半透明边缘问题）
        if !bits.is_null() {
            let p = bits as *mut u32;
            let n = (cx * cy) as usize;
            for i in 0..n {
                let px = *p.add(i);
                let rgb = px & 0x00FFFFFF;
                *p.add(i) = if rgb == 0x00FF00FF { 0 } else { rgb | 0xFF000000 };
            }
        }
        // mask 必须全黑（0）：32bpp 图标靠 hbmColor 的 alpha 通道定透明。
        // CreateBitmap 不初始化内容，垃圾 mask 会让图标随机透明/反色
        //（v82：中按钮渲染异常的嫌疑根因）。显式填 0。
        let mask = CreateBitmap(cx, cy, 1, 1, None);
        // GDI 单色扫描行按 WORD 对齐
        let mask_stride = (((cx as usize) + 15) / 16) * 2;
        let zeroes = vec![0u8; mask_stride * cy as usize];
        let _ = windows::Win32::Graphics::Gdi::SetBitmapBits(
            mask,
            zeroes.len() as u32,
            zeroes.as_ptr() as *const core::ffi::c_void,
        );
        let ii = ICONINFO {
            fIcon: BOOL(1),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: hbmp,
        };
        let icon = match CreateIconIndirect(&ii) {
            Ok(h) => h,
            Err(_) => HICON::default(),
        };
        let _ = SelectObject(mem, old_font);
        let _ = SelectObject(mem, old_bmp);
        let _ = DeleteObject(Gdi::HGDIOBJ(font.0));
        let _ = DeleteObject(Gdi::HGDIOBJ(hbmp.0));
        let _ = DeleteObject(Gdi::HGDIOBJ(mask.0));
        let _ = DeleteDC(mem);
        let _ = ReleaseDC(None, hdc_screen);
        if icon.is_invalid() {
            dlog("langbar build_text_icon FAIL");
            None
        } else {
            Some(icon)
        }
    }
}

// ---- 右键「输入方案」弹出菜单 --------------------------------------------------
//
// 【为何要手动选方案】隐藏快捷键会被宿主应用抢走（Ctrl+` 在浏览器/终端/编辑器里
// 各有归属），实测时灵时不灵，用户明确要求在图标上直接选。
// 【为何必须起线程】菜单是模态交互，OnClick 跑在输入指示器（ctfmon/宿主）的线程上，
// 那里阻塞 = 任务栏语言指示卡死，与 v57「回调线程零阻塞 I/O」同源。
// 绘制、捕获、关闭与线程都在 `crate::menu_window`，本函数只做转发。

/// 语言栏按钮给的屏幕坐标 `pt` 处弹出主题化方案菜单（立即返回，菜单自己起线程）。
///
/// 【为何自绘】v94 起按钮不带 BTN_MENU，系统不再调 InitMenu，ITfMenu 这条路在
/// Win11 上点不出来；而 TrackPopupMenu 用系统菜单色板，设置里的配色/字体/背景样式
/// 一样都不吃，与候选窗长相割裂。故绘制与交互都交给 `crate::menu_window`，
/// 它经 `theme::Tokens::from_config` 取与候选窗、提示气泡同一套主题值。
pub fn show_schema_menu(pt: POINT) {
    let (x, y) = crate::menu_window::anchor(pt);
    crate::menu_window::show_schema_menu(x, y);
}

/// 语言栏按钮对象（实例级：每个 DadaTsf 激活周期一枚，weasel 同款）
#[implement(ITfLangBarItem, ITfLangBarItemButton, ITfSource)]
pub struct LangBarButton {
    /// 系统注册的语言栏刷新回调（AdviseSink 存入）
    sink: Mutex<Option<ITfLangBarItemSink>>,
    /// 刷新列表里泄漏副本的裸指针（UnadviseSink 时从 ACTIVE_SINKS 移除用）
    leaked_raw: AtomicUsize,
    /// 所属线程管理器（OnClick 时写 conversion compartment 用）
    tm: Mutex<Option<ITfThreadMgr>>,
    /// TfClientId
    cid: AtomicU32,
    /// TF_LBI_STATUS_* 位（HIDDEN 等）
    status: AtomicU32,
    /// 【v85 实验】本按钮使用的 guidItem（系统保留 INPUTMODE 或自定义）
    guid: GUID,
    /// 日志标签（区分两枚按钮）
    tag: &'static str,
}

impl ITfLangBarItem_Impl for LangBarButton_Impl {
    fn GetInfo(&self, pinfo: *mut TF_LANGBARITEMINFO) -> Result<()> {
        dlog(&format!("CB[{}] GetInfo CALLED", self.tag));
        if pinfo.is_null() {
            return Err(E_POINTER.into());
        }
        let mut info = TF_LANGBARITEMINFO {
            clsidService: CLSID_TEXT_SERVICE,
            guidItem: self.guid,
            // 【v96 恢复 weasel 原版 style】BTN_MENU+SHOWNINTRAY 是传统桌面
            // 语言栏渲染所需（SHOWNINTRAY=可在语言栏托盘区显示；BTN_MENU=
            // 右键 InitMenu）。v94 去掉它们是为对齐 PIME 适配 Win11 新指示
            // 器，但七个版本实证新指示器切回死缓存无解（weasel 官方同病
            // issue #1682），故恢复原版 style 转投桌面语言栏载体。
            dwStyle: TF_LBI_STYLE_BTN_BUTTON
                | TF_LBI_STYLE_BTN_MENU
                | TF_LBI_STYLE_SHOWNINTRAY,
            ulSort: 1,
            szDescription: [0u16; 32],
        };
        let desc: Vec<u16> = "哒哒输入法".encode_utf16().collect();
        for (i, c) in desc.iter().enumerate().take(31) {
            info.szDescription[i] = *c;
        }
        unsafe { *pinfo = info };
        Ok(())
    }

    fn GetStatus(&self) -> Result<u32> {
        let s = self.status.load(Ordering::SeqCst);
        dlog(&format!("CB[{}] GetStatus -> {s}", self.tag));
        Ok(s)
    }

    fn Show(&self, fshow: BOOL) -> Result<()> {
        dlog(&format!("CB[{}] Show({}) CALLED", self.tag, fshow.as_bool()));
        let cur = self.status.load(Ordering::SeqCst);
        let next = if fshow.as_bool() {
            cur & !TF_LBI_STATUS_HIDDEN
        } else {
            cur | TF_LBI_STATUS_HIDDEN
        };
        if next != cur {
            self.status.store(next, Ordering::SeqCst);
            refresh_text();
        }
        Ok(())
    }

    fn GetTooltipString(&self) -> Result<BSTR> {
        // 【v190】tooltip 里带上 DLL 版本：鼠标悬停即可确认当前进程加载的是哪一版，
        // 不必再去翻注册表或 grep 日志。曾因加载了旧 DLL 导致多轮修复"看似无效"，
        // 版本可见是防止再次踩坑的最小成本手段。
        let tip = format!(
            "哒哒输入法 {}：点击切换中/英，右键选择输入方案",
            crate::tsf::DLL_VERSION
        );
        dlog(&format!("CB[{}] GetTooltip CALLED", self.tag));
        Ok(BSTR::from(tip))
    }
}

impl ITfLangBarItemButton_Impl for LangBarButton_Impl {
    fn OnClick(&self, click: TfLBIClick, pt: &POINT, _prcarea: *const RECT) -> Result<()> {
        dlog(&format!("CB[{}] OnClick click={}", self.tag, click.0));
        if click.0 == TF_LBI_CLK_LEFT.0 {
            // 左键切换中英：翻转进程级状态 + 写 compartment + 刷新图标（同步、零阻塞），
            // daemon 通知走后台线程（v57 铁律）。下一次按键 daemon 响应会把
            // 各窗口实例的本地缓存同步回真值。
            let new_ascii = !SHARED_ASCII.load(Ordering::SeqCst);
            SHARED_ASCII.store(new_ascii, Ordering::SeqCst);
            let cid = self.cid.load(Ordering::SeqCst);
            if let Some(tm) = self.tm.lock().unwrap_or_else(|e| e.into_inner()).clone() {
                set_conversion_compartment(&tm, cid, new_ascii);
            }
            refresh_text();
            send_ascii_fire_and_forget(new_ascii);
            dlog(&format!("langbar left-click: ascii -> {}", new_ascii));
        } else if click.0 == TF_LBI_CLK_RIGHT.0 {
            // 【v94】去掉 BTN_MENU 后系统不再调 InitMenu，右键直接进 OnClick
            //（PIME 同款）：弹我们自己的「输入方案」菜单（含「设置…」）。
            dlog("langbar right-click: schema menu");
            show_schema_menu(*pt);
        }
        Ok(())
    }

    fn InitMenu(&self, pmenu: Ref<'_, ITfMenu>) -> Result<()> {
        dlog(&format!("CB[{}] InitMenu CALLED", self.tag));
        let Some(menu) = pmenu.as_ref() else { return Ok(()) };
        let label: Vec<u16> = "设置哒哒输入法...".encode_utf16().collect();
        unsafe {
            let mut child: Option<ITfMenu> = None;
            menu.AddMenuItem(
                MENU_ID_SETTINGS,
                0,
                HBITMAP::default(),
                HBITMAP::default(),
                &label,
                &mut child,
            )?;
        }
        Ok(())
    }

    fn OnMenuSelect(&self, wid: u32) -> Result<()> {
        if wid == MENU_ID_SETTINGS {
            dlog("langbar menu: settings");
            crate::tsf::launch_settings();
        }
        Ok(())
    }

    fn GetIcon(&self) -> Result<windows::Win32::UI::WindowsAndMessaging::HICON> {
        // 纯文字图标：「中」/「英」（用户偏好：只文字，无其他图片）
        // 【v104】必须 CopyIcon：MSDN 规定调用方（ctfmon）负责 DestroyIcon。
        // 缓存原句柄直接返回会在首次 GetIcon 后被销毁，后续 GetIcon 悬空
        // → 任务栏丢图标/丢按钮。weasel 用 LR_SHARED 规避同一问题。
        let ascii = SHARED_ASCII.load(Ordering::SeqCst);
        match icon_for(ascii) {
            Some(h) => match unsafe { CopyIcon(h) } {
                Ok(copy) => {
                    dlog(&format!(
                        "CB[{}] GetIcon ok ascii={ascii} src={} copy={}",
                        self.tag,
                        h.0 as usize,
                        copy.0 as usize
                    ));
                    Ok(copy)
                }
                Err(e) => {
                    dlog(&format!("CB[{}] CopyIcon FAIL {e:?} -> E_FAIL", self.tag));
                    Err(E_FAIL.into())
                }
            },
            None => {
                dlog(&format!("CB[{}] GetIcon FAIL ascii={ascii} -> E_FAIL", self.tag));
                Err(E_FAIL.into())
            }
        }
    }

    fn GetText(&self) -> Result<BSTR> {
        dlog(&format!("CB[{}] GetText CALLED", self.tag));
        Ok(BSTR::from(if SHARED_ASCII.load(Ordering::SeqCst) {
            "英"
        } else {
            "中"
        }))
    }
}

impl ITfSource_Impl for LangBarButton_Impl {
    fn AdviseSink(&self, riid: *const GUID, punk: Ref<'_, IUnknown>) -> Result<u32> {
        dlog("CB AdviseSink CALLED");
        if riid.is_null() || unsafe { *riid } != ITfLangBarItemSink::IID {
            dlog("CB AdviseSink wrong riid -> CANNOTCONNECT");
            return Err(CONNECT_E_CANNOTCONNECT.into());
        }
        let mut guard = self.sink.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_some() {
            return Err(CONNECT_E_ADVISELIMIT.into());
        }
        let sink = punk.cloned().and_then(|u| u.cast::<ITfLangBarItemSink>().ok());
        match sink {
            Some(s) => {
                // 泄漏一份副本给 refresh_text（v63 同款：与进程同寿，杜绝悬挂）
                let leaked: &'static mut ITfLangBarItemSink = Box::leak(Box::new(s.clone()));
                let raw = leaked as *mut ITfLangBarItemSink as usize;
                self.leaked_raw.store(raw, Ordering::SeqCst);
                ACTIVE_SINKS
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(raw);
                *guard = Some(s);
                Ok(LBI_SINK_COOKIE)
            }
            None => Err(HRESULT(-2147467262).into()), // E_NOINTERFACE 0x80004002
        }
    }

    fn UnadviseSink(&self, dwcookie: u32) -> Result<()> {
        if dwcookie != LBI_SINK_COOKIE {
            return Err(CONNECT_E_NOCONNECTION.into());
        }
        let raw = self.leaked_raw.swap(0, Ordering::SeqCst);
        if raw != 0 {
            ACTIVE_SINKS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .retain(|&x| x != raw);
        }
        *self.sink.lock().unwrap_or_else(|e| e.into_inner()) = None;
        Ok(())
    }
}

// ============ ITfFnConfigure 暂缓接入（v62 起） ============
// v60 曾把 ITfFunctionProvider/ITfFunction/ITfFnConfigure 挂到 DadaTsf 上。
// 后续如需「属性→设置」入口，用独立 ComObject 实现，不再动主对象接口列表。
