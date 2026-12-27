"""Build the Downloader APK's offline extractor. No provider-supplied code."""
import hashlib
import io
from pathlib import Path, PurePosixPath
import sys
import urllib.request
import zipfile

out = Path(sys.argv[1])
out.mkdir(parents=True, exist_ok=True)


def archive(url, sha):
    path = out / url.rsplit("/", 1)[1]
    if not path.exists():
        with urllib.request.urlopen(url, timeout=90) as response:
            path.write_bytes(response.read())
    if hashlib.sha256(path.read_bytes()).hexdigest() != sha:
        raise ValueError(f"Unexpected runtime digest for {path.name}")
    return zipfile.ZipFile(path)


aar = archive("https://repo.maven.apache.org/maven2/io/github/junkfood02/youtubedl-android/library/0.18.1/library-0.18.1.aar",
              "579b5fb480892b1abc2b218c2089699d52759cc8d7ba256bf876453f0365faef")
wheels = [
    archive("https://files.pythonhosted.org/packages/c8/b0/648ddb4e9c0a03af66f85e363f8034def1ca281c48e73118238e00676299/yt_dlp-2026.12.12-py3-none-any.whl",
            "76b13e5485f34841bf10807be1103bb9d8e0551c0aef9aedbfd0e8eb69d9d974"),
    archive("https://files.pythonhosted.org/packages/96/5b/283da7401a1450e3da44781dc95c6877ffb66769094e4cccf2a3f5443a66/yt_dlp_ejs-0.9.0-py3-none-any.whl",
            "26645e3c6ef8cf9fe1ecd99fbbc56c4e2571ee00d0e405bf042b8ceeed55659b"),
]
for abi in ("arm64-v8a", "x86_64"):
    dest = out / "lib" / abi
    dest.mkdir(parents=True, exist_ok=True)
    for name in ("libpython.so", "libqjs.so"):
        binary = aar.read(f"jni/{abi}/{name}")
        if not binary.startswith(b"\x7fELF"):
            raise ValueError(name)
        (dest / name).write_bytes(binary)
    source = zipfile.ZipFile(io.BytesIO(aar.read(f"jni/{abi}/libpython.zip.so")))
    # Resolve archive symlinks here. Android only unpacks regular, signed files.
    with zipfile.ZipFile(dest / "libamp_runtime.so", "w", zipfile.ZIP_DEFLATED) as runtime:
        for package in [source, *wheels]:
            for item in package.infolist():
                name = item.filename
                if item.is_dir() or any(part in name for part in ("readline", "gdbm", "libhistory")):
                    continue
                path = PurePosixPath(name)
                if path.is_absolute() or ".." in path.parts or "\\" in name:
                    raise ValueError(name)
                for _ in range(6):
                    data = package.read(item)
                    if item.external_attr >> 28 != 10:
                        break
                    item = package.getinfo(str(path.parent / data.decode()))
                else:
                    raise ValueError("Recursive runtime link")
                runtime.writestr(name, data)
        runtime.write(Path(__file__).with_name("mobile-extract.py"), "extract.py")
        for name in ("usr/lib/libpython3.12.so", "usr/etc/tls/cert.pem", "yt_dlp/__init__.py", "yt_dlp_ejs/__init__.py"):
            runtime.getinfo(name)
    print("Verified Downloader runtime", abi)
