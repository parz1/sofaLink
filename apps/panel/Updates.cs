using System;
using System.Diagnostics;
using System.Linq;
using System.Net.Http;
using System.Reflection;
using System.Text.RegularExpressions;
using System.Threading;
using System.Threading.Tasks;
using System.Web.Script.Serialization;
using System.Windows;
using System.Windows.Controls;

namespace SofaLink {
    public static class Updates {
        public static readonly string Current = Assembly.GetExecutingAssembly()
            .GetCustomAttribute<AssemblyInformationalVersionAttribute>().InformationalVersion;
        const string Feed = "https://api.github.com/repos/parz1/sofaLink/releases?per_page=100";
        const string Releases = "https://github.com/parz1/sofaLink/releases/tag/";
        static readonly Regex Tag = new Regex(
            @"\Av(0|[1-9][0-9]{0,4})\.(0|[1-9][0-9]{0,4})\.(0|[1-9][0-9]{0,4})(?:-(alpha|beta|rc)\.([1-9][0-9]{0,4}))?\z");
        public sealed class Asset {public string name {get;set;}}
        public sealed class Release {
            public string tag_name {get;set;}
            public bool? draft {get;set;}
            public bool? prerelease {get;set;}
            public Asset[] assets {get;set;}
        }

        static int[] Rank(Match m) {
            int stage=Array.IndexOf(new[]{"alpha","beta","rc",""},m.Groups[4].Value);
            return new[]{int.Parse(m.Groups[1].Value),int.Parse(m.Groups[2].Value),int.Parse(m.Groups[3].Value),
                         stage,m.Groups[5].Success ? int.Parse(m.Groups[5].Value) : 0};
        }
        // Narrow, numeric ordering shared with scripts/version.py. API order is irrelevant.
        public static string SelectTag(string json,string installed,bool preview) {
            var current=Tag.Match("v"+installed);
            if (!current.Success) throw new FormatException();
            var best=Rank(current);
            string selected=null;
            var serializer=new JavaScriptSerializer {MaxJsonLength=4194304};
            var rows=serializer.Deserialize<Release[]>(json);
            if (rows==null) throw new FormatException();
            foreach (var row in rows) {
                if(row==null || row.draft!=false || row.assets==null) continue;
                var m=Tag.Match(row.tag_name ?? "");
                if(!m.Success || row.prerelease!=m.Groups[4].Success || (!preview && m.Groups[4].Success)) continue;
                string file="sofaLink-"+row.tag_name.Substring(1)+"-windows-x64.zip";
                var names=row.assets.Where(a=>a!=null).Select(a=>a.name).ToArray();
                if(!names.Contains(file) || !names.Contains(file+".sha256")) continue;
                var rank=Rank(m);
                if(rank.Any(c=>c>65534)) continue;
                if(rank.Zip(best,(a,b)=>a.CompareTo(b)).FirstOrDefault(n=>n!=0)>0) {
                    best=rank;
                    selected=row.tag_name;
                }
            }
            return selected;
        }
        public static async Task<string> Query(bool preview,CancellationToken cancel) {
            using(var http=new HttpClient(new HttpClientHandler {AllowAutoRedirect=false})) {
                http.Timeout=TimeSpan.FromSeconds(12);
                http.MaxResponseContentBufferSize=4194304;
                http.DefaultRequestHeaders.UserAgent.ParseAdd("sofaLink/"+Current);
                http.DefaultRequestHeaders.Accept.ParseAdd("application/vnd.github+json");
                using(var response=await http.GetAsync(Feed,cancel).ConfigureAwait(false)) {
                    response.EnsureSuccessStatusCode();
                    var json=await response.Content.ReadAsStringAsync().ConfigureAwait(false);
                    return SelectTag(json,Current,preview);
                }
            }
        }
        public static void Open(Window owner,Window panel) {
            panel.Owner=owner;
            ((TextBlock)panel.FindName("Version")).Text="Windows 主机   "+Current;
            var stable=(RadioButton)panel.FindName("Stable");
            var preview=(RadioButton)panel.FindName("Preview");
            var status=(TextBlock)panel.FindName("Result");
            var query=(Button)panel.FindName("Query");
            var visit=(Button)panel.FindName("Visit");
            var close=(Button)panel.FindName("CloseDialog");
            string next=null;
            RoutedEventHandler clear=delegate {
                next=null;
                status.Text="";
                visit.Visibility=Visibility.Collapsed;
                query.Visibility=Visibility.Visible;
            };
            stable.Checked+=clear;
            preview.Checked+=clear;
            (Current.Contains("-") ? preview : stable).IsChecked=true;
            using(var cancel=new CancellationTokenSource()) {
                var token=cancel.Token;
                close.Click+=delegate {panel.Close();};
                query.Click+=async delegate {
                    preview.IsEnabled=stable.IsEnabled=query.IsEnabled=false;
                    status.Text="正在检查 GitHub Releases…";
                    try {
                        next=await Query(preview.IsChecked==true,token);
                        if(token.IsCancellationRequested) return;
                        status.Text=next==null ? "此渠道暂时没有可用的新版本。" : "有新版本 "+next+"，请在发布页查看说明和校验文件。";
                        if(next!=null) {
                            visit.Visibility=Visibility.Visible;
                            query.Visibility=Visibility.Collapsed;
                        }
                    } catch(Exception) {
                        status.Text="暂时无法检查更新，请稍后重试。";
                    } finally { preview.IsEnabled=stable.IsEnabled=query.IsEnabled=true; }
                };
                visit.Click+=delegate {
                    if(next==null) return;
                    try {Process.Start(new ProcessStartInfo(Releases+next) {UseShellExecute=true});}
                    catch(Exception) {status.Text="请在浏览器中打开 "+Releases+next;}
                };
                panel.ShowDialog();
                cancel.Cancel();
            }
        }
    }
}
