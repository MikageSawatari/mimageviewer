"""Convert llm-jp/llm-jp-4-8b-instruct to GGUF with llama.cpp b12032's converter.

Used by docs/local-llm-help-1124-research.md section 11. LLM-jp-4 ships a
Unigram tokenizer.json but no tokenizer.model, which the b12032 converter does
not handle (LlamaHfVocab needs BPE, the GPT-2 path needs a known BPE
pre-tokenizer). This wrapper feeds the Unigram pieces and scores to the
existing SentencePiece ("llama") vocab writer; nothing else is changed.
check_tokenize.py compares the result with the original tokenizer.

  <venv python> convert_llmjp4.py <llama.cpp dir> <model dir> --outfile x.gguf --outtype bf16
"""
import json
import sys
from pathlib import Path

llama_dir = Path(sys.argv.pop(1))
sys.path.insert(0, str(llama_dir))
sys.path.insert(0, str(llama_dir / "gguf-py"))

from conversion import base  # noqa: E402
from conversion.base import SentencePieceTokenTypes as T  # noqa: E402

_orig = base.ModelBase._create_vocab_sentencepiece if hasattr(base.ModelBase, "_create_vocab_sentencepiece") else None


def _unigram_vocab(self):
    tok_path = self.dir_model / "tokenizer.json"
    if (self.dir_model / "tokenizer.model").is_file() or not tok_path.is_file():
        return _orig(self)
    tj = json.loads(tok_path.read_text(encoding="utf-8"))
    model = tj["model"]
    if model["type"] != "Unigram":
        return _orig(self)
    vocab = model["vocab"]
    n = self.hparams.get("vocab_size") or len(vocab)
    tokens = [f"[PAD{i}]".encode("utf-8") for i in range(n)]
    scores = [-10000.0] * n
    types = [T.UNUSED] * n
    unk = model.get("unk_id")
    for i, (piece, score) in enumerate(vocab[:n]):
        tokens[i] = piece.encode("utf-8")
        scores[i] = float(score)
        if i == unk:
            types[i] = T.UNKNOWN
        elif len(piece) == 6 and piece.startswith("<0x") and piece.endswith(">"):
            types[i] = T.BYTE
        else:
            types[i] = T.NORMAL
    for at in tj.get("added_tokens", []):
        i = at["id"]
        if i >= n:
            continue
        tokens[i] = at["content"].encode("utf-8")
        if i != unk:
            types[i] = T.CONTROL if at.get("special") else T.USER_DEFINED
            scores[i] = -1000.0
    return tokens, scores, types


for cls in (base.ModelBase, getattr(base, "TextModel", base.ModelBase)):
    if hasattr(cls, "_create_vocab_sentencepiece"):
        if _orig is None:
            _orig = cls._create_vocab_sentencepiece
        cls._create_vocab_sentencepiece = _unigram_vocab

sys.path.insert(0, str(llama_dir))
sys.argv[0] = str(llama_dir / "convert_hf_to_gguf.py")
import runpy  # noqa: E402

runpy.run_path(str(llama_dir / "convert_hf_to_gguf.py"), run_name="__main__")
