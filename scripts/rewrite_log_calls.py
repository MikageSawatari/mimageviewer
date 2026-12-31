"""Migrate legacy Rust logging calls, leaving ambiguous expressions for review."""

import argparse
from collections import Counter
from dataclasses import dataclass
import os
from pathlib import Path
import re


@dataclass(frozen=True)
class Token:
    text: str
    start: int
    end: int
    kind: str = ""


RAW = re.compile(r'(?:br|cr|r)(\#*)"')
CHAR = re.compile(r"(?:b)?'(?:[^'\\\r\n]|\\(?:u\{[0-9a-fA-F_]+\}|x[0-9a-fA-F]{2}|[^\r\n]))'")
WORD = re.compile(r'(?:r#)?[^\W\d]\w*|\d[\w]*', re.UNICODE)
SPACE = re.compile(r'\s+')
GROUPS = {'(': ')', '[': ']', '{': '}'}


def lex(source):
    i = 0
    while i < len(source):
        start = i
        if match := SPACE.match(source, i):
            i = match.end()
            continue
        if source.startswith('//', i):
            end = source.find('\n', i)
            i = len(source) if end == -1 else end
            continue
        if source.startswith('/*', i):
            i += 2
            depth = 1
            while depth and i < len(source):
                if source.startswith('/*', i):
                    depth += 1
                    i += 2
                elif source.startswith('*/', i):
                    depth -= 1
                    i += 2
                else:
                    i += 1
            continue
        if match := RAW.match(source, i):
            end = '"' + match[1]
            closing = source.find(end, match.end())
            if closing == -1:
                raise ValueError('unterminated raw string')
            i = closing + len(end)
            kind = 'string' if source[start] == 'r' else 'bytes'
        elif source[i] == '"' or source.startswith(('b"', 'c"'), i):
            kind = 'string' if source[i] == '"' else 'bytes'
            i += 1 if kind == 'string' else 2
            while i < len(source):
                ch = source[i]
                i += 1
                if ch == '\\':
                    i += 1
                elif ch == '"':
                    break
        elif match := CHAR.match(source, i):
            i = match.end()
            kind = 'char'
        elif match := WORD.match(source, i):
            i = match.end()
            kind = 'word'
        else:
            i += 2 if source.startswith(('::', '=>', '->', '==', '!=', '<=', '>=', '&&', '||'), i) else 1
            kind = 'punct'
        yield Token(source[start:i], start, i, kind)


def delimiters(tokens):
    stack = []
    pairs = {}
    for i, token in enumerate(tokens):
        if token.text in GROUPS:
            stack.append(i)
        elif token.text in GROUPS.values():
            if not stack or GROUPS[tokens[stack[-1]].text] != token.text:
                raise ValueError(f'unbalanced delimiter at {token.start}')
            pairs[stack.pop()] = i
    if stack:
        raise ValueError('unclosed delimiter')
    return pairs


def split(tokens, pairs, start, end):
    """Split a token tree at top-level commas, including turbofish arguments."""
    result = []
    i = first = start
    angles = 0
    while i < end:
        token = tokens[i].text
        if i in pairs:
            i = pairs[i] + 1
            continue
        if token == '<' and (angles or (i > start and tokens[i-1].text == '::')):
            angles += 1
        elif token == '>' and angles:
            angles -= 1
        elif token == ',' and not angles:
            result.append((first, i))
            first = i + 1
        i += 1
    if first < end:
        result.append((first, end))
    return result


def escape_format_braces(literal):
    if literal.startswith('r'):
        return literal.replace('{', '{{').replace('}', '}}')
    result = []
    i = 0
    while i < len(literal):
        ch = literal[i]
        if ch == '\\':
            match = re.match(r'\\(?:u\{([0-9a-fA-F_]+)\}|x([0-9a-fA-F]{2}))', literal[i:])
            if match:
                code = int((match[1] or match[2]).replace('_', ''), 16)
                result.append(match[0] * (2 if code in (123, 125) else 1))
                i += len(match[0])
            else:
                result.append(literal[i:i+2])
                i += 2
        else:
            result.append(ch * (2 if ch in '{}' else 1))
            i += 1
    return ''.join(result)


