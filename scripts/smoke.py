# Copyright 2026 Boxy (bboxy450) and contributors.
# SPDX-License-Identifier: LicenseRef-bboxy450-Software-License-1.0-Draft
# Project: bboxy450-term-mobile — https://github.com/bboxy450/bboxy450-term-mobile
# Credit copied, adapted and translated reuse accurately; independent inspiration credit requested.
# Policy: https://github.com/bboxy450/bboxy450-term-mobile/blob/main/ATTRIBUTION.md

from itertools import groupby
from contextlib import contextmanager, nullcontext
import hashlib
import socketserver
import threading
import json
import os
from pathlib import Path
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "target/smoke"
NAME = "bboxy450-smoke"
APP = "com.bboxy450.term.mobile"
READY = "BBOXY_INBOX_READY"
SUSPEND = "BBOXY_INBOX_SUSPENDED"
IOS = ("xcrun", "simctl")
BUTTON = (38, 58, 88)
CARD = (21, 29, 42)
INK = (242, 238, 230)
ANSWERED = (142, 219, 187)


def run(*argv, timeout=30, **options):
    return subprocess.run(argv, check=True, timeout=timeout, **options)


def output(*argv, timeout=30, **options):
    return run(*argv, timeout=timeout, stdout=subprocess.PIPE, **options).stdout


def until(what, condition, seconds=120, process=None):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if process is not None and process.poll() is not None:
            raise RuntimeError(f"{what}: child exited with {process.returncode}")
        value = condition()
        if value:
            return value
        time.sleep(0.5)
    raise RuntimeError(f"timed out waiting for {what}")


def marker(log, token, after=None):
    lines = log.read_text(errors="replace").splitlines()
    error = next((line for line in lines if "BBOXY_INBOX_ERROR" in line), None)
    if error:
        raise RuntimeError(error)
    if after is not None:
        last = next((i for i in range(len(lines) - 1, -1, -1) if after in lines[i]), None)
        if last is None:
            return None
        lines = lines[last + 1:]
    return next((line for line in reversed(lines) if token in line), None)


def stop(process):
    if process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(timeout=5)


