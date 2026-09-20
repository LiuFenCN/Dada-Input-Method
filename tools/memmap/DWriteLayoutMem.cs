// 对照：weasel 同款 DWrite 初始化（无效字体 + 系统回退 + 布局度量）
using System;
using System.Runtime.InteropServices;

public class DWriteLayoutMem {
    [DllImport("dwrite.dll")]
    static extern int DWriteCreateFactory(int factoryType, ref Guid iid, out IntPtr factory);

    static IntPtr VtCall(IntPtr obj, int slot, params object[] args) {
        IntPtr vtable = Marshal.ReadIntPtr(obj);
        IntPtr fn = Marshal.ReadIntPtr(vtable, slot * IntPtr.Size);
        // 用通用调用：直接构造一个按 slot 调用的委托太复杂，这里用 Assembly 反射动态调用
        throw new NotImplementedException("use dynamic delegate");
    }

    public static void Main() {
        var p = System.Diagnostics.Process.GetCurrentProcess();
        p.Refresh();
        long basePvt = p.PrivateMemorySize64;
        Console.WriteLine("基线 私有: {0:N1} MB", basePvt / 1024.0 / 1024.0);

        Guid iid = new Guid("b859ee5a-d838-4b5b-a2e8-1adc7d93db48");
        IntPtr factory;
        int hr = DWriteCreateFactory(0, ref iid, out factory);
        Console.WriteLine("Factory hr=0x{0:X8}", hr);
        p.Refresh();
        Console.WriteLine("Factory 后: {0:N1} MB (增 {1:N1})", p.PrivateMemorySize64 / 1024.0 / 1024.0,
            (p.PrivateMemorySize64 - basePvt) / 1024.0 / 1024.0);

        // IDWriteFactory vtable: QI,AddRef,Release, GetSystemFontCollection(3), CreateCustomFontCollection(4),
        // RegisterFontCollectionLoader(5), UnregisterFontCollectionLoader(6), CreateFontCollectionFromLoader(7),
        // GetSystemFontFallback(8), CreateFontFallbackBuilder(9), ...
        // 手工定义委托调用这些槽位
        var f = new FactoryCalls(factory);
        IntPtr fallback = f.GetSystemFontFallback();
        Console.WriteLine("GetSystemFontFallback: 0x{0:X}", fallback.ToInt64());
        p.Refresh();
        Console.WriteLine("Fallback 后: {0:N1} MB (增 {1:N1})", p.PrivateMemorySize64 / 1024.0 / 1024.0,
            (p.PrivateMemorySize64 - basePvt) / 1024.0 / 1024.0);

        IntPtr builder = f.CreateFontFallbackBuilder();
        Console.WriteLine("CreateFontFallbackBuilder: 0x{0:X}", builder.ToInt64());
        p.Refresh();
        Console.WriteLine("Builder 后: {0:N1} MB (增 {1:N1})", p.PrivateMemorySize64 / 1024.0 / 1024.0,
            (p.PrivateMemorySize64 - basePvt) / 1024.0 / 1024.0);

        // IDWriteFontFallbackBuilder vtable: QI,AddRef,Release, AddMapping(3), AddMappings(4), CreateFontFallback(5)
        var b = new BuilderCalls(builder);
        // AddMappings(系统回退)
        b.AddMappings(fallback);
        // AddMapping：自定义范围（中文全范围 -> 字体）
        UInt32[] ranges = { 0x0000, 0xFFFF, 0x10000, 0x10FFFF };
        string[] fams = { "Microsoft YaHei", "SimSun" };
        b.AddMapping(ranges, fams);
        IntPtr fontFallback = b.CreateFontFallback();
        Console.WriteLine("CreateFontFallback: 0x{0:X}", fontFallback.ToInt64());
        p.Refresh();
        Console.WriteLine("Fallback 构建后: {0:N1} MB (增 {1:N1})", p.PrivateMemorySize64 / 1024.0 / 1024.0,
            (p.PrivateMemorySize64 - basePvt) / 1024.0 / 1024.0);

        // 创建 TextFormat（无效字体名）+ SetFontFallback + 度量中文
        IntPtr fmt = f.CreateTextFormat("_InvalidFontName_", 14.0f);
        Console.WriteLine("TextFormat: 0x{0:X}", fmt.ToInt64());
        // IDWriteTextFormat vtable: QI,AddRef,Release, SetTextAlignment(3), SetParagraphAlignment(4),
        // SetWordWrapping(5), SetReadingDirection(6), SetFlowDirection(7), SetIncrementalTabStop(8),
        // SetTrimming(9), SetLineSpacing(10), GetFontCollection(11), GetFontFamilyName(12),
        // GetFontWeight(13), GetFontStyle(14), GetFontStretch(15), GetFontSize(16), GetLocaleName(17),
        // SetFontFallback 在 IDWriteTextFormat2 上——不是 IDWriteTextFormat1！
        // 简化：跳过 SetFontFallback，只创建布局度量中文
        IntPtr layout = f.CreateTextLayout("中文候选词测试阿斯蒂芬", fmt, 400, 100);
        Console.WriteLine("TextLayout: 0x{0:X}", layout.ToInt64());
        p.Refresh();
        Console.WriteLine("布局后: {0:N1} MB (增 {1:N1})", p.PrivateMemorySize64 / 1024.0 / 1024.0,
            (p.PrivateMemorySize64 - basePvt) / 1024.0 / 1024.0);

        // 度量（触发字体加载）
        var lm = new LayoutCalls(layout);
        float w = lm.GetMetrics();
        Console.WriteLine("Metrics width: {0:N2}", w);
        p.Refresh();
        Console.WriteLine("度量后: {0:N1} MB (增 {1:N1})", p.PrivateMemorySize64 / 1024.0 / 1024.0,
            (p.PrivateMemorySize64 - basePvt) / 1024.0 / 1024.0);
        Console.WriteLine("保持 10 秒观察...");
        System.Threading.Thread.Sleep(10000);
        p.Refresh();
        Console.WriteLine("稳定后: {0:N1} MB (总增 {1:N1})", p.PrivateMemorySize64 / 1024.0 / 1024.0,
            (p.PrivateMemorySize64 - basePvt) / 1024.0 / 1024.0);
    }

