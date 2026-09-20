// Probe: replicate weasel DWrite init chain, measure private memory per step
#define _WIN32_WINNT 0x0A00
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <dwrite.h>
#include <dwrite_1.h>
#include <dwrite_2.h>
#include <dwrite_3.h>
#include <d2d1.h>
#include <psapi.h>
#include <stdio.h>

static double priv_mb() {
    PROCESS_MEMORY_COUNTERS_EX pmc;
    if (GetProcessMemoryInfo(GetCurrentProcess(), (PROCESS_MEMORY_COUNTERS*)&pmc, sizeof(pmc)))
        return pmc.PrivateUsage / 1048576.0;
    return 0;
}

int main() {
    printf("1  baseline:                  %.1f MB\n", priv_mb());

    HMODULE h = LoadLibraryW(L"D:\\Program Files\\DadaIME\\ime_core.dll");
    printf("2  LoadLibrary ime_core:      %.1f MB (h=%p)\n", priv_mb(), (void*)h);
    typedef int (*init_fn)(const char*);
    init_fn init = (init_fn)GetProcAddress(h, "dada_init");
    if (init) {
        int r = init("F:\\nonexistent_dict_xyz");
        printf("   dada_init(empty)=%d:       %.1f MB\n", r, priv_mb());
    }

    ID2D1Factory* d2d = NULL;
    HRESULT hr = D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, &d2d);
    IDWriteFactory2* dw = NULL;
    hr = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory2),
                             (IUnknown**)&dw);
    printf("3  D2D+DWrite factory(hr=%x): %.1f MB\n", hr, priv_mb());

    IDWriteTextFormat2* fmt = NULL;
    hr = dw->CreateTextFormat(L"_InvalidFontName_", NULL, DWRITE_FONT_WEIGHT_NORMAL,
                              DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL,
                              14.0f, L"", (IDWriteTextFormat**)&fmt);
    IDWriteFontFallback* sysFb = NULL;
    hr = dw->GetSystemFontFallback(&sysFb);
    IDWriteFontFallbackBuilder* fbBuilder = NULL;
    hr = dw->CreateFontFallbackBuilder(&fbBuilder);
    hr = fbBuilder->AddMappings(sysFb);
    IDWriteFontFallback* fb = NULL;
    hr = fbBuilder->CreateFontFallback(&fb);
    hr = fmt->SetFontFallback(fb);
    printf("4  invalid-font+sysfallback(hr=%x): %.1f MB\n", hr, priv_mb());

    IDWriteTextLayout* layout = NULL;
    // 中文文本：触发 DWrite 字体回退扫描（weasel 实际渲染中文候选）
    hr = dw->CreateTextLayout(
        L"\u4e2d\u6587\u5019\u9009\u8bcd\u6d4b\u8bd5\u8fd9\u662f\u54d2\u54d2\u8f93\u5165\u6cd5\u5019\u9009\u7a97\u53e3\u91cc\u7684\u6587\u5b57\u5185\u5bb9\u5b9e\u9645\u51f9\u51f8\u6d4b\u8bd5",
        40, fmt, 800, 100, &layout);
    DWRITE_TEXT_METRICS m = {};
    if (layout) layout->GetMetrics(&m);
    printf("5  layout+measure-cn(hr=%x): %.1f MB (w=%.1f)\n", hr, priv_mb(), m.width);

    for (int i = 0; i < 100; i++) {
        IDWriteTextLayout* l2 = NULL;
        dw->CreateTextLayout(L"\u5b9e\u9645\u51f9\u51f8\u6d4b\u8bd5\u5019\u9009\u8bcd\u4f60\u597d\u4e16\u754c", 18, fmt, 800, 100, &l2);
        if (l2) { l2->GetMetrics(&m); l2->Release(); }
    }
    printf("6  100 cn layouts:           %.1f MB\n", priv_mb());

    printf("hold 10s...\n");
    Sleep(10000);
    printf("7  stable:                    %.1f MB\n", priv_mb());
    return 0;
}
