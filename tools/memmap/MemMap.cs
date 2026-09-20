// 枚举目标进程虚拟内存区域分布（C# P/Invoke VirtualQueryEx）
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Diagnostics;

public class MemMap {
    [StructLayout(LayoutKind.Sequential)]
    public struct MEMORY_BASIC_INFORMATION {
        public IntPtr BaseAddress;
        public IntPtr AllocationBase;
        public uint AllocationProtect;
        public IntPtr RegionSize;
        public uint State;
        public uint Protect;
        public uint Type;
    }

    [DllImport("kernel32.dll")]
    static extern int VirtualQueryEx(IntPtr hProcess, IntPtr lpAddress, out MEMORY_BASIC_INFORMATION lpBuffer, uint dwLength);

    [DllImport("kernel32.dll")]
    static extern IntPtr OpenProcess(uint dwDesiredAccess, bool bInheritHandle, int dwProcessId);

    [DllImport("kernel32.dll")]
    static extern bool CloseHandle(IntPtr hObject);

    const uint PROCESS_QUERY_INFORMATION = 0x0400;

    static string MemType(uint t) {
        switch (t) {
            case 0x1000000: return "Image ";
            case 0x20000:   return "Mapped";
            case 0x40000:   return "Private";
            default:        return "Other ";
        }
    }

    static string Protect(uint p) {
        if (p == 0) return "----";
        string s = "";
        s += (p & 0x01) != 0 ? "R" : "-";
        s += (p & 0x02) != 0 ? "W" : "-";
        s += (p & 0x20) != 0 ? "X" : "-";
        return s;
    }

    public static void Main(string[] args) {
        int pid = int.Parse(args[0]);
        IntPtr h = OpenProcess(PROCESS_QUERY_INFORMATION, false, pid);
        if (h == IntPtr.Zero) { Console.WriteLine("OpenProcess failed " + Marshal.GetLastWin32Error()); return; }

        var buckets = new Dictionary<string, long>();
        long total = 0;
        IntPtr addr = IntPtr.Zero;
        var detail = new List<Tuple<string, string, long>>();
        while (true) {
            MEMORY_BASIC_INFORMATION mbi;
            int r = VirtualQueryEx(h, addr, out mbi, (uint)Marshal.SizeOf(typeof(MEMORY_BASIC_INFORMATION)));
            if (r == 0) break;
            long sz = mbi.RegionSize.ToInt64();
            if (mbi.State == 0x1000) { // MEM_COMMIT
                string key = MemType(mbi.Type) + " " + Protect(mbi.Protect);
                if (!buckets.ContainsKey(key)) buckets[key] = 0;
                buckets[key] += sz;
                total += sz;
                detail.Add(Tuple.Create(key, "0x" + addr.ToString("X"), sz));
            }
            addr = new IntPtr(addr.ToInt64() + sz);
            if (addr.ToInt64() <= 0) break;
        }
        CloseHandle(h);

        Console.WriteLine("=== COMMIT 区域分布 (pid=" + pid + ") ===");
        foreach (var kv in buckets) {
            Console.WriteLine("{0,-20} {1,10:N0} KB  ({2:N1} MB)", kv.Key, kv.Value / 1024, kv.Value / 1024.0 / 1024.0);
        }
        Console.WriteLine("=== COMMIT 合计: {0:N1} MB ===", total / 1024.0 / 1024.0);
        Console.WriteLine();
        Console.WriteLine("=== 最大的 15 个私有区域 ===");
        detail.Sort((a, b) => b.Item3.CompareTo(a.Item3));
        foreach (var d in detail.GetRange(0, Math.Min(15, detail.Count))) {
            Console.WriteLine("{0}  {1,-20} {2:N1} MB", d.Item2, d.Item1, d.Item3 / 1024.0 / 1024.0);
        }
    }
}
