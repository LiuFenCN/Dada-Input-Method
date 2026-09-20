// 枚举目标进程 Mapped 区域对应的文件名（GetMappedFileName）
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public class MapFiles {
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

    [DllImport("psapi.dll", CharSet = CharSet.Unicode)]
    static extern uint GetMappedFileName(IntPtr hProcess, IntPtr lpv, StringBuilder lpFilename, uint nSize);

    const uint PROCESS_QUERY_INFORMATION = 0x0400;

    public static void Main(string[] args) {
        int pid = int.Parse(args[0]);
        IntPtr h = OpenProcess(PROCESS_QUERY_INFORMATION, false, pid);
        if (h == IntPtr.Zero) { Console.WriteLine("OpenProcess failed " + Marshal.GetLastWin32Error()); return; }

        var files = new Dictionary<string, long>();
        long totalMapped = 0;
        IntPtr addr = IntPtr.Zero;
        while (true) {
            MEMORY_BASIC_INFORMATION mbi;
            int r = VirtualQueryEx(h, addr, out mbi, (uint)Marshal.SizeOf(typeof(MEMORY_BASIC_INFORMATION)));
            if (r == 0) break;
            long sz = mbi.RegionSize.ToInt64();
            if (mbi.State == 0x1000 && mbi.Type == 0x20000 && sz > 1024 * 1024) { // MEM_COMMIT && MEM_MAPPED && >1MB
                var sb = new StringBuilder(1024);
                uint n = GetMappedFileName(h, addr, sb, 1024);
                string name = n > 0 ? sb.ToString() : "(无名/共享内存)";
                if (!files.ContainsKey(name)) files[name] = 0;
                files[name] += sz;
                totalMapped += sz;
            }
            addr = new IntPtr(addr.ToInt64() + sz);
            if (addr.ToInt64() <= 0) break;
        }
        CloseHandle(h);

        Console.WriteLine("=== Mapped(COMMIT>1MB) 文件分布 (pid=" + pid + ") 合计 {0:N1} MB ===", totalMapped / 1024.0 / 1024.0);
        foreach (var kv in files) {
            Console.WriteLine("{0,10:N1} MB  {1}", kv.Value / 1024.0 / 1024.0, kv.Key);
        }
    }
}
