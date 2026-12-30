"""The window of the listening tool (backlog 1.1406). Writes no settings and no log; song names are only shown."""
import collections
import ctypes
import os
import sys
import tkinter as tk
from ctypes import wintypes
from tkinter import ttk

from jobs import LONGEST, Queue
from player import MODES, PARTS, RATE, Output, Player

BACK, PANEL, TEXT, DIM = "#1c1e22", "#282b31", "#e8e8e8", "#a0a4ab"
COLORS = {"s": "#8a9099", "A": "#3f8fd9", "B": "#d98a3f"}
TITLES = {"song": "元の曲", "A-": "A ボーカルなし", "A+": "A ボーカルのみ", "B-": "B ボーカルなし", "B+": "B ボーカルのみ", "B4": "B 4 パート"}
PART_NAMES = {"vocals": "ボーカル", "drums": "ドラム", "bass": "ベース", "other": "その他"}
MEMORY = 5 * 8 * RATE / 1e6  # MB per second of a song
NAMES = {"A": "A = Kim 版 (ボーカルだけを取り出すモデル)", "B": "B = Stem Fission v1-Small、音の誤りを直した後の版 (4 パートに分けるモデル)"}
HELP = ("1〜6 聴く音   Space 再生・停止   ← → 5 秒   ↑ ↓ 曲   Home 先頭   [ ] ボーカルの音量   0 ボーカルを消す   "
        "V D B O そのパートだけ (もう一度で戻す)   Esc この曲の処理をやめる   Delete 一覧から外す")


def clock(seconds):
    return f"{int(seconds) // 60}:{int(seconds) % 60:02d}"


class Drops:
    """Files dropped on the window. The callback only stores the paths: Tk must not be called from inside it."""

    def __init__(self, window):
        user, shell = ctypes.windll.user32, ctypes.windll.shell32
        kind = ctypes.WINFUNCTYPE(ctypes.c_ssize_t, wintypes.HWND, wintypes.UINT, ctypes.c_size_t, ctypes.c_ssize_t)
        user.SetWindowLongPtrW.restype = user.CallWindowProcW.restype = ctypes.c_ssize_t
        user.SetWindowLongPtrW.argtypes = [wintypes.HWND, ctypes.c_int, kind]
        user.CallWindowProcW.argtypes = [ctypes.c_ssize_t, wintypes.HWND, wintypes.UINT, ctypes.c_size_t, ctypes.c_ssize_t]
        shell.DragQueryFileW.argtypes = [ctypes.c_size_t, wintypes.UINT, wintypes.LPWSTR, wintypes.UINT]
        shell.DragFinish.argtypes = [ctypes.c_size_t]
        self.paths = collections.deque()

        def handle(hwnd, message, wide, long):
            if message != 0x233:  # WM_DROPFILES
                return user.CallWindowProcW(self.before, hwnd, message, wide, long)
            for i in range(shell.DragQueryFileW(wide, 0xFFFFFFFF, None, 0)):
                text = ctypes.create_unicode_buffer(shell.DragQueryFileW(wide, i, None, 0) + 1)
                shell.DragQueryFileW(wide, i, text, len(text))
                self.paths.append(text.value)
            shell.DragFinish(wide)
            return 0

        self.keep = kind(handle)
        self.hwnd = int(window.wm_frame(), 16)
        self.before = user.SetWindowLongPtrW(self.hwnd, -4, self.keep)
        shell.DragAcceptFiles(wintypes.HWND(self.hwnd), True)


