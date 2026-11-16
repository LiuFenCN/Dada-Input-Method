//! TSF 文本服务注册模块（Rust 重写，蓝图 WeaselTSF/Server.cpp + Register.cpp）
//!
//! 导出：DllGetClassObject / DllCanUnloadNow / DllRegisterServer / DllUnregisterServer
//! 注册：HKCR\CLSID + InprocServer32 + TIP 分类 + 输入法 Profile（ITfInputProcessorProfileMgr）

use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicI32, Ordering};
use std::ffi::c_void;
use windows::core::{implement, GUID, HRESULT, Interface, IUnknown, PCWSTR, Ref, BOOL};
use windows::Win32::Foundation::{
    CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_INVALIDARG, S_FALSE, S_OK, WIN32_ERROR,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CLSCTX_ALL, CLSCTX_INPROC_SERVER, IClassFactory, IClassFactory_Impl,
};
use windows::Win32::System::LibraryLoader::{
    GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
    GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
};
use windows::Win32::System::Registry::{
    RegCreateKeyExW, RegDeleteTreeW, RegSetValueExW, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER,
    HKEY_LOCAL_MACHINE, HKEY, KEY_WRITE,
    REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows::Win32::UI::TextServices::*;

use crate::tsf::DadaTsf;

// 【哒哒输入法】独立 CLSID/Profile GUID（与 weasel 版一致）
pub const CLSID_TEXT_SERVICE: GUID = GUID::from_u128(0xf9a5d8c2_e8b3_4d71_9f2a_1c6b5e4d3f2a);
pub const GUID_PROFILE: GUID = GUID::from_u128(0xb7c3e4f1_92d8_4a6b_85e2_7f1a3c5d9e6b);
/// 【v73】系统保留的语言栏 item GUID（weasel Globals.cpp 同款）：Win8+ 任务栏
/// 「输入指示」只渲染该 GUID 的按钮；自定义 GUID 只进默认隐藏的旧浮动语言栏。
pub const GUID_LBI_INPUTMODE: GUID = GUID::from_u128(0x2c77a81e_41cc_4178_a3a7_5f8a987568e6);
pub const GUID_DISPLAY_ATTR_INPUT: GUID = GUID::from_u128(0x2ac87e79_3260_4b32_9dea_f8390976c20b);

const TEXT_SERVICE_DESC: &str = "哒哒输入法";
const THREADING_MODEL: &str = "Apartment";

// MAKELANGID(LANG_CHINESE, SUBLANG_*)
const LANGID_HANS: u16 = 0x0804;
const LANGID_HANT: u16 = 0x0404;
const LANGID_HONGKONG: u16 = 0x0c04;
const LANGID_MACAU: u16 = 0x1404;
const LANGID_SINGAPORE: u16 = 0x1004;

/// DLL 引用计数
static DLL_REF: AtomicI32 = AtomicI32::new(-1);
fn dll_addref() {
    DLL_REF.fetch_add(1, Ordering::SeqCst);
}
fn dll_release() {
    DLL_REF.fetch_sub(1, Ordering::SeqCst);
}

/// IClassFactory：创建 DadaTsf 文本服务实例
#[implement(IClassFactory)]
pub struct DadaClassFactory;

impl IClassFactory_Impl for DadaClassFactory_Impl {
    fn CreateInstance(
        &self,
        punkouter: Ref<'_, IUnknown>,
        riid: *const GUID,
        ppvobject: *mut *mut core::ffi::c_void,
    ) -> windows::core::Result<()> {
        if ppvobject.is_null() {
            return Err(E_INVALIDARG.into());
        }
        unsafe { *ppvobject = core::ptr::null_mut() };
        if !punkouter.is_null() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let com: windows::core::ComObject<DadaTsf> = DadaTsf::default().into();
        let unknown: IUnknown = com.to_interface();
        let hr = unsafe { unknown.query(riid, ppvobject) };
        drop(unknown);
        drop(com);
        hr.ok()
    }

    fn LockServer(&self, flock: BOOL) -> windows::core::Result<()> {
        if flock.as_bool() {
            dll_addref();
        } else {
            dll_release();
        }
        Ok(())
    }
}

/// 文本服务入口：COM 通过 DllGetClassObject 获取 IClassFactory
#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(
    rclsid: *const GUID,
    riid: *const GUID,
    ppv: *mut *mut core::ffi::c_void,
) -> HRESULT {
    if ppv.is_null() || rclsid.is_null() || riid.is_null() {
        return E_INVALIDARG;
    }
    if *rclsid != CLSID_TEXT_SERVICE {
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    // 【v231】兜底 + 取证：DllMain 里的 pin 万一因为 loader lock 重入被拒（极少数宿主），
    // 这里（普通调用上下文，无 loader lock）再钉一次。顺手留一行日志，
    // 事后能确认那个进程跑的是"不可卸载"版本 —— 之前排查 Steam 崩溃时就是因为
    // 无法从日志看出模块到底被卸没被卸，才拖了那么久。
    {
        static PIN_ONCE: std::sync::Once = std::sync::Once::new();
        PIN_ONCE.call_once(|| {
            let base = crate::tsf::DLL_MODULE.load(Ordering::SeqCst) as *mut core::ffi::c_void;
            pin_self_module(base);
            crate::tsf::dlog("[v231] module pinned: CoFreeLibrary can no longer unload this DLL");
        });
    }
    // 每次创建类工厂（调用频率极低，无需静态缓存）
    let com: windows::core::ComObject<DadaClassFactory> = DadaClassFactory.into();
    let factory: IUnknown = com.to_interface();
    let hr = unsafe { factory.query(riid, ppv) };
    drop(factory);
    drop(com);
    hr
}

/// ================= fail fast (0xc0000409) 诊断 =================
/// 宿主（Chromium 系）打字闪退 = 进程内某处主动 RaiseFailFastException。
/// 本 VEH 在崩溃瞬间抓 RIP/栈/模块列表写入 failfast.log，用于定位触发点。
/// 仅在 0xc0000409 时介入，写完日志返回 CONTINUE_SEARCH，不影响崩溃流程。

#[repr(C)]
struct XcpRecord {
    code: u32,
    flags: u32,
    rec: *mut XcpRecord,
    addr: *mut c_void,
    nparams: u32,
    _pad: u32,
    info: [u64; 15],
}
#[repr(C)]
struct XcpPointers {
    rec: *mut XcpRecord,
    ctx: *mut c_void,
}
#[repr(C)]
struct ModEntryW {
    dw_size: u32,
    mod_id: u32,
    proc_id: u32,
    glb_use: u32,
    proc_use: u32,
    base: *mut u8,
    mod_size: u32,
    hmod: *mut c_void,
    sz_mod: [u16; 256],
    sz_path: [u16; 260],
}

#[allow(non_snake_case)]
unsafe extern "system" {
    fn AddVectoredExceptionHandler(first: u32, handler: *const c_void) -> *mut c_void;
    fn CreateFileA(name: *const i8, access: u32, share: u32, sec: *const c_void, disp: u32, flags: u32, tmpl: *const c_void) -> *mut c_void;
    fn WriteFile(h: *mut c_void, buf: *const c_void, n: u32, written: *mut u32, ov: *const c_void) -> i32;
    fn SetFilePointer(h: *mut c_void, dist: i32, dist_hi: *mut i32, method: u32) -> u32;
    fn CloseHandle(h: *mut c_void) -> i32;
    fn VirtualAlloc(addr: *const c_void, size: usize, alloc_type: u32, protect: u32) -> *mut c_void;
    fn RtlLookupFunctionEntry(control_pc: u64, image_base: *mut *mut c_void, history: *mut c_void) -> *const c_void;
    fn RtlVirtualUnwind(flags: u32, image_base: *mut c_void, control_pc: u64, entry_data: *const c_void, context_record: *mut c_void, handler_data: *mut *mut c_void, establisher_frame: *mut u64, context_pointers: *mut c_void) -> u64;
}

static FF_INSTALLED: AtomicBool = AtomicBool::new(false);
static FF_LOG: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
// 崩溃日志路径在 ATTACH 时解析好（本 DLL 同目录\data\failfast.log，ANSI + \0 结尾）。
// VEH 里零分配零查找，直接取指针。
static FF_LOG_PATH: AtomicPtr<u8> = AtomicPtr::new(std::ptr::null_mut());
// 预分配堆暂存区：VEH 处理栈溢出（STATUS_STACK_OVERFLOW）时自身不能再申请栈，
// 否则 __chkstk 二次崩溃、日志丢失（v26 教训：85KB 栈帧正是这么炸的）。
static FF_SCRATCH: AtomicPtr<u8> = AtomicPtr::new(std::ptr::null_mut());
const FF_SCRATCH_SIZE: usize = 96 * 1024;

/// 安装 fail fast 诊断 VEH（DllMain PROCESS_ATTACH 调用；幂等）
pub fn install_failfast_diag() {
    if FF_INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }
    // 预解析崩溃日志路径（跟随安装目录）；解析失败则 VEH 直接跳过落盘
    let dir = crate::tsf::install_dir();
    if !dir.as_os_str().is_empty() {
        let s = format!("{}\0", dir.join("data").join("failfast.log").display());
        let bytes: Box<[u8]> = s.into_bytes().into_boxed_slice();
        FF_LOG_PATH.store(Box::leak(bytes).as_mut_ptr(), Ordering::SeqCst);
    }
    unsafe {
        let scratch = VirtualAlloc(std::ptr::null(), FF_SCRATCH_SIZE, 0x1000 /*MEM_COMMIT*/, 4 /*PAGE_READWRITE*/);
        if !scratch.is_null() {
            FF_SCRATCH.store(scratch as *mut u8, Ordering::SeqCst);
        }
        let _ = AddVectoredExceptionHandler(1, failfast_veh as *const c_void);
    }
}

