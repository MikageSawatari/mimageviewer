#include "chat-protocol.h"
#include "chat-grammar.h"
#include "devices.h"
#include "greedy.h"
#include "build_identity.h"
#include <nlohmann/json.hpp>
#include <chrono>
#include <algorithm>
#include <memory>
#include <iostream>
#include <fcntl.h>
#include <io.h>
namespace {
template<class T, void (*Free)(T *)> using Owned = std::unique_ptr<T, decltype(Free)>;
using Clock = std::chrono::steady_clock;
double seconds(Clock::time_point start) { return std::chrono::duration<double>(Clock::now()-start).count(); }
class TextEngine {
    DeviceSelection selected_;
    int threads_;
    Owned<llama_model, llama_model_free> model_{nullptr, llama_model_free};
    std::unique_ptr<chat::LiteralTokenizer> literal_;
public:
    TextEngine(const nlohmann::json & h) : selected_(select_device(framing::string_field(h,"device_luid"))),
        threads_(int(framing::uint_field(h,"cpu_threads"))) {
        auto mp = llama_model_default_params();
        ggml_backend_dev_t devices[] = {selected_.device, nullptr};
        mp.devices = devices; mp.n_gpu_layers = 999; mp.split_mode = LLAMA_SPLIT_MODE_NONE;
        model_.reset(llama_model_load_from_file(framing::string_field(h,"model_path").c_str(),mp));
        if (!model_) throw std::runtime_error("Chat model load failed");
        literal_=std::make_unique<chat::LiteralTokenizer>(llama_model_get_vocab(model_.get()));
    }
    const nlohmann::json & device() const { return selected_.description; }
    void complete(nlohmann::json & rec, const nlohmann::json & h) {
        auto vocab = llama_model_get_vocab(model_.get());
        const auto kind = framing::string_field(h,"kind");
        int limit = chat::limit(kind);
        auto tokens = chat::tokenize(vocab, *literal_, framing::string_field(h,"system"), framing::string_field(h,"user"));
        rec["prompt_tokens"] = tokens.size(); rec["generated_tokens"] = 0; rec["text"] = "";
        if (!chat::fits_budget(tokens.size(), kind)) { rec["status"] = "input_too_long"; return; }
        auto cp = llama_context_default_params();
        cp.n_ctx = chat::kContext; cp.n_batch = 2048; cp.n_ubatch = 512; cp.n_seq_max = 1;
        cp.n_threads = threads_; cp.n_threads_batch = threads_; cp.flash_attn_type = LLAMA_FLASH_ATTN_TYPE_AUTO;
        Owned<llama_context,llama_free> ctx(llama_init_from_model(model_.get(),cp),llama_free);
        if (!ctx) throw std::runtime_error("Chat context failed");
        Owned<llama_sampler,llama_sampler_free> sampler(llama_sampler_chain_init(llama_sampler_chain_default_params()),llama_sampler_free);
        auto grammar = llama_sampler_init_grammar(vocab, kind == "terms" ? chat::kTermsGrammar : chat::kAnswerGrammar,"root");
        if (!sampler || !grammar) throw std::runtime_error("Chat sampler failed");
        llama_sampler_chain_add(sampler.get(),grammar);
        llama_sampler_chain_add(sampler.get(),llama_sampler_init_greedy());
        for (size_t offset=0; offset<tokens.size(); offset+=2048) {
            auto batch = llama_batch_get_one(tokens.data()+offset, int(std::min(size_t(2048),tokens.size()-offset)));
            if (llama_decode(ctx.get(),batch)) throw std::runtime_error("Chat prompt evaluation failed");
        }
        std::string text;
        bool ended=false;
        int generated=0;
        for (;generated<limit;) {
            auto token=greedy_with_grammar(sampler.get(),grammar,llama_get_logits_ith(ctx.get(),-1),llama_vocab_n_tokens(vocab));
            ++generated;
            if (llama_vocab_is_eog(vocab,token)) { ended=true; break; }
            std::string piece(256,'\0');
            int n=llama_token_to_piece(vocab,token,piece.data(),int(piece.size()),0,false);
            if (n<0) { piece.resize(-n); n=llama_token_to_piece(vocab,token,piece.data(),int(piece.size()),0,false); }
            if (n<0) throw std::runtime_error("Chat token conversion failed");
            piece.resize(n); text+=piece;
            if (generated < limit && llama_decode(ctx.get(),llama_batch_get_one(&token,1))) throw std::runtime_error("Chat decode failed");
        }
        rec["text"]=text; rec["generated_tokens"]=generated; rec["status"]=ended ? "ok" : "truncated";
    }
};
}
int chat_serve() {
    // No engine callback may echo prompt text or parse exceptions to stderr.
    llama_log_set([](ggml_log_level,const char *,void *){},nullptr);
    ggml_log_set([](ggml_log_level,const char *,void *){},nullptr);
    try {
        if (_setmode(_fileno(stdin),_O_BINARY)==-1 || _setmode(_fileno(stdout),_O_BINARY)==-1) return 1;
        chat::Session session;
        std::unique_ptr<TextEngine> engine;
        framing::Frame frame;
        while (framing::read(std::cin,frame)) {
            auto type=session.accept(frame);
            if (type=="shutdown") return 0;
            if (type=="hello") { framing::write(std::cout,{{"type","hello"},{"role","chat"},{"protocol_version",1},{"prompt_version",chat::kPromptVersion},{"source_identity",MIV_VLM_SOURCE_SHA256}}); continue; }
            auto start=Clock::now();
            if (type=="load") {
                try {
                    engine=std::make_unique<TextEngine>(frame.header);
                    framing::write(std::cout,{{"type","load"},{"status","ok"},{"device",engine->device()},{"model_load_s",seconds(start)}});
                } catch (...) { framing::write(std::cout,{{"type","load"},{"status","fatal"},{"error","Chat load failed"}}); return 1; }
                continue;
            }
            nlohmann::json rec{{"type","complete"},{"seq",frame.header["seq"]},{"kind",frame.header["kind"]}};
            bool fatal=false;
            try { engine->complete(rec,frame.header); }
            catch (...) { rec["status"]="fatal"; rec["error"]="Chat inference failed"; fatal=true; }
            rec["wall_s"]=seconds(start); framing::write(std::cout,rec);
            if (fatal) return 1;
        }
        return 0;
    } catch (...) { std::cerr << "chat: protocol failure\n"; return 1; }
}
int chat_selftest() {
    try {
        chat::literal_partition_selftest();
        if (chat::limit("terms")!=96 || chat::limit("answer")!=400 || chat::kContext!=8192) return 1;
        if (chat::render("S","U")!="<|im_start|>system\nS<|im_end|>\n<|im_start|>user\nU<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n") return 1;
        auto terms=nlohmann::json::parse(chat::kTermsSchema);
        auto answer=nlohmann::json::parse(chat::kAnswerSchema);
        if (terms["minItems"]!=1 || terms["maxItems"]!=6 || terms["items"]["maxLength"]!=24
            || answer["properties"]["answer"]["maxLength"]!=300 || answer["properties"]["cited"]["maxItems"]!=4) return 1;
        chat::Session session;
        session.accept({{{"type","hello"}}, {}});
        session.accept({{{"type","load"},{"model_path","synthetic"},{"device_luid",""},{"cpu_threads",uint64_t(4)}}, {}});
        framing::Frame frame{{{"type","complete"},{"seq",uint64_t(1)},{"kind","terms"},{"system","S"},{"user","U"}}, {}};
        session.accept(frame);
        bool rejected=false;
        try { session.accept(frame); } catch (...) { rejected=true; }
        if (!rejected || std::string(chat::kTermsGrammar).empty() || std::string(chat::kAnswerGrammar).empty()) return 1;
        return 0;
    } catch (...) { return 1; }
}
