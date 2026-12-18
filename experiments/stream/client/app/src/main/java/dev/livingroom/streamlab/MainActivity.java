package dev.livingroom.streamlab;

import android.app.Activity;
import android.graphics.Color;
import android.graphics.SurfaceTexture;
import android.media.MediaFormat;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.Process;
import android.util.Log;
import android.view.Display;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.InputDevice;
import android.view.Surface;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.TextureView;
import android.view.View;
import android.view.WindowManager;
import android.widget.FrameLayout;
import android.widget.TextView;
import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.SocketTimeoutException;
import java.net.Socket;
import java.io.DataInputStream;
import java.util.ArrayList;
import java.util.ArrayDeque;
import java.util.Collections;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import org.json.JSONArray;
import org.json.JSONObject;

public final class MainActivity extends Activity implements SurfaceHolder.Callback {
    private static final String TAG="StreamLab";
    private final Handler ui=new Handler(Looper.getMainLooper());
    private TextView status;
    private SurfaceView videoSurface;
    private TextureView textureSurface;
    private Surface textureOutput;
    private long textureUpdates,lastTextureUpdateNs;
    private Receiver receiver;
    private PcmPlayer audio;
    private SessionFormat sessionFormat;
    private final android.view.Choreographer.FrameCallback presentationVsync=new android.view.Choreographer.FrameCallback(){public void doFrame(long frameTime){
        Receiver r=receiver;if(r==null || !r.running)return;
        r.presentationClock.vsync(frameTime,r.appVsyncOffsetNs,System.nanoTime());
        r.vsyncCount++;
        android.view.Choreographer.getInstance().postFrameCallback(this);
    }};
    private InputSender input;
    private ClockSync clockSync;
    private View inputView;
    private float pointerX,pointerY;
    private boolean pointerKnown;
    private long feedbackSequence;
    private final ArrayDeque<long[]> renderProgress=new ArrayDeque<>();
    private final Runnable tick=new Runnable() { public void run() {
        Receiver r=receiver;
        if (r!=null) {
            Display display=getWindowManager().getDefaultDisplay();
            double refresh=display.getMode().getRefreshRate();
            if(refresh!=r.presentationRefreshHz){r.presentationRefreshHz=refresh;r.appVsyncOffsetNs=display.getAppVsyncOffsetNanos();r.presentationClock.setRefreshRate(refresh);}
            long now=System.nanoTime();
            if (videoSurface != null && r.refreshMonitor.retry(now, sessionFormat.fps, refresh,
                    r.vsyncCount, r.decodedOutputs)) {
                r.presentationClock.reset();
                requestCadence(r.surface, true);
            }
            long presented=textureSurface==null?r.rendered:textureUpdates;
            renderProgress.addLast(new long[]{now,presented});
            while(renderProgress.size()>5)renderProgress.removeFirst();
            long[] first=renderProgress.peekFirst();
            Map<String,Double> performance=r.timings.summary(now);
            double callbackFps=now==first[0]?0:(presented-first[1])*1e9/(now-first[0]);
            double fps=performance.get("lastPresentAgeMs")>2000?0:performance.get("renderFps");
            if(textureSurface!=null)fps=now-lastTextureUpdateNs>2000000000L?0:callbackFps;
            List<Double> samples;
            synchronized(r.latencies) {samples=new ArrayList<>(r.latencies);r.latencies.clear();}
            Collections.sort(samples);
            double p50=samples.isEmpty()?0:samples.get(samples.size()/2);
            double p95=samples.isEmpty()?0:samples.get(Math.min(samples.size()-1,(int)(samples.size()*.95)));
            boolean waiting=r.running && (now-r.lastPacketNs>2000000000L || fps<=0);
            String timing=samples.isEmpty()?"—":String.format(Locale.US,"%.1f ms",p50);
            boolean sound=audio!=null && audio.playing && audio.playedFrames>0 && audio.timestampAgeMs<500 && audio.error.isEmpty() && now-audio.lastPacketNs<2000000000L;
            String phase=!r.running?r.message:waiting?"等待画面…":audio!=null && !audio.error.isEmpty()?"声音异常":sound?"正在播放":"等待声音…";
            String text=String.format(Locale.US,"sofaLink · %s\n%s · %.1f fps\n画面 %s · 声音 %s\n客户端呈现 %s\n电脑控制 %s\n方向键/确认/返回 → 电脑\n菜单隐藏统计 · 长按返回结束",
                phase,r.format,fps,waiting?"等待":"正常",sound?"正常":"等待",timing,input==null?"未启用":input.status);
            if(input!=null && input.ready && hasWindowFocus() && inputView!=null && !inputView.hasPointerCapture())inputView.requestPointerCapture();
            if(status.getVisibility()==View.VISIBLE)status.setText(text);
            try {
                JSONObject metrics=new JSONObject();
                metrics.put("sequence",++feedbackSequence);
                metrics.put("statsVisible",status.getVisibility()==View.VISIBLE);
                metrics.put("fps",fps); metrics.put("rendered",presented); metrics.put("receivedFrames",r.received);
                metrics.put("renderer",textureSurface==null?"surface-view":"texture-view");
                metrics.put("videoWidth",r.videoWidth);metrics.put("videoHeight",r.videoHeight);
                if(videoSurface!=null){metrics.put("surfaceWidth",videoSurface.getHolder().getSurfaceFrame().width());metrics.put("surfaceHeight",videoSurface.getHolder().getSurfaceFrame().height());}
                android.view.Display.Mode outputMode=getWindowManager().getDefaultDisplay().getMode();
                metrics.put("displayWidth",outputMode.getPhysicalWidth());metrics.put("displayHeight",outputMode.getPhysicalHeight());metrics.put("displayRefreshHz",outputMode.getRefreshRate());
                metrics.put("codecRendered",r.rendered);
                if(textureSurface!=null){metrics.put("textureUpdates",textureUpdates);metrics.put("textureLastUpdateAgeMs",(now-lastTextureUpdateNs)/1000000.0);}
                metrics.put("submittedFrames",r.submittedFrames);metrics.put("decodedOutputs",r.decodedOutputs);metrics.put("releasedForRender",r.releasedForRender);metrics.put("arrivalTraceDrops",r.arrivalTraceDrops.get());
                metrics.put("receiveToRenderP50Ms",p50); metrics.put("receiveToRenderP95Ms",p95);
                metrics.put("lostPackets",r.assembler.lost); metrics.put("damagedFrames",r.assembler.damagedFrames);
                metrics.put("decoderMode",r.decoderMode);
                metrics.put("transport",r.transport);
                metrics.put("fecPackets",r.fec.packets);
                metrics.put("fecRepaired",r.fec.repaired);
                metrics.put("fecLostFrames",r.fec.lost);
                metrics.put("fecMalformed",r.fec.malformed);
                metrics.put("decoderResets",r.decoderResets);
                metrics.put("deadlineSkips",r.queue.skips);
                metrics.put("queueDrops",r.queue.drops); metrics.put("malformed",r.assembler.malformed);
                metrics.put("videoMime",sessionFormat.mime);metrics.put("decoder",r.decoderName); metrics.put("format",r.format); metrics.put("status",r.message);
                metrics.put("videoColorStandard",r.colorStandard);metrics.put("videoColorRange",r.colorRange);metrics.put("videoColorTransfer",r.colorTransfer);
                metrics.put("receiveToDecodeP50Ms",r.decodeP50());
                metrics.put("sessionId",getIntent().getStringExtra("sessionId")==null?"experiment":getIntent().getStringExtra("sessionId"));
                if(r.queue.needsKeyframe(now) || r.assembler.needsKeyframe())r.requestKeyframe(metrics.getString("sessionId"),now);
                metrics.put("keyframeRequests",r.keyframeRequests);
                metrics.put("videoHealthy",r.running && !waiting && fps>0);
                metrics.put("audioEnabled",audio!=null);metrics.put("audioHealthy",sound);
                metrics.put("audioTimestampAgeMs",audio!=null?audio.timestampAgeMs:0);
                metrics.put("videoAudioWaitMs",r.audioWaitMs);
                metrics.put("audioVideoSyncEnabled",getIntent().getBooleanExtra("syncVideo",true));
                metrics.put("presentationMode",r.presentationMode);
                metrics.put("audioSelection",getIntent().getStringExtra("audioBackend"));
                metrics.put("vsyncCount",r.vsyncCount);
                metrics.put("refreshRetries",r.refreshMonitor.retries);
                if (r.coordinated) {
                    metrics.put("phaseBridgeLimit", 3);
                    metrics.put("audioPhase", r.audioPhase);
                }
                if (clockSync != null && "interactive".equals(r.presentationMode)) {
                    PresentationClock.Feedback sample = r.presentationClock.feedback(System::nanoTime);
                    long[] estimate = clockSync.estimate.best(sample.observedNs());
                    if (sample.requestOriginNs() > 0 && estimate != null) {
                        metrics.put("requestOriginHostNs", sample.requestOriginNs() + estimate[1]);
                        metrics.put("phaseUncertaintyNs", estimate[2]);
                        if (r.audioPhase && sample.audioOriginNs() != 0)
                            metrics.put("audioOriginHostNs", sample.audioOriginNs() + estimate[1]);
                    }
                }
                metrics.put("appRefreshHz",display.getRefreshRate());
                if(audio!=null){metrics.put("audioNetworkDrops",audio.networkDrops);metrics.put("audioClockMediaNs",audio.clockMediaNs);metrics.put("audioClockLocalNs",audio.clockLocalNs);metrics.put("audioLastMediaNs",audio.lastMediaNs);metrics.put("videoMediaNs",audio.videoMediaNs);metrics.put("observedClientNs",now);}
                if(audio!=null) {
                    metrics.put("audioCodec",audio.audioCodec);
                    metrics.put("audioBackend",audio.backend);metrics.put("audioOutputMode",audio.outputMode);
                    metrics.put("audioOutputDeviceId",audio.outputDeviceId);metrics.put("audioOutputSharingMode",audio.outputSharingMode);
                    metrics.put("audioPlayedFrames",audio.playedFrames);metrics.put("audioReceivedFrames",audio.receivedFrames);
                    metrics.put("audioRatePpm",audio.ratePpm);
                    if (r.coordinated) {
                        metrics.put("audioPrerollDrops", audio.prerollDrops);
                        metrics.put("audioDiscardedFrames", audio.discardedFrames);
                        metrics.put("audioArmTimeNs", audio.armTimeNs);
                        metrics.put("audioMaxTrackWriteNs", audio.maxTrackWriteNs);
                        metrics.put("audioPeakRatePpm", audio.peakRatePpm);
                        metrics.put("audioRateChanges", audio.rateChanges);
                        metrics.put("audioMaxWriteGapNs", audio.maxWriteGapNs);
                        if (audio.underruns > 0) {
                            metrics.put("audioFirstXrunAfterNs", audio.firstXrunAfterNs);
                            metrics.put("audioFirstXrunGapNs", audio.firstXrunGapNs);
                            metrics.put("audioFirstXrunSinceDropNs", audio.firstXrunSinceDropNs);
                            metrics.put("audioFirstXrunReserveMs", audio.firstXrunReserveMs);
                            metrics.put("audioFirstXrunRatePpm", audio.firstXrunRatePpm);
                        }
                    }
                    metrics.put("audioStartThresholdFrames", audio.startThresholdFrames);
                    if (audio.governor != null) metrics.put("playoutRevision", r.coordinated ? 13 : "interactive".equals(r.presentationMode) ? 5 : 2);
                    if (audio.governor != null || "AAudio".equals(audio.backend))
                        metrics.put("audioTargetReserveMs", audio.targetReserveMs);
                    if ("AAudio".equals(audio.backend)) {
                        metrics.put("audioRingMs",audio.ringMs);
                        metrics.put("audioDeviceQueueMs",audio.deviceQueueMs);
                        metrics.put("audioTimestampGapMs",audio.timestampGapMs);
                    }
                    metrics.put("audioBufferedMs",audio.bufferedMs);metrics.put("audioRms",audio.rms);
                    metrics.put("audioUnderruns",audio.underruns);metrics.put("audioResets",audio.resets);metrics.put("audioError",audio.error);
                    metrics.put("audioSourceUnderruns",audio.sourceUnderruns);metrics.put("audioSilenceFrames",audio.silenceFrames);
                    metrics.put("audioClockDrops",audio.clockDrops);metrics.put("audioQueueLimitFrames",audio.queueLimitFrames);
                    metrics.put("audioOutputBufferFrames",audio.outputBufferFrames);metrics.put("audioOutputBurstFrames",audio.outputBurstFrames);metrics.put("audioOutputCapacityFrames",audio.outputCapacityFrames);
                }
                metrics.put("videoLateDrops",r.lateDrops);
                metrics.put("videoSyncScheduledFrames",r.syncScheduled);metrics.put("videoSyncClockMisses",r.syncClockMisses);
                metrics.put("scope","first RTP packet to MediaCodec Surface presentation timestamp; excludes host, preceding network, HDMI and TV processing");
                JSONObject perf=new JSONObject(performance);
                if(audio!=null){perf.put("audioOutputLowLatency",audio.backend.equals("AAudio")?audio.outputMode==12:audio.outputMode==1);perf.put("audioOutputBufferMs",audio.outputBufferMs());}
                metrics.put("performance",perf);
                metrics.put("callbackFps",callbackFps);
                metrics.put("lastPresentAgeMs",performance.get("lastPresentAgeMs"));
                metrics.put("telemetryPacketDrops",r.telemetryPacketDrops.get());
                metrics.put("traceDrops",r.traceDrops.get());
                String line=metrics.toString(); Log.i(TAG,"METRICS "+line);
                if (r.host!=null && r.telemetry!=null && !r.telemetry.isClosed()) {
                    byte[] payload=line.getBytes("UTF-8");
                    r.sendTelemetry(payload);
                    if(getIntent().getBooleanExtra("diagnostics",false)) {
                        for(int batch=0;batch<16;batch++) {
                            JSONArray rows=new JSONArray();for(int i=0;i<4;i++){FrameTiming f=r.traces.poll();if(f==null)break;rows.put(new JSONArray(f.row()));}
                            JSONArray arrivals=new JSONArray();for(int i=0;i<8;i++){long[] arrival=r.arrivalTraces.poll();if(arrival==null)break;arrivals.put(new JSONArray(arrival));}
                            JSONArray outputs=new JSONArray();for(int i=0;i<8;i++){long[] output=r.outputTraces.poll();if(output==null)break;outputs.put(new JSONArray(output));}
                            if(rows.length()==0 && arrivals.length()==0 && outputs.length()==0)break;
                            JSONObject trace=new JSONObject();trace.put("type","client_frames");trace.put("sessionId",metrics.getString("sessionId"));trace.put("rows",rows);trace.put("arrivals",arrivals);trace.put("outputs",outputs);
                            long[] sync=clockSync==null?null:clockSync.estimate.best(now);
                            if(sync!=null){trace.put("clockSampleClientNs",sync[0]);trace.put("hostMinusClientNs",sync[1]);trace.put("clockUncertaintyNs",sync[2]);}
                            r.sendTelemetry(trace.toString().getBytes("UTF-8"));
                        }
                    }
                }
            } catch (Exception e) { Log.w(TAG,"telemetry",e); }
        }
        ui.postDelayed(this,250);
    }};

