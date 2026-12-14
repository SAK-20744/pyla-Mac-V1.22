"""Summarize exported Alyp text logs without interacting with the game."""
import argparse
import collections
import json
import re
from pathlib import Path

RANK = re.compile(r"(?:[\w-]+-)?rank-[0-9]+")


def read_events(source):
    source = source.lstrip("\ufeff")
    if source.lstrip().startswith("["):
        # Alyp writes newest first. Preserve insertion order for equal times.
        rows = json.loads(source)
        for row in reversed(rows):
            if isinstance(row, dict):
                stamp, message, run = row.get("time"), row.get("message"), row.get("run")
            elif isinstance(row, list) and len(row) >= 6:
                stamp, message, run = row[0], row[4], row[5]
            else:
                continue
            if isinstance(stamp, str) and isinstance(message, str) and message.strip():
                yield stamp[:19], message.strip(), run
        return
    for stamp, message in read_text(source):
        yield stamp, message, None


def read_text(source):
    pending = None
    for line in source.splitlines():
        line = line.strip()
        if re.fullmatch(r"\d{2}:\d{2}:\d{2}", line):
            pending = line
        elif pending and line:
            yield pending, line
            pending = None


def analyze(source):
    events = list(read_events(source))
    counts = collections.Counter(event for _, event, _ in events)
    transitions = collections.Counter(
        (a[1], b[1]) for a, b in zip(events, events[1:]) if a[2] == b[2] and a[1] != b[1]
    )
    seconds = collections.Counter(t for t, _, _ in events)
    return {
        "events": len(events),
        "completed_matches": sum(v for k, v in counts.items() if RANK.fullmatch(k) or k in {"win", "loss", "draw"}),
        "trophy_read_errors": sum(v for k, v in counts.items() if k.startswith("Cannot read trophies")),
        "recognition_statuses": {k: counts[k] for k in ("Locating player", "Reading menu", "Waiting to respawn", "Match in progress", "Waiting for match to start", "Finding a match", "Reading trophies", "Reading post-match trophies")},
        "status_counts": dict(counts),
        "rank_results": {k: v for k, v in counts.items() if RANK.fullmatch(k)},
        "transitions": [{"from": a, "to": b, "count": n}
                        for (a, b), n in transitions.most_common()],
        "busy_seconds": {t: n for t, n in seconds.items() if n >= 4},
        "note": "Repeated status messages are not proof of detection failure."
    }

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("log", type=Path)
    args = parser.parse_args()
    print(json.dumps(analyze(args.log.read_text(encoding="utf-8-sig")), indent=2))
