#include "chat-protocol.h"
#include "chat-grammar.h"
#include <iostream>
void require(bool ok) { if (!ok) throw std::runtime_error("Chat contract failed"); }
int main() {
    try {
        chat::literal_partition_selftest();
        require(chat::limit("terms")==96 && chat::limit("answer")==400 && chat::kContext==8192);
        require(chat::fits_budget(8096,"terms") && !chat::fits_budget(8097,"terms"));
        require(chat::fits_budget(7792,"answer") && !chat::fits_budget(7793,"answer"));
        require(chat::render("S","U")=="<|im_start|>system\nS<|im_end|>\n<|im_start|>user\nU<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n");
        chat::Session s;
        s.accept({{{"type","hello"}}, {}});
        s.accept({{{"type","load"},{"model_path","M"},{"device_luid",""},{"cpu_threads",uint64_t(4)}}, {}});
        framing::Frame f{{{"type","complete"},{"seq",uint64_t(1)},{"kind","terms"},{"system","S"},{"user","CHAT_PRIVATE_MARKER"}}, {}};
        s.accept(f);
        bool rejected=false;
        try { s.accept(f); } catch (const std::exception & e) { rejected=true; require(std::string(e.what()).find("CHAT_PRIVATE_MARKER")==std::string::npos); }
        require(rejected);
        f.header["seq"]=uint64_t(2); f.header["kind"]="answer"; s.accept(f);
        require(std::string(chat::kTermsGrammar).find("24")!=std::string::npos);
        require(std::string(chat::kAnswerGrammar).find("300")!=std::string::npos);
        return 0;
    } catch (...) { std::cerr << "Chat contract failed\n"; return 1; }
}
