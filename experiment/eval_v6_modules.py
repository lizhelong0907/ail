#!/usr/bin/env python3
"""AI availability evaluation v6: single-file AIL-2 programs using the domain modules
std/dataframe, std/autodiff, std/audio and std/image (JPEG/GIF). Model replies with one
fenced AIL-2 code block; validator writes main.ail2 and runs the real release binary.
Reuses provider/key handling from eval_v4.py."""
import json, os, pathlib, re, shutil, subprocess, sys, time, wave
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import eval_v4 as v4

ROOT = pathlib.Path(__file__).resolve().parent.parent
AIL2 = ROOT / "target" / "release" / "ail2"
OUT = ROOT / "experiment" / "eval_v6_results.json"
LOG = ROOT / "experiment" / "eval_v6.log"
BASE = pathlib.Path("/tmp/ail-eval6")

SYSTEM = v4.SYSTEM + """

Domain modules available in AIL-2 (use "std/<name>" as alias):
- use "std/dataframe" as df: df_from_rows(cols, rows), df_from_records(records, cols_or_nil), df_to_records(d), df_from_csv(text), df_to_csv(d), df_columns/d_len/d_rows/d_get/d_col, df_select(d, cols), df_filter(d, row_map => bool), df_map_col(d, col, v => new), df_add_col(d, name, row_map => val), df_drop_col(d, col), df_sort(d, col, "asc"|"desc"), df_head/d_tail/d_slice, df_group_agg(d, group_cols, [{col?, op, as?}]) with op count/sum/mean/min/max/first/last, df_join(l, r, lon, ron, "inner"|"left"), df_describe(d, cols), df_value_counts(d, col).
- use "std/autodiff" as ad: ad_var(name), ad_const(v), ad_add/ad_sub/ad_mul/ad_div(e1,e2), ad_neg, ad_pow(e,n), ad_sin/ad_cos/ad_tan/ad_exp/ad_ln/ad_tanh/ad_relu/ad_sigmoid; ad_eval(expr, env_map), ad_diff(expr, var), ad_grads(expr, vars, env), ad_grad_vector(expr, vars, env), ad_sgd(expr, vars, env, {lr, steps, momentum?}), ad_adam(expr, vars, env, {lr, steps, beta1?, beta2?, eps?}) -> {params, value, history}.
- use "std/audio" as au: wav_decode(bytes), wav_encode(audio, bits) bits 8/16/24/32, wav_encode16(audio), audio_tone(rate, freq, seconds, amp), audio_frames(a), audio_duration(a), audio_rms(a), audio_peak(a), audio_channel, audio_mix, audio_gain, audio_clamp, audio_reverse, audio_trim(a, start_s, end_s), audio_concat([a,...]), audio_resample, audio_fade, audio_silence. Audio value {rate, channels, samples}. write_bytes(path, bytes) writes bytes.
- use "std/image" as img: image_new(w,h,color), image_from_pixels(w,h,pix), image_set_pixel(im,x,y,[r,g,b,a]), image_pixel(im,x,y), image_diff(a,b), image_encode(im, "png"|"bmp"|"ppm"|"gif"|"jpeg") -> bytes, image_decode(bytes) -> image, png_encode/decode, bmp_encode/decode, gif_encode/decode, jpeg_encode/decode. write_bytes(path, bytes) writes bytes.

Remember: loop_while body returning nil STOPS the loop (use a non-nil state or stop(v))."""

