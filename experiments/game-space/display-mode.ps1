param([ValidateRange(160,4096)][int]$Width=1920,[ValidateRange(160,4096)][int]$Height=1080)
$ErrorActionPreference='Stop'
if(($Width % 2) -or ($Height % 2)){throw 'Display dimensions must be even'}
$root=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$lease=Get-Content -LiteralPath (Join-Path $root 'local/game-space/display-driver-lease.json') -Raw | ConvertFrom-Json
if(!$lease.instance){throw 'No owned display identity'}
$device=Get-PnpDevice -InstanceId $lease.instance -PresentOnly -ErrorAction Stop
$hardwareIds=(Get-PnpDeviceProperty -InstanceId $device.InstanceId -KeyName 'DEVPKEY_Device_HardwareIds').Data
if(@($hardwareIds) -notcontains 'Root\MttVDD'){throw 'Owned virtual-display hardware identity changed'}
$owned=@(Get-PnpDevice -Class Display -PresentOnly | Where-Object {
    @((Get-PnpDeviceProperty -InstanceId $_.InstanceId -KeyName 'DEVPKEY_Device_HardwareIds' -ErrorAction SilentlyContinue).Data) -contains 'Root\MttVDD'
})
if($owned.Count -ne 1 -or $owned[0].InstanceId -ne $lease.instance){throw 'Virtual display instance ownership is ambiguous'}
Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
public class SofaDisplayMode {
    [StructLayout(LayoutKind.Sequential,CharSet=CharSet.Unicode)] public struct Device {
        public uint size;
        [MarshalAs(UnmanagedType.ByValTStr,SizeConst=32)] public string name;
        [MarshalAs(UnmanagedType.ByValTStr,SizeConst=128)] public string description;
        public uint flags;
        [MarshalAs(UnmanagedType.ByValTStr,SizeConst=128)] public string id;
        [MarshalAs(UnmanagedType.ByValTStr,SizeConst=128)] public string key;
    }
    [StructLayout(LayoutKind.Explicit,Size=220)] public struct Mode {
        [FieldOffset(68)] public ushort size;
        [FieldOffset(72)] public uint fields;
        [FieldOffset(76)] public int x;
        [FieldOffset(80)] public int y;
        [FieldOffset(168)] public uint bits;
        [FieldOffset(172)] public uint width;
        [FieldOffset(176)] public uint height;
        [FieldOffset(184)] public uint hz;
    }
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern bool EnumDisplayDevices(string name,uint index,ref Device device,uint flags);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern bool EnumDisplaySettings(string name,int index,ref Mode mode);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern int ChangeDisplaySettingsEx(string name,ref Mode mode,IntPtr window,uint flags,IntPtr param);
    public static Device[] Devices() {
        var result=new List<Device>();
        for(uint i=0;;i++){var device=new Device();device.size=(uint)Marshal.SizeOf(device);if(!EnumDisplayDevices(null,i,ref device,0))break;result.Add(device);}
        return result.ToArray();
    }
    public static Mode Current(string name) {
        var mode=new Mode();mode.size=220;
        if(!EnumDisplaySettings(name,-1,ref mode))throw new InvalidOperationException("Current display mode unavailable");
        return mode;
    }
    public static Mode Select(string name,uint width,uint height) {
        for(int i=0;;i++) {
            var mode=new Mode();mode.size=220;
            if(!EnumDisplaySettings(name,i,ref mode))break;
            if(mode.width==width && mode.height==height && mode.hz==60)return mode;
        }
        throw new InvalidOperationException("Requested 60 Hz mode is not advertised by the owned display");
    }
}
'@
$deadline=[DateTime]::UtcNow.AddSeconds(15)
do {
    # EnumDisplayDevices reports the hardware ID, not the PnP instance path.
    # The unique live PnP instance was matched to the ownership lease above.
    $targets=@([SofaDisplayMode]::Devices() | Where-Object {@($hardwareIds) -contains $_.id -and ($_.flags -band 1) -ne 0})
    if($targets.Count -eq 1){break}
    Start-Sleep -Milliseconds 200
}while([DateTime]::UtcNow -lt $deadline)
if($targets.Count -ne 1){[SofaDisplayMode]::Devices() | ConvertTo-Json -Depth 3 | Set-Content (Join-Path $root 'local/game-space/display-mode-devices.json');throw 'Unique owned display adapter was not confirmed'}
$target=$targets[0]
if(($target.flags -band 4) -ne 0){throw 'Refusing to change the primary display'}
$before=[SofaDisplayMode]::Current($target.name)
if($before.width -ne $Width -or $before.height -ne $Height -or $before.hz -ne 60){
    $mode=[SofaDisplayMode]::Select($target.name,$Width,$Height)
    $mode.x=$before.x;$mode.y=$before.y
    $mode.fields=0x00080000 -bor 0x00100000 -bor 0x00400000 -bor 0x20
    $test=[SofaDisplayMode]::ChangeDisplaySettingsEx($target.name,[ref]$mode,[IntPtr]::Zero,2,[IntPtr]::Zero)
    if($test -ne 0){throw "Owned display rejected the requested mode (test $test)"}
    $applied=[SofaDisplayMode]::ChangeDisplaySettingsEx($target.name,[ref]$mode,[IntPtr]::Zero,0,[IntPtr]::Zero)
    if($applied -ne 0){throw "Owned display mode change failed ($applied)"}
}
$after=[SofaDisplayMode]::Current($target.name)
if($after.width -ne $Width -or $after.height -ne $Height -or $after.hz -ne 60){throw 'Actual owned display mode does not match the request'}
@{instance=$lease.instance;device=$target.name;before=@{width=$before.width;height=$before.height;hz=$before.hz};after=@{width=$after.width;height=$after.height;hz=$after.hz}} | ConvertTo-Json -Depth 3
