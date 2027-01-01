// Measures how one separated part behaves as Opus, 160 kbps, 20 ms packets, with the FFmpeg that mIV ships.
//   opuscheck encode <in: 44.1 kHz stereo float> <out.opk> [encoder input at 48 kHz]
//   opuscheck decode <in.opk> <out: 48 kHz stereo float> <first packet> <packets>
//   opuscheck bench  <part.opk>...    all parts of one song: write, read from start to end, 200 seeks (160 ms of lead)
// The file is a sketch of the cache: "count of packets", their lengths (16 bit each), then the packets.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <windows.h>

#include <libavcodec/avcodec.h>
#include <libavutil/opt.h>
#include <libswresample/swresample.h>

#define PACKET 960
#define SKIP 312  // samples that the encoder adds in front

static void stop(const char *what, int error) {
    char text[128] = "";
    if (error < 0) av_strerror(error, text, sizeof text);
    fprintf(stderr, "%s %s\n", what, text);
    exit(1);
}
static double now(void) {
    LARGE_INTEGER t, f;
    QueryPerformanceCounter(&t);
    QueryPerformanceFrequency(&f);
    return (double)t.QuadPart / f.QuadPart;
}
static float *load(const char *path, long long *frames) {
    FILE *f = fopen(path, "rb");
    if (!f) stop("open", 0);
    _fseeki64(f, 0, SEEK_END);
    *frames = _ftelli64(f) / 8;
    _fseeki64(f, 0, SEEK_SET);
    float *data = malloc((size_t)*frames * 8 + 8);
    if (!data || fread(data, 8, (size_t)*frames, f) != (size_t)*frames) stop("read", 0);
    fclose(f);
    return data;
}

static void encode(const char *in, const char *out, const char *dump) {
    AVChannelLayout stereo = AV_CHANNEL_LAYOUT_STEREO;
    long long n, n48;
    float *a = load(in, &n), *b;
    double t0 = now();
    SwrContext *swr = NULL;
    swr_alloc_set_opts2(&swr, &stereo, AV_SAMPLE_FMT_FLT, 48000, &stereo, AV_SAMPLE_FMT_FLT, 44100, 0, NULL);
    if (!swr || swr_init(swr) < 0) stop("swr", 0);
    long long want = (n * 160 + 146) / 147, room = want + 8 * PACKET;
    b = calloc((size_t)room, 8);
    n48 = 0;
    for (long long i = 0; i <= n; i += 44100) {
        int count = (int)(n - i < 44100 ? n - i : 44100);
        const uint8_t *src = (const uint8_t *)(a + 2 * i);
        uint8_t *dst = (uint8_t *)(b + 2 * n48);
        int got = swr_convert(swr, &dst, (int)min(room - n48, 1 << 20), count ? &src : NULL, count);
        if (got < 0) stop("swr", got);
        n48 += got;
    }
    for (int got = 1; got > 0; n48 += got) {
        uint8_t *dst = (uint8_t *)(b + 2 * n48);
        got = swr_convert(swr, &dst, (int)min(room - n48, 1 << 20), NULL, 0);
        if (got < 0) got = 0;
    }
    double t1 = now();
    const AVCodec *codec = avcodec_find_encoder_by_name("libopus");
    if (!codec) stop("no libopus", 0);
    AVCodecContext *c = avcodec_alloc_context3(codec);
    c->sample_rate = 48000;
    c->sample_fmt = AV_SAMPLE_FMT_FLT;
    c->bit_rate = 160000;
    av_channel_layout_copy(&c->ch_layout, &stereo);
    av_opt_set(c->priv_data, "application", "audio", 0);
    if (getenv("MIV_OPUS_VBR")) av_opt_set(c->priv_data, "vbr", getenv("MIV_OPUS_VBR"), 0); // on (default), constrained, off
    int error = avcodec_open2(c, codec, NULL);
    if (error < 0) stop("encoder", error);
    if (c->initial_padding != SKIP || c->frame_size != PACKET) stop("unexpected padding", 0);
    int packets = (int)((n48 + SKIP + PACKET - 1) / PACKET), done = 0;
    unsigned short *lengths = calloc(packets, 2);
    char *data = malloc((size_t)packets * 1500);
    size_t bytes = 0;
    AVFrame *f = av_frame_alloc();
    AVPacket *p = av_packet_alloc();
    for (int i = 0; i < packets; i++) {
        f->nb_samples = PACKET;
        f->format = AV_SAMPLE_FMT_FLT;
        f->sample_rate = 48000;
        av_channel_layout_copy(&f->ch_layout, &stereo);
        f->pts = (int64_t)i * PACKET;
        if (av_frame_get_buffer(f, 0) < 0) stop("frame", 0);
        memset(f->data[0], 0, PACKET * 8);
        long long left = n48 - (long long)i * PACKET;
        if (left > 0) memcpy(f->data[0], b + 2 * (long long)i * PACKET, (size_t)min(left, PACKET) * 8);
        if ((error = avcodec_send_frame(c, f)) < 0) stop("encode", error);
        av_frame_unref(f);
        while (avcodec_receive_packet(c, p) >= 0) {
            if (done < packets) { lengths[done++] = (unsigned short)p->size; memcpy(data + bytes, p->data, p->size); bytes += p->size; }
            av_packet_unref(p);
        }
    }
    avcodec_send_frame(c, NULL);
    while (avcodec_receive_packet(c, p) >= 0) {
        if (done < packets) { lengths[done++] = (unsigned short)p->size; memcpy(data + bytes, p->data, p->size); bytes += p->size; }
        av_packet_unref(p);
    }
    if (done != packets) stop("packets", 0);
    double t2 = now();
    FILE *o = fopen(out, "wb");
    fwrite(&packets, 4, 1, o);
    fwrite(lengths, 2, packets, o);
    fwrite(data, 1, bytes, o);
    fclose(o);
    double t3 = now();
    printf("{\"seconds\": %.3f, \"bytes\": %llu, \"samples48\": %lld, \"wanted48\": %lld, \"resample_s\": %.3f, \"encode_s\": %.3f, \"write_s\": %.4f}\n", n / 44100.0,
           (unsigned long long)(bytes + 2ull * packets + 4), n48, want, t1 - t0, t2 - t1, t3 - t2);
    if (dump) {
        o = fopen(dump, "wb");
        fwrite(b, 8, (size_t)n48, o);
        fclose(o);
    }
}