    public void onCreate(Bundle saved) {
        super.onCreate(saved);
        if (getIntent().getBooleanExtra("managed", false) && !HostControl.get(this).attach(this)) {
            finish();
            return;
        }
        sessionFormat=new SessionFormat(getIntent());
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        getWindow().getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_FULLSCREEN|View.SYSTEM_UI_FLAG_HIDE_NAVIGATION|View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY);
        Display.Mode currentMode=getWindowManager().getDefaultDisplay().getMode();
        // Even same-resolution refresh changes may renegotiate HDMI/audio.
        // Preflight validates output capacity; starting a session never forces a mode.
        Log.i(TAG,"DISPLAY_PRESERVED width="+currentMode.getPhysicalWidth()+" height="+currentMode.getPhysicalHeight()+" refreshHz="+currentMode.getRefreshRate());
        if(getIntent().getBooleanExtra("colorChart",false)) {
            setContentView(new ColorChartView(this));
            Log.i(TAG,"LOCAL_RGB_CONTROL no codec, network, audio, or periodic redraw");
            return;
        }
        FrameLayout root=new FrameLayout(this);
        root.setBackgroundColor(Color.BLACK);
        if(getIntent().getBooleanExtra("textureVideo",false)) {
            textureSurface=new TextureView(this);
            root.addView(textureSurface,new FrameLayout.LayoutParams(-1,-1));
            textureSurface.setSurfaceTextureListener(new TextureView.SurfaceTextureListener() {
                public void onSurfaceTextureAvailable(SurfaceTexture texture,int width,int height) {
                    texture.setDefaultBufferSize(sessionFormat.width,sessionFormat.height);
                    textureOutput=new Surface(texture);startReceiver(textureOutput);
                }
                public void onSurfaceTextureSizeChanged(SurfaceTexture texture,int width,int height) {}
                public void onSurfaceTextureUpdated(SurfaceTexture texture) {textureUpdates++;lastTextureUpdateNs=System.nanoTime();}
                public boolean onSurfaceTextureDestroyed(SurfaceTexture texture) {
                    stopReceiver();if(textureOutput!=null){textureOutput.release();textureOutput=null;}return true;
                }
            });
        } else {
            SurfaceView surface=new SurfaceView(this);videoSurface=surface;
            // Preserve negotiated video pixels even when the TV UI is rendered at 1080p.
            surface.getHolder().setFixedSize(sessionFormat.width,sessionFormat.height);
            root.addView(surface,new FrameLayout.LayoutParams(-1,-1));
            surface.getHolder().addCallback(this);
        }
        status=new TextView(this); status.setTextColor(Color.WHITE); status.setTextSize(17);
        if(getIntent().getBooleanExtra("managed",false) || getIntent().getBooleanExtra("hideStats",false))status.setVisibility(View.GONE);
        status.setBackgroundColor(0xB0000000); status.setPadding(24,16,24,16);
        status.setText(getString(R.string.waiting_for_video, sessionFormat.label()));
        FrameLayout.LayoutParams overlay=new FrameLayout.LayoutParams(-2,-2,Gravity.TOP|Gravity.START);
        overlay.setMargins(32,32,0,0); root.addView(status,overlay);
        setContentView(root);
        inputView=root;root.setFocusableInTouchMode(true);root.requestFocus();
        root.setOnCapturedPointerListener((view,event)-> {
            if(input==null)return false;
            input.mouse(Math.round(event.getX()),Math.round(event.getY()),event.getButtonState(),Math.round(event.getAxisValue(MotionEvent.AXIS_VSCROLL)*120));
            return true;
        });
    }
    public void surfaceCreated(SurfaceHolder holder) {
        startReceiver(holder.getSurface());
    }
    // Request the negotiated stream cadence only on this playback surface.
    // A missed vote must never interrupt playback or change a global display setting.
    private void requestCadence(Surface surface, boolean retry) {
        if (videoSurface == null || sessionFormat.fps != 60 || !surface.isValid()) return;
        try {
            if (retry) {
                surface.setFrameRate(0, Surface.FRAME_RATE_COMPATIBILITY_DEFAULT);
                WindowManager.LayoutParams params = getWindow().getAttributes();
                params.preferredRefreshRate = sessionFormat.fps;
                getWindow().setAttributes(params);
            }
            surface.setFrameRate(sessionFormat.fps, Surface.FRAME_RATE_COMPATIBILITY_DEFAULT);
        } catch (IllegalArgumentException | IllegalStateException unsupported) {
            Log.w(TAG, "Cannot request playback frame rate", unsupported);
        }
    }

    private void startReceiver(Surface surface) {
        if(receiver!=null)return;
        requestCadence(surface, false);
        textureUpdates=0;lastTextureUpdateNs=0;
        receiver=new Receiver(surface,getIntent().getIntExtra("port",5004),getIntent().getStringExtra("host"),getIntent().getStringExtra("transport"));
        if (getIntent().getBooleanExtra("audio", true)) {
            String selection = getIntent().getStringExtra("audioBackend");
            TrackPolicy policy = TrackPolicy.select(selection);
            if ((policy == TrackPolicy.COUPLED && !"pace".equals(receiver.presentationMode))
                    || (policy == TrackPolicy.INTERACTIVE && !"interactive".equals(receiver.presentationMode))
                    || (!receiver.sync && (policy == TrackPolicy.INTERACTIVE || policy == TrackPolicy.COUPLED)))
                selection = null;
            audio = new PcmPlayer(getIntent().getStringExtra("host"), selection, this,
                    sessionFormat.sampleRate, sessionFormat.requireLowLatencyAudio,
                    getIntent().getBooleanExtra("allowOpus",false), receiver.coordinated);
            audio.start(receiver::awaitDecoder);
        }
        int inputPort=getIntent().getIntExtra("inputPort",0);
        if(inputPort>0 && getIntent().getStringExtra("inputKey")!=null)input=new InputSender(getIntent().getStringExtra("host"),inputPort,getIntent().getStringExtra("sessionId"),getIntent().getStringExtra("inputKey"));
        if(getIntent().getBooleanExtra("diagnostics",false))clockSync=new ClockSync(getIntent().getStringExtra("host"),getIntent().getStringExtra("sessionId"));
        receiver.start();
        if (getIntent().getBooleanExtra("managed", false)) HostControl.get(this).running(this, true);
        android.view.Choreographer.getInstance().postFrameCallback(presentationVsync); renderProgress.clear(); ui.post(tick);
    }
    public void surfaceChanged(SurfaceHolder h,int format,int width,int height) {Log.i(TAG,"VIDEO_SURFACE width="+width+" height="+height);}
    public void surfaceDestroyed(SurfaceHolder h) { stopReceiver(); }
    public void onStop() {
        if (getIntent().getBooleanExtra("managed", false)) HostControl.get(this).stop(this);
        android.view.Choreographer.getInstance().removeFrameCallback(presentationVsync); stopReceiver(); super.onStop();
    }
    void endManagedStream() {
        stopReceiver();
        finish();
    }
    public void onResume() {
        super.onResume();
        if(receiver==null && videoSurface!=null && videoSurface.getHolder().getSurface().isValid()) surfaceCreated(videoSurface.getHolder());
        if(receiver==null && textureSurface!=null && textureSurface.isAvailable() && textureOutput!=null) startReceiver(textureOutput);
    }
    private void stopReceiver() {
        android.view.Choreographer.getInstance().removeFrameCallback(presentationVsync);
        ui.removeCallbacks(tick);
        if (clockSync != null) { clockSync.close(); clockSync = null; }
        if (input != null) { input.close(); input = null; }
        if (inputView != null) inputView.releasePointerCapture();
        if (receiver != null) { receiver.close(); receiver = null; }
        if (audio != null) { audio.close(); audio = null; }
        if (getIntent().getBooleanExtra("managed", false)) HostControl.get(this).running(this, false);
    }
    public boolean onKeyDown(int code,KeyEvent event) {
        if(getIntent().getBooleanExtra("managed",false)){
            if(code==KeyEvent.KEYCODE_BACK && event.getRepeatCount()>0){HostControl.get(this).stop(this);return true;}
            if(code==KeyEvent.KEYCODE_MENU && event.getRepeatCount()==0){
                HostControl.get(this).menu(this);
                return true;
            }
        }
        if(code==KeyEvent.KEYCODE_BACK && input!=null && event.getRepeatCount()>0){input.release();finish();return true;}
        if(code==KeyEvent.KEYCODE_MENU) {
            if(status!=null && event.getRepeatCount()==0)status.setVisibility(status.getVisibility()==View.VISIBLE?View.GONE:View.VISIBLE); return true;
        }
        if(input!=null && input.key(event,true))return true;
        return super.onKeyDown(code,event);
    }
    public boolean onKeyUp(int code,KeyEvent event) {
        if(code==KeyEvent.KEYCODE_MENU)return true;
        if(input!=null && input.key(event,false))return true;
        return super.onKeyUp(code,event);
    }
    public void onWindowFocusChanged(boolean focus) {
        super.onWindowFocusChanged(focus);
        if(!focus){if(input!=null)input.release();pointerKnown=false;if(inputView!=null)inputView.releasePointerCapture();}
    }
    public boolean dispatchGenericMotionEvent(MotionEvent event) {
        if(input!=null && (event.getSource()&InputDevice.SOURCE_MOUSE)==InputDevice.SOURCE_MOUSE && (inputView==null || !inputView.hasPointerCapture())) {
            float x=event.getX(),y=event.getY();
            input.mouse(pointerKnown?Math.round(x-pointerX):0,pointerKnown?Math.round(y-pointerY):0,event.getButtonState(),Math.round(event.getAxisValue(MotionEvent.AXIS_VSCROLL)*120));
            pointerX=x;pointerY=y;pointerKnown=true;return true;
        }
        return super.dispatchGenericMotionEvent(event);
    }
    public boolean dispatchTouchEvent(MotionEvent event) {
        if(input!=null && (event.getSource()&InputDevice.SOURCE_MOUSE)==InputDevice.SOURCE_MOUSE && (inputView==null || !inputView.hasPointerCapture())) {
            float x=event.getX(),y=event.getY();int action=event.getActionMasked();
            int buttons=event.getButtonState();if(action==MotionEvent.ACTION_DOWN && buttons==0)buttons=1;if(action==MotionEvent.ACTION_UP || action==MotionEvent.ACTION_CANCEL)buttons=0;
            input.mouse(pointerKnown?Math.round(x-pointerX):0,pointerKnown?Math.round(y-pointerY):0,buttons,0);
            pointerX=x;pointerY=y;pointerKnown=true;return true;
        }
        return super.dispatchTouchEvent(event);
    }

    private final class Receiver implements VideoDecoder.Events {
        volatile int videoWidth,videoHeight;
        final Surface surface; final int port; final String expectedHost,transport;
        final CountDownLatch decoderReady=new CountDownLatch(1);
        final boolean diagnostics = getIntent().getBooleanExtra("diagnostics", false);
        final boolean sync = getIntent().getBooleanExtra("syncVideo", true);
        final String decoderMode = readDecoderMode();
        final VideoQueue queue = new VideoQueue(Math.max(4, Math.min(16, getIntent().getIntExtra("videoQueueFrames", 4))),
                sessionFormat.fps, !"poll".equals(decoderMode), this::trace);
        final VideoDecoder decoder = new VideoDecoder(queue, !"poll".equals(decoderMode),
                "adaptive".equals(decoderMode) ? sessionFormat.fps : 0, this);
        final RtpAssembler assembler;
        final byte[] record = new byte[1200];
        final FecReceiver fec = new FecReceiver(this::records, this::videoLoss);
        void videoLoss() {
            assembler.discontinuity();
            previousDamage = assembler.lost + assembler.damagedFrames;
            queue.missingFrame();
            String id = getIntent().getStringExtra("sessionId");
            requestKeyframe(id == null ? "experiment" : id, System.nanoTime());
        }
        void records(byte[] bytes, int size, long first) {
            // SLF1 wraps complete RFC 4571 records. Reject partial or oversized records.
            for (int i=0; i<size;) {
                if (size-i<2) { videoLoss(); return; }
                int n=((bytes[i]&255)<<8) | (bytes[i+1]&255);
                i+=2;
                if(n<12 || n>record.length || n>size-i) { videoLoss(); return; }
                System.arraycopy(bytes,i,record,0,n);
                assembler.accept(record,n,first);
                i+=n;
            }
        }

        String readDecoderMode() {
            String mode = getIntent().getStringExtra("decoderMode");
            if ("adaptive".equals(mode) && diagnostics
                    && "emulator".equals(getIntent().getStringExtra("deviceMode"))) return mode;
            if ("poll".equals(mode) || "deadline".equals(mode)) return mode;
            return "async";
        }

        final FrameTiming.Window timings=new FrameTiming.Window();
        final PresentationClock presentationClock=new PresentationClock(getWindowManager().getDefaultDisplay().getMode().getRefreshRate());
        volatile double presentationRefreshHz=getWindowManager().getDefaultDisplay().getMode().getRefreshRate();
        volatile long appVsyncOffsetNs=getWindowManager().getDefaultDisplay().getAppVsyncOffsetNanos();
        final RefreshMonitor refreshMonitor = new RefreshMonitor();
        long vsyncCount;
        final String presentationMode=readPresentationMode();
        final boolean coordinated = "interactive".equals(presentationMode)
                && getIntent().getBooleanExtra("diagnostics", false)
                && getIntent().getBooleanExtra("phaseLock", false);
        final boolean audioPhase = coordinated && getIntent().getBooleanExtra("audioPhase", false);
        final boolean alignPresentation="vsync".equals(presentationMode) || "phase".equals(presentationMode);
        String readPresentationMode() {
            String mode=getIntent().getStringExtra("presentationMode");
            if ("interactive".equals(mode) && "emulator".equals(getIntent().getStringExtra("deviceMode"))
                    && TrackPolicy.select(getIntent().getStringExtra("audioBackend")) == TrackPolicy.INTERACTIVE
                    && sessionFormat.fps == 60 && sync && sessionFormat.sampleRate == 48000) return mode;
            if ("timed".equals(mode)) return mode;
            if ("pace".equals(mode) && getIntent().getBooleanExtra("diagnostics",false)
                    && "emulator".equals(getIntent().getStringExtra("deviceMode"))) return mode;
            if ("phase".equals(mode) && getIntent().getBooleanExtra("diagnostics",false)) return mode;
            if (getIntent().getBooleanExtra("diagnostics",false)
                    && "emulator".equals(getIntent().getStringExtra("deviceMode"))
                    && !getIntent().getBooleanExtra("syncVideo",true)
                    && ("now".equals(mode) || "decode".equals(mode))) return mode;
            return "vsync";
        }
        final ArrayBlockingQueue<FrameTiming> traces=new ArrayBlockingQueue<>(240);
        final ArrayBlockingQueue<long[]> arrivalTraces=new ArrayBlockingQueue<>(240);
        final ArrayBlockingQueue<long[]> outputTraces=new ArrayBlockingQueue<>(240);
        final java.util.concurrent.atomic.AtomicLong arrivalTraceDrops=new java.util.concurrent.atomic.AtomicLong();
        final java.util.concurrent.atomic.AtomicLong traceDrops=new java.util.concurrent.atomic.AtomicLong();
        @Override public void trace(FrameTiming f,int outcome) {
            f.outcome=outcome;
            if(outcome==0)timings.add(f);
            if(getIntent().getBooleanExtra("diagnostics",false) && !traces.offer(f))traceDrops.incrementAndGet();
        }
        volatile double audioWaitMs;
        long lastReleaseNs;
        final List<Double> latencies=Collections.synchronizedList(new ArrayList<>());
        final List<Double> decodeTimes=Collections.synchronizedList(new ArrayList<>());
        double decodeP50() { synchronized(decodeTimes) {
            if(decodeTimes.isEmpty())return 0;
            Collections.sort(decodeTimes);double value=decodeTimes.get(decodeTimes.size()/2);decodeTimes.clear();return value;
        } }
        volatile boolean running=true;
        long previousDamage;
        long lastKeyframeRequestNs;
        final boolean probeRefresh = diagnostics && sessionFormat.hevc
                && "emulator".equals(getIntent().getStringExtra("deviceMode"))
                && getIntent().getBooleanExtra("probeRefresh", false);
        int probesSent;
        volatile long keyframeRequests;
        volatile long rendered,received,decoderResets,lateDrops,submittedFrames,decodedOutputs,releasedForRender;
        volatile long syncScheduled,syncClockMisses;
        volatile long lastPacketNs;
        volatile String message="等待视频…",format=sessionFormat.label(),decoderName="";
        volatile int colorStandard=-1,colorRange=-1,colorTransfer=-1;
        volatile InetAddress host;
        DatagramSocket socket,telemetry; Thread network;
        Socket tcp;
        final java.util.concurrent.atomic.AtomicLong telemetryPacketDrops=new java.util.concurrent.atomic.AtomicLong();
        final ExecutorService feedbackWorker=new java.util.concurrent.ThreadPoolExecutor(1,1,0,TimeUnit.MILLISECONDS,new ArrayBlockingQueue<Runnable>(64),(task,worker)->{telemetryPacketDrops.incrementAndGet();});
        synchronized boolean requestKeyframe(String session,long now) {
            if(!running || host==null || telemetry==null || (assembler.packets==0 && fec.lost==0) || now-lastKeyframeRequestNs<("udp-fec".equals(transport)?150000000L:500000000L))return false;
            try {
                JSONObject request=new JSONObject();request.put("type","keyframe_request");request.put("sessionId",session);
                // Device monotonic microseconds survive Activity restarts within a host session.
                request.put("sequence",now/1000);keyframeRequests++;lastKeyframeRequestNs=now;
                sendTelemetry(request.toString().getBytes("UTF-8"));
                return true;
            } catch (Exception e) {
                Log.w(TAG, "keyframe request", e);
                return false;
            }
        }
        void sendTelemetry(byte[] payload) {
            if(!running)return;
            feedbackWorker.execute(()-> {try {
                if(telemetry!=null && !telemetry.isClosed() && host!=null)
                    for(byte[] packet:TelemetryPackets.encode(payload))
                        telemetry.send(new DatagramPacket(packet,packet.length,host,5005));
            }catch(Exception e){if(running)Log.w(TAG,"telemetry",e);}});
        }
        Receiver(Surface surface,int port,String expectedHost,String transport) {
            this.surface=surface;this.port=port;this.expectedHost=expectedHost;this.transport=transport==null?"tcp":transport;
            assembler=new RtpAssembler((data,timestamp,first,idr)-> {
                received++;
                timings.arrival(first);
                if (assemblerLossChanged()) queue.loss();
                FrameTiming frame = new FrameTiming(timestamp, first, System.nanoTime());
                if (diagnostics && !arrivalTraces.offer(new long[]{timestamp, first, frame.assembledNs}))
                    arrivalTraceDrops.incrementAndGet();
                PcmPlayer player = audio;
                long target = sync && player != null && !"poll".equals(decoderMode)
                        ? player.deadlineNs(timestamp) : 0;
                queue.offer(data, frame, target);
                decoder.wake();
                // The loopback benchmark starts its RTP timeline at zero.
                boolean probe = probeRefresh && probesSent < 6 && timestamp >= 558_000L + probesSent * 108_000L;
                if (probe || (!"poll".equals(decoderMode) && queue.needsKeyframe(frame.assembledNs))) {
                    String session = getIntent().getStringExtra("sessionId");
                    boolean sent = requestKeyframe(session == null ? "experiment" : session, frame.assembledNs);
                    if (probe && sent) probesSent++;
                }
            },sessionFormat.hevc);
        }

        boolean assemblerLossChanged() {
            long damage = assembler.lost + assembler.damagedFrames;
            if (damage == previousDamage) return false;
            previousDamage = damage;
            return true;
        }

        void start() {
            network = new Thread(this::receive, "rtp-receive");
            decoder.start(sessionFormat, surface, getIntent().getStringExtra("decoder"),
                    getIntent().getStringExtra("deviceMode"));
            network.start();
        }
        boolean awaitDecoder() throws InterruptedException {
            if (!decoderReady.await(3, TimeUnit.SECONDS))
                throw new IllegalStateException("Decoder startup timeout");
            return running;
        }
        void receive() {
            Process.setThreadPriority(Process.THREAD_PRIORITY_DISPLAY);
            try {
                if (!awaitDecoder()) return;
            }catch(Exception e){if(running)fail("解码器未就绪",e);return;}
            if(transport.equals("tcp")) {receiveTcp();return;}
            try {
                InetAddress allowed=expectedHost==null?null:InetAddress.getByName(expectedHost);
                socket=new DatagramSocket(null);socket.setReuseAddress(true);socket.setReceiveBufferSize(2*1024*1024);
                boolean protectedUdp = "udp-fec".equals(transport);
                socket.bind(new InetSocketAddress(protectedUdp ? 0 : port));
                socket.setSoTimeout(3);
                String session = getIntent().getStringExtra("sessionId");
                byte[] hello = ("SLH1"+(session == null ? "experiment" : session)).getBytes("UTF-8");
                long subscribeAt = 0;
                if (protectedUdp) {
                    if (allowed == null) throw new IllegalArgumentException("UDP host required");
                    socket.connect(allowed, port);
                    host=allowed;
                }
                telemetry=new DatagramSocket();
                if (protectedUdp) {
                    try (DatagramBatch batch = new DatagramBatch(socket)) {
                        while (running) {
                            if (System.nanoTime() >= subscribeAt) {
                                socket.send(new DatagramPacket(hello,hello.length,allowed,port));
                                subscribeAt=System.nanoTime()+750_000_000L;
                            }
                            long arrival=batch.drain(fec);
                            if (arrival!=0) lastPacketNs=arrival;
                        }
                    }
                    return;
                }
                byte[] buffer=new byte[65536];DatagramPacket packet=new DatagramPacket(buffer,buffer.length);
                Log.i(TAG,"LISTENING UDP "+port+" allowed="+expectedHost);
                while(running) {
                    try {
                        packet.setLength(buffer.length);socket.receive(packet);
                        if(allowed!=null && !packet.getAddress().equals(allowed)) continue;
                        if(host==null)host=packet.getAddress();
                        if(!packet.getAddress().equals(host))continue;
                        lastPacketNs=System.nanoTime();
                        assembler.accept(buffer,packet.getLength(),lastPacketNs);
                    } catch(SocketTimeoutException ignored) {assembler.expire(System.nanoTime());}
                }
            } catch(Exception e) {if(running)fail("接收失败",e);}
            finally {if(socket!=null)socket.close();if(telemetry!=null)telemetry.close();}
        }
        void receiveTcp() {
            try {
                if(expectedHost==null)throw new IllegalArgumentException("Host IP required for TCP");
                host=InetAddress.getByName(expectedHost);telemetry=new DatagramSocket();
                while(running) {
                    try {
                        tcp=new Socket();tcp.setTcpNoDelay(true);tcp.setReceiveBufferSize(256*1024);
                        tcp.connect(new InetSocketAddress(host,port),1000);break;
                    } catch(Exception e) {
                        try{tcp.close();}catch(Exception ignored){}
                        if(!running)return;Thread.sleep(250);
                    }
                }
                Log.i(TAG,"CONNECTED TCP "+expectedHost+":"+port);
                // A length and payload per RTP packet otherwise require thousands of
                // tiny socket reads per second. Read ahead only what is available.
                DataInputStream input=new DataInputStream(new java.io.BufferedInputStream(tcp.getInputStream(),64*1024));
                byte[] buffer=new byte[65536];
                while(running) {
                    int length=input.readUnsignedShort();
                    if(length<12)throw new IllegalArgumentException("Invalid RTP stream packet length");
                    input.readFully(buffer,0,length);lastPacketNs=System.nanoTime();assembler.accept(buffer,length,lastPacketNs);
                }
            } catch(Exception e) {if(running)fail("连接已结束",e);}
            finally {try{if(tcp!=null)tcp.close();}catch(Exception ignored){}if(telemetry!=null)telemetry.close();}
        }
        @Override public void ready(String name) {
            decoderName = name;
            message = "接收中 · " + name;
            decoderReady.countDown();
        }

        @Override public void failed(Exception error) { fail("解码失败", error); }
        @Override public void submitted() { submittedFrames++; }
        @Override public void reset() {
            decoderResets++;
            lastReleaseNs = 0;
            presentationClock.reset();
        }

        @Override public void presented(FrameTiming frame) {
            latencies.add((frame.presentedNs - frame.receivedNs) / 1e6);
            rendered++;
            if ("vsync".equals(presentationMode) && frame.surfaceRequestNs > 0)
                presentationClock.rendered(frame.surfaceRequestNs, frame.presentedNs, frame.callbackNs);
            trace(frame, 0);
        }

        @Override public boolean schedule(FrameTiming frame) {
            decodedOutputs++;
            decodeTimes.add((frame.decodedNs - frame.receivedNs) / 1e6);
            PcmPlayer player = audio;
            frame.audioBufferMs = player == null ? 0 : player.bufferedMs;
            long target = sync && player != null ? player.videoTargetNs(frame.rtp) : 0;
            long now = System.nanoTime();
            audioWaitMs = target == 0 ? 0 : (target - now) / 1e6;
            boolean release = !"decode".equals(presentationMode) && !(("async".equals(decoderMode) || "adaptive".equals(decoderMode))
                    ? queue.skipOutput(now,target,lastReleaseNs) : queue.tooLate(now,target));
            if (release) lastReleaseNs = now;
            if (!release) {
                frame.targetNs = target;
                trace(frame, target > 0 ? 3 : 6);
                if (target > 0) lateDrops++;
            } else if ("now".equals(presentationMode)) {
                frame.surfaceRequestNs = now;
            } else if (target > 0 && target < now + 500_000_000L) {
                frame.targetNs = target;
                if (audioPhase)
                    frame.surfaceRequestNs = presentationClock.coordinatedRequest(target, now, frame.rtp);
                else if (coordinated)
                    frame.surfaceRequestNs = presentationClock.coordinatedRequest(target, now);
                else if ("interactive".equals(presentationMode))
                    frame.surfaceRequestNs = presentationClock.interactiveRequest(target, now);
                else if (player != null && player.governor != null)
                    frame.surfaceRequestNs = presentationClock.coupledRequest(target, now);
                else if ("pace".equals(presentationMode))
                    frame.surfaceRequestNs = presentationClock.pacedRequest(target, now);
                else
                    frame.surfaceRequestNs = presentationClock.request(target, now, alignPresentation);
                syncScheduled++;
            } else {
                if (sync) syncClockMisses++;
                frame.targetNs = now;
            }
            if (player != null && player.governor != null)
                player.governor.video(now, frame.surfaceRequestNs, target);
            return release;
        }

        @Override public void released(FrameTiming frame, boolean release) {
            if (release) releasedForRender++;
            if (diagnostics && !outputTraces.offer(new long[]{frame.rtp, frame.submittedNs, frame.decodedNs,
                    frame.targetNs, System.nanoTime(), release ? 1 : 0, frame.surfaceRequestNs,
                    frame.assembledNs, frame.inputReadyNs, frame.noInputNs, frame.noCreditNs, frame.submitCallNs,
                    frame.queueDepth, frame.inFlightDepth, frame.reusedHeaders ? 1 : 0}))
                traceDrops.incrementAndGet();
        }

        @Override public void formatChanged(MediaFormat actual) {
            colorStandard=actual.containsKey(MediaFormat.KEY_COLOR_STANDARD)?actual.getInteger(MediaFormat.KEY_COLOR_STANDARD):-1;
            colorRange=actual.containsKey(MediaFormat.KEY_COLOR_RANGE)?actual.getInteger(MediaFormat.KEY_COLOR_RANGE):-1;
            colorTransfer=actual.containsKey(MediaFormat.KEY_COLOR_TRANSFER)?actual.getInteger(MediaFormat.KEY_COLOR_TRANSFER):-1;
            videoWidth=actual.containsKey("crop-right") && actual.containsKey("crop-left")?actual.getInteger("crop-right")-actual.getInteger("crop-left")+1:actual.getInteger(MediaFormat.KEY_WIDTH);
            videoHeight=actual.containsKey("crop-bottom") && actual.containsKey("crop-top")?actual.getInteger("crop-bottom")-actual.getInteger("crop-top")+1:actual.getInteger(MediaFormat.KEY_HEIGHT);
            format=videoWidth+"×"+videoHeight+(sessionFormat.hevc?" · HEVC":" · H.264");
            Log.i(TAG,"OUTPUT_FORMAT "+actual);
        }
        void fail(String label,Exception e) {
            message=label+": "+e.getMessage();Log.e(TAG,label,e);running=false;decoderReady.countDown();decoder.stop();if(socket!=null)socket.close();
            try{if(tcp!=null)tcp.close();}catch(Exception ignored){}
        }
        void close() {
            running=false;decoderReady.countDown();decoder.stop();if(socket!=null)socket.close();
            try{if(tcp!=null)tcp.close();}catch(Exception ignored){}
            feedbackWorker.shutdownNow();
            try{if(network!=null)network.join(1000);decoder.awaitStop();}catch(InterruptedException e){Thread.currentThread().interrupt();}
        }
    }
}
