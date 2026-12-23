/* media50: clicks/dropouts on media49 (ovo). Two suspects, both
 * addressed, neither claimed fixed -- ovo's ears + amp50 log
 * decide: (1) single-thread decode->resample->gain->DMA squeezed
 * by 41-115 ms UI frames against a 341 ms DMA ring -> feeder
 * decoupling: ~2 s decode-ahead ring, independent feeder thread
 * (SCHED_FIFO attempt, nice fallback) feeding DMA, DMA ring
 * period4096x4 unchanged, no pcm_writei; (2) resampler boundary
 * bug: last-frame was read AFTER decoder_pull overwrote in_buf
 * (new buffer's frame 8191) and interpolation endpoints spanned
 * the wrong frames every 8192 input frames (~186 ms) -> two-frame
 * window resampler, correct across buffer boundaries by
 * construction. Gain: ADDA_DL_GAIN fixed at stock 63311 (was
 * volume-scaled on top of software gain = double attenuation);
 * volume is software-only (percent/100)^2, max near unity,
 * default 53% moderate, 300 ms fade-in kept. amp50 log lines:
 * gains/rate/profile at start, underrun-risk + decode-starvation
 * counters with timestamps, periodic + final summary.
 * Browser audio (ovo: browser still silent): skyward runs
 * `browser-audio-prep <percent>` before spawning the browser
 * (route + amp-start recipe + ADDA volume cap left at 0), then
 * `adda-ramp <percent>` fades the cap in; volume keys while the
 * browser stands run `adda-volume <percent>`. Prep failure ->
 * skyward keeps tinyalsasink rank 0 (muted, smooth video).
 * UI shows no mediaNN (media50); BUILD_TAG is log/filename only.
 * media49: SOUND PROVEN on media48 (ovo heard it). MATRIX46
 * seg7 prep is the winning amp start: calibrate=1 (seg6, alone
 * still Stopped), then mono Stop 0->1->0, mono mute 0, SmartPA
 * 1->0, MI2S Clock ON, SmartPA 0->1 -> dsp-state=Init complete
 * before seg7 listened, audible from there; the matrix ate the
 * first ~35 s and ADDA_DL_GAIN was maxed, hence "first seconds
 * silent, then very loud, no volume control". media49 runs that
 * sequence BEFORE feeding song samples on every play whose
 * dsp-state is not already "Init complete" (calibrate first,
 * bounded poll ~3 s), so the song starts at its start. MATRIX46
 * is opt-in only now (WPE_AUDIO_MATRIX46=1). Volume: percent
 * 0..100 from /tmp/skyward-music-volume (the UI writes its
 * persisted media volume there; polled live per chunk), else
 * WPE_AUDIO_VOLUME, else 53 (= media volume 8/15). Software
 * gain (percent/100)^2 in the sample path (default ~28%
 * amplitude) + ADDA_DL_GAIN set to the same percent of its
 * range, 300 ms fade-in per play. Browser stays muted
 * (tinyalsasink rank 0). No HAL, no pcm_writei, no boot beep.
 *
 * media46: the log re-sent 2026-12-20 (asmoday_1_4yfm) is
 * byte-identical to media44's asmoday_3_u3xn (same MD5), so
 * media45 (GD source, queue prev/next, paging, cnt deep search,
 * MATRIX45) is still UNTESTED -- not failed. media46 keeps all
 * of media45 and adds: BUILD_TAG media46 in every log start/play
 * line (mirrored in UI device info + music page); MATRIX46 with
 * per-segment setup AND teardown (media45 segments were
 * cumulative and never restored mono Profile / chip selector,
 * and route_reapply forced swdsp_smartpa_process_enable back to
 * 0); per-segment dsp-state/fw-state + ctl readback; bounded
 * forked debugfs writes dsp-state=1 (kernel has
 * tfa98xx_dbgfs_dsp_state_set) and calibrate=1, explicit play
 * only, clock/DMA live; debugfs file mode/size inventory and a
 * bounded vendor/odm audio-param name inventory. Kernel Image
 * strings show the container is EMBEDDED in the kernel
 * (MUSIC_48000/VOICE_48000/GAME_48000/dsp_bypass_P profiles,
 * small_SPK_PD2031_0702V1.vstep, tfa98xx_PD2031.cnt in the
 * built-in blob), which explains cnt found=0 in vendor and
 * fw-state=Ok with dsp-state=Stopped: the missing piece is
 * DSP start/calibration/unmute, not the container file.
 * No HAL write, no pcm_writei, no boot beep.
 *
 * media44: media43 log (asmoday_1_owqf) DMA truly consumes
 * (hw_ptr 311836, 6.5 s realtime), speaker ctls at target,
 * ADDA_DL_GAIN max, still silent. Kernel strings: vivo own
 * sound/soc/vivo/tfa9894/tfa98xx.c, config tfa98xx_PD2031.cnt,
 * SmartPA boot_init, smart_pa_switch_enable gates startup/
 * hw_params/set_fmt/set_dai_sysclk/mute, debugfs FW_debug +
 * fw_state/dsp_state, put_switch_mixer/mi2s_clk_enable logs.
 * BUG: kFwNeedles never matched tfa98xx*.cnt, so the container
 * was never staged into /lib/firmware; boot_init at probe time
 * (vendor unmounted) plausibly failed the load and the amp
 * stayed in powerdown, and media41 skip-at-target meant the
 * SmartPA put handler never re-ran on play. media44: stage
 * .cnt explicitly (boot + play), full mixer inventory tail
 * (media43 showed only 220/495, speaker ctls beyond idx307
 * unseen), tfa i2c/debugfs/dmesg state dump, and a one-boot
 * 7-segment audible matrix on the consuming stream (baseline,
 * SmartPA toggle, ExtAmp+HPL/HPR toggle, I2S3-only, ADDA-only,
 * HW-Gain boost, SmartPA toggle again), ~4 s song each, judged
 * by ovo hearing + MATRIX44 log timestamps. No HAL, no
 * pcm_writei, no boot beep.
 *
 * media42: media41 MATRIX all 10 variants consumes=no (asmoday log;
 * recovery log only carries boot probe, player logs go to asmoday).
 * ADSP firmware load rejected: no firmware file in vendor, LK is
 * loader, DT load/sysram injection would run unloaded TCM.
 * Compress offload rejected for now: compr node is DSP offload
 * on MTK and risks same ADSP IPI panic. Kernel NULL guard in
 * audio_ipi_dma_msg_read would only mask panic, not create ADSP
 * processing/clock. Safest: pure-AFE matrix2 (no-backend,
 * backend-open-only, ADDA-only, I2S3-only, 44.1k, period sizes)
 * + relevant mixer ctl inventory. No HAL/compress/writei/beep.
 *
 * media40: PANIC ROOT PROVEN from ramoops
 * (console-ramoops_2_1moi.bin): music play -> HAL open/write
 * -> audio_ipi_init_dsp_hifi3 with g_dma[2] NULL, adsp feature
 * not in core_set, dsp_id invalid; reader thread ->
 * audio_ipi_dma_msg_read -> prepare_to_wait_event NULL deref
 * addr 0x8. NOT AFE SRAM alignment. ADSP is never loaded in
 * recovery (LK does not inject load/sysram), and the mt6853
 * HAL touches ADSP IPI, so media38/39 HAL-write music play
 * kernel-panics: DO NOT BOOT them for music play. media40:
 * HAL write/route/service/dlopen are OFF by default, only
 * explicit WPE_AUDIO_HAL_WRITE=1 opt-in (loud warning, known
 * panic risk). Default explicit-play path is pure AFE, no
 * ADSP/HAL: dsp_*_en + swdsp_smartpa_process_enable forced
 * 0, route narrowed to DL1->I2S3 + DL1->ADDA_DL only,
 * hostless backend opened+prepared BEFORE FE dev0 mmap,
 * commit + hw_ptr/avail consumption check ~700 ms. If DMA
 * consumes, real audio plays through the ring; if not, close
 * cleanly and fall back to timed silent playback (decode +
 * realtime progress, seek/pause work) -- never a 0:00 hang,
 * never a fake audible claim. No boot beep; boot probe does
 * not dlopen/open the mt6853 HAL stream.
 *
 * media38: media37's hal-play never wrote -- its directory scan
 * took the FIRST audio.primary.*.so readdir returned, which was
 * audio.primary.default.so, the AOSP stub (supported_devices=0,
 * open_output_stream rc=0 but out=NULL frame_count=0), and
 * treated that as verdict failure instead of trying
 * audio.primary.mt6853.so sitting beside it. Candidates are now
 * ranked ro.hardware > mt6853 > other > default-last, each is
 * validated (supported_devices!=0, out!=NULL, frame_count>0,
 * write!=NULL) and a stub/invalid candidate falls through to
 * the next. The legacy direct-dlopen path is primary: the HIDL
 * service (32-bit, dies on missing
 * android.hardware.bluetooth.audio@2.0.so) is only a retry
 * aid, its library search now walks the mounted partitions
 * (vendor/odm/system_ext/product/system/apex, lib subdirs) and
 * extends LD_LIBRARY_PATH with wherever the missing libs are
 * actually found, and audioserver is spawned only if that
 * service stays alive (a stray audioserver waiting forever for
 * IDevicesFactory is killed). Browser audio stays disabled:
 * the bundle tinyalsasink calls pcm_writei directly and there
 * is no env-only way to redirect WebKit PCM into this helper
 * without rebuilding the bundle sink. No boot beep.
 *
 * media37: feed samples through the HAL stream write() itself.
 * media36 held the legacy audio.primary stream open but never
 * wrote to it, and ovo's test still sat at 0:00: an open-but-
 * unwritten HAL stream leaves the AFE clock gated (the PCM only
 * starts on first write), so no FE ring could consume either,
 * and standby/close just tore the route back down. media37
 * therefore re-execs `play` with the fixed LD_LIBRARY_PATH
 * (same pid, so the UI's SIGSTOP pause / SIGTERM stop still hit
 * the writer), dlopens audio.primary in-process, and writes
 * decoded PCM through the stock HAL path in get_buffer_size()
 * aligned chunks -- the exact path stock Android uses, where
 * the HAL (not us) drives tinyalsa. We still never call
 * pcm_writei ourselves. Progress advances on frames the HAL
 * accepted minus its reported latency (or its presentation
 * position when that advances). A watchdog child kills a write
 * blocked >6 s (DMA dead below the HAL) so the UI cannot hang
 * at 0:00 forever, and a pacing check aborts a write that
 * returns instantly without consuming. Any HAL failure before
 * or during playback falls back to the media36 mmap FE sweep.
 * WPE_AUDIO_HAL_WRITE=0 forces the old mmap-only path.
 * No boot beep: all of this is explicit-play only.
 *
 * media36: HAL route bring-up on explicit play (see the
 * media36 section below hal_dlopen): vendor HAL service +
 * audioserver spawned with a fixed LD_LIBRARY_PATH, legacy
 * audio.primary stream held by a hal-route helper while FEs
 * are swept for a consuming mmap ring (held/standby/closed).
 * Online music moved Openverse -> Kuwo/Kugou (skyward-net).
 *
 * media10 audio probe (vivo PD2031 recovery, extra-web).
 * Media9 device evidence (run_1_dbw4.log): ko_candidates=0,
 * card_after=0, hal_alive=0. Platform: sound (mediatek,mt6853-
 * mt6359-sound) driver=NONE, snd_audio_dsp driver=NONE,
 * 10800000.adsp_core0 driver=NONE, 11212000.audio_sram driver=NONE;
 * mt6853-afe-pcm bound mt6853-audio, mt6359_snd bound mt6359-sound,
 * adsp_common bound. Bind writes: sound->mt6359-sound errno19,
 * sound->mt6853-mt6359 errno19, adsp_core0->adsp_core0 errno19,
 * snd_audio_dsp->snd_audio_dsp errno19 -- so those driver dirs DO
 * exist in-kernel. snd_audio_dsp probe actually ran (dai_dsp_
 * register, audio_task_*_dai DAIs registered) then
 * "adsp_get_reserve_mblock va_start is NULL" x4 + "get buffer id =
 * 0is not get": probe returns -ENODEV after DAI registration,
 * consistent with the ADSP reserved-memory mblock never being set
 * up in recovery. devices_deferred absent although debugfs IS
 * mounted (/sys/kernel/debug/asoc/{platforms,dais,codecs} exist as
 * files). HAL service exited status=1: library
 * "android.hardware.bluetooth.audio@2.0.so" not found (32-bit
 * LD_LIBRARY_PATH did not cover wherever it lives).
 * Media10 therefore proves, with names/errnos: (1) which platform
 * drivers exist in-kernel, (2) devices_deferred + asoc debugfs
 * contents (mount debugfs if needed), (3) DT sound/adsp_core0/
 * snd_audio_dsp nodes + phandle targets + reserved-memory ADSP
 * region, (4) ordered bind experiment adsp_core0 -> audio_sram ->
 * snd_audio_dsp -> sound with driver_override retry using only the
 * intended driver per device, card check after each step,
 * (5) adsp/scp misc+dev nodes and full /vendor/firmware listing.
 * VERDICT distinguishes (a) driver absent from kernel, (b) driver
 * present but probe -ENODEV (adsp mblock / reserved-memory),
 * (c) deferred probe. No beep/sound is expected until a card
 * registers; if the bind sequence yields a card, the existing
 * mixer-route + tinyalsa PCM path below fires unchanged.
 *
 * media9 audio probe (vivo PD2031 recovery, extra-web).
 * Media8 device evidence (run_0_j1t3.log): /proc/asound/cards =
 * "--- no soundcards ---", /dev/snd only seq+timer, mixer_open(0)
 * ENOENT, every PCM dev ENOENT, and the audio HAL service died
 * instantly because the 64-bit libwpe_shim.so was LD_PRELOADed into
 * the 32-bit /vendor/bin/hw/android.hardware.audio@5.0-service-
 * mediatek. audio.primary.mt6853.so itself dlopens fine (2,269,280 B,
 * HMI present) -- userspace HAL is not the blocker; the kernel ASoC
 * card never registers in recovery. Local dumps agree: the only
 * vendor .ko files are bt/fmradio/fpsgo/gps/met/wlan/wmt, i.e. audio
 * is almost certainly built-in (=y) and something it waits on (SCP /
 * ADSP firmware, codec/SmartPA probe, deferred probe) never completes
 * in the recovery init environment. Stock init.mt6853.rc references
 * /dev/audio_ipi, /dev/audio_scp, /dev/scp, /dev/adsp{,_0,_1} and
 * SmartPA rt5509_param.0/1, so those are first-class probe targets.
 *
 * This round therefore (a) inventories the kernel side decisively --
 * module dirs + modules.load/dep, /proc/modules, platform/i2c/spi
 * devices + driver + DT compatible, deferred-probe list, firmware
 * dirs, firmware_class search path, vendor/system init rc audio
 * lines, dmesg/kmsg audio lines, props -- and (b) attempts bounded
 * init when no card exists: stage matching firmware into the
 * standard search paths where missing+writable, point
 * firmware_class at /vendor/firmware, insmod audio .ko candidates in
 * modules.dep dependency order (forked, per-module timeout, stop
 * chain on failure), uevent/bind retry for driverless audio platform
 * devices, then re-check cards and mknod any missing /dev/snd nodes
 * (media8 bug: seq+timer existing suppressed mknod entirely).
 * Mixer route + PCM sine run only if a card actually appears.
 * HAL spawn: LD_PRELOAD is always stripped (never preload the 64-bit
 * shim into a possibly-32-bit service); ELF class is read from the
 * binary and LD_LIBRARY_PATH is ordered 32-bit-first for ELF32.
 * If the card is still absent after module/firmware init, the HAL is
 * spawned BEFORE mixer/PCM and cards are re-checked, in case HAL
 * init is what boots the audio DSP.
 *
 * Bounds: launcher kills us at 15 s, so phases check a soft deadline
 * and optional work (HAL dlopen, second dmesg) is skipped late.
 * Every line is "audio-probe:" on stderr (lands in run.log).
 * Init writes are gated on a device marker (/vendor/etc present) so
 * qemu/host smoke runs can never touch host sysfs.
 *
 * Env gates: WPE_AUDIO_PROBE_SINE=1   audible sine (DEFAULT OFF
 *            since media34, ovo: no boot beep; via PCM_MMAP:
 *            user-space volatile stores into the mapping can at
 *            worst SIGBUS this child. pcm_writei is NEVER used:
 *            2026-12-15 ramoops proved its kernel copy_from_user
 *            into AFE SRAM device memory alignment-faults the
 *            kernel at boot, nested mrdump panic, WDT reboot ~37s)
 *            play <file>               music player mode: decode
 *            mp3/flac/wav and write through the HAL stream
 *            (media37), mmap FE sweep as fallback; SIGTERM
 *            stops, SIGSTOP/SIGCONT pause/resume from the UI.
 *            WPE_AUDIO_HAL_WRITE=1    OPT-IN ONLY: HAL write +
 *            route/service/dlopen (media40 default OFF; ADSP
 *            down, known kernel-panic risk, see header)
 *            WPE_AUDIO_PROBE_HAL=0    skip HAL service spawn
 *            WPE_AUDIO_HAL_ROUTE=0    skip legacy HAL route helper
 *            WPE_AUDIO_PROBE_ROUTE=0  skip mixer route writes
 *            WPE_AUDIO_PROBE_INIT=0   skip fw staging/bind/insmod
 *            WPE_AUDIO_PROBE_INSMOD=0 skip insmod only
 * Build: src/build.sh audio section (NDK clang, -I devel/include,
 *        devel/lib/libtinyalsa.a, -ldl -lm). */
#define _GNU_SOURCE
#include <dirent.h>
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <math.h>
#include <pthread.h>
#include <sched.h>
#include <signal.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <sys/mount.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/sysmacros.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#include <tinyalsa/mixer.h>
#include <tinyalsa/pcm.h>

#define BUILD_TAG "media50"
#define MINIMP3_IMPLEMENTATION
#include "vendor/minimp3.h"
#define DR_WAV_IMPLEMENTATION
#include "vendor/dr_wav.h"
#define DR_FLAC_IMPLEMENTATION
#include "vendor/dr_flac.h"

static void logf_(const char *fmt, ...) {
    va_list ap; va_start(ap, fmt);
    fputs("audio-probe: ", stderr);
    vfprintf(stderr, fmt, ap);
    fputc('\n', stderr);
    fflush(stderr);
    va_end(ap);
}
static int env_off(const char *name) {
    const char *v = getenv(name);
    return v && (!strcmp(v, "0") || !strcasecmp(v, "off"));
}
static int env_on(const char *name) {
    const char *v = getenv(name);
    return v && (!strcmp(v, "1") || !strcasecmp(v, "on"));
}
/* media40: every HAL-touching path (write, route helper,
 * service/audioserver spawn, boot dlopen) is gated on this
 * explicit opt-in. Default off = no ADSP IPI panic path. */
static int hal_optin(void) { return env_on("WPE_AUDIO_HAL_WRITE"); }
static void hal_optin_warn(const char *where) {
    logf_("WARNING %s: WPE_AUDIO_HAL_WRITE=1 opt-in -- ADSP is "
          "not loaded in recovery, mt6853 HAL touches ADSP IPI "
          "and media38/39 panicked there (g_dma NULL, "
          "prepare_to_wait_event deref 0x8); proceeding only "
          "because explicitly requested", where);
}
/* media49 volume: percent 0..100, default 53 = the UI media
 * volume's 8/15 steps. The UI writes its persisted media volume
 * to /tmp/skyward-music-volume on every change; the player polls
 * it per chunk, so the music-page slider and the volume keys act
 * live without restarting the song. WPE_AUDIO_VOLUME seeds the
 * percent where no file stands yet. Software gain is
 * (percent/100)^2 (perceptual; default ~28% amplitude, not the
 * media48 blast), ramped across each chunk so a change does not
 * zipper, with a 300 ms fade-in armed per play. ADDA_DL_GAIN is
 * set from the same percent in apply_speaker_route and again
 * when the percent changes mid-song. */
static int read_first_line(const char *path, char *buf, size_t sz);
static long long elapsed_ms(void);
#define VOLUME_FILE "/tmp/skyward-music-volume"
static int g_vol_percent = 53;
static int g_vol_adda_dirty = 1;
/* media50: ADDA_DL_GAIN stock value, fixed for the music player
 * (volume software-only). Browser mode (g_adda_scaled=1) caps
 * ADDA by the same (percent/100)^2 curve instead, because the
 * browser sink has no software gain lever we control; the cap
 * is the same audible curve, applied in hardware. */
#define ADDA_STOCK_GAIN 63311
static int g_adda_scaled = 0;
static int adda_target(void) {
    if (!g_adda_scaled) return ADDA_STOCK_GAIN;
    double f = g_vol_percent / 100.0;
    return (int)(ADDA_STOCK_GAIN * f * f);
}
static double g_gain_cur = -1.0;
static int g_fade_armed = 1;
static unsigned long long g_fade_total, g_fade_done;
static int volume_clamp(long v) {
    return v < 0 ? 0 : v > 100 ? 100 : (int)v;
}
static void volume_init(void) {
    const char *env = getenv("WPE_AUDIO_VOLUME");
    if (env && *env) g_vol_percent = volume_clamp(atol(env));
    char buf[32];
    if (read_first_line(VOLUME_FILE, buf, sizeof(buf)) == 0 &&
        buf[0])
        g_vol_percent = volume_clamp(atol(buf));
    g_vol_adda_dirty = 1;
    g_fade_armed = 1;
    logf_("volume: percent=%d gain=%.3f (file=%s env=%s)",
          g_vol_percent,
          (g_vol_percent / 100.0) * (g_vol_percent / 100.0),
          VOLUME_FILE, env ? env : "-");
}
static void volume_poll(void) {
    char buf[32];
    if (read_first_line(VOLUME_FILE, buf, sizeof(buf)) != 0 ||
        !buf[0])
        return;
    int v = volume_clamp(atol(buf));
    if (v == g_vol_percent) return;
    logf_("volume: percent %d->%d gain=%.3f elapsed_ms=%lld",
          g_vol_percent, v, (v / 100.0) * (v / 100.0),
          elapsed_ms());
    g_vol_percent = v;
    /* media50: ADDA stays at stock; volume is software-only. */
}

/* Result files: /data/wpe when the bundle dir exists (browser run),
 * else /tmp (ramdisk run from Skyward before decrypt). */
static const char *result_dir(void) {
    static const char *dir;
    if (!dir) {
        struct stat st;
        dir = (stat("/data/wpe", &st) == 0 && S_ISDIR(st.st_mode))
                  ? "/data/wpe" : "/tmp";
    }
    return dir;
}
static void result_path(char *out, size_t sz, const char *name) {
    snprintf(out, sz, "%s/%s", result_dir(), name);
}
static const char *result_path_buf(const char *name) {
    static char buf[256];
    result_path(buf, sizeof(buf), name);
    return buf;
}
static long long now_ms(void) {
    struct timespec ts; clock_gettime(CLOCK_MONOTONIC, &ts);
    return ts.tv_sec * 1000LL + ts.tv_nsec / 1000000;
}
static long long g_t0;
static long long elapsed_ms(void) { return now_ms() - g_t0; }
static int name_has(const char *s, const char *needle) {
    return s && strcasestr(s, needle) != NULL;
}
static int contains_any(const char *s, const char *const *needles) {
    for (int i = 0; needles && needles[i]; i++)
        if (name_has(s, needles[i])) return 1;
    return 0;
}
/* Needles that mark a name/line as audio-kernel relevant. "dsp" and
 * "afe" are MTK audio-DSP / audio-front-end terms; rt5509 is the
 * SmartPA named in stock init.mt6853.rc. */
static const char *const kAudioNeedles[] = {
    "audio", "asoc", "codec", "mt6359", "mt635", "rt5509", "scp",
    "adsp", "afe", "snd", "sound", "smartpa", "audsys", "i2s",
    "tfa98", "speaker", "register_card", NULL
};
static const char *const kKoNeedles[] = {
    "audio", "asoc", "codec", "mt6359", "rt5509", "scp", "adsp",
    "afe", "snd", "sound", "smartpa", "audsys", "dsp", NULL
};
static const char *const kFwNeedles[] = {
    "audio", "scp", "adsp", "codec", "rt5509", "dsp", "afe",
    "mt6359", "smartpa", "tfa98", ".cnt", NULL
};

/* Run fn in a forked child; kill after timeout_ms. Returns child exit
 * status, or -2 on timeout, -1 on fork failure. */
static int fork_timeout(const char *label, void (*fn)(void), int timeout_ms) {
    pid_t pid = fork();
    if (pid < 0) { logf_("%s fork FAILED %s", label, strerror(errno)); return -1; }
    if (pid == 0) { fn(); fflush(stderr); _exit(0); }
    long long t0 = now_ms();
    for (;;) {
        int st; pid_t w = waitpid(pid, &st, WNOHANG);
        if (w == pid) {
            int rc = WIFEXITED(st) ? WEXITSTATUS(st) : 128 + WTERMSIG(st);
            logf_("%s child pid=%d exit=%d sig=%d after %lld ms", label,
                  (int)pid, rc, WIFSIGNALED(st) ? WTERMSIG(st) : 0,
                  now_ms() - t0);
            return rc;
        }
        if (now_ms() - t0 > timeout_ms) {
            kill(pid, SIGKILL); waitpid(pid, NULL, 0);
            logf_("%s child pid=%d TIMEOUT %d ms, killed", label,
                  (int)pid, timeout_ms);
            return -2;
        }
        usleep(50000);
    }
}


/* Allocation-free dir/file iteration. Bionic scudo's heap mmap uses
 * PROT_MTE/BTI flags qemu-user rejects (EINVAL), so under qemu every
 * malloc fails and stdio open of an existing file aborts in new[] --
 * media9's first smoke died exactly there on /proc/cmdline. On
 * device the heap works, but a probe that must never crash the
 * launcher is better off with zero heap churn anyway. Static pools:
 * dir nesting is at most 1 deep here, file nesting (modules.dep DFS)
 * at most 7. */
typedef struct {
    int fd, pos, len, inuse;
    char buf[8192];
    struct dirent ent;
} ap_dir;
static ap_dir g_dirs[4];
static ap_dir *ap_opendir(const char *path) {
    int fd = open(path, O_RDONLY | O_DIRECTORY);
    if (fd < 0) return NULL;
    for (int i = 0; i < 4; i++) {
        if (g_dirs[i].inuse) continue;
        g_dirs[i].fd = fd; g_dirs[i].pos = 0; g_dirs[i].len = 0;
        g_dirs[i].inuse = 1;
        return &g_dirs[i];
    }
    close(fd); errno = ENOMEM; return NULL;
}
static struct dirent *ap_readdir(ap_dir *d) {
    for (;;) {
        if (d->pos >= d->len) {
#ifdef SYS_getdents64
            long n = syscall(SYS_getdents64, d->fd, d->buf,
                             sizeof(d->buf));
#else
            long n = -1;
#endif
            if (n <= 0) return NULL;
            d->len = (int)n; d->pos = 0;
        }
        /* struct linux_dirent64: ino64, off64, reclen u16, type u8 */
        unsigned short reclen;
        memcpy(&reclen, d->buf + d->pos + 16, 2);
        const char *name = d->buf + d->pos + 19;
        d->pos += reclen;
        if (reclen < 20) continue;
        snprintf(d->ent.d_name, sizeof(d->ent.d_name), "%s", name);
        return &d->ent;
    }
}
static void ap_closedir(ap_dir *d) {
    if (!d) return;
    close(d->fd); d->inuse = 0;
}
typedef struct {
    int fd, pos, len, inuse;
    char buf[4096];
} ap_file;
static ap_file g_files[8];
static ap_file *ap_fopen_r(const char *path) {
    int fd = open(path, O_RDONLY);
    if (fd < 0) return NULL;
    for (int i = 0; i < 8; i++) {
        if (g_files[i].inuse) continue;
        g_files[i].fd = fd; g_files[i].pos = 0; g_files[i].len = 0;
        g_files[i].inuse = 1;
        return &g_files[i];
    }
    close(fd); errno = ENOMEM; return NULL;
}
static char *ap_fgets(char *out, int sz, ap_file *f) {
    int o = 0;
    while (o < sz - 1) {
        if (f->pos >= f->len) {
            ssize_t n = read(f->fd, f->buf, sizeof(f->buf));
            if (n <= 0) break;
            f->len = (int)n; f->pos = 0;
        }
        char c = f->buf[f->pos++];
        out[o++] = c;
        if (c == '\n') break;
    }
    if (o == 0) return NULL;
    out[o] = 0;
    return out;
}
static void ap_fclose(ap_file *f) {
    if (!f) return;
    close(f->fd); f->inuse = 0;
}

static void dump_file(const char *path, int max_lines) {
    ap_file *f = ap_fopen_r(path);
    if (!f) { logf_("cat %s absent (%s)", path, strerror(errno)); return; }
    char line[512]; int n = 0;
    while (n < max_lines && ap_fgets(line, sizeof(line), f)) {
        line[strcspn(line, "\n")] = 0;
        logf_("%s| %s", path, line);
        n++;
    }
    ap_fclose(f);
    if (n == 0) logf_("%s empty", path);
}
static int exists_path(const char *path) {
    struct stat st;
    return lstat(path, &st) == 0;
}
static int read_first_line(const char *path, char *buf, size_t sz) {
    int fd = open(path, O_RDONLY);
    if (fd < 0) return -1;
    ssize_t n = read(fd, buf, sz - 1);
    close(fd);
    if (n < 0) return -1;
    buf[n] = 0;
    buf[strcspn(buf, "\n")] = 0;
    return 0;
}
/* ELF class: 1=32-bit, 2=64-bit, 0=unreadable/not ELF. */
static int elf_class(const char *path, int *machine) {
    unsigned char h[20] = {0};
    int fd = open(path, O_RDONLY);
    if (fd < 0) return 0;
    ssize_t n = read(fd, h, sizeof(h));
    close(fd);
    if (n < 20 || memcmp(h, "\177ELF", 4) != 0) return 0;
    if (machine) *machine = h[18] | (h[19] << 8);
    return h[4];
}

/* List dir entries whose name contains any needle (NULL = all). */
static int list_matching_cap(const char *dir, const char *const *needles,
                             int cap) {
    ap_dir *d = ap_opendir(dir);
    if (!d) { logf_("ls %s absent (%s)", dir, strerror(errno)); return 0; }
    int hits = 0, total = 0; struct dirent *e;
    while ((e = ap_readdir(d)) != NULL) {
        if (e->d_name[0] == '.') continue;
        total++;
        if (needles && !contains_any(e->d_name, needles)) continue;
        if (hits < cap) {
            char path[1024]; struct stat st;
            snprintf(path, sizeof(path), "%s/%s", dir, e->d_name);
            int ok = stat(path, &st) == 0;
            logf_("ls %s size=%lld mode=%o", path,
                  ok ? (long long)st.st_size : -1LL,
                  ok ? (st.st_mode & 07777) : 0);
        }
        hits++;
    }
    ap_closedir(d);
    if (!hits) logf_("ls %s no matching entries (total=%d)", dir, total);
    else if (hits > cap)
        logf_("ls %s ... %d matching truncated at %d (total=%d)",
              dir, hits, cap, total);
    else logf_("ls %s matching=%d total=%d", dir, hits, total);
    return hits;
}
static int list_matching(const char *dir, const char *const *needles) {
    return list_matching_cap(dir, needles, 60);
}

/* Grep a file for any needle; returns matching lines logged. */
static int grep_file_multi(const char *path, const char *const *needles,
                           int max_lines) {
    ap_file *f = ap_fopen_r(path);
    if (!f) return 0;
    char line[1024]; int n = 0;
    while (n < max_lines && ap_fgets(line, sizeof(line), f)) {
        if (!contains_any(line, needles)) continue;
        line[strcspn(line, "\n")] = 0;
        logf_("grep %s| %.300s", path, line);
        n++;
    }
    ap_fclose(f);
    return n;
}
static void grep_file(const char *path, const char *needle, int max_lines) {
    const char *nd[] = { needle, NULL };
    grep_file_multi(path, nd, max_lines);
}

static int g_snd_nodes, g_mixer_ctls, g_route_set, g_pcm_dev = -1;
static int g_pcm_card = -1, g_pcm_write_rc = -999, g_hal_alive;
static unsigned long long g_pcm_frames;
static int g_card_before = -1, g_card_after = -1, g_hal_elf;
static int g_ko_candidates, g_insmod_ok, g_insmod_fail, g_fw_staged;
static int g_dmesg_hits, g_hal_spawned;
/* media10 machine-driver verdict state. drv_* = driver dir present
 * in /sys/bus/platform/drivers (-1 unknown, 0 absent, 1 present);
 * bind_*_errno = errno of the ordered bind experiment (0 = bound
 * or already bound, -1 = not attempted); deferred_audio = audio
 * lines in devices_deferred (-1 = file absent); rsv_adsp =
 * reserved-memory node matching adsp/scp (-1 unknown); mblock_null
 * = "adsp_get_reserve_mblock va_start is NULL" dmesg hits. */
static int g_drv_machine = -1, g_drv_adsp_core0 = -1;
static int g_drv_snd_dsp = -1, g_drv_sram = -1;
static int g_bind_sound_errno = -1, g_bind_adsp_errno = -1;
static int g_bind_snd_dsp_errno = -1, g_bind_sram_errno = -1;
static int g_deferred_audio = -1, g_rsv_adsp = -1, g_mblock_null;
/* media11 LK-injection verdict state. lk_load = live-DT
 * adsp_common "load" prop value (-1 absent/unreadable, else the
 * u32); lk_sysram = adsp_core0 "sysram" prop present+nonzero
 * (0 absent/zero, 1 present, -1 unknown); tfa_bound = tfa9894
 * i2c device bound to a driver (0 no, 1 yes, -1 not found);
 * usb_audio_drv = snd-usb-audio driver dir present;
 * machine_fail/adsp_disable = dmesg hit counts for
 * "snd_soc_register_card fail" / "adsp disable". */
static int g_lk_load = -1, g_lk_sysram = -1, g_tfa_bound = -1;
static int g_usb_audio_drv = -1, g_machine_fail, g_adsp_disable;

/* media24: /proc/asound/cards card lines start with a SPACE then
 * the index (" 0 [mt6853mt6359 ]: ..."), so counting lines whose
 * first char is a digit always yielded 0 on PD2031 (run_0_f3ac.log:
 * card present, sys_cards=1, probe card_before=0, route/tone
 * skipped). Skip leading blanks, require digit + space/bracket. */
static int card_line_is_card(const char *line) {
    while (*line == ' ' || *line == '\t') line++;
    if (*line < '0' || *line > '9') return 0;
    while (*line >= '0' && *line <= '9') line++;
    return *line == ' ' || *line == '\t' || *line == '[';
}
static int sys_card_count(void) {
    ap_dir *d = ap_opendir("/sys/class/sound");
    if (!d) return -1;
    int n = 0; struct dirent *e;
    while ((e = ap_readdir(d)) != NULL)
        if (!strncmp(e->d_name, "card", 4) &&
            e->d_name[4] >= '0' && e->d_name[4] <= '9') n++;
    ap_closedir(d);
    return n;
}
/* Number of ALSA cards; -1 only if both proc and sysfs unreadable.
 * sysfs fallback: /sys/class/sound/card<N> is authoritative even if
 * proc parsing ever regresses again. */
static int card_count(void) {
    int sys_n = sys_card_count();
    ap_file *f = ap_fopen_r("/proc/asound/cards");
    if (!f) return sys_n;
    char line[512]; int n = 0;
    while (ap_fgets(line, sizeof(line), f))
        if (card_line_is_card(line)) n++;
    ap_fclose(f);
    return n > sys_n ? n : sys_n;
}
static void dump_cards(const char *label) {
    logf_("cards[%s] proc_cards=%d sys_cards=%d elapsed=%lld ms", label,
          card_count(), sys_card_count(), elapsed_ms());
    dump_file("/proc/asound/cards", 10);
    dump_file("/proc/asound/pcm", 20);
}
/* Poll up to wait_ms for a card to appear; returns final count. */
static int wait_card(int wait_ms, const char *label) {
    long long t0 = now_ms();
    for (;;) {
        int c = card_count();
        if (c > 0) {
            logf_("wait_card[%s] card appeared count=%d after %lld ms",
                  label, c, now_ms() - t0);
            return c;
        }
        if (now_ms() - t0 >= wait_ms) {
            logf_("wait_card[%s] still no card after %lld ms (count=%d)",
                  label, now_ms() - t0, c);
            return c;
        }
        usleep(200000);
    }
}
static int on_device(void) {
    int fd = open("/vendor/etc", O_RDONLY | O_DIRECTORY);
    if (fd < 0) return 0;
    close(fd);
    return 1;
}

