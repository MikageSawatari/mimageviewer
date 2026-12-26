"""Offline subset, correction anchors, links and reproducible-output tests."""
import contextlib
import importlib.util
import io
from pathlib import Path
import re
import shutil
import unittest
import uuid
from unittest.mock import patch
from urllib.parse import urlsplit

SPEC = importlib.util.spec_from_file_location('effetune_docs', Path(__file__).with_name('gen-effetune-docs.py'))
docs = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(docs)


class RewriteEmulator:
    """Only the mod_rewrite directives/flags used in this site's .htaccess.

    Match each per-directory Rule before its Conds, so $N is available there.
    OR groups short-circuit; %N belongs to the last successful condition.
    No filesystem is consulted (including obsolete files left on the server).
    """
    def __init__(self, data):
        self.rules = []
        conditions = []
        for line in data.decode().splitlines():
            fields = line.split()
            if not fields or fields[0] not in {'RewriteCond', 'RewriteRule'}:
                continue
            directive, value, pattern, *flags = fields
            if directive == 'RewriteCond':
                options = flags[0].strip('[]').split(',') if flags else []
                assert set(options) <= {'OR', 'NC'}, options
                negative = pattern.startswith('!')
                conditions.append((value, re.compile(pattern[1:] if negative else pattern,
                                                     re.I if 'NC' in options else 0),
                                   negative, 'OR' in options))
            else:
                assert flags == ['[R=301,L]'], flags
                self.rules.append((re.compile(value), pattern, conditions))
                conditions = []
        assert not conditions

    @staticmethod
    def expand(value, rule_match, condition_match=None):
        def capture(match):
            source = rule_match if match[1] == '$' else condition_match
            group = int(match[2])
            return (source[group] or '') if source and group <= source.re.groups else ''
        return re.sub(r'([$%])([0-9])', capture, value)

    def redirect(self, path, host='mikage.to'):
        for pattern, target, conditions in self.rules:
            rule_match = pattern.search(path)
            if not rule_match:
                continue
            condition_match = None
            allowed, group_ok = True, False
            for value, regex, negative, or_next in conditions:
                if not group_ok:
                    value = value.replace('%{HTTP_HOST}', host)
                    match = regex.search(self.expand(value, rule_match, condition_match))
                    group_ok = (match is None) if negative else (match is not None)
                    if group_ok and not negative:
                        condition_match = match
                if not or_next:
                    if not group_ok:
                        allowed = False
                        break
                    group_ok = False
            if allowed:
                return self.expand(target, rule_match, condition_match)
        return None


@contextlib.contextmanager
def workspace_temporary_directory():
    # Keep fixtures inside the checkout in restricted Windows agent sessions.
    parent = docs.ROOT / '.effetune-docs-tests'
    parent.mkdir(parents=True, exist_ok=True)
    # tempfile's 0o700 mkdir creates an inaccessible Windows sandbox ACL.
    temporary = parent / str(uuid.uuid4())
    temporary.mkdir()
    try:
        yield str(temporary)
    finally:
        if not temporary.resolve().is_relative_to(parent.resolve()) or temporary.is_symlink() or temporary.is_junction():
            raise RuntimeError('Test directory escaped the workspace')
        shutil.rmtree(temporary)
        if not any(parent.iterdir()):
            parent.rmdir()