typedef struct { FILE *f; int packets; unsigned short *lengths; long long *at; AVCodecContext *c; AVPacket *p; AVFrame *frame; } Part;

static void open_part(Part *s, const char *path) {
    s->f = fopen(path, "rb");
    if (!s->f || fread(&s->packets, 4, 1, s->f) != 1) stop("open", 0);
    s->lengths = malloc((size_t)s->packets * 2);
    s->at = malloc((size_t)s->packets * 8);
    if (fread(s->lengths, 2, s->packets, s->f) != (size_t)s->packets) stop("read", 0);
    long long at = 4 + 2ll * s->packets;
    for (int i = 0; i < s->packets; i++) { s->at[i] = at; at += s->lengths[i]; }
    const AVCodec *codec = avcodec_find_decoder_by_name("opus");
    s->c = avcodec_alloc_context3(codec);
    s->c->sample_rate = 48000;
    av_channel_layout_default(&s->c->ch_layout, 2);
    int error = avcodec_open2(s->c, codec, NULL);
    if (error < 0) stop("decoder", error);
    s->p = av_packet_alloc();
    s->frame = av_frame_alloc();
}
// One packet to interleaved float.
static void packet(Part *s, int i, float *out) {
    if (av_new_packet(s->p, s->lengths[i]) < 0 || fread(s->p->data, 1, s->lengths[i], s->f) != s->lengths[i]) stop("packet", 0);
    int error = avcodec_send_packet(s->c, s->p);
    av_packet_unref(s->p);
    if (error < 0 || (error = avcodec_receive_frame(s->c, s->frame)) < 0) stop("decode", error);
    if (s->frame->nb_samples != PACKET || s->frame->format != AV_SAMPLE_FMT_FLTP) stop("frame shape", 0);
    const float *l = (const float *)s->frame->data[0], *r = (const float *)s->frame->data[1];
    for (int k = 0; k < PACKET; k++) { out[2 * k] = l[k]; out[2 * k + 1] = r[k]; }
    av_frame_unref(s->frame);
}
static void seek(Part *s, int i) {
    avcodec_flush_buffers(s->c);
    _fseeki64(s->f, s->at[i], SEEK_SET);
}

int main(int argc, char **argv) {
    static float out[2 * PACKET], sum[2 * PACKET];
    av_log_set_level(AV_LOG_ERROR);
    if (argc >= 4 && !strcmp(argv[1], "encode")) { encode(argv[2], argv[3], argc > 4 ? argv[4] : NULL); return 0; }
    if (argc == 6 && !strcmp(argv[1], "decode")) {
        Part s;
        open_part(&s, argv[2]);
        int first = atoi(argv[4]), count = min(atoi(argv[5]), s.packets - first);
        FILE *o = fopen(argv[3], "wb");
        seek(&s, first);
        for (int i = 0; i < count; i++) { packet(&s, first + i, out); fwrite(out, 8, PACKET, o); }
        fclose(o);
        return 0;
    }
    if (argc >= 3 && !strcmp(argv[1], "bench")) {
        Part s[4];
        int n = min(argc - 2, 4);
        double t0 = now();
        for (int k = 0; k < n; k++) open_part(&s[k], argv[2 + k]);
        double t1 = now(), worst = 0, total = 0;
        for (int k = 0; k < n; k++) seek(&s[k], 0);
        for (int i = 0; i < s[0].packets; i++) {
            memset(sum, 0, sizeof sum);
            for (int k = 0; k < n; k++) { packet(&s[k], i, out); for (int j = 0; j < 2 * PACKET; j++) sum[j] += out[j]; }
        }
        double t2 = now();
        unsigned x = 1;
        for (int q = 0; q < 200; q++) {
            x = x * 1664525u + 1013904223u;
            int at = (int)(x % (unsigned)(s[0].packets - 10));
            double a = now();
            for (int k = 0; k < n; k++) { seek(&s[k], at); for (int i = 0; i < 9; i++) packet(&s[k], at + i, out); }
            a = now() - a;
            total += a;
            if (a > worst) worst = a;
        }
        double seconds = s[0].packets * 0.02;
        printf("{\"parts\": %d, \"seconds\": %.1f, \"open_ms\": %.2f, \"read_all_s\": %.3f, \"share_of_one_core_percent\": %.3f, \"seek_ms_mean\": %.2f, \"seek_ms_worst\": %.2f}\n",
               n, seconds, (t1 - t0) * 1000, t2 - t1, (t2 - t1) / seconds * 100, total / 200 * 1000, worst * 1000);
        return 0;
    }
    return 2;
}
