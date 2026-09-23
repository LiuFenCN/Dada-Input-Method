//! 系统语言栏「中/英」状态按钮（ITfLangBarItemButton）
//!
//! 走 TSF 语言栏集成（ITfLangBarItemMgr::AddItem），显示在系统语言栏/任务栏
//! 输入法指示区，与候选窗完全无关。
//! - 左键：切换中英（fire-and-forget 后台连接发 daemon，回调内零阻塞——v57 铁律）
//! - 右键：ITfMenu 弹「设置…」→ 启动 ime_settings.exe
//! - 文字：纯「中」/「英」，无图标（用户偏好）
//!
//! 生命周期：按钮被系统持有（AddItem 后不 RemoveItem，与 sink 保留策略一致），
//! 因此按钮内保存对 DadaTsf 的强引用 keepalive（IUnknown），保证 owner 指针
//! 永不悬垂（蓝图 weasel CLangBarItemButton::_pTextService）。

use std::sync::Mutex;
use windows::core::{implement, BSTR, GUID, HRESULT, IUnknown, IUnknownImpl, Interface, Ref, Result};
use windows::Win32::Foundation::{E_NOINTERFACE, E_NOTIMPL, E_POINTER, HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::HBITMAP;
use windows::Win32::UI::TextServices::*;

use crate::register::{CLSID_TEXT_SERVICE, GUID_LANG_BAR_BUTTON};
use crate::tsf::{dlog, DadaTsf_Impl};

/// ITfFnConfigure 函数 GUID（= IID_ITfFnConfigure，ctffunc.h）
const GUID_ITF_FN_CONFIGURE: GUID = GUID::from_u128(0x88f567c6_1757_49f8_a1b2_89234c1eeff9);
/// CONNECT_E_CANNOTCONNECT (0x80040202)
const CONNECT_E_CANNOTCONNECT: HRESULT = HRESULT(-2147220990);
/// CONNECT_E_ADVISELIMIT (0x80040154)
const CONNECT_E_ADVISELIMIT: HRESULT = HRESULT(-2147221164);
/// CONNECT_E_NOCONNECTION (0x80040155)
const CONNECT_E_NOCONNECTION: HRESULT = HRESULT(-2147221163);
/// AdviseSink 固定 cookie（蓝图 weasel LANGBARITEMSINK_COOKIE）
const LBI_SINK_COOKIE: u32 = 0xDADA0001;
/// 右键菜单项 id
const MENU_ID_SETTINGS: u32 = 1;

/// 语言栏按钮对象（每个 DadaTsf 实例一个，生命周期一致）
#[implement(ITfLangBarItem, ITfLangBarItemButton, ITfSource)]
pub struct LangBarButton {
    /// 指向宿主 DadaTsf_Impl（同进程，keepalive 保证对象存活）
    pub owner: *const DadaTsf_Impl,
    /// 对 DadaTsf 的强引用：防宿主先于按钮释放导致 owner 悬垂
    pub keepalive: IUnknown,
    /// 系统注册的语言栏刷新回调（AdviseSink 存入）
    pub sink: Mutex<Option<ITfLangBarItemSink>>,
}

impl LangBarButton {
    /// 通知系统重取 GetText/GetStatus（文字「中/英」变化时调用）
    pub fn update_text(&self) {
        unsafe {
            if let Some(sink) = self.sink.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                let _ = sink.OnUpdate(TF_LBI_TEXT | TF_LBI_STATUS);
            }
        }
    }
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
        if self.owner.is_null() {
            return Ok(());
        }
        unsafe {
            let tsf = &*self.owner;
            if click.0 == TF_LBI_CLK_LEFT.0 {
                // 左键切换中英：本地缓存立即翻转+刷新文字，daemon 走后台线程
                // （绝不在回调里同步 TCP——v57 教训）
                let new_ascii = !tsf.ascii_mode.load(std::sync::atomic::Ordering::SeqCst);
                tsf.game_forced_ascii.store(false, std::sync::atomic::Ordering::SeqCst);
                tsf.set_ascii(new_ascii);
                tsf.send_ascii_fire_and_forget(new_ascii);
                dlog(&format!("langbar left-click: ascii -> {}", new_ascii));
            }
            // 右键：系统自动调 InitMenu，无需处理
        }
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
        let mut ascii = false;
        if !self.owner.is_null() {
            let tsf: &DadaTsf_Impl = unsafe { &*self.owner };
            ascii = tsf.ascii_mode.load(std::sync::atomic::Ordering::SeqCst);
        }
        Ok(BSTR::from(if ascii { "英" } else { "中" }))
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
        *guard = punk.cloned().and_then(|u| u.cast::<ITfLangBarItemSink>().ok());
        Ok(LBI_SINK_COOKIE)
    }

    fn UnadviseSink(&self, dwcookie: u32) -> Result<()> {
        if dwcookie != LBI_SINK_COOKIE {
            return Err(CONNECT_E_NOCONNECTION.into());
        }
        *self.sink.lock().unwrap_or_else(|e| e.into_inner()) = None;
        Ok(())
    }
}

// ============ ITfFnConfigure（控制面板/设置里「属性」入口，蓝图 weasel ctffunc） ============
// 挂在 DadaTsf 上：系统经 ITfThreadMgr::GetFunctionProvider(CLSID) →
// ITfFunctionProvider::GetFunction(GUID_ITfFnConfigure) → ITfFnConfigure::Show

impl ITfFunctionProvider_Impl for DadaTsf_Impl {
    fn GetType(&self) -> Result<GUID> {
        Ok(GUID_ITF_FN_CONFIGURE)
    }

    fn GetDescription(&self) -> Result<BSTR> {
        Ok(BSTR::from("哒哒输入法配置"))
    }

    fn GetFunction(&self, rguid: *const GUID, riid: *const GUID) -> Result<IUnknown> {
        if rguid.is_null() || riid.is_null() {
            return Err(E_POINTER.into());
        }
        if unsafe { *rguid } != GUID_ITF_FN_CONFIGURE {
            return Err(E_NOINTERFACE.into());
        }
        // 本对象实现了 ITfFnConfigure，直接按 riid QI 返回
        let unk: IUnknown = self.to_object().to_interface();
        let mut pv: *mut core::ffi::c_void = core::ptr::null_mut();
        unsafe {
            let hr = unk.query(riid, &mut pv);
            if hr.is_ok() && !pv.is_null() {
                Ok(Interface::from_raw(pv))
            } else {
                Err(hr.into())
            }
        }
    }
}

impl ITfFunction_Impl for DadaTsf_Impl {
    fn GetDisplayName(&self) -> Result<BSTR> {
        Ok(BSTR::from("哒哒输入法设置"))
    }
}

impl ITfFnConfigure_Impl for DadaTsf_Impl {
    fn Show(&self, _hwndparent: HWND, _langid: u16, _rguidprofile: *const GUID) -> Result<()> {
        dlog("ITfFnConfigure::Show -> launch settings");
        crate::tsf::launch_settings();
        Ok(())
    }
}
