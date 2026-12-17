"""Chat calls for LLM-jp-4 through llama-server's /completion with token ids.

Used by docs/local-llm-help-1124-research.md section 11. llama.cpp b12032 has no
Unigram tokenizer for this model (the converted SentencePiece vocab segments
text differently), so the prompt is rendered with the model's own chat template
(Harmony format) and tokenized with its tokenizer.json; only token ids go to
the server. The Harmony text is written out here (check_render() compares it
with the model's chat_template.jinja when jinja2 is installed). Needs tokenizers.
"""
import json
import re
import time
import urllib.request

from tokenizers import Tokenizer

_state = {}


def setup(model_dir):
    _state["tok"] = Tokenizer.from_file(f"{model_dir}/tokenizer.json")
    _state["dir"] = model_dir


HEAD = (
    "<|start|>system<|message|>You are LLM-jp-4, a large language model trained by LLM-jp.\n"
    "Knowledge cutoff: 2025-12\nCurrent date: {date}\n\n"
    "# Valid channels: analysis, commentary, final. Channel must be included for every message.<|end|>"
)


def render(system, user, date="2026-12-17"):
    return (
        HEAD.format(date=date)
        + f"<|start|>developer<|message|># Instructions\n\n{system}\n\n<|end|>"
        + f"<|start|>user<|message|>{user}<|end|><|start|>assistant"
    )


def check_render(model_dir, system="SYS\n2 行目", user="USER"):
    import jinja2  # only for this check

    env = jinja2.Environment(trim_blocks=True, lstrip_blocks=True, extensions=["jinja2.ext.loopcontrols"])

    def _raise(msg):
        raise ValueError(msg)

    env.globals["raise_exception"] = _raise
    env.globals["strftime_now"] = lambda fmt: "2026-12-17"
    env.filters["tojson"] = lambda x, **k: json.dumps(x, ensure_ascii=False)
    tmpl = env.from_string(open(f"{model_dir}/chat_template.jinja", encoding="utf-8").read())
    want = tmpl.render(
        messages=[{"role": "system", "content": system}, {"role": "user", "content": user}],
        add_generation_prompt=True,
    )
    return want == render(system, user), want


# The model writes the channel name after a space ("<|channel|> final"), as its tokenizer does.
_FINAL = re.compile(r"<\|channel\|>\s*final<\|message\|>(.*?)(?:<\|end\|>|<\|return\|>|$)", re.S)
_ANALYSIS = re.compile(r"<\|channel\|>\s*analysis<\|message\|>(.*?)(?:<\|end\|>|$)", re.S)


def chat(server, system, user, max_tokens, temperature=0.2, think=None):
    text = render(system, user)
    ids = [1] + _state["tok"].encode(text, add_special_tokens=False).ids  # <|startoftext|> + prompt
    body = {
        "prompt": ids,
        "n_predict": max_tokens,
        "temperature": temperature,
        "top_p": 0.8,
        "seed": 1124,
        "cache_prompt": True,
        "stop": ["<|return|>", "<|call|>"],
        "return_tokens": False,
    }
    req = urllib.request.Request(
        server + "/completion", data=json.dumps(body).encode("utf-8"), headers={"Content-Type": "application/json"}
    )
    t0 = time.perf_counter()
    with urllib.request.urlopen(req, timeout=600) as r:
        data = json.loads(r.read().decode("utf-8"))
    wall = time.perf_counter() - t0
    raw = data.get("content", "")
    m = _FINAL.search(raw)
    content = m.group(1).strip() if m else re.sub(r"<\|[a-z]+\|>", "", raw).strip()
    a = _ANALYSIS.search(raw)
    return {
        "content": content,
        "reasoning": a.group(1).strip() if a else "",
        "raw": raw,
        "finish_reason": "length" if data.get("stop_type") == "limit" else "stop",
        "usage": {"prompt_tokens": len(ids)},
        "timings": data.get("timings"),
        "wall_s": round(wall, 3),
    }
