//! 系统语言栏「中/英」状态按钮（ITfLangBarItemButton）— v73 weasel 式重写
//!
//! 【v73 根因修复】按钮 guidItem 必须用系统保留 GUID_LBI_INPUTMODE
//! {2C77A81E-41CC-4178-A3A7-5F8A987568E6}（weasel Globals.cpp 同款）：
//! Win8+ 任务栏「输入指示」只渲染该 GUID 的 item；自定义 GUID 只进
//! Win10/11 默认隐藏的旧式浮动语言栏（v63-v72 按钮不可见的根因）。
//! 对照 weasel LanguageBar.cpp 复刻：
//! - dwStyle = BTN_BUTTON | BTN_MENU | SHOWNINTRAY
//! - GetIcon 返回真 HICON（此处 GDI 动态绘制纯文字「中/英」图标，无其他图片）
//! - Activate 实例级 AddItem / Deactivate RemoveItem（v63 进程单例导致只有
//!   第一个宿主线程注册过按钮，其余线程语言栏为空）
//! - 中英状态写 GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION 的 NATIVE 位
//!   （weasel _UpdateLanguageBar 同款，任务栏状态显示的另一半真相）
//! - 左键翻转 SHARED_ASCII + fire-and-forget 通知 daemon（v57 铁律：回调线程零阻塞 I/O）
//! - 右键 ITfMenu「设置…」→ 启动 ime_settings.exe

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use windows::core::{implement, BSTR, ComObject, GUID, HRESULT, IUnknown, Interface, PCWSTR, Ref, BOOL, Result};
use windows::Win32::Foundation::{COLORREF, E_FAIL, E_POINTER, POINT, RECT};
use windows::Win32::System::Com::CoCreateGuid;
use windows::Win32::Graphics::Gdi::{
    self, CreateBitmap, CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject,
    DrawTextW, GetDC, ReleaseDC, SelectObject, SetBkMode, SetTextColor, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH,
    DIB_RGB_COLORS, DT_CENTER, DT_SINGLELINE, DT_VCENTER, HBITMAP, HDC,
    NONANTIALIASED_QUALITY, OUT_DEFAULT_PRECIS, TRANSPARENT,
};
use windows::Win32::System::Variant::{VARIANT, VT_I4};
use windows::Win32::UI::TextServices::*;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, GetSystemMetrics, HICON, ICONINFO, SM_CXSMICON, SM_CYSMICON,
};

use crate::register::CLSID_TEXT_SERVICE;
use crate::tsf::{dlog, send_ascii_fire_and_forget};

/// 生成全局唯一的语言栏项 guidItem（v89）。
///
/// 【v89 铁律（16 版排查的最终结论）】语言栏项由 ctfmon 按 (CLSID, guidItem)
/// **跨进程**聚合。v63-v88 全部失败，是因为多进程驻留不同版本 DLL 时用
/// 固定 GUID（或 v88 的进程内序号 GUID——每个进程的第一个激活都是 #0，
/// 跨进程同样撞车）同时注册同一 (CLSID, guidItem)，聚合层冲突导致：
/// 首次能显示、切走再切回后永不显示。guidItem 必须每次激活全局唯一。
unsafe fn fresh_item_guid() -> GUID {
    match CoCreateGuid() {
        Ok(g) => g,
        Err(_) => {
            // 兜底：pid 混入高位（CoCreateGuid 失败极罕见）
            GUID::from_u128(
                0x341f9e3a_b8ad_499d_936c_000000000000
                    | ((std::process::id() as u128) << 16 | (GUID_SEQ.fetch_add(1, Ordering::SeqCst) as u128)),
            )
        }
    }
}

/// guidItem 兜底序号（仅 CoCreateGuid 失败时使用）
static GUID_SEQ: AtomicU32 = AtomicU32::new(0);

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
/// 所有活跃实例的系统刷新回调（AdviseSink 存入 / UnadviseSink 移除）。
/// ITfLangBarItemSink 非 Send，存泄漏副本的裸指针（v63 同款防悬挂策略）。
static ACTIVE_SINKS: Mutex<Vec<usize>> = Mutex::new(Vec::new());
/// 纯文字图标缓存（进程级，「中」/「英」各一枚；HICON 非 Send 存裸值）
static ICON_ZH: OnceLock<usize> = OnceLock::new();
static ICON_EN: OnceLock<usize> = OnceLock::new();

/// 【v87】进程内长期持有的按钮接口。接口非 Send，但只在 TSF 回调线程被
/// Activate/Deactivate 触碰，断言安全。
/// 元素为 (线程 id, 语言栏项)：同一线程复用同一枚，绝不重复 AddItem。
struct SendItems(Vec<(u32, ITfLangBarItem)>);
unsafe impl Send for SendItems {}
static CURRENT: Mutex<SendItems> = Mutex::new(SendItems(Vec::new()));

