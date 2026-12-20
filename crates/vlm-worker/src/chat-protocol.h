#pragma once
#include "framing.h"
#include "chat-prompt.h"
namespace chat {
class Session {
    enum class State { New, Ready, Loaded } state_ = State::New;
    uint64_t seq_ = 0;
public:
    std::string accept(const framing::Frame & frame) {
        using namespace framing;
        if (!frame.bytes.empty()) throw Invalid("Chat binary payload");
        auto type = string_field(frame.header, "type");
        if (type == "shutdown") return type;
        if (type == "hello" && state_ == State::New) { state_ = State::Ready; return type; }
        if (type == "load" && state_ == State::Ready) {
            if (string_field(frame.header, "model_path").empty()) throw Invalid("Empty chat model path");
            string_field(frame.header, "device_luid");
            auto threads = uint_field(frame.header, "cpu_threads");
            if (!threads || threads > 1024) throw Invalid("Chat thread limit");
            state_ = State::Loaded; return type;
        }
        if (type == "complete" && state_ == State::Loaded) {
            auto seq = uint_field(frame.header, "seq");
            if (seq <= seq_) throw Invalid("Chat seq not increasing");
            limit(string_field(frame.header, "kind"));
            string_field(frame.header, "system"); string_field(frame.header, "user");
            seq_ = seq; return type;
        }
        throw Invalid("Chat request out of sequence");
    }
};
}
int chat_serve();
int chat_selftest();