unsafe extern "system" fn failfast_veh(ep: *mut XcpPointers) -> i32 {
    unsafe {
        if ep.is_null() {
            return 0;
        }
        let rec = (*ep).rec;
        let code = if rec.is_null() { 0 } else { (*rec).code };
        if code != 0xc0000409 && code != 0xc0000005 && code != 0xc000041d && code != 0x80000003 && code != 0xc00000fd {
            return 0; // EXCEPTION_CONTINUE_SEARCH
        }
        // 每进程最多记 4 条，避免崩溃循环刷爆日志
        static FF_COUNT: AtomicI32 = AtomicI32::new(0);
        if FF_COUNT.fetch_add(1, Ordering::SeqCst) >= 4 {
            return 0;
        }
        let scratch = FF_SCRATCH.load(Ordering::SeqCst);
        if scratch.is_null() {
            return 0; // 无堆暂存区，放弃记录（绝不用栈缓冲——栈溢出时必炸）
        }
        let ctx = (*ep).ctx as *const u8;
        // CONTEXT_x64 真实偏移：Rax=0x78 Rcx=0x80 Rdx=0x88 Rsp=0x98 Rbp=0xA0 R8=0xB8 R9=0xC0 Rip=0xF8
        let gpr = |off: usize| -> u64 { if ctx.is_null() { 0 } else { *(ctx.add(off) as *const u64) } };
        let rip = gpr(0xF8);
        let rsp = gpr(0x98);
        let rbp = gpr(0xA0);
        let param = if (*rec).nparams > 0 { (*rec).info[0] } else { 0 };
        let param1 = if (*rec).nparams > 1 { (*rec).info[1] } else { 0 };
        let mut h = FF_LOG.load(Ordering::SeqCst);
        if h.is_null() {
            let path = FF_LOG_PATH.load(Ordering::SeqCst);
            if path.is_null() {
                return 0;
            }
            let f = CreateFileA(
                path as *const i8,
                0x40000000, // GENERIC_WRITE
                1 | 2,      // SHARE_READ|SHARE_WRITE
                std::ptr::null(),
                4,          // OPEN_ALWAYS
                0x80,       // NORMAL
                std::ptr::null(),
            );
            if !f.is_null() && f as usize != usize::MAX {
                let _ = SetFilePointer(f, 0, std::ptr::null_mut(), 2); // FILE_END
                h = f;
                FF_LOG.store(h, Ordering::SeqCst);
            }
        }
        if !h.is_null() {
            // 全部写堆暂存区，处理函数本身零栈分配
            let mut n = 0usize;
            std::ptr::copy_nonoverlapping(b"DADAFSTK".as_ptr(), scratch.add(n), 8);
            n += 8;
            for v in [code as u64, rip, rsp, rbp, param, param1] {
                std::ptr::write_unaligned(scratch.add(n) as *mut u64, v);
                n += 8;
            }
            let mut written = 0u32;
            // 先落盘 header（code/rip/rsp）：即便后续回溯出错，现场已记录
            let _ = WriteFile(h, scratch as *const c_void, n as u32, &mut written, std::ptr::null());
            // 栈回溯：用 RtlVirtualUnwind 按表展开（不盲扫栈内存，避免越界二次崩溃）。
            // 每帧写 [Rip, Rsp]；递归环呈现为重复 Rip 序列。
            // CONTEXT 副本放堆暂存区尾部（scratch 前 16KB 已被记录占用，从 16KB 处起用）。
            let ctxcopy = scratch.add(16 * 1024);
            if !ctx.is_null() {
                std::ptr::copy_nonoverlapping(ctx, ctxcopy, 1232); // sizeof(CONTEXT_x64)=1232
                let mut frames = 0u32;
                let mut cur_rip = rip;
                while frames < 64 {
                    let mut image_base: *mut c_void = std::ptr::null_mut();
                    let entry = RtlLookupFunctionEntry(cur_rip, &mut image_base, std::ptr::null_mut());
                    if entry.is_null() || image_base.is_null() {
                        break;
                    }
                    // HandlerData/EstabFrame 不需要，传可写空位
                    let mut hd: *mut c_void = std::ptr::null_mut();
                    let mut ef: u64 = 0;
                    let prev_sp = *(ctxcopy.add(0x98) as *const u64);
                    let next = RtlVirtualUnwind(
                        0,
                        image_base,
                        cur_rip,
                        entry,
                        ctxcopy as *mut c_void,
                        &mut hd,
                        &mut ef,
                        std::ptr::null_mut(),
                    );
                    let new_rip = *(ctxcopy.add(0xF8) as *const u64);
                    let new_sp = *(ctxcopy.add(0x98) as *const u64);
                    if n + 16 > 16 * 1024 {
                        break; // 帧区上限 16KB，再往上是 ctxcopy
                    }
                    std::ptr::write_unaligned(scratch.add(n) as *mut u64, new_rip);
                    std::ptr::write_unaligned(scratch.add(n + 8) as *mut u64, new_sp);
                    n += 16;
                    frames += 1;
                    if next == 0 || new_rip == 0 || (new_sp != 0 && new_sp <= prev_sp) {
                        break;
                    }
                    cur_rip = new_rip;
                }
                let _ = frames;
                let _ = WriteFile(h, scratch.add(56) as *const c_void, (n - 56) as u32, &mut written, std::ptr::null());
            }
        }
        0 // CONTINUE_SEARCH：让 WER/宿主默认处理继续
    }
}

