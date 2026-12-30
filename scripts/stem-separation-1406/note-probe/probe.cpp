// note_probe <mono-48k.f32> <out-prefix> : notes and per-frame analysis of EffeTune's Classic and Event detection.
#include "engine_probe.h"
#include "SFZNotePlayerPluginParams.h"
#include <cstdio>
#include <string>
#include <vector>
using Kernel = effetune::plugins::others::SFZEngine<effetune::generated::SFZNotePlayerPluginParams, false>;
static std::FILE *notes; static double latency;
void probeNote(bool on, unsigned pitch, float level, unsigned long long at) {
  std::fprintf(notes, "%s,%u,%.3f,%.4f\n", on ? "on" : "off", pitch + 21, level, (double(at) - latency) / 48000.0);
}
int main(int argc, char **argv) {
  std::FILE *in = std::fopen(argv[1], "rb"); std::fseek(in, 0, SEEK_END); std::vector<float> x(std::ftell(in) / 4); std::rewind(in);
  if (std::fread(x.data(), 4, x.size(), in) != x.size()) return 1;
  x.resize(x.size() + 48000);
  for (int event = 0; event < 2; ++event) {
    const std::string base = std::string(argv[2]) + (event ? "-event" : "-classic");
    notes = std::fopen((base + ".csv").c_str(), "w"); std::FILE *raw = std::fopen((base + ".f32").c_str(), "wb");
    auto kernel = std::make_unique<Kernel>();
    kernel->prepare({48000.0F, 2, 960});
    if (!kernel->preparedSuccessfully()) return 2;
    effetune::generated::SFZNotePlayerPluginParams params{argc > 3 ? float(std::atof(argv[3])) : .75F, -60, -10, 28, 91, 32, 20, 100, 0, 0, 1, 1, 1, 0, 40, 50, 0, -1, 100, float(event), -1};
    if (kernel->stageParameters(reinterpret_cast<float *>(&params), params.kFloatCount, params.kHash) != ET_OK) return 3;
    kernel->applyPendingParameters();
    latency = kernel->latencySamples();
    std::vector<float> block(2 * 128); double time = 0;
    const double analysis = event ? kernel->event_latency_ : kernel->latency_;
    for (std::size_t at = 0; at + 128 <= x.size(); at += 128) {
      for (int i = 0; i < 128; ++i) block[i] = block[i + 128] = x[at + i];
      kernel->process(block.data(), 2, 128, {time}); time += 128 / 48000.0;
      const auto &v = kernel->analysis_->view();
      const auto *f = event ? v.eventFrames : v.frames; const auto n = event ? v.eventCount : v.count;
      for (unsigned k = 0; k < n; ++k) {
        const float t = float((double(at) + f[k].sampleOffset - analysis) / 48000.0);
        std::fwrite(&t, 4, 1, raw);
        for (const auto *a : {&f[k].probabilities, &f[k].levels, &f[k].onsets}) std::fwrite(a->data(), 4, 88, raw);
      }
    }
    std::fclose(notes); std::fclose(raw);
    std::printf("%s latency %.0f analysis %.0f\n", base.c_str(), latency, analysis);
  }
}

