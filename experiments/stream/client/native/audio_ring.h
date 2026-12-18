#ifndef STREAM_AUDIO_RING_H
#define STREAM_AUDIO_RING_H
#include <stdint.h>
#include <stdatomic.h>
#include <string.h>
#define PCM_CAPACITY 16384u
#define CLOCK_CAPACITY 1024u
typedef struct { int64_t device, pcm, media; uint32_t valid, total, source; } AudioSegment;
/* One network producer, one real-time consumer. All atomics are lock-free 32-bit
 * on supported Android ABIs; timestamps are published by FIFO ownership. */
typedef struct {
    int16_t samples[PCM_CAPACITY * 2];
    int64_t media[PCM_CAPACITY];
    atomic_uint read, write, clock_read, clock_write, underruns, silence, clock_drops;
    /* Callback-owned controller. The producer reads only published stats. */
    atomic_int rate_ppm;
    atomic_uint target;
    int64_t fill_sum, phase;
    uint32_t window, base, ceiling, stable;
    uint32_t limit;
    uint32_t sample_rate;
    int64_t device_frames, pcm_frames;
    AudioSegment clock[CLOCK_CAPACITY], history[CLOCK_CAPACITY];
    AudioSegment next_span; /* Most recent timeline change, worker-owned. */
    uint32_t history_write, history_count;
} AudioRing;
/* Only initialize while the callback is stopped. */
static void ring_init(AudioRing *r, uint32_t limit, int64_t device) {
    memset(r, 0, sizeof(*r)); r->limit = limit; r->device_frames = device;
    r->sample_rate = 48000;
    atomic_init(&r->rate_ppm, 0); atomic_init(&r->target, 0);
    atomic_init(&r->read, 0); atomic_init(&r->write, 0);
    atomic_init(&r->clock_read, 0); atomic_init(&r->clock_write, 0);
    atomic_init(&r->underruns, 0); atomic_init(&r->silence, 0); atomic_init(&r->clock_drops, 0);
}
static void ring_init_format(AudioRing *r, uint32_t limit, int64_t device, uint32_t sample_rate) {
    ring_init(r, limit, device); r->sample_rate = sample_rate;
}
/* Set while stopped. Control the reserve left after servicing a callback.
 * Leave room for a full burst and keep the producer's hard limit immutable. */
static inline void ring_adapt(AudioRing *r, uint32_t burst) {
    uint32_t packet = r->sample_rate / 100;
    uint32_t available = r->limit > burst ? r->limit - burst : 0;
    r->base = available / 2 < packet ? available / 2 : packet;
    r->ceiling = available - available / 4;
    atomic_store_explicit(&r->target, r->base, memory_order_relaxed);
}

static int correction(AudioRing *r, uint32_t queued, uint32_t frames) {
    if (!r->base) return 0;
    uint32_t target = atomic_load_explicit(&r->target, memory_order_relaxed);
    if (queued < frames) {
        /* Raise the reserve after a miss. Refill gradually via the same rate
         * control, without sleeping, stopping the stream or padding on purpose. */
        target += r->sample_rate / 200;
        if (target > r->ceiling) target = r->ceiling;
        atomic_store_explicit(&r->target, target, memory_order_relaxed);
        r->stable = 0;
    } else if (target > r->base) {
        r->stable += frames;
        if (r->stable >= r->sample_rate * 5) {
            uint32_t step = r->sample_rate / 400;
            target = target > r->base + step ? target - step : r->base;
            atomic_store_explicit(&r->target, target, memory_order_relaxed);
            r->stable = 0;
        }
    }
    /* Average over device frames, independent of callback granularity.
     * Correct at 200 ppm per ms of persistent error, capped at 0.2%. */
    r->fill_sum += ((int64_t)queued - frames) * frames;
    r->window += frames;
    if (r->window >= r->sample_rate / 4) {
        int64_t delta = r->fill_sum / r->window - target;
        int ppm = (int)(delta * 200000 / r->sample_rate);
        if (ppm > 2000) ppm = 2000;
        if (ppm < -2000) ppm = -2000;
        atomic_store_explicit(&r->rate_ppm, ppm, memory_order_relaxed);
        r->fill_sum = r->window = 0;
    }
    r->phase += (int64_t)frames * atomic_load_explicit(&r->rate_ppm, memory_order_relaxed);
    int adjustment = (int)(r->phase / 1000000);
    r->phase %= 1000000;
    return adjustment;
}

static uint32_t ring_space(AudioRing *r) {
    uint32_t used = atomic_load_explicit(&r->write, memory_order_relaxed)
        - atomic_load_explicit(&r->read, memory_order_acquire);
    return r->limit - used;
}
static void ring_publish(AudioRing *r, uint32_t start, uint32_t frames, int64_t media) {
    /* Exact floor timestamps with two divisions per packet, not per sample. */
    int64_t step = 1000000000LL / r->sample_rate;
    uint32_t remainder = (uint32_t)(1000000000LL % r->sample_rate), fraction = 0;
    for (uint32_t i = 0; i < frames; ++i) {
        r->media[(start + i) & (PCM_CAPACITY - 1)] = media;
        media += step; fraction += remainder;
        if (fraction >= r->sample_rate) { media++; fraction -= r->sample_rate; }
    }
    atomic_store_explicit(&r->write, start + frames, memory_order_release);
}
static void ring_record(AudioRing *r, AudioSegment segment) {
    uint32_t cw = atomic_load_explicit(&r->clock_write, memory_order_relaxed);
    if (cw - atomic_load_explicit(&r->clock_read, memory_order_acquire) < CLOCK_CAPACITY) {
        r->clock[cw & (CLOCK_CAPACITY - 1)] = segment;
        atomic_store_explicit(&r->clock_write, cw + 1, memory_order_release);
    } else atomic_fetch_add_explicit(&r->clock_drops, 1, memory_order_relaxed);
}
/* Interpolate stereo together only on callbacks that need correction.
 * Never interpolate across silence, a packet gap or a timeline reset. */