/// 【v231】把本模块**钉死**在宿主进程里，让任何 `FreeLibrary` / `CoFreeLibrary` 都无法卸载。
///
/// 为什么 `DllCanUnloadNow` 恒 S_FALSE 不够：TSF 框架（msctf）是用
/// `CoLoadLibrary` / `CoFreeLibrary` **显式**管理 TIP DLL 加载/卸载的，
/// 而 `CoFreeLibrary` 根本不看 `DllCanUnloadNow`。
///
/// 实测后果（2026-10-25 Steam 连崩 4 次，WER 全是
/// `dada_tsf_v226.dll_unloaded` / 0xc0000005 / 偏移恒 0x3d0c0）：
/// 本 DLL 里有一批**生命周期比 COM 对象长**的东西 —— 候选窗线程、游戏检测线程、
/// 注册过的窗口类（`lpfnWndProc` 在 DLL 里）、40ms 菜单轮询、直到进程退出才清理的
/// COM sink。模块被卸走之后它们照旧在跑，一跳回原地址就是访问违例，
/// 于是宿主（Steam）整个闪退。
///
/// `GET_MODULE_HANDLE_EX_FLAG_PIN` 是微软**专门为此场景**提供的标志：
/// loader 永久加一次引用并标记 pinned，之后引用计数再也减不到 0。
/// 用 `FROM_ADDRESS` 让 loader 按本函数地址反查所属模块 —— 部署文件名带版本号
/// （`dada_tsf_v231.dll`），写死路径必然出错。
///
/// 幂等，重复调用无害（引用计数只按 pin 语义处理一次）。
unsafe fn pin_self_module(module: *mut core::ffi::c_void) {
    unsafe extern "system" {
        fn GetModuleHandleExW(flags: u32, name: *const u16, out: *mut *mut core::ffi::c_void) -> i32;
        fn GetLastError() -> u32;
    }
    const GET_MODULE_HANDLE_EX_FLAG_PIN: u32 = 0x0000_0001;
    const GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS: u32 = 0x0000_0004;
    let mut h: *mut core::ffi::c_void = std::ptr::null_mut();
    // 【v312】用 DllMain 给的**模块基址**做 FROM_ADDRESS 锚点。
    // 原来传的是 `pin_self_module` 函数地址：开了 LTO 后它可能落在跳转桩上，
    // 结果拿不到模块句柄（PIN 静默失败），宿主每次 Deactivate 都能真的
    // FreeLibrary → 我们的候选窗线程被成批杀掉（日志里每 ~10 秒一次 DETACH）。
    let ok = GetModuleHandleExW(
        GET_MODULE_HANDLE_EX_FLAG_PIN | GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
        module as *const u16,
        &mut h,
    );
    if ok == 0 {
        crate::tsf::dlog(&format!(
            "pin_self_module FAILED module=0x{:x} err={}",
            module as usize,
            GetLastError()
        ));
    } else {
        crate::tsf::dlog(&format!("pin_self_module ok h=0x{:x}", h as usize));
    }
}