class ConverterTests(unittest.TestCase):
    def converter(self, page='plugins/eq.md'):
        return docs.Converter(page, {'plugins/eq.md', 'plugins/delay.md'}, {'plugins/eq.md', 'plugins/delay.md', 'README.md'}, {'bus_function.png'})

    def test_empty_legacy_anchor_is_safe_and_preserved(self):
        converter = self.converter()
        self.assertEqual(converter.render('<a id="sfz-note-player"></a>'),
                         '<p><a id="sfz-note-player"></a></p>')
        for invalid in ['<a id="legacy" onclick="run()"></a>',
                        '<a href="https://example.com"></a>',
                        '<a id="legacy">text</a>', '<a id="legacy">']:
            with self.subTest(invalid=invalid), self.assertRaises(docs.ConversionError):
                converter.render(invalid)

    def test_metadata_corrections_require_exact_existing_fields(self):
        metadata = {'title': 'Tools', 'description': 'Audio and MIDI'}
        rule = {'operation': 'replace_metadata', 'field': 'description',
                'anchor': 'Audio and MIDI', 'replacement': 'Audio'}
        self.assertEqual(docs.apply_metadata_overrides(metadata, [rule]),
                         {'title': 'Tools', 'description': 'Audio'})
        self.assertEqual(metadata['description'], 'Audio and MIDI')
        for invalid in [{**rule, 'anchor': 'outdated'}, {**rule, 'field': 'lang'}]:
            with self.subTest(rule=invalid), self.assertRaisesRegex(docs.ConversionError, 'metadata must match once'):
                docs.apply_metadata_overrides(metadata, [invalid])
        with self.assertRaisesRegex(docs.ConversionError, 'metadata must match once'):
            docs.apply_metadata_overrides(metadata, [rule, rule])

    def test_explicit_heading_id_and_visible_label(self):
        self.assertEqual(self.converter().render('## 3Dグラフ {#3d-graphs}'),
                         '<h2 id="3d-graphs">3Dグラフ</h2>')

    def test_front_matter_and_japanese_only(self):
        metadata, body = docs.front_matter('---\ntitle: "音響"\ndescription: "説明"\nlang: ja\n---\n# 本文')
        self.assertEqual(metadata, {'title': '音響', 'description': '説明', 'lang': 'ja'})
        self.assertEqual(body, '# 本文')
        for text in ['---\nlayout: default\n---', '---\nlang: en\n---', '---\nlang: ja\nlang: ja\n---', '---\ntitle: "未終了"']:
            with self.subTest(text=text), self.assertRaises(docs.ConversionError):
                docs.front_matter(text)
        self.assertEqual(docs.front_matter('---\n---\n本文'), ({}, '本文'))

    def test_section_selection_preserves_children_and_rejects_stale_rules(self):
        source = '# Upstream\n\n<div>Web only</div>\n\n## Setup\n\nInstall\n\n## Use\n\n### Chain\n\nDrag\n\n#### Detail\n\nFine control\n\n### Presets\n\nSave\n\n## Browser\n\nWeb only'
        rule = {'title': 'Basic operations', 'sections': ['Chain', 'Presets']}
        selected = docs.select_sections(source, rule)
        self.assertEqual(selected, '# Basic operations\n\n## Chain\n\nDrag\n\n### Detail\n\nFine control\n\n## Presets\n\nSave')
        self.assertEqual(docs.select_sections(source, {}), source)
        for sections in [['Missing'], ['Chain', 'Chain'], ['Use', 'Chain'], []]:
            with self.subTest(sections=sections), self.assertRaises(docs.ConversionError):
                docs.select_sections(source, {'title': 'Basic operations', 'sections': sections})
        with self.assertRaises(docs.ConversionError):
            docs.select_sections(source + '\n\n### Chain\nDuplicate', rule)
        with self.assertRaises(docs.ConversionError):
            docs.select_sections(source, {'sections': ['Chain']})

    def test_inline_escaping_formatting_and_nested_image_link(self):
        value = self.converter().inline('**強調** *斜体* `x < y & z` [![図](../../../../images/bus_function.png)](https://example.com/?a=1&b=2)')
        self.assertIn('<strong>強調</strong> <em>斜体</em>', value)
        self.assertIn('<code>x &lt; y &amp; z</code>', value)
        self.assertIn('<a href="https://example.com/?a=1&amp;b=2"><img src="images/bus_function.png" alt="図"></a>', value)

    def test_link_rewriting_and_unpublished_plain_text(self):
        converter = self.converter('README.md')
        self.assertEqual(converter.inline('[EQ](plugins/eq.md#5band-peq)'), '<a href="eq.html#5band-peq">EQ</a>')
        self.assertEqual(converter.inline('[**概要**](README.md#setup)'), '<strong>概要</strong>')
        self.assertEqual(converter.rewrite('/dsp/?x=1#api'), 'https://effetune.frieve.com/dsp/?x=1#api')
        self.assertEqual(self.converter().rewrite('delay.md#time-alignment'), 'delay.html#time-alignment')
        self.assertEqual(self.converter().rewrite('../plugins/eq.md'), 'eq.html')
        self.assertEqual(self.converter().rewrite('#日本語'), '#日本語')
        for url in ['missing.md', '../../README.md', 'javascript:alert(1)', '//example.com/x']:
            with self.subTest(url=url), self.assertRaises(docs.ConversionError):
                converter.rewrite(url)

    def test_inline_html_comments_image_and_break(self):
        text = '<img src="../../../images/bus_function.png" alt="音 &amp; 図" width="30" height="30" align="bottom"> <!-- retained --> <br />'
        actual = self.converter().inline(text)
        self.assertIn('src="images/bus_function.png"', actual)
        self.assertIn('alt="音 &amp; 図"', actual)
        self.assertIn('align="bottom"', actual)
        self.assertIn('<!-- retained --> <br>', actual)
        for value in ['<iframe src="https://example.com"></iframe>', '<img src="../../../images/bus_function.png" onerror="x">', '<img src="../../../images/missing.png">', '{% include missing.html %}', '~~removed~~', '`unclosed', '**unclosed', '[x](missing.md)']:
            with self.subTest(value=value), self.assertRaises(docs.ConversionError):
                self.converter().inline(value)

    def test_nested_lists_continuation_fence_and_numbering(self):
        source = '# 音 & 響\n\n3. 手順\n   - 子 **項目**\n     - 孫\n   - コード\n     ```text\n     Filter 1: Gain < 3\n     ```\n\n4. 続き\n\n段落  \n改行'
        body = self.converter().render(source)
        self.assertIn('<h1 id="音--響" class="page-title">音 &amp; 響</h1>', body)
        self.assertIn('<ol start="3">', body)
        self.assertEqual(body.count('<ul>'), 2)
        self.assertIn('<pre><code class="language-text">Filter 1: Gain &lt; 3</code></pre>', body)
        self.assertIn('<p>段落<br>\n改行</p>', body)
        self.assertEqual(body.count('<li>'), body.count('</li>'))

    def test_tables_quotes_headings_and_duplicate_ids(self):
        body = self.converter().render('## A\n\n> **注記**\n\n| 項目 | 値 |\n|---|---:|\n| & | `x` |\n\n## A\n\n---')
        self.assertIn('<blockquote><p><strong>注記</strong></p></blockquote>', body)
        self.assertIn('<td style="text-align:right"><code>x</code></td>', body)
        self.assertIn('id="a-1"', body)
        self.assertTrue(body.endswith('<hr>'))
        for source in ['| x |\n| -- |', '| x | y |\n| --- | --- |\n| one |', '```\nunclosed', '~~~\nunknown', '[label]: https://example.com', 'Heading\n===', 'Heading\n---', '1) Step', 'Paragraph\n1) Step']:
            with self.subTest(source=source), self.assertRaises(docs.ConversionError):
                self.converter().render(source)

    def test_liquid_relative_include_cycle_and_unknown(self):
        with workspace_temporary_directory() as temporary:
            folder = Path(temporary)
            (folder / 'README.md').write_text('---\ntitle: "概要"\nlang: ja\n---\n# 概要', encoding='utf-8')
            expanded = docs.expand_liquid('{% include_relative README.md %}', folder, folder)
            self.assertEqual(expanded, '# 概要')
            for value in ['{% include unavailable.html %}', '{% unknown %}', '{{ site.url }}', '{% include_relative ../README.md %}']:
                with self.subTest(value=value), self.assertRaises(docs.ConversionError):
                    docs.expand_liquid(value, folder, folder)
            (folder / 'README.md').write_text('{% include_relative README.md %}', encoding='utf-8')
            with self.assertRaises(docs.ConversionError):
                docs.expand_liquid('{% include_relative README.md %}', folder, folder)

    def test_overrides_exact_anchor_missing_or_duplicate_failure(self):
        converter = self.converter()
        original = converter.render('# 題\n\n## A\n\n旧 **説明**\n\n### 子\n\n子の本文\n\n## B\n\n次')
        rules = [
            {'operation': 'replace_paragraph', 'anchor': '旧 **説明**', 'replacement': '新 `説明`'},
            {'operation': 'remove_section', 'heading_id': 'a', 'keep_heading': True, 'note': '対象外'},
            {'operation': 'insert_note', 'heading_id': 'b', 'note': '追加'},
        ]
        fixed = docs.apply_overrides(original, rules, converter)
        self.assertIn('<h2 id="a">A</h2>\n' + docs.note_box('対象外'), fixed)
        self.assertNotIn('子の本文', fixed)
        self.assertIn('<h2 id="b">B</h2>\n' + docs.note_box('追加'), fixed)
        for body, rule in [(original, {'operation': 'replace_paragraph', 'anchor': '不明', 'replacement': 'x'}), (original + original, rules[0]), (original, {'operation': 'remove_section', 'heading_id': 'missing'}), (original + original, rules[1])]:
            with self.subTest(rule=rule), self.assertRaises(docs.ConversionError):
                docs.apply_overrides(body, [rule], converter)

    def test_override_scope_disambiguates_identical_clauses(self):
        converter = self.converter()
        body = converter.render('## A\n\n古い説明\n\n## B\n\n古い説明')
        rule = {'operation': 'replace_inline', 'scope_heading_id': 'b', 'anchor': '古い説明', 'replacement': '新しい説明'}
        fixed = docs.apply_overrides(body, [rule], converter)
        self.assertIn('<h2 id="a">A</h2>\n<p>古い説明</p>', fixed)
        self.assertIn('<h2 id="b">B</h2>\n<p>新しい説明</p>', fixed)
        with self.assertRaises(docs.ConversionError):
            docs.apply_overrides(fixed, [rule], converter)
        rule['scope_heading_id'] = 'missing'
        with self.assertRaises(docs.ConversionError):
            docs.apply_overrides(body, [rule], converter)

    def test_shared_section_moves_before_plugin_list_with_anchors_intact(self):
        converter = self.converter()
        body = converter.render('## 一覧\n\n一覧\n\n## 効果\n\n設定\n\n## 共通\n\n共有説明\n\n### 子\n\n詳細')
        rule = {'operation': 'move_section_before_heading', 'heading_id': '共通', 'before_heading_id': '一覧'}
        fixed = docs.apply_overrides(body, [rule], converter)
        self.assertLess(fixed.index('id="共通"'), fixed.index('id="一覧"'))
        self.assertLess(fixed.index('id="子"'), fixed.index('id="一覧"'))
        self.assertEqual(fixed.count('共有説明'), 1)
        self.assertIn('id="効果"', fixed)
        for missing in ['heading_id', 'before_heading_id']:
            with self.subTest(missing=missing), self.assertRaises(docs.ConversionError):
                docs.apply_overrides(body, [{**rule, missing: 'missing'}], converter)


