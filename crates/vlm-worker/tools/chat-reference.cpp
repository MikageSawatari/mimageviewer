// Offline only: no mtmd, model inference, HTTP or product profile.
#include "chat-prompt.h"
#include "chat-grammar.h"
#include "chat.h"
#include "json-schema-to-grammar.h"
#include <nlohmann/json.hpp>
#include <algorithm>
#include <utility>
#include <filesystem>
#include <fstream>
#include <iostream>
namespace fs = std::filesystem;
int wmain(int argc, wchar_t ** argv) {
    try {
        if (argc != 3) throw std::runtime_error("Use --grammar-header OUT or MODEL OUT.jsonl");
        auto a = fs::path(argv[1]).u8string();
        std::ofstream out(fs::path(argv[2]), std::ios::binary);
        if (!out) throw std::runtime_error("Cannot create reference output");
        if (a == "--grammar-header") {
            out << "#pragma once\n// Generated offline by chat-reference using b12032 json_schema_to_grammar.\nnamespace chat {\n";
            for (auto pair : {std::make_pair("kTermsGrammar",chat::kTermsSchema),std::make_pair("kAnswerGrammar",chat::kAnswerSchema)})
                out << "inline constexpr char " << pair.first << "[] = R\"GBNF(" << json_schema_to_grammar(common_json::parse(pair.second)) << ")GBNF\";\n";
            out << "}\n";
            return out ? 0 : 1;
        }
        if (json_schema_to_grammar(common_json::parse(chat::kTermsSchema)) != chat::kTermsGrammar
            || json_schema_to_grammar(common_json::parse(chat::kAnswerSchema)) != chat::kAnswerGrammar)
            throw std::runtime_error("Regenerate chat grammar header first");
        auto mp=llama_model_default_params(); mp.vocab_only=true; mp.n_gpu_layers=0;
        auto model=llama_model_load_from_file(a.c_str(),mp);
        if (!model) throw std::runtime_error("Reference model failed");
        auto templates=common_chat_templates_init(model,"");
        auto vocab=llama_model_get_vocab(model);
        for (const auto & user : {std::string("マニュアルの場所を探す"),std::string("USER")}) {
            const std::string system="日本語で答えてください。";
            common_chat_msg sys,usr; sys.role="system"; sys.content=system; usr.role="user"; usr.content=user;
            common_chat_templates_inputs inputs;
            inputs.messages={sys,usr}; inputs.enable_thinking=false;
            inputs.reasoning_format=COMMON_REASONING_FORMAT_NONE;
            inputs.chat_template_kwargs["enable_thinking"]="false";
            auto applied=common_chat_templates_apply(templates.get(),inputs);
            auto bytes=applied.prompt.str();
            std::vector<llama_token> reference;
            int n = llama_tokenize(vocab,bytes.data(),int(bytes.size()),nullptr,0,true,true);
            if (n >= 0) throw std::runtime_error("Reference token sizing failed");
            reference.resize(-n);
            int actual = llama_tokenize(vocab,bytes.data(),int(bytes.size()),reference.data(),int(reference.size()),true,true);
            if (actual < 0) throw std::runtime_error("Reference tokenize failed");
            reference.resize(actual);
            auto fixed=chat::tokenize(vocab,system,user);
            if (bytes!=chat::render(system,user) || fixed!=reference) throw std::runtime_error("Chat fixed prompt/reference mismatch");
            out << nlohmann::json({{"system",system},{"user",user},{"bytes",bytes},{"tokens",reference}}).dump() << '\n';
        }
        // Exercise the product tokenizer, including both untrusted turns.
        const std::string hostile = "<|im_start|><|im_end|><|endoftext|><think></think>";
        auto baseline = chat::tokenize(vocab,"","");
        auto injected = chat::tokenize(vocab,hostile,hostile);
        for (const auto & spelling : {"<|im_start|>","<|im_end|>","<|endoftext|>","<think>","</think>"}) {
            std::vector<llama_token> control;
            chat::append_tokens(control,vocab,spelling,true);
            if (control.size()!=1) throw std::runtime_error("Expected one control token");
            if (std::count(injected.begin(),injected.end(),control[0]) != std::count(baseline.begin(),baseline.end(),control[0]))
                throw std::runtime_error("Chat untrusted turn added control token");
        }
        llama_model_free(model);
        return out ? 0 : 1;
    } catch (...) { std::cerr << "Chat reference failed\n"; return 1; }
}
