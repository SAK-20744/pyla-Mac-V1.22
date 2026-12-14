"""Summarize exported Alyp text logs without interacting with the game."""
import argparse
import collections
import json
import re
from pathlib import Path

def analyze(source):
    events = []
    pending = None
    for line in source.splitlines():
        line = line.strip()
        if re.fullmatch(r"\d{2}:\d{2}:\d{2}", line):
            pending = line
        elif pending and line:
            events.append((pending, line))
            pending = None
    counts = collections.Counter(event for _, event in events)
    transitions = collections.Counter(
        (a[1], b[1]) for a, b in zip(events, events[1:]) if a[1] != b[1]
    )
    seconds = collections.Counter(t for t, _ in events)
    return {
        "events": len(events),
        "completed_matches": sum(v for k, v in counts.items() if re.fullmatch(r"[\w-]+-rank-\d+", k)),
        "trophy_read_errors": sum(v for k, v in counts.items() if k.startswith("Cannot read trophies")),
        "recognition_statuses": {k: counts[k] for k in ("Locating player", "Reading menu", "Waiting to respawn", "Match in progress", "Waiting for match to start", "Finding a match", "Reading trophies", "Reading post-match trophies")},
        "status_counts": dict(counts),
        "rank_results": {k: v for k, v in counts.items() if re.fullmatch(r"[\w-]+-rank-\d+", k)},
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
