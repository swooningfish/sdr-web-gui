/* ft8d: decodes FT8 for sdrd, using ft8_lib (https://github.com/kgoba/ft8_lib, MIT).
 *
 * Reads one 15 s time slot of audio after another on stdin, each as two
 * little-endian u32 (sample rate, number of samples) and then s16le samples.
 * The rate times 0.16 s must be a whole, even number of samples.
 *
 * Writes a line per decoded message, tab-separated:
 *   D <SNR dB in 2.5 kHz> <seconds from the nominal start> <audio Hz> <to> <from> <extra> <text>
 * ("to", "from" and "extra" are empty for free text), then "E" after each slot.
 *
 * `ft8d -encode "CQ K1ABC FN42"` prints a message's 79 tones instead.
 */
#include <math.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <common/monitor.h>
#include <ft8/decode.h>
#include <ft8/encode.h>
#include <ft8/message.h>

#define MIN_SCORE 10
#define MAX_CANDIDATES 200
#define LDPC_ITERATIONS 30
#define MAX_MESSAGES 100
#define MIN_RATE 8000
#define MAX_RATE 48000
/* A message starts 0.5 s into its slot; the analysis window adds a delay. */
#define NOMINAL_START 0.66f

/* Callsigns sent in full, to name the ones later sent as a hash. The oldest
 * is replaced when it's full. */
#define CALLS 2048
static struct {
    char call[12];
    uint32_t n22;
} calls[CALLS];
static int next_call;

static bool lookup_hash(ftx_callsign_hash_type_t type, uint32_t hash, char *call)
{
    int shift = type == FTX_CALLSIGN_HASH_10_BITS ? 12 : type == FTX_CALLSIGN_HASH_12_BITS ? 10 : 0;
    for (int i = 1; i <= CALLS; i++) { /* newest first */
        int k = (next_call - i + CALLS) % CALLS;
        if (calls[k].call[0] && (calls[k].n22 >> shift) == hash) {
            strcpy(call, calls[k].call);
            return true;
        }
    }
    call[0] = '\0';
    return false;
}

static void save_hash(const char *call, uint32_t n22)
{
    n22 &= 0x3FFFFFu;
    for (int i = 0; i < CALLS; i++)
        if (calls[i].n22 == n22 && !strncmp(calls[i].call, call, 11))
            return;
    snprintf(calls[next_call].call, sizeof calls[next_call].call, "%s", call);
    calls[next_call].n22 = n22;
    next_call = (next_call + 1) % CALLS;
}

static ftx_callsign_hash_interface_t hash_if = { lookup_hash, save_hash };

static float power_at(const ftx_waterfall_t *wf, const ftx_candidate_t *c, int block, int bin)
{
    int i = ((block * wf->time_osr + c->time_sub) * wf->freq_osr + c->freq_sub) * wf->num_bins + bin;
    return powf(10.0f, WF_ELEM_MAG(wf->mag[i]) / 10.0f);
}

static int by_value(const void *a, const void *b)
{
    float x = *(const float *)a, y = *(const float *)b;
    return (x > y) - (x < y);
}

/* Noise power per bin near a station: from the median over 200 Hz either
 * side, so other stations don't count. Local, since a receiver's filter (or
 * the band itself) isn't flat. */
static float noise_near(const ftx_waterfall_t *wf, const ftx_candidate_t *c)
{
    enum { SIDE = 32, STEP = 3 };
    static float v[(200 / STEP + 1) * (2 * SIDE + 8)];
    size_t m = 0;
    for (int block = 0; block < wf->num_blocks; block += STEP)
        for (int bin = c->freq_offset - SIDE; bin < c->freq_offset + 8 + SIDE; bin++) {
            if (bin < 0 || bin >= wf->num_bins || (bin >= c->freq_offset - 1 && bin <= c->freq_offset + 8))
                continue;
            if (m < sizeof v / sizeof *v)
                v[m++] = power_at(wf, c, block, bin);
        }
    if (!m)
        return 1e-12f;
    qsort(v, m, sizeof *v, by_value);
    /* The median of exponentially distributed power is ln 2 of its mean. */
    return v[m / 2] / 0.693f;
}

static float snr_db(const monitor_t *mon, const ftx_candidate_t *c, const ftx_message_t *msg)
{
    const float noise = noise_near(&mon->wf, c);
    const ftx_waterfall_t *wf = &mon->wf;
    uint8_t tones[FT8_NN];
    ft8_encode(msg->payload, tones);
    float sum = 0;
    int n = 0;
    for (int s = 0; s < FT8_NN; s++) {
        int block = c->time_offset + s, bin = c->freq_offset + tones[s];
        if (block < 0 || block >= wf->num_blocks || bin < 0 || bin >= wf->num_bins)
            continue;
        sum += power_at(wf, c, block, bin);
        n++;
    }
    float sig = n ? sum / n - noise : 0;
    if (sig < noise * 0.01f)
        sig = noise * 0.01f;
    /* Hann window: its noise bandwidth is 1.5 bins. A symbol fills only half
     * the window, which costs SYMBOL_LOSS of its power. */
    const float bin_hz = 1.0f / (mon->symbol_period * wf->freq_osr);
    const float symbol_loss_db = 2.0f;
    return 10.0f * log10f(sig / noise) + symbol_loss_db - 10.0f * log10f(2500.0f / (1.5f * bin_hz));
}