TASKS = [
    {"id": "m1_dataframe", "prompt": """Write a single AIL-2 program main.ail2. Use `use "std/dataframe" as df`. The working directory contains sales.csv with header `dept,amount` and rows:
eng,100
eng,60
sales,40
sales,80
ops,20
ops,90
Load it with df::df_from_csv(csv_text), convert the amount column to numbers with df::df_map_col(d, "amount", fn(v) => int(v)), filter rows to amount > 50 with df::df_filter(d, fn(r) => r["amount"] > 50) (predicate receives the row map). Then group by "dept" with df::df_group_agg to get count and sum and mean per dept (use as: "n", as: "sum", as: "mean"; also compute total filtered row count and total amount sum). Write report.json with EXACT shape {"n": <filtered row count>, "total": <sum of filtered amounts>, "by_dept": {dept: {"n": ..., "sum": ..., "mean": ...}}} and print "DONE" followed by json(report). Reply with ONE fenced ```ail2 code block containing the complete main.ail2 source and no other text."""},
    {"id": "m2_autodiff", "prompt": """Write a single AIL-2 program main.ail2. Use `use "std/autodiff" as ad`. Fit a linear model y = w*x + b to the points x=[1,2,3], y=[3,5,7] by minimizing the sum of squared errors with ad::ad_adam. Build variables w = ad::ad_var("w"), b = ad::ad_var("b"); build the loss expression as the sum over the 3 points of ad::ad_pow(ad::ad_sub(ad::ad_add(ad::ad_mul(w, ad::ad_const(x)), b), ad::ad_const(y)), 2) using ad::ad_add (fold over the points). Call res = ad::ad_adam(loss, ["w", "b"], {w: 0, b: 0}, {lr: 0.05, steps: 600}); w_fit = res["params"]["w"], b_fit = res["params"]["b"], loss_fit = res["value"]. Write report.json with {"w": w_fit, "b": b_fit, "loss": loss_fit} and print "DONE" and json(report). Reply with ONE fenced ```ail2 code block containing the complete main.ail2 source and no other text."""},
    {"id": "m3_audio", "prompt": """Write a single AIL-2 program main.ail2. Use `use "std/audio" as au`. Generate a 440 Hz mono sine tone, 0.1 seconds at 8000 Hz, amplitude 0.5 with au::audio_tone(8000, 440, 0.1, 0.5). Encode it as 16-bit WAV bytes with au::wav_encode16(tone), write the bytes to tone.wav with write_bytes("tone.wav", wav_bytes), decode them back with au::wav_decode(wav_bytes), and compute duration, frames, rms, peak using au::audio_duration/audio_frames/audio_rms/audio_peak. Also reverse the decoded audio with au::audio_reverse and trim it to 0.0..0.05 seconds with au::audio_trim(rev, 0.0, 0.05). Write report.json with {"rate": 8000, "channels": 1, "frames": ..., "duration": ..., "rms": ..., "peak": ..., "trim_frames": ..., "wav_bytes": len(wav_bytes)} and print "DONE" and json(report). Reply with ONE fenced ```ail2 code block containing the complete main.ail2 source and no other text."""},
    {"id": "m4_image", "prompt": """Write a single AIL-2 program main.ail2. Use `use "std/image" as img`. Build a 16x16 image with four 8x8 quadrants: top-left [220,30,40,255], top-right [20,180,70,255], bottom-left [30,60,210,255], bottom-right [240,220,40,255]. You can build the pix list with flat_map(range(16*16), ...) and img::image_from_pixels(16, 16, pix). Encode the image as JPEG bytes with img::image_encode(im, "jpeg") and write them to quad.jpg; encode as GIF bytes with img::image_encode(im, "gif") and write them to quad.gif. Decode both with img::image_decode and compute jpeg_diff = img::image_diff(im, jpeg_dec) and gif_diff = img::image_diff(im, gif_dec). Write report.json with {"w": 16, "h": 16, "jpeg_diff": jpeg_diff, "gif_diff": gif_diff} and print "DONE" and json(report). Reply with ONE fenced ```ail2 code block containing the complete main.ail2 source and no other text."""},
]

SALES_CSV = "dept,amount\neng,100\neng,60\nsales,40\nsales,80\nops,20\nops,90\n"

def setup_workspace(task_id):
    shutil.rmtree(BASE, ignore_errors=True)
    BASE.mkdir(parents=True, exist_ok=True)
    if task_id == "m1_dataframe":
        (BASE / "sales.csv").write_text(SALES_CSV)

def log(msg):
    line = time.strftime("[%H:%M:%S] ") + msg
    print(line, flush=True)
    with open(LOG, "a") as f: f.write(line + "\n")

def extract_code(text):
    blocks = re.findall(r"```[a-zA-Z0-9_-]*\s*\n(.*?)```", text, re.S)
    if blocks:
        return blocks[0].strip()
    return text.strip()

