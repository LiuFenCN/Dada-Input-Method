//! 系统语言栏「中/英」状态按钮（ITfLangBarItemButton）— v63 重构
//!
//! 走 TSF 语言栏集成（ITfLangBarItemMgr::AddItem），显示在桌面语言栏/任务栏
//! 输入法指示区，与候选窗完全无关。
//! - 左键：切换中英——翻转进程级 SHARED_ASCII + fire-and-forget 通知 daemon
//!   （v57 铁律：回调线程内零阻塞 I/O）
//! - 右键：ITfMenu 弹「设置…」→ 启动 ime_settings.exe
//! - 文字：纯「中」/「英」，无图标（用户偏好）
//!
//! 【v63 架构】进程级单例：首次激活 AddItem 一次、ComObject 泄漏（与 sink 保留
//! 到进程退出的策略一致）。v60-v62 的 owner 裸指针 + keepalive 强引用造成
//! 按钮↔宿主生命周期耦合，反复激活/失活下行为不可控；现在按钮不依赖任何
//! DadaTsf 实例，中英状态走 SHARED_ASCII（所有实例的 set_ascii 都会镜像写入）。

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use windows::core::{implement, BSTR, GUID, HRESULT, IUnknown, Interface, Ref, Result};
use windows::Win32::Foundation::{E_NOTIMPL, E_POINTER, POINT, RECT};
use windows::Win32::Graphics::Gdi::HBITMAP;
use windows::Win32::UI::TextServices::*;

use crate::register::{CLSID_TEXT_SERVICE, GUID_LANG_BAR_BUTTON};
use crate::tsf::{dlog, send_ascii_fire_and_forget};

/// AdviseSink 固定 cookie（蓝图 weasel LANGBARITEMSINK_COOKIE）
const LBI_SINK_COOKIE: u32 = 0xDADA0001;
/// 右键菜单项 id
const MENU_ID_SETTINGS: u32 = 1;
/// CONNECT_E_* 系列 HRESULT
const CONNECT_E_CANNOTCONNECT: HRESULT = HRESULT(-2147220990); // 0x80040202
const CONNECT_E_ADVISELIMIT: HRESULT = HRESULT(-2147221164); // 0x80040154
const CONNECT_E_NOCONNECTION: HRESULT = HRESULT(-2147221163); // 0x80040155

/// 进程级中英状态（True=英文直通）。所有 DadaTsf 实例的 set_ascii 镜像写入，
/// 按钮 GetText 读它，OnClick 翻转它；daemon 是真值源，按键响应会持续同步。
pub static SHARED_ASCII: AtomicBool = AtomicBool::new(false);
/// 本进程是否已注册按钮（进程级幂等，失败可重试）
static REGISTERED: AtomicBool = AtomicBool::new(false);
/// 系统刷新回调（AdviseSink 泄漏存储，refresh_text 用）
static SINK_RAW: AtomicUsize = AtomicUsize::new(0);

/// 首次激活时注册语言栏按钮（进程级单例；ITfThreadMgr 各实例等价）
pub fn register(tm: &ITfThreadMgr) {
    unsafe {
        if REGISTERED.swap(true, Ordering::SeqCst) {
            return;
        }
        let mgr: ITfLangBarItemMgr = match tm.cast() {
            Ok(m) => m,
            Err(e) => {
                REGISTERED.store(false, Ordering::SeqCst);
                dlog(&format!("cast ITfLangBarItemMgr FAIL {:?}", e));
                return;
            }
        };
        let btn: windows::core::ComObject<LangBarButton> = LangBarButton {
            sink: Mutex::new(None),
        }
        .into();
        let item: ITfLangBarItem = btn.to_interface();
        match mgr.AddItem(&item) {
            Ok(()) => {
                // 泄漏：按钮与进程同寿命（系统语言栏持有其 COM 引用）
                std::mem::forget(btn);
                dlog("lang bar button AddItem ok (process singleton)");
            }
            Err(e) => {
                REGISTERED.store(false, Ordering::SeqCst);
                dlog(&format!("lang bar AddItem FAIL {:?}", e));
            }
        }
    }
}

/// 通知系统重取 GetText（「中/英」文字变化时调用）。无 sink（未注册/已注销）
/// 时静默跳过。
pub fn refresh_text() {
    let p = SINK_RAW.load(Ordering::SeqCst);
    if p != 0 {
        unsafe {
            let sink = &*(p as *const ITfLangBarItemSink);
            let _ = sink.OnUpdate(TF_LBI_TEXT | TF_LBI_STATUS);
        }
    }
}

