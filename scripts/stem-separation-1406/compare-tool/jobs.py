"""Works through the dropped files one after the other: read the sound, the vocals with A, the parts with B."""
import ctypes
import multiprocessing
import os
import shutil
import subprocess
import threading
import time
import uuid
from ctypes import wintypes
from pathlib import Path

import numpy as np

import separate
from player import Track

LONGEST = 15 * 60  # seconds; a song needs 106 MB of memory per minute
REASONS = {2: "開けない形式です", 3: "音が入っていません", 4: "音を読めません", 5: "音を変換できません"}
NEEDED_MIB = {"A": 4000, "B": 11000}  # free GPU memory before a model is loaded; they use 2.6 and 9.2 GB
LOCKS = Path(os.environ.get("LOCALAPPDATA", "")) / "miv-locks"


class Stopped(Exception):
    pass


class Song:
    def __init__(self, path):
        self.path, self.name = path, Path(path).name
        self.stop, self.cut, self.note, self.track, self.seconds, self.peaks = False, False, "順番待ち", None, 0, None
        # per model: "wait", "run", "done", "stop" or "error"
        self.state, self.share, self.took, self.ready = dict.fromkeys("AB", "wait"), dict.fromkeys("AB", 0), {}, {}

    def finished(self):
        return not any(s in ("wait", "run") for s in self.state.values())


class Gate:
    """The lock that this PC's image generation and tests use to share the GPU (miv-locks)."""

    def __init__(self, root=LOCKS):
        self.root, self.held = root, False

    def _alive(self, name):
        try:
            text = (self.root / name / "owner.txt").read_text(encoding="utf-8", errors="replace")
            pid = int(text.split("pid=")[1].split()[0])
        except (OSError, IndexError, ValueError):
            return (self.root / name).exists()
        handle = ctypes.windll.kernel32.OpenProcess(0x1000, False, wintypes.DWORD(pid))
        code = wintypes.DWORD()
        alive = bool(handle) and bool(ctypes.windll.kernel32.GetExitCodeProcess(handle, ctypes.byref(code))) and code.value == 259
        if handle:
            ctypes.windll.kernel32.CloseHandle(handle)
        return alive

    def enter(self, model):
        """None when the GPU is ours, or why it is not."""
        if self.root.is_dir():
            if self._alive("comfy-gen"):
                return "画像生成が終わるのを待っています"
            try:
                (self.root / "gpu-heavy").mkdir()
            except FileExistsError:
                if self._alive("gpu-heavy"):
                    return "ほかの GPU の処理を待っています"
                shutil.rmtree(self.root / "gpu-heavy", ignore_errors=True)
                return "ほかの GPU の処理を待っています"
            self.held = True
            (self.root / "gpu-heavy" / "owner.txt").write_text(
                f"owner=stem compare tool\npid={os.getpid()}\nkind=gpu\nstarted={time.strftime('%Y-%m-%dT%H:%M:%S')}\ncommand=model {model}\n",
                encoding="ascii")
            if self._alive("comfy-gen"):
                self.leave()
                return "画像生成が終わるのを待っています"
        try:
            free = int(subprocess.run(["nvidia-smi", "--query-gpu=memory.free", "--format=csv,noheader,nounits"], timeout=20,
                                      capture_output=True, text=True, creationflags=0x08000000).stdout.split()[0])
        except (OSError, IndexError, ValueError, subprocess.TimeoutExpired):
            return None
        if free < NEEDED_MIB[model]:
            self.leave()
            return f"GPU メモリの空きを待っています (空き {free / 1024:.0f} GB、必要 {NEEDED_MIB[model] / 1024:.0f} GB)"
        return None

    def leave(self):
        if self.held:
            for _ in range(50):  # another waiter may be reading the file at this moment
                shutil.rmtree(self.root / "gpu-heavy", ignore_errors=True)
                if not (self.root / "gpu-heavy" / "owner.txt").exists():
                    break
                time.sleep(0.1)
            self.held = False