static void inventory_userspace(void) {
    static const char *audio_needles[] = { "audio", NULL };
    static const char *lib_needles[] = { "tinyalsa", "libalsa", "opensles",
                                         "aaudio", "audioutils", NULL };
    g_snd_nodes = list_matching("/dev/snd", NULL);
    dump_file("/proc/asound/cards", 20);
    dump_file("/proc/asound/pcm", 30);
    dump_file("/proc/asound/devices", 30);
    dump_file("/proc/asound/version", 3);
    list_matching("/sys/class/sound", NULL);
    list_matching("/vendor/lib64/hw", audio_needles);
    list_matching("/vendor/lib/hw", audio_needles);
    list_matching("/vendor/bin/hw", audio_needles);
    list_matching_cap("/vendor/lib64", lib_needles, 20);
    list_matching_cap("/mnt/system/system/lib64", lib_needles, 20);
    list_matching_cap("/product/lib64", lib_needles, 20);
    static const char *etc_needles[] = { "mixer", "audio", NULL };
    list_matching_cap("/vendor/etc", etc_needles, 40);
    ap_dir *d = ap_opendir("/vendor/etc");
    if (d) {
        struct dirent *e;
        while ((e = ap_readdir(d)) != NULL) {
            if (!strcasestr(e->d_name, "mixer_paths")) continue;
            char path[1024];
            snprintf(path, sizeof(path), "/vendor/etc/%s", e->d_name);
            grep_file(path, "speaker", 40);
        }
        ap_closedir(d);
    }
    grep_file("/vendor/etc/vintf/manifest.xml", "audio", 20);
    grep_file("/vendor/etc/audio_policy_configuration.xml", "speaker", 20);
}

/* ---- kernel-side inventory -------------------------------------- */

static const char *const kModuleDirs[] = {
    "/vendor/lib/modules", "/vendor/lib64/modules", "/lib/modules",
    "/system/lib/modules", "/odm/lib/modules",
    "/vendor_dlkm/lib/modules", "/system_dlkm/lib/modules", NULL
};
static const char *const kFwDirs[] = {
    "/vendor/firmware", "/lib/firmware", "/etc/firmware",
    "/odm/firmware", "/system/etc/firmware", NULL
};

/* Matching platform devices, remembered for the bind retry. */
#define MAX_PLAT 24
static char g_plat[MAX_PLAT][256];
static int g_plat_n;

static void scan_bus_devices(const char *busdir, int remember) {
    ap_dir *d = ap_opendir(busdir);
    if (!d) {
        logf_("ls %s absent (%s)", busdir, strerror(errno));
        return;
    }
    int hits = 0, total = 0; struct dirent *e;
    while ((e = ap_readdir(d)) != NULL) {
        if (e->d_name[0] == '.') continue;
        total++;
        if (!contains_any(e->d_name, kAudioNeedles)) continue;
        hits++;
        if (hits > 40) continue;
        char path[1024], link[512] = {0}, modalias[256] = {0};
        char compat[256] = {0};
        snprintf(path, sizeof(path), "%s/%s/driver", busdir, e->d_name);
        ssize_t ln = readlink(path, link, sizeof(link) - 1);
        if (ln > 0) link[ln] = 0; else snprintf(link, sizeof(link), "NONE");
        snprintf(path, sizeof(path), "%s/%s/modalias", busdir, e->d_name);
        read_first_line(path, modalias, sizeof(modalias));
        snprintf(path, sizeof(path), "%s/%s/of_node/compatible",
                 busdir, e->d_name);
        int fd = open(path, O_RDONLY);
        if (fd >= 0) {
            ssize_t n = read(fd, compat, sizeof(compat) - 1);
            close(fd);
            if (n > 0) {
                compat[n] = 0;
                for (ssize_t i = 0; i < n; i++)
                    if (!compat[i]) compat[i] = ',';
            }
        }
        const char *drv = strrchr(link, '/');
        logf_("dev %s/%s driver=%s modalias=%s compatible=%s", busdir,
              e->d_name, drv ? drv + 1 : link,
              modalias[0] ? modalias : "-", compat[0] ? compat : "-");
        if (remember && g_plat_n < MAX_PLAT)
            snprintf(g_plat[g_plat_n++], 256, "%s", e->d_name);
    }
    ap_closedir(d);
    logf_("dev %s matching=%d total=%d", busdir, hits, total);
}

/* ---- media10: machine-driver inventory -------------------------- */

/* Write val to a sysfs file; log label + errno. Returns 0 or errno. */
static int write_sysfs_logged(const char *label, const char *path,
                              const char *val) {
    int fd = open(path, O_WRONLY);
    if (fd < 0) {
        int e = errno;
        logf_("%s open %s FAILED errno=%d %s", label, path, e,
              strerror(e));
        return e;
    }
    ssize_t w = write(fd, val, strlen(val));
    int e = errno;
    close(fd);
    logf_("%s write %s <- '%s' rc=%zd errno=%d %s", label, path, val, w,
          w < 0 ? e : 0, w < 0 ? strerror(e) : "ok");
    return w < 0 ? e : 0;
}
static int driver_present(const char *name) {
    char path[512];
    snprintf(path, sizeof(path), "/sys/bus/platform/drivers/%s", name);
    return exists_path(path) ? 1 : 0;
}
/* Bound driver basename for a platform device; 1 if bound. */
static int bound_driver_name(const char *dev, char *buf, size_t sz) {
    char path[512], link[512] = {0};
    snprintf(path, sizeof(path), "/sys/bus/platform/devices/%s/driver",
             dev);
    ssize_t ln = readlink(path, link, sizeof(link) - 1);
    if (ln <= 0) { snprintf(buf, sz, "NONE"); return 0; }
    link[ln] = 0;
    const char *base = strrchr(link, '/');
    snprintf(buf, sz, "%s", base ? base + 1 : link);
    return 1;
}

/* (1) Which audio-ish platform drivers exist in-kernel at all.
 * Media9 bind writes proved mt6853-mt6359/adsp_core0/snd_audio_dsp
 * dirs exist (errno19 came from match/probe, not a missing bind
 * file); this lists them directly with bound-device counts. */
static void list_platform_drivers(void) {
    static const char *const nd[] = {
        "audio", "sound", "adsp", "scp", "afe", "codec", "snd",
        "mt6359", "sram", NULL
    };
    ap_dir *d = ap_opendir("/sys/bus/platform/drivers");
    if (!d) {
        logf_("drivers /sys/bus/platform/drivers absent (%s)",
              strerror(errno));
        return;
    }
    int hits = 0, total = 0; struct dirent *e;
    while ((e = ap_readdir(d)) != NULL) {
        if (e->d_name[0] == '.') continue;
        total++;
        if (!contains_any(e->d_name, nd)) continue;
        hits++;
        if (hits > 60) continue;
        /* Count bound devices: symlink entries in the driver dir. */
        char dpath[512];
        snprintf(dpath, sizeof(dpath), "/sys/bus/platform/drivers/%s",
                 e->d_name);
        ap_dir *dd = ap_opendir(dpath);
        int bound = 0;
        if (dd) {
            struct dirent *de;
            while ((de = ap_readdir(dd)) != NULL) {
                if (de->d_name[0] == '.') continue;
                char p[1024]; struct stat st;
                snprintf(p, sizeof(p), "%s/%s", dpath, de->d_name);
                if (lstat(p, &st) == 0 && S_ISLNK(st.st_mode)) bound++;
            }
            ap_closedir(dd);
        }
        logf_("driver %s present bound_devices=%d", e->d_name, bound);
        /* Only an audio-ish sram driver counts; an unrelated
         * *sram* driver must never be override-forced later. */
        if (name_has(e->d_name, "sram") &&
            (name_has(e->d_name, "audio") || name_has(e->d_name, "afe") ||
             name_has(e->d_name, "adsp")) && g_drv_sram < 1)
            g_drv_sram = 1;
    }
    ap_closedir(d);
    logf_("drivers matching=%d total=%d", hits, total);
    static const char *const cand[] = {
        "mt6853-mt6359", "mt6359-sound", "adsp_core0", "adsp_core_0",
        "snd_audio_dsp", "audio_sram", "mt6853-audio", "adsp_common",
        "scp", "mt6359-misc", "mt6359-regulator", NULL
    };
    for (int i = 0; cand[i]; i++)
        logf_("driver-candidate %s present=%d", cand[i],
              driver_present(cand[i]));
    g_drv_machine = driver_present("mt6853-mt6359");
    g_drv_adsp_core0 = driver_present("adsp_core0") ||
                       driver_present("adsp_core_0");
    g_drv_snd_dsp = driver_present("snd_audio_dsp");
    if (g_drv_sram < 0) g_drv_sram = driver_present("audio_sram");
    logf_("driver-summary machine_mt6853-mt6359=%d adsp_core0=%d "
          "snd_audio_dsp=%d audio_sram=%d", g_drv_machine,
          g_drv_adsp_core0, g_drv_snd_dsp, g_drv_sram);
}

/* (2) debugfs: mount only if asoc is also missing (mounting over a
 * live debugfs would hide it); then devices_deferred + asoc files.
 * Media9: asoc/{platforms,dais,codecs} existed (debugfs mounted)
 * but devices_deferred did not -- contents were never dumped. */
static void debugfs_dump(const char *label) {
    static const char *const nd[] = { "debugfs", NULL };
    grep_file_multi("/proc/mounts", nd, 4);
    int have_asoc = exists_path("/sys/kernel/debug/asoc");
    int have_def = exists_path("/sys/kernel/debug/devices_deferred");
    logf_("debugfs[%s] asoc_present=%d devices_deferred_present=%d",
          label, have_asoc, have_def);
    if (!have_asoc && !have_def && on_device() &&
        !env_off("WPE_AUDIO_PROBE_INIT")) {
        mkdir("/sys/kernel/debug", 0755);
        if (mount("debugfs", "/sys/kernel/debug", "debugfs", 0,
                  NULL) == 0) {
            logf_("debugfs[%s] mount debugfs on /sys/kernel/debug OK",
                  label);
        } else {
            logf_("debugfs[%s] mount debugfs FAILED errno=%d %s",
                  label, errno, strerror(errno));
        }
        have_asoc = exists_path("/sys/kernel/debug/asoc");
        have_def = exists_path("/sys/kernel/debug/devices_deferred");
        logf_("debugfs[%s] after mount asoc_present=%d "
              "devices_deferred_present=%d", label, have_asoc,
              have_def);
    }
    if (have_def) {
        int n = grep_file_multi("/sys/kernel/debug/devices_deferred",
                                kAudioNeedles, 40);
        if (n > g_deferred_audio) g_deferred_audio = n;
        logf_("deferred[%s] audio_lines=%d", label, n);
        dump_file("/sys/kernel/debug/devices_deferred", 40);
    } else {
        logf_("deferred[%s] devices_deferred absent (errno=%d %s) -- "
              "no deferred list exposed; not proof of no deferral",
              label, errno, strerror(errno));
    }
    list_matching_cap("/sys/kernel/debug/asoc", NULL, 30);
    dump_file("/sys/kernel/debug/asoc/platforms", 40);
    dump_file("/sys/kernel/debug/asoc/codecs", 40);
    dump_file("/sys/kernel/debug/asoc/dais", 60);
    static const char *const devs[] = {
        "sound", "snd_audio_dsp", "10800000.adsp_core0",
        "11212000.audio_sram", NULL
    };
    for (int i = 0; devs[i]; i++) {
        char path[512], buf[128] = {0};
        snprintf(path, sizeof(path),
                 "/sys/bus/platform/devices/%s/waiting_for_supplier",
                 devs[i]);
        if (read_first_line(path, buf, sizeof(buf)) == 0)
            logf_("supplier %s waiting_for_supplier='%s'", devs[i],
                  buf);
    }
}

/* (3) Device tree: sound / adsp_core0 / snd_audio_dsp nodes via
 * each device's of_node symlink, prop dump (strings vs BE u32
 * cells), phandle targets resolved by a bounded /proc/device-tree
 * scan, __symbols__ audio entries, reserved-memory ADSP region. */
#define MAX_WANT_PHANDLE 32
static unsigned g_want_phandle[MAX_WANT_PHANDLE];
static int g_want_phandle_n;
static void want_phandle(unsigned v) {
    if (!v || v == 0xffffffffu) return;
    for (int i = 0; i < g_want_phandle_n; i++)
        if (g_want_phandle[i] == v) return;
    if (g_want_phandle_n < MAX_WANT_PHANDLE)
        g_want_phandle[g_want_phandle_n++] = v;
}
static int dt_prop_read(const char *path, unsigned char *buf, int cap) {
    int fd = open(path, O_RDONLY);
    if (fd < 0) return -1;
    ssize_t n = read(fd, buf, (size_t)cap);
    close(fd);
    return n < 0 ? -1 : (int)n;
}
static void dt_dump_node(const char *path, int depth) {
    ap_dir *d = ap_opendir(path);
    if (!d) {
        logf_("dt %s absent (%s)", path, strerror(errno));
        return;
    }
    logf_("dt node %s", path);
    struct dirent *e; int props = 0, sub = 0;
    while ((e = ap_readdir(d)) != NULL) {
        if (e->d_name[0] == '.') continue;
        char p[1024]; struct stat st;
        snprintf(p, sizeof(p), "%s/%s", path, e->d_name);
        if (lstat(p, &st) != 0) continue;
        if (S_ISDIR(st.st_mode)) {
            sub++;
            if (depth < 1 &&
                (name_has(e->d_name, "dai-link") ||
                 name_has(e->d_name, "link") ||
                 name_has(e->d_name, "component")))
                dt_dump_node(p, depth + 1);
            else
                logf_("dt %s subnode %s", path, e->d_name);
            continue;
        }
        if (++props > 48) continue;
        unsigned char raw[512];
        int n = dt_prop_read(p, raw, (int)sizeof(raw));
        if (n < 0) {
            logf_("dt %s/%s unreadable errno=%d %s", path, e->d_name,
                  errno, strerror(errno));
            continue;
        }
        int printable = n > 0;
        for (int i = 0; i < n; i++)
            if (raw[i] && (raw[i] < 0x20 || raw[i] > 0x7e))
                printable = 0;
        if (printable) {
            char s[512];
            int m = n < (int)sizeof(s) - 1 ? n : (int)sizeof(s) - 1;
            memcpy(s, raw, (size_t)m); s[m] = 0;
            for (int i = 0; i < m; i++) if (!s[i]) s[i] = ',';
            logf_("dt %s/%s str='%s'", path, e->d_name, s);
        } else {
            char cells[384] = {0};
            int ncells = n / 4;
            for (int i = 0; i < ncells && i < 16; i++) {
                unsigned v = ((unsigned)raw[i * 4] << 24) |
                             ((unsigned)raw[i * 4 + 1] << 16) |
                             ((unsigned)raw[i * 4 + 2] << 8) |
                             raw[i * 4 + 3];
                char tmp[32];
                snprintf(tmp, sizeof(tmp), "%s0x%x", i ? " " : "", v);
                strncat(cells, tmp, sizeof(cells) - strlen(cells) - 1);
                /* Reference-looking props feed phandle resolution;
                 * skip the node's own phandle and cell counts. */
                if (depth == 0 && strcmp(e->d_name, "phandle") &&
                    strcmp(e->d_name, "linux,phandle") &&
                    !name_has(e->d_name, "cells") &&
                    strcmp(e->d_name, "reg"))
                    want_phandle(v);
            }
            logf_("dt %s/%s cells[%d]=%s%s", path, e->d_name, ncells,
                  cells, ncells > 16 ? " ..." : "");
        }
    }
    ap_closedir(d);
    logf_("dt %s props=%d subnodes=%d", path, props, sub);
}
/* Bounded iterative phandle -> node scan of /proc/device-tree. */
static void dt_resolve_phandles(void) {
    if (!g_want_phandle_n) {
        logf_("dt phandle resolve: no reference cells collected");
        return;
    }
    static char stack[96][512];
    static char names[64][128];
    int sp = 0, visited = 0, resolved = 0;
    snprintf(stack[sp++], 512, "/proc/device-tree");
    while (sp > 0 && visited < 4000) {
        char cur[512];
        snprintf(cur, sizeof(cur), "%s", stack[--sp]);
        visited++;
        char p[1024];
        snprintf(p, sizeof(p), "%s/phandle", cur);
        unsigned char raw[4];
        if (dt_prop_read(p, raw, 4) == 4) {
            unsigned v = ((unsigned)raw[0] << 24) |
                         ((unsigned)raw[1] << 16) |
                         ((unsigned)raw[2] << 8) | raw[3];
            for (int i = 0; i < g_want_phandle_n; i++) {
                if (g_want_phandle[i] != v) continue;
                char compat[256] = {0}, status[64] = {0};
                snprintf(p, sizeof(p), "%s/compatible", cur);
                int n = dt_prop_read(p, (unsigned char *)compat,
                                     (int)sizeof(compat) - 1);
                if (n > 0) {
                    compat[n] = 0;
                    for (int k = 0; k < n; k++)
                        if (!compat[k]) compat[k] = ',';
                }
                snprintf(p, sizeof(p), "%s/status", cur);
                read_first_line(p, status, sizeof(status));
                logf_("dt phandle 0x%x -> %s compatible=%s status=%s",
                      v, cur, compat[0] ? compat : "-",
                      status[0] ? status : "(absent=okay)");
                resolved++;
            }
        }
        ap_dir *d = ap_opendir(cur);
        if (!d) continue;
        int nn = 0; struct dirent *e;
        while ((e = ap_readdir(d)) != NULL && nn < 64) {
            if (e->d_name[0] == '.') continue;
            char sub[1024]; struct stat st;
            snprintf(sub, sizeof(sub), "%s/%s", cur, e->d_name);
            if (lstat(sub, &st) == 0 && S_ISDIR(st.st_mode))
                snprintf(names[nn++], 128, "%s", e->d_name);
        }
        ap_closedir(d);
        for (int i = 0; i < nn && sp < 96; i++)
            snprintf(stack[sp++], 512, "%s/%s", cur, names[i]);
    }
    logf_("dt phandle resolve visited=%d wanted=%d resolved=%d",
          visited, g_want_phandle_n, resolved);
}
static void dt_inventory(void) {
    if (!exists_path("/proc/device-tree")) {
        logf_("dt /proc/device-tree absent (%s)", strerror(errno));
        return;
    }
    /* __symbols__ audio-ish label -> path. */
    ap_dir *d = ap_opendir("/proc/device-tree/__symbols__");
    if (d) {
        struct dirent *e; int hits = 0;
        while ((e = ap_readdir(d)) != NULL) {
            if (e->d_name[0] == '.') continue;
            if (!contains_any(e->d_name, kAudioNeedles)) continue;
            char p[1024], v[512] = {0};
            snprintf(p, sizeof(p), "/proc/device-tree/__symbols__/%s",
                     e->d_name);
            read_first_line(p, v, sizeof(v));
            if (++hits <= 30)
                logf_("dt symbol %s -> %s", e->d_name, v);
        }
        ap_closedir(d);
        logf_("dt symbols audio_matching=%d", hits);
    } else {
        logf_("dt __symbols__ absent (%s)", strerror(errno));
    }
    /* Exact nodes via of_node symlinks of the devices in question. */
    static const char *const devs[] = {
        "sound", "snd_audio_dsp", "10800000.adsp_core0",
        "11212000.audio_sram", "mt6359_snd",
        "11210000.mt6853-afe-pcm", "1080b000.adsp_common", NULL
    };
    for (int i = 0; devs[i]; i++) {
        char p[512], link[512] = {0}, dtpath[512] = {0};
        snprintf(p, sizeof(p), "/sys/bus/platform/devices/%s/of_node",
                 devs[i]);
        ssize_t ln = readlink(p, link, sizeof(link) - 1);
        if (ln > 0) {
            link[ln] = 0;
            logf_("dt dev %s of_node -> %s", devs[i], link);
            const char *base = strstr(link, "devicetree/base");
            if (base)
                snprintf(dtpath, sizeof(dtpath), "/proc/device-tree%s",
                         base + strlen("devicetree/base"));
        } else {
            logf_("dt dev %s of_node absent errno=%d %s, searching "
                  "DT by name", devs[i], errno, strerror(errno));
        }
        if (!dtpath[0]) {
            /* Fallback: node named <base> or <base>@<addr> at DT
             * top level or under soc*. Dev "10800000.adsp_core0"
             * -> base "adsp_core0". */
            const char *base = strrchr(devs[i], '.');
            base = base ? base + 1 : devs[i];
            static const char *const roots[] = {
                "/proc/device-tree", "/proc/device-tree/soc", NULL
            };
            for (int r = 0; roots[r] && !dtpath[0]; r++) {
                ap_dir *rd2 = ap_opendir(roots[r]);
                if (!rd2) continue;
                struct dirent *e;
                while ((e = ap_readdir(rd2)) != NULL) {
                    size_t bl = strlen(base);
                    if (!strncmp(e->d_name, base, bl) &&
                        (e->d_name[bl] == 0 || e->d_name[bl] == '@')) {
                        snprintf(dtpath, sizeof(dtpath), "%s/%s",
                                 roots[r], e->d_name);
                        break;
                    }
                    /* soc@... container at top level: one level. */
                    if (r == 0 && !strncmp(e->d_name, "soc", 3)) {
                        char sub[512];
                        snprintf(sub, sizeof(sub),
                                 "/proc/device-tree/%s/%s", e->d_name,
                                 base);
                        if (exists_path(sub)) {
                            snprintf(dtpath, sizeof(dtpath), "%s",
                                     sub);
                            break;
                        }
                        ap_dir *sd = ap_opendir((snprintf(
                            sub, sizeof(sub), "/proc/device-tree/%s",
                            e->d_name), sub));
                        if (!sd) continue;
                        struct dirent *se;
                        while ((se = ap_readdir(sd)) != NULL) {
                            if (!strncmp(se->d_name, base, bl) &&
                                (se->d_name[bl] == 0 ||
                                 se->d_name[bl] == '@')) {
                                snprintf(dtpath, sizeof(dtpath),
                                         "%s/%s", sub, se->d_name);
                                break;
                            }
                        }
                        ap_closedir(sd);
                        if (dtpath[0]) break;
                    }
                }
                ap_closedir(rd2);
            }
            if (dtpath[0])
                logf_("dt dev %s node found by name: %s", devs[i],
                      dtpath);
            else
                logf_("dt dev %s node NOT found by name (base=%s)",
                      devs[i], base);
        }
        if (dtpath[0]) dt_dump_node(dtpath, 0);
    }
    dt_resolve_phandles();
    /* (5) reserved-memory: ADSP mblock source. */
    g_rsv_adsp = 0;
    ap_dir *rd = ap_opendir("/proc/device-tree/reserved-memory");
    if (!rd) {
        logf_("dt reserved-memory absent (%s)", strerror(errno));
        g_rsv_adsp = -1;
        return;
    }
    struct dirent *e; int total = 0;
    while ((e = ap_readdir(rd)) != NULL) {
        if (e->d_name[0] == '.') continue;
        total++;
        if (!contains_any(e->d_name, kFwNeedles) &&
            !name_has(e->d_name, "reserve"))
            continue;
        char p[1024];
        snprintf(p, sizeof(p), "/proc/device-tree/reserved-memory/%s",
                 e->d_name);
        struct stat st;
        if (lstat(p, &st) == 0 && S_ISDIR(st.st_mode)) {
            g_rsv_adsp++;
            dt_dump_node(p, 1); /* depth1: no phandle collection */
        } else {
            logf_("dt reserved-memory entry %s (not a node)",
                  e->d_name);
        }
    }
    ap_closedir(rd);
    logf_("dt reserved-memory total_nodes=%d adsp_scp_matching=%d",
          total, g_rsv_adsp);
}

/* (5) misc sub-entries + full firmware listing (media9 needle
 * filter found nothing in /vendor/firmware total=43; the ADSP
 * image may be named outside the needle set or in a subdir). */
static void misc_fw_inventory(void) {
    list_matching_cap("/sys/class/misc/adsp", NULL, 30);
    list_matching_cap("/sys/class/misc/scp", NULL, 30);
    list_matching_cap("/sys/class/misc/audio_ipi", NULL, 30);
    list_matching_cap("/vendor/firmware", NULL, 60);
    ap_dir *d = ap_opendir("/vendor/firmware");
    if (!d) return;
    struct dirent *e; int subdirs = 0;
    while ((e = ap_readdir(d)) != NULL && subdirs < 8) {
        if (e->d_name[0] == '.') continue;
        char p[1024]; struct stat st;
        snprintf(p, sizeof(p), "/vendor/firmware/%s", e->d_name);
        if (lstat(p, &st) != 0 || !S_ISDIR(st.st_mode)) continue;
        subdirs++;
        list_matching_cap(p, NULL, 30);
    }
    ap_closedir(d);
    logf_("firmware /vendor/firmware subdirs_listed=%d", subdirs);
}

/* ---- media11: LK-injection / smartpa / alternate-output checks --
 * MT6853 source (4.14.141, sound/soc/mediatek/mt6853 +
 * drivers/misc/mediatek/adsp/mt6853): adsp_common probe reads DT
 * "load" (is_adsp_load), adsp_core0 probe reads DT "sysram"/
 * "sysram_size" and returns -ENODEV when zero. Neither prop is in
 * the base DTB; LK injects them in normal boot after loading the
 * ADSP image, and does not in recovery. Without them:
 * adsp_core0 never probes -> adsp_platform_init() returns early
 * -> adsp_init_reserve_memory() never runs -> reserve mblocks
 * stay NULL -> snd_audio_dsp probe registers DAIs then fails
 * -ENODEV -> machine card registration fails. These checks prove
 * or refute that chain on the live DT. */
static int dt_prop_u32(const char *path, unsigned *out) {
    unsigned char raw[4];
    int n = dt_prop_read(path, raw, 4);
    if (n != 4) return -1;
    *out = ((unsigned)raw[0] << 24) | ((unsigned)raw[1] << 16) |
           ((unsigned)raw[2] << 8) | raw[3];
    return 0;
}
/* Resolve a platform device's of_node to a /proc/device-tree path
 * (same link shape dt_inventory parses). Returns 1 on success. */
static int dev_dt_path(const char *dev, char *out, size_t sz) {
    char p[512], link[512] = {0};
    snprintf(p, sizeof(p), "/sys/bus/platform/devices/%s/of_node", dev);
    ssize_t ln = readlink(p, link, sizeof(link) - 1);
    if (ln <= 0) return 0;
    link[ln] = 0;
    const char *base = strstr(link, "devicetree/base");
    if (!base) return 0;
    snprintf(out, sz, "/proc/device-tree%s",
             base + strlen("devicetree/base"));
    return 1;
}
static void lk_injection_check(void) {
    char node[512], prop[1024];
    unsigned v = 0;
    if (dev_dt_path("1080b000.adsp_common", node, sizeof(node))) {
        snprintf(prop, sizeof(prop), "%s/load", node);
        if (dt_prop_u32(prop, &v) == 0) {
            g_lk_load = (int)v;
            logf_("lk adsp_common load=%u (LK injected ADSP image)",
                  v);
        } else {
            g_lk_load = 0;
            logf_("lk adsp_common load prop ABSENT at %s -- LK did "
                  "not load ADSP (recovery boot); is_adsp_load()=0",
                  prop);
        }
    } else {
        logf_("lk adsp_common of_node unresolved; load unknown");
    }
    if (dev_dt_path("10800000.adsp_core0", node, sizeof(node))) {
        unsigned sysram = 0, sysram_size = 0;
        char prop2[1024];
        snprintf(prop, sizeof(prop), "%s/sysram", node);
        snprintf(prop2, sizeof(prop2), "%s/sysram_size", node);
        int have_a = dt_prop_u32(prop, &sysram) == 0;
        int have_b = dt_prop_u32(prop2, &sysram_size) == 0;
        g_lk_sysram = (have_a && have_b && sysram && sysram_size)
                          ? 1 : 0;
        logf_("lk adsp_core0 sysram present=%d value=0x%x "
              "sysram_size present=%d value=0x%x -> core probe %s",
              have_a, sysram, have_b, sysram_size,
              g_lk_sysram ? "can pass" : "returns -ENODEV");
        /* Base DT carries "system" <0 0x56000000 0 0x900000>: the
         * DRAM window LK loads the ADSP image into and then
         * mirrors into sysram/sysram_size. Dump it for the record. */
        unsigned char raw[16];
        snprintf(prop, sizeof(prop), "%s/system", node);
        int n = dt_prop_read(prop, raw, (int)sizeof(raw));
        if (n == 16) {
            unsigned c[4];
            for (int i = 0; i < 4; i++)
                c[i] = ((unsigned)raw[i * 4] << 24) |
                       ((unsigned)raw[i * 4 + 1] << 16) |
                       ((unsigned)raw[i * 4 + 2] << 8) | raw[i * 4 + 3];
            logf_("lk adsp_core0 system cells=0x%x 0x%x 0x%x 0x%x",
                  c[0], c[1], c[2], c[3]);
        } else {
            logf_("lk adsp_core0 system prop absent/short n=%d", n);
        }
    } else {
        logf_("lk adsp_core0 of_node unresolved; sysram unknown");
    }
    /* Speaker-codec link target: base DT sound-dai points at the
     * disabled mediatek,speaker_amp; dtbo adds nxp,tfa9894 on
     * i2c8. Which one the live DT names decides the codec link. */
    if (dev_dt_path("sound", node, sizeof(node))) {
        snprintf(prop, sizeof(prop),
                 "%s/mediatek,speaker-codec/sound-dai", node);
        unsigned ph = 0;
        if (dt_prop_u32(prop, &ph) == 0) {
            logf_("lk sound speaker-codec sound-dai phandle=0x%x "
                  "(see dt phandle resolution above)", ph);
            want_phandle(ph);
        } else {
            logf_("lk sound speaker-codec/sound-dai absent at %s",
                  prop);
        }
    }
}
/* All i2c devices with name/modalias/driver: media9 needle scan
 * matched 0/36 because "tfa9894" was not a needle and device
 * names are bus addresses. SmartPA bound or not is a card-link
 * input, so list everything (bounded). */
static void i2c_inventory_all(void) {
    ap_dir *d = ap_opendir("/sys/bus/i2c/devices");
    if (!d) {
        logf_("i2c /sys/bus/i2c/devices absent (%s)", strerror(errno));
        return;
    }
    int total = 0; struct dirent *e;
    while ((e = ap_readdir(d)) != NULL) {
        if (e->d_name[0] == '.') continue;
        total++;
        if (total > 48) continue;
        char path[1024], name[128] = {0}, modalias[256] = {0};
        char link[512] = {0};
        snprintf(path, sizeof(path), "/sys/bus/i2c/devices/%s/name",
                 e->d_name);
        read_first_line(path, name, sizeof(name));
        snprintf(path, sizeof(path),
                 "/sys/bus/i2c/devices/%s/modalias", e->d_name);
        read_first_line(path, modalias, sizeof(modalias));
        snprintf(path, sizeof(path), "/sys/bus/i2c/devices/%s/driver",
                 e->d_name);
        ssize_t ln = readlink(path, link, sizeof(link) - 1);
        const char *drv = "NONE";
        if (ln > 0) {
            link[ln] = 0;
            const char *b = strrchr(link, '/');
            drv = b ? b + 1 : link;
        }
        logf_("i2c %s name=%s modalias=%s driver=%s", e->d_name,
              name[0] ? name : "-", modalias[0] ? modalias : "-", drv);
        if (name_has(name, "tfa98") || name_has(modalias, "tfa98") ||
            name_has(name, "speaker"))
            g_tfa_bound = (ln > 0) ? 1 : 0;
    }
    ap_closedir(d);
    logf_("i2c total=%d tfa_bound=%d", total, g_tfa_bound);
}
/* Alternate outputs + kernel-symbol evidence: USB audio driver
 * presence (CONFIG_SND_USB_AUDIO=y in the stock config), BT
 * audio nodes, /proc/config.gz + /proc/kallsyms readability and
 * the exact probe symbols, adsp/scp firmware partitions. */
static void alternate_outputs_check(void) {
    g_usb_audio_drv =
        exists_path("/sys/bus/usb/drivers/snd-usb-audio") ? 1 : 0;
    logf_("alt usb snd-usb-audio driver present=%d", g_usb_audio_drv);
    list_matching_cap("/sys/bus/usb/devices", NULL, 20);
    struct stat st;
    if (stat("/proc/config.gz", &st) == 0)
        logf_("alt /proc/config.gz present size=%lld",
              (long long)st.st_size);
    else
        logf_("alt /proc/config.gz absent (%s)", strerror(errno));
    static const char *const syms[] = {
        "adsp_core_drv_probe", "mt6853_mt6359_dev_probe",
        "dai_dsp_register", "is_adsp_load",
        "adsp_init_reserve_memory", "adsp_get_reserve_mblock", NULL
    };
    ap_file *f = ap_fopen_r("/proc/kallsyms");
    if (!f) {
        logf_("alt /proc/kallsyms absent (%s)", strerror(errno));
    } else {
        char line[512]; long total = 0; int hits = 0;
        while (ap_fgets(line, sizeof(line), f)) {
            total++;
            if (!contains_any(line, syms)) continue;
            hits++;
            if (hits <= 12) {
                line[strcspn(line, "\n")] = 0;
                logf_("alt kallsyms| %.160s", line);
            }
        }
        ap_fclose(f);
        logf_("alt kallsyms total=%ld probe_symbol_hits=%d", total,
              hits);
    }
    static const char *const part_nd[] = {
        "adsp", "scp", "tinysys", "audio", "tee", "dsp", NULL
    };
    list_matching_cap("/dev/block/by-name", part_nd, 30);
}

static void inventory_kernel(void) {
    /* Module dirs: total .ko, audio-matching .ko, load/dep evidence. */
    for (int i = 0; kModuleDirs[i]; i++) {
        const char *dir = kModuleDirs[i];
        ap_dir *d = ap_opendir(dir);
        if (!d) {
            logf_("modules %s absent (%s)", dir, strerror(errno));
            continue;
        }
        int ko = 0, hits = 0; struct dirent *e;
        while ((e = ap_readdir(d)) != NULL) {
            if (!strstr(e->d_name, ".ko")) continue;
            ko++;
            if (!contains_any(e->d_name, kKoNeedles)) continue;
            hits++;
            if (hits <= 40) {
                char path[1024]; struct stat st;
                snprintf(path, sizeof(path), "%s/%s", dir, e->d_name);
                logf_("modules %s size=%lld", path,
                      stat(path, &st) == 0 ? (long long)st.st_size : -1LL);
            }
        }
        ap_closedir(d);
        logf_("modules %s ko_total=%d ko_audio=%d", dir, ko, hits);
        char path[1024];
        snprintf(path, sizeof(path), "%s/modules.load", dir);
        if (exists_path(path)) {
            int n = grep_file_multi(path, kKoNeedles, 40);
            logf_("modules %s audio_lines=%d", path, n);
            dump_file(path, 40); /* full load list: usually short */
        }
        snprintf(path, sizeof(path), "%s/modules.dep", dir);
        if (exists_path(path)) {
            int n = grep_file_multi(path, kKoNeedles, 40);
            logf_("modules %s audio_lines=%d", path, n);
        }
        snprintf(path, sizeof(path), "%s/modules.alias", dir);
        if (exists_path(path))
            grep_file_multi(path, kAudioNeedles, 20);
    }
    /* Loaded modules. */
    {
        ap_file *f = ap_fopen_r("/proc/modules");
        if (!f) logf_("cat /proc/modules absent (%s)", strerror(errno));
        else {
            char line[512]; int total = 0, hits = 0;
            while (ap_fgets(line, sizeof(line), f)) {
                total++;
                if (!contains_any(line, kKoNeedles)) continue;
                hits++;
                if (hits <= 40) {
                    line[strcspn(line, "\n")] = 0;
                    logf_("/proc/modules| %.200s", line);
                }
            }
            ap_fclose(f);
            logf_("/proc/modules total=%d audio=%d", total, hits);
        }
    }
    scan_bus_devices("/sys/bus/platform/devices", 1);
    scan_bus_devices("/sys/bus/i2c/devices", 0);
    scan_bus_devices("/sys/bus/spi/devices", 0);
    list_matching_cap("/sys/class/misc", kAudioNeedles, 30);
    list_matching_cap("/dev", kAudioNeedles, 30);
    static const char *const nodes[] = {
        "/dev/audio_ipi", "/dev/audio_scp", "/dev/scp", "/dev/adsp",
        "/dev/adsp_0", "/dev/adsp_1", "/dev/fm", NULL
    };
    for (int i = 0; nodes[i]; i++) {
        struct stat st;
        if (stat(nodes[i], &st) == 0)
            logf_("node %s mode=%o rdev=%u:%u", nodes[i],
                  st.st_mode & 07777, major(st.st_rdev), minor(st.st_rdev));
        else
            logf_("node %s absent (%s)", nodes[i], strerror(errno));
    }
    /* media10: drivers present in-kernel, deferred/ASoC debugfs
     * contents, DT sound/adsp nodes + reserved-memory, misc/fw. */
    list_platform_drivers();
    debugfs_dump("inventory");
    dt_inventory();
    misc_fw_inventory();
    /* media11: LK ADSP-load injection props, smartpa i2c state,
     * alternate outputs / kernel symbols / fw partitions. */
    lk_injection_check();
    dt_resolve_phandles();
    i2c_inventory_all();
    alternate_outputs_check();
    /* Firmware dirs + kernel firmware search path. */
    for (int i = 0; kFwDirs[i]; i++)
        list_matching_cap(kFwDirs[i], kFwNeedles, 40);
    {
        char buf[512] = {0};
        if (read_first_line("/sys/module/firmware_class/parameters/path",
                            buf, sizeof(buf)) == 0)
            logf_("firmware_class path='%s'", buf);
        else
            logf_("firmware_class path unreadable (%s)", strerror(errno));
    }
    dump_file("/proc/cmdline", 2);
}

