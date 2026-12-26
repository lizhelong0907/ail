#!/usr/bin/env python3
"""Import orders CSV into SQLite and aggregate paid sales by region."""
import csv, json, sqlite3
from pathlib import Path

rows = list(csv.DictReader(Path("data/orders.csv").open()))
Path("out").mkdir(exist_ok=True)
db = Path("out/orders.db")
if db.exists():
    db.unlink()
con = sqlite3.connect(db)
con.execute("CREATE TABLE orders (id INTEGER, region TEXT, amount INTEGER, status TEXT)")
with con:
    for r in rows:
        con.execute("INSERT INTO orders VALUES (?,?,?,?)",
                    (int(r["order_id"]), r["region"], int(r["amount_cents"]), r["status"]))
agg = []
for region, total, count in con.execute(
    "SELECT region, SUM(amount) AS total, COUNT(*) AS count FROM orders WHERE status = 'paid' GROUP BY region ORDER BY region"):
    agg.append({"region": region, "total": total, "count": count})
result = {"rows": agg, "all_count": con.execute("SELECT COUNT(*) FROM orders").fetchone()[0]}
con.close()
Path("out/04_sqlite_import.json").write_text(json.dumps(result, sort_keys=True))
