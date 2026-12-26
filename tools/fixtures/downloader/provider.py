"""Offline provider for end-to-end tests. No HTTP, credentials, or real audio."""
import json
import math
import struct
import sys
import wave

BASE = "https://audio.invalid/"
TRACKS = [{"title": f"Tone {n}", "artist": "Fixture", "url": BASE + str(n),
           "duration": 2.0, "available": True} for n in range(1, 6)]


def request(msg):
    verb = msg["verb"]
    url = msg.get("url")
    if verb == "ping":
        return {"ok": True}
    if verb == "search":
        return {"ok": True, "items": TRACKS}
    if url == BASE + "playlist" and verb in ("list", "inspect", "resolve"):
        return {"ok": True, "kind": "playlist", "title": "Five tones", "items": TRACKS}
    for n, track in enumerate(TRACKS, start=1):
        if url == track["url"]:
            if verb in ("inspect", "resolve"):
                return dict(track, ok=True, kind="song", id=str(n), container="wav")
            if verb == "fetch" and msg["id"] == str(n):
                with wave.open(msg["out"], "wb") as out:
                    out.setparams((2, 2, 48000, 0, "NONE", "not compressed"))
                    one_second = b"".join(struct.pack("<h", int(
                        2048 * math.sin(math.tau * (220 + n * 20) * i / 48000))) * 2
                        for i in range(48000))
                    out.writeframes(one_second * 2)
                return {"ok": True}
    return {"ok": False}


print(json.dumps(request(json.load(sys.stdin))))