/* dmesg via syslog(READ_ALL); /dev/kmsg fallback. Logs matching
 * lines after skipping the first skip_matches (for the post-init
 * rescan). Returns total matching lines seen, -1 if unreadable. */
static int dmesg_scan(const char *label, int skip_matches, int cap) {
    static char dmesg_buf[1 << 20];
    size_t capbuf = sizeof(dmesg_buf);
    char *buf = dmesg_buf;
    long n = -1;
#ifdef SYS_syslog
    n = syscall(SYS_syslog, 3 /* SYSLOG_ACTION_READ_ALL */, buf,
                (int)capbuf - 1);
#endif
    if (n < 0) {
        logf_("dmesg[%s] syslog READ_ALL failed errno=%d %s, trying "
              "/dev/kmsg", label, errno, strerror(errno));
        int fd = open("/dev/kmsg", O_RDONLY | O_NONBLOCK);
        if (fd < 0) {
            logf_("dmesg[%s] /dev/kmsg open failed errno=%d %s", label,
                  errno, strerror(errno));
            return -1;
        }
        size_t used = 0;
        for (;;) {
            char rec[2048];
            ssize_t r = read(fd, rec, sizeof(rec) - 1);
            if (r <= 0) break;
            rec[r] = 0;
            char *semi = strchr(rec, ';');
            const char *msg = semi ? semi + 1 : rec;
            size_t ml = strlen(msg);
            if (used + ml + 1 >= capbuf) break;
            memcpy(buf + used, msg, ml);
            used += ml;
            if (used && buf[used - 1] != '\n') buf[used++] = '\n';
        }
        close(fd);
        n = (long)used;
        if (n == 0) {
            logf_("dmesg[%s] /dev/kmsg yielded 0 bytes", label);
            return -1;
        }
    }
    buf[n] = 0;
    int total = 0, logged = 0, mblock = 0;
    int machine_fail = 0, adsp_disable = 0;
    char *save = NULL;
    for (char *line = strtok_r(buf, "\n", &save); line;
         line = strtok_r(NULL, "\n", &save)) {
        if (!contains_any(line, kAudioNeedles) &&
            !name_has(line, "deferred") && !name_has(line, "firmware"))
            continue;
        /* "firmware" alone is too broad: keep it only with an
         * audio-adjacent token on the same line. */
        if (!contains_any(line, kAudioNeedles) &&
            !name_has(line, "deferred"))
            continue;
        /* media10: mt6359 needle flooded media9's 80-line cap with
         * auxadc/gauge/rtc spam, hiding the early sound/adsp probe
         * lines. Those subsystems are not the audio path. */
        if (name_has(line, "auxadc") || name_has(line, "mt6359_gauge") ||
            name_has(line, "spare_register") ||
            name_has(line, "callbacks suppressed"))
            continue;
        if (name_has(line, "adsp_get_reserve_mblock"))
            mblock++;
        if (name_has(line, "snd_soc_register_card fail"))
            machine_fail++;
        if (name_has(line, "adsp disable"))
            adsp_disable++;
        total++;
        if (total <= skip_matches || logged >= cap) continue;
        logf_("dmesg[%s]| %.300s", label, line);
        logged++;
    }
    g_mblock_null = mblock;
    g_machine_fail = machine_fail;
    g_adsp_disable = adsp_disable;
    logf_("dmesg[%s] bytes=%ld matching=%d logged=%d skipped=%d "
          "mblock_null_lines=%d machine_fail_lines=%d "
          "adsp_disable_lines=%d", label, n, total, logged,
          skip_matches, mblock, machine_fail, adsp_disable);
    return total;
}

static void props_dump(void) {
    typedef int (*prop_get_fn)(const char *, char *);
    prop_get_fn get = (prop_get_fn)dlsym(RTLD_DEFAULT,
                                         "__system_property_get");
    static const char *const props[] = {
        "ro.hardware", "ro.board.platform", "ro.build.version.sdk",
        "ro.vendor.build.version.sdk", "ro.hardware.audio",
        "ro.boot.hardware", "ro.boot.mode", "init.svc.vendor.audio-hal-2-0",
        "init.svc.audioserver", "init.svc.hwservicemanager",
        "vendor.audio.hal.output.suspend.supported",
        "persist.vendor.audio.fluence.voicecall",
        "ro.vendor.audio.sdk.fluencetype", "sys.boot_completed", NULL
    };
    if (!get || !exists_path("/dev/__properties__")) {
        logf_("props __system_property_get unavailable (sym=%p "
              "/dev/__properties__ errno=%d %s)", (void *)get, errno,
              strerror(errno));
    } else {
        for (int i = 0; props[i]; i++) {
            char v[128] = {0};
            int len = get(props[i], v);
            logf_("prop %s='%s' len=%d", props[i], v, len);
        }
    }
    static const char *const buildprops[] = {
        "/vendor/build.prop", "/odm/build.prop",
        "/mnt/system/system/build.prop", "/system/build.prop", NULL
    };
    static const char *const nd[] = { "audio", "scp", "adsp", NULL };
    for (int i = 0; buildprops[i]; i++)
        grep_file_multi(buildprops[i], nd, 10);
}

/* Vendor/system init rc audio lines: what stock init would have
 * insmoded / chmoded / started that recovery init never did. */
static void rc_scan(void) {
    static const char *const dirs[] = {
        "/vendor/etc/init", "/vendor/etc/init/hw", "/odm/etc/init",
        "/system/etc/init", "/mnt/system/system/etc/init", NULL
    };
    static const char *const nd[] = {
        "audio", "scp", "adsp", "rt5509", "insmod", "codec", NULL
    };
    int budget = 90;
    for (int di = 0; dirs[di] && budget > 0; di++) {
        ap_dir *d = ap_opendir(dirs[di]);
        if (!d) {
            logf_("rc %s absent (%s)", dirs[di], strerror(errno));
            continue;
        }
        struct dirent *e; int files = 0, hits = 0;
        while ((e = ap_readdir(d)) != NULL && budget > 0) {
            if (!strstr(e->d_name, ".rc")) continue;
            files++;
            char path[1024]; struct stat st;
            snprintf(path, sizeof(path), "%s/%s", dirs[di], e->d_name);
            if (stat(path, &st) != 0 || st.st_size > 512 * 1024) continue;
            int per = budget < 12 ? budget : 12;
            int n = grep_file_multi(path, nd, per);
            hits += n; budget -= n;
        }
        ap_closedir(d);
        logf_("rc %s files=%d audio_lines=%d", dirs[di], files, hits);
    }
}

/* ---- bounded init attempts -------------------------------------- */

static int mkdir_p_one(const char *dir) {
    if (mkdir(dir, 0755) == 0) {
        logf_("init mkdir %s OK", dir);
        return 0;
    }
    if (errno == EEXIST) return 0;
    logf_("init mkdir %s FAILED errno=%d %s", dir, errno,
          strerror(errno));
    return -1;
}
static int copy_file_bounded(const char *src, const char *dst) {
    int in = open(src, O_RDONLY);
    if (in < 0) return -1;
    struct stat st;
    if (fstat(in, &st) != 0 || st.st_size > 64 * 1024 * 1024) {
        close(in); errno = EFBIG; return -1;
    }
    int out = open(dst, O_WRONLY | O_CREAT | O_EXCL, 0644);
    if (out < 0) { int e = errno; close(in); errno = e; return -1; }
    char buf[65536]; ssize_t r; int rc = 0;
    while ((r = read(in, buf, sizeof(buf))) > 0) {
        ssize_t off = 0;
        while (off < r) {
            ssize_t w = write(out, buf + off, (size_t)(r - off));
            if (w < 0) { rc = -1; break; }
            off += w;
        }
        if (rc) break;
    }
    if (r < 0) rc = -1;
    int e = errno;
    close(in); close(out);
    if (rc) { unlink(dst); errno = e; }
    return rc;
}
/* Stage matching firmware from srcdir into each destdir where the
 * name is missing. Symlink first, copy fallback. Returns staged. */
static int stage_fw_dir(const char *srcdir, const char *const *destdirs) {
    ap_dir *d = ap_opendir(srcdir);
    if (!d) return 0;
    int staged = 0, tried = 0; struct dirent *e;
    while ((e = ap_readdir(d)) != NULL && tried < 40) {
        if (e->d_name[0] == '.') continue;
        if (!contains_any(e->d_name, kFwNeedles)) continue;
        char src[1024]; struct stat st;
        snprintf(src, sizeof(src), "%s/%s", srcdir, e->d_name);
        if (stat(src, &st) != 0 || !S_ISREG(st.st_mode)) continue;
        tried++;
        for (int i = 0; destdirs[i]; i++) {
            if (!strcmp(destdirs[i], srcdir)) continue;
            char dst[1024];
            snprintf(dst, sizeof(dst), "%s/%s", destdirs[i], e->d_name);
            if (exists_path(dst)) {
                logf_("init fw %s already present", dst);
                continue;
            }
            if (mkdir_p_one(destdirs[i]) != 0) continue;
            if (symlink(src, dst) == 0) {
                logf_("init fw symlink %s -> %s OK", dst, src);
                staged++;
            } else {
                int e1 = errno;
                if (copy_file_bounded(src, dst) == 0) {
                    logf_("init fw copy %s -> %s OK (symlink errno=%d %s)",
                          src, dst, e1, strerror(e1));
                    staged++;
                } else {
                    logf_("init fw stage %s FAILED symlink errno=%d %s "
                          "copy errno=%d %s", dst, e1, strerror(e1),
                          errno, strerror(errno));
                }
            }
        }
    }
    ap_closedir(d);
    return staged;
}
static void stage_firmware(void) {
    static const char *const std_dests[] = {
        "/lib/firmware", "/etc/firmware", NULL
    };
    static const char *const vendor_dest[] = { "/vendor/firmware", NULL };
    int n = 0;
    n += stage_fw_dir("/vendor/firmware", std_dests);
    n += stage_fw_dir("/odm/firmware", std_dests);
    /* Reverse: standard-path files the vendor dir lacks (vendor is
     * usually ro; first failure is logged, then we stop trying). */
    ap_dir *d = ap_opendir("/lib/firmware");
    if (d && exists_path("/vendor/firmware")) {
        struct dirent *e; int tried = 0;
        while ((e = ap_readdir(d)) != NULL && tried < 10) {
            if (!contains_any(e->d_name, kFwNeedles)) continue;
            char dst[1024];
            snprintf(dst, sizeof(dst), "/vendor/firmware/%s", e->d_name);
            if (exists_path(dst)) continue;
            tried++;
            char src[1024];
            snprintf(src, sizeof(src), "/lib/firmware/%s", e->d_name);
            if (symlink(src, dst) == 0) {
                logf_("init fw symlink %s -> %s OK", dst, src);
                n++;
            } else {
                logf_("init fw reverse stage %s FAILED errno=%d %s "
                      "(stopping reverse)", dst, errno, strerror(errno));
                break;
            }
        }
        ap_closedir(d);
    }
    (void)vendor_dest;
    g_fw_staged = n;
    logf_("init fw staged=%d", n);
    /* Point the kernel firmware loader at /vendor/firmware too.
     * Standard Android path; only when it exists and is not already
     * the configured search path. */
    char cur[512] = {0};
    if (exists_path("/vendor/firmware") &&
        read_first_line("/sys/module/firmware_class/parameters/path",
                        cur, sizeof(cur)) == 0 &&
        !strstr(cur, "vendor")) {
        int fd = open("/sys/module/firmware_class/parameters/path",
                      O_WRONLY);
        if (fd < 0) {
            logf_("init firmware_class path open FAILED errno=%d %s",
                  errno, strerror(errno));
        } else {
            const char *want = "/vendor/firmware";
            ssize_t w = write(fd, want, strlen(want));
            int e = errno; close(fd);
            logf_("init firmware_class path '%s' -> '%s' write=%zd "
                  "errno=%d %s", cur, want, w, w < 0 ? e : 0,
                  w < 0 ? strerror(e) : "ok");
        }
    } else {
        logf_("init firmware_class path left as '%s'", cur);
    }
}

/* ---- insmod audio .ko candidates in dependency order ------------ */
#define MAX_KO 32
static char g_ko_order[MAX_KO][512];
static int g_ko_n;
static char g_ko_seen[MAX_KO][512];
static int g_ko_seen_n;

static int ko_seen(const char *path) {
    for (int i = 0; i < g_ko_seen_n; i++)
        if (!strcmp(g_ko_seen[i], path)) return 1;
    return 0;
}
static void resolve_ko_path(const char *dir, const char *tok,
                            char *out, size_t sz) {
    if (tok[0] == '/') snprintf(out, sz, "%s", tok);
    else if (strchr(tok, '/')) snprintf(out, sz, "%s/%s", dir, tok);
    else snprintf(out, sz, "%s/%s", dir, tok);
}
/* DFS: dependencies (from modules.dep) before the module itself. */
static void ko_visit(const char *dir, const char *path, int depth) {
    if (depth > 6 || g_ko_n >= MAX_KO || ko_seen(path)) return;
    if (g_ko_seen_n < MAX_KO)
        snprintf(g_ko_seen[g_ko_seen_n++], 512, "%s", path);
    const char *base = strrchr(path, '/');
    base = base ? base + 1 : path;
    char depfile[1024];
    snprintf(depfile, sizeof(depfile), "%s/modules.dep", dir);
    ap_file *f = ap_fopen_r(depfile);
    if (f) {
        char line[2048];
        while (ap_fgets(line, sizeof(line), f)) {
            char *colon = strchr(line, ':');
            if (!colon) continue;
            *colon = 0;
            const char *lhs = strrchr(line, '/');
            lhs = lhs ? lhs + 1 : line;
            if (strcmp(lhs, base) != 0) continue;
            char *save = NULL;
            for (char *tok = strtok_r(colon + 1, " \t\n", &save); tok;
                 tok = strtok_r(NULL, " \t\n", &save)) {
                char dep[512];
                resolve_ko_path(dir, tok, dep, sizeof(dep));
                ko_visit(dir, dep, depth + 1);
            }
            break;
        }
        ap_fclose(f);
    }
    if (g_ko_n < MAX_KO)
        snprintf(g_ko_order[g_ko_n++], 512, "%s", path);
}
static void collect_ko_candidates(void) {
    g_ko_n = 0; g_ko_seen_n = 0;
    for (int di = 0; kModuleDirs[di]; di++) {
        const char *dir = kModuleDirs[di];
        /* modules.load order first (stock load order), then any
         * remaining audio .ko in the directory. */
        char loadfile[1024];
        snprintf(loadfile, sizeof(loadfile), "%s/modules.load", dir);
        ap_file *f = ap_fopen_r(loadfile);
        if (f) {
            char line[512];
            while (ap_fgets(line, sizeof(line), f)) {
                line[strcspn(line, " \t\n")] = 0;
                if (!line[0] || !contains_any(line, kKoNeedles)) continue;
                char path[512];
                resolve_ko_path(dir, line, path, sizeof(path));
                if (exists_path(path)) ko_visit(dir, path, 0);
                else logf_("insmod candidate %s in modules.load but "
                           "missing on disk", path);
            }
            ap_fclose(f);
        }
        ap_dir *d = ap_opendir(dir);
        if (!d) continue;
        struct dirent *e;
        while ((e = ap_readdir(d)) != NULL) {
            if (!strstr(e->d_name, ".ko")) continue;
            if (!contains_any(e->d_name, kKoNeedles)) continue;
            char path[512];
            snprintf(path, sizeof(path), "%s/%s", dir, e->d_name);
            ko_visit(dir, path, 0);
        }
        ap_closedir(d);
    }
    g_ko_candidates = g_ko_n;
    logf_("insmod candidates=%d (dependency order)", g_ko_n);
    for (int i = 0; i < g_ko_n; i++)
        logf_("insmod candidate[%d] %s", i, g_ko_order[i]);
}
static int module_loaded(const char *path) {
    const char *base = strrchr(path, '/');
    base = base ? base + 1 : path;
    char name[256];
    snprintf(name, sizeof(name), "%s", base);
    char *dot = strstr(name, ".ko");
    if (dot) *dot = 0;
    for (char *p = name; *p; p++) if (*p == '-') *p = '_';
    ap_file *f = ap_fopen_r("/proc/modules");
    if (!f) return 0;
    char line[512]; int found = 0; size_t nl = strlen(name);
    while (ap_fgets(line, sizeof(line), f)) {
        if (!strncmp(line, name, nl) && line[nl] == ' ') { found = 1; break; }
    }
    ap_fclose(f);
    return found;
}
static const char *g_insmod_path;
static void insmod_child(void) {
    int fd = open(g_insmod_path, O_RDONLY);
    if (fd < 0) {
        logf_("insmod %s open FAILED errno=%d %s", g_insmod_path,
              errno, strerror(errno));
        _exit(errno ? errno : 1);
    }
    long rc = -1;
#ifdef SYS_finit_module
    rc = syscall(SYS_finit_module, fd, "", 0);
#endif
    int e = errno;
    close(fd);
    if (rc == 0) {
        logf_("insmod %s finit_module OK", g_insmod_path);
        _exit(0);
    }
    logf_("insmod %s finit_module FAILED errno=%d %s", g_insmod_path,
          e, strerror(e));
    _exit(e ? e : 1);
}
static void insmod_all(void) {
    if (env_off("WPE_AUDIO_PROBE_INSMOD")) {
        logf_("insmod skipped (env)");
        return;
    }
    collect_ko_candidates();
    if (g_ko_n == 0) {
        logf_("insmod: no audio .ko candidates anywhere -- audio is "
              "built-in (=y) or absent from this kernel/vendor");
        return;
    }
    long long deadline = now_ms() + 6000;
    for (int i = 0; i < g_ko_n; i++) {
        const char *path = g_ko_order[i];
        if (module_loaded(path)) {
            logf_("insmod %s already loaded, skip", path);
            g_insmod_ok++;
            continue;
        }
        long long remain = deadline - now_ms();
        if (remain <= 0) {
            logf_("insmod budget exhausted, %d modules not attempted",
                  g_ko_n - i);
            break;
        }
        g_insmod_path = path;
        int timeout = remain < 3000 ? (int)remain : 3000;
        int rc = fork_timeout("insmod", insmod_child, timeout);
        if (rc == 0 || rc == EEXIST) {
            if (rc == EEXIST)
                logf_("insmod %s EEXIST (already loaded)", path);
            g_insmod_ok++;
            int c = card_count();
            logf_("insmod %s done, cards now=%d", path, c);
            if (c > 0) {
                logf_("insmod card appeared, stopping chain early");
                break;
            }
        } else {
            g_insmod_fail++;
            logf_("insmod %s FAILED rc=%d (%s), stopping chain, %d "
                  "modules not attempted", path, rc,
                  rc == -2 ? "timeout" : strerror(rc), g_ko_n - i - 1);
            break;
        }
    }
    logf_("insmod summary ok=%d fail=%d candidates=%d", g_insmod_ok,
          g_insmod_fail, g_ko_candidates);
}

/* (4) Ordered bind experiment (media10). Media9 bound in sysfs
 * enumeration order and every attempt returned errno19, with
 * snd_audio_dsp's probe demonstrably running (DAIs registered,
 * then adsp mblock NULL). Order here follows the dependency chain
 * adsp_core0 -> audio_sram -> snd_audio_dsp -> sound (machine
 * driver last, once its components exist), card check after every
 * step. If a plain bind fails but the intended driver exists,
 * retry once via driver_override (forces match; distinguishes
 * of-match failure from probe returning -ENODEV), clearing the
 * override afterwards if still unbound. Override is only ever set
 * to the device's intended driver -- never e.g. the mt6359-sound
 * codec driver onto the sound machine device. Runs in a forked
 * child (bind can block in probe); per-step results go to
 * /data/wpe/audio-probe-bind.txt for the parent VERDICT. */