static void decode_slot(const monitor_t *mon)
{
    static ftx_candidate_t cand[MAX_CANDIDATES];
    static ftx_message_t seen[MAX_MESSAGES];
    const ftx_waterfall_t *wf = &mon->wf;
    int found = ftx_find_candidates(wf, MAX_CANDIDATES, cand, MIN_SCORE), n = 0;
    for (int i = 0; i < found && n < MAX_MESSAGES; i++) {
        ftx_message_t msg;
        ftx_decode_status_t st;
        if (!ftx_decode_candidate(wf, &cand[i], LDPC_ITERATIONS, &msg, &st))
            continue;
        bool dup = false;
        for (int k = 0; k < n && !dup; k++)
            dup = seen[k].hash == msg.hash && !memcmp(seen[k].payload, msg.payload, sizeof msg.payload);
        if (dup)
            continue;
        seen[n++] = msg;

        char text[FTX_MAX_MESSAGE_LENGTH] = "";
        ftx_message_offsets_t off;
        for (int k = 0; k < FTX_MAX_MESSAGE_FIELDS; k++) {
            off.types[k] = FTX_FIELD_UNKNOWN;
            off.offsets[k] = -1;
        }
        if (ftx_message_decode(&msg, &hash_if, text, &off) != FTX_MESSAGE_RC_OK)
            continue;
        for (char *p = text; *p; p++)
            if ((unsigned char)*p < ' ' || (unsigned char)*p > '~')
                *p = ' ';

        char to[FTX_MAX_MESSAGE_LENGTH] = "", from[FTX_MAX_MESSAGE_LENGTH] = "", extra[FTX_MAX_MESSAGE_LENGTH] = "";
        ftx_message_type_t type = ftx_message_get_type(&msg);
        if (type == FTX_MESSAGE_TYPE_STANDARD || type == FTX_MESSAGE_TYPE_NONSTD_CALL) {
            ftx_field_t types[FTX_MAX_MESSAGE_FIELDS];
            if (type == FTX_MESSAGE_TYPE_STANDARD)
                ftx_message_decode_std(&msg, &hash_if, to, from, extra, types);
            else
                ftx_message_decode_nonstd(&msg, &hash_if, to, from, extra, types);
        }
        float hz = (mon->min_bin + cand[i].freq_offset + (float)cand[i].freq_sub / wf->freq_osr) / mon->symbol_period;
        float t = (cand[i].time_offset + (float)cand[i].time_sub / wf->time_osr) * mon->symbol_period - NOMINAL_START;
        printf("D\t%.0f\t%.1f\t%.0f\t%s\t%s\t%s\t%s\n", snr_db(mon, &cand[i], &msg), t, hz, to, from, extra, text);
    }
}

static int encode(const char *text)
{
    ftx_message_t msg;
    ftx_message_init(&msg);
    if (ftx_message_encode(&msg, &hash_if, text) != FTX_MESSAGE_RC_OK) {
        fprintf(stderr, "can't encode \"%s\"\n", text);
        return 1;
    }
    uint8_t tones[FT8_NN];
    ft8_encode(msg.payload, tones);
    for (int i = 0; i < FT8_NN; i++)
        putchar('0' + tones[i]);
    putchar('\n');
    return 0;
}

static uint32_t le32(const uint8_t *b)
{
    return b[0] | b[1] << 8 | b[2] << 16 | (uint32_t)b[3] << 24;
}

int main(int argc, char **argv)
{
    if (argc == 3 && !strcmp(argv[1], "-encode"))
        return encode(argv[2]);
    if (argc != 1) {
        fprintf(stderr, "usage: ft8d < slots, or ft8d -encode \"MESSAGE\"\n");
        return 2;
    }
    uint8_t head[8];
    while (fread(head, 1, sizeof head, stdin) == sizeof head) {
        uint32_t rate = le32(head), n = le32(head + 4);
        if (rate < MIN_RATE || rate > MAX_RATE || rate * 4 % 25 || rate * 4 / 25 % 2 || n > rate * 16) {
            fprintf(stderr, "bad slot: %u samples at %u Hz\n", n, rate);
            return 1;
        }
        uint8_t *raw = malloc(2 * (size_t)n + 1);
        float *audio = malloc((n + 1) * sizeof *audio);
        if (!raw || !audio || fread(raw, 2, n, stdin) != n) {
            fprintf(stderr, "slot cut short\n");
            return 1;
        }
        for (uint32_t i = 0; i < n; i++)
            audio[i] = (int16_t)(raw[2 * i] | raw[2 * i + 1] << 8) / 32768.0f;

        monitor_config_t cfg = { .f_min = 100, .f_max = 3100, .sample_rate = (int)rate, .time_osr = 2, .freq_osr = 2,
                                 .protocol = FTX_PROTOCOL_FT8 };
        monitor_t mon;
        monitor_init(&mon, &cfg);
        for (uint32_t pos = 0; pos + mon.block_size <= n; pos += mon.block_size)
            monitor_process(&mon, audio + pos);
        decode_slot(&mon);
        monitor_free(&mon);
        free(raw);
        free(audio);
        puts("E");
        fflush(stdout);
    }
    return 0;
}
