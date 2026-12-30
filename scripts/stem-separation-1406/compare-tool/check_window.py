"""Operates the real window on a hidden Windows desktop: nothing appears on the screen, takes the focus or makes a sound.
The separation is replaced by a stand-in, so the GPU is not used.

    python check_window.py <folder of the tool> <folder for pictures> <three sound files>
    python check_window.py <folder of the tool> <folder for pictures> <sound file> --real

--real starts app.pyw as start.cmd does and closes it, then separates one song in the window with the real models
(only through run-heavy.ps1 -Gpu, which holds the GPU lock).
"""
import ctypes
import subprocess
import sys
import time
import zlib
from ctypes import wintypes
from pathlib import Path

tool, work = Path(sys.argv[1]), Path(sys.argv[2])
sys.path[:0] = [str(tool), str(tool / "lib")]


def stand_in(pipe, name, tag, samples):
    import separate
    memory = separate.shared(tag, samples)
    time.sleep(0.3)
    pipe.send(("ready", 0))
    for i in range(10):
        time.sleep(0.4)
        pipe.send(("part", (i + 1) / 10))
    for i in range(5)[separate.SLOT[name]]:
        memory[i] = memory[0] * (0.5 if name == "A" else 0.3)
    pipe.send(("error", "試しの失敗") if name == "B" and samples < 44100 * 5 else ("done", 1.5))


def on_hidden_desktop(program, *arguments, act=lambda desktop: None):
    user, kernel = ctypes.windll.user32, ctypes.windll.kernel32
    user.CreateDesktopW.restype = wintypes.HANDLE
    desktop = user.CreateDesktopW("stem-compare-check", None, None, 0, 0x10000000, None)

    class Startup(ctypes.Structure):
        _fields_ = [("cb", wintypes.DWORD), ("a", wintypes.LPWSTR), ("desktop", wintypes.LPWSTR), ("rest", ctypes.c_byte * 80)]

    start, info = Startup(), (ctypes.c_void_p * 3)()
    start.cb, start.desktop = 104, "stem-compare-check"
    line = ctypes.create_unicode_buffer(subprocess.list2cmdline([program, "-B", *arguments]))
    assert kernel.CreateProcessW(None, line, None, None, False, 0x08000000, None, None, ctypes.byref(start), info), ctypes.GetLastError()
    act(wintypes.HANDLE(desktop))
    ended = kernel.WaitForSingleObject(ctypes.c_void_p(info[0]), 120000) == 0
    kernel.TerminateProcess(ctypes.c_void_p(info[0]), 9)
    user.CloseDesktop(wintypes.HANDLE(desktop))
    return ended


def close_windows(desktop):
    """Presses the close button of the tool when it has had time to open."""
    user, found = ctypes.windll.user32, []
    text = ctypes.create_unicode_buffer(200)

    def each(hwnd, _):
        user.GetWindowTextW(wintypes.HWND(hwnd), text, 200)
        if user.IsWindowVisible(wintypes.HWND(hwnd)) and "聴き比べ" in text.value:
            found.append((hwnd, text.value))
        return True

    kind = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)(each)
    end = time.time() + 20
    while not found and time.time() < end:
        time.sleep(0.5)
        user.EnumDesktopWindows(desktop, kind, None)
    time.sleep(1)
    print("app.pyw opened:", [t for _, t in found])
    user.PostMessageW(wintypes.HWND(found[0][0]), 0x10, None, None)


def picture(root, name):
    root.update()
    user, gdi = ctypes.windll.user32, ctypes.windll.gdi32
    for f in (user.GetDC, gdi.CreateCompatibleDC, gdi.CreateCompatibleBitmap, gdi.SelectObject):
        f.restype = ctypes.c_void_p
    hwnd, box = wintypes.HWND(int(root.wm_frame(), 16)), wintypes.RECT()
    user.GetWindowRect(hwnd, ctypes.byref(box))
    width, height = box.right - box.left, box.bottom - box.top
    screen = ctypes.c_void_p(user.GetDC(None))
    dc = ctypes.c_void_p(gdi.CreateCompatibleDC(screen))
    bitmap = ctypes.c_void_p(gdi.CreateCompatibleBitmap(screen, width, height))
    gdi.SelectObject(dc, bitmap)
    user.PrintWindow(hwnd, dc, 2)
    head = (ctypes.c_int * 11)(40, width, -height, 1 | 32 << 16)
    data = ctypes.create_string_buffer(width * height * 4)
    gdi.GetDIBits(dc, bitmap, 0, height, data, head, 0)
    import numpy as np
    pixels = np.frombuffer(data, np.uint8).reshape(height, width, 4)[..., 2::-1]
    rows = np.concatenate((np.zeros((height, 1), np.uint8), pixels.reshape(height, -1)), 1).tobytes()
    chunk = lambda kind, body: len(body).to_bytes(4, "big") + kind + body + zlib.crc32(kind + body).to_bytes(4, "big")
    size = width.to_bytes(4, "big") + height.to_bytes(4, "big") + b"\x08\x02\0\0\0"
    (work / name).write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", size) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