# Only read operations whose evaluation can safely be omitted when logging is disabled.
READ_METHODS = set('''as_ref as_deref as_str as_path as_os_str as_ptr as_bytes
    display to_string_lossy to_str to_string to_owned clone len is_empty is_some
    is_none is_ok is_err get copied cloned unwrap_or unwrap_or_default map_or
    min max clamp abs round floor ceil saturating_add saturating_sub saturating_mul
    wrapping_add wrapping_sub as_secs as_secs_f32 as_secs_f64 as_millis as_micros
    as_nanos elapsed duration_since checked_duration_since width height x y
    size dimensions extension file_name parent exists kind raw_os_error
    load contains starts_with ends_with trim first last iter count capacity
    is_finite is_nan is_null is_dir is_file to_bits to_degrees to_radians
    strong_count index name label debug_name value id
    as_uuid serial current_seek_serial is_playing is_seeking engine_state_name
    perf_tag ini_name perf_item_key perf_label perf_name diagnostic_label
    retained_pdf_page_cache_bytes retained_final_ai_cache_bytes
    retained_final_ai_image_bytes projected_viewer_context_id request_id
    diagnostic_generation elapsed_ms code prefix revision video_rx_len audio_rx_len
    images_len legacy_len line file err as_bool stream_id audio_stream_id
    audio_request_id native_source_epoch origin_secs saturating_duration_since
    mul_add is_some_and and_then map map_or_else unwrap_or_else
    resolution pixels allocated_bytes allocated_cpu_bytes buffer_count surface
    primary_count display_name perf_key key storage_key context_id viewport_id
    diagnostic_id presentation position is_visible current_position
    retained_cross_session_cache_entries managed_gpu_texture_count
    stage_label device_error_category_label normalize_gain pending_frames
    audio_tx_queued_secs pending_video_pts_span_ms total_audio_buffer_secs
    audio_processed_secs audio_raw_pending_secs video_pacing_now_secs channels
    hw_decode_active d3d11va_supported d3d11va_config decoder_name
    hex model_id as_saved display_label output path hresult_hex vram_budget_mode
    aspect_layout current_viewer_session_is_detached_or_switching
    detached_viewer_window_id log_label item_id log_name job_id missing_suspected
    canonical_name log_reason active released is_preview origin
    work_admission_label viewer_navigation_order allocated_cpu_buffers
    cumulative_frame_nr name_width_auto pos offset travel_y owner clip_rect
    undo_len redo_len total_latency_samples bytes_read ch_layout description
    process_id decode_ms record_count collection_id generation edit_result_generation_observed
    requested_position input_kind source_texture_id paint_texture_id page_turn_destination
    viewer_unit_mode pixels_per_point current_erase_result_key
    audio_preroll_suspended clamped_audio_normalize_target_lufs_milli
    last_displayed_pts_secs native_committed_generation playback_speed applied_gain_db
    is_enabled active_slot_count rejected needs_postprocessing reserved_bytes
    source_size cached_latency_samples_value worker_count is_ok_and ok
    canvas_size descriptor bypasses_cache scanned reused sequence filter join
    contains_rect expand intent_playing total_bytes'''.split())
READ_FUNCTIONS = set('''Some Ok Err from from_secs from_millis from_micros
    from_nanos from_secs_f64 from_secs_f32 from_bits try_from size_of
    min max clamp current_thread_id_num engine_state_code_name elapsed_micros
    active_transition_id fmt_hwnd describe_pending current_thread_priority
    GetCurrentThreadId GetTickCount64 last_os_error panicking
    rgba8_texels_to_bytes rgba8_texture_bytes retained_final_ai_image_bytes
    color_log_summary viewport_points_to_window_geometry texture_size_texels
    frame_error_kind message_name device_type_label origin_label slot_key_label
    format_details_layout_debug_rect device_error_category_label pending_video_pts_span_ms
    book_query_elapsed_ms book_query_terminal_label nav_noop_title seconds'''.split())
READ_MACROS = {'format', 'stringify', 'file', 'line', 'column', 'module_path', 'cfg', 'matches', 'env'}
EFFECT_METHODS = {'take', 'pop', 'pop_front', 'pop_back', 'fetch_add', 'fetch_sub', 'swap'}


