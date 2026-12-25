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


def request(text, speed, voice="af_heart"):
    body = json.dumps(dict(voice=voice, speed=speed, rate=24000, text=text)).encode()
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

    # The packaged worker receives the optional style bytes after Rust checks
    # the file. Use synthetic style data, never download another voice in CI.
    result = subprocess.run([str(worker), "--michael-stdin"], cwd=worker.parent, env={},
                            input=bytes(522240) + request(sentence, 1.0, "am_michael"),
                            capture_output=True, timeout=60, check=True)
    length, = struct.unpack_from("<I", result.stdout)
    header = json.loads(result.stdout[4:4+length])
    require(header["last"] and [w["w"] for w in header["words"]] == sentence.split(),
            "Optional voice changed the text")
    audio = result.stdout[4+length:]
    require(header["frames"] > 0 and len(audio) == header["frames"] * 2 and any(audio),
            "Optional voice produced no audio")


def check(path):
    platform = "windows-x64" if os.name == "nt" else "linux-x64"
    runtime, digest = RUNTIMES[platform]
    helper = "amp-narrator.exe" if os.name == "nt" else "amp-narrator"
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
        for notice in ("libopus", "opusic-sys", "rust-opus", "Narration"):
            require(archive.read(f"LICENSES/{notice}.txt").strip(), "Missing audio license")
        for name, spec in assets.items():
            if name.endswith(".txt"):
                content = archive.read("LICENSES/narration/" + name)
                require(hashlib.sha256(content).hexdigest() == spec["sha256"], "Wrong notice")
        files = {
            helper: None,
            runtime: digest,
            "af_heart.bin": assets["af_heart.bin"]["sha256"],
            "kokoro.onnx": "a7eeb7da624e7bc65cd0e726df2fe43300a29478c48d07f851568e972576a06c",
            "lexicon.json": "5cbac1c9d010a165b2724d20e2613a3a8ffdaf0b1ca767a5b669c5accf775c84",
        }
        for name, expected in files.items():
            member = f"bin/{platform}/{name}"
            data = archive.read(member)
            actual = hashlib.sha256(data).hexdigest()
            require(manifest["files"][member] == "sha256:" + actual, "Incorrect file hash")
            require(expected is None or actual == expected, "Unexpected voice asset")
            target = Path(folder, name)
            target.write_bytes(data)
            if name == helper and os.name != "nt":
                mode = archive.getinfo(member).external_attr >> 16
                require(mode & stat.S_IXUSR, "Narrator lacks Linux execute bit")
                target.chmod(0o700)
        print(f"Lab {platform} package {packed:,} bytes, expanded {size:,} bytes", flush=True)
        exercise(Path(folder, helper))


if __name__ == "__main__":
    check(Path(sys.argv[1]))
