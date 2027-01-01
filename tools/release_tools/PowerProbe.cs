// Loaded by measure.ps1 on the Windows measurement PC.
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

public static class PowerProbe {
    [DllImport("powrprof.dll")] static extern uint PowerGetActiveScheme(IntPtr root, out IntPtr scheme);
    [DllImport("powrprof.dll")] static extern uint PowerGetEffectiveOverlayScheme(out Guid scheme);
    [DllImport("kernel32.dll")] static extern IntPtr LocalFree(IntPtr h);
    [DllImport("kernel32.dll")] public static extern uint WTSGetActiveConsoleSessionId();
    [DllImport("kernel32.dll")] public static extern uint SetThreadExecutionState(uint flags);
    [DllImport("user32.dll")] public static extern int GetSystemMetrics(int index);
    [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref Input data);
    [DllImport("kernel32.dll")] static extern bool GetSystemPowerStatus(out Supply data);
    [DllImport("kernel32.dll")] public static extern ulong GetTickCount64();
    [DllImport("kernel32.dll")] static extern ushort GetActiveProcessorGroupCount();
    [DllImport("kernel32.dll")] static extern uint GetActiveProcessorCount(ushort group);
    [DllImport("kernel32.dll")] static extern bool GetSystemTimes(
        out long idle, out long kernel, out long user);

    public sealed class CpuTimes {
        public long Busy, Total;
        public uint LogicalProcessors;
        public string Unavailable;
    }

    public static CpuTimes ReadCpu() {
        // GetSystemTimes covers only the calling thread's processor group.
        if (GetActiveProcessorGroupCount() != 1)
            return new CpuTimes { Unavailable = "Multiple processor groups" };
        uint count = GetActiveProcessorCount(0);
        if (count == 0)
            return new CpuTimes { Unavailable = "Unknown logical processor count" };
        if (!GetSystemTimes(out long idle, out long kernel, out long user))
            return new CpuTimes { Unavailable = "GetSystemTimes failed" };
        // Kernel time includes idle time. All three counters use 100 ns ticks.
        return new CpuTimes {
            LogicalProcessors = count, Total = kernel + user, Busy = kernel + user - idle
        };
    }

    [StructLayout(LayoutKind.Sequential)]
    struct Input { public uint size, tick; }

    [StructLayout(LayoutKind.Sequential)]
    public struct Supply {
        public byte ac, flags, percent, saver;
        public uint remaining, full;
    }

    public static Supply ReadSupply() {
        if (!GetSystemPowerStatus(out var value) || value.ac == 255 || value.flags == 255)
            throw new InvalidOperationException("Unknown power supply");
        return value;
    }

    public static uint LastInput() {
        var data = new Input { size = (uint)Marshal.SizeOf<Input>() };
        if (!GetLastInputInfo(ref data)) throw new InvalidOperationException("Unknown input time");
        return data.tick;
    }

    static void Check(uint code) {
        if (code != 0) throw new Win32Exception((int)code);
    }

    public static string Scheme() {
        Check(PowerGetActiveScheme(IntPtr.Zero, out var p));
        try { return Marshal.PtrToStructure<Guid>(p).ToString(); }
        finally { LocalFree(p); }
    }

    public static string Overlay() {
        Check(PowerGetEffectiveOverlayScheme(out var value));
        return value.ToString();
    }

    delegate uint Callback(IntPtr context, uint type, IntPtr setting);
    [StructLayout(LayoutKind.Sequential)]
    struct Subscription { public Callback callback; public IntPtr context; }

    [DllImport("powrprof.dll")]
    static extern uint PowerSettingRegisterNotification(ref Guid setting, uint flags,
        ref Subscription recipient, out IntPtr registration);
    [DllImport("powrprof.dll")]
    static extern uint PowerSettingUnregisterNotification(IntPtr registration);

    static IntPtr registration;
    static Subscription subscriber = new Subscription { callback = OnDisplay };
    public static volatile int Display = -1;
    public static volatile bool DisplayChanged;

    static uint OnDisplay(IntPtr context, uint type, IntPtr setting) {
        // POWERBROADCAST_SETTING contains a GUID, a byte count and the display DWORD.
        if (type == 0x8013 && setting != IntPtr.Zero && Marshal.ReadInt32(setting, 16) == 4) {
            int next = Marshal.ReadInt32(setting, 20);
            if (Display >= 0 && Display != next) DisplayChanged = true;
            Display = next;
        }
        return 0;
    }

    public static void Subscribe() {
        var consoleDisplay = new Guid("6fe69556-704a-47a0-8f24-c28d936fda47");
        Check(PowerSettingRegisterNotification(ref consoleDisplay, 2, ref subscriber, out registration));
        for (int i = 0; Display < 0 && i < 50; ++i) Thread.Sleep(100);
    }

    public static void Unsubscribe() {
        if (registration != IntPtr.Zero) Check(PowerSettingUnregisterNotification(registration));
        registration = IntPtr.Zero;
    }

    delegate bool EnumWindow(IntPtr window, IntPtr arg);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumWindow callback, IntPtr arg);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)]
    static extern int GetClassName(IntPtr h, StringBuilder buffer, int count);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)]
    static extern int GetWindowText(IntPtr h, StringBuilder buffer, int count);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
    [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr h, int cmd);

    public static IntPtr Find(uint pid) {
        IntPtr window = IntPtr.Zero;
        EnumWindows((h, _) => {
            GetWindowThreadProcessId(h, out uint owner);
            if (owner != pid || !IsWindowVisible(h)) return true;
            var buffer = new StringBuilder(256);
            GetClassName(h, buffer, buffer.Capacity);
            if (buffer.ToString() != "RuneWindow") return true;
            GetWindowText(h, buffer, buffer.Capacity);
            if (!buffer.ToString().Contains("paper.pdf")) return true;
            window = h;
            return false;
        }, IntPtr.Zero);
        return window;
    }
}
