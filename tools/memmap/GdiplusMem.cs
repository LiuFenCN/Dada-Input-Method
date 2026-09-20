// 对照测试：GDI+ InstalledFontCollection 字体枚举的内存占用
using System;
using System.Runtime.InteropServices;

public class GdiplusMem {
    [StructLayout(LayoutKind.Sequential)]
    struct GdiplusStartupInput {
        public int GdiplusVersion;
        public IntPtr DebugEventCallback;
        public int SuppressBackgroundThread;
        public int SuppressExternalCodecs;
    }

    [DllImport("gdiplus.dll")]
    static extern int GdiplusStartup(out IntPtr token, ref GdiplusStartupInput input, out IntPtr output);

    [DllImport("gdiplus.dll")]
    static extern int GdiplusShutdown(IntPtr token);

    public static void Main() {
        var p = System.Diagnostics.Process.GetCurrentProcess();
        p.Refresh();
        long basePvt = p.PrivateMemorySize64;
        Console.WriteLine("基线 私有: {0:N1} MB", basePvt / 1024.0 / 1024.0);

        var input = new GdiplusStartupInput();
        input.GdiplusVersion = 1;
        input.SuppressBackgroundThread = 1;
        IntPtr token, output;
        int hr = GdiplusStartup(out token, ref input, out output);
        Console.WriteLine("GdiplusStartup hr=0x{0:X8}", hr);
        p.Refresh();
        Console.WriteLine("启动后 私有: {0:N1} MB (增量 {1:N1} MB)", p.PrivateMemorySize64 / 1024.0 / 1024.0,
            (p.PrivateMemorySize64 - basePvt) / 1024.0 / 1024.0);

        // InstalledFontCollection：枚举系统已安装字体（会扫描字体目录）
        // new InstalledFontCollection().Families —— 通过 GDI+ 枚举
        IntPtr fontCol = NewInstalledFontCollection();
        if (fontCol == IntPtr.Zero) { Console.WriteLine("InstalledFontCollection 失败"); return; }
        p.Refresh();
        Console.WriteLine("字体集合后 私有: {0:N1} MB (增量 {1:N1} MB)", p.PrivateMemorySize64 / 1024.0 / 1024.0,
            (p.PrivateMemorySize64 - basePvt) / 1024.0 / 1024.0);
        Console.WriteLine("保持 8 秒观察...");
        System.Threading.Thread.Sleep(8000);
        p.Refresh();
        Console.WriteLine("稳定后 私有: {0:N1} MB", p.PrivateMemorySize64 / 1024.0 / 1024.0);
        GdiplusShutdown(token);
    }

    // 用 GDI+ 平铺 API 创建 InstalledFontCollection
    [DllImport("gdiplus.dll", CharSet = CharSet.Unicode)]
    static extern int GdipNewInstalledFontCollection(out IntPtr fontCollection);
    [DllImport("gdiplus.dll")]
    static extern int GdipGetFontCollectionFamilyCount(IntPtr fontCollection, out int numFound);
    [DllImport("gdiplus.dll")]
    static extern int GdipGetFontCollectionFamilyList(IntPtr fontCollection, int numSought, IntPtr[] gpfamilies, out int numFound);
    [DllImport("gdiplus.dll")]
    static extern int GdipDeleteFontFamily(IntPtr family);

    static IntPtr NewInstalledFontCollection() {
        IntPtr col;
        int hr = GdipNewInstalledFontCollection(out col);
        if (hr != 0) { Console.WriteLine("GdipNewInstalledFontCollection hr=0x{0:X8}", hr); return IntPtr.Zero; }
        int n;
        GdipGetFontCollectionFamilyCount(col, out n);
        Console.WriteLine("GDI+ 字体族数量: {0}", n);
        var families = new IntPtr[n];
        int found;
        GdipGetFontCollectionFamilyList(col, n, families, out found);
        Console.WriteLine("枚举 {0} 个字体族", found);
        return col;
    }
}
