"""Run without networking against generated items and a temporary profile."""
import os
from pathlib import Path
import runpy
import tempfile
import unittest
from unittest.mock import patch

request = runpy.run_path(str(Path(__file__).with_name("mobile-extract.py")))["request"]


class Fixture:
    def __init__(self, opts):
        self.opts = opts

    def __enter__(self):
        return self

    def __exit__(self, *args):
        pass

    def extract_info(self, url, download):
        assert not download
        row = dict(id="example", url=url, title="Synthetic", ext="opus", vcodec="none")
        return dict(entries=[row]) if self.opts["extract_flat"] else row

    def process_info(self, info):
        assert self.opts["format"] == "bestaudio[acodec^=opus]"
        Path(self.opts["outtmpl"]).write_bytes(b"test")


@patch.dict(os.environ, AMP_QJS="fixture")
class TestExtractor(unittest.TestCase):
    def test_playlist_to_file(self):
        url = "https://example.invalid/track"
        row = request(dict(verb="inspect", url=url), Fixture)["items"][0]
        item = request(dict(verb="resolve", url=row["item"]), Fixture)
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "track.opus"
            job = dict(verb="fetch", id="different", url=url, out=str(path), audio_stream="opus")
            with self.assertRaises(ValueError):
                request(job, Fixture)
            self.assertFalse(path.exists())
            job["id"] = item["id"]
            self.assertTrue(request(job, Fixture)["ok"])
            self.assertEqual(path.read_bytes(), b"test")
            with self.assertRaises(ValueError):
                request(job, Fixture)

    def test_invalid(self):
        for verb, url in [("resolve", "file:///bad"), ("run", "https://example.invalid")]:
            with self.assertRaises(ValueError):
                request(dict(verb=verb, url=url), Fixture)


if __name__ == "__main__":
    unittest.main()
