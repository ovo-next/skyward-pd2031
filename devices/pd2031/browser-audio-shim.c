/* media50 browser-audio shim (LD_PRELOAD, browser process only).
 *
 * The bundle's tinyalsasink (media39 PCM_MMAP-patched) derives
 * period_size/period_count from GstAudioBaseSink latency/buffer
 * times (~480-frame periods at 48 kHz), a shape never proven on
 * PD2031; the music player's proven shape is period 4096 x4,
 * start_threshold 4096, 48 kHz. This shim intercepts the sink's
 * pcm_open (the only pcm_open caller in the browser) and forces
 * that proven shape, keeping the negotiated rate/channels/format.
 * PCM_MMAP is forced on so the WRITEI ioctl can never be issued
 * even if a future bundle loses the byte patch. Volume is the
 * ADDA cap set by audio-probe prep/ramp/volume (skyward side);
 * samples are not touched here. No bundle change: rank/config
 * live in the ramdisk, the media39 bundle manifest is unchanged
 * and ovo does not re-download 51 MB to test browser sound. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <string.h>

struct pcm;
struct pcm_config {
    unsigned channels;
    unsigned rate;
    unsigned period_size;
    unsigned period_count;
    int format;
    unsigned start_threshold;
    unsigned stop_threshold;
    unsigned silence_threshold;
    unsigned silence_size;
    unsigned avail_min;
};

typedef struct pcm *(*pcm_open_fn)(unsigned, unsigned, unsigned,
                                   const struct pcm_config *);

struct pcm *pcm_open(unsigned card, unsigned device, unsigned flags,
                     const struct pcm_config *config) {
    static pcm_open_fn real_open;
    if (!real_open) {
        real_open = (pcm_open_fn)dlsym(RTLD_NEXT, "pcm_open");
        if (!real_open) {
            /* GStreamer dlopens plugins RTLD_LOCAL, so the
             * plugin's own static tinyalsa may not be in the
             * global scope RTLD_NEXT searches. NOLOAD finds the
             * already-loaded plugin by soname regardless. */
            void *plugin = dlopen("libgsttinyalsa.so",
                                  RTLD_NOW | RTLD_NOLOAD);
            if (plugin)
                real_open = (pcm_open_fn)dlsym(plugin, "pcm_open");
        }
        if (!real_open)
            fprintf(stderr, "amp50/browser-audio: shim cannot "
                            "resolve real pcm_open\n");
    }
    if (!real_open) return NULL;
    if (!config || !(flags & 1 /* PCM_OUT */))
        return real_open(card, device, flags, config);
    struct pcm_config forced = *config;
    fprintf(stderr,
            "amp50/browser-audio: shim pcm_open card=%u dev=%u "
            "flags=%u rate=%u ch=%u period=%ux%u -> 4096x4 "
            "start_thresh=4096 stop_thresh=16384\n",
            card, device, flags, config->rate, config->channels,
            config->period_size, config->period_count);
    fflush(stderr);
    forced.period_size = 4096;
    forced.period_count = 4;
    forced.start_threshold = 4096;
    forced.stop_threshold = 16384;
    flags |= 4; /* PCM_MMAP: never the WRITEI ioctl */
    return real_open(card, device, flags, &forced);
}
