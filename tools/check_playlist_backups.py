"""Report imported playlist membership and per-server transfer receipts. Read only."""
import hashlib
import json
import os
from pathlib import Path
import sqlite3

def report(root):
    cfg = json.loads((root / "settings.json").read_bytes())
    peer = cfg.get("server", {}).get("peer") or {}
    if not peer.get("certificate"):
        print("No paired server.")
        return
    source = hashlib.sha256(peer["certificate"].encode()).hexdigest()
    chosen = cfg["library"].get("backup_selection", {}).get(source, {})
    receipts = {}
    db = root / "engines/library/client-backup.sqlite3"
    if db.is_file():
        with sqlite3.connect(db.as_uri() + "?mode=ro", uri=True) as conn:
            for song, raw in conn.execute("SELECT id,receipt FROM receipts WHERE source=?", (source,)):
                receipt = json.loads(raw)
                receipts[song] = receipt.get("exact", True) and bool(receipt.get("id"))
    log = root / "logs/core.log"
    outcome = "No result in current log"
    if log.is_file():
        for line in log.read_bytes().splitlines():
            try:
                entry = json.loads(line)
            except ValueError:
                continue
            if entry.get("engine") == "server" and entry.get("method") == "backup_playlists":
                outcome = entry["outcome"]
    print("Last playlist backup attempt on this computer:", outcome)
    print("Audio receipts are historical. They do not verify today's files or playlist membership.")
    print("Selected means requested, not necessarily transferred.")
    print()
    lists = cfg.get("playlists", {})
    for key, receipt in lists.get("source_lists", {}).items():
        playlist = lists["crates"].get(key)
        if not playlist:
            continue
        ids = [e["id"] for e in playlist["info"]["entries"] if e["type"] == "Song"]
        remote = sum(i.startswith("server:" + source + ":") for i in ids)
        local = {i for i in ids if not i.startswith("server:")}
        print(playlist["summary"]["name"])
        print(f"  {len(ids)} entries, {remote} server references, {len(local)} unique local files")
        print(f"  {sum(chosen.get(i) is True for i in local)} selected, "
              f"{sum(receipts.get(i) is True for i in local)} exact receipts, "
              f"{sum(receipts.get(i) is False for i in local)} alternate matches")
        for row in receipt["rows"]:
            if not row.get("id"):
                print("  Still missing:", row["label"])

if __name__ == "__main__":
    report(Path(os.environ["APPDATA"]) / "AMP Verse v2")