class Queue(threading.Thread):
    def __init__(self, gate=None, target=separate.run):
        super().__init__(daemon=True)
        self.songs, self.changed, self.closing = [], threading.Condition(), False
        self.gate, self.worker, self.process = gate or Gate(), target, None

    # what the window calls ------------------------------------------------------------------------------------
    def add(self, path):
        song = Song(path)
        with self.changed:
            self.songs.append(song)
            self.changed.notify()
        return song

    def stop(self, song):
        song.stop = True

    def remove(self, song):
        song.stop = True
        with self.changed:
            self.songs.remove(song)

    def close(self):
        """Ends whatever is running, so that nothing outlives the window."""
        self.closing = True
        for song in self.songs:
            song.stop = True
        with self.changed:
            self.changed.notify()
        self.join(20)

    # the thread -----------------------------------------------------------------------------------------------
    def run(self):
        while not self.closing:
            with self.changed:
                song = next((s for s in self.songs if not s.finished()), None)
                if not song:
                    self.changed.wait()
                    continue
            errors = []
            try:
                for step in (self.read, "A", "B"):
                    try:
                        self.separate(song, step) if step in ("A", "B") else step(song)
                    except Stopped:
                        raise
                    except Exception as error:  # one model may fail and the other still work
                        errors.append(str(error) or type(error).__name__)
                        for model in step if step in ("A", "B") else "AB":
                            song.state[model] = "error"
                        if song.finished():
                            break
                song.note = " / ".join(errors)
            except Stopped:
                song.note = "やめました"
                for model in "AB":
                    if song.state[model] in ("wait", "run"):
                        song.state[model] = "stop"
            song = None  # a song that was taken off the list must not keep its memory

    def read(self, song):
        song.note = "音を読み込み中"
        process = subprocess.Popen([str(separate.HERE / "decoder" / "decode.exe"), song.path, str(LONGEST + 1)],
                                   stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, stdin=subprocess.DEVNULL, creationflags=0x08000000)
        data = bytearray()
        try:
            while part := process.stdout.read(1 << 20):
                data += part
                if song.stop:
                    raise Stopped
        finally:
            process.kill()
            process.stdout.close()
            code = process.wait()
        if code or len(data) < 8 * separate.RATE // 10:
            raise RuntimeError(REASONS.get(code, "音を読めません" if code else "短すぎます"))
        sound = np.frombuffer(data, np.float32).reshape(-1, 2)
        song.cut = len(sound) > LONGEST * separate.RATE
        sound = sound[: LONGEST * separate.RATE]
        song.tag = f"stem-compare-{uuid.uuid4()}"
        memory = separate.shared(song.tag, len(sound))
        np.nan_to_num(sound, copy=False, posinf=0, neginf=0)
        memory[0] = sound
        bins = np.array_split(np.abs(sound).max(1), min(1500, len(sound)))
        song.peaks = [float(b.max()) for b in bins]
        song.seconds = len(sound) / separate.RATE
        song.track = Track(memory)

    def separate(self, song, model):
        while True:
            if song.stop:
                raise Stopped
            reason = self.gate.enter(model)
            if not reason:
                break
            song.note = reason
            for _ in range(20):
                if not song.stop:
                    time.sleep(0.1)
        song.state[model], song.note = "run", f"{model} の準備中"
        context, begin = multiprocessing.get_context("spawn"), time.perf_counter()
        pipe, other = context.Pipe(duplex=False)
        process = context.Process(target=self.worker, args=(other, model, song.tag, song.track.memory.shape[1]), daemon=True)
        try:
            process.start()
            other.close()
            while True:
                if song.stop:
                    raise Stopped
                if not pipe.poll(0.1):
                    continue
                try:
                    kind, value = pipe.recv()
                except (EOFError, OSError):
                    raise RuntimeError(f"{model} の処理が途中で止まりました") from None
                if kind == "ready":
                    song.ready[model], song.note = time.perf_counter() - begin, f"{model} の処理中"
                elif kind == "part":
                    song.share[model] = value
                elif kind == "done":
                    song.took[model] = value
                    song.track.ready.add(model)
                    song.state[model] = "done"
                    return
                else:
                    raise RuntimeError(f"{model}: {value}")
        finally:
            if process.pid:
                process.terminate()
                process.join(20)
            pipe.close()
            self.gate.leave()
