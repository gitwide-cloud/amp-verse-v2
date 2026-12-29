"""Test only the official Lab archive built and verified by the current CI job."""

import hashlib
import json
import os
from pathlib import Path
import stat
import struct
import subprocess
import sys
from tempfile import TemporaryDirectory
from zipfile import ZipFile


LIMIT = 512 * 1024 * 1024
RUNTIMES = {
    "linux-x64": ("libonnxruntime.so", "ad9665887025474170d3e71cd28021e7e811c5bf201bc365f953e34a2c4989cc"),
    "windows-x64": ("onnxruntime.dll", "c7151fd9844ad7c7d18525f1177e9ef62d91e4a6ac3583d0be700554a2b2b1d6"),
}


def require(condition, problem):
    if not condition:
        raise ValueError(problem)


def request(text, speed):
    body = json.dumps(dict(voice="af_heart", speed=speed, rate=24000, text=text)).encode()
    return struct.pack("<I", len(body)) + body


def exercise(worker):
    sentence = "The quiet library has a new story to read."
    paragraphs = [" ".join([sentence] * 4), sentence]
    payload = request(paragraphs[0], 0.75) + request(sentence, 1.5)
    result = subprocess.run([str(worker)], cwd=worker.parent, env={}, input=payload,
                            capture_output=True, timeout=60, check=True)
    data = result.stdout
    require(not result.stderr, "Worker wrote diagnostics")
    offset = index = chunks = 0
    words = []
    while offset < len(data):
        length, = struct.unpack_from("<I", data, offset)
        require(0 < length <= 131072, "Bad word header length")
        offset += 4
        header = json.loads(data[offset:offset + length])
        offset += length
        frames = header["frames"]
        require(0 < frames <= 480000 and header["words"], "Invalid chunk")
        previous = -1
        for word in header["words"]:
            require(previous < word["frame"] < frames, "Invalid word alignment")
            previous = word["frame"]
            words.append(word["w"])
        if header["last"]:
            require(words == paragraphs[index].split(), "The worker changed the text")
            index += 1
            words.clear()
        end = offset + frames * 2
        require(end <= len(data) and any(data[offset:end]), "Missing or silent audio")
        offset = end
        chunks += 1
    require(index == len(paragraphs) and not words and chunks >= 3, "Incomplete response")


def separate(exe):
    from array import array
    from math import sin, tau
    count = 528000
    tone = array("f")
    for n in range(count):
        t = n / 48000
        v = .2 * sin(tau * 88 * t) + .16 * sin(tau * 440 * t)
        tone.extend((v, v + .15 * sin(tau * 220 * t) * (n % 12000 < 1800)))
    result = subprocess.run([str(exe)], cwd=exe.parent, env={}, input=tone.tobytes(),
                            capture_output=True, timeout=180, check=True)
    stems = array("h", result.stdout)
    require(len(stems) == count * 8, "Missing stem frames")
    for i in range(4):
        require(max(stems[2*i::8]) > 10, "Silent stem")
    err = sum((tone[n*2+c] - sum(stems[8*n+c:8*n+8:2])/32768)**2
              for n in range(count) for c in (0, 1))
    require(err < 1e-6 * sum(x*x for x in tone), "Poor stem reconstruction")


def check(path):
    platform = "windows-x64" if os.name == "nt" else "linux-x64"
    runtime, runtime_digest = RUNTIMES[platform]
    helper = "amp-narrator.exe" if os.name == "nt" else "amp-narrator"
    separator = helper.replace("narrator", "separate")
    assets = json.loads(Path(__file__).with_name("assets.json").read_bytes())
    packed = path.stat().st_size
    require(0 < packed <= LIMIT, "Archive exceeds size limit")
    with ZipFile(path) as archive, TemporaryDirectory() as folder:
        entries = archive.infolist()
        size = sum(info.file_size for info in entries)
        require(size <= LIMIT and len(entries) <= 4096, "Expanded package exceeds limits")
        manifest = json.loads(archive.read("addon.json"))
        require(manifest["id"] == "lab" and list(manifest["entry"]) == [platform],
                "Expected a native, single-platform Lab package")
        require(size == manifest["size_bytes"] + archive.getinfo("addon.json").file_size,
                "Incorrect declared size")
        worker = "assets/whisper-cli" + (".exe" if platform == "windows-x64" else "")
        model = "assets/models/ggml-base.en.bin"
        for member in (worker, model):
            digest = hashlib.sha256(archive.read(member)).hexdigest()
            require(manifest["files"][member] == "sha256:" + digest, "Incorrect speech asset hash")
        if manifest["files"][model] != "sha256:4baf70dd0d7c4247ba2b81fafd9c01005ac77c2f9ef064e00dcf195d0e2fdd2f":
            raise ValueError("Unexpected speech model")
        for notice in ("whisper.cpp", "whisper-model"):
            require(archive.read(f"LICENSES/narration/{notice}.txt").strip(), "Missing speech license")
        for notice in ("libopus", "opusic-sys", "rust-opus", "Narration"):
            require(archive.read(f"LICENSES/{notice}.txt").strip(), "Missing audio license")
        for name, spec in assets.items():
            if name.endswith(".txt"):
                content = archive.read("LICENSES/narration/" + name)
                require(hashlib.sha256(content).hexdigest() == spec["sha256"], "Wrong notice")
        files = {
            helper: None,
            separator: None,
            "scnet.int8.onnx": assets["scnet.int8.onnx"]["sha256"],
            runtime: runtime_digest,
            "af_heart.bin": assets["af_heart.bin"]["sha256"],
            "kokoro.onnx": "55b2f730a6e01dc0b60318d2a54b6a93d651866a7fd78ac66b04ae19bd785e30",
            "lexicon.json": "5cbac1c9d010a165b2724d20e2613a3a8ffdaf0b1ca767a5b669c5accf775c84",
        }
        for name, expected in files.items():
            member = f"bin/{platform}/{name}"
            data = archive.read(member)
            actual = hashlib.sha256(data).hexdigest()
            require(manifest["files"][member] == "sha256:" + actual, "Incorrect file hash")
            require(expected is None or actual == expected, f"Unexpected voice asset: {name}")
            target = Path(folder, name)
            target.write_bytes(data)
            if name in (helper, separator) and os.name != "nt":
                mode = archive.getinfo(member).external_attr >> 16
                require(mode & stat.S_IXUSR, "Narrator lacks Linux execute bit")
                target.chmod(0o700)
        print(f"Lab {platform} package {packed:,} bytes, expanded {size:,} bytes", flush=True)
        exercise(Path(folder, helper))
        separate(Path(folder, separator))


if __name__ == "__main__":
    check(Path(sys.argv[1]))
