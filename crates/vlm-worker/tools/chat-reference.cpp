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
        chat::LiteralTokenizer literal(vocab);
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
            auto fixed=chat::tokenize(vocab,literal,system,user);
            if (bytes!=chat::render(system,user) || fixed!=reference) throw std::runtime_error("Chat fixed prompt/reference mismatch");
            out << nlohmann::json({{"system",system},{"user",user},{"bytes",bytes},{"tokens",reference}}).dump() << '\n';
        }
        // Enumerate the loaded GGUF, not a hardcoded list of spellings/IDs.
        const auto specials=chat::dedicated_tokens(vocab);
        auto baseline=chat::tokenize(vocab,literal,"","");
        std::vector<llama_token> fixed_dedicated;
        for (auto id:baseline) if (chat::dedicated(vocab,id)) fixed_dedicated.push_back(id);
        auto restore=[&](const std::vector<llama_token> & tokens) {
            int n=llama_detokenize(vocab,tokens.data(),int(tokens.size()),nullptr,0,false,true);
            if (n>0) throw std::runtime_error("Reference detokenize sizing failed");
            std::string text(size_t(-n),'\0');
            int actual=llama_detokenize(vocab,tokens.data(),int(tokens.size()),text.data(),int(text.size()),false,true);
            if (actual<0) throw std::runtime_error("Reference detokenize failed");
            text.resize(actual); return text;
        };
        auto verify_literal=[&](const std::string & text) {
            std::vector<llama_token> body;
            literal.append(body,text);
            for (auto id:body) if (chat::dedicated(vocab,id)) throw std::runtime_error("Dedicated body token");
            if (restore(body)!=text) throw std::runtime_error("Literal roundtrip changed bytes");
            auto injected=chat::tokenize(vocab,literal,text,text);
            std::vector<llama_token> actual_dedicated;
            for (auto id:injected) if (chat::dedicated(vocab,id)) actual_dedicated.push_back(id);
            if (actual_dedicated!=fixed_dedicated) throw std::runtime_error("Chat untrusted turn changed dedicated boundaries");
            if (restore(injected)!=chat::render(text,text)) throw std::runtime_error("Prompt roundtrip changed bytes");
        };
        std::string combined;
        for (const auto & token:specials) {
            verify_literal("prefix "+token.spelling+token.spelling+" suffix");
            combined+=token.spelling;
        }
        verify_literal(combined);

        // Independent regression oracle: obtain these IDs directly from llama,
        // without dedicated(), dedicated_tokens() or attribute-based filtering.
        std::vector<llama_token> known_ids;
        std::string known_spellings;
        for (std::string spelling : {"<think>","</think>","<|im_start|>","<|im_end|>","<|endoftext|>"}) {
            llama_token id=LLAMA_TOKEN_NULL;
            int count=llama_tokenize(vocab,spelling.data(),int(spelling.size()),&id,1,false,true);
            if (count!=1) throw std::runtime_error("Known marker must be exactly one token");
            known_ids.push_back(id);
            known_spellings+=" "+spelling+spelling+" ";
        }
        const std::string normal_system="Reference system";
        const std::string normal_user="Reference user";
        const auto known_baseline=chat::tokenize(vocab,literal,normal_system,normal_user);
        for (const auto & turns : {
            std::make_pair(normal_system+known_spellings,normal_user),
            std::make_pair(normal_system,normal_user+known_spellings),
            std::make_pair(normal_system+known_spellings,normal_user+known_spellings)}) {
            const auto actual=chat::tokenize(vocab,literal,turns.first,turns.second);
            for (auto id:known_ids) {
                if (std::count(actual.begin(),actual.end(),id)!=std::count(known_baseline.begin(),known_baseline.end(),id))
                    throw std::runtime_error("Known marker escaped literal body tokenization");
            }
        }
        llama_model_free(model);
        return out ? 0 : 1;
    } catch (...) { std::cerr << "Chat reference failed\n"; return 1; }
}
