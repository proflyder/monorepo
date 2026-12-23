#Requires -Version 5.1
#Requires -RunAsAdministrator
Set-StrictMode -Version 2.0
$ErrorActionPreference = 'Stop'

$InstallDir = Join-Path $env:ProgramFiles 'Home\KompLight'
$Helper = Join-Path $InstallDir 'komp-light.exe'
$Staged = Join-Path $InstallDir 'komp-light.new.exe'

$Source = @'
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;
using System.Threading.Tasks;
using Microsoft.Win32.SafeHandles;

internal static class KompLight
{
    private const string DeviceMatch = "vid_0db0&pid_0076";
    private const ushort UsagePage = 0xFF00;
    private const ushort Usage = 1;
    private const int ReportSize = 64;
    private const byte ReportId = 0x01;
    private const byte ReadCommand = 0xBA;
    private const byte WriteCommand = 0xBB;
    private const byte ReplyHeader = 0x5A;
    private const int ValueOffset = 6;
    private const int TimeoutMs = 1000;
    private const int LockTimeoutMs = 5000;

    private const uint DigcfPresentInterface = 0x12;
    private const uint GenericReadWrite = 0xC0000000;
    private const uint ShareReadWrite = 0x3;
    private const uint OpenExisting = 3;
    private const uint FlagOverlapped = 0x40000000;
    private const int HidpStatusSuccess = 0x00110000;

    [StructLayout(LayoutKind.Sequential)]
    private struct InterfaceData
    {
        public int Size;
        public Guid Class;
        public int Flags;
        public IntPtr Reserved;
    }

    [DllImport("hid.dll")]
    private static extern void HidD_GetHidGuid(out Guid guid);

