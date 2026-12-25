```ail
# 1. Typed holes with repair hints and local constraints: `name: Type = ?{hint, must}`
rows: list = ?{hint: "load rows from glob *.json", must: len(rows) > 0}

# 2. Structured schema validation with JSON-path errors: `validate(value, schema)` returns ok/errors
check = validate(rows, {type: "list", items: {file: string, lines: number}})

# 3. Deterministic parallel gather with explicit failure policy: `gather(exprs, {on_error})`
results = gather([fetch(a), fetch(b)], {on_error: "collect"})

# 4. Effect transaction scopes with rollback handlers: `transaction(actions, {rollback})`
tx = transaction([write_file(p1, t1), write_file(p2, t2)], {rollback: delete})

# 5. Machine-actionable assertions with repair hints and expected/actual capture: `verify_eq(actual, expected, opts)`
verify_eq(count, 3, {hint: "count files after mkdir", include: [count, files]})
```
（提问方式：系统提示里明确“AIL-2 是全新语言，不要拿 Python/JS 习惯套它，欢迎提让语言更强的建议”，再让 deepseek-flash 以语言设计顾问身份提最多 5 条。） 
