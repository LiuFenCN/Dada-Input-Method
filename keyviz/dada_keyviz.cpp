// dada_keyviz.cpp — 哒哒输入法 · 按键可视化（Keyviz 风格基础版）
// 全局低级键盘钩子 + 屏幕下方半透明气泡，实时显示最近按下的按键组合。
// 控制：注册表 HKCU\Software\Dadashurufa\DadaIME\KeyvizEnabled=1 启用。
// 编译：cl /EHsc /O2 /MD dada_keyviz.cpp /link gdiplus.lib user32.lib gdi32.lib shell32.lib advapi32.lib
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <objidl.h>
#include <gdiplus.h>
#include <string>
#include <vector>
#include <unordered_map>

#pragma comment(lib, "gdiplus.lib")

static HINSTANCE g_hInst = nullptr;
static HHOOK g_hook = nullptr;
static HWND g_hwnd = nullptr;
static const UINT_PTR kTimerHide = 1;
static const int kShowMs = 900;   // 无按键后停留时长
static volatile LONG g_pending = 0;

using namespace Gdiplus;

// 手动构造圆角矩形路径（GDI+ 无内置圆角矩形）
static void AddRoundedRect(GraphicsPath& path, REAL x, REAL y, REAL w, REAL h, REAL r) {
    REAL d = r * 2;
    path.StartFigure();
    path.AddArc(x, y, d, d, 180, 90);
    path.AddArc(x + w - d, y, d, d, 270, 90);
    path.AddArc(x + w - d, y + h - d, d, d, 0, 90);
    path.AddArc(x, y + h - d, d, d, 90, 90);
    path.CloseFigure();
}

// ---- 注册表读取 ----
static bool KeyvizEnabled() {
    HKEY hk = nullptr;
    DWORD v = 0, sz = sizeof(v);
    if (RegOpenKeyExA(HKEY_CURRENT_USER, "Software\\Dadashurufa\\DadaIME", 0,
                      KEY_READ, &hk) == ERROR_SUCCESS) {
        RegQueryValueExA(hk, "KeyvizEnabled", nullptr, nullptr, (LPBYTE)&v, &sz);
        RegCloseKey(hk);
    }
    return v == 1;
}

// ---- 按键名映射 ----
static std::wstring KeyName(DWORD vk) {
    static const std::unordered_map<DWORD, const wchar_t*> map = {
        {VK_SPACE, L"Space"}, {VK_RETURN, L"Enter"}, {VK_BACK, L"Backspace"},
        {VK_TAB, L"Tab"}, {VK_ESCAPE, L"Esc"}, {VK_DELETE, L"Delete"},
        {VK_INSERT, L"Insert"}, {VK_HOME, L"Home"}, {VK_END, L"End"},
        {VK_PRIOR, L"PageUp"}, {VK_NEXT, L"PageDown"},
        {VK_LEFT, L"\u2190"}, {VK_RIGHT, L"\u2192"}, {VK_UP, L"\u2191"}, {VK_DOWN, L"\u2193"},
        {VK_CAPITAL, L"Caps"}, {VK_NUMLOCK, L"NumLock"}, {VK_SCROLL, L"ScrollLock"},
        {VK_LWIN, L"Win"}, {VK_RWIN, L"Win"},
        {VK_APPS, L"Menu"},
        {VK_SHIFT, L""}, {VK_LSHIFT, L""}, {VK_RSHIFT, L""},
        {VK_CONTROL, L""}, {VK_LCONTROL, L""}, {VK_RCONTROL, L""},
        {VK_MENU, L""}, {VK_LMENU, L""}, {VK_RMENU, L""},
        {VK_OEM_1, L";"}, {VK_OEM_PLUS, L"="}, {VK_OEM_COMMA, L","},
        {VK_OEM_MINUS, L"-"}, {VK_OEM_PERIOD, L"."}, {VK_OEM_2, L"/"},
        {VK_OEM_3, L"`"}, {VK_OEM_4, L"["}, {VK_OEM_5, L"\\"}, {VK_OEM_6, L"]"},
        {VK_OEM_7, L"'"}, {VK_OEM_102, L"\\"},
    };
    auto it = map.find(vk);
    if (it != map.end())
        return it->second;
    if (vk >= VK_F1 && vk <= VK_F24)
        return L"F" + std::to_wstring(vk - VK_F1 + 1);
    if (vk >= VK_NUMPAD0 && vk <= VK_NUMPAD9)
        return L"Num" + std::to_wstring(vk - VK_NUMPAD0);
    if (vk >= 'A' && vk <= 'Z')
        return std::wstring(1, (wchar_t)vk);
    if (vk >= '0' && vk <= '9')
        return std::wstring(1, (wchar_t)vk);
    // 其它：尝试 ToUnicodeEx 获取字符
    BYTE ks[256] = {0};
    WCHAR buf[8] = {0};
    UINT sc = MapVirtualKeyW(vk, MAPVK_VK_TO_VSC);
    if (ToUnicodeEx(vk, sc, ks, buf, 8, 0, nullptr) == 1)
        return std::wstring(buf);
    return L"";
}