class GenerationTests(unittest.TestCase):
    def test_fork_and_upstream_versions_are_verified_separately(self):
        with self.assertRaisesRegex(docs.ConversionError, 'associated with mIV Sound'):
            docs.generate(docs.DEFAULT_SOURCE, 'v0.24.0-miv.0')
        with self.assertRaisesRegex(docs.ConversionError, 'DOCS_VERSION v0.14.0'):
            docs.generate(docs.DEFAULT_SOURCE, 'v0.24.0-miv.3', 'v0.14.0')

    def test_sound_branding_defaults_storage_and_upstream_credit(self):
        output = docs.generate(docs.DEFAULT_SOURCE, 'v0.24.0-miv.3')
        for name, data in output.items():
            if not name.endswith('.html'):
                continue
            page = data.decode()
            with self.subTest(page=name):
                self.assertIn('manual/sound/' + name, page)
                self.assertIn('EffeTune / EffeTune Mixwright (作者: Frieve、MIT License)', page)
                self.assertIn('<a href="https://github.com/MikageSawatari/miv-sound">mIV Sound のソース</a>', page)
                self.assertIn('https://github.com/Frieve-A/effetune/tree/87c8771ab952a8018d7373c8a5c8baa865ddecab/docs/i18n/ja', page)
                self.assertNotIn('mIV Sound Web アプリ', page)
                self.assertNotIn('%APPDATA%', page)
                self.assertNotIn('CUE', page)
                # Attribution and original license are intentionally unbranded.
                content = page.split('<main class="content">')[1].split('</div></div>', 1)[1]
                if name != 'license.html':
                    self.assertNotIn('EffeTune', content)
        visualizer = output['visualizer.html'].decode()
        self.assertIn('環境設定... &gt; 起動', visualizer)
        self.assertIn('前回の表示 (デフォルト)', visualizer)
        self.assertIn('href="visualizer.html#miv-counter"', output['index.html'].decode())
        self.assertIn('mIV Original', visualizer)
        self.assertIn('Lyric Stage', visualizer)
        self.assertIn('0 dB', output['basics-volume.html'].decode())
        self.assertIn('effetune/webview/', output['reverb-ir-reverb.html'].decode())
        self.assertIn('effetune/plugin/sfz-references.json', output['others-sfz-note-player.html'].decode())

    def test_v024_added_effects_and_removed_standalone_pages(self):
        output = docs.generate(docs.DEFAULT_SOURCE, 'v0.24.0-miv.3')
        added = ['modulation-swing', 'modulation-mode-swap', 'modulation-just-intonation',
                 'modulation-pitch-correction', 'spatial-speaker-virtualizer',
                 'saturation-f0-saturation', 'eq-harmonic-eq', 'analyzer-tuning-meter']
        for name in added:
            self.assertIn(name + '.html', output)
            self.assertIn('href="' + name + '.html"', output['index.html'].decode())
        for name in ['room-tuning', 'au', 'vst3', 'platform-comparison', 'reverb-room-tuning-reverb']:
            self.assertNotIn(name + '.html', output)
        for name, data in output.items():
            if name.endswith('.html'):
                self.assertNotIn('Room Tuning Reverb', data.decode(), name)

    def test_v024_speaker_virtualizer_is_stereo_only(self):
        page = docs.generate(docs.DEFAULT_SOURCE, 'v0.24.0-miv.3')['spatial-speaker-virtualizer.html'].decode()
        self.assertIn('ステレオ（2.0）だけに対応', page)
        for absent in ['Surround Angle', 'Rear Angle', 'Height Angle', 'LFE Gain',
                       '9.1.6', 'マルチチャンネルの配置', '出力チャンネル数', 'インターネットに接続']:
            self.assertNotIn(absent, page)
        for retained in ['Speaker Angle', 'Head Size', 'Tone Correction', 'Room Decay', 'SADIE II']:
            self.assertIn(retained, page)

    def test_v024_beats_use_playback_audio(self):
        output = docs.generate(docs.DEFAULT_SOURCE, 'v0.24.0-miv.3')
        for name in ['analyzer-rhythm-analyzer.html', 'modulation-swing.html', 'visualizer.html']:
            page = output[name].decode()
            self.assertIn('再生中の音から検出', page)
            for absent in ['MIDI の曲', 'ファイルの拍に合わせ', 'ホストの拍', 'DAWのテンポ', 'MIDI ファイルの再生時']:
                self.assertNotIn(absent, page)
        self.assertNotIn('SoundFont Player', output['modulation-just-intonation.html'].decode())

    def test_v024_visualizer_3d_original_ruby_and_keyboard(self):
        output = docs.generate(docs.DEFAULT_SOURCE, 'v0.24.0-miv.3')
        page = output['visualizer.html'].decode()
        for retained in ['Spectrum 3D', 'Notes 3D', 'Oscilloscope 3D', 'Stereo 3D',
                         'Chroma Spiral 3D', 'Rhythm Analyzer 3D', 'Tonnetz 3D', 'Tuning Meter',
                         'id="3d-graphs"', 'id="グラフを調整して読む"', 'id="tune-and-read-the-graphs"', 'mIV Original 2D', '曲がった鍵盤', '左上に代表画像と曲名',
                         '右上にスペクトラム', '下に歌詞', '漢字(かんじ)', '漢字[かんじ]', '漢字《かんじ》']:
            self.assertIn(retained, page)
        self.assertNotIn('アクセラレーション', page)
        self.assertIn('3Dを使わないプリセットを選んでください', page)
        basic = output['README.html'].decode()
        for retained in ['プリセット一覧では', '↑', '↓', 'Esc']:
            self.assertIn(retained, basic)

    def test_v024_new_effects_exclude_app_settings_export_and_developer_text(self):
        output = docs.generate(docs.DEFAULT_SOURCE, 'v0.24.0-miv.3')
        for name in ['modulation-swing', 'modulation-mode-swap', 'modulation-pitch-correction',
                     'modulation-just-intonation', 'saturation-f0-saturation', 'eq-harmonic-eq',
                     'analyzer-tuning-meter', 'spatial-speaker-virtualizer']:
            body = output[name + '.html'].decode().split('<main', 1)[1].split('</main>', 1)[0]
            for unwanted in ['3+4', '別のステレオペア', 'マルチチャンネル', 'オーディオ設定', '書き出し', 'ファイル処理', 'AudioWorklet', 'SoundFont Player']:
                self.assertNotIn(unwanted, body, name)
        self.assertIn('ほかの処理レートでは音がそのまま通ります', output['modulation-just-intonation.html'].decode())
        self.assertNotIn('これまでの配置', output['visualizer.html'].decode())
        for unwanted in ['iPhone', 'iPad', 'MacのSafari']:
            self.assertNotIn(unwanted, output['visualizer.html'].decode())
        self.assertIn('id="save-diagnostics"', output['README.html'].decode())
        privacy = (docs.ROOT / 'htdocs/mimageviewer/privacy.html').read_text(encoding='utf-8')
        self.assertIn('「診断情報…」で保存したときだけ', privacy)
        self.assertIn('Diagnostic Information…', privacy)

    def test_v024_headphone_eq_multiple_measurements(self):
        page = docs.generate(docs.DEFAULT_SOURCE, 'v0.24.0-miv.3')['eq-headphone-eq.html'].decode()
        for retained in ['Selected measurements (n)', 'Add URL', 'Add Measurement', 'Remove',
                         '等しい重みで平均', '500 Hz～2 kHz', 'Target needed', '選択を置き換えます']:
            self.assertIn(retained, page)

    def test_headphone_eq_download_scope_and_local_files(self):
        output = docs.generate(docs.DEFAULT_SOURCE, 'v0.24.0-miv.3')
        page = output['eq-headphone-eq.html'].decode()
        for expected in ['Search headphones or paste an AutoEQ link',
                         '初めてフォーカスしたときに機種の一覧を取得',
                         'チェック欄・Add URLで測定を追加',
                         'raw.githubusercontent.com', '他のリポジトリやサイトへのリンクは使えません',
                         '検索語は端末内で照合', '音声、設定、端末内のファイル名や内容も送りません',
                         'IPアドレス', '参照元の情報', 'Load Measurement', 'Load Target',
                         '端末内のファイルだけを読み込む場合は通信しません', 'プリセットに保存', '共有URLにも選択が保存']:
            self.assertIn(expected, page)
        self.assertNotIn('WASM', page)
        self.assertIn('href="eq-headphone-eq.html"', output['eq.html'].decode())
        peq = output['eq-15band-peq.html'].decode()
        for expected in ['Master タブ', 'Preamp', '行がなければ 0dB', '-20dB', '+20dB']:
            self.assertIn(expected, peq)

    def test_new_standalone_features_stay_excluded(self):
        output = docs.generate(docs.DEFAULT_SOURCE, 'v0.24.0-miv.3')
        for name, data in output.items():
            if name.endswith('.html'):
                with self.subTest(page=name):
                    for absent in ['Distortion Correction', 'Live Audio Receive', 'Live Audio Send',
                                   'Network Output', '内蔵ブラウザ', 'Room EQ設定をコピー']:
                        self.assertNotIn(absent, data.decode())
        self.assertNotIn('others-distortion-correction.html', output)
        self.assertNotIn('others-soundfont-player.html', output)
        self.assertIn('others-sfz-note-player.html', output)
        self.assertIn('測定をインポート', output['eq-room-eq.html'].decode())
        self.assertIn('一覧が長いとき', output['README.html'].decode())
        self.assertIn('一覧が長いとき', output['visualizer.html'].decode())

    def test_existing_eq_subsection_fragments_survive_headphone_addition(self):
        output = docs.generate(docs.DEFAULT_SOURCE, 'v0.24.0-miv.3')
        plugins = ['hi-pass-filter', 'lo-pass-filter', 'loudness-equalizer', 'narrow-range',
                   'room-eq', 'tilt-eq', 'tonal-balance-eq', 'tone-control']
        for number, plugin in enumerate(plugins, 10):
            for label in ['パラメータ', 'ビジュアル表示']:
                with self.subTest(plugin=plugin, label=label):
                    self.assertIn(f'id="{label}-{number}"', output[f'eq-{plugin}.html'].decode())
        headphone = output['eq-headphone-eq.html'].decode()
        self.assertIn('id="headphone-eq-パラメータ"', headphone)
        self.assertIn('id="headphone-eq-ビジュアル表示"', headphone)

    def test_snapshot_cannot_be_silently_relabelled_for_new_bundle(self):
        with self.assertRaisesRegex(docs.ConversionError, 'associated with mIV Sound 0.19.0-miv.1'):
            docs.generate(docs.ROOT / 'third_party/effetune-docs/0ffa5c70', 'v0.24.0-miv.3')
        with self.assertRaisesRegex(docs.ConversionError, 'associated with mIV Sound 0.17.0-miv.1, not v0.24.0-miv.3'):
            docs.generate(docs.ROOT / 'third_party/effetune-docs/5ffca1b3', 'v0.24.0-miv.3')
        with self.assertRaisesRegex(docs.ConversionError, 'associated with mIV Sound 0.15.0-miv.7, not v0.24.0-miv.3'):
            docs.generate(docs.ROOT / 'third_party/effetune-docs/c506bbab', 'v0.24.0-miv.3')
        with self.assertRaisesRegex(docs.ConversionError, 'associated with mIV Sound unspecified, not v0.24.0-miv.3'):
            docs.generate(docs.ROOT / 'third_party/effetune-docs/03bffda3', 'v0.24.0-miv.3')
        with self.assertRaisesRegex(docs.ConversionError, 'associated with mIV Sound unspecified, not v0.24.0-miv.3'):
            docs.generate(docs.ROOT / 'third_party/effetune-docs/6791afdf', 'v0.24.0-miv.3')
        with self.assertRaisesRegex(docs.ConversionError, 'associated with mIV Sound unspecified, not v0.24.0-miv.3'):
            docs.generate(docs.ROOT / 'third_party/effetune-docs/01c96f00', 'v0.24.0-miv.3')

    def test_snapshot_matches_output_and_preserves_license_images(self):
        output = docs.generate(docs.DEFAULT_SOURCE, 'v0.24.0-miv.3')
        self.assertEqual(len(output), 147)  # 21 category/guide/index/license + 122 plugin pages + 4 images
        for name, data in output.items():
            with self.subTest(name=name):
                self.assertEqual((docs.MANUAL / 'sound' / name).read_bytes(), data)
                if name.endswith('.html'):
                    text = data.decode()
                    self.assertNotIn('sidebar-section', text)
                    self.assertIn('href="../style.css"', text)
                    self.assertIn('href="license.html"', text)
                    self.assertIn('87c8771ab952a8018d7373c8a5c8baa865ddecab', text)
                    self.assertNotIn('{%', text)
                    self.assertNotIn('<p></p>', text)
                    self.assertNotIn('<li></li>', text)
        license_text = (docs.DEFAULT_SOURCE / 'LICENSE').read_text(encoding='utf-8')
        self.assertIn(docs.html.escape(license_text), output['license.html'].decode())
        for path in (docs.DEFAULT_SOURCE / 'images').iterdir():
            self.assertEqual(output['images/' + path.name], path.read_bytes())

    def test_snapshot_split_navigation_index_and_override_survival(self):
        output = {name: data.decode() for name, data in docs.generate(docs.DEFAULT_SOURCE, 'v0.24.0-miv.3').items() if name.endswith('.html')}
        eq = output['eq.html'].split('<main class="content">')[1]
        self.assertIn('id="スペクトラムオーバーレイ"', eq)
        self.assertIn('href="eq-15band-geq.html"', eq)
        self.assertNotIn('id="15band-geq"', eq)
        self.assertNotIn('id="room-eq"', eq)
        geq = output['eq-15band-geq.html']
        self.assertIn('<h1 id="15band-geq" class="page-title">15Band GEQ</h1>', geq)
        self.assertIn('href="eq-15band-geq.html" class="sub active" aria-current="page"', geq)
        self.assertIn('href="eq-15band-peq.html" class="sub"', geq)
        self.assertNotIn('href="lofi-bit-crusher.html" class="sub"', geq)
        self.assertIn('rel="next" href="eq-15band-peq.html"', geq)
        self.assertNotIn('rel="prev"', geq)
        self.assertIn('rel="prev" href="eq-tonal-balance-eq.html"', output['eq-tone-control.html'])
        self.assertNotIn('rel="next"', output['eq-tone-control.html'])
        self.assertIn('<a href="index.html">mIV Sound 説明書</a><span class="sep">›</span><a href="eq.html">イコライザープラグイン - パラメトリック・グラフィック・リニアフェーズEQとルーム補正</a><span class="sep">›</span><span aria-current="page">15Band GEQ</span>', geq)
        self.assertIn('href="eq-15band-geq.html"', output['index.html'])
        self.assertIn('href="control-section.html"', output['control.html'])
        self.assertNotIn('rel="next"', output['control-section.html'])
        self.assertNotIn('rel="prev"', output['control-section.html'])
        self.assertIn('mImageViewer の mIV Sound 画面には、マイクを使う周波数応答の測定機能はありません', output['eq-room-eq.html'])
        self.assertIn('4チャンネル以上の出力が必要', output['basics-channel-divider.html'])
        self.assertNotIn('id="使用方法', output['basics-channel-divider.html'])
        self.assertIn('mImageViewer の音響調整はステレオ', output['basics-volume.html'])
        self.assertIn('mImageViewer の音響調整は左右2チャンネル', output['spatial-ms-matrix.html'])
        self.assertIn('mImageViewer のデータフォルダ', output['reverb-ir-reverb.html'])
        self.assertIn('bus-function.html', output)
        self.assertIn('visualizer.html', output)

    def test_readme_basic_operations_keep_vst_features_and_exclude_other_platforms(self):
        output = {name: data.decode() for name, data in docs.generate(docs.DEFAULT_SOURCE, 'v0.24.0-miv.3').items() if name.endswith('.html')}
        body = output['README.html'].split('<main class="content">')[1].split('</main>')[0]
        for heading in ['Visualizer', 'エフェクトチェーンの作成', 'プリセットの使用', 'エフェクトの共通操作', '保存データのバックアップと復元', 'セクション機能の使用方法', 'ABパイプライン機能の使用', 'エフェクト選択とキーボードショートカット', 'よく使われるエフェクトの組み合わせ']:
            self.assertIn(heading, body)
        for retained in ['上から下へ順番に処理', 'ON/OFF状態やルーティングは変わりません', 'A → B', 'B → A', 'Ctrl + Z', 'Shift+', '256 MB', '既定のブラウザ', 'mIV Sound 固有のキー操作', 'href="bus-function.html"', 'href="control.html"', 'href="visualizer.html"']:
            self.assertIn(retained, body)
        for excluded in ['Webアプリを開く', 'PWA', 'セットアップガイド', 'Music Library', 'モバイル', 'macOS', 'ブラインドテスト', 'プレイヤー使用時', 'オーディオファイルの処理', '周波数特性測定と補正', '推奨サンプルレート']:
            self.assertNotIn(excluded, body)
        for tag in ['ul', 'ol', 'li']:
            self.assertEqual(body.count('<' + tag + '>') + body.count('<' + tag + ' '), body.count('</' + tag + '>'))
        self.assertNotIn('<ul>\n</ul>', body)
        self.assertNotIn('???', body)
        self.assertIn('ファイルの上限は256 MBです', body)
        self.assertIn('バックアップを共有する前に、選択内容を確認してください', body)
        self.assertNotIn('デバイス設定', body)
        self.assertNotIn('URLルール', body)
        for supported in ['ドラッグ＆ドロップすると読み込めます', 'ファイルとして書き出すことはできません', 'パイプラインプリセット</strong> の <strong>保存', '設定 &gt; バックアップ / 復元', '共有</strong> ボタン', '現在選択しているチェーン', 'URL がクリップボードへコピーされます', '初回はAのみ', '保存されたA/B両方の内容', 'どちらを選択していたかが復元されます']:
            self.assertIn(supported, body)
        self.assertNotIn('ファイルの読み込み、書き出し、共有', body)
        self.assertNotIn('起動時はパイプラインAのみが読み込まれ', body)
        self.assertIn('復元された選択状態に応じて「A」または「B」を表示します', body)
        self.assertNotIn('デフォルトで「A」を表示', body)
        self.assertIn('href="README.html">基本操作', output['index.html'])
        self.assertIn('href="README.html"', output['eq-15band-geq.html'])
        self.assertIn('href="controller-mapping.html"', body)

    def test_new_effects_and_expanded_visualizer_keep_bundled_operations(self):
        output = {name: data.decode() for name, data in docs.generate(docs.DEFAULT_SOURCE, 'v0.24.0-miv.3').items() if name.endswith('.html')}
        for page in ['analyzer-analog-meter.html', 'analyzer-rhythm-analyzer.html', 'eq-tonal-balance-eq.html', 'others-sfz-note-player.html', 'resonator-adaptive-prediction.html']:
            self.assertIn(page, output)
            self.assertIn('href="' + page + '"', output['index.html'])
        analog = output['analyzer-analog-meter.html']
        self.assertIn('True Peak', analog)
        self.assertIn('左右2チャンネル', analog)
        self.assertNotIn('非表示時は表示専用DSPをスキップ', analog)
        rhythm = output['analyzer-rhythm-analyzer.html']
        self.assertIn('Metronome Click', rhythm)
        self.assertIn('リモート配信にも加わります', rhythm)
        self.assertNotIn('処理したファイルにクリック音', rhythm)
        tonal = output['eq-tonal-balance-eq.html']
        self.assertIn('<strong>Reset</strong> は蓄積した測定を消去します。<strong>Target Adjust</strong> は変わりません。', tonal)
        # The VST adapter disables the standalone silence power policy.
        # Scan all published pages so another effect cannot inherit that guidance.
        for name, text in output.items():
            with self.subTest(power_policy_page=name):
                self.assertNotIn('省電力', text)
                self.assertNotIn('非表示時は表示専用DSPをスキップ', text)
        body = output['visualizer.html'].split('<main class="content">')[1].split('</main>')[0]
        for retained in ['共通の11種類', 'このほかの12種類', 'mIV Original', 'Lyric Stage', 'Fretboard', 'Guitar', 'Analog Meter', 'Rhythm Analyzer', 'Phase Map', 'リンクを読み込む', 'Ctrl+V', 'Ctrl+D', 'Ctrl+クリック', '最前面へ', 'グラフスケール', 'Trail Feedback', 'Edge Fade', 'Cinema Strip', 'Meter Bridge']:
            self.assertIn(retained, body)
        for excluded in ['クリーンフィード', 'Macでは', 'WebAssembly 音声処理を使用する', 'ハードウェア アクセラレーションを使用', 'v0.12.0']:
            self.assertNotIn(excluded, body)
        self.assertIn('87c8771ab952a8018d7373c8a5c8baa865ddecab', body)
        for information in ['代表画像をこの表示へ自動で渡します', '長辺1024ピクセル', '最初の一枚', '曲が終わっても情報を残し', '前回の表示 (デフォルト)']:
            self.assertIn(information, body)
        self.assertNotIn('この表示には渡されません', body)
        sfz = output['others-sfz-note-player.html']
        for usable in ['SoundFont Library', 'フォルダーを取り込む', 'ファイルを取り込む', '元の音源ファイルやフォルダーを保管', '音源への参照だけ', '256 MiB', 'Sample Shift', 'ARIA', 'sfz-references.json', '元のファイルは削除しません']:
            self.assertIn(usable, sfz)
        for other_product in ['Electron 版', 'Web 版', 'Import Folder']:
            self.assertNotIn(other_product, sfz)
        prediction = output['resonator-adaptive-prediction.html']
        self.assertIn('Learn', prediction)
        self.assertIn('Freeze', prediction)
        controller = output['controller-mapping.html'].split('<main class="content">')[1]
        self.assertIn('mImageViewer の再生やファイル移動は操作しません', controller)
        self.assertIn('MIDI CC', controller)
        self.assertIn('タイマー', controller)
        self.assertIn('次/前のプリセット', controller)
        self.assertNotIn('Safari', controller)

    def test_bundled_tour_and_visualizer_exclude_standalone_services(self):
        output = docs.generate(docs.DEFAULT_SOURCE, 'v0.24.0-miv.3')
        readme = output['README.html'].decode().split('<main class="content">')[1].split('</main>')[0]
        self.assertIn('設定メニューの <strong>画面の案内を見る</strong>', readme)
        self.assertIn('音楽や動画は mImageViewer で再生してください', readme)
        visualizer = output['visualizer.html'].decode().split('<main class="content">')[1].split('</main>')[0]
        for retained in ['Lyrics</strong> を追加すると', '同名 <code>.lrc</code>', '一時停止やシーク、速度変更', '歌詞の行をクリックしても再生位置は移動しません', 'リモート配信中は歌詞を表示しません', 'Lyric Stage', 'Edge Fade', 'Custom']:
            self.assertIn(retained, visualizer)
        for absent in ['再生中の歌詞は渡されません', '内蔵プレーヤーで再生している曲の歌詞', 'Clean Feed']:
            self.assertNotIn(absent, visualizer)
        for name, data in output.items():
            if name.endswith('.html'):
                with self.subTest(page=name):
                    # The VST shim always selects the desktop layout (no mobile band editor).
                    for absent in ['AIアシスタントから操作する', 'MCPをセットアップ', 'リモートコントロール...', 'ヘルプ</strong> メニュー', 'モバイルでは']:
                        self.assertNotIn(absent, data.decode())
        self.assertIn('Instrument (3)', output['analyzer-note-spectrogram.html'].decode())
        self.assertIn('Needle Response', output['analyzer-analog-meter.html'].decode())

    def test_counter_video_hdr_and_new_standalone_pages_match_vst_host(self):
        output = docs.generate(docs.DEFAULT_SOURCE, 'v0.24.0-miv.3')
        visualizer = output['visualizer.html'].decode()
        for expected in ['Video</strong> は追加メニューにありません', 'Visualizer HDR', 'Color Adjust', 'Color Map', 'Mid', 'Treble', 'Beat', 'Width']:
            self.assertIn(expected, visualizer)
        for absent in ['内蔵プレーヤーの現在の再生位置', 'その行へ再生位置が移動', 'クリーンフィード', '外部入力用の経過時間', '処理サンプル', 'project time', 'アートワーク、動画、曲情報と並べて表示できます']:
            self.assertNotIn(absent, visualizer)
        for expected in ['id="miv-counter"', 'Counter Gallery', 'このほかの12種類', 'mImageViewer が送る再生位置', '歌詞と同じ時刻', '歌詞のない曲でも使えます', '一時停止中は止まり', 'シーク・再生速度の変更・曲の切り替え・繰り返し再生に追従', '再生位置を受け取れないときは0', 'クリックしても表示時刻はリセットされず、再生位置も変わりません', 'プレイリスト番号は00', '小数桁数', 'フレームレート', '7セグメント', 'クロスフェード', '最小桁数', '全点灯', '数字の窓', 'ニキシー管']:
            self.assertIn(expected, visualizer)
        add_items = re.search(r'<li><p><strong>Oscilloscope</strong>.*?</p>', visualizer)[0]
        self.assertIn('<strong>Counter</strong>', add_items)
        self.assertNotIn('<strong>Video</strong>', add_items)
        sfz = output['others-sfz-note-player.html'].decode()
        for expected in ['Classic (Low Latency)', 'Event', '約 200 ms', '約 230 ms', '110 ms 長い', '140 ms 長い', 'sfz-references.json', 'コピーしません', '元のファイルは削除しません']:
            self.assertIn(expected, sfz)
        for excluded in ['measurement.html', 'music-player.html', 'openhome.html']:
            self.assertNotIn(excluded, output)
        for category, heading in [('analyzer.html', 'これらのツールの楽しい使い方'), ('basics.html', 'スペクトラムオーバーレイ'), ('eq.html', 'スペクトラムオーバーレイ'), ('saturation.html', 'スペクトラムオーバーレイ')]:
            body = output[category].decode().split('<main class="content">')[1]
            self.assertLess(body.index('id="' + heading + '"'), body.index('id="プラグイン一覧"'))

    def test_bundled_prediction_and_rhythm_exclude_standalone_requirements(self):
        output = {name: data.decode() for name, data in docs.generate(docs.DEFAULT_SOURCE, 'v0.24.0-miv.3').items() if name.endswith('.html')}
        prediction = output['resonator-adaptive-prediction.html']
        self.assertIn('音響調整の音声処理を使います', prediction)
        self.assertIn('追加の音声設定は不要', prediction)
        for name, text in output.items():
            with self.subTest(page=name):
                self.assertNotIn('WebAssembly 音声処理を使用する', text)
        rhythm = output['analyzer-rhythm-analyzer.html']
        self.assertIn('自動再解析は独立版のプレーヤー向け', rhythm)
        self.assertIn('mImageViewer の同梱版では、曲を切り替えて解析をやり直したいときに <strong>Reset</strong> ボタンを押してください', rhythm)
        self.assertNotIn('曲の頭から解析が自動でやり直されます', rhythm)
        self.assertNotIn('ほかのアプリで曲を切り替えたときなどに使います', rhythm)

    def test_v017_mastering_keeps_playback_presets_without_offline_export(self):
        output = docs.generate(docs.DEFAULT_SOURCE, 'v0.24.0-miv.3')
        guide = output['mastering-presets.html'].decode().split('<main class="content">')[1]
        for expected in ['System Presets &gt; Mastering', 'J-Pop Dense', '再生音で調整する',
                         'mImageViewer での再生中', 'Tonal Balance EQ', 'Brickwall Limiter',
                         '特定のラウドネスやトゥルーピークの値を保証するものではありません']:
            self.assertIn(expected, guide)
        self.assertEqual(guide.count('<td style="text-align:left">'), 20)  # ten stereo presets
        self.assertEqual(guide.count('<li><p>'), 3)
        for absent in ['オフラインファイル出力', 'ファイル処理', '書き出', 'WAVまたはFLAC']:
            self.assertNotIn(absent, guide)
        self.assertNotIn('処理済みファイルの書き出しは', output['README.html'].decode())
        self.assertIn('href="mastering-presets.html"', output['README.html'].decode())
        self.assertIn('href="mastering-presets.html"', output['index.html'].decode())

    def test_v017_visualizer_excludes_standalone_transports_network_and_file_midi(self):
        output = docs.generate(docs.DEFAULT_SOURCE, 'v0.24.0-miv.3')
        visualizer = output['visualizer.html'].decode()
        add_items = re.search(r'<li><p><strong>Oscilloscope</strong>.*?</p>', visualizer)[0]
        for excluded in ['Video', 'Playback Control', 'Seek Bar', '曲情報']:
            self.assertNotIn('<strong>' + excluded + '</strong>', add_items)
        for retained in ['Lyrics', 'Counter', 'Drums', 'Key', 'Chord', 'MIDI', 'MIDI Event List']:
            self.assertIn('<strong>' + retained + '</strong>', add_items)
        for retained in ['Groove Lounge', 'Listening Room', 'MIDI Monitor', 'mIV Sound では演奏情報は表示されません',
                         'mImageViewer で再生中の曲の情報と再生位置を表示し、21:9では歌詞も表示します',
                         '演奏情報は表示されません', '音声解析を使います', 'Track Information（曲情報）',
                         'id="miv-counter"', 'id="miv-lyrics"', '数字の窓', '単語のハイライト', '円周を回る点']:
            self.assertIn(retained, visualizer)
        for absent in ['standalone-playback-controls', 'レイアウトにプレーヤーのボタンを配置',
                       '再生位置バーを配置', 'プレーヤーが一時停止中や停止中でも',
                       'AirPlay', 'ネットワークの曲', 'ネットワーク音楽のガイド',
                       '.wrd', 'MusicXML', 'ファイル内の音符や拍の情報', 'MIDIの鍵盤のチャンネル表示',
                       '再生中のMIDIファイルに含まれるすべてのイベント', 'ホスト', 'イベントを渡しません']:
            self.assertNotIn(absent, visualizer)
        for data in output.values():
            for absent in [b'--settings-name', b'Mixwright Instrument', b'AirPlay', b'Subsonic', b'DLNA']:
                self.assertNotIn(absent, data)
        for expected in ['Chords &amp; Key', 'コードレーン']:
            self.assertIn(expected, output['analyzer-note-spectrogram.html'].decode())
        self.assertIn('Drums', output['analyzer-rhythm-analyzer.html'].decode())

    def test_analyzer_limitations_keep_the_published_fragment_owner(self):
        output = docs.generate(docs.DEFAULT_SOURCE, 'v0.24.0-miv.3')
        rhythm = output['analyzer-rhythm-analyzer.html'].decode()
        heading, end = docs.section_span(rhythm, '制限事項')
        self.assertEqual(heading[0], '<h2 id="制限事項">制限事項</h2>')
        limitations = rhythm[heading.end():end]
        self.assertIn('テンポと拍の追跡が不確かになります', limitations)
        self.assertIn('対応サンプルレート', limitations)
        self.assertNotIn('検出するコードは', limitations)
        self.assertNotIn('id="制限事項-1"', rhythm)
        notes = output['analyzer-note-spectrogram.html'].decode()
        heading, end = docs.section_span(notes, 'note-spectrogram-limitations')
        self.assertEqual(heading[0], '<h2 id="note-spectrogram-limitations">制限事項</h2>')
        self.assertIn('検出するコードは', notes[heading.end():end])
        self.assertNotIn('id="制限事項"', notes)

    def test_v017_soundfont_rename_preserves_url_and_excludes_midi_player(self):
        output = docs.generate(docs.DEFAULT_SOURCE, 'v0.24.0-miv.3')
        sfz = output['others-sfz-note-player.html'].decode()
        self.assertIn('<h1 id="sfz-note-player" class="page-title">SoundFont Note Player</h1>', sfz)
        self.assertEqual(sfz.count('id="sfz-note-player"'), 1)
        for expected in ['.sf2', '.sf3', 'SoundFont Library', 'Preset', 'Instrument Details',
                         'SoundFont の容量上限', 'サンプルキャッシュ', 'sfz-references.json']:
            self.assertIn(expected, sfz)
        self.assertNotIn('フォルダーを取り込み直してください', sfz)
        self.assertNotIn('代表的なサンプルを選んで自動的に読み込み', sfz)
        self.assertIn('専用のオーディオツールとジェネレーター', output['others.html'].decode())
        self.assertNotIn('others-soundfont-player.html', output)
        self.assertNotIn('others-soundfont-note-player.html', output)
        for name, data in output.items():
            if name.endswith('.html'):
                with self.subTest(page=name):
                    self.assertNotIn('SoundFont Player', data.decode())
                    self.assertNotIn('soundfont-player', data.decode())

    def test_index_is_self_canonical_contents_without_redirect(self):
        text = docs.generate(docs.DEFAULT_SOURCE, 'v0.24.0-miv.3')['index.html'].decode()
        self.assertNotIn('noindex', text)
        self.assertNotIn('refresh', text)
        self.assertIn('<link rel="canonical" href="https://mikage.to/mimageviewer/manual/sound/index.html">', text)
        self.assertIn('href="eq-15band-peq.html"', text)
        self.assertNotIn('v0.24.0-miv.3', text)
        self.assertNotIn(' の説明です。', text)

    def test_version_changes_validation_target_only_and_never_output_or_redirects(self):
        first_version, second_version = 'v0.24.0-miv.3', 'v1.2.3-beta.1'
        first = docs.generate(docs.DEFAULT_SOURCE, first_version)
        with workspace_temporary_directory() as temporary:
            snapshot = Path(temporary) / 'snapshot'
            shutil.copytree(docs.DEFAULT_SOURCE, snapshot)
            with self.assertRaisesRegex(docs.ConversionError, 'associated with mIV Sound'):
                docs.generate(snapshot, second_version)
            provenance = snapshot / 'SOURCE.md'
            text = provenance.read_text(encoding='utf-8')
            text, count = re.subn(r'^- mIV Sound: .+$', '- mIV Sound: ' + second_version[1:], text, flags=re.M)
            self.assertEqual(count, 1)
            provenance.write_text(text, encoding='utf-8')
            with self.assertRaisesRegex(docs.ConversionError, 'associated with mIV Sound'):
                docs.generate(snapshot, first_version)
            second = docs.generate(snapshot, second_version)
        self.assertEqual(set(first), set(second))
        self.assertEqual(docs.redirect_block(first), docs.redirect_block(second))
        for name, data in first.items():
            with self.subTest(name=name):
                if name.endswith('.html'):
                    before, after = data.decode(), second[name].decode()
                    self.assertEqual(re.findall(r'<link rel="canonical" href="([^"]+)"', before),
                                     re.findall(r'<link rel="canonical" href="([^"]+)"', after))
                    self.assertEqual(set(re.findall(r'href="([^"]+)"', before)),
                                     set(re.findall(r'href="([^"]+)"', after)))
                self.assertNotIn(first_version.encode(), data)
                self.assertNotIn(second_version.encode(), second[name])
                self.assertEqual(data, second[name])

    def test_parent_links_resolve_at_fixed_depth_and_missing_links_fail(self):
        output = docs.generate(docs.DEFAULT_SOURCE, 'v0.24.0-miv.3')
        for name, data in output.items():
            if not name.endswith('.html'):
                continue
            text = data.decode()
            for target in ['../effetune.html', '../index.html', '../style.css', '../../index.html']:
                with self.subTest(name=name, target=target):
                    self.assertIn('href="' + target + '"', text)
                    self.assertTrue((docs.MANUAL / 'sound' / target).resolve().is_file())
        original = docs.chrome
        def broken(*args, **kwargs):
            return original(*args, **kwargs).replace('../effetune.html', '../missing.html')
        with patch.object(docs, 'chrome', side_effect=broken), self.assertRaisesRegex(docs.ConversionError, 'Broken generated link'):
            docs.generate(docs.DEFAULT_SOURCE, 'v0.24.0-miv.3')

    def test_check_exit_status_and_version_fallback_without_writes(self):
        with workspace_temporary_directory() as temporary:
            root = Path(temporary)
            (root / '.htaccess').write_bytes(b'<IfModule mod_rewrite.c>\n  RewriteEngine On\n</IfModule>\n')
            with patch.object(docs, 'ROOT', root), patch.object(docs, 'MANUAL', root / 'manual'), patch.object(docs, 'generate', return_value={'index.html': b'current'}), contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                def run(*args):
                    with patch('sys.argv', ['gen-effetune-docs.py', *args]):
                        return docs.main()
                self.assertEqual(run('--version', 'v0.12.0', '--check'), 1)
                self.assertFalse((root / 'manual').exists())
                self.assertEqual(run('--version', 'v0.12.0'), 0)
                output = root / 'manual/sound/index.html'
                self.assertEqual(run('--version', 'v0.12.0', '--check'), 0)
                self.assertEqual(output.read_bytes(), b'current')
                output.unlink()
                self.assertEqual(run('--version', 'v0.12.0', '--check'), 1)
                self.assertFalse(output.exists())
                self.assertEqual(run('--version', 'v0.12.0'), 0)
                output.write_bytes(b'stale')
                self.assertEqual(run('--version', 'v0.12.0', '--check'), 1)
                self.assertEqual(output.read_bytes(), b'stale')
                self.assertEqual(run('--version', 'v0.12.0'), 0)
                extra = output.with_name('obsolete.html')
                extra.write_bytes(b'extra')
                before = {p.relative_to(root): p.read_bytes() for p in root.rglob('*') if p.is_file()}
                self.assertEqual(run('--version', 'v0.12.0', '--check'), 1)
                self.assertEqual(run('--version', 'v0.12.0'), 1)
                self.assertEqual({p.relative_to(root): p.read_bytes() for p in root.rglob('*') if p.is_file()}, before)
                extra.unlink()
                vendor = root / 'config'
                vendor.mkdir(parents=True)
                (vendor / 'miv-sound.rs').write_text('pub const VERSION: &str = "0.24.0-miv.3";\npub const DOCS_VERSION: &str = "v0.24.0";\n', encoding='utf-8')
                self.assertEqual(run('--version', 'v0.12.0'), 0)
                self.assertEqual(output.read_bytes(), b'current')
                self.assertEqual(run('--check'), 0)
                self.assertEqual(docs.generate.call_args.args[1:], ('v0.24.0-miv.3', 'v0.24.0'))

    def test_check_rejects_legacy_tree_without_removing_it(self):
        with workspace_temporary_directory() as temporary:
            root = Path(temporary)
            (root / '.htaccess').write_bytes(b'<IfModule mod_rewrite.c>\n</IfModule>\n')
            with patch.object(docs, 'ROOT', root), patch.object(docs, 'MANUAL', root / 'manual'), patch.object(docs, 'generate', return_value={'index.html': b'current'}), contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                def run(*args):
                    with patch('sys.argv', ['gen-effetune-docs.py', '--version', 'v0.24.0-miv.3', *args]):
                        return docs.main()
                self.assertEqual(run(), 0)
                legacy = root / 'manual/effetune'
                legacy.mkdir()
                (legacy / 'preserve.html').write_bytes(b'legacy')
                before = {p.relative_to(root): p.read_bytes() for p in root.rglob('*') if p.is_file()}
                self.assertEqual(run('--check'), 1)
                self.assertEqual({p.relative_to(root): p.read_bytes() for p in root.rglob('*') if p.is_file()}, before)
                self.assertEqual(run(), 0)  # Warn, but never delete legacy output.
                self.assertEqual((legacy / 'preserve.html').read_bytes(), b'legacy')
                (legacy / 'preserve.html').unlink()
                legacy.rmdir()
                self.assertEqual(run('--check'), 0)
                htaccess = root / '.htaccess'
                original = htaccess.read_bytes()
                self.assertIn(b'/sound/%1 [R=301,L]', original)
                htaccess.write_bytes(original.replace(b'/sound/%1', b'/sound/stale/%1'))
                self.assertEqual(run('--check'), 1)
                self.assertNotEqual(htaccess.read_bytes(), original)
                self.assertEqual(run(), 0)
                self.assertEqual(htaccess.read_bytes(), original)
                self.assertEqual(run('--check'), 0)

    def test_check_rejects_empty_and_non_semver_version_directories_without_writes(self):
        with workspace_temporary_directory() as temporary:
            root = Path(temporary)
            htaccess = root / '.htaccess'
            htaccess.write_bytes(b'<IfModule mod_rewrite.c>\n</IfModule>\n')
            with patch.object(docs, 'ROOT', root), patch.object(docs, 'MANUAL', root / 'manual'), patch.object(docs, 'generate', return_value={'index.html': b'current'}), contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                def run(*args):
                    with patch('sys.argv', ['gen-effetune-docs.py', '--version', 'v0.24.0-miv.3', *args]):
                        return docs.main()
                self.assertEqual(run(), 0)
                base = root / 'manual/sound'
                (base / 'notes').mkdir()
                self.assertEqual(run('--check'), 0)
                before = htaccess.read_bytes()
                for name in ['v0.24.0-miv.3', 'v0.13.0', 'v0.12.0', 'v0.15.0-beta.1', 'v-archive']:
                    old = base / name
                    old.mkdir()
                    self.assertEqual(run('--check'), 1)
                    self.assertTrue(old.is_dir())
                    self.assertEqual(htaccess.read_bytes(), before)
                    (old / 'preserve.html').write_bytes(b'old')
                    all_before = {p.relative_to(root): p.read_bytes() for p in root.rglob('*') if p.is_file()}
                    self.assertEqual(run('--check'), 1)
                    self.assertEqual({p.relative_to(root): p.read_bytes() for p in root.rglob('*') if p.is_file()}, all_before)
                    self.assertEqual(run(), 0)  # Version trees aren't arbitrary extras.
                    self.assertEqual((old / 'preserve.html').read_bytes(), b'old')
                    (old / 'preserve.html').unlink()
                    old.rmdir()
                self.assertEqual(run('--check'), 0)


