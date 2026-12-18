package dev.livingroom.streamlab;

import android.media.AudioTimestamp;
import android.os.Process;
import android.util.Log;
import java.net.InetSocketAddress;
import java.net.Socket;

/** Stereo PCM at 44.1 or 48 kHz. Actual AAudio/AudioTrack playback timestamps drive video scheduling. */
public final class PcmPlayer implements AutoCloseable {
    volatile boolean running=true, playing=false;
    volatile long playedFrames, receivedFrames, resets, underruns, lastPacketNs;
    volatile double rms, bufferedMs, timestampAgeMs;
    volatile int startThresholdFrames,outputBufferFrames,outputBurstFrames,outputCapacityFrames;
    volatile String error="";
    private long anchorMediaNs=-1, lastTimestampNs;
    private volatile long videoOffset;
    final PlayoutGovernor governor;
    private final AudioClock clock=new AudioClock();
    volatile long sourceUnderruns,silenceFrames,clockDrops;
    volatile long networkDrops, prerollDrops;
    // Keep the first interruption visible even between two 250 ms UI snapshots.
    volatile long maxWriteGapNs, firstXrunAfterNs, firstXrunGapNs, firstXrunSinceDropNs;
    volatile double firstXrunReserveMs;
    volatile int firstXrunRatePpm;
    private long firstWriteNs, previousWriteNs, lastDiscardNs;
    private double writeReserveMs = Double.NaN;
    double outputBufferMs(){return outputBufferFrames*1000.0/sampleRate;}
    volatile long clockMediaNs,clockLocalNs,lastMediaNs,videoMediaNs;
    volatile int queueLimitFrames, ratePpm, peakRatePpm, rateChanges;
    volatile long discardedFrames, armTimeNs, maxTrackWriteNs;
    volatile double targetReserveMs;
    volatile double ringMs,deviceQueueMs,timestampGapMs;
    private final String host;
    private final String outputSelection;
    private final int sampleRate;
    private final boolean requireLowLatency;
    private final android.content.Context context;
    private volatile Socket socket;
    private AudioOutput track;
    volatile String backend="", audioCodec="pcm";
    private final boolean requestOpus, interactive, coordinated;
    volatile int outputMode;
    volatile int outputDeviceId,outputSharingMode;
    private Thread worker;
    public PcmPlayer(String host, String selection, android.content.Context context,
                     int sampleRate, boolean requireLowLatency, boolean opus, boolean coordinated) {
        requestOpus = opus && sampleRate == 48000;
        this.host = host;
        this.outputSelection = selection;
        this.context = context.getApplicationContext();
        this.sampleRate = sampleRate;
        this.requireLowLatency = requireLowLatency;
        TrackPolicy policy = TrackPolicy.select(selection);
        interactive = policy == TrackPolicy.INTERACTIVE;
        this.coordinated = interactive && coordinated;
        governor = policy == TrackPolicy.COUPLED || interactive
                ? new PlayoutGovernor(interactive, coordinated) : null;
    }

    interface StartupGate { boolean await() throws InterruptedException; }

    void start(StartupGate decoder) {
        worker = new Thread(() -> run(decoder), "pcm-playback");
        worker.start();
    }
    public long videoTargetNs(long rtpTimestamp) {
        videoMediaNs=(rtpTimestamp&0xffffffffL)*1000000000L/90000+videoOffset;
        return deadlineNs(rtpTimestamp);
    }
    long deadlineNs(long rtpTimestamp) {
        return playing?clock.target(rtpTimestamp,System.nanoTime()):0;
    }
    // Worker-owned state. Only the published clock and volatile metrics are shared.
    private final AudioTimestamp timestamp = new AudioTimestamp();
    private final long[] stamp = new long[AudioOutput.TIMESTAMP_FIELDS];
    private final AudioClock.Startup startup = new AudioClock.Startup();
    private long written, playedBase, expectedMedia = -1;
    private long sourceBase, silenceBase, dropBase, xrunBase;