class Window:
    def __init__(self, root, queue=None, mute=False):
        self.root, self.queue, self.player = root, queue or Queue(), Player()
        self.output = Output(self.player, mute)
        self.selected, self.rows, self.message, self.drawn, self.head = None, {}, "", None, None
        root.title("ボーカルの聴き比べ (試験用、4 パート版)")
        root.configure(bg=BACK)
        s = self.scale = root.winfo_fpixels("1i") / 96
        px = lambda n: int(n * s)
        root.geometry(f"{px(1040)}x{px(740)}")
        root.minsize(px(900), px(640))
        font = lambda size, bold=False: ("Yu Gothic UI", size, "bold" if bold else "normal")

        style = ttk.Style(root)
        style.theme_use("clam")
        style.configure("Treeview", background=PANEL, fieldbackground=PANEL, foreground=TEXT, font=font(10), rowheight=px(26), borderwidth=0)
        style.configure("Treeview.Heading", background=BACK, foreground=DIM, font=font(9), relief="flat")
        style.map("Treeview.Heading", background=[("active", BACK)])
        style.map("Treeview", background=[("selected", "#44506a")], foreground=[("selected", TEXT)])

        def label(parent, text="", size=10, color=TEXT, **more):
            return tk.Label(parent, text=text, bg=parent["bg"], fg=color, font=font(size), anchor="w", justify="left", **more)

        def button(parent, text, action, **more):
            made = tk.Label(parent, text=text, bg=PANEL, fg=TEXT, font=font(10), padx=px(12), pady=px(5), cursor="hand2", **more)
            made.bind("<Button-1>", lambda _: action())
            return made

        bottom = tk.Frame(root, bg=BACK)
        bottom.pack(side="bottom", fill="x", padx=px(14), pady=(0, px(10)))
        self.status = label(bottom, color="#f0c060")
        self.status.pack(fill="x")
        for text in NAMES.values():
            label(bottom, text, 9, DIM).pack(fill="x")
        self.memory = label(bottom, "", 9, DIM)
        self.memory.pack(fill="x")
        helper = label(bottom, HELP, 9, DIM)
        helper.pack(fill="x", pady=(px(4), 0))
        helper.bind("<Configure>", lambda e: helper.configure(wraplength=e.width))

        controls = tk.Frame(root, bg=BACK)
        controls.pack(side="bottom", fill="x", padx=px(14), pady=px(8))
        self.title = label(controls, size=12)
        self.title.pack(fill="x")
        self.bar = tk.Canvas(controls, height=px(64), bg=PANEL, highlightthickness=0, cursor="hand2")
        self.bar.pack(fill="x", pady=px(6))
        self.bar.bind("<Button-1>", self.on_bar)
        self.bar.bind("<B1-Motion>", self.on_bar)
        self.bar.bind("<Configure>", lambda _: self.draw_wave())
        row = tk.Frame(controls, bg=BACK)
        row.pack(fill="x")
        self.play = button(row, "再生", self.player.toggle, width=5)
        self.play.pack(side="left")
        self.time = label(row, "0:00 / 0:00", 11)
        self.time.pack(side="left", padx=px(12))
        button(row, "一覧から外す", self.remove).pack(side="right")
        button(row, "全部の処理をやめる", self.stop_all).pack(side="right", padx=px(8))
        button(row, "この曲の処理をやめる", self.stop_one).pack(side="right")

        modes = tk.Frame(controls, bg=BACK)
        modes.pack(fill="x", pady=(px(10), px(4)))
        self.modes = {}
        for i, mode in enumerate(MODES):
            modes.columnconfigure(i, weight=1, uniform="mode")
            made = tk.Label(modes, font=font(12, True), pady=px(12), cursor="hand2")
            made.grid(row=0, column=i, sticky="ew", padx=(0 if i == 0 else px(6), 0))
            made.bind("<Button-1>", lambda _, m=mode: self.choose(m))
            self.modes[mode] = made
        volume = tk.Frame(controls, bg=BACK)
        volume.pack(fill="x", pady=(px(6), 0))
        self.volume_text = label(volume)
        self.volume_text.pack(side="left")
        self.volume = tk.Scale(volume, from_=0, to=100, orient="horizontal", showvalue=False, bg="#c8ccd2", troughcolor=PANEL,
                               activebackground="#ffffff", highlightthickness=0, bd=0, sliderrelief="flat", width=px(16),
                               sliderlength=px(18), takefocus=0, command=lambda v: self.set_volume(int(v)))
        self.volume.pack(side="left", fill="x", expand=True, padx=(px(12), 0))

        parts = tk.Frame(controls, bg=BACK)
        parts.pack(fill="x", pady=(px(8), 0))
        self.parts, self.only = {}, {}
        for i, part in enumerate(PARTS):
            parts.columnconfigure(i, weight=1, uniform="part")
            box = tk.Frame(parts, bg=BACK)
            box.grid(row=0, column=i, sticky="ew", padx=(0 if i == 0 else px(14), 0))
            text = label(box)
            text.grid(row=0, column=0, sticky="w")
            only = tk.Label(box, text=f"これだけ ({part[0].upper()})", font=font(9), padx=px(8), pady=px(2), cursor="hand2")
            only.grid(row=0, column=1, sticky="e")
            only.bind("<Button-1>", lambda _, p=part: self.toggle_only(p))
            slider = tk.Scale(box, from_=0, to=100, orient="horizontal", showvalue=False, bg="#c8ccd2", troughcolor=PANEL,
                              activebackground="#ffffff", highlightthickness=0, bd=0, sliderrelief="flat", width=px(16),
                              sliderlength=px(18), takefocus=0)
            slider.set(100)
            slider.configure(command=lambda v, p=part: self.set_part(p, int(v)))
            slider.grid(row=1, column=0, columnspan=2, sticky="ew", pady=(px(4), 0))
            box.columnconfigure(0, weight=1)
            self.parts[part], self.only[part] = (text, slider), only

        frame = tk.Frame(root, bg=BACK)
        frame.pack(fill="both", expand=True, padx=px(14), pady=(px(12), 0))
        columns = {"name": ("曲", 380), "note": ("今の様子", 230), "A": ("A の処理時間", 160), "B": ("B の処理時間", 160)}
        self.list = ttk.Treeview(frame, columns=list(columns), show="headings", selectmode="browse", takefocus=0)
        for name, (text, width) in columns.items():
            self.list.heading(name, text=text, anchor="w")
            self.list.column(name, width=px(width), anchor="w", stretch=name == "name")
        scroll = tk.Scrollbar(frame, command=self.list.yview)
        self.list.configure(yscrollcommand=scroll.set)
        scroll.pack(side="right", fill="y")
        self.list.pack(fill="both", expand=True)
        self.list.bind("<Button-1>", self.on_list)
        self.empty = tk.Label(frame, text="音声か動画のファイルを、この窓へ落としてください\n(何曲でも続けて落とせます)", bg=PANEL, fg=DIM, font=font(14))
        self.empty.place(relx=0.5, rely=0.55, anchor="center")

        keys = {"<space>": self.player.toggle, "<Left>": lambda: self.move(-5), "<Right>": lambda: self.move(5),
                "<Up>": lambda: self.neighbour(-1), "<Down>": lambda: self.neighbour(1), "<Home>": lambda: self.player.seek(0),
                "<bracketleft>": lambda: self.volume.set(self.volume.get() - 10), "<Escape>": self.stop_one,
                "<bracketright>": lambda: self.volume.set(self.volume.get() + 10), "<Delete>": self.remove,
                "<Key-0>": lambda: self.volume.set(0), "<KP_0>": lambda: self.volume.set(0)}
        for part in PARTS:
            keys[f"<Key-{part[0]}>"] = lambda p=part: self.toggle_only(p)
        for i, mode in enumerate(MODES, 1):
            keys[f"<Key-{i}>"] = keys[f"<KP_{i}>"] = lambda m=mode: self.choose(m)
        for key, action in keys.items():
            root.bind(key, lambda _, a=action: a() and None)
        root.protocol("WM_DELETE_WINDOW", self.close)
        root.report_callback_exception = lambda kind, error, trace: self.say(f"道具の中の誤り: {kind.__name__}")
        root.update_idletasks()
        self.drops = Drops(root)
        ctypes.windll.imm32.ImmAssociateContextEx(wintypes.HWND(self.drops.hwnd), None, 1)  # keys, not Japanese input
        ctypes.windll.imm32.ImmAssociateContextEx(wintypes.HWND(root.winfo_id()), None, 0)
        root.focus_set()
        self.queue.start()
        self.output.start()
        self.tick()

    # actions --------------------------------------------------------------------------------------------------
    def say(self, text):
        self.message = text

    def add(self, path):
        if os.path.isdir(path):
            return self.say("フォルダは受け取れません。ファイルを落としてください")
        song = self.queue.add(path)
        self.rows[song] = self.list.insert("", "end", values=(song.name, "", "", ""))
        self.list.see(self.rows[song])
        self.empty.place_forget()
        if not self.selected:
            self.select(song)

    def select(self, song):
        self.selected = song
        self.list.selection_set([self.rows[song]] if song else [])
        if song:
            self.list.see(self.rows[song])
        self.player.open(song.track if song else None)
        self.say("")

    def on_list(self, event):
        row = self.list.identify_row(event.y)
        for song, name in self.rows.items():
            if name == row:
                self.select(song)
        return None if self.list.identify_region(event.x, event.y) == "separator" else "break"

    def neighbour(self, step):
        songs = list(self.rows)
        if self.selected:
            self.select(songs[min(len(songs) - 1, max(0, songs.index(self.selected) + step))])

    def choose(self, mode):
        if self.selected and not self.player.can(mode, self.selected.track):
            return self.say(f"「{TITLES[mode]}」は、まだ聴けません")
        self.player.set_mode(mode)
        self.say("")

    def set_volume(self, percent):
        self.player.set_volume(percent / 100)

    def set_part(self, part, percent):
        if round(self.player.parts[part] * 100) == percent:
            return  # Tk reports the first value too
        self.player.set_part(part, percent / 100)
        self.player.set_only(None)
        self.choose("B4")

    def toggle_only(self, part):
        """Only this part, at 100 %. The sliders stay where they are."""
        if not self.selected or not self.player.can("B4", self.selected.track):
            return self.choose("B4")
        again = self.player.mode == "B4" and self.player.only == part
        self.player.set_only(None if again else part)
        self.choose("B4")

    def move(self, seconds):
        track, position = self.player.target()
        if track:
            self.player.seek(position + seconds * RATE)

    def on_bar(self, event):
        if self.selected and self.selected.track:
            self.player.seek(event.x / max(1, self.bar.winfo_width()) * self.selected.track.memory.shape[1])

    def stop_one(self):
        if self.selected:
            self.queue.stop(self.selected)

    def stop_all(self):
        for song in self.rows:
            self.queue.stop(song)

    def remove(self):
        song = self.selected
        if not song:
            return
        songs = list(self.rows)
        at = songs.index(song)
        rest = songs[at + 1 : at + 2] or songs[max(0, at - 1) : at]
        self.queue.remove(song)
        self.list.delete(self.rows.pop(song))
        self.select(rest[0] if rest else None)
        if not self.rows:
            self.empty.place(relx=0.5, rely=0.55, anchor="center")

    def close(self):
        self.output.running = False
        self.root.withdraw()
        self.queue.close()
        self.root.destroy()

    # drawing --------------------------------------------------------------------------------------------------
    def took(self, song, model):
        state = song.state[model]
        if state == "run":
            return f"{song.share[model]:.0%}" if model in song.ready else "準備中"
        if state == "done":
            return f"{song.took[model]:.1f} 秒 + 準備 {song.ready[model]:.1f}"
        return {"wait": "—", "stop": "やめた", "error": "できませんでした"}[state]

    def draw_wave(self):
        self.bar.delete("all")
        self.head = None
        self.drawn = self.selected if self.selected and self.selected.peaks else None
        if self.drawn:
            width, height, peaks = self.bar.winfo_width(), self.bar.winfo_height(), self.drawn.peaks
            top = max(peaks) or 1
            for x in range(0, width, 2):
                half = peaks[min(len(peaks) - 1, x * len(peaks) // width)] / top * (height / 2 - 4)
                self.bar.create_line(x, height / 2 - half - 1, x, height / 2 + half + 1, fill="#5b6470")
            self.head = self.bar.create_line(0, 0, 0, height, fill="#ffffff", width=2)

    def tick(self):
        while self.drops.paths:
            self.add(self.drops.paths.popleft())
        for song, row in self.rows.items():
            note = song.note or "できました"
            if song.stop and not song.finished():
                note = "やめています" if "run" in song.state.values() else "やめました"
            values = (song.name, note, self.took(song, "A"), self.took(song, "B"))
            if tuple(self.list.item(row, "values")) != values:
                self.list.item(row, values=values)
        song, player = self.selected, self.player
        if song and song.track and player.target()[0] is not song.track:
            player.open(song.track)  # its sound has just been read
        if (song if song and song.peaks else None) is not self.drawn:
            self.draw_wave()
        track, position = player.target()
        length = track.memory.shape[1] if track else 0
        if self.head:
            x = position / max(1, length) * self.bar.winfo_width()
            self.bar.coords(self.head, x, 0, x, self.bar.winfo_height())
        self.time["text"] = f"{clock(position / RATE)} / {clock(length / RATE)}"
        self.play["text"] = "停止" if player.playing else "再生"
        cut = f"   (長いので、はじめの {LONGEST // 60} 分だけ)" if song and song.track and song.cut else ""
        self.title["text"] = song.name + cut if song else ""
        percent = round(player.volume * 100)
        self.volume_text["text"] = f"2 と 4 に残すボーカルの音量  {percent}%"
        for i, mode in enumerate(MODES, 1):
            can, on = player.can(mode, track), bool(track) and player.mode == mode
            text = f"{mode[0]} ボーカル {percent}%" if mode[1] == "-" and percent else TITLES[mode]
            self.modes[mode].configure(text=f"{i}  {text}", bg=COLORS[mode[0]] if on else PANEL, fg="#101215" if on else TEXT if can else "#62666d")
        for part, (text, slider) in self.parts.items():
            on = player.only == part
            text["text"] = f"{PART_NAMES[part]}  {'100% (これだけ)' if on else '消音中' if player.only else f'{slider.get()}%'}"
            text["fg"] = TEXT if player.can("B4", track) and player.only in (None, part) else "#62666d"
            self.only[part].configure(bg=COLORS["B"] if on else PANEL, fg="#101215" if on else TEXT)
        held = sum(s.track.memory.shape[1] for s in self.rows if s.track) / RATE * MEMORY
        self.memory["text"] = f"音が使っているメモリ {held / 1000:.1f} GB (1 分の曲で約 {MEMORY * 60:.0f} MB)"
        self.status["text"] = self.output.error or self.message
        self.root.after(50, self.tick)


def main():
    ctypes.windll.shcore.SetProcessDpiAwareness(1)
    sys.setswitchinterval(0.001)  # the sound must not wait for the drawing
    root = tk.Tk()
    Window(root)
    root.mainloop()
