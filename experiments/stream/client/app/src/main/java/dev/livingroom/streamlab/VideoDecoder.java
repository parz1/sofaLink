package dev.livingroom.streamlab;

import android.media.MediaCodec;
import android.media.MediaFormat;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.Looper;
import android.os.Process;
import android.util.Log;
import android.view.Surface;
import java.nio.ByteBuffer;
import java.util.ArrayDeque;
import java.util.Map;
import java.util.concurrent.ConcurrentSkipListMap;
import java.util.concurrent.atomic.AtomicBoolean;

/** Owns all MediaCodec calls on one looper. Polling exists for matched control runs. */
final class VideoDecoder extends MediaCodec.Callback {
    interface Events {
        void ready(String name);
        void failed(Exception error);
        void formatChanged(MediaFormat format);
        void reset();
        void submitted();
        boolean schedule(FrameTiming frame);
        void released(FrameTiming frame, boolean render);
        void presented(FrameTiming frame);
        void trace(FrameTiming frame, int outcome);
    }

    private final Events events;
    private final VideoQueue queue;
    private final boolean async;
    private final HandlerThread thread = new HandlerThread("video-codec", Process.THREAD_PRIORITY_DISPLAY);
    private final AtomicBoolean posted = new AtomicBoolean();
    private final ArrayDeque<Integer> inputs = new ArrayDeque<>();
    private final ConcurrentSkipListMap<Long,FrameTiming> pending = new ConcurrentSkipListMap<>();
    private Handler handler;
    private MediaCodec codec;
    private final DecodeWindow window;
    private final RtpAssembler.HevcConfig hevcConfig;
    private long retryAt;
    private final Runnable retry = () -> { retryAt = 0; drain(); };
    private long lastPts;
    private boolean flushing;
    private volatile boolean closed;

    VideoDecoder(VideoQueue queue, boolean async, int adaptiveFps, Events events) {
        window = new DecodeWindow(adaptiveFps);
        hevcConfig = adaptiveFps > 0 ? new RtpAssembler.HevcConfig() : null;
        this.events = events;
        this.queue = queue;
        this.async = async;
    }

    void start(SessionFormat session, Surface surface, String selected, String device) {
        thread.start();
        handler = new Handler(thread.getLooper());
        handler.post(() -> {
            if (closed) return;
            try {
                String name = AndroidDecoderAdapter.select(session, selected);
                MediaFormat format = AndroidDecoderAdapter.format(session, name, device);
                codec = MediaCodec.createByCodecName(name);
                if (async) codec.setCallback(this, handler);
                codec.configure(format, surface, null, 0);
                codec.setOnFrameRenderedListener((mc, pts, nano) -> {
                    FrameTiming frame = pending.remove(pts);
                    if (frame == null || closed) return;
                    frame.presentedNs = nano;
                    frame.callbackNs = System.nanoTime();
                    events.presented(frame);
                }, new Handler(Looper.getMainLooper()));
                codec.start();
                Log.i("StreamLab", "DECODER " + name + " format=" + format + " async=" + async);
                events.ready(name);
                if (!async) pollLoop();
            } catch (Exception e) { fail(e); }
        });
    }

    // Coalesce producer notifications. Input and output callbacks never wait for each other.
    void wake() {
        if (async && !closed && posted.compareAndSet(false, true)) {
            handler.post(() -> {
                posted.set(false);
                drain();
            });
        }
    }

    private void drain() {
        if (closed || flushing) return;
        try {
            if (queue.takeReset()) {
                flushing = true;
                inputs.clear();
                flush();
                // Callbacks queued before flush returned refer to invalid buffer indices.
                // Drain those messages with flushing set before accepting a new generation.
                handler.post(() -> {
                    if (closed) return;
                    try {
                        codec.start();
                        flushing = false;
                        drain();
                    } catch (Exception e) { fail(e); }
                });
                return;
            }
            long now = System.nanoTime();
            long wait = window.retryNs(now);
            VideoQueue.Frame frame = queue.pollReady(now, !inputs.isEmpty(), wait == 0);
            if (frame == null) {
                if (!inputs.isEmpty() && wait > 0 && queue.hasFrames()
                        && (retryAt == 0 || now + wait < retryAt)) {
                    handler.removeCallbacks(retry);
                    retryAt = now + wait;
                    handler.postDelayed(retry, (wait + 999_999) / 1_000_000);
                }
                return;
            }
            submit(inputs.removeFirst(), frame);
            if (queue.hasFrames()) wake();
        } catch (Exception e) { fail(e); }
    }

