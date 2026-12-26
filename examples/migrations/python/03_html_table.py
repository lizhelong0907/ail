#!/usr/bin/env python3
"""Extract an HTML table into structured header + row records."""
import json
from html.parser import HTMLParser
from pathlib import Path

class TableParser(HTMLParser):
    def __init__(self):
        super().__init__()
        self.rows, self.row, self.cell, self.in_cell = [], None, [], False
    def handle_starttag(self, tag, attrs):
        if tag == "tr":
            self.row = []
        elif tag in ("td", "th"):
            self.cell = []
            self.in_cell = True
    def handle_data(self, data):
        if self.in_cell:
            self.cell.append(data)
    def handle_endtag(self, tag):
        if tag in ("td", "th") and self.in_cell:
            self.row.append(" ".join("".join(self.cell).split()))
            self.in_cell = False
        elif tag == "tr" and self.row is not None:
            self.rows.append(self.row)
            self.row = None

p = TableParser()
p.feed(Path("data/table.html").read_text())
headers = p.rows[0]
records = [dict(zip(headers, row)) for row in p.rows[1:]]
result = {"headers": headers, "rows": records}
Path("out").mkdir(exist_ok=True)
Path("out/03_html_table.json").write_text(json.dumps(result, sort_keys=True))
