"""Check an isolated standalone Downloader package with generated audio.

Usage: python -I tools/verify-downloader-provider.py path/to/downloader.exe
Uses this Python's installation as the temporary package's embedded runtime
on Windows. Only use a staged, redistributable embedded Python installation.
"""
import base64
import io
import json
import pathlib
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import wave
import zipfile


def verify(root, exe):
    repo = pathlib.Path(__file__).resolve().parents[1]
    runtime = pathlib.Path(sys.executable).parent
    assert sys.platform == "win32" and any(runtime.glob("python*._pth"))
    destination = root / "runtime" / "python"
    destination.mkdir(parents=True)
    for library in runtime.iterdir():
        if library.is_file() and not library.is_symlink() and library.suffix.lower() in (
                ".exe", ".pyd", ".dll", "._pth", ".zip"):
            shutil.copyfile(library, destination / library.name)
    binary = shutil.copyfile(exe, root / "downloader.exe")
    shutil.copyfile(repo / "addons/downloader/addon.json", root / "addon.json")
    with zipfile.ZipFile(root / "fixture.zip", "w") as archive:
        for name in ("provider.py", "provider.json"):
            archive.write(repo / "tools/fixtures/downloader" / name, "fixture/" + name)
    env = {"AMP_ADDON_ID": "downloader", "AMP_ADDON_API": "1",
           "AMP_ADDON_DATA": str(root / "data")}
    with subprocess.Popen([str(binary)], cwd=root, env=env, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, text=True, encoding="utf-8") as proc:
        timeout = threading.Timer(180, proc.kill)
        timeout.start()
        try:
            check_protocol(proc, str(root / "fixture.zip"))
        finally:
            timeout.cancel()
            if proc.poll() is None:
                proc.kill()


def check_protocol(proc, fixture):
    def send(payload):
        proc.stdin.write(json.dumps(payload) + "\n")
        proc.stdin.flush()

    def request(method, params=None):
        send({"kind": "request", "id": 7, "engine": "downloader",
              "method": method, "params": params or {}})
        while True:
            line = proc.stdout.readline()
            assert line, "Downloader disconnected"
            msg = json.loads(line)
            if msg["kind"] == "announcement":
                continue
            if msg["kind"] == "request":
                assert msg["engine"] == "playlists"
                body = msg["params"]["body"]
                assert body.startswith("#EXTM3U\n#PLAYLIST:Five tones\n")
                assert body.count("#AMP-SOURCE:") == 5
                if msg["method"] == "preview_source":
                    value = [{"status": "missing"} for _ in range(5)]
                else:
                    assert msg["method"] == "import_source"
                    value = {"id": "fixture", "songs": 5}
                send({"kind": "reply", "id": msg["id"], "ok": value})
                continue
            assert msg["kind"] == "reply" and msg["id"] == 7 and "ok" in msg, msg.get("error")
            return msg["ok"]

    provider = "Offline tones"
    assert request("hello", {"api": 1})["manifest"]["id"] == "downloader"
    source = {"path": fixture}
    assert request("inspect_source", source)["runtime"] == "python"
    assert not request("providers")
    request("add_source", source)
    assert request("providers") == [provider]
    playlist = {"provider": provider, "url": "https://audio.invalid/playlist"}
    tracks = request("resolve", playlist)["tracks"]
    assert len(tracks) == 5
    assert request("import_playlist", playlist)["songs"] == 5
    jobs = [request("download", {"provider": provider, "item": t["item"],
                                 "destination": "library"})["job"] for t in tracks]
    while True:
        queue = request("queue")
        assert all(j["phase"] != "Failed" for j in queue), queue
        if len(queue) == 5 and all(j["phase"] == "Finished" for j in queue):
            break
        time.sleep(0.15)
    for job in jobs:
        buf = io.BytesIO()
        while True:
            chunk = request("read_completed", {"job": job, "index": 0, "offset": buf.tell()})
            if not buf.tell():
                assert chunk["source"].startswith("song_")
            assert chunk["offset"] == buf.tell()
            buf.write(base64.b64decode(chunk["data"], validate=True))
            if buf.tell() == chunk["length"]:
                break
        buf.seek(0)
        with wave.open(buf) as audio:
            assert audio.getnframes() == 96000 and audio.getnchannels() == 2
    send({"kind": "request", "id": 2**64 - 1, "engine": "downloader",
          "method": "stop", "params": {}})
    assert proc.wait(timeout=10) == 0


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as folder:
        verify(pathlib.Path(folder), sys.argv[1])
    print("Standalone provider ZIP, playlist bridge and five stereo WAVs verified.")
