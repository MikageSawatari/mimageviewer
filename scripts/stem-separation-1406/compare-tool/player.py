"""Plays one of six mixes of a song. All of them are sums of five arrays that share one position:

    song            = song
    without vocals  = song - (1 - volume) * vocals      (the same subtraction for A and B)
    vocals only     = vocals
    four parts of B = other volume * song + (volume of a part - other volume) * part, for vocals, drums and bass
                      so "other" is what is left of the song, and all four at 100 % are the song

so changing the mix only changes five factors, over 15 ms, and can neither shift nor interrupt the sound.
render() is all of that and needs no sound device; Output hands its result to Windows.
"""
import ctypes
import threading
from ctypes import wintypes

import numpy as np

RATE = 44100
RAMP = RATE * 15 // 1000
MODES = ("song", "A-", "A+", "B-", "B+", "B4")
PARTS = ("vocals", "drums", "bass", "other")
SLOTS = 5  # the song, the vocals of A, and the vocals, drums and bass of B


def level_of(song):
    """One factor for everything made from a song: the loud parts of the song at -18 dBFS, its peak below -1 dBFS."""
    peak = float(max(song.max(), -song.min()))
    if peak == 0:
        return 1.0
    blocks = len(song) // (RATE * 2 // 5) or 1
    power = np.array([float((b.astype(np.float64) ** 2).mean()) for b in np.array_split(song, blocks)])
    loud = power[power > power.mean() / 10].mean()
    return min(10 ** (-18 / 20) / loud**0.5, 0.89 / peak)


class Track:
    """What the player needs of a song. ready: which of A and B can be played."""

    def __init__(self, memory):
        self.memory, self.gain, self.ready, self.position = memory, level_of(memory[0]), set(), 0


class Player:
    def __init__(self):
        self.lock = threading.RLock()
        self.track, self.mode, self.volume = None, "song", 0.0  # volume: of the vocals in A- and B-
        self.parts, self.only = dict.fromkeys(PARTS, 1.0), None  # of B4; only: the one part that is heard, at 100 %
        self.playing, self.jump = False, None  # jump: (track, position), done once the sound has faded out
        self.now, self.step, self.left, self.goal = np.zeros(SLOTS), np.zeros(SLOTS), 0, np.zeros(SLOTS)

    # what the window calls ------------------------------------------------------------------------------------
    def can(self, mode, track=None):
        track = track or self.track
        return bool(track) and (mode == "song" or mode[0] in track.ready)

    def set_mode(self, mode):
        with self.lock:
            if self.can(mode, self.target()[0]):
                self.mode = mode

    def set_volume(self, volume):
        with self.lock:
            self.volume = min(1.0, max(0.0, volume))

    def set_part(self, part, volume):
        with self.lock:
            self.parts[part] = min(1.0, max(0.0, volume))

    def set_only(self, part):
        with self.lock:
            self.only = part

    def target(self):
        """The song and position that are playing, or that are about to."""
        with self.lock:
            return self.jump or (self.track, self.track.position if self.track else 0)

    def toggle(self):
        with self.lock:
            track, position = self.target()
            if not track:
                return
            self.playing = not self.playing
            if self.playing and position >= track.memory.shape[1]:
                self.jump = (track, 0)
            self._settle()

    def seek(self, position):
        with self.lock:
            track = self.target()[0]
            if track:
                self.jump = (track, int(min(max(0, position), track.memory.shape[1])))
                self._settle()

    def open(self, track):
        """Goes to another song (or to none), where it was left."""
        with self.lock:
            if track is self.target()[0]:
                return
            self.jump = (track, track.position if track else 0)
            if not track:
                self.playing = False
            self._settle()

    def _settle(self):
        """Nothing is sounding: the jump needs no fade."""
        if self.jump and not self.now.any():
            self.track, position = self.jump
            if self.track:
                self.track.position = position
                if not self.can(self.mode):
                    self.mode = "song"
            self.jump = None

    # the sound ------------------------------------------------------------------------------------------------
    def _runs(self):
        """The position moves on, even when every slider is at 0."""
        return self.playing and not self.jump and self.track is not None

    def _wanted(self):
        if not self._runs():
            return np.zeros(SLOTS)
        weights = np.zeros(SLOTS)
        slot = {"A": 1, "B": 2}.get(self.mode[0])
        if self.mode == "song":
            weights[0] = 1
        elif self.mode == "B4":
            vocals, drums, bass, other = (float(p == self.only) if self.only else self.parts[p] for p in PARTS)
            weights[:] = other, 0, vocals - other, drums - other, bass - other
        elif self.mode[1] == "+":
            weights[slot] = 1
        else:
            weights[0], weights[slot] = 1, self.volume - 1
        return weights * self.track.gain

    def render(self, count):
        """The next count samples [count, 2]."""
        out, at = np.zeros((count, 2), np.float32), 0
        with self.lock:
            while at < count:
                self._settle()
                goal = self._wanted()
                if (goal != self.goal).any():
                    self.goal, self.left, self.step = goal, RAMP, (goal - self.now) / RAMP
                if not self.left and not self._runs():
                    break
                track = self.track
                size = min(count - at, track.memory.shape[1] - track.position, self.left or count)
                for slot in range(SLOTS):
                    if self.now[slot] or (self.left and self.step[slot]):
                        part = track.memory[slot, track.position : track.position + size]
                        if self.left:
                            ramp = self.now[slot] + self.step[slot] * np.arange(1, size + 1)
                            out[at : at + size] += part * ramp[:, None].astype(np.float32)
                        else:
                            out[at : at + size] += part * np.float32(self.now[slot])
                if self.left:
                    self.left -= size
                    self.now = self.now + self.step * size if self.left else self.goal.copy()
                track.position += size
                at += size
                if track.position >= track.memory.shape[1]:  # the end of the song
                    self.playing = self.playing and self.jump is not None
                    self.now, self.goal, self.left = np.zeros(SLOTS), np.zeros(SLOTS), 0
        return np.clip(out, -1, 1, out=out)

    def silent(self):
        with self.lock:
            return not self.now.any() and not self._runs()


