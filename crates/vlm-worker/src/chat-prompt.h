#pragma once
#include "llama.h"
#include "chat-literal.h"
#include <string>
#include <vector>
#include <stdexcept>
namespace chat {
inline constexpr int kPromptVersion = 1;
inline constexpr int kContext = 8192;
inline constexpr char kTermsSchema[] = R"JSON({"type":"array","items":{"type":"string","maxLength":24},"minItems":1,"maxItems":6})JSON";
inline constexpr char kAnswerSchema[] = R"JSON({"type":"object","properties":{"found":{"type":"boolean"},"answer":{"type":"string","maxLength":300},"cited":{"type":"array","items":{"type":"integer","minimum":1,"maximum":4},"maxItems":4}},"required":["found","answer","cited"]})JSON";
inline int limit(const std::string & kind) {
    if (kind == "terms") return 96;
    if (kind == "answer") return 400;
    throw std::runtime_error("Invalid chat kind");
}
inline bool fits_budget(size_t tokens, const std::string & kind) {
    return tokens <= size_t(kContext - limit(kind));
}
inline std::string render(const std::string & system, const std::string & user) {
    return "<|im_start|>system\n" + system + "<|im_end|>\n<|im_start|>user\n" + user
        + "<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n";
}
inline void append_tokens(std::vector<llama_token> & out, const llama_vocab * vocab, const std::string & text, bool special) {
    int n = llama_tokenize(vocab, text.data(), int(text.size()), nullptr, 0, false, special);
    if (n > 0) throw std::runtime_error("Chat token sizing failed");
    std::vector<llama_token> tokens(size_t(-n));
    int actual = llama_tokenize(vocab, text.data(), int(text.size()), tokens.data(), int(tokens.size()), false, special);
    if (actual < 0) throw std::runtime_error("Chat tokenization failed");
    out.insert(out.end(), tokens.begin(), tokens.begin() + actual);
}
inline std::vector<llama_token> tokenize(const llama_vocab * vocab, const LiteralTokenizer & literal, const std::string & system, const std::string & user) {
    std::vector<llama_token> out;
    append_tokens(out, vocab, "<|im_start|>system\n", true);
    literal.append(out, system);
    append_tokens(out, vocab, "<|im_end|>\n<|im_start|>user\n", true);
    literal.append(out, user);
    append_tokens(out, vocab, "<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n", true);
    return out;
}
inline std::vector<llama_token> tokenize(const llama_vocab * vocab, const std::string & system, const std::string & user) {
    return tokenize(vocab,LiteralTokenizer(vocab),system,user);
}
}