class RedirectTests(unittest.TestCase):
    HTACCESS = b'<IfModule mod_rewrite.c>\n  RewriteEngine On\n  RewriteCond %{HTTP_HOST} ^www\\.mikage\\.to$ [NC]\n  RewriteRule ^(.*)$ https://mikage.to/mimageviewer/$1 [R=301,L]\n</IfModule>\n# Other configuration\n'

    def test_redirects_cover_all_legacy_files_and_entries_without_loops(self):
        output = docs.generate(docs.DEFAULT_SOURCE, 'v0.24.0-miv.3')
        configurations = [docs.updated_htaccess(self.HTACCESS, output),
                          (docs.MANUAL.parent / '.htaccess').read_bytes()]
        current = 'https://mikage.to/mimageviewer/manual/sound/'
        cases = {}
        self.assertEqual(len(output), 147)
        for base in ['manual/effetune/', 'manual/sound/']:
            for version in ['v0.19.0-miv.1', 'v0.24.0-miv.3', 'v0.15.0-miv.6', 'v0.15.0', 'v0.14.0', 'v0.13.0', 'v0.12.0', 'v0.11.1', 'v1.2.3-beta.1']:
                for name in output:
                    cases[base + version + '/' + name] = current + name
                for removed in ['', '/', '//', '/removed.html', '/nested/removed.html', '/eq-15band-peq.html/extra', '/images/missing.png']:
                    cases[base + version + removed] = current + 'index.html'
        for path in ['manual/effetune', 'manual/effetune/', 'manual/effetune/index.html',
                     'manual/sound/removed.html', 'manual/sound/images/missing.png',
                     'manual/sound/nested/removed.html']:
            cases[path] = current + 'index.html'
        for data in configurations:
            emulator = RewriteEmulator(data)
            for path, expected in cases.items():
                with self.subTest(path=path, actual_htaccess=data == configurations[1]):
                    self.assertEqual(emulator.redirect(path), expected)
                    final_path = urlsplit(expected).path.removeprefix('/mimageviewer/')
                    self.assertIsNone(emulator.redirect(final_path))
                    intermediate = emulator.redirect(path, host='www.mikage.to')
                    self.assertEqual(intermediate, 'https://mikage.to/mimageviewer/' + path)
                    second_path = urlsplit(intermediate).path.removeprefix('/mimageviewer/')
                    self.assertEqual(emulator.redirect(second_path), expected)
                    self.assertIsNone(emulator.redirect(final_path))
            for path in ['manual/sound/' + name for name in output] + [
                    'manual/sound/', 'manual/effetune.html',
                    'manual/effetune/vfoo/index.html', 'manual/other/v0.12.0/index.html']:
                with self.subTest(unchanged=path):
                    self.assertIsNone(emulator.redirect(path))
            self.assertEqual(emulator.redirect('manual/effetune/', host='WWW.MIKAGE.TO'),
                             'https://mikage.to/mimageviewer/manual/effetune/')

    def test_marked_block_updates_only_generated_section_and_keeps_lf(self):
        first = docs.updated_htaccess(self.HTACCESS, {'index.html': b'', 'retired.html': b''})
        self.assertEqual(docs.updated_htaccess(first, {'retired.html': b'', 'index.html': b''}), first)
        second = docs.updated_htaccess(first, {'index.html': b''})
        self.assertNotIn(b'v0.14.0', second)
        self.assertNotIn(b'retired', second)
        self.assertEqual(second.count(docs.REDIRECT_BEGIN.encode()), 1)
        start = second.index(docs.REDIRECT_BEGIN.encode())
        end = second.index(docs.REDIRECT_END.encode()) + len(docs.REDIRECT_END) + 1
        self.assertEqual(second[:start] + second[end:], self.HTACCESS.replace(b'</IfModule>', b'\n</IfModule>'))
        self.assertEqual(docs.updated_htaccess(self.HTACCESS.replace(b'\n', b'\r\n'), {'index.html': b''}), second)
        self.assertNotIn(b'\r', second)

    def test_invalid_configuration_fails_instead_of_overwriting_unrelated_rules(self):
        block = docs.redirect_block({'index.html': b''}).encode()
        for data in [b'', self.HTACCESS * 2, self.HTACCESS + block,
                     self.HTACCESS.replace(b'</IfModule>', docs.REDIRECT_BEGIN.encode() + b'\n</IfModule>'),
                     self.HTACCESS.replace(b'</IfModule>', block + block + b'</IfModule>'),
                     self.HTACCESS.replace(b'</IfModule>', block.replace(docs.REDIRECT_END.encode(), b'') + b'</IfModule>')]:
            with self.subTest(data=data), self.assertRaises(docs.ConversionError):
                docs.updated_htaccess(data, {'index.html': b''})