/// DLL 入口：PROCESS_DETACH（进程退出/卸载本 DLL）时停止所有自建后台线程，
/// 避免 DLL 已卸载后线程仍执行已释放代码 → 0xC0000005 宿主进程闪退。
#[no_mangle]
pub unsafe extern "system" fn DllMain(
    module: *mut core::ffi::c_void,
    reason: u32,
    _reserved: *mut core::ffi::c_void,
) -> i32 {
    if reason == 1 {
        // DLL_PROCESS_ATTACH
        // 【v180】保存 DLL 自身模块句柄：低级键盘钩子 SetWindowsHookExW 需要 hMod 指向
        // 回调所在模块（DllMain 的 module 参数 100% 正确，避免运行时反查失败回退 EXE 句柄
        // 导致 1426 ERROR_INVALID_HOOK_FILTER）。
        crate::tsf::DLL_MODULE.store(module as usize, Ordering::SeqCst);
        // 【v231】先钉住模块，再做任何会创建线程/窗口/回调的初始化。
        // 在 loader lock 内调 GetModuleHandleExW(PIN) 是安全的（同线程重入 loader lock），
        // 这也是各家输入法 DLL 的常规做法。
        pin_self_module(module);
        // 崩溃取证 VEH：抓 c0000005 现场 RIP/寄存器/栈顶，定位 GetIids 桩真实调用方。
        install_failfast_diag();
    }
    // 【v317】这里是"候选窗总是消失"的真凶：
    //   DLL_PROCESS_DETACH = 0，DLL_THREAD_DETACH = 3。
    //   v311 起把 reason==3 当成"进程卸载"，于是**宿主里任意一个线程退出**
    //   （Chromium 每次按键后回收 pooled 编辑线程、我们自己的临时线程…）
    //   都会触发 shutdown_all()：给候选窗线程和自己的消息循环发 WM_QUIT，
    //   窗口被 DestroyWindow，日志里表现为每几秒一次 "DllMain DETACH" +
    //   "cand window dead -> rebuild"。用户观感就是"打字时候选窗老是没了，
    //   按一下 - 才回来"。线程退出不需要、也绝不能去关停常驻线程。
    if reason == 0 {
        crate::tsf::dlog(&format!(
            "DllMain PROCESS_DETACH ver={} module=0x{:x}",
            crate::tsf::DLL_VERSION,
            module as usize
        ));
        crate::bg_threads::shutdown_all();
    }
    1
}