// ---- 钩子回调：收集当前按键组合 ----
static LRESULT CALLBACK HookProc(int code, WPARAM wParam, LPARAM lParam) {
    if (code == HC_ACTION) {
        auto* info = reinterpret_cast<KBDLLHOOKSTRUCT*>(lParam);
        if (wParam == WM_KEYDOWN || wParam == WM_SYSKEYDOWN) {
            if (info->vkCode == VK_LSHIFT || info->vkCode == VK_RSHIFT ||
                info->vkCode == VK_LCONTROL || info->vkCode == VK_RCONTROL ||
                info->vkCode == VK_LMENU || info->vkCode == VK_RMENU ||
                info->vkCode == VK_LWIN || info->vkCode == VK_RWIN) {
                // 修饰键按下：组合会在普通键触发时统一展示，这里先触发一次刷新
                InterlockedExchange(&g_pending, 1);
                PostMessageW(g_hwnd, WM_USER + 1, 0, 0);
                return CallNextHookEx(nullptr, code, wParam, lParam);
            }
            InterlockedExchange(&g_pending, 1);
            PostMessageW(g_hwnd, WM_USER + 1, (WPARAM)info->vkCode, 0);
        }
    }
    return CallNextHookEx(nullptr, code, wParam, lParam);
}

// ---- 窗口过程 ----
static LRESULT CALLBACK WndProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    switch (msg) {
        case WM_CREATE: {
            SetTimer(hwnd, kTimerHide, kShowMs, nullptr);
            return 0;
        }
        case WM_USER + 1: {
            // 组装按键文本：修饰键 + 主键
            std::wstring text;
            auto addMod = [&](int vk, const wchar_t* name) {
                if (GetAsyncKeyState(vk) & 0x8000) {
                    if (!text.empty()) text += L" + ";
                    text += name;
                }
            };
            addMod(VK_LCONTROL, L"Ctrl");
            addMod(VK_RCONTROL, L"Ctrl");
            addMod(VK_LMENU, L"Alt");
            addMod(VK_RMENU, L"Alt");
            addMod(VK_LSHIFT, L"Shift");
            addMod(VK_RSHIFT, L"Shift");
            addMod(VK_LWIN, L"Win");
            addMod(VK_RWIN, L"Win");
            if (wp) {
                std::wstring k = KeyName((DWORD)wp);
                if (!k.empty()) {
                    if (!text.empty()) text += L" + ";
                    text += k;
                }
            }
            if (text.empty())
                break;
            // 更新窗口
            SetWindowTextW(hwnd, text.c_str());
            ShowWindow(hwnd, SW_SHOWNA);
            SetLayeredWindowAttributes(hwnd, 0, 235, LWA_ALPHA);
            InvalidateRect(hwnd, nullptr, TRUE);
            SetTimer(hwnd, kTimerHide, kShowMs, nullptr);
            InterlockedExchange(&g_pending, 0);
            return 0;
        }
        case WM_TIMER: {
            if (wp == kTimerHide) {
                SetLayeredWindowAttributes(hwnd, 0, 0, LWA_ALPHA);
                ShowWindow(hwnd, SW_HIDE);
                KillTimer(hwnd, kTimerHide);
            }
            return 0;
        }
        case WM_PAINT: {
            PAINTSTRUCT ps;
            HDC hdc = BeginPaint(hwnd, &ps);
            RECT rc;
            GetClientRect(hwnd, &rc);
            Gdiplus::Graphics g(hdc);
            g.SetSmoothingMode(SmoothingModeAntiAlias);
            // 半透明背景
            Gdiplus::SolidBrush bg(Color(200, 24, 24, 28));
            Gdiplus::GraphicsPath path;
            AddRoundedRect(path, 1, 1, (REAL)(rc.right - 2), (REAL)(rc.bottom - 2), 14);
            g.FillPath(&bg, &path);
            // 文字
            std::wstring text;
            int len = GetWindowTextLengthW(hwnd);
            if (len > 0) {
                text.resize(len);
                GetWindowTextW(hwnd, &text[0], len + 1);
            }
            if (!text.empty()) {
                Gdiplus::FontFamily ff(L"Segoe UI");
                Gdiplus::Font font(&ff, 28, FontStyleBold, UnitPixel);
                Gdiplus::SolidBrush fg(Color(255, 255, 255, 255));
                Gdiplus::StringFormat sf;
                sf.SetAlignment(StringAlignmentCenter);
                sf.SetLineAlignment(StringAlignmentCenter);
                Gdiplus::RectF tr(0, 0, (REAL)rc.right, (REAL)rc.bottom);
                g.DrawString(text.c_str(), (INT)text.length(), &font, tr, &sf, &fg);
            }
            EndPaint(hwnd, &ps);
            return 0;
        }
        case WM_DESTROY:
            KillTimer(hwnd, kTimerHide);
            PostQuitMessage(0);
            return 0;
        default:
            break;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

// ---- 单实例 + 自定位窗口 ----
static int WINAPI wWinMain(HINSTANCE hInstance, HINSTANCE, PWSTR, int nCmdShow) {
    g_hInst = hInstance;
    // 单实例
    CreateMutexW(nullptr, TRUE, L"Local\\DadaKeyviz");
    if (GetLastError() == ERROR_ALREADY_EXISTS)
        return 0;
    if (!KeyvizEnabled())
        return 0;

    // GDI+
    Gdiplus::GdiplusStartupInput gsi;
    ULONG_PTR gdiToken = 0;
    Gdiplus::GdiplusStartup(&gdiToken, &gsi, nullptr);

    // 注册窗口类
    WNDCLASSW wc = {};
    wc.lpfnWndProc = WndProc;
    wc.hInstance = hInstance;
    wc.hCursor = LoadCursor(nullptr, IDC_ARROW);
    wc.lpszClassName = L"DadaKeyvizBubble";
    RegisterClassW(&wc);

    // 屏幕底部居中
    int w = 360, h = 84;
    int sw = GetSystemMetrics(SM_CXSCREEN);
    int sh = GetSystemMetrics(SM_CYSCREEN);
    int x = (sw - w) / 2;
    int y = sh - h - 120;

    g_hwnd = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
        L"DadaKeyvizBubble", L"", WS_POPUP, x, y, w, h, nullptr, nullptr,
        hInstance, nullptr);
    if (!g_hwnd) {
        Gdiplus::GdiplusShutdown(gdiToken);
        return 1;
    }
    SetLayeredWindowAttributes(g_hwnd, 0, 0, LWA_ALPHA);

    // 安装钩子
    g_hook = SetWindowsHookExW(WH_KEYBOARD_LL, HookProc, hInstance, 0);

    MSG msg;
    while (GetMessageW(&msg, nullptr, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }

    if (g_hook)
        UnhookWindowsHookEx(g_hook);
    Gdiplus::GdiplusShutdown(gdiToken);
    return 0;
}