def inside(files, log, real):
    import tkinter as tk

    import jobs
    import separate
    import window

    class Open:
        enter = staticmethod(lambda model: None)
        leave = staticmethod(lambda: None)

    ctypes.windll.shcore.SetProcessDpiAwareness(1)
    sys.setswitchinterval(0.001)
    root = tk.Tk()
    app = window.Window(root, jobs.Queue(Open(), separate.run if real else stand_in), mute=True)
    errors = []
    root.report_callback_exception = lambda kind, error, trace: errors.append(repr(error))
    player = app.player

    def drop(paths):
        """What Explorer sends."""
        kernel = ctypes.windll.kernel32
        kernel.GlobalAlloc.restype = kernel.GlobalLock.restype = ctypes.c_void_p
        body = (20).to_bytes(4, "little") + bytes(12) + (1).to_bytes(4, "little") + ("\0".join(paths) + "\0\0").encode("utf-16-le")
        handle = ctypes.c_void_p(kernel.GlobalAlloc(0x42, len(body)))
        ctypes.memmove(kernel.GlobalLock(handle), body, len(body))
        kernel.GlobalUnlock(handle)
        assert ctypes.windll.user32.PostMessageW(wintypes.HWND(app.drops.hwnd), 0x233, handle, None)

    def wait(what, until, limit=40):
        end = time.time() + limit
        while not until():
            assert time.time() < end, f"timeout: {what}, {[(s.state, s.note) for s in app.rows]} {errors}"
            root.update()
            time.sleep(0.01)

    def key(name):
        root.focus_force()
        root.event_generate(name)
        root.update()

    def rest(seconds):
        end = time.time() + seconds
        while time.time() < end:
            root.update()
            time.sleep(0.01)

    rest(0.3)
    if real:
        drop(files)
        wait("song", lambda: app.rows and next(iter(app.rows)).finished(), 300)
        song = next(iter(app.rows))
        key("<space>")
        for number in range(1, 7):
            key(f"<Key-{number}>")
            rest(0.4)
            assert player.mode == window.MODES[number - 1]
        picture(root, "5-real.png")
        print("real models:", song.state, repr(song.note), "| errors:", errors, app.output.error, file=log)
        assert song.state == {"A": "done", "B": "done"} and not errors
        return app.close()
    picture(root, "1-empty.png")
    drop(files[:2])
    drop([files[2], str(work)])
    wait("four rows", lambda: len(app.rows) == 3)
    print("dropped 3 files and a folder:", len(app.rows), "songs, message:", app.message, file=log)
    one, two, three = app.rows
    wait("song 1 readable", lambda: one.track and player.target()[0] is one.track)
    key("<space>")
    rest(0.6)
    assert player.playing and one.track.position > 4000 and not one.track.ready
    key("<Key-2>")
    assert player.mode == "song" and "まだ" in app.message
    first = app.message
    key("<Key-d>")
    app.parts["bass"][1].set(70)
    rest(0.2)
    assert player.mode == "song" and player.only is None and "まだ" in app.message
    app.parts["bass"][1].set(100)
    rest(0.1)
    print("the song plays before anything is separated; key 2 says:", first, file=log)
    wait("A", lambda: "A" in one.track.ready)
    assert one.state["B"] != "done"
    key("<Key-3>")
    rest(0.3)
    assert player.mode == "A+" and player.playing
    picture(root, "2-A-ready.png")
    wait("B", lambda: "B" in one.track.ready)
    for number, mode in enumerate(window.MODES, 1):
        before = one.track.position
        key(f"<Key-{number}>")
        rest(0.1)
        assert player.mode == mode and 0 < one.track.position - before < 44100
    key("<Key-2>")
    key("<bracketright>")
    key("<bracketright>")
    rest(0.1)
    assert abs(player.volume - 0.2) < 1e-9
    picture(root, "3-volume.png")
    app.parts["bass"][1].set(40)
    rest(0.2)
    assert player.mode == "B4" and player.parts == {"vocals": 1, "drums": 1, "bass": 0.4, "other": 1} and player.only is None
    picture(root, "6-parts.png")
    key("<Key-d>")
    rest(0.1)
    assert player.only == "drums" and player.mode == "B4"
    picture(root, "7-only-drums.png")
    key("<Key-b>")
    assert player.only == "bass"
    key("<Key-b>")
    assert player.only is None and player.parts["bass"] == 0.4
    key("<Key-v>")
    app.parts["drums"][1].set(0)
    rest(0.2)
    assert player.only is None and player.parts["drums"] == 0
    key("<Key-2>")
    key("<Key-o>")
    assert player.mode == "B4" and player.only == "other"
    key("<Key-o>")
    print("four parts:", {p: app.parts[p][0]["text"] for p in app.parts}, "|", app.memory["text"], file=log)
    key("<Key-2>")
    print("volume 20%:", app.modes["A-"]["text"], "/", app.volume_text["text"], file=log)
    key("<Key-0>")
    rest(0.1)
    assert player.volume == 0
    key("<Home>")
    rest(0.2)
    assert one.track.position < 44100
    key("<Right>")
    rest(0.2)
    assert one.track.position > 5 * 44100
    app.bar.event_generate("<Button-1>", x=app.bar.winfo_width() // 2, y=5)
    rest(0.2)
    assert abs(one.track.position / one.track.memory.shape[1] - 0.5) < 0.1
    key("<Down>")
    assert app.selected is two
    wait("song 2 is running", lambda: two.state["A"] == "run" and two.share["A"] > 0)
    key("<Escape>")
    wait("song 2 stopped", lambda: two.finished())
    assert two.state == {"A": "stop", "B": "stop"} and two.track
    wait("song 3", lambda: three.finished())
    assert three.state == {"A": "done", "B": "error"}, three.state
    rest(0.2)
    picture(root, "4-end.png")
    print("stopped song:", two.note, "| failing model:", three.note, "| A stays playable:", player.can("A-", three.track), file=log)
    key("<Up>")
    assert app.selected is one
    key("<Delete>")
    assert app.selected is two and len(app.rows) == 2
    key("<Delete>")
    key("<Delete>")
    rest(0.3)
    assert not app.rows and player.track is None and not player.playing
    import gc
    import weakref
    gone = weakref.ref(one.track)
    del one, two, three
    gc.collect()
    print("memory of removed songs is free:", gone() is None, file=log)
    assert gone() is None
    drop(files[:1])
    wait("again", lambda: app.rows and next(iter(app.rows)).state["A"] == "run")
    process = next(iter(app.rows)).state
    begin = time.time()
    app.close()
    print(f"closing while a song is running: {time.time() - begin:.2f} s, worker thread alive: {app.queue.is_alive()}, state {process}", file=log)
    print("errors in the window:", errors, "| sound ran dry:", app.output.late, "| device error:", app.output.error, file=log)
    assert not errors and not app.queue.is_alive()


if __name__ == "__main__":
    real = "--real" in sys.argv
    if sys.argv[-1] != "--inside":
        program = sys.executable
        if real:
            program = str(Path(sys.executable).with_name("pythonw.exe"))
            print("app.pyw ended after its close button:", on_hidden_desktop(program, str(tool / "app.pyw"), act=close_windows))
        on_hidden_desktop(program, __file__, *sys.argv[1:], "--inside")
        print((work / "window.txt").read_text(encoding="utf-8"))
    else:
        import traceback
        with open(work / "window.txt", "w", encoding="utf-8") as log:
            try:
                inside([a for a in sys.argv[3:-1] if a != "--real"], log, real)
                print("all ok", file=log)
            except BaseException:
                traceback.print_exc(file=log)
