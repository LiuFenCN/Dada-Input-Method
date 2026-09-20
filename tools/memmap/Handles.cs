// 枚举目标进程打开的文件句柄（NtQuerySystemInformation）
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public class Handles {
    [StructLayout(LayoutKind.Sequential)]
    public struct SYSTEM_HANDLE_TABLE_ENTRY_INFO {
        public ushort UniqueProcessId;
        public ushort CreatorBackTraceIndex;
        public byte ObjectTypeIndex;
        public byte HandleAttributes;
        public ushort HandleValue;
        public IntPtr Object;
        public uint GrantedAccess;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct SYSTEM_HANDLE_INFORMATION {
        public int NumberOfHandles;
        public IntPtr Handles;
    }

    [DllImport("ntdll.dll")]
    static extern int NtQuerySystemInformation(int SystemInformationClass, IntPtr SystemInformation, int SystemInformationLength, out int ReturnLength);

    [DllImport("ntdll.dll")]
    static extern int NtQueryObject(IntPtr Handle, int ObjectInformationClass, IntPtr ObjectInformation, int ObjectInformationLength, out int ReturnLength);

    [DllImport("kernel32.dll")]
    static extern IntPtr OpenProcess(uint dwDesiredAccess, bool bInheritHandle, int dwProcessId);

    [DllImport("kernel32.dll")]
    static extern bool CloseHandle(IntPtr hObject);

    [DllImport("kernel32.dll")]
    static extern bool DuplicateHandle(IntPtr hSourceProcessHandle, IntPtr hSourceHandle, IntPtr hTargetProcessHandle, out IntPtr lpTargetHandle, uint dwDesiredAccess, bool bInheritHandle, uint dwOptions);

    const uint PROCESS_QUERY_INFORMATION = 0x0400;
    const uint PROCESS_DUP_HANDLE = 0x0040;
    const uint DUPLICATE_SAME_ACCESS = 0x00000002;
    const int ObjectNameInformation = 1;
    const int SystemHandleInformation = 16;

    static string GetObjectName(IntPtr hProcess, IntPtr handle) {
        IntPtr dup;
        if (!DuplicateHandle(hProcess, handle, System.Diagnostics.Process.GetCurrentProcess().Handle, out dup, 0, false, DUPLICATE_SAME_ACCESS))
            return null;
        int len = 0;
        NtQueryObject(dup, ObjectNameInformation, IntPtr.Zero, 0, out len);
        if (len <= 0) { CloseHandle(dup); return null; }
        IntPtr buf = Marshal.AllocHGlobal(len);
        int r = NtQueryObject(dup, ObjectNameInformation, buf, len, out len);
        CloseHandle(dup);
        if (r != 0) { Marshal.FreeHGlobal(buf); return null; }
        var sb = Marshal.PtrToStringUni(new IntPtr(buf.ToInt64() + 8));
        Marshal.FreeHGlobal(buf);
        return sb;
    }

    public static void Main(string[] args) {
        int pid = int.Parse(args[0]);
        int len = 0;
        NtQuerySystemInformation(SystemHandleInformation, IntPtr.Zero, 0, out len);
        IntPtr buf = Marshal.AllocHGlobal(len);
        int r = NtQuerySystemInformation(SystemHandleInformation, buf, len, out len);
        if (r != 0) { Console.WriteLine("NtQuerySystemInformation failed " + r); return; }
        IntPtr hProc = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_DUP_HANDLE, false, pid);

        int count = Marshal.ReadInt32(buf);
        int entrySize = Marshal.SizeOf(typeof(SYSTEM_HANDLE_TABLE_ENTRY_INFO));
        IntPtr ptr = buf + 4;

        var files = new Dictionary<string, int>();
        var unknown = 0;
        for (int i = 0; i < count; i++) {
            var e = (SYSTEM_HANDLE_TABLE_ENTRY_INFO)Marshal.PtrToStructure(ptr, typeof(SYSTEM_HANDLE_TABLE_ENTRY_INFO));
            ptr += entrySize;
            if (e.UniqueProcessId != pid) continue;
            string name = GetObjectName(hProc, new IntPtr(e.HandleValue));
            if (name != null && name.Length > 0) {
                if (!files.ContainsKey(name)) files[name] = 0;
                files[name]++;
            } else {
                unknown++;
            }
        }
        CloseHandle(hProc);
        Marshal.FreeHGlobal(buf);

        Console.WriteLine("=== 句柄对象分布 (pid=" + pid + ", 无名=" + unknown + ") ===");
        var list = new List<KeyValuePair<string, int>>(files);
        list.Sort((a, b) => b.Value.CompareTo(a.Value));
        foreach (var kv in list) {
            Console.WriteLine("{0,5}  {1}", kv.Value, kv.Key);
        }
    }
}
