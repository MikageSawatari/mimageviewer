"""Compare the converted GGUF's tokenization with the original tokenizer.json.

Used by docs/local-llm-help-1124-research.md section 11 (LLM-jp-4 conversion).
Run with the convert venv's python (needs the `tokenizers` package):
  <venv python> check_tokenize.py <tokenizer.json> <llama-tokenize.exe> <model.gguf> <index.json> [N]
Samples are manual sections (the first 400 characters) plus a few fixed strings.
"""
import json
import random
import subprocess
import sys
import tempfile

from tokenizers import Tokenizer


def llama_ids(exe, model, text):
    with tempfile.NamedTemporaryFile("w", encoding="utf-8", suffix=".txt", delete=False) as f:
        f.write(text)
        path = f.name
    out = subprocess.run(
        [exe, "-m", model, "-f", path, "--ids", "--no-bos", "--log-disable"],
        capture_output=True, text=True, encoding="utf-8",
    ).stdout.strip()
    line = [l for l in out.splitlines() if l.startswith("[")][-1]
    return json.loads(line)


def main():
    tok_json, exe, model, index_path = sys.argv[1:5]
    n = int(sys.argv[5]) if len(sys.argv) > 5 else 120
    hf = Tokenizer.from_file(tok_json)
    index = json.load(open(index_path, encoding="utf-8"))
    texts = [s["text"][:400] for p in index for s in p["sections"]]
    random.Random(1124).shuffle(texts)
    samples = [
        "漫画を見開きで読んでいます。右綴じと左綴じを切り替えるには？",
        "Ctrl+Shift+C で左右のワイプ比較。 2 つの  空白と\n改行、ASCII words and 123.",
        "%APPDATA%\\mimageviewer\\cache\\（WebP 形式）",
    ] + texts[:n]
    same = 0
    diffs = []
    total_hf = 0
    total_ll = 0
    for t in samples:
        a = hf.encode(t, add_special_tokens=False).ids
        b = llama_ids(exe, model, t)
        total_hf += len(a)
        total_ll += len(b)
        if a == b:
            same += 1
        else:
            diffs.append((t[:60], len(a), len(b)))
    print(f"identical {same}/{len(samples)}  tokens hf={total_hf} gguf={total_ll}")
    for d in diffs[:10]:
        print("  diff:", d)


if __name__ == "__main__":
    main()
