using System;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Markup;
using System.Windows.Media;
using System.Windows.Threading;
using Forms=System.Windows.Forms;

namespace SofaLink {
    sealed class Panel {
        readonly Window window=(Window)Resource("Panel.xaml");
        readonly Forms.NotifyIcon tray=new Forms.NotifyIcon();
        readonly Forms.ToolStripMenuItem end=new Forms.ToolStripMenuItem("结束会话并恢复");
        readonly bool test;
        HostClient host;
        Frame frame;
        Checks checks=new Checks();
        bool closing, done, checking;
        string code, selected, failure;
        DateTime noticeUntil;

        static object Resource(string name) {
            using (var stream=Assembly.GetExecutingAssembly().GetManifestResourceStream(name)) {
                return XamlReader.Load(stream);
            }
        }
        T Get<T>(string name) where T:FrameworkElement {
            var element=(T)window.FindName(name);
            if(AutomationProperties.GetAutomationId(element)=="") AutomationProperties.SetAutomationId(element,name);
            return element;
        }
        Button Button(string id) {return Get<Button>(id);}
        void Text(string id,string value) {
            var label=Get<TextBlock>(id);
            if(label.Text!=value) label.Text=value;
        }
        void Visible(string id, bool value) {
            Get<FrameworkElement>(id).Visibility=value ? Visibility.Visible : Visibility.Collapsed;
        }
        void Status(string text,Brush color) {
            Text("Status",text);
            Get<System.Windows.Shapes.Ellipse>("Led").Fill=color;
            Get<TextBlock>("Status").ToolTip=text;
        }
        static readonly Brush Good=new SolidColorBrush(Color.FromRgb(20,124,104));
        static readonly Brush Warn=new SolidColorBrush(Color.FromRgb(158,82,28));
        void Mark(string id,string text,bool good) {
            Text(id,text);
            Get<TextBlock>(id).Foreground=good ? Good : Warn;
        }
        public Panel(bool test) {
            this.test=test;
            window.Title="sofaLink  "+Updates.Current+"  ·  Windows 主机";
            window.ShowActivated=!test;
            window.MaxHeight=SystemParameters.WorkArea.Height;
            window.MaxWidth=SystemParameters.WorkArea.Width;
            Get<ContentControl>("Scene").Content=Resource("Room.xaml");
            Button("MainAction").Click+=(s,e)=>Act();
            Button("Updates").Click+=(s,e)=>Updates.Open(window,(Window)Resource("Updates.xaml"));
            Button("Check").Click+=(s,e)=>{if(host==null) Start(); else Probe(true);};
            Button("Hide").Click+=(s,e)=>Hide();
            Button("Exit").Click+=(s,e)=>Exit();
            Button("NextAddress").Click+=(s,e)=>{
                int index=checks.Addresses.FindIndex(n=>n.Key==selected);
                if (checks.Addresses.Count>0) selected=checks.Addresses[(index+1)%checks.Addresses.Count].Key;
                Network();
            };
            tray.Icon=System.Drawing.Icon.ExtractAssociatedIcon(Assembly.GetExecutingAssembly().Location);
            tray.Text="sofaLink";
            tray.ContextMenuStrip=new Forms.ContextMenuStrip();
            tray.ContextMenuStrip.Items.Add("打开 sofaLink",null,(s,e)=>Show());
            end.Enabled=false;
            end.Click+=(s,e)=>Act();
            tray.ContextMenuStrip.Items.Add(end);
            tray.ContextMenuStrip.Items.Add(new Forms.ToolStripSeparator());
            tray.ContextMenuStrip.Items.Add("退出主机",null,(s,e)=>Exit());
            tray.MouseClick+=(s,e)=>{if(e.Button==Forms.MouseButtons.Left) Show();};
            tray.Visible=true;
            window.Closing+=(s,e)=>{if(!done){e.Cancel=true; Hide();}};
            window.Closed+=(s,e)=>{tray.Visible=false;tray.Dispose();};
            var timer=new DispatcherTimer {Interval=TimeSpan.FromSeconds(12)};
            timer.Tick+=(s,e)=>{if(window.IsVisible && !closing) Probe(false);};
            timer.Start();
            window.Loaded+=(s,e)=>Start();
        }
        void Show() {
            if(done) return;
            window.Show();
            window.WindowState=WindowState.Normal;
            if (!test) window.Activate();
            if(host!=null) host.Send("show");
        }
        void Hide() {
            if(closing) return;
            window.Hide();
            code=null;
            Text("Code","");
        }
        void Exit() {
            if(closing) return;
            closing=true;
            if(host==null) {Finish();return;}
            Show();
            Button("Exit").IsEnabled=Button("Hide").IsEnabled=Button("Check").IsEnabled=false;
            end.Enabled=false;
            Visible("MainAction",false);
            Status("正在退出，等待主机恢复电脑状态…",Warn);
            host.Send("exit");
        }
        void Finish() {done=true;window.Close();}
        void Start() {
            failure=null;
            frame=null;
            code=null;
            Draw();
            Probe(true);
            try {
                host=new HostClient(window.Dispatcher);
                host.Start(test,Update,Ended);
                host.Send("show");
            } catch(Exception) {Ended("无法启动 sofalink-host.exe，请完整解压主机包。");}
        }
        void Ended(string message) {
            host=null;
            if((closing || test) && message==null) {Finish();return;}
            closing=false;
            Button("Exit").IsEnabled=Button("Hide").IsEnabled=true;
            frame=null;
            code=null;
            failure=message ?? "主机已停止。请重新检查。";
            if(failure.Contains("already running")) failure="此用户已有主机在运行。请先退出原来的控制台主机。";
            if(failure.Contains("Cannot listen")) failure="控制端口无法监听，请检查 TCP 47990 是否被占用。";
            if(failure.Contains("Missing ")) failure="主机文件不完整，请重新解压。"+failure;
            if(failure.Contains("cleanup")) failure="电脑状态恢复未确认，请检查 Steam、音频和电视连接。";
            Show();
            Draw();
        }
        void Update(Frame value) {
            frame=value;
            if(value.code!=null && window.IsVisible) code=value.code;
            if(value.paired || value.seconds==0) code=null;
            // Pairing secrets are one-shot presentation data, never cached in status.
            value.code=null;
            if(value.error!=null) {
                noticeUntil=DateTime.UtcNow.AddSeconds(5);
                Status(value.error,Warn);
            }
            Draw();
        }
        void Act() {
            if (host==null || closing || frame==null) return;
            if(frame.stop) host.Send("stop",frame.token);
            else if(frame.restore) host.Send("restore",frame.token);
            else if(!frame.paired) host.Send("renew");
            else if(frame.forget) {
                var target=host;
                if(MessageBox.Show(window,"撤销后，电视需要使用新配对码才能再次连接。","解除电视配对",
                    MessageBoxButton.OKCancel,MessageBoxImage.Question,MessageBoxResult.Cancel)==MessageBoxResult.OK
                    && host==target && frame!=null && frame.forget) host.Send("forget");
            }
        }
        void Network() {
            var list=checks.Addresses;
            if(!list.Any(n=>n.Key==selected)) selected=list.Count==0 ? null : list[0].Key;
            var adapter=list.FirstOrDefault(n=>n.Key==selected);
            bool ready=selected!=null || test;
            Visible("NextAddress",!test && list.Count>1);
            string endpoint=frame==null ? "—" : test ? "10.0.2.2:"+frame.port : selected ?? "无可用地址";
            Text("Address",endpoint);
            Text("Network",test ? "Android TV 模拟器  /  仅回环" :
                 ready ? adapter.Value+"  /  "+selected : "请连接与电视相同的局域网");
            Mark("NetworkMark",ready ? (test ? "测试" : "已连接") : "未连接",ready);
        }
        async void Probe(bool gpu) {
            if(checking || closing) return;
            checking=true;
            var result=new Checks {Encodes=checks.Encodes,Gpu=checks.Gpu};
            if(gpu) {Text("Gpu","正在检测 NVIDIA 编码器…");Text("GpuMark","");}
            Button("Check").IsEnabled=false;
            await Task.Run(delegate {
                result.ProbeNetwork();
                result.ProbeSteam();
                if(gpu) result.ProbeGpu();
            });
            checks=result;
            checking=false;
            Text("Gpu",checks.Gpu);
            Mark("GpuMark",checks.Encodes ? "可用" : "需检查",checks.Encodes);
            Text("Steam",checks.Steam);
            Mark("SteamMark",checks.Running ? "运行中" : "请检查",checks.Running);
            Draw();
        }
        void Draw() {
            var s=frame;
            bool pairing=s!=null && !s.paired;
            bool active=s!=null && s.paired && s.phase!="idle";
            bool fault=s!=null && (s.phase=="faulted" || s.phase=="degraded");
            bool busy=closing || (s!=null && s.closing);
            Visible("AddressArea",!active && !busy && failure==null);
            Visible("PairArea",pairing && !busy);
            Visible("Metrics",active && !busy && s.phase!="faulted");
            Network();
            string title="正在启动主机", subtitle="正在连接本机服务…", action=null, timer="";
            if(failure!=null) { title="主机未启动";subtitle=failure; }
            else if(busy) { title="正在退出主机";subtitle="请等待会话清理完成。"; }
            else if(pairing) {
                title="连接你的电视";
                subtitle="在电视上打开 sofaLink，输入电脑地址和配对码。";
                action="更新配对码";
                int secs=s.seconds.GetValueOrDefault();
                timer=secs>0 ? String.Format("{0:00}:{1:00} 后失效",secs/60,secs%60) : "配对码已过期";
            } else if(s!=null) {
                title="电视已配对";subtitle="在电视上选择“开始游戏”即可串流。";
                if(s.forget) action="解除配对";
                if(active) {
                    switch(s.phase) {
                        case "playing":title="正在串流";break;
                        case "stopping":title="正在结束会话";break;
                        case "recovering":title="正在恢复连接";break;
                        case "degraded":title="串流连接异常";break;
                        case "faulted":title=s.restore ? "恢复尚未完成" : "会话已中断";break;
                        default:title="正在准备串流";break;
                    }
                    subtitle=s.message;
                    if(s.stop) action="结束会话并恢复";
                    if(s.restore) action="重试恢复";
                    Text("Resolution",s.video==null ? "—" : s.video.width+" × "+s.video.height);
                    Text("Fps",s.fps.HasValue ? s.fps.Value.ToString("F1")+" fps" : "—");
                    Text("Delay",s.delay.HasValue ? s.delay.Value.ToString("F1")+" ms" : "—");
                }
            }
            Text("Headline",title);
            Text("Intro",subtitle);
            Get<TextBlock>("Intro").ToolTip=subtitle;
            Text("Code",code==null ? "—" : code.Insert(3," "));
            Text("Timer",timer);
            Visible("MainAction",action!=null);
            Button("MainAction").Content=action;
            Button("Check").IsEnabled=!checking && !busy && (!active || fault);
            end.Enabled=!busy && s!=null && (s.stop || s.restore);
            end.Text=s!=null && s.restore ? "重试恢复" : "结束会话并恢复";
            tray.Text="sofaLink  ·  "+title;
            if(DateTime.UtcNow>noticeUntil) {
                if(failure!=null) Status("主机已停止，请检查后重试",Warn);
                else if(s==null || busy || fault || active) Status(title,fault ? Warn : Good);
                else Status(test ? "模拟器模式  ·  仅限本机" : "主机运行中  ·  仅在可信局域网使用",Good);
            }
        }

        [STAThread]
        public static int Main(string[] args) {
            bool test=args.Length==1 && args[0]=="--emulator-test";
            if(args.Length>0 && !test) return 2;
            string user=System.Security.Principal.WindowsIdentity.GetCurrent().User.Value;
            bool first;
            using(var open=new EventWaitHandle(false,EventResetMode.AutoReset,
                @"Local\sofaLink.Window."+user+(test ? ".Test" : ""),out first)) {
                if(!first){open.Set();return 0;}
                var app=new Application();
                var panel=new Panel(test);
                var registration=ThreadPool.RegisterWaitForSingleObject(open,
                    (s,timeout)=>app.Dispatcher.BeginInvoke(new Action(panel.Show)),null,Timeout.Infinite,false);
                try {return app.Run(panel.window);}
                finally {registration.Unregister(null);}
            }
        }
    }
}
