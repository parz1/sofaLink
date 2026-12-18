using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Net.NetworkInformation;
using Microsoft.Win32;

namespace SofaLink {
    sealed class Checks {
        public string Gpu = "请检查 NVIDIA 驱动与 NVENC 支持";
        public bool Encodes;
        public string Steam = "未找到 Steam，请安装并登录";
        public bool Running;
        public readonly List<KeyValuePair<string,string>> Addresses = new List<KeyValuePair<string,string>>();

        public static ProcessStartInfo Child(string args) {
            return new ProcessStartInfo(Path.Combine(AppDomain.CurrentDomain.BaseDirectory,"sofalink-host.exe"),args) {
                WorkingDirectory=AppDomain.CurrentDomain.BaseDirectory, UseShellExecute=false,
                CreateNoWindow=true, RedirectStandardOutput=true, RedirectStandardError=true
            };
        }
        public void ProbeGpu() {
            try {
                using(var p = Process.Start(Child("--check"))) {
                    p.BeginOutputReadLine();
                    p.BeginErrorReadLine();
                    if (!p.WaitForExit(12000)) { p.Kill(); Gpu="检测超时，请重新检查"; return; }
                    Encodes=p.ExitCode==0;
                    if (Encodes) Gpu="NVIDIA NVENC  /  Direct3D 11";
                }
            } catch (Exception) { Gpu="无法启动检测，请完整解压主机包"; }
        }
        public void ProbeSteam() {
            try {
                var path=Registry.GetValue(@"HKEY_CURRENT_USER\Software\Valve\Steam","SteamExe",null) as string;
                if(!File.Exists(path)) return;
                Steam="已安装，开始游戏前请登录";
                int session;
                using(var current=Process.GetCurrentProcess()) session=current.SessionId;
                foreach(var p in Process.GetProcessesByName("steam")) {
                    using(p) { if (p.SessionId==session) Running=true; }
                }
                if (Running) Steam="客户端运行中，请确认已登录";
            } catch (Exception) { Steam="无法读取 Steam 状态"; }
        }
        public void ProbeNetwork() {
            try {
                var adapters=NetworkInterface.GetAllNetworkInterfaces()
                    .Where(n=>n.OperationalStatus==OperationalStatus.Up &&
                        n.NetworkInterfaceType!=NetworkInterfaceType.Loopback &&
                        n.NetworkInterfaceType!=NetworkInterfaceType.Tunnel)
                    .Select(n=>new {Name=n.Name, IP=n.GetIPProperties()})
                    .OrderByDescending(n=>n.IP.GatewayAddresses.Count>0);
                foreach(var n in adapters) foreach(var u in n.IP.UnicastAddresses) {
                    byte[] b=u.Address.GetAddressBytes();
                    if(b.Length!=4) continue;
                    if (b[0]==10 || (b[0]==192 && b[1]==168) || (b[0]==172 && b[1]>=16 && b[1]<32)
                        || (b[0]==169 && b[1]==254))
                        Addresses.Add(new KeyValuePair<string,string>(u.Address.ToString(),n.Name));
                }
            } catch (Exception) { Addresses.Clear(); }
        }
    }
}