class Rewrite:
    def __init__(self, source, path):
        self.source = source
        self.path = path
        self.tokens = list(lex(source))
        self.pairs = delimiters(self.tokens)
        self.words = [t.text for t in self.tokens]
        self.prefix = 'crate' if path.startswith('src/') and not path.startswith(('src/bin/', 'src/main.rs')) else 'mimageviewer'

    def raw(self, start, end):
        return self.source[self.tokens[start].start:self.tokens[end-1].end] if start < end else ''

    def args(self, start, end):
        return split(self.tokens, self.pairs, start, end)

    def read_only(self, start, end):
        words = self.words
        for i in range(start, end):
            w = words[i]
            if w in {'?', 'return', 'break', 'continue', 'await', 'yield', 'unsafe', '=', 'mut'}:
                # Named format arguments are handled by the caller.
                return False
            if w == '!' and i > start and i+1 < end and words[i+1] in GROUPS:
                if words[i-1] not in READ_MACROS:
                    return False
            if w == '(' and i > start:
                name = words[i-1]
                if self.tokens[i-1].kind == 'word':
                    if i > start+1 and words[i-2] == '.':
                        if name not in READ_METHODS:
                            return False
                    elif name not in READ_FUNCTIONS and name not in {'if', 'match', 'while', 'for', 'in'}:
                        return False
                elif name in {')', ']'}:
                    return False
                elif name == '>':
                    # Do not guess which function a generic call resolves to.
                    return False
        return True

    def normal(self, start, end):
        args = self.args(start, end)
        if len(args) != 1:
            return None, 'normal-shape'
        a, b = args[0]
        if self.words[a] == '&':
            a += 1
        w = self.words
        if w[a:a+2] == ['format', '!'] and self.pairs.get(a+2) == b-1:
            parts = self.args(a+3, b-1)
            if not parts or parts[0][1] != parts[0][0]+1 or self.tokens[parts[0][0]].kind != 'string':
                return None, 'format-literal'
            for x, y in parts[1:]:
                if w[x+1:x+2] == ['=']:
                    x += 2
                if not self.read_only(x, y):
                    # A single direct effect can be evaluated eagerly without
                    # reordering any explicit formatting arguments.
                    if len(parts) == 2 and self.direct_effect(x, y):
                        name = '__miv_log_arg'
                        if name in self.words:
                            return None, 'evaluation'
                        inner = (self.source[self.tokens[a+2].end:self.tokens[x].start]
                                 + name + self.source[self.tokens[y-1].end:self.tokens[b-1].start])
                        return (f'{{ let {name} = {self.raw(x, y)}; '
                                f'{self.prefix}::log!({inner}) }}'), ''
                    return None, 'evaluation'
            return self.prefix + '::log!(' + self.source[self.tokens[a+2].end:self.tokens[b-1].start] + ')', ''
        if self.tokens[a].kind == 'string' and (a+1 == b or w[a+1:b] in [['.', method, '(', ')'] for method in ('to_owned', 'to_string', 'into')]):
            literal = escape_format_braces(self.tokens[a].text)
            comma = ',' if self.words[end-1] == ',' else ''
            return f'{self.prefix}::log!({literal}{comma})', ''
        return None, 'built-text'

    def direct_effect(self, a, b):
        for i in range(a+1, b-1):
            if self.words[i] != '(' or self.pairs.get(i) != b-1:
                continue
            if self.words[i-2:i] == ['::', 'now'] and self.words[i-3:i-2] == ['Instant']:
                return True
            if self.words[i-2] == '.' and self.words[i-1] in EFFECT_METHODS:
                return self.read_only(a, i-2) and self.read_only(i+1, b-1)
        return False

    def json_value(self, a, b):
        w = self.words
        if w[a] == '{' and self.pairs.get(a) == b-1:
            fields = []
            for x, y in self.args(a+1, b-1):
                if self.tokens[x].kind != 'string' or w[x+1] != ':':
                    return None
                value = self.json_value(x+2, y)
                if value is None:
                    return None
                fields.append(f'{w[x]}: {value}')
            return '{' + ', '.join(fields) + '}'
        if w[a] == '[' and self.pairs.get(a) == b-1:
            values = [self.json_value(x, y) for x, y in self.args(a+1, b-1)]
            return None if any(value is None for value in values) else '@array [' + ', '.join(values) + ']'
        if w[a:b] == ['null']:
            return 'None::<u64>'
        if not self.read_only(a, b):
            return None
        return self.raw(a, b)

    def perf_value(self, a, b):
        w = self.words
        if w[a:a+2] == ['Value', '::'] and w[a+2] in {'from', 'Bool', 'String'} and self.pairs.get(a+3) == b-1:
            parts = self.args(a+4, b-1)
            return self.json_value(*parts[0]) if len(parts) == 1 else None
        if w[a:a+4] == ['serde_json', '::', 'Value', '::'] and w[a+4] in {'from', 'Bool', 'String'} and self.pairs.get(a+5) == b-1:
            parts = self.args(a+6, b-1)
            return self.json_value(*parts[0]) if len(parts) == 1 else None
        if w[a:a+2] == ['json', '!'] or w[a:a+4] == ['serde_json', '::', 'json', '!']:
            opening = a+2 if w[a] == 'json' else a+4
            if self.pairs.get(opening) == b-1:
                return self.json_value(opening+1, b-1)
        if w[b-4:b] == ['.', 'into', '(', ')']:
            return self.json_value(a, b-4)
        if w[a:b] in (['Value', '::', 'Null'], ['serde_json', '::', 'Value', '::', 'Null']):
            return 'None::<u64>'
        for i in range(a+1, b-2):
            if w[i:i+3] != ['.', 'map', '('] or i+2 not in self.pairs:
                continue
            close = self.pairs[i+2]
            if w[close+1:close+4] != ['.', 'unwrap_or', '('] or self.pairs.get(close+3) != b-1:
                continue
            null = w[close+4:b-1]
            convert = w[i+3:close]
            if null in (['Value', '::', 'Null'], ['serde_json', '::', 'Value', '::', 'Null']) and convert in (['Value', '::', 'from'], ['serde_json', '::', 'Value', '::', 'from']):
                return self.json_value(a, i)
        for i in range(a+1, b-2):
            if w[i:i+3] != ['.', 'map_or', '('] or self.pairs.get(i+2) != b-1:
                continue
            parts = self.args(i+3, b-1)
            if len(parts) == 2:
                null, convert = (w[x:y] for x,y in parts)
                if null in (['Value', '::', 'Null'], ['serde_json', '::', 'Value', '::', 'Null']) and convert in (['Value', '::', 'from'], ['serde_json', '::', 'Value', '::', 'from']):
                    return self.json_value(a, i)
        return None

    def perf(self, start, end):
        args = self.args(start, end)
        if len(args) != 5:
            return None, 'perf-shape'
        w = self.words
        for a, b in args[:4]:
            if not self.read_only(a, b):
                return None, 'evaluation'
        cat, kind = (self.raw(*part) for part in args[:2])
        a, b = args[2]
        key = ''
        if w[a:b] != ['None']:
            key = ', optional_key = ' + self.raw(a, b)
        seq = self.raw(*args[3])
        a, b = args[4]
        if w[a:a+2] != ['&', '['] or self.pairs.get(a+1) != b-1:
            return None, 'built-fields'
        fields = []
        for x, y in self.args(a+2, b-1):
            if w[x] != '(' or self.pairs.get(x) != y-1:
                return None, 'field-shape'
            parts = self.args(x+1, y-1)
            if len(parts) != 2:
                return None, 'field-shape'
            p, q = parts[0]
            if q == p+1 and self.tokens[p].kind == 'string':
                field_name = w[p]
            elif q == p+5 and w[p:p+3] == ['stringify', '!', '('] and self.tokens[p+3].kind == 'word' and w[p+4] == ')':
                field_name = '"' + w[p+3] + '"'
            else:
                return None, 'dynamic-field'
            value = self.perf_value(*parts[1])
            if value is None:
                return None, 'field-value'
            fields.append(f'{field_name}: {value}')
        header = [cat, kind]
        if key:
            header.append(key[2:])
        header.append('seq = ' + seq)
        suffix = ', {' + ', '.join(fields) + '}' if fields else ''
        single_line = f'{self.prefix}::perf_event!(' + ', '.join(header) + suffix + ')'
        if len(single_line) <= 100 and '\n' not in single_line:
            return single_line, ''
        line_start = self.source.rfind('\n', 0, self.tokens[start-1].start) + 1
        indent = re.match(r'[ \t]*', self.source[line_start:])[0]
        nl = '\r\n' if '\r\n' in self.source else '\n'
        lines = [f'{self.prefix}::perf_event!(']
        lines.extend(indent + '    ' + part + ',' for part in header)
        if fields:
            lines.append(indent + '    {')
            lines.extend(indent + '        ' + field + ',' for field in fields)
            lines.append(indent + '    },')
        lines.append(indent + ')')
        return nl.join(lines), ''

    def calls(self):
        w = self.words
        for i in range(len(w)-3):
            if w[i:i+3] not in (['logger', '::', 'log'], ['perf', '::', 'event']) or w[i+3] != '(':
                continue
            start = i
            while start >= 2 and w[start-1] == '::' and self.tokens[start-2].kind == 'word':
                start -= 2
            if start and w[start-1] == '::':
                start -= 1
            yield start, i+3, self.pairs[i+3], w[i]
        if self.path.startswith('src/perf/'):
            for i in range(len(w)-3):
                if w[i:i+4] == ['super', '::', 'event', '(']:
                    yield i, i+3, self.pairs[i+3], 'perf'
            if ['use', 'super', '::', '*', ';'] == w[:5] or any(w[i:i+5] == ['use', 'super', '::', '*', ';'] for i in range(len(w)-4)):
                for i in range(len(w)-1):
                    if w[i:i+2] == ['event', '('] and (not i or w[i-1] not in {'fn', '.', '::'}):
                        yield i, i+1, self.pairs[i+1], 'perf'
        # Unqualified calls in the defining module.
        owner = {'src/logger.rs': ('logger', 'log'), 'src/perf.rs': ('perf', 'event')}.get(self.path)
        if owner:
            for i in range(len(w)-1):
                if w[i] == owner[1] and w[i+1] == '(' and (not i or w[i-1] not in {'fn', '.', '::'}):
                    yield i, i+1, self.pairs[i+1], owner[0]

    def rewrite(self):
        changes = []
        records = []
        for start, opening, closing, owner in sorted(self.calls()):
            line = self.source.count('\n', 0, self.tokens[start].start)+1
            if self.path == 'src/log_privacy_tests.rs':
                replacement, reason = None, 'legacy-test'
            else:
                convert = self.normal if owner == 'logger' else self.perf
                replacement, reason = convert(opening+1, closing)
            records.append((line, owner, reason or 'rewritten'))
            if replacement is not None:
                changes.append((self.tokens[start].start, self.tokens[closing].end, replacement))
        result = self.source
        for start, end, replacement in reversed(changes):
            result = result[:start] + replacement + result[end:]
        return result, records


