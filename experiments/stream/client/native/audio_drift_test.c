#include <assert.h>
#include <stdio.h>
#include <stdlib.h>
#include "audio_ring.h"

static void feed(AudioRing *r, uint32_t frames, uint64_t source) {
    assert(ring_space(r) >= frames);
    uint32_t write = atomic_load(&r->write);
    for (uint32_t i = 0; i < frames; i++) {
        int16_t sample = (int16_t)((source + i) % 20000);
        uint32_t index = ((write + i) & (PCM_CAPACITY - 1)) * 2;
        r->samples[index] = sample;
        r->samples[index + 1] = -sample;
    }
    ring_publish(r, write, frames, source * 1000000000LL / r->sample_rate);
}

/* Run two minutes of clock skew without a timer or an audio device. */
static void skew(uint32_t rate, int ppm) {
    AudioRing *r = calloc(1, sizeof(*r));
    assert(r);
    uint32_t packet = rate / 100;
    ring_init_format(r, packet * 4, 0, rate);
    ring_adapt(r, packet * 2);
    uint64_t sent = packet;
    feed(r, packet, 0);
    int16_t out[960];
    int64_t pcm = 0, media = 0;
    for (int i = 1; i <= 12000; ++i) {
        uint64_t due = packet + (uint64_t)i * packet * (1000000 + ppm) / 1000000;
        feed(r, (uint32_t)(due - sent), sent);
        sent = due;
        ring_consume(r, out, packet);
        assert(out[20] == -out[21]);
        assert(ring_timestamp(r, (int64_t)i * packet - 1, &pcm, &media));
        assert(llabs(media - pcm * 1000000000LL / rate) <= 2);
    }
    assert(atomic_load(&r->silence) == 0);
    assert(llabs((int64_t)sent - pcm - packet) < packet);
    /* A fixed-rate player drifts by 60 ms over 120 s at 500 ppm. */
    int64_t corrected = pcm + 1 - 120LL * rate;
    assert(ppm > 0 ? corrected > 0 : corrected < 0);
    printf("%u Hz %+d ppm: corrected %lld source frames, residual %.3f ms, silence %u frames\n",
           rate, ppm, (long long)corrected, ((int64_t)sent - pcm - 1 - packet) * 1000.0 / rate,
           atomic_load(&r->silence));
    free(r);
}

static void jitter(void) {
    AudioRing *r = calloc(1, sizeof(*r));
    assert(r);
    int16_t out[1920];
    int64_t pcm, media;
    ring_init_format(r, 1920, 0, 48000);
    ring_adapt(r, 960);
    uint32_t initial = atomic_load(&r->target);
    assert(initial == 480);
    for (int i = 0; i < 60; ++i) ring_consume(r, out, 960);
    assert(atomic_load(&r->target) > initial && atomic_load(&r->target) <= 960);
    assert(!ring_timestamp(r, 200, &pcm, &media));
    assert(r->pcm_frames == 0 && atomic_load(&r->silence) == 57600);
    /* Keep producing at device speed after the interruption. */
    feed(r, 480, 0);
    for (int i = 0; i < 750; ++i) {
        feed(r, 960, 480 + i * 960);
        ring_consume(r, out, 960);
        int rate = atomic_load(&r->rate_ppm);
        assert(rate >= -2000 && rate <= 2000);
        assert(ring_timestamp(r, r->device_frames - 1, &pcm, &media));
    }
    assert(atomic_load(&r->target) == initial);
    assert(atomic_load(&r->silence) == 57600);
    ring_init_format(r, 1920, 0, 48000);
    ring_adapt(r, 960);
    assert(atomic_load(&r->rate_ppm) == 0 && atomic_load(&r->target) == initial);
    free(r);
}

int main(void) {
    jitter();
    skew(48000, 500);
    skew(44100, -500);
    puts("PCM clock drift and media mapping PASS");
    return 0;
}
