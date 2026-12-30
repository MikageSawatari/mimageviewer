// Reads the first audio stream of a file and writes it to stdout as 44.1 kHz stereo 32-bit float samples.
// decode.exe <file> <longest length in seconds>. Never prints the name of the file.
#include <fcntl.h>
#include <io.h>
#include <stdio.h>
#include <stdlib.h>
#include <windows.h>

#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libswresample/swresample.h>

#define RATE 44100

static long long left;

static int fail(int code, const char *what, int error) {
    char text[128] = "";
    if (error < 0) av_strerror(error, text, sizeof text);
    fprintf(stderr, "%s %s\n", what, text);
    return code;
}

// Converts one frame (NULL: the samples that the resampler still holds) and writes it. Returns < 0 on an error.
static int put(SwrContext *swr, const AVFrame *frame) {
    int room = swr_get_out_samples(swr, frame ? frame->nb_samples : 0), count;
    uint8_t *out = malloc((size_t)(room + 32) * 8);
    if (!out) return AVERROR(ENOMEM);
    count = swr_convert(swr, &out, room + 32, frame ? (const uint8_t **)frame->extended_data : NULL, frame ? frame->nb_samples : 0);
    if (count > left) count = (int)left;
    if (count > 0) {
        left -= count;
        if (fwrite(out, 8, count, stdout) != (size_t)count) count = AVERROR(EIO);
    }
    free(out);
    return count;
}

int wmain(int argc, wchar_t **argv) {
    static char path[70000];
    AVFormatContext *format = NULL;
    AVDictionary *options = NULL;
    const AVCodec *codec = NULL;
    AVChannelLayout stereo = AV_CHANNEL_LAYOUT_STEREO, layout = {0};
    SwrContext *swr = NULL;
    int stream, error, rate = 0, kind = -1, frames = 0;
    if (argc != 3) return fail(1, "usage", 0);
    left = _wtoll(argv[2]) * RATE;
    strcpy(path, "file:");
    if (!WideCharToMultiByte(CP_UTF8, 0, argv[1], -1, path + 5, sizeof path - 5, NULL, NULL)) return fail(2, "path", 0);
    _setmode(_fileno(stdout), _O_BINARY);
    av_log_set_level(AV_LOG_QUIET);
    av_dict_set(&options, "protocol_whitelist", "file", 0);  // a playlist must not reach the network
    if ((error = avformat_open_input(&format, path, NULL, &options)) < 0) return fail(2, "open", error);
    if ((error = avformat_find_stream_info(format, NULL)) < 0) return fail(2, "open", error);
    stream = av_find_best_stream(format, AVMEDIA_TYPE_AUDIO, -1, -1, &codec, 0);
    if (stream < 0 || !codec) return fail(3, "no audio", stream);
    for (unsigned i = 0; i < format->nb_streams; i++) format->streams[i]->discard = (int)i == stream ? AVDISCARD_DEFAULT : AVDISCARD_ALL;
    AVCodecContext *decoder = avcodec_alloc_context3(codec);
    avcodec_parameters_to_context(decoder, format->streams[stream]->codecpar);
    decoder->pkt_timebase = format->streams[stream]->time_base;  // lets the decoder drop the encoder delay
    if ((error = avcodec_open2(decoder, codec, NULL)) < 0) return fail(4, "decoder", error);
    AVPacket *packet = av_packet_alloc();
    AVFrame *frame = av_frame_alloc();
    for (int end = 0; !end && left > 0;) {
        end = av_read_frame(format, packet) < 0;
        if (!end && packet->stream_index != stream) { av_packet_unref(packet); continue; }
        avcodec_send_packet(decoder, end ? NULL : packet);  // a damaged packet is skipped
        av_packet_unref(packet);
        while (left > 0 && avcodec_receive_frame(decoder, frame) >= 0) {
            if (!frame->ch_layout.nb_channels) av_channel_layout_default(&frame->ch_layout, decoder->ch_layout.nb_channels);
            if (!swr || rate != frame->sample_rate || kind != frame->format || av_channel_layout_compare(&layout, &frame->ch_layout)) {
                if (swr && (error = put(swr, NULL)) < 0) return fail(5, "convert", error);
                swr_free(&swr);
                rate = frame->sample_rate;
                kind = frame->format;
                av_channel_layout_copy(&layout, &frame->ch_layout);
                error = swr_alloc_set_opts2(&swr, &stereo, AV_SAMPLE_FMT_FLT, RATE, &layout, kind, rate, 0, NULL);
                if (error < 0 || (error = swr_init(swr)) < 0) return fail(5, "convert", error);
            }
            if ((error = put(swr, frame)) < 0) return fail(5, "convert", error);
            frames++;
            av_frame_unref(frame);
        }
    }
    if (swr && left > 0) put(swr, NULL);
    fflush(stdout);
    return frames ? 0 : fail(4, "nothing decoded", 0);
}