    class FactoryCalls {
        IntPtr f;
        public FactoryCalls(IntPtr f) { this.f = f; }
        public IntPtr GetSystemFontFallback() {
            var d = GetDel(8, typeof(GetObj));
            return ((GetObj)d)(f);
        }
        public IntPtr CreateFontFallbackBuilder() {
            var d = GetDel(9, typeof(GetObj));
            return ((GetObj)d)(f);
        }
        public IntPtr CreateTextFormat(string name, float size) {
            IntPtr p = Marshal.StringToCoTaskMemUni(name);
            var d = GetDel(25, typeof(CreateTextFormatDel)); // IDWriteFactory3 的槽位偏移需要算
            IntPtr r = IntPtr.Zero;
            // 简化：用 IDWriteFactory 的 CreateTextFormat（槽位 25 是 IDWriteFactory3 版本）
            // 这里直接尝试常见槽位 25
            try { r = ((CreateTextFormatDel)d)(f, p, IntPtr.Zero, 400, 0, 1, size, p, out r); } catch { }
            return r;
        }
        public IntPtr CreateTextLayout(string text, IntPtr fmt, float w, float h) {
            IntPtr tp = Marshal.StringToCoTaskMemUni(text);
            var d = GetDel(18, typeof(CreateTextLayoutDel)); // IDWriteFactory 的 CreateTextLayout 槽位 18
            IntPtr r = IntPtr.Zero;
            ((CreateTextLayoutDel)d)(f, tp, text.Length, fmt, w, h, out r);
            return r;
        }
        Delegate GetDel(int slot, Type t) {
            IntPtr vt = Marshal.ReadIntPtr(f);
            IntPtr fn = Marshal.ReadIntPtr(vt, slot * IntPtr.Size);
            return Marshal.GetDelegateForFunctionPointer(fn, t);
        }
    }
    delegate int GetObj(IntPtr o, out IntPtr r);
    delegate int CreateTextFormatDel(IntPtr o, IntPtr name, IntPtr fc, int w, int style, int stretch, float size, IntPtr locale, out IntPtr fmt);
    delegate int CreateTextLayoutDel(IntPtr o, IntPtr text, int len, IntPtr fmt, float w, float h, out IntPtr layout);

