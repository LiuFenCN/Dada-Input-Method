// 堆内容抽样：读 WeaselServer 大内存区域，分析内容特征
using System;
using System.Runtime.InteropServices;
using System.Text;

public class HeapContentScan {
    [StructLayout(LayoutKind.Sequential)]
    struct MEMORY_BASIC_INFORMATION {
        public IntPtr BaseAddress;
        public IntPtr AllocationBase;
        public uint AllocationProtect;
        public IntPtr RegionSize;
        public uint State;
        public uint Protect;
        public uint Type;
    }

    [DllImport("kernel32.dll")]
    static extern IntPtr OpenProcess(uint access, bool inherit, uint pid);
    [DllImport("kernel32.dll")]
    static extern IntPtr VirtualQueryEx(IntPtr h, IntPtr addr, out MEMORY_BASIC_INFORMATION mbi, IntPtr len);
    [DllImport("kernel32.dll")]
    static extern bool ReadProcessMemory(IntPtr h, IntPtr addr, byte[] buf, IntPtr size, out IntPtr read);
    [DllImport("kernel32.dll")]
    static extern bool CloseHandle(IntPtr h);

    const uint MEM_COMMIT = 0x1000;
    const uint MEM_PRIVATE = 0x20000;
    const uint PAGE_READWRITE = 0x04;

    public static void Main(string[] args) {
        uint pid = uint.Parse(args[0]);
        IntPtr h = OpenProcess(0x0410, false, pid);
        if (h == IntPtr.Zero) { Console.WriteLine("OpenProcess 失败"); return; }

        // 收集大区域（>5MB）
        var regions = new System.Collections.Generic.List<Region>();
        IntPtr addr = IntPtr.Zero;
        while (true) {
            MEMORY_BASIC_INFORMATION mbi;
            IntPtr r = VirtualQueryEx(h, addr, out mbi, (IntPtr)Marshal.SizeOf(typeof(MEMORY_BASIC_INFORMATION)));
            if (r == IntPtr.Zero) break;
            long size = mbi.RegionSize.ToInt64();
            if (mbi.State == MEM_COMMIT && mbi.Type == MEM_PRIVATE && mbi.Protect == PAGE_READWRITE && size > 5 * 1024 * 1024) {
                regions.Add(new Region { Base = mbi.BaseAddress.ToInt64(), Size = size });
            }
            long next = addr.ToInt64() + size;
            if (next <= addr.ToInt64()) break;
            addr = (IntPtr)next;
        }
        Console.WriteLine("大于 5MB 的 READWRITE 区域数: {0}", regions.Count);

        int idx = 0;
        foreach (var rg in regions) {
            idx++;
            // 采样 3 个点：开头、1/3、中间
            Console.WriteLine("\n=== 区域 {0}: 基址=0x{1:X12} 大小={2:N1} MB ===", idx, rg.Base, rg.Size / 1048576.0);
            long[] samples = { 0, rg.Size / 3, rg.Size / 2 };
            foreach (long off in samples) {
                byte[] buf = new byte[4096];
                IntPtr read;
                if (ReadProcessMemory(h, (IntPtr)(rg.Base + off), buf, (IntPtr)4096, out read)) {
                    Analyze(buf, off, rg.Size);
                }
            }
        }
        CloseHandle(h);
    }

    static void Analyze(byte[] buf, long offset, long regionSize) {
        int printable = 0, zero = 0, high = 0;
        for (int i = 0; i < buf.Length; i++) {
            byte b = buf[i];
            if (b == 0) zero++;
            else if (b >= 0x20 && b < 0x7F) printable++;
            else high++;
        }
        int pct0 = zero * 100 / buf.Length;
        int pctP = printable * 100 / buf.Length;
        // UTF-8 中文特征：连续 2-3 字节 ≥0x80
        int utf8runs = 0;
        for (int i = 0; i < buf.Length - 2; i++) {
            if (buf[i] >= 0x80 && buf[i + 1] >= 0x80) { utf8runs++; i += 2; }
        }
        string hint = pct0 > 80 ? "大量空白(未使用/预留)" :
                       (pctP > 50 ? "可打印文本" :
                       (utf8runs > 200 ? "疑似 UTF-8 中文数据" : "混合/二进制"));
        Console.WriteLine("  偏移 {0,8:N0} KB: 零={1}% 可打印={2}% UTF8run={3} => {4}", 
            offset / 1024.0, pct0, pctP, utf8runs, hint);
        // 打印前 64 字节的可读片段
        var sb = new StringBuilder();
        for (int i = 0; i < 64; i++) {
            byte b = buf[i];
            sb.Append(b >= 0x20 && b < 0x7F ? (char)b : '.');
        }
        Console.WriteLine("      head: " + sb.ToString());
    }

    class Region { public long Base; public long Size; }
}
