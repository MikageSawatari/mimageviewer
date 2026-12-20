#pragma once
// Schema-derived candidate. Regenerate with chat-reference --grammar-header before verification.
namespace chat {
inline constexpr char kTermsGrammar[] = R"GBNF(char ::= [^"\\\x7F\x00-\x1F] | [\\] (["\\bfnrt] | "u" [0-9a-fA-F]{4})
root ::= "[" space item ("," space item){0,5} space "]"
item ::= "\"" char{0,24} "\""
space ::= | " " | "\n"{1,2} [ \t]{0,20}
)GBNF";
inline constexpr char kAnswerGrammar[] = R"GBNF(answer ::= "\"" char{0,300} "\""
answer-kv ::= "\"answer\"" space ":" space answer
boolean ::= "true" | "false"
char ::= [^"\\\x7F\x00-\x1F] | [\\] (["\\bfnrt] | "u" [0-9a-fA-F]{4})
cited ::= "[" space (cited-item ("," space cited-item){0,3})? space "]"
cited-item ::= [1-4]
cited-kv ::= "\"cited\"" space ":" space cited
found-kv ::= "\"found\"" space ":" space boolean
root ::= "{" space found-kv "," space answer-kv "," space cited-kv space "}"
space ::= | " " | "\n"{1,2} [ \t]{0,20}
)GBNF";
}