static int bind_try(const char *dev, const char *drv, const char *how) {
    char path[1024], bound[128];
    snprintf(path, sizeof(path), "/sys/bus/platform/drivers/%s/bind",
             drv);
    int e = write_sysfs_logged("bind", path, dev);
    int is_bound = bound_driver_name(dev, bound, sizeof(bound));
    logf_("bind[%s] %s -> %s errno=%d bound_driver=%s cards=%d", how,
          dev, drv, e, bound, card_count());
    (void)is_bound;
    return e;
}
static void bind_child(void) {
    /* Discover an audio_sram-ish driver name if the obvious one is
     * absent (media9: no driver name matched its modalias). */
    static char sram_drv[128] = "audio_sram";
    if (!driver_present(sram_drv)) {
        ap_dir *d = ap_opendir("/sys/bus/platform/drivers");
        if (d) {
            struct dirent *e;
            while ((e = ap_readdir(d)) != NULL) {
                if (name_has(e->d_name, "sram") &&
                    (name_has(e->d_name, "audio") ||
                     name_has(e->d_name, "afe") ||
                     name_has(e->d_name, "adsp"))) {
                    snprintf(sram_drv, sizeof(sram_drv), "%s",
                             e->d_name);
                    break;
                }
            }
            ap_closedir(d);
        }
    }
    struct bind_step {
        const char *dev;
        const char *drivers[3];
        const char *override_drv; /* intended driver only, or NULL */
    };
    const struct bind_step steps[] = {
        { "10800000.adsp_core0",
          { "adsp_core0", "adsp_core_0", NULL }, "adsp_core0" },
        { "11212000.audio_sram", { sram_drv, NULL, NULL }, sram_drv },
        { "snd_audio_dsp", { "snd_audio_dsp", NULL, NULL },
          "snd_audio_dsp" },
        { "sound", { "mt6853-mt6359", "mt6359-sound", NULL },
          "mt6853-mt6359" },
        { "mt6359-misc", { "mt6359-misc", NULL, NULL }, NULL },
        { "mt6359-regulator", { "mt6359-regulator", NULL, NULL },
          NULL },
    };
    mkdir("/data/wpe", 0755);
    int rfd = open(result_path_buf("audio-probe-bind.txt"),
                   O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (rfd < 0)
        logf_("bind result file open FAILED errno=%d %s", errno,
              strerror(errno));
    for (unsigned s = 0; s < sizeof(steps) / sizeof(steps[0]); s++) {
        const struct bind_step *st = &steps[s];
        char bound[128], path[1024];
        int final_errno = -1, drv_present = 0;
        if (!exists_path((snprintf(path, sizeof(path),
                                   "/sys/bus/platform/devices/%s",
                                   st->dev), path))) {
            logf_("bind-step %s device absent, skip", st->dev);
            continue;
        }
        if (bound_driver_name(st->dev, bound, sizeof(bound))) {
            logf_("bind-step %s already bound driver=%s cards=%d",
                  st->dev, bound, card_count());
            final_errno = 0; drv_present = 1;
        } else {
            snprintf(path, sizeof(path),
                     "/sys/bus/platform/devices/%s/uevent", st->dev);
            write_sysfs_logged("bind-uevent", path, "add");
            usleep(100000);
            if (bound_driver_name(st->dev, bound, sizeof(bound))) {
                logf_("bind-step %s bound after uevent driver=%s "
                      "cards=%d", st->dev, bound, card_count());
                final_errno = 0; drv_present = 1;
            }
            for (int i = 0; final_errno != 0 && st->drivers[i]; i++) {
                if (!driver_present(st->drivers[i])) {
                    logf_("bind-step %s driver %s ABSENT from kernel",
                          st->dev, st->drivers[i]);
                    continue;
                }
                drv_present = 1;
                final_errno = bind_try(st->dev, st->drivers[i],
                                       "plain");
                usleep(100000);
                if (bound_driver_name(st->dev, bound, sizeof(bound)))
                    final_errno = 0;
            }
            if (final_errno != 0 && st->override_drv &&
                driver_present(st->override_drv)) {
                drv_present = 1;
                snprintf(path, sizeof(path),
                         "/sys/bus/platform/devices/%s/driver_override",
                         st->dev);
                if (write_sysfs_logged("bind-override", path,
                                       st->override_drv) == 0) {
                    snprintf(path, sizeof(path),
                             "/sys/bus/platform/devices/%s/uevent",
                             st->dev);
                    write_sysfs_logged("bind-uevent", path, "add");
                    usleep(100000);
                    if (!bound_driver_name(st->dev, bound,
                                           sizeof(bound)))
                        final_errno = bind_try(st->dev,
                                               st->override_drv,
                                               "override");
                    else
                        final_errno = 0;
                    usleep(100000);
                    if (bound_driver_name(st->dev, bound,
                                          sizeof(bound))) {
                        final_errno = 0;
                        logf_("bind-step %s bound via override "
                              "driver=%s cards=%d (override left set)",
                              st->dev, bound, card_count());
                    } else {
                        snprintf(path, sizeof(path),
                                 "/sys/bus/platform/devices/%s/"
                                 "driver_override", st->dev);
                        write_sysfs_logged("bind-override-clear",
                                           path, "\n");
                    }
                }
            }
        }
        bound_driver_name(st->dev, bound, sizeof(bound));
        logf_("bind-step %s final errno=%d driver_present=%d "
              "bound_driver=%s cards=%d", st->dev, final_errno,
              drv_present, bound, card_count());
        if (rfd >= 0) {
            char line[256];
            int len = snprintf(line, sizeof(line), "%s %d %d %d\n",
                               st->dev, final_errno, drv_present,
                               card_count());
            if (write(rfd, line, (size_t)len) < 0) { /* logged */ }
        }
        if (card_count() > 0) {
            logf_("bind-step card appeared after %s, stopping "
                  "sequence", st->dev);
            break;
        }
    }
    if (rfd >= 0) close(rfd);
    /* Any other driverless audio platform device: uevent only,
     * bounded, no forced binds outside the named sequence. */
    for (int i = 0; i < g_plat_n; i++) {
        char bound[128];
        if (bound_driver_name(g_plat[i], bound, sizeof(bound)))
            continue;
        int named = 0;
        for (unsigned s = 0; s < sizeof(steps) / sizeof(steps[0]); s++)
            if (!strcmp(g_plat[i], steps[s].dev)) named = 1;
        if (named) continue;
        char path[1024];
        snprintf(path, sizeof(path),
                 "/sys/bus/platform/devices/%s/uevent", g_plat[i]);
        write_sysfs_logged("bind-uevent-other", path, "add");
        bound_driver_name(g_plat[i], bound, sizeof(bound));
        logf_("bind-other %s bound_driver=%s cards=%d", g_plat[i],
              bound, card_count());
    }
}
/* Parent side: read bind_child's per-step results for VERDICT. */
static void bind_results_read(void) {
    ap_file *f = ap_fopen_r(result_path_buf("audio-probe-bind.txt"));
    if (!f) {
        logf_("bind results absent (%s)", strerror(errno));
        return;
    }
    char line[256];
    while (ap_fgets(line, sizeof(line), f)) {
        char dev[128]; int e, present, cards;
        if (sscanf(line, "%127s %d %d %d", dev, &e, &present,
                   &cards) != 4)
            continue;
        logf_("bind-result %s errno=%d driver_present=%d cards=%d",
              dev, e, present, cards);
        if (!strcmp(dev, "sound")) g_bind_sound_errno = e;
        else if (!strcmp(dev, "10800000.adsp_core0"))
            g_bind_adsp_errno = e;
        else if (!strcmp(dev, "snd_audio_dsp"))
            g_bind_snd_dsp_errno = e;
        else if (!strcmp(dev, "11212000.audio_sram"))
            g_bind_sram_errno = e;
    }
    ap_fclose(f);
}

/* Create any missing /dev/snd nodes from sys/class/sound dev files.
 * Media8 only did this when /dev/snd was empty, but seq+timer exist
 * even with no card, so controlC0/pcm nodes would never be made. */
static void ensure_snd_nodes(void) {
    if (!on_device()) {
        logf_("mknod skipped (not on device)");
        g_snd_nodes = list_matching("/dev/snd", NULL);
        return;
    }
    ap_dir *d = ap_opendir("/sys/class/sound");
    if (!d) {
        logf_("mknod: no /sys/class/sound (%s)", strerror(errno));
        return;
    }
    mkdir("/dev/snd", 0755);
    struct dirent *e; int made = 0, present = 0;
    while ((e = ap_readdir(d)) != NULL) {
        if (e->d_name[0] == '.') continue;
        char node[1024];
        snprintf(node, sizeof(node), "/dev/snd/%s", e->d_name);
        if (exists_path(node)) { present++; continue; }
        char devpath[1024], buf[64] = {0};
        snprintf(devpath, sizeof(devpath), "/sys/class/sound/%s/dev",
                 e->d_name);
        if (read_first_line(devpath, buf, sizeof(buf)) != 0) continue;
        unsigned maj = 0, min = 0;
        if (sscanf(buf, "%u:%u", &maj, &min) != 2) continue;
        if (mknod(node, S_IFCHR | 0666, makedev(maj, min)) == 0) {
            logf_("mknod %s %u:%u OK", node, maj, min); made++;
        } else {
            logf_("mknod %s %u:%u FAILED errno=%d %s", node, maj, min,
                  errno, strerror(errno));
        }
    }
    ap_closedir(d);
    logf_("mknod: created=%d already_present=%d", made, present);
    g_snd_nodes = list_matching("/dev/snd", NULL);
}

/* ---- mixer / PCM (only meaningful once a card exists) ----------- */


/* ---- vendor mixer_paths.xml speaker route (media22) -------------
 * The heuristic below only flips speaker/amp-named controls. On MTK
 * the FE->codec connection lives in controls like
 * "ADDA_DL_CH1 DL1_CH1" (enum Off/On) that no speaker heuristic
 * touches, so a registered card + PCM can still be silent. The
 * vendor mixer_paths.xml speaker paths are the exact route the
 * audio HAL applies; replay them verbatim. */
static char *read_whole(const char *path, long cap) {
    FILE *f = fopen(path, "rb");
    if (!f) return NULL;
    char *buf = malloc((size_t)cap + 1);
    if (!buf) { fclose(f); return NULL; }
    size_t n = fread(buf, 1, (size_t)cap, f);
    fclose(f);
    buf[n] = 0;
    return buf;
}
static int attr_val(const char *tag, const char *attr, char *out,
                    size_t sz) {
    char pat[32];
    snprintf(pat, sizeof(pat), "%s=\"", attr);
    const char *p = strstr(tag, pat);
    if (!p) return 0;
    p += strlen(pat);
    const char *e = strchr(p, '"');
    if (!e || (size_t)(e - p) >= sz) return 0;
    memcpy(out, p, (size_t)(e - p));
    out[e - p] = 0;
    return 1;
}
static int g_paths_applied;
static void apply_one_ctl(struct mixer *mx, const char *tag) {
    char name[128], value[128], ids[16];
    if (!attr_val(tag, "name", name, sizeof(name)) ||
        !attr_val(tag, "value", value, sizeof(value)))
        return;
    struct mixer_ctl *ctl = mixer_get_ctl_by_name(mx, name);
    if (!ctl) {
        logf_("mixer_paths ctl '%s' ABSENT (value %s)", name, value);
        return;
    }
    int id = attr_val(tag, "id", ids, sizeof(ids)) ? atoi(ids) : -1;
    enum mixer_ctl_type type = mixer_ctl_get_type(ctl);
    int rc;
    char *end = NULL;
    long num = strtol(value, &end, 10);
    if (type == MIXER_CTL_TYPE_ENUM && !(end && *end == 0 && id < 0)) {
        rc = mixer_ctl_set_enum_by_string(ctl, value);
    } else if (end && *end == 0) {
        if (id >= 0) {
            rc = mixer_ctl_set_value(ctl, (unsigned)id, (int)num);
        } else {
            rc = 0;
            unsigned nv = mixer_ctl_get_num_values(ctl);
            for (unsigned i = 0; i < nv; i++) {
                int r = mixer_ctl_set_value(ctl, i, (int)num);
                if (r) rc = r;
            }
        }
    } else {
        rc = mixer_ctl_set_enum_by_string(ctl, value);
    }
    logf_("mixer_paths set '%s'=%s rc=%d now=%d", name, value, rc,
          mixer_ctl_get_value(ctl, 0));
    if (rc == 0) { g_route_set++; g_paths_applied++; }
}
/* Find <path name="want"> ... </path> and apply its ctl children,
 * recursing into nested <path name="x"/> includes. */
static void apply_path(struct mixer *mx, const char *xml,
                       const char *want, int depth) {
    if (depth > 4) return;
    char pat[160];
    snprintf(pat, sizeof(pat), "<path name=\"%s\"", want);
    /* Skip self-closing includes of the same name; the definition
     * is the occurrence with a body. */
    const char *p = xml, *tag_end = NULL;
    while ((p = strstr(p, pat)) != NULL) {
        tag_end = strchr(p, '>');
        if (!tag_end) return;
        if (tag_end > p && tag_end[-1] == '/') { p = tag_end + 1; continue; }
        break;
    }
    if (!p) {
        if (depth == 0) logf_("mixer_paths path '%s' not found", want);
        return;
    }
    const char *end = strstr(tag_end, "</path>");
    if (!end) return;
    logf_("mixer_paths applying path '%s' (depth %d)", want, depth);
    const char *cur = tag_end;
    while (cur < end) {
        const char *ctl = strstr(cur, "<ctl ");
        const char *inc = strstr(cur, "<path ");
        if (inc && inc < end && (!ctl || inc < ctl)) {
            char incname[128];
            const char *ie = strchr(inc, '>');
            if (!ie || ie > end) break;
            char tag[256];
            size_t tl = (size_t)(ie - inc) < sizeof(tag) - 1
                            ? (size_t)(ie - inc) : sizeof(tag) - 1;
            memcpy(tag, inc, tl); tag[tl] = 0;
            if (attr_val(tag, "name", incname, sizeof(incname)))
                apply_path(mx, xml, incname, depth + 1);
            cur = ie + 1;
        } else if (ctl && ctl < end) {
            const char *ce = strchr(ctl, '>');
            if (!ce || ce > end) break;
            char tag[384];
            size_t tl = (size_t)(ce - ctl) < sizeof(tag) - 1
                            ? (size_t)(ce - ctl) : sizeof(tag) - 1;
            memcpy(tag, ctl, tl); tag[tl] = 0;
            apply_one_ctl(mx, tag);
            cur = ce + 1;
        } else break;
    }
}
/* media40: retained for reference, no longer called -- vendor
 * speaker paths can enable dsp_* processing (ADSP panic root). */
static void __attribute__((unused)) apply_mixer_paths(struct mixer *mx) {
    static const char *const dirs[] = {
        "/vendor/etc", "/odm/etc", "/vendor/etc/audio", NULL
    };
    static const char *const want[] = {
        "speaker", "deep-buffer-playback speaker",
        "primary-playback speaker", "fast-playback speaker", NULL
    };
    for (int d = 0; dirs[d]; d++) {
        ap_dir *dir = ap_opendir(dirs[d]);
        if (!dir) continue;
        struct dirent *e;
        while ((e = ap_readdir(dir)) != NULL) {
            if ((!strcasestr(e->d_name, "mixer_paths") && !strcasestr(e->d_name, "audio_device")) ||
                !strcasestr(e->d_name, ".xml"))
                continue;
            char path[1024];
            snprintf(path, sizeof(path), "%s/%s", dirs[d], e->d_name);
            char *xml = read_whole(path, 1 << 20);
            if (!xml) continue;
            logf_("mixer_paths file %s (%zu B)", path, strlen(xml));
            for (int w = 0; want[w]; w++)
                apply_path(mx, xml, want[w], 0);
            free(xml);
        }
        ap_closedir(dir);
    }
    logf_("mixer_paths applied ctls=%d", g_paths_applied);
}


/* ---- media40 pure-AFE narrow route (no ADSP/HAL) -------------- */
static int ctl_set_zero(struct mixer_ctl *ctl) {
    enum mixer_ctl_type type = mixer_ctl_get_type(ctl);
    if (type == MIXER_CTL_TYPE_ENUM) {
        int rc = mixer_ctl_set_enum_by_string(ctl, "Off");
        if (rc) rc = mixer_ctl_set_value(ctl, 0, 0);
        return rc;
    }
    int rc = 0;
    unsigned nv = mixer_ctl_get_num_values(ctl);
    if (!nv) nv = 1;
    for (unsigned i = 0; i < nv; i++) {
        int r = mixer_ctl_set_value(ctl, i, 0);
        if (r) rc = r;
    }
    return rc;
}
/* Force every ADSP-processing enable off and clear every DL1
 * interconnect except DL1->I2S3 and DL1->ADDA_DL (and any other
 * source into I2S3/ADDA_DL). Interconnect controls are the
 * "<sink>_CHn <src>_CHn" names containing a space. The old
 * heuristic flipped every speakerish/dl1 bool on, and vendor
 * mixer_paths speaker paths can enable dsp_* processing --
 * both can power DAPM widgets that expect a loaded ADSP. */
static int g_route_dl = 1; /* media41: 1 or 12 (matrix variant) */
static int g_route_mode = 0; /* media42: 0 both, 1 ADDA only, 2 I2S3 only */
static int g_backend_mode = 0; /* media42: 0 open+prepare, 1 none, 2 open only */
static unsigned g_period_size = 1024; /* media42 matrix */
static int g_keep_swdsp; /* media46: MATRIX46 seg2 holds swdsp=1;
                          * route_reapply must not clear it */
static void afe_dsp_off_and_narrow(struct mixer *mx) {
    unsigned n = mixer_get_num_ctls(mx);
    int dsp_off = 0, dsp_present = 0, cleared = 0, kept = 0;
    for (unsigned i = 0; i < n; i++) {
        struct mixer_ctl *ctl = mixer_get_ctl(mx, i);
        if (!ctl) continue;
        const char *name = mixer_ctl_get_name(ctl);
        if (!name) continue;
        int is_dsp_en =
            (!strncasecmp(name, "dsp_", 4) &&
             (name_has(name, "_default_en") ||
              name_has(name, "_runtime_en"))) ||
            (!strcasecmp(name, "swdsp_smartpa_process_enable") &&
             !g_keep_swdsp);
        if (is_dsp_en) {
            dsp_present++;
            int before = mixer_ctl_get_value(ctl, 0);
            if (before == 0) continue; /* media41: no redundant write */
            int rc = ctl_set_zero(ctl);
            logf_("afe dsp-off '%s' %d->0 rc=%d now=%d", name,
                  before, rc, mixer_ctl_get_value(ctl, 0));
            if (rc == 0) dsp_off++;
            continue;
        }
        if (!strchr(name, ' ')) continue; /* not an interconnect */
        int keep =
            (g_route_mode != 1 && !strncasecmp(name, "I2S3_CH", 7)) ||
            (g_route_mode != 2 && !strncasecmp(name, "ADDA_DL_CH", 10));
        int dl1_src = name_has(name, g_route_dl == 12 ? " DL12_CH" : " DL1_CH");
        if (keep && dl1_src) { kept++; continue; }
        if (!dl1_src && !keep) continue;
        if (!dl1_src && keep && !name_has(name, " DL")) continue;
        /* DL1 into any other sink, or a non-DL1 source into
         * I2S3/ADDA_DL: clear it if it is on. */
        if (mixer_ctl_get_value(ctl, 0) != 0) {
            int rc = ctl_set_zero(ctl);
            logf_("afe route clear '%s' ->0 rc=%d now=%d", name,
                  rc, mixer_ctl_get_value(ctl, 0));
            if (rc == 0) cleared++;
        }
    }
    logf_("afe narrow route: dsp_en present=%d forced_off=%d "
          "dl1_kept=%d (I2S3+ADDA_DL only) cleared=%d",
          dsp_present, dsp_off, kept, cleared);
}
/* media49: ADDA_DL_GAIN from the volume percent, overriding
 * the route heuristic that maxed it (media48 blast). The mono
 * MUSIC_48000 volume range is 0..0, useless; this plus the
 * software gain are the levers. */
static void adda_gain_apply_mx(struct mixer *mx) {
    unsigned n = mixer_get_num_ctls(mx);
    for (unsigned i = 0; i < n; i++) {
        struct mixer_ctl *ctl = mixer_get_ctl(mx, i);
        if (!ctl) continue;
        const char *name = mixer_ctl_get_name(ctl);
        if (!name || !name_has(name, "adda_dl_gain")) continue;
        if (mixer_ctl_get_type(ctl) != MIXER_CTL_TYPE_INT) continue;
        int lo = mixer_ctl_get_range_min(ctl);
        int hi = mixer_ctl_get_range_max(ctl);
        int target = adda_target();
        if (target < lo) target = lo;
        if (target > hi) target = hi;
        unsigned nv = mixer_ctl_get_num_values(ctl);
        if (!nv) nv = 1;
        int rc = 0;
        for (unsigned vi = 0; vi < nv; vi++) {
            int r = mixer_ctl_set_value(ctl, vi, target);
            if (r) rc = r;
        }
        logf_("amp50: '%s' ->%d (range %d..%d, percent=%d "
              "scaled=%d stock=%d) rc=%d",
              name, target, lo, hi, g_vol_percent,
              g_adda_scaled, ADDA_STOCK_GAIN, rc);
    }
    g_vol_adda_dirty = 0;
}
static void adda_gain_apply(void); /* after mixer_open_card */

/* media34 explicit speaker path, shared by first route and
 * post-open reapply: DL1 -> I2S3 (MTK_SPK_I2S_OUT_TYPE=3) ->
 * tfa SmartPA, plus DL1 -> ADDA_DL for the codec HP path. */
static void apply_speaker_route(struct mixer *mx) {
    char adda1[40], adda2[40], i2s1[40], i2s2[40];
    snprintf(adda1, sizeof(adda1), "ADDA_DL_CH1 DL%d_CH1", g_route_dl);
    snprintf(adda2, sizeof(adda2), "ADDA_DL_CH2 DL%d_CH2", g_route_dl);
    snprintf(i2s1, sizeof(i2s1), "I2S3_CH1 DL%d_CH1", g_route_dl);
    snprintf(i2s2, sizeof(i2s2), "I2S3_CH2 DL%d_CH2", g_route_dl);
    const struct { const char *n, *v; } spk[] = {
        {"SmartPA Switch", "1"}, {"Ext_Speaker_Amp Switch", "1"},
        {"Vivo MI2S Clock", "ON"},
        {"HPL Mux", "LoudSPK Playback"},
        {"HPR Mux", "LoudSPK Playback"},
        {adda1, "1"}, {adda2, "1"}, {i2s1, "1"}, {i2s2, "1"},
        {"mono mute", "0"}, {NULL, NULL}
    };
    /* DSP off + clear competing routes first, then set only
     * the two wanted DL1 paths. */
    afe_dsp_off_and_narrow(mx);
    for (int i = 0; spk[i].n; i++) {
        if (g_route_mode == 1 && !strncasecmp(spk[i].n, "I2S3_CH", 7)) continue;
        if (g_route_mode == 2 && !strncasecmp(spk[i].n, "ADDA_DL_CH", 10)) continue;
        struct mixer_ctl *c = mixer_get_ctl_by_name(mx, spk[i].n);
        if (!c) { logf_("speaker ctl '%s' ABSENT", spk[i].n); continue; }
        /* media41: skip controls already at target. Re-writing
         * SmartPA/MI2S/HPL/HPR on every track toggled the amp
         * and popped audibly ('de') on prev/next (media40 log:
         * route_reapply set them 38x). State persists across
         * tracks; only a real change is written. */
        int cur = mixer_ctl_get_value(c, 0);
        if (mixer_ctl_get_type(c) == MIXER_CTL_TYPE_ENUM) {
            int want = -1;
            for (unsigned k = 0; k < 16; k++) {
                const char *e = mixer_ctl_get_enum_string(c, k);
                if (!e) break;
                if (!strcasecmp(e, spk[i].v)) { want = (int)k; break; }
            }
            if (want >= 0 && cur == want) { logf_("speaker ctl '%s' at-target val=%d", spk[i].n, cur); continue; }
        } else if (cur == atoi(spk[i].v)) { logf_("speaker ctl '%s' at-target val=%d", spk[i].n, cur); continue; }
        int rc = mixer_ctl_get_type(c) == MIXER_CTL_TYPE_ENUM
            ? mixer_ctl_set_enum_by_string(c, spk[i].v)
            : mixer_ctl_set_value(c, 0, atoi(spk[i].v));
        logf_("speaker set '%s'=%s rc=%d now=%d", spk[i].n,
              spk[i].v, rc, mixer_ctl_get_value(c, 0));
        if (rc == 0) g_route_set++;
    }
    struct mixer_ctl *mv = mixer_get_ctl_by_name(
        mx, "mono MUSIC_48000 Playback Volume");
    if (mv) {
        int lo = mixer_ctl_get_range_min(mv);
        int hi = mixer_ctl_get_range_max(mv);
        int rc = (hi > lo && mixer_ctl_get_value(mv, 0) != hi)
                     ? mixer_ctl_set_value(mv, 0, hi) : 0;
        logf_("speaker 'mono MUSIC_48000 Playback Volume' "
              "range %d..%d set=%d rc=%d now=%d", lo, hi, hi,
              rc, mixer_ctl_get_value(mv, 0));
    }
    adda_gain_apply_mx(mx);
}

static void mixer_dump_and_route(void) {
    struct mixer *mx = NULL;
    int card = -1;
    for (int c = 0; c < 4; c++) {
        mx = mixer_open((unsigned)c);
        if (mx) { card = c; break; }
        logf_("mixer_open(%d) FAILED errno=%d %s", c, errno,
              strerror(errno));
        if (card_count() <= c) break;
    }
    if (!mx) return;
    g_pcm_card = card;
    unsigned n = mixer_get_num_ctls(mx);
    g_mixer_ctls = (int)n;
    logf_("mixer card%d ctls=%u", card, n);
    int route = !env_off("WPE_AUDIO_PROBE_ROUTE");
    for (unsigned i = 0; i < n; i++) {
        struct mixer_ctl *ctl = mixer_get_ctl(mx, i);
        if (!ctl) continue;
        const char *name = mixer_ctl_get_name(ctl);
        enum mixer_ctl_type type = mixer_ctl_get_type(ctl);
        unsigned nv = mixer_ctl_get_num_values(ctl);
        int v0 = nv ? mixer_ctl_get_value(ctl, 0) : -1;
        if (!env_on("WPE_AUDIO_PROBE_VERBOSE")) {
            /* media34: 495 ctl lines to kmsg every boot/play is
             * log spam + CPU; only route changes are logged. */
        } else if (type == MIXER_CTL_TYPE_ENUM) {
            char enums[256] = {0};
            for (unsigned k = 0; k < 8; k++) {
                const char *s = mixer_ctl_get_enum_string(ctl, k);
                if (!s) break;
                strncat(enums, k ? "|" : "",
                        sizeof(enums) - strlen(enums) - 1);
                strncat(enums, s, sizeof(enums) - strlen(enums) - 1);
            }
            logf_("mixer ctl[%u] '%s' type=enum nvals=%u val=%d enums=%s",
                  i, name, nv, v0, enums);
        } else {
            logf_("mixer ctl[%u] '%s' type=%s nvals=%u val=%d", i, name,
                  mixer_ctl_get_type_string(ctl), nv, v0);
        }
        if (!route || !name) continue;
        int speakerish = (name_has(name, "speaker") ||
                          name_has(name, "amp") ||
                          name_has(name, "tfa") ||
                          name_has(name, "adda_dl_gain") ||
                          name_has(name, "pga") ||
                          name_has(name, "lineout") ||
                          name_has(name, "dl1") ||
                          name_has(name, "rt5509")) &&
                         !name_has(name, "headset") &&
                         !name_has(name, "earpiece") &&
                         !name_has(name, "receiver") &&
                         !name_has(name, "headphone") &&
                         /* media40: interconnects ("<sink> <src>")
                          * and dsp enables are set only by the
                          * narrow route below, never flipped on
                          * by this heuristic. */
                         !strchr(name, ' ') &&
                         strncasecmp(name, "dsp_", 4) != 0 &&
                         !name_has(name, "swdsp");
        if (!speakerish) continue;
        if (type == MIXER_CTL_TYPE_INT &&
            (name_has(name, "speaker") || name_has(name, "dl1") ||
             name_has(name, "adda") || name_has(name, "pga") ||
             name_has(name, "lineout")) &&
            (name_has(name, "volume") || name_has(name, "gain"))) {
            int lo = mixer_ctl_get_range_min(ctl);
            int hi = mixer_ctl_get_range_max(ctl);
            int target = hi;
            if (v0 < target) {
                int rc = 0;
                for (unsigned vi = 0; vi < nv; vi++) {
                    int r = mixer_ctl_set_value(ctl, vi, target);
                    if (r) rc = r;
                }
                logf_("route set int '%s' %d->%d (range %d..%d) rc=%d",
                      name, v0, target, lo, hi, rc);
                if (rc == 0) g_route_set++;
            }
        } else if (type == MIXER_CTL_TYPE_BOOL && name_has(name, "mute") && v0 != 0) {
            int rc = mixer_ctl_set_value(ctl, 0, 0);
            logf_("route unmute bool '%s' 1->0 rc=%d", name, rc);
            if (rc == 0) g_route_set++;
        } else if (type == MIXER_CTL_TYPE_BOOL && v0 == 0) {
            int rc = mixer_ctl_set_value(ctl, 0, 1);
            logf_("route set bool '%s' 0->1 rc=%d now=%d", name, rc,
                  mixer_ctl_get_value(ctl, 0));
            if (rc == 0) g_route_set++;
        } else if (type == MIXER_CTL_TYPE_ENUM) {
            for (unsigned k = 0; k < 8; k++) {
                const char *s = mixer_ctl_get_enum_string(ctl, k);
                if (!s) break;
                if (name_has(s, "speaker") || !strcasecmp(s, "on") ||
                    name_has(s, "classd") || name_has(s, "classab")) {
                    if ((int)k == v0) break;
                    int rc = mixer_ctl_set_enum_by_string(ctl, s);
                    logf_("route set enum '%s' ->'%s' rc=%d now=%d",
                          name, s, rc, mixer_ctl_get_value(ctl, 0));
                    if (rc == 0) g_route_set++;
                    break;
                }
            }
        }
    }
    if (route) {
        /* media40: narrow pure-AFE route only. Vendor
         * mixer_paths speaker paths are NOT replayed: they
         * can enable dsp_* processing that expects a loaded
         * ADSP (the media38/39 panic root). */
        apply_speaker_route(mx);
    }
    /* media42: relevant ctl inventory (names+values only) so the
     * next log shows AFE clock/power controls we may be missing.
     * Bounded, explicit-play/boot probe only, no writes here. */
    {
        static const char *const needles[] = {
            "clock", "power", "afe", "adda", "i2s", "dl1", "dl12",
            "dsp_", "smartpa", "mi2s", "hpl", "hpr", "mono",
            "gain", "volume", "mute", "switch", "speaker", "amp",
            "tfa", "profile", "vstep", "loud", "ext_", "class",
            "receiver", "earpiece", "headphone", "lineout", "pga",
            NULL};
        int shown = 0;
        /* media44: no 220 cap -- media43 inventory stopped at
         * ctl[307] of 495, exactly where the speaker/amp ctls
         * live. Enum options + int range included. */
        for (unsigned i = 0; i < n; i++) {
            struct mixer_ctl *ctl = mixer_get_ctl(mx, i);
            if (!ctl) continue;
            const char *name = mixer_ctl_get_name(ctl);
            if (!name || !contains_any(name, needles)) continue;
            int v = mixer_ctl_get_num_values(ctl) ?
                        mixer_ctl_get_value(ctl, 0) : -1;
            if (mixer_ctl_get_type(ctl) == MIXER_CTL_TYPE_ENUM) {
                char enums[192] = {0};
                for (unsigned k = 0; k < 8; k++) {
                    const char *e = mixer_ctl_get_enum_string(ctl, k);
                    if (!e) break;
                    strncat(enums, k ? "|" : "",
                            sizeof(enums) - strlen(enums) - 1);
                    strncat(enums, e,
                            sizeof(enums) - strlen(enums) - 1);
                }
                logf_("mixer44 ctl[%u] '%s' type=ENUM val=%d enums=%s",
                      i, name, v, enums);
            } else if (mixer_ctl_get_type(ctl) == MIXER_CTL_TYPE_INT) {
                logf_("mixer44 ctl[%u] '%s' type=INT val=%d range=%d..%d",
                      i, name, v, mixer_ctl_get_range_min(ctl),
                      mixer_ctl_get_range_max(ctl));
            } else {
                logf_("mixer44 ctl[%u] '%s' type=%s val=%d", i, name,
                      mixer_ctl_get_type_string(ctl), v);
            }
            shown++;
        }
        logf_("mixer44 inventory shown=%d of %u ctls", shown, n);
    }
    mixer_close(mx);
    logf_("mixer route writes ok=%d (route=%d)", g_route_set, route);
}


/* Re-apply the narrow speaker route after PCM open: DAPM can
 * drop route controls when the stream starts. media40: same
 * dsp-off + DL1->I2S3/ADDA_DL only, no mixer_paths replay. */
static void route_reapply(void) {
    int card = g_pcm_card >= 0 ? g_pcm_card : 0;
    struct mixer *mx = mixer_open((unsigned)card);
    if (!mx) { logf_("route_reapply mixer_open(%d) FAILED", card); return; }
    apply_speaker_route(mx);
    mixer_close(mx);
    logf_("route_reapply done (narrow AFE route)");
}


/* ---- media44 amp re-init helpers (explicit play only) ----------
 * Force-write a control even when already at target: the vivo
 * tfa driver's put_switch_mixer / boot_init only runs on a real
 * put, and media41 skip-at-target meant it never re-ran after
 * the .cnt became reachable. Toggles are brief (< ring drain
 * time) so DMA/clock keep running while the amp re-inits. */
static void ctl_force_put(struct mixer *mx, const char *name,
                          const char *value) {
    struct mixer_ctl *c = mixer_get_ctl_by_name(mx, name);
    if (!c) { logf_("tfa44 ctl '%s' ABSENT", name); return; }
    int before = mixer_ctl_get_value(c, 0);
    int rc = mixer_ctl_get_type(c) == MIXER_CTL_TYPE_ENUM
        ? mixer_ctl_set_enum_by_string(c, value)
        : mixer_ctl_set_value(c, 0, atoi(value));
    logf_("tfa44 force '%s' %d->%s rc=%d now=%d", name, before,
          value, rc, mixer_ctl_get_value(c, 0));
}
static struct mixer *mixer_open_card(void) {
    int card = g_pcm_card >= 0 ? g_pcm_card : 0;
    struct mixer *mx = mixer_open((unsigned)card);
    if (!mx) logf_("tfa44 mixer_open(%d) FAILED", card);
    return mx;
}
static void adda_gain_apply(void) {
    struct mixer *mx = mixer_open_card();
    if (!mx) { g_vol_adda_dirty = 0; return; }
    adda_gain_apply_mx(mx);
    mixer_close(mx);
}
/* SmartPA off -> MI2S clock on -> SmartPA on: clock present
 * before amp power-up (kernel: check_Mtp PLL powerdown /
 * reset_Mtp No Clock), .cnt staged before this runs. */
static void amp_toggle_smartpa(void) {
    struct mixer *mx = mixer_open_card();
    if (!mx) return;
    ctl_force_put(mx, "SmartPA Switch", "0");
    usleep(60000);
    ctl_force_put(mx, "Vivo MI2S Clock", "ON");
    ctl_force_put(mx, "SmartPA Switch", "1");
    mixer_close(mx);
    logf_("tfa44 smartpa toggle done");
}
static void amp_toggle_extamp_hplhpr(void) {
    struct mixer *mx = mixer_open_card();
    if (!mx) return;
    ctl_force_put(mx, "Ext_Speaker_Amp Switch", "0");
    ctl_force_put(mx, "HPL Mux", "Open");
    ctl_force_put(mx, "HPR Mux", "Open");
    usleep(60000);
    ctl_force_put(mx, "HPL Mux", "LoudSPK Playback");
    ctl_force_put(mx, "HPR Mux", "LoudSPK Playback");
    ctl_force_put(mx, "Ext_Speaker_Amp Switch", "1");
    mixer_close(mx);
    logf_("tfa44 extamp+hpl/hpr toggle done");
}
/* Live route-mode switch on the consuming stream: narrow route
 * clears the other sink's DL1 interconnects. */
static void amp_route_mode_live(int mode) {
    g_route_mode = mode;
    route_reapply();
    logf_("tfa44 route_mode=%d live (%s)", mode,
          mode == 1 ? "ADDA-only" : mode == 2 ? "I2S3-only" : "both");
}
/* HW Gain 1/2 boost (capped 4x), returns saved values via
 * out params; restore with amp_hw_gain_restore. */
static int g_hw_gain_saved[2] = { -1, -1 };
static void amp_hw_gain_boost(void) {
    struct mixer *mx = mixer_open_card();
    if (!mx) return;
    static const char *const names[2] = { "HW Gain 1", "HW Gain 2" };
    for (int i = 0; i < 2; i++) {
        struct mixer_ctl *c = mixer_get_ctl_by_name(mx, names[i]);
        if (!c) { logf_("tfa44 ctl '%s' ABSENT", names[i]); continue; }
        int cur = mixer_ctl_get_value(c, 0);
        int lo = mixer_ctl_get_range_min(c);
        int hi = mixer_ctl_get_range_max(c);
        g_hw_gain_saved[i] = cur;
        long target = (long)cur * 4;
        if (target > hi) target = hi;
        if (target <= cur) {
            logf_("tfa44 '%s' cur=%d range=%d..%d no boost room",
                  names[i], cur, lo, hi);
            continue;
        }
        int rc = mixer_ctl_set_value(c, 0, (int)target);
        logf_("tfa44 '%s' %d->%ld (range %d..%d) rc=%d now=%d",
              names[i], cur, target, lo, hi, rc,
              mixer_ctl_get_value(c, 0));
    }
    mixer_close(mx);
}
static void amp_hw_gain_restore(void) {
    struct mixer *mx = mixer_open_card();
    if (!mx) return;
    static const char *const names[2] = { "HW Gain 1", "HW Gain 2" };
    for (int i = 0; i < 2; i++) {
        if (g_hw_gain_saved[i] < 0) continue;
        struct mixer_ctl *c = mixer_get_ctl_by_name(mx, names[i]);
        if (c) {
            int rc = mixer_ctl_set_value(c, 0, g_hw_gain_saved[i]);
            logf_("tfa44 '%s' restored=%d rc=%d", names[i],
                  g_hw_gain_saved[i], rc);
        }
        g_hw_gain_saved[i] = -1;
    }
    mixer_close(mx);
}

/* ---- mmap PCM output (media31): the only sample path ------------
 * pcm_writei copies in-kernel and panics on PD2031 (see header).
 * Here user space stores into the mmap ring itself: one aligned
 * volatile 32-bit store per stereo frame (16-bit for mono), never
 * memcpy. Worst case on device memory is SIGBUS in this process. */
static volatile sig_atomic_t g_play_stop;
static void play_stop_handler(int sig) { (void)sig; g_play_stop = 1; }

struct mmap_out {
    struct pcm *pcm;
    struct pcm *backend; /* hostless ADDA_DL_I2S_OUT, kept open */
    unsigned channels, rate, dev;
    int backend_dev, linked, started, backend_started;
    unsigned start_threshold; /* media41 matrix */
    int start_order; /* 0 FE-then-BE, 1 BE-first, 2 FE-manual-then-BE */
    unsigned long long frames_written;
};

/* media35: hw_ptr/avail are the decisive evidence media34 lacked.
 * FE dev0 committed a full ring, avail stayed 0, pcm_start said
 * EBADFD (already RUNNING or SETUP) and pcm_wait returned
 * instantly 16x, so the "3 s" stall abort fired in 1 ms and the
 * song exited 0 after 4096 frames. Log the ring state at every
 * transition so the next log names the stuck stage. */
static void mmap_out_state(struct mmap_out *o, const char *where) {
    unsigned hw = 0, avail = 0;
    struct timespec ts = {0};
    int hrc = o->pcm ? pcm_mmap_get_hw_ptr(o->pcm, &hw, &ts) : -1;
    int arc = o->pcm ? pcm_get_htimestamp(o->pcm, &avail, &ts) : -1;
    logf_("pcm state %s dev%u hw_ptr=%u (rc=%d) avail=%u (rc=%d) "
          "written=%llu linked=%d started=%d backend_started=%d",
          where, o->dev, hw, hrc, avail, arc, o->frames_written,
          o->linked, o->started, o->backend_started);
}

/* Start FE (and the linked hostless backend with it) after the
 * first commit. media34 started the backend alone BEFORE any FE
 * frame existed: prepare=0 start=EPIPE, every time. A hostless
 * BE with no FE running has nothing to clock it; ALSA pcm_link
 * makes FE+BE start atomically, and where link is refused the
 * backend is started explicitly after the FE. EBADFD here means
 * start_threshold already auto-started the FE (RUNNING), which
 * is success, not failure. */
static void mmap_out_start(struct mmap_out *o) {
    if (o->started) return;
    int src = pcm_start(o->pcm);
    logf_("pcm_start fe dev%u rc=%d err='%s' linked=%d", o->dev,
          src, pcm_get_error(o->pcm), o->linked);
    if (src == 0 || src == -EBADFD || errno == EBADFD)
        o->started = 1;
    if (o->backend && !o->backend_started && g_backend_mode != 2) {
        if (o->linked && o->started) {
            o->backend_started = 1; /* started with the FE */
        } else {
            int brc = pcm_start(o->backend);
            logf_("backend hostless dev%d start-after-fe rc=%d "
                  "err='%s'", o->backend_dev, brc,
                  pcm_get_error(o->backend));
            if (brc == 0 || brc == -EBADFD || errno == EBADFD)
                o->backend_started = 1;
        }
    }
    mmap_out_state(o, "after-start");
}

static int mmap_out_open_ex(struct mmap_out *o, int card, unsigned dev,
                         unsigned rate, unsigned channels,
                         unsigned start_threshold, int start_order) {
    struct pcm_config cfg = {0};
    cfg.channels = channels;
    cfg.rate = rate;
    cfg.period_size = g_period_size ? g_period_size : 1024;
    cfg.period_count = 4;
    cfg.format = PCM_FORMAT_S16_LE;
    /* media35: full-ring start_threshold (the MTK HAL deep-buffer
     * shape), so the FE does not auto-start on a partial commit
     * before the backend is linked/ready; mmap_out_start() then
     * starts FE+BE explicitly after the first full commit. */
    cfg.start_threshold = start_threshold ? start_threshold : 4096;
    cfg.stop_threshold = cfg.period_size * cfg.period_count;
    cfg.avail_min = cfg.period_size;
    memset(o, 0, sizeof(*o));
    o->start_threshold = cfg.start_threshold;
    o->start_order = start_order;
    o->channels = channels; o->rate = rate; o->dev = dev;
    o->backend_dev = -1;
    /* media40: backend FIRST. The hostless ADDA_DL_I2S_OUT
     * backend is opened and prepared before the FE exists, so
     * DAPM powers the BE path before FE start; media35 opened
     * FE first and the backend link came back -1 with nothing
     * consuming. Start is still deferred to first commit
     * (backend alone start=EPIPE, media34). At boot (sine off)
     * nothing is started: no beep, no disturbance. */
    {
        FILE *f = fopen("/proc/asound/pcm", "r");
        char line[256]; int bdev = -1;
        while (f && fgets(line, sizeof(line), f)) {
            int c = -1, dv = -1;
            if (sscanf(line, "%d-%d:", &c, &dv) == 2 && c == card &&
                strstr(line, "Hostless_ADDA_DL_I2S_OUT"))
                bdev = dv;
        }
        if (f) fclose(f);
        if (g_backend_mode == 1) {
            logf_("backend hostless SKIPPED (media42 no-backend variant)");
        } else if (bdev >= 0 && (unsigned)bdev != dev) {
            struct pcm_config bcfg = cfg;
            o->backend = pcm_open((unsigned)card, (unsigned)bdev,
                                  PCM_OUT, &bcfg);
            if (o->backend && pcm_is_ready(o->backend)) {
                o->backend_dev = bdev;
                errno = 0;
                int prc = g_backend_mode == 2 ? 0 : pcm_prepare(o->backend);
                int perr = errno;
                logf_("backend hostless dev%d opened+prepared "
                      "BEFORE fe dev%u prepare=%d (errno=%d %s) "
                      "err='%s' (start deferred to first commit)",
                      bdev, dev, prc, perr, strerror(perr),
                      pcm_get_error(o->backend));
            } else {
                logf_("backend hostless dev%d NOT READY: %s", bdev,
                      o->backend ? pcm_get_error(o->backend) : "NULL");
                if (o->backend) pcm_close(o->backend);
                o->backend = NULL;
            }
        } else {
            logf_("backend hostless ADDA_DL_I2S_OUT not found "
                  "(bdev=%d)", bdev);
        }
    }
    o->pcm = pcm_open((unsigned)card, dev, PCM_OUT | PCM_MMAP, &cfg);
    if (!o->pcm) {
        logf_("pcm_open mmap card%d dev%u %uHz %uch -> NULL errno=%d %s",
              card, dev, rate, channels, errno, strerror(errno));
        if (o->backend) { pcm_close(o->backend); o->backend = NULL; }
        return -1;
    }
    if (!pcm_is_ready(o->pcm)) {
        logf_("pcm_open mmap card%d dev%u %uHz %uch NOT READY: %s",
              card, dev, rate, channels, pcm_get_error(o->pcm));
        pcm_close(o->pcm); o->pcm = NULL;
        if (o->backend) { pcm_close(o->backend); o->backend = NULL; }
        return -1;
    }
    logf_("pcm_open mmap card%d dev%u %uHz %uch READY "
          "(backend dev%d already open+prepared)", card, dev,
          rate, channels, o->backend_dev);
    if (o->backend && g_backend_mode != 2) {
        errno = 0;
        int lrc = pcm_link(o->pcm, o->backend);
        int lerr = errno;
        o->linked = lrc == 0;
        logf_("backend hostless dev%d link=%d (errno=%d %s) "
              "err='%s'", o->backend_dev, lrc, lerr,
              strerror(lerr), pcm_get_error(o->backend));
    }
    return 0;
}

static int mmap_out_open(struct mmap_out *o, int card, unsigned dev,
                         unsigned rate, unsigned channels) {
    return mmap_out_open_ex(o, card, dev, rate, channels, 4096, 0);
}

/* Write S16 interleaved frames; returns frames written or -1. */
static long mmap_out_write(struct mmap_out *o, const short *buf,
                           unsigned frames) {
    unsigned done = 0;
    long long stall_since = 0, stall_log = 0;
    int recovered = 0;
    while (done < frames && !g_play_stop) {
        void *areas = NULL;
        unsigned offset = 0, avail = frames - done;
        if (pcm_mmap_begin(o->pcm, &areas, &offset, &avail) < 0 ||
            !areas) {
            logf_("pcm_mmap_begin FAILED err='%s'", pcm_get_error(o->pcm));
            mmap_out_state(o, "begin-failed");
            return done ? (long)done : -1;
        }
        if (avail == 0) {
            /* Ring full, DMA not consuming yet. media34 counted
             * pcm_wait() calls as time, but pcm_wait returns
             * instantly on this device (POLLERR/XRUN state), so
             * 16 "200 ms" waits burned in 1 ms and the song
             * exited after one ring. media35: real wall clock,
             * 3 s deadline, 10 ms sleeps, state logged, one
             * prepare+start recovery for a true XRUN. Pause is
             * SIGSTOP, so the deadline cannot fire while paused
             * (the process is frozen, now_ms stands still with
             * it in wall terms only if resumed promptly; a long
             * pause resumes into one recovery attempt, then the
             * deadline restarts below). */
            long long now = now_ms();
            if (!stall_since) {
                static long long last_first_log = 0;
                stall_since = stall_log = now;
                mmap_out_start(o);
                if (now - last_first_log >= 5000) {
                    last_first_log = now;
                    mmap_out_state(o, "avail0-first");
                }
            }
            if (now - stall_log >= 5000) {
                stall_log = now;
                mmap_out_state(o, "avail0-stall");
            }
            if (now - stall_since > 3000) {
                if (!recovered) {
                    recovered = 1;
                    int prc = pcm_prepare(o->pcm);
                    o->started = 0;
                    logf_("avail=0 for 3 s, XRUN recovery "
                          "prepare rc=%d err='%s'", prc,
                          pcm_get_error(o->pcm));
                    mmap_out_start(o);
                    stall_since = now_ms();
                    continue;
                }
                logf_("mmap stall abort: DMA not consuming after "
                      "%llu frames (wall-clock 3 s + recovery)",
                      o->frames_written);
                mmap_out_state(o, "stall-abort");
                return done ? (long)done : -1;
            }
            int wrc = pcm_wait(o->pcm, 50);
            if (wrc < 0) usleep(10000); /* instant-return guard */
            continue;
        }
        stall_since = 0;
        if (o->frames_written == 0)
            logf_("mmap areas=%p offset=%u avail=%u align16=%d",
                  areas, offset, avail,
                  (int)(((uintptr_t)areas & 15) == 0));
        if (o->channels == 2) {
            volatile uint32_t *dst =
                (volatile uint32_t *)areas + offset;
            const uint32_t *src =
                (const uint32_t *)(buf + done * 2);
            for (unsigned i = 0; i < avail; i++) dst[i] = src[i];
        } else {
            volatile uint16_t *dst =
                (volatile uint16_t *)areas + offset;
            for (unsigned i = 0; i < avail; i++)
                dst[i] = (uint16_t)buf[done + i];
        }
        int committed = pcm_mmap_commit(o->pcm, offset, avail);
        if (committed < 0) {
            logf_("pcm_mmap_commit FAILED err='%s'",
                  pcm_get_error(o->pcm));
            mmap_out_state(o, "commit-failed");
            if (recovered) return done ? (long)done : -1;
            recovered = 1;
            pcm_prepare(o->pcm);
            o->started = 0;
            continue;
        }
        done += (unsigned)committed;
        o->frames_written += (unsigned)committed;
        /* First commit stands in the ring: start FE+BE now
         * (linked atomically where pcm_link held). */
        if (!o->started) mmap_out_start(o);
    }
    return (long)done;
}

/* media35 dev selection: commit one ring of silence (explicit
 * play only, never at boot) and watch whether DMA consumes it.
 * media34 assumed dev0 and died on it; if dev0's DAPM path is
 * not the speaker FE, another Playback_* FE may consume. A dev
 * that consumes silence will consume the song; a dev that does
 * not is closed and the next is tried, each bounded. */
static int mmap_out_consumes(struct mmap_out *o, int wait_ms) {
    void *areas = NULL;
    unsigned offset = 0, avail = 4096;
    if (pcm_mmap_begin(o->pcm, &areas, &offset, &avail) < 0 ||
        !areas || avail == 0) {
        logf_("probe dev%u begin FAILED avail=%u err='%s'", o->dev,
              avail, pcm_get_error(o->pcm));
        logf_("VERDICT consumes=no dev%u (mmap begin failed)", o->dev);
        return 0;
    }
    volatile uint32_t *dst = (volatile uint32_t *)areas + offset;
    for (unsigned i = 0; i < avail; i++) dst[i] = 0;
    /* media41 start-order matrix (explicit play only, bounded,
     * no HAL/writei): 1 = backend pcm_start BEFORE FE commit;
     * 2 = FE manual pcm_start before commit, backend after. */
    if (o->start_order == 1 && o->backend && !o->backend_started) {
        int brc = pcm_start(o->backend);
        logf_("matrix BE-first backend dev%d pcm_start rc=%d err='%s'",
              o->backend_dev, brc, pcm_get_error(o->backend));
        if (brc == 0) o->backend_started = 1;
    } else if (o->start_order == 2 && !o->started) {
        int src = pcm_start(o->pcm);
        logf_("matrix FE-manual fe dev%u pcm_start(pre-commit) rc=%d "
              "err='%s'", o->dev, src, pcm_get_error(o->pcm));
        if (src == 0) o->started = 1;
    }
    int committed = pcm_mmap_commit(o->pcm, offset, avail);
    logf_("probe dev%u committed=%d/%u", o->dev, committed, avail);
    if (committed <= 0) {
        logf_("VERDICT consumes=no dev%u (commit failed)", o->dev);
        return 0;
    }
    o->frames_written += (unsigned)committed;
    if (o->start_order == 2 && o->backend && !o->backend_started) {
        int brc = pcm_start(o->backend);
        logf_("matrix FE-manual backend dev%d pcm_start(after-fe) "
              "rc=%d err='%s'", o->backend_dev, brc,
              pcm_get_error(o->backend));
        if (brc == 0) o->backend_started = 1;
        mmap_out_state(o, "after-start");
    } else if (!o->started) {
        mmap_out_start(o);
    }
    /* media40: judge by the consumer -- hw_ptr advancing or
     * avail reopening within the bounded wait (~700 ms). */
    /* media43: media42 consumes=yes was partly a large-buffer
     * artifact (avail>0 with ring not full). Real consumption
     * began after fill -> XRUN prepare -> start. Replicate that
     * sequence immediately, then require hw_ptr advance. */
    {
        int prc = pcm_prepare(o->pcm);
        o->started = 0;
        logf_("probe dev%u media43 prepare rc=%d err='%s'", o->dev,
              prc, pcm_get_error(o->pcm));
        mmap_out_start(o);
        /* refill ring with silence after prepare */
        for (int k = 0; k < 8; k++) {
            void *a2 = NULL; unsigned off2 = 0, av2 = 65536;
            if (pcm_mmap_begin(o->pcm, &a2, &off2, &av2) < 0 || !a2 || !av2) break;
            volatile uint32_t *d2 = (volatile uint32_t *)a2 + off2;
            for (unsigned i = 0; i < av2; i++) d2[i] = 0;
            int c2 = pcm_mmap_commit(o->pcm, off2, av2);
            if (c2 <= 0) break;
            o->frames_written += (unsigned)c2;
            if (av2 < 4096) break;
        }
        if (!o->started) mmap_out_start(o);
    }
    unsigned hw0 = 0;
    struct timespec ts = {0};
    int hrc0 = pcm_mmap_get_hw_ptr(o->pcm, &hw0, &ts);
    logf_("probe dev%u hw_ptr baseline=%u (rc=%d), watching "
          "hw_ptr/avail for %d ms", o->dev, hw0, hrc0, wait_ms);
    long long t0 = now_ms();
    while (now_ms() - t0 < wait_ms && !g_play_stop) {
        int a = pcm_mmap_avail(o->pcm);
        unsigned hw = 0;
        int hrc = pcm_mmap_get_hw_ptr(o->pcm, &hw, &ts);
        if (hrc == 0 && hw != hw0) { (void)a;
            logf_("probe dev%u CONSUMES avail=%d hw_ptr=%u->%u "
                  "after %lld ms", o->dev, a, hw0, hw,
                  now_ms() - t0);
            mmap_out_state(o, "probe-ok");
            logf_("VERDICT consumes=yes dev%u (pure AFE, no HAL)",
                  o->dev);
            return 1;
        }
        usleep(20000);
    }
    logf_("probe dev%u no consumption in %d ms", o->dev, wait_ms);
    mmap_out_state(o, "probe-dead");
    logf_("VERDICT consumes=no dev%u (hw_ptr/avail frozen, "
          "pure AFE attempt bounded)", o->dev);
    return 0;
}

static void mmap_out_close(struct mmap_out *o, int drain) {
    if (!o->pcm) return;
    if (drain && o->started && !g_play_stop) {
        /* Let the ring (4x1024 frames) play out. */
        usleep((useconds_t)(4096ULL * 1000000ULL / o->rate) + 50000);
    }
    mmap_out_state(o, "close");
    if (o->linked) pcm_unlink(o->pcm);
    pcm_stop(o->pcm);
    pcm_close(o->pcm);
    o->pcm = NULL;
    if (o->backend) {
        pcm_stop(o->backend);
        pcm_close(o->backend);
        o->backend = NULL;
    }
}

/* Playback device list from /proc/asound/pcm, DSP-named skipped. */
static int playback_devs(int card, unsigned *devs, int max) {
    int n = 0;
    FILE *f = fopen("/proc/asound/pcm", "r");
    char line[256];
    while (f && fgets(line, sizeof(line), f)) {
        int c = -1, dv = -1;
        if (sscanf(line, "%d-%d:", &c, &dv) != 2 || c != card) continue;
        if (!strcasestr(line, "playback")) continue;
        if (strcasestr(line, "dsp") || strcasestr(line, "offload") ||
            strcasestr(line, "a2dp") || strcasestr(line, "voip"))
            continue;
        if (n < max) devs[n++] = (unsigned)dv;
    }
    if (f) fclose(f);
    if (n == 0 && max >= 4) { devs[0]=0; devs[1]=1; devs[2]=2; devs[3]=3; n=4; }
    return n;
}

static void pcm_child(void) {
    static const struct { unsigned rate, ch; } cfgs[] = {
        {48000, 2}, {44100, 2}, {48000, 1}, {16000, 1},
    };
    int card = g_pcm_card >= 0 ? g_pcm_card : 0;
    /* Default ON via mmap (see header); =0 skips. This child is
     * forked with a timeout, so even a SIGBUS here is contained. */
    int sine = env_on("WPE_AUDIO_PROBE_SINE"); /* default OFF: no boot beep (ovo 2026-12-17) */
    unsigned devs[16];
    int ndevs = playback_devs(card, devs, 16);
    logf_("pcm trying %d playback devs on card%d, first=%u sine=%d",
          ndevs, card, devs[0], sine);
    for (int di = 0; di < ndevs && di < 6; di++) { unsigned dev = devs[di];
        for (unsigned c = 0; c < sizeof(cfgs) / sizeof(cfgs[0]); c++) {
            struct mmap_out out;
            if (mmap_out_open(&out, card, dev, cfgs[c].rate,
                              cfgs[c].ch) < 0)
                continue;
            route_reapply();
            /* wrc: 0 = sine frames really written, -2 = sine off
             * (no frames, verdict must not claim viable), -1 fail. */
            int wrc = -2;
            if (sine) {
                unsigned frames = cfgs[c].rate * 6 / 10; /* 0.6 s */
                static short sine_buf[48000 * 6 / 10 * 2];
                for (unsigned i = 0; i < frames; i++) {
                    double t = (double)i / cfgs[c].rate;
                    double env = i < 480 ? i / 480.0
                                 : (frames - i < 480
                                        ? (frames - i) / 480.0 : 1.0);
                    short v = (short)(24000 * env *
                                      sin(2 * M_PI * (440 + dev * 110) * t));
                    for (unsigned ch = 0; ch < cfgs[c].ch; ch++)
                        sine_buf[i * cfgs[c].ch + ch] = v;
                }
                long long t0 = now_ms();
                long done = mmap_out_write(&out, sine_buf, frames);
                wrc = (done == (long)frames) ? 0 : -1;
                logf_("mmap sine440 card%d dev%u frames=%ld/%u rc=%d "
                      "elapsed=%lld ms (expect ~600 if really playing)",
                      card, dev, done, frames, wrc, now_ms() - t0);
            }
            int tfd = open(result_path_buf("audio-probe-pcm.txt"),
                           O_WRONLY | O_CREAT | O_TRUNC, 0644);
            if (tfd >= 0) {
                char tb[96];
                int tl = snprintf(tb, sizeof(tb), "%d %u %d %llu\n",
                                  card, dev, wrc,
                                  out.frames_written);
                if (write(tfd, tb, (size_t)tl) < 0) { /* parent logs */ }
                close(tfd);
            }
            mmap_out_close(&out, sine && wrc == 0);
            if (!sine) return;
            break; /* next dev: sweep every playback dev so the
                    * audible one is heard (pitch rises per dev) */
        }
    }
    logf_("pcm: NO dev/config combination opened ready (mmap) on "
          "card%d", card);
}

/* ---- HAL dlopen evidence + service spawn ------------------------ */


/* media22: tfa98xx amp may be unbound because its .cnt firmware
 * was unreachable at kernel probe time (vendor not mounted yet).
 * After staging firmware into /lib/firmware, retry the i2c bind. */
static void tfa_bind_retry(void) {
    ap_dir *d = ap_opendir("/sys/bus/i2c/devices");
    if (!d) return;
    struct dirent *e;
    while ((e = ap_readdir(d)) != NULL) {
        if (e->d_name[0] == '.') continue;
        char path[1024], name[128] = {0};
        snprintf(path, sizeof(path), "/sys/bus/i2c/devices/%s/name",
                 e->d_name);
        read_first_line(path, name, sizeof(name));
        if (!name_has(name, "tfa98")) continue;
        snprintf(path, sizeof(path), "/sys/bus/i2c/devices/%s/driver",
                 e->d_name);
        char link[512] = {0};
        if (readlink(path, link, sizeof(link) - 1) > 0) {
            logf_("tfa %s already bound driver=%s", e->d_name, link);
            g_tfa_bound = 1;
            continue;
        }
        static const char *const drvs[] = { "tfa98xx", "tfa9894", NULL };
        for (int i = 0; drvs[i]; i++) {
            snprintf(path, sizeof(path),
                     "/sys/bus/i2c/drivers/%s/bind", drvs[i]);
            int fd = open(path, O_WRONLY);
            if (fd < 0) {
                logf_("tfa bind %s via %s open FAILED errno=%d %s",
                      e->d_name, drvs[i], errno, strerror(errno));
                continue;
            }
            ssize_t w = write(fd, e->d_name, strlen(e->d_name));
            int er = errno; close(fd);
            logf_("tfa bind %s via %s write=%zd errno=%d %s",
                  e->d_name, drvs[i], w, w < 0 ? er : 0,
                  w < 0 ? strerror(er) : "ok");
            if (w >= 0) { g_tfa_bound = 1; break; }
        }
    }
    ap_closedir(d);
}


/* ---- media44: tfa98xx container staging + amp state dump -------
 * Kernel (vivo tfa9894 driver) strings: config
 * tfa98xx_PD2031.cnt, SmartPA boot_init, container_loaded,
 * debugfs FW_debug/fw_state/dsp_state. The .cnt never matched
 * kFwNeedles before media44, so it was never staged where
 * request_firmware looks (/lib/firmware). Stage explicitly
 * from every plausible vendor location, log what exists. */

static int g_cnt_found, g_cnt_staged;
static void tfa_cnt_walk(const char *path, int depth) {
    if (depth > 5 || g_cnt_found > 20) return;
    ap_dir *dir = ap_opendir(path);
    if (!dir) return;
    struct dirent *e;
    while ((e = ap_readdir(dir)) != NULL) {
        if (e->d_name[0] == '.') continue;
        char full[1024];
        snprintf(full, sizeof(full), "%s/%s", path, e->d_name);
        struct stat st;
        if (lstat(full, &st) != 0) continue;
        if (S_ISDIR(st.st_mode)) { tfa_cnt_walk(full, depth + 1); continue; }
        if (!S_ISREG(st.st_mode)) continue;
        if (!name_has(e->d_name, "tfa98") &&
            !strcasestr(e->d_name, ".cnt")) continue;
        g_cnt_found++;
        char dst[1024];
        snprintf(dst, sizeof(dst), "/lib/firmware/%s", e->d_name);
        logf_("tfa46 cnt hit %s (%lld B)", full, (long long)st.st_size);
        if (exists_path(dst)) continue;
        if (symlink(full, dst) == 0 || copy_file_bounded(full, dst) == 0)
            g_cnt_staged++;
        else
            logf_("tfa46 cnt stage %s FAILED errno=%d %s", full,
                  errno, strerror(errno));
    }
    ap_closedir(dir);
}
static void tfa_cnt_stage(void) {
    /* media45: found=0 in the firmware dirs (media44 log), so
     * walk the mounted partitions recursively (depth 5,
     * bounded) for any .cnt / tfa98 file and log every hit. */
    static const char *const dirs[] = {
        "/vendor", "/odm", "/system", "/product", "/mnt/vendor",
        "/mnt/system", "/persist", NULL
    };
    g_cnt_found = 0; g_cnt_staged = 0;
    mkdir("/lib/firmware", 0755);
    for (int d = 0; dirs[d]; d++) tfa_cnt_walk(dirs[d], 0);
    int found = g_cnt_found, staged = g_cnt_staged;
    char cur[512] = {0};
    read_first_line("/sys/module/firmware_class/parameters/path",
                    cur, sizeof(cur));
    logf_("tfa46 cnt found=%d staged=%d firmware_class_path='%s'",
          found, staged, cur);
}

/* Last tfa/smartpa dmesg lines (boot_init, load fail, put_switch,
 * calibration): the amp's own verdict, previously never pulled
 * at play time. */
static void tfa_dmesg_tail(const char *label) {
    static char buf[1 << 20];
    long n = -1;
#ifdef SYS_syslog
    n = syscall(SYS_syslog, 3, buf, (int)sizeof(buf) - 1);
#endif
    if (n <= 0) {
        logf_("tfa44 dmesg[%s] syslog failed errno=%d", label, errno);
        return;
    }
    buf[n] = 0;
    static const char *const nd[] = { "tfa98", "smartpa", "smart_pa",
                                      NULL };
    /* Two passes over a copy: count, then log the last 40. */
    static char copy[1 << 20];
    memcpy(copy, buf, (size_t)n + 1);
    int total = 0;
    char *save = NULL;
    for (char *line = strtok_r(copy, "\n", &save); line;
         line = strtok_r(NULL, "\n", &save))
        if (contains_any(line, nd)) total++;
    memcpy(copy, buf, (size_t)n + 1);
    int idx = 0, logged = 0;
    save = NULL;
    for (char *line = strtok_r(copy, "\n", &save); line;
         line = strtok_r(NULL, "\n", &save)) {
        if (!contains_any(line, nd)) continue;
        idx++;
        if (idx <= total - 40) continue;
        logf_("tfa44 dmesg[%s]| %.300s", label, line);
        logged++;
    }
    logf_("tfa44 dmesg[%s] tfa_lines=%d logged_last=%d", label,
          total, logged);
}

static void tfa_dump_dir(const char *label, const char *path,
                         int read_vals) {
    ap_dir *d = ap_opendir(path);
    if (!d) {
        logf_("tfa44 [%s] dir %s absent", label, path);
        return;
    }
    struct dirent *e;
    int shown = 0;
    while ((e = ap_readdir(d)) != NULL && shown < 40) {
        if (e->d_name[0] == '.') continue;
        char full[1024];
        snprintf(full, sizeof(full), "%s/%s", path, e->d_name);
        struct stat st;
        int isdir = stat(full, &st) == 0 && S_ISDIR(st.st_mode);
        char val[256] = {0};
        int have = 0;
        if (read_vals && !isdir &&
            strcmp(e->d_name, "uevent") != 0 &&
            strcmp(e->d_name, "modalias") != 0)
            have = read_first_line(full, val, sizeof(val)) == 0;
        logf_("tfa44 [%s] %s%s%s%s", label, full, isdir ? "/" : "",
              have ? " = " : "", have ? val : "");
        shown++;
    }
    ap_closedir(d);
}

/* debugfs reads run in a forked child: FW_debug semantics are
 * unknown (register dump vs trigger), a hang must not take the
 * player with it. Read-only. */
static const char *g_tfa_label;
static void tfa_debugfs_child(void) {
    const char *label = g_tfa_label;
    static const char *const roots[] = {
        "/sys/kernel/debug/tfa98xx", "/sys/kernel/debug/tfa9894",
        "/sys/kernel/debug/smartpa", NULL
    };
    for (int i = 0; roots[i]; i++)
        if (exists_path(roots[i])) tfa_dump_dir(label, roots[i], 1);
    ap_dir *d = ap_opendir("/sys/kernel/debug");
    if (d) {
        struct dirent *e;
        while ((e = ap_readdir(d)) != NULL) {
            if (name_has(e->d_name, "tfa") ||
                name_has(e->d_name, "smartpa") ||
                name_has(e->d_name, "FW_debug")) {
                char full[1024];
                snprintf(full, sizeof(full), "/sys/kernel/debug/%s",
                         e->d_name);
                struct stat st;
                if (stat(full, &st) == 0 && S_ISDIR(st.st_mode))
                    tfa_dump_dir(label, full, 1);
                else {
                    char val[512] = {0};
                    int have = read_first_line(full, val,
                                               sizeof(val)) == 0;
                    logf_("tfa44 [%s] %s%s%s", label, full,
                          have ? " = " : "", have ? val : "");
                }
            }
        }
        ap_closedir(d);
    }
    /* ASoC codec debugfs: per-codec dirs carry DAPM/reg state. */
    d = ap_opendir("/sys/kernel/debug/asoc");
    if (d) {
        struct dirent *e;
        while ((e = ap_readdir(d)) != NULL) {
            if (!name_has(e->d_name, "tfa") &&
                !name_has(e->d_name, "smartpa") &&
                !name_has(e->d_name, "mt6359") &&
                !name_has(e->d_name, "mt6853"))
                continue;
            char full[1024];
            snprintf(full, sizeof(full), "/sys/kernel/debug/asoc/%s",
                     e->d_name);
            struct stat st;
            if (stat(full, &st) == 0 && S_ISDIR(st.st_mode))
                tfa_dump_dir(label, full, 1);
        }
        ap_closedir(d);
    }
}

static void tfa_state_dump(const char *label) {
    /* i2c amp device attrs. */
    ap_dir *d = ap_opendir("/sys/bus/i2c/devices");
    if (d) {
        struct dirent *e;
        while ((e = ap_readdir(d)) != NULL) {
            if (e->d_name[0] == '.') continue;
            char path[1024], name[128] = {0};
            snprintf(path, sizeof(path),
                     "/sys/bus/i2c/devices/%s/name", e->d_name);
            read_first_line(path, name, sizeof(name));
            if (!name_has(name, "tfa98") && !name_has(name, "speaker"))
                continue;
            char link[512] = {0};
            snprintf(path, sizeof(path),
                     "/sys/bus/i2c/devices/%s/driver", e->d_name);
            ssize_t ln = readlink(path, link, sizeof(link) - 1);
            if (ln > 0) link[ln] = 0;
            logf_("tfa44 [%s] i2c %s name=%s driver=%s", label,
                  e->d_name, name, ln > 0 ? link : "NONE");
            snprintf(path, sizeof(path), "/sys/bus/i2c/devices/%s",
                     e->d_name);
            tfa_dump_dir(label, path, 1);
        }
        ap_closedir(d);
    }
    g_tfa_label = label;
    fork_timeout("tfa44-debugfs", tfa_debugfs_child, 3000);
    dump_file("/proc/asound/card0/pcm0p/sub0/status", 12);
    dump_file("/proc/asound/card0/pcm0p/sub0/hw_params", 12);
    tfa_dmesg_tail(label);
}

/* ---- media46: amp DSP start probes ------------------------------
 * fw-state=Ok + dsp-state=Stopped in every media44 dump, and the
 * container is kernel-embedded, so the missing step is DSP
 * start / calibration / unmute. Kernel symbols prove debugfs
 * dsp-state has a setter (tfa98xx_dbgfs_dsp_state_set) and a
 * calibrate file exists. Writes run in a forked child with a
 * 3 s cap, explicit play only, MI2S clock + DMA live; a hang
 * kills the child, never the player. rpc is inventoried
 * (mode/size) but never written: its command format is unknown. */
static const char *tfa_debugfs_dir(void) {
    static char dir[256];
    if (dir[0]) return dir;
    ap_dir *d = ap_opendir("/sys/kernel/debug");
    if (d) {
        struct dirent *e;
        while ((e = ap_readdir(d)) != NULL) {
            if (name_has(e->d_name, "tfa")) {
                snprintf(dir, sizeof(dir), "/sys/kernel/debug/%s",
                         e->d_name);
                break;
            }
        }
        ap_closedir(d);
    }
    if (!dir[0]) snprintf(dir, sizeof(dir), "/sys/kernel/debug/none");
    return dir;
}
static void tfa46_state_line(const char *label) {
    char path[512], dsp[128] = "?", fw[128] = "?", temp[64] = "?";
    snprintf(path, sizeof(path), "%s/dsp-state", tfa_debugfs_dir());
    read_first_line(path, dsp, sizeof(dsp));
    snprintf(path, sizeof(path), "%s/fw-state", tfa_debugfs_dir());
    read_first_line(path, fw, sizeof(fw));
    snprintf(path, sizeof(path), "%s/TEMP", tfa_debugfs_dir());
    read_first_line(path, temp, sizeof(temp));
    logf_("tfa46 [%s] dsp-state=%s fw-state=%s TEMP=%s dir=%s",
          label, dsp, fw, temp, tfa_debugfs_dir());
}
static const char *g_tfa46_write_file, *g_tfa46_write_val;
static void tfa46_write_child(void) {
    char path[512];
    snprintf(path, sizeof(path), "%s/%s", tfa_debugfs_dir(),
             g_tfa46_write_file);
    int fd = open(path, O_WRONLY);
    if (fd < 0) {
        logf_("tfa46 write %s open FAILED errno=%d %s", path,
              errno, strerror(errno));
        return;
    }
    ssize_t w = write(fd, g_tfa46_write_val,
                      strlen(g_tfa46_write_val));
    int er = errno;
    close(fd);
    logf_("tfa46 write %s <- '%s' rc=%zd errno=%d %s", path,
          g_tfa46_write_val, w, w < 0 ? er : 0,
          w < 0 ? strerror(er) : "ok");
}
static void tfa46_debugfs_write(const char *file, const char *val) {
    g_tfa46_write_file = file;
    g_tfa46_write_val = val;
    int rc = fork_timeout("tfa46-write", tfa46_write_child, 3000);
    logf_("tfa46 write %s='%s' child_rc=%d (-2=timeout)", file,
          val, rc);
    tfa46_state_line(file);
}
/* Mode/size of every amp debugfs file (rpc/calibrate writability
 * is evidence even where we do not write) + bounded name
 * inventory of vendor/odm audio param files. Read-only. */
static void tfa46_inventory(void) {
    ap_dir *d = ap_opendir(tfa_debugfs_dir());
    if (d) {
        struct dirent *e;
        while ((e = ap_readdir(d)) != NULL) {
            if (e->d_name[0] == '.') continue;
            char full[512];
            snprintf(full, sizeof(full), "%s/%s",
                     tfa_debugfs_dir(), e->d_name);
            struct stat st;
            if (stat(full, &st) == 0)
                logf_("tfa46 debugfs %s mode=%o size=%lld", e->d_name,
                      (unsigned)(st.st_mode & 0777),
                      (long long)st.st_size);
        }
        ap_closedir(d);
    } else {
        logf_("tfa46 debugfs dir %s absent", tfa_debugfs_dir());
    }
    static const char *const dirs[] = {
        "/vendor/etc", "/odm/etc", "/vendor/firmware", NULL
    };
    static const char *const nd[] = {
        "audio", "smartpa", "tfa", "mixer", "speaker", "param",
        NULL
    };
    for (int i = 0; dirs[i]; i++) {
        ap_dir *dd = ap_opendir(dirs[i]);
        if (!dd) { logf_("tfa46 etc %s absent", dirs[i]); continue; }
        struct dirent *e;
        int shown = 0;
        while ((e = ap_readdir(dd)) != NULL && shown < 40) {
            if (e->d_name[0] == '.') continue;
            if (!contains_any(e->d_name, nd)) continue;
            logf_("tfa46 etc %s/%s", dirs[i], e->d_name);
            shown++;
        }
        ap_closedir(dd);
        logf_("tfa46 etc %s audio-ish shown=%d", dirs[i], shown);
    }
}

/* ---- media49: the winning amp start ---------------------------
 * Proven on media48: MATRIX46 seg6 calibrate=1 alone left
 * dsp-state=Stopped; seg7 prep (mono Stop 0->1->0, mono mute 0,
 * SmartPA 1->0, MI2S Clock ON, SmartPA 0->1) reached
 * dsp-state=Init complete before seg7 listened and stayed
 * there, audible. Run that exact sequence BEFORE feeding song
 * samples (DMA/clock already live from the consumes check, as
 * in the matrix), on every play whose dsp-state is not already
 * "Init complete" -- a track change into a running amp skips it
 * and does not pop. dsp-state=1 write is a proven EINVAL dead
 * end and is not repeated. Bounded: calibrate child cap 3 s,
 * Init-complete poll ~3 s; on timeout the song still plays
 * (silent if the amp never came up) rather than hanging. */
static int dsp_state_read(char *buf, size_t sz) {
    char path[512];
    snprintf(path, sizeof(path), "%s/dsp-state",
             tfa_debugfs_dir());
    if (read_first_line(path, buf, sz) != 0) {
        snprintf(buf, sz, "?");
        return -1;
    }
    return 0;
}
static int amp_start_winning(void) {
    char dsp[128];
    dsp_state_read(dsp, sizeof(dsp));
    logf_("amp49: dsp-state=%s elapsed_ms=%lld", dsp,
          elapsed_ms());
    if (strstr(dsp, "Init complete")) {
        logf_("amp49: already Init complete, sequence skipped");
        return 1;
    }
    long long t0 = now_ms();
    tfa46_debugfs_write("calibrate", "1");
    struct mixer *mx = mixer_open_card();
    if (mx) {
        ctl_force_put(mx, "mono Stop", "0");
        ctl_force_put(mx, "mono Stop", "1");
        mixer_close(mx);
    }
    usleep(120000);
    mx = mixer_open_card();
    if (mx) {
        ctl_force_put(mx, "mono Stop", "0");
        ctl_force_put(mx, "mono mute", "0");
        ctl_force_put(mx, "SmartPA Switch", "0");
        mixer_close(mx);
    }
    usleep(60000);
    mx = mixer_open_card();
    if (mx) {
        ctl_force_put(mx, "Vivo MI2S Clock", "ON");
        ctl_force_put(mx, "SmartPA Switch", "1");
        mixer_close(mx);
    }
    char last[128] = "";
    long long deadline = now_ms() + 3000;
    for (;;) {
        dsp_state_read(dsp, sizeof(dsp));
        if (strcmp(dsp, last)) {
            logf_("amp49: dsp-state=%s +%lld ms elapsed_ms=%lld",
                  dsp, now_ms() - t0, elapsed_ms());
            snprintf(last, sizeof(last), "%s", dsp);
        }
        if (strstr(dsp, "Init complete")) {
            logf_("amp49: Init complete in %lld ms -- feeding "
                  "song from its start", now_ms() - t0);
            return 1;
        }
        if (g_play_stop || now_ms() >= deadline) break;
        usleep(100000);
    }
    logf_("amp49: dsp-state=%s after %lld ms (no Init complete "
          "in ~3 s) -- playing anyway", dsp, now_ms() - t0);
    tfa46_state_line("amp49-timeout");
    return 0;
}

/* ---- media36: HAL route bring-up --------------------------------
 * media35 log verdict: manual mixer route writes all rc=0, yet
 * NO Playback FE (dev0..9) consumed a ring, backend hostless
 * link=-1, FE start EBADFD, ADSP disabled, audioserver and the
 * vendor audio HAL service not running, and dlopen of
 * audio.primary.mt6853.so / audio@5.0-impl failed only on the
 * library search path (libaudioutils.so, libfmq.so live under
 * /mnt/system/system/lib64, which the recovery ld.config
 * default namespace -- /system, /product, /vendor -- never
 * searches). So the missing piece is plausibly the HAL's own
 * init: ADSP/audio_ipi setup, SmartPA parameter load and the
 * DAPM route audio.primary applies when a stream opens, none
 * of which mixer writes replicate.
 *
 * media36 therefore, on explicit play only (never at boot, no
 * beep): (1) spawns vendor.audio-hal-2-0 and audioserver with
 * an LD_LIBRARY_PATH covering the mounted system/system_ext/
 * product/vendor lib dirs for their ELF class plus any APEX
 * lib dirs, logging alive/dead + log tail; (2) re-execs itself
 * as `hal-route` with the 64-bit path so dlopen can resolve
 * audio.primary.mt6853.so's dependencies, opens the legacy
 * HAL device and a speaker output stream (route + ADSP init
 * applied by the HAL itself), and holds it while the parent
 * sweeps FEs for a consuming mmap ring; (3) where nothing
 * consumes with the stream held, standby, then close, sweeping
 * again after each -- the HAL may hold the very FE we need, or
 * its init may be the part that persists.
 *
 * media36 never called the HAL stream's write() (fear of the
 * media24-28 pcm_writei panic); media37 supersedes that: the
 * held-but-unwritten stream never started the AFE clock, so
 * hal-play now writes through the HAL itself (see media37
 * section below). The browser bundle's tinyalsasink (nm: U
 * pcm_writei) stays disabled: that is OUR direct pcm_writei,
 * which remains banned. */

/* media38: locate a library by walking the mounted partitions,
 * not just the handful of lib dirs media36 guessed. The HIDL
 * service died on android.hardware.bluetooth.audio@2.0.so and
 * android.hardware.audio@5.0-impl.so was on no guessed path;
 * if they live under system_ext/odm/vendor subdirs this finds
 * them and hal_libpath adds their dirs. Descent is pruned to
 * partition/lib-shaped dirs so the walk stays bounded. */
static int hal_descend_ok(const char *root, int depth,
                          const char *name) {
    if (name[0] == '.') return 0;
    if (depth == 0) return 1; /* partition segment / apex module */
    if (strstr(name, "lib") || !strcmp(name, "hw")) return 1;
    static const char *const segs[] = {
        "system", "system_ext", "vendor", "odm", "product", NULL
    };
    for (int i = 0; segs[i]; i++)
        if (!strcmp(name, segs[i])) return 1;
    (void)root;
    return 0;
}
static int hal_find_lib_in(const char *dir, const char *root,
                           const char *name, int cls_want,
                           int depth, int *budget,
                           char *out, size_t out_sz) {
    if (depth > 5 || *budget <= 0) return 0;
    DIR *d = opendir(dir);
    if (!d) return 0;
    struct dirent *e;
    int found = 0;
    while (!found && (e = readdir(d)) != NULL) {
        if (--*budget <= 0) break;
        if (e->d_name[0] == '.') continue;
        char p[1024];
        snprintf(p, sizeof(p), "%s/%s", dir, e->d_name);
        struct stat st;
        if (stat(p, &st) != 0) continue;
        if (S_ISREG(st.st_mode) && !strcmp(e->d_name, name)) {
            int cls = elf_class(p, NULL);
            if (cls == cls_want || cls == 0) {
                snprintf(out, out_sz, "%s", p);
                found = 1;
            }
        } else if (S_ISDIR(st.st_mode) &&
                   hal_descend_ok(root, depth, e->d_name)) {
            found = hal_find_lib_in(p, root, name, cls_want,
                                    depth + 1, budget, out, out_sz);
        }
    }
    closedir(d);
    return found;
}
/* Cached per (name, class): the walk is the expensive part and
 * spawn/inventory/libpath all ask for the same libs. */
static int hal_find_lib(const char *name, int cls_want,
                        char *out, size_t out_sz) {
    static struct { char name[96]; int cls; char path[1024]; }
        cache[24];
    static int cache_n;
    for (int i = 0; i < cache_n; i++)
        if (cache[i].cls == cls_want &&
            !strcmp(cache[i].name, name)) {
            snprintf(out, out_sz, "%s", cache[i].path);
            return out[0] != 0;
        }
    static const char *const roots[] = {
        "/vendor", "/odm", "/system_ext", "/product",
        "/mnt/system", "/mnt/vendor", "/mnt/odm", "/mnt/product",
        "/mnt/system_ext", "/apex", "/system", NULL
    };
    out[0] = 0;
    int budget = 60000;
    for (int i = 0; roots[i] && !out[0]; i++)
        hal_find_lib_in(roots[i], roots[i], name, cls_want, 0,
                        &budget, out, out_sz);
    if (cache_n < 24) {
        snprintf(cache[cache_n].name, sizeof(cache[cache_n].name),
                 "%s", name);
        cache[cache_n].cls = cls_want;
        snprintf(cache[cache_n].path, sizeof(cache[cache_n].path),
                 "%s", out);
        cache_n++;
    }
    return out[0] != 0;
}

static void libpath_add(char *out, size_t sz, const char *dir) {
    if (!dir[0]) return;
    struct stat st;
    if (stat(dir, &st) != 0 || !S_ISDIR(st.st_mode)) return;
    /* Dedup: ":dir:" must not already appear. */
    char probe[1088];
    snprintf(probe, sizeof(probe), ":%s:", dir);
    char wrapped[4224];
    snprintf(wrapped, sizeof(wrapped), ":%s:", out);
    if (strstr(wrapped, probe)) return;
    if (strlen(out) + strlen(dir) + 2 >= sz) return;
    if (out[0]) strcat(out, ":");
    strcat(out, dir);
}

static void hal_libpath(int cls_want, char *out, size_t sz) {
    static const char *const dirs64[] = {
        "/vendor/lib64/hw", "/vendor/lib64", "/odm/lib64/hw",
        "/odm/lib64", "/system_ext/lib64/hw", "/system_ext/lib64",
        "/product/lib64/hw", "/product/lib64",
        "/mnt/system/system/lib64/hw", "/mnt/system/system/lib64",
        "/mnt/system/system_ext/lib64", "/mnt/vendor/lib64/hw",
        "/mnt/vendor/lib64", "/mnt/odm/lib64", "/mnt/product/lib64",
        "/system/lib64", NULL
    };
    static const char *const dirs32[] = {
        "/vendor/lib/hw", "/vendor/lib", "/odm/lib/hw", "/odm/lib",
        "/system_ext/lib/hw", "/system_ext/lib",
        "/product/lib/hw", "/product/lib",
        "/mnt/system/system/lib/hw", "/mnt/system/system/lib",
        "/mnt/system/system_ext/lib", "/mnt/vendor/lib/hw",
        "/mnt/vendor/lib", "/mnt/odm/lib", "/mnt/product/lib",
        "/system/lib", NULL
    };
    const char *const *dirs = cls_want == 1 ? dirs32 : dirs64;
    out[0] = 0;
    for (int i = 0; dirs[i]; i++) {
        libpath_add(out, sz, dirs[i]);
        /* One level of vendor/system lib subdirs (egl, hw kin,
         * mediatek subdirs): where HIDL impls like to hide. */
        DIR *d = opendir(dirs[i]);
        if (!d) continue;
        struct dirent *e;
        while ((e = readdir(d)) != NULL) {
            if (e->d_name[0] == '.') continue;
            char p[1024];
            snprintf(p, sizeof(p), "%s/%s", dirs[i], e->d_name);
            libpath_add(out, sz, p);
        }
        closedir(d);
    }
    /* APEX bundles the runtime mounted (vndk, runtime). */
    DIR *d = opendir("/apex");
    if (d) {
        struct dirent *e;
        while ((e = readdir(d)) != NULL) {
            if (e->d_name[0] == '.') continue;
            char p[512];
            snprintf(p, sizeof(p), "/apex/%s/%s", e->d_name,
                     cls_want == 1 ? "lib" : "lib64");
            libpath_add(out, sz, p);
        }
        closedir(d);
    }
    /* Wherever the libs the HAL chain was seen to miss actually
     * live on this device, their dirs join the path. */
    static const char *const key_libs[] = {
        "android.hardware.bluetooth.audio@2.0.so",
        "android.hardware.audio@5.0-impl.so",
        "libaudioutils.so", "libfmq.so", NULL
    };
    for (int i = 0; key_libs[i]; i++) {
        char found[1024];
        if (hal_find_lib(key_libs[i], cls_want, found,
                         sizeof(found))) {
            char *slash = strrchr(found, '/');
            if (slash && slash != found) {
                *slash = 0;
                libpath_add(out, sz, found);
            }
        }
    }
}

/* Where the libraries the HAL chain was seen to miss actually
 * live, so a link failure names its missing piece. media38
 * searches the whole mounted-partition tree, not the libpath. */
static void hal_lib_inventory(int cls_want) {
    static const char *const want[] = {
        "libaudioutils.so", "libfmq.so",
        "android.hardware.bluetooth.audio@2.0.so",
        "android.hardware.audio@5.0.so",
        "android.hardware.audio@5.0-impl.so",
        "libhidlbase.so", "libbinder.so", "libaudioclient.so",
        NULL
    };
    char path[4096];
    hal_libpath(cls_want, path, sizeof(path));
    logf_("hal libpath elf_class=%d %s", cls_want, path);
    for (int w = 0; want[w]; w++) {
        char found[1024];
        if (hal_find_lib(want[w], cls_want, found, sizeof(found)))
            logf_("hal lib %s at %s", want[w], found);
        else
            logf_("hal lib %s NOT FOUND anywhere under vendor/odm/"
                  "system_ext/product/system/apex (elf_class=%d) -- "
                  "absent on device, legacy dlopen must stand alone",
                  want[w], cls_want);
    }
}

static int process_running(const char *needle);

/* Spawn a stock audio daemon (HAL service / audioserver) with
 * the fixed library path, left running. Returns 1 where it is
 * still alive after the settle wait. */
static int spawn_audio_daemon(const char *label, const char *path,
                              const char *logpath) {
    if (process_running(path)) {
        logf_("%s already running (%s)", label, path);
        return 1;
    }
    int machine = 0;
    int cls = elf_class(path, &machine);
    char libpath[4096];
    hal_libpath(cls, libpath, sizeof(libpath));
    hal_lib_inventory(cls);
    logf_("%s spawn path=%s elf_class=%d machine=%d LD_LIBRARY_PATH=%s",
          label, path, cls, machine, libpath);
    /* Stock rc post-fs-data dirs the audio stack expects;
     * best-effort where /data is not decrypted yet. */
    static const char *const mkdirs[] = {
        "/data/vendor", "/data/vendor/audiohal",
        "/data/vendor/audiohal/audio_dump", "/data/misc/audioserver",
        "/data/misc/media", NULL
    };
    for (int i = 0; mkdirs[i]; i++)
        if (mkdir(mkdirs[i], 0777) != 0 && errno != EEXIST)
            logf_("%s mkdir %s FAILED errno=%d %s", label, mkdirs[i],
                  errno, strerror(errno));
    pid_t pid = fork();
    if (pid < 0) {
        logf_("%s spawn fork FAILED %s", label, strerror(errno));
        return 0;
    }
    if (pid == 0) {
        setsid();
        unsetenv("LD_PRELOAD");
        unsetenv("WPE_LOG_SHIM");
        unsetenv("WPE_EGL_SHIM");
        setenv("LD_LIBRARY_PATH", libpath, 1);
        setenv("PATH", "/vendor/bin:/system/bin:/system/xbin", 1);
        setenv("ANDROID_DATA", "/data", 1);
        setenv("ANDROID_ROOT", "/system", 1);
        int lfd = open(logpath, O_WRONLY | O_CREAT | O_TRUNC, 0644);
        if (lfd >= 0) {
            dup2(lfd, 1); dup2(lfd, 2);
            if (lfd > 2) close(lfd);
        }
        execl(path, path, (char *)NULL);
        fprintf(stderr, "audio-probe: %s execl %s FAILED errno=%d %s\n",
                label, path, errno, strerror(errno));
        fflush(stderr);
        _exit(127);
    }
    logf_("%s spawn pid=%d", label, (int)pid);
    for (int i = 0; i < 20; i++) {
        usleep(100000);
        int st; pid_t w = waitpid(pid, &st, WNOHANG);
        if (w == pid) {
            logf_("%s pid=%d exited status=%d sig=%d after %d ms",
                  label, (int)pid, WIFEXITED(st) ? WEXITSTATUS(st) : -1,
                  WIFSIGNALED(st) ? WTERMSIG(st) : 0, (i + 1) * 100);
            dump_file(logpath, 30);
            return 0;
        }
    }
    int alive = process_running(path);
    logf_("%s pid=%d alive after 2000 ms proc-scan=%d (left running)",
          label, (int)pid, alive);
    dump_file(logpath, 30);
    return alive;
}

static int g_audioserver_alive = -1;

/* media38: audioserver without a live HAL service waits forever
 * for IDevicesFactory, burning CPU and spamming logcat (ovo's
 * media37 logcat). Kill any stray one instead of leaving it. */
static void kill_stray_audioserver(const char *why) {
    DIR *d = opendir("/proc");
    if (!d) return;
    struct dirent *e;
    while ((e = readdir(d)) != NULL) {
        if (e->d_name[0] < '0' || e->d_name[0] > '9') continue;
        int pid = atoi(e->d_name);
        if (pid <= 1 || pid == (int)getpid()) continue;
        char path[512], buf[512] = {0};
        snprintf(path, sizeof(path), "/proc/%s/cmdline", e->d_name);
        int fd = open(path, O_RDONLY);
        if (fd < 0) continue;
        ssize_t n = read(fd, buf, sizeof(buf) - 1);
        close(fd);
        if (n <= 0) continue;
        const char *base = strrchr(buf, '/');
        base = base ? base + 1 : buf;
        if (!strcmp(base, "audioserver")) {
            logf_("audioserver stray pid=%d killed (%s: no live HAL "
                  "service, it would wait forever for "
                  "IDevicesFactory)", pid, why);
            kill(pid, SIGTERM);
        }
    }
    closedir(d);
    g_audioserver_alive = 0;
}

static void audioserver_spawn(void) {
    if (!hal_optin()) {
        logf_("audioserver NOT spawned: HAL off by default "
              "(media40, WPE_AUDIO_HAL_WRITE=1 opt-in only)");
        return;
    }
    /* media38 gate: only after the HAL service is proven alive. */
    if (!g_hal_alive) {
        logf_("audioserver NOT spawned: HAL service not alive "
              "(legacy dlopen is primary; audioserver alone just "
              "waits for IDevicesFactory)");
        kill_stray_audioserver("hal-service-dead");
        return;
    }
    if (g_audioserver_alive > 0) return;
    static const char *const paths[] = {
        "/mnt/system/system/bin/audioserver",
        "/system/bin/audioserver", NULL
    };
    for (int i = 0; paths[i]; i++) {
        if (!exists_path(paths[i])) continue;
        g_audioserver_alive = spawn_audio_daemon(
            "audioserver", paths[i], "/tmp/audioserver.log");
        if (!g_audioserver_alive)
            kill_stray_audioserver("audioserver-spawn-failed");
        return;
    }
    logf_("audioserver: no binary at /mnt/system/system/bin or "
          "/system/bin -- HAL route must stand alone");
    g_audioserver_alive = 0;
}

/* Legacy audio HAL ABI (hardware/audio.h, API 3.0 prefix).
 * Only the fields called are named; the layout is the ABI. */
struct hal_hw_module;
struct hal_hw_device {
    uint32_t tag;
    uint32_t version;
    struct hal_hw_module *module;
    uint32_t reserved[12];
    int (*close)(struct hal_hw_device *dev);
};
struct hal_hw_module_methods {
    int (*open)(const struct hal_hw_module *mod, const char *name,
                struct hal_hw_device **dev);
};
struct hal_hw_module {
    uint32_t tag;
    uint16_t module_api_version;
    uint16_t hal_api_version;
    const char *id, *name, *author;
    struct hal_hw_module_methods *methods;
    void *dso;
    uint32_t reserved[32 - 7];
};
struct hal_audio_config {
    uint32_t sample_rate;
    uint32_t channel_mask;
    int32_t format;
    unsigned char offload_info[96];
    uint32_t frame_count;
    unsigned char rest[64];
};
struct hal_audio_stream {
    uint32_t (*get_sample_rate)(void *stream);
    int (*set_sample_rate)(void *stream, uint32_t rate);
    size_t (*get_buffer_size)(void *stream);
    uint32_t (*get_channels)(void *stream);
    int (*get_format)(void *stream);
    int (*set_format)(void *stream, int format);
    int (*standby)(void *stream);
    int (*dump)(void *stream, int fd);
    uint32_t (*get_device)(void *stream);
    int (*set_parameters)(void *stream, const char *kv);
    char *(*get_parameters)(void *stream, const char *keys);
    int (*add_audio_effect)(void *stream, void *effect);
    int (*remove_audio_effect)(void *stream, void *effect);
};
struct hal_audio_stream_out {
    struct hal_audio_stream common;
    uint32_t (*get_latency)(void *out);
    int (*set_volume)(void *out, float left, float right);
    /* media37: write() IS called, but only from the hal-play
     * path in this process (stock HAL path, aligned chunks).
     * We still never call tinyalsa pcm_writei ourselves. */
    long (*write)(void *out, const void *buffer, size_t bytes);
    int (*get_render_position)(void *out, uint32_t *dsp_frames);
    int (*get_next_write_timestamp)(void *out, long long *timestamp);
    int (*set_callback)(void *out, void *callback, void *cookie);
    int (*pause)(void *out);
    int (*resume)(void *out);
    int (*drain)(void *out, int type);
    int (*flush)(void *out);
    int (*get_presentation_position)(void *out,
                                     unsigned long long *frames,
                                     struct timespec *timestamp);
    int (*start)(void *out);
    int (*stop)(void *out);
};
struct hal_audio_hw_device {
    struct hal_hw_device common;
    uint32_t supported_devices;
    int (*init_check)(struct hal_audio_hw_device *dev);
    int (*set_voice_volume)(struct hal_audio_hw_device *dev, float v);
    int (*set_master_volume)(struct hal_audio_hw_device *dev, float v);
    int (*get_master_volume)(struct hal_audio_hw_device *dev, float *v);
    int (*set_mode)(struct hal_audio_hw_device *dev, int mode);
    int (*set_mic_mute)(struct hal_audio_hw_device *dev, int state);
    int (*get_mic_mute)(struct hal_audio_hw_device *dev, int *state);
    int (*set_parameters)(struct hal_audio_hw_device *dev,
                          const char *kv);
    char *(*get_parameters)(struct hal_audio_hw_device *dev,
                            const char *keys);
    size_t (*get_input_buffer_size)(struct hal_audio_hw_device *dev,
                                    const struct hal_audio_config *cfg);
    int (*open_output_stream)(struct hal_audio_hw_device *dev,
                              int handle, uint32_t devices, int flags,
                              struct hal_audio_config *cfg,
                              struct hal_audio_stream_out **out,
                              const char *address);
    void (*close_output_stream)(struct hal_audio_hw_device *dev,
                                struct hal_audio_stream_out *out);
};

/* ---- media37: HAL stream open (shared) + hal-play writer --------
 * media36 held this stream open and never wrote; the AFE clock
 * only starts on the first HAL write, so nothing consumed.
 * hal-play (in the play process itself, after re-exec with the
 * fixed LD_LIBRARY_PATH) writes decoded PCM through the stock
 * HAL in get_buffer_size() chunks from a 64-byte-aligned staging
 * buffer -- the AudioFlinger contract. The HAL drives tinyalsa
 * internally exactly as in stock Android; we never call
 * pcm_writei ourselves. */
struct hal_opened {
    struct hal_hw_device *raw;
    struct hal_audio_hw_device *dev;
    struct hal_audio_stream_out *out;
    unsigned rate, buffer_bytes, latency_ms;
};

/* media38 candidate ranking. media37 took the first
 * audio.primary.*.so readdir returned -- the default stub --
 * and never tried mt6853. Rank: audio.primary.<ro.hardware>
 * first, then mt6853 (this device), then any other non-default,
 * default last; alphabetical inside a rank. */
struct hal_candidate { char path[1024]; char base[128]; int rank; };
static int hal_candidate_cmp(const void *a, const void *b) {
    const struct hal_candidate *x = a, *y = b;
    if (x->rank != y->rank) return x->rank - y->rank;
    return strcmp(x->base, y->base);
}
static int hal_collect_candidates(const char *tag,
                                  struct hal_candidate *cand,
                                  int max_cand) {
    char hw[128] = {0};
    typedef int (*prop_get_fn)(const char *, char *);
    prop_get_fn get = (prop_get_fn)dlsym(RTLD_DEFAULT,
                                         "__system_property_get");
    if (get && exists_path("/dev/__properties__"))
        get("ro.hardware", hw);
    if (!hw[0]) snprintf(hw, sizeof(hw), "mt6853");
    char want_hw[160];
    snprintf(want_hw, sizeof(want_hw), "audio.primary.%s.so", hw);
    logf_("%s candidates: ro.hardware=%s preferring %s, then "
          "audio.primary.mt6853.so, default last", tag, hw, want_hw);
    static const char *const dirs[] = {
        "/vendor/lib64/hw", "/odm/lib64/hw",
        "/system_ext/lib64/hw", "/product/lib64/hw",
        "/mnt/vendor/lib64/hw", "/mnt/odm/lib64/hw",
        "/mnt/system/system/lib64/hw", "/vendor/lib/hw", NULL
    };
    int n = 0;
    for (int di = 0; dirs[di]; di++) {
        DIR *d = opendir(dirs[di]);
        if (!d) continue;
        struct dirent *e;
        while ((e = readdir(d)) != NULL) {
            if (strncmp(e->d_name, "audio.primary.", 14) != 0)
                continue;
            size_t len = strlen(e->d_name);
            if (len < 3 || strcmp(e->d_name + len - 3, ".so") != 0)
                continue;
            int dup = 0;
            for (int i = 0; i < n; i++)
                if (!strcmp(cand[i].base, e->d_name)) dup = 1;
            if (dup || n >= max_cand) continue;
            snprintf(cand[n].path, sizeof(cand[n].path), "%s/%s",
                     dirs[di], e->d_name);
            snprintf(cand[n].base, sizeof(cand[n].base), "%s",
                     e->d_name);
            cand[n].rank = !strcmp(e->d_name, want_hw) ? 0
                : !strcmp(e->d_name, "audio.primary.mt6853.so") ? 1
                : !strcmp(e->d_name, "audio.primary.default.so") ? 3
                : 2;
            n++;
        }
        closedir(d);
    }
    qsort(cand, n, sizeof(*cand), hal_candidate_cmp);
    for (int i = 0; i < n; i++)
        logf_("%s candidate[%d] rank=%d %s", tag, i, cand[i].rank,
              cand[i].path);
    return n;
}

/* Try one candidate end to end. Returns 0 with *o filled, -1
 * where this candidate is a stub/invalid and the next should
 * be tried (phase names why). */
static int hal_try_candidate(const char *tag, const char *so,
                             struct hal_opened *o,
                             char *phase, size_t phase_sz) {
    memset(o, 0, sizeof(*o));
    dlerror();
    void *h = dlopen(so, RTLD_NOW | RTLD_LOCAL);
    logf_("%s dlopen %s -> %p %s", tag, so, h,
          h ? "" : (dlerror() ?: "?"));
    if (!h) {
        snprintf(phase, phase_sz, "failed dlopen %s", so);
        return -1;
    }
    struct hal_hw_module *mod =
        (struct hal_hw_module *)dlsym(h, "HMI");
    logf_("%s HMI=%p id=%s name=%s module_api=0x%x", tag, (void *)mod,
          mod ? mod->id : "?", mod ? mod->name : "?",
          mod ? mod->module_api_version : 0);
    if (!mod || !mod->methods || !mod->methods->open) {
        snprintf(phase, phase_sz, "failed no-HMI-open %s", so);
        return -1;
    }
    int rc = mod->methods->open(mod, "audio_hw_if", &o->raw);
    logf_("%s module open audio_hw_if rc=%d dev=%p", tag, rc,
          (void *)o->raw);
    if (rc != 0 || !o->raw) {
        snprintf(phase, phase_sz, "failed module-open %s", so);
        return -1;
    }
    o->dev = (struct hal_audio_hw_device *)o->raw;
    logf_("%s dev version=0x%x supported_devices=0x%x", tag,
          o->raw->version, o->dev->supported_devices);
    if (o->dev->supported_devices == 0) {
        /* The AOSP default stub: opens fine, drives nothing.
         * media37 stopped here; fall through to the real HAL. */
        logf_("%s %s is a stub (supported_devices=0) -- trying "
              "next candidate", tag, so);
        snprintf(phase, phase_sz, "stub supported_devices=0 %s", so);
        if (o->raw->close) o->raw->close(o->raw);
        memset(o, 0, sizeof(*o));
        return -1;
    }
    if (o->dev->init_check)
        logf_("%s init_check rc=%d", tag, o->dev->init_check(o->dev));
    if (o->dev->set_mode)
        logf_("%s set_mode(NORMAL) rc=%d", tag,
              o->dev->set_mode(o->dev, 0));
    if (o->dev->set_master_volume)
        logf_("%s set_master_volume(1.0) rc=%d", tag,
              o->dev->set_master_volume(o->dev, 1.0f));
    struct hal_audio_config cfg;
    memset(&cfg, 0, sizeof(cfg));
    cfg.sample_rate = 48000;
    cfg.channel_mask = 0x3; /* AUDIO_CHANNEL_OUT_STEREO */
    cfg.format = 0x1;       /* AUDIO_FORMAT_PCM_16_BIT */
    /* AUDIO_DEVICE_OUT_SPEAKER=0x2, AUDIO_OUTPUT_FLAG_PRIMARY=0x1 */
    rc = o->dev->open_output_stream(o->dev, 1, 0x2, 0x1, &cfg,
                                    &o->out, NULL);
    logf_("%s open_output_stream speaker 48k stereo rc=%d "
          "out=%p cfg.rate=%u mask=0x%x fmt=%d frame_count=%u",
          tag, rc, (void *)o->out, cfg.sample_rate, cfg.channel_mask,
          cfg.format, cfg.frame_count);
    if (rc != 0 || !o->out || cfg.frame_count == 0 ||
        !o->out->write) {
        logf_("%s %s stream invalid (rc=%d out=%p frame_count=%u "
              "write=%p) -- trying next candidate", tag, so, rc,
              (void *)o->out, cfg.frame_count,
              o->out ? (void *)o->out->write : NULL);
        snprintf(phase, phase_sz,
                 "failed open-output-stream %s", so);
        if (o->out && o->dev->close_output_stream)
            o->dev->close_output_stream(o->dev, o->out);
        if (o->raw->close) o->raw->close(o->raw);
        memset(o, 0, sizeof(*o));
        return -1;
    }
    if (o->dev->set_parameters)
        logf_("%s dev set_parameters routing=2 rc=%d", tag,
              o->dev->set_parameters(o->dev, "routing=2"));
    if (o->out->common.set_parameters)
        logf_("%s stream set_parameters routing=2 rc=%d", tag,
              o->out->common.set_parameters(o->out, "routing=2"));
    if (o->out->set_volume)
        logf_("%s stream set_volume(1,1) rc=%d", tag,
              o->out->set_volume(o->out, 1.0f, 1.0f));
    o->rate = o->out->common.get_sample_rate
        ? o->out->common.get_sample_rate(o->out) : 0;
    if (!o->rate) o->rate = cfg.sample_rate ? cfg.sample_rate : 48000;
    o->buffer_bytes = o->out->common.get_buffer_size
        ? (unsigned)o->out->common.get_buffer_size(o->out) : 0;
    o->latency_ms = o->out->get_latency
        ? o->out->get_latency(o->out) : 0;
    logf_("%s stream OPEN via %s rate=%u channels=0x%x buffer=%u "
          "latency=%ums device=0x%x write=%p "
          "get_presentation_position=%p", tag, so, o->rate,
          o->out->common.get_channels
              ? o->out->common.get_channels(o->out) : 0,
          o->buffer_bytes, o->latency_ms,
          o->out->common.get_device
              ? o->out->common.get_device(o->out) : 0,
          (void *)o->out->write,
          (void *)o->out->get_presentation_position);
    snprintf(phase, phase_sz, "stream-open %s", so);
    return 0;
}

/* dlopen audio.primary candidates in ranked order, open device
 * + speaker stream on the first that validates. `tag` prefixes
 * log lines ("hal-route" / "hal-play"); `phase` receives a
 * short failure name for the verdict line. Returns 0 with *o
 * filled, -1 where every candidate failed (nothing held). */
static int hal_open_stream(const char *tag, struct hal_opened *o,
                           char *phase, size_t phase_sz) {
    memset(o, 0, sizeof(*o));
    if (!hal_optin()) {
        /* media40 central gate: no mt6853 stream open (ADSP
         * IPI panic path) without explicit opt-in. */
        logf_("%s: HAL stream open REFUSED, HAL off by default "
              "(WPE_AUDIO_HAL_WRITE=1 opt-in only)", tag);
        snprintf(phase, phase_sz, "refused hal-off-default");
        return -1;
    }
    hal_optin_warn(tag);
    snprintf(phase, phase_sz, "open-start");
    struct hal_candidate cand[16];
    int n = hal_collect_candidates(tag, cand, 16);
    if (n == 0) {
        logf_("%s: no audio.primary.*.so in any hw lib dir", tag);
        snprintf(phase, phase_sz, "failed no-audio.primary");
        return -1;
    }
    for (int i = 0; i < n; i++)
        if (hal_try_candidate(tag, cand[i].path, o, phase,
                              phase_sz) == 0)
            return 0;
    logf_("%s VERDICT all %d audio.primary candidates failed "
          "(last: %s)", tag, n, phase);
    return -1;
}

static void hal_close_stream(const char *tag, struct hal_opened *o) {
    if (o->out && o->dev) {
        o->dev->close_output_stream(o->dev, o->out);
        o->out = NULL;
        logf_("%s stream closed", tag);
    }
    if (o->raw && o->raw->close)
        logf_("%s device close rc=%d", tag, o->raw->close(o->raw));
    o->raw = NULL; o->dev = NULL;
}

/* Kernel-side evidence while the HAL writes: which FE is open,
 * its state and hw_ptr. This is the decisive line media36
 * lacked -- if hw_ptr advances here, DMA consumes through the
 * HAL even though our own mmap ring never did. */
static void log_pcm_status(const char *where) {
    int card = g_pcm_card >= 0 ? g_pcm_card : 0;
    int shown = 0;
    for (int dev = 0; dev <= 9 && shown < 4; dev++) {
        char path[128];
        snprintf(path, sizeof(path),
                 "/proc/asound/card%d/pcm%dp/sub0/status", card, dev);
        FILE *f = fopen(path, "r");
        if (!f) continue;
        char state[64] = "?", hw[64] = "?", appl[64] = "?";
        char line[256];
        while (fgets(line, sizeof(line), f)) {
            if (sscanf(line, "state: %63s", state) == 1) continue;
            if (sscanf(line, "hw_ptr: %63s", hw) == 1) continue;
            if (sscanf(line, "appl_ptr: %63s", appl) == 1) continue;
        }
        fclose(f);
        logf_("pcm-status %s card%d dev%d state=%s hw_ptr=%s "
              "appl_ptr=%s", where, card, dev, state, hw, appl);
        shown++;
    }
    if (!shown)
        logf_("pcm-status %s: no /proc/asound/card%d/pcm*p status "
              "(no FE open?)", where, card);
}

/* Watchdog for a HAL write blocked on a dead DMA: the write
 * call itself cannot time out, and progress would hang exactly
 * like media36's 0:00. The writer touches the heartbeat file
 * around every chunk; if it goes stale >6 s while the writer
 * is not SIGSTOP-paused by the UI, log the kernel PCM state
 * and kill the writer so the player ends with a verdict
 * instead of hanging. Exits when the writer exits. */
#define HAL_PLAY_BEAT "/tmp/skyward-hal-play.beat"
static void hal_beat(void) {
    int fd = open(HAL_PLAY_BEAT, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd >= 0) close(fd);
}
static pid_t hal_watchdog_start(void) {
    hal_beat();
    pid_t parent = getpid();
    pid_t pid = fork();
    if (pid != 0) {
        if (pid > 0)
            logf_("hal-play watchdog pid=%d (kills writer if a HAL "
                  "write blocks >6 s unpaused)", (int)pid);
        return pid;
    }
    /* Child: never inherit the play stop handler semantics. */
    signal(SIGTERM, SIG_DFL);
    signal(SIGINT, SIG_IGN);
    long long stale_since = 0;
    for (;;) {
        usleep(500000);
        if (kill(parent, 0) != 0) _exit(0);
        /* Paused by the UI (SIGSTOP): not a stall. */
        char path[64], buf[512] = {0};
        snprintf(path, sizeof(path), "/proc/%d/stat", (int)parent);
        int fd = open(path, O_RDONLY);
        char state = '?';
        if (fd >= 0) {
            ssize_t n = read(fd, buf, sizeof(buf) - 1);
            close(fd);
            if (n > 0) {
                char *rp = strrchr(buf, ')');
                if (rp && rp[1] == ' ') state = rp[2];
            }
        }
        if (state == 'T' || state == 't') { stale_since = 0; continue; }
        struct stat st;
        long long age = -1;
        if (stat(HAL_PLAY_BEAT, &st) == 0) {
            struct timespec ts;
            clock_gettime(CLOCK_REALTIME, &ts);
            age = (ts.tv_sec - st.st_mtim.tv_sec) * 1000LL +
                  (ts.tv_nsec - st.st_mtim.tv_nsec) / 1000000;
        }
        if (age >= 0 && age < 6000) { stale_since = 0; continue; }
        if (!stale_since) stale_since = now_ms();
        if (now_ms() - stale_since < 1000) continue;
        logf_("hal-play VERDICT watchdog: HAL write blocked, "
              "heartbeat age=%lld ms, writer state=%c -- DMA not "
              "consuming below the HAL; killing writer pid=%d",
              age, state, (int)parent);
        log_pcm_status("watchdog-kill");
        kill(parent, SIGTERM);
        for (int i = 0; i < 20 && kill(parent, 0) == 0; i++)
            usleep(100000);
        if (kill(parent, 0) == 0) kill(parent, SIGKILL);
        _exit(0);
    }
}
static void hal_watchdog_stop(pid_t pid) {
    if (pid <= 0) return;
    kill(pid, SIGTERM);
    int st;
    waitpid(pid, &st, 0);
}

/* hal-play writer state: staging accumulator so every HAL
 * write is exactly one get_buffer_size() chunk (final partial
 * chunk silence-padded), 64-byte aligned, like AudioFlinger. */
struct hal_writer {
    struct hal_opened *o;
    short *stage;            /* chunk_frames * 2, aligned */
    unsigned chunk_frames, staged;
    unsigned long long accepted;   /* frames HAL took */
    unsigned long long presented;  /* presentation pos, if real */
    long long first_write_ms;      /* pacing epoch */
    long long last_log_ms;
    unsigned writes;
    int failed;              /* sticky: write error / no pacing */
};
static int hal_writer_flush(struct hal_writer *w) {
    if (!w->staged) return 0;
    if (w->staged < w->chunk_frames) {
        memset(w->stage + w->staged * 2, 0,
               (w->chunk_frames - w->staged) * 2 * sizeof(short));
        logf_("hal-play final chunk padded %u->%u frames",
              w->staged, w->chunk_frames);
    }
    unsigned bytes = w->chunk_frames * 4;
    unsigned off = 0;
    hal_beat();
    if (!w->writes) {
        logf_("hal-play FIRST WRITE %u bytes (chunk=%u frames "
              "rate=%u) -- stock HAL path; if the kernel panics "
              "here, unset WPE_AUDIO_HAL_WRITE for safe default",
              bytes, w->chunk_frames, w->o->rate);
        log_pcm_status("before-first-write");
        sync();
    }
    long long t0 = now_ms();
    while (off < bytes && !g_play_stop) {
        long rc = w->o->out->write(w->o->out,
                                   (char *)w->stage + off,
                                   bytes - off);
        long long dt = now_ms() - t0;
        if (rc < 0) {
            logf_("hal-play write FAILED rc=%ld errno=%d %s after "
                  "%lld ms accepted=%llu frames", rc, errno,
                  strerror(errno), dt, w->accepted);
            log_pcm_status("write-failed");
            w->failed = 1;
            return -1;
        }
        if (rc == 0) {
            /* HAL took nothing: brief wait, then treat a
             * repeated 0 as failure rather than spin. */
            static int zero_streak;
            if (++zero_streak > 50) {
                logf_("hal-play write returned 0 x50, giving up "
                      "accepted=%llu", w->accepted);
                w->failed = 1;
                return -1;
            }
            usleep(10000);
            hal_beat();
            continue;
        }
        off += (unsigned)rc;
        if (w->writes < 10 || dt > 1000)
            logf_("hal-play write #%u rc=%ld/%u dt=%lld ms "
                  "accepted=%llu latency=%ums", w->writes, rc,
                  bytes, dt, w->accepted + off / 4,
                  w->o->out->get_latency
                      ? w->o->out->get_latency(w->o->out) : 0);
    }
    hal_beat();
    w->writes++;
    w->accepted += w->chunk_frames;
    w->staged = 0;
    if (!w->first_write_ms) {
        w->first_write_ms = now_ms();
        w->last_log_ms = w->first_write_ms;
        log_pcm_status("after-first-write");
    }
    /* Pacing check: a consuming HAL blocks once its ring is
     * full, so accepted frames cannot run far ahead of wall
     * clock. Instant-return writes that race >2 s ahead of
     * real time are dropping/not consuming -- abort to the
     * mmap fallback instead of racing the progress bar. The
     * first chunk(s) are burst credit (ring fill). */
    long long elapsed = now_ms() - w->first_write_ms;
    unsigned long long ahead_limit =
        (unsigned long long)elapsed * w->o->rate / 1000 +
        2ULL * w->o->rate + 4ULL * w->chunk_frames;
    if (w->accepted > ahead_limit && elapsed > 300) {
        logf_("hal-play VERDICT write not pacing: accepted=%llu "
              "frames (%.1f s) in %lld ms -- HAL accepting "
              "without consuming; aborting to mmap fallback",
              w->accepted, (double)w->accepted / w->o->rate,
              elapsed);
        log_pcm_status("not-pacing");
        w->failed = 1;
        return -1;
    }
    if (now_ms() - w->last_log_ms >= 5000) {
        w->last_log_ms = now_ms();
        unsigned long long pres = 0;
        struct timespec pts = {0};
        int prc = w->o->out->get_presentation_position
            ? w->o->out->get_presentation_position(w->o->out, &pres,
                                                   &pts)
            : -999;
        if (prc == 0 && pres > 0 && pres <= w->accepted)
            w->presented = pres;
        logf_("hal-play accepted=%llu (%.1f s) elapsed=%lld ms "
              "latency=%ums presentation rc=%d frames=%llu",
              w->accepted, (double)w->accepted / w->o->rate,
              elapsed,
              w->o->out->get_latency
                  ? w->o->out->get_latency(w->o->out) : 0,
              prc, pres);
        log_pcm_status("playing");
    }
    return 0;
}
/* Writer callback shape shared with the mmap writer below. */
static long hal_writer_write(void *ctx, const short *buf,
                             unsigned frames) {
    struct hal_writer *w = ctx;
    unsigned done = 0;
    while (done < frames && !g_play_stop) {
        unsigned take = w->chunk_frames - w->staged;
        if (take > frames - done) take = frames - done;
        memcpy(w->stage + w->staged * 2, buf + done * 2,
               take * 2 * sizeof(short));
        w->staged += take;
        done += take;
        if (w->staged == w->chunk_frames &&
            hal_writer_flush(w) < 0)
            return -1;
    }
    return (long)done;
}

#define HAL_ROUTE_READY "/tmp/skyward-hal-route.ready"
#define HAL_ROUTE_CMD "/tmp/skyward-hal-route.cmd"

static void hal_route_ready_write(const char *phase) {
    FILE *f = fopen(HAL_ROUTE_READY, "w");
    if (!f) return;
    fprintf(f, "%s pid=%d\n", phase, (int)getpid());
    fclose(f);
}

static struct hal_audio_hw_device *g_hal_dev;
static struct hal_audio_stream_out *g_hal_out;
static volatile sig_atomic_t g_hal_route_stop;
static void hal_route_stop_handler(int sig) {
    (void)sig;
    g_hal_route_stop = 1;
}

/* `audio-probe hal-route`: dlopen audio.primary with the fixed
 * libpath already in our environment (parent re-exec), open
 * device + speaker stream, hold the route, obey standby/close
 * commands from the parent via the cmd file. Fallback path
 * only since media37 (hal-play writes through the stream). */
static int hal_route_child(void) {
    if (!hal_optin()) {
        logf_("hal-route REFUSED: HAL off by default (media40)");
        hal_route_ready_write("refused hal-off-default");
        return 3;
    }
    hal_optin_warn("hal-route");
    signal(SIGTERM, hal_route_stop_handler);
    signal(SIGINT, hal_route_stop_handler);
    logf_("hal-route start pid=%d LD_LIBRARY_PATH=%s", (int)getpid(),
          getenv("LD_LIBRARY_PATH") ?: "");
    struct hal_opened o;
    char phase[64];
    if (hal_open_stream("hal-route", &o, phase, sizeof(phase)) < 0) {
        hal_route_ready_write(phase);
        return 3;
    }
    g_hal_dev = o.dev;
    g_hal_out = o.out;
    logf_("hal-route stream open, route held; write() never called");
    hal_route_ready_write("stream-open");
    char last_cmd[64] = {0};
    while (!g_hal_route_stop) {
        char cmd[64] = {0};
        if (read_first_line(HAL_ROUTE_CMD, cmd, sizeof(cmd)) == 0 &&
            cmd[0] && strcmp(cmd, last_cmd) != 0) {
            snprintf(last_cmd, sizeof(last_cmd), "%s", cmd);
            if (!strcmp(cmd, "standby") && g_hal_out) {
                int src = g_hal_out->common.standby
                              ? g_hal_out->common.standby(g_hal_out)
                              : -1;
                logf_("hal-route standby rc=%d", src);
                char ph[64];
                snprintf(ph, sizeof(ph), "standby rc=%d", src);
                hal_route_ready_write(ph);
            } else if (!strcmp(cmd, "close") && g_hal_out) {
                g_hal_dev->close_output_stream(g_hal_dev, g_hal_out);
                g_hal_out = NULL;
                o.out = NULL;
                logf_("hal-route stream closed, device held");
                hal_route_ready_write("stream-closed");
            } else if (!strcmp(cmd, "exit")) {
                break;
            }
        }
        usleep(50000);
    }
    hal_close_stream("hal-route", &o);
    g_hal_out = NULL;
    hal_route_ready_write("exited");
    logf_("hal-route done");
    return 0;
}

/* Parent side: start the hal-route helper (re-exec self with
 * the 64-bit libpath), wait for its ready phase. Returns the
 * helper pid, or -1 where the HAL route could not be raised;
 * `phase` receives the ready line either way for the verdict. */
static __attribute__((unused)) pid_t hal_route_begin(char *phase, size_t phase_sz) {
    snprintf(phase, phase_sz, "not-started");
    if (!hal_optin()) {
        logf_("hal-route skipped: HAL off by default (media40, "
              "no mt6853 stream open without opt-in)");
        snprintf(phase, phase_sz, "skipped hal-off-default");
        return -1;
    }
    if (env_off("WPE_AUDIO_HAL_ROUTE")) {
        logf_("hal-route skipped (WPE_AUDIO_HAL_ROUTE=0)");
        snprintf(phase, phase_sz, "skipped-env");
        return -1;
    }
    /* A helper orphaned by an earlier killed play still holds
     * the route (and the FE); end it before starting ours. */
    char old[128] = {0};
    if (read_first_line(HAL_ROUTE_READY, old, sizeof(old)) == 0) {
        char *p = strstr(old, "pid=");
        if (p) {
            int oldpid = atoi(p + 4);
            if (oldpid > 1 && kill(oldpid, 0) == 0) {
                logf_("hal-route ending orphan helper pid=%d (%s)",
                      oldpid, old);
                kill(oldpid, SIGTERM);
                usleep(300000);
            }
        }
    }
    unlink(HAL_ROUTE_READY);
    unlink(HAL_ROUTE_CMD);
    char libpath[4096];
    hal_libpath(2, libpath, sizeof(libpath));
    pid_t pid = fork();
    if (pid < 0) {
        logf_("hal-route fork FAILED %s", strerror(errno));
        snprintf(phase, phase_sz, "fork-failed");
        return -1;
    }
    if (pid == 0) {
        setsid();
        unsetenv("LD_PRELOAD");
        setenv("LD_LIBRARY_PATH", libpath, 1);
        execl("/proc/self/exe", "audio-probe", "hal-route",
              (char *)NULL);
        fprintf(stderr, "audio-probe: hal-route execl FAILED %s\n",
                strerror(errno));
        fflush(stderr);
        _exit(127);
    }
    logf_("hal-route helper pid=%d", (int)pid);
    for (int i = 0; i < 120; i++) {
        char line[128] = {0};
        if (read_first_line(HAL_ROUTE_READY, line, sizeof(line)) == 0 &&
            line[0]) {
            snprintf(phase, phase_sz, "%s", line);
            logf_("hal-route ready: %s (after %d ms)", line, i * 50);
            if (name_has(line, "stream-open")) return pid;
            /* failed ...: helper is exiting; reap it. */
            int st;
            waitpid(pid, &st, 0);
            return -1;
        }
        int st;
        if (waitpid(pid, &st, WNOHANG) == pid) {
            snprintf(phase, phase_sz, "helper-exited status=%d sig=%d",
                     WIFEXITED(st) ? WEXITSTATUS(st) : -1,
                     WIFSIGNALED(st) ? WTERMSIG(st) : 0);
            logf_("hal-route %s", phase);
            return -1;
        }
        usleep(50000);
    }
    snprintf(phase, phase_sz, "helper-timeout");
    logf_("hal-route helper did not report in 6 s; killing it");
    kill(pid, SIGTERM);
    return -1;
}

static __attribute__((unused)) void hal_route_cmd(pid_t pid, const char *cmd) {
    if (pid <= 0) return;
    FILE *f = fopen(HAL_ROUTE_CMD, "w");
    if (!f) {
        logf_("hal-route cmd %s: cannot write cmd file errno=%d",
              cmd, errno);
        return;
    }
    fprintf(f, "%s\n", cmd);
    fclose(f);
    logf_("hal-route cmd %s sent", cmd);
    /* Give the helper a moment to act before the next sweep. */
    for (int i = 0; i < 40; i++) {
        char line[128] = {0};
        if (read_first_line(HAL_ROUTE_READY, line, sizeof(line)) == 0 &&
            (name_has(line, cmd) ||
             (!strcmp(cmd, "close") && name_has(line, "stream-closed")))) {
            logf_("hal-route ack: %s", line);
            return;
        }
        usleep(50000);
    }
    logf_("hal-route cmd %s not acked in 2 s", cmd);
}

static __attribute__((unused)) void hal_route_end(pid_t pid) {
    if (pid <= 0) return;
    kill(pid, SIGTERM);
    for (int i = 0; i < 20; i++) {
        int st;
        if (waitpid(pid, &st, WNOHANG) == pid) {
            logf_("hal-route helper ended status=%d sig=%d",
                  WIFEXITED(st) ? WEXITSTATUS(st) : -1,
                  WIFSIGNALED(st) ? WTERMSIG(st) : 0);
            return;
        }
        usleep(100000);
    }
    kill(pid, SIGKILL);
    int st;
    waitpid(pid, &st, 0);
    logf_("hal-route helper SIGKILLed");
}

/* media36: dlopen in a re-exec'd self with the fixed
 * LD_LIBRARY_PATH -- bionic reads that variable at linker
 * init, so setenv in this process would not move the search
 * path that missed libaudioutils.so/libfmq.so. */
static void hal_dlopen_child(void) {
    if (!hal_optin()) {
        logf_("hal-dlopen skipped: boot probe does not dlopen "
              "mt6853 HAL by default (media40)");
        return;
    }
    hal_optin_warn("hal-dlopen");
    char libpath[4096];
    hal_libpath(2, libpath, sizeof(libpath));
    logf_("hal-dlopen re-exec LD_LIBRARY_PATH=%s", libpath);
    pid_t pid = fork();
    if (pid == 0) {
        unsetenv("LD_PRELOAD");
        setenv("LD_LIBRARY_PATH", libpath, 1);
        execl("/proc/self/exe", "audio-probe", "hal-dlopen",
              (char *)NULL);
        fprintf(stderr, "audio-probe: hal-dlopen execl FAILED %s\n",
                strerror(errno));
        fflush(stderr);
        _exit(127);
    }
    if (pid > 0) {
        int st;
        waitpid(pid, &st, 0);
        logf_("hal-dlopen child status=%d sig=%d",
              WIFEXITED(st) ? WEXITSTATUS(st) : -1,
              WIFSIGNALED(st) ? WTERMSIG(st) : 0);
    }
}

static void hal_dlopen_mode(void) {
    if (!hal_optin()) {
        logf_("hal-dlopen REFUSED: HAL off by default (media40)");
        return;
    }
    hal_optin_warn("hal-dlopen");
    /* media38: same ranked candidate order as hal-play, so the
     * boot probe reports mt6853 first, not the default stub;
     * plus the HIDL impl wherever the partition walk finds it. */
    struct hal_candidate cand[16];
    int n = hal_collect_candidates("hal-dlopen", cand, 16);
    char impl[1024];
    int have_impl = hal_find_lib(
        "android.hardware.audio@5.0-impl.so", 2, impl, sizeof(impl));
    logf_("hal-dlopen impl %s", have_impl ? impl : "NOT FOUND");
    for (int i = 0; i < n + (have_impl ? 1 : 0); i++) {
        const char *path = i < n ? cand[i].path : impl;
        int machine = 0;
        int cls = elf_class(path, &machine);
        dlerror();
        void *h = dlopen(path, RTLD_NOW | RTLD_LOCAL);
        logf_("hal dlopen %s elf_class=%d machine=%d -> %p %s",
              path, cls, machine, h, h ? "" : (dlerror() ?: "?"));
        if (!h) continue;
        static const char *const syms[] = {
            "HIDL_FETCH_IDevicesFactory", "HIDL_FETCH_IDevice",
            "HMI", NULL
        };
        for (int s2 = 0; syms[s2]; s2++)
            logf_("hal sym %s %s = %p", path, syms[s2],
                  dlsym(h, syms[s2]));
    }
}

static int process_running(const char *needle) {
    ap_dir *d = ap_opendir("/proc");
    if (!d) return 0;
    struct dirent *e; int found = 0;
    while ((e = ap_readdir(d)) != NULL) {
        if (e->d_name[0] < '0' || e->d_name[0] > '9') continue;
        char path[512], buf[512] = {0};
        snprintf(path, sizeof(path), "/proc/%s/cmdline", e->d_name);
        int fd = open(path, O_RDONLY);
        if (fd < 0) continue;
        ssize_t n = read(fd, buf, sizeof(buf) - 1); close(fd);
        if (n > 0 && strstr(buf, needle)) {
            logf_("process %s pid=%s cmd=%.200s", needle, e->d_name, buf);
            found = 1;
        }
    }
    ap_closedir(d);
    return found;
}

/* Spawn vendor.audio-hal-2-0 with a clean environment and the
 * media36 library path. Media8 bug: LD_PRELOAD (64-bit WPE
 * shim) was forced into this 32-bit executable; spawn_audio_
 * daemon strips it unconditionally. Left running if it stays
 * up (it opens no PCM until a stream is created). */
static void hal_spawn(void) {
    if (!hal_optin()) {
        logf_("hal service NOT spawned: HAL off by default "
              "(media40; service opens mt6853/ADSP IPI path, "
              "WPE_AUDIO_HAL_WRITE=1 opt-in only)");
        return;
    }
    hal_optin_warn("hal-spawn");
    if (g_hal_spawned) { logf_("hal spawn already attempted"); return; }
    if (env_off("WPE_AUDIO_PROBE_HAL")) {
        logf_("hal spawn skipped (env)");
        return;
    }
    g_hal_spawned = 1;
    if (process_running("android.hardware.audio")) {
        logf_("hal service already running");
        g_hal_alive = 1;
        return;
    }
    ap_dir *d = ap_opendir("/vendor/bin/hw");
    char svc[1024] = {0};
    if (d) {
        struct dirent *e;
        while ((e = ap_readdir(d)) != NULL) {
            if (name_has(e->d_name, "android.hardware.audio") &&
                name_has(e->d_name, "service")) {
                snprintf(svc, sizeof(svc), "/vendor/bin/hw/%s",
                         e->d_name);
                break;
            }
        }
        ap_closedir(d);
    }
    if (!svc[0]) {
        logf_("hal spawn: no android.hardware.audio*-service in "
              "/vendor/bin/hw");
        return;
    }
    int machine = 0;
    g_hal_elf = elf_class(svc, &machine);
    g_hal_alive = spawn_audio_daemon("hal-service", svc,
                                     "/tmp/audio-service.log");
}

/* ---- music player mode: audio-probe play <file> ------------------
 * Decodes mp3/flac/wav with the vendor single-header decoders and
 * plays through the same mmap path as the sine. Output is fixed
 * 48kHz stereo S16; other rates are linear-resampled, mono is
 * duplicated. SIGTERM stops, SIGSTOP/SIGCONT pause/resume (the
 * writer re-prepares after the resulting XRUN). */
struct decoder {
    int kind; /* 1 wav, 2 flac, 3 mp3 */
    unsigned rate, channels;
    drwav wav;
    drflac *flac;
    mp3dec_t mp3;
    uint8_t *mp3_data;
    size_t mp3_len, mp3_pos, mp3_cap;
    short mp3_pcm[MINIMP3_MAX_SAMPLES_PER_FRAME];
    unsigned mp3_have, mp3_at;
    /* media35 online streaming: the runtime downloads an mp3 to
     * /tmp/skyward-music/ while we play it. mp3_file stays open,
     * refill appends what arrived; "<path>.done" marks the
     * download complete, until then EOF means wait, not end. */
    FILE *mp3_file;
    char mp3_path[512];
    int mp3_streaming, mp3_final;
    unsigned mp3_bitrate_kbps;
    unsigned long long total_frames; /* 0 = unknown */
};

static int mp3_refill(struct decoder *d) {
    if (!d->mp3_file || d->mp3_final) return 0;
    if (d->mp3_len == d->mp3_cap) {
        size_t cap = d->mp3_cap ? d->mp3_cap * 2 : (1 << 20);
        uint8_t *p = realloc(d->mp3_data, cap);
        if (!p) { d->mp3_final = 1; return 0; }
        d->mp3_data = p; d->mp3_cap = cap;
    }
    size_t got = fread(d->mp3_data + d->mp3_len, 1,
                       d->mp3_cap - d->mp3_len, d->mp3_file);
    if (got > 0) { d->mp3_len += got; return 1; }
    clearerr(d->mp3_file);
    if (!d->mp3_streaming) { d->mp3_final = 1; return 0; }
    char done[560];
    snprintf(done, sizeof(done), "%s.done", d->mp3_path);
    if (access(done, F_OK) == 0) { d->mp3_final = 1; return 0; }
    return -1; /* still downloading */
}

static long decoder_pull(struct decoder *d, short *buf, unsigned frames) {
    if (d->kind == 1)
        return (long)drwav_read_pcm_frames_s16(&d->wav, frames, buf);
    if (d->kind == 2)
        return (long)drflac_read_pcm_frames_s16(d->flac, frames, buf);
    unsigned done = 0;
    while (done < frames) {
        if (d->mp3_at >= d->mp3_have) {
            /* Keep at least a frame's worth ahead; refill (and,
             * streaming, wait for the download) at the tail. */
            int waited = 0;
            while (d->mp3_len - d->mp3_pos < 8192) {
                int r = mp3_refill(d);
                if (r > 0) continue;
                if (r == 0) break;
                if (g_play_stop || ++waited > 600) {
                    d->mp3_final = 1;
                    break;
                }
                hal_beat(); /* download wait is not a HAL stall */
                usleep(100000);
            }
            if (d->mp3_pos >= d->mp3_len) break;
            mp3dec_frame_info_t info;
            int samples = mp3dec_decode_frame(
                &d->mp3, d->mp3_data + d->mp3_pos,
                (int)(d->mp3_len - d->mp3_pos), d->mp3_pcm, &info);
            if (info.frame_bytes <= 0) break;
            d->mp3_pos += (size_t)info.frame_bytes;
            if (samples <= 0) continue;
            d->rate = (unsigned)info.hz;
            d->channels = (unsigned)info.channels;
            if (info.bitrate_kbps > 0)
                d->mp3_bitrate_kbps = (unsigned)info.bitrate_kbps;
            d->mp3_have = (unsigned)samples;
            d->mp3_at = 0;
        }
        unsigned take = d->mp3_have - d->mp3_at;
        if (take > frames - done) take = frames - done;
        memcpy(buf + done * d->channels,
               d->mp3_pcm + d->mp3_at * d->channels,
               take * d->channels * sizeof(short));
        d->mp3_at += take;
        done += take;
    }
    return (long)done;
}

static int has_ext(const char *path, const char *ext) {
    size_t a = strlen(path), b = strlen(ext);
    return a > b && !strcasecmp(path + a - b, ext);
}

/* Position for the UI progress bar: "pos_sec dur_sec". */
static void play_pos_write(unsigned pos_sec, unsigned dur_sec) {
    FILE *f = fopen("/tmp/skyward-music-pos", "w");
    if (!f) return;
    fprintf(f, "%u %u\n", pos_sec, dur_sec);
    fclose(f);
}

/* Generic decode->resample->write loop shared by the media37
 * HAL writer and the media36 mmap writer. Progress is driven
 * by the writer's progress_frames() -- frames actually accepted
 * (HAL: minus reported latency, or presentation position;
 * mmap: committed to the ring) -- never by decode position, so
 * the bar cannot race ahead of consumption or sit at 0:00
 * while frames are being taken. */
/* media44: segment budget for the audible matrix; 0 = whole
 * song. Loop returns 2 when the budget is spent (not EOF). */
static unsigned long long g_seg_budget;
struct play_writer {
    void *ctx;
    long (*write)(void *ctx, const short *buf, unsigned frames);
    unsigned long long (*progress_frames)(void *ctx);
    int (*finish)(void *ctx); /* flush tail; may be NULL */
    unsigned rate;
};
/* media50 feeder decoupling. The producer (main thread) only
 * decodes + resamples into a ~2 s ring; a feeder thread applies
 * volume/fade and feeds the writer (DMA mmap ring period4096x4,
 * unchanged). A 41-115 ms UI frame can no longer squeeze the
 * DMA feed directly: the feeder wakes on its own schedule and
 * the decode-ahead ring absorbs producer stalls. Counters are
 * the amp50 evidence: underrun-risk (feeder found the ring
 * empty mid-song), low-water (ring under 8192 frames while
 * feeding), decode starvation (decoder_pull blocked >100 ms,
 * e.g. streaming download wait). */
struct feed_ring {
    short *buf;              /* cap stereo frames */
    unsigned cap, head, tail, count;
    int producer_done, feeder_failed;
    pthread_mutex_t mu;
    pthread_cond_t can_read, can_write;
    unsigned long long produced, fed;
    unsigned long long underrun_events, lowwater_events;
    unsigned long long starve_events, starve_ms;
    unsigned ring_min;       /* frames, after first second fed */
    int underrun_logged;
};
struct feeder_ctx {
    struct feed_ring *ring;
    struct play_writer *w;
    unsigned start_sec;
    unsigned *dur_sec;
    long long t0;
    int rc;
};
static void apply_gain(short *buf, unsigned frames, unsigned rate) {
    volume_poll();
    if (g_vol_adda_dirty) adda_gain_apply();
    if (g_fade_armed) {
        g_fade_total = (unsigned long long)rate * 300 / 1000;
        g_fade_done = 0;
        g_fade_armed = 0;
        g_gain_cur = 0.0;
    }
    double target = (g_vol_percent / 100.0) * (g_vol_percent / 100.0);
    if (g_gain_cur < 0.0) g_gain_cur = target;
    double step_g = frames ? (target - g_gain_cur) / frames : 0.0;
    double g = g_gain_cur;
    for (unsigned i = 0; i < frames; i++) {
        double fade = 1.0;
        if (g_fade_done + i < g_fade_total)
            fade = (double)(g_fade_done + i) / (double)g_fade_total;
        double eff = g * fade;
        buf[i * 2] = (short)(buf[i * 2] * eff);
        buf[i * 2 + 1] = (short)(buf[i * 2 + 1] * eff);
        g += step_g;
    }
    g_gain_cur = target;
    g_fade_done += frames;
}
static void amp50_summary(struct feed_ring *r, struct play_writer *w,
                          const char *where, long long t0) {
    logf_("amp50: %s elapsed_ms=%lld produced=%llu fed=%llu "
          "ring=%u frames (%u ms) ring_min=%u ms "
          "underrun_risk=%llu lowwater=%llu decode_starve=%llu "
          "(%llu ms) percent=%d sw_gain=%.3f adda_target=%d",
          where, now_ms() - t0, r->produced, r->fed, r->count,
          w->rate ? r->count * 1000 / w->rate : 0,
          (w->rate && r->ring_min != (unsigned)-1)
              ? r->ring_min * 1000 / w->rate : 0,
          r->underrun_events, r->lowwater_events,
          r->starve_events, r->starve_ms, g_vol_percent,
          (g_vol_percent / 100.0) * (g_vol_percent / 100.0),
          adda_target());
}
static void *feeder_main(void *arg) {
    struct feeder_ctx *fc = arg;
    struct feed_ring *r = fc->ring;
    struct play_writer *w = fc->w;
    /* Scheduling: SCHED_FIFO first (feeder must not wait behind
     * UI/decode), nice fallback for the player process. */
    struct sched_param sp;
    memset(&sp, 0, sizeof(sp));
    sp.sched_priority = 10;
    int src = pthread_setschedparam(pthread_self(), SCHED_FIFO, &sp);
    if (src != 0) {
        int nrc = setpriority(PRIO_PROCESS, 0, -10);
        logf_("amp50: feeder SCHED_FIFO rc=%d (%s), nice fallback "
              "setpriority(-10) rc=%d", src, strerror(src), nrc);
    } else {
        logf_("amp50: feeder SCHED_FIFO prio=10");
    }
    static short chunk[4096 * 2];
    long long last_pos = 0, last_log = fc->t0;
    int empty_episode = 0;
    for (;;) {
        unsigned take = 0;
        pthread_mutex_lock(&r->mu);
        for (;;) {
            if (g_play_stop || r->feeder_failed) break;
            if (r->count > 0) break;
            if (r->producer_done) break;
            if (r->fed > 0 && !empty_episode) {
                empty_episode = 1;
                r->underrun_events++;
                if (r->underrun_logged < 20) {
                    r->underrun_logged++;
                    logf_("amp50: underrun-risk #%llu ring empty "
                          "mid-song elapsed_ms=%lld fed=%llu",
                          r->underrun_events, now_ms() - fc->t0,
                          r->fed);
                }
            }
            struct timespec ts;
            clock_gettime(CLOCK_REALTIME, &ts);
            ts.tv_nsec += 100 * 1000 * 1000;
            if (ts.tv_nsec >= 1000000000) { ts.tv_sec++; ts.tv_nsec -= 1000000000; }
            pthread_cond_timedwait(&r->can_read, &r->mu, &ts);
        }
        if (r->count > 0 && !g_play_stop && !r->feeder_failed) {
            take = r->count > 4096 ? 4096 : r->count;
            unsigned first = r->cap - r->head;
            if (first > take) first = take;
            memcpy(chunk, r->buf + r->head * 2,
                   first * 2 * sizeof(short));
            if (take > first)
                memcpy(chunk + first * 2, r->buf,
                       (take - first) * 2 * sizeof(short));
            r->head = (r->head + take) % r->cap;
            r->count -= take;
            if (r->fed > w->rate && r->count < r->ring_min)
                r->ring_min = r->count;
            if (!r->producer_done && r->fed > w->rate &&
                r->count < 8192)
                r->lowwater_events++;
            pthread_cond_signal(&r->can_write);
        }
        int done = r->producer_done && r->count == 0;
        pthread_mutex_unlock(&r->mu);
        if (take == 0) {
            if (done || g_play_stop || r->feeder_failed) break;
            continue;
        }
        empty_episode = 0;
        apply_gain(chunk, take, w->rate);
        if (w->write(w->ctx, chunk, take) < 0) {
            logf_("amp50: feeder writer failed after %llu fed frames",
                  r->fed);
            pthread_mutex_lock(&r->mu);
            r->feeder_failed = 1;
            pthread_cond_broadcast(&r->can_write);
            pthread_mutex_unlock(&r->mu);
            fc->rc = -1;
            break;
        }
        r->fed += take;
        hal_beat();
        if (now_ms() - last_pos > 500) {
            last_pos = now_ms();
            play_pos_write(fc->start_sec +
                               (unsigned)(w->progress_frames(w->ctx) /
                                          w->rate),
                           *fc->dur_sec);
        }
        if (now_ms() - last_log > 10000) {
            last_log = now_ms();
            amp50_summary(r, w, "periodic", fc->t0);
        }
    }
    return NULL;
}
static int play_stream_loop(struct decoder *d, struct play_writer *w,
                            unsigned start_sec, unsigned *dur_sec) {
    static short in_buf[8192 * 2];
    static short out_buf[4096 * 2];
    unsigned in_have = 0, in_at = 0;
    double step = (double)d->rate / (double)w->rate;
    double frac = 0.0;
    short cur_l = 0, cur_r = 0, nxt_l = 0, nxt_r = 0;
    int have_cur = 0, have_nxt = 0, rc = 0;
    long long t0 = now_ms();

    struct feed_ring ring;
    memset(&ring, 0, sizeof(ring));
    ring.cap = w->rate * 2; /* ~2 s decode-ahead */
    ring.ring_min = (unsigned)-1;
    ring.buf = malloc((size_t)ring.cap * 2 * sizeof(short));
    pthread_mutex_init(&ring.mu, NULL);
    pthread_cond_init(&ring.can_read, NULL);
    pthread_cond_init(&ring.can_write, NULL);
    if (!ring.buf) {
        logf_("amp50: ring alloc FAILED cap=%u", ring.cap);
        return -1;
    }
    /* amp50 start line: gains/rate/profile as they stand. */
    {
        char profile[64] = "?";
        int adda_now = -1;
        struct mixer *mx = mixer_open_card();
        if (mx) {
            struct mixer_ctl *pc =
                mixer_get_ctl_by_name(mx, "mono Profile");
            if (pc && mixer_ctl_get_type(pc) == MIXER_CTL_TYPE_ENUM) {
                const char *e = mixer_ctl_get_enum_string(
                    pc, (unsigned)mixer_ctl_get_value(pc, 0));
                if (e) snprintf(profile, sizeof(profile), "%s", e);
            }
            unsigned n = mixer_get_num_ctls(mx);
            for (unsigned i = 0; i < n; i++) {
                struct mixer_ctl *ctl = mixer_get_ctl(mx, i);
                const char *name = ctl ? mixer_ctl_get_name(ctl) : NULL;
                if (name && name_has(name, "adda_dl_gain")) {
                    adda_now = mixer_ctl_get_value(ctl, 0);
                    break;
                }
            }
            mixer_close(mx);
        }
        logf_("amp50: start build=%s rate_in=%u rate_out=%u ch=%u "
              "profile=%s percent=%d sw_gain=%.3f adda_now=%d "
              "adda_target=%d scaled=%d ring_cap=%u frames "
              "(%u ms) dma_period=%u x4 elapsed_ms=%lld",
              BUILD_TAG, d->rate, w->rate, d->channels, profile,
              g_vol_percent,
              (g_vol_percent / 100.0) * (g_vol_percent / 100.0),
              adda_now, adda_target(), g_adda_scaled, ring.cap,
              w->rate ? ring.cap * 1000 / w->rate : 0,
              g_period_size, elapsed_ms());
    }
    struct feeder_ctx fc = { &ring, w, start_sec, dur_sec, t0, 0 };
    pthread_t feeder;
    int feeder_on = pthread_create(&feeder, NULL, feeder_main, &fc) == 0;
    if (!feeder_on)
        logf_("amp50: feeder pthread_create FAILED, direct-write "
              "fallback (media49 shape)");

    /* Next input frame from the chunk queue; decoder_pull waits
     * (streaming download) are decode starvation, timestamped. */
    #define NEXT_FRAME(l, r) ({ \
        int ok_ = 0; \
        while (!ok_) { \
            if (in_at < in_have) { \
                (l) = in_buf[in_at * d->channels]; \
                (r) = d->channels == 2 ? in_buf[in_at * 2 + 1] : (l); \
                in_at++; ok_ = 1; break; \
            } \
            long long pull_t0 = now_ms(); \
            long got = decoder_pull(d, in_buf, 8192); \
            long long pull_ms = now_ms() - pull_t0; \
            if (pull_ms > 100) { \
                ring.starve_events++; \
                ring.starve_ms += (unsigned long long)pull_ms; \
                if (ring.starve_events <= 20) \
                    logf_("amp50: decode-starve #%llu decoder_pull " \
                          "%lld ms elapsed_ms=%lld produced=%llu", \
                          ring.starve_events, pull_ms, \
                          now_ms() - t0, ring.produced); \
            } \
            if (got <= 0) break; \
            in_have = (unsigned)got; in_at = 0; \
        } \
        ok_; })
    have_cur = NEXT_FRAME(cur_l, cur_r);
    if (have_cur) have_nxt = NEXT_FRAME(nxt_l, nxt_r);

    while (!g_play_stop && have_cur) {
        unsigned produced = 0;
        while (produced < 4096 && have_cur && !g_play_stop) {
            out_buf[produced * 2] =
                (short)(cur_l + (nxt_l - cur_l) * frac);
            out_buf[produced * 2 + 1] =
                (short)(cur_r + (nxt_r - cur_r) * frac);
            produced++;
            frac += step;
            while (frac >= 1.0) {
                frac -= 1.0;
                if (have_nxt) {
                    cur_l = nxt_l; cur_r = nxt_r;
                    have_nxt = NEXT_FRAME(nxt_l, nxt_r);
                    if (!have_nxt) { nxt_l = cur_l; nxt_r = cur_r; }
                } else {
                    have_cur = 0;
                    break;
                }
            }
        }
        if (produced == 0) break;
        ring.produced += produced;
        if (!*dur_sec && d->kind == 3 && d->mp3_bitrate_kbps &&
            d->mp3_final)
            *dur_sec = start_sec +
                       (unsigned)(ring.produced / w->rate);
        if (feeder_on) {
            /* Push into the ring, waiting for room (no spin). */
            unsigned pushed = 0;
            while (pushed < produced && !g_play_stop) {
                pthread_mutex_lock(&ring.mu);
                while (ring.count == ring.cap && !g_play_stop &&
                       !ring.feeder_failed) {
                    struct timespec ts;
                    clock_gettime(CLOCK_REALTIME, &ts);
                    ts.tv_nsec += 100 * 1000 * 1000;
                    if (ts.tv_nsec >= 1000000000) { ts.tv_sec++; ts.tv_nsec -= 1000000000; }
                    pthread_cond_timedwait(&ring.can_write,
                                           &ring.mu, &ts);
                }
                if (ring.feeder_failed) {
                    pthread_mutex_unlock(&ring.mu);
                    rc = -1;
                    break;
                }
                unsigned room = ring.cap - ring.count;
                unsigned take = produced - pushed;
                if (take > room) take = room;
                unsigned first = ring.cap - ring.tail;
                if (first > take) first = take;
                memcpy(ring.buf + ring.tail * 2,
                       out_buf + pushed * 2,
                       first * 2 * sizeof(short));
                if (take > first)
                    memcpy(ring.buf, out_buf + (pushed + first) * 2,
                           (take - first) * 2 * sizeof(short));
                ring.tail = (ring.tail + take) % ring.cap;
                ring.count += take;
                pushed += take;
                pthread_cond_signal(&ring.can_read);
                pthread_mutex_unlock(&ring.mu);
            }
            if (rc == -1) break;
        } else {
            apply_gain(out_buf, produced, w->rate);
            if (w->write(w->ctx, out_buf, produced) < 0) {
                logf_("play: writer failed after %llu produced frames",
                      ring.produced);
                rc = -1;
                break;
            }
            ring.fed += produced;
            hal_beat();
            play_pos_write(start_sec +
                               (unsigned)(w->progress_frames(w->ctx) /
                                          w->rate),
                           *dur_sec);
        }
        if (g_seg_budget && ring.produced >= g_seg_budget) {
            rc = 2; /* media44 segment done, decoder continues */
            break;
        }
    }
    #undef NEXT_FRAME
    if (feeder_on) {
        pthread_mutex_lock(&ring.mu);
        ring.producer_done = 1;
        pthread_cond_broadcast(&ring.can_read);
        pthread_mutex_unlock(&ring.mu);
        pthread_join(feeder, NULL);
        if (fc.rc != 0 && rc == 0) rc = fc.rc;
    }
    if (rc == 0 && w->finish && !g_play_stop)
        rc = w->finish(w->ctx);
    play_pos_write(start_sec +
                       (unsigned)(w->progress_frames(w->ctx) / w->rate),
                   *dur_sec);
    amp50_summary(&ring, w, "final", t0);
    logf_("play: loop done rc=%d progress=%llu frames (%.1f s) "
          "stop=%d elapsed=%lld ms", rc, w->progress_frames(w->ctx),
          (double)w->progress_frames(w->ctx) / w->rate,
          (int)g_play_stop, now_ms() - t0);
    free(ring.buf);
    pthread_mutex_destroy(&ring.mu);
    pthread_cond_destroy(&ring.can_read);
    pthread_cond_destroy(&ring.can_write);
    return rc;
}