def rust_files(root):
    for folder in ('src', 'tests', 'crates', 'tools'):
        for directory, subdirs, files in os.walk(root / folder):
            subdirs[:] = sorted(d for d in subdirs if d not in {'target', 'vendor', '.git'}
                                and not (Path(directory) / d).is_symlink()
                                and not getattr(os.path, 'isjunction', lambda _: False)(Path(directory) / d))
            for name in sorted(files):
                if name.endswith('.rs'):
                    yield Path(directory) / name


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--check', action='store_true', help='Report without editing; also fail if rewritable calls remain.')
    parser.add_argument('--root', type=Path, default=Path(__file__).resolve().parents[1])
    options = parser.parse_args()
    counts = Counter()
    for path in rust_files(options.root):
        data = path.read_bytes()
        if path.name not in {'logger.rs', 'perf.rs'} and not re.search(rb'\b(?:logger|perf|super)\s*(?:::|/\*|//)', data):
            continue
        encoding = 'utf-8-sig' if data.startswith(b'\xef\xbb\xbf') else 'utf-8'
        source = data.decode(encoding)
        relative = path.relative_to(options.root).as_posix()
        result, records = Rewrite(source, relative).rewrite()
        for line, owner, reason in records:
            print(f'{relative}:{line}: {owner}: {reason}')
            counts[owner, reason] += 1
        if source != result and not options.check:
            path.write_bytes(result.encode(encoding))
    for (owner, reason), count in sorted(counts.items()):
        print(f'{owner}: {reason}: {count}')
    undecided = sum(
        count for (_, reason), count in counts.items() if reason not in {'rewritten', 'legacy-test'}
    )
    if undecided:
        print(f'{undecided} calls above need a manual rewrite.')
    rewritable = options.check and any(reason == 'rewritten' for _, reason in counts)
    return int(bool(undecided) or rewritable)


if __name__ == '__main__':
    raise SystemExit(main())
