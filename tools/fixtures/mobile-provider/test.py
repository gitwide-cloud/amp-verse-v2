"""Test only. Use the generated pulse.mp3 in the matching fixture directory."""
import json
import sys
import urllib.request

req = json.load(sys.stdin)
verb = req["verb"]
if verb == "ping":
    print(json.dumps({"ok": True}))
elif verb in ("inspect", "resolve"):
    print(json.dumps({"ok": True, "id": "pulse", "kind": "song",
                      "title": "pulse", "container": "mp3"}))
elif verb == "fetch":
    urllib.request.urlretrieve(req["url"], req["out"])
    print(json.dumps({"ok": True}))
else:
    print(json.dumps({"ok": False}))