static unsigned long long hal_progress_frames(void *ctx) {
    struct hal_writer *w = ctx;
    if (w->presented > 0) return w->presented;
    unsigned long long lat =
        (unsigned long long)w->o->latency_ms * w->o->rate / 1000;
    return w->accepted > lat ? w->accepted - lat : 0;
}
static int hal_finish(void *ctx) {
    struct hal_writer *w = ctx;
    int rc = hal_writer_flush(w); /* padded final chunk */
    if (rc == 0 && w->o->out->drain) {
        /* AUDIO_DRAIN_ALL=0; bounded by watchdog heartbeat:
         * beat before, drain should return within latency. */
        hal_beat();
        logf_("hal-play drain rc=%d",
              w->o->out->drain(w->o->out, 0));
        hal_beat();
    } else if (rc == 0) {
        usleep((useconds_t)(w->o->latency_ms + 200) * 1000);
    }
    return rc;
}
struct mmap_writer { struct mmap_out *out; unsigned long long base; };
static long mmap_writer_write(void *ctx, const short *buf,
                              unsigned frames) {
    struct mmap_writer *m = ctx;
    return mmap_out_write(m->out, buf, frames);
}
static unsigned long long mmap_progress_frames(void *ctx) {
    struct mmap_writer *m = ctx;
    return m->out->frames_written > m->base
        ? m->out->frames_written - m->base : 0;
}

