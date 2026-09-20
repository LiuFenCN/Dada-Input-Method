// 对照测试：DWrite 系统字体集合加载的内存占用
using System;
using System.Runtime.InteropServices;

public class DWriteMem {
    [DllImport("dwrite.dll")]
    static extern int DWriteCreateFactory(int factoryType, ref Guid iid, out IntPtr factory);

    // IDWriteFactory vtable 顺序：QueryInterface, AddRef, Release, GetSystemFontCollection, ...
    // 通过 vtable 调 GetSystemFontCollection(index 4? 需要算：IUnknown 3 + GetSystemFontCollection 是第 4 个方法)
    delegate int GetSystemFontCollection(IntPtr thisPtr, out IntPtr fontCollection, int checkForUpdates);

    public static void Main() {
        var p = System.Diagnostics.Process.GetCurrentProcess();
        long basePvt = p.PrivateMemorySize64;
        Console.WriteLine("基线 私有: {0:N1} MB", basePvt / 1024.0 / 1024.0);

        Guid iid = new Guid("b859ee5a-d838-4b5b-a2e8-1adc7d93db48"); // IDWriteFactory
        IntPtr factory;
        int hr = DWriteCreateFactory(0, ref iid, out factory); // DWRITE_FACTORY_TYPE_SHARED=0
        Console.WriteLine("DWriteCreateFactory hr=0x{0:X8}", hr);

        // GetSystemFontCollection 是 IDWriteFactory 的第 4 个虚方法（索引 3）
        IntPtr vtable = Marshal.ReadIntPtr(factory);
        IntPtr getSysFontCol = Marshal.ReadIntPtr(vtable, 3 * IntPtr.Size);
        var del = (GetSystemFontCollection)Marshal.GetDelegateForFunctionPointer(getSysFontCol, typeof(GetSystemFontCollection));
        IntPtr fontCol;
        hr = del(factory, out fontCol, 0);
        Console.WriteLine("GetSystemFontCollection hr=0x{0:X8}", hr);

        // IDWriteFontCollection vtable：QueryInterface, AddRef, Release, GetFontFamilyCount, ...
        IntPtr fcVt = Marshal.ReadIntPtr(fontCol);
        IntPtr getCount = Marshal.ReadIntPtr(fcVt, 3 * IntPtr.Size); // GetFontFamilyCount 是第 4 个虚方法
        var countDel = (GetCount)Marshal.GetDelegateForFunctionPointer(getCount, typeof(GetCount));
        int n = countDel(fontCol);
        Console.WriteLine("系统字体族数量: {0}", n);

        // 触发完整枚举（GetFontFamily 每个族）
        IntPtr getFamily = Marshal.ReadIntPtr(fcVt, 4 * IntPtr.Size);
        var familyDel = (GetFontFamily)Marshal.GetDelegateForFunctionPointer(getFamily, typeof(GetFontFamily));
        for (int i = 0; i < n; i++) {
            IntPtr family;
            familyDel(fontCol, i, out family);
        }
        GC.Collect();
        p.Refresh();
        Console.WriteLine("枚举后 私有: {0:N1} MB (增量 {1:N1} MB)", p.PrivateMemorySize64 / 1024.0 / 1024.0,
            (p.PrivateMemorySize64 - basePvt) / 1024.0 / 1024.0);
        Console.WriteLine("工作集: {0:N1} MB", p.WorkingSet64 / 1024.0 / 1024.0);

        // 保持运行观察
        Console.WriteLine("保持 10 秒观察...");
        System.Threading.Thread.Sleep(10000);
        p.Refresh();
        Console.WriteLine("稳定后 私有: {0:N1} MB", p.PrivateMemorySize64 / 1024.0 / 1024.0);
    }

    delegate int GetCount(IntPtr thisPtr);
    delegate int GetFontFamily(IntPtr thisPtr, int index, out IntPtr family);
}