class Format(ctypes.Structure):
    _pack_ = 1
    _fields_ = [("tag", wintypes.WORD), ("channels", wintypes.WORD), ("rate", wintypes.DWORD), ("bytes", wintypes.DWORD),
                ("align", wintypes.WORD), ("bits", wintypes.WORD), ("extra", wintypes.WORD)]


class Header(ctypes.Structure):
    _fields_ = [("data", ctypes.c_void_p), ("size", wintypes.DWORD), ("recorded", wintypes.DWORD), ("user", ctypes.c_size_t),
                ("flags", wintypes.DWORD), ("loops", wintypes.DWORD), ("next", ctypes.c_void_p), ("reserved", ctypes.c_size_t)]


class Output(threading.Thread):
    """Feeds the default sound device while there is something to hear, and lets go of it otherwise."""
    SIZE, COUNT = 882, 6  # 6 x 20 ms: a key press is heard after about 0.12 s

    def __init__(self, player, mute=False):
        super().__init__(daemon=True)
        self.player, self.mute, self.error, self.running, self.late = player, mute, None, True, 0

    def run(self):
        ctypes.windll.kernel32.SetThreadPriority(wintypes.HANDLE(-2), 15)
        while self.running:
            if self.player.silent():
                threading.Event().wait(0.03)
                continue
            try:
                self.error = None
                self.feed()
            except OSError as error:
                self.player.playing = False
                self.error = f"音を出せません ({error})"
                self.player.render(RAMP * 2)  # lets the fade-out end, so that the next try starts from silence

    def feed(self):
        winmm, kernel = ctypes.windll.winmm, ctypes.windll.kernel32

        def check(code):
            if code:
                raise OSError(f"waveOut {code}")

        kernel.CreateEventW.restype = wintypes.HANDLE
        event = wintypes.HANDLE(kernel.CreateEventW(None, False, False, None))
        device, form = wintypes.HANDLE(), Format(3, 2, RATE, RATE * 8, 8, 32, 0)
        try:
            check(winmm.waveOutOpen(ctypes.byref(device), wintypes.UINT(0xFFFFFFFF), ctypes.byref(form), event,
                                    ctypes.c_void_p(0), 0x50000))  # CALLBACK_EVENT
            buffers = [(ctypes.c_float * (self.SIZE * 2))() for _ in range(self.COUNT)]
            headers = [Header(ctypes.addressof(b), ctypes.sizeof(b)) for b in buffers]
            size = ctypes.sizeof(Header)
            for header in headers:
                check(winmm.waveOutPrepareHeader(device, ctypes.byref(header), size))
                header.flags |= 1  # WHDR_DONE: free to fill
            quiet, first = 0, True
            while self.running and quiet < 25:  # half a second of silence closes the device
                free = [i for i in range(self.COUNT) if headers[i].flags & 1]
                if len(free) == self.COUNT and not first:
                    self.late += 1
                first = False
                for i in free:
                    sound = self.player.render(self.SIZE)
                    if self.mute:
                        sound[:] = 0
                    ctypes.memmove(buffers[i], sound.ctypes.data, sound.nbytes)
                    check(winmm.waveOutWrite(device, ctypes.byref(headers[i]), size))
                    quiet = quiet + 1 if self.player.silent() else 0
                if kernel.WaitForSingleObject(event, 1000):
                    raise OSError("音の機器が応答しません")
        finally:
            if device:
                winmm.waveOutReset(device)
                for header in headers if "headers" in locals() else ():
                    winmm.waveOutUnprepareHeader(device, ctypes.byref(header), ctypes.sizeof(Header))
                winmm.waveOutClose(device)
            kernel.CloseHandle(event)
