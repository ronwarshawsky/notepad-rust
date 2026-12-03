# Read only the NR session-selection fields of a legacy 64-bit NR process.
# Other environment values are neither returned nor written to the log.
if (-not ('NRLegacySession' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
public static class NRLegacySession {
    [StructLayout(LayoutKind.Sequential)]
    private struct ProcessBasicInformation { public IntPtr Reserved1, Peb, Reserved2a, Reserved2b, ProcessId, Reserved3; }
    [DllImport("kernel32.dll", SetLastError=true)] private static extern IntPtr OpenProcess(uint access, bool inherit, uint pid);
    [DllImport("kernel32.dll", SetLastError=true)] private static extern bool ReadProcessMemory(IntPtr process, IntPtr address, [Out] byte[] buffer, UIntPtr length, out UIntPtr read);
    [DllImport("kernel32.dll", SetLastError=true)] private static extern bool IsWow64Process(IntPtr process, out bool wow64);
    [DllImport("kernel32.dll")] private static extern bool CloseHandle(IntPtr handle);
    [DllImport("kernel32.dll")] private static extern IntPtr LocalFree(IntPtr handle);
    [DllImport("ntdll.dll")] private static extern int NtQueryInformationProcess(IntPtr process, int infoClass, ref ProcessBasicInformation info, int length, out int returned);
    [DllImport("shell32.dll", CharSet=CharSet.Unicode, SetLastError=true)] private static extern IntPtr CommandLineToArgvW(string commandLine, out int count);
    private static byte[] Read(IntPtr process, long address, int length) {
        byte[] bytes = new byte[length]; UIntPtr count;
        if (!ReadProcessMemory(process, new IntPtr(address), bytes, (UIntPtr)(uint)length, out count) || count.ToUInt64() != (ulong)length)
            throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not inspect the running NR session identity");
        return bytes;
    }
    private static long Pointer(IntPtr process, long address) { return BitConverter.ToInt64(Read(process, address, 8), 0); }
    private static string UnicodeString(IntPtr process, long address) {
        byte[] entry = Read(process, address, 16);
        int length = BitConverter.ToUInt16(entry, 0);
        if ((length & 1) != 0) throw new InvalidDataException("Invalid NR process string");
        return length == 0 ? "" : Encoding.Unicode.GetString(Read(process, BitConverter.ToInt64(entry, 8), length));
    }
    private static string EnvironmentSession(IntPtr process, long address) {
        if (address == 0) return null;
        var value = new StringBuilder();
        for (int offset = 0; offset < 1048576; offset += 2) {
            byte[] unit = Read(process, address + offset, 2);
            char ch = (char)BitConverter.ToUInt16(unit, 0);
            if (ch != '\0') { value.Append(ch); continue; }
            if (value.Length == 0) return null;
            string entry = value.ToString();
            const string prefix = "NR_SESSION_PATH=";
            if (entry.StartsWith(prefix, StringComparison.OrdinalIgnoreCase)) return entry.Substring(prefix.Length);
            value.Clear();
        }
        throw new InvalidDataException("The running NR environment exceeds the inspection limit");
    }
    public static string SessionPath(uint pid, string defaultPath) {
        if (IntPtr.Size != 8) throw new InvalidOperationException("Legacy NR inspection requires 64-bit PowerShell");
        IntPtr process = OpenProcess(0x0410, false, pid);
        if (process == IntPtr.Zero) throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not inspect the running NR process");
        try {
            bool wow64;
            if (!IsWow64Process(process, out wow64)) throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not inspect NR process architecture");
            if (wow64) throw new InvalidOperationException("A 32-bit legacy NR process cannot be inspected safely by this deploy script");
            var basic = new ProcessBasicInformation(); int returned;
            if (NtQueryInformationProcess(process, 0, ref basic, Marshal.SizeOf(basic), out returned) != 0 || basic.Peb == IntPtr.Zero)
                throw new InvalidOperationException("Could not inspect the running NR process metadata");
            long parameters = Pointer(process, basic.Peb.ToInt64() + 0x20);
            if (parameters == 0) throw new InvalidDataException("NR process parameters are unavailable");
            string workingDirectory = UnicodeString(process, parameters + 0x38);
            string commandLine = UnicodeString(process, parameters + 0x70);
            int count; IntPtr argv = CommandLineToArgvW(commandLine, out count);
            if (argv == IntPtr.Zero) throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not parse the NR command line");
            string selected = null;
            try {
                var arguments = new List<string>();
                for (int index = 0; index < count; index++) arguments.Add(Marshal.PtrToStringUni(Marshal.ReadIntPtr(argv, index * IntPtr.Size)));
                if (arguments.Count == 3 && arguments[1] == "--session-path") selected = arguments[2];
                else if (arguments.Count != 1) throw new InvalidDataException("The running NR command line is not recognized");
            } finally { LocalFree(argv); }
            if (selected == null) selected = EnvironmentSession(process, Pointer(process, parameters + 0x80));
            if (selected == null) return Path.GetFullPath(defaultPath);
            if (selected.Length == 0) throw new InvalidDataException("The running NR session path is empty");
            return Path.GetFullPath(Path.IsPathRooted(selected) ? selected : Path.Combine(workingDirectory, selected));
        } finally { CloseHandle(process); }
    }
}
'@
}
