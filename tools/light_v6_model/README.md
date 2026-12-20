# Light V6 model add-on (offline builder)

This tool reads already downloaded data files. It never loads ONNX, executes
upstream Python, imports upstream modules, downloads files, or uploads assets.
The model is copied without modification; its size and SHA-256 are fixed in the
builder. The short upstream LICENSE statement is also pinned and copied into
NOTICE. Upstream inference code (GPL-3.0) is not included.

Source: `https://huggingface.co/sharky172/manga-light-colorizer`, revision
`2fb022c4ce55632b7671a1df306f63984928e36a`. Supply its `v6_generator.onnx`
and `LICENSE` in one source directory. Do not run scripts from that directory.

## Obtain and check LICENSE

The upstream 495-byte LICENSE is a dual-license summary, not the full legalcode.
Obtain the English plain-text CC BY-NC-SA 4.0 legalcode from the Creative Commons
official page `https://creativecommons.org/licenses/by-nc-sa/4.0/legalcode.en`
(its plain-text link is
`https://creativecommons.org/licenses/by-nc-sa/4.0/legalcode.txt`). Save the actual
plain text, not HTML, as a separate UTF-8 file. Compare the entire text with the
official English legalcode, including Sections 1 through 8 and the disclaimer.
Check that it says Attribution-NonCommercial-ShareAlike 4.0 International.
Do not substitute the deed, a translation, an attribution summary, or the
upstream short statement.

After that comparison, compute SHA-256 with `Get-FileHash -Algorithm SHA256`
and record the source URL, retrieval date, and digest for release review.
Pass that digest in lowercase to `--legalcode-sha256`; the builder checks those
exact bytes before writing anything. It also rejects short summaries, HTML,
and text missing the license identity or section markers. These structural
checks do not replace the full comparison. The reviewed legalcode bytes become
the pack's LICENSE and are hashed in its index for subsequent verification.

```powershell
python tools/light_v6_model/build_light_v6_addon.py --source C:\path\to\downloaded-model --legalcode C:\path\to\legalcode.txt --legalcode-sha256 <reviewed-lowercase-sha256> --output target/light-v6-colorize-addon
python tools/light_v6_model/build_light_v6_addon.py --verify-assets target/light-v6-colorize-addon
python -m unittest discover -s tools/light_v6_model -v
```

Output must be a new or empty directory. It contains exactly four release
assets: `v6_generator.onnx`, `LICENSE`, `NOTICE`, and
`light-v6-colorize-model-index.json`. Local installation uses
`scripts/install-local-light-v6-addon.ps1 -DataDir <explicit-test-profile>`.
Close mImageViewer first; the installer refuses an existing add-on tree.
Publishing is a separate release-owner operation requiring user approval.