#[no_mangle]
pub unsafe extern "system" fn DllCanUnloadNow() -> HRESULT {
    // 恒 S_FALSE：拒绝被 FreeLibrary。常驻后台线程（候选窗/游戏检测）与宿主
    // 生命周期一致，卸载会导致线程执行已解除映射代码 → 宿主 c0000005 闪退。
    S_FALSE
}

fn clsid_string() -> String {
    format!(
        "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
        CLSID_TEXT_SERVICE.data1, CLSID_TEXT_SERVICE.data2, CLSID_TEXT_SERVICE.data3,
        CLSID_TEXT_SERVICE.data4[0], CLSID_TEXT_SERVICE.data4[1], CLSID_TEXT_SERVICE.data4[2],
        CLSID_TEXT_SERVICE.data4[3], CLSID_TEXT_SERVICE.data4[4], CLSID_TEXT_SERVICE.data4[5],
        CLSID_TEXT_SERVICE.data4[6], CLSID_TEXT_SERVICE.data4[7]
    )
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// DLL 自身完整路径（GetModuleHandleExW 从代码地址取模块句柄，
/// 避免 GetModuleFileNameW(None) 返回宿主 exe 路径）
pub fn dll_path() -> String {
    unsafe {
        let mut hmod = windows::Win32::Foundation::HMODULE::default();
        let addr = dll_path as *const core::ffi::c_void as *const u16;
        let ok = GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCWSTR(addr),
            &mut hmod,
        );
        if ok.is_err() || hmod.0.is_null() {
            return String::new();
        }
        let mut path_buf = [0u16; 1024];
        let len = GetModuleFileNameW(Some(hmod), &mut path_buf);
        String::from_utf16_lossy(&path_buf[..len as usize])
    }
}