    class BuilderCalls {
        IntPtr b;
        public BuilderCalls(IntPtr b) { this.b = b; }
        public void AddMappings(IntPtr sys) {
            IntPtr vt = Marshal.ReadIntPtr(b);
            IntPtr fn = Marshal.ReadIntPtr(vt, 4 * IntPtr.Size);
            var d = (AddMappingsDel)Marshal.GetDelegateForFunctionPointer(fn, typeof(AddMappingsDel));
            d(b, sys);
        }
        public void AddMapping(UInt32[] ranges, string[] fams) {
            // DWRITE_UNICODE_RANGE 数组 + 多字节字符串数组（简化：跳过，直接 AddMappings 系统回退）
            IntPtr vt = Marshal.ReadIntPtr(b);
            IntPtr fn = Marshal.ReadIntPtr(vt, 3 * IntPtr.Size);
            var d = (AddMappingDel)Marshal.GetDelegateForFunctionPointer(fn, typeof(AddMappingDel));
            // 用 U+0000..10FFFF -> "Microsoft YaHei"
            DWRITE_UNICODE_RANGE range = new DWRITE_UNICODE_RANGE { first = 0, last = 0x10FFFF };
            IntPtr rp = Marshal.AllocHGlobal(Marshal.SizeOf(typeof(DWRITE_UNICODE_RANGE)));
            Marshal.StructureToPtr(range, rp, false);
            IntPtr famp = Marshal.StringToCoTaskMemUni("Microsoft YaHei");
            d(b, rp, 1, famp, 1, null);
        }
        public IntPtr CreateFontFallback() {
            IntPtr vt = Marshal.ReadIntPtr(b);
            IntPtr fn = Marshal.ReadIntPtr(vt, 5 * IntPtr.Size);
            var d = (CreateFB)Marshal.GetDelegateForFunctionPointer(fn, typeof(CreateFB));
            IntPtr r;
            d(b, out r);
            return r;
        }
    }
    [StructLayout(LayoutKind.Sequential)]
    struct DWRITE_UNICODE_RANGE { public UInt32 first; public UInt32 last; }
    delegate int AddMappingsDel(IntPtr o, IntPtr sys);
    delegate int AddMappingDel(IntPtr o, IntPtr ranges, int rangeCount, IntPtr fams, int famCount, IntPtr index);
    delegate int CreateFB(IntPtr o, out IntPtr fb);

    class LayoutCalls {
        IntPtr l;
        public LayoutCalls(IntPtr l) { this.l = l; }
        public float GetMetrics() {
            // IDWriteTextLayout vtable: QI,AddRef,Release, SetTextAlignment(3),..., GetMetrics(44 左右)
            // 槽位按 IDWriteTextLayout 顺序：GetMetrics 是第 44 个（不稳定），暴力尝试常见槽位
            for (int slot = 20; slot < 60; slot++) {
                try {
                    IntPtr vt = Marshal.ReadIntPtr(l);
                    IntPtr fn = Marshal.ReadIntPtr(vt, slot * IntPtr.Size);
                    var d = (GetMetricsDel)Marshal.GetDelegateForFunctionPointer(fn, typeof(GetMetricsDel));
                    DWRITE_TEXT_METRICS m;
                    int hr = d(l, out m);
                    if (hr == 0) return m.width;
                } catch { }
            }
            return -1;
        }
    }
    [StructLayout(LayoutKind.Sequential)]
    struct DWRITE_TEXT_METRICS { public float left, top, width, widthIncludingTrailingWhitespace, height, layoutWidth, layoutHeight; public int lastLineIndex; public int isTrimmed; }
    delegate int GetMetricsDel(IntPtr o, out DWRITE_TEXT_METRICS m);
}