static int ring_resample(AudioRing *r, int16_t *dest, uint32_t read,
                         uint32_t source, uint32_t frames) {
    uint32_t mask = PCM_CAPACITY - 1;
    int64_t media = r->media[read & mask];
    for (uint32_t i = 1; i < source; ++i) {
        int64_t step = r->media[(read + i) & mask] - r->media[(read + i - 1) & mask];
        if (step < 20000 || step > 22676) return 0;
    }
    for (uint32_t i = 0; i < frames; ++i) {
        uint32_t pos = i * source, index = pos / frames;
        int fraction = (int)(pos % frames);
        uint32_t a = ((read + index) & mask) * 2;
        uint32_t b = index + 1 < source ? ((read + index + 1) & mask) * 2 : a;
        for (unsigned ch = 0; ch < 2; ++ch) {
            int x = r->samples[a + ch], y = r->samples[b + ch];
            dest[i * 2 + ch] = (int16_t)(x + (y - x) * fraction / (int)frames);
        }
    }
    ring_record(r, (AudioSegment){r->device_frames, r->pcm_frames, media, frames, frames, source});
    atomic_store_explicit(&r->read, read + source, memory_order_release);
    r->device_frames += frames;
    r->pcm_frames += source;
    return 1;
}

static void ring_consume(AudioRing *r, int16_t *dest, uint32_t frames) {
    uint32_t read = atomic_load_explicit(&r->read, memory_order_relaxed);
    uint32_t valid = atomic_load_explicit(&r->write, memory_order_acquire) - read;
    int adjust = correction(r, valid, frames);
    if (adjust && frames >= 32 && frames <= PCM_CAPACITY) {
        uint32_t source = (uint32_t)((int)frames + adjust);
        if (valid >= source && ring_resample(r, dest, read, source, frames)) return;
    }
    if (valid > frames) valid = frames;
    /* A single callback can straddle multiple packets. Record discontinuities
     * before releasing read, so the producer cannot overwrite their media times.
     * 44.1/48 kHz samples are at most 22676 ns apart within a packet. */
    uint32_t start = 0;
    int64_t media = valid ? r->media[read & (PCM_CAPACITY - 1)] : 0;
    int64_t previous = media;
    for (uint32_t i = 1; i < valid; ++i) {
        int64_t next = r->media[(read + i) & (PCM_CAPACITY - 1)];
        if (next <= previous || next - previous > 22676) {
            ring_record(r, (AudioSegment){r->device_frames + start, r->pcm_frames + start,
                                          media, i - start, i - start, i - start});
            start = i;
            media = next;
        }
        previous = next;
    }
    ring_record(r, (AudioSegment){r->device_frames + start, r->pcm_frames + start,
                                  media, valid - start, frames - start, valid - start});
    uint32_t index = read & (PCM_CAPACITY - 1), first = PCM_CAPACITY - index;
    if (first > valid) first = valid;
    memcpy(dest, r->samples + index * 2, first * 4);
    memcpy(dest + first * 2, r->samples, (valid - first) * 4);
    memset(dest + valid * 2, 0, (frames - valid) * 4);
    atomic_store_explicit(&r->read, read + valid, memory_order_release);
    if (valid < frames) {
        atomic_fetch_add_explicit(&r->underruns, 1, memory_order_relaxed);
        atomic_fetch_add_explicit(&r->silence, frames - valid, memory_order_relaxed);
    }
    r->device_frames += frames; r->pcm_frames += valid;
}
/* Worker-owned history maps a device timestamp to real PCM, including silence
 * inserted by starvation. Silence never counts as received media playback. */
static int ring_timestamp(AudioRing *r, int64_t device, int64_t *pcm, int64_t *media) {
    uint32_t cr = atomic_load_explicit(&r->clock_read, memory_order_relaxed);
    uint32_t cw = atomic_load_explicit(&r->clock_write, memory_order_acquire);
    while (cr != cw) {
        AudioSegment current = r->clock[cr++ & (CLOCK_CAPACITY - 1)];
        if (r->history_count && current.valid) {
            AudioSegment prev = r->history[(r->history_write - 1) & (CLOCK_CAPACITY - 1)];
            int64_t expected = prev.media + prev.source * 1000000000LL / r->sample_rate;
            int64_t gap = current.media - expected;
            if (prev.valid < prev.total || gap > 1000000 || gap < -1000000)
                r->next_span = current;
        }
        r->history[r->history_write++ & (CLOCK_CAPACITY - 1)] = current;
        if (r->history_count < CLOCK_CAPACITY) ++r->history_count;
    }
    atomic_store_explicit(&r->clock_read, cr, memory_order_release);
    for (uint32_t i = 0; i < r->history_count; ++i) {
        AudioSegment s = r->history[(r->history_write - 1 - i) & (CLOCK_CAPACITY - 1)];
        int64_t offset = device - s.device;
        if (offset >= 0 && offset < s.total) {
            if (offset >= s.valid) return 0;
            offset = offset * s.source / s.valid;
            *pcm = s.pcm + offset; *media = s.media + offset * 1000000000LL / r->sample_rate;
            return 1;
        }
    }
    return 0;
}
#endif