/// 注册文本服务（HKCR\CLSID + InprocServer32）
unsafe fn register_server() -> bool {
    let clsid_key = format!("CLSID\\{}", clsid_string());
    let clsid_wide = wide(&clsid_key);
    let desc_wide = wide(TEXT_SERVICE_DESC);
    let inproc_wide = wide("InprocServer32");
    let model_wide = wide(THREADING_MODEL);

    let mut hkey: HKEY = HKEY::default();
    let r = RegCreateKeyExW(
        HKEY_CLASSES_ROOT,
        PCWSTR(clsid_wide.as_ptr()),
        None,
        None,
        REG_OPTION_NON_VOLATILE,
        KEY_WRITE,
        None,
        &mut hkey,
        None,
    );
    if r != WIN32_ERROR(0) {
        return false;
    }
    let desc_bytes =
        unsafe { std::slice::from_raw_parts(desc_wide.as_ptr() as *const u8, desc_wide.len() * 2) };
    let _ = RegSetValueExW(hkey, PCWSTR::null(), None, REG_SZ, Some(desc_bytes));

    let mut hsub: HKEY = HKEY::default();
    let r2 = RegCreateKeyExW(
        hkey,
        PCWSTR(inproc_wide.as_ptr()),
        None,
        None,
        REG_OPTION_NON_VOLATILE,
        KEY_WRITE,
        None,
        &mut hsub,
        None,
    );
    if r2 != WIN32_ERROR(0) {
        return false;
    }
    // DLL 全路径（模块句柄而非宿主 exe）
    let dll_path = dll_path();
    let path_wide = wide(&dll_path);
    let path_bytes =
        unsafe { std::slice::from_raw_parts(path_wide.as_ptr() as *const u8, path_wide.len() * 2) };
    let _ = RegSetValueExW(hsub, PCWSTR::null(), None, REG_SZ, Some(path_bytes));
    let tm_name_wide = wide("ThreadingModel");
    let model_bytes =
        unsafe { std::slice::from_raw_parts(model_wide.as_ptr() as *const u8, model_wide.len() * 2) };
    let _ = RegSetValueExW(hsub, PCWSTR(tm_name_wide.as_ptr()), None, REG_SZ, Some(model_bytes));
    true
}