def validate(task_id, files, ec, out, err):
    if ec != 0:
        return False, f"exit code {ec}: {err.strip()[:400]}"
    rp = BASE / "report.json"
    if not rp.exists(): return False, "report.json was not written"
    try: rep = json.loads(rp.read_text())
    except Exception as e: return False, f"report.json invalid JSON: {e}"
    if "DONE" not in out: return False, f"stdout missing DONE: {out[:200]}"
    if task_id == "m1_dataframe":
        want = {"n": 4, "total": 330, "by_dept": {"eng": {"n": 2, "sum": 160, "mean": 80}, "sales": {"n": 1, "sum": 80, "mean": 80}, "ops": {"n": 1, "sum": 90, "mean": 90}}}
        def eqv(a, b):
            if isinstance(b, dict):
                return isinstance(a, dict) and set(a.keys()) == set(b.keys()) and all(eqv(a[k], b[k]) for k in b)
            if isinstance(b, list):
                return isinstance(a, list) and len(a) == len(b) and all(eqv(x, y) for x, y in zip(a, b))
            if isinstance(b, (int, float)) and not isinstance(b, bool):
                return isinstance(a, (int, float)) and abs(a - b) < 1e-6
            return a == b
        if not eqv(rep, want): return False, f"report mismatch: got {rep}, want {want}"
        return True, ""
    if task_id == "m2_autodiff":
        try:
            w, b, loss = float(rep["w"]), float(rep["b"]), float(rep["loss"])
        except Exception as e:
            return False, f"missing w/b/loss in report: {rep}"
        if abs(w - 2) > 0.05 or abs(b - 1) > 0.05 or loss > 0.01:
            return False, f"fit not converged: w={w} b={b} loss={loss}"
        return True, ""
    if task_id == "m3_audio":
        wp = BASE / "tone.wav"
        if not wp.exists(): return False, "tone.wav not written"
        try:
            w = wave.open(str(wp), "rb")
            ch, rate, bits, frames = w.getnchannels(), w.getframerate(), w.getsampwidth() * 8, w.getnframes(); w.close()
        except Exception as e:
            return False, f"tone.wav is not a valid WAV: {e}"
        if (ch, rate, bits, frames) != (1, 8000, 16, 800): return False, f"WAV header mismatch: {(ch, rate, bits, frames)}"
        checks = [("rate", 8000, 0), ("channels", 1, 0), ("frames", 800, 0), ("duration", 0.1, 1e-6),
                  ("rms", 0.35355339059327373, 0.01), ("peak", 0.5, 0.01), ("trim_frames", 400, 0), ("wav_bytes", 1644, 0)]
        for k, want, tol in checks:
            if k not in rep: return False, f"report missing {k}: {rep}"
            if abs(float(rep[k]) - want) > tol: return False, f"{k}={rep[k]} want {want}"
        return True, ""
    if task_id == "m4_image":
        for fn, fmt in [("quad.jpg", "JPEG"), ("quad.gif", "GIF")]:
            p = BASE / fn
            if not p.exists(): return False, f"{fn} not written"
            try:
                from PIL import Image
                im = Image.open(p); im.load()
                if im.size != (16, 16): return False, f"{fn} size {im.size}"
            except Exception as e:
                return False, f"{fn} unreadable: {e}"
        if rep.get("w") != 16 or rep.get("h") != 16: return False, f"report dimensions: {rep}"
        try:
            jd, gd = float(rep["jpeg_diff"]), float(rep["gif_diff"])
        except Exception:
            return False, f"report missing diffs: {rep}"
        if jd > 3 or gd != 0: return False, f"diff too large: jpeg={jd} gif={gd}"
        return True, ""
    return False, "unknown task"

def run_case(model, task):
    messages = [{"role": "system", "content": SYSTEM}, {"role": "user", "content": task["prompt"]}]
    attempts = 0; ctok = ptok = 0; errors = []
    while attempts < 3:
        attempts += 1
        try:
            content, c, p = v4.api_chat(model, messages)
        except Exception as e:
            return {"model": model["name"], "task": task["id"], "success": False, "attempts": attempts,
                    "completion_tokens": ctok, "prompt_tokens": ptok, "failure": f"api error: {e}", "errors": errors}
        ctok += c; ptok += p
        code = extract_code(content)
        if "use \"std/" not in code and task["id"] != "m1_dataframe":
            # still allow if import uses single quotes? judge via run
            pass
        setup_workspace(task["id"])
        (BASE / "main.ail2").write_text(code)
        try:
            r = subprocess.run([str(AIL2), "run", str(BASE / "main.ail2")], capture_output=True, text=True, cwd=str(BASE), timeout=90)
            ec, out, err = r.returncode, r.stdout, r.stderr
        except subprocess.TimeoutExpired:
            ec, out, err = 124, "", "timeout"
        ok, reason = validate(task["id"], {"main.ail2": code}, ec, out, err)
        if ok:
            return {"model": model["name"], "task": task["id"], "success": True, "attempts": attempts,
                    "first_success": attempts == 1, "completion_tokens": ctok, "prompt_tokens": ptok,
                    "source": code, "errors": errors}
        errors.append(reason)
        detail = (err.strip() or out.strip())[:700]
        messages.append({"role": "assistant", "content": content[:4000]})
        messages.append({"role": "user", "content": f"Your program failed: {reason}\nOutput/error:\n{detail}\nReturn the corrected complete AIL-2 program in ONE fenced ```ail2 block."})
    return {"model": model["name"], "task": task["id"], "success": False, "attempts": attempts,
            "first_success": False, "completion_tokens": ctok, "prompt_tokens": ptok,
            "failure": errors[-1] if errors else "unknown", "errors": errors}

def main():
    models = v4.MODELS
    tasks = TASKS
    out = OUT
    if "--models" in sys.argv:
        wanted = set(sys.argv[sys.argv.index("--models") + 1].split(","))
        models = [m for m in models if m["name"] in wanted]
    if "--tasks" in sys.argv:
        wanted_t = set(sys.argv[sys.argv.index("--tasks") + 1].split(","))
        tasks = [t for t in tasks if t["id"] in wanted_t]
    if "--out" in sys.argv:
        out = pathlib.Path(sys.argv[sys.argv.index("--out") + 1])
    results = []; done = 0; total = len(models) * len(tasks)
    for model in models:
        for task in tasks:
            done += 1
            rec = run_case(model, task)
            results.append(rec)
            log(f"{done}/{total} {rec['model']:<24} {rec['task']:<16} ok={rec['success']} attempts={rec['attempts']} ctok={rec['completion_tokens']}" + (f" fail={rec.get('failure','')[:100]}" if not rec["success"] else ""))
            out.write_text(json.dumps(results, indent=2, ensure_ascii=False))
    print("done", len(results))

if __name__ == "__main__":
    main()