    @Override public void onInputBufferAvailable(MediaCodec codec, int index) {
        if (closed || flushing) return;
        inputs.addLast(index);
        drain();
    }

    @Override public void onOutputBufferAvailable(MediaCodec codec, int index, MediaCodec.BufferInfo info) {
        if (closed || flushing) return;
        try { output(index, info); drain(); } catch (Exception e) { fail(e); }
    }

    @Override public void onOutputFormatChanged(MediaCodec codec, MediaFormat format) {
        if (closed || flushing) return;
        try { events.formatChanged(format); } catch (Exception e) { fail(e); }
    }

    @Override public void onError(MediaCodec codec, MediaCodec.CodecException error) { fail(error); }

    private void pollLoop() throws InterruptedException {
        MediaCodec.BufferInfo info = new MediaCodec.BufferInfo();
        int input = -1;
        while (!closed) {
            int index = MediaCodec.INFO_TRY_AGAIN_LATER;
            while (!closed && (index = codec.dequeueOutputBuffer(info, 0)) >= 0) output(index, info);
            if (closed) return;
            if (index == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) events.formatChanged(codec.getOutputFormat());
            queue.awaitFrame();
            if (!queue.hasFrames()) continue;
            if (queue.takeReset()) {
                input = -1;
                flush();
            }
            if (input < 0) input = codec.dequeueInputBuffer(1000);
            if (input < 0) continue;
            VideoQueue.Frame frame = queue.poll(System.nanoTime());
            if (frame != null) {
                submit(input, frame);
                input = -1;
            }
        }
    }

    private void flush() {
        handler.removeCallbacks(retry);
        retryAt = 0;
        codec.flush();
        window.clear();
        if (hevcConfig != null) hevcConfig.clear();
        for (Long pts : pending.keySet()) {
            FrameTiming old = pending.remove(pts);
            if (old != null) events.trace(old, 4);
        }
        events.reset();
    }

    private void submit(int index, VideoQueue.Frame frame) {
        FrameTiming timing = frame.timing;
        timing.inputReadyNs = System.nanoTime();
        int size;
        try (RtpAssembler.AccessUnit unit = frame.data) {
            ByteBuffer data = codec.getInputBuffer(index);
            data.clear();
            unit.writeTo(data, hevcConfig);
            size = data.position();
            timing.reusedHeaders = size < unit.size();
        }
        // PTS is an opaque callback key. Never reuse one after a burst or flush.
        lastPts = Math.max(lastPts + 1, timing.receivedNs / 1000);
        timing.submittedNs = System.nanoTime();
        pending.put(lastPts, timing);
        if (async) window.submit(lastPts, timing.submittedNs);
        long callStart = System.nanoTime();
        codec.queueInputBuffer(index, 0, size, lastPts, 0);
        timing.submitCallNs = System.nanoTime() - callStart;
        events.submitted();
        // Retire callbacks skipped by SurfaceFlinger without growing decoder debt.
        if (pending.size() > 48) {
            Map.Entry<Long,FrameTiming> expired = pending.pollFirstEntry();
            if (expired != null) events.trace(expired.getValue(), 5);
        }
    }

    private void output(int index, MediaCodec.BufferInfo info) {
        FrameTiming frame = pending.get(info.presentationTimeUs);
        if (frame == null) {
            codec.releaseOutputBuffer(index, false);
            return;
        }
        frame.decodedNs = System.nanoTime();
        frame.inFlightDepth = async ? window.depth() : pending.size();
        if (async) window.output(info.presentationTimeUs);
        boolean render = events.schedule(frame);
        if (!render) pending.remove(info.presentationTimeUs);
        if (render && frame.surfaceRequestNs > 0) codec.releaseOutputBuffer(index, frame.surfaceRequestNs);
        else codec.releaseOutputBuffer(index, render);
        events.released(frame, render);
    }

    private void fail(Exception error) {
        if (!closed) events.failed(error);
        stop();
    }

    synchronized void stop() {
        if (closed) return;
        closed = true;
        queue.close();
        handler.post(() -> {
            try {
                if (codec != null) codec.release();
            } finally {
                pending.clear();
                thread.quit();
            }
        });
    }

    void awaitStop() throws InterruptedException { thread.join(1000); }
}