    private void openOutput() {
        track = new AudioOutput(outputSelection, context, sampleRate);
        backend = track.backend();
        outputMode = track.mode();
        if (requireLowLatency && !track.lowLatency())
            throw new IllegalStateException("Required low-latency audio mode is unavailable");
        outputBufferFrames = track.bufferFrames();
        startThresholdFrames = track.startThresholdFrames();
        outputBurstFrames = track.burstFrames();
        outputCapacityFrames = track.capacityFrames();
        queueLimitFrames = track.queueLimitFrames();
    }

    private void resetTiming() {
        playing = false;
        clock.reset();
        if (governor != null) governor.reset();
        playedBase = playedFrames;
        written = lastTimestampNs = clockLocalNs = clockMediaNs = 0;
        expectedMedia = anchorMediaNs = -1;
        writeReserveMs = Double.NaN;
        timestampAgeMs = 1_000_000;
        ringMs = deviceQueueMs = timestampGapMs = bufferedMs = 0;
        // A native flush recreates the ring, but keeps the stream's xrun count.
        sourceBase = sourceUnderruns;
        silenceBase = silenceFrames;
        dropBase = clockDrops;
        resets++;
    }

    private void writePacket(byte[] pcm, int length, long media) throws InterruptedException {
        if (AudioClock.requiresFlush(expectedMedia, media, track.mapsGaps())) {
            track.pause();
            track.flush();
            resetTiming();
        }
        if (anchorMediaNs < 0) anchorMediaNs = media;
        int frames = length / 4;
        expectedMedia = media + frames * 1_000_000_000L / sampleRate;
        long energy = 0;
        for (int i = 0; i < length; i += 2) {
            int sample = (short)((pcm[i] & 255) | ((pcm[i+1] & 255) << 8));
            energy += (long)sample * sample;
        }
        rms = Math.sqrt(energy / (double)(length/2)) / 32768.0;
        if (!playing) {
            track.play();
            playing = true;
        }
        int offset = 0;
        while (running && offset < length) {
            long pts = media + (offset / 4) * 1_000_000_000L / sampleRate;
            long begin = coordinated ? System.nanoTime() : 0;
            int count = track.write(pcm, offset, length - offset, pts);
            if (coordinated) maxTrackWriteNs = Math.max(maxTrackWriteNs, System.nanoTime() - begin);
            if (count == -899) throw new AudioOutput.Disconnected();
            if (count < 0) throw new IllegalStateException(backend + " write failed: " + count);
            if (count == 0) Thread.sleep(1);
            offset += count;
        }
        if (offset != length) return;
        written += frames;
        receivedFrames += frames;
        observePlayback();
    }

    private void observePlayback() {
        boolean timestamped = track.getTimestamp(stamp, anchorMediaNs, timestamp);
        long now = System.nanoTime();
        boolean valid = timestamped && clock.update(stamp[2], stamp[1], now, videoOffset, stamp[7], stamp[8]);
        if (valid) {
            if (track.nativeStream()) {
                ringMs = stamp[3] * 1000.0 / sampleRate;
                deviceQueueMs = (stamp[4] - stamp[5]) * 1000.0 / sampleRate;
                timestampGapMs = (stamp[5] - stamp[6]) * 1000.0 / sampleRate - (now - stamp[1]) / 1e6;
            }
            clockMediaNs = stamp[2];
            clockLocalNs = lastTimestampNs = stamp[1];
            // Only the device position is evidence. Extrapolate solely for diagnostics.
            playedFrames = playedBase + Math.min(written, Math.max(0, stamp[0]));
            long estimated = stamp[0] + Math.max(0, now - stamp[1]) * sampleRate / 1_000_000_000L;
            bufferedMs = Math.max(0, written - estimated) * 1000.0 / sampleRate;
        }
        if (running && track.nativeStream() && startup.needsReopen(written, sampleRate, lastTimestampNs)) {
            Log.w("StreamLab", "AAudio playback timestamp missing, reopening output");
            throw new AudioOutput.Disconnected();
        }
        timestampAgeMs = lastTimestampNs > 0 ? (now - lastTimestampNs) / 1e6 : 1_000_000;
        long count = xrunBase + track.getUnderrunCount();
        if (firstWriteNs == 0) firstWriteNs = now;
        long gap = previousWriteNs == 0 ? 0 : now - previousWriteNs;
        previousWriteNs = now;
        if (gap > maxWriteGapNs) maxWriteGapNs = gap;
        if (count > 0 && underruns == 0) {
            firstXrunGapNs = gap;
            firstXrunSinceDropNs = lastDiscardNs == 0 ? -1 : now - lastDiscardNs;
            firstXrunReserveMs = bufferedMs;
            firstXrunRatePpm = ratePpm;
            firstXrunAfterNs = now - firstWriteNs;
        }
        underruns = count;
        outputDeviceId = track.deviceId();
        outputSharingMode = track.sharingMode();
        sourceUnderruns = sourceBase + track.sourceUnderruns();
        silenceFrames = silenceBase + track.silenceFrames();
        double reserve = valid ? bufferedMs : Double.NaN;
        writeReserveMs = reserve;
        if (governor != null) {
            track.applyRate(governor.update(now, reserve, underruns));
            targetReserveMs = governor.targetMs();
        } else {
            track.observeReserve(now, reserve, underruns);
            targetReserveMs = track.targetFrames() * 1000.0 / sampleRate;
        }
        int currentRate = track.ratePpm();
        if (currentRate != ratePpm) {
            rateChanges++;
            peakRatePpm = Math.max(peakRatePpm, currentRate);
            ratePpm = currentRate;
        }
        clockDrops = dropBase + track.clockDrops();
    }