/// 注册输入法 Profile（ITfInputProcessorProfileMgr）
unsafe fn register_profiles() -> bool {
    let mgr: windows::core::Result<ITfInputProcessorProfileMgr> =
        CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_ALL);
    let Ok(mgr) = mgr else { return false };

    let icon_wide = wide(&dll_path());
    let desc_wide = wide(TEXT_SERVICE_DESC);

    // 【v79】只注册简体一个 profile（繁体/港澳新不再单独出现输入法条目）
    let langs: [(u16, bool); 1] = [(LANGID_HANS, true)];
    for (lang, enable) in langs {
        let r = mgr.RegisterProfile(
            &CLSID_TEXT_SERVICE,
            lang,
            &GUID_PROFILE,
            desc_wide.as_slice(),
            icon_wide.as_slice(),
            0,
            windows::Win32::UI::Input::KeyboardAndMouse::HKL::default(),
            0,
            enable,
            0,
        );
        if r.is_err() {
            return false;
        }
    }
    true
}

/// TSF 分类（0.61 提供的 TFCAT GUID）
/// 【v103 回退 DUALMODE】用户证实 weasel 同机曾正常 → in-proc langbar 路径是通的。
/// v100 的 DUALMODE-only「一闪而过」恰证：DUALMODE 系统指示器对 in-proc TIP 只画
/// 首帧不持续，反而与 langbar button 路径互斥。weasel 无 DUALMODE，忠实复刻即去掉。
/// 【v104 对齐 weasel Register.cpp SupportCategories0 共 16 项】补上
/// PROPSTYLE_CUSTOM / STATICCOMPACT / DISPLAYATTRIBUTE*。对照实验已证明分类
/// 不是按钮消失的根因（同注册表换 DLL 即翻转），但缺项会让 dada 自注册时
/// 与 weasel 行为不一致。GUID_TFCAT_PROPSTYLE_CUSTOM/STATICCOMPACT 的
/// windows crate 未导出，值取自 weaselx64.dll 与 msctf.h 一致的字面量。
const GUID_TFCAT_PROPSTYLE_CUSTOM: GUID =
    GUID::from_u128(0x24af3031_852d_40a2_bc09_8992898ce722);
const GUID_TFCAT_PROPSTYLE_STATICCOMPACT: GUID =
    GUID::from_u128(0x85f9794b_4d19_40d8_8864_4e747371a66d);