/// 语言栏按钮对象（进程级单例，见 register）
#[implement(ITfLangBarItem, ITfLangBarItemButton, ITfSource)]
pub struct LangBarButton {
    /// 系统注册的语言栏刷新回调（AdviseSink 存入）
    pub sink: Mutex<Option<ITfLangBarItemSink>>,
}

impl ITfLangBarItem_Impl for LangBarButton_Impl {
    fn GetInfo(&self, pinfo: *mut TF_LANGBARITEMINFO) -> Result<()> {
        if pinfo.is_null() {
            return Err(E_POINTER.into());
        }
        let mut info = TF_LANGBARITEMINFO {
            clsidService: CLSID_TEXT_SERVICE,
            guidItem: GUID_LANG_BAR_BUTTON,
            dwStyle: TF_LBI_STYLE_BTN_BUTTON,
            ulSort: 0,
            szDescription: [0u16; 32],
        };
        let desc: Vec<u16> = "哒哒中/英".encode_utf16().collect();
        for (i, c) in desc.iter().enumerate().take(31) {
            info.szDescription[i] = *c;
        }
        unsafe { *pinfo = info };
        Ok(())
    }

    fn GetStatus(&self) -> Result<u32> {
        // 纯文字按钮：无 TOGGLED/DISABLED 状态（TF_LBI_STATUS_NORMAL = 0）
        Ok(0)
    }

    fn Show(&self, _fshow: windows::core::BOOL) -> Result<()> {
        Ok(())
    }

    fn GetTooltipString(&self) -> Result<BSTR> {
        Ok(BSTR::from("哒哒输入法：点击切换中/英，右键打开设置"))
    }
}

impl ITfLangBarItemButton_Impl for LangBarButton_Impl {
    fn OnClick(&self, click: TfLBIClick, _pt: &POINT, _prcarea: *const RECT) -> Result<()> {
        if click.0 == TF_LBI_CLK_LEFT.0 {
            // 左键切换中英：翻转进程级状态+刷新文字（同步、零阻塞），
            // daemon 通知走后台线程（v57 铁律）。下一次按键 daemon 响应会把
            // 各窗口实例的本地缓存同步回真值。
            let new_ascii = !SHARED_ASCII.load(Ordering::SeqCst);
            SHARED_ASCII.store(new_ascii, Ordering::SeqCst);
            refresh_text();
            send_ascii_fire_and_forget(new_ascii);
            dlog(&format!("langbar left-click: ascii -> {}", new_ascii));
        }
        // 右键：系统自动调 InitMenu，无需处理
        Ok(())
    }

    fn InitMenu(&self, pmenu: Ref<'_, ITfMenu>) -> Result<()> {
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
        // 用户要求：纯文字，无图标
        Err(E_NOTIMPL.into())
    }

    fn GetText(&self) -> Result<BSTR> {
        Ok(BSTR::from(if SHARED_ASCII.load(Ordering::SeqCst) { "英" } else { "中" }))
    }
}

impl ITfSource_Impl for LangBarButton_Impl {
    fn AdviseSink(&self, riid: *const GUID, punk: Ref<'_, IUnknown>) -> Result<u32> {
        if riid.is_null() || unsafe { *riid } != ITfLangBarItemSink::IID {
            return Err(CONNECT_E_CANNOTCONNECT.into());
        }
        let mut guard = self.sink.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_some() {
            return Err(CONNECT_E_ADVISELIMIT.into());
        }
        let sink = punk.cloned().and_then(|u| u.cast::<ITfLangBarItemSink>().ok());
        match sink {
            Some(s) => {
                // 泄漏一份给 refresh_text（进程级单例按钮，与进程同寿命）
                let leaked: &'static mut ITfLangBarItemSink = Box::leak(Box::new(s.clone()));
                SINK_RAW.store(leaked as *mut ITfLangBarItemSink as usize, Ordering::SeqCst);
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
        *self.sink.lock().unwrap_or_else(|e| e.into_inner()) = None;
        SINK_RAW.store(0, Ordering::SeqCst);
        Ok(())
    }
}

// ============ ITfFnConfigure 暂缓接入（v62 起） ============
// v60 曾把 ITfFunctionProvider/ITfFunction/ITfFnConfigure 挂到 DadaTsf 上。
// 后续如需「属性→设置」入口，用独立 ComObject 实现，不再动主对象接口列表。