    [DllImport("hid.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.U1)]
    private static extern bool HidD_GetPreparsedData(SafeFileHandle device, out IntPtr data);

    [DllImport("hid.dll")]
    [return: MarshalAs(UnmanagedType.U1)]
    private static extern bool HidD_FreePreparsedData(IntPtr data);

    [DllImport("hid.dll")]
    private static extern int HidP_GetCaps(IntPtr data, [Out] ushort[] caps);

    [DllImport("setupapi.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr SetupDiGetClassDevsW(ref Guid guid, IntPtr enumerator, IntPtr window, uint flags);

    [DllImport("setupapi.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool SetupDiEnumDeviceInterfaces(
        IntPtr set, IntPtr device, ref Guid guid, uint index, ref InterfaceData data);

    [DllImport("setupapi.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool SetupDiGetDeviceInterfaceDetailW(
        IntPtr set, ref InterfaceData data, IntPtr detail, int size, out int required, IntPtr device);

    [DllImport("setupapi.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool SetupDiDestroyDeviceInfoList(IntPtr set);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern SafeFileHandle CreateFileW(
        string path, uint access, uint share, IntPtr security, uint disposition, uint flags, IntPtr template);

    private static int Main(string[] args)
    {
        try
        {
            if (args.Length != 1)
            {
                throw new ArgumentException("expected one argument: on, off or status");
            }
            Console.WriteLine(RunLocked(args[0]) ? "on" : "off");
            return 0;
        }
        catch (Exception error)
        {
            Console.Error.WriteLine("komp-light: " + error.GetBaseException().Message);
            return 1;
        }
    }

    private static bool RunLocked(string action)
    {
        using (Mutex mutex = new Mutex(false, "Global\\HomeKompLight"))
        {
            bool owned;
            try
            {
                owned = mutex.WaitOne(LockTimeoutMs);
            }
            catch (AbandonedMutexException)
            {
                owned = true;
            }
            if (!owned)
            {
                throw new TimeoutException("another lighting command is still running");
            }
            try
            {
                return Run(action);
            }
            finally
            {
                mutex.ReleaseMutex();
            }
        }
    }

    private static bool Run(string action)
    {
        if (action != "on" && action != "off" && action != "status")
        {
            throw new ArgumentException("expected one argument: on, off or status");
        }
        using (SafeFileHandle device = OpenController())
        using (FileStream stream = new FileStream(device, FileAccess.ReadWrite, 1, true))
        {
            if (action == "status")
            {
                return Exchange(stream, ReadCommand, 0);
            }
            bool wanted = action == "on";
            Exchange(stream, WriteCommand, wanted ? (byte)1 : (byte)0);
            bool actual = Exchange(stream, ReadCommand, 0);
            if (actual != wanted)
            {
                throw new IOException("the controller did not change the lighting state");
            }
            return actual;
        }
    }

    private static bool Exchange(FileStream stream, byte command, byte value)
    {
        byte[] request = new byte[ReportSize];
        request[0] = ReportId;
        request[1] = command;
        request[ValueOffset] = value;
        if (!stream.WriteAsync(request, 0, request.Length).Wait(TimeoutMs))
        {
            throw new TimeoutException("the controller did not accept the command");
        }
        Stopwatch clock = Stopwatch.StartNew();
        while (true)
        {
            int left = TimeoutMs - (int)clock.ElapsedMilliseconds;
            byte[] reply = new byte[ReportSize];
            Task<int> read = left > 0 ? stream.ReadAsync(reply, 0, reply.Length) : null;
            if (read == null || !read.Wait(left))
            {
                throw new TimeoutException("no valid reply from the controller");
            }
            if (IsReply(reply, read.Result))
            {
                return reply[ValueOffset] == 1;
            }
        }
    }

    private static bool IsReply(byte[] reply, int length)
    {
        if (length <= ValueOffset || reply[0] != ReportId || reply[1] != ReplyHeader)
        {
            return false;
        }
        for (int index = 2; index < ValueOffset; index++)
        {
            if (reply[index] != 0)
            {
                return false;
            }
        }
        return reply[ValueOffset] <= 1;
    }

    private static SafeFileHandle OpenController()
    {
        SafeFileHandle found = null;
        foreach (string path in ControllerPaths())
        {
            SafeFileHandle handle = CreateFileW(
                path, GenericReadWrite, ShareReadWrite, IntPtr.Zero, OpenExisting, FlagOverlapped, IntPtr.Zero);
            if (handle.IsInvalid || !HasLightingUsage(handle))
            {
                handle.Dispose();
                continue;
            }
            if (found != null)
            {
                handle.Dispose();
                found.Dispose();
                throw new IOException("more than one lighting controller found");
            }
            found = handle;
        }
        if (found == null)
        {
            throw new IOException("lighting controller not found or not accessible");
        }
        return found;
    }

    private static bool HasLightingUsage(SafeFileHandle handle)
    {
        IntPtr data;
        if (!HidD_GetPreparsedData(handle, out data))
        {
            return false;
        }
        try
        {
            ushort[] caps = new ushort[32];
            return HidP_GetCaps(data, caps) == HidpStatusSuccess && caps[0] == Usage && caps[1] == UsagePage;
        }
        finally
        {
            HidD_FreePreparsedData(data);
        }
    }

    private static List<string> ControllerPaths()
    {
        List<string> paths = new List<string>();
        Guid hid;
        HidD_GetHidGuid(out hid);
        IntPtr set = SetupDiGetClassDevsW(ref hid, IntPtr.Zero, IntPtr.Zero, DigcfPresentInterface);
        if (set == new IntPtr(-1))
        {
            throw new Win32Exception(Marshal.GetLastWin32Error());
        }
        try
        {
            InterfaceData data = new InterfaceData();
            data.Size = Marshal.SizeOf(typeof(InterfaceData));
            for (uint index = 0; SetupDiEnumDeviceInterfaces(set, IntPtr.Zero, ref hid, index, ref data); index++)
            {
                string path = InterfacePath(set, ref data);
                if (path != null && path.IndexOf(DeviceMatch, StringComparison.OrdinalIgnoreCase) >= 0)
                {
                    paths.Add(path);
                }
            }
        }
        finally
        {
            SetupDiDestroyDeviceInfoList(set);
        }
        return paths;
    }

    private static string InterfacePath(IntPtr set, ref InterfaceData data)
    {
        int size;
        SetupDiGetDeviceInterfaceDetailW(set, ref data, IntPtr.Zero, 0, out size, IntPtr.Zero);
        if (size <= 4)
        {
            return null;
        }
        IntPtr detail = Marshal.AllocHGlobal(size);
        try
        {
            Marshal.WriteInt32(detail, IntPtr.Size == 8 ? 8 : 6);
            if (!SetupDiGetDeviceInterfaceDetailW(set, ref data, detail, size, out size, IntPtr.Zero))
            {
                return null;
            }
            return Marshal.PtrToStringUni(new IntPtr(detail.ToInt64() + 4));
        }
        finally
        {
            Marshal.FreeHGlobal(detail);
        }
    }
}
'@

function Invoke-Icacls {
    param([string[]]$Arguments)
    & icacls.exe @Arguments | Out-Null
    if ($LASTEXITCODE -ne 0) {
        throw "icacls.exe failed (exit $LASTEXITCODE): $Arguments"
    }
}

New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
if ((Get-Item -LiteralPath $InstallDir -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
    throw "$InstallDir is a link; remove it and run install-light.ps1 again"
}
Invoke-Icacls @($InstallDir, '/setowner', '*S-1-5-32-544')
Invoke-Icacls @($InstallDir, '/reset')
Invoke-Icacls @(
    $InstallDir,
    '/inheritance:r',
    '/grant:r', '*S-1-5-18:(OI)(CI)F',
    '/grant:r', '*S-1-5-32-544:(OI)(CI)F'
)

if (Test-Path -LiteralPath $Staged) {
    Remove-Item -LiteralPath $Staged -Force
}
Add-Type -TypeDefinition $Source -Language CSharp -OutputAssembly $Staged -OutputType ConsoleApplication -IgnoreWarnings
Move-Item -LiteralPath $Staged -Destination $Helper -Force
Invoke-Icacls @($Helper, '/setowner', '*S-1-5-32-544')
Invoke-Icacls @($Helper, '/reset')

$state = & $Helper status
if ($LASTEXITCODE -ne 0) {
    throw "Installed $Helper, but it could not read the lighting state."
}
Write-Output "Installed $Helper, case lighting is $state."
