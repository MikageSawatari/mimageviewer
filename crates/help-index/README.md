# Shared help index

Runtime: `HelpPage`, `HelpSection`, `Bm25Index`, `tokens`, `best_window`.
The default alias weight is 8; heading/title weights are 3/2. Search returns
all positive scores in descending order, with section ID as the tie-breaker.
Callers choose their limit. Build and search belong on a worker thread.

Feature `build` exposes the unchanged manual extractor, alias validation,
Rust generation and JSON export. MCP passes an empty alias map. Only the core
loads `data/aliases-ja.json`.

For evaluation and alias regeneration, use the `export-help-index` binary
(feature `build`) with `MANUAL_DIRECTORY OUTPUT_JSON`. It exports directly
from extraction; do not use `scripts/help-llm-eval/export_index.py` to parse
new generated Rust. That parser predates the aliases field.

The Python-reference score test in `src/tests.rs` contains fixed ranks and scores
(1d3c76560); the hash reference is fixed in 225a78af8. The score test is enabled.
No tests or builds were run by the implementation owner for these corrections.