const CATEGORIES: [GUID; 16] = [
    GUID_TFCAT_CATEGORY_OF_TIP,
    GUID_TFCAT_TIP_KEYBOARD,
    GUID_TFCAT_TIPCAP_SECUREMODE,
    GUID_TFCAT_TIPCAP_UIELEMENTENABLED,
    GUID_TFCAT_TIPCAP_INPUTMODECOMPARTMENT,
    GUID_TFCAT_TIPCAP_COMLESS,
    GUID_TFCAT_TIPCAP_WOW16,
    GUID_TFCAT_TIPCAP_IMMERSIVESUPPORT,
    GUID_TFCAT_TIPCAP_SYSTRAYSUPPORT,
    GUID_TFCAT_PROP_AUDIODATA,
    GUID_TFCAT_PROP_INKDATA,
    GUID_TFCAT_PROPSTYLE_CUSTOM,
    GUID_TFCAT_PROPSTYLE_STATIC,
    GUID_TFCAT_PROPSTYLE_STATICCOMPACT,
    GUID_TFCAT_DISPLAYATTRIBUTEPROVIDER,
    GUID_TFCAT_DISPLAYATTRIBUTEPROPERTY,
];

unsafe fn register_categories() -> bool {
    let cat: windows::core::Result<ITfCategoryMgr> =
        CoCreateInstance(&CLSID_TF_CategoryMgr, None, CLSCTX_INPROC_SERVER);
    let Ok(cat) = cat else { return false };
    for g in CATEGORIES {
        let r = cat.RegisterCategory(&CLSID_TEXT_SERVICE, &g, &CLSID_TEXT_SERVICE);
        if r.is_err() {
            return false;
        }
    }
    true
}

unsafe fn delete_reg_key(hive: HKEY, subkey: &str) {
    let wide = wide(subkey);
    let _ = RegDeleteTreeW(hive, PCWSTR(wide.as_ptr()));
}

unsafe fn unregister_profiles() {
    let mgr: windows::core::Result<ITfInputProcessorProfileMgr> =
        CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_ALL);
    let Ok(mgr) = mgr else { return };
    for lang in [LANGID_HANS, LANGID_HANT, LANGID_HONGKONG, LANGID_MACAU, LANGID_SINGAPORE] {
        let _ = mgr.UnregisterProfile(&CLSID_TEXT_SERVICE, lang, &GUID_PROFILE, 0);
    }
}

unsafe fn unregister_categories() {
    let cat: windows::core::Result<ITfCategoryMgr> =
        CoCreateInstance(&CLSID_TF_CategoryMgr, None, CLSCTX_INPROC_SERVER);
    let Ok(cat) = cat else { return };
    for g in CATEGORIES {
        let _ = cat.UnregisterCategory(&CLSID_TEXT_SERVICE, &g, &CLSID_TEXT_SERVICE);
    }
}

#[no_mangle]
pub unsafe extern "system" fn DllRegisterServer() -> HRESULT {
    if register_server() && register_profiles() && register_categories() {
        S_OK
    } else {
        let _ = DllUnregisterServer();
        windows::core::HRESULT(0x8000_4005u32 as i32) // E_FAIL
    }
}

#[no_mangle]
pub unsafe extern "system" fn DllUnregisterServer() -> HRESULT {
    unregister_profiles();
    unregister_categories();
    let cs = clsid_string();
    delete_reg_key(HKEY_CLASSES_ROOT, &format!("CLSID\\{}", cs));
    // 【2026-11-09】这里原来拼成 "Microsft"，而且挂在 HKCR 下（HKCR 没有
    // Software\\... 路径），等于从来没删掉过任何 TIP 键。HKLM/HKCU 里的
    // 旧多语言 LanguageProfile 因此长期残留，Win+Space 列表里凭空多出
    // 「繁体中文(台湾/香港/澳门)」几个带哒图标的键盘。
    let tip = format!("SOFTWARE\\Microsoft\\CTF\\TIP\\{}", cs);
    delete_reg_key(HKEY_LOCAL_MACHINE, &tip);
    delete_reg_key(HKEY_CURRENT_USER, &tip);
    // 顺带清掉 v79 之前注册的 4 个非简体 langid（HKLM / HKCU 两处）。
    for lang in ["0x00000404", "0x00000c04", "0x00001004", "0x00001404"] {
        let k = format!("{}\\LanguageProfile\\{}", tip, lang);
        delete_reg_key(HKEY_LOCAL_MACHINE, &k);
        delete_reg_key(HKEY_CURRENT_USER, &k);
    }
    S_OK
}