class SplitTests(unittest.TestCase):
    SOURCE = '''# EQ

## 共通操作

intro

## プラグイン一覧

- [A](#a) - first
- [B](#b) - second

## B

### パラメータ

[A](#a) [Own](#パラメータ) [Intro](#共通操作)

## A

### パラメータ

[B](eq.md#b) [Subsection](eq.md#パラメータ) [Own](#パラメータ-1)
'''

    def fixture(self):
        converter = docs.Converter('plugins/eq.md', {'plugins/eq.md'}, {'plugins/eq.md'})
        return converter, converter.render(self.SOURCE)

    def test_explicit_list_intro_order_and_globally_stable_ids(self):
        _, body = self.fixture()
        intro, plugins = docs.split_category(body, 'eq.html')
        self.assertIn('id="共通操作"', intro)
        self.assertNotIn('id="a"', intro)
        self.assertEqual([p['filename'] for p in plugins], ['eq-a.html', 'eq-b.html'])
        self.assertIn('id="パラメータ-1"', plugins[0]['body'])
        self.assertIn('id="パラメータ"', plugins[1]['body'])
        self.assertIn('<h2 id="パラメータ-1">', docs.plugin_body(plugins[0]['body']))

    def test_missing_unlisted_duplicate_malformed_sections_fail(self):
        _, body = self.fixture()
        variants = [
            body.replace('id="a"', 'id="missing"'),
            body + '\n<h2 id="unlisted">Unlisted</h2>',
            body.replace('<h2 id="b">B</h2>', '<h2 id="unlisted">Unknown</h2><h2 id="b">B</h2>'),
            body.replace('href="#b">B', 'href="#a">B'),
            body.replace('href="#b">B', 'href="eq.md#b">B'),
            body.replace('id="プラグイン一覧"', 'id="not-a-list"'),
            body.replace('<h2 id="a">A</h2>', '<h1 id="a">A</h1>'),
            body.replace('<h2 id="a">A</h2>', '<h2 id="a">Wrong</h2>'),
            body.replace('<li><p><a href="#a">', '<li><p>Not a link</p></li><li><p><a href="#a">'),
        ]
        for body in variants:
            with self.subTest(body=body), self.assertRaises(docs.ConversionError):
                docs.split_category(body, 'eq.html')

    def test_cross_page_in_page_subsection_and_intro_mapping(self):
        converter, body = self.fixture()
        intro, plugins = docs.split_category(body, 'eq.html')
        mapping = docs.split_link_map({'eq.html': ('EQ', '', body)}, {'eq.html': plugins})
        self.assertEqual(docs.rewrite_split_links(converter.inline('[A](../plugins/eq.md#a)'), 'eq.html', mapping), '<a href="eq-a.html">A</a>')
        self.assertEqual(docs.rewrite_split_links('<a href="eq.html#a">A</a>', 'bus-function.html', mapping), '<a href="eq-a.html">A</a>')
        self.assertEqual(docs.rewrite_split_links(converter.inline('[Sub](eq.md?x=1#パラメータ-1)'), 'eq.html', mapping), '<a href="eq-a.html?x=1#パラメータ-1">Sub</a>')
        rewritten = docs.rewrite_split_links(plugins[1]['body'], 'eq.html', mapping)
        self.assertIn('href="eq-a.html"', rewritten)
        self.assertIn('href="eq-b.html#パラメータ"', rewritten)
        self.assertIn('href="eq.html#共通操作"', rewritten)
        for origin, target in [('eq.html', '#missing'), ('eq.html', 'unknown.html#a')]:
            with self.subTest(target=target), self.assertRaises(docs.ConversionError):
                docs.rewrite_split_links(f'<a href="{target}">x</a>', origin, mapping)
        self.assertEqual(docs.rewrite_split_links('<a href="https://example.com/#a">x</a>', 'eq.html', mapping), '<a href="https://example.com/#a">x</a>')
        with self.assertRaises(docs.ConversionError):
            docs.split_link_map({'eq.html': ('EQ', '', body + body)}, {'eq.html': plugins})

    def test_override_survives_split_and_stale_anchor_fails(self):
        converter, body = self.fixture()
        rules = [{'operation': 'replace_inline', 'scope_heading_id': 'a', 'anchor': '[Own](#パラメータ-1)', 'replacement': 'Corrected'}]
        fixed = docs.apply_overrides(body, rules, converter)
        _, plugins = docs.split_category(fixed, 'eq.html')
        self.assertIn('Corrected', plugins[0]['body'])
        self.assertNotIn('Corrected', plugins[1]['body'])
        with self.assertRaises(docs.ConversionError):
            docs.apply_overrides(body.replace('id="a"', 'id="renamed"'), rules, converter)
        with self.assertRaises(docs.ConversionError):
            docs.apply_overrides(fixed, rules, converter)

    def test_control_list_correction_is_explicit_and_anchored(self):
        converter = docs.Converter('plugins/control.md', {'plugins/control.md'}, {'plugins/control.md'})
        rule = {'operation': 'insert_before_heading', 'heading_id': 'section', 'content': '## プラグイン一覧\n\n- [Section](#section)'}
        body = converter.render('# 制御\n\n## Section\n\n内容')
        corrected = docs.apply_overrides(body, [rule], converter)
        _, plugins = docs.split_category(corrected, 'control.html')
        self.assertEqual([p['filename'] for p in plugins], ['control-section.html'])
        with self.assertRaises(docs.ConversionError):
            docs.apply_overrides(body.replace('id="section"', 'id="renamed"'), [rule], converter)
        with self.assertRaises(docs.ConversionError):
            docs.split_category(corrected + '<h2 id="unknown">Unknown</h2>', 'control.html')


if __name__ == '__main__':
    unittest.main()