class Shot:
    def __init__(self, png):
        with tempfile.TemporaryDirectory(dir=OUT) as temp:
            bmp = Path(temp) / "shot.bmp"
            output("sips", "-s", "format", "bmp", png, "--out", bmp)
            data = bmp.read_bytes()
        if data[:2] != b"BM":
            raise ValueError("sips did not produce a BMP")
        offset, = struct.unpack_from("<I", data, 10)
        self.width, height, planes, bits, compression = struct.unpack_from("<iiHHI", data, 18)
        if planes != 1 or bits not in (24, 32) or compression not in (0, 3):
            raise ValueError(f"unexpected BMP encoding ({bits} bits, compression {compression})")
        self.height = abs(height)
        size = bits // 8
        stride = (self.width * size + 3) & ~3
        self.rows = [data[i:i + self.width * size] for i in
                     range(offset, offset + self.height * stride, stride)]
        if height > 0:
            self.rows.reverse()
        self.pixel_size = size

    def pixel(self, x, y):
        i = x * self.pixel_size
        return tuple(reversed(self.rows[y][i:i + 3]))

    def first_button(self):
        x = self.width * 9 // 25
        for y in range(self.height // 12, self.height // 2):
            if near(self.pixel(x, y), BUTTON) and near(self.pixel(x, y + 24), BUTTON):
                return x, y + 24
        return None

    def ink_samples(self, color, top, bottom):
        return sum(
            near(self.pixel(x, y), color)
            for x in range(self.width // 12, self.width * 2 // 3, 2)
            for y in range(max(0, top), min(self.height, bottom), 2)
        )

    def check_bold_iris(self):
        # Sample the card fill to find the third fixture row without using
        # absolute screen coordinates or depending on its text to locate it.
        card_x = self.width // 15
        tops = [next(rows) for fill, rows in groupby(
            range(self.height), lambda y: near(self.pixel(card_x, y), CARD)
        ) if fill]
        if len(tops) < 3:
            raise RuntimeError("bold iris check: third Inbox card is missing")
        top = tops[2]
        pitch = top - tops[1]
        columns = [
            sum(near(self.pixel(x, y), INK) for y in range(top, top + pitch // 5))
            for x in range(card_x, self.width // 4)
        ]
        glyphs = [
            list(run) for ink, run in groupby(enumerate(columns), lambda c: c[1] > 0) if ink
        ]
        if len(glyphs) != 4:
            raise RuntimeError(f"bold iris check: expected four glyphs, found {len(glyphs)}")
        first, _, second, _ = glyphs
        ink = min(sum(n for _, n in glyph) for glyph in (first, second))
        stem = min(sum(n >= pitch // 24 for _, n in glyph) for glyph in (first, second))
        stride = second[0][0] - first[0][0]
        evidence = f"i ink={ink}, stem={stem}px, i-to-i distance={stride}px, card pitch={pitch}px"
        if ink < pitch * pitch // 1600 or stem < pitch // 80 or stride >= pitch // 8:
            raise RuntimeError(f"bold proportional iris check failed: {evidence}")
        print(f"android: verified bold proportional iris ({evidence})")

    def inbox(self):
        card_samples = sum(
            near(self.pixel(x, y), CARD)
            for x in range(0, self.width, 8)
            for y in range(0, self.height, 8)
        )
        return self.height > self.width and card_samples > 200 and self.first_button()


def near(pixel, expected):
    return all(abs(a - b) <= 5 for a, b in zip(pixel, expected))


def capture(platform, shot):
    path = OUT / f"{platform}.png"
    def frame():
        shot(path)
        image = Shot(path)
        button = image.inbox()
        if not button:
            return None
        _, y = button
        if image.ink_samples(INK, y - image.width // 9, y - 24) >= 25:
            return button
        return None
    first_button = until(f"{platform} Inbox pixels", frame, seconds=25)
    print(f"{platform}: verified portrait Inbox cards, controls and question ink in {path}")
    return first_button


def reveal_player(udid, path, label, point=None):
    """Verify the idle hit target disappears, then reveal and tap its accessible button."""
    time.sleep(3.3)
    output(*IOS, "io", udid, "screenshot", path.with_stem(path.stem + "-idle"))
    tree = output("baguette", "describe-ui", "--udid", udid).decode()
    assert f'"{label}"' not in tree, f"{label} still visible after the fade"
    if point is None:
        frame = Shot(path)
        rows = [y for y in range(0, frame.height, 8)
                if near(frame.pixel(frame.width // 2, y), (255, 0, 0))]
        assert rows, "missing game surface"
        point = (5000, (rows[0] + rows[-1]) * 5000 // frame.height)
    output("baguette", "tap", "--udid", udid, "--x", str(point[0]), "--y", str(point[1]),
           "--width", "10000", "--height", "10000")
    output(*IOS, "io", udid, "screenshot", path.with_stem(path.stem + "-controls"))
    output("baguette", "tap", "--udid", udid, "--label", label)


def paired_artifact_smoke(udid, fixture):
    swarm = "01ARZ3NDEKTSV4RRFFQ69G5FAV"
    artifact = "01ARZ3NDEKTSV4RRFFQ69G5FAW"
    token = os.urandom(32).hex()
    red = fixture.read_bytes()
    # Replace the red i32.const with a green sky, keeping its signed LEB width.
    op = bytes.fromhex("41 80 80 fc 07 10 00")
    assert red.count(op) == 1
    green = red.replace(op, bytes.fromhex("41 80 fe 83 00 10 00"))
    builds = [red, green]
    current = 1
    observed = set()
    # Opt-in: BBOXY_SERVITOR_KITS names a directory holding the generated agenda-1.wasm and
    # agenda-2.wasm (the screen kit before and after a revision). Never committed fixtures.
    kit = "01ARZ3NDEKTSV4RRFFQ69G5FAY"
    kits = os.environ.get("BBOXY_SERVITOR_KITS")
    agenda = [Path(kits, f"agenda-{n}.wasm").read_bytes() for n in (1, 2)] if kits else []
    agenda_revision = [1]
    task_id = "01ARZ3NDEKTSV4RRFFQ69G5FAX"
    task_title = "Lantern demo"
    document_read = threading.Event()

    class Door(socketserver.StreamRequestHandler):
        def handle(self):
            self.connection.settimeout(15)
            def send(obj):
                self.wfile.write(json.dumps(obj).encode() + b"\n")
            try:
                hello = json.loads(self.rfile.readline(65536))
                if hello.get("hello", {}).get("token") != token:
                    return
                send({"hello": {"host": "WASM smoke"}})
                while line := self.rfile.readline(65536):
                    msg = json.loads(line)
                    if "seats" in msg:
                        send({"seats":[{"id":artifact,"generation":1,"name":"Demo","role":"solo","harness":"bboxy450-harness","swarm":swarm,"swarm_name":"Fixture","activity":{"kind":"idle"}}]})
                        continue
                    if "board" in msg:
                        send({"board":{"swarm":swarm,"tasks":[{"id":task_id,"title":task_title,"status":"open"}],"messages":[]}})
                        continue
                    if "task_document" in msg:
                        assert msg["task_document"] == {"swarm":swarm,"id":task_id}
                        document_read.set()
                        send({"task_document":{"swarm":swarm,"id":task_id,"body":f"# Document smoke\n\n[Play sky](artifact:{artifact}:1)","truncated":False}})
                        return
                    if "artifact" not in msg:
                        send({"error": "fixture serves artifacts"})
                        continue
                    req = msg["artifact"]
                    if req["swarm"] == swarm and req["id"] == kit and agenda:
                        revision = req.get("revision") or agenda_revision[0]
                        data = agenda[revision - 1]
                        unchanged = req.get("known") == revision and req.get("root") == "b"*64
                        observed.add((kit, req.get("revision"), revision))
                        send({"artifact": {"root":"b"*64, "id":kit, "revision":revision,
                                           "digest":hashlib.sha256(data).hexdigest(), "len":0 if unchanged else len(data)}})
                        if not unchanged:
                            self.wfile.write(data)
                        return
                    if req["swarm"] != swarm or req["id"] != artifact:
                        send({"artifact": {"error": "unknown artifact"}})
                        return
                    revision = req.get("revision") or current
                    data = builds[revision - 1]
                    unchanged = req.get("known") == revision and req.get("root") == "a"*64
                    observed.add((req.get("revision"), revision))
                    send({"artifact": {"root":"a"*64, "id":artifact, "revision":revision,
                                       "digest":hashlib.sha256(data).hexdigest(), "len":0 if unchanged else len(data)}})
                    if not unchanged:
                        self.wfile.write(data)
                    return
            except (TimeoutError, BrokenPipeError, ConnectionResetError, ValueError):
                return

    def open_link(url, label, received):
        output(*IOS, "openurl", udid, url)

        def delivered():
            if received():
                return True
            tree = json.loads(output("baguette", "describe-ui", "--udid", udid))
            if any(node.get("label") == "Open in “singularity”?" for node in tree["children"]):
                output("baguette", "tap", "--udid", udid, "--label", "Open")
            return received()

        until(label, delivered)

    def sky(label, expected):
        path = OUT / f"ios-wasm-{label}.png"
        def match():
            output(*IOS, "io", udid, "screenshot", path)
            image = Shot(path)
            return all(near(image.pixel(image.width*x//4, image.height*y//4), expected)
                       for x in (1,2,3) for y in (1,2,3))
        until(label, match, seconds=45)

    with socketserver.ThreadingTCPServer(("127.0.0.1",0),Door) as server:
        server.daemon_threads = True
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            host = f"127.0.0.1:{server.server_address[1]}"
            pairs = fixture.parent / "pairs.json"
            open_link(f"bboxy://pair?host={host}&token={token}&name=WASM", "fixture Mac paired",
                      lambda: pairs.exists() and token in pairs.read_text())
            url = f"bboxy://artifact/{swarm}/{artifact}"
            open_link(url, "live revision 1 requested", lambda: (None, 1) in observed)
            sky("live-one",(255,0,0))
            current = 2
            sky("live-two",(0,255,0))
            open_link(url + "/1", "exact revision 1 requested", lambda: (1, 1) in observed)
            sky("pinned-one",(255,0,0))
            print("iOS paired artifact followed revision 2 and opened pinned revision 1")
            # Return to Tasks and tap the actual label on the GPU-drawn board.
            # The fixture simulator has a 390 x 844 point viewport (scaled by baguette).
            output("baguette","tap","--udid",udid,"--x","32","--y","78","--width","390","--height","844")
            row_png = OUT / "ios-task-list.png"
            def locate():
                output(*IOS, "io", udid, "screenshot", row_png)
                located = subprocess.run([str(OUT/"locate-text"),str(row_png),task_title],
                                         text=True, capture_output=True)
                return located.stdout.strip().split() if located.returncode == 0 else None
            x,y = until("visible task title", locate, seconds=35)
            output("baguette","tap","--udid",udid,"--x",x,"--y",y,"--width","10000","--height","10000")
            until("task row requested its document",document_read.is_set,seconds=10)
            path = OUT / "ios-task-document.png"
            def inline():
                output(*IOS, "io", udid, "screenshot", path)
                shot = Shot(path)
                reds = [y for y in range(0,shot.height,8) if near(shot.pixel(shot.width//2,y),(255,0,0))]
                return len(reds)*8 > shot.height//8 and len(reds)*8 < shot.height*2//3
            until("WASM rendered inside the task sheet",inline,seconds=40)
            assert subprocess.run([str(OUT/"locate-text"),str(path),"Document smoke"]).returncode == 0
            reveal_player(udid, path, "Fullscreen")
            expanded = OUT / "ios-task-fullscreen.png"
            def expanded_sky():
                output(*IOS, "io", udid, "screenshot", expanded)
                shot = Shot(expanded)
                return all(near(shot.pixel(x, shot.height // 2), (255, 0, 0))
                           for x in (3, shot.width // 2, shot.width - 4))
            until("task game fills the width in fullscreen", expanded_sky, seconds=20)
            reveal_player(udid, expanded, "Exit Fullscreen")
            until("running game returned inline", inline, seconds=20)
            output("baguette","tap","--udid",udid,"--label","Done")
            until("returned to task list",locate,seconds=12)
            print(f"iOS task-row tap opened Markdown with inline WASM and closed to Tasks: {path}")
            if agenda:
                generated_screen_smoke(udid, open_link, f"bboxy://artifact/{swarm}/{kit}",
                                       lambda: (kit, None, 1) in observed, agenda_revision)
        finally:
            server.shutdown()
            thread.join()


@contextmanager
def question_door(udid, *, paste):
    token = os.urandom(32).hex()
    replies = []
    question = {
        "seat": "clipboard", "role": "Executor", "swarm": "Fixture", "node": "Mac",
        "generation": 1, "item": "draft", "kind": "question", "asked_at": 1,
        "message": "Clipboard smoke test", "schema": {"type": "string"},
    }

    if not paste:
        question["message"] = "Which test suite should I run?"
        question["schema"]["enum"] = ["Smoke", "Full suite"]

    class Door(socketserver.StreamRequestHandler):
        def handle(self):
            hello = json.loads(self.rfile.readline(65536))
            if hello.get("hello", {}).get("token") != token:
                return
            self.wfile.write(b'{"hello":{}}\n')
            for line in self.rfile:
                message = json.loads(line)
                if "questions" in message:
                    self.wfile.write(json.dumps({"questions": [question]}).encode() + b"\n")
                elif "answer" in message:
                    replies.append(message["answer"]["reply"])
                    self.wfile.write(b'{"done":{"item":"draft"}}\n')

    with paired_simulator(udid, token, Door):
        yield replies


def generated_screen_smoke(udid, open_link, url, requested, revision):
    """The generated screen kit, live from the paired fixture Mac: a finger on its button
    counts once, and revision 2 (relabelled TAPPED to COUNT) keeps the count."""
    def seen(text, label):
        png = OUT / f"ios-kit-{label}.png"
        def located():
            output(*IOS, "io", udid, "screenshot", png)
            found = subprocess.run([str(OUT/"locate-text"), str(png), text],
                                   text=True, capture_output=True)
            return found.stdout.split() if found.returncode == 0 else None
        return located
    open_link(url, "generated agenda revision 1 requested", requested)
    # The pixel font's slashed zero does not read as text: find the button by its word.
    x, y = until("agenda revision 1 shows its TAPPED button", seen("TAPPED", "agenda-1"), seconds=45)
    output("baguette","tap","--udid",udid,"--x",x,"--y",y,"--width","10000","--height","10000")
    until("one tap counted once", seen("TAPPED 1", "agenda-1-tapped"), seconds=20)
    revision[0] = 2
    until("agenda revision 2 kept the count", seen("COUNT 1", "agenda-2"), seconds=45)
    print(f"iOS generated agenda counted one tap and kept COUNT 1 across revision 2: {OUT}/ios-kit-agenda-2.png")


@contextmanager
def paired_simulator(udid, token, handler):
    with socketserver.ThreadingTCPServer(("127.0.0.1", 0), handler) as server:
        server.daemon_threads = True
        container = Path(output(*IOS, "get_app_container", udid, APP, "data").decode().strip())
        docs = container / "Documents"
        docs.mkdir(exist_ok=True)
        (docs / "pairs.json").write_text(json.dumps([
            {"host": f"127.0.0.1:{server.server_address[1]}", "token": token, "name": "Clipboard"}
        ]))
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield
        finally:
            server.shutdown()
            thread.join()


def ios_paste(udid, replies):
    path = OUT / "ios-pasted.png"
    ui = ("baguette",)
    scale = ("--width", "10000", "--height", "10000")

    def draft(color):
        output(*IOS, "io", udid, "screenshot", path)
        frame = Shot(path)
        x = frame.width * 3 // 5
        rows = [y for y in range(frame.height // 8, frame.height // 2)
                if near(frame.pixel(x, y), color)]
        if len(rows) < 24:
            return None
        middle = rows[len(rows) // 2]
        # Compare the label's glyphs while leaving the caret and system UI out.
        glyphs = [row[frame.width // 12 * frame.pixel_size : frame.width // 2 * frame.pixel_size]
                  for row in frame.rows[middle - 25 : middle + 25]]
        return str(middle * 10000 // frame.height), glyphs

    def focused():
        return draft((48, 72, 107))

    def changed(previous):
        current = focused()
        return current if current and current[1] != previous else None

    def tap(x, y):
        run(*ui, "tap", "--udid", udid, "--x", x, "--y", y, *scale, stdout=subprocess.DEVNULL)

    y, _ = until("answer field", lambda: draft(BUTTON), seconds=15)
    tap("2600", y)
    y, empty = until("focused answer", focused, seconds=15)

    run(*IOS, "pbcopy", udid, input=b"Clipboard fox")
    # A fresh simulator may show the system keyboard's QuickPath tour.
    subprocess.run([*ui, "tap", "--udid", udid, "--label", "Continue"],
                   check=False, timeout=30, stdout=subprocess.DEVNULL)
    run(*ui, "tap", "--udid", udid, "--x", "2600", "--y", y, *scale,
        "--duration", "0.8", stdout=subprocess.DEVNULL)
    output(*IOS, "io", udid, "screenshot", OUT / "ios-paste-menu.png")
    run(*ui, "tap", "--udid", udid, "--label", "Paste", "--touch")
    y, first = until("touch paste changed the draft", lambda: changed(empty), seconds=15)
    (OUT / "ios-touch-pasted.png").write_bytes(path.read_bytes())
    assert not replies, "touch paste submitted the answer"

    run(*IOS, "pbcopy", udid, input=b" jumps")
    run(*ui, "key", "--udid", udid, "--code", "KeyV", "--modifiers", "command",
        stdout=subprocess.DEVNULL)
    y, _ = until("Command-V changed the draft", lambda: changed(first), seconds=15)
    assert not replies, "keyboard paste submitted the answer"
    tap("8200", y)
    until("explicit Send reached the fixture", lambda: replies, seconds=10)
    assert replies == ["Clipboard fox jumps"], replies
    print(f"iOS touch Paste and Command-V inserted into the focused draft: {path}")


def ios(wasm=False, paste=False, history=False):
    name = os.environ.get("BBOXY_SMOKE_SIMULATOR") or (
        NAME + ("-wasm" if wasm else "-paste" if paste else "-history" if history else f"-inbox-{os.getpid()}"))
    runtimes = json.loads(output(*IOS, "list", "-j", "runtimes"))["runtimes"]
    candidates = [
        r for r in runtimes
        if r["isAvailable"] and r["identifier"].rsplit(".", 1)[-1].startswith("iOS-")
        and 17 <= int(r["version"].split(".")[0])
    ]
    if not candidates:
        raise RuntimeError("the iOS smoke needs an iOS Simulator runtime 17 or newer")
    runtime = max(candidates, key=lambda r: tuple(int(n) for n in r["version"].split(".")))
    devices = json.loads(output(*IOS, "list", "-j", "devices", "available"))["devices"]
    matches = [d for d in devices.get(runtime["identifier"], []) if d["name"] == name]
    if len(matches) > 1:
        raise ValueError(f"multiple simulators on {runtime['identifier']} are named {name}")
    if matches:
        udid = matches[0]["udid"]
        already_booted = matches[0]["state"] == "Booted"
    else:
        phones = [d for d in runtime["supportedDeviceTypes"] if d["name"].startswith("iPhone")]
        phone = next((d for d in phones if d["name"] == "iPhone 17e"), phones[0])
        udid = output(*IOS, "create", name, phone["identifier"], runtime["identifier"]).decode().strip()
        already_booted = False

    if wasm:
        run("xcrun","clang","-fobjc-arc", ROOT/"scripts/locate-text.m","-framework","Foundation",
            "-framework","Vision","-framework","CoreGraphics","-o",OUT/"locate-text")
    if not already_booted:
        run(*IOS, "boot", udid)
    try:
        run(*IOS, "bootstatus", udid, timeout=240)
        if not wasm:
            run(*IOS, "ui", udid, "appearance", "dark")
        run(*IOS, "install", udid, ROOT / "apps/ios/bboxy450-singularity-mobile.app", timeout=150)
        env = os.environ.copy()
        if wasm:
            container = Path(output(*IOS, "get_app_container", udid, APP, "data").decode().strip())
            document = container / "Documents" / "sky.wasm"
            document.parent.mkdir(exist_ok=True)
            document.write_bytes((ROOT / "crates/bboxy450-term-mobile/tests/sky.wasm").read_bytes())
            env["SIMCTL_CHILD_BBOXY_OPEN_WASM_FIXTURE"] = document.name
        log = OUT / f"ios{name.removeprefix(NAME)}.log"
        fixture = nullcontext() if wasm else question_door(udid, paste=paste)
        if history:
            import finished_chat
            env["SIMCTL_CHILD_BBOXY_OPEN_SEAT"] = finished_chat.NAME
            fixture = finished_chat.door(udid, paired_simulator)
        with fixture as replies, log.open("wb") as writer:
            app = subprocess.Popen(
                [*IOS, "launch", "--console", "--terminate-running-process", udid, APP],
                stdout=writer, stderr=subprocess.STDOUT, env=env,
            )
            try:
                line = until(f"iOS {READY} (see {log})", lambda: marker(log, READY),
                             seconds=60, process=app)
                print(line)
                if wasm:
                    path = OUT / "ios-wasm.png"
                    def rendered():
                        output(*IOS, "io", udid, "screenshot", path)
                        frame = Shot(path)
                        return all(near(frame.pixel(frame.width*x//4, frame.height*y//4), (255,0,0))
                                   for x in (1,2,3) for y in (1,2,3))
                    until("WASM sky on the iOS Metal surface", rendered, seconds=90, process=app)
                    print(f"iOS WASM document rendered red at nine screen positions in {path}")
                    paired_artifact_smoke(udid, document)
                elif history:
                    finished_chat.check(udid, replies, sys.modules[__name__])
                elif paste:
                    ios_paste(udid, replies)
                else:
                    capture("ios", lambda path: output(*IOS, "io", udid, "screenshot", path))
            finally:
                stop(app)
    finally:
        if not already_booted:
            run(*IOS, "shutdown", udid)
        if (not wasm or os.environ.get("BBOXY_SMOKE_SIMULATOR")) and not matches:
            run(*IOS, "delete", udid)


def emulator_port():
    for port in range(5560, 5682, 2):
        with socket.socket() as console, socket.socket() as adb:
            try:
                console.bind(("127.0.0.1", port))
                adb.bind(("127.0.0.1", port + 1))
                return port
            except OSError:
                continue
    raise RuntimeError("no free emulator console/ADB port pair")


def android():
    sdk = Path(os.environ["ANDROID_HOME"])
    avd = ROOT / "target/android/avd"
    avd.mkdir(parents=True, exist_ok=True)
    env = {**os.environ, "ANDROID_AVD_HOME": str(avd)}
    if not (avd / f"{NAME}.ini").is_file():
        run(sdk / "cmdline-tools/latest/bin/avdmanager", "create", "avd", "--name", NAME,
            "--package", os.environ["ANDROID_IMAGE"], "--device", "pixel_6", env=env, input=b"no\n")

    port = emulator_port()
    adb_bin = sdk / "platform-tools/adb"
    run(adb_bin, "start-server")
    def adb(*args, timeout=20, **options):
        return output(adb_bin, "-s", f"emulator-{port}", *args, timeout=timeout, **options)

    emulator_log = OUT / "android-emulator.log"
    with emulator_log.open("wb") as writer:
        emulator = subprocess.Popen(
            [sdk / "emulator/emulator", "-avd", NAME, "-port", str(port),
             "-no-window", "-no-audio", "-no-snapshot", "-gpu", "host"],
            stdout=writer, stderr=subprocess.STDOUT, env=env,
        )
        try:
            def booted():
                try:
                    return adb("shell", "getprop", "sys.boot_completed", timeout=5, stderr=subprocess.DEVNULL).strip() == b"1"
                except (subprocess.CalledProcessError, subprocess.TimeoutExpired):
                    return False
            until(f"Android boot (see {emulator_log})", booted, seconds=240, process=emulator)
            adb("shell", "input", "keyevent", "KEYCODE_WAKEUP")
            adb("shell", "wm", "dismiss-keyguard")
            adb("install", "-r", ROOT / "target/android/bboxy450-singularity-mobile.apk", timeout=60)
            adb("shell", "am", "force-stop", APP)
            adb("logcat", "-c")
            component = f"{APP}/android.app.NativeActivity"
            adb("shell", "am", "start", "-W", "-n", component)
            log = OUT / "android.log"

            def messages(token, after=None):
                data = adb("logcat", "-d", "-s", "bboxy450-mobile", "AndroidRuntime")
                log.write_bytes(data)
                return marker(log, token, after)

            def shot(path):
                path.write_bytes(adb("exec-out", "screencap", "-p"))

            ready = until(f"Android {READY} (see {log})", lambda: messages(READY), process=emulator)
            print(ready)
            x, y = capture("android", shot)
            adb("shell", "input", "tap", str(x), str(y))
            answered = OUT / "android-answered.png"

            def answer_visible():
                shot(answered)
                frame = Shot(answered)
                if near(frame.pixel(x, y), CARD) and frame.ink_samples(ANSWERED, y - 24, y + 32) > 8:
                    return frame
                return None

            until("Android tap removed the first answer button", answer_visible, seconds=15, process=emulator)
            adb("shell", "input", "keyevent", "KEYCODE_HOME")
            until("Android surface suspension", lambda: messages(SUSPEND), process=emulator)
            adb("shell", "am", "start", "-W", "-n", component)
            until("Android surface recreation", lambda: messages(READY, after=SUSPEND), process=emulator)
            frame = until("Android answer retained through resume", answer_visible, seconds=15, process=emulator)
            frame.check_bold_iris()
            print(f"android: tap changed the first row, and the change survived surface recreation ({answered})")
        finally:
            stop(emulator)


if __name__ == "__main__":
    OUT.mkdir(parents=True, exist_ok=True)
    signal.signal(signal.SIGTERM, lambda signum, _: sys.exit(128 + signum))
    {"ios": ios, "ios-wasm": lambda: ios(wasm=True),
     "ios-history": lambda: ios(history=True), "ios-paste": lambda: ios(paste=True), "android": android}[sys.argv[1]]()
