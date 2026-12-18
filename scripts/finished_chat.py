# Copyright 2026 Boxy (bboxy450) and contributors.
# SPDX-License-Identifier: LicenseRef-bboxy450-Software-License-1.0-Draft
# Project: bboxy450-term-mobile — https://github.com/bboxy450/bboxy450-term-mobile
# Credit copied, adapted and translated reuse accurately; independent inspiration credit requested.
# Policy: https://github.com/bboxy450/bboxy450-term-mobile/blob/main/ATTRIBUTION.md

from contextlib import contextmanager
import json
import os
import socketserver
from itertools import groupby
import threading

NAME = "Finished chat"
SESSION = "01ARZ3NDEKTSV4RRFFQ69G5FAX"
SEAT = "01ARZ3NDEKTSV4RRFFQ69G5FAW"
SWARM = "01ARZ3NDEKTSV4RRFFQ69G5FAV"
VERSION = {"major": 1, "minor": 3}


SHOT = "file:///tmp/bboxy450-smoke-shot.png"
ORANGE = (255, 122, 0)


def shot_png(width=160, height=80):
    # A solid orange PNG the door serves for the chat image; the Mac file never exists.
    import struct
    import zlib
    row = b"\x00" + bytes(ORANGE) * width
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
            + chunk(b"IDAT", zlib.compress(row * height)) + chunk(b"IEND", b""))


def transcript():
    meta = {"session": SESSION, "cwd": "/tmp", "profile": "fixture", "protocol": VERSION,
            "fork": None, "harness": "fixture", "created_ms": 0}
    events = [{"type": "session_started", "meta": meta}]
    starts = []

    def item(turn, body):
        ident = f"{len(events):026d}"
        events.extend([
            {"type": "item_started", "turn": turn, "item": ident, "kind": body["kind"], "parent": None},
            {"type": "item_completed", "item": ident, "status": {"status": "completed"}, "body": body},
        ])

    for index, metal in enumerate(["Bronze", "Copper", "Silver"]):
        turn = f"{10000 + index:026d}"
        starts.append(len(events))
        events.append({"type": "turn_started", "turn": turn})
        item(turn, {"kind": "user_message", "blocks": [{"type": "text", "text": metal + " question"}]})
        markdown = metal + " answer"
        if metal == "Silver":
            # A seat names an image on the Mac by path; the phone fetches it through the door.
            markdown += f"\n\n![shot]({SHOT})"
        item(turn, {"kind": "agent_message", "markdown": markdown})
        if index == 2:
            for _ in range(24):
                item(turn, {"kind": "usage", "usage": {"input_tokens": 2, "output_tokens": 1}})
        events.append({"type": "turn_ended", "turn": turn, "reason": {"reason": "end_turn"}, "usage": None})
    return meta, events, starts[-2]


@contextmanager
def door(udid, paired_simulator):
    token = os.urandom(32).hex()
    attached = threading.Event()
    meta, events, previous_turn = transcript()

    class Door(socketserver.StreamRequestHandler):
        def handle(self):
            def send(obj):
                self.wfile.write(json.dumps(obj).encode() + b"\n")
            if json.loads(self.rfile.readline())["hello"]["token"] != token:
                return
            send({"hello": {}})
            for line in self.rfile:
                request = json.loads(line)
                if "seats" in request:
                    send({"seats": [{"id": SEAT, "name": NAME, "swarm": SWARM, "swarm_name": "Fixture",
                                     "rich": True, "harness": "bboxy450-harness", "activity": {"kind": "idle"}}]})
                elif "image" in request:
                    assert request["image"]["path"] == SHOT, request
                    png = shot_png()
                    send({"image": {"len": len(png)}})
                    self.wfile.write(png)
                elif "board" in request:
                    send({"board": {"swarm": SWARM, "tasks": [], "messages": []}})
                elif "harness" in request:
                    assert request["harness"]["seat"] == SEAT
                    send({"harness": {"seat": SEAT}})
                    sub = json.loads(self.rfile.readline())["subscribe"]
                    send({"v": VERSION, "head": len(events), "epoch": 1, "meta": meta})
                    after = sub.get("after")
                    if after is None:
                        starts = [i for i, e in enumerate(events) if e["type"] == "item_started"]
                        cut = starts[-sub["tail"]]
                    else:
                        assert after == [1, previous_turn], after
                        cut = 0
                    for seq, event in enumerate(events, 1):
                        if (after and seq <= after[1]) or (seq <= cut and event["type"].startswith("item_")):
                            continue
                        send({"v": VERSION, "session": SESSION, "epoch": 1, "seq": seq, "at": seq,
                              "ts_ms": seq * 100, "cause": None, "event": event})
                    if after:
                        attached.set()

    with paired_simulator(udid, token, Door):
        yield attached


def shows_two_exchanges(shot, near, ink):
    # Check the rendered transcript in order: a populated prompt bubble,
    # answer text, then the green Done receipt, twice. Header and composer
    # sit outside the searched region.
    w, h = shot.width, shot.height
    rows = range(h // 8, h * 4 // 5)
    groups = groupby(rows, lambda y: near(shot.pixel(w * 2 // 3, y), (24, 37, 85)))
    bubbles = []
    for filled, ys in groups:
        if filled:
            block = list(ys)
            if len(block) > h // 75:
                bubbles.append((block[0], block[-1]))
    if len(bubbles) != 2:
        return False
    for i, (top, bottom) in enumerate(bubbles):
        end = bubbles[i + 1][0] if i + 1 < len(bubbles) else rows.stop
        done = next((y for y in range(bottom, end)
                     if near(shot.pixel(w * 6 // 100, y), (46, 230, 168))), None)
        if done is None or shot.ink_samples(ink, top, bottom) < 30:
            return False
        if shot.ink_samples(ink, bottom + 1, done - h // 150) < 30:
            return False
    return True


def check(udid, attached, smoke):
    smoke.until("completed chat resumed from its penultimate user turn", attached.is_set, seconds=30)
    shot = smoke.OUT / "ios-finished-chat.png"

    def visible():
        smoke.output(*smoke.IOS, "io", udid, "screenshot", shot)
        return shows_two_exchanges(smoke.Shot(shot), smoke.near, smoke.INK)

    smoke.until("two populated questions, answers and Done receipts", visible, seconds=30)

    def image_drawn():
        smoke.output(*smoke.IOS, "io", udid, "screenshot", shot)
        picture = smoke.Shot(shot)
        return picture.ink_samples(ORANGE, picture.height // 8, picture.height * 4 // 5) >= 30

    smoke.until("the chat image fetched from the Mac is drawn", image_drawn, seconds=30)
    print(f"Finished desktop chat opened with both recent exchanges, Done and its image: {shot}")
