#!/usr/bin/env python3
"""Aggregate positive sales rows by region and write a JSON report."""
import csv, json
from collections import defaultdict
from pathlib import Path

rows = list(csv.DictReader(Path("data/sales.csv").open()))
by_region = defaultdict(int)
valid = 0
for row in rows:
    units = int(row["units"])
    if units <= 0:
        continue
    valid += 1
    by_region[row["region"]] += units * int(row["price_cents"])
ranked = sorted(by_region.items(), key=lambda kv: (-kv[1], kv[0]))
result = {
    "rows": valid,
    "total_cents": sum(by_region.values()),
    "regions": dict(by_region),
    "top": ranked[0][0],
}
Path("out").mkdir(exist_ok=True)
Path("out/01_csv_report.json").write_text(json.dumps(result, sort_keys=True))
