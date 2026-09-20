// 堆区域扫描：VirtualQueryEx 全量枚举目标进程的 Heap 类型区域
using System;
using System.Runtime.InteropServices;
using System.Collections.Generic;
using System.IO;

public class HeapScan {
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
    static extern bool CloseHandle(IntPtr h);

    const uint MEM_COMMIT = 0x1000;
    const uint MEM_PRIVATE = 0x20000;

    public static void Main(string[] args) {
        uint pid = uint.Parse(args[0]);
        IntPtr h = OpenProcess(0x0410, false, pid); // QUERY_INFORMATION | QUERY_LIMITED_INFORMATION
        if (h == IntPtr.Zero) { Console.WriteLine("OpenProcess 失败 err=" + Marshal.GetLastWin32Error()); return; }

        List<Region> heapRegions = new List<Region>();
        IntPtr addr = IntPtr.Zero;
        long totalHeapCommit = 0;
        while (true) {
            MEMORY_BASIC_INFORMATION mbi;
            IntPtr r = VirtualQueryEx(h, addr, out mbi, (IntPtr)Marshal.SizeOf(typeof(MEMORY_BASIC_INFORMATION)));
            if (r == IntPtr.Zero) break;
            long size = mbi.RegionSize.ToInt64();
            if (mbi.State == MEM_COMMIT && mbi.Type == MEM_PRIVATE) {
                // Heap 类型区域 = AllocationBase 指向非镜像文件且非栈
                // 简化：统计 MEM_PRIVATE committed 全部分布
                heapRegions.Add(new Region { Base = mbi.BaseAddress.ToInt64(), Size = size, Protect = mbi.Protect });
                totalHeapCommit += size;
            }
            long next = addr.ToInt64() + size;
            if (next <= addr.ToInt64()) break;
            addr = (IntPtr)next;
        }
        CloseHandle(h);

        Console.WriteLine("MEM_PRIVATE committed 总数: {0:N1} MB, 区域数: {1}", totalHeapCommit / 1024.0 / 1024.0, heapRegions.Count);
        // 按大小降序 top 20
        heapRegions.Sort((a, b) => b.Size.CompareTo(a.Size));
        Console.WriteLine("--- Top 20 大区域 ---");
        for (int i = 0; i < Math.Min(20, heapRegions.Count); i++) {
            var rg = heapRegions[i];
            Console.WriteLine("{0,3}. 基址=0x{1:X12}  大小={2,10:N1} MB  保护=0x{3:X8}",
                i + 1, rg.Base, rg.Size / 1024.0 / 1024.0, rg.Protect);
        }
        // 按基址排序看连续性
        heapRegions.Sort((a, b) => a.Base.CompareTo(b.Base));
        Console.WriteLine("--- 连续大块合并统计（间隙<64KB视为连续）---");
        long runStart = 0, runSize = 0; int runs = 0; List<long> runSizes = new List<long>();
        foreach (var rg in heapRegions) {
            if (runSize == 0) { runStart = rg.Base; runSize = rg.Size; }
            else if (rg.Base - (runStart + runSize) < 65536) { runSize = rg.Base + rg.Size - runStart; }
            else { runs++; runSizes.Add(runSize); runStart = rg.Base; runSize = rg.Size; }
        }
        if (runSize > 0) { runs++; runSizes.Add(runSize); }
        runSizes.Sort((a, b) => b.CompareTo(a));
        Console.WriteLine("合并后 {0} 个连续区，Top 10:", runs);
        for (int i = 0; i < Math.Min(10, runSizes.Count); i++)
            Console.WriteLine("  {0,3}. {1,10:N1} MB", i + 1, runSizes[i] / 1024.0 / 1024.0);
    }

    class Region { public long Base; public long Size; public uint Protect; }
}