    private void run(StartupGate decoder) {
        Process.setThreadPriority(Process.THREAD_PRIORITY_URGENT_AUDIO);
        OpusInput opus = null;
        try {
            if (requestOpus) {
                try { opus = new OpusInput(); }
                catch (Exception | UnsatisfiedLinkError unsupported) { Log.w("StreamLab","Opus unavailable, requesting PCM",unsupported); }
            }
            openOutput();
            // Open the device in parallel, but don't collect TCP packets
            // during cold codec initialization. Never wait on the UI thread.
            if (coordinated) {
                long begin = System.nanoTime();
                if (track.armBeforeSubscribe()) armTimeNs = System.nanoTime() - begin;
                if (!decoder.await()) return;
            }
            while(running) {
                try {socket=new Socket();socket.setTcpNoDelay(true);socket.setReceiveBufferSize(32768);socket.connect(new InetSocketAddress(host,5006),1000);break;}
                catch(Exception e){try{socket.close();}catch(Exception ignored){}if(!running)return;Thread.sleep(200);}
            }
            if (!running) return;
            if (opus != null) socket.getOutputStream().write(new byte[]{'S','L','O','1'});
            PcmStream input = new PcmStream(socket.getInputStream(), sampleRate);
            while (running) {
                boolean keep = coordinated
                        ? input.readCoordinated(!playing, writeReserveMs)
                        : input.read(interactive && !playing);
                lastPacketNs = System.nanoTime();
                if (input.opusMs != 0) {
                    if (opus == null) throw new IllegalStateException("Opus was not negotiated");
                    opus.decode(input);
                    audioCodec = input.opusMs==5 ? "opus5" : "opus10";
                } else if (opus!=null) {
                    opus.close();
                    opus=null;
                }
                lastMediaNs = input.mediaNs;
                if (!keep) {
                    if (!playing) prerollDrops++;
                    else lastDiscardNs = lastPacketNs;
                    discardedFrames += input.length / 4;
                    networkDrops++;
                    continue;
                }
                videoOffset = input.videoOffsetNs;
                try {
                    writePacket(input.pcm, input.length, input.mediaNs);
                } catch (AudioOutput.Disconnected e) {
                    resetTiming();
                    xrunBase = underruns;
                    track.release();
                    track = null;
                    Thread.sleep(100);
                    if (!running) return;
                    openOutput();
                }
            }
        } catch(Exception e){if(running){error=e.getMessage()==null?e.toString():e.getMessage();Log.e("StreamLab","AUDIO_ERROR",e);}}
        finally {playing=false;if(opus!=null)opus.close();try{if(socket!=null)socket.close();}catch(Exception ignored){}if(track!=null){try{track.pause();track.flush();}catch(Exception ignored){}track.release();}}
    }
    public void close() {
        running=false;try{if(socket!=null)socket.close();}catch(Exception ignored){}
        try{if(worker!=null)worker.join(1000);}catch(InterruptedException e){Thread.currentThread().interrupt();}
    }
}
