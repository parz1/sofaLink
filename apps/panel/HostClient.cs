using System;
using System.Diagnostics;
using System.Text;
using System.Threading.Tasks;
using System.Web.Script.Serialization;
using System.Windows.Threading;

namespace SofaLink {
    sealed class Token {
        public ulong session {get;set;}
        public uint generation {get;set;}
    }
    sealed class Video {
        public int width {get;set;}
        public int height {get;set;}
    }
    sealed class Frame {
        public int port {get;set;}
        public bool paired {get;set;}
        public bool closing {get;set;}
        public bool stop {get;set;}
        public bool restore {get;set;}
        public bool forget {get;set;}
        public string phase {get;set;}
        public string message {get;set;}
        public string error {get;set;}
        public string code {get;set;}
        public int? seconds {get;set;}
        public Token token {get;set;}
        public Video video {get;set;}
        public double? fps {get;set;}
        public double? delay {get;set;}
    }

    // Only the child owns a Runtime. Pipe EOF also requests cleanup on parent loss.
    sealed class HostClient {
        readonly Dispatcher dispatcher;
        readonly Process process=new Process();
        public HostClient(Dispatcher dispatcher) {this.dispatcher=dispatcher;}

        public void Start(bool test, Action<Frame> update, Action<string> ended) {
            var info=Checks.Child(test ? "--panel --emulator-test" : "--panel");
            info.RedirectStandardInput=true;
            info.StandardOutputEncoding=info.StandardErrorEncoding=new UTF8Encoding(false);
            process.StartInfo=info;
            process.Start();
            Task.Run(async delegate {
                var errors=process.StandardError.ReadToEndAsync();
                var json=new JavaScriptSerializer();
                string failure=null;
                try {
                    string line;
                    while ((line=await process.StandardOutput.ReadLineAsync())!=null) {
                        var current=json.Deserialize<Frame>(line);
                        if (current==null || current.phase==null) throw new FormatException();
                        await dispatcher.InvokeAsync(new Action(()=>update(current)));
                    }
                } catch(Exception) {
                    failure="主机通信异常，请重新启动";
                    process.StandardInput.Close();
                }
                process.WaitForExit();
                var message=(await errors).Trim();
                if (process.ExitCode!=0) failure=message.Length==0 ? "主机意外退出，请重新检查" : message;
                await dispatcher.InvokeAsync(new Action(delegate {process.Dispose(); ended(failure);}));
            });
        }
        public void Send(string action, Token token=null) {
            try {
                var json=new JavaScriptSerializer();
                process.StandardInput.WriteLine(token==null ?
                    json.Serialize(new {action}) : json.Serialize(new {action,token}));
                process.StandardInput.Flush();
            } catch(System.IO.IOException) { /* reader observes process exit */ }
              catch(InvalidOperationException) { /* already shut down */ }
        }
    }
}