/* media40 silent timed fallback: decode continues, progress
 * advances at realtime, seek (restart at start_sec) and pause
 * (SIGSTOP) work, but nothing is audible and we say so. Pacing
 * counts 5 ms slices, not wall deadlines, so a SIGSTOP pause
 * does not make playback race to catch up on resume. */
struct silent_writer {
    unsigned long long paced;
    unsigned long long base; /* frames already played (mmap) */
    unsigned rate;
};
static long silent_writer_write(void *ctx, const short *buf,
                                unsigned frames) {
    struct silent_writer *w = ctx;
    (void)buf;
    unsigned long long target_ms =
        (unsigned long long)frames * 1000ULL / w->rate;
    unsigned long long done_ms = 0;
    while (done_ms < target_ms && !g_play_stop) {
        unsigned slice = target_ms - done_ms > 5
                             ? 5 : (unsigned)(target_ms - done_ms);
        usleep(slice * 1000);
        done_ms += slice;
        w->paced = (unsigned long long)frames * done_ms /
                   (target_ms ? target_ms : 1);
    }
    /* paced is cumulative for this chunk only in the line
     * above; fold it into a running total via base trick:
     * progress_frames reads base+paced, and each completed
     * chunk moves paced into base. */
    w->base += w->paced;
    unsigned long long chunk_paced = w->paced;
    w->paced = 0;
    (void)chunk_paced;
    return g_play_stop ? -1 : (long)frames;
}
static unsigned long long silent_progress_frames(void *ctx) {
    struct silent_writer *w = ctx;
    return w->base + w->paced;
}
static int play_silent_fallback(struct decoder *d,
                                unsigned start_sec,
                                unsigned *dur_sec,
                                unsigned long long base_frames) {
    logf_("play: silent fallback ADSP not loaded, no panic "
          "path -- decode + realtime progress only, NOT "
          "audible (pure AFE DMA did not consume)");
    struct silent_writer sw = { 0, base_frames, 48000 };
    struct play_writer pw = { &sw, silent_writer_write,
                              silent_progress_frames, NULL, 48000 };
    int rc = play_stream_loop(d, &pw, start_sec, dur_sec);
    /* media41: decoder EOF before known duration (media40:
     * start=dur seek -> paced=0 instant exit -> UI respawned
     * the player 38x). Pace the full remaining duration in
     * realtime, writing progress, so the player lives as long
     * as the song. Slice-counted, so SIGSTOP pause is safe. */
    if (!g_play_stop && *dur_sec > start_sec) {
        unsigned long long paced_sec = sw.base / 48000;
        unsigned remain = (*dur_sec - start_sec > paced_sec)
            ? (unsigned)(*dur_sec - start_sec - paced_sec) : 0;
        if (remain > 2) {
            logf_("play: silent fallback pacing remaining %us "
                  "(decoder EOF early, paced=%llu) -- realtime, "
                  "progress written", remain, sw.base);
            unsigned long long total_ms =
                (unsigned long long)remain * 1000ULL;
            unsigned long long done_ms = 0;
            while (done_ms < total_ms && !g_play_stop) {
                usleep(100000);
                done_ms += 100;
                if (done_ms % 500 == 0)
                    play_pos_write(start_sec +
                        (unsigned)((sw.base +
                            done_ms * 48ULL) / 48000), *dur_sec);
            }
            sw.base += total_ms * 48ULL;
            play_pos_write(*dur_sec, *dur_sec);
        }
    }
    logf_("play: silent fallback done rc=%d paced=%llu frames "
          "stop=%d", rc, sw.base, (int)g_play_stop);
    return 0;
}