/// Activate 期调用。
///
/// 【v88 铁律】ctfmon 按 (CLSID, guidItem) 缓存托盘 UI 元素，Deactivate 时
/// 元素被销毁；同一 GUID 的重新 AddItem 命中已死缓存，永不重建（v73-v87
/// 十三版共同症状：首次激活系统完整调 GetInfo/GetIcon 却画不出来）。
/// 因此**每次激活周期生成全新 guidItem**——ctfmon 把它当作全新项，
/// 走与「首次激活」完全相同的建元素路径。Deactivate 正常 RemoveItem
/// 清理旧项。GUID_LBI_INPUTMODE 保留值在本机不渲染（v86 判别实验定案），
/// 只能用自定义 GUID。
pub fn activate(tm: &ITfThreadMgr, cid: u32) -> bool {
    unsafe {
        let Ok(mgr) = tm.cast::<ITfLangBarItemMgr>() else {
            dlog("langbar cast ITfLangBarItemMgr FAIL");
            return false;
        };
        // 上一周期无 Deactivate（Chromium 特判跳过）时，移除旧项并彻底丢弃
        {
            let mut g = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
            for (_, old) in g.0.drain(..) {
                let _ = mgr.RemoveItem(&old);
            }
        }
        let guid = fresh_item_guid();
        let guid_str = format!("{:?}", guid);
        let btn: ComObject<LangBarButton> = LangBarButton {
            sink: Mutex::new(None),
            leaked_raw: AtomicUsize::new(0),
            tm: Mutex::new(Some(tm.clone())),
            cid: AtomicU32::new(cid),
            status: AtomicU32::new(0),
            guid,
            tag: "CUSTOM",
        }
        .into();
        let item: ITfLangBarItem = btn.to_interface();
        match mgr.AddItem(&item) {
            Ok(()) => {
                let _ = item.Show(true);
                dlog(&format!("langbar[CUSTOM] AddItem ok guid={guid_str} tid={cid}"));
                CURRENT
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .0
                    .push((cid, item));
                set_conversion_compartment(tm, cid, SHARED_ASCII.load(Ordering::SeqCst));
                refresh_text();
                true
            }
            Err(e) => {
                dlog(&format!("langbar[CUSTOM] AddItem FAIL {e:?}"));
                false
            }
        }
    }
}

/// Deactivate 期调用：RemoveItem 并释放引用（旧对象销毁），让 ctfmon
/// 彻底清掉本周期的托盘元素；下一周期 activate 用全新 GUID 重建。
pub fn deactivate(tm: &ITfThreadMgr) {
    unsafe {
        let items = {
            let mut g = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut g.0)
        };
        if items.is_empty() {
            return;
        }
        if let Ok(mgr) = tm.cast::<ITfLangBarItemMgr>() {
            for (tid, it) in &items {
                match mgr.RemoveItem(it) {
                    Ok(()) => dlog(&format!("langbar[CUSTOM] RemoveItem ok tid={tid}")),
                    Err(e) => dlog(&format!("langbar[CUSTOM] RemoveItem FAIL {e:?}")),
                }
            }
        }
        drop(items);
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

/// 通知系统重取图标/文字/状态（中英变化、Show 变化时调用）。
pub fn refresh_text() {
    let sinks = ACTIVE_SINKS.lock().unwrap_or_else(|e| e.into_inner());
    for &raw in sinks.iter() {
        if raw == 0 {
            continue;
        }
        unsafe {
            let s = &*(raw as *const ITfLangBarItemSink);
            let _ = s.OnUpdate(TF_LBI_STATUS | TF_LBI_ICON | TF_LBI_TEXT);
        }
    }
}

/// 纯文字图标（进程级缓存）：透明底 + 白描边黑字，深浅色任务栏均可见。
fn icon_for(ascii: bool) -> Option<HICON> {
    let cell = if ascii { &ICON_EN } else { &ICON_ZH };
    let raw = *cell.get_or_init(|| {
        let mut text: Vec<u16> = if ascii { "英" } else { "中" }.encode_utf16().collect();
        match unsafe { build_text_icon(&mut text) } {
            Some(h) => h.0 as usize,
            None => 0,
        }
    });
    if raw == 0 {
        None
    } else {
        Some(HICON(raw as *mut core::ffi::c_void))
    }
}

/// GDI 绘制文字图标：32bpp DIB（洋红做色键抠透明）→ CreateIconIndirect。
unsafe fn build_text_icon(text: &mut [u16]) -> Option<HICON> {
    unsafe {
        let cx = GetSystemMetrics(SM_CXSMICON).max(16);
        let cy = GetSystemMetrics(SM_CYSMICON).max(16);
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
            DrawTextW(mem, text, &mut rc, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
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
            dwStyle: TF_LBI_STYLE_BTN_BUTTON | TF_LBI_STYLE_BTN_MENU | TF_LBI_STYLE_SHOWNINTRAY,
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
        dlog(&format!("CB[{}] GetTooltip CALLED", self.tag));
        Ok(BSTR::from("哒哒输入法：点击切换中/英，右键打开设置"))
    }
}

impl ITfLangBarItemButton_Impl for LangBarButton_Impl {
    fn OnClick(&self, click: TfLBIClick, _pt: &POINT, _prcarea: *const RECT) -> Result<()> {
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
        }
        // 右键：系统自动调 InitMenu，无需处理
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
        let ascii = SHARED_ASCII.load(Ordering::SeqCst);
        match icon_for(ascii) {
            Some(h) => {
                dlog(&format!("CB[{}] GetIcon ok ascii={ascii} hicon={}", self.tag, h.0 as usize));
                Ok(h)
            }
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
