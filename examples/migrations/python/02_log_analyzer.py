#!/usr/bin/env python3
"""Parse access log lines and report per-user/level aggregates."""
import json, re
from collections import Counter, defaultdict
from datetime import datetime
from pathlib import Path

PAT = re.compile(r"^(?P<ts>\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z) (?P<level>\w+) user=(?P<user>\w+) action=(?P<action>\w+) ms=(?P<ms>\d+)$")
users = {}
hours = Counter()
for line in Path("data/access.log").read_text().splitlines():
    m = PAT.match(line)
    if not m:
        continue
    g = m.groupdict()
    ms = int(g["ms"])
    hour = datetime.strptime(g["ts"], "%Y-%m-%dT%H:%M:%SZ").strftime("%H")
    hours[hour] += 1
    u = users.setdefault(g["user"], {"count": 0, "errors": 0, "total_ms": 0})
    u["count"] += 1
    u["errors"] += 1 if g["level"] == "ERROR" else 0
    u["total_ms"] += ms
result = {
    "users": users,
    "events": sum(u["count"] for u in users.values()),
    "errors": sum(u["errors"] for u in users.values()),
    "hours": dict(hours),
    "busiest_hour": sorted(hours.items(), key=lambda kv: (-kv[1], kv[0]))[0][0],
}
Path("out").mkdir(exist_ok=True)
Path("out/02_log_analyzer.json").write_text(json.dumps(result, sort_keys=True))