/* media37 primary path: write through the HAL stream in this
 * process. Attempt 1 stands alone (single HAL instance; an
 * audioserver that also opens the primary device would contend
 * for the same FE -- a plausible media36 confound). Only if
 * the stream cannot even open do we spawn the vendor HAL
 * service + audioserver and retry once, in case this HAL
 * build needs its HIDL service up. Returns 1 where the song
 * played out or the user stopped it (no fallback), 0 where
 * the HAL path failed and the mmap sweep should take over
 * from wherever the decoder reached (*played_sec advances the
 * progress offset). */
static int hal_play_attempt(struct decoder *d, unsigned start_sec,
                            unsigned *dur_sec, unsigned *played_sec) {
    *played_sec = 0;
    if (!hal_optin()) {
        logf_("hal-play REFUSED: HAL write off by default "
              "(media40)");
        return 0;
    }
    hal_optin_warn("hal-play");
    logf_("hal-play attempt: hal-service running=%d audioserver "
          "running=%d LD_LIBRARY_PATH=%s",
          process_running("android.hardware.audio"),
          process_running("audioserver"),
          getenv("LD_LIBRARY_PATH") ?: "");
    struct hal_opened o;
    char phase[64];
    if (hal_open_stream("hal-play", &o, phase, sizeof(phase)) < 0) {
        logf_("hal-play open failed (%s); spawning HAL service "
              "(audioserver only if it lives) and retrying once",
              phase);
        hal_spawn();
        audioserver_spawn();
        logf_("hal-play retry: hal-service alive=%d audioserver "
              "alive=%d", g_hal_alive, g_audioserver_alive);
        if (hal_open_stream("hal-play", &o, phase, sizeof(phase)) < 0) {
            logf_("hal-play VERDICT stream open failed twice (%s) "
                  "-- mmap fallback", phase);
            return 0;
        }
    }
    if (!o.out->write) {
        logf_("hal-play VERDICT stream has no write() -- mmap "
              "fallback");
        hal_close_stream("hal-play", &o);
        return 0;
    }
    struct hal_writer w;
    memset(&w, 0, sizeof(w));
    w.o = &o;
    w.chunk_frames = o.buffer_bytes / 4;
    if (w.chunk_frames < 256) w.chunk_frames = 1024;
    if (w.chunk_frames > 16384) w.chunk_frames = 16384;
    void *stage = NULL;
    if (posix_memalign(&stage, 64,
                       (size_t)w.chunk_frames * 4) != 0 || !stage) {
        logf_("hal-play staging alloc FAILED -- mmap fallback");
        hal_close_stream("hal-play", &o);
        return 0;
    }
    w.stage = stage;
    logf_("hal-play writing via HAL: rate=%u buffer=%u chunk=%u "
          "frames latency=%ums stage=%p align64=%d", o.rate,
          o.buffer_bytes, w.chunk_frames, o.latency_ms, stage,
          (int)(((uintptr_t)stage & 63) == 0));
    pid_t watchdog = hal_watchdog_start();
    struct play_writer pw = { &w, hal_writer_write,
                              hal_progress_frames, hal_finish,
                              o.rate };
    int rc = play_stream_loop(d, &pw, start_sec, dur_sec);
    hal_watchdog_stop(watchdog);
    *played_sec = (unsigned)(w.accepted / o.rate);
    logf_("hal-play done rc=%d accepted=%llu frames (%.1f s) "
          "writes=%u failed=%d stop=%d", rc, w.accepted,
          (double)w.accepted / o.rate, w.writes, w.failed,
          (int)g_play_stop);
    log_pcm_status("hal-play-done");
    hal_close_stream("hal-play", &o);
    free(stage);
    if (rc == 0 || g_play_stop) return 1;
    logf_("hal-play VERDICT write path failed after %us -- mmap "
          "fallback from decoder position", *played_sec);
    return 0;
}

