#pragma once
#include "llama.h"
#include <array>
#include <string>
#include <string_view>
#include <vector>
#include <stdexcept>
namespace chat {
struct DedicatedToken { llama_token id; std::string spelling; };
inline bool dedicated(const llama_vocab * vocab, llama_token id) {
    return (llama_vocab_get_attr(vocab,id) & (LLAMA_TOKEN_ATTR_USER_DEFINED | LLAMA_TOKEN_ATTR_CONTROL)) != 0;
}
inline std::vector<DedicatedToken> dedicated_tokens(const llama_vocab * vocab) {
    std::vector<DedicatedToken> result;
    for (llama_token id=0; id<llama_vocab_n_tokens(vocab); ++id) {
        if (dedicated(vocab,id)) {
            const char * text=llama_vocab_get_text(vocab,id);
            if (text && *text) result.push_back({id,text});
        }
    }
    return result;
}
inline size_t first_character_bytes(unsigned char c) {
    return c < 0x80 ? 1 : c < 0xE0 ? 2 : c < 0xF0 ? 3 : 4;
}
// Emit ordinary spans and the first UTF-8 character of each special spelling.
// Resume after only that character, so overlapping/nested spellings are also broken.
// Byte-literal spans bypass tokenization entirely, including one-character specials.
template<class Emit>
void literal_spans(std::string_view text, const std::vector<DedicatedToken> & specials, Emit emit) {
    size_t cursor=0;
    while (cursor<text.size()) {
        size_t next=std::string_view::npos;
        for (const auto & token:specials) {
            if (!token.spelling.empty()) {
                auto found=text.find(token.spelling,cursor);
                if (found<next) next=found;
            }
        }
        if (next==std::string_view::npos) { emit(text.substr(cursor),false); break; }
        if (next>cursor) emit(text.substr(cursor,next-cursor),false);
        size_t count=first_character_bytes(static_cast<unsigned char>(text[next]));
        if (count>text.size()-next) throw std::runtime_error("Invalid chat UTF-8 span");
        emit(text.substr(next,count),true);
        cursor=next+count;
    }
}
class LiteralTokenizer {
    const llama_vocab * vocab_;
    std::vector<DedicatedToken> specials_;
    std::array<llama_token,256> bytes_;
public:
    explicit LiteralTokenizer(const llama_vocab * vocab): vocab_(vocab), specials_(dedicated_tokens(vocab)) {
        bytes_.fill(LLAMA_TOKEN_NULL);
        // Ordinary byte pieces preserve even a one-codepoint dedicated spelling.
        for (llama_token id=0; id<llama_vocab_n_tokens(vocab); ++id) {
            auto attr=llama_vocab_get_attr(vocab,id);
            if (!(attr & (LLAMA_TOKEN_ATTR_NORMAL | LLAMA_TOKEN_ATTR_BYTE)) || dedicated(vocab,id)) continue;
            char piece[4];
            int n=llama_token_to_piece(vocab,id,piece,4,0,false);
            if (n==1 && bytes_[static_cast<unsigned char>(piece[0])]==LLAMA_TOKEN_NULL)
                bytes_[static_cast<unsigned char>(piece[0])]=id;
        }
    }
    void append(std::vector<llama_token> & out, const std::string & text) const {
        literal_spans(text,specials_,[&](std::string_view span,bool byte_literal) {
            if (byte_literal) {
                for (unsigned char ch:span) {
                    auto id=bytes_[ch];
                    if (id==LLAMA_TOKEN_NULL) throw std::runtime_error("Chat vocabulary lacks ordinary byte piece");
                    out.push_back(id);
                }
            } else {
                int n=llama_tokenize(vocab_,span.data(),int(span.size()),nullptr,0,false,false);
                if (n>0) throw std::runtime_error("Chat literal token sizing failed");
                std::vector<llama_token> tokens(size_t(-n));
                int actual=llama_tokenize(vocab_,span.data(),int(span.size()),tokens.data(),int(tokens.size()),false,false);
                if (actual<0) throw std::runtime_error("Chat literal tokenization failed");
                for (int i=0;i<actual;++i) {
                    if (dedicated(vocab_,tokens[i])) throw std::runtime_error("Chat literal emitted dedicated token");
                    out.push_back(tokens[i]);
                }
            }
        });
    }
};
// Model-free partition contract, called by --chat-selftest and the contract CTest.
inline void literal_partition_selftest() {
    const std::vector<DedicatedToken> specials={{1,"<abc>"},{2,"abc"},{3,"bc>"},{4,"x"},{5,""},{6,"<abc>"},{7,"\xE7\x8C\xAB"}};
    for (const std::string & text:{std::string(""),std::string("normal text"),std::string("<abc><abc> x abc bc>"),std::string("x\xE7\x8C\xAB<abc>")}) {
        std::string restored;
        literal_spans(text,specials,[&](std::string_view span,bool raw) {
            restored.append(span);
            if (raw) {
                if (span.size()!=first_character_bytes(static_cast<unsigned char>(span[0]))) throw std::runtime_error("Chat split character mismatch");
            } else {
                for (const auto & token:specials)
                    if (!token.spelling.empty() && span.find(token.spelling)!=std::string_view::npos) throw std::runtime_error("Chat unsplit spelling");
            }
        });
        if (restored!=text) throw std::runtime_error("Chat split changed bytes");
    }
}
}
