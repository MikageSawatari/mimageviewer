"""Copies EffeTune's SoundFont Note Player engine and lets it report the notes it finds. No instrument bank needed."""
import subprocess, sys
from pathlib import Path
dsp = Path(r"G:\home\miv-sound\external\effetune\dsp"); here = Path(__file__).parent; gen = here / "gen"
t = (dsp / "plugins/others/sfz/engine.h").read_text(encoding="utf-8")
def r(a, b, n=1):
    global t
    assert t.count(a) == n, (a, t.count(a)); t = t.replace(a, b)
r('#include "../../analyzer/note_spectrogram/spectral_analysis.h"', '#include "plugins/analyzer/note_spectrogram/spectral_analysis.h"')
r('#include "../sfz_note_player/onset_rule.h"', '#include "plugins/others/sfz_note_player/onset_rule.h"')
r('namespace effetune::plugins::others {\nnamespace {', 'extern void probeNote(bool on, unsigned pitch, float level, unsigned long long at);\nnamespace effetune::plugins::others {\nnamespace {')
r("""          if (bank() && bank()->state_ == ET_ASSET_STATE_ACTIVE)
            detect(detection_frames""", """            detect(detection_frames""")
r("        output_note_off_at_[pitch] = 0u;\n        releaseKey(pitch + 21u);", "        ::probeNote(false, pitch, 0.0F, output_note_off_at_[pitch]);\n        output_note_off_at_[pitch] = 0u;")
r("        note_on_at_[pitch] = 0u;\n        noteOn(pitch + 21u, note_on_level_[pitch]);", "        ::probeNote(true, pitch, note_on_level_[pitch], note_on_at_[pitch]);\n        note_on_at_[pitch] = 0u;")
import re; t = re.sub(r"\bprivate\b", "public", t)
(here / "engine_probe.h").write_text(t, encoding="utf-8")
for name in ("harmnet_weights", "timbre_weights", "chord_key_weights", "pedal_trajectory_weights", "pitch_display_weights"):
    subprocess.run([sys.executable, "-B", dsp / "plugins/analyzer/tree_models/embed_models.py", dsp / f"plugins/analyzer/note_spectrogram/{name}.json", gen, "--target", "coff-x64"], check=True)