static void decoder_close(struct decoder *d) {
    if (d->kind == 1) drwav_uninit(&d->wav);
    if (d->kind == 2 && d->flac) drflac_close(d->flac);
    if (d->mp3_file) fclose(d->mp3_file);
    free(d->mp3_data);
}

static int play_file(const char *path, unsigned start_sec,
                     unsigned known_dur_sec) {
    g_t0 = now_ms(); /* media44 MATRIX44 timestamps */
    logf_("play: build=%s file=%s start=%u", BUILD_TAG, path,
          start_sec);
    volume_init();
    /* media37: re-exec self with the fixed LD_LIBRARY_PATH so
     * dlopen(audio.primary) resolves its system libs (bionic
     * reads the variable at linker init). exec keeps our pid,
     * so the UI's SIGSTOP pause / SIGTERM stop still address
     * the writer. media40: re-exec only on explicit
     * WPE_AUDIO_HAL_WRITE=1 opt-in; default never dlopens HAL. */
    if (!getenv("WPE_AUDIO_HAL_PLAY_REEXEC") && hal_optin()) {
        hal_optin_warn("play re-exec");
        char libpath[4096], a_start[16], a_dur[16];
        hal_libpath(2, libpath, sizeof(libpath));
        snprintf(a_start, sizeof(a_start), "%u", start_sec);
        snprintf(a_dur, sizeof(a_dur), "%u", known_dur_sec);
        setenv("WPE_AUDIO_HAL_PLAY_REEXEC", "1", 1);
        setenv("LD_LIBRARY_PATH", libpath, 1);
        unsetenv("LD_PRELOAD");
        logf_("play: re-exec for HAL libpath pid=%d LD_LIBRARY_PATH=%s",
              (int)getpid(), libpath);
        execl("/proc/self/exe", "audio-probe", "play", path,
              a_start, a_dur, (char *)NULL);
        logf_("play: re-exec FAILED errno=%d %s; continuing "
              "in-process (dlopen may still resolve)", errno,
              strerror(errno));
    }
    /* No SA_RESTART: SIGTERM must interrupt a HAL write blocked
     * in the kernel, not just set the flag behind it. */
    struct sigaction sa;
    memset(&sa, 0, sizeof(sa));
    sa.sa_handler = play_stop_handler;
    sigaction(SIGTERM, &sa, NULL);
    sigaction(SIGINT, &sa, NULL);
    if (known_dur_sec && start_sec >= known_dur_sec) {
        logf_("play: start=%us >= dur=%us, restarting from 0 "
              "(media41 anti-respawn)", start_sec, known_dur_sec);
        start_sec = 0;
    }
    struct decoder d;
    memset(&d, 0, sizeof(d));
    if (has_ext(path, ".wav")) {
        if (!drwav_init_file(&d.wav, path, NULL)) {
            logf_("play: cannot open wav %s", path); return 2;
        }
        d.kind = 1; d.rate = d.wav.sampleRate; d.channels = d.wav.channels;
        d.total_frames = d.wav.totalPCMFrameCount;
    } else if (has_ext(path, ".flac")) {
        d.flac = drflac_open_file(path, NULL);
        if (!d.flac) { logf_("play: cannot open flac %s", path); return 2; }
        d.kind = 2; d.rate = d.flac->sampleRate; d.channels = d.flac->channels;
        d.total_frames = d.flac->totalPCMFrameCount;
    } else if (has_ext(path, ".mp3")) {
        /* media41: first-play race -- UI spawns us before the
         * stream thread creates the cache file (errno=2 seen).
         * Wait up to 5 s for it to appear. */
        for (int i = 0; i < 50 && !g_play_stop; i++) {
            d.mp3_file = fopen(path, "rb");
            if (d.mp3_file) break;
            if (errno != ENOENT) break;
            if (i == 0)
                logf_("play: %s not ready (errno=2), waiting", path);
            usleep(100000);
        }
        if (!d.mp3_file) {
            logf_("play: cannot open %s errno=%d", path, errno);
            return 2;
        }
        snprintf(d.mp3_path, sizeof(d.mp3_path), "%s", path);
        d.mp3_streaming =
            strstr(path, "/skyward-music/") != NULL &&
            access("/tmp/skyward-music/.streaming", F_OK) == 0;
        while (mp3_refill(&d) > 0 && d.mp3_len < (4u << 20)) {}
        if (d.mp3_len == 0) {
            /* Streaming with nothing downloaded yet: wait for
             * the first bytes instead of failing the song. */
            for (int i = 0; i < 300 && d.mp3_len == 0; i++) {
                if (mp3_refill(&d) > 0) break;
                usleep(100000);
            }
        }
        if (d.mp3_len == 0) {
            logf_("play: cannot read %s", path);
            fclose(d.mp3_file);
            return 2;
        }
        mp3dec_init(&d.mp3);
        d.kind = 3; d.rate = 44100; d.channels = 2;
        /* Prime one frame so rate/channels are real before opening PCM. */
        short prime[MINIMP3_MAX_SAMPLES_PER_FRAME];
        long got = decoder_pull(&d, prime, 1);
        (void)got;
        /* Rewind: simplest correct priming is to start over. */
        mp3dec_init(&d.mp3);
        d.mp3_pos = 0; d.mp3_have = 0; d.mp3_at = 0;
    } else {
        logf_("play: unsupported extension %s (mp3/flac/wav only)", path);
        return 2;
    }
    if (d.channels == 0 || d.channels > 2 || d.rate == 0) {
        logf_("play: bad format rate=%u ch=%u", d.rate, d.channels);
        return 2;
    }
    logf_("play: %s kind=%d rate=%u ch=%u start=%us streaming=%d",
          path, d.kind, d.rate, d.channels, start_sec,
          d.mp3_streaming);
    if (start_sec > 0) {
        unsigned long long target =
            (unsigned long long)start_sec * d.rate;
        if (d.kind == 1) drwav_seek_to_pcm_frame(&d.wav, target);
        else if (d.kind == 2) drflac_seek_to_pcm_frame(d.flac, target);
        else {
            /* mp3: decode-and-discard to the target (exact,
             * ~1-2 s CPU for a whole song; byte-skip would land
             * mid-frame and guess the bitrate). */
            static short sink[8192 * 2];
            unsigned long long skipped = 0;
            while (skipped < target && !g_play_stop) {
                unsigned want = target - skipped > 8192
                    ? 8192 : (unsigned)(target - skipped);
                long got = decoder_pull(&d, sink, want);
                if (got <= 0) break;
                skipped += (unsigned long long)got;
            }
            logf_("play: seek skipped %llu/%llu frames", skipped,
                  target);
        }
    }

    /* Duration for the progress bar from the first second: the
     * UI's known length wins (a streaming cache file's size
     * cannot say it), then decoder totals, then size/bitrate. */
    unsigned dur_sec = known_dur_sec;
    if (!dur_sec && d.total_frames && d.rate)
        dur_sec = (unsigned)(d.total_frames / d.rate);
    else if (!dur_sec && d.kind == 3 && d.mp3_bitrate_kbps) {
        struct stat st;
        if (stat(path, &st) == 0 && st.st_size > 0 && !d.mp3_streaming)
            dur_sec = (unsigned)((unsigned long long)st.st_size * 8 /
                                 (d.mp3_bitrate_kbps * 1000ULL));
    }
    play_pos_write(start_sec, dur_sec);
    logf_("play: dur=%us (known=%u) pos file written", dur_sec,
          known_dur_sec);

    /* media40: HAL write only on explicit opt-in (known ADSP
     * IPI panic). Default: pure AFE attempt, then silent. */
    if (hal_optin()) {
        hal_optin_warn("play");
        unsigned played_sec = 0;
        if (hal_play_attempt(&d, start_sec, &dur_sec, &played_sec)) {
            decoder_close(&d);
            return 0;
        }
        if (g_play_stop) { decoder_close(&d); return 0; }
        start_sec += played_sec;
        play_pos_write(start_sec, dur_sec);
        logf_("play: HAL opt-in path failed, pure AFE attempt "
              "at +%us", start_sec);
    } else {
        logf_("play: build=%s", BUILD_TAG);
        logf_("play: HAL write OFF by default (media40, ADSP "
              "not loaded; WPE_AUDIO_HAL_WRITE=1 is the known-"
              "panic opt-in) -- pure AFE attempt, no HAL "
              "service/route/dlopen");
    }

    int have_card = card_count() > 0;
    struct mmap_out out;
    memset(&out, 0, sizeof(out));
    int opened = 0;
    if (!have_card) {
        logf_("play: no ALSA card -- skipping AFE attempt");
    } else if (!g_play_stop) {
        ensure_snd_nodes();
        /* media44: .cnt reachable before any SmartPA put. */
        tfa_cnt_stage();
        tfa_state_dump("pre-play");
        mixer_dump_and_route();
        int card = g_pcm_card >= 0 ? g_pcm_card : 0;
        const char *force = getenv("WPE_AUDIO_PLAY_DEV");
        unsigned dev = force ? (unsigned)atoi(force) : 0;
        /* media41 real-sound matrix, ONE image, explicit-play
         * only, bounded (~5 s worst), judged by hw_ptr/avail
         * consumption. No HAL, no pcm_writei, no panic path.
         * media40 baseline (dev0 DL1 thresh4096 FE-then-BE)
         * consumes=no, backend link=-1 EBADFD, BE start EPIPE.
         * Variants: BE start before FE commit; FE manual start
         * then BE; start_threshold 1 / 1024 (auto-start);
         * dev sweep (other Playback FEs); DL12 route last
         * (changes interconnects, not restored if silent --
         * next play's baseline reapplies DL1 once). Route
         * reapply now writes only changed controls, so repeat
         * attempts do not pop the amp. */
        /* media42 matrix2: media41 all-no with backend always
         * open+prepared+link-failed. Test whether backend itself
         * poisons DAPM, single-sink routes, rate/period shapes.
         * Still pure AFE: no HAL, no compress (DSP offload),
         * no ADSP firmware/DT injection, no pcm_writei. */
        struct variant { const char *name; unsigned dev;
                         unsigned thresh; int order; int dl;
                         int wait_ms; int backend; int route_mode;
                         unsigned rate; unsigned period; };
        struct variant vars[12];
        int nv = 0;
        /* media43: period4096 is the MAIN path (media42 log:
         * hw_ptr advanced to 1.48M frames after fill+prepare+
         * start); matrix remains only as fallback. */
        vars[nv++] = (struct variant){"period4096-main", dev, 4096, 0, 1, 900, 1, 0, 48000, 4096};
        vars[nv++] = (struct variant){"no-backend", dev, 4096, 0, 1, 600, 1, 0, 48000, 1024};
        vars[nv++] = (struct variant){"be-open-only", dev, 4096, 0, 1, 600, 2, 0, 48000, 1024};
        vars[nv++] = (struct variant){"adda-only", dev, 4096, 0, 1, 600, 1, 1, 48000, 1024};
        vars[nv++] = (struct variant){"i2s3-only", dev, 4096, 0, 1, 600, 1, 2, 48000, 1024};
        vars[nv++] = (struct variant){"rate44100", dev, 4096, 0, 1, 600, 1, 0, 44100, 1024};
        vars[nv++] = (struct variant){"period256", dev, 1024, 0, 1, 600, 1, 0, 48000, 256};
        vars[nv++] = (struct variant){"dl12-nobe", dev, 4096, 0, 12, 600, 1, 0, 48000, 1024};
        for (int vi = 0; vi < nv && !opened && !g_play_stop; vi++) {
            g_route_dl = vars[vi].dl;
            g_backend_mode = vars[vi].backend;
            g_route_mode = vars[vi].route_mode;
            g_period_size = vars[vi].period;
            logf_("MATRIX43 variant=%s dev%u thresh=%u order=%d dl=%d "
                  "backend=%d route_mode=%d rate=%u period=%u",
                  vars[vi].name, vars[vi].dev, vars[vi].thresh,
                  vars[vi].order, vars[vi].dl, vars[vi].backend,
                  vars[vi].route_mode, vars[vi].rate, vars[vi].period);
            if (mmap_out_open_ex(&out, card, vars[vi].dev, vars[vi].rate, 2,
                                 vars[vi].thresh,
                                 vars[vi].order) != 0) {
                logf_("MATRIX43 variant=%s dev%u VERDICT consumes=no "
                      "(open failed)", vars[vi].name, vars[vi].dev);
                continue;
            }
            route_reapply();
            if (mmap_out_consumes(&out, vars[vi].wait_ms)) {
                opened = 1;
                logf_("MATRIX43 variant=%s dev%u VERDICT consumes=yes "
                      "-- real audio through mmap ring",
                      vars[vi].name, vars[vi].dev);
            } else {
                logf_("MATRIX43 variant=%s dev%u VERDICT consumes=no",
                      vars[vi].name, vars[vi].dev);
                mmap_out_close(&out, 0);
            }
        }
        if (!opened)
            logf_("MATRIX43 all %d variants consumes=no -- silent "
                  "paced fallback (no HAL/writei/panic)", nv);
    }
    if (g_play_stop) { decoder_close(&d); return 0; }

    if (opened) {
        struct mmap_writer mw = { &out, out.frames_written };
        struct play_writer pw = { &mw, mmap_writer_write,
                                  mmap_progress_frames, NULL, out.rate };
        /* media46 audible matrix, opt-in only since media49
         * (WPE_AUDIO_MATRIX46=1), once per boot, explicit play
         * only, ~4 s song per segment on the consuming stream.
         * Each segment is ISOLATED: setup, listen, teardown
         * restore, dsp-state readback (media45 segments were
         * cumulative). Segments 5/6 are the new DSP-start
         * probes (debugfs dsp-state=1, calibrate=1, forked +
         * bounded). No HAL, no pcm_writei, no boot beep. */
        int rc = 0;
        /* media49: MATRIX46 did its job (seg7 prep won); normal
         * playback runs amp_start_winning instead and the song
         * starts at its start. Matrix only on explicit opt-in. */
        if (env_on("WPE_AUDIO_MATRIX46") &&
            access("/tmp/skyward-matrix46-done", F_OK) != 0) {
            int mfd = open("/tmp/skyward-matrix46-done",
                           O_WRONLY | O_CREAT | O_TRUNC, 0644);
            if (mfd >= 0) close(mfd);
            static const char *const seg_names[] = {
                "baseline", "swdsp-smartpa-on", "mono-bypass",
                "chip-selector-1", "dsp-state-write-1",
                "calibrate-write-1", "mono-stop-restart",
                "cnt-stage-smartpa", NULL
            };
            logf_("MATRIX46 begin build=%s: 8 segments x ~4s "
                  "song, LISTEN and note the segment/second "
                  "sound starts (if any)", BUILD_TAG);
            tfa46_inventory();
            tfa46_state_line("pre-matrix46");
            for (int seg = 0; seg_names[seg] && !g_play_stop; seg++) {
                struct mixer *mx;
                if (seg == 1) {
                    g_keep_swdsp = 1;
                    mx = mixer_open_card();
                    if (mx) { ctl_force_put(mx,
                        "swdsp_smartpa_process_enable", "1");
                        mixer_close(mx); }
                } else if (seg == 2) {
                    mx = mixer_open_card();
                    if (mx) { ctl_force_put(mx, "mono Profile",
                        "dsp_bypass_P"); mixer_close(mx); }
                } else if (seg == 3) {
                    mx = mixer_open_card();
                    if (mx) { ctl_force_put(mx, "TFA_CHIP_SELECTOR",
                        "1"); mixer_close(mx); }
                    amp_toggle_smartpa();
                } else if (seg == 4) {
                    tfa46_debugfs_write("dsp-state", "1");
                } else if (seg == 5) {
                    tfa46_debugfs_write("calibrate", "1");
                } else if (seg == 6) {
                    mx = mixer_open_card();
                    if (mx) { ctl_force_put(mx, "mono Stop", "1");
                        mixer_close(mx); }
                    usleep(120000);
                    mx = mixer_open_card();
                    if (mx) { ctl_force_put(mx, "mono Stop", "0");
                        ctl_force_put(mx, "mono mute", "0");
                        mixer_close(mx); }
                    amp_toggle_smartpa();
                } else if (seg == 7) {
                    tfa_cnt_stage();
                    amp_toggle_smartpa();
                }
                tfa46_state_line(seg_names[seg]);
                logf_("MATRIX46 seg%d/8 %s LISTEN elapsed_ms=%lld",
                      seg + 1, seg_names[seg], elapsed_ms());
                g_seg_budget = (unsigned long long)out.rate * 4;
                rc = play_stream_loop(&d, &pw, start_sec, &dur_sec);
                g_seg_budget = 0;
                logf_("MATRIX46 seg%d/8 %s done rc=%d elapsed_ms=%lld",
                      seg + 1, seg_names[seg], rc, elapsed_ms());
                tfa46_state_line(seg_names[seg]);
                /* Teardown: restore this segment's change. */
                if (seg == 1) {
                    mx = mixer_open_card();
                    if (mx) { ctl_force_put(mx,
                        "swdsp_smartpa_process_enable", "0");
                        mixer_close(mx); }
                    g_keep_swdsp = 0;
                } else if (seg == 2) {
                    mx = mixer_open_card();
                    if (mx) { ctl_force_put(mx, "mono Profile",
                        "MUSIC_48000"); mixer_close(mx); }
                } else if (seg == 3) {
                    mx = mixer_open_card();
                    if (mx) { ctl_force_put(mx, "TFA_CHIP_SELECTOR",
                        "0"); mixer_close(mx); }
                    amp_toggle_smartpa();
                }
                if (rc == -1) break;
                if (rc == 0) break; /* EOF inside a segment */
            }
            g_keep_swdsp = 0;
            amp_hw_gain_restore();
            amp_route_mode_live(0);
            tfa_state_dump("post-matrix46");
            tfa46_state_line("post-matrix46");
            logf_("MATRIX46 end rc=%d -- song continues in "
                  "restored both-route state; if a segment was "
                  "audible, report its number", rc);
            if (g_play_stop) {
                mmap_out_close(&out, 0);
                decoder_close(&d);
                return 0;
            }
            if (rc == 0) { /* song ended inside matrix */
                mmap_out_close(&out, 1);
                decoder_close(&d);
                return 0;
            }
        }
        if (rc != -1 && !g_play_stop)
            amp_start_winning();
        if (rc != -1)
            rc = play_stream_loop(&d, &pw, start_sec, &dur_sec);
        unsigned long long played = mmap_progress_frames(&mw);
        mmap_out_close(&out, rc == 0);
        if (rc == 0 || g_play_stop) {
            decoder_close(&d);
            return 0;
        }
        logf_("play: mmap DMA stalled mid-song after %llu "
              "frames -- continuing decoder in silent fallback "
              "instead of aborting at a frozen progress bar",
              played);
        int src = play_silent_fallback(&d, start_sec, &dur_sec,
                                       played);
        decoder_close(&d);
        return src;
    }

    int src = play_silent_fallback(&d, start_sec, &dur_sec, 0);
    decoder_close(&d);
    return src;
}

/* ---- media50 browser audio -------------------------------------
 * Skyward runs browser-audio-prep before spawning the browser:
 * speaker route + the proven amp-start recipe + ADDA volume cap
 * (same (percent/100)^2 curve as the player's software gain,
 * applied to ADDA_DL_GAIN because the browser sink's samples are
 * not ours to scale), left at 0 so adda-ramp can fade it in
 * after spawn. Exit 0 only when dsp-state is Init complete;
 * skyward keeps tinyalsasink rank 0 (muted) on any failure.
 * adda-volume is the live volume-key path while the browser
 * stands. No HAL, no pcm_writei, no beep: mixer writes only. */
static void adda_set_value(int value) {
    struct mixer *mx = mixer_open_card();
    if (!mx) return;
    unsigned n = mixer_get_num_ctls(mx);
    for (unsigned i = 0; i < n; i++) {
        struct mixer_ctl *ctl = mixer_get_ctl(mx, i);
        if (!ctl) continue;
        const char *name = mixer_ctl_get_name(ctl);
        if (!name || !name_has(name, "adda_dl_gain")) continue;
        if (mixer_ctl_get_type(ctl) != MIXER_CTL_TYPE_INT) continue;
        int lo = mixer_ctl_get_range_min(ctl);
        int hi = mixer_ctl_get_range_max(ctl);
        int target = value < lo ? lo : value > hi ? hi : value;
        unsigned nv = mixer_ctl_get_num_values(ctl);
        if (!nv) nv = 1;
        int rc = 0;
        for (unsigned vi = 0; vi < nv; vi++) {
            int r = mixer_ctl_set_value(ctl, vi, target);
            if (r) rc = r;
        }
        logf_("amp50/browser-audio: '%s' ->%d rc=%d now=%d",
              name, target, rc, mixer_ctl_get_value(ctl, 0));
    }
    mixer_close(mx);
}
static int browser_audio_prep(int percent) {
    g_t0 = now_ms();
    g_adda_scaled = 1;
    g_vol_percent = volume_clamp(percent);
    logf_("amp50/browser-audio: prep start build=%s percent=%d "
          "cap=%d stock=%d", BUILD_TAG, g_vol_percent,
          adda_target(), ADDA_STOCK_GAIN);
    if (card_count() <= 0) {
        logf_("amp50/browser-audio: prep FAILED no ALSA card -- "
              "skyward keeps browser muted");
        return 3;
    }
    ensure_snd_nodes();
    tfa_cnt_stage();
    route_reapply();
    int init = amp_start_winning();
    adda_set_value(0); /* ramp fades the cap in after spawn */
    logf_("amp50/browser-audio: prep done init_complete=%d "
          "cap=%d elapsed_ms=%lld -- %s", init, adda_target(),
          elapsed_ms(),
          init ? "browser audio enabled" : "browser stays muted");
    return init ? 0 : 3;
}
static int adda_ramp(int percent) {
    g_t0 = now_ms();
    g_adda_scaled = 1;
    g_vol_percent = volume_clamp(percent);
    int target = adda_target();
    logf_("amp50/browser-audio: fade-in ramp 0->%d over 2.5 s "
          "percent=%d", target, g_vol_percent);
    for (int i = 1; i <= 25; i++) {
        adda_set_value(target * i / 25);
        usleep(100000);
    }
    logf_("amp50/browser-audio: fade-in done cap=%d "
          "elapsed_ms=%lld", target, elapsed_ms());
    return 0;
}
static int adda_volume(int percent) {
    g_t0 = now_ms();
    g_adda_scaled = 1;
    g_vol_percent = volume_clamp(percent);
    logf_("amp50/browser-audio: live volume percent=%d cap=%d",
          g_vol_percent, adda_target());
    adda_set_value(adda_target());
    return 0;
}

int main(int argc, char **argv) {
    if (argc >= 3 && !strcmp(argv[1], "browser-audio-prep"))
        return browser_audio_prep(atoi(argv[2]));
    if (argc >= 3 && !strcmp(argv[1], "adda-ramp"))
        return adda_ramp(atoi(argv[2]));
    if (argc >= 3 && !strcmp(argv[1], "adda-volume"))
        return adda_volume(atoi(argv[2]));
    if (argc >= 3 && !strcmp(argv[1], "play"))
        return play_file(argv[2],
                         argc >= 4 ? (unsigned)atoi(argv[3]) : 0,
                         argc >= 5 ? (unsigned)atoi(argv[4]) : 0);
    if (argc >= 2 && !strcmp(argv[1], "hal-route"))
        return hal_route_child();
    if (argc >= 2 && !strcmp(argv[1], "hal-dlopen")) {
        hal_dlopen_mode();
        return 0;
    }
    g_t0 = now_ms();
    alarm(25); /* backstop; launcher kills at 15 s, phases self-bound */
    logf_("start build=" BUILD_TAG " pid=%d uid=%d sine=%d hal_optin=%d route=%d init=%d "
          "insmod=%d on_device=%d (media40: HAL off by default, "
          "no boot beep, no mt6853 dlopen/open)", (int)getpid(),
          (int)getuid(),
          env_on("WPE_AUDIO_PROBE_SINE"),
          hal_optin(),
          !env_off("WPE_AUDIO_PROBE_ROUTE"),
          !env_off("WPE_AUDIO_PROBE_INIT"),
          !env_off("WPE_AUDIO_PROBE_INSMOD"), on_device());
    inventory_userspace();
    g_card_before = card_count();
    inventory_kernel();
    props_dump();
    rc_scan();
    g_dmesg_hits = dmesg_scan("boot", 0, 80);
    logf_("phase inventory done cards=%d elapsed=%lld ms",
          g_card_before, elapsed_ms());

    int init = !env_off("WPE_AUDIO_PROBE_INIT") && on_device();
    if (g_card_before <= 0 && init) {
        stage_firmware();
        insmod_all();
        unlink(result_path_buf("audio-probe-bind.txt"));
        if (card_count() <= 0 && g_plat_n > 0 && elapsed_ms() < 7000)
            fork_timeout("bind", bind_child, 5000);
        bind_results_read();
        wait_card(1500, "post-init");
        dump_cards("post-init");
        ensure_snd_nodes();
        /* Post-bind ASoC/deferred state: DAIs registered by a
         * partially-probed snd_audio_dsp show up here even when
         * the card never registers. */
        if (elapsed_ms() < 10000)
            debugfs_dump("post-bind");
        if (elapsed_ms() < 11000 && g_dmesg_hits >= 0)
            dmesg_scan("post-init", g_dmesg_hits, 60);
    } else if (g_card_before <= 0) {
        logf_("init skipped (env_off=%d on_device=%d)",
              env_off("WPE_AUDIO_PROBE_INIT"), on_device());
        ensure_snd_nodes();
    } else {
        ensure_snd_nodes();
    }
    g_card_after = card_count();

    /* If still no card, the HAL itself may be what boots the audio
     * DSP on stock; spawn it (fixed env) before giving up on PCM. */
    if (g_card_after <= 0) {
        hal_spawn();
        if (g_hal_alive && wait_card(1000, "post-hal") > 0) {
            dump_cards("post-hal");
            ensure_snd_nodes();
            g_card_after = card_count();
        }
    }

    if (g_card_after > 0) {
        /* Card exists but amp firmware/route may not: stage vendor
         * firmware (tfa98xx .cnt) and retry amp bind first. */
        if (!env_off("WPE_AUDIO_PROBE_INIT")) {
            stage_firmware();
            tfa_bind_retry();
        }
        tfa_cnt_stage();
        mixer_dump_and_route();
        unlink(result_path_buf("audio-probe-pcm.txt"));
        fork_timeout("pcm", pcm_child, 12000);
        int tfd = open(result_path_buf("audio-probe-pcm.txt"), O_RDONLY);
        if (tfd >= 0) {
            char tb[64] = {0};
            ssize_t tn = read(tfd, tb, sizeof(tb) - 1);
            close(tfd);
            if (tn <= 0 || sscanf(tb, "%d %d %d %llu", &g_pcm_card,
                                  &g_pcm_dev, &g_pcm_write_rc,
                                  &g_pcm_frames) < 3)
                g_pcm_dev = -1;
        }
    } else {
        logf_("pcm skipped: no ALSA card (cards=%d); mixer/PCM would "
              "only repeat media8 ENOENT", g_card_after);
    }

    if (elapsed_ms() < 10000)
        fork_timeout("hal-dlopen", hal_dlopen_child, 3000);
    else
        logf_("hal-dlopen skipped (elapsed=%lld ms, deadline)",
              elapsed_ms());
    if (!g_hal_spawned) hal_spawn();

    logf_("SUMMARY snd_nodes=%d mixer_ctls=%d route_set=%d pcm_dev=%d "
          "pcm_write_rc=%d hal_alive=%d card_before=%d card_after=%d "
          "pcm_card=%d ko_candidates=%d insmod_ok=%d insmod_fail=%d "
          "fw_staged=%d hal_elf=%d dmesg_hits=%d elapsed_ms=%lld "
          "drv_machine=%d drv_adsp_core0=%d drv_snd_dsp=%d "
          "drv_sram=%d bind_sound_errno=%d bind_adsp_errno=%d "
          "bind_snd_dsp_errno=%d bind_sram_errno=%d "
          "deferred_audio=%d rsv_adsp=%d mblock_null=%d "
          "lk_load=%d lk_sysram=%d tfa_bound=%d usb_audio_drv=%d "
          "machine_fail=%d adsp_disable=%d",
          g_snd_nodes, g_mixer_ctls, g_route_set, g_pcm_dev,
          g_pcm_write_rc, g_hal_alive, g_card_before, g_card_after,
          g_pcm_card, g_ko_candidates, g_insmod_ok, g_insmod_fail,
          g_fw_staged, g_hal_elf, g_dmesg_hits, elapsed_ms(),
          g_drv_machine, g_drv_adsp_core0, g_drv_snd_dsp, g_drv_sram,
          g_bind_sound_errno, g_bind_adsp_errno, g_bind_snd_dsp_errno,
          g_bind_sram_errno, g_deferred_audio, g_rsv_adsp,
          g_mblock_null, g_lk_load, g_lk_sysram, g_tfa_bound,
          g_usb_audio_drv, g_machine_fail, g_adsp_disable);
    if (g_card_after > 0 && g_pcm_dev >= 0 && g_pcm_write_rc == 0 &&
        g_pcm_frames > 0)
        logf_("VERDICT card present, mmap sine wrote %llu frames "
              "card=%d dev=%d -- mmap tinyalsa path viable; if the "
              "440Hz was audible the speaker route is proven",
              g_pcm_frames, g_pcm_card, g_pcm_dev);
    else if (g_card_after > 0 && g_pcm_dev >= 0 &&
             g_pcm_write_rc == -2)
        logf_("VERDICT card present and mmap PCM opened card=%d "
              "dev=%d, sine=off, no frames written -- audibility "
              "unproven", g_pcm_card, g_pcm_dev);
    else if (g_card_after > 0 && g_pcm_dev >= 0)
        logf_("VERDICT card present, mmap PCM opened card=%d dev=%d "
              "but sine write failed rc=%d frames=%llu -- see mmap "
              "lines above (SIGBUS would kill only the pcm child)",
              g_pcm_card, g_pcm_dev, g_pcm_write_rc, g_pcm_frames);
    else if (g_card_after > 0)
        logf_("VERDICT card present but no PCM dev opened -- mixer "
              "dump + dmesg lines are the evidence; no sound/beep "
              "is expected until a PCM dev opens and writes");
    else if (g_drv_machine == 0)
        logf_("VERDICT no ALSA card, class=(a) machine driver "
              "mt6853-mt6359 ABSENT from kernel (drv_adsp_core0=%d "
              "drv_snd_dsp=%d drv_sram=%d) -- no userspace probe "
              "can register a card; no sound/beep expected. "
              "Ceiling: kernel config/module or a different "
              "machine driver is required",
              g_drv_adsp_core0, g_drv_snd_dsp, g_drv_sram);
    else if (g_bind_sound_errno == 0)
        logf_("VERDICT no ALSA card although sound bound to the "
              "machine driver (bind_adsp_errno=%d "
              "bind_snd_dsp_errno=%d deferred_audio=%d "
              "mblock_null=%d) -- card registration gated on a "
              "missing component/DAPM link, see asoc/platforms+"
              "codecs+dais dumps; no sound/beep expected until a "
              "card registers", g_bind_adsp_errno,
              g_bind_snd_dsp_errno, g_deferred_audio, g_mblock_null);
    else if (g_deferred_audio > 0)
        logf_("VERDICT no ALSA card, class=(c) deferred probe: "
              "devices_deferred has %d audio lines (machine driver "
              "present=%d bind_sound_errno=%d) -- a supplier "
              "(clock/regulator/component) never probes in "
              "recovery; no sound/beep expected until the deferred "
              "supplier named above is provided",
              g_deferred_audio, g_drv_machine, g_bind_sound_errno);
    else if (g_lk_load == 0 || g_lk_sysram == 0)
        logf_("VERDICT no ALSA card, class=(d) LK ADSP-load "
              "injection missing (lk_load=%d lk_sysram=%d "
              "tfa_bound=%d machine_fail=%d adsp_disable=%d "
              "mblock_null=%d): LK loads the ADSP image and "
              "injects DT load/sysram/sysram_size only in normal "
              "boot; in recovery adsp_core0 probe returns "
              "-ENODEV, reserve memory never initialises, "
              "snd_audio_dsp probe fails after DAI registration "
              "and the machine card never registers. No "
              "sound/beep expected from userspace. Levers, in "
              "risk order: (1) kernel binary patch decoupling "
              "card registration from ADSP (snd_audio_dsp probe "
              "return 0 / is_adsp_load stub), FE PCM + codec + "
              "smartpa path only; (2) DT patch injecting "
              "load/sysram so reserve memory initialises (ADSP "
              "core then runs unloaded TCM -- hang risk); "
              "(3) load ADSP firmware ourselves (image source "
              "unproven). USB audio driver present=%d is the "
              "only alternate output with kernel support",
              g_lk_load, g_lk_sysram, g_tfa_bound, g_machine_fail,
              g_adsp_disable, g_mblock_null, g_usb_audio_drv);
    else
        logf_("VERDICT no ALSA card, class=(b) drivers present "
              "(machine=%d adsp_core0=%d snd_dsp=%d sram=%d) but "
              "probe/bind failed (bind_sound_errno=%d "
              "bind_adsp_errno=%d bind_snd_dsp_errno=%d "
              "bind_sram_errno=%d deferred_audio=%d rsv_adsp=%d "
              "mblock_null=%d hal_alive=%d) -- consistent with "
              "ADSP reserved-memory mblock never set up in "
              "recovery (snd_audio_dsp registers DAIs then probe "
              "returns -ENODEV); no sound/beep expected. Ceiling: "
              "until the adsp mblock/reserved-memory is "
              "initialised (stock-init/coprocessor sequence) or "
              "the machine driver probes without it, tinyalsa/HAL "
              "have no card to open",
              g_drv_machine, g_drv_adsp_core0, g_drv_snd_dsp,
              g_drv_sram, g_bind_sound_errno, g_bind_adsp_errno,
              g_bind_snd_dsp_errno, g_bind_sram_errno,
              g_deferred_audio, g_rsv_adsp, g_mblock_null,
              g_hal_alive);
    logf_("done");
    return 0;
}
