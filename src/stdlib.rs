//! Standard library beyond the core runtime: text/regex, dates, CSV, sqlite,
//! HTTP server, crypto helpers, CLI/logging. All functions are pure-ish builtins
//! exposed in both interpreter and AOT (this file is embedded by codegen).
#![allow(dead_code, unused_variables)]

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, OnceLock};
use crate::eval::AilError;
use crate::value::Value;

static SCRIPT_ARGS: OnceLock<Vec<String>> = OnceLock::new();

pub fn set_script_args(args: Vec<String>) {
    let _ = SCRIPT_ARGS.set(args);
}

pub fn script_args() -> &'static [String] {
    SCRIPT_ARGS.get().map(|v| v.as_slice()).unwrap_or(&[])
}

fn err(code: &'static str, msg: impl Into<String>, node: &str) -> AilError {
    AilError::new(code, msg).with_node(node)
}

fn need(name: &str, args: &[Value], min: usize, max: usize, node: &str) -> Result<(), AilError> {
    if args.len() < min || args.len() > max {
        return Err(err("E_ARITY", format!("{name}: expects {min}..={max} args, got {}", args.len()), node));
    }
    Ok(())
}

fn sarg<'a>(name: &str, args: &'a [Value], i: usize, node: &str) -> Result<&'a str, AilError> {
    args.get(i).and_then(|v| v.as_str_ref()).ok_or_else(|| err("E_TYPE", format!("{name}: argument {} must be a string", i + 1), node))
}

fn iarg(name: &str, args: &[Value], i: usize, node: &str) -> Result<i64, AilError> {
    match args.get(i) {
        Some(v) if v.as_int().is_some() => Ok(v.as_int().unwrap()),
        Some(v) if v.as_num().is_some() => Ok(v.as_num().unwrap() as i64),
        _ => Err(err("E_TYPE", format!("{name}: argument {} must be a number", i + 1), node)),
    }
}

fn list_of(v: &Value) -> Option<Vec<Value>> {
    if let Some(xs) = v.as_list_ref() { return Some(xs.to_vec()); }
    if let Some(xs) = v.as_ints_ref() { return Some(xs.iter().map(|i| Value::Int(*i)).collect()); }
    if let Some(xs) = v.as_strs_ref() { return Some(xs.iter().map(|s| Value::str(s)).collect()); }
    if let Some(xs) = v.as_floats_ref() { return Some(xs.iter().map(|f| Value::Num(*f)).collect()); }
    if let Some(r) = v.as_recs_ref() {
        let n = r.ncols;
        let mut out = Vec::with_capacity(r.nrows());
        if n > 0 { for i in 0..r.nrows() { out.push(Value::recs_row_value(&r.keys, &r.flat[i*n..i*n+n])); } }
        return Some(out);
    }
    if let Some(mx) = v.as_matrix_ref() {
        let mut out = Vec::with_capacity(mx.nrows());
        for i in 0..mx.nrows() { out.push(mx.row_value(i)); }
        return Some(out);
    }
    None
}

fn str_list(xs: Vec<String>) -> Value {
    Value::strs_from_strings(xs)
}

fn map_of(entries: Vec<(&str, Value)>) -> Value {
    let mut m = BTreeMap::new();
    for (k, v) in entries { m.insert(k.to_string(), v); }
    Value::map(m)
}

fn opt_map<'a>(args: &'a [Value], i: usize) -> Option<&'a Value> {
    args.get(i).filter(|v| v.as_map_ref().is_some())
}

fn opt_bool(args: &[Value], i: usize, key: &str, default: bool) -> bool {
    match args.get(i).and_then(|v| v.as_map_ref()).and_then(|m| m.get(key)) {
        Some(v) => v.as_bool().unwrap_or(default),
        None => default,
    }
}

fn opt_str(args: &[Value], i: usize, key: &str, default: &str) -> String {
    match args.get(i).and_then(|v| v.as_map_ref()).and_then(|m| m.get(key)) {
        Some(v) => v.as_str_ref().unwrap_or(default).to_string(),
        None => default.to_string(),
    }
}

fn opt_int(args: &[Value], i: usize, key: &str, default: i64) -> i64 {
    match args.get(i).and_then(|v| v.as_map_ref()).and_then(|m| m.get(key)) {
        Some(v) => v.as_int().or_else(|| v.as_num().map(|n| n as i64)).unwrap_or(default),
        None => default,
    }
}

pub fn dispatch(name: &str, args: &[Value], node: &str, holes: &HashMap<String, Value>) -> Option<Result<Value, AilError>> {
    match name {
        "args" => Some(b_args(args, node)),
        "cli" => Some(b_cli(args, node)),
        "arg" => Some(b_arg(args, node)),
        "append_file" => Some(b_append_file(args, node)),
        "list_dir" => Some(b_list_dir(args, node)),
        "remove_file" => Some(b_remove_file(args, node)),
        "remove_dir_all" => Some(b_remove_dir_all(args, node)),
        "copy_tree" => Some(b_copy_tree(args, node)),
        "rename" => Some(b_rename(args, node)),
        "copy_file" => Some(b_copy_file(args, node)),
        "temp_dir" => Some(b_temp_dir(args, node)),
        "file_size" => Some(b_file_size(args, node)),
        "file_stat" => Some(b_file_stat(args, node)),
        "read_bytes_range" => Some(b_read_bytes_range(args, node)),
        "write_bytes_at" => Some(b_write_bytes_at(args, node)),
        "read_lines" => Some(b_read_lines(args, node)),
        "exec_stream" => Some(b_exec_stream(args, node, holes)),
        "sh_stream" => Some(b_sh_stream(args, node, holes)),
        "http_download" => Some(b_http_download(args, node)),
        "multipart_encode" => Some(b_multipart_encode(args, node)),
        "multipart_parse" => Some(b_multipart_parse(args, node)),
        "bytes_from_text" => Some(b_bytes_from_text(args, node)),
        "bytes_to_text" => Some(b_bytes_to_text(args, node, false)),
        "bytes_to_text_lossy" => Some(b_bytes_to_text(args, node, true)),
        "bytes_from_ints" => Some(b_bytes_from_ints(args, node)),
        "bytes_to_ints" => Some(b_bytes_to_ints(args, node)),
        "bytes_slice" => Some(b_bytes_slice(args, node)),
        "bytes_concat" => Some(b_bytes_concat(args, node)),
        "read_bytes" => Some(b_read_bytes(args, node)),
        "write_bytes" => Some(b_write_bytes(args, node)),
        "append_bytes" => Some(b_append_bytes(args, node)),
        "read_stdin_bytes" => Some(b_read_stdin_bytes(args, node)),
        "b64_decode_bytes" => Some(b_b64_decode_bytes(args, node)),
        "hex_decode_bytes" => Some(b_hex_decode_bytes(args, node)),
        "zlib_compress_bytes" => Some(b_zlib_compress_bytes(args, node)),
        "zlib_decompress_bytes" => Some(b_zlib_decompress_bytes(args, node)),
        "read_stdin" => Some(b_read_stdin(args, node)),
        "read_line" => Some(b_read_line(args, node)),
        "eprint" => Some(b_eprint(args, node)),
        "debug" => Some(b_debug(args, node)),
        "log" => Some(b_log(args, node)),
        "fail" => Some(b_fail(args, node)),
        "exit" => Some(b_exit(args, node)),
        "abs" => Some(b_math_abs(args, node)),
        "sqrt" => Some(b_math_sqrt(args, node)),
        "pow" => Some(b_math_pow(args, node)),
        "floor" => Some(b_math_floor(args, node)),
        "ceil" => Some(b_math_ceil(args, node)),
        "round" => Some(b_math_round(args, node)),
        "ln" => Some(b_math_ln(args, node)),
        "log_base" => Some(b_math_log_base(args, node)),
        "log2" => Some(b_math_log2(args, node)),
        "log10" => Some(b_math_log10(args, node)),
        "exp" => Some(b_math_exp(args, node)),
        "sin" => Some(b_math_sin(args, node)),
        "cos" => Some(b_math_cos(args, node)),
        "tan" => Some(b_math_tan(args, node)),
        "asin" => Some(b_math_asin(args, node)),
        "acos" => Some(b_math_acos(args, node)),
        "atan" => Some(b_math_atan(args, node)),
        "atan2" => Some(b_math_atan2(args, node)),
        "hypot" => Some(b_math_hypot(args, node)),
        "is_nan" => Some(b_is_nan(args, node)),
        "is_inf" => Some(b_is_inf(args, node)),
        "random_float" => Some(b_random_float(args, node)),
        "pi" => Some(b_math_pi(args, node)),
        "e" => Some(b_math_e(args, node)),
        "basename" => Some(b_basename(args, node)),
        "extension" => Some(b_extension(args, node)),
        "b64_encode" => Some(b_b64_encode(args, node)),
        "b64_decode" => Some(b_b64_decode(args, node)),
        "hex_encode" => Some(b_hex_encode(args, node)),
        "hex_decode" => Some(b_hex_decode(args, node)),
        "sha256" => Some(b_sha256(args, node)),
        "md5" => Some(b_md5(args, node)),
        "sha1" => Some(b_sha1(args, node)),
        "hmac_sha512" => Some(b_hmac_sha512(args, node)),
        "hmac_sha256" => Some(b_hmac_sha256(args, node)),
        "sha512" => Some(b_sha512(args, node)),
        "random_bytes" => Some(b_random_bytes(args, node)),
        "random_int" => Some(b_random_int(args, node)),
        "uuid" => Some(b_uuid(args, node)),
        "pbkdf2_hmac" => Some(b_pbkdf2_hmac(args, node)),
        "ct_equal" => Some(b_ct_equal(args, node)),
        "aes_gcm_encrypt" => Some(b_aes_gcm_encrypt(args, node)),
        "aes_gcm_decrypt" => Some(b_aes_gcm_decrypt(args, node)),
        "aes_cbc_encrypt" => Some(b_aes_cbc_encrypt(args, node)),
        "aes_cbc_decrypt" => Some(b_aes_cbc_decrypt(args, node)),
        "zlib_compress" => Some(b_zlib_compress(args, node)),
        "zlib_decompress" => Some(b_zlib_decompress(args, node)),
        "gzip_compress" => Some(b_gzip_compress(args, node)),
        "gzip_decompress" => Some(b_gzip_decompress(args, node)),
        "gzip_compress_bytes" => Some(b_gzip_compress_bytes(args, node)),
        "gzip_decompress_bytes" => Some(b_gzip_decompress_bytes(args, node)),
        "zip_list" => Some(b_zip_list(args, node)),
        "zip_read" => Some(b_zip_read(args, node)),
        "zip_extract" => Some(b_zip_extract(args, node)),
        "zip_create" => Some(b_zip_create(args, node)),
        "tar_list" => Some(b_tar_list(args, node)),
        "tar_read" => Some(b_tar_read(args, node)),
        "tar_extract" => Some(b_tar_extract(args, node)),
        "tar_create" => Some(b_tar_create(args, node)),
        "html_escape" => Some(b_html_escape(args, node)),
        "html_unescape" => Some(b_html_unescape(args, node)),
        "html_parse" => Some(b_html_parse(args, node)),
        "xml_parse" => Some(b_xml_parse(args, node)),
        "html_select" => Some(b_html_select(args, node)),
        "html_serialize" => Some(b_html_serialize(args, node)),
        "xml_serialize" => Some(b_xml_serialize(args, node)),
        "xml_find" => Some(b_html_select(args, node)),
        "node_text" => Some(b_node_text(args, node)),
        "node_attr" => Some(b_node_attr(args, node)),
        "html_text" => Some(b_html_text(args, node)),
        "html_links" => Some(b_html_links(args, node)),
        "http_request" => Some(b_http_request(args, node)),
        "http_get" => Some(b_http_get(args, node)),
        "http_post" => Some(b_http_post(args, node)),
        "url_encode" => Some(b_url_encode(args, node)),
        "url_build_query" => Some(b_url_build_query(args, node)),
        "url_decode" => Some(b_url_decode(args, node)),
        "parse_query" => Some(b_parse_query(args, node)),
        "parse_url" => Some(b_parse_url(args, node)),
        "now_ms" => Some(b_now_ms(args, node)),
        "date_parse" => Some(b_date_parse(args, node)),
        "date_format" => Some(b_date_format(args, node)),
        "date_parts" => Some(b_date_parts(args, node)),
        "date_from_parts" => Some(b_date_from_parts(args, node)),
        "date_add" => Some(b_date_add(args, node)),
        "date_diff" => Some(b_date_diff(args, node)),
        "tz_offset" => Some(b_tz_offset(args, node)),
        "csv_parse" => Some(b_csv_parse(args, node)),
        "csv_records" => Some(b_csv_records(args, node)),
        "csv_write" => Some(b_csv_write(args, node)),
        "toml_parse" => Some(b_toml_parse(args, node)),
        "toml_write" => Some(b_toml_write(args, node)),
        "yaml_parse" => Some(b_yaml_parse(args, node)),
        "yaml_write" => Some(b_yaml_write(args, node)),
        "ini_parse" => Some(b_ini_parse(args, node)),
        "ini_write" => Some(b_ini_write(args, node)),
        "re_test" => Some(b_re_test(args, node)),
        "re_find" => Some(b_re_find(args, node)),
        "re_find_all" => Some(b_re_find_all(args, node)),
        "re_match" => Some(b_re_match(args, node)),
        "re_replace" => Some(b_re_replace(args, node)),
        "re_split" => Some(b_re_split(args, node)),
        "sqlite_query" => Some(b_sqlite_query(args, node)),
        "sqlite_exec" => Some(b_sqlite_exec(args, node)),
        "sqlite_batch" => Some(b_sqlite_batch(args, node)),
        "seq" => Some(b_seq(args, node, holes)),
        "http_serve" => Some(b_http_serve(args, node, holes)),
        "ws_exchange" => Some(b_ws_exchange(args, node)),
        "ws_serve" => Some(b_ws_serve(args, node, holes)),
        _ => None,
    }
}

// ---------------- CLI / IO / logging ----------------

pub fn parse_cli_tokens(tokens: &[String], spec: Option<&Value>, node: &str) -> Result<Value, AilError> {
    let mut positional: Vec<Value> = Vec::new();
    let mut flags: BTreeMap<String, Value> = BTreeMap::new();
    let mut stop = false;
    let mut i = 0usize;
    let flag_types: Option<&crate::value::MapData> = spec.and_then(|s| s.as_map_ref())
        .and_then(|m| m.get("flags")).and_then(|v| v.as_map_ref());
    if let Some(sp) = spec {
        if let Some(sm) = sp.as_map_ref() {
            if !sm.contains_key("flags") && !sm.is_empty() {
                return Err(err("E_ARGS", "cli: spec must look like {flags: {name: \"bool\"|\"string\"|\"int\"|\"number\"}, defaults: {...}}", node));
            }
        } else { return Err(err("E_ARGS", "cli: spec must be a map", node)); }
    }
    let mut set_flag = |key: &str, raw: Option<&str>, flags: &mut BTreeMap<String, Value>| -> Result<(), AilError> {
        if let Some(ft) = flag_types {
            let ty = match ft.get(key).and_then(|v| v.as_str_ref()) {
                Some(t) => t,
                None => return Err(err("E_ARGS", format!("cli: unknown flag --{key}"), node)),
            };
            match ty {
                "bool" => {
                    let b = match raw {
                        None => true,
                        Some(r) if r.eq_ignore_ascii_case("true") || r == "1" => true,
                        Some(r) if r.eq_ignore_ascii_case("false") || r == "0" => false,
                        Some(_) => return Err(err("E_ARGS", format!("cli: --{key} expects a boolean"), node)),
                    };
                    flags.insert(key.to_string(), Value::Bool(b));
                }
                "string" | "str" => {
                    let v = raw.ok_or_else(|| err("E_ARGS", format!("cli: --{key} expects a value"), node))?;
                    flags.insert(key.to_string(), Value::str(v));
                }
                "int" => {
                    let v = raw.ok_or_else(|| err("E_ARGS", format!("cli: --{key} expects an integer"), node))?;
                    let n: i64 = v.parse().map_err(|_| err("E_ARGS", format!("cli: --{key} expects an integer, got {v:?}"), node))?;
                    flags.insert(key.to_string(), Value::Int(n));
                }
                "number" | "float" => {
                    let v = raw.ok_or_else(|| err("E_ARGS", format!("cli: --{key} expects a number"), node))?;
                    let n: f64 = v.parse().map_err(|_| err("E_ARGS", format!("cli: --{key} expects a number, got {v:?}"), node))?;
                    flags.insert(key.to_string(), Value::Num(n));
                }
                other => return Err(err("E_ARGS", format!("cli: unsupported flag type {other:?} for --{key} (use bool, string, int, number)"), node)),
            }
        } else {
            match raw {
                Some(r) => { flags.insert(key.to_string(), Value::str(r)); }
                None => { flags.insert(key.to_string(), Value::Bool(true)); }
            }
        }
        Ok(())
    };
    while i < tokens.len() {
        let t = &tokens[i];
        if !stop && t == "--" { stop = true; i += 1; continue; }
        if !stop && (t.starts_with("--") && t.len() > 2 || t.starts_with('-') && t.len() == 2 && !t[1..].chars().all(|c| c.is_ascii_digit())) {
            let body = if t.starts_with("--") { &t[2..] } else { &t[1..] };
            if let Some(eq) = body.find('=') {
                let key = &body[..eq]; let val = &body[eq+1..];
                set_flag(key, Some(val), &mut flags)?;
                i += 1;
            } else if let Some(ft) = flag_types {
                let key = body;
                let ty = match ft.get(key).and_then(|v| v.as_str_ref()) {
                    Some(t) => t,
                    None => return Err(err("E_ARGS", format!("cli: unknown flag --{key}"), node)),
                };
                if ty == "bool" {
                    set_flag(key, None, &mut flags)?;
                    i += 1;
                } else {
                    if i + 1 >= tokens.len() { return Err(err("E_ARGS", format!("cli: --{key} expects a value"), node)); }
                    let val = &tokens[i + 1];
                    set_flag(key, Some(val), &mut flags)?;
                    i += 2;
                }
            } else {
                flags.insert(body.to_string(), Value::Bool(true));
                i += 1;
            }
        } else {
            positional.push(Value::str(t.as_str()));
            i += 1;
        }
    }
    if let Some(spec) = spec {
        if let Some(sm) = spec.as_map_ref() {
            if let Some(defaults) = sm.get("defaults").and_then(|v| v.as_map_ref()) {
                for (k, v) in defaults.iter() {
                    if !flags.contains_key(k.as_str()) { flags.insert(k.clone().to_string(), v.clone()); }
                }
            }
            if let Some(ft) = flag_types {
                for (k, _) in ft.iter() {
                    if let Some(v) = sm.get("defaults").and_then(|d| d.as_map_ref()).and_then(|d| d.get(k)) {
                        if !flags.contains_key(k.as_str()) { flags.insert(k.clone().to_string(), v.clone()); }
                    }
                }
            }
        }
    }
    let pos = Value::list(positional);
    let fv = Value::map(flags);
    Ok(Value::record(vec![(Arc::new("positional".into()), pos), (Arc::new("flags".into()), fv)]))
}

fn b_args(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("args", args, 0, 0, node)?;
    Ok(str_list(script_args().to_vec()))
}

fn b_cli(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("cli", args, 0, 1, node)?;
    let spec = args.get(0);
    let toks: Vec<String> = script_args().to_vec();
    parse_cli_tokens(&toks, spec, node)
}

fn b_arg(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("arg", args, 1, 2, node)?;
    let raw = sarg("arg", args, 0, node)?;
    let key = raw.trim_start_matches('-');
    if let Ok(parsed) = parse_cli_tokens(&script_args().to_vec(), None, node) {
        if let Some(flags) = parsed.as_map_ref().and_then(|m| m.get("flags")).and_then(|v| v.as_map_ref()) {
            if let Some(v) = flags.get(key) { return Ok(v.clone()); }
        }
    }
    if let Some(d) = args.get(1) { Ok(d.clone()) } else { Ok(Value::Nil) }
}

fn bytes_arg<'a>(name: &str, args: &'a [Value], i: usize, node: &str) -> Result<&'a [u8], AilError> {
    match args.get(i) {
        Some(v) if v.as_bytes_ref().is_some() => Ok(v.as_bytes_ref().unwrap()),
        Some(v) if v.as_str_ref().is_some() => Ok(v.as_str_ref().unwrap().as_bytes()),
        _ => Err(err("E_TYPE", format!("{name}: argument {} must be bytes or string", i + 1), node)),
    }
}

fn bytes_only_arg<'a>(name: &str, args: &'a [Value], i: usize, node: &str) -> Result<&'a [u8], AilError> {
    match args.get(i).and_then(|v| v.as_bytes_ref()) {
        Some(b) => Ok(b),
        None => Err(err("E_TYPE", format!("{name}: argument {} must be bytes", i + 1), node)),
    }
}

fn b_file_stat(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("file_stat", args, 1, 1, node)?;
    let p = sarg("file_stat", args, 0, node)?;
    match std::fs::metadata(p) {
        Ok(md) => {
            let mtime_ms = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| Value::Int(d.as_millis() as i64)).unwrap_or(Value::Nil);
            Ok(map_of(vec![
                ("exists", Value::Bool(true)),
                ("is_file", Value::Bool(md.is_file())),
                ("is_dir", Value::Bool(md.is_dir())),
                ("size", Value::Int(md.len() as i64)),
                ("mtime_ms", mtime_ms),
                ("path", Value::str(p)),
            ]))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(map_of(vec![
            ("exists", Value::Bool(false)),
            ("is_file", Value::Bool(false)),
            ("is_dir", Value::Bool(false)),
            ("size", Value::Int(0)),
            ("mtime_ms", Value::Nil),
            ("path", Value::str(p)),
        ])),
        Err(e) => Err(err("E_IO", format!("file_stat {p}: {e}"), node)),
    }
}

fn b_read_bytes_range(args: &[Value], node: &str) -> Result<Value, AilError> {
    use std::io::{Read, Seek, SeekFrom};
    need("read_bytes_range", args, 2, 3, node)?;
    let p = sarg("read_bytes_range", args, 0, node)?;
    let off = iarg("read_bytes_range", args, 1, node)?;
    if off < 0 { return Err(err("E_ARGS", "read_bytes_range: offset must be >= 0", node)); }
    let limit = if args.len() == 3 {
        let n = iarg("read_bytes_range", args, 2, node)?;
        if n < 0 || n > 256 * 1024 * 1024 { return Err(err("E_ARGS", "read_bytes_range: length must be 0..=256MiB", node)); }
        Some(n as u64)
    } else { None };
    let mut f = std::fs::File::open(p).map_err(|e| err("E_IO", format!("read_bytes_range {p}: {e}"), node))?;
    f.seek(SeekFrom::Start(off as u64)).map_err(|e| err("E_IO", format!("read_bytes_range seek {p}: {e}"), node))?;
    let mut out = Vec::new();
    if let Some(n) = limit {
        f.take(n).read_to_end(&mut out).map_err(|e| err("E_IO", format!("read_bytes_range {p}: {e}"), node))?;
    } else {
        f.read_to_end(&mut out).map_err(|e| err("E_IO", format!("read_bytes_range {p}: {e}"), node))?;
    }
    Ok(Value::bytes(out))
}

fn b_write_bytes_at(args: &[Value], node: &str) -> Result<Value, AilError> {
    use std::io::{Seek, SeekFrom, Write};
    need("write_bytes_at", args, 3, 3, node)?;
    let p = sarg("write_bytes_at", args, 0, node)?;
    let off = iarg("write_bytes_at", args, 1, node)?;
    if off < 0 { return Err(err("E_ARGS", "write_bytes_at: offset must be >= 0", node)); }
    let data = bytes_arg("write_bytes_at", args, 2, node)?;
    if let Some(parent) = std::path::Path::new(p).parent() {
        if !parent.as_os_str().is_empty() { let _ = std::fs::create_dir_all(parent); }
    }
    let mut f = std::fs::OpenOptions::new().create(true).write(true).open(p).map_err(|e| err("E_IO", format!("write_bytes_at {p}: {e}"), node))?;
    f.seek(SeekFrom::Start(off as u64)).map_err(|e| err("E_IO", format!("write_bytes_at seek {p}: {e}"), node))?;
    f.write_all(data).map_err(|e| err("E_IO", format!("write_bytes_at {p}: {e}"), node))?;
    f.flush().map_err(|e| err("E_IO", format!("write_bytes_at {p}: {e}"), node))?;
    Ok(Value::str(p))
}

fn split_text_lines(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in s.split('\n') {
        let part = part.strip_suffix('\r').unwrap_or(part);
        out.push(part.to_string());
    }
    if s.ends_with('\n') { out.pop(); }
    if s.is_empty() { out.clear(); }
    out
}

fn b_read_lines(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("read_lines", args, 1, 1, node)?;
    let p = sarg("read_lines", args, 0, node)?;
    let raw = std::fs::read(p).map_err(|e| err("E_IO", format!("read_lines {p}: {e}"), node))?;
    let text = String::from_utf8_lossy(&raw);
    Ok(str_list(split_text_lines(&text)))
}

fn stream_process(mut cmd: std::process::Command, opts: Option<&Value>, node: &str, holes: &HashMap<String, Value>) -> Result<Value, AilError> {
    use std::io::{Read, Write};
    use std::process::Stdio;
    let mut input: Option<Vec<u8>> = None;
    let mut on_line: Option<Value> = None;
    if let Some(m) = opts.and_then(|v| v.as_map_ref()) {
        if let Some(cwd) = m.get("cwd") {
            if !cwd.is_nil() {
                let c = cwd.as_str_ref().ok_or_else(|| err("E_TYPE", "stream: opts.cwd must be a string", node))?;
                cmd.current_dir(c);
            }
        }
        if let Some(envm) = m.get("env").and_then(|v| v.as_map_ref()) {
            for (k, v) in envm.iter() {
                if v.is_nil() { cmd.env_remove(k.to_string()); }
                else { cmd.env(k.to_string(), csv_cell_text(v)); }
            }
        }
        if let Some(iv) = m.get("input") {
            if iv.is_nil() { input = None; }
            else if let Some(b) = iv.as_bytes_ref() { input = Some(b.to_vec()); }
            else if let Some(t) = iv.as_str_ref() { input = Some(t.as_bytes().to_vec()); }
            else { input = Some(iv.to_json().unwrap_or_else(|_| iv.display()).into_bytes()); }
        }
        if let Some(h) = m.get("on_line") {
            if !h.is_nil() {
                if h.as_lambda().is_none() && h.as_native().is_none() && h.as_builtin().is_none() {
                    return Err(err("E_TYPE", "stream: opts.on_line must be a function", node));
                }
                on_line = Some(h.clone());
            }
        }
    }
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| err("E_IO", format!("stream spawn failed: {e}"), node))?;
    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let writer = stdin.map(|mut sin| {
        let data = input.unwrap_or_default();
        std::thread::spawn(move || {
            let _ = sin.write_all(&data);
            let _ = sin.flush();
        })
    });
    let (tx, rx) = std::sync::mpsc::channel::<(u8, Vec<u8>)>();
    let reader = |stream: Option<Box<dyn Read + Send>>, id: u8, tx: std::sync::mpsc::Sender<(u8, Vec<u8>)>| -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut all: Vec<u8> = Vec::new();
            let mut linebuf: Vec<u8> = Vec::new();
            if let Some(mut rd) = stream {
                let mut buf = [0u8; 8192];
                loop {
                    match rd.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            all.extend_from_slice(&buf[..n]);
                            for &b in &buf[..n] {
                                if b == b'\n' {
                                    let mut l = std::mem::take(&mut linebuf);
                                    if l.last() == Some(&b'\r') { l.pop(); }
                                    let _ = tx.send((id, l));
                                } else { linebuf.push(b); }
                            }
                        }
                        Err(_) => break,
                    }
                }
            }
            if !linebuf.is_empty() {
                if linebuf.last() == Some(&b'\r') { linebuf.pop(); }
                let _ = tx.send((id, linebuf));
            }
            all
        })
    };
    let out_handle = reader(stdout.map(|s| Box::new(s) as Box<dyn Read + Send>), 1, tx.clone());
    let err_handle = reader(stderr.map(|s| Box::new(s) as Box<dyn Read + Send>), 2, tx);
    let mut cb_err: Option<AilError> = None;
    while let Ok((id, line_bytes)) = rx.recv() {
        if let Some(h) = &on_line {
            if cb_err.is_none() {
                let line = String::from_utf8_lossy(&line_bytes).into_owned();
                let mut ev = BTreeMap::new();
                ev.insert("stream".to_string(), Value::str(if id == 1 { "stdout" } else { "stderr" }));
                ev.insert("line".to_string(), Value::str(line));
                if let Err(e) = crate::eval::rt::apply_holes(h, &[Value::map(ev)], node, holes) { cb_err = Some(e); }
            }
        }
    }
    let out = out_handle.join().unwrap_or_default();
    let er = err_handle.join().unwrap_or_default();
    if let Some(w) = writer { let _ = w.join(); }
    let status = child.wait().map_err(|e| err("E_IO", format!("stream wait failed: {e}"), node))?;
    if let Some(e) = cb_err { return Err(e); }
    let code = status.code().unwrap_or(-1) as i64;
    Ok(map_of(vec![
        ("code", Value::Int(code)),
        ("out", Value::str(String::from_utf8_lossy(&out).into_owned())),
        ("err", Value::str(String::from_utf8_lossy(&er).into_owned())),
        ("out_bytes", Value::bytes(out)),
        ("err_bytes", Value::bytes(er)),
    ]))
}

fn b_exec_stream(args: &[Value], node: &str, holes: &HashMap<String, Value>) -> Result<Value, AilError> {
    need("exec_stream", args, 1, 3, node)?;
    let prog = sarg("exec_stream", args, 0, node)?;
    let mut cmd = std::process::Command::new(prog);
    let mut opts: Option<&Value> = None;
    if args.len() >= 2 {
        if let Some(xs) = list_of(&args[1]) {
            for x in xs.iter() { cmd.arg(csv_cell_text(x)); }
            if args.len() == 3 { opts = Some(&args[2]); }
        } else if args.len() == 2 && args[1].as_map_ref().is_some() {
            opts = Some(&args[1]);
        } else {
            return Err(err("E_TYPE", "exec_stream: argument 2 must be a list of args (or a map of opts)", node));
        }
    }
    stream_process(cmd, opts, node, holes)
}

fn b_sh_stream(args: &[Value], node: &str, holes: &HashMap<String, Value>) -> Result<Value, AilError> {
    need("sh_stream", args, 1, 2, node)?;
    let script = sarg("sh_stream", args, 0, node)?;
    let mut cmd = if cfg!(windows) {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", script]);
        c
    } else {
        let mut c = std::process::Command::new("sh");
        c.args(["-c", script]);
        c
    };
    let _ = &mut cmd;
    stream_process(cmd, args.get(1), node, holes)
}

fn b_bytes_from_text(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("bytes_from_text", args, 1, 1, node)?;
    Ok(Value::bytes(sarg("bytes_from_text", args, 0, node)?.as_bytes().to_vec()))
}

fn b_bytes_to_text(args: &[Value], node: &str, lossy: bool) -> Result<Value, AilError> {
    let name = if lossy { "bytes_to_text_lossy" } else { "bytes_to_text" };
    need(name, args, 1, 1, node)?;
    let b = bytes_only_arg(name, args, 0, node)?;
    if lossy {
        Ok(Value::str(String::from_utf8_lossy(b).into_owned()))
    } else {
        String::from_utf8(b.to_vec()).map(Value::str).map_err(|e| err("E_ENCODING", format!("bytes_to_text: invalid UTF-8 at byte {}", e.utf8_error().valid_up_to()), node))
    }
}

fn b_bytes_from_ints(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("bytes_from_ints", args, 1, 1, node)?;
    let xs = list_of(&args[0]).ok_or_else(|| err("E_TYPE", "bytes_from_ints: expects a list of integers 0..255", node))?;
    let mut out = Vec::with_capacity(xs.len());
    for (i, v) in xs.iter().enumerate() {
        let n = v.as_int().ok_or_else(|| err("E_TYPE", format!("bytes_from_ints: item {i} is not an integer"), node))?;
        if !(0..=255).contains(&n) { return Err(err("E_TYPE", format!("bytes_from_ints: item {i} out of range 0..255: {n}"), node)); }
        out.push(n as u8);
    }
    Ok(Value::bytes(out))
}

fn b_bytes_to_ints(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("bytes_to_ints", args, 1, 1, node)?;
    let b = bytes_only_arg("bytes_to_ints", args, 0, node)?;
    Ok(Value::ints(b.iter().map(|x| *x as i64).collect()))
}

fn b_bytes_slice(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("bytes_slice", args, 2, 3, node)?;
    let b = bytes_only_arg("bytes_slice", args, 0, node)?;
    let len = b.len() as i64;
    let norm = |mut i: i64| -> usize { if i < 0 { i += len; } (if i < 0 { 0 } else if i > len { len } else { i }) as usize };
    let st = norm(iarg("bytes_slice", args, 1, node)?);
    let en = if args.len() == 3 { norm(iarg("bytes_slice", args, 2, node)?) } else { b.len() };
    if st >= en { Ok(Value::bytes(Vec::new())) } else { Ok(Value::bytes(b[st..en].to_vec())) }
}

fn b_bytes_concat(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("bytes_concat", args, 1, 64, node)?;
    let mut out = Vec::new();
    for i in 0..args.len() { out.extend_from_slice(bytes_only_arg("bytes_concat", args, i, node)?); }
    Ok(Value::bytes(out))
}

fn b_read_bytes(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("read_bytes", args, 1, 1, node)?;
    let p = sarg("read_bytes", args, 0, node)?;
    std::fs::read(p).map(Value::bytes).map_err(|e| err("E_IO", format!("read_bytes {p}: {e}"), node))
}

fn b_write_bytes(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("write_bytes", args, 2, 2, node)?;
    let p = sarg("write_bytes", args, 0, node)?;
    let b = bytes_only_arg("write_bytes", args, 1, node)?;
    if let Some(parent) = std::path::Path::new(p).parent() {
        if !parent.as_os_str().is_empty() { let _ = std::fs::create_dir_all(parent); }
    }
    std::fs::write(p, b).map_err(|e| err("E_IO", format!("write_bytes {p}: {e}"), node))?;
    Ok(Value::str(p))
}

fn b_append_bytes(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("append_bytes", args, 2, 2, node)?;
    let p = sarg("append_bytes", args, 0, node)?;
    let b = bytes_only_arg("append_bytes", args, 1, node)?;
    use std::io::Write;
    if let Some(parent) = std::path::Path::new(p).parent() {
        if !parent.as_os_str().is_empty() { let _ = std::fs::create_dir_all(parent); }
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(p).map_err(|e| err("E_IO", format!("append_bytes {p}: {e}"), node))?;
    f.write_all(b).map_err(|e| err("E_IO", format!("append_bytes {p}: {e}"), node))?;
    Ok(Value::str(p))
}

fn b_read_stdin_bytes(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("read_stdin_bytes", args, 0, 1, node)?;
    use std::io::Read;
    let mut out = Vec::new();
    if args.len() == 1 {
        let n = iarg("read_stdin_bytes", args, 0, node)?;
        if n < 0 || n > 256 * 1024 * 1024 { return Err(err("E_ARGS", "read_stdin_bytes: max bytes must be 0..=256MiB", node)); }
        std::io::stdin().take(n as u64).read_to_end(&mut out).map_err(|e| err("E_IO", format!("read_stdin_bytes: {e}"), node))?;
    } else {
        std::io::stdin().read_to_end(&mut out).map_err(|e| err("E_IO", format!("read_stdin_bytes: {e}"), node))?;
    }
    Ok(Value::bytes(out))
}

fn b_read_stdin(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("read_stdin", args, 0, 0, node)?;
    use std::io::Read;
    let mut s = String::new();
    std::io::stdin().read_to_string(&mut s).map_err(|e| err("E_IO", format!("read_stdin: {e}"), node))?;
    Ok(Value::str(s))
}

fn b_read_line(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("read_line", args, 0, 1, node)?;
    if let Some(p) = args.get(0) {
        if let Some(ps) = p.as_str_ref() { print!("{ps}"); use std::io::Write; let _ = std::io::stdout().flush(); }
    }
    let mut s = String::new();
    use std::io::BufRead;
    let n = std::io::stdin().lock().read_line(&mut s).map_err(|e| err("E_IO", format!("read_line: {e}"), node))?;
    if n == 0 { return Ok(Value::Nil); }
    while s.ends_with('\n') || s.ends_with('\r') { s.pop(); }
    Ok(Value::str(s))
}

fn b_append_file(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("append_file", args, 2, 2, node)?;
    let p = sarg("append_file", args, 0, node)?;
    let text = csv_cell_text(&args[1]);
    use std::io::Write;
    if let Some(parent) = std::path::Path::new(p).parent() {
        if !parent.as_os_str().is_empty() { let _ = std::fs::create_dir_all(parent); }
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(p).map_err(|e| err("E_IO", format!("append_file {p}: {e}"), node))?;
    f.write_all(text.as_bytes()).map_err(|e| err("E_IO", format!("append_file {p}: {e}"), node))?;
    Ok(Value::str(p))
}

fn b_list_dir(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("list_dir", args, 1, 1, node)?;
    let p = sarg("list_dir", args, 0, node)?;
    let rd = std::fs::read_dir(p).map_err(|e| err("E_IO", format!("list_dir {p}: {e}"), node))?;
    let mut names: Vec<String> = Vec::new();
    for ent in rd {
        let ent = ent.map_err(|e| err("E_IO", format!("list_dir {p}: {e}"), node))?;
        names.push(ent.file_name().to_string_lossy().into_owned());
    }
    names.sort();
    Ok(str_list(names))
}

fn b_remove_file(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("remove_file", args, 1, 1, node)?;
    let p = sarg("remove_file", args, 0, node)?;
    std::fs::remove_file(p).map_err(|e| err("E_IO", format!("remove_file {p}: {e}"), node))?;
    Ok(Value::str(p))
}

fn b_rename(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("rename", args, 2, 2, node)?;
    let old = sarg("rename", args, 0, node)?;
    let new = sarg("rename", args, 1, node)?;
    if let Some(parent) = std::path::Path::new(new).parent() {
        if !parent.as_os_str().is_empty() { let _ = std::fs::create_dir_all(parent); }
    }
    std::fs::rename(old, new).map_err(|e| err("E_IO", format!("rename {old} -> {new}: {e}"), node))?;
    Ok(Value::str(new))
}

fn b_copy_file(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("copy_file", args, 2, 2, node)?;
    let src = sarg("copy_file", args, 0, node)?;
    let dst = sarg("copy_file", args, 1, node)?;
    if let Some(parent) = std::path::Path::new(dst).parent() {
        if !parent.as_os_str().is_empty() { let _ = std::fs::create_dir_all(parent); }
    }
    std::fs::copy(src, dst).map_err(|e| err("E_IO", format!("copy_file {src} -> {dst}: {e}"), node))?;
    Ok(Value::str(dst))
}

fn b_remove_dir_all(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("remove_dir_all", args, 1, 1, node)?;
    let p = sarg("remove_dir_all", args, 0, node)?;
    std::fs::remove_dir_all(p).map_err(|e| err("E_IO", format!("remove_dir_all {p}: {e}"), node))?;
    Ok(Value::str(p))
}

fn copy_tree_rec(src: &std::path::Path, dst: &std::path::Path) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|e| format!("mkdir {}: {e}", dst.display()))?;
    let rd = std::fs::read_dir(src).map_err(|e| format!("read_dir {}: {e}", src.display()))?;
    for entry in rd {
        let entry = entry.map_err(|e| format!("read_dir {}: {e}", src.display()))?;
        let name = entry.file_name();
        let from = entry.path();
        let to = dst.join(&name);
        let ft = entry.file_type().map_err(|e| format!("stat {}: {e}", from.display()))?;
        if ft.is_dir() {
            copy_tree_rec(&from, &to)?;
        } else if ft.is_file() {
            std::fs::copy(&from, &to).map_err(|e| format!("copy {} -> {}: {e}", from.display(), to.display()))?;
        } else {
            return Err(format!("copy_tree: unsupported file type at {}", from.display()));
        }
    }
    Ok(())
}

fn b_copy_tree(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("copy_tree", args, 2, 2, node)?;
    let src = sarg("copy_tree", args, 0, node)?;
    let dst = sarg("copy_tree", args, 1, node)?;
    let sp = std::path::Path::new(src);
    if !sp.is_dir() { return Err(err("E_IO", format!("copy_tree: {src} is not a directory"), node)); }
    copy_tree_rec(sp, std::path::Path::new(dst)).map_err(|e| err("E_IO", format!("copy_tree {src} -> {dst}: {e}"), node))?;
    Ok(Value::str(dst))
}

fn b_temp_dir(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("temp_dir", args, 0, 0, node)?;
    Ok(Value::str(std::env::temp_dir().to_string_lossy().into_owned()))
}

fn b_file_size(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("file_size", args, 1, 1, node)?;
    let p = sarg("file_size", args, 0, node)?;
    let md = std::fs::metadata(p).map_err(|e| err("E_IO", format!("file_size {p}: {e}"), node))?;
    Ok(Value::Int(md.len() as i64))
}

fn b_eprint(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("eprint", args, 1, 1, node)?;
    eprintln!("{}", args[0].display());
    Ok(Value::Nil)
}

fn b_debug(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("debug", args, 1, 2, node)?;
    let (label, val) = if args.len() == 2 { (args[0].display(), &args[1]) } else { ("debug".to_string(), &args[0]) };
    let vjson = val.to_json().unwrap_or_else(|_| crate::value::json_quote(&val.display()));
    eprintln!("{{\"debug\":{},\"value\":{}}}", crate::value::json_quote(&label), vjson);
    if args.len() == 2 { Ok(args[1].clone()) } else { Ok(args[0].clone()) }
}

fn b_log(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("log", args, 2, 3, node)?;
    let level = sarg("log", args, 0, node)?;
    let msg = match args.get(1) {
        Some(v) if v.as_str_ref().is_some() => Value::Str(Arc::new(v.as_str_ref().unwrap().to_string())),
        Some(v) => v.clone(),
        None => Value::Nil,
    };
    let mut m: BTreeMap<String, Value> = BTreeMap::new();
    if let Some(fm) = args.get(2).and_then(|v| v.as_map_ref()) {
        for (k, v) in fm.iter() { m.insert(k.to_string(), v.clone()); }
    }
    let ms = now_ms_i64();
    m.insert("ts".into(), Value::str(format_iso(ms, "%Y-%m-%dT%H:%M:%S%.3fZ", 0)));
    m.insert("level".into(), Value::str(level));
    m.insert("msg".into(), msg);
    let line = Value::map(m).to_json().unwrap_or_else(|_| "{}".into());
    eprintln!("{line}");
    Ok(Value::Nil)
}

fn b_fail(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("fail", args, 1, 2, node)?;
    let msg = match args.get(0) {
        Some(v) if v.as_str_ref().is_some() => v.as_str_ref().unwrap().to_string(),
        Some(v) => v.display(),
        None => "failure".into(),
    };
    let code: &'static str = match args.get(1).and_then(|v| v.as_str_ref()) {
        Some("io") => "E_IO", Some("type") => "E_TYPE", Some("user") | None => "E_USER",
        Some("args") => "E_ARGS", Some("db") => "E_DB", Some("http") => "E_HTTP",
        Some(_) => "E_USER",
    };
    Err(err(code, msg, node))
}

fn b_exit(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("exit", args, 1, 1, node)?;
    let code = iarg("exit", args, 0, node)? as i32;
    std::process::exit(code);
}

// ---------------- Numeric / math helpers ----------------

fn math_f64(name: &str, args: &[Value], i: usize, node: &str) -> Result<f64, AilError> {
    match args.get(i) {
        Some(v) if v.as_num().is_some() => Ok(v.as_num().unwrap()),
        Some(v) if v.as_int().is_some() => Ok(v.as_int().unwrap() as f64),
        Some(v) => Err(err("E_TYPE", format!("{name}: number expected, got {}", v.type_name()), node)),
        None => Err(err("E_ARGS", format!("{name}: missing argument"), node)),
    }
}

fn b_math_abs(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("abs", args, 1, 1, node)?;
    if let Some(i) = args[0].as_int() {
        return i.checked_abs().map(Value::Int).ok_or_else(|| err("E_MATH", "abs: integer overflow", node));
    }
    let x = math_f64("abs", args, 0, node)?;
    Ok(Value::Num(x.abs()))
}
fn b_math_sqrt(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("sqrt", args, 1, 1, node)?;
    let x = math_f64("sqrt", args, 0, node)?;
    if x < 0.0 { return Err(err("E_MATH", "sqrt: domain error (negative input)", node)); }
    Ok(Value::Num(x.sqrt()))
}
fn b_math_pow(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("pow", args, 2, 2, node)?;
    let a = math_f64("pow", args, 0, node)?;
    let b = math_f64("pow", args, 1, node)?;
    let r = a.powf(b);
    if r.is_nan() && !a.is_nan() && !b.is_nan() { return Err(err("E_MATH", "pow: domain error", node)); }
    Ok(Value::Num(r))
}
fn b_math_floor(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("floor", args, 1, 1, node)?;
    let x = math_f64("floor", args, 0, node)?;
    if !x.is_finite() || x < i64::MIN as f64 || x > i64::MAX as f64 { return Err(err("E_MATH", "floor: result out of integer range", node)); }
    Ok(Value::Int(x.floor() as i64))
}
fn b_math_ceil(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("ceil", args, 1, 1, node)?;
    let x = math_f64("ceil", args, 0, node)?;
    if !x.is_finite() || x < i64::MIN as f64 || x > i64::MAX as f64 { return Err(err("E_MATH", "ceil: result out of integer range", node)); }
    Ok(Value::Int(x.ceil() as i64))
}
fn b_math_round(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("round", args, 1, 2, node)?;
    let x = math_f64("round", args, 0, node)?;
    if args.len() == 1 {
        if !x.is_finite() || x < i64::MIN as f64 || x > i64::MAX as f64 { return Err(err("E_MATH", "round: result out of integer range", node)); }
        return Ok(Value::Int(x.round() as i64));
    }
    let digits = iarg("round", args, 1, node)?;
    if !(-15..=15).contains(&digits) { return Err(err("E_ARGS", "round: digits must be -15..15", node)); }
    let scale = 10f64.powi(digits as i32);
    let y = (x * scale).round() / scale;
    Ok(Value::Num(y))
}
fn b_math_ln(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("ln", args, 1, 1, node)?;
    let x = math_f64("ln", args, 0, node)?;
    if x <= 0.0 { return Err(err("E_MATH", "ln: domain error (input must be > 0)", node)); }
    Ok(Value::Num(x.ln()))
}
fn b_math_log_base(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("log_base", args, 2, 2, node)?;
    let x = math_f64("log_base", args, 0, node)?;
    let base = math_f64("log_base", args, 1, node)?;
    if x <= 0.0 { return Err(err("E_MATH", "log_base: input must be > 0", node)); }
    if base <= 0.0 || base == 1.0 { return Err(err("E_MATH", "log_base: base must be > 0 and != 1", node)); }
    Ok(Value::Num(x.log(base)))
}
fn b_math_log2(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("log2", args, 1, 1, node)?;
    let x = math_f64("log2", args, 0, node)?;
    if x <= 0.0 { return Err(err("E_MATH", "log2: domain error (input must be > 0)", node)); }
    Ok(Value::Num(x.log2()))
}
fn b_math_log10(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("log10", args, 1, 1, node)?;
    let x = math_f64("log10", args, 0, node)?;
    if x <= 0.0 { return Err(err("E_MATH", "log10: domain error (input must be > 0)", node)); }
    Ok(Value::Num(x.log10()))
}
fn b_math_exp(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("exp", args, 1, 1, node)?;
    Ok(Value::Num(math_f64("exp", args, 0, node)?.exp()))
}
fn b_math_sin(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("sin", args, 1, 1, node)?;
    Ok(Value::Num(math_f64("sin", args, 0, node)?.sin()))
}
fn b_math_cos(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("cos", args, 1, 1, node)?;
    Ok(Value::Num(math_f64("cos", args, 0, node)?.cos()))
}
fn b_math_tan(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("tan", args, 1, 1, node)?;
    Ok(Value::Num(math_f64("tan", args, 0, node)?.tan()))
}
fn b_math_asin(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("asin", args, 1, 1, node)?;
    let x = math_f64("asin", args, 0, node)?;
    if !(-1.0..=1.0).contains(&x) { return Err(err("E_MATH", "asin: domain error (input must be -1..1)", node)); }
    Ok(Value::Num(x.asin()))
}
fn b_math_acos(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("acos", args, 1, 1, node)?;
    let x = math_f64("acos", args, 0, node)?;
    if !(-1.0..=1.0).contains(&x) { return Err(err("E_MATH", "acos: domain error (input must be -1..1)", node)); }
    Ok(Value::Num(x.acos()))
}
fn b_math_atan(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("atan", args, 1, 1, node)?;
    Ok(Value::Num(math_f64("atan", args, 0, node)?.atan()))
}
fn b_math_atan2(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("atan2", args, 2, 2, node)?;
    let y = math_f64("atan2", args, 0, node)?;
    let x = math_f64("atan2", args, 1, node)?;
    Ok(Value::Num(y.atan2(x)))
}
fn b_math_hypot(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("hypot", args, 2, 2, node)?;
    let a = math_f64("hypot", args, 0, node)?;
    let b = math_f64("hypot", args, 1, node)?;
    Ok(Value::Num(a.hypot(b)))
}
fn b_is_nan(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("is_nan", args, 1, 1, node)?;
    Ok(Value::Bool(args[0].as_num().map(|x| x.is_nan()).unwrap_or(false)))
}
fn b_is_inf(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("is_inf", args, 1, 1, node)?;
    Ok(Value::Bool(args[0].as_num().map(|x| x.is_infinite()).unwrap_or(false)))
}
fn b_random_float(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("random_float", args, 0, 0, node)?;
    let b = random_bytes_raw(8).map_err(|e| err("E_CRYPTO", e, node))?;
    let x = u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) >> 11;
    Ok(Value::Num((x as f64) / ((1u64 << 53) as f64)))
}
fn b_math_pi(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("pi", args, 0, 0, node)?;
    Ok(Value::Num(std::f64::consts::PI))
}
fn b_math_e(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("e", args, 0, 0, node)?;
    Ok(Value::Num(std::f64::consts::E))
}

fn b_basename(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("basename", args, 1, 1, node)?;
    let p = sarg("basename", args, 0, node)?;
    let trimmed = p.trim_end_matches('/');
    if trimmed.is_empty() { return Ok(Value::str("")); }
    let base = trimmed.rsplit('/').next().unwrap_or("");
    Ok(Value::str(base))
}
fn b_extension(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("extension", args, 1, 1, node)?;
    let p = sarg("extension", args, 0, node)?;
    let base = p.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    match std::path::Path::new(base).extension().and_then(|e| e.to_str()) {
        Some(e) => Ok(Value::str(format!(".{e}"))),
        None => Ok(Value::str("")),
    }
}

// ---------------- base64 / hex / hashes ----------------

const B64_ALPHA: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn b64_encode_bytes(data: &[u8]) -> String {
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64_ALPHA[((n >> 18) & 63) as usize] as char);
        out.push(B64_ALPHA[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 { out.push(B64_ALPHA[((n >> 6) & 63) as usize] as char); } else { out.push('='); }
        if chunk.len() > 2 { out.push(B64_ALPHA[(n & 63) as usize] as char); } else { out.push('='); }
    }
    out
}

fn b64_decode_bytes(s: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut buf: u32 = 0;
    let mut bits = 0u32;
    for (idx, ch) in s.chars().enumerate() {
        if ch.is_whitespace() { continue; }
        if ch == '=' { break; }
        let v = match ch {
            'A'..='Z' => ch as u32 - 'A' as u32,
            'a'..='z' => ch as u32 - 'a' as u32 + 26,
            '0'..='9' => ch as u32 - '0' as u32 + 52,
            '+' | '-' => 62,
            '/' | '_' => 63,
            _ => return Err(format!("invalid base64 character {ch:?} at {idx}")),
        };
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Ok(out)
}

fn b_b64_encode(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("b64_encode", args, 1, 1, node)?;
    Ok(Value::str(b64_encode_bytes(bytes_arg("b64_encode", args, 0, node)?)))
}

fn b_b64_decode(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("b64_decode", args, 1, 1, node)?;
    let s = sarg("b64_decode", args, 0, node)?;
    let bytes = b64_decode_bytes(s).map_err(|e| err("E_ENCODING", format!("b64_decode: {e}"), node))?;
    let text = String::from_utf8(bytes).map_err(|_| err("E_ENCODING", "b64_decode: decoded bytes are not valid UTF-8", node))?;
    Ok(Value::str(text))
}

fn hex_of(bytes: &[u8]) -> String {
    const H: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes { s.push(H[(b >> 4) as usize] as char); s.push(H[(b & 15) as usize] as char); }
    s
}

fn b_hex_encode(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("hex_encode", args, 1, 1, node)?;
    Ok(Value::str(hex_of(bytes_arg("hex_encode", args, 0, node)?)))
}

fn b_b64_decode_bytes(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("b64_decode_bytes", args, 1, 1, node)?;
    let s = sarg("b64_decode_bytes", args, 0, node)?;
    b64_decode_bytes(s).map(Value::bytes).map_err(|e| err("E_ENCODING", format!("b64_decode_bytes: {e}"), node))
}

fn b_hex_decode_bytes(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("hex_decode_bytes", args, 1, 1, node)?;
    let s = sarg("hex_decode_bytes", args, 0, node)?;
    let b = s.as_bytes();
    if b.len() % 2 != 0 { return Err(err("E_ENCODING", "hex_decode_bytes: odd number of hex digits", node)); }
    let hv = |c: u8| -> Option<u8> { match c { b'0'..=b'9' => Some(c - b'0'), b'a'..=b'f' => Some(c - b'a' + 10), b'A'..=b'F' => Some(c - b'A' + 10), _ => None } };
    let mut out = Vec::with_capacity(b.len() / 2);
    for i in (0..b.len()).step_by(2) {
        let hi = hv(b[i]).ok_or_else(|| err("E_ENCODING", "hex_decode_bytes: invalid hex digit", node))?;
        let lo = hv(b[i + 1]).ok_or_else(|| err("E_ENCODING", "hex_decode_bytes: invalid hex digit", node))?;
        out.push((hi << 4) | lo);
    }
    Ok(Value::bytes(out))
}

fn b_hex_decode(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("hex_decode", args, 1, 1, node)?;
    let s = sarg("hex_decode", args, 0, node)?;
    let b = s.as_bytes();
    if b.len() % 2 != 0 { return Err(err("E_ENCODING", "hex_decode: odd number of hex digits", node)); }
    let mut out = Vec::with_capacity(b.len() / 2);
    let hv = |c: u8| -> Option<u8> { match c { b'0'..=b'9' => Some(c - b'0'), b'a'..=b'f' => Some(c - b'a' + 10), b'A'..=b'F' => Some(c - b'A' + 10), _ => None } };
    for i in (0..b.len()).step_by(2) {
        let hi = hv(b[i]).ok_or_else(|| err("E_ENCODING", "hex_decode: invalid hex digit", node))?;
        let lo = hv(b[i + 1]).ok_or_else(|| err("E_ENCODING", "hex_decode: invalid hex digit", node))?;
        out.push((hi << 4) | lo);
    }
    let text = String::from_utf8(out).map_err(|_| err("E_ENCODING", "hex_decode: bytes are not valid UTF-8", node))?;
    Ok(Value::str(text))
}

fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98,0x71374491,0xb5c0fbcf,0xe9b5dba5,0x3956c25b,0x59f111f1,0x923f82a4,0xab1c5ed5,
        0xd807aa98,0x12835b01,0x243185be,0x550c7dc3,0x72be5d74,0x80deb1fe,0x9bdc06a7,0xc19bf174,
        0xe49b69c1,0xefbe4786,0x0fc19dc6,0x240ca1cc,0x2de92c6f,0x4a7484aa,0x5cb0a9dc,0x76f988da,
        0x983e5152,0xa831c66d,0xb00327c8,0xbf597fc7,0xc6e00bf3,0xd5a79147,0x06ca6351,0x14292967,
        0x27b70a85,0x2e1b2138,0x4d2c6dfc,0x53380d13,0x650a7354,0x766a0abb,0x81c2c92e,0x92722c85,
        0xa2bfe8a1,0xa81a664b,0xc24b8b70,0xc76c51a3,0xd192e819,0xd6990624,0xf40e3585,0x106aa070,
        0x19a4c116,0x1e376c08,0x2748774c,0x34b0bcb5,0x391c0cb3,0x4ed8aa4a,0x5b9cca4f,0x682e6ff3,
        0x748f82ee,0x78a5636f,0x84c87814,0x8cc70208,0x90befffa,0xa4506ceb,0xbef9a3f7,0xc67178f2,
    ];
    let mut h: [u32; 8] = [0x6a09e667,0xbb67ae85,0x3c6ef372,0xa54ff53a,0x510e527f,0x9b05688c,0x1f83d9ab,0x5be0cd19];
    let mut msg = data.to_vec();
    let bitlen = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 { msg.push(0); }
    msg.extend_from_slice(&bitlen.to_be_bytes());
    for chunk in msg.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[i*4], chunk[i*4+1], chunk[i*4+2], chunk[i*4+3]]);
        }
        for i in 16..64 {
            let s0 = w[i-15].rotate_right(7) ^ w[i-15].rotate_right(18) ^ (w[i-15] >> 3);
            let s1 = w[i-2].rotate_right(17) ^ w[i-2].rotate_right(19) ^ (w[i-2] >> 10);
            w[i] = w[i-16].wrapping_add(s0).wrapping_add(w[i-7]).wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) = (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g; g = f; f = e; e = d.wrapping_add(t1);
            d = c; c = b; b = a; a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a); h[1] = h[1].wrapping_add(b); h[2] = h[2].wrapping_add(c); h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e); h[5] = h[5].wrapping_add(f); h[6] = h[6].wrapping_add(g); h[7] = h[7].wrapping_add(hh);
    }
    let mut out = [0u8; 32];
    for i in 0..8 { out[i*4..i*4+4].copy_from_slice(&h[i].to_be_bytes()); }
    out
}

// ---------------- MD5 / SHA-1 / HMAC-SHA512 ----------------

fn md5_bytes(data: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [7,12,17,22,7,12,17,22,7,12,17,22,7,12,17,22,5,9,14,20,5,9,14,20,5,9,14,20,5,9,14,20,4,11,16,23,4,11,16,23,4,11,16,23,4,11,16,23,6,10,15,21,6,10,15,21,6,10,15,21,6,10,15,21];
    const K: [u32; 64] = [0xd76aa478,0xe8c7b756,0x242070db,0xc1bdceee,0xf57c0faf,0x4787c62a,0xa8304613,0xfd469501,0x698098d8,0x8b44f7af,0xffff5bb1,0x895cd7be,0x6b901122,0xfd987193,0xa679438e,0x49b40821,0xf61e2562,0xc040b340,0x265e5a51,0xe9b6c7aa,0xd62f105d,0x02441453,0xd8a1e681,0xe7d3fbc8,0x21e1cde6,0xc33707d6,0xf4d50d87,0x455a14ed,0xa9e3e905,0xfcefa3f8,0x676f02d9,0x8d2a4c8a,0xfffa3942,0x8771f681,0x6d9d6122,0xfde5380c,0xa4beea44,0x4bdecfa9,0xf6bb4b60,0xbebfbc70,0x289b7ec6,0xeaa127fa,0xd4ef3085,0x04881d05,0xd9d4d039,0xe6db99e5,0x1fa27cf8,0xc4ac5665,0xf4292244,0x432aff97,0xab9423a7,0xfc93a039,0x655b59c3,0x8f0ccc92,0xffeff47d,0x85845dd1,0x6fa87e4f,0xfe2ce6e0,0xa3014314,0x4e0811a1,0xf7537e82,0xbd3af235,0x2ad7d2bb,0xeb86d391];
    let mut msg = data.to_vec();
    let bitlen = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 { msg.push(0); }
    msg.extend_from_slice(&bitlen.to_le_bytes());
    let (mut a0, mut b0, mut c0, mut d0) = (0x67452301u32, 0xefcdab89u32, 0x98badcfeu32, 0x10325476u32);
    for chunk in msg.chunks(64) {
        let mut m = [0u32; 16];
        for i in 0..16 { m[i] = u32::from_le_bytes([chunk[i*4], chunk[i*4+1], chunk[i*4+2], chunk[i*4+3]]); }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | ((!b) & d), i),
                16..=31 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | (!d)), (7 * i) % 16),
            };
            let tmp = d;
            d = c; c = b;
            let x = a.wrapping_add(f).wrapping_add(K[i]).wrapping_add(m[g]);
            b = b.wrapping_add(x.rotate_left(S[i]));
            a = tmp;
        }
        a0 = a0.wrapping_add(a); b0 = b0.wrapping_add(b); c0 = c0.wrapping_add(c); d0 = d0.wrapping_add(d);
    }
    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&a0.to_le_bytes()); out[4..8].copy_from_slice(&b0.to_le_bytes());
    out[8..12].copy_from_slice(&c0.to_le_bytes()); out[12..16].copy_from_slice(&d0.to_le_bytes());
    out
}

fn sha1_bytes(data: &[u8]) -> [u8; 20] {
    let mut msg = data.to_vec();
    let bitlen = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 { msg.push(0); }
    msg.extend_from_slice(&bitlen.to_be_bytes());
    let mut h: [u32; 5] = [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0];
    for chunk in msg.chunks(64) {
        let mut w = [0u32; 80];
        for i in 0..16 { w[i] = u32::from_be_bytes([chunk[i*4], chunk[i*4+1], chunk[i*4+2], chunk[i*4+3]]); }
        for i in 16..80 { w[i] = (w[i-3] ^ w[i-8] ^ w[i-14] ^ w[i-16]).rotate_left(1); }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for i in 0..80 {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5a827999u32),
                20..=39 => (b ^ c ^ d, 0x6ed9eba1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1bbcdcu32),
                _ => (b ^ c ^ d, 0xca62c1d6u32),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(w[i]);
            e = d; d = c; c = b.rotate_left(30); b = a; a = t;
        }
        h[0] = h[0].wrapping_add(a); h[1] = h[1].wrapping_add(b); h[2] = h[2].wrapping_add(c); h[3] = h[3].wrapping_add(d); h[4] = h[4].wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for i in 0..5 { out[i*4..i*4+4].copy_from_slice(&h[i].to_be_bytes()); }
    out
}

fn b_md5(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("md5", args, 1, 1, node)?;
    Ok(Value::str(hex_of(&md5_bytes(bytes_arg("md5", args, 0, node)?))))
}
fn b_sha1(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("sha1", args, 1, 1, node)?;
    Ok(Value::str(hex_of(&sha1_bytes(bytes_arg("sha1", args, 0, node)?))))
}
fn b_hmac_sha512(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("hmac_sha512", args, 2, 2, node)?;
    let key = bytes_arg("hmac_sha512", args, 0, node)?;
    let msg = bytes_arg("hmac_sha512", args, 1, node)?;
    Ok(Value::str(hex_of(&hmac_sha512_raw(key, msg))))
}

fn b_sha256(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("sha256", args, 1, 1, node)?;
    Ok(Value::str(hex_of(&sha256_bytes(bytes_arg("sha256", args, 0, node)?))))
}

fn b_hmac_sha256(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("hmac_sha256", args, 2, 2, node)?;
    let key = bytes_arg("hmac_sha256", args, 0, node)?;
    let msg = bytes_arg("hmac_sha256", args, 1, node)?;
    Ok(Value::str(hex_of(&hmac_sha256_raw(key, msg))))
}

fn key_block_from(h: &[u8; 32], k: &mut [u8; 64]) { k[..32].copy_from_slice(h); }

const AES_SBOX: [u8; 256] = [
    0x63, 0x7c, 0x77, 0x7b, 0xf2, 0x6b, 0x6f, 0xc5, 0x30, 0x01, 0x67, 0x2b, 0xfe, 0xd7, 0xab, 0x76,
    0xca, 0x82, 0xc9, 0x7d, 0xfa, 0x59, 0x47, 0xf0, 0xad, 0xd4, 0xa2, 0xaf, 0x9c, 0xa4, 0x72, 0xc0,
    0xb7, 0xfd, 0x93, 0x26, 0x36, 0x3f, 0xf7, 0xcc, 0x34, 0xa5, 0xe5, 0xf1, 0x71, 0xd8, 0x31, 0x15,
    0x04, 0xc7, 0x23, 0xc3, 0x18, 0x96, 0x05, 0x9a, 0x07, 0x12, 0x80, 0xe2, 0xeb, 0x27, 0xb2, 0x75,
    0x09, 0x83, 0x2c, 0x1a, 0x1b, 0x6e, 0x5a, 0xa0, 0x52, 0x3b, 0xd6, 0xb3, 0x29, 0xe3, 0x2f, 0x84,
    0x53, 0xd1, 0x00, 0xed, 0x20, 0xfc, 0xb1, 0x5b, 0x6a, 0xcb, 0xbe, 0x39, 0x4a, 0x4c, 0x58, 0xcf,
    0xd0, 0xef, 0xaa, 0xfb, 0x43, 0x4d, 0x33, 0x85, 0x45, 0xf9, 0x02, 0x7f, 0x50, 0x3c, 0x9f, 0xa8,
    0x51, 0xa3, 0x40, 0x8f, 0x92, 0x9d, 0x38, 0xf5, 0xbc, 0xb6, 0xda, 0x21, 0x10, 0xff, 0xf3, 0xd2,
    0xcd, 0x0c, 0x13, 0xec, 0x5f, 0x97, 0x44, 0x17, 0xc4, 0xa7, 0x7e, 0x3d, 0x64, 0x5d, 0x19, 0x73,
    0x60, 0x81, 0x4f, 0xdc, 0x22, 0x2a, 0x90, 0x88, 0x46, 0xee, 0xb8, 0x14, 0xde, 0x5e, 0x0b, 0xdb,
    0xe0, 0x32, 0x3a, 0x0a, 0x49, 0x06, 0x24, 0x5c, 0xc2, 0xd3, 0xac, 0x62, 0x91, 0x95, 0xe4, 0x79,
    0xe7, 0xc8, 0x37, 0x6d, 0x8d, 0xd5, 0x4e, 0xa9, 0x6c, 0x56, 0xf4, 0xea, 0x65, 0x7a, 0xae, 0x08,
    0xba, 0x78, 0x25, 0x2e, 0x1c, 0xa6, 0xb4, 0xc6, 0xe8, 0xdd, 0x74, 0x1f, 0x4b, 0xbd, 0x8b, 0x8a,
    0x70, 0x3e, 0xb5, 0x66, 0x48, 0x03, 0xf6, 0x0e, 0x61, 0x35, 0x57, 0xb9, 0x86, 0xc1, 0x1d, 0x9e,
    0xe1, 0xf8, 0x98, 0x11, 0x69, 0xd9, 0x8e, 0x94, 0x9b, 0x1e, 0x87, 0xe9, 0xce, 0x55, 0x28, 0xdf,
    0x8c, 0xa1, 0x89, 0x0d, 0xbf, 0xe6, 0x42, 0x68, 0x41, 0x99, 0x2d, 0x0f, 0xb0, 0x54, 0xbb, 0x16,
];
const AES_INV_SBOX: [u8; 256] = [
    0x52, 0x09, 0x6a, 0xd5, 0x30, 0x36, 0xa5, 0x38, 0xbf, 0x40, 0xa3, 0x9e, 0x81, 0xf3, 0xd7, 0xfb,
    0x7c, 0xe3, 0x39, 0x82, 0x9b, 0x2f, 0xff, 0x87, 0x34, 0x8e, 0x43, 0x44, 0xc4, 0xde, 0xe9, 0xcb,
    0x54, 0x7b, 0x94, 0x32, 0xa6, 0xc2, 0x23, 0x3d, 0xee, 0x4c, 0x95, 0x0b, 0x42, 0xfa, 0xc3, 0x4e,
    0x08, 0x2e, 0xa1, 0x66, 0x28, 0xd9, 0x24, 0xb2, 0x76, 0x5b, 0xa2, 0x49, 0x6d, 0x8b, 0xd1, 0x25,
    0x72, 0xf8, 0xf6, 0x64, 0x86, 0x68, 0x98, 0x16, 0xd4, 0xa4, 0x5c, 0xcc, 0x5d, 0x65, 0xb6, 0x92,
    0x6c, 0x70, 0x48, 0x50, 0xfd, 0xed, 0xb9, 0xda, 0x5e, 0x15, 0x46, 0x57, 0xa7, 0x8d, 0x9d, 0x84,
    0x90, 0xd8, 0xab, 0x00, 0x8c, 0xbc, 0xd3, 0x0a, 0xf7, 0xe4, 0x58, 0x05, 0xb8, 0xb3, 0x45, 0x06,
    0xd0, 0x2c, 0x1e, 0x8f, 0xca, 0x3f, 0x0f, 0x02, 0xc1, 0xaf, 0xbd, 0x03, 0x01, 0x13, 0x8a, 0x6b,
    0x3a, 0x91, 0x11, 0x41, 0x4f, 0x67, 0xdc, 0xea, 0x97, 0xf2, 0xcf, 0xce, 0xf0, 0xb4, 0xe6, 0x73,
    0x96, 0xac, 0x74, 0x22, 0xe7, 0xad, 0x35, 0x85, 0xe2, 0xf9, 0x37, 0xe8, 0x1c, 0x75, 0xdf, 0x6e,
    0x47, 0xf1, 0x1a, 0x71, 0x1d, 0x29, 0xc5, 0x89, 0x6f, 0xb7, 0x62, 0x0e, 0xaa, 0x18, 0xbe, 0x1b,
    0xfc, 0x56, 0x3e, 0x4b, 0xc6, 0xd2, 0x79, 0x20, 0x9a, 0xdb, 0xc0, 0xfe, 0x78, 0xcd, 0x5a, 0xf4,
    0x1f, 0xdd, 0xa8, 0x33, 0x88, 0x07, 0xc7, 0x31, 0xb1, 0x12, 0x10, 0x59, 0x27, 0x80, 0xec, 0x5f,
    0x60, 0x51, 0x7f, 0xa9, 0x19, 0xb5, 0x4a, 0x0d, 0x2d, 0xe5, 0x7a, 0x9f, 0x93, 0xc9, 0x9c, 0xef,
    0xa0, 0xe0, 0x3b, 0x4d, 0xae, 0x2a, 0xf5, 0xb0, 0xc8, 0xeb, 0xbb, 0x3c, 0x83, 0x53, 0x99, 0x61,
    0x17, 0x2b, 0x04, 0x7e, 0xba, 0x77, 0xd6, 0x26, 0xe1, 0x69, 0x14, 0x63, 0x55, 0x21, 0x0c, 0x7d,
];

const SHA512_K: [u64; 80] = [
    0x428a2f98d728ae22, 0x7137449123ef65cd, 0xb5c0fbcfec4d3b2f, 0xe9b5dba58189dbbc,
    0x3956c25bf348b538, 0x59f111f1b605d019, 0x923f82a4af194f9b, 0xab1c5ed5da6d8118,
    0xd807aa98a3030242, 0x12835b0145706fbe, 0x243185be4ee4b28c, 0x550c7dc3d5ffb4e2,
    0x72be5d74f27b896f, 0x80deb1fe3b1696b1, 0x9bdc06a725c71235, 0xc19bf174cf692694,
    0xe49b69c19ef14ad2, 0xefbe4786384f25e3, 0x0fc19dc68b8cd5b5, 0x240ca1cc77ac9c65,
    0x2de92c6f592b0275, 0x4a7484aa6ea6e483, 0x5cb0a9dcbd41fbd4, 0x76f988da831153b5,
    0x983e5152ee66dfab, 0xa831c66d2db43210, 0xb00327c898fb213f, 0xbf597fc7beef0ee4,
    0xc6e00bf33da88fc2, 0xd5a79147930aa725, 0x06ca6351e003826f, 0x142929670a0e6e70,
    0x27b70a8546d22ffc, 0x2e1b21385c26c926, 0x4d2c6dfc5ac42aed, 0x53380d139d95b3df,
    0x650a73548baf63de, 0x766a0abb3c77b2a8, 0x81c2c92e47edaee6, 0x92722c851482353b,
    0xa2bfe8a14cf10364, 0xa81a664bbc423001, 0xc24b8b70d0f89791, 0xc76c51a30654be30,
    0xd192e819d6ef5218, 0xd69906245565a910, 0xf40e35855771202a, 0x106aa07032bbd1b8,
    0x19a4c116b8d2d0c8, 0x1e376c085141ab53, 0x2748774cdf8eeb99, 0x34b0bcb5e19b48a8,
    0x391c0cb3c5c95a63, 0x4ed8aa4ae3418acb, 0x5b9cca4f7763e373, 0x682e6ff3d6b2b8a3,
    0x748f82ee5defb2fc, 0x78a5636f43172f60, 0x84c87814a1f0ab72, 0x8cc702081a6439ec,
    0x90befffa23631e28, 0xa4506cebde82bde9, 0xbef9a3f7b2c67915, 0xc67178f2e372532b,
    0xca273eceea26619c, 0xd186b8c721c0c207, 0xeada7dd6cde0eb1e, 0xf57d4f7fee6ed178,
    0x06f067aa72176fba, 0x0a637dc5a2c898a6, 0x113f9804bef90dae, 0x1b710b35131c471b,
    0x28db77f523047d84, 0x32caab7b40c72493, 0x3c9ebe0a15c9bebc, 0x431d67c49c100d4c,
    0x4cc5d4becb3e42b6, 0x597f299cfc657e2a, 0x5fcb6fab3ad6faec, 0x6c44198c4a475817,
];

fn sha512_bytes(data: &[u8]) -> [u8; 64] {
    let mut h: [u64; 8] = [
        0x6a09e667f3bcc908, 0xbb67ae8584caa73b, 0x3c6ef372fe94f82b, 0xa54ff53a5f1d36f1,
        0x510e527fade682d1, 0x9b05688c2b3e6c1f, 0x1f83d9abfb41bd6b, 0x5be0cd19137e2179,
    ];
    let mut msg = data.to_vec();
    let bitlen = (data.len() as u128).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 128 != 112 { msg.push(0); }
    msg.extend_from_slice(&bitlen.to_be_bytes());
    for chunk in msg.chunks(128) {
        let mut w = [0u64; 80];
        for i in 0..16 {
            w[i] = u64::from_be_bytes([chunk[i*8], chunk[i*8+1], chunk[i*8+2], chunk[i*8+3], chunk[i*8+4], chunk[i*8+5], chunk[i*8+6], chunk[i*8+7]]);
        }
        for i in 16..80 {
            let s0 = w[i-15].rotate_right(1) ^ w[i-15].rotate_right(8) ^ (w[i-15] >> 7);
            let s1 = w[i-2].rotate_right(19) ^ w[i-2].rotate_right(61) ^ (w[i-2] >> 6);
            w[i] = w[i-16].wrapping_add(s0).wrapping_add(w[i-7]).wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) = (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..80 {
            let s1 = e.rotate_right(14) ^ e.rotate_right(18) ^ e.rotate_right(41);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(SHA512_K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(28) ^ a.rotate_right(34) ^ a.rotate_right(39);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g; g = f; f = e; e = d.wrapping_add(t1);
            d = c; c = b; b = a; a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a); h[1] = h[1].wrapping_add(b); h[2] = h[2].wrapping_add(c); h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e); h[5] = h[5].wrapping_add(f); h[6] = h[6].wrapping_add(g); h[7] = h[7].wrapping_add(hh);
    }
    let mut out = [0u8; 64];
    for i in 0..8 { out[i*8..i*8+8].copy_from_slice(&h[i].to_be_bytes()); }
    out
}

fn b_sha512(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("sha512", args, 1, 1, node)?;
    Ok(Value::str(hex_of(&sha512_bytes(bytes_arg("sha512", args, 0, node)?))))
}

fn random_bytes_raw(n: usize) -> Result<Vec<u8>, String> {
    if n == 0 { return Ok(Vec::new()); }
    if n > 1024 * 1024 { return Err("random_bytes: max 1 MiB per call".into()); }
    #[cfg(unix)]
    {
        use std::io::Read;
        let mut f = std::fs::File::open("/dev/urandom").map_err(|e| format!("open /dev/urandom: {e}"))?;
        let mut out = vec![0u8; n];
        f.read_exact(&mut out).map_err(|e| format!("read /dev/urandom: {e}"))?;
        return Ok(out);
    }
    #[cfg(windows)]
    {
        if let Some(h) = dyn_open_names(&[b"bcrypt.dll\0"]) {
            if let Some(p) = dyn_sym(h, "BCryptGenRandom") {
                unsafe {
                    let f: unsafe extern "system" fn(*mut std::ffi::c_void, *mut u8, u32, u32) -> i32 = std::mem::transmute(p);
                    let mut out = vec![0u8; n];
                    let rc = f(std::ptr::null_mut(), out.as_mut_ptr(), n as u32, 0x2);
                    if rc == 0 { return Ok(out); }
                }
            }
        }
        return Err("random_bytes: BCryptGenRandom unavailable".into());
    }
    #[cfg(not(any(unix, windows)))]
    { let _ = n; Err("random_bytes: unsupported platform".into()) }
}

fn b_random_bytes(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("random_bytes", args, 1, 1, node)?;
    let n = iarg("random_bytes", args, 0, node)?;
    if n < 0 { return Err(err("E_ARGS", "random_bytes: length must be >= 0", node)); }
    random_bytes_raw(n as usize).map(Value::bytes).map_err(|e| err("E_CRYPTO", e, node))
}

fn b_uuid(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("uuid", args, 0, 0, node)?;
    let mut b = random_bytes_raw(16).map_err(|e| err("E_CRYPTO", e, node))?;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h = hex_of(&b);
    Ok(Value::str(format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])))
}

fn b_random_int(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("random_int", args, 2, 2, node)?;
    let lo = iarg("random_int", args, 0, node)?;
    let hi = iarg("random_int", args, 1, node)?;
    if lo > hi { return Err(err("E_ARGS", "random_int: low must be <= high", node)); }
    let span = (hi as i128 - lo as i128 + 1) as u128;
    let zone = (1u128 << 64) - ((1u128 << 64) % span);
    loop {
        let rb = random_bytes_raw(8).map_err(|e| err("E_CRYPTO", e, node))?;
        let x = u64::from_le_bytes([rb[0], rb[1], rb[2], rb[3], rb[4], rb[5], rb[6], rb[7]]) as u128;
        if x < zone {
            let v = lo as i128 + (x % span) as i128;
            return Ok(Value::Int(v as i64));
        }
    }
}

fn hmac_sha256_raw(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 { k[..32].copy_from_slice(&sha256_bytes(key)); } else { k[..key.len()].copy_from_slice(key); }
    let mut inner = Vec::with_capacity(64 + msg.len());
    for b in k { inner.push(b ^ 0x36); }
    inner.extend_from_slice(msg);
    let ih = sha256_bytes(&inner);
    let mut outer = Vec::with_capacity(96);
    for b in k { outer.push(b ^ 0x5c); }
    outer.extend_from_slice(&ih);
    sha256_bytes(&outer)
}

fn hmac_sha1_raw(key: &[u8], msg: &[u8]) -> [u8; 20] {
    let mut k = [0u8; 64];
    if key.len() > 64 { k[..20].copy_from_slice(&sha1_bytes(key)); } else { k[..key.len()].copy_from_slice(key); }
    let mut inner = Vec::with_capacity(64 + msg.len());
    for b in k { inner.push(b ^ 0x36); }
    inner.extend_from_slice(msg);
    let ih = sha1_bytes(&inner);
    let mut outer = Vec::with_capacity(84);
    for b in k { outer.push(b ^ 0x5c); }
    outer.extend_from_slice(&ih);
    sha1_bytes(&outer)
}

fn hmac_sha512_raw(key: &[u8], msg: &[u8]) -> [u8; 64] {
    let mut k = [0u8; 128];
    if key.len() > 128 { k[..64].copy_from_slice(&sha512_bytes(key)); } else { k[..key.len()].copy_from_slice(key); }
    let mut inner = Vec::with_capacity(128 + msg.len());
    for b in k { inner.push(b ^ 0x36); }
    inner.extend_from_slice(msg);
    let ih = sha512_bytes(&inner);
    let mut outer = Vec::with_capacity(192);
    for b in k { outer.push(b ^ 0x5c); }
    outer.extend_from_slice(&ih);
    sha512_bytes(&outer)
}

fn hmac_algo_raw(algo: &str, key: &[u8], msg: &[u8]) -> Result<Vec<u8>, String> {
    match algo {
        "sha256" => Ok(hmac_sha256_raw(key, msg).to_vec()),
        "sha512" => Ok(hmac_sha512_raw(key, msg).to_vec()),
        "sha1" => Ok(hmac_sha1_raw(key, msg).to_vec()),
        other => Err(format!("unsupported pbkdf2_hmac hash {other:?} (use sha256, sha512, or sha1)")),
    }
}

fn b_pbkdf2_hmac(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("pbkdf2_hmac", args, 4, 5, node)?;
    let algo = sarg("pbkdf2_hmac", args, 0, node)?.to_ascii_lowercase();
    let pass = bytes_arg("pbkdf2_hmac", args, 1, node)?;
    let salt = bytes_arg("pbkdf2_hmac", args, 2, node)?;
    let iters = iarg("pbkdf2_hmac", args, 3, node)?;
    if !(1..=10_000_000).contains(&iters) { return Err(err("E_ARGS", "pbkdf2_hmac: iterations must be 1..10000000", node)); }
    let hlen: usize = match algo.as_str() { "sha256" => 32, "sha512" => 64, "sha1" => 20, _ => return Err(err("E_ARGS", "pbkdf2_hmac: algo must be sha256, sha512, or sha1", node)) };
    let dklen_i = if args.len() == 5 { iarg("pbkdf2_hmac", args, 4, node)? } else { hlen as i64 };
    if dklen_i <= 0 || dklen_i > 1024 * 1024 { return Err(err("E_ARGS", "pbkdf2_hmac: dklen must be 1..1048576", node)); }
    let dklen = dklen_i as usize;
    let blocks = (dklen + hlen - 1) / hlen;
    let mut out: Vec<u8> = Vec::with_capacity(blocks * hlen);
    for bi in 1..=blocks as u32 {
        let mut msg = salt.to_vec();
        msg.extend_from_slice(&bi.to_be_bytes());
        let mut u = hmac_algo_raw(&algo, pass, &msg).map_err(|e| err("E_CRYPTO", e, node))?;
        let mut t = u.clone();
        for _ in 1..iters {
            u = hmac_algo_raw(&algo, pass, &u).map_err(|e| err("E_CRYPTO", e, node))?;
            for (a, b) in t.iter_mut().zip(u.iter()) { *a ^= *b; }
        }
        out.extend_from_slice(&t);
    }
    out.truncate(dklen);
    Ok(Value::bytes(out))
}

fn ct_equal_raw(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() { return false; }
    let mut diff = 0u8;
    for i in 0..a.len() { diff |= a[i] ^ b[i]; }
    diff == 0
}

fn b_ct_equal(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("ct_equal", args, 2, 2, node)?;
    let a = bytes_arg("ct_equal", args, 0, node)?;
    let b = bytes_arg("ct_equal", args, 1, node)?;
    Ok(Value::Bool(ct_equal_raw(a, b)))
}

fn aes_key_expand(key: &[u8]) -> Result<(Vec<[u8; 4]>, usize), String> {
    if !matches!(key.len(), 16 | 24 | 32) { return Err(format!("AES key must be 16, 24 or 32 bytes, got {}", key.len())); }
    let nk = key.len() / 4;
    let nr = nk + 6;
    let mut w: Vec<[u8; 4]> = key.chunks(4).map(|c| [c[0], c[1], c[2], c[3]]).collect();
    let rcon: [u8; 10] = [0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80, 0x1b, 0x36];
    let mut i = nk;
    while w.len() < 4 * (nr + 1) {
        let mut t = w[i - 1];
        if i % nk == 0 {
            t = [t[1], t[2], t[3], t[0]];
            for b in t.iter_mut() { *b = AES_SBOX[*b as usize]; }
            t[0] ^= rcon[i / nk - 1];
        } else if nk > 6 && i % nk == 4 {
            for b in t.iter_mut() { *b = AES_SBOX[*b as usize]; }
        }
        let prev = w[i - nk];
        w.push([prev[0] ^ t[0], prev[1] ^ t[1], prev[2] ^ t[2], prev[3] ^ t[3]]);
        i += 1;
    }
    Ok((w, nr))
}

fn aes_add_round_key(s: &mut [u8; 16], w: &[[u8; 4]], round: usize) {
    for c in 0..4 {
        let kw = w[round * 4 + c];
        s[c * 4] ^= kw[0]; s[c * 4 + 1] ^= kw[1]; s[c * 4 + 2] ^= kw[2]; s[c * 4 + 3] ^= kw[3];
    }
}

fn aes_shift_rows(s: &mut [u8; 16]) {
    let old = *s;
    for r in 1..4 {
        for c in 0..4 {
            s[c * 4 + r] = old[((c + r) % 4) * 4 + r];
        }
    }
}

fn aes_inv_shift_rows(s: &mut [u8; 16]) {
    let old = *s;
    for r in 1..4 {
        for c in 0..4 {
            s[c * 4 + r] = old[((c + 4 - r) % 4) * 4 + r];
        }
    }
}

fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut p = 0u8;
    for _ in 0..8 {
        if b & 1 != 0 { p ^= a; }
        let hi = a & 0x80;
        a <<= 1;
        if hi != 0 { a ^= 0x1b; }
        b >>= 1;
    }
    p
}

fn aes_mix_columns(s: &mut [u8; 16]) {
    for c in 0..4 {
        let a0 = s[c * 4]; let a1 = s[c * 4 + 1]; let a2 = s[c * 4 + 2]; let a3 = s[c * 4 + 3];
        s[c * 4] = gf_mul(a0, 2) ^ gf_mul(a1, 3) ^ a2 ^ a3;
        s[c * 4 + 1] = a0 ^ gf_mul(a1, 2) ^ gf_mul(a2, 3) ^ a3;
        s[c * 4 + 2] = a0 ^ a1 ^ gf_mul(a2, 2) ^ gf_mul(a3, 3);
        s[c * 4 + 3] = gf_mul(a0, 3) ^ a1 ^ a2 ^ gf_mul(a3, 2);
    }
}

fn aes_inv_mix_columns(s: &mut [u8; 16]) {
    for c in 0..4 {
        let a0 = s[c * 4]; let a1 = s[c * 4 + 1]; let a2 = s[c * 4 + 2]; let a3 = s[c * 4 + 3];
        s[c * 4] = gf_mul(a0, 14) ^ gf_mul(a1, 11) ^ gf_mul(a2, 13) ^ gf_mul(a3, 9);
        s[c * 4 + 1] = gf_mul(a0, 9) ^ gf_mul(a1, 14) ^ gf_mul(a2, 11) ^ gf_mul(a3, 13);
        s[c * 4 + 2] = gf_mul(a0, 13) ^ gf_mul(a1, 9) ^ gf_mul(a2, 14) ^ gf_mul(a3, 11);
        s[c * 4 + 3] = gf_mul(a0, 11) ^ gf_mul(a1, 13) ^ gf_mul(a2, 9) ^ gf_mul(a3, 14);
    }
}

fn aes_encrypt_block(block: [u8; 16], w: &[[u8; 4]], nr: usize) -> [u8; 16] {
    let mut s = block;
    aes_add_round_key(&mut s, w, 0);
    for r in 1..nr {
        for b in s.iter_mut() { *b = AES_SBOX[*b as usize]; }
        aes_shift_rows(&mut s);
        aes_mix_columns(&mut s);
        aes_add_round_key(&mut s, w, r);
    }
    for b in s.iter_mut() { *b = AES_SBOX[*b as usize]; }
    aes_shift_rows(&mut s);
    aes_add_round_key(&mut s, w, nr);
    s
}

fn aes_decrypt_block(block: [u8; 16], w: &[[u8; 4]], nr: usize) -> [u8; 16] {
    let mut s = block;
    aes_add_round_key(&mut s, w, nr);
    for r in (1..nr).rev() {
        aes_inv_shift_rows(&mut s);
        for b in s.iter_mut() { *b = AES_INV_SBOX[*b as usize]; }
        aes_add_round_key(&mut s, w, r);
        aes_inv_mix_columns(&mut s);
    }
    aes_inv_shift_rows(&mut s);
    for b in s.iter_mut() { *b = AES_INV_SBOX[*b as usize]; }
    aes_add_round_key(&mut s, w, 0);
    s
}

fn ghash_mul(x: u128, y: u128) -> u128 {
    let mut z = 0u128;
    let mut v = y;
    for i in 0..128 {
        if (x >> (127 - i)) & 1 == 1 { z ^= v; }
        let lsb = v & 1;
        v >>= 1;
        if lsb != 0 { v ^= 0xE1000000000000000000000000000000u128; }
    }
    z
}

fn ghash_update(y: u128, h: u128, data: &[u8]) -> u128 {
    let mut y = y;
    for chunk in data.chunks(16) {
        let mut blk = [0u8; 16];
        blk[..chunk.len()].copy_from_slice(chunk);
        y = ghash_mul(y ^ u128::from_be_bytes(blk), h);
    }
    y
}

fn gcm_ghash(h: u128, aad: &[u8], ct: &[u8]) -> u128 {
    let mut y = ghash_update(0, h, aad);
    y = ghash_update(y, h, ct);
    let mut lenblk = [0u8; 16];
    lenblk[..8].copy_from_slice(&((aad.len() as u64).wrapping_mul(8)).to_be_bytes());
    lenblk[8..].copy_from_slice(&((ct.len() as u64).wrapping_mul(8)).to_be_bytes());
    ghash_mul(y ^ u128::from_be_bytes(lenblk), h)
}

fn gcm_j0(h: u128, nonce: &[u8]) -> [u8; 16] {
    if nonce.len() == 12 {
        let mut j0 = [0u8; 16];
        j0[..12].copy_from_slice(nonce);
        j0[15] = 1;
        return j0;
    }
    let mut y = ghash_update(0, h, nonce);
    let mut lenblk = [0u8; 16];
    lenblk[8..].copy_from_slice(&((nonce.len() as u64).wrapping_mul(8)).to_be_bytes());
    y = ghash_mul(y ^ u128::from_be_bytes(lenblk), h);
    y.to_be_bytes()
}

fn gcm_inc32(ctr: &mut [u8; 16]) {
    let n = u32::from_be_bytes([ctr[12], ctr[13], ctr[14], ctr[15]]).wrapping_add(1);
    ctr[12..16].copy_from_slice(&n.to_be_bytes());
}

fn gcm_ctr_xor(block0: [u8; 16], w: &[[u8; 4]], nr: usize, input: &[u8]) -> Vec<u8> {
    let mut ctr = block0;
    let mut out = Vec::with_capacity(input.len());
    for chunk in input.chunks(16) {
        gcm_inc32(&mut ctr);
        let ks = aes_encrypt_block(ctr, w, nr);
        for (i, b) in chunk.iter().enumerate() { out.push(b ^ ks[i]); }
    }
    out
}

fn aes_gcm_encrypt_raw(key: &[u8], plaintext: &[u8], aad: &[u8], nonce: &[u8]) -> Result<(Vec<u8>, [u8; 16]), String> {
    if nonce.is_empty() { return Err("aes_gcm: nonce must not be empty".into()); }
    if nonce.len() > 1 << 20 { return Err("aes_gcm: nonce too long".into()); }
    let (w, nr) = aes_key_expand(key)?;
    let h = u128::from_be_bytes(aes_encrypt_block([0u8; 16], &w, nr));
    let j0 = gcm_j0(h, nonce);
    let ct = gcm_ctr_xor(j0, &w, nr, plaintext);
    let s = gcm_ghash(h, aad, &ct);
    let ek = u128::from_be_bytes(aes_encrypt_block(j0, &w, nr));
    let tag = (ek ^ s).to_be_bytes();
    Ok((ct, tag))
}

fn aes_gcm_decrypt_raw(key: &[u8], nonce: &[u8], ciphertext: &[u8], tag: &[u8], aad: &[u8]) -> Result<Vec<u8>, String> {
    if tag.len() != 16 { return Err(format!("aes_gcm: tag must be 16 bytes, got {}", tag.len())); }
    if nonce.is_empty() { return Err("aes_gcm: nonce must not be empty".into()); }
    let (w, nr) = aes_key_expand(key)?;
    let h = u128::from_be_bytes(aes_encrypt_block([0u8; 16], &w, nr));
    let j0 = gcm_j0(h, nonce);
    let s = gcm_ghash(h, aad, ciphertext);
    let ek = u128::from_be_bytes(aes_encrypt_block(j0, &w, nr));
    let expected = (ek ^ s).to_be_bytes();
    if !ct_equal_raw(&expected, tag) { return Err("aes_gcm: authentication failed (wrong key, nonce, aad or corrupted data)".into()); }
    Ok(gcm_ctr_xor(j0, &w, nr, ciphertext))
}

fn aes_cbc_encrypt_raw(key: &[u8], iv: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, String> {
    if iv.len() != 16 { return Err(format!("aes_cbc: iv must be 16 bytes, got {}", iv.len())); }
    let (w, nr) = aes_key_expand(key)?;
    let mut padded = plaintext.to_vec();
    let pad = 16 - (padded.len() % 16);
    padded.extend(std::iter::repeat(pad as u8).take(pad));
    let mut out = Vec::with_capacity(padded.len());
    let mut prev = [0u8; 16];
    prev.copy_from_slice(iv);
    for chunk in padded.chunks(16) {
        let mut blk = [0u8; 16];
        for i in 0..16 { blk[i] = chunk[i] ^ prev[i]; }
        let enc = aes_encrypt_block(blk, &w, nr);
        out.extend_from_slice(&enc);
        prev = enc;
    }
    Ok(out)
}

fn aes_cbc_decrypt_raw(key: &[u8], iv: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, String> {
    if iv.len() != 16 { return Err(format!("aes_cbc: iv must be 16 bytes, got {}", iv.len())); }
    if ciphertext.is_empty() || ciphertext.len() % 16 != 0 { return Err("aes_cbc: ciphertext length must be a positive multiple of 16".into()); }
    let (w, nr) = aes_key_expand(key)?;
    let mut out = Vec::with_capacity(ciphertext.len());
    let mut prev = [0u8; 16];
    prev.copy_from_slice(iv);
    for chunk in ciphertext.chunks(16) {
        let mut blk = [0u8; 16];
        blk.copy_from_slice(chunk);
        let dec = aes_decrypt_block(blk, &w, nr);
        for i in 0..16 { out.push(dec[i] ^ prev[i]); }
        prev = blk;
    }
    let pad = *out.last().unwrap() as usize;
    if pad == 0 || pad > 16 || out.len() < pad { return Err("aes_cbc: invalid PKCS#7 padding (wrong key or truncated data)".into()); }
    if !out[out.len() - pad..].iter().all(|b| *b as usize == pad) { return Err("aes_cbc: invalid PKCS#7 padding (wrong key or corrupted data)".into()); }
    out.truncate(out.len() - pad);
    Ok(out)
}

fn b_aes_gcm_encrypt(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("aes_gcm_encrypt", args, 2, 3, node)?;
    let key = bytes_only_arg("aes_gcm_encrypt", args, 0, node)?;
    let pt = bytes_arg("aes_gcm_encrypt", args, 1, node)?;
    let opts = args.get(2).and_then(|v| v.as_map_ref());
    let aad: Vec<u8> = match opts.and_then(|m| m.get("aad")) {
        Some(v) if v.as_bytes_ref().is_some() => v.as_bytes_ref().unwrap().to_vec(),
        Some(v) if v.as_str_ref().is_some() => v.as_str_ref().unwrap().as_bytes().to_vec(),
        Some(v) if v.is_nil() => Vec::new(),
        Some(_) => return Err(err("E_TYPE", "aes_gcm_encrypt: opts.aad must be bytes or string", node)),
        None => Vec::new(),
    };
    let nonce: Vec<u8> = match opts.and_then(|m| m.get("nonce")) {
        Some(v) if v.as_bytes_ref().is_some() => v.as_bytes_ref().unwrap().to_vec(),
        Some(v) if v.is_nil() => random_bytes_raw(12).map_err(|e| err("E_CRYPTO", e, node))?,
        Some(_) => return Err(err("E_TYPE", "aes_gcm_encrypt: opts.nonce must be bytes", node)),
        None => random_bytes_raw(12).map_err(|e| err("E_CRYPTO", e, node))?,
    };
    let (ct, tag) = aes_gcm_encrypt_raw(key, pt, &aad, &nonce).map_err(|e| err("E_CRYPTO", e, node))?;
    Ok(map_of(vec![
        ("nonce", Value::bytes(nonce)),
        ("ciphertext", Value::bytes(ct)),
        ("tag", Value::bytes(tag.to_vec())),
    ]))
}

fn b_aes_gcm_decrypt(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("aes_gcm_decrypt", args, 4, 5, node)?;
    let key = bytes_only_arg("aes_gcm_decrypt", args, 0, node)?;
    let nonce = bytes_only_arg("aes_gcm_decrypt", args, 1, node)?;
    let ct = bytes_only_arg("aes_gcm_decrypt", args, 2, node)?;
    let tag = bytes_only_arg("aes_gcm_decrypt", args, 3, node)?;
    let aad: Vec<u8> = if args.len() == 5 {
        if args[4].is_nil() { Vec::new() }
        else if args[4].as_bytes_ref().is_some() { args[4].as_bytes_ref().unwrap().to_vec() }
        else if args[4].as_str_ref().is_some() { args[4].as_str_ref().unwrap().as_bytes().to_vec() }
        else { return Err(err("E_TYPE", "aes_gcm_decrypt: aad must be bytes or string", node)); }
    } else { Vec::new() };
    let pt = aes_gcm_decrypt_raw(key, nonce, ct, tag, &aad).map_err(|e| err("E_CRYPTO", e, node))?;
    Ok(Value::bytes(pt))
}

fn b_aes_cbc_encrypt(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("aes_cbc_encrypt", args, 3, 3, node)?;
    let key = bytes_only_arg("aes_cbc_encrypt", args, 0, node)?;
    let iv = bytes_only_arg("aes_cbc_encrypt", args, 1, node)?;
    let pt = bytes_arg("aes_cbc_encrypt", args, 2, node)?;
    aes_cbc_encrypt_raw(key, iv, pt).map(Value::bytes).map_err(|e| err("E_CRYPTO", e, node))
}

fn b_aes_cbc_decrypt(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("aes_cbc_decrypt", args, 3, 3, node)?;
    let key = bytes_only_arg("aes_cbc_decrypt", args, 0, node)?;
    let iv = bytes_only_arg("aes_cbc_decrypt", args, 1, node)?;
    let ct = bytes_only_arg("aes_cbc_decrypt", args, 2, node)?;
    aes_cbc_decrypt_raw(key, iv, ct).map(Value::bytes).map_err(|e| err("E_CRYPTO", e, node))
}


// ---------------- zlib compression (runtime dynamic loading) ----------------

type CULong = std::ffi::c_ulong;
type FnCompress2 = unsafe extern "C" fn(*mut u8, *mut CULong, *const u8, CULong, std::ffi::c_int) -> std::ffi::c_int;
type FnCompressBound = unsafe extern "C" fn(CULong) -> CULong;
type FnUncompress = unsafe extern "C" fn(*mut u8, *mut CULong, *const u8, CULong) -> std::ffi::c_int;
type FnGzOpen = unsafe extern "C" fn(*const std::ffi::c_char, *const std::ffi::c_char) -> *mut std::ffi::c_void;
type FnGzWrite = unsafe extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_void, std::ffi::c_uint) -> std::ffi::c_int;
type FnGzRead = unsafe extern "C" fn(*mut std::ffi::c_void, *mut std::ffi::c_void, std::ffi::c_uint) -> std::ffi::c_int;
type FnGzClose = unsafe extern "C" fn(*mut std::ffi::c_void) -> std::ffi::c_int;

struct ZlibApi {
    compress2: FnCompress2,
    compress_bound: FnCompressBound,
    uncompress: FnUncompress,
    gzopen: FnGzOpen,
    gzwrite: FnGzWrite,
    gzread: FnGzRead,
    gzclose: FnGzClose,
}
static ZLIB_API: OnceLock<Option<ZlibApi>> = OnceLock::new();

fn load_zlib_api() -> Option<ZlibApi> {
    let h = if cfg!(target_os = "macos") {
        dyn_open_names(&[b"libz.dylib\0", b"libz.1.dylib\0"])
    } else if cfg!(windows) {
        dyn_open_names(&[b"zlib1.dll\0", b"zlib.dll\0"])
    } else {
        dyn_open_names(&[b"libz.so.1\0", b"libz.so\0"])
    }?;
    unsafe fn get<T: Copy>(h: usize, name: &str) -> Option<T> {
        let p = dyn_sym(h, name)? as *const ();
        if std::mem::size_of::<T>() != std::mem::size_of::<*const ()>() { return None; }
        Some(std::mem::transmute_copy::<*const (), T>(&p))
    }
    unsafe {
        Some(ZlibApi {
            compress2: get(h, "compress2")?,
            compress_bound: get(h, "compressBound")?,
            uncompress: get(h, "uncompress")?,
            gzopen: get(h, "gzopen")?,
            gzwrite: get(h, "gzwrite")?,
            gzread: get(h, "gzread")?,
            gzclose: get(h, "gzclose")?,
        })
    }
}

fn zlib_api(node: &str) -> Result<&'static ZlibApi, AilError> {
    match ZLIB_API.get_or_init(load_zlib_api) {
        Some(a) => Ok(a),
        None => Err(err("E_ZLIB", "zlib shared library not found (install zlib / libz.so.1 / zlib1.dll)", node)),
    }
}


// ---------------- Pure-Rust DEFLATE / CRC / Adler (fallback & zip core) ----------------

fn crc32_table() -> &'static [u32; 256] {
    static T: OnceLock<[u32; 256]> = OnceLock::new();
    T.get_or_init(|| {
        let mut t = [0u32; 256];
        for i in 0..256u32 {
            let mut c = i;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xedb88320 ^ (c >> 1) } else { c >> 1 };
            }
            t[i as usize] = c;
        }
        t
    })
}
fn crc32_bytes(data: &[u8]) -> u32 {
    let t = crc32_table();
    let mut crc = 0xffffffffu32;
    for &b in data {
        crc = t[((crc ^ b as u32) & 0xff) as usize] ^ (crc >> 8);
    }
    !crc
}
fn adler32_bytes(data: &[u8]) -> u32 {
    let mut a = 1u32;
    let mut b = 0u32;
    for chunk in data.chunks(5552) {
        for &byte in chunk {
            a += byte as u32;
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16) | a
}

struct DeflateBits<'a> {
    data: &'a [u8],
    pos: usize,
    buf: u64,
    nbits: u32,
}
impl<'a> DeflateBits<'a> {
    fn new(data: &'a [u8]) -> Self { DeflateBits { data, pos: 0, buf: 0, nbits: 0 } }
    fn fill(&mut self) {
        while self.nbits <= 56 && self.pos < self.data.len() {
            self.buf |= (self.data[self.pos] as u64) << self.nbits;
            self.nbits += 8;
            self.pos += 1;
        }
    }
    fn bits(&mut self, n: u32) -> Result<u32, String> {
        if n == 0 { return Ok(0); }
        if self.nbits < n { self.fill(); }
        if self.nbits < n { return Err("unexpected end of deflate stream".into()); }
        let v = (self.buf & ((1u64 << n) - 1)) as u32;
        self.buf >>= n;
        self.nbits -= n;
        Ok(v)
    }
    fn align(&mut self) -> usize {
        let drop = self.nbits % 8;
        self.buf >>= drop;
        self.nbits -= drop;
        self.pos - (self.nbits / 8) as usize
    }
    fn read_aligned(&mut self, out: &mut Vec<u8>, mut n: usize, cap: usize) -> Result<(), String> {
        self.align();
        while n > 0 && self.nbits >= 8 {
            if out.len() >= cap { return Err("decompressed data exceeds limit".into()); }
            out.push((self.buf & 0xff) as u8);
            self.buf >>= 8;
            self.nbits -= 8;
            n -= 1;
        }
        if n > 0 {
            if self.pos + n > self.data.len() { return Err("truncated stored block".into()); }
            if out.len() + n > cap { return Err("decompressed data exceeds limit".into()); }
            out.extend_from_slice(&self.data[self.pos..self.pos + n]);
            self.pos += n;
        }
        Ok(())
    }
}

struct DefHuff {
    counts: [u16; 16],
    symbols: Vec<u16>,
}
impl DefHuff {
    fn build(lengths: &[u8]) -> Result<DefHuff, String> {
        let mut counts = [0u16; 16];
        for &l in lengths {
            if l > 15 { return Err("invalid Huffman code length".into()); }
            counts[l as usize] += 1;
        }
        counts[0] = 0;
        let mut left: i32 = 1;
        for len in 1..=15 {
            left <<= 1;
            left -= counts[len] as i32;
            if left < 0 { return Err("oversubscribed Huffman tree".into()); }
        }
        let mut offs = [0u16; 16];
        let mut total = 0usize;
        for len in 1..=15 { offs[len] = total as u16; total += counts[len] as usize; }
        let mut symbols = vec![0u16; total];
        let mut next = offs;
        for (sym, &l) in lengths.iter().enumerate() {
            if l != 0 {
                let idx = next[l as usize] as usize;
                symbols[idx] = sym as u16;
                next[l as usize] += 1;
            }
        }
        Ok(DefHuff { counts, symbols })
    }
    fn decode(&self, br: &mut DeflateBits) -> Result<u16, String> {
        let mut code = 0u32;
        let mut first = 0u32;
        let mut index = 0usize;
        for len in 1..=15 {
            code |= br.bits(1)?;
            let count = self.counts[len] as u32;
            if code >= first && code < first + count {
                return Ok(self.symbols[index + (code - first) as usize]);
            }
            index += count as usize;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err("invalid Huffman code".into())
    }
}

const DEF_LEN_BASE: [u16; 29] = [3,4,5,6,7,8,9,10,11,13,15,17,19,23,27,31,35,43,51,59,67,83,99,115,131,163,195,227,258];
const DEF_LEN_EXTRA: [u8; 29] = [0,0,0,0,0,0,0,0,1,1,1,1,2,2,2,2,3,3,3,3,4,4,4,4,5,5,5,5,0];
const DEF_DIST_BASE: [u16; 30] = [1,2,3,4,5,7,9,13,17,25,33,49,65,97,129,193,257,385,513,769,1025,1537,2049,3073,4097,6145,8193,12289,16385,24577];
const DEF_DIST_EXTRA: [u8; 30] = [0,0,0,0,1,1,2,2,3,3,4,4,5,5,6,6,7,7,8,8,9,9,10,10,11,11,12,12,13,13];

fn deflate_decode_block(br: &mut DeflateBits, lit: &DefHuff, dist: &DefHuff, out: &mut Vec<u8>, cap: usize) -> Result<(), String> {
    loop {
        let sym = lit.decode(br)?;
        if sym < 256 {
            if out.len() >= cap { return Err("decompressed data exceeds limit".into()); }
            out.push(sym as u8);
        } else if sym == 256 {
            return Ok(());
        } else if sym <= 285 {
            let li = (sym - 257) as usize;
            let len = DEF_LEN_BASE[li] as usize + br.bits(DEF_LEN_EXTRA[li] as u32)? as usize;
            let dsym = dist.decode(br)? as usize;
            if dsym >= 30 { return Err("invalid deflate distance code".into()); }
            let d = DEF_DIST_BASE[dsym] as usize + br.bits(DEF_DIST_EXTRA[dsym] as u32)? as usize;
            if d == 0 || d > out.len() { return Err("invalid deflate back-reference distance".into()); }
            if out.len() + len > cap { return Err("decompressed data exceeds limit".into()); }
            let start = out.len() - d;
            for k in 0..len {
                let byte = out[start + k];
                out.push(byte);
            }
        } else {
            return Err("invalid deflate literal/length code".into());
        }
    }
}

/// Raw DEFLATE (RFC 1951) inflate. Returns decoded bytes plus bytes consumed.
fn inflate_raw(data: &[u8], cap: usize) -> Result<(Vec<u8>, usize), String> {
    let mut br = DeflateBits::new(data);
    let mut out: Vec<u8> = Vec::new();
    let fixed_lit = {
        let mut l = vec![0u8; 288];
        for i in 0..=143 { l[i] = 8; }
        for i in 144..=255 { l[i] = 9; }
        for i in 256..=279 { l[i] = 7; }
        for i in 280..=287 { l[i] = 8; }
        DefHuff::build(&l)?
    };
    let fixed_dist = DefHuff::build(&vec![5u8; 32])?;
    loop {
        let bfinal = br.bits(1)?;
        let btype = br.bits(2)?;
        match btype {
            0 => {
                br.align();
                let len = br.bits(16)? as usize;
                let nlen = br.bits(16)? as usize;
                if (len ^ 0xffff) != nlen { return Err("invalid stored deflate block length".into()); }
                br.read_aligned(&mut out, len, cap)?;
            }
            1 => deflate_decode_block(&mut br, &fixed_lit, &fixed_dist, &mut out, cap)?,
            2 => {
                let hlit = br.bits(5)? as usize + 257;
                let hdist = br.bits(5)? as usize + 1;
                let hclen = br.bits(4)? as usize + 4;
                if hlit > 286 || hdist > 32 { return Err("invalid dynamic Huffman header".into()); }
                let order = [16usize, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
                let mut cl = vec![0u8; 19];
                for i in 0..hclen { cl[order[i]] = br.bits(3)? as u8; }
                let clh = DefHuff::build(&cl)?;
                let mut lens = vec![0u8; hlit + hdist];
                let mut i = 0usize;
                while i < lens.len() {
                    let sym = clh.decode(&mut br)?;
                    match sym {
                        0..=15 => { lens[i] = sym as u8; i += 1; }
                        16 => {
                            if i == 0 { return Err("deflate repeat with no previous length".into()); }
                            let prev = lens[i - 1];
                            let rep = 3 + br.bits(2)? as usize;
                            if i + rep > lens.len() { return Err("deflate code length overflow".into()); }
                            for _ in 0..rep { lens[i] = prev; i += 1; }
                        }
                        17 => {
                            let rep = 3 + br.bits(3)? as usize;
                            if i + rep > lens.len() { return Err("deflate code length overflow".into()); }
                            i += rep;
                        }
                        18 => {
                            let rep = 11 + br.bits(7)? as usize;
                            if i + rep > lens.len() { return Err("deflate code length overflow".into()); }
                            i += rep;
                        }
                        _ => return Err("invalid deflate code-length symbol".into()),
                    }
                }
                if lens.get(256).copied().unwrap_or(0) == 0 { return Err("deflate missing end-of-block code".into()); }
                let lit = DefHuff::build(&lens[..hlit])?;
                let dist = DefHuff::build(&lens[hlit..])?;
                deflate_decode_block(&mut br, &lit, &dist, &mut out, cap)?;
            }
            _ => return Err("invalid deflate block type".into()),
        }
        if bfinal == 1 { break; }
    }
    let consumed = br.align();
    Ok((out, consumed))
}

/// Encode raw DEFLATE using stored (uncompressed) blocks.
fn deflate_store_raw(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + (data.len() / 65535 + 1) * 5);
    if data.is_empty() {
        out.extend_from_slice(&[0x01, 0x00, 0x00, 0xff, 0xff]);
        return out;
    }
    let mut off = 0usize;
    while off < data.len() {
        let chunk = (data.len() - off).min(65535);
        let last = off + chunk == data.len();
        out.push(if last { 0x01 } else { 0x00 });
        let len = chunk as u16;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(&data[off..off + chunk]);
        off += chunk;
    }
    out
}

fn pure_zlib_compress(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78u8, 0x01];
    out.extend_from_slice(&deflate_store_raw(data));
    out.extend_from_slice(&adler32_bytes(data).to_be_bytes());
    out
}
fn pure_zlib_decompress(data: &[u8], cap: usize) -> Result<Vec<u8>, String> {
    if data.len() < 6 { return Err("truncated zlib stream".into()); }
    let cmf = data[0];
    let flg = data[1];
    if cmf & 0x0f != 8 || (cmf >> 4) > 7 || (((cmf as u16) << 8) | flg as u16) % 31 != 0 {
        return Err("invalid zlib header".into());
    }
    if flg & 0x20 != 0 { return Err("zlib preset dictionary not supported".into()); }
    let (out, consumed) = inflate_raw(&data[2..], cap)?;
    let p = 2 + consumed;
    if p + 4 > data.len() { return Err("truncated zlib checksum".into()); }
    let want = u32::from_be_bytes([data[p], data[p + 1], data[p + 2], data[p + 3]]);
    if adler32_bytes(&out) != want { return Err("zlib adler32 mismatch".into()); }
    Ok(out)
}
fn pure_gzip_compress(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x1fu8, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 0x00, 0x03];
    out.extend_from_slice(&deflate_store_raw(data));
    out.extend_from_slice(&crc32_bytes(data).to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out
}
fn pure_gzip_decompress(data: &[u8], cap: usize) -> Result<Vec<u8>, String> {
    let mut out: Vec<u8> = Vec::new();
    let mut pos = 0usize;
    let mut members = 0usize;
    while pos < data.len() {
        if data.len() - pos < 18 { return Err("truncated gzip stream".into()); }
        if data[pos] != 0x1f || data[pos + 1] != 0x8b || data[pos + 2] != 8 { return Err("invalid gzip header".into()); }
        let flg = data[pos + 3];
        if flg & 0xe0 != 0 { return Err("unsupported gzip header flags".into()); }
        pos += 10;
        if flg & 4 != 0 {
            if pos + 2 > data.len() { return Err("truncated gzip extra field".into()); }
            let xlen = u16::from_le_bytes([data[pos], data[pos + 1]]) as usize;
            pos += 2;
            if pos + xlen > data.len() { return Err("truncated gzip extra field".into()); }
            pos += xlen;
        }
        for bit in [8u8, 16u8] {
            if flg & bit != 0 {
                while pos < data.len() && data[pos] != 0 { pos += 1; }
                if pos >= data.len() { return Err("unterminated gzip string field".into()); }
                pos += 1;
            }
        }
        if flg & 2 != 0 {
            if pos + 2 > data.len() { return Err("truncated gzip header CRC".into()); }
            pos += 2;
        }
        if out.len() > cap { return Err("gzip output exceeds limit".into()); }
        let (member, consumed) = inflate_raw(&data[pos..], cap - out.len())?;
        pos += consumed;
        if pos + 8 > data.len() { return Err("truncated gzip footer".into()); }
        let want_crc = u32::from_le_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]]);
        let want_size = u32::from_le_bytes([data[pos + 4], data[pos + 5], data[pos + 6], data[pos + 7]]);
        pos += 8;
        if crc32_bytes(&member) != want_crc { return Err("gzip CRC mismatch".into()); }
        if (member.len() as u32) != want_size { return Err("gzip size mismatch".into()); }
        if out.len() + member.len() > cap { return Err("gzip output exceeds limit".into()); }
        out.extend_from_slice(&member);
        members += 1;
    }
    if members == 0 { return Err("empty gzip stream".into()); }
    Ok(out)
}


// ---------------- TAR archives (ustar + PAX long names, optional gzip) ----------------

const TAR_ENTRY_CAP: usize = 256 * 1024 * 1024;

#[derive(Clone)]
struct TarEntry {
    name: String,
    typeflag: u8,
    size: usize,
    data_off: usize,
    mtime: i64,
    linkname: String,
}

fn tar_field_str(b: &[u8]) -> String {
    let end = b.iter().position(|&x| x == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).trim().to_string()
}

fn tar_parse_num(b: &[u8]) -> Result<u64, String> {
    if b.first().map(|&x| x & 0x80 != 0).unwrap_or(false) {
        let mut v = (b[0] & 0x7f) as u64;
        for &x in &b[1..] {
            v = v.checked_mul(256).and_then(|z| z.checked_add(x as u64)).ok_or_else(|| "tar numeric overflow".to_string())?;
        }
        return Ok(v);
    }
    let s = tar_field_str(b);
    if s.is_empty() { return Ok(0); }
    u64::from_str_radix(&s, 8).map_err(|_| format!("invalid tar octal field {s:?}"))
}

fn tar_parse_pax(data: &[u8]) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    let mut pos = 0usize;
    while pos < data.len() {
        let sp = data[pos..].iter().position(|&b| b == b' ').ok_or_else(|| "bad pax record".to_string())?;
        let len_s = std::str::from_utf8(&data[pos..pos + sp]).map_err(|_| "bad pax length".to_string())?;
        let len: usize = len_s.trim().parse().map_err(|_| "bad pax length".to_string())?;
        if len < sp + 2 || pos + len > data.len() { return Err("bad pax record length".into()); }
        let rec = &data[pos + sp + 1..pos + len];
        let rec = rec.strip_suffix(b"\n").ok_or_else(|| "unterminated pax record".to_string())?;
        if let Some(eq) = rec.iter().position(|&b| b == b'=') {
            let key = String::from_utf8_lossy(&rec[..eq]).to_string();
            let val = String::from_utf8_lossy(&rec[eq + 1..]).to_string();
            out.insert(key, val);
        }
        pos += len;
    }
    Ok(out)
}

fn tar_input_bytes(v: &Value, node: &str) -> Result<Vec<u8>, AilError> {
    let raw = if let Some(b) = v.as_bytes_ref() { b.to_vec() }
        else if let Some(p) = v.as_str_ref() { std::fs::read(p).map_err(|e| err("E_IO", format!("read tar {p}: {e}"), node))? }
        else { return Err(err("E_TYPE", "tar input must be a path string or bytes", node)); };
    if raw.len() >= 2 && raw[0] == 0x1f && raw[1] == 0x8b {
        return pure_gzip_decompress(&raw, 512 * 1024 * 1024).map_err(|e| err("E_TAR", format!("gzip tar: {e}"), node));
    }
    Ok(raw)
}

fn tar_parse(data: &[u8]) -> Result<Vec<TarEntry>, String> {
    if data.len() < 512 { return Err("tar archive too short".into()); }
    let mut entries: Vec<TarEntry> = Vec::new();
    let mut pos = 0usize;
    let mut zeros = 0usize;
    let mut pending_path: Option<String> = None;
    let mut pending_link: Option<String> = None;
    let mut pending_size: Option<usize> = None;
    while pos + 512 <= data.len() {
        let h = &data[pos..pos + 512];
        if h.iter().all(|&b| b == 0) {
            pos += 512;
            zeros += 1;
            if zeros >= 2 { break; }
            continue;
        }
        zeros = 0;
        let stored = tar_parse_num(&h[148..156])?;
        let mut sum = 0u64;
        for (i, &b) in h.iter().enumerate() {
            sum += if (148..156).contains(&i) { b' ' as u64 } else { b as u64 };
        }
        if sum != stored { return Err(format!("tar header checksum mismatch at offset {pos}")); }
        let mut name = tar_field_str(&h[0..100]);
        let prefix = tar_field_str(&h[345..500]);
        if !prefix.is_empty() {
            name = format!("{prefix}/{name}");
        }
        let typeflag = h[156];
        let header_size = tar_parse_num(&h[124..136])? as usize;
        let mtime = tar_parse_num(&h[136..148])? as i64;
        let linkname = tar_field_str(&h[157..257]);
        let data_off = pos + 512;
        let is_pax = typeflag == b'x' || typeflag == b'g';
        let is_long = typeflag == b'L' || typeflag == b'K';
        if (is_pax || is_long) && (data_off + header_size > data.len()) {
            return Err("truncated tar metadata entry".into());
        }
        if is_pax {
            let pax = tar_parse_pax(&data[data_off..data_off + header_size])?;
            if typeflag == b'x' {
                if let Some(v) = pax.get("path") { pending_path = Some(v.clone()); }
                if let Some(v) = pax.get("linkpath") { pending_link = Some(v.clone()); }
                if let Some(v) = pax.get("size") { pending_size = Some(v.parse::<usize>().map_err(|_| "bad pax size".to_string())?); }
            }
            pos = data_off + ((header_size + 511) / 512) * 512;
            continue;
        }
        if is_long {
            let s = String::from_utf8_lossy(&data[data_off..data_off + header_size]).trim_end_matches('\0').to_string();
            if typeflag == b'L' { pending_path = Some(s); } else { pending_link = Some(s); }
            pos = data_off + ((header_size + 511) / 512) * 512;
            continue;
        }
        let mut size = pending_size.take().unwrap_or(header_size);
        let final_name = pending_path.take().unwrap_or(name);
        let final_link = pending_link.take().unwrap_or(linkname);
        if typeflag == b'5' { size = size.min(size); }
        if data_off.checked_add(size).map(|x| x > data.len()).unwrap_or(true) {
            return Err(format!("truncated tar entry data: {final_name}"));
        }
        entries.push(TarEntry { name: final_name, typeflag, size, data_off, mtime, linkname: final_link });
        let padded = ((size + 511) / 512) * 512;
        pos = data_off.checked_add(padded).ok_or_else(|| "tar offset overflow".to_string())?;
        if pos > data.len() {
            // Accept an archive whose last file lacks final padding only if data itself was present.
            if data_off + size <= data.len() { pos = data.len(); } else { return Err("truncated tar padding".into()); }
        }
    }
    Ok(entries)
}

fn tar_type_name(typeflag: u8) -> &'static str {
    match typeflag {
        b'0' | 0 => "file",
        b'5' => "dir",
        b'2' => "symlink",
        b'1' => "hardlink",
        b'3' | b'4' | b'6' => "device",
        _ => "other",
    }
}

fn tar_safe_parts(name: &str) -> Result<Vec<&str>, String> {
    if name.is_empty() || name.starts_with('/') || name.contains('\\') || name.contains('\0') || name.contains(':') {
        return Err(format!("unsafe tar entry path: {name:?}"));
    }
    let mut parts = Vec::new();
    for p in name.split('/') {
        if p.is_empty() || p == "." { continue; }
        if p == ".." { return Err(format!("unsafe tar entry path: {name:?}")); }
        parts.push(p);
    }
    if parts.is_empty() { return Err(format!("empty tar entry path: {name:?}")); }
    Ok(parts)
}

fn b_tar_list(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("tar_list", args, 1, 1, node)?;
    let data = tar_input_bytes(&args[0], node)?;
    let entries = tar_parse(&data).map_err(|e| err("E_TAR", format!("tar_list: {e}"), node))?;
    let out: Vec<Value> = entries.iter().map(|e| map_of(vec![
        ("name", Value::str(&e.name)),
        ("size", Value::Int(e.size as i64)),
        ("type", Value::str(tar_type_name(e.typeflag))),
        ("mtime", Value::Int(e.mtime)),
        ("link", if e.linkname.is_empty() { Value::Nil } else { Value::str(&e.linkname) }),
    ])).collect();
    Ok(Value::list(out))
}

fn b_tar_read(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("tar_read", args, 2, 2, node)?;
    let name = sarg("tar_read", args, 1, node)?;
    let data = tar_input_bytes(&args[0], node)?;
    let entries = tar_parse(&data).map_err(|e| err("E_TAR", format!("tar_read: {e}"), node))?;
    let e = entries.iter().find(|e| e.name == name)
        .ok_or_else(|| err("E_TAR", format!("tar_read: entry not found: {name}"), node))?;
    if !matches!(e.typeflag, b'0' | 0) {
        return Err(err("E_TAR", format!("tar_read: {name} is not a regular file"), node));
    }
    if e.size > TAR_ENTRY_CAP { return Err(err("E_TAR", format!("tar_read: {name} exceeds 256 MiB limit"), node)); }
    Ok(Value::bytes(data[e.data_off..e.data_off + e.size].to_vec()))
}

fn b_tar_extract(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("tar_extract", args, 2, 2, node)?;
    let dest = sarg("tar_extract", args, 1, node)?;
    let data = tar_input_bytes(&args[0], node)?;
    let entries = tar_parse(&data).map_err(|e| err("E_TAR", format!("tar_extract: {e}"), node))?;
    std::fs::create_dir_all(dest).map_err(|e| err("E_IO", format!("tar_extract: create {dest}: {e}"), node))?;
    let mut written: Vec<Value> = Vec::new();
    for e in &entries {
        let parts = tar_safe_parts(&e.name).map_err(|m| err("E_TAR", format!("tar_extract: {m}"), node))?;
        let mut path = std::path::PathBuf::from(dest);
        for p in &parts { path.push(p); }
        if e.typeflag == b'5' || e.name.ends_with('/') {
            std::fs::create_dir_all(&path).map_err(|err2| err("E_IO", format!("tar_extract: mkdir {}: {err2}", path.display()), node))?;
            continue;
        }
        if !matches!(e.typeflag, b'0' | 0) {
            return Err(err("E_TAR", format!("tar_extract: refusing non-regular entry {} ({})", e.name, tar_type_name(e.typeflag)), node));
        }
        if e.size > TAR_ENTRY_CAP { return Err(err("E_TAR", format!("tar_extract: {} exceeds 256 MiB limit", e.name), node)); }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|err2| err("E_IO", format!("tar_extract: mkdir {}: {err2}", parent.display()), node))?;
        }
        std::fs::write(&path, &data[e.data_off..e.data_off + e.size]).map_err(|err2| err("E_IO", format!("tar_extract: write {}: {err2}", path.display()), node))?;
        written.push(Value::str(path.to_string_lossy().as_ref()));
    }
    Ok(Value::list(written))
}

fn tar_octal_field(out: &mut Vec<u8>, val: u64, width: usize) {
    let s = format!("{:0width$o}", val, width = width - 1);
    let bytes: Vec<u8> = s.bytes().take(width - 1).collect();
    out.extend_from_slice(&bytes);
    while out.len() % width != 0 { out.push(0); }
}

fn tar_build_header(name: &str, prefix: &str, size: usize, mtime: i64, typeflag: u8) -> Vec<u8> {
    let mut h = vec![0u8; 512];
    let nb = name.as_bytes();
    h[..nb.len().min(100)].copy_from_slice(&nb[..nb.len().min(100)]);
    let mode = if typeflag == b'5' { 0o755u64 } else { 0o644u64 };
    let fields: [(usize, usize, u64); 5] = [
        (100, 8, mode), (108, 8, 0), (116, 8, 0), (124, 12, size as u64), (136, 12, mtime.max(0) as u64),
    ];
    for (off, w, val) in fields {
        let mut tmp = Vec::new();
        tar_octal_field(&mut tmp, val, w);
        h[off..off + w].copy_from_slice(&tmp[..w]);
    }
    for b in &mut h[148..156] { *b = b' '; }
    h[156] = typeflag;
    let pb = prefix.as_bytes();
    h[345..345 + pb.len().min(155)].copy_from_slice(&pb[..pb.len().min(155)]);
    h[257..263].copy_from_slice(b"ustar\0");
    h[263..265].copy_from_slice(b"00");
    h[265..269].copy_from_slice(b"ail2");
    let mut sum: u64 = 0;
    for &b in h.iter() { sum += b as u64; }
    let ck = format!("{:06o}\0 ", sum);
    h[148..156].copy_from_slice(ck.as_bytes());
    h
}

fn tar_pax_record(key: &str, value: &str) -> Vec<u8> {
    let body = format!("{key}={value}\n");
    let mut total = body.len() + 2;
    loop {
        let cand = total.to_string().len() + 1 + body.len();
        if cand == total { break; }
        total = cand;
    }
    format!("{total} {body}").into_bytes()
}

fn b_tar_create(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("tar_create", args, 2, 2, node)?;
    let path = sarg("tar_create", args, 0, node)?;
    let entries = &args[1];
    let mut prepared: Vec<(String, Vec<u8>, bool)> = Vec::new();
    if let Some(m) = entries.as_map_ref() {
        for (k, v) in m.iter() {
            let name = k.as_str().to_string();
            let data = if let Some(b) = v.as_bytes_ref() { b.to_vec() }
                else if let Some(s) = v.as_str_ref() { s.as_bytes().to_vec() }
                else { return Err(err("E_TYPE", format!("tar_create: entry {} must be string or bytes", k.as_str()), node)); };
            let is_dir = name.ends_with('/');
            if is_dir && !data.is_empty() { return Err(err("E_TAR", format!("tar_create: directory entry {name} has data"), node)); }
            prepared.push((name, data, is_dir));
        }
    } else if let Some(list) = entries.as_list_ref() {
        for (idx, item) in list.as_slice().iter().enumerate() {
            let im = item.as_map_ref().ok_or_else(|| err("E_TYPE", format!("tar_create: entry {idx} must be a map {{name, data}}"), node))?;
            let name = im.get("name").and_then(|v| v.as_str_ref()).ok_or_else(|| err("E_TYPE", format!("tar_create: entry {idx} missing name"), node))?.to_string();
            let type_is_dir = im.get("type").and_then(|v| v.as_str_ref()).map(|t| t == "dir").unwrap_or(false) || name.ends_with('/');
            let data = match im.get("data") {
                Some(v) if v.as_bytes_ref().is_some() => v.as_bytes_ref().unwrap().to_vec(),
                Some(v) if v.as_str_ref().is_some() => v.as_str_ref().unwrap().as_bytes().to_vec(),
                Some(v) if v.is_nil() && type_is_dir => Vec::new(),
                None if type_is_dir => Vec::new(),
                _ => return Err(err("E_TYPE", format!("tar_create: entry {name} data must be string or bytes"), node)),
            };
            if type_is_dir && !data.is_empty() { return Err(err("E_TAR", format!("tar_create: directory entry {name} has data"), node)); }
            prepared.push((name, data, type_is_dir));
        }
    } else {
        return Err(err("E_TYPE", "tar_create: entries must be a map name->data or list of {name, data}", node));
    }
    let mtime = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let mut out: Vec<u8> = Vec::new();
    for (raw_name, data, is_dir) in &prepared {
        let mut name = raw_name.clone();
        if *is_dir && !name.ends_with('/') { name.push('/'); }
        tar_safe_parts(&name).map_err(|m| err("E_TAR", format!("tar_create: {m}"), node))?;
        if data.len() > TAR_ENTRY_CAP { return Err(err("E_TAR", format!("tar_create: entry {name} exceeds 256 MiB limit"), node)); }
        // Split ustar prefix/name when possible; otherwise emit a PAX path header.
        let nb = name.as_bytes();
        let (hdr_name, hdr_prefix, need_pax) = if nb.len() <= 100 {
            (name.clone(), String::new(), false)
        } else if nb.len() <= 256 {
            // Split at a slash so suffix <= 100 and prefix <= 155.
            let mut split = None;
            for (i, &b) in nb.iter().enumerate() {
                if b == b'/' {
                    let p_len = i;
                    let n_len = nb.len() - i - 1;
                    if p_len <= 155 && n_len >= 1 && n_len <= 100 { split = Some(i); break; }
                }
            }
            if let Some(i) = split {
                (String::from_utf8_lossy(&nb[i+1..]).to_string(), String::from_utf8_lossy(&nb[..i]).to_string(), false)
            } else {
                (name.chars().take(100).collect::<String>(), String::new(), true)
            }
        } else {
            (name.chars().take(100).collect::<String>(), String::new(), true)
        };
        if need_pax {
            let rec = tar_pax_record("path", &name);
            let pax_hdr = tar_build_header("PaxHeaders/ail2", "", rec.len(), mtime, b'x');
            out.extend_from_slice(&pax_hdr);
            out.extend_from_slice(&rec);
            let pad = (512 - (rec.len() % 512)) % 512;
            out.extend(std::iter::repeat_n(0u8, pad));
        }
        let typeflag = if *is_dir { b'5' } else { b'0' };
        let hdr = tar_build_header(&hdr_name, &hdr_prefix, if *is_dir { 0 } else { data.len() }, mtime, typeflag);
        out.extend_from_slice(&hdr);
        if !*is_dir {
            out.extend_from_slice(data);
            let pad = (512 - (data.len() % 512)) % 512;
            out.extend(std::iter::repeat_n(0u8, pad));
        }
    }
    out.extend(std::iter::repeat_n(0u8, 1024));
    let lpath = path.to_ascii_lowercase();
    let final_bytes = if lpath.ends_with(".tgz") || lpath.ends_with(".tar.gz") {
        gzip_compress_raw(&out, node)?
    } else { out };
    if let Some(parent) = std::path::Path::new(path).parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| err("E_IO", format!("tar_create: mkdir {}: {e}", parent.display()), node))?;
        }
    }
    std::fs::write(path, &final_bytes).map_err(|e| err("E_IO", format!("tar_create: write {path}: {e}"), node))?;
    Ok(Value::str(path))
}

// ---------------- ZIP archives (store + deflate read, stored write) ----------------

const ZIP_ENTRY_CAP: usize = 256 * 1024 * 1024;

#[derive(Clone)]
struct ZipEntry {
    name: String,
    method: u16,
    flags: u16,
    crc: u32,
    comp_size: usize,
    uncomp_size: usize,
    local_off: usize,
}

fn zip_le16(b: &[u8], o: usize) -> Result<u16, String> {
    if o + 2 > b.len() { return Err("truncated zip data".into()); }
    Ok(u16::from_le_bytes([b[o], b[o + 1]]))
}
fn zip_le32(b: &[u8], o: usize) -> Result<u32, String> {
    if o + 4 > b.len() { return Err("truncated zip data".into()); }
    Ok(u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]))
}

fn zip_parse(data: &[u8]) -> Result<Vec<ZipEntry>, String> {
    if data.len() < 22 { return Err("not a zip archive (too short)".into()); }
    let start = data.len().saturating_sub(65557);
    let mut eocd = None;
    for i in (start..=data.len() - 22).rev() {
        if data[i..i + 4] == [0x50, 0x4b, 0x05, 0x06] {
            let clen = u16::from_le_bytes([data[i + 20], data[i + 21]]) as usize;
            if i + 22 + clen <= data.len() { eocd = Some(i); break; }
        }
    }
    let e = eocd.ok_or_else(|| "zip end-of-central-directory not found".to_string())?;
    let disk = u16::from_le_bytes([data[e + 4], data[e + 5]]);
    let cd_disk = u16::from_le_bytes([data[e + 6], data[e + 7]]);
    let count_disk = u16::from_le_bytes([data[e + 8], data[e + 9]]) as usize;
    let count_total = u16::from_le_bytes([data[e + 10], data[e + 11]]) as usize;
    let cd_size = zip_le32(data, e + 12)? as usize;
    let cd_off = zip_le32(data, e + 16)? as usize;
    if disk != 0 || cd_disk != 0 || count_disk != count_total { return Err("multi-disk zip archives are not supported".into()); }
    if count_disk == 0xffff || cd_size == 0xffffffff || cd_off == 0xffffffff { return Err("zip64 archives are not supported".into()); }
    if cd_off.checked_add(cd_size).map(|x| x > data.len()).unwrap_or(true) { return Err("zip central directory out of bounds".into()); }
    let mut entries = Vec::with_capacity(count_total);
    let mut pos = cd_off;
    let cd_end = cd_off + cd_size;
    for _ in 0..count_total {
        if pos + 46 > cd_end { return Err("truncated zip central directory".into()); }
        if data[pos..pos + 4] != [0x50, 0x4b, 0x01, 0x02] { return Err("bad zip central directory signature".into()); }
        let flags = zip_le16(data, pos + 8)?;
        let method = zip_le16(data, pos + 10)?;
        let crc = zip_le32(data, pos + 16)?;
        let comp_size = zip_le32(data, pos + 20)? as usize;
        let uncomp_size = zip_le32(data, pos + 24)? as usize;
        let name_len = zip_le16(data, pos + 28)? as usize;
        let extra_len = zip_le16(data, pos + 30)? as usize;
        let comment_len = zip_le16(data, pos + 32)? as usize;
        let disk_start = zip_le16(data, pos + 34)?;
        let local_off = zip_le32(data, pos + 42)? as usize;
        if pos + 46 + name_len + extra_len + comment_len > cd_end { return Err("truncated zip central directory entry".into()); }
        let name_bytes = &data[pos + 46..pos + 46 + name_len];
        let name = String::from_utf8_lossy(name_bytes).to_string();
        pos += 46 + name_len + extra_len + comment_len;
        if flags & 1 != 0 { return Err(format!("encrypted zip entry not supported: {name}")); }
        if disk_start != 0 { return Err(format!("multi-disk zip entry not supported: {name}")); }
        if method != 0 && method != 8 { return Err(format!("unsupported zip compression method {method} for {name}")); }
        if comp_size == 0xffffffff || uncomp_size == 0xffffffff || local_off == 0xffffffff { return Err("zip64 entries are not supported".into()); }
        if local_off + 30 > data.len() || data[local_off..local_off + 4] != [0x50, 0x4b, 0x03, 0x04] {
            return Err(format!("bad local header for zip entry {name}"));
        }
        let lname = zip_le16(data, local_off + 26)? as usize;
        let lextra = zip_le16(data, local_off + 28)? as usize;
        let data_off = local_off.checked_add(30 + lname + lextra).ok_or_else(|| "zip offset overflow".to_string())?;
        if data_off.checked_add(comp_size).map(|x| x > data.len()).unwrap_or(true) {
            return Err(format!("zip entry data out of bounds: {name}"));
        }
        entries.push(ZipEntry { name, method, flags, crc, comp_size, uncomp_size, local_off });
    }
    Ok(entries)
}

fn zip_entry_bytes(data: &[u8], e: &ZipEntry) -> Result<Vec<u8>, String> {
    let lname = zip_le16(data, e.local_off + 26)? as usize;
    let lextra = zip_le16(data, e.local_off + 28)? as usize;
    let start = e.local_off + 30 + lname + lextra;
    let comp = &data[start..start + e.comp_size];
    let out = if e.method == 0 {
        comp.to_vec()
    } else {
        let (out, _consumed) = inflate_raw(comp, ZIP_ENTRY_CAP)?;
        out
    };
    if out.len() != e.uncomp_size {
        return Err(format!("zip entry {} size mismatch (declared {}, actual {})", e.name, e.uncomp_size, out.len()));
    }
    if crc32_bytes(&out) != e.crc {
        return Err(format!("zip entry {} CRC mismatch", e.name));
    }
    Ok(out)
}

fn zip_input_bytes(v: &Value, node: &str) -> Result<Vec<u8>, AilError> {
    if let Some(b) = v.as_bytes_ref() { return Ok(b.to_vec()); }
    if let Some(p) = v.as_str_ref() {
        return std::fs::read(p).map_err(|e| err("E_IO", format!("read zip {p}: {e}"), node));
    }
    Err(err("E_TYPE", "zip input must be a path string or bytes", node))
}

fn b_zip_list(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("zip_list", args, 1, 1, node)?;
    let data = zip_input_bytes(&args[0], node)?;
    let entries = zip_parse(&data).map_err(|e| err("E_ZIP", format!("zip_list: {e}"), node))?;
    let out: Vec<Value> = entries.iter().map(|e| {
        map_of(vec![
            ("name", Value::str(&e.name)),
            ("size", Value::Int(e.uncomp_size as i64)),
            ("compressed_size", Value::Int(e.comp_size as i64)),
            ("method", Value::str(if e.method == 0 { "store" } else { "deflate" })),
            ("crc32", Value::Int(e.crc as i64)),
            ("is_dir", Value::Bool(e.name.ends_with('/'))),
        ])
    }).collect();
    Ok(Value::list(out))
}

fn b_zip_read(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("zip_read", args, 2, 2, node)?;
    let name = sarg("zip_read", args, 1, node)?;
    let data = zip_input_bytes(&args[0], node)?;
    let entries = zip_parse(&data).map_err(|e| err("E_ZIP", format!("zip_read: {e}"), node))?;
    let e = entries.iter().find(|e| e.name == name)
        .ok_or_else(|| err("E_ZIP", format!("zip_read: entry not found: {name}"), node))?;
    if e.name.ends_with('/') { return Err(err("E_ZIP", format!("zip_read: {name} is a directory"), node)); }
    let bytes = zip_entry_bytes(&data, e).map_err(|e| err("E_ZIP", format!("zip_read: {e}"), node))?;
    Ok(Value::bytes(bytes))
}

fn zip_safe_parts(name: &str) -> Result<Vec<&str>, String> {
    if name.is_empty() || name.starts_with('/') || name.contains('\\') || name.contains('\0') || name.contains(':') {
        return Err(format!("unsafe zip entry path: {name:?}"));
    }
    let mut parts = Vec::new();
    for p in name.split('/') {
        if p.is_empty() || p == "." { continue; }
        if p == ".." { return Err(format!("unsafe zip entry path: {name:?}")); }
        parts.push(p);
    }
    if parts.is_empty() { return Err(format!("empty zip entry path: {name:?}")); }
    Ok(parts)
}

fn b_zip_extract(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("zip_extract", args, 2, 2, node)?;
    let dest = sarg("zip_extract", args, 1, node)?;
    let data = zip_input_bytes(&args[0], node)?;
    let entries = zip_parse(&data).map_err(|e| err("E_ZIP", format!("zip_extract: {e}"), node))?;
    std::fs::create_dir_all(dest).map_err(|e| err("E_IO", format!("zip_extract: create {dest}: {e}"), node))?;
    let mut written: Vec<Value> = Vec::new();
    for e in &entries {
        let parts = zip_safe_parts(&e.name).map_err(|msg| err("E_ZIP", format!("zip_extract: {msg}"), node))?;
        let mut path = std::path::PathBuf::from(dest);
        for p in &parts { path.push(p); }
        if e.name.ends_with('/') {
            std::fs::create_dir_all(&path).map_err(|e| err("E_IO", format!("zip_extract: mkdir {}: {e}", path.display()), node))?;
        } else {
            let bytes = zip_entry_bytes(&data, e).map_err(|e| err("E_ZIP", format!("zip_extract: {e}"), node))?;
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| err("E_IO", format!("zip_extract: mkdir {}: {e}", parent.display()), node))?;
            }
            std::fs::write(&path, &bytes).map_err(|e| err("E_IO", format!("zip_extract: write {}: {e}", path.display()), node))?;
            written.push(Value::str(path.to_string_lossy().as_ref()));
        }
    }
    Ok(Value::list(written))
}

fn b_zip_create(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("zip_create", args, 2, 2, node)?;
    let path = sarg("zip_create", args, 0, node)?;
    let entries = &args[1];
    let mut prepared: Vec<(String, Vec<u8>)> = Vec::new();
    if let Some(m) = entries.as_map_ref() {
        for (k, v) in m.iter() {
            let data = if let Some(b) = v.as_bytes_ref() { b.to_vec() }
                else if let Some(s) = v.as_str_ref() { s.as_bytes().to_vec() }
                else { return Err(err("E_TYPE", format!("zip_create: entry {} must be string or bytes", k.as_str()), node)); };
            prepared.push((k.as_str().to_string(), data));
        }
    } else if let Some(list) = entries.as_list_ref() {
        for (idx, item) in list.as_slice().iter().enumerate() {
            let im = item.as_map_ref().ok_or_else(|| err("E_TYPE", format!("zip_create: entry {idx} must be a map {{name, data}}"), node))?;
            let name = im.get("name").and_then(|v| v.as_str_ref()).ok_or_else(|| err("E_TYPE", format!("zip_create: entry {idx} missing name"), node))?.to_string();
            let data = match im.get("data") {
                Some(v) if v.as_bytes_ref().is_some() => v.as_bytes_ref().unwrap().to_vec(),
                Some(v) if v.as_str_ref().is_some() => v.as_str_ref().unwrap().as_bytes().to_vec(),
                Some(v) if v.is_nil() && name.ends_with('/') => Vec::new(),
                None if name.ends_with('/') => Vec::new(),
                _ => return Err(err("E_TYPE", format!("zip_create: entry {name} data must be string or bytes"), node)),
            };
            prepared.push((name, data));
        }
    } else {
        return Err(err("E_TYPE", "zip_create: entries must be a map name->data or a list of {name, data}", node));
    }
    if prepared.len() > 65535 { return Err(err("E_ZIP", "zip_create: too many entries (max 65535)", node)); }
    let mut out: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    for (name, data) in &prepared {
        let nb = name.as_bytes();
        if nb.is_empty() || nb.len() > 65535 { return Err(err("E_ZIP", format!("zip_create: invalid entry name length: {name:?}"), node)); }
        zip_safe_parts(name).map_err(|m| err("E_ZIP", format!("zip_create: {m}"), node))?;
        let raw_size = u32::try_from(data.len()).map_err(|_| err("E_ZIP", format!("zip_create: entry {name} exceeds 4 GiB"), node))?;
        // Compress with the raw DEFLATE payload from zlib when available; fall back to store.
        let deflated: Option<Vec<u8>> = zlib_compress_bytes_raw(data, node).ok().and_then(|z| {
            if z.len() >= 6 { Some(z[2..z.len() - 4].to_vec()) } else { None }
        });
        let (method, comp): (u16, Vec<u8>) = match deflated {
            Some(d) if d.len() < data.len() => (8, d),
            _ => (0, data.clone()),
        };
        let csize = u32::try_from(comp.len()).map_err(|_| err("E_ZIP", format!("zip_create: entry {name} compressed size exceeds 4 GiB"), node))?;
        let local_off = u32::try_from(out.len()).map_err(|_| err("E_ZIP", "zip_create: archive exceeds 4 GiB (zip64 not supported)", node))?;
        let crc = crc32_bytes(data);
        let flags: u16 = 0x0800; // UTF-8 names
        out.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04]);
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&flags.to_le_bytes());
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&csize.to_le_bytes());
        out.extend_from_slice(&raw_size.to_le_bytes());
        out.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(nb);
        out.extend_from_slice(&comp);
        central.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02]);
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&flags.to_le_bytes());
        central.extend_from_slice(&method.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&csize.to_le_bytes());
        central.extend_from_slice(&raw_size.to_le_bytes());
        central.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&local_off.to_le_bytes());
        central.extend_from_slice(nb);
    }
    let cd_off = u32::try_from(out.len()).map_err(|_| err("E_ZIP", "zip_create: archive exceeds 4 GiB (zip64 not supported)", node))?;
    let cd_size = u32::try_from(central.len()).map_err(|_| err("E_ZIP", "zip_create: central directory too large", node))?;
    out.extend_from_slice(&central);
    if out.len() > 0xffff_ffff { return Err(err("E_ZIP", "zip_create: archive exceeds 4 GiB (zip64 not supported)", node)); }
    let n = prepared.len() as u16;
    out.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06]);
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&n.to_le_bytes());
    out.extend_from_slice(&n.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_off.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    if let Some(parent) = std::path::Path::new(path).parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| err("E_IO", format!("zip_create: mkdir {}: {e}", parent.display()), node))?;
        }
    }
    std::fs::write(path, &out).map_err(|e| err("E_IO", format!("zip_create: write {path}: {e}"), node))?;
    Ok(Value::str(path))
}

fn zlib_compress_bytes_raw(src: &[u8], node: &str) -> Result<Vec<u8>, AilError> {
    let Some(api) = ZLIB_API.get_or_init(load_zlib_api) else {
        return Ok(pure_zlib_compress(src));
    };
    let bound = unsafe { (api.compress_bound)(src.len() as CULong) } as usize;
    let mut out = vec![0u8; bound.max(16)];
    let mut out_len = out.len() as CULong;
    let rc = unsafe { (api.compress2)(out.as_mut_ptr(), &mut out_len, src.as_ptr(), src.len() as CULong, 6) };
    if rc != 0 { return Err(err("E_ZLIB", format!("zlib_compress failed (rc {rc})"), node)); }
    out.truncate(out_len as usize);
    Ok(out)
}

fn zlib_decompress_bytes_raw(src: &[u8], node: &str) -> Result<Vec<u8>, AilError> {
    let Some(api) = ZLIB_API.get_or_init(load_zlib_api) else {
        return pure_zlib_decompress(src, 128 * 1024 * 1024).map_err(|e| err("E_ZLIB", format!("zlib_decompress: {e}"), node));
    };
    let mut cap = (src.len().saturating_mul(4)).max(256).min(64 * 1024 * 1024);
    loop {
        let mut out = vec![0u8; cap];
        let mut out_len = cap as CULong;
        let rc = unsafe { (api.uncompress)(out.as_mut_ptr(), &mut out_len, src.as_ptr(), src.len() as CULong) };
        if rc == 0 { out.truncate(out_len as usize); return Ok(out); }
        if rc == -5 && cap < 256 * 1024 * 1024 { cap = cap.saturating_mul(4); continue; }
        return Err(err("E_ZLIB", format!("zlib_decompress failed (rc {rc})"), node));
    }
}

fn b_zlib_compress(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("zlib_compress", args, 1, 1, node)?;
    let src = bytes_arg("zlib_compress", args, 0, node)?;
    Ok(Value::str(b64_encode_bytes(&zlib_compress_bytes_raw(src, node)?)))
}

fn b_zlib_compress_bytes(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("zlib_compress_bytes", args, 1, 1, node)?;
    let src = bytes_arg("zlib_compress_bytes", args, 0, node)?;
    Ok(Value::bytes(zlib_compress_bytes_raw(src, node)?))
}

fn b_zlib_decompress_bytes(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("zlib_decompress_bytes", args, 1, 1, node)?;
    let src = bytes_only_arg("zlib_decompress_bytes", args, 0, node)?;
    Ok(Value::bytes(zlib_decompress_bytes_raw(src, node)?))
}

fn b_zlib_decompress(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("zlib_decompress", args, 1, 1, node)?;
    let b64 = sarg("zlib_decompress", args, 0, node)?;
    let src = b64_decode_bytes(b64).map_err(|e| err("E_ZLIB", format!("zlib_decompress: invalid base64: {e}"), node))?;
    let out = zlib_decompress_bytes_raw(&src, node)?;
    let text = String::from_utf8(out).map_err(|_| err("E_ZLIB", "zlib_decompress: result is not valid UTF-8 (use zlib_decompress_bytes)", node))?;
    Ok(Value::str(text))
}

fn gzip_temp_path() -> std::path::PathBuf {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    std::env::temp_dir().join(format!("ail2_gzip_{}_{}.gz", std::process::id(), stamp))
}

fn gzip_compress_raw(data: &[u8], node: &str) -> Result<Vec<u8>, AilError> {
    use std::ffi::CString;
    let Some(api) = ZLIB_API.get_or_init(load_zlib_api) else {
        return Ok(pure_gzip_compress(data));
    };
    let path = gzip_temp_path();
    let cpath = CString::new(path.to_string_lossy().as_bytes()).map_err(|_| err("E_ZLIB", "gzip: invalid temp path", node))?;
    let f = unsafe { (api.gzopen)(cpath.as_ptr(), b"wb\0".as_ptr() as *const std::ffi::c_char) };
    if f.is_null() { return Err(err("E_ZLIB", format!("gzip: gzopen failed for {}", path.display()), node)); }
    let mut written = 0usize;
    let mut failed = false;
    while written < data.len() {
        let chunk = (data.len() - written).min(1 << 30);
        let rc = unsafe { (api.gzwrite)(f, data[written..].as_ptr() as *const std::ffi::c_void, chunk as std::ffi::c_uint) };
        if rc <= 0 { failed = true; break; }
        written += rc as usize;
    }
    let close_rc = unsafe { (api.gzclose)(f) };
    if failed || close_rc != 0 {
        let _ = std::fs::remove_file(&path);
        return Err(err("E_ZLIB", "gzip: gzwrite/gzclose failed", node));
    }
    let out = std::fs::read(&path).map_err(|e| { let _ = std::fs::remove_file(&path); err("E_ZLIB", format!("gzip: read temp output: {e}"), node) })?;
    let _ = std::fs::remove_file(&path);
    Ok(out)
}

fn gzip_decompress_raw(data: &[u8], node: &str) -> Result<Vec<u8>, AilError> {
    use std::ffi::CString;
    let Some(api) = ZLIB_API.get_or_init(load_zlib_api) else {
        return pure_gzip_decompress(data, 128 * 1024 * 1024).map_err(|e| err("E_ZLIB", format!("gzip_decompress: {e}"), node));
    };
    let path = gzip_temp_path();
    std::fs::write(&path, data).map_err(|e| err("E_ZLIB", format!("gzip: write temp input: {e}"), node))?;
    let cpath = CString::new(path.to_string_lossy().as_bytes()).map_err(|_| { let _ = std::fs::remove_file(&path); err("E_ZLIB", "gzip: invalid temp path", node) })?;
    let f = unsafe { (api.gzopen)(cpath.as_ptr(), b"rb\0".as_ptr() as *const std::ffi::c_char) };
    if f.is_null() { let _ = std::fs::remove_file(&path); return Err(err("E_ZLIB", format!("gzip: gzopen failed for {}", path.display()), node)); }
    let mut out: Vec<u8> = Vec::new();
    let mut buf = [0u8; 16384];
    loop {
        let rc = unsafe { (api.gzread)(f, buf.as_mut_ptr() as *mut std::ffi::c_void, buf.len() as std::ffi::c_uint) };
        if rc < 0 {
            unsafe { (api.gzclose)(f); }
            let _ = std::fs::remove_file(&path);
            return Err(err("E_ZLIB", "gzip: gzread failed (corrupt gzip data?)", node));
        }
        if rc == 0 { break; }
        if out.len() + rc as usize > 128 * 1024 * 1024 {
            unsafe { (api.gzclose)(f); }
            let _ = std::fs::remove_file(&path);
            return Err(err("E_ZLIB", "gzip: decompressed data exceeds 128 MiB limit", node));
        }
        out.extend_from_slice(&buf[..rc as usize]);
    }
    unsafe { (api.gzclose)(f); }
    let _ = std::fs::remove_file(&path);
    Ok(out)
}

fn b_gzip_compress_bytes(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("gzip_compress_bytes", args, 1, 1, node)?;
    let src = bytes_arg("gzip_compress_bytes", args, 0, node)?;
    Ok(Value::bytes(gzip_compress_raw(src, node)?))
}

fn b_gzip_decompress_bytes(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("gzip_decompress_bytes", args, 1, 1, node)?;
    let src = bytes_only_arg("gzip_decompress_bytes", args, 0, node)?;
    Ok(Value::bytes(gzip_decompress_raw(src, node)?))
}

fn b_gzip_compress(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("gzip_compress", args, 1, 1, node)?;
    let src = bytes_arg("gzip_compress", args, 0, node)?;
    let gz = gzip_compress_raw(src, node)?;
    Ok(Value::str(b64_encode_bytes(&gz)))
}

fn b_gzip_decompress(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("gzip_decompress", args, 1, 1, node)?;
    let b64 = sarg("gzip_decompress", args, 0, node)?;
    let src = b64_decode_bytes(b64).map_err(|e| err("E_ZLIB", format!("gzip_decompress: invalid base64: {e}"), node))?;
    let out = gzip_decompress_raw(&src, node)?;
    let text = String::from_utf8(out).map_err(|_| err("E_ZLIB", "gzip_decompress: result is not valid UTF-8 (use gzip_decompress_bytes)", node))?;
    Ok(Value::str(text))
}

// ---------------- HTML / XML helpers ----------------

fn html_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let cs: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < cs.len() {
        if cs[i] == '&' {
            if let Some(rel) = cs[i..].iter().position(|c| *c == ';') {
                if rel > 0 && rel <= 12 {
                    let ent: String = cs[i + 1..i + rel].iter().collect();
                    let repl: Option<String> = match ent.as_str() {
                        "amp" => Some("&".into()), "lt" => Some("<".into()), "gt" => Some(">".into()),
                        "quot" => Some("\"".into()), "apos" | "#39" => Some("'".into()),
                        "nbsp" => Some(" ".into()), "ndash" => Some("–".into()), "mdash" => Some("—".into()),
                        _ if ent.starts_with("#x") || ent.starts_with("#X") => u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32).map(|c| c.to_string()),
                        _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32).map(|c| c.to_string()),
                        _ => None,
                    };
                    if let Some(r) = repl { out.push_str(&r); i += rel + 1; continue; }
                }
            }
        }
        out.push(cs[i]); i += 1;
    }
    out
}

fn b_html_escape(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("html_escape", args, 1, 1, node)?;
    let s = sarg("html_escape", args, 0, node)?;
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"), '<' => out.push_str("&lt;"), '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"), '\'' => out.push_str("&#39;"), _ => out.push(c),
        }
    }
    Ok(Value::str(out))
}

fn b_html_unescape(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("html_unescape", args, 1, 1, node)?;
    Ok(Value::str(html_entities(sarg("html_unescape", args, 0, node)?)))
}

fn strip_html_tags(html: &str) -> String {
    let cs: Vec<char> = html.chars().collect();
    let mut out = String::new();
    let mut i = 0usize;
    let mut skip_until: Option<&'static str> = None;
    while i < cs.len() {
        if let Some(endtag) = skip_until {
            // find case-insensitive </script> or </style>
            let rest: String = cs[i..].iter().collect::<String>().to_ascii_lowercase();
            if let Some(pos) = rest.find(endtag) {
                let skip_chars = rest[..pos].chars().count() + endtag.chars().count();
                i += skip_chars;
                skip_until = None;
                continue;
            } else { break; }
        }
        if cs[i] == '<' {
            // detect script/style open
            let rest: String = cs[i..].iter().take(16).collect::<String>().to_ascii_lowercase();
            if rest.starts_with("<script") { skip_until = Some("</script>"); i += 1; continue; }
            if rest.starts_with("<style") { skip_until = Some("</style>"); i += 1; continue; }
            // skip comment <!-- ... -->
            if rest.starts_with("<!--") {
                let full: String = cs[i..].iter().collect();
                if let Some(p) = full.find("-->") { i += full[..p + 3].chars().count(); continue; }
                else { break; }
            }
            let mut j = i + 1;
            let mut quote: Option<char> = None;
            while j < cs.len() {
                let c = cs[j];
                if let Some(q) = quote { if c == q { quote = None; } }
                else if c == '"' || c == '\'' { quote = Some(c); }
                else if c == '>' { j += 1; break; }
                j += 1;
            }
            out.push(' ');
            i = j;
        } else {
            out.push(cs[i]); i += 1;
        }
    }
    let decoded = html_entities(&out);
    let mut norm = String::new();
    let mut last_space = false;
    for c in decoded.chars() {
        if c.is_whitespace() { if !last_space { norm.push(' '); last_space = true; } }
        else { norm.push(c); last_space = false; }
    }
    norm.trim().to_string()
}

fn b_html_text(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("html_text", args, 1, 1, node)?;
    Ok(Value::str(strip_html_tags(sarg("html_text", args, 0, node)?)))
}

fn html_attr_values(html: &str, attr: &str) -> Vec<String> {
    let lower: Vec<char> = html.to_ascii_lowercase().chars().collect();
    let cs: Vec<char> = html.chars().collect();
    let needle: Vec<char> = attr.to_ascii_lowercase().chars().collect();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + needle.len() < cs.len() {
        if lower[i..i + needle.len()] == needle[..] && (i == 0 || !(lower[i-1].is_alphanumeric() || lower[i-1] == '_' || lower[i-1] == '-')) {
            let mut j = i + needle.len();
            while j < cs.len() && cs[j].is_whitespace() { j += 1; }
            if j < cs.len() && cs[j] == '=' {
                j += 1;
                while j < cs.len() && cs[j].is_whitespace() { j += 1; }
                if j < cs.len() && (cs[j] == '"' || cs[j] == '\'') {
                    let q = cs[j]; j += 1;
                    let mut val = String::new();
                    while j < cs.len() && cs[j] != q { val.push(cs[j]); j += 1; }
                    out.push(html_entities(&val));
                    i = j + 1;
                    continue;
                } else {
                    let mut val = String::new();
                    while j < cs.len() && !cs[j].is_whitespace() && cs[j] != '>' { val.push(cs[j]); j += 1; }
                    out.push(html_entities(&val));
                    i = j;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

fn b_html_links(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("html_links", args, 1, 1, node)?;
    let html = sarg("html_links", args, 0, node)?;
    Ok(str_list(html_attr_values(html, "href")))
}

// ---------------- Built-in TLS client (runtime dynamic OpenSSL) ----------------
// https:// uses libssl/libcrypto loaded at runtime via dlopen/LoadLibraryA
// (no Cargo dependency, no external process). If OpenSSL is unavailable the
// HTTP layer falls back to curl (preserving the old behavior). Certificate
// and hostname verification are on by default; `verify_tls: false` disables
// them explicitly for local/self-signed endpoints.

struct OpenSslApi {
    client_method: unsafe extern "C" fn() -> *const std::ffi::c_void,
    server_method: Option<unsafe extern "C" fn() -> *const std::ffi::c_void>,
    use_certificate_file: Option<unsafe extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_char, std::ffi::c_int) -> std::ffi::c_int>,
    use_privatekey_file: Option<unsafe extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_char, std::ffi::c_int) -> std::ffi::c_int>,
    check_privatekey: Option<unsafe extern "C" fn(*mut std::ffi::c_void) -> std::ffi::c_int>,
    accept: Option<unsafe extern "C" fn(*mut std::ffi::c_void) -> std::ffi::c_int>,
    ctx_new: unsafe extern "C" fn(*const std::ffi::c_void) -> *mut std::ffi::c_void,
    ctx_free: unsafe extern "C" fn(*mut std::ffi::c_void),
    ctx_set_verify: unsafe extern "C" fn(*mut std::ffi::c_void, std::ffi::c_int, *const std::ffi::c_void),
    ctx_set_verify_depth: unsafe extern "C" fn(*mut std::ffi::c_void, std::ffi::c_int),
    ctx_set_default_verify_paths: unsafe extern "C" fn(*mut std::ffi::c_void) -> std::ffi::c_int,
    ctx_load_verify_locations: Option<unsafe extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_char, *const std::ffi::c_char) -> std::ffi::c_int>,
    ssl_new: unsafe extern "C" fn(*mut std::ffi::c_void) -> *mut std::ffi::c_void,
    ssl_free: unsafe extern "C" fn(*mut std::ffi::c_void),
    set_fd: unsafe extern "C" fn(*mut std::ffi::c_void, std::ffi::c_int) -> std::ffi::c_int,
    ctrl: Option<unsafe extern "C" fn(*mut std::ffi::c_void, std::ffi::c_int, std::ffi::c_long, *mut std::ffi::c_void) -> std::ffi::c_long>,
    set_tlsext_host_name: Option<unsafe extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_char) -> std::ffi::c_int>,
    set1_host: Option<unsafe extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_char) -> std::ffi::c_int>,
    get0_param: Option<unsafe extern "C" fn(*mut std::ffi::c_void) -> *mut std::ffi::c_void>,
    connect: unsafe extern "C" fn(*mut std::ffi::c_void) -> std::ffi::c_int,
    get_error: unsafe extern "C" fn(*mut std::ffi::c_void, std::ffi::c_int) -> std::ffi::c_int,
    read: unsafe extern "C" fn(*mut std::ffi::c_void, *mut std::ffi::c_void, std::ffi::c_int) -> std::ffi::c_int,
    write: unsafe extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_void, std::ffi::c_int) -> std::ffi::c_int,
    shutdown: Option<unsafe extern "C" fn(*mut std::ffi::c_void) -> std::ffi::c_int>,
    get_verify_result: unsafe extern "C" fn(*mut std::ffi::c_void) -> std::ffi::c_long,
    err_get_error: Option<unsafe extern "C" fn() -> std::ffi::c_ulong>,
    err_error_string_n: Option<unsafe extern "C" fn(std::ffi::c_ulong, *mut std::ffi::c_char, usize)>,
    ip_set1_asc: Option<unsafe extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_char) -> std::ffi::c_int>,
}

static OPENSSL_API: OnceLock<Option<OpenSslApi>> = OnceLock::new();

fn load_openssl_api() -> Option<OpenSslApi> {
    let ssl_names: &[&[u8]] = if cfg!(target_os = "macos") {
        &[b"libssl.3.dylib\0", b"libssl.1.1.dylib\0", b"libssl.dylib\0"]
    } else if cfg!(windows) {
        &[b"libssl-3-x64.dll\0", b"libssl-3.dll\0", b"libssl-1_1-x64.dll\0", b"libssl.dll\0", b"ssleay32.dll\0"]
    } else {
        &[b"libssl.so.3\0", b"libssl.so.1.1\0", b"libssl.so\0"]
    };
    let crypto_names: &[&[u8]] = if cfg!(target_os = "macos") {
        &[b"libcrypto.3.dylib\0", b"libcrypto.1.1.dylib\0", b"libcrypto.dylib\0"]
    } else if cfg!(windows) {
        &[b"libcrypto-3-x64.dll\0", b"libcrypto-3.dll\0", b"libcrypto-1_1-x64.dll\0", b"libcrypto.dll\0", b"libeay32.dll\0"]
    } else {
        &[b"libcrypto.so.3\0", b"libcrypto.so.1.1\0", b"libcrypto.so\0"]
    };
    let ssl_h = dyn_open_names(ssl_names)?;
    let crypto_h = dyn_open_names(crypto_names).unwrap_or(ssl_h);
    unsafe fn sym<T: Copy>(h: usize, name: &str) -> Option<T> {
        let p = dyn_sym(h, name)? as *const ();
        if std::mem::size_of::<T>() != std::mem::size_of::<*const ()>() { return None; }
        Some(std::mem::transmute_copy::<*const (), T>(&p))
    }
    unsafe fn sym_any<T: Copy>(a: usize, b: usize, name: &str) -> Option<T> {
        sym(a, name).or_else(|| sym(b, name))
    }
    unsafe {
        let client_method = sym_any(ssl_h, crypto_h, "TLS_client_method")
            .or_else(|| sym_any(ssl_h, crypto_h, "SSLv23_client_method"))?;
        Some(OpenSslApi {
            client_method,
            server_method: sym_any(ssl_h, crypto_h, "TLS_server_method"),
            use_certificate_file: sym(ssl_h, "SSL_CTX_use_certificate_file"),
            use_privatekey_file: sym(ssl_h, "SSL_CTX_use_PrivateKey_file"),
            check_privatekey: sym(ssl_h, "SSL_CTX_check_private_key"),
            accept: sym(ssl_h, "SSL_accept"),
            ctx_new: sym(ssl_h, "SSL_CTX_new")?,
            ctx_free: sym(ssl_h, "SSL_CTX_free")?,
            ctx_set_verify: sym(ssl_h, "SSL_CTX_set_verify")?,
            ctx_set_verify_depth: sym(ssl_h, "SSL_CTX_set_verify_depth")?,
            ctx_set_default_verify_paths: sym(ssl_h, "SSL_CTX_set_default_verify_paths")?,
            ctx_load_verify_locations: sym(ssl_h, "SSL_CTX_load_verify_locations"),
            ssl_new: sym(ssl_h, "SSL_new")?,
            ssl_free: sym(ssl_h, "SSL_free")?,
            set_fd: sym(ssl_h, "SSL_set_fd")?,
            ctrl: sym(ssl_h, "SSL_ctrl"),
            set_tlsext_host_name: sym(ssl_h, "SSL_set_tlsext_host_name"),
            set1_host: sym_any(ssl_h, crypto_h, "SSL_set1_host"),
            get0_param: sym(ssl_h, "SSL_get0_param"),
            connect: sym(ssl_h, "SSL_connect")?,
            get_error: sym(ssl_h, "SSL_get_error")?,
            read: sym(ssl_h, "SSL_read")?,
            write: sym(ssl_h, "SSL_write")?,
            shutdown: sym(ssl_h, "SSL_shutdown"),
            get_verify_result: sym(ssl_h, "SSL_get_verify_result")?,
            err_get_error: sym_any(ssl_h, crypto_h, "ERR_get_error"),
            err_error_string_n: sym_any(ssl_h, crypto_h, "ERR_error_string_n"),
            ip_set1_asc: sym_any(ssl_h, crypto_h, "X509_VERIFY_PARAM_set1_ip_asc"),
        })
    }
}

fn openssl_api() -> Option<&'static OpenSslApi> {
    OPENSSL_API.get_or_init(load_openssl_api).as_ref()
}

fn tls_error_detail(api: &OpenSslApi, prefix: &str) -> String {
    let mut msgs: Vec<String> = Vec::new();
    if let (Some(get), Some(fmt)) = (api.err_get_error, api.err_error_string_n) {
        for _ in 0..4 {
            let e = unsafe { get() };
            if e == 0 { break; }
            let mut buf = [0i8; 256];
            unsafe { fmt(e, buf.as_mut_ptr(), buf.len()); }
            let cs = unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()) };
            msgs.push(cs.to_string_lossy().into_owned());
        }
    }
    if msgs.is_empty() { prefix.to_string() } else { format!("{prefix}: {}", msgs.join("; ")) }
}

#[derive(Clone)]
struct TlsOptions {
    verify: bool,
    ca_file: Option<String>,
    ca_path: Option<String>,
    cert_file: Option<String>,
    key_file: Option<String>,
}

impl Default for TlsOptions {
    fn default() -> Self { TlsOptions { verify: true, ca_file: None, ca_path: None, cert_file: None, key_file: None } }
}

fn tls_opts_from(m: Option<&crate::value::MapData>) -> TlsOptions {
    let verify = m.and_then(|m| m.get("verify_tls")).and_then(|v| v.as_bool()).unwrap_or(true);
    let get = |k: &str| -> Option<String> { m.and_then(|m| m.get(k)).and_then(|v| v.as_str_ref()).map(|s| s.to_string()) };
    TlsOptions { verify, ca_file: get("ca_file"), ca_path: get("ca_path"), cert_file: get("cert_file"), key_file: get("key_file") }
}

struct TlsStream {
    ssl: *mut std::ffi::c_void,
    ctx: *mut std::ffi::c_void,
    owns_ctx: bool,
    _tcp: std::net::TcpStream,
    api: &'static OpenSslApi,
    timeout: std::time::Duration,
}

impl TlsStream {
    fn set_poll_timeout(&mut self, d: std::time::Duration) {
        self.timeout = d;
        let _ = self._tcp.set_read_timeout(Some(d));
        let _ = self._tcp.set_write_timeout(Some(d));
    }
}

impl Drop for TlsStream {
    fn drop(&mut self) {
        unsafe {
            if let Some(sd) = self.api.shutdown { let _ = sd(self.ssl); }
            (self.api.ssl_free)(self.ssl);
            if self.owns_ctx && !self.ctx.is_null() { (self.api.ctx_free)(self.ctx); }
        }
    }
}

fn tls_load_cert_key(api: &OpenSslApi, ctx: *mut std::ffi::c_void, cert_file: &str, key_file: &str) -> Result<(), String> {
    use std::ffi::CString;
    let cf = CString::new(cert_file).map_err(|_| "tls: invalid cert_file path".to_string())?;
    let kf = CString::new(key_file).map_err(|_| "tls: invalid key_file path".to_string())?;
    let use_cert = api.use_certificate_file.ok_or_else(|| "tls: SSL_CTX_use_certificate_file unavailable".to_string())?;
    let use_key = api.use_privatekey_file.ok_or_else(|| "tls: SSL_CTX_use_PrivateKey_file unavailable".to_string())?;
    let check = api.check_privatekey.ok_or_else(|| "tls: SSL_CTX_check_private_key unavailable".to_string())?;
    // SSL_FILETYPE_PEM = 1
    if unsafe { use_cert(ctx, cf.as_ptr(), 1) } != 1 { return Err(tls_error_detail(api, "tls: loading certificate file failed")); }
    if unsafe { use_key(ctx, kf.as_ptr(), 1) } != 1 { return Err(tls_error_detail(api, "tls: loading private key file failed")); }
    if unsafe { check(ctx) } != 1 { return Err(tls_error_detail(api, "tls: certificate and private key do not match")); }
    Ok(())
}

fn tls_connect(tcp: std::net::TcpStream, host: &str, tls: &TlsOptions, timeout_s: i64) -> Result<TlsStream, String> {
    use std::ffi::{CString, c_void};
    let api = openssl_api().ok_or_else(|| "tls: OpenSSL libssl not found".to_string())?;
    let verify = tls.verify;
    let ca_file = tls.ca_file.as_deref();
    let ca_path = tls.ca_path.as_deref();
    let method = unsafe { (api.client_method)() };
    let ctx = unsafe { (api.ctx_new)(method) };
    if ctx.is_null() { return Err(tls_error_detail(api, "tls: SSL_CTX_new failed")); }
    let cleanup_ctx = |ctx: *mut c_void| { unsafe { (api.ctx_free)(ctx); } };
    if let Some(cf) = tls.cert_file.as_deref() {
        let kf = match tls.key_file.as_deref() { Some(k) => k, None => { cleanup_ctx(ctx); return Err("tls: cert_file requires key_file".into()); } };
        if let Err(e) = tls_load_cert_key(api, ctx, cf, kf) { cleanup_ctx(ctx); return Err(e); }
    } else if tls.key_file.is_some() {
        cleanup_ctx(ctx);
        return Err("tls: key_file requires cert_file".into());
    }
    if verify {
        unsafe { (api.ctx_set_verify)(ctx, 1, std::ptr::null()); (api.ctx_set_verify_depth)(ctx, 10); }
        let env_set = std::env::var("SSL_CERT_FILE").is_ok() || std::env::var("SSL_CERT_DIR").is_ok();
        let rc = if ca_file.is_some() || ca_path.is_some() {
            match api.ctx_load_verify_locations {
                Some(f) => {
                    let cf = match ca_file { Some(p) => Some(CString::new(p).map_err(|_| "tls: invalid ca_file path".to_string())?), None => None };
                    let cp = match ca_path { Some(p) => Some(CString::new(p).map_err(|_| "tls: invalid ca_path".to_string())?), None => None };
                    unsafe { f(ctx, cf.as_ref().map(|s| s.as_ptr()).unwrap_or(std::ptr::null()), cp.as_ref().map(|s| s.as_ptr()).unwrap_or(std::ptr::null())) }
                }
                None => { cleanup_ctx(ctx); return Err("tls: ca_file/ca_path requested but SSL_CTX_load_verify_locations unavailable".into()); }
            }
        } else {
            let rc = unsafe { (api.ctx_set_default_verify_paths)(ctx) };
            let _ = env_set;
            rc
        };
        if rc != 1 {
            cleanup_ctx(ctx);
            return Err(tls_error_detail(api, "tls: loading CA trust store failed"));
        }
    } else {
        unsafe { (api.ctx_set_verify)(ctx, 0, std::ptr::null()); }
    }
    let ssl = unsafe { (api.ssl_new)(ctx) };
    if ssl.is_null() {
        cleanup_ctx(ctx);
        return Err(tls_error_detail(api, "tls: SSL_new failed"));
    }
    let cleanup_ssl = |ssl: *mut c_void, ctx: *mut c_void| { unsafe { (api.ssl_free)(ssl); (api.ctx_free)(ctx); } };
    #[cfg(unix)]
    let fd = {
        use std::os::unix::io::AsRawFd;
        tcp.as_raw_fd()
    };
    #[cfg(windows)]
    let fd = {
        use std::os::windows::io::AsRawSocket;
        tcp.as_raw_socket() as std::ffi::c_int
    };
    #[cfg(not(any(unix, windows)))]
    let fd = -1i32;
    if unsafe { (api.set_fd)(ssl, fd as std::ffi::c_int) } != 1 {
        cleanup_ssl(ssl, ctx);
        return Err(tls_error_detail(api, "tls: SSL_set_fd failed"));
    }
    let c_host = match CString::new(host) { Ok(c) => c, Err(_) => { cleanup_ssl(ssl, ctx); return Err("tls: invalid host name".into()); } };
    let is_ip = host.parse::<std::net::IpAddr>().is_ok();
    // SNI for DNS names (skip for IP literals).
    if !is_ip {
        let sni_rc = if let Some(f) = api.set_tlsext_host_name {
            unsafe { f(ssl, c_host.as_ptr()) }
        } else if cfg!(target_arch = "x86_64") || cfg!(windows) {
            match api.ctrl {
                Some(ctrl) => unsafe { ctrl(ssl, 55 /* SSL_CTRL_SET_TLSEXT_HOSTNAME */, 0, c_host.as_ptr() as *mut c_void) as std::ffi::c_int },
                None => 0,
            }
        } else { 1 };
        if sni_rc != 1 {
            let msg = tls_error_detail(api, "tls: setting SNI failed");
            cleanup_ssl(ssl, ctx);
            return Err(msg);
        }
    }
    if verify {
        if is_ip {
            let ok = match (api.get0_param, api.ip_set1_asc) {
                (Some(getp), Some(setip)) => unsafe { setip(getp(ssl), c_host.as_ptr()) == 1 },
                _ => false,
            };
            if !ok {
                cleanup_ssl(ssl, ctx);
                return Err("tls: IP hostname verification unavailable".into());
            }
        } else {
            let ok = match api.set1_host {
                Some(f) => unsafe { f(ssl, c_host.as_ptr()) == 1 },
                None => false,
            };
            if !ok {
                cleanup_ssl(ssl, ctx);
                return Err("tls: hostname verification unavailable".into());
            }
        }
    }
    let rc = unsafe { (api.connect)(ssl) };
    if rc != 1 {
        let msg = tls_error_detail(api, &format!("tls: handshake failed (ssl error {})", unsafe { (api.get_error)(ssl, rc) }));
        cleanup_ssl(ssl, ctx);
        return Err(msg);
    }
    if verify {
        let vr = unsafe { (api.get_verify_result)(ssl) };
        if vr != 0 {
            let msg = tls_error_detail(api, &format!("tls: certificate verification failed (code {vr})"));
            cleanup_ssl(ssl, ctx);
            return Err(msg);
        }
    }
    Ok(TlsStream { ssl, ctx, owns_ctx: true, _tcp: tcp, api, timeout: std::time::Duration::from_secs(timeout_s.max(1) as u64) })
}

struct TlsServerCtx {
    ctx: *mut std::ffi::c_void,
    api: &'static OpenSslApi,
}
unsafe impl Send for TlsServerCtx {}
unsafe impl Sync for TlsServerCtx {}
impl Drop for TlsServerCtx {
    fn drop(&mut self) { unsafe { (self.api.ctx_free)(self.ctx); } }
}

fn tls_server_ctx_create(cert_file: &str, key_file: &str, client_ca: Option<&str>) -> Result<TlsServerCtx, String> {
    use std::ffi::{CString, c_void};
    let api = openssl_api().ok_or_else(|| "tls: OpenSSL libssl not found".to_string())?;
    let method = unsafe { (api.server_method.ok_or_else(|| "tls: TLS_server_method unavailable".to_string())?)() };
    let ctx = unsafe { (api.ctx_new)(method) };
    if ctx.is_null() { return Err(tls_error_detail(api, "tls: SSL_CTX_new failed")); }
    let fail = |e: String| -> Result<TlsServerCtx, String> { unsafe { (api.ctx_free)(ctx); } Err(e) };
    if let Err(e) = tls_load_cert_key(api, ctx, cert_file, key_file) { return fail(e); }
    if let Some(ca) = client_ca {
        unsafe { (api.ctx_set_verify)(ctx, 3 /* PEER | FAIL_IF_NO_PEER_CERT */, std::ptr::null()); (api.ctx_set_verify_depth)(ctx, 10); }
        let load = match api.ctx_load_verify_locations { Some(f) => f, None => return fail("tls: client CA loading unavailable".into()) };
        let cf = match CString::new(ca) { Ok(c) => c, Err(_) => return fail("tls: invalid tls_client_ca path".into()) };
        if unsafe { load(ctx, cf.as_ptr(), std::ptr::null()) } != 1 { return fail(tls_error_detail(api, "tls: loading client CA failed")); }
    } else {
        unsafe { (api.ctx_set_verify)(ctx, 0, std::ptr::null()); }
    }
    Ok(TlsServerCtx { ctx, api })
}

fn tls_accept(server: &TlsServerCtx, tcp: std::net::TcpStream, timeout_ms: i64) -> Result<TlsStream, String> {
    use std::ffi::c_void;
    let api = server.api;
    let ssl = unsafe { (api.ssl_new)(server.ctx) };
    if ssl.is_null() { return Err(tls_error_detail(api, "tls: SSL_new failed")); }
    #[cfg(unix)]
    let fd = { use std::os::unix::io::AsRawFd; tcp.as_raw_fd() };
    #[cfg(windows)]
    let fd = { use std::os::windows::io::AsRawSocket; tcp.as_raw_socket() as std::ffi::c_int };
    #[cfg(not(any(unix, windows)))]
    let fd = -1i32;
    if unsafe { (api.set_fd)(ssl, fd as std::ffi::c_int) } != 1 {
        unsafe { (api.ssl_free)(ssl); }
        return Err(tls_error_detail(api, "tls: SSL_set_fd failed"));
    }
    let accept = match api.accept { Some(f) => f, None => { unsafe { (api.ssl_free)(ssl); } return Err("tls: SSL_accept unavailable".into()); } };
    let rc = unsafe { accept(ssl) };
    if rc != 1 {
        let msg = tls_error_detail(api, &format!("tls: server handshake failed (ssl error {})", unsafe { (api.get_error)(ssl, rc) }));
        unsafe { (api.ssl_free)(ssl); }
        return Err(msg);
    }
    Ok(TlsStream { ssl, ctx: std::ptr::null_mut(), owns_ctx: false, _tcp: tcp, api, timeout: std::time::Duration::from_millis(timeout_ms.max(1) as u64) })
}

impl std::io::Read for TlsStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        use std::io::{Error, ErrorKind};
        let start = std::time::Instant::now();
        let len = buf.len().min(i32::MAX as usize) as std::ffi::c_int;
        loop {
            let rc = unsafe { (self.api.read)(self.ssl, buf.as_mut_ptr() as *mut std::ffi::c_void, len) };
            if rc > 0 { return Ok(rc as usize); }
            let err = unsafe { (self.api.get_error)(self.ssl, rc) };
            match err {
                2 | 3 => {
                    let os = std::io::Error::last_os_error();
                    if matches!(os.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) { return Err(os); }
                    if start.elapsed() >= self.timeout { return Err(Error::new(ErrorKind::TimedOut, "TLS read timed out")); }
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                6 => return Ok(0),
                5 => {
                    if rc == 0 { return Ok(0); }
                    let os = std::io::Error::last_os_error();
                    if matches!(os.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) { return Err(os); }
                    let msg = tls_error_detail(self.api, "TLS syscall error");
                    return Err(Error::new(ErrorKind::UnexpectedEof, msg));
                }
                _ => {
                    let msg = tls_error_detail(self.api, &format!("TLS read failed (ssl error {err})"));
                    return Err(Error::new(ErrorKind::Other, msg));
                }
            }
        }
    }
}

impl std::io::Write for TlsStream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        use std::io::{Error, ErrorKind};
        let start = std::time::Instant::now();
        let len = buf.len().min(i32::MAX as usize) as std::ffi::c_int;
        loop {
            let rc = unsafe { (self.api.write)(self.ssl, buf.as_ptr() as *const std::ffi::c_void, len) };
            if rc > 0 { return Ok(rc as usize); }
            let err = unsafe { (self.api.get_error)(self.ssl, rc) };
            match err {
                2 | 3 => {
                    let os = std::io::Error::last_os_error();
                    if matches!(os.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) { return Err(os); }
                    if start.elapsed() >= self.timeout { return Err(Error::new(ErrorKind::TimedOut, "TLS write timed out")); }
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                _ => {
                    let msg = tls_error_detail(self.api, &format!("TLS write failed (ssl error {err})"));
                    return Err(Error::new(ErrorKind::Other, msg));
                }
            }
        }
    }
    fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
}

enum HttpStream {
    Plain(std::net::TcpStream),
    Tls(TlsStream),
}

impl std::io::Read for HttpStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self { HttpStream::Plain(s) => s.read(buf), HttpStream::Tls(s) => s.read(buf) }
    }
}
impl std::io::Write for HttpStream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self { HttpStream::Plain(s) => s.write(buf), HttpStream::Tls(s) => s.write(buf) }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self { HttpStream::Plain(s) => s.flush(), HttpStream::Tls(s) => s.flush() }
    }
}

fn http_connect_tcp(host: &str, port: u16, timeout_s: i64) -> Result<std::net::TcpStream, String> {
    use std::net::ToSocketAddrs;
    let timeout = std::time::Duration::from_secs(timeout_s.max(1) as u64);
    let addrs: Vec<_> = (host, port).to_socket_addrs().map_err(|e| format!("resolve {host}:{port}: {e}"))?.collect();
    if addrs.is_empty() { return Err(format!("resolve {host}:{port}: no addresses")); }
    let mut last_err = String::new();
    for a in addrs {
        match std::net::TcpStream::connect_timeout(&a, timeout) {
            Ok(s) => {
                let _ = s.set_read_timeout(Some(timeout));
                let _ = s.set_write_timeout(Some(timeout));
                return Ok(s);
            }
            Err(e) => last_err = format!("connect {host}:{port}: {e}"),
        }
    }
    Err(last_err)
}


fn multipart_boundary() -> String {
    let b = random_bytes_raw(12).unwrap_or_else(|_| (0..12u8).map(|i| i.wrapping_mul(37).wrapping_add(11)).collect());
    let mut s = String::from("----ail2boundary");
    for x in b { s.push_str(&format!("{x:02x}")); }
    s
}

fn multipart_field(v: &Value, node: &str, label: &str) -> Result<Vec<u8>, AilError> {
    if let Some(b) = v.as_bytes_ref() { return Ok(b.to_vec()); }
    if let Some(s) = v.as_str_ref() { return Ok(s.as_bytes().to_vec()); }
    if v.as_int().is_some() || v.as_num().is_some() || v.as_bool().is_some() { return Ok(v.display().as_bytes().to_vec()); }
    if v.is_nil() { return Ok(Vec::new()); }
    if let Ok(json) = v.to_json() { return Ok(json.as_bytes().to_vec()); }
    Err(err("E_TYPE", format!("multipart: {label} must be string, bytes, number, bool, nil, map or list"), node))
}

fn b_multipart_encode(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("multipart_encode", args, 1, 2, node)?;
    let parts = args[0].as_list_ref().ok_or_else(|| err("E_TYPE", "multipart_encode: first argument must be a list of fields", node))?;
    let boundary = if let Some(m) = args.get(1).and_then(|v| v.as_map_ref()) {
        match m.get("boundary").and_then(|v| v.as_str_ref()) {
            Some(b) => {
                if b.is_empty() || b.len() > 70 || b.contains('\r') || b.contains('\n') || b.contains('"') {
                    return Err(err("E_ARGS", "multipart_encode: invalid boundary", node));
                }
                b.to_string()
            }
            None => multipart_boundary(),
        }
    } else { multipart_boundary() };
    let mut body: Vec<u8> = Vec::new();
    for (idx, part) in parts.as_slice().iter().enumerate() {
        let pm = part.as_map_ref().ok_or_else(|| err("E_TYPE", format!("multipart_encode: field {idx} must be a map"), node))?;
        let name = pm.get("name").and_then(|v| v.as_str_ref()).ok_or_else(|| err("E_TYPE", format!("multipart_encode: field {idx} missing name"), node))?;
        if name.contains('\r') || name.contains('\n') || name.contains('"') {
            return Err(err("E_ARGS", format!("multipart_encode: invalid field name at index {idx}"), node));
        }
        let filename = pm.get("filename").and_then(|v| v.as_str_ref());
        if let Some(f) = filename {
            if f.contains('\r') || f.contains('\n') || f.contains('"') {
                return Err(err("E_ARGS", format!("multipart_encode: invalid filename at index {idx}"), node));
            }
        }
        let data = match pm.get("data").or_else(|| pm.get("value")) {
            Some(v) => multipart_field(v, node, &format!("field {name}"))?,
            None => Vec::new(),
        };
        if let Some(ct) = pm.get("content_type").and_then(|v| v.as_str_ref()) {
            if ct.contains('\r') || ct.contains('\n') { return Err(err("E_ARGS", "multipart_encode: invalid content_type", node)); }
        }
        body.extend_from_slice(b"--");
        body.extend_from_slice(boundary.as_bytes());
        body.extend_from_slice(b"\r\nContent-Disposition: form-data; name=\"");
        body.extend_from_slice(name.as_bytes());
        body.push(b'"');
        if let Some(f) = filename {
            body.extend_from_slice(b"; filename=\"");
            body.extend_from_slice(f.as_bytes());
            body.push(b'"');
        }
        body.extend_from_slice(b"\r\n");
        if let Some(ct) = pm.get("content_type").and_then(|v| v.as_str_ref()) {
            body.extend_from_slice(b"Content-Type: ");
            body.extend_from_slice(ct.as_bytes());
            body.extend_from_slice(b"\r\n");
        } else if filename.is_some() {
            body.extend_from_slice(b"Content-Type: application/octet-stream\r\n");
        }
        body.extend_from_slice(b"\r\n");
        body.extend_from_slice(&data);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(b"--");
    body.extend_from_slice(boundary.as_bytes());
    body.extend_from_slice(b"--\r\n");
    Ok(map_of(vec![
        ("body", Value::bytes(body)),
        ("content_type", Value::str(format!("multipart/form-data; boundary={boundary}"))),
        ("boundary", Value::str(boundary.as_str())),
    ]))
}


fn multipart_header_param(line: &str, key: &str) -> Option<String> {
    let lower = line.to_ascii_lowercase();
    let kl = format!("{}=", key.to_ascii_lowercase());
    let pos = lower.find(&kl)?;
    let rest = line[pos + kl.len()..].trim_start();
    if let Some(r) = rest.strip_prefix('"') {
        let mut out = String::new();
        let mut esc = false;
        for c in r.chars() {
            if esc { out.push(c); esc = false; }
            else if c == '\\' { esc = true; }
            else if c == '"' { return Some(out); }
            else { out.push(c); }
        }
        None
    } else {
        Some(rest.split(';').next().unwrap_or("").trim().to_string())
    }
}

fn b_multipart_parse(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("multipart_parse", args, 2, 2, node)?;
    let ctype = sarg("multipart_parse", args, 0, node)?;
    let body = bytes_arg("multipart_parse", args, 1, node)?;
    let mut boundary: Option<String> = None;
    for seg in ctype.split(';').skip(1) {
        let seg = seg.trim();
        if let Some((k, v)) = seg.split_once('=') {
            if k.trim().eq_ignore_ascii_case("boundary") {
                let v = v.trim();
                let v = if v.len() >= 2 && ((v.starts_with('"') && v.ends_with('"')) || (v.starts_with('\'') && v.ends_with('\''))) { &v[1..v.len() - 1] } else { v };
                boundary = Some(v.to_string());
            }
        }
    }
    let boundary = boundary.ok_or_else(|| err("E_ARGS", "multipart_parse: content_type missing boundary parameter", node))?;
    if boundary.is_empty() || boundary.len() > 200 || boundary.contains('\r') || boundary.contains('\n') {
        return Err(err("E_ARGS", "multipart_parse: invalid boundary", node));
    }
    let mut delim = b"--".to_vec();
    delim.extend_from_slice(boundary.as_bytes());
    let mut pos = match http_find_bytes(body, &delim) {
        Some(p) => p + delim.len(),
        None => return Ok(Value::list(Vec::new())),
    };
    let mut out: Vec<Value> = Vec::new();
    loop {
        if pos + 2 <= body.len() && &body[pos..pos + 2] == b"--" { break; }
        if pos + 2 <= body.len() && &body[pos..pos + 2] == b"\r\n" { pos += 2; }
        else if pos < body.len() && body[pos] == b'\n' { pos += 1; }
        else { return Err(err("E_ARGS", "malformed multipart body", node)); }
        let next = http_find_bytes(&body[pos..], &delim).map(|r| pos + r).ok_or_else(|| err("E_ARGS", "multipart_parse: missing closing boundary", node))?;
        let mut part_end = next;
        if part_end >= 2 && &body[part_end - 2..part_end] == b"\r\n" { part_end -= 2; }
        else if part_end >= 1 && body[part_end - 1] == b'\n' { part_end -= 1; }
        let part = &body[pos..part_end];
        let (head_end, sep_len) = if let Some(i) = http_find_bytes(part, b"\r\n\r\n") { (i, 4) }
            else if let Some(i) = http_find_bytes(part, b"\n\n") { (i, 2) }
            else { return Err(err("E_ARGS", "multipart_parse: part missing header separator", node)); };
        let head = String::from_utf8_lossy(&part[..head_end]).to_string();
        let data = part[head_end + sep_len..].to_vec();
        let mut name: Option<String> = None;
        let mut filename: Option<String> = None;
        let mut part_ct: Option<String> = None;
        for line in head.split('\n') {
            let line = line.trim_end_matches('\r');
            if let Some((hk, hv)) = line.split_once(':') {
                let hk = hk.trim();
                if hk.eq_ignore_ascii_case("content-disposition") {
                    name = multipart_header_param(hv, "name");
                    filename = multipart_header_param(hv, "filename");
                } else if hk.eq_ignore_ascii_case("content-type") {
                    part_ct = Some(hv.trim().to_string());
                }
            }
        }
        let name = name.ok_or_else(|| err("E_ARGS", "multipart_parse: part missing name", node))?;
        out.push(map_of(vec![
            ("name", Value::str(name.as_str())),
            ("filename", match filename { Some(f) => Value::str(f), None => Value::Nil }),
            ("content_type", match part_ct { Some(c) => Value::str(c), None => Value::Nil }),
            ("data", Value::bytes(data)),
        ]));
        pos = next + delim.len();
        if pos > body.len() { break; }
    }
    Ok(Value::list(out))
}

// ---------------- WebSocket client (ws:// and wss://) and server ----------------

const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const WS_MAX_MSG: usize = 16 * 1024 * 1024;

fn ws_accept_key(key: &str) -> String {
    let mut data = Vec::with_capacity(key.len() + WS_GUID.len());
    data.extend_from_slice(key.trim().as_bytes());
    data.extend_from_slice(WS_GUID.as_bytes());
    b64_encode_bytes(&sha1_bytes(&data))
}

fn ws_random_key() -> Result<String, String> {
    Ok(b64_encode_bytes(&random_bytes_raw(16)?))
}

fn ws_write_frame<W: std::io::Write + ?Sized>(w: &mut W, opcode: u8, payload: &[u8], mask: bool) -> Result<(), String> {
    let mut hdr = Vec::with_capacity(14);
    hdr.push(0x80u8 | (opcode & 0x0f));
    let mb = if mask { 0x80u8 } else { 0u8 };
    let len = payload.len();
    if len < 126 { hdr.push(mb | len as u8); }
    else if len <= 65535 { hdr.push(mb | 126); hdr.extend_from_slice(&(len as u16).to_be_bytes()); }
    else { hdr.push(mb | 127); hdr.extend_from_slice(&(len as u64).to_be_bytes()); }
    if mask {
        let key = random_bytes_raw(4)?;
        hdr.extend_from_slice(&key);
        w.write_all(&hdr).map_err(|e| format!("websocket write: {e}"))?;
        let mut masked = Vec::with_capacity(len);
        for (i, b) in payload.iter().enumerate() { masked.push(b ^ key[i % 4]); }
        w.write_all(&masked).map_err(|e| format!("websocket write: {e}"))?;
    } else {
        w.write_all(&hdr).map_err(|e| format!("websocket write: {e}"))?;
        w.write_all(payload).map_err(|e| format!("websocket write: {e}"))?;
    }
    w.flush().map_err(|e| format!("websocket flush: {e}"))?;
    Ok(())
}

fn ws_read_exact<R: std::io::Read + ?Sized>(r: &mut R, n: usize) -> Result<Vec<u8>, String> {
    let mut out = vec![0u8; n];
    let mut off = 0usize;
    while off < n {
        match r.read(&mut out[off..]) {
            Ok(0) => return Err("websocket: unexpected EOF".into()),
            Ok(k) => off += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(format!("websocket read: {e}")),
        }
    }
    Ok(out)
}

fn ws_read_http_head<R: std::io::Read + ?Sized>(r: &mut R) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut b = [0u8; 1];
    loop {
        match r.read(&mut b) {
            Ok(0) => return Err("websocket: EOF during handshake".into()),
            Ok(_) => {
                out.push(b[0]);
                if out.len() > 65536 { return Err("websocket: handshake headers too large".into()); }
                if out.ends_with(b"\r\n\r\n") { return Ok(out); }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(format!("websocket handshake read: {e}")),
        }
    }
}

fn ws_parse_head(head: &[u8]) -> Result<(String, BTreeMap<String, String>), String> {
    let text = String::from_utf8_lossy(head);
    let mut lines = text.split("\r\n");
    let first = lines.next().ok_or_else(|| "empty websocket handshake".to_string())?.to_string();
    let mut headers = BTreeMap::new();
    for line in lines {
        if line.is_empty() { break; }
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            headers.entry(key).and_modify(|old: &mut String| { old.push_str(", "); old.push_str(&val); }).or_insert(val);
        }
    }
    Ok((first, headers))
}

enum WsEvent {
    Text(String),
    Binary(Vec<u8>),
    Ping(Vec<u8>),
    Pong(Vec<u8>),
    Close(Option<u16>, String),
}

struct WsFrameState {
    frag_opcode: Option<u8>,
    frag_data: Vec<u8>,
}
impl WsFrameState { fn new() -> Self { WsFrameState { frag_opcode: None, frag_data: Vec::new() } } }

fn ws_read_event<R: std::io::Read + ?Sized>(r: &mut R, st: &mut WsFrameState, expect_masked: bool) -> Result<WsEvent, String> {
    loop {
        let h = ws_read_exact(r, 2)?;
        let fin = h[0] & 0x80 != 0;
        if h[0] & 0x70 != 0 { return Err("websocket: reserved bits set".into()); }
        let opcode = h[0] & 0x0f;
        let masked = h[1] & 0x80 != 0;
        if masked != expect_masked {
            return Err(if expect_masked { "websocket: client frame must be masked" } else { "websocket: server frame must not be masked" }.into());
        }
        let l7 = (h[1] & 0x7f) as usize;
        let len = if l7 == 126 {
            let b = ws_read_exact(r, 2)?;
            u16::from_be_bytes([b[0], b[1]]) as usize
        } else if l7 == 127 {
            let b = ws_read_exact(r, 8)?;
            let n = u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]);
            if n > WS_MAX_MSG as u64 { return Err("websocket: frame too large".into()); }
            n as usize
        } else { l7 };
        let is_control = opcode >= 8;
        if is_control && (!fin || len > 125) { return Err("websocket: invalid control frame".into()); }
        if len > WS_MAX_MSG { return Err("websocket: frame too large".into()); }
        let key = if masked {
            let k = ws_read_exact(r, 4)?;
            Some([k[0], k[1], k[2], k[3]])
        } else { None };
        let mut payload = ws_read_exact(r, len)?;
        if let Some(k) = key { for i in 0..payload.len() { payload[i] ^= k[i % 4]; } }
        match opcode {
            0x0 => {
                let op = st.frag_opcode.ok_or_else(|| "websocket: unexpected continuation frame".to_string())?;
                if st.frag_data.len() + payload.len() > WS_MAX_MSG { return Err("websocket: message too large".into()); }
                st.frag_data.extend_from_slice(&payload);
                if fin {
                    st.frag_opcode = None;
                    let data = std::mem::take(&mut st.frag_data);
                    if op == 1 {
                        let s = String::from_utf8(data).map_err(|_| "websocket: invalid UTF-8 text message".to_string())?;
                        return Ok(WsEvent::Text(s));
                    }
                    return Ok(WsEvent::Binary(data));
                }
            }
            0x1 | 0x2 => {
                if st.frag_opcode.is_some() { return Err("websocket: new data frame inside fragmented message".into()); }
                if !fin {
                    st.frag_opcode = Some(opcode);
                    st.frag_data = payload;
                } else if opcode == 1 {
                    let s = String::from_utf8(payload).map_err(|_| "websocket: invalid UTF-8 text message".to_string())?;
                    return Ok(WsEvent::Text(s));
                } else {
                    return Ok(WsEvent::Binary(payload));
                }
            }
            0x8 => {
                let (code, reason) = if payload.len() >= 2 {
                    (Some(u16::from_be_bytes([payload[0], payload[1]])), String::from_utf8_lossy(&payload[2..]).to_string())
                } else { (None, String::new()) };
                return Ok(WsEvent::Close(code, reason));
            }
            0x9 => return Ok(WsEvent::Ping(payload)),
            0xA => return Ok(WsEvent::Pong(payload)),
            other => return Err(format!("websocket: unsupported opcode {other}")),
        }
    }
}

fn ws_close_payload(code: Option<u16>, reason: &str) -> Vec<u8> {
    match code {
        Some(c) => {
            let mut p = c.to_be_bytes().to_vec();
            p.extend_from_slice(&reason.as_bytes()[..reason.len().min(123)]);
            p
        }
        None => Vec::new(),
    }
}

fn ws_err_from(msg: String, node: &str) -> AilError {
    if msg.starts_with("tls:") || msg.contains("TLS ") {
        err("E_TLS", msg, node)
    } else {
        err("E_WS", msg, node)
    }
}

fn b_ws_exchange(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("ws_exchange", args, 2, 3, node)?;
    let url = sarg("ws_exchange", args, 0, node)?.to_string();
    let msgs_val = args[1].as_list_ref().ok_or_else(|| err("E_TYPE", "ws_exchange: second argument must be a list of messages", node))?;
    let opts = args.get(2).and_then(|v| v.as_map_ref());
    let timeout = opt_int(args, 2, "timeout_s", 30).max(1);
    let expect_opt = opts.and_then(|m| m.get("expect")).and_then(|v| v.as_int());
    if let Some(e) = expect_opt { if e < 0 { return Err(err("E_ARGS", "ws_exchange: expect must be >= 0", node)); } }
    let tls = tls_opts_from(opts);
    let mut headers: Vec<(String, String)> = Vec::new();
    if let Some(hs) = opts.and_then(|m| m.get("headers")).and_then(|v| v.as_map_ref()) {
        for (k, v) in hs.iter() {
            let val = csv_cell_text(v);
            if k.contains('\r') || k.contains('\n') || val.contains('\r') || val.contains('\n') {
                return Err(err("E_WS", "ws_exchange: header names/values must not contain CR/LF", node));
            }
            headers.push((k.to_string(), val));
        }
    }
    enum OutMsg { Text(String), Binary(Vec<u8>), Ping(Vec<u8>), Close(Option<u16>, String) }
    let mut sends: Vec<OutMsg> = Vec::new();
    for (idx, m) in msgs_val.as_slice().iter().enumerate() {
        if let Some(s) = m.as_str_ref() { sends.push(OutMsg::Text(s.to_string())); }
        else if let Some(b) = m.as_bytes_ref() { sends.push(OutMsg::Binary(b.to_vec())); }
        else if let Some(mm) = m.as_map_ref() {
            let ty = mm.get("type").and_then(|v| v.as_str_ref()).unwrap_or("text");
            let data = mm.get("data").or_else(|| mm.get("text")).or_else(|| mm.get("bytes"));
            match ty {
                "text" => {
                    let s = data.and_then(|v| v.as_str_ref()).ok_or_else(|| err("E_WS", format!("ws_exchange: message {idx} text data must be a string"), node))?;
                    sends.push(OutMsg::Text(s.to_string()));
                }
                "binary" => {
                    let b = data.and_then(|v| v.as_bytes_ref()).ok_or_else(|| err("E_WS", format!("ws_exchange: message {idx} binary data must be bytes"), node))?;
                    sends.push(OutMsg::Binary(b.to_vec()));
                }
                "ping" => {
                    let p = data.and_then(|v| v.as_bytes_ref()).map(|b| b.to_vec()).or_else(|| data.and_then(|v| v.as_str_ref()).map(|s| s.as_bytes().to_vec())).unwrap_or_default();
                    if p.len() > 125 { return Err(err("E_WS", "ws_exchange: ping payload max 125 bytes", node)); }
                    sends.push(OutMsg::Ping(p));
                }
                "close" => {
                    let code = mm.get("code").and_then(|v| v.as_int()).map(|c| c as u16);
                    let reason = mm.get("reason").and_then(|v| v.as_str_ref()).unwrap_or("").to_string();
                    sends.push(OutMsg::Close(code, reason));
                }
                other => return Err(err("E_ARGS", format!("ws_exchange: message {idx} has unknown type {other:?}"), node)),
            }
        } else {
            return Err(err("E_TYPE", format!("ws_exchange: message {idx} must be string, bytes, or {{type, data}}"), node));
        }
    }
    let (secure, http_url) = if let Some(rest) = url.strip_prefix("ws://") { (false, format!("http://{rest}")) }
        else if let Some(rest) = url.strip_prefix("wss://") { (true, format!("https://{rest}")) }
        else { return Err(err("E_ARGS", "ws_exchange: URL must start with ws:// or wss://", node)); };
    let (scheme, host, port, path) = parse_http_url(&http_url).map_err(|e| err("E_WS", format!("ws_exchange: {e}"), node))?;
    let tcp = http_connect_tcp(&host, port, timeout).map_err(|e| ws_err_from(e, node))?;
    let mut stream = if secure {
        HttpStream::Tls(tls_connect(tcp, &host, &tls, timeout).map_err(|e| ws_err_from(e, node))?)
    } else { HttpStream::Plain(tcp) };
    use std::io::Write;
    let key = ws_random_key().map_err(|e| ws_err_from(e, node))?;
    let mut req = format!("GET {path} HTTP/1.1\r\nHost: {}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\nUser-Agent: ail2\r\n", http_host_header(&host, port, &scheme));
    for (k, v) in &headers {
        let lk = k.to_ascii_lowercase();
        if matches!(lk.as_str(), "host" | "upgrade" | "connection" | "sec-websocket-key" | "sec-websocket-version" | "sec-websocket-extensions") { continue; }
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).map_err(|e| err("E_WS", format!("ws_exchange: write handshake: {e}"), node))?;
    stream.flush().map_err(|e| err("E_WS", format!("ws_exchange: flush handshake: {e}"), node))?;
    let head = ws_read_http_head(&mut stream).map_err(|e| ws_err_from(e, node))?;
    let (first, rh) = ws_parse_head(&head).map_err(|e| err("E_WS", format!("ws_exchange: {e}"), node))?;
    let status = first.split_whitespace().nth(1).and_then(|s| s.parse::<u16>().ok()).unwrap_or(0);
    if status != 101 {
        return Err(err("E_WS", format!("ws_exchange: server rejected upgrade (status {status}: {first})"), node));
    }
    let want_accept = ws_accept_key(&key);
    match rh.get("sec-websocket-accept") {
        Some(a) if a.trim() == want_accept => {}
        _ => return Err(err("E_WS", "ws_exchange: invalid Sec-WebSocket-Accept from server", node)),
    }
    let mut text_bin_sent = 0usize;
    for m in &sends {
        match m {
            OutMsg::Text(s) => { ws_write_frame(&mut stream, 1, s.as_bytes(), true).map_err(|e| ws_err_from(e, node))?; text_bin_sent += 1; }
            OutMsg::Binary(b) => { ws_write_frame(&mut stream, 2, b, true).map_err(|e| ws_err_from(e, node))?; text_bin_sent += 1; }
            OutMsg::Ping(p) => { ws_write_frame(&mut stream, 9, p, true).map_err(|e| ws_err_from(e, node))?; }
            OutMsg::Close(code, reason) => {
                let p = ws_close_payload(*code, reason);
                let _ = ws_write_frame(&mut stream, 8, &p, true);
            }
        }
    }
    let target = expect_opt.unwrap_or(text_bin_sent as i64);
    let until_close = match expect_opt { Some(0) => true, None if text_bin_sent == 0 => true, _ => false };
    let mut st = WsFrameState::new();
    let mut out_msgs: Vec<Value> = Vec::new();
    let mut peer_closed = false;
    let mut close_code: Option<u16> = None;
    let mut close_reason = String::new();
    loop {
        if !until_close && out_msgs.len() as i64 >= target { break; }
        match ws_read_event(&mut stream, &mut st, false) {
            Ok(WsEvent::Text(s)) => out_msgs.push(map_of(vec![("type", Value::str("text")), ("data", Value::str(s))])),
            Ok(WsEvent::Binary(b)) => out_msgs.push(map_of(vec![("type", Value::str("binary")), ("data", Value::bytes(b))])),
            Ok(WsEvent::Ping(p)) => { let _ = ws_write_frame(&mut stream, 10, &p, true); }
            Ok(WsEvent::Pong(_)) => {}
            Ok(WsEvent::Close(code, reason)) => {
                peer_closed = true;
                close_code = code;
                close_reason = reason;
                let p = ws_close_payload(code, "");
                let _ = ws_write_frame(&mut stream, 8, &p, true);
                break;
            }
            Err(e) => {
                if peer_closed { break; }
                return Err(ws_err_from(e, node));
            }
        }
    }
    if !peer_closed {
        let p = ws_close_payload(Some(1000), "");
        let _ = ws_write_frame(&mut stream, 8, &p, true);
    }
    Ok(map_of(vec![
        ("messages", Value::list(out_msgs)),
        ("closed", Value::Bool(peer_closed)),
        ("close_code", match close_code { Some(c) => Value::Int(c as i64), None => Value::Nil }),
        ("close_reason", Value::str(close_reason)),
        ("url", Value::str(url)),
    ]))
}

fn ws_send_reply<W: std::io::Write + ?Sized>(w: &mut W, reply: &Value) -> Result<bool, String> {
    if reply.is_nil() { return Ok(false); }
    if let Some(s) = reply.as_str_ref() { ws_write_frame(w, 1, s.as_bytes(), false)?; return Ok(false); }
    if let Some(b) = reply.as_bytes_ref() { ws_write_frame(w, 2, b, false)?; return Ok(false); }
    if let Some(m) = reply.as_map_ref() {
        if m.get("close").and_then(|v| v.as_bool()).unwrap_or(false) || m.get("type").and_then(|v| v.as_str_ref()) == Some("close") {
            let code = m.get("code").and_then(|v| v.as_int()).map(|c| c as u16);
            let reason = m.get("reason").and_then(|v| v.as_str_ref()).unwrap_or("");
            let p = ws_close_payload(code, reason);
            ws_write_frame(w, 8, &p, false)?;
            return Ok(true);
        }
        let ty = m.get("type").and_then(|v| v.as_str_ref()).unwrap_or("text");
        let data = m.get("data");
        match ty {
            "text" => {
                let s = data.and_then(|v| v.as_str_ref()).ok_or_else(|| "handler text reply requires string data".to_string())?;
                ws_write_frame(w, 1, s.as_bytes(), false)?;
            }
            "binary" => {
                let b = data.and_then(|v| v.as_bytes_ref()).map(|b| b.to_vec())
                    .or_else(|| data.and_then(|v| v.as_str_ref()).map(|s| s.as_bytes().to_vec()))
                    .ok_or_else(|| "handler binary reply requires bytes data".to_string())?;
                ws_write_frame(w, 2, &b, false)?;
            }
            "ping" => {
                let p = data.and_then(|v| v.as_bytes_ref()).map(|b| b.to_vec()).or_else(|| data.and_then(|v| v.as_str_ref()).map(|s| s.as_bytes().to_vec())).unwrap_or_default();
                if p.len() > 125 { return Err("ping payload too large".into()); }
                ws_write_frame(w, 9, &p, false)?;
            }
            other => return Err(format!("unknown reply type {other:?}")),
        }
        return Ok(false);
    }
    Err(format!("invalid handler reply type {}", reply.type_name()))
}

fn ws_serve_conn(mut raw_stream: std::net::TcpStream, handler: Value, node: String, holes: Arc<HashMap<String, Value>>, timeout_ms: i64, max_messages: i64, counter: Arc<std::sync::atomic::AtomicI64>, tls_ctx: Option<Arc<TlsServerCtx>>) {
    use std::io::Write;
    use std::sync::atomic::Ordering;
    // Windows accept() from a nonblocking listener can leave the accepted socket nonblocking.
    let _ = raw_stream.set_nonblocking(false);
    let tmo = timeout_ms.max(1);
    let mut stream = if let Some(ctx) = tls_ctx {
        let _ = raw_stream.set_read_timeout(Some(std::time::Duration::from_millis(tmo as u64)));
        let _ = raw_stream.set_write_timeout(Some(std::time::Duration::from_millis(tmo as u64)));
        match tls_accept(&ctx, raw_stream, tmo) {
            Ok(mut t) => { t.set_poll_timeout(std::time::Duration::from_millis(tmo as u64)); ServerStream::Tls(t) }
            Err(_) => return,
        }
    } else {
        let _ = raw_stream.set_read_timeout(Some(std::time::Duration::from_millis(tmo as u64)));
        let _ = raw_stream.set_write_timeout(Some(std::time::Duration::from_millis(tmo as u64)));
        ServerStream::Plain(raw_stream)
    };
    let head = match ws_read_http_head(&mut stream) { Ok(h) => h, Err(_) => return };
    let (first, headers) = match ws_parse_head(&head) { Ok(x) => x, Err(_) => return };
    let req_parts: Vec<&str> = first.split_whitespace().collect();
    if req_parts.len() < 3 || req_parts[0] != "GET" {
        let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return;
    }
    let upgrade_ok = headers.get("upgrade").map(|v| v.to_ascii_lowercase().contains("websocket")).unwrap_or(false);
    let conn_ok = headers.get("connection").map(|v| v.to_ascii_lowercase().contains("upgrade")).unwrap_or(false);
    let key = headers.get("sec-websocket-key").cloned();
    if !upgrade_ok || !conn_ok || key.as_deref().map(|s| s.trim().is_empty()).unwrap_or(true) {
        let body = b"{\"code\":\"E_WS\",\"msg\":\"invalid websocket upgrade request\"}";
        let hdr = format!("HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
        let _ = stream.write_all(hdr.as_bytes());
        let _ = stream.write_all(body);
        return;
    }
    let accept = ws_accept_key(key.as_deref().unwrap());
    let resp = format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n");
    if stream.write_all(resp.as_bytes()).is_err() { return; }
    let _ = stream.flush();
    let mut st = WsFrameState::new();
    let mut handled = 0i64;
    loop {
        if max_messages > 0 && handled >= max_messages {
            let p = ws_close_payload(Some(1000), "");
            let _ = ws_write_frame(&mut stream, 8, &p, false);
            break;
        }
        let ev = match ws_read_event(&mut stream, &mut st, true) { Ok(e) => e, Err(_) => break };
        match ev {
            WsEvent::Ping(p) => { let _ = ws_write_frame(&mut stream, 10, &p, false); }
            WsEvent::Pong(_) => {}
            WsEvent::Close(code, _) => {
                let p = ws_close_payload(code, "");
                let _ = ws_write_frame(&mut stream, 8, &p, false);
                break;
            }
            WsEvent::Text(s) => {
                counter.fetch_add(1, Ordering::SeqCst);
                handled += 1;
                let msg = map_of(vec![("type", Value::str("text")), ("data", Value::str(s))]);
                match crate::eval::rt::apply_holes(&handler, &[msg], &node, holes.as_ref()) {
                    Ok(reply) => match ws_send_reply(&mut stream, &reply) {
                        Ok(true) => break,
                        Ok(false) => {}
                        Err(e) => { let p = ws_close_payload(Some(1011), &e); let _ = ws_write_frame(&mut stream, 8, &p, false); break; }
                    }
                    Err(e) => { let p = ws_close_payload(Some(1011), &e.msg); let _ = ws_write_frame(&mut stream, 8, &p, false); break; }
                }
            }
            WsEvent::Binary(b) => {
                counter.fetch_add(1, Ordering::SeqCst);
                handled += 1;
                let msg = map_of(vec![("type", Value::str("binary")), ("data", Value::bytes(b))]);
                match crate::eval::rt::apply_holes(&handler, &[msg], &node, holes.as_ref()) {
                    Ok(reply) => match ws_send_reply(&mut stream, &reply) {
                        Ok(true) => break,
                        Ok(false) => {}
                        Err(e) => { let p = ws_close_payload(Some(1011), &e); let _ = ws_write_frame(&mut stream, 8, &p, false); break; }
                    }
                    Err(e) => { let p = ws_close_payload(Some(1011), &e.msg); let _ = ws_write_frame(&mut stream, 8, &p, false); break; }
                }
            }
        }
    }
}

fn b_ws_serve(args: &[Value], node: &str, holes: &HashMap<String, Value>) -> Result<Value, AilError> {
    use std::sync::atomic::{AtomicI64, Ordering};
    need("ws_serve", args, 2, 3, node)?;
    let port = iarg("ws_serve", args, 0, node)?;
    if !(0..=65535).contains(&port) { return Err(err("E_WS", format!("ws_serve: port out of range: {port}"), node)); }
    let handler = args[1].clone();
    let host = opt_str(args, 2, "host", "127.0.0.1");
    let max_connections = opt_int(args, 2, "max_connections", 0);
    let max_messages = opt_int(args, 2, "max_messages", 0);
    let timeout_ms = opt_int(args, 2, "timeout_ms", 30_000).max(1);
    if max_connections < 0 || max_messages < 0 { return Err(err("E_ARGS", "ws_serve: max_connections/max_messages must be >= 0", node)); }
    let opts_map = args.get(2).and_then(|v| v.as_map_ref());
    let tls_cert = opts_map.and_then(|m| m.get("tls_cert")).and_then(|v| v.as_str_ref()).map(|s| s.to_string());
    let tls_key = opts_map.and_then(|m| m.get("tls_key")).and_then(|v| v.as_str_ref()).map(|s| s.to_string());
    let tls_client_ca = opts_map.and_then(|m| m.get("tls_client_ca")).and_then(|v| v.as_str_ref()).map(|s| s.to_string());
    if tls_cert.is_some() != tls_key.is_some() { return Err(err("E_TLS", "ws_serve: tls_cert and tls_key must be provided together", node)); }
    if tls_client_ca.is_some() && tls_cert.is_none() { return Err(err("E_TLS", "ws_serve: tls_client_ca requires tls_cert/tls_key", node)); }
    let tls_ctx: Option<Arc<TlsServerCtx>> = if let Some(cert_path) = &tls_cert {
        Some(Arc::new(tls_server_ctx_create(cert_path, tls_key.as_deref().unwrap_or(""), tls_client_ca.as_deref()).map_err(|e| err("E_TLS", e, node))?))
    } else { None };
    let tls_enabled = tls_ctx.is_some();
    let listener = std::net::TcpListener::bind((host.as_str(), port as u16)).map_err(|e| err("E_WS", format!("ws_serve: bind {host}:{port}: {e}"), node))?;
    let actual_port = listener.local_addr().map(|a| a.port()).unwrap_or(port as u16);
    listener.set_nonblocking(max_connections > 0).map_err(|e| err("E_WS", format!("ws_serve: set_nonblocking: {e}"), node))?;
    let conn_count = Arc::new(AtomicI64::new(0));
    let msg_count = Arc::new(AtomicI64::new(0));
    let holes_shared = Arc::new(holes.clone());
    let mut handles: Vec<std::thread::JoinHandle<()>> = Vec::new();
    loop {
        if max_connections > 0 && conn_count.load(Ordering::SeqCst) >= max_connections { break; }
        match listener.accept() {
            Ok((stream, _peer)) => {
                let _ = stream.set_nonblocking(false);
                conn_count.fetch_add(1, Ordering::SeqCst);
                let h = handler.clone();
                let n = node.to_string();
                let hs = holes_shared.clone();
                let mc = msg_count.clone();
                let tc = tls_ctx.clone();
                match std::thread::Builder::new().name("ail2-ws".to_string()).spawn(move || {
                    ws_serve_conn(stream, h, n, hs, timeout_ms, max_messages, mc, tc);
                }) {
                    Ok(jh) => handles.push(jh),
                    Err(e) => {
                        for jh in handles { let _ = jh.join(); }
                        return Err(err("E_WS", format!("ws_serve: spawn worker: {e}"), node));
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(std::time::Duration::from_millis(2)),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => {
                for jh in handles { let _ = jh.join(); }
                return Err(err("E_WS", format!("ws_serve: accept: {e}"), node));
            }
        }
    }
    for jh in handles { let _ = jh.join(); }
    Ok(map_of(vec![
        ("port", Value::Int(actual_port as i64)),
        ("connections", Value::Int(conn_count.load(Ordering::SeqCst))),
        ("messages", Value::Int(msg_count.load(Ordering::SeqCst))),
        ("host", Value::str(host.as_str())),
        ("tls", Value::Bool(tls_enabled)),
    ]))
}

// ---------------- HTTP client with options ----------------
// Plain http:// uses the native std client (no external tools); https/other
// schemes fall back to curl (which also handles TLS). Both return
// {status, body, body_bytes, headers, url}.

fn parse_http_url(url: &str) -> Result<(String, String, u16, String), String> {
    let (scheme, rest0) = match url.find("://") {
        Some(i) => (url[..i].to_ascii_lowercase(), &url[i + 3..]),
        None => return Err(format!("URL missing scheme: {url}")),
    };
    let rest = match rest0.find('#') { Some(i) => &rest0[..i], None => rest0 };
    let auth_end = rest.find(|c| c == '/' || c == '?').unwrap_or(rest.len());
    let authority = &rest[..auth_end];
    if authority.is_empty() { return Err("URL has empty host".into()); }
    if authority.contains('@') { return Err("URL userinfo is not supported".into()); }
    let default_port = match scheme.as_str() { "http" => 80u16, "https" => 443u16, _ => return Err(format!("unsupported URL scheme: {scheme}")) };
    let (host, port) = if authority.starts_with('[') {
        let close = authority.find(']').ok_or_else(|| "bad IPv6 host".to_string())?;
        let h = authority[1..close].to_string();
        let after = &authority[close + 1..];
        let p = if after.is_empty() { default_port } else if let Some(ps) = after.strip_prefix(':') { ps.parse::<u16>().map_err(|_| "bad port".to_string())? } else { return Err("bad URL authority".into()); };
        (h, p)
    } else if let Some(ci) = authority.rfind(':') {
        let h = &authority[..ci];
        if h.is_empty() { return Err("URL has empty host".into()); }
        let p = authority[ci + 1..].parse::<u16>().map_err(|_| "bad port".to_string())?;
        (h.to_string(), p)
    } else {
        (authority.to_string(), default_port)
    };
    let path = if auth_end < rest.len() {
        if rest.as_bytes()[auth_end] == b'/' { rest[auth_end..].to_string() }
        else { format!("/{}", &rest[auth_end..]) }
    } else { "/".to_string() };
    Ok((scheme, host, port, path))
}

fn http_host_header(host: &str, port: u16, scheme: &str) -> String {
    let default = (scheme == "http" && port == 80) || (scheme == "https" && port == 443);
    let h = if host.contains(':') { format!("[{host}]") } else { host.to_string() };
    if default { h } else { format!("{h}:{port}") }
}

fn http_io_read<R: std::io::Read + ?Sized>(stream: &mut R, buf: &mut Vec<u8>, what: &str, cap: usize) -> Result<usize, String> {
    use std::io::Read;
    let mut tmp = [0u8; 8192];
    match stream.read(&mut tmp) {
        Ok(n) => {
            if buf.len() + n > cap { return Err(format!("{what}: data exceeds limit ({cap} bytes)")); }
            buf.extend_from_slice(&tmp[..n]);
            Ok(n)
        }
        Err(e) => Err(format!("{what}: {e}")),
    }
}

fn http_decode_chunked<R: std::io::Read + ?Sized>(stream: &mut R, work: &mut Vec<u8>, out: &mut Vec<u8>, cap: usize) -> Result<(), String> {
    let mut cur = 0usize;
    loop {
        let line = loop {
            if let Some(rel) = http_find_bytes(&work[cur..], b"\r\n") {
                let l = String::from_utf8_lossy(&work[cur..cur + rel]).to_string();
                cur += rel + 2;
                break l;
            }
            let n = http_io_read(stream, work, "chunked body", cap)?;
            if n == 0 { return Err("unexpected EOF in chunked body".into()); }
        };
        let size_s = line.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_s, 16).map_err(|_| format!("bad chunk size: {size_s}"))?;
        if size == 0 {
            loop {
                if let Some(rel) = http_find_bytes(&work[cur..], b"\r\n") {
                    cur += rel + 2;
                    if rel == 0 { break; }
                    continue;
                }
                let n = http_io_read(stream, work, "chunked trailers", cap)?;
                if n == 0 { return Err("unexpected EOF in chunked trailers".into()); }
            }
            break;
        }
        if out.len() + size > cap { return Err(format!("chunked body exceeds limit ({cap} bytes)")); }
        while work.len() < cur + size + 2 {
            let n = http_io_read(stream, work, "chunked body", cap)?;
            if n == 0 { return Err("unexpected EOF in chunk data".into()); }
        }
        out.extend_from_slice(&work[cur..cur + size]);
        if &work[cur + size..cur + size + 2] != b"\r\n" { return Err("malformed chunk terminator".into()); }
        cur += size + 2;
    }
    work.drain(..cur);
    Ok(())
}

fn http_parse_response_headers(head: &str) -> Result<(u16, BTreeMap<String, String>), String> {
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let mut parts = status_line.split_whitespace();
    let _ver = parts.next().unwrap_or("");
    let status = parts.next().and_then(|s| s.parse::<u16>().ok()).ok_or_else(|| format!("bad HTTP status line: {status_line}"))?;
    let mut headers: BTreeMap<String, String> = BTreeMap::new();
    for line in lines {
        if line.is_empty() { continue; }
        if let Some(i) = line.find(':') {
            let k = line[..i].trim().to_ascii_lowercase();
            let val = line[i + 1..].trim().to_string();
            headers.entry(k).and_modify(|old| { old.push_str(", "); old.push_str(&val); }).or_insert(val);
        }
    }
    Ok((status, headers))
}

fn http_native_once(host: &str, port: u16, path: &str, scheme: &str, method: &str, headers: &[(String, String)], body: Option<&[u8]>, timeout_s: i64, tls: &TlsOptions) -> Result<(u16, BTreeMap<String, String>, Vec<u8>), String> {
    use std::io::Write;
    let tcp = http_connect_tcp(host, port, timeout_s)?;
    let mut stream = if scheme.eq_ignore_ascii_case("https") {
        HttpStream::Tls(tls_connect(tcp, host, tls, timeout_s)?)
    } else {
        HttpStream::Plain(tcp)
    };
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {}\r\nUser-Agent: ail2\r\nAccept: */*\r\nConnection: close\r\n", http_host_header(host, port, scheme));
    for (k, v) in headers {
        let lk = k.to_ascii_lowercase();
        if lk == "host" || lk == "connection" || lk == "content-length" || lk == "transfer-encoding" { continue; }
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    let has_body = body.is_some() || matches!(method, "POST" | "PUT" | "PATCH");
    if has_body {
        req.push_str(&format!("Content-Length: {}\r\n", body.map(|b| b.len()).unwrap_or(0)));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).map_err(|e| format!("write request: {e}"))?;
    if let Some(b) = body {
        stream.write_all(b).map_err(|e| format!("write request body: {e}"))?;
    }
    stream.flush().map_err(|e| format!("flush request: {e}"))?;
    let cap = 128 * 1024 * 1024;
    let mut buf: Vec<u8> = Vec::new();
    let header_end;
    loop {
        if let Some(pos) = http_find_bytes(&buf, b"\r\n\r\n") {
            if pos > 65536 { return Err("response headers too large".into()); }
            header_end = pos;
            break;
        }
        if buf.len() > 65536 { return Err("response headers too large".into()); }
        let n = http_io_read(&mut stream, &mut buf, "response headers", cap)?;
        if n == 0 { return Err("unexpected EOF while reading response headers".into()); }
    }
    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let (status, resp_headers) = http_parse_response_headers(&head)?;
    let mut work = buf[header_end + 4..].to_vec();
    let mut body_out = Vec::new();
    let chunked = resp_headers.get("transfer-encoding").map(|v| v.to_ascii_lowercase().contains("chunked")).unwrap_or(false);
    let clen = resp_headers.get("content-length").and_then(|v| v.trim().parse::<usize>().ok());
    if method == "HEAD" {
        // no response body
    } else if chunked {
        http_decode_chunked(&mut stream, &mut work, &mut body_out, cap)?;
    } else if let Some(n) = clen {
        if n > cap { return Err(format!("response body exceeds limit ({cap} bytes)")); }
        while work.len() < n {
            let got = http_io_read(&mut stream, &mut work, "response body", cap)?;
            if got == 0 { return Err("unexpected EOF while reading response body".into()); }
        }
        body_out = work[..n].to_vec();
    } else {
        body_out = work;
        loop {
            let got = http_io_read(&mut stream, &mut body_out, "response body", cap)?;
            if got == 0 { break; }
        }
    }
    Ok((status, resp_headers, body_out))
}

fn http_norm_path(p: &str) -> String {
    let (path, q) = match p.find('?') { Some(i) => (&p[..i], Some(&p[i + 1..])), None => (p, None) };
    let mut segs: Vec<&str> = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => { segs.pop(); }
            s => segs.push(s),
        }
    }
    let mut out = format!("/{}", segs.join("/"));
    if path.ends_with('/') && out != "/" { out.push('/'); }
    if let Some(q) = q { out.push('?'); out.push_str(q); }
    out
}

fn http_resolve_redirect(base_url: &str, loc: &str) -> Result<String, String> {
    let loc = loc.trim();
    if loc.starts_with("http://") || loc.starts_with("https://") { return Ok(loc.to_string()); }
    let (scheme, host, port, base_path) = parse_http_url(base_url)?;
    let default = (scheme == "http" && port == 80) || (scheme == "https" && port == 443);
    let h = if host.contains(':') { format!("[{host}]") } else { host };
    let prefix = if default { format!("{scheme}://{h}") } else { format!("{scheme}://{h}:{port}") };
    if loc.starts_with("//") { return Ok(format!("{scheme}:{loc}")); }
    if loc.starts_with('/') { return Ok(format!("{prefix}{}", http_norm_path(loc))); }
    if let Some(q) = loc.strip_prefix('?') {
        let p = base_path.split('?').next().unwrap_or("/");
        return Ok(format!("{prefix}{p}?{q}"));
    }
    let dir = match base_path.rfind('/') { Some(i) => &base_path[..=i], None => "/" };
    Ok(format!("{prefix}{}", http_norm_path(&format!("{dir}{loc}"))))
}

fn http_response_map(status: u16, headers: BTreeMap<String, String>, body: Vec<u8>, url: &str) -> Value {
    let hmap: BTreeMap<String, Value> = headers.into_iter().map(|(k, v)| (k, Value::str(v))).collect();
    let body_str = String::from_utf8_lossy(&body).into_owned();
    map_of(vec![
        ("status", Value::Int(status as i64)),
        ("body", Value::str(body_str)),
        ("body_bytes", Value::bytes(body)),
        ("headers", Value::map(hmap)),
        ("url", Value::str(url)),
    ])
}

fn http_decompress_body(headers: &BTreeMap<String, String>, body: Vec<u8>, node: &str) -> Result<Vec<u8>, AilError> {
    let enc = headers.get("content-encoding").map(|v| v.to_ascii_lowercase()).unwrap_or_default();
    let token = enc.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()).last().unwrap_or("");
    if token == "gzip" || token == "x-gzip" {
        return gzip_decompress_raw(&body, node).map_err(|e| err("E_HTTP", format!("http_request: gzip body decompress failed: {}", e.msg), node));
    }
    if token == "deflate" {
        let cap = 128 * 1024 * 1024;
        if let Ok(out) = pure_zlib_decompress(&body, cap) { return Ok(out); }
        if let Ok((out, _)) = inflate_raw(&body, cap) { return Ok(out); }
        return Err(err("E_HTTP", "http_request: deflate body decompress failed", node));
    }
    Ok(body)
}

fn http_clean_decompressed_headers(headers: &mut BTreeMap<String, String>, decoded_len: usize) {
    let had_enc = headers.keys().any(|k| k.eq_ignore_ascii_case("content-encoding"));
    if had_enc {
        headers.remove("content-encoding");
        headers.insert("content-length".to_string(), decoded_len.to_string());
    }
}

fn b_http_request(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("http_request", args, 1, 2, node)?;
    let url = sarg("http_request", args, 0, node)?.to_string();
    let opts = args.get(1).and_then(|v| v.as_map_ref());
    let method = opt_str(args, 1, "method", "GET").to_ascii_uppercase();
    let timeout = opt_int(args, 1, "timeout_s", 30).max(1);
    let follow = opts.and_then(|m| m.get("follow_redirects")).and_then(|v| v.as_bool()).unwrap_or(true);
    let max_redirects = opts.and_then(|m| m.get("max_redirects")).and_then(|v| v.as_int()).unwrap_or(5).max(0) as usize;
    let tls = tls_opts_from(opts);
    let decompress = opts.and_then(|m| m.get("decompress")).and_then(|v| v.as_bool()).unwrap_or(false);
    let mut body: Option<Vec<u8>> = None;
    if let Some(bv) = opts.and_then(|m| m.get("body")) {
        if bv.is_nil() { body = None; }
        else if let Some(sv) = bv.as_str_ref() { body = Some(sv.as_bytes().to_vec()); }
        else if let Some(bb) = bv.as_bytes_ref() { body = Some(bb.to_vec()); }
        else { body = Some(bv.to_json().unwrap_or_else(|_| bv.display()).into_bytes()); }
    }
    let mut headers: Vec<(String, String)> = Vec::new();
    if let Some(hs) = opts.and_then(|m| m.get("headers")).and_then(|v| v.as_map_ref()) {
        for (k, v) in hs.iter() {
            let val = csv_cell_text(v);
            if k.contains('\r') || k.contains('\n') || val.contains('\r') || val.contains('\n') {
                return Err(err("E_HTTP", "http_request: header names/values must not contain CR/LF", node));
            }
            headers.push((k.to_string(), val));
        }
    }
    if decompress && !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("accept-encoding")) {
        headers.push(("Accept-Encoding".to_string(), "gzip".to_string()));
    }
    let lower_url = url.to_ascii_lowercase();
    let scheme_supported = |u: &str| -> bool {
        let l = u.to_ascii_lowercase();
        if l.starts_with("http://") { true }
        else if l.starts_with("https://") { openssl_api().is_some() }
        else { false }
    };
    if !scheme_supported(&url) {
        return http_curl_request(&url, &method, &headers, body.as_deref(), timeout, &tls, decompress, node);
    }
    let mut cur_url = url;
    let mut cur_method = method;
    let mut cur_body = body;
    for hop in 0..=max_redirects {
        if !scheme_supported(&cur_url) {
            return http_curl_request(&cur_url, &cur_method, &headers, cur_body.as_deref(), timeout, &tls, decompress, node);
        }
        let (scheme, host, port, path) = parse_http_url(&cur_url).map_err(|e| err("E_HTTP", format!("http_request: {e}"), node))?;
        let (status, resp_headers, resp_body) = http_native_once(&host, port, &path, &scheme, &cur_method, &headers, cur_body.as_deref(), timeout, &tls)
            .map_err(|e| if e.starts_with("tls:") || e.contains("TLS ") { err("E_TLS", format!("{cur_method} {cur_url}: {e}"), node) } else { err("E_HTTP", format!("{cur_method} {cur_url}: {e}"), node) })?;
        let is_redirect = matches!(status, 301 | 302 | 303 | 307 | 308);
        if follow && is_redirect {
            if let Some(loc) = resp_headers.get("location") {
                if hop >= max_redirects {
                    return Err(err("E_HTTP", format!("http_request: too many redirects (max {max_redirects})"), node));
                }
                let next = http_resolve_redirect(&cur_url, loc).map_err(|e| err("E_HTTP", format!("http_request: redirect: {e}"), node))?;
                if matches!(status, 303) || (matches!(status, 301 | 302) && cur_method != "GET" && cur_method != "HEAD") {
                    cur_method = "GET".to_string();
                    cur_body = None;
                }
                cur_url = next;
                continue;
            }
        }
        let mut resp_headers = resp_headers;
        let resp_body = if decompress {
            let decoded = http_decompress_body(&resp_headers, resp_body, node)?;
            http_clean_decompressed_headers(&mut resp_headers, decoded.len());
            decoded
        } else { resp_body };
        return Ok(http_response_map(status, resp_headers, resp_body, &cur_url));
    }
    Err(err("E_HTTP", "http_request: redirect loop", node))
}

fn http_curl_request(url: &str, method: &str, headers: &[(String, String)], body: Option<&[u8]>, timeout_s: i64, tls: &TlsOptions, decompress: bool, node: &str) -> Result<Value, AilError> {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let base = std::env::temp_dir().join(format!("ail2_http_{}_{}", std::process::id(), stamp));
    let hdr_path = base.with_extension("hdr");
    let body_path = base.with_extension("body");
    let in_path = base.with_extension("in");
    if let Some(b) = body {
        std::fs::write(&in_path, b).map_err(|e| err("E_IO", format!("http_request: temp file: {e}"), node))?;
    }
    let mut cmd = std::process::Command::new("curl");
    cmd.args(["-sS", "-L", "--max-time", &timeout_s.max(1).to_string(), "-X", method, "-D", hdr_path.to_str().unwrap_or(""), "-o", body_path.to_str().unwrap_or(""), "-w", "%{http_code}"]);
    if decompress { cmd.arg("--compressed"); }
    if !tls.verify { cmd.arg("-k"); }
    if let Some(cf) = &tls.ca_file { cmd.args(["--cacert", cf]); }
    if let Some(cp) = &tls.ca_path { cmd.args(["--capath", cp]); }
    if let Some(cf) = &tls.cert_file { cmd.args(["--cert", cf]); }
    if let Some(kf) = &tls.key_file { cmd.args(["--key", kf]); }
    for (k, v) in headers { cmd.args(["-H", &format!("{k}: {v}")]); }
    if body.is_some() { cmd.args(["--data-binary", &format!("@{}", in_path.to_string_lossy())]); }
    cmd.arg(url);
    let out = cmd.output().map_err(|e| { let _ = std::fs::remove_file(&in_path); err("E_IO", format!("curl not available (needed for https/other schemes): {e}"), node) })?;
    let status = String::from_utf8_lossy(&out.stdout).trim().parse::<u16>().unwrap_or(0);
    let resp_body = std::fs::read(&body_path).unwrap_or_default();
    let hdr_text = std::fs::read(&hdr_path).map(|b| String::from_utf8_lossy(&b).to_string()).unwrap_or_default();
    let _ = std::fs::remove_file(&hdr_path);
    let _ = std::fs::remove_file(&body_path);
    let _ = std::fs::remove_file(&in_path);
    if status == 0 && !out.status.success() {
        return Err(err("E_HTTP", format!("{method} {url} failed: {}", String::from_utf8_lossy(&out.stderr).trim()), node));
    }
    let mut resp_headers: BTreeMap<String, String> = BTreeMap::new();
    if let Some(last) = hdr_text.split("\r\n\r\n").filter(|b| !b.trim().is_empty()).last() {
        let _ = http_parse_response_headers(last);
        let mut lines = last.split("\r\n");
        lines.next();
        for line in lines {
            if let Some(i) = line.find(':') {
                let k = line[..i].trim().to_ascii_lowercase();
                let val = line[i + 1..].trim().to_string();
                resp_headers.entry(k).and_modify(|old| { old.push_str(", "); old.push_str(&val); }).or_insert(val);
            }
        }
    }
    if decompress { http_clean_decompressed_headers(&mut resp_headers, resp_body.len()); }
    Ok(http_response_map(status, resp_headers, resp_body, url))
}

fn http_decode_chunked_sink<R: std::io::Read + ?Sized>(stream: &mut R, work: &mut Vec<u8>, total_cap: u64, total: &mut u64, sink: &mut dyn FnMut(&[u8]) -> Result<(), String>) -> Result<(), String> {
    let mut cur = 0usize;
    loop {
        let line = loop {
            if let Some(rel) = http_find_bytes(&work[cur..], b"\r\n") {
                let l = String::from_utf8_lossy(&work[cur..cur + rel]).to_string();
                cur += rel + 2;
                break l;
            }
            let n = http_io_read(stream, work, "chunked body", 8 * 1024 * 1024)?;
            if n == 0 { return Err("unexpected EOF in chunked body".into()); }
        };
        let size_s = line.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_s, 16).map_err(|_| format!("bad chunk size: {size_s}"))?;
        if size == 0 {
            loop {
                if let Some(rel) = http_find_bytes(&work[cur..], b"\r\n") {
                    cur += rel + 2;
                    if rel == 0 { break; }
                    continue;
                }
                let n = http_io_read(stream, work, "chunked trailers", 8 * 1024 * 1024)?;
                if n == 0 { return Err("unexpected EOF in chunked trailers".into()); }
            }
            break;
        }
        if *total + size as u64 > total_cap { return Err(format!("response body exceeds limit ({total_cap} bytes)")); }
        while work.len() < cur + size + 2 {
            let n = http_io_read(stream, work, "chunked body", 8 * 1024 * 1024)?;
            if n == 0 { return Err("unexpected EOF in chunk data".into()); }
        }
        sink(&work[cur..cur + size])?;
        *total += size as u64;
        if &work[cur + size..cur + size + 2] != b"\r\n" { return Err("malformed chunk terminator".into()); }
        cur += size + 2;
        work.drain(..cur);
        cur = 0;
    }
    work.drain(..cur);
    Ok(())
}

fn http_connect_and_head(host: &str, port: u16, path: &str, scheme: &str, method: &str, headers: &[(String, String)], body: Option<&[u8]>, timeout_s: i64, tls: &TlsOptions) -> Result<(HttpStream, u16, BTreeMap<String, String>, Vec<u8>), String> {
    use std::io::Write;
    let tcp = http_connect_tcp(host, port, timeout_s)?;
    let mut stream = if scheme.eq_ignore_ascii_case("https") {
        HttpStream::Tls(tls_connect(tcp, host, tls, timeout_s)?)
    } else {
        HttpStream::Plain(tcp)
    };
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {}\r\nUser-Agent: ail2\r\nAccept: */*\r\nConnection: close\r\n", http_host_header(host, port, scheme));
    for (k, v) in headers {
        let lk = k.to_ascii_lowercase();
        if lk == "host" || lk == "connection" || lk == "content-length" || lk == "transfer-encoding" { continue; }
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    if body.is_some() || matches!(method, "POST" | "PUT" | "PATCH") {
        req.push_str(&format!("Content-Length: {}\r\n", body.map(|b| b.len()).unwrap_or(0)));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).map_err(|e| format!("write request: {e}"))?;
    if let Some(b) = body { stream.write_all(b).map_err(|e| format!("write request body: {e}"))?; }
    stream.flush().map_err(|e| format!("flush request: {e}"))?;
    let mut buf: Vec<u8> = Vec::new();
    let header_end;
    loop {
        if let Some(pos) = http_find_bytes(&buf, b"\r\n\r\n") {
            if pos > 65536 { return Err("response headers too large".into()); }
            header_end = pos;
            break;
        }
        if buf.len() > 65536 { return Err("response headers too large".into()); }
        let n = http_io_read(&mut stream, &mut buf, "response headers", 8 * 1024 * 1024)?;
        if n == 0 { return Err("unexpected EOF while reading response headers".into()); }
    }
    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let (status, resp_headers) = http_parse_response_headers(&head)?;
    Ok((stream, status, resp_headers, buf[header_end + 4..].to_vec()))
}

fn http_native_download(url: &str, path: &str, method: &str, headers: &[(String, String)], body: Option<Vec<u8>>, timeout_s: i64, follow: bool, max_redirects: usize, tls: &TlsOptions, node: &str) -> Result<Value, AilError> {
    use std::io::Write;
    let mut cur_url = url.to_string();
    let mut cur_method = method.to_string();
    let mut cur_body = body;
    let scheme_supported = |u: &str| -> bool {
        let l = u.to_ascii_lowercase();
        if l.starts_with("http://") { true }
        else if l.starts_with("https://") { openssl_api().is_some() }
        else { false }
    };
    for hop in 0..=max_redirects {
        if !scheme_supported(&cur_url) {
            return http_curl_download(&cur_url, path, &cur_method, headers, cur_body.as_deref(), timeout_s, tls, node);
        }
        let (scheme, host, port, upath) = parse_http_url(&cur_url).map_err(|e| err("E_HTTP", format!("http_download: {e}"), node))?;
        let (mut stream, status, resp_headers, work) = http_connect_and_head(&host, port, &upath, &scheme, &cur_method, headers, cur_body.as_deref(), timeout_s, tls)
            .map_err(|e| if e.starts_with("tls:") || e.contains("TLS ") { err("E_TLS", format!("{cur_method} {cur_url}: {e}"), node) } else { err("E_HTTP", format!("{cur_method} {cur_url}: {e}"), node) })?;
        if follow && matches!(status, 301 | 302 | 303 | 307 | 308) {
            if let Some(loc) = resp_headers.get("location") {
                if hop >= max_redirects { return Err(err("E_HTTP", format!("http_download: too many redirects (max {max_redirects})"), node)); }
                let next = http_resolve_redirect(&cur_url, loc).map_err(|e| err("E_HTTP", format!("http_download: redirect: {e}"), node))?;
                if matches!(status, 303) || (matches!(status, 301 | 302) && cur_method != "GET" && cur_method != "HEAD") {
                    cur_method = "GET".to_string();
                    cur_body = None;
                }
                cur_url = next;
                continue;
            }
        }
        if let Some(parent) = std::path::Path::new(path).parent() {
            if !parent.as_os_str().is_empty() { let _ = std::fs::create_dir_all(parent); }
        }
        let mut file = std::fs::File::create(path).map_err(|e| err("E_IO", format!("http_download: create {path}: {e}"), node))?;
        let cap: u64 = 4 * 1024 * 1024 * 1024;
        let mut total: u64 = 0;
        let chunked = resp_headers.get("transfer-encoding").map(|v| v.to_ascii_lowercase().contains("chunked")).unwrap_or(false);
        let clen = resp_headers.get("content-length").and_then(|v| v.trim().parse::<u64>().ok());
        if cur_method == "HEAD" {
            // no body
        } else if chunked {
            let mut work = work;
            let mut sink = |chunk: &[u8]| -> Result<(), String> {
                file.write_all(chunk).map_err(|e| format!("write {path}: {e}"))
            };
            http_decode_chunked_sink(&mut stream, &mut work, cap, &mut total, &mut sink)
                .map_err(|e| err("E_HTTP", format!("http_download: {e}"), node))?;
        } else if let Some(n) = clen {
            if n > cap { return Err(err("E_HTTP", "http_download: response body exceeds 4 GiB", node)); }
            let first = work.len().min(n as usize);
            file.write_all(&work[..first]).map_err(|e| err("E_IO", format!("write {path}: {e}"), node))?;
            total = first as u64;
            let mut rest_work = work[first..].to_vec();
            rest_work.clear();
            let mut buf = [0u8; 16384];
            while total < n {
                use std::io::Read;
                let want = ((n - total) as usize).min(buf.len());
                let got = stream.read(&mut buf[..want]).map_err(|e| err("E_HTTP", format!("read {cur_url}: {e}"), node))?;
                if got == 0 { return Err(err("E_HTTP", "http_download: unexpected EOF in body", node)); }
                file.write_all(&buf[..got]).map_err(|e| err("E_IO", format!("write {path}: {e}"), node))?;
                total += got as u64;
            }
        } else {
            let mut first = work;
            file.write_all(&first).map_err(|e| err("E_IO", format!("write {path}: {e}"), node))?;
            total += first.len() as u64;
            first.clear();
            let mut buf = [0u8; 16384];
            loop {
                use std::io::Read;
                let got = stream.read(&mut buf).map_err(|e| err("E_HTTP", format!("read {cur_url}: {e}"), node))?;
                if got == 0 { break; }
                if total + got as u64 > cap { return Err(err("E_HTTP", "http_download: response body exceeds 4 GiB", node)); }
                file.write_all(&buf[..got]).map_err(|e| err("E_IO", format!("write {path}: {e}"), node))?;
                total += got as u64;
            }
        }
        file.flush().map_err(|e| err("E_IO", format!("write {path}: {e}"), node))?;
        let hmap: BTreeMap<String, Value> = resp_headers.into_iter().map(|(k, v)| (k, Value::str(v))).collect();
        return Ok(map_of(vec![
            ("status", Value::Int(status as i64)),
            ("path", Value::str(path)),
            ("bytes", Value::Int(total as i64)),
            ("headers", Value::map(hmap)),
            ("url", Value::str(cur_url.as_str())),
        ]));
    }
    Err(err("E_HTTP", "http_download: redirect loop", node))
}

fn http_curl_download(url: &str, path: &str, method: &str, headers: &[(String, String)], body: Option<&[u8]>, timeout_s: i64, tls: &TlsOptions, node: &str) -> Result<Value, AilError> {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let base = std::env::temp_dir().join(format!("ail2_dl_{}_{}", std::process::id(), stamp));
    let hdr_path = base.with_extension("hdr");
    let in_path = base.with_extension("in");
    if let Some(parent) = std::path::Path::new(path).parent() {
        if !parent.as_os_str().is_empty() { let _ = std::fs::create_dir_all(parent); }
    }
    if let Some(b) = body { std::fs::write(&in_path, b).map_err(|e| err("E_IO", format!("http_download: temp file: {e}"), node))?; }
    let mut cmd = std::process::Command::new("curl");
    cmd.args(["-sS", "-L", "--max-time", &timeout_s.max(1).to_string(), "-X", method, "-D", hdr_path.to_str().unwrap_or(""), "-o", path, "-w", "%{http_code}"]);
    if !tls.verify { cmd.arg("-k"); }
    if let Some(cf) = &tls.ca_file { cmd.args(["--cacert", cf]); }
    if let Some(cp) = &tls.ca_path { cmd.args(["--capath", cp]); }
    if let Some(cf) = &tls.cert_file { cmd.args(["--cert", cf]); }
    if let Some(kf) = &tls.key_file { cmd.args(["--key", kf]); }
    for (k, v) in headers { cmd.args(["-H", &format!("{k}: {v}")]); }
    if body.is_some() { cmd.args(["--data-binary", &format!("@{}", in_path.to_string_lossy())]); }
    cmd.arg(url);
    let out = cmd.output().map_err(|e| { let _ = std::fs::remove_file(&in_path); err("E_IO", format!("curl not available (needed for https): {e}"), node) })?;
    let status = String::from_utf8_lossy(&out.stdout).trim().parse::<u16>().unwrap_or(0);
    let hdr_text = std::fs::read(&hdr_path).map(|b| String::from_utf8_lossy(&b).to_string()).unwrap_or_default();
    let _ = std::fs::remove_file(&hdr_path);
    let _ = std::fs::remove_file(&in_path);
    if status == 0 && !out.status.success() {
        return Err(err("E_HTTP", format!("{method} {url} failed: {}", String::from_utf8_lossy(&out.stderr).trim()), node));
    }
    let bytes = std::fs::metadata(path).map(|m| m.len() as i64).unwrap_or(0);
    let mut resp_headers: BTreeMap<String, String> = BTreeMap::new();
    if let Some(last) = hdr_text.split("\r\n\r\n").filter(|b| !b.trim().is_empty()).last() {
        let mut lines = last.split("\r\n");
        lines.next();
        for line in lines {
            if let Some(i) = line.find(':') {
                let k = line[..i].trim().to_ascii_lowercase();
                let val = line[i + 1..].trim().to_string();
                resp_headers.entry(k).and_modify(|old| { old.push_str(", "); old.push_str(&val); }).or_insert(val);
            }
        }
    }
    let hmap: BTreeMap<String, Value> = resp_headers.into_iter().map(|(k, v)| (k, Value::str(v))).collect();
    Ok(map_of(vec![
        ("status", Value::Int(status as i64)),
        ("path", Value::str(path)),
        ("bytes", Value::Int(bytes)),
        ("headers", Value::map(hmap)),
        ("url", Value::str(url)),
    ]))
}

fn b_http_download(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("http_download", args, 2, 3, node)?;
    let url = sarg("http_download", args, 0, node)?.to_string();
    let path = sarg("http_download", args, 1, node)?.to_string();
    let opts = args.get(2).and_then(|v| v.as_map_ref());
    let method = opt_str(args, 2, "method", "GET").to_ascii_uppercase();
    let timeout = opt_int(args, 2, "timeout_s", 30).max(1);
    let follow = opts.and_then(|m| m.get("follow_redirects")).and_then(|v| v.as_bool()).unwrap_or(true);
    let max_redirects = opts.and_then(|m| m.get("max_redirects")).and_then(|v| v.as_int()).unwrap_or(5).max(0) as usize;
    let tls = tls_opts_from(opts);
    let mut body: Option<Vec<u8>> = None;
    if let Some(bv) = opts.and_then(|m| m.get("body")) {
        if bv.is_nil() { body = None; }
        else if let Some(sv) = bv.as_str_ref() { body = Some(sv.as_bytes().to_vec()); }
        else if let Some(bb) = bv.as_bytes_ref() { body = Some(bb.to_vec()); }
        else { body = Some(bv.to_json().unwrap_or_else(|_| bv.display()).into_bytes()); }
    }
    let mut headers: Vec<(String, String)> = Vec::new();
    if let Some(hs) = opts.and_then(|m| m.get("headers")).and_then(|v| v.as_map_ref()) {
        for (k, v) in hs.iter() {
            let val = csv_cell_text(v);
            if k.contains('\r') || k.contains('\n') || val.contains('\r') || val.contains('\n') {
                return Err(err("E_HTTP", "http_download: header names/values must not contain CR/LF", node));
            }
            headers.push((k.to_string(), val));
        }
    }
    let lower = url.to_ascii_lowercase();
    let native_ok = lower.starts_with("http://") || (lower.starts_with("https://") && openssl_api().is_some());
    if native_ok {
        http_native_download(&url, &path, &method, &headers, body, timeout, follow, max_redirects, &tls, node)
    } else {
        http_curl_download(&url, &path, &method, &headers, body.as_deref(), timeout, &tls, node)
    }
}

fn b_http_get(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("http_get", args, 1, 2, node)?;
    let url = sarg("http_get", args, 0, node)?.to_string();
    let mut opts = BTreeMap::new();
    opts.insert("method".to_string(), Value::str("GET"));
    if let Some(m) = args.get(1).and_then(|v| v.as_map_ref()) {
        for (k, v) in m.iter() { opts.insert(k.to_string(), v.clone()); }
    }
    b_http_request(&[Value::str(url), Value::map(opts)], node)
}

fn b_http_post(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("http_post", args, 2, 3, node)?;
    let url = sarg("http_post", args, 0, node)?.to_string();
    let mut opts = BTreeMap::new();
    if let Some(m) = args.get(2).and_then(|v| v.as_map_ref()) {
        for (k, v) in m.iter() { opts.insert(k.to_string(), v.clone()); }
    }
    opts.insert("method".to_string(), Value::str("POST"));
    opts.insert("body".to_string(), args[1].clone());
    b_http_request(&[Value::str(url), Value::map(opts)], node)
}

// ---------------- URL helpers ----------------

fn pct_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(*b, b'-' | b'_' | b'.' | b'~') { out.push(*b as char); }
        else { out.push('%'); out.push_str(&format!("{:02X}", b)); }
    }
    out
}

fn pct_decode(s: &str, plus_space: bool) -> Result<String, String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            if i + 2 >= b.len() { return Err("truncated percent escape".into()); }
            let h = |c: u8| -> Option<u8> { match c { b'0'..=b'9' => Some(c-b'0'), b'a'..=b'f' => Some(c-b'a'+10), b'A'..=b'F' => Some(c-b'A'+10), _ => None } };
            let hi = h(b[i+1]).ok_or("invalid percent escape")?;
            let lo = h(b[i+2]).ok_or("invalid percent escape")?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(if plus_space && b[i] == b'+' { b' ' } else { b[i] });
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| "decoded bytes are not UTF-8".into())
}

fn b_url_encode(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("url_encode", args, 1, 1, node)?;
    Ok(Value::str(pct_encode(sarg("url_encode", args, 0, node)?)))
}

fn b_url_build_query(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("url_build_query", args, 1, 1, node)?;
    let m = args[0].as_map_ref().ok_or_else(|| err("E_TYPE", "url_build_query: expects a map", node))?;
    let mut parts: Vec<String> = Vec::new();
    for (k, v) in m.iter() {
        let vs = if let Some(s) = v.as_str_ref() { s.to_string() } else if v.is_nil() { String::new() } else { v.display() };
        parts.push(format!("{}={}", pct_encode(k.as_str()), pct_encode(&vs)));
    }
    Ok(Value::str(parts.join("&")))
}

fn b_url_decode(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("url_decode", args, 1, 1, node)?;
    pct_decode(sarg("url_decode", args, 0, node)?, true).map(Value::str).map_err(|e| err("E_ENCODING", format!("url_decode: {e}"), node))
}

fn b_parse_query(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("parse_query", args, 1, 1, node)?;
    let q = sarg("parse_query", args, 0, node)?.trim_start_matches('?');
    let mut m = BTreeMap::new();
    if !q.is_empty() {
        for part in q.split('&') {
            if part.is_empty() { continue; }
            let (k, v) = match part.find('=') { Some(i) => (&part[..i], &part[i+1..]), None => (part, "") };
            let kd = pct_decode(k, true).map_err(|e| err("E_ENCODING", e, node))?;
            let vd = pct_decode(v, true).map_err(|e| err("E_ENCODING", e, node))?;
            m.insert(kd, Value::str(vd));
        }
    }
    Ok(Value::map(m))
}

fn b_parse_url(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("parse_url", args, 1, 1, node)?;
    let raw = sarg("parse_url", args, 0, node)?;
    let (scheme, rest) = if let Some(i) = raw.find("://") { (&raw[..i], &raw[i+3..]) } else { ("", raw) };
    let (no_frag, fragment) = match rest.find('#') { Some(i) => (&rest[..i], Some(&rest[i+1..])), None => (rest, None) };
    let (main, query) = match no_frag.find('?') { Some(i) => (&no_frag[..i], Some(&no_frag[i+1..])), None => (no_frag, None) };
    let (authority, path) = match main.find('/') { Some(i) => (&main[..i], &main[i..]), None => (main, "") };
    let (host, port) = if scheme.is_empty() && !raw.starts_with("//") {
        ("", Value::Nil)
    } else {
        match authority.rfind(':') {
            Some(i) if authority[i+1..].chars().all(|c| c.is_ascii_digit()) && i + 1 < authority.len() => {
                (&authority[..i], authority[i+1..].parse::<i64>().map(Value::Int).unwrap_or(Value::Nil))
            }
            _ => (authority, Value::Nil),
        }
    };
    let path_s = if path.is_empty() && !scheme.is_empty() { "/".to_string() } else { path.to_string() };
    let mut m = BTreeMap::new();
    m.insert("scheme".into(), Value::str(scheme));
    m.insert("host".into(), Value::str(host));
    m.insert("port".into(), port);
    m.insert("path".into(), Value::str(path_s));
    m.insert("query".into(), match query { Some(q) => Value::str(q), None => Value::Nil });
    m.insert("fragment".into(), match fragment { Some(f) => Value::str(f), None => Value::Nil });
    Ok(Value::map(m))
}

// ---------------- date / time (UTC) ----------------

fn now_ms_i64() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn b_now_ms(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("now_ms", args, 0, 0, node)?;
    Ok(Value::Int(now_ms_i64()))
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    (y + if m <= 2 { 1 } else { 0 }, m, d)
}

fn is_leap(y: i64) -> bool { (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 }
fn days_in_month(y: i64, m: i64) -> i64 {
    match m { 1|3|5|7|8|10|12 => 31, 4|6|9|11 => 30, 2 => if is_leap(y) { 29 } else { 28 }, _ => 0 }
}

fn parse_iso_ms(s: &str) -> Result<i64, String> {
    let t = s.trim();
    if t.len() < 10 { return Err(format!("expected ISO date YYYY-MM-DD..., got {s:?}")); }
    let b = t.as_bytes();
    if b[4] != b'-' || b[7] != b'-' { return Err(format!("expected YYYY-MM-DD, got {s:?}")); }
    let y: i64 = t[0..4].parse().map_err(|_| "invalid year".to_string())?;
    let mo: i64 = t[5..7].parse().map_err(|_| "invalid month".to_string())?;
    let d: i64 = t[8..10].parse().map_err(|_| "invalid day".to_string())?;
    if !(1..=12).contains(&mo) { return Err(format!("month out of range: {mo}")); }
    if d < 1 || d > days_in_month(y, mo) { return Err(format!("day out of range: {d}")); }
    let mut hour = 0i64; let mut min = 0i64; let mut sec = 0i64; let mut ms = 0i64; let mut offset_min = 0i64;
    if t.len() > 10 {
        if b[10] != b'T' && b[10] != b' ' { return Err(format!("expected T between date and time in {s:?}")); }
        let rest = &t[11..];
        let (time_part, off_part) = if let Some(stripped) = rest.strip_suffix('Z') { (stripped, "Z") }
            else if let Some(i) = rest.rfind(|c| c == '+' || c == '-') { (&rest[..i], &rest[i..]) }
            else { (rest, "") };
        let mut tp = time_part;
        if let Some(dot) = tp.find('.') {
            let frac = &tp[dot+1..];
            tp = &tp[..dot];
            let mut f = frac.chars().take(3).collect::<String>();
            while f.len() < 3 { f.push('0'); }
            ms = f.parse().map_err(|_| "invalid milliseconds".to_string())?;
        }
        let pieces: Vec<&str> = tp.split(':').collect();
        if pieces.len() < 2 || pieces.len() > 3 { return Err(format!("invalid time {time_part:?}")); }
        hour = pieces[0].parse().map_err(|_| "invalid hour".to_string())?;
        min = pieces[1].parse().map_err(|_| "invalid minute".to_string())?;
        sec = if pieces.len() == 3 { pieces[2].parse().map_err(|_| "invalid second".to_string())? } else { 0 };
        if !(0..=23).contains(&hour) || !(0..=59).contains(&min) || !(0..=59).contains(&sec) { return Err("time out of range".into()); }
        if off_part != "" && off_part != "Z" {
            let sign = if off_part.starts_with('-') { -1 } else { 1 };
            let op = &off_part[1..];
            let (oh, om) = if let Some(i) = op.find(':') { (&op[..i], &op[i+1..]) }
                else if op.len() == 4 { (&op[..2], &op[2..]) } else { return Err(format!("invalid timezone offset {off_part:?}")); };
            let oh: i64 = oh.parse().map_err(|_| "invalid timezone hour".to_string())?;
            let om: i64 = om.parse().map_err(|_| "invalid timezone minute".to_string())?;
            if oh > 23 || om > 59 { return Err("timezone offset out of range".into()); }
            offset_min = sign * (oh * 60 + om);
        }
    }
    let days = days_from_civil(y, mo, d);
    Ok(((days * 86400 + hour * 3600 + min * 60 + sec - offset_min * 60) * 1000) + ms)
}

fn date_comps(ms: i64) -> (i64, i64, i64, i64, i64, i64, i64, i64, i64) {
    let days = ms.div_euclid(86_400_000);
    let rem = ms.rem_euclid(86_400_000);
    let (y, mo, d) = civil_from_days(days);
    let hour = rem / 3_600_000;
    let min = (rem % 3_600_000) / 60_000;
    let sec = (rem % 60_000) / 1000;
    let milli = rem % 1000;
    let wd = (days + 4).rem_euclid(7); // 0=Sunday
    let doy = days - days_from_civil(y, 1, 1) + 1;
    (y, mo, d, hour, min, sec, milli, wd, doy)
}

const MONTH_NAMES: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const WEEKDAY_NAMES: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

fn format_iso(ms: i64, fmt: &str, offset_min: i64) -> String {
    let (y, mo, d, hour, min, sec, milli, wd, doy) = date_comps(ms + offset_min * 60_000);
    let mut out = String::new();
    let chars: Vec<char> = fmt.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '%' && i + 1 < chars.len() {
            i += 1;
            match chars[i] {
                'Y' => out.push_str(&format!("{:04}", y)),
                'y' => out.push_str(&format!("{:02}", y.rem_euclid(100))),
                'C' => out.push_str(&format!("{:02}", y.div_euclid(100))),
                'm' => out.push_str(&format!("{:02}", mo)),
                'd' => out.push_str(&format!("{:02}", d)),
                'H' => out.push_str(&format!("{:02}", hour)),
                'M' => out.push_str(&format!("{:02}", min)),
                'S' => out.push_str(&format!("{:02}", sec)),
                'f' => out.push_str(&format!("{:03}", milli)),
                's' => out.push_str(&format!("{}", ms.div_euclid(1000))),
                'j' => out.push_str(&format!("{:03}", doy)),
                'u' => { let u = if wd == 0 { 7 } else { wd }; out.push_str(&format!("{}", u)); }
                'w' => out.push_str(&format!("{}", wd)),
                'e' => out.push_str(&format!("{:2}", d)),
                'b' => out.push_str(&MONTH_NAMES[(mo - 1).clamp(0, 11) as usize][..3]),
                'B' => out.push_str(MONTH_NAMES[(mo - 1).clamp(0, 11) as usize]),
                'a' => out.push_str(&WEEKDAY_NAMES[wd.clamp(0, 6) as usize][..3]),
                'A' => out.push_str(WEEKDAY_NAMES[wd.clamp(0, 6) as usize]),
                'I' => { let h12 = hour % 12; out.push_str(&format!("{:02}", if h12 == 0 { 12 } else { h12 })); }
                'p' => out.push_str(if hour < 12 { "AM" } else { "PM" }),
                'F' => out.push_str(&format!("{:04}-{:02}-{:02}", y, mo, d)),
                'T' => out.push_str(&format!("{:02}:{:02}:{:02}", hour, min, sec)),
                'R' => out.push_str(&format!("{:02}:{:02}", hour, min)),
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'z' => {
                    let sign = if offset_min < 0 { '-' } else { '+' };
                    let a = offset_min.abs();
                    out.push_str(&format!("{}{:02}{:02}", sign, a / 60, a % 60));
                }
                ':' => {
                    if i + 1 < chars.len() && chars[i+1] == 'z' {
                        let sign = if offset_min < 0 { '-' } else { '+' };
                        let a = offset_min.abs();
                        out.push_str(&format!("{}{:02}:{:02}", sign, a / 60, a % 60));
                        i += 1;
                    } else { out.push(':'); }
                }
                '.' => {
                    if i + 2 < chars.len() && chars[i + 1] == '3' && chars[i + 2] == 'f' {
                        out.push('.'); out.push_str(&format!("{:03}", milli)); i += 2;
                    } else { out.push('.'); }
                }
                '%' => out.push('%'),
                c => { out.push('%'); out.push(c); }
            }
        } else { out.push(chars[i]); }
        i += 1;
    }
    out
}

fn parse_rfc2822_ms(s: &str) -> Result<i64, String> {
    let t = s.trim();
    let t = if let Some(i) = t.find(',') { t[i + 1..].trim() } else { t };
    let parts: Vec<&str> = t.split_whitespace().collect();
    if parts.len() < 4 { return Err(format!("not an RFC 2822 date: {s:?}")); }
    let d: i64 = parts[0].trim_end_matches(|c: char| c.is_ascii_alphabetic()).parse().map_err(|_| "invalid RFC2822 day".to_string())?;
    let mon_s = parts[1].to_ascii_lowercase();
    let mo = MONTH_NAMES.iter().position(|m| m.to_ascii_lowercase().starts_with(&mon_s[..mon_s.len().min(3)]) && mon_s.len() >= 3)
        .map(|i| i as i64 + 1).ok_or_else(|| format!("invalid RFC2822 month {:?}", parts[1]))?;
    let y: i64 = parts[2].parse().map_err(|_| "invalid RFC2822 year".to_string())?;
    let y = if y < 100 { if y >= 70 { 1900 + y } else { 2000 + y } } else { y };
    let tp: Vec<&str> = parts[3].split(':').collect();
    if tp.len() < 2 || tp.len() > 3 { return Err(format!("invalid RFC2822 time {:?}", parts[3])); }
    let hour: i64 = tp[0].parse().map_err(|_| "invalid RFC2822 hour".to_string())?;
    let min: i64 = tp[1].parse().map_err(|_| "invalid RFC2822 minute".to_string())?;
    let (sec, ms) = if tp.len() == 3 {
        if let Some((s0, f)) = tp[2].split_once('.') {
            let sv: i64 = s0.parse().map_err(|_| "invalid RFC2822 second".to_string())?;
            let mut f3: String = f.chars().take(3).collect(); while f3.len() < 3 { f3.push('0'); }
            (sv, f3.parse::<i64>().map_err(|_| "invalid RFC2822 fraction".to_string())?)
        } else { (tp[2].parse().map_err(|_| "invalid RFC2822 second".to_string())?, 0) }
    } else { (0, 0) };
    if !(1..=12).contains(&mo) || d < 1 || d > days_in_month(y, mo) { return Err("RFC2822 date out of range".into()); }
    if !(0..=23).contains(&hour) || !(0..=59).contains(&min) || !(0..=59).contains(&sec) { return Err("RFC2822 time out of range".into()); }
    let mut offset_min = 0i64;
    if let Some(tz) = parts.get(4) {
        let up = tz.to_ascii_uppercase();
        if matches!(up.as_str(), "GMT" | "UTC" | "UT" | "Z") { offset_min = 0; }
        else if up.len() == 5 && (up.starts_with('+') || up.starts_with('-')) {
            let sign = if up.starts_with('-') { -1 } else { 1 };
            let oh: i64 = up[1..3].parse().map_err(|_| "invalid RFC2822 offset".to_string())?;
            let om: i64 = up[3..5].parse().map_err(|_| "invalid RFC2822 offset".to_string())?;
            if oh > 23 || om > 59 { return Err("RFC2822 offset out of range".into()); }
            offset_min = sign * (oh * 60 + om);
        } else if up.len() == 6 && up.contains(':') {
            let sign = if up.starts_with('-') { -1 } else { 1 };
            let oh: i64 = up[1..3].parse().map_err(|_| "invalid RFC2822 offset".to_string())?;
            let om: i64 = up[4..6].parse().map_err(|_| "invalid RFC2822 offset".to_string())?;
            offset_min = sign * (oh * 60 + om);
        } else {
            return Err(format!("unsupported RFC2822 zone {tz:?}"));
        }
    }
    let days = days_from_civil(y, mo, d);
    Ok(((days * 86400 + hour * 3600 + min * 60 + sec - offset_min * 60) * 1000) + ms)
}

fn b_date_parse(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("date_parse", args, 1, 1, node)?;
    let s = sarg("date_parse", args, 0, node)?;
    match parse_iso_ms(s) {
        Ok(v) => Ok(Value::Int(v)),
        Err(e) => match parse_rfc2822_ms(s) {
            Ok(v) => Ok(Value::Int(v)),
            Err(_) => Err(err("E_DATE", format!("date_parse: {e}"), node)),
        }
    }
}


#[derive(Clone)]
struct TzData {
    transitions: Vec<i64>,
    trans_types: Vec<u8>,
    types: Vec<(i32, bool)>,
}

impl TzData {
    fn default_type(&self) -> usize {
        self.types.iter().position(|(_, dst)| !*dst).unwrap_or(0)
    }
    fn offset_sec(&self, unix_sec: i64) -> i64 {
        let pos = self.transitions.partition_point(|&t| t <= unix_sec);
        let idx = if pos == 0 { self.default_type() } else { *self.trans_types.get(pos - 1).unwrap_or(&0) as usize };
        self.types.get(idx).map(|(o, _)| *o as i64).unwrap_or(0)
    }
}

fn tz_be_u32(b: &[u8], off: usize) -> Result<u32, String> {
    let a = b.get(off..off + 4).ok_or_else(|| "truncated TZif header".to_string())?;
    Ok(u32::from_be_bytes([a[0], a[1], a[2], a[3]]))
}
fn tz_be_i32(b: &[u8], off: usize) -> Result<i32, String> {
    let a = b.get(off..off + 4).ok_or_else(|| "truncated TZif data".to_string())?;
    Ok(i32::from_be_bytes([a[0], a[1], a[2], a[3]]))
}
fn tz_be_i64(b: &[u8], off: usize) -> Result<i64, String> {
    let a = b.get(off..off + 8).ok_or_else(|| "truncated TZif data".to_string())?;
    Ok(i64::from_be_bytes([a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7]]))
}

fn parse_tzif(bytes: &[u8]) -> Result<TzData, String> {
    if bytes.len() < 44 || &bytes[0..4] != b"TZif" { return Err("invalid TZif file".into()); }
    let version = bytes[4];
    let big = !(version == 0 || version == b'1');
    let ts_size: usize = if big { 8 } else { 4 };
    let parse_hdr = |off: usize| -> Result<(usize, usize, usize, usize, usize, usize), String> {
        if bytes.get(off..off + 4) != Some(b"TZif") { return Err("invalid TZif header".into()); }
        Ok((
            tz_be_u32(bytes, off + 20)? as usize, // isutcnt
            tz_be_u32(bytes, off + 24)? as usize, // isstdcnt
            tz_be_u32(bytes, off + 28)? as usize, // leapcnt
            tz_be_u32(bytes, off + 32)? as usize, // timecnt
            tz_be_u32(bytes, off + 36)? as usize, // typecnt
            tz_be_u32(bytes, off + 40)? as usize, // charcnt
        ))
    };
    let (mut isut, mut isstd, mut leap, mut timecnt, mut typecnt, mut charcnt) = parse_hdr(0)?;
    let mut data_off: usize = 44;
    if big {
        let v1_len = timecnt * 4 + timecnt + typecnt * 6 + charcnt + leap * 8 + isstd + isut;
        data_off = 44 + v1_len;
        if bytes.len() < data_off + 44 { return Err("truncated TZif v2 block".into()); }
        let c = parse_hdr(data_off)?;
        isut = c.0; isstd = c.1; leap = c.2; timecnt = c.3; typecnt = c.4; charcnt = c.5;
        data_off += 44;
    }
    if typecnt == 0 { return Err("TZif has no local time types".into()); }
    let need = timecnt * ts_size + timecnt + typecnt * 6 + charcnt + leap * (ts_size + 4) + isstd + isut;
    if bytes.len() < data_off + need { return Err("truncated TZif data".into()); }
    let mut off = data_off;
    let mut transitions = Vec::with_capacity(timecnt);
    for _ in 0..timecnt {
        if ts_size == 8 { transitions.push(tz_be_i64(bytes, off)?); off += 8; }
        else { transitions.push(tz_be_i32(bytes, off)? as i64); off += 4; }
    }
    let trans_types = bytes[off..off + timecnt].to_vec();
    off += timecnt;
    if trans_types.iter().any(|&t| t as usize >= typecnt) { return Err("TZif bad type index".into()); }
    let mut types = Vec::with_capacity(typecnt);
    for _ in 0..typecnt {
        let utoff = tz_be_i32(bytes, off)?;
        let isdst = bytes[off + 4] != 0;
        types.push((utoff, isdst));
        off += 6;
    }
    Ok(TzData { transitions, trans_types, types })
}

fn parse_fixed_offset_string(s: &str) -> Option<i64> {
    let t = s.trim();
    if matches!(t, "Z" | "UTC" | "GMT" | "Etc/UTC" | "Etc/GMT") { return Some(0); }
    let rest = if let Some(r) = t.strip_prefix("UTC").or_else(|| t.strip_prefix("GMT")) { r } else { t };
    if rest.is_empty() { return Some(0); }
    let (sign, body) = if let Some(r) = rest.strip_prefix('+') { (1i64, r) }
        else if let Some(r) = rest.strip_prefix('-') { (-1i64, r) }
        else { return None; };
    let (hh, mm) = if let Some((h, m)) = body.split_once(':') {
        (h.parse::<i64>().ok()?, m.parse::<i64>().ok()?)
    } else if body.len() == 4 && body.chars().all(|c| c.is_ascii_digit()) {
        (body[..2].parse().ok()?, body[2..].parse().ok()?)
    } else {
        (body.parse::<i64>().ok()?, 0)
    };
    if hh > 23 || mm > 59 { return None; }
    let mins = sign * (hh * 60 + mm);
    if (-1440..=1440).contains(&mins) { Some(mins) } else { None }
}

fn tz_find_file(name: &str) -> Option<std::path::PathBuf> {
    if name.is_empty() || name.starts_with('/') || name.contains('\\') || name.contains('\0') || name.split('/').any(|p| p == ".." || p.is_empty()) {
        return None;
    }
    let mut dirs: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(d) = std::env::var("TZDIR") { if !d.is_empty() { dirs.push(std::path::PathBuf::from(d)); } }
    for d in ["/usr/share/zoneinfo", "/usr/share/lib/zoneinfo", "/etc/zoneinfo", "/usr/lib/zoneinfo"] {
        dirs.push(std::path::PathBuf::from(d));
    }
    for d in dirs {
        let p = d.join(name);
        if p.is_file() { return Some(p); }
    }
    None
}

fn tz_load_zone(name: &str) -> Result<TzData, String> {
    let p = tz_find_file(name).ok_or_else(|| format!("unknown time zone {name:?} (install tzdata or pass a fixed offset)"))?;
    let bytes = std::fs::read(&p).map_err(|e| format!("cannot read time zone {name:?}: {e}"))?;
    parse_tzif(&bytes).map_err(|e| format!("bad time zone {name:?}: {e}"))
}

enum TzSpec { FixedMin(i64), Zone(String) }

fn parse_tz_arg(v: &Value, node: &str) -> Result<TzSpec, AilError> {
    if let Some(i) = v.as_int() {
        if i < -1440 || i > 1440 { return Err(err("E_DATE", "tz offset out of range (-1440..1440 minutes)", node)); }
        return Ok(TzSpec::FixedMin(i));
    }
    if let Some(s) = v.as_str_ref() {
        if let Some(m) = parse_fixed_offset_string(s) { return Ok(TzSpec::FixedMin(m)); }
        return Ok(TzSpec::Zone(s.to_string()));
    }
    Err(err("E_DATE", "time zone must be an integer offset (minutes) or an IANA zone name", node))
}

fn tz_offset_sec_at(spec: &TzSpec, ms: i64, node: &str) -> Result<i64, AilError> {
    match spec {
        TzSpec::FixedMin(m) => Ok(m * 60),
        TzSpec::Zone(name) => {
            let data = tz_load_zone(name).map_err(|e| err("E_DATE", e, node))?;
            Ok(data.offset_sec(ms.div_euclid(1000)))
        }
    }
}

fn tz_offset_min_at(spec: &TzSpec, ms: i64, node: &str) -> Result<i64, AilError> {
    match spec {
        TzSpec::FixedMin(m) => Ok(*m),
        _ => Ok(tz_offset_sec_at(spec, ms, node)? / 60),
    }
}

fn tz_local_to_utc_sec(spec: &TzSpec, local_sec: i64, node: &str) -> Result<i64, AilError> {
    match spec {
        TzSpec::FixedMin(m) => Ok(local_sec - m * 60),
        TzSpec::Zone(name) => {
            let data = tz_load_zone(name).map_err(|e| err("E_DATE", e, node))?;
            let mut off = data.offset_sec(local_sec);
            for _ in 0..6 {
                let utc = local_sec - off;
                let noff = data.offset_sec(utc);
                if noff == off { return Ok(utc); }
                off = noff;
            }
            Ok(local_sec - off)
        }
    }
}

fn b_tz_offset(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("tz_offset", args, 2, 2, node)?;
    let ms = iarg("tz_offset", args, 1, node)?;
    let spec = parse_tz_arg(&args[0], node)?;
    Ok(Value::Int(tz_offset_min_at(&spec, ms, node)?))
}

fn b_date_format(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("date_format", args, 1, 3, node)?;
    let ms = iarg("date_format", args, 0, node)?;
    let fmt = if args.len() >= 2 { sarg("date_format", args, 1, node)? } else { "%Y-%m-%dT%H:%M:%S%.3fZ" };
    let spec = if args.len() == 3 { parse_tz_arg(&args[2], node)? } else { TzSpec::FixedMin(0) };
    let offset_min = tz_offset_min_at(&spec, ms, node)?;
    Ok(Value::str(format_iso(ms, fmt, offset_min)))
}

fn b_date_parts(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("date_parts", args, 1, 2, node)?;
    let ms = iarg("date_parts", args, 0, node)?;
    let spec = if args.len() == 2 { parse_tz_arg(&args[1], node)? } else { TzSpec::FixedMin(0) };
    let offset_min = tz_offset_min_at(&spec, ms, node)?;
    let (y, mo, d, hour, min, sec, milli, wd, doy) = date_comps(ms + offset_min * 60_000);
    Ok(map_of(vec![
        ("year", Value::Int(y)), ("month", Value::Int(mo)), ("day", Value::Int(d)),
        ("hour", Value::Int(hour)), ("minute", Value::Int(min)), ("second", Value::Int(sec)),
        ("ms", Value::Int(milli)), ("weekday", Value::Int(if wd == 0 { 7 } else { wd })),
        ("yearday", Value::Int(doy)), ("epoch_ms", Value::Int(ms)), ("tz_offset_min", Value::Int(offset_min)),
    ]))
}

fn b_date_from_parts(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("date_from_parts", args, 1, 1, node)?;
    let m = args[0].as_map_ref().ok_or_else(|| err("E_TYPE", "date_from_parts: expects a map {year,month,day,...}", node))?;
    let geti = |k: &str| -> Result<i64, AilError> {
        m.get(k).and_then(|v| v.as_int().or_else(|| v.as_num().map(|n| n as i64)))
            .ok_or_else(|| err("E_DATE", format!("date_from_parts: missing integer field `{k}`"), node))
    };
    let y = geti("year")?; let mo = geti("month")?; let d = geti("day")?;
    let hour = m.get("hour").and_then(|v| v.as_int()).unwrap_or(0);
    let min = m.get("minute").and_then(|v| v.as_int()).unwrap_or(0);
    let sec = m.get("second").and_then(|v| v.as_int()).unwrap_or(0);
    let milli = m.get("ms").and_then(|v| v.as_int()).unwrap_or(0);
    let offset_min = m.get("tz_offset_min").and_then(|v| v.as_int()).unwrap_or(0);
    if offset_min < -1440 || offset_min > 1440 { return Err(err("E_DATE", "date_from_parts: tz_offset_min out of range", node)); }
    if !(1..=12).contains(&mo) || d < 1 || d > days_in_month(y, mo) { return Err(err("E_DATE", "date_from_parts: month/day out of range", node)); }
    if !(0..=23).contains(&hour) || !(0..=59).contains(&min) || !(0..=59).contains(&sec) { return Err(err("E_DATE", "date_from_parts: time out of range", node)); }
    let spec = if let Some(tzv) = m.get("tz") {
        match tzv.as_str_ref() {
            Some(s) => parse_tz_arg(&Value::str(s), node)?,
            None => return Err(err("E_DATE", "date_from_parts: `tz` must be an IANA zone name string", node)),
        }
    } else { TzSpec::FixedMin(offset_min) };
    let local_sec = days_from_civil(y, mo, d) * 86400 + hour * 3600 + min * 60 + sec;
    let utc_sec = tz_local_to_utc_sec(&spec, local_sec, node)?;
    Ok(Value::Int(utc_sec.checked_mul(1000).and_then(|v| v.checked_add(milli)).ok_or_else(|| err("E_DATE", "date_from_parts: overflow", node))?))
}

fn unit_ms(unit: &str, node: &str) -> Result<i64, AilError> {
    match unit {
        "ms" => Ok(1), "s" => Ok(1000), "m" => Ok(60_000), "h" => Ok(3_600_000),
        "d" => Ok(86_400_000), "w" => Ok(7 * 86_400_000),
        other => Err(err("E_DATE", format!("unknown time unit {other:?} (use ms, s, m, h, d, w)"), node)),
    }
}

fn b_date_add(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("date_add", args, 3, 3, node)?;
    let ms = iarg("date_add", args, 0, node)?;
    let amount = iarg("date_add", args, 1, node)?;
    let unit = sarg("date_add", args, 2, node)?;
    let factor = unit_ms(unit, node)?;
    Ok(Value::Int(ms + amount.checked_mul(factor).ok_or_else(|| err("E_DATE", "date_add: overflow", node))?))
}

fn b_date_diff(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("date_diff", args, 2, 3, node)?;
    let a = iarg("date_diff", args, 0, node)?;
    let b = iarg("date_diff", args, 1, node)?;
    let unit = if args.len() == 3 { sarg("date_diff", args, 2, node)? } else { "ms" };
    let factor = unit_ms(unit, node)?;
    Ok(Value::Int((b - a) / factor))
}

// placeholder: csv/regex/sqlite/http implemented below

// temporary stubs (replaced below)

// ---------------- TOML parser / writer ----------------

#[derive(Clone, Debug)]
enum TVal {
    Str(String),
    Int(i64),
    Float(f64),
    Bool(bool),
    Arr(Vec<TVal>),
    Tab(BTreeMap<String, TVal>),
}

impl TVal {
    fn into_value(self) -> Value {
        match self {
            TVal::Str(s) => Value::str(s),
            TVal::Int(i) => Value::Int(i),
            TVal::Float(f) => Value::Num(f),
            TVal::Bool(b) => Value::Bool(b),
            TVal::Arr(xs) => Value::list(xs.into_iter().map(|x| x.into_value()).collect()),
            TVal::Tab(m) => {
                let mut bm = BTreeMap::new();
                for (k, v) in m { bm.insert(k, v.into_value()); }
                Value::map(bm)
            }
        }
    }
}

struct TomlParser<'a> {
    src: &'a str,
    cs: Vec<char>,
    pos: usize,
}

impl<'a> TomlParser<'a> {
    fn new(src: &'a str) -> Self { TomlParser { src, cs: src.chars().collect(), pos: 0 } }
    fn eof(&self) -> bool { self.pos >= self.cs.len() }
    fn peek(&self) -> Option<char> { self.cs.get(self.pos).copied() }
    fn peek_at(&self, n: usize) -> Option<char> { self.cs.get(self.pos + n).copied() }
    fn bump(&mut self) -> Option<char> { let c = self.peek(); if c.is_some() { self.pos += 1; } c }
    fn starts_with(&self, s: &str) -> bool {
        let mut p = self.pos;
        for ch in s.chars() {
            if self.cs.get(p) != Some(&ch) { return false; }
            p += 1;
        }
        true
    }
    fn err(&self, msg: impl Into<String>) -> String {
        let before: String = self.cs[..self.pos.min(self.cs.len())].iter().collect();
        let line = before.matches('\n').count() + 1;
        let col = before.rsplit('\n').next().map(|l| l.chars().count()).unwrap_or(0) + 1;
        format!("line {line}, col {col}: {}", msg.into())
    }
    fn skip_inline_ws(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t')) { self.pos += 1; }
    }
    fn skip_comment(&mut self) {
        if self.peek() == Some('#') {
            while let Some(c) = self.peek() { if c == '\n' { break; } self.pos += 1; }
        }
    }
    fn skip_ws_nl(&mut self) {
        loop {
            match self.peek() {
                Some(' ' | '\t' | '\r' | '\n') => { self.pos += 1; }
                Some('#') => { self.skip_comment(); }
                _ => break,
            }
        }
    }
    fn require_line_end(&mut self) -> Result<(), String> {
        self.skip_inline_ws();
        self.skip_comment();
        match self.peek() {
            None => Ok(()),
            Some('\n') => { self.pos += 1; Ok(()) }
            Some('\r') if self.peek_at(1) == Some('\n') => { self.pos += 2; Ok(()) }
            Some(c) => Err(self.err(format!("unexpected character {c:?} after value"))),
        }
    }
    fn parse_key_segment(&mut self) -> Result<String, String> {
        self.skip_inline_ws();
        match self.peek() {
            Some('"') => self.parse_basic_string(),
            Some('\'') => self.parse_literal_string(),
            Some(c) if c.is_ascii_alphanumeric() || c == '_' || c == '-' => {
                let start = self.pos;
                while let Some(x) = self.peek() { if x.is_ascii_alphanumeric() || x == '_' || x == '-' { self.pos += 1; } else { break; } }
                Ok(self.cs[start..self.pos].iter().collect())
            }
            Some(c) => Err(self.err(format!("invalid key character {c:?}"))),
            None => Err(self.err("unexpected end of input in key")),
        }
    }
    fn parse_key_path(&mut self) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        loop {
            out.push(self.parse_key_segment()?);
            self.skip_inline_ws();
            if self.peek() == Some('.') {
                self.pos += 1;
                continue;
            }
            break;
        }
        Ok(out)
    }
    fn parse_hex_escape(&mut self, digits: usize) -> Result<char, String> {
        let mut v: u32 = 0;
        for _ in 0..digits {
            let c = self.bump().ok_or_else(|| self.err("truncated unicode escape"))?;
            let h = c.to_digit(16).ok_or_else(|| self.err("invalid unicode escape"))?;
            v = v.checked_mul(16).and_then(|x| x.checked_add(h)).ok_or_else(|| self.err("unicode escape overflow"))?;
        }
        char::from_u32(v).ok_or_else(|| self.err("invalid unicode scalar in escape"))
    }
    fn parse_escape(&mut self, multiline: bool) -> Result<Option<char>, String> {
        let c = self.bump().ok_or_else(|| self.err("truncated escape"))?;
        match c {
            'b' => Ok(Some('\u{0008}')),
            't' => Ok(Some('\t')),
            'n' => Ok(Some('\n')),
            'f' => Ok(Some('\u{000C}')),
            'r' => Ok(Some('\r')),
            '"' => Ok(Some('"')),
            '\\' => Ok(Some('\\')),
            'u' => Ok(Some(self.parse_hex_escape(4)?)),
            'U' => Ok(Some(self.parse_hex_escape(8)?)),
            '\n' if multiline => { while matches!(self.peek(), Some(' ' | '\t' | '\r' | '\n')) { self.pos += 1; } Ok(None) }
            '\r' if multiline && self.peek() == Some('\n') => { self.pos += 1; while matches!(self.peek(), Some(' ' | '\t' | '\r' | '\n')) { self.pos += 1; } Ok(None) }
            other => Err(self.err(format!("invalid escape \\{other}"))),
        }
    }
    fn parse_basic_string(&mut self) -> Result<String, String> {
        if self.bump() != Some('"') { return Err(self.err("expected string")); }
        if self.peek() == Some('"') && self.peek_at(1) == Some('"') { return self.parse_multiline_basic_inner(); }
        let mut out = String::new();
        loop {
            let c = self.bump().ok_or_else(|| self.err("unterminated string"))?;
            match c {
                '"' => return Ok(out),
                '\\' => { if let Some(ch) = self.parse_escape(false)? { out.push(ch); } }
                '\n' | '\r' => return Err(self.err("newline in single-line string")),
                _ => out.push(c),
            }
        }
    }
    fn parse_multiline_basic_inner(&mut self) -> Result<String, String> {
        self.pos += 2;
        if self.peek() == Some('\r') && self.peek_at(1) == Some('\n') { self.pos += 2; }
        else if self.peek() == Some('\n') { self.pos += 1; }
        let mut out = String::new();
        loop {
            if self.eof() { return Err(self.err("unterminated multiline string")); }
            if self.starts_with("\"\"\"") {
                self.pos += 3;
                if self.peek() == Some('"') { out.push('"'); self.pos += 1; }
                return Ok(out);
            }
            let c = self.bump().unwrap();
            if c == '\\' { if let Some(ch) = self.parse_escape(true)? { out.push(ch); } }
            else { out.push(c); }
        }
    }
    fn parse_literal_string(&mut self) -> Result<String, String> {
        if self.bump() != Some('\'') { return Err(self.err("expected literal string")); }
        if self.peek() == Some('\'') && self.peek_at(1) == Some('\'') { return self.parse_multiline_literal_inner(); }
        let mut out = String::new();
        loop {
            let c = self.bump().ok_or_else(|| self.err("unterminated literal string"))?;
            match c {
                '\'' => return Ok(out),
                '\n' | '\r' => return Err(self.err("newline in literal string")),
                _ => out.push(c),
            }
        }
    }
    fn parse_multiline_literal_inner(&mut self) -> Result<String, String> {
        self.pos += 2;
        if self.peek() == Some('\r') && self.peek_at(1) == Some('\n') { self.pos += 2; }
        else if self.peek() == Some('\n') { self.pos += 1; }
        let mut out = String::new();
        loop {
            if self.eof() { return Err(self.err("unterminated multiline literal string")); }
            if self.starts_with("'''") {
                self.pos += 3;
                if self.peek() == Some('\'') { out.push('\''); self.pos += 1; }
                return Ok(out);
            }
            out.push(self.bump().unwrap());
        }
    }
    fn parse_value(&mut self) -> Result<TVal, String> {
        self.skip_inline_ws();
        match self.peek() {
            Some('"') => Ok(TVal::Str(self.parse_basic_string()?)),
            Some('\'') => Ok(TVal::Str(self.parse_literal_string()?)),
            Some('[') => self.parse_array(),
            Some('{') => self.parse_inline_table(),
            Some('t') if self.starts_with("true") => { self.pos += 4; Ok(TVal::Bool(true)) }
            Some('f') if self.starts_with("false") => { self.pos += 5; Ok(TVal::Bool(false)) }
            Some(_) => self.parse_number_or_datetime(),
            None => Err(self.err("expected value")),
        }
    }
    fn parse_array(&mut self) -> Result<TVal, String> {
        self.pos += 1;
        let mut xs = Vec::new();
        loop {
            self.skip_ws_nl();
            if self.peek() == Some(']') { self.pos += 1; break; }
            if self.eof() { return Err(self.err("unterminated array")); }
            xs.push(self.parse_value()?);
            self.skip_ws_nl();
            match self.peek() {
                Some(',') => { self.pos += 1; }
                Some(']') => { self.pos += 1; break; }
                Some(c) => return Err(self.err(format!("expected ',' or ']' in array, got {c:?}"))),
                None => return Err(self.err("unterminated array")),
            }
        }
        Ok(TVal::Arr(xs))
    }
    fn parse_inline_table(&mut self) -> Result<TVal, String> {
        self.pos += 1;
        let mut map: BTreeMap<String, TVal> = BTreeMap::new();
        loop {
            self.skip_ws_nl();
            if self.peek() == Some('}') { self.pos += 1; break; }
            if self.eof() { return Err(self.err("unterminated inline table")); }
            let key = self.parse_key_path()?;
            self.skip_inline_ws();
            if self.bump() != Some('=') { return Err(self.err("expected '=' in inline table")); }
            let val = self.parse_value()?;
            toml_set_dotted(&mut map, &key, val).map_err(|e| self.err(e))?;
            self.skip_ws_nl();
            match self.peek() {
                Some(',') => { self.pos += 1; }
                Some('}') => { self.pos += 1; break; }
                Some(c) => return Err(self.err(format!("expected ',' or '}}' in inline table, got {c:?}"))),
                None => return Err(self.err("unterminated inline table")),
            }
        }
        Ok(TVal::Tab(map))
    }
    fn parse_number_or_datetime(&mut self) -> Result<TVal, String> {
        let start = self.pos;
        if self.peek().map(|c| c.is_ascii_digit()).unwrap_or(false)
            && self.peek_at(1).map(|c| c.is_ascii_digit()).unwrap_or(false)
            && self.peek_at(2).map(|c| c.is_ascii_digit()).unwrap_or(false)
            && self.peek_at(3).map(|c| c.is_ascii_digit()).unwrap_or(false)
            && self.peek_at(4) == Some('-')
        {
            self.pos += 10;
            if matches!(self.peek(), Some('T' | 't')) {
                self.pos += 1;
                self.consume_time_part()?;
            } else if self.peek() == Some(' ') && self.peek_at(1).map(|c| c.is_ascii_digit()).unwrap_or(false) && self.peek_at(2).map(|c| c.is_ascii_digit()).unwrap_or(false) && self.peek_at(3) == Some(':') {
                self.pos += 1;
                self.consume_time_part()?;
            }
            let raw: String = self.cs[start..self.pos].iter().collect();
            return Ok(TVal::Str(raw));
        }
        if self.peek().map(|c| c.is_ascii_digit()).unwrap_or(false)
            && self.peek_at(1).map(|c| c.is_ascii_digit()).unwrap_or(false)
            && self.peek_at(2) == Some(':')
        {
            self.consume_time_part()?;
            let raw: String = self.cs[start..self.pos].iter().collect();
            return Ok(TVal::Str(raw));
        }
        while let Some(c) = self.peek() {
            if c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.' | '_') { self.pos += 1; } else { break; }
        }
        if self.pos == start { return Err(self.err("invalid value")); }
        let tok: String = self.cs[start..self.pos].iter().collect();
        let clean: String = tok.chars().filter(|&c| c != '_').collect();
        let low = clean.to_ascii_lowercase();
        let (sign, body): (i64, &str) = if let Some(r) = low.strip_prefix('+') { (1, r) }
            else if let Some(r) = low.strip_prefix('-') { (-1, r) } else { (1, low.as_str()) };
        if body == "inf" { return Ok(TVal::Float(if sign < 0 { f64::NEG_INFINITY } else { f64::INFINITY })); }
        if body == "nan" { return Ok(TVal::Float(f64::NAN)); }
        if let Some(hex) = body.strip_prefix("0x") {
            let v = i64::from_str_radix(hex, 16).map_err(|_| self.err(format!("invalid hex integer {tok:?}")))?;
            return Ok(TVal::Int(sign * v));
        }
        if let Some(oct) = body.strip_prefix("0o") {
            let v = i64::from_str_radix(oct, 8).map_err(|_| self.err(format!("invalid octal integer {tok:?}")))?;
            return Ok(TVal::Int(sign * v));
        }
        if let Some(bin) = body.strip_prefix("0b") {
            let v = i64::from_str_radix(bin, 2).map_err(|_| self.err(format!("invalid binary integer {tok:?}")))?;
            return Ok(TVal::Int(sign * v));
        }
        if body.contains('.') || body.contains('e') {
            let f: f64 = body.parse().map_err(|_| self.err(format!("invalid float {tok:?}")))?;
            return Ok(TVal::Float(if sign < 0 { -f } else { f }));
        }
        let v: i64 = body.parse().map_err(|_| self.err(format!("invalid number {tok:?}")))?;
        Ok(TVal::Int(sign * v))
    }
    fn consume_time_part(&mut self) -> Result<(), String> {
        for _ in 0..2 { if !self.peek().map(|c| c.is_ascii_digit()).unwrap_or(false) { return Err(self.err("invalid time in datetime")); } self.pos += 1; }
        if self.peek() != Some(':') { return Err(self.err("invalid time in datetime")); }
        self.pos += 1;
        for _ in 0..2 { if !self.peek().map(|c| c.is_ascii_digit()).unwrap_or(false) { return Err(self.err("invalid time in datetime")); } self.pos += 1; }
        if self.peek() == Some(':') {
            self.pos += 1;
            for _ in 0..2 { if !self.peek().map(|c| c.is_ascii_digit()).unwrap_or(false) { return Err(self.err("invalid time in datetime")); } self.pos += 1; }
            if self.peek() == Some('.') {
                self.pos += 1;
                let mut any = false;
                while self.peek().map(|c| c.is_ascii_digit()).unwrap_or(false) { self.pos += 1; any = true; }
                if !any { return Err(self.err("invalid fractional seconds")); }
            }
        }
        if matches!(self.peek(), Some('Z' | 'z')) { self.pos += 1; }
        else if matches!(self.peek(), Some('+' | '-')) {
            self.pos += 1;
            for _ in 0..2 { if !self.peek().map(|c| c.is_ascii_digit()).unwrap_or(false) { return Err(self.err("invalid offset in datetime")); } self.pos += 1; }
            if self.peek() != Some(':') { return Err(self.err("invalid offset in datetime")); }
            self.pos += 1;
            for _ in 0..2 { if !self.peek().map(|c| c.is_ascii_digit()).unwrap_or(false) { return Err(self.err("invalid offset in datetime")); } self.pos += 1; }
        }
        Ok(())
    }
}

fn toml_descend_table<'a>(m: &'a mut BTreeMap<String, TVal>, key: &str) -> Result<&'a mut BTreeMap<String, TVal>, String> {
    if !m.contains_key(key) {
        m.insert(key.to_string(), TVal::Tab(BTreeMap::new()));
    }
    match m.get_mut(key).unwrap() {
        TVal::Tab(t) => Ok(t),
        TVal::Arr(arr) => {
            if let Some(TVal::Tab(t)) = arr.last_mut() { Ok(t) } else { Err(format!("key {key:?} is an array, not a table")) }
        }
        _ => Err(format!("key {key:?} already defined as a non-table")),
    }
}

fn toml_table_at_mut<'a>(root: &'a mut BTreeMap<String, TVal>, path: &[String]) -> Result<&'a mut BTreeMap<String, TVal>, String> {
    let mut cur = root;
    for seg in path {
        cur = toml_descend_table(cur, seg)?;
    }
    Ok(cur)
}

fn toml_ensure_table(root: &mut BTreeMap<String, TVal>, path: &[String]) -> Result<(), String> {
    if path.is_empty() { return Ok(()); }
    let parent = toml_table_at_mut(root, &path[..path.len() - 1])?;
    let last = path.last().unwrap();
    match parent.get_mut(last) {
        None => { parent.insert(last.clone(), TVal::Tab(BTreeMap::new())); }
        Some(TVal::Tab(_)) => {}
        Some(TVal::Arr(arr)) => {
            if !matches!(arr.last(), Some(TVal::Tab(_))) { return Err(format!("table {last:?} conflicts with an array value")); }
        }
        Some(_) => return Err(format!("table {last:?} conflicts with a value")),
    }
    Ok(())
}

fn toml_push_array_table(root: &mut BTreeMap<String, TVal>, path: &[String]) -> Result<(), String> {
    if path.is_empty() { return Err("empty array-of-tables name".into()); }
    let parent = toml_table_at_mut(root, &path[..path.len() - 1])?;
    let last = path.last().unwrap();
    match parent.get_mut(last) {
        None => { parent.insert(last.clone(), TVal::Arr(vec![TVal::Tab(BTreeMap::new())])); }
        Some(TVal::Arr(arr)) => {
            if !arr.is_empty() && !arr.iter().all(|x| matches!(x, TVal::Tab(_))) {
                return Err(format!("array {last:?} conflicts with a non-table array"));
            }
            arr.push(TVal::Tab(BTreeMap::new()));
        }
        Some(TVal::Tab(_)) => return Err(format!("[{last}] already defined as a table, cannot make it an array of tables")),
        Some(_) => return Err(format!("{last:?} already defined as a value")),
    }
    Ok(())
}

fn toml_set_dotted(tbl: &mut BTreeMap<String, TVal>, path: &[String], val: TVal) -> Result<(), String> {
    if path.is_empty() { return Err("empty key".into()); }
    if path.len() == 1 {
        let k = &path[0];
        if tbl.contains_key(k) { return Err(format!("duplicate key {k:?}")); }
        tbl.insert(k.clone(), val);
        return Ok(());
    }
    let k = &path[0];
    if !tbl.contains_key(k) {
        tbl.insert(k.clone(), TVal::Tab(BTreeMap::new()));
    }
    match tbl.get_mut(k).unwrap() {
        TVal::Tab(sub) => toml_set_dotted(sub, &path[1..], val),
        _ => Err(format!("key {k:?} is not a table")),
    }
}

fn parse_toml(src: &str) -> Result<Value, String> {
    let mut p = TomlParser::new(src);
    let mut root: BTreeMap<String, TVal> = BTreeMap::new();
    let mut cur: Vec<String> = Vec::new();
    let mut defined_tables: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    loop {
        p.skip_ws_nl();
        if p.eof() { break; }
        if p.peek() == Some('[') {
            let is_arr = p.peek_at(1) == Some('[');
            p.pos += if is_arr { 2 } else { 1 };
            let path = p.parse_key_path()?;
            p.skip_inline_ws();
            if is_arr {
                if !p.starts_with("]]") { return Err(p.err("expected ']]' to close array-of-tables header")); }
                p.pos += 2;
                toml_push_array_table(&mut root, &path).map_err(|e| p.err(e))?;
            } else {
                if p.peek() != Some(']') { return Err(p.err("expected ']' to close table header")); }
                p.pos += 1;
                let tkey = path.join("\u{0}");
                if !defined_tables.insert(tkey) { return Err(p.err(format!("table [{}] defined more than once", path.join(".")))); }
                toml_ensure_table(&mut root, &path).map_err(|e| p.err(e))?;
            }
            p.require_line_end()?;
            cur = path;
            continue;
        }
        let key = p.parse_key_path()?;
        p.skip_inline_ws();
        if p.bump() != Some('=') { return Err(p.err("expected '=' after key")); }
        let val = p.parse_value()?;
        p.require_line_end()?;
        let tbl = toml_table_at_mut(&mut root, &cur).map_err(|e| p.err(e))?;
        toml_set_dotted(tbl, &key, val).map_err(|e| p.err(e))?;
    }
    Ok(TVal::Tab(root).into_value())
}

fn b_toml_parse(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("toml_parse", args, 1, 1, node)?;
    let text = sarg("toml_parse", args, 0, node)?;
    parse_toml(text).map_err(|e| err("E_TOML", format!("toml_parse: {e}"), node))
}

fn toml_key_repr(k: &str) -> String {
    if !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') { k.to_string() }
    else { toml_quote_string(k) }
}

fn toml_quote_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000C}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn toml_path_repr(path: &[String]) -> String {
    path.iter().map(|k| toml_key_repr(k)).collect::<Vec<_>>().join(".")
}

fn toml_inline_repr(v: &Value, node: &str) -> Result<String, AilError> {
    if let Some(s) = v.as_str_ref() { return Ok(toml_quote_string(s)); }
    if let Some(i) = v.as_int() { return Ok(i.to_string()); }
    if let Some(n) = v.as_num() {
        if n.is_nan() { return Ok("nan".into()); }
        if n.is_infinite() { return Ok(if n < 0.0 { "-inf" } else { "inf" }.into()); }
        let s = format!("{n}");
        return Ok(if s.contains('.') || s.contains('e') || s.contains('E') { s } else { format!("{s}.0") });
    }
    if let Some(b) = v.as_bool() { return Ok(if b { "true".into() } else { "false".into() }); }
    if v.is_nil() { return Err(err("E_TOML", "toml_write: nil values are not representable in TOML", node)); }
    if let Some(xs) = v.as_list_ref() {
        let mut parts = Vec::new();
        for x in xs.iter() { parts.push(toml_inline_repr(x, node)?); }
        return Ok(format!("[{}]", parts.join(", ")));
    }
    if let Some(m) = v.as_map_ref() {
        let mut parts = Vec::new();
        for (k, val) in m.iter() {
            parts.push(format!("{} = {}", toml_key_repr(k.as_str()), toml_inline_repr(val, node)?));
        }
        return Ok(format!("{{ {} }}", parts.join(", ")));
    }
    Err(err("E_TOML", format!("toml_write: unsupported value type {}", v.type_name()), node))
}

fn toml_is_table_array(v: &Value) -> bool {
    if let Some(xs) = v.as_list_ref() {
        !xs.is_empty() && xs.iter().all(|x| x.as_map_ref().is_some())
    } else { false }
}

fn toml_write_entries(map: &crate::value::MapData, prefix: &[String], out: &mut String, node: &str) -> Result<(), AilError> {
    for (k, v) in map.iter() {
        if v.as_map_ref().is_some() || toml_is_table_array(v) { continue; }
        out.push_str(&toml_key_repr(k.as_str()));
        out.push_str(" = ");
        out.push_str(&toml_inline_repr(v, node)?);
        out.push('\n');
    }
    for (k, v) in map.iter() {
        if let Some(sub) = v.as_map_ref() {
            let mut path = prefix.to_vec();
            path.push(k.as_str().to_string());
            if !out.is_empty() && !out.ends_with("\n\n") { out.push('\n'); }
            out.push('[');
            out.push_str(&toml_path_repr(&path));
            out.push_str("]\n");
            toml_write_entries(sub, &path, out, node)?;
        }
    }
    for (k, v) in map.iter() {
        if !toml_is_table_array(v) { continue; }
        let xs = v.as_list_ref().unwrap();
        let mut path = prefix.to_vec();
        path.push(k.as_str().to_string());
        for elem in xs.iter() {
            let sub = elem.as_map_ref().unwrap();
            if !out.is_empty() && !out.ends_with("\n\n") { out.push('\n'); }
            out.push_str("[[");
            out.push_str(&toml_path_repr(&path));
            out.push_str("]]\n");
            toml_write_entries(sub, &path, out, node)?;
        }
    }
    Ok(())
}

fn b_toml_write(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("toml_write", args, 1, 1, node)?;
    let m = args[0].as_map_ref().ok_or_else(|| err("E_TYPE", "toml_write: expects a map at top level", node))?;
    let mut out = String::new();
    toml_write_entries(m, &[], &mut out, node)?;
    Ok(Value::str(out))
}

// ---------------- YAML subset parser / writer ----------------

fn yaml_indent_of(raw: &str) -> Result<usize, String> {
    let mut n = 0usize;
    for c in raw.chars() {
        if c == ' ' { n += 1; }
        else if c == '\t' { return Err("tab indentation is not allowed in YAML".into()); }
        else { break; }
    }
    Ok(n)
}

fn yaml_strip_comment(s: &str) -> String {
    let cs: Vec<char> = s.chars().collect();
    let mut quote: Option<char> = None;
    let mut i = 0usize;
    while i < cs.len() {
        let c = cs[i];
        if let Some(q) = quote {
            if q == '"' && c == '\\' { i += 2; continue; }
            if q == '\'' && c == '\'' && cs.get(i + 1) == Some(&'\'') { i += 2; continue; }
            if c == q { quote = None; }
            i += 1;
            continue;
        }
        if c == '"' || c == '\'' { quote = Some(c); i += 1; continue; }
        if c == '#' && (i == 0 || cs[i - 1].is_whitespace()) {
            return cs[..i].iter().collect::<String>().trim_end().to_string();
        }
        i += 1;
    }
    s.trim_end().to_string()
}

fn yaml_split_key(s: &str) -> Option<(String, String)> {
    let cs: Vec<char> = s.chars().collect();
    let mut quote: Option<char> = None;
    let mut i = 0usize;
    while i < cs.len() {
        let c = cs[i];
        if let Some(q) = quote {
            if q == '"' && c == '\\' { i += 2; continue; }
            if q == '\'' && c == '\'' && cs.get(i + 1) == Some(&'\'') { i += 2; continue; }
            if c == q { quote = None; }
            i += 1;
            continue;
        }
        if c == '"' || c == '\'' { quote = Some(c); i += 1; continue; }
        if c == ':' {
            let next = cs.get(i + 1).copied();
            if next.is_none() || next.map(|x| x.is_whitespace()).unwrap_or(false) {
                let key: String = cs[..i].iter().collect::<String>().trim().to_string();
                let val: String = cs[i + 1..].iter().collect::<String>().trim().to_string();
                return Some((key, val));
            }
        }
        i += 1;
    }
    None
}

fn yaml_is_seq_line(content: &str) -> bool {
    content == "-" || content.starts_with("- ") || content.starts_with("-\t")
}

fn yaml_parse_double_quoted(t: &str) -> Result<String, String> {
    let cs: Vec<char> = t.chars().collect();
    if cs.len() < 2 || cs[0] != '"' || cs[cs.len() - 1] != '"' { return Err("unterminated double-quoted YAML string".into()); }
    let mut out = String::new();
    let mut i = 1usize;
    while i + 1 < cs.len() {
        let c = cs[i];
        if c != '\\' { out.push(c); i += 1; continue; }
        i += 1;
        if i + 1 > cs.len() { return Err("truncated YAML escape".into()); }
        let e = cs[i];
        i += 1;
        match e {
            '0' => out.push('\0'), 'a' => out.push('\u{0007}'), 'b' => out.push('\u{0008}'), 't' => out.push('\t'),
            'n' => out.push('\n'), 'v' => out.push('\u{000B}'), 'f' => out.push('\u{000C}'), 'r' => out.push('\r'),
            'e' => out.push('\u{001B}'), ' ' => out.push(' '), '"' => out.push('"'), '/' => out.push('/'), '\\' => out.push('\\'),
            'x' | 'u' | 'U' => {
                let n = match e { 'x' => 2, 'u' => 4, _ => 8 };
                let mut v: u32 = 0;
                for _ in 0..n {
                    if i >= cs.len() { return Err("truncated unicode escape".into()); }
                    let h = cs[i].to_digit(16).ok_or_else(|| "invalid YAML unicode escape".to_string())?;
                    v = v * 16 + h;
                    i += 1;
                }
                out.push(char::from_u32(v).ok_or_else(|| "invalid YAML unicode escape".to_string())?);
            }
            other => return Err(format!("unsupported YAML escape \\{other}")),
        }
    }
    Ok(out)
}

fn yaml_parse_single_quoted(t: &str) -> Result<String, String> {
    let cs: Vec<char> = t.chars().collect();
    if cs.len() < 2 || cs[0] != '\'' || cs[cs.len() - 1] != '\'' { return Err("unterminated single-quoted YAML string".into()); }
    let mut out = String::new();
    let mut i = 1usize;
    while i + 1 < cs.len() {
        if cs[i] == '\'' && cs.get(i + 1) == Some(&'\'') { out.push('\''); i += 2; continue; }
        out.push(cs[i]);
        i += 1;
    }
    Ok(out)
}

fn yaml_scalar_value(tok: &str) -> Result<Value, String> {
    let t = tok.trim();
    if t.starts_with('"') { return Ok(Value::str(yaml_parse_double_quoted(t)?)); }
    if t.starts_with('\'') { return Ok(Value::str(yaml_parse_single_quoted(t)?)); }
    if t.is_empty() || matches!(t, "null" | "Null" | "NULL" | "~") { return Ok(Value::Nil); }
    let low = t.to_ascii_lowercase();
    match low.as_str() {
        "true" | "yes" | "on" => return Ok(Value::Bool(true)),
        "false" | "no" | "off" => return Ok(Value::Bool(false)),
        ".inf" | "+.inf" => return Ok(Value::Num(f64::INFINITY)),
        "-.inf" => return Ok(Value::Num(f64::NEG_INFINITY)),
        ".nan" => return Ok(Value::Num(f64::NAN)),
        _ => {}
    }
    let clean: String = t.chars().filter(|&c| c != '_').collect();
    let (sign, body): (i64, &str) = if let Some(r) = clean.strip_prefix('+') { (1, r) }
        else if let Some(r) = clean.strip_prefix('-') { (-1, r) } else { (1, clean.as_str()) };
    if let Some(hex) = body.strip_prefix("0x") {
        if let Ok(v) = i64::from_str_radix(hex, 16) { return Ok(Value::Int(sign * v)); }
    }
    if let Some(oct) = body.strip_prefix("0o") {
        if let Ok(v) = i64::from_str_radix(oct, 8) { return Ok(Value::Int(sign * v)); }
    }
    if let Some(bin) = body.strip_prefix("0b") {
        if let Ok(v) = i64::from_str_radix(bin, 2) { return Ok(Value::Int(sign * v)); }
    }
    if !body.is_empty() && body.chars().all(|c| c.is_ascii_digit()) {
        if let Ok(v) = body.parse::<i64>() { return Ok(Value::Int(sign * v)); }
    }
    if (body.contains('.') || body.contains('e') || body.contains('E')) && body.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-')) {
        if let Ok(f) = body.parse::<f64>() { return Ok(Value::Num(if sign < 0 { -f } else { f })); }
    }
    Ok(Value::str(t))
}

struct YamlFlow { cs: Vec<char>, pos: usize }
impl YamlFlow {
    fn new(s: &str) -> Self { YamlFlow { cs: s.chars().collect(), pos: 0 } }
    fn peek(&self) -> Option<char> { self.cs.get(self.pos).copied() }
    fn skip_ws(&mut self) { while matches!(self.peek(), Some(' ' | '\t' | '\r' | '\n')) { self.pos += 1; } }
    fn parse_all(&mut self) -> Result<Value, String> {
        self.skip_ws();
        let v = self.parse_value()?;
        self.skip_ws();
        if self.pos != self.cs.len() { return Err("trailing characters in YAML flow value".into()); }
        Ok(v)
    }
    fn parse_value(&mut self) -> Result<Value, String> {
        self.skip_ws();
        match self.peek() {
            Some('[') => self.parse_list(),
            Some('{') => self.parse_map(),
            Some('"') => { let s = self.collect_quoted('"')?; Ok(Value::str(yaml_parse_double_quoted(&s)?)) }
            Some('\'') => { let s = self.collect_quoted('\'')?; Ok(Value::str(yaml_parse_single_quoted(&s)?)) }
            Some(_) => {
                let start = self.pos;
                while let Some(c) = self.peek() {
                    if matches!(c, ',' | ']' | '}') { break; }
                    self.pos += 1;
                }
                let tok: String = self.cs[start..self.pos].iter().collect();
                yaml_scalar_value(tok.trim())
            }
            None => Err("unexpected end in YAML flow value".into()),
        }
    }
    fn collect_quoted(&mut self, q: char) -> Result<String, String> {
        let start = self.pos;
        self.pos += 1;
        while self.pos < self.cs.len() {
            let c = self.cs[self.pos];
            if q == '"' && c == '\\' { self.pos = (self.pos + 2).min(self.cs.len()); continue; }
            if q == '\'' && c == '\'' && self.cs.get(self.pos + 1) == Some(&'\'') { self.pos += 2; continue; }
            if c == q { self.pos += 1; return Ok(self.cs[start..self.pos].iter().collect()); }
            self.pos += 1;
        }
        Err("unterminated quoted string in YAML flow".into())
    }
    fn parse_list(&mut self) -> Result<Value, String> {
        self.pos += 1;
        let mut out = Vec::new();
        loop {
            self.skip_ws();
            if self.peek() == Some(']') { self.pos += 1; break; }
            if self.peek().is_none() { return Err("unterminated YAML flow list".into()); }
            out.push(self.parse_value()?);
            self.skip_ws();
            match self.peek() {
                Some(',') => { self.pos += 1; }
                Some(']') => { self.pos += 1; break; }
                _ => return Err("expected ',' or ']' in YAML flow list".into()),
            }
        }
        Ok(Value::list(out))
    }
    fn parse_map(&mut self) -> Result<Value, String> {
        self.pos += 1;
        let mut map: BTreeMap<String, Value> = BTreeMap::new();
        loop {
            self.skip_ws();
            if self.peek() == Some('}') { self.pos += 1; break; }
            if self.peek().is_none() { return Err("unterminated YAML flow map".into()); }
            let key = match self.peek() {
                Some('"') => { let s = self.collect_quoted('"')?; yaml_parse_double_quoted(&s)? }
                Some('\'') => { let s = self.collect_quoted('\'')?; yaml_parse_single_quoted(&s)? }
                _ => {
                    let start = self.pos;
                    while let Some(c) = self.peek() { if c == ':' || c == '}' || c == ',' { break; } self.pos += 1; }
                    self.cs[start..self.pos].iter().collect::<String>().trim().to_string()
                }
            };
            self.skip_ws();
            if self.peek() != Some(':') { return Err(format!("expected ':' after key {key:?} in YAML flow map")); }
            self.pos += 1;
            let val = self.parse_value()?;
            if map.insert(key.clone(), val).is_some() { return Err(format!("duplicate YAML key {key:?}")); }
            self.skip_ws();
            match self.peek() {
                Some(',') => { self.pos += 1; }
                Some('}') => { self.pos += 1; break; }
                _ => return Err("expected ',' or '}' in YAML flow map".into()),
            }
        }
        Ok(Value::map(map))
    }
}

fn yaml_parse_inline_value(s: &str) -> Result<Value, String> {
    let t = s.trim();
    if t.starts_with('[') || t.starts_with('{') {
        return YamlFlow::new(t).parse_all();
    }
    yaml_scalar_value(t)
}

fn yaml_block_scalar_marker(s: &str) -> Option<&'static str> {
    match s.trim() {
        "|" => Some("|"), "|-" => Some("|-"), "|+" => Some("|+"),
        ">" => Some(">"), ">-" => Some(">-"), ">+" => Some(">+"),
        _ => None,
    }
}

struct YamlParser { lines: Vec<String>, idx: usize }

impl YamlParser {
    fn new(src: &str) -> Self {
        YamlParser { lines: src.lines().map(|l| l.trim_end_matches('\r').to_string()).collect(), idx: 0 }
    }
    fn content_at(&self, i: usize) -> Result<Option<(usize, String)>, String> {
        let raw = &self.lines[i];
        let ind = yaml_indent_of(raw)?;
        let rest: String = raw.chars().skip(ind).collect();
        let stripped = yaml_strip_comment(&rest);
        let t = stripped.trim().to_string();
        if t.is_empty() { Ok(None) } else { Ok(Some((ind, t))) }
    }
    fn next_content(&self, mut i: usize) -> Result<Option<usize>, String> {
        while i < self.lines.len() {
            if self.content_at(i)?.is_some() { return Ok(Some(i)); }
            i += 1;
        }
        Ok(None)
    }
    fn parse_document(&mut self) -> Result<Value, String> {
        let Some(li) = self.next_content(0)? else { return Ok(Value::Nil); };
        let (ind, c) = self.content_at(li)?.unwrap();
        if c == "---" || c.starts_with("--- ") {
            self.idx = li + 1;
            if c.len() > 3 {
                let rest = c[3..].trim();
                if !rest.is_empty() { return yaml_parse_inline_value(rest); }
            }
        }
        let Some(li2) = self.next_content(self.idx)? else { return Ok(Value::Nil); };
        let (ind2, c2) = self.content_at(li2)?.unwrap();
        if c2 == "..." { return Ok(Value::Nil); }
        self.idx = li2;
        self.parse_block(ind2)
    }
    fn parse_block(&mut self, min_indent: usize) -> Result<Value, String> {
        let Some(li) = self.next_content(self.idx)? else { return Ok(Value::Nil); };
        let (ind, content) = self.content_at(li)?.unwrap();
        if ind < min_indent { return Ok(Value::Nil); }
        if content == "..." { self.idx = self.lines.len(); return Ok(Value::Nil); }
        self.idx = li;
        if yaml_is_seq_line(&content) {
            self.parse_sequence(ind)
        } else if yaml_split_key(&content).is_some() {
            self.parse_mapping(ind, None)
        } else {
            self.idx = li + 1;
            if let Some(marker) = yaml_block_scalar_marker(&content) {
                self.parse_block_scalar(ind, marker)
            } else {
                yaml_parse_inline_value(&content)
            }
        }
    }
    fn parse_mapping(&mut self, indent: usize, first: Option<String>) -> Result<Value, String> {
        let mut map: BTreeMap<String, Value> = BTreeMap::new();
        let mut first = first;
        loop {
            let content = if let Some(f) = first.take() {
                f
            } else {
                let Some(li) = self.next_content(self.idx)? else { break; };
                let (li_ind, c) = self.content_at(li)?.unwrap();
                if li_ind < indent { break; }
                if li_ind > indent { return Err(format!("unexpected indentation in YAML mapping (expected {indent}, got {li_ind})")); }
                if yaml_is_seq_line(&c) { break; }
                self.idx = li + 1;
                c
            };
            let (key_raw, val_raw) = yaml_split_key(&content).ok_or_else(|| format!("expected key: value, got {content:?}"))?;
            let key = if key_raw.starts_with('"') { yaml_parse_double_quoted(&key_raw)? }
                else if key_raw.starts_with('\'') { yaml_parse_single_quoted(&key_raw)? }
                else { key_raw.trim().to_string() };
            if key.is_empty() { return Err("empty YAML key".into()); }
            let val = if val_raw.is_empty() {
                match self.next_content(self.idx)? {
                    None => Value::Nil,
                    Some(li) => {
                        let (ni, nc) = self.content_at(li)?.unwrap();
                        if ni > indent {
                            self.idx = li;
                            self.parse_block(ni)?
                        } else if ni == indent && yaml_is_seq_line(&nc) {
                            self.idx = li;
                            self.parse_sequence(indent)?
                        } else {
                            Value::Nil
                        }
                    }
                }
            } else if let Some(marker) = yaml_block_scalar_marker(&val_raw) {
                self.parse_block_scalar(indent, marker)?
            } else {
                yaml_parse_inline_value(&val_raw)?
            };
            if map.insert(key.clone(), val).is_some() { return Err(format!("duplicate YAML key {key:?}")); }
        }
        Ok(Value::map(map))
    }
    fn parse_sequence(&mut self, indent: usize) -> Result<Value, String> {
        let mut out: Vec<Value> = Vec::new();
        loop {
            let Some(li) = self.next_content(self.idx)? else { break; };
            let (li_ind, content) = self.content_at(li)?.unwrap();
            if li_ind < indent { break; }
            if li_ind != indent { return Err(format!("unexpected indentation in YAML sequence (expected {indent}, got {li_ind})")); }
            if !yaml_is_seq_line(&content) { break; }
            let raw_line = self.lines[li].clone();
            let rest = content[1..].trim_start().to_string();
            self.idx = li + 1;
            if rest.is_empty() {
                let Some(nli) = self.next_content(self.idx)? else { out.push(Value::Nil); continue; };
                let (ni, _) = self.content_at(nli)?.unwrap();
                if ni > indent {
                    self.idx = nli;
                    out.push(self.parse_block(ni)?);
                } else {
                    out.push(Value::Nil);
                }
            } else if yaml_split_key(&rest).is_some() {
                let spaces_after_dash = content[1..].chars().take_while(|c| *c == ' ' || *c == '\t').count();
                let virtual_indent = indent + 1 + spaces_after_dash;
                let _ = raw_line;
                out.push(self.parse_mapping(virtual_indent, Some(rest))?);
            } else if let Some(marker) = yaml_block_scalar_marker(&rest) {
                out.push(self.parse_block_scalar(indent, marker)?);
            } else {
                out.push(yaml_parse_inline_value(&rest)?);
            }
        }
        Ok(Value::list(out))
    }
    fn parse_block_scalar(&mut self, parent_indent: usize, marker: &str) -> Result<Value, String> {
        let style = marker.chars().next().unwrap();
        let chomp = if marker.contains('-') { '-' } else if marker.contains('+') { '+' } else { ' ' };
        let mut raw_lines: Vec<String> = Vec::new();
        let mut content_indent: Option<usize> = None;
        while self.idx < self.lines.len() {
            let raw = &self.lines[self.idx];
            if raw.trim().is_empty() {
                raw_lines.push(String::new());
                self.idx += 1;
                continue;
            }
            let ind = yaml_indent_of(raw)?;
            if ind <= parent_indent { break; }
            let base = *content_indent.get_or_insert(ind);
            let take = base.min(ind);
            let content: String = raw.chars().skip(take).collect();
            raw_lines.push(content);
            self.idx += 1;
        }
        while chomp != '+' && raw_lines.last().map(|s| s.is_empty()).unwrap_or(false) { raw_lines.pop(); }
        let mut text = if style == '|' {
            raw_lines.join("\n")
        } else {
            let mut out = String::new();
            let mut prev_text = false;
            for line in &raw_lines {
                if line.is_empty() {
                    out.push('\n');
                    prev_text = false;
                } else {
                    if prev_text { out.push(' '); }
                    out.push_str(line);
                    prev_text = true;
                }
            }
            out
        };
        match chomp {
            '-' => { text = text.trim_end_matches('\n').to_string(); }
            '+' => { if !raw_lines.is_empty() { text.push('\n'); } }
            _ => {
                text = text.trim_end_matches('\n').to_string();
                if !text.is_empty() { text.push('\n'); }
            }
        }
        Ok(Value::str(text))
    }
}

fn parse_yaml(src: &str) -> Result<Value, String> {
    let mut p = YamlParser::new(src);
    p.parse_document()
}

fn b_yaml_parse(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("yaml_parse", args, 1, 1, node)?;
    let text = sarg("yaml_parse", args, 0, node)?;
    parse_yaml(text).map_err(|e| err("E_YAML", format!("yaml_parse: {e}"), node))
}

fn yaml_quote_needed(s: &str) -> bool {
    if s.is_empty() || s.trim() != s { return true; }
    if s.starts_with(|c: char| matches!(c, '-' | '?' | ':' | ',' | '[' | ']' | '{' | '}' | '#' | '&' | '*' | '!' | '|' | '>' | '\'' | '"' | '%' | '@' | '`')) { return true; }
    if s.contains('\n') || s.contains(": ") || s.contains(" #") || s.ends_with(':') { return true; }
    let low = s.to_ascii_lowercase();
    if matches!(low.as_str(), "null" | "~" | "true" | "false" | "yes" | "no" | "on" | "off" | ".inf" | "-.inf" | "+.inf" | ".nan") { return true; }
    if s.parse::<i64>().is_ok() || s.parse::<f64>().is_ok() { return true; }
    false
}

fn yaml_key_repr(k: &str) -> String {
    if !yaml_quote_needed(k) && k.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/')) { k.to_string() }
    else { toml_quote_string(k) }
}

fn yaml_scalar_repr(v: &Value, node: &str) -> Result<Option<String>, AilError> {
    if v.is_nil() { return Ok(Some("null".into())); }
    if let Some(b) = v.as_bool() { return Ok(Some(if b { "true".into() } else { "false".into() })); }
    if let Some(i) = v.as_int() { return Ok(Some(i.to_string())); }
    if let Some(n) = v.as_num() {
        if n.is_nan() { return Ok(Some(".nan".into())); }
        if n.is_infinite() { return Ok(Some(if n < 0.0 { "-.inf" } else { ".inf" }.into())); }
        let s = format!("{n}");
        return Ok(Some(if s.contains('.') || s.contains('e') || s.contains('E') { s } else { format!("{s}.0") }));
    }
    if let Some(s) = v.as_str_ref() {
        return Ok(Some(if yaml_quote_needed(s) { toml_quote_string(s) } else { s.to_string() }));
    }
    if let Some(b) = v.as_bytes_ref() { return Ok(Some(toml_quote_string(&b64_encode_bytes(b)))); }
    if let Some(xs) = v.as_list_ref() {
        if xs.is_empty() { return Ok(Some("[]".into())); }
        return Ok(None);
    }
    if let Some(m) = v.as_map_ref() {
        if m.is_empty() { return Ok(Some("{}".into())); }
        return Ok(None);
    }
    Err(err("E_YAML", format!("yaml_write: unsupported value type {}", v.type_name()), node))
}

fn yaml_write_block(v: &Value, indent: usize, out: &mut String, node: &str) -> Result<(), AilError> {
    let pad = " ".repeat(indent);
    if let Some(m) = v.as_map_ref() {
        if m.is_empty() { out.push_str(&pad); out.push_str("{}\n"); return Ok(()); }
        for (k, val) in m.iter() {
            out.push_str(&pad);
            out.push_str(&yaml_key_repr(k.as_str()));
            out.push(':');
            match yaml_scalar_repr(val, node)? {
                Some(s) => { out.push(' '); out.push_str(&s); out.push('\n'); }
                None => { out.push('\n'); yaml_write_block(val, indent + 2, out, node)?; }
            }
        }
        return Ok(());
    }
    if let Some(xs) = v.as_list_ref() {
        if xs.is_empty() { out.push_str(&pad); out.push_str("[]\n"); return Ok(()); }
        for item in xs.iter() {
            out.push_str(&pad);
            out.push('-');
            match yaml_scalar_repr(item, node)? {
                Some(s) => { out.push(' '); out.push_str(&s); out.push('\n'); }
                None => { out.push('\n'); yaml_write_block(item, indent + 2, out, node)?; }
            }
        }
        return Ok(());
    }
    let s = yaml_scalar_repr(v, node)?.unwrap_or_else(|| "null".into());
    out.push_str(&pad);
    out.push_str(&s);
    out.push('\n');
    Ok(())
}

fn b_yaml_write(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("yaml_write", args, 1, 1, node)?;
    let mut out = String::new();
    yaml_write_block(&args[0], 0, &mut out, node)?;
    Ok(Value::str(out))
}

// ---------------- INI parser / writer ----------------

fn parse_ini(src: &str) -> Result<Value, String> {
    let mut root: BTreeMap<String, Value> = BTreeMap::new();
    let mut section: Option<String> = None;
    let mut current: BTreeMap<String, Value> = BTreeMap::new();
    let mut last_key: Option<String> = None;
    fn flush(root: &mut BTreeMap<String, Value>, section: &Option<String>, current: &mut BTreeMap<String, Value>) {
        if let Some(sec) = section {
            root.insert(sec.clone(), Value::map(std::mem::take(current)));
        } else {
            for (k, v) in std::mem::take(current) { root.insert(k, v); }
        }
    }
    for (lineno, raw) in src.lines().enumerate() {
        let line = raw.trim_end_matches('\r');
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with(';') || trimmed.starts_with('#') { continue; }
        if line.starts_with(' ') || line.starts_with('\t') {
            let key = last_key.as_ref().ok_or_else(|| format!("line {}: indented continuation without a key", lineno + 1))?;
            let old = current.get(key).and_then(|v| v.as_str_ref()).unwrap_or("").to_string();
            let joined = if old.is_empty() { trimmed.to_string() } else { format!("{old}\n{trimmed}") };
            current.insert(key.clone(), Value::str(joined));
            continue;
        }
        if trimmed.starts_with('[') {
            if !trimmed.ends_with(']') { return Err(format!("line {}: unterminated section header", lineno + 1)); }
            let name = trimmed[1..trimmed.len() - 1].trim().to_string();
            if name.is_empty() { return Err(format!("line {}: empty section name", lineno + 1)); }
            flush(&mut root, &section, &mut current);
            if root.contains_key(&name) { return Err(format!("line {}: duplicate section [{name}]", lineno + 1)); }
            section = Some(name);
            last_key = None;
            continue;
        }
        let sep = trimmed.find('=').or_else(|| trimmed.find(':')).ok_or_else(|| format!("line {}: expected key = value", lineno + 1))?;
        let key = trimmed[..sep].trim().to_string();
        if key.is_empty() { return Err(format!("line {}: empty key", lineno + 1)); }
        if current.contains_key(&key) { return Err(format!("line {}: duplicate key {key:?}", lineno + 1)); }
        let val = trimmed[sep + 1..].trim().to_string();
        current.insert(key.clone(), Value::str(val));
        last_key = Some(key);
    }
    flush(&mut root, &section, &mut current);
    Ok(Value::map(root))
}

fn b_ini_parse(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("ini_parse", args, 1, 1, node)?;
    parse_ini(sarg("ini_parse", args, 0, node)?).map_err(|e| err("E_INI", format!("ini_parse: {e}"), node))
}

fn ini_scalar(v: &Value, node: &str, key: &str) -> Result<String, AilError> {
    if let Some(s) = v.as_str_ref() { return Ok(s.replace('\n', "\n  ")); }
    if v.is_nil() { return Ok(String::new()); }
    if v.as_int().is_some() || v.as_num().is_some() || v.as_bool().is_some() { return Ok(v.display()); }
    Err(err("E_INI", format!("ini_write: value for {key:?} must be scalar"), node))
}

fn b_ini_write(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("ini_write", args, 1, 1, node)?;
    let m = args[0].as_map_ref().ok_or_else(|| err("E_TYPE", "ini_write: expects a map", node))?;
    let mut out = String::new();
    for (k, v) in m.iter() {
        if v.as_map_ref().is_some() { continue; }
        out.push_str(&format!("{} = {}\n", k.as_str(), ini_scalar(v, node, k.as_str())?));
    }
    for (k, v) in m.iter() {
        if let Some(sub) = v.as_map_ref() {
            if !out.is_empty() && !out.ends_with("\n\n") { out.push('\n'); }
            out.push_str(&format!("[{}]\n", k.as_str()));
            for (sk, sv) in sub.iter() {
                out.push_str(&format!("{} = {}\n", sk.as_str(), ini_scalar(sv, node, sk.as_str())?));
            }
        }
    }
    Ok(Value::str(out))
}

fn parse_csv_raw(text: &str, delim: char) -> Result<Vec<Vec<String>>, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let chars: Vec<char> = text.chars().collect();
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut after_quote = false;
    let mut i = 0usize;
    let end_field = |field: &mut String, row: &mut Vec<String>| { row.push(std::mem::take(field)); };
    while i < chars.len() {
        let c = chars[i];
        if in_quotes {
            if c == '"' {
                if i + 1 < chars.len() && chars[i + 1] == '"' { field.push('"'); i += 2; }
                else { in_quotes = false; after_quote = true; i += 1; }
            } else { field.push(c); i += 1; }
            continue;
        }
        if after_quote {
            if c == delim {
                end_field(&mut field, &mut row); after_quote = false; i += 1;
            } else if c == '\r' || c == '\n' {
                end_field(&mut field, &mut row); after_quote = false;
                if c == '\r' && i + 1 < chars.len() && chars[i + 1] == '\n' { i += 1; }
                i += 1;
                if !(row.len() == 1 && row[0].is_empty()) { rows.push(std::mem::take(&mut row)); } else { row.clear(); }
            } else if c == ' ' || c == '\t' {
                i += 1;
            } else {
                return Err(format!("unexpected character {c:?} after closing quote at byte {}", i));
            }
            continue;
        }
        if c == '"' {
            if field.is_empty() { in_quotes = true; i += 1; }
            else { return Err(format!("unexpected quote in unquoted field at char {i}")); }
        } else if c == delim {
            end_field(&mut field, &mut row); i += 1;
        } else if c == '\r' || c == '\n' {
            end_field(&mut field, &mut row);
            if c == '\r' && i + 1 < chars.len() && chars[i + 1] == '\n' { i += 1; }
            i += 1;
            if !(row.len() == 1 && row[0].is_empty()) { rows.push(std::mem::take(&mut row)); } else { row.clear(); }
        } else {
            field.push(c); i += 1;
        }
    }
    if in_quotes { return Err("unclosed quoted field".into()); }
    if after_quote || !field.is_empty() || !row.is_empty() {
        end_field(&mut field, &mut row);
        if !(row.len() == 1 && row[0].is_empty()) { rows.push(row); }
    }
    Ok(rows)
}

fn csv_delim(args: &[Value], i: usize, node: &str) -> Result<char, AilError> {
    let d = opt_str(args, i, "delimiter", ",");
    let mut cs = d.chars();
    let c = cs.next().ok_or_else(|| err("E_CSV", "csv: delimiter must be a single character", node))?;
    if cs.next().is_some() || c == '"' || c == '\r' || c == '\n' {
        return Err(err("E_CSV", "csv: delimiter must be one non-quote, non-newline character", node));
    }
    Ok(c)
}

fn csv_typed_cell(s: String) -> Value {
    if s.is_empty() { return Value::Nil; }
    if s == "true" { return Value::Bool(true); }
    if s == "false" { return Value::Bool(false); }
    if let Ok(n) = s.parse::<i64>() { return Value::Int(n); }
    if (s.contains('.') || s.contains('e') || s.contains('E')) && !s.contains(' ') {
        if let Ok(f) = s.parse::<f64>() { if f.is_finite() { return Value::Num(f); } }
    }
    Value::str(s)
}

fn csv_table(args: &[Value], node: &str) -> Result<(Vec<String>, Vec<Vec<Value>>), AilError> {
    let text = sarg("csv", args, 0, node)?;
    let delim = csv_delim(args, 1, node)?;
    let header = opt_bool(args, 1, "header", true);
    let types = opt_bool(args, 1, "types", false);
    let trim = opt_bool(args, 1, "trim", false);
    let raw = parse_csv_raw(text, delim).map_err(|e| err("E_CSV", format!("csv: {e}"), node))?;
    let conv = |s: String| -> Value {
        let s = if trim { s.trim().to_string() } else { s };
        if types { csv_typed_cell(s) } else { Value::str(s) }
    };
    if raw.is_empty() { return Ok((Vec::new(), Vec::new())); }
    if header {
        let headers: Vec<String> = raw[0].iter().map(|s| if trim { s.trim().to_string() } else { s.clone() }).collect();
        let mut data = Vec::new();
        for r in raw.into_iter().skip(1) { data.push(r.into_iter().map(conv).collect()); }
        Ok((headers, data))
    } else {
        let data: Vec<Vec<Value>> = raw.into_iter().map(|r| r.into_iter().map(conv).collect()).collect();
        Ok((Vec::new(), data))
    }
}

fn b_csv_parse(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("csv_parse", args, 1, 2, node)?;
    let types = opt_bool(args, 1, "types", false);
    let (headers, data) = csv_table(args, node)?;
    let row_vals: Vec<Value> = data.into_iter().map(|r| {
        if !types && r.iter().all(|v| v.as_str_ref().is_some()) {
            Value::strs_from_strings(r.into_iter().map(|v| v.as_str_ref().unwrap().to_string()).collect())
        } else { Value::list(r) }
    }).collect();
    Ok(map_of(vec![
        ("headers", str_list(headers)),
        ("rows", Value::list(row_vals)),
    ]))
}

fn b_csv_records(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("csv_records", args, 1, 2, node)?;
    if !opt_bool(args, 1, "header", true) {
        return Err(err("E_CSV", "csv_records: requires a header row (use csv_parse for headerless CSV)", node));
    }
    let (headers, data) = csv_table(args, node)?;
    let mut out = Vec::with_capacity(data.len());
    for (ri, row) in data.into_iter().enumerate() {
        if row.len() > headers.len() {
            return Err(err("E_CSV", format!("csv_records: row {} has {} fields, header has {}", ri + 2, row.len(), headers.len()), node));
        }
        let mut m = BTreeMap::new();
        for (ci, h) in headers.iter().enumerate() {
            m.insert(h.clone(), row.get(ci).cloned().unwrap_or(Value::Nil));
        }
        out.push(Value::map(m));
    }
    Ok(Value::list(out))
}

fn csv_cell_text(v: &Value) -> String {
    match v {
        // display special-cases strings with quotes for AIL syntax; use raw string ref for CSV.
        _ if v.as_str_ref().is_some() => v.as_str_ref().unwrap().to_string(),
        _ if v.is_nil() => String::new(),
        _ if v.as_bool().is_some() => if v.as_bool().unwrap() { "true".into() } else { "false".into() },
        _ if v.as_int().is_some() => v.as_int().unwrap().to_string(),
        _ if v.as_num().is_some() => v.as_num().unwrap().to_string(),
        _ => v.to_json().unwrap_or_else(|_| v.display()),
    }
}

fn csv_quote_cell(s: &str, delim: char) -> String {
    if s.contains(delim) || s.contains('"') || s.contains('\n') || s.contains('\r') {
        let mut out = String::with_capacity(s.len() + 2);
        out.push('"');
        for c in s.chars() { if c == '"' { out.push('"'); } out.push(c); }
        out.push('"');
        out
    } else { s.to_string() }
}

fn b_csv_write(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("csv_write", args, 1, 2, node)?;
    let delim = csv_delim(args, 1, node)?;
    let rows = list_of(&args[0]).ok_or_else(|| err("E_TYPE", "csv_write: first argument must be a list", node))?;
    if rows.is_empty() { return Ok(Value::str(String::new())); }
    let mut out = String::new();
    let is_maps = rows.iter().all(|r| r.as_map_ref().is_some());
    let header_opt = args.get(1).and_then(|o| o.as_map_ref()).and_then(|m| m.get("header")).cloned();
    if is_maps {
        let headers: Vec<String> = match &header_opt {
            Some(v) => match list_of(v) {
                Some(xs) => xs.iter().map(|x| x.as_str_ref().unwrap_or("").to_string()).collect(),
                None if matches!(v.as_bool(), Some(false)) => Vec::new(),
                _ => rows[0].as_map_ref().unwrap().iter().map(|(k, _)| k.to_string()).collect(),
            },
            None => rows[0].as_map_ref().unwrap().iter().map(|(k, _)| k.to_string()).collect(),
        };
        let write_header = !matches!(header_opt, Some(v) if matches!(v.as_bool(), Some(false)));
        if write_header && !headers.is_empty() {
            let cells: Vec<String> = headers.iter().map(|h| csv_quote_cell(h, delim)).collect();
            out.push_str(&cells.join(&delim.to_string())); out.push('\n');
        }
        for r in rows.iter() {
            let m = r.as_map_ref().unwrap();
            let cells: Vec<String> = headers.iter().map(|h| csv_quote_cell(&csv_cell_text(m.get(h).unwrap_or(&Value::Nil)), delim)).collect();
            out.push_str(&cells.join(&delim.to_string())); out.push('\n');
        }
    } else {
        if let Some(h) = &header_opt {
            if let Some(hs) = list_of(h) {
                let cells: Vec<String> = hs.iter().map(|x| csv_quote_cell(x.as_str_ref().unwrap_or(""), delim)).collect();
                out.push_str(&cells.join(&delim.to_string())); out.push('\n');
            }
        }
        for row in rows.iter() {
            let cells: Vec<String> = list_of(row).unwrap_or_default().iter().map(|x| csv_quote_cell(&csv_cell_text(x), delim)).collect();
            out.push_str(&cells.join(&delim.to_string())); out.push('\n');
        }
    }
    Ok(Value::str(out))
}


// ---------------- regex (pure Rust backtracking engine) ----------------

#[derive(Clone, Debug)]
enum ClassItem { Ch(char), Range(char, char) }

#[derive(Clone, Debug)]
struct ClassSet {
    neg: bool,
    items: Vec<ClassItem>,
    digits: bool, ndigits: bool, word: bool, nword: bool, space: bool, nspace: bool,
}

impl ClassSet {
    fn new() -> ClassSet {
        ClassSet { neg: false, items: Vec::new(), digits: false, ndigits: false, word: false, nword: false, space: false, nspace: false }
    }
    fn matches(&self, c: char, ci: bool) -> bool {
        let mut hit = false;
        for it in &self.items {
            match *it {
                ClassItem::Ch(x) => if ch_eq(c, x, ci) { hit = true; break; },
                ClassItem::Range(a, b) => {
                    if c >= a && c <= b { hit = true; break; }
                    if ci {
                        let lo = c.to_ascii_lowercase();
                        let up = c.to_ascii_uppercase();
                        if (lo >= a && lo <= b) || (up >= a && up <= b) { hit = true; break; }
                    }
                }
            }
        }
        if !hit {
            let isd = c.is_ascii_digit();
            let isw = c.is_alphanumeric() || c == '_';
            let iss = c.is_whitespace();
            if (self.digits && isd) || (self.word && isw) || (self.space && iss) { hit = true; }
        }
        // negated shorthand classes inside a positive class ([\D]) are approximated below
        if !self.ndigits && !self.nword && !self.nspace {
            return if self.neg { !hit } else { hit };
        }
        let excl = (self.ndigits && !c.is_ascii_digit()) || (self.nword && !(c.is_alphanumeric() || c == '_')) || (self.nspace && !c.is_whitespace());
        if excl { hit = true; }
        if self.neg { !hit } else { hit }
    }
}

#[derive(Clone, Debug)]
enum RNode {
    Empty, Char(char), Any, Class(ClassSet), Start, End, WordB(bool),
    Seq(Vec<RNode>), Alt(Vec<RNode>),
    Rep { n: Box<RNode>, min: usize, max: Option<usize>, lazy: bool },
    Group(usize, Box<RNode>),
    Backref(usize),
    Look { ahead: bool, positive: bool, inner: Box<RNode> },
}

struct Regex { root: RNode, ngroups: usize, ci: bool, names: BTreeMap<String, usize> }

struct RParser { cs: Vec<char>, pos: usize, groups: usize, ci: bool, names: BTreeMap<String, usize> }

impl RParser {
    fn peek(&self) -> Option<char> { self.cs.get(self.pos).copied() }
    fn next(&mut self) -> Option<char> { let c = self.peek(); if c.is_some() { self.pos += 1; } c }
    fn parse_alt(&mut self) -> Result<RNode, String> {
        let mut alts = vec![self.parse_seq()?];
        while self.peek() == Some('|') {
            self.pos += 1;
            alts.push(self.parse_seq()?);
        }
        if alts.len() == 1 { Ok(alts.pop().unwrap()) } else { Ok(RNode::Alt(alts)) }
    }
    fn parse_seq(&mut self) -> Result<RNode, String> {
        let mut items = Vec::new();
        loop {
            match self.peek() {
                None | Some('|') | Some(')') => break,
                _ => items.push(self.parse_repeat()?),
            }
        }
        if items.is_empty() { Ok(RNode::Empty) }
        else if items.len() == 1 { Ok(items.pop().unwrap()) }
        else { Ok(RNode::Seq(items)) }
    }
    fn parse_repeat(&mut self) -> Result<RNode, String> {
        let atom = self.parse_atom()?;
        let (min, max, has_q) = match self.peek() {
            Some('*') => { self.pos += 1; (0, None, true) }
            Some('+') => { self.pos += 1; (1, None, true) }
            Some('?') => { self.pos += 1; (0, Some(1), true) }
            Some('{') => {
                let save = self.pos;
                self.pos += 1;
                let mut n1 = String::new();
                while let Some(c) = self.peek() { if c.is_ascii_digit() { n1.push(c); self.pos += 1; } else { break; } }
                if n1.is_empty() { self.pos = save; (0, None, false) }
                else {
                    let min: usize = n1.parse().map_err(|_| "quantifier count too large".to_string())?;
                    let max = if self.peek() == Some(',') {
                        self.pos += 1;
                        let mut n2 = String::new();
                        while let Some(c) = self.peek() { if c.is_ascii_digit() { n2.push(c); self.pos += 1; } else { break; } }
                        if n2.is_empty() { None } else { Some(n2.parse().map_err(|_| "quantifier count too large".to_string())?) }
                    } else { Some(min) };
                    if self.peek() != Some('}') { return Err("unterminated {m,n} quantifier".into()); }
                    self.pos += 1;
                    if let Some(mx) = max { if mx < min { return Err(format!("quantifier {{{min},{mx}}} has max < min")); } }
                    if min > 100000 || max.map_or(false, |m| m > 100000) { return Err("quantifier count too large (max 100000)".into()); }
                    (min, max, true)
                }
            }
            _ => (0, None, false),
        };
        if !has_q { return Ok(atom); }
        let lazy = if self.peek() == Some('?') { self.pos += 1; true } else { false };
        Ok(RNode::Rep { n: Box::new(atom), min, max, lazy })
    }
    fn parse_atom(&mut self) -> Result<RNode, String> {
        let c = self.next().ok_or_else(|| "unexpected end of pattern".to_string())?;
        match c {
            '(' => {
                let mut capture = true;
                let mut group_name: Option<String> = None;
                if self.peek() == Some('?') {
                    self.pos += 1;
                    match self.next() {
                        Some(':') => { capture = false; }
                        Some('P') if self.peek() == Some('<') => {
                            self.pos += 1;
                            let mut nm = String::new();
                            while let Some(ch) = self.peek() { if ch == '>' { break; } nm.push(ch); self.pos += 1; }
                            if self.peek() != Some('>') || nm.is_empty() { return Err("invalid named group syntax".into()); }
                            self.pos += 1;
                            group_name = Some(nm);
                        }
                        Some('<') => {
                            if self.peek() == Some('=') || self.peek() == Some('!') {
                                let positive = self.next() == Some('=');
                                let inner = self.parse_alt()?;
                                if self.next() != Some(')') { return Err("unterminated lookbehind (missing `)`) ".into()); }
                                return Ok(RNode::Look { ahead: false, positive, inner: Box::new(inner) });
                            }
                            let mut nm = String::new();
                            while let Some(ch) = self.peek() { if ch == '>' { break; } nm.push(ch); self.pos += 1; }
                            if self.peek() != Some('>') || nm.is_empty() { return Err("invalid named group syntax".into()); }
                            self.pos += 1;
                            group_name = Some(nm);
                        }
                        Some('=') => {
                            let inner = self.parse_alt()?;
                            if self.next() != Some(')') { return Err("unterminated lookahead (missing `)`) ".into()); }
                            return Ok(RNode::Look { ahead: true, positive: true, inner: Box::new(inner) });
                        }
                        Some('!') => {
                            let inner = self.parse_alt()?;
                            if self.next() != Some(')') { return Err("unterminated lookahead (missing `)`) ".into()); }
                            return Ok(RNode::Look { ahead: true, positive: false, inner: Box::new(inner) });
                        }
                        Some('i') => {
                            if self.peek() == Some(')') { self.pos += 1; return Ok(RNode::Empty); }
                            self.ci = true;
                            capture = false;
                        }
                        Some(x) => return Err(format!("unsupported group syntax (?{x}...")),
                        None => return Err("unterminated group".into()),
                    }
                }
                let id = if capture { self.groups += 1; self.groups } else { 0 };
                if let Some(nm) = group_name {
                    if self.names.contains_key(&nm) { return Err(format!("duplicate group name {nm}")); }
                    self.names.insert(nm, id);
                }
                let inner = self.parse_alt()?;
                if self.next() != Some(')') { return Err("unterminated group (missing `)`) ".into()); }
                if capture { Ok(RNode::Group(id, Box::new(inner))) } else { Ok(inner) }
            }
            '[' => self.parse_class(),
            '.' => Ok(RNode::Any),
            '^' => Ok(RNode::Start),
            '$' => Ok(RNode::End),
            '\\' => self.parse_escape(),
            ')' | '|' => Err(format!("unexpected `{c}`")),
            '*' | '+' | '?' => Err(format!("quantifier `{c}` has nothing to repeat")),
            _ => Ok(RNode::Char(c)),
        }
    }
    fn parse_escape(&mut self) -> Result<RNode, String> {
        let c = self.next().ok_or_else(|| "trailing backslash in pattern".to_string())?;
        let mut cs = ClassSet::new();
        match c {
            'd' => { cs.digits = true; Ok(RNode::Class(cs)) }
            'D' => { cs.ndigits = true; Ok(RNode::Class(cs)) }
            'w' => { cs.word = true; Ok(RNode::Class(cs)) }
            'W' => { cs.nword = true; Ok(RNode::Class(cs)) }
            's' => { cs.space = true; Ok(RNode::Class(cs)) }
            'S' => { cs.nspace = true; Ok(RNode::Class(cs)) }
            'b' => Ok(RNode::WordB(false)),
            'B' => Ok(RNode::WordB(true)),
            '1'..='9' => Ok(RNode::Backref((c as u8 - b'0') as usize)),
            'k' | 'g' if self.peek() == Some('<') => {
                self.pos += 1;
                let mut nm = String::new();
                while let Some(ch) = self.peek() { if ch == '>' { break; } nm.push(ch); self.pos += 1; }
                if self.peek() != Some('>') || nm.is_empty() { return Err("invalid named backreference syntax".into()); }
                self.pos += 1;
                match self.names.get(&nm) {
                    Some(id) => Ok(RNode::Backref(*id)),
                    None => Err(format!("unknown named group {nm}")),
                }
            }
            'n' => Ok(RNode::Char('\n')),
            't' => Ok(RNode::Char('\t')),
            'r' => Ok(RNode::Char('\r')),
            other => Ok(RNode::Char(other)),
        }
    }
    fn parse_class(&mut self) -> Result<RNode, String> {
        let mut cs = ClassSet::new();
        if self.peek() == Some('^') { cs.neg = true; self.pos += 1; }
        let mut first = true;
        loop {
            let c = self.next().ok_or_else(|| "unterminated character class (missing `]`)".to_string())?;
            if c == ']' && !first { break; }
            first = false;
            if c == '\\' {
                let e = self.next().ok_or_else(|| "trailing backslash in character class".to_string())?;
                match e {
                    'd' => { cs.digits = true; continue; }
                    'D' => { cs.ndigits = true; continue; }
                    'w' => { cs.word = true; continue; }
                    'W' => { cs.nword = true; continue; }
                    's' => { cs.space = true; continue; }
                    'S' => { cs.nspace = true; continue; }
                    'n' => cs.items.push(ClassItem::Ch('\n')),
                    't' => cs.items.push(ClassItem::Ch('\t')),
                    'r' => cs.items.push(ClassItem::Ch('\r')),
                    other => cs.items.push(ClassItem::Ch(other)),
                }
                continue;
            }
            if self.peek() == Some('-') && self.cs.get(self.pos + 1).copied() != Some(']') && self.cs.get(self.pos + 1).is_some() {
                self.pos += 1;
                let endc = self.next().ok_or_else(|| "unterminated range in character class".to_string())?;
                let endc = if endc == '\\' {
                    let e = self.next().ok_or_else(|| "trailing backslash in range".to_string())?;
                    match e { 'n' => '\n', 't' => '\t', 'r' => '\r', x => x }
                } else { endc };
                if c > endc { return Err(format!("invalid character range {c}-{endc}")); }
                cs.items.push(ClassItem::Range(c, endc));
            } else {
                cs.items.push(ClassItem::Ch(c));
            }
        }
        Ok(RNode::Class(cs))
    }
}

fn ch_eq(a: char, b: char, ci: bool) -> bool {
    if a == b { return true; }
    if !ci { return false; }
    if a.is_ascii() && b.is_ascii() { return a.eq_ignore_ascii_case(&b); }
    a.to_lowercase().eq(b.to_lowercase())
}

fn parse_regex(pat: &str) -> Result<Regex, String> {
    let mut chars: Vec<char> = pat.chars().collect();
    let mut ci = false;
    if chars.len() >= 4 && chars[0] == '(' && chars[1] == '?' && chars[3] == ')' {
        let flags: String = chars[2..3].iter().collect();
        if flags.contains('i') && flags.chars().all(|c| c == 'i' || c == 's' || c == 'm') {
            ci = flags.contains('i');
            chars = chars[4..].to_vec();
        }
    }
    let mut p = RParser { cs: chars, pos: 0, groups: 0, ci, names: BTreeMap::new() };
    let root = p.parse_alt()?;
    if p.pos < p.cs.len() {
        return Err(format!("unexpected `{}` in pattern", p.cs[p.pos]));
    }
    Ok(Regex { root, ngroups: p.groups, ci: p.ci, names: p.names })
}

#[derive(Clone)]
struct ReMatch {
    start_char: usize, end_char: usize,
    start_byte: usize, end_byte: usize,
    groups: Vec<Option<(usize, usize)>>,
    ngroups: usize,
}

struct MatchCtx<'a> {
    text: &'a [char],
    ci: bool,
    budget: std::cell::Cell<usize>,
    exhausted: std::cell::Cell<bool>,
}

impl<'a> MatchCtx<'a> {
    fn tick(&self) -> bool {
        let b = self.budget.get();
        if b == 0 { self.exhausted.set(true); return false; }
        self.budget.set(b - 1);
        true
    }
    fn is_word(c: char) -> bool { c.is_alphanumeric() || c == '_' }
    fn mnode(&self, node: &RNode, pos: usize, caps: &mut Vec<Option<(usize, usize)>>, cont: &mut dyn FnMut(usize, &mut Vec<Option<(usize, usize)>>) -> bool) -> bool {
        if !self.tick() { return false; }
        match node {
            RNode::Empty => cont(pos, caps),
            RNode::Char(c) => {
                if pos < self.text.len() && ch_eq(self.text[pos], *c, self.ci) { cont(pos + 1, caps) } else { false }
            }
            RNode::Any => {
                if pos < self.text.len() && self.text[pos] != '\n' { cont(pos + 1, caps) } else { false }
            }
            RNode::Class(cs) => {
                if pos < self.text.len() && cs.matches(self.text[pos], self.ci) { cont(pos + 1, caps) } else { false }
            }
            RNode::Start => if pos == 0 { cont(pos, caps) } else { false },
            RNode::End => if pos == self.text.len() { cont(pos, caps) } else { false },
            RNode::WordB(non) => {
                let before = pos > 0 && Self::is_word(self.text[pos - 1]);
                let after = pos < self.text.len() && Self::is_word(self.text[pos]);
                let is_boundary = before != after;
                if is_boundary != *non { cont(pos, caps) } else { false }
            }
            RNode::Seq(items) => self.mseq(items, pos, caps, cont),
            RNode::Alt(alts) => {
                for alt in alts {
                    let saved = caps.clone();
                    if self.mnode(alt, pos, caps, cont) { return true; }
                    *caps = saved;
                    if self.exhausted.get() { return false; }
                }
                false
            }
            RNode::Group(id, inner) => {
                let saved = caps.clone();
                let start = pos;
                let ok = self.mnode(inner, pos, caps, &mut |p, c| {
                    let prev = c.get(*id).cloned().flatten();
                    if *id < c.len() { c[*id] = Some((start, p)); }
                    if cont(p, c) { true } else { if *id < c.len() { c[*id] = prev; } false }
                });
                if !ok { *caps = saved; }
                ok
            }
            RNode::Look { ahead, positive, inner } => {
                let saved = caps.clone();
                let ok = if *ahead {
                    self.mnode(inner, pos, caps, &mut |_, _| true)
                } else {
                    let mut found = false;
                    for st in (0..=pos).rev() {
                        let mut trial = saved.clone();
                        let mut ended = false;
                        let matched = self.mnode(inner, st, &mut trial, &mut |p, _| {
                            if p == pos { ended = true; true } else { false }
                        });
                        if matched && ended { *caps = trial; found = true; break; }
                    }
                    found
                };
                let good = ok == *positive;
                if good {
                    if *positive { cont(pos, caps) } else { *caps = saved; cont(pos, caps) }
                } else { *caps = saved; false }
            }
            RNode::Rep { n, min, max, lazy } => self.mrep(n, *min, *max, *lazy, pos, caps, 0, cont),
            RNode::Backref(k) => {
                if let Some(Some((s, e))) = caps.get(*k).cloned() {
                    let len = e - s;
                    if pos + len <= self.text.len() {
                        let mut ok = true;
                        for i in 0..len {
                            if !ch_eq(self.text[pos + i], self.text[s + i], self.ci) { ok = false; break; }
                        }
                        if ok { return cont(pos + len, caps); }
                    }
                    false
                } else { false }
            }
        }
    }
    fn mseq(&self, seq: &[RNode], pos: usize, caps: &mut Vec<Option<(usize, usize)>>, cont: &mut dyn FnMut(usize, &mut Vec<Option<(usize, usize)>>) -> bool) -> bool {
        if seq.is_empty() { return cont(pos, caps); }
        let first = &seq[0];
        let rest = &seq[1..];
        self.mnode(first, pos, caps, &mut |p, c| self.mseq(rest, p, c, cont))
    }
    fn mrep(&self, node: &RNode, min: usize, max: Option<usize>, lazy: bool, pos: usize, caps: &mut Vec<Option<(usize, usize)>>, count: usize, cont: &mut dyn FnMut(usize, &mut Vec<Option<(usize, usize)>>) -> bool) -> bool {
        if !self.tick() { return false; }
        if count < min {
            return self.mnode(node, pos, caps, &mut |p, c| self.mrep(node, min, max, lazy, p, c, count + 1, cont));
        }
        let can_more = max.map_or(true, |m| count < m);
        if lazy {
            if cont(pos, caps) { return true; }
            if can_more && !self.exhausted.get() {
                let saved = caps.clone();
                let ok = self.mnode(node, pos, caps, &mut |p, c| {
                    if p == pos { return cont(p, c); }
                    self.mrep(node, min, max, lazy, p, c, count + 1, cont)
                });
                if ok { return true; }
                *caps = saved;
            }
            false
        } else {
            if can_more && !self.exhausted.get() {
                let saved = caps.clone();
                let ok = self.mnode(node, pos, caps, &mut |p, c| {
                    if p == pos { return cont(p, c); }
                    self.mrep(node, min, max, lazy, p, c, count + 1, cont)
                });
                if ok { return true; }
                *caps = saved;
            }
            if self.exhausted.get() { return false; }
            cont(pos, caps)
        }
    }
}

fn regex_find_from(re: &Regex, chars: &[char], byte_at: &[usize], from_char: usize) -> Result<Option<ReMatch>, String> {
    if from_char > chars.len() { return Ok(None); }
    for start in from_char..=chars.len() {
        let ctx = MatchCtx { text: chars, ci: re.ci, budget: std::cell::Cell::new(2_000_000), exhausted: std::cell::Cell::new(false) };
        let mut caps: Vec<Option<(usize, usize)>> = vec![None; re.ngroups + 1];
        let mut end_pos: Option<usize> = None;
        let mut out_caps: Option<Vec<Option<(usize, usize)>>> = None;
        let matched = ctx.mnode(&re.root, start, &mut caps, &mut |p, c| {
            end_pos = Some(p);
            out_caps = Some(c.clone());
            true
        });
        if matched {
            let e = end_pos.unwrap();
            let gc = out_caps.unwrap_or(caps);
            let groups = (1..=re.ngroups).map(|i| gc.get(i).cloned().flatten()).collect();
            return Ok(Some(ReMatch {
                start_char: start, end_char: e,
                start_byte: byte_at[start], end_byte: byte_at[e],
                groups, ngroups: re.ngroups,
            }));
        }
        if ctx.exhausted.get() || ctx.budget.get() == 0 {
            return Err("pattern too complex (backtracking limit exceeded)".into());
        }
    }
    Ok(None)
}

fn prep_regex(pattern: &str, text: &str, node: &str) -> Result<(Regex, Vec<char>, Vec<usize>), AilError> {
    let re = parse_regex(pattern).map_err(|e| err("E_REGEX", format!("invalid regex {pattern:?}: {e}"), node))?;
    let chars: Vec<char> = text.chars().collect();
    let mut byte_at: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    byte_at.push(text.len());
    Ok((re, chars, byte_at))
}

fn re_group_text<'a>(text: &'a str, byte_at: &[usize], m: &ReMatch, idx: usize) -> Option<&'a str> {
    if idx == 0 { return Some(&text[m.start_byte..m.end_byte]); }
    m.groups.get(idx - 1).and_then(|g| *g).map(|(s, e)| &text[byte_at[s]..byte_at[e]])
}

fn b_re_test(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("re_test", args, 2, 2, node)?;
    let pat = sarg("re_test", args, 0, node)?;
    let text = sarg("re_test", args, 1, node)?;
    let (re, chars, byte_at) = prep_regex(pat, text, node)?;
    let m = regex_find_from(&re, &chars, &byte_at, 0).map_err(|e| err("E_REGEX", e, node))?;
    Ok(Value::Bool(m.is_some()))
}

fn b_re_find(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("re_find", args, 2, 2, node)?;
    let pat = sarg("re_find", args, 0, node)?;
    let text = sarg("re_find", args, 1, node)?;
    let (re, chars, byte_at) = prep_regex(pat, text, node)?;
    let m = regex_find_from(&re, &chars, &byte_at, 0).map_err(|e| err("E_REGEX", e, node))?;
    Ok(match m { Some(m) => Value::str(&text[m.start_byte..m.end_byte]), None => Value::Nil })
}

fn b_re_find_all(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("re_find_all", args, 2, 2, node)?;
    let pat = sarg("re_find_all", args, 0, node)?;
    let text = sarg("re_find_all", args, 1, node)?;
    let (re, chars, byte_at) = prep_regex(pat, text, node)?;
    let mut out = Vec::new();
    let mut from = 0usize;
    loop {
        let m = regex_find_from(&re, &chars, &byte_at, from).map_err(|e| err("E_REGEX", e, node))?;
        match m {
            Some(m) => {
                out.push(text[m.start_byte..m.end_byte].to_string());
                if m.end_char > m.start_char { from = m.end_char; }
                else {
                    if m.start_char >= chars.len() { break; }
                    from = m.start_char + 1;
                }
                if from > chars.len() { break; }
            }
            None => break,
        }
    }
    Ok(str_list(out))
}

fn b_re_match(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("re_match", args, 2, 2, node)?;
    let pat = sarg("re_match", args, 0, node)?;
    let text = sarg("re_match", args, 1, node)?;
    let (re, chars, byte_at) = prep_regex(pat, text, node)?;
    let m = regex_find_from(&re, &chars, &byte_at, 0).map_err(|e| err("E_REGEX", e, node))?;
    match m {
        None => Ok(Value::Nil),
        Some(m) => {
            let groups: Vec<Value> = (1..=m.ngroups).map(|i| match re_group_text(text, &byte_at, &m, i) {
                Some(s) => Value::str(s), None => Value::Nil,
            }).collect();
            let named_map: BTreeMap<String, Value> = re.names.iter().map(|(name, idx)| {
                let v = match re_group_text(text, &byte_at, &m, *idx) { Some(s) => Value::str(s), None => Value::Nil };
                (name.clone(), v)
            }).collect();
            Ok(map_of(vec![
                ("match", Value::str(&text[m.start_byte..m.end_byte])),
                ("start", Value::Int(m.start_byte as i64)),
                ("end", Value::Int(m.end_byte as i64)),
                ("groups", Value::list(groups)),
                ("named", Value::map(named_map)),
            ]))
        }
    }
}

fn expand_replacement(re: &Regex, repl: &str, text: &str, byte_at: &[usize], m: &ReMatch, node: &str) -> Result<String, AilError> {
    let cs: Vec<char> = repl.chars().collect();
    let mut out = String::new();
    let mut i = 0usize;
    while i < cs.len() {
        if cs[i] == '$' && i + 1 < cs.len() {
            let nxt = cs[i + 1];
            if nxt == '$' { out.push('$'); i += 2; continue; }
            if nxt == '{' {
                let mut j = i + 2;
                let mut name = String::new();
                while j < cs.len() && cs[j] != '}' { name.push(cs[j]); j += 1; }
                if j >= cs.len() { return Err(err("E_REGEX", "re_replace: unterminated ${...} in replacement", node)); }
                let parsed_idx = if let Ok(idx) = name.parse::<usize>() { Some(idx) } else { re.names.get(&name).copied() };
                match parsed_idx {
                    Some(idx) => {
                        if idx == 0 || idx > m.ngroups { return Err(err("E_REGEX", format!("re_replace: replacement references unknown group {name}"), node)); }
                        if let Some(s) = re_group_text(text, byte_at, m, idx) { out.push_str(s); }
                    }
                    None => return Err(err("E_REGEX", format!("re_replace: replacement references unknown group {name}"), node)),
                }
                i = j + 1;
                continue;
            }
            if nxt.is_ascii_digit() {
                let mut j = i + 1;
                let mut num = String::new();
                while j < cs.len() && cs[j].is_ascii_digit() && num.len() < 2 { num.push(cs[j]); j += 1; }
                let idx: usize = num.parse().unwrap_or(0);
                if idx > m.ngroups { return Err(err("E_REGEX", format!("re_replace: replacement references unknown group {idx}"), node)); }
                if let Some(s) = re_group_text(text, byte_at, m, idx) { out.push_str(s); }
                i = j;
                continue;
            }
        }
        out.push(cs[i]); i += 1;
    }
    Ok(out)
}

fn b_re_replace(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("re_replace", args, 3, 3, node)?;
    let pat = sarg("re_replace", args, 0, node)?;
    let text = sarg("re_replace", args, 1, node)?;
    let repl = sarg("re_replace", args, 2, node)?;
    let (re, chars, byte_at) = prep_regex(pat, text, node)?;
    let mut out = String::new();
    let mut cursor_byte = 0usize;
    let mut from_char = 0usize;
    loop {
        let m = regex_find_from(&re, &chars, &byte_at, from_char).map_err(|e| err("E_REGEX", e, node))?;
        match m {
            None => { out.push_str(&text[cursor_byte..]); break; }
            Some(m) => {
                out.push_str(&text[cursor_byte..m.start_byte]);
                out.push_str(&expand_replacement(&re, repl, text, &byte_at, &m, node)?);
                cursor_byte = m.end_byte;
                if m.end_char > m.start_char { from_char = m.end_char; }
                else {
                    if m.start_char >= chars.len() { break; }
                    // preserve one char and continue after it
                    let nb = byte_at[m.start_char + 1];
                    out.push_str(&text[cursor_byte..nb]);
                    cursor_byte = nb;
                    from_char = m.start_char + 1;
                }
                if from_char > chars.len() { break; }
            }
        }
    }
    Ok(Value::str(out))
}

fn b_re_split(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("re_split", args, 2, 2, node)?;
    let pat = sarg("re_split", args, 0, node)?;
    let text = sarg("re_split", args, 1, node)?;
    let (re, chars, byte_at) = prep_regex(pat, text, node)?;
    let mut out: Vec<String> = Vec::new();
    let mut cursor_byte = 0usize;
    let mut from_char = 0usize;
    while from_char <= chars.len() {
        let m = regex_find_from(&re, &chars, &byte_at, from_char).map_err(|e| err("E_REGEX", e, node))?;
        match m {
            None => break,
            Some(m) => {
                out.push(text[cursor_byte..m.start_byte].to_string());
                if m.end_char > m.start_char {
                    cursor_byte = m.end_byte;
                    from_char = m.end_char;
                } else {
                    if m.start_char >= chars.len() {
                        // zero-width match at end: emit trailing empty part and finish
                        out.push(String::new());
                        cursor_byte = text.len();
                        from_char = chars.len() + 1;
                        continue;
                    }
                    let nb = byte_at[m.start_char + 1];
                    cursor_byte = nb;
                    from_char = m.start_char + 1;
                }
            }
        }
    }
    out.push(text[cursor_byte..].to_string());
    Ok(str_list(out))
}


// ---------------- sqlite3 via runtime dynamic loading (no build-time deps) ----------------

#[cfg(all(unix, target_os = "linux"))]
#[link(name = "dl")]
extern "C" {
    fn dlopen(filename: *const std::ffi::c_char, flag: std::ffi::c_int) -> *mut std::ffi::c_void;
    fn dlsym(handle: *mut std::ffi::c_void, symbol: *const std::ffi::c_char) -> *mut std::ffi::c_void;
}
#[cfg(all(unix, not(target_os = "linux")))]
extern "C" {
    fn dlopen(filename: *const std::ffi::c_char, flag: std::ffi::c_int) -> *mut std::ffi::c_void;
    fn dlsym(handle: *mut std::ffi::c_void, symbol: *const std::ffi::c_char) -> *mut std::ffi::c_void;
}
#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryA(name: *const std::ffi::c_char) -> *mut std::ffi::c_void;
    fn GetProcAddress(handle: *mut std::ffi::c_void, name: *const std::ffi::c_char) -> *mut std::ffi::c_void;
}

fn dyn_open_names(names: &[&[u8]]) -> Option<usize> {
    unsafe {
        #[cfg(unix)]
        {
            for n in names {
                let h = dlopen(n.as_ptr() as *const std::ffi::c_char, 1);
                if !h.is_null() { return Some(h as usize); }
            }
            None
        }
        #[cfg(windows)]
        {
            for n in names {
                let h = LoadLibraryA(n.as_ptr() as *const std::ffi::c_char);
                if !h.is_null() { return Some(h as usize); }
            }
            None
        }
        #[cfg(not(any(unix, windows)))]
        { let _ = names; None }
    }
}

fn dyn_open() -> Option<usize> {
    if cfg!(target_os = "macos") {
        dyn_open_names(&[b"libsqlite3.dylib\0", b"libsqlite3.0.dylib\0"])
    } else if cfg!(windows) {
        dyn_open_names(&[b"sqlite3.dll\0"])
    } else {
        dyn_open_names(&[b"libsqlite3.so.0\0", b"libsqlite3.so\0"])
    }
}

fn dyn_sym(handle: usize, name: &str) -> Option<usize> {
    use std::ffi::CString;
    unsafe {
        let c = CString::new(name).ok()?;
        #[cfg(unix)]
        {
            let p = dlsym(handle as *mut std::ffi::c_void, c.as_ptr());
            if p.is_null() { None } else { Some(p as usize) }
        }
        #[cfg(windows)]
        {
            let p = GetProcAddress(handle as *mut std::ffi::c_void, c.as_ptr());
            if p.is_null() { None } else { Some(p as usize) }
        }
        #[cfg(not(any(unix, windows)))]
        { let _ = (handle, c); None }
    }
}

type FnOpen = unsafe extern "C" fn(*const std::ffi::c_char, *mut *mut std::ffi::c_void, std::ffi::c_int, *const std::ffi::c_char) -> std::ffi::c_int;
type FnClose = unsafe extern "C" fn(*mut std::ffi::c_void) -> std::ffi::c_int;
type FnErrmsg = unsafe extern "C" fn(*mut std::ffi::c_void) -> *const std::ffi::c_char;
type FnPrepare = unsafe extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_char, std::ffi::c_int, *mut *mut std::ffi::c_void, *mut *const std::ffi::c_char) -> std::ffi::c_int;
type FnParamCount = unsafe extern "C" fn(*mut std::ffi::c_void) -> std::ffi::c_int;
type FnParamIndex = unsafe extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_char) -> std::ffi::c_int;
type FnBindInt64 = unsafe extern "C" fn(*mut std::ffi::c_void, std::ffi::c_int, i64) -> std::ffi::c_int;
type FnBindDouble = unsafe extern "C" fn(*mut std::ffi::c_void, std::ffi::c_int, f64) -> std::ffi::c_int;
type FnBindText = unsafe extern "C" fn(*mut std::ffi::c_void, std::ffi::c_int, *const std::ffi::c_char, std::ffi::c_int, *mut std::ffi::c_void) -> std::ffi::c_int;
type FnBindNull = unsafe extern "C" fn(*mut std::ffi::c_void, std::ffi::c_int) -> std::ffi::c_int;
type FnBindBlob = unsafe extern "C" fn(*mut std::ffi::c_void, std::ffi::c_int, *const std::ffi::c_void, std::ffi::c_int, *mut std::ffi::c_void) -> std::ffi::c_int;
type FnStep = unsafe extern "C" fn(*mut std::ffi::c_void) -> std::ffi::c_int;
type FnColCount = unsafe extern "C" fn(*mut std::ffi::c_void) -> std::ffi::c_int;
type FnColName = unsafe extern "C" fn(*mut std::ffi::c_void, std::ffi::c_int) -> *const std::ffi::c_char;
type FnColType = unsafe extern "C" fn(*mut std::ffi::c_void, std::ffi::c_int) -> std::ffi::c_int;
type FnColInt64 = unsafe extern "C" fn(*mut std::ffi::c_void, std::ffi::c_int) -> i64;
type FnColDouble = unsafe extern "C" fn(*mut std::ffi::c_void, std::ffi::c_int) -> f64;
type FnColText = unsafe extern "C" fn(*mut std::ffi::c_void, std::ffi::c_int) -> *const u8;
type FnColBytes = unsafe extern "C" fn(*mut std::ffi::c_void, std::ffi::c_int) -> std::ffi::c_int;
type FnFinalize = unsafe extern "C" fn(*mut std::ffi::c_void) -> std::ffi::c_int;
type FnChanges = unsafe extern "C" fn(*mut std::ffi::c_void) -> std::ffi::c_int;
type FnLastId = unsafe extern "C" fn(*mut std::ffi::c_void) -> i64;

struct SqliteApi {
    open: FnOpen, close: FnClose, errmsg: FnErrmsg, prepare: FnPrepare,
    bind_param_count: FnParamCount, bind_param_index: FnParamIndex,
    bind_int64: FnBindInt64, bind_double: FnBindDouble, bind_text: FnBindText, bind_null: FnBindNull, bind_blob: FnBindBlob,
    step: FnStep, col_count: FnColCount, col_name: FnColName, col_type: FnColType,
    col_int64: FnColInt64, col_double: FnColDouble, col_text: FnColText, col_bytes: FnColBytes,
    finalize: FnFinalize, changes: FnChanges, last_id: FnLastId,
}

static SQLITE_API: OnceLock<Option<SqliteApi>> = OnceLock::new();

fn load_sqlite_api() -> Option<SqliteApi> {
    let h = dyn_open()?;
    unsafe fn get<T: Copy>(h: usize, name: &str) -> Option<T> {
        let p = dyn_sym(h, name)?;
        let p = p as *const ();
        if std::mem::size_of::<T>() != std::mem::size_of::<*const ()>() { return None; }
        Some(std::mem::transmute_copy::<*const (), T>(&p))
    }
    unsafe {
        Some(SqliteApi {
            open: get(h, "sqlite3_open_v2")?,
            close: get(h, "sqlite3_close")?,
            errmsg: get(h, "sqlite3_errmsg")?,
            prepare: get(h, "sqlite3_prepare_v2")?,
            bind_param_count: get(h, "sqlite3_bind_parameter_count")?,
            bind_param_index: get(h, "sqlite3_bind_parameter_index")?,
            bind_int64: get(h, "sqlite3_bind_int64")?,
            bind_double: get(h, "sqlite3_bind_double")?,
            bind_text: get(h, "sqlite3_bind_text")?,
            bind_null: get(h, "sqlite3_bind_null")?,
            bind_blob: get(h, "sqlite3_bind_blob")?,
            step: get(h, "sqlite3_step")?,
            col_count: get(h, "sqlite3_column_count")?,
            col_name: get(h, "sqlite3_column_name")?,
            col_type: get(h, "sqlite3_column_type")?,
            col_int64: get(h, "sqlite3_column_int64")?,
            col_double: get(h, "sqlite3_column_double")?,
            col_text: get(h, "sqlite3_column_text")?,
            col_bytes: get(h, "sqlite3_column_bytes")?,
            finalize: get(h, "sqlite3_finalize")?,
            changes: get(h, "sqlite3_changes")?,
            last_id: get(h, "sqlite3_last_insert_rowid")?,
        })
    }
}

fn sqlite_api(node: &str) -> Result<&'static SqliteApi, AilError> {
    let opt = SQLITE_API.get_or_init(load_sqlite_api);
    match opt {
        Some(a) => Ok(a),
        None => Err(err("E_DB", "sqlite3 shared library not found (install libsqlite3 / libsqlite3.so.0 / sqlite3.dll)", node)),
    }
}

struct SqliteDb { api: &'static SqliteApi, ptr: *mut std::ffi::c_void }
impl Drop for SqliteDb {
    fn drop(&mut self) { unsafe { (self.api.close)(self.ptr); } }
}
impl SqliteDb {
    fn errmsg(&self) -> String {
        unsafe {
            let p = (self.api.errmsg)(self.ptr);
            if p.is_null() { "unknown sqlite error".into() } else { std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned() }
        }
    }
}

struct SqliteStmt { api: &'static SqliteApi, ptr: *mut std::ffi::c_void }
impl Drop for SqliteStmt {
    fn drop(&mut self) { unsafe { (self.api.finalize)(self.ptr); } }
}

fn sqlite_open(api: &'static SqliteApi, path: &str, node: &str) -> Result<SqliteDb, AilError> {
    let c = std::ffi::CString::new(path).map_err(|_| err("E_DB", "sqlite: path contains NUL", node))?;
    let mut ptr: *mut std::ffi::c_void = std::ptr::null_mut();
    let rc = unsafe { (api.open)(c.as_ptr(), &mut ptr, 2 | 4, std::ptr::null()) };
    if rc != 0 {
        let msg = if ptr.is_null() { format!("open failed (rc {rc})") } else {
            let db = SqliteDb { api, ptr };
            db.errmsg()
        };
        return Err(err("E_DB", format!("sqlite open {path}: {msg}"), node));
    }
    if ptr.is_null() { return Err(err("E_DB", "sqlite open returned null connection", node)); }
    Ok(SqliteDb { api, ptr })
}

fn sqlite_prepare(db: &SqliteDb, sql: &str, node: &str) -> Result<SqliteStmt, AilError> {
    let c = std::ffi::CString::new(sql).map_err(|_| err("E_DB", "sqlite: SQL contains NUL", node))?;
    let mut stmt: *mut std::ffi::c_void = std::ptr::null_mut();
    let mut tail: *const std::ffi::c_char = std::ptr::null();
    let rc = unsafe { (db.api.prepare)(db.ptr, c.as_ptr(), -1, &mut stmt, &mut tail) };
    if rc != 0 || stmt.is_null() {
        return Err(err("E_DB", format!("sqlite: {}", db.errmsg()), node));
    }
    Ok(SqliteStmt { api: db.api, ptr: stmt })
}

fn sqlite_bind_value(api: &'static SqliteApi, stmt: *mut std::ffi::c_void, idx: std::ffi::c_int, v: &Value, node: &str) -> Result<(), AilError> {
    if let Some(bytes) = v.as_bytes_ref() {
        let rc = unsafe { (api.bind_blob)(stmt, idx, bytes.as_ptr() as *const std::ffi::c_void, bytes.len() as std::ffi::c_int, (-1isize) as *mut std::ffi::c_void) };
        if rc != 0 { return Err(err("E_DB", format!("sqlite bind blob failed (rc {rc})"), node)); }
        return Ok(());
    }
    if let Some(m) = v.as_map_ref() {
        if let Some(s) = m.get("blob_base64").and_then(|x| x.as_str_ref()) {
            let bytes = b64_decode_bytes(s).map_err(|e| err("E_DB", format!("sqlite: invalid blob_base64: {e}"), node))?;
            let rc = unsafe { (api.bind_blob)(stmt, idx, bytes.as_ptr() as *const std::ffi::c_void, bytes.len() as std::ffi::c_int, (-1isize) as *mut std::ffi::c_void) };
            if rc != 0 { return Err(err("E_DB", format!("sqlite bind blob failed (rc {rc})"), node)); }
            return Ok(());
        }
    }
    let rc = unsafe {
        if let Some(i) = v.as_int() { (api.bind_int64)(stmt, idx, i) }
        else if let Some(n) = v.as_num() { (api.bind_double)(stmt, idx, n) }
        else if let Some(b) = v.as_bool() { (api.bind_int64)(stmt, idx, if b { 1 } else { 0 }) }
        else if v.is_nil() { (api.bind_null)(stmt, idx) }
        else if let Some(s) = v.as_str_ref() {
            (api.bind_text)(stmt, idx, s.as_ptr() as *const std::ffi::c_char, s.len() as std::ffi::c_int, (-1isize) as *mut std::ffi::c_void)
        } else {
            let js = v.to_json().unwrap_or_else(|_| v.display());
            (api.bind_text)(stmt, idx, js.as_ptr() as *const std::ffi::c_char, js.len() as std::ffi::c_int, (-1isize) as *mut std::ffi::c_void)
        }
    };
    if rc != 0 { return Err(err("E_DB", format!("sqlite bind failed (rc {rc})"), node)); }
    Ok(())
}

fn sqlite_bind_params(api: &'static SqliteApi, db: &SqliteDb, stmt: &SqliteStmt, params: Option<&Value>, node: &str) -> Result<(), AilError> {
    let p = match params { Some(v) if !v.is_nil() => v, _ => return Ok(()) };
    if let Some(xs) = list_of(p) {
        let count = unsafe { (api.bind_param_count)(stmt.ptr) };
        if xs.len() > count as usize {
            return Err(err("E_DB", format!("sqlite: {} parameters supplied but statement has {count} placeholders", xs.len()), node));
        }
        for (i, v) in xs.iter().enumerate() {
            sqlite_bind_value(api, stmt.ptr, (i + 1) as std::ffi::c_int, v, node)?;
        }
        return Ok(());
    }
    if let Some(m) = p.as_map_ref() {
        for (k, v) in m.iter() {
            let key = if k.starts_with(':') || k.starts_with('@') || k.starts_with('$') { k.to_string() } else { format!(":{k}") };
            let ck = std::ffi::CString::new(key.as_str()).map_err(|_| err("E_DB", "sqlite: parameter name contains NUL", node))?;
            let idx = unsafe { (api.bind_param_index)(stmt.ptr, ck.as_ptr()) };
            if idx == 0 {
                return Err(err("E_DB", format!("sqlite: unknown named parameter {key}"), node));
            }
            sqlite_bind_value(api, stmt.ptr, idx, v, node)?;
        }
        return Ok(());
    }
    Err(err("E_TYPE", "sqlite: params must be a list, a map, or nil", node))
}

fn sqlite_column_value(api: &'static SqliteApi, stmt: &SqliteStmt, i: std::ffi::c_int) -> Value {
    let ty = unsafe { (api.col_type)(stmt.ptr, i) };
    match ty {
        1 => Value::Int(unsafe { (api.col_int64)(stmt.ptr, i) }),
        2 => Value::Num(unsafe { (api.col_double)(stmt.ptr, i) }),
        3 | 4 => unsafe {
            let p = (api.col_text)(stmt.ptr, i);
            let n = (api.col_bytes)(stmt.ptr, i);
            if p.is_null() || n <= 0 { return if ty == 4 { Value::str("") } else { Value::str("") }; }
            let bytes = std::slice::from_raw_parts(p, n as usize);
            if ty == 4 {
                Value::bytes(bytes.to_vec())
            } else {
                Value::str(String::from_utf8_lossy(bytes).into_owned())
            }
        },
        _ => Value::Nil,
    }
}

fn sqlite_collect_rows(api: &'static SqliteApi, db: &SqliteDb, stmt: &SqliteStmt, node: &str) -> Result<Vec<Value>, AilError> {
    let ncols = unsafe { (api.col_count)(stmt.ptr) };
    let names: Vec<String> = (0..ncols).map(|i| unsafe {
        let p = (api.col_name)(stmt.ptr, i);
        if p.is_null() { format!("column_{i}") } else { std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned() }
    }).collect();
    let mut rows = Vec::new();
    loop {
        let rc = unsafe { (api.step)(stmt.ptr) };
        match rc {
            100 => {
                let mut m = BTreeMap::new();
                for i in 0..ncols {
                    let v = sqlite_column_value(api, stmt, i);
                    m.insert(names[i as usize].clone(), v);
                }
                rows.push(Value::map(m));
            }
            101 => break,
            _ => return Err(err("E_DB", format!("sqlite: {}", db.errmsg()), node)),
        }
    }
    Ok(rows)
}

fn sqlite_exec_stmt(api: &'static SqliteApi, db: &SqliteDb, stmt: &SqliteStmt, node: &str) -> Result<Value, AilError> {
    loop {
        let rc = unsafe { (api.step)(stmt.ptr) };
        match rc {
            100 => continue,
            101 => break,
            _ => return Err(err("E_DB", format!("sqlite: {}", db.errmsg()), node)),
        }
    }
    let changes = unsafe { (api.changes)(db.ptr) } as i64;
    let last_id = unsafe { (api.last_id)(db.ptr) };
    Ok(map_of(vec![("changes", Value::Int(changes)), ("last_id", Value::Int(last_id))]))
}

fn sqlite_simple_exec(db: &SqliteDb, sql: &str, node: &str) -> Result<(), AilError> {
    let stmt = sqlite_prepare(db, sql, node)?;
    let _ = sqlite_exec_stmt(db.api, db, &stmt, node)?;
    Ok(())
}

fn b_sqlite_query(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("sqlite_query", args, 2, 3, node)?;
    let path = sarg("sqlite_query", args, 0, node)?;
    let sql = sarg("sqlite_query", args, 1, node)?;
    let api = sqlite_api(node)?;
    let db = sqlite_open(api, path, node)?;
    let stmt = sqlite_prepare(&db, sql, node)?;
    let ncols = unsafe { (api.col_count)(stmt.ptr) };
    if ncols <= 0 {
        return Err(err("E_DB", "sqlite_query: statement returns no columns (use sqlite_exec for DDL/DML)", node));
    }
    sqlite_bind_params(api, &db, &stmt, args.get(2), node)?;
    let rows = sqlite_collect_rows(api, &db, &stmt, node)?;
    Ok(Value::list(rows))
}

fn b_sqlite_exec(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("sqlite_exec", args, 2, 3, node)?;
    let path = sarg("sqlite_exec", args, 0, node)?;
    let sql = sarg("sqlite_exec", args, 1, node)?;
    let api = sqlite_api(node)?;
    let db = sqlite_open(api, path, node)?;
    let stmt = sqlite_prepare(&db, sql, node)?;
    let ncols = unsafe { (api.col_count)(stmt.ptr) };
    if ncols > 0 {
        return Err(err("E_DB", "sqlite_exec: statement returns rows (use sqlite_query instead)", node));
    }
    sqlite_bind_params(api, &db, &stmt, args.get(2), node)?;
    sqlite_exec_stmt(api, &db, &stmt, node)
}

fn b_sqlite_batch(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("sqlite_batch", args, 2, 3, node)?;
    let path = sarg("sqlite_batch", args, 0, node)?;
    let ops = list_of(&args[1]).ok_or_else(|| err("E_TYPE", "sqlite_batch: ops must be a list of SQL strings or {sql, params}", node))?;
    let tx = opt_bool(args, 2, "transaction", true);
    let api = sqlite_api(node)?;
    let db = sqlite_open(api, path, node)?;
    if tx { sqlite_simple_exec(&db, "BEGIN", node)?; }
    let mut results = Vec::with_capacity(ops.len());
    for (i, op) in ops.iter().enumerate() {
        let (sql, params): (String, Option<Value>) = if let Some(s) = op.as_str_ref() {
            (s.to_string(), None)
        } else if let Some(m) = op.as_map_ref() {
            let sql = match m.get("sql").and_then(|v| v.as_str_ref()) {
                Some(s) => s.to_string(),
                None => {
                    if tx { let _ = sqlite_simple_exec(&db, "ROLLBACK", node); }
                    return Err(err("E_DB", format!("sqlite_batch: op {i} is missing string field `sql`"), node));
                }
            };
            let params = m.get("params").cloned();
            (sql, params)
        } else {
            if tx { let _ = sqlite_simple_exec(&db, "ROLLBACK", node); }
            return Err(err("E_TYPE", format!("sqlite_batch: op {i} must be a string or a map {{sql, params}}"), node));
        };
        let res = (|| -> Result<Value, AilError> {
            let stmt = sqlite_prepare(&db, &sql, node)?;
            let ncols = unsafe { (api.col_count)(stmt.ptr) };
            sqlite_bind_params(api, &db, &stmt, params.as_ref(), node)?;
            if ncols > 0 {
                let rows = sqlite_collect_rows(api, &db, &stmt, node)?;
                Ok(map_of(vec![("rows", Value::list(rows))]))
            } else {
                sqlite_exec_stmt(api, &db, &stmt, node)
            }
        })();
        match res {
            Ok(v) => results.push(v),
            Err(e) => {
                if tx { let _ = sqlite_simple_exec(&db, "ROLLBACK", node); }
                return Err(err("E_DB", format!("sqlite_batch: op {i}: {}", e.msg), node));
            }
        }
    }
    if tx {
        if let Err(e) = sqlite_simple_exec(&db, "COMMIT", node) {
            let _ = sqlite_simple_exec(&db, "ROLLBACK", node);
            return Err(e);
        }
    }
    Ok(Value::list(results))
}


// ---------------- explicit sequential evaluation ----------------

fn b_seq(args: &[Value], node: &str, holes: &HashMap<String, Value>) -> Result<Value, AilError> {
    need("seq", args, 1, 1, node)?;
    let thunks = list_of(&args[0]).ok_or_else(|| err("E_TYPE", "seq: expects a list of zero-arg functions", node))?;
    let mut out = Vec::with_capacity(thunks.len());
    for (i, t) in thunks.iter().enumerate() {
        match crate::eval::rt::apply_holes(t, &[], node, holes) {
            Ok(v) => out.push(v),
            Err(e) => return Err(err(e.code, format!("seq[{i}]: {}", e.msg), node)),
        }
    }
    Ok(Value::list(out))
}

// ---------------- HTML / XML DOM parser + selectors ----------------

#[derive(Clone)]
enum DomChild { Elem(DomNode), Text(String) }
#[derive(Clone)]
struct DomNode { tag: String, attrs: BTreeMap<String, String>, children: Vec<DomChild> }

impl DomNode {
    fn to_value(&self) -> Value {
        let mut attrs = BTreeMap::new();
        for (k, v) in &self.attrs { attrs.insert(k.clone(), Value::str(v.as_str())); }
        let children: Vec<Value> = self.children.iter().map(|c| match c {
            DomChild::Elem(e) => e.to_value(),
            DomChild::Text(t) => Value::str(t.as_str()),
        }).collect();
        let mut m = BTreeMap::new();
        m.insert("tag".to_string(), Value::str(self.tag.as_str()));
        m.insert("attrs".to_string(), Value::map(attrs));
        m.insert("children".to_string(), Value::list(children));
        Value::map(m)
    }
}

fn find_char_seq(cs: &[char], from: usize, pat: &str, ci: bool) -> Option<usize> {
    let p: Vec<char> = if ci { pat.chars().map(|c| c.to_ascii_lowercase()).collect() } else { pat.chars().collect() };
    if p.is_empty() || from >= cs.len() || cs.len() - from < p.len() { return None; }
    for i in from..=cs.len() - p.len() {
        let mut ok = true;
        for j in 0..p.len() {
            let c = if ci { cs[i + j].to_ascii_lowercase() } else { cs[i + j] };
            if c != p[j] { ok = false; break; }
        }
        if ok { return Some(i); }
    }
    None
}

fn is_void_tag(tag: &str) -> bool {
    matches!(tag, "area" | "base" | "br" | "col" | "embed" | "hr" | "img" | "input" | "link" | "meta" | "param" | "source" | "track" | "wbr")
}

fn parse_markup(text: &str, xml: bool, node: &str) -> Result<Value, AilError> {
    let code: &'static str = if xml { "E_XML" } else { "E_HTML" };
    let cs: Vec<char> = text.chars().collect();
    let mut stack: Vec<DomNode> = vec![DomNode { tag: "#document".into(), attrs: BTreeMap::new(), children: Vec::new() }];
    let mut i = 0usize;
    let n = cs.len();
    while i < n {
        if cs[i] != '<' {
            let start = i;
            while i < n && cs[i] != '<' { i += 1; }
            let raw: String = cs[start..i].iter().collect();
            let dec = html_entities(&raw);
            if !dec.is_empty() {
                if let Some(top) = stack.last_mut() { top.children.push(DomChild::Text(dec)); }
            }
            continue;
        }
        // markup
        if find_char_seq(&cs, i, "<!--", false) == Some(i) {
            if let Some(end) = find_char_seq(&cs, i + 4, "-->", false) { i = end + 3; }
            else { if xml { return Err(err(code, "unterminated comment", node)); } break; }
            continue;
        }
        if find_char_seq(&cs, i, "<![CDATA[", false) == Some(i) {
            if let Some(end) = find_char_seq(&cs, i + 9, "]]>", false) {
                let raw: String = cs[i + 9..end].iter().collect();
                if let Some(top) = stack.last_mut() { top.children.push(DomChild::Text(raw)); }
                i = end + 3;
                continue;
            }
            return Err(err(code, "unterminated CDATA section", node));
        }
        if find_char_seq(&cs, i, "<?", false) == Some(i) {
            if let Some(end) = find_char_seq(&cs, i + 2, "?>", false) { i = end + 2; continue; }
            return Err(err(code, "unterminated processing instruction", node));
        }
        if i + 1 < n && cs[i + 1] == '!' {
            // doctype or declaration: skip to '>'
            let mut j = i + 2;
            while j < n && cs[j] != '>' { j += 1; }
            if j >= n { return Err(err(code, "unterminated declaration", node)); }
            i = j + 1;
            continue;
        }
        if i + 1 < n && cs[i + 1] == '/' {
            // closing tag
            let mut j = i + 2;
            while j < n && cs[j].is_whitespace() { j += 1; }
            let ns = j;
            while j < n && !cs[j].is_whitespace() && cs[j] != '>' { j += 1; }
            let mut name: String = cs[ns..j].iter().collect();
            if !xml { name = name.to_ascii_lowercase(); }
            while j < n && cs[j] != '>' { j += 1; }
            if j >= n { return Err(err(code, "unterminated closing tag", node)); }
            i = j + 1;
            if name.is_empty() { if xml { return Err(err(code, "empty closing tag", node)); } continue; }
            if xml {
                if stack.len() < 2 || stack.last().unwrap().tag != name {
                    return Err(err(code, format!("mismatched closing tag </{name}> (open: {})", stack.last().map(|x| x.tag.as_str()).unwrap_or("none")), node));
                }
                let finished = stack.pop().unwrap();
                if let Some(top) = stack.last_mut() { top.children.push(DomChild::Elem(finished)); }
            } else {
                if let Some(pos) = stack.iter().rposition(|el| el.tag == name) {
                    if pos == 0 {
                        // stray close for root: ignore
                    } else {
                        while stack.len() > pos {
                            let finished = stack.pop().unwrap();
                            if let Some(top) = stack.last_mut() { top.children.push(DomChild::Elem(finished)); }
                        }
                    }
                }
            }
            continue;
        }
        // opening tag
        let mut j = i + 1;
        let ns = j;
        while j < n && !cs[j].is_whitespace() && cs[j] != '>' && cs[j] != '/' { j += 1; }
        if j == ns {
            // literal '<' in text
            if xml { return Err(err(code, "invalid tag name", node)); }
            if let Some(top) = stack.last_mut() { top.children.push(DomChild::Text("<".into())); }
            i += 1;
            continue;
        }
        let mut tag: String = cs[ns..j].iter().collect();
        if !xml { tag = tag.to_ascii_lowercase(); }
        let mut attrs: BTreeMap<String, String> = BTreeMap::new();
        let mut self_close = false;
        loop {
            while j < n && cs[j].is_whitespace() { j += 1; }
            if j >= n { return Err(err(code, format!("unterminated tag <{tag}>"), node)); }
            if cs[j] == '>' { j += 1; break; }
            if cs[j] == '/' {
                if j + 1 < n && cs[j + 1] == '>' { self_close = true; j += 2; break; }
                j += 1; continue;
            }
            let as_ = j;
            while j < n && !cs[j].is_whitespace() && cs[j] != '=' && cs[j] != '>' && cs[j] != '/' { j += 1; }
            if j == as_ { j += 1; continue; }
            let mut aname: String = cs[as_..j].iter().collect();
            if !xml { aname = aname.to_ascii_lowercase(); }
            while j < n && cs[j].is_whitespace() { j += 1; }
            let mut aval = String::new();
            if j < n && cs[j] == '=' {
                j += 1;
                while j < n && cs[j].is_whitespace() { j += 1; }
                if j < n && (cs[j] == '"' || cs[j] == '\'') {
                    let q = cs[j]; j += 1;
                    let vs = j;
                    while j < n && cs[j] != q { j += 1; }
                    if j >= n { return Err(err(code, format!("unterminated attribute value in <{tag}>"), node)); }
                    aval = cs[vs..j].iter().collect();
                    j += 1;
                } else {
                    let vs = j;
                    while j < n && !cs[j].is_whitespace() && cs[j] != '>' && cs[j] != '/' { j += 1; }
                    aval = cs[vs..j].iter().collect();
                }
            }
            if xml && attrs.contains_key(&aname) { return Err(err(code, format!("duplicate attribute {aname} on <{tag}>"), node)); }
            attrs.insert(aname, html_entities(&aval));
        }
        i = j;
        let new_node = DomNode { tag: tag.clone(), attrs, children: Vec::new() };
        if self_close || (!xml && is_void_tag(&tag)) {
            if let Some(top) = stack.last_mut() { top.children.push(DomChild::Elem(new_node)); }
            continue;
        }
        stack.push(new_node);
        if !xml && (tag == "script" || tag == "style") {
            let close = format!("</{tag}>");
            if let Some(rel) = find_char_seq(&cs, i, &close, true) {
                let raw: String = cs[i..rel].iter().collect();
                if let Some(top) = stack.last_mut() { if !raw.is_empty() { top.children.push(DomChild::Text(raw)); } }
                let finished = stack.pop().unwrap();
                if let Some(top) = stack.last_mut() { top.children.push(DomChild::Elem(finished)); }
                let mut k = rel + close.chars().count();
                while k < n && cs[k] != '>' { k += 1; }
                i = if k < n { k + 1 } else { n };
            }
        }
    }
    if xml && stack.len() != 1 {
        let open = stack.last().map(|x| x.tag.clone()).unwrap_or_default();
        return Err(err(code, format!("unclosed XML tag <{open}>"), node));
    }
    while stack.len() > 1 {
        let finished = stack.pop().unwrap();
        if let Some(top) = stack.last_mut() { top.children.push(DomChild::Elem(finished)); }
    }
    Ok(stack.pop().unwrap().to_value())
}

fn b_html_parse(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("html_parse", args, 1, 1, node)?;
    parse_markup(sarg("html_parse", args, 0, node)?, false, node)
}

fn b_xml_parse(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("xml_parse", args, 1, 1, node)?;
    parse_markup(sarg("xml_parse", args, 0, node)?, true, node)
}

fn dom_children(node: &Value) -> &[Value] {
    node.as_map_ref().and_then(|m| m.get("children")).and_then(|v| v.as_list_ref()).map(|xs| xs.as_slice()).unwrap_or(&[])
}

fn dom_is_element(v: &Value) -> bool { v.as_map_ref().map(|m| m.get("tag").is_some()).unwrap_or(false) }

fn dom_node_text(v: &Value, out: &mut String) {
    if let Some(s) = v.as_str_ref() { out.push_str(s); return; }
    if dom_is_element(v) {
        let mut pieces: Vec<String> = Vec::new();
        for c in dom_children(v) {
            let mut piece = String::new();
            dom_node_text(c, &mut piece);
            let t = piece.trim();
            if !t.is_empty() { pieces.push(t.to_string()); }
        }
        if !pieces.is_empty() {
            if !out.is_empty() && !out.chars().last().map(|c| c.is_whitespace()).unwrap_or(true) { out.push(' '); }
            out.push_str(&pieces.join(" "));
        }
    }
}

fn normalize_decoded_text(s: &str) -> String {
    let mut out = String::new();
    let mut last_ws = false;
    for c in s.chars() {
        if c.is_whitespace() { if !last_ws && !out.is_empty() { out.push(' '); last_ws = true; } }
        else { out.push(c); last_ws = false; }
    }
    out.trim().to_string()
}

fn b_node_text(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("node_text", args, 1, 1, node)?;
    let mut out = String::new();
    dom_node_text(&args[0], &mut out);
    Ok(Value::str(normalize_decoded_text(&out)))
}

fn b_node_attr(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("node_attr", args, 2, 2, node)?;
    let name = sarg("node_attr", args, 1, node)?;
    let v = args[0].as_map_ref().and_then(|m| m.get("attrs")).and_then(|a| a.as_map_ref()).and_then(|a| a.get(name)).cloned();
    Ok(v.unwrap_or(Value::Nil))
}

fn selector_compound_match(node: &Value, sel: &str, xml: bool) -> bool {
    let m = match node.as_map_ref() { Some(m) => m, None => return false };
    let tag = match m.get("tag").and_then(|v| v.as_str_ref()) { Some(t) => t, None => return false };
    let attrs = m.get("attrs").and_then(|v| v.as_map_ref());
    let cs: Vec<char> = sel.chars().collect();
    let mut i = 0usize;
    // optional tag or *
    let ts = i;
    while i < cs.len() && !matches!(cs[i], '.' | '#' | '[') { i += 1; }
    let mut tag_sel: String = cs[ts..i].iter().collect();
    if !xml { tag_sel = tag_sel.to_ascii_lowercase(); }
    if !tag_sel.is_empty() && tag_sel != "*" {
        if xml { if tag != tag_sel { return false; } } else if tag != tag_sel { return false; }
    }
    while i < cs.len() {
        match cs[i] {
            '.' => {
                i += 1; let st = i;
                while i < cs.len() && !matches!(cs[i], '.' | '#' | '[') { i += 1; }
                let want: String = cs[st..i].iter().collect();
                let class = attrs.and_then(|a| a.get("class")).and_then(|v| v.as_str_ref()).unwrap_or("");
                if !class.split_whitespace().any(|c| c == want) { return false; }
            }
            '#' => {
                i += 1; let st = i;
                while i < cs.len() && !matches!(cs[i], '.' | '#' | '[') { i += 1; }
                let want: String = cs[st..i].iter().collect();
                let id = attrs.and_then(|a| a.get("id")).and_then(|v| v.as_str_ref()).unwrap_or("");
                if id != want { return false; }
            }
            '[' => {
                i += 1; let st = i;
                let mut quote: Option<char> = None;
                while i < cs.len() {
                    let c = cs[i];
                    if let Some(q) = quote { if c == q { quote = None; } }
                    else if c == '"' || c == '\'' { quote = Some(c); }
                    else if c == ']' { break; }
                    i += 1;
                }
                if i >= cs.len() { return false; }
                let inside: String = cs[st..i].iter().collect();
                i += 1;
                if !selector_attr_match(attrs, &inside, xml) { return false; }
            }
            _ => { i += 1; }
        }
    }
    true
}

fn selector_attr_match(attrs: Option<&crate::value::MapData>, inside: &str, xml: bool) -> bool {
    let t = inside.trim();
    if t.is_empty() { return false; }
    let cs: Vec<char> = t.chars().collect();
    // Find the first operator outside quotes (longest two-char operators first).
    let mut op_pos = None;
    let mut op_len = 0usize;
    let mut i = 0usize;
    let mut quote: Option<char> = None;
    while i < cs.len() {
        let c = cs[i];
        if let Some(q) = quote { if c == q { quote = None; } i += 1; continue; }
        if c == '"' || c == '\'' { quote = Some(c); i += 1; continue; }
        if i + 1 < cs.len() && matches!(cs[i + 1], '=') && matches!(c, '~' | '^' | '$' | '*' | '!' | '=') {
            op_pos = Some(i); op_len = 2; break;
        }
        if c == '=' { op_pos = Some(i); op_len = 1; break; }
        i += 1;
    }
    let (key_raw, op, want_raw) = match op_pos {
        Some(p) => (cs[..p].iter().collect::<String>(), cs[p..p + op_len].iter().collect::<String>(), Some(cs[p + op_len..].iter().collect::<String>())),
        None => (t.to_string(), String::new(), None),
    };
    let mut key = key_raw.trim().to_string();
    if !xml { key = key.to_ascii_lowercase(); }
    let val = attrs.and_then(|a| a.get(&key)).and_then(|v| v.as_str_ref());
    let want_owned = match want_raw {
        None => return val.is_some(),
        Some(w) => {
            let w = w.trim();
            let unq = if w.len() >= 2 && ((w.starts_with('"') && w.ends_with('"')) || (w.starts_with('\'') && w.ends_with('\''))) { &w[1..w.len() - 1] } else { w };
            unq.replace("\\\"", "\"").replace("\\'", "'").replace("\\\\", "\\")
        }
    };
    let want = want_owned.as_str();
    let v = match val { Some(v) => v, None => return op == "!=" };
    match op.as_str() {
        "=" => v == want,
        "!=" => v != want,
        "~=" => !want.is_empty() && v.split_whitespace().any(|w| w == want),
        "^=" => !want.is_empty() && v.starts_with(want),
        "$=" => !want.is_empty() && v.ends_with(want),
        "*=" => !want.is_empty() && v.contains(want),
        _ => false,
    }
}

fn selector_parse_steps(alt: &str) -> Vec<(bool, String)> {
    let cs: Vec<char> = alt.chars().collect();
    let mut steps: Vec<(bool, String)> = Vec::new();
    let mut cur = String::new();
    let mut pending_child = false;
    let mut bracket = 0usize;
    let mut quote: Option<char> = None;
    for &c in &cs {
        if let Some(q) = quote {
            cur.push(c);
            if c == q { quote = None; }
            continue;
        }
        if c == '"' || c == '\'' { quote = Some(c); cur.push(c); continue; }
        if c == '[' { bracket += 1; cur.push(c); continue; }
        if c == ']' { if bracket > 0 { bracket -= 1; } cur.push(c); continue; }
        if bracket == 0 {
            if c == '>' {
                if !cur.is_empty() { steps.push((pending_child, std::mem::take(&mut cur))); pending_child = false; }
                pending_child = true;
                continue;
            }
            if c.is_whitespace() {
                if !cur.is_empty() { steps.push((pending_child, std::mem::take(&mut cur))); pending_child = false; }
                continue;
            }
        }
        cur.push(c);
    }
    if !cur.is_empty() { steps.push((pending_child, cur)); }
    steps
}

fn collect_descendant_elements(node: &Value, xml: bool, out: &mut Vec<Value>) {
    for child in dom_children(node) {
        if dom_is_element(child) {
            out.push(child.clone());
            collect_descendant_elements(child, xml, out);
        }
    }
}

fn select_steps(root: &Value, steps: &[(bool, String)], xml: bool) -> Vec<Value> {
    if steps.is_empty() { return Vec::new(); }
    let mut candidates: Vec<Value> = Vec::new();
    if dom_is_element(root) && selector_compound_match(root, &steps[0].1, xml) {
        candidates.push(root.clone());
    }
    let mut all = Vec::new();
    collect_descendant_elements(root, xml, &mut all);
    for el in all {
        if selector_compound_match(&el, &steps[0].1, xml) { candidates.push(el); }
    }
    for (child_rel, comp) in &steps[1..] {
        let mut next: Vec<Value> = Vec::new();
        for c in &candidates {
            if *child_rel {
                for ch in dom_children(c) {
                    if dom_is_element(ch) && selector_compound_match(ch, comp, xml) { next.push(ch.clone()); }
                }
            } else {
                let mut desc = Vec::new();
                collect_descendant_elements(c, xml, &mut desc);
                for d in desc {
                    if selector_compound_match(&d, comp, xml) { next.push(d); }
                }
            }
        }
        candidates = next;
    }
    candidates
}

fn collect_all_elements(node: &Value, xml: bool, out: &mut Vec<Value>) {
    for child in dom_children(node) {
        if dom_is_element(child) {
            out.push(child.clone());
            collect_all_elements(child, xml, out);
        }
    }
}

fn selector_select(root: &Value, selector: &str, xml: bool, node: &str) -> Result<Value, AilError> {
    let mut results: Vec<Value> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for alt in selector.split(',') {
        let steps = selector_parse_steps(alt);
        if steps.is_empty() { continue; }
        let found = select_steps(root, &steps, xml);
        for v in found {
            let key = v.to_json().unwrap_or_else(|_| v.display());
            if seen.insert(key) { results.push(v); }
        }
    }
    Ok(Value::list(results))
}

fn dom_escape_text(s: &str, attr: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attr => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

fn dom_serialize_into(node: &Value, xml: bool, out: &mut String) {
    if let Some(s) = node.as_str_ref() {
        out.push_str(&dom_escape_text(s, false));
        return;
    }
    let m = match node.as_map_ref() { Some(m) => m, None => { out.push_str(&dom_escape_text(&node.display(), false)); return; } };
    let tag = match m.get("tag").and_then(|v| v.as_str_ref()) { Some(t) => t, None => return };
    let children = m.get("children").and_then(|v| v.as_list_ref());
    if tag == "#document" {
        if let Some(ch) = children { for c in ch.iter() { dom_serialize_into(c, xml, out); } }
        return;
    }
    out.push('<');
    out.push_str(tag);
    if let Some(attrs) = m.get("attrs").and_then(|v| v.as_map_ref()) {
        for (k, v) in attrs.iter() {
            out.push(' ');
            out.push_str(k.as_str());
            out.push_str("=\"");
            let val = if let Some(s) = v.as_str_ref() { s.to_string() } else { v.display() };
            out.push_str(&dom_escape_text(&val, true));
            out.push('"');
        }
    }
    let void_html = !xml && matches!(tag, "area" | "base" | "br" | "col" | "embed" | "hr" | "img" | "input" | "link" | "meta" | "param" | "source" | "track" | "wbr");
    if void_html { out.push('>'); return; }
    let has_children = children.map(|c| !c.is_empty()).unwrap_or(false);
    if xml && !has_children { out.push_str("/>"); return; }
    out.push('>');
    if let Some(ch) = children { for c in ch.iter() { dom_serialize_into(c, xml, out); } }
    out.push_str("</");
    out.push_str(tag);
    out.push('>');
}

fn b_dom_serialize(args: &[Value], node: &str, xml: bool) -> Result<Value, AilError> {
    let name = if xml { "xml_serialize" } else { "html_serialize" };
    need(name, args, 1, 1, node)?;
    let mut out = String::new();
    dom_serialize_into(&args[0], xml, &mut out);
    Ok(Value::str(out))
}
fn b_html_serialize(args: &[Value], node: &str) -> Result<Value, AilError> { b_dom_serialize(args, node, false) }
fn b_xml_serialize(args: &[Value], node: &str) -> Result<Value, AilError> { b_dom_serialize(args, node, true) }

fn b_html_select(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("html_select", args, 2, 2, node)?;
    let sel = sarg("html_select", args, 1, node)?;
    selector_select(&args[0], sel, false, node)
}

// ---------------- HTTP server ----------------
// Thread-per-connection HTTP/1.1 server: keep-alive, chunked request bodies,
// concurrent connections; handler calls are serialized only by the language
// runtime's own purity rules (the handler is a pure plan function).

fn http_reason(status: u16) -> &'static str {
    match status {
        200 => "OK", 201 => "Created", 202 => "Accepted", 204 => "No Content",
        301 => "Moved Permanently", 302 => "Found", 304 => "Not Modified",
        400 => "Bad Request", 401 => "Unauthorized", 403 => "Forbidden", 404 => "Not Found",
        405 => "Method Not Allowed", 409 => "Conflict", 413 => "Payload Too Large",
        422 => "Unprocessable Entity", 429 => "Too Many Requests",
        500 => "Internal Server Error", 501 => "Not Implemented", 503 => "Service Unavailable",
        _ => "OK",
    }
}

fn http_find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() { return None; }
    hay.windows(needle.len()).position(|w| w == needle)
}

enum ServerStream {
    Plain(std::net::TcpStream),
    Tls(TlsStream),
}

impl std::io::Read for ServerStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self { ServerStream::Plain(s) => s.read(buf), ServerStream::Tls(s) => s.read(buf) }
    }
}
impl std::io::Write for ServerStream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self { ServerStream::Plain(s) => s.write(buf), ServerStream::Tls(s) => s.write(buf) }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self { ServerStream::Plain(s) => s.flush(), ServerStream::Tls(s) => s.flush() }
    }
}

struct HttpConn {
    stream: ServerStream,
    buf: Vec<u8>,
}

fn http_server_read<R: std::io::Read + ?Sized>(stream: &mut R, buf: &mut Vec<u8>, what: &str, cap: usize, start: std::time::Instant, timeout_ms: i64) -> Result<usize, String> {
    use std::io::Read;
    let mut tmp = [0u8; 8192];
    loop {
        match stream.read(&mut tmp) {
            Ok(n) => {
                if buf.len() + n > cap { return Err(format!("{what}: data exceeds limit ({cap} bytes)")); }
                buf.extend_from_slice(&tmp[..n]);
                return Ok(n);
            }
            Ok(_) => unreachable!(),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::TimedOut => {
                if start.elapsed().as_millis() >= timeout_ms.max(1) as u128 {
                    return Err(format!("{what}: timed out"));
                }
                continue;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(format!("{what}: {e}")),
        }
    }
}

fn http_decode_chunked_server(conn: &mut HttpConn, work: &mut Vec<u8>, out: &mut Vec<u8>, cap: usize, start: std::time::Instant, timeout_ms: i64) -> Result<(), String> {
    let mut cur = 0usize;
    loop {
        let line = loop {
            if let Some(rel) = http_find_bytes(&work[cur..], b"\r\n") {
                let l = String::from_utf8_lossy(&work[cur..cur + rel]).to_string();
                cur += rel + 2;
                break l;
            }
            let n = http_server_read(&mut conn.stream, work, "chunked body", cap, start, timeout_ms)?;
            if n == 0 { return Err("unexpected EOF in chunked body".into()); }
        };
        let size_s = line.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_s, 16).map_err(|_| format!("bad chunk size: {size_s}"))?;
        if size == 0 {
            loop {
                if let Some(rel) = http_find_bytes(&work[cur..], b"\r\n") {
                    cur += rel + 2;
                    if rel == 0 { break; }
                    continue;
                }
                let n = http_server_read(&mut conn.stream, work, "chunked trailers", cap, start, timeout_ms)?;
                if n == 0 { return Err("unexpected EOF in chunked trailers".into()); }
            }
            break;
        }
        if out.len() + size > cap { return Err(format!("request body exceeds limit ({cap} bytes)")); }
        while work.len() < cur + size + 2 {
            let n = http_server_read(&mut conn.stream, work, "chunked body", cap, start, timeout_ms)?;
            if n == 0 { return Err("unexpected EOF in chunk data".into()); }
        }
        out.extend_from_slice(&work[cur..cur + size]);
        if &work[cur + size..cur + size + 2] != b"\r\n" { return Err("malformed chunk terminator".into()); }
        cur += size + 2;
    }
    work.drain(..cur);
    Ok(())
}

fn http_read_request(conn: &mut HttpConn, counter: &std::sync::atomic::AtomicI64, max_requests: i64, timeout_ms: i64, tls_on: bool) -> Result<Option<(Value, bool)>, String> {
    use std::sync::atomic::Ordering;
    let start = std::time::Instant::now();
    let header_end;
    loop {
        if let Some(pos) = http_find_bytes(&conn.buf, b"\r\n\r\n") {
            if pos > 65536 { return Err("request headers too large".into()); }
            header_end = pos;
            break;
        }
        if conn.buf.len() > 65536 { return Err("request headers too large".into()); }
        match http_server_read(&mut conn.stream, &mut conn.buf, "request headers", 32 * 1024 * 1024, start, timeout_ms) {
            Ok(0) => {
                if conn.buf.is_empty() { return Ok(None); }
                return Err("unexpected EOF while reading headers".into());
            }
            Ok(_) => {}
            Err(e) => {
                if conn.buf.is_empty() && (e.contains("timed out") || (max_requests > 0 && counter.load(Ordering::SeqCst) >= max_requests)) {
                    return Ok(None);
                }
                return Err(e);
            }
        }
        if conn.buf.is_empty() && max_requests > 0 && counter.load(Ordering::SeqCst) >= max_requests {
            return Ok(None);
        }
    }
    let head = String::from_utf8_lossy(&conn.buf[..header_end]).to_string();
    let mut lines = head.split("\r\n");
    let reqline = lines.next().unwrap_or("");
    let mut parts = reqline.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let raw_path = parts.next().unwrap_or("/").to_string();
    let version = parts.next().unwrap_or("HTTP/1.0").to_string();
    if method.is_empty() { return Err("missing request method".into()); }
    let mut headers = BTreeMap::new();
    for line in lines {
        if line.is_empty() { continue; }
        if let Some(i) = line.find(':') {
            let k = line[..i].trim().to_ascii_lowercase();
            let v = line[i + 1..].trim().to_string();
            headers.entry(k).and_modify(|old: &mut Value| {
                let combined = format!("{}, {}", old.as_str_ref().map(|s| s.to_string()).unwrap_or_default(), v);
                *old = Value::str(combined);
            }).or_insert_with(|| Value::str(v));
        }
    }
    let conn_hdr = headers.get("connection").and_then(|v| v.as_str_ref()).unwrap_or("").to_ascii_lowercase();
    let keep_alive = if version.eq_ignore_ascii_case("HTTP/1.0") { conn_hdr.contains("keep-alive") } else { !conn_hdr.contains("close") };
    let chunked = headers.get("transfer-encoding").and_then(|v| v.as_str_ref()).map(|s| s.to_ascii_lowercase().contains("chunked")).unwrap_or(false);
    let clen = headers.get("content-length").and_then(|v| v.as_str_ref()).and_then(|s| s.trim().parse::<usize>().ok()).unwrap_or(0);
    if clen > 16 * 1024 * 1024 { return Err("request body too large (max 16 MB)".into()); }
    let after = conn.buf[header_end + 4..].to_vec();
    let body: Vec<u8>;
    if chunked {
        let mut work = after;
        let mut out = Vec::new();
        http_decode_chunked_server(conn, &mut work, &mut out, 16 * 1024 * 1024, start, timeout_ms)?;
        conn.buf = work;
        body = out;
    } else {
        let mut after = after;
        while after.len() < clen {
            let n = http_server_read(&mut conn.stream, &mut after, "request body", 32 * 1024 * 1024, start, timeout_ms)?;
            if n == 0 { return Err("unexpected EOF while reading request body".into()); }
        }
        body = after[..clen].to_vec();
        conn.buf = after[clen..].to_vec();
    }
    let (path, query): (String, String) = match raw_path.find('?') {
        Some(i) => (raw_path[..i].to_string(), raw_path[i + 1..].to_string()),
        None => (raw_path.clone(), String::new()),
    };
    let mut req = BTreeMap::new();
    req.insert("method".to_string(), Value::str(method));
    req.insert("path".to_string(), Value::str(path));
    req.insert("raw_path".to_string(), Value::str(raw_path));
    req.insert("query".to_string(), Value::str(query));
    req.insert("version".to_string(), Value::str(version));
    req.insert("tls".to_string(), Value::Bool(tls_on));
    req.insert("headers".to_string(), Value::map(headers));
    req.insert("body".to_string(), Value::str(String::from_utf8_lossy(&body).into_owned()));
    req.insert("body_bytes".to_string(), Value::bytes(body.clone()));
    Ok(Some((Value::map(req), keep_alive)))
}

fn http_build_response(res: &Value) -> (u16, Vec<(String, String)>, Vec<u8>) {
    let mut status: u16 = 200;
    let mut headers: Vec<(String, String)> = Vec::new();
    let mut has_ct = false;
    let mut body_bytes: Vec<u8>;
    if let Some(m) = res.as_map_ref() {
        if let Some(s) = m.get("status").and_then(|v| v.as_int().or_else(|| v.as_num().map(|n| n as i64))) {
            if s >= 100 && s <= 999 { status = s as u16; }
        }
        if let Some(hs) = m.get("headers").and_then(|v| v.as_map_ref()) {
            for (k, v) in hs.iter() {
                let lk = k.to_ascii_lowercase();
                if lk == "content-length" || lk == "connection" || lk == "transfer-encoding" { continue; }
                if lk == "content-type" { has_ct = true; }
                headers.push((k.to_string(), csv_cell_text(v)));
            }
        }
        let nilv = Value::Nil;
        let body_file_mode = m.get("body_file").map(|v| !v.is_nil()).unwrap_or(false);
        let bv = if body_file_mode { &nilv } else { m.get("body").unwrap_or(&nilv) };
        if bv.is_nil() {
            body_bytes = Vec::new();
        } else if bv.as_str_ref().is_some() {
            body_bytes = bv.as_str_ref().unwrap().as_bytes().to_vec();
        } else if bv.as_bytes_ref().is_some() {
            body_bytes = bv.as_bytes_ref().unwrap().to_vec();
            if !has_ct {
                headers.push(("Content-Type".into(), "application/octet-stream".into()));
                has_ct = true;
            }
        } else {
            body_bytes = bv.to_json().unwrap_or_else(|_| crate::value::json_quote(&bv.display())).into_bytes();
            if !has_ct {
                headers.push(("Content-Type".into(), "application/json; charset=utf-8".into()));
                has_ct = true;
            }
        }
    } else if let Some(s) = res.as_str_ref() {
        body_bytes = s.as_bytes().to_vec();
    } else if res.is_nil() {
        status = 404;
        body_bytes = b"not found".to_vec();
    } else {
        body_bytes = res.to_json().unwrap_or_else(|_| crate::value::json_quote(&res.display())).into_bytes();
        headers.push(("Content-Type".into(), "application/json; charset=utf-8".into()));
        has_ct = true;
    }
    if !has_ct && !body_bytes.is_empty() {
        headers.push(("Content-Type".into(), "text/plain; charset=utf-8".into()));
    }
    (status, headers, body_bytes)
}

fn http_write_file_response<W: std::io::Write + ?Sized>(stream: &mut W, status: u16, headers: &[(String, String)], path: &str, keep_alive: bool) -> std::io::Result<u64> {
    use std::io::{Read, Write};
    let mut f = std::fs::File::open(path)?;
    let len = f.metadata()?.len();
    let mut head = format!("HTTP/1.1 {status} {}\r\n", http_reason(status));
    let mut has_ct = false;
    for (k, v) in headers {
        let lk = k.to_ascii_lowercase();
        if lk == "connection" || lk == "content-length" || lk == "transfer-encoding" { continue; }
        if lk == "content-type" { has_ct = true; }
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    if !has_ct { head.push_str("Content-Type: application/octet-stream\r\n"); }
    head.push_str(&format!("Content-Length: {len}\r\nConnection: {}\r\n\r\n", if keep_alive { "keep-alive" } else { "close" }));
    stream.write_all(head.as_bytes())?;
    let mut buf = [0u8; 16384];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 { break; }
        stream.write_all(&buf[..n])?;
    }
    stream.flush()?;
    Ok(len)
}

fn http_write_response<W: std::io::Write + ?Sized>(stream: &mut W, status: u16, headers: &[(String, String)], body: &[u8], keep_alive: bool) -> std::io::Result<()> {
    use std::io::Write;
    let mut head = format!("HTTP/1.1 {status} {}\r\n", http_reason(status));
    for (k, v) in headers {
        let lk = k.to_ascii_lowercase();
        if lk == "connection" || lk == "content-length" { continue; }
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str(&format!("Content-Length: {}\r\nConnection: {}\r\n\r\n", body.len(), if keep_alive { "keep-alive" } else { "close" }));
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

fn http_serve_conn(mut raw_stream: std::net::TcpStream, handler: Value, node: String, holes: Arc<HashMap<String, Value>>, timeout_ms: i64, counter: Arc<std::sync::atomic::AtomicI64>, max_requests: i64, tls_ctx: Option<Arc<TlsServerCtx>>) {
    use std::sync::atomic::Ordering;
    let tmo = timeout_ms.max(1);
    let tls_on = tls_ctx.is_some();
    let mut conn = if let Some(ctx) = tls_ctx {
        let _ = raw_stream.set_read_timeout(Some(std::time::Duration::from_millis(tmo as u64)));
        let _ = raw_stream.set_write_timeout(Some(std::time::Duration::from_millis(tmo as u64)));
        match tls_accept(&ctx, raw_stream, tmo) {
            Ok(mut t) => {
                t.set_poll_timeout(std::time::Duration::from_millis(tmo.min(200) as u64));
                HttpConn { stream: ServerStream::Tls(t), buf: Vec::new() }
            }
            Err(_) => return,
        }
    } else {
        let _ = raw_stream.set_read_timeout(Some(std::time::Duration::from_millis(tmo.min(200) as u64)));
        let _ = raw_stream.set_write_timeout(Some(std::time::Duration::from_millis(tmo as u64)));
        HttpConn { stream: ServerStream::Plain(raw_stream), buf: Vec::new() }
    };
    loop {
        if max_requests > 0 && counter.load(Ordering::SeqCst) >= max_requests { break; }
        match http_read_request(&mut conn, &counter, max_requests, timeout_ms, tls_on) {
            Ok(None) => break,
            Err(msg) => {
                if msg.contains("timed out") { break; }
                let body = format!("{{\"error\":{}}}", crate::value::json_quote(&msg));
                let headers = vec![("Content-Type".to_string(), "application/json; charset=utf-8".to_string())];
                let slot = counter.fetch_add(1, Ordering::SeqCst) + 1;
                if max_requests > 0 && slot > max_requests { break; }
                let _ = http_write_response(&mut conn.stream, 400, &headers, body.as_bytes(), false);
                break;
            }
            Ok(Some((req, req_keep))) => {
                let slot = counter.fetch_add(1, Ordering::SeqCst) + 1;
                if max_requests > 0 && slot > max_requests {
                    let _ = http_write_response(&mut conn.stream, 503, &[("Content-Type".to_string(), "text/plain".to_string())], b"too many requests", false);
                    break;
                }
                let result = crate::eval::rt::apply_holes(&handler, &[req], &node, holes.as_ref());
                let (status, headers, body, body_file) = match result {
                    Ok(v) => {
                        let bf = v.as_map_ref().and_then(|m| m.get("body_file")).and_then(|x| x.as_str_ref()).map(|s| s.to_string());
                        let (st, hs, b) = http_build_response(&v);
                        (st, hs, b, bf)
                    }
                    Err(e) => {
                        let body = e.to_json().into_bytes();
                        (500u16, vec![("Content-Type".to_string(), "application/json; charset=utf-8".to_string())], body, None)
                    }
                };
                let stop_after = max_requests > 0 && counter.load(Ordering::SeqCst) >= max_requests;
                let keep = req_keep && !stop_after;
                let wrote = if let Some(fp) = body_file {
                    match http_write_file_response(&mut conn.stream, status, &headers, &fp, keep) {
                        Ok(_) => true,
                        Err(e) => {
                            let body = format!("{{\"code\":\"E_IO\",\"msg\":{}}}", crate::value::json_quote(&format!("body_file {fp}: {e}")));
                            let hs = vec![("Content-Type".to_string(), "application/json; charset=utf-8".to_string())];
                            http_write_response(&mut conn.stream, 500, &hs, body.as_bytes(), false).is_ok() && false
                        }
                    }
                } else {
                    http_write_response(&mut conn.stream, status, &headers, &body, keep).is_ok()
                };
                if !wrote || !keep { break; }
            }
        }
    }
}

fn b_http_serve(args: &[Value], node: &str, holes: &HashMap<String, Value>) -> Result<Value, AilError> {
    use std::sync::atomic::{AtomicI64, Ordering};
    need("http_serve", args, 2, 3, node)?;
    let port = iarg("http_serve", args, 0, node)?;
    if !(0..=65535).contains(&port) {
        return Err(err("E_HTTP", format!("http_serve: port out of range: {port}"), node));
    }
    let handler = args[1].clone();
    let host = opt_str(args, 2, "host", "127.0.0.1");
    let max_requests = opt_int(args, 2, "max_requests", 0);
    let timeout_ms = opt_int(args, 2, "timeout_ms", 15_000).max(1);
    if max_requests < 0 { return Err(err("E_HTTP", "http_serve: max_requests must be >= 0", node)); }
    let opts_map = args.get(2).and_then(|v| v.as_map_ref());
    let tls_cert = opts_map.and_then(|m| m.get("tls_cert")).and_then(|v| v.as_str_ref()).map(|s| s.to_string());
    let tls_key = opts_map.and_then(|m| m.get("tls_key")).and_then(|v| v.as_str_ref()).map(|s| s.to_string());
    let tls_client_ca = opts_map.and_then(|m| m.get("tls_client_ca")).and_then(|v| v.as_str_ref()).map(|s| s.to_string());
    if tls_cert.is_some() != tls_key.is_some() {
        return Err(err("E_TLS", "http_serve: tls_cert and tls_key must be provided together", node));
    }
    if tls_client_ca.is_some() && tls_cert.is_none() {
        return Err(err("E_TLS", "http_serve: tls_client_ca requires tls_cert/tls_key", node));
    }
    let tls_ctx: Option<Arc<TlsServerCtx>> = if let Some(cert_path) = &tls_cert {
        Some(Arc::new(tls_server_ctx_create(cert_path, tls_key.as_deref().unwrap_or(""), tls_client_ca.as_deref()).map_err(|e| err("E_TLS", e, node))?))
    } else { None };
    let tls_enabled = tls_ctx.is_some();
    let listener = std::net::TcpListener::bind((host.as_str(), port as u16))
        .map_err(|e| err("E_HTTP", format!("http_serve: bind {host}:{port}: {e}"), node))?;
    let actual_port = listener.local_addr().map(|a| a.port()).unwrap_or(port as u16);
    listener.set_nonblocking(max_requests > 0).map_err(|e| err("E_HTTP", format!("http_serve: set_nonblocking: {e}"), node))?;
    let counter = Arc::new(AtomicI64::new(0));
    let holes_shared = Arc::new(holes.clone());
    let mut handles: Vec<std::thread::JoinHandle<()>> = Vec::new();
    loop {
        if max_requests > 0 && counter.load(Ordering::SeqCst) >= max_requests { break; }
        match listener.accept() {
            Ok((stream, _peer)) => {
                if max_requests > 0 && counter.load(Ordering::SeqCst) >= max_requests { drop(stream); break; }
                let h = handler.clone();
                let n = node.to_string();
                let hs = holes_shared.clone();
                let ct = counter.clone();
                let tc = tls_ctx.clone();
                match std::thread::Builder::new().name("ail2-http".to_string()).spawn(move || {
                    http_serve_conn(stream, h, n, hs, timeout_ms, ct, max_requests, tc);
                }) {
                    Ok(jh) => handles.push(jh),
                    Err(e) => {
                        for jh in handles { let _ = jh.join(); }
                        return Err(err("E_HTTP", format!("http_serve: spawn worker: {e}"), node));
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => {
                for jh in handles { let _ = jh.join(); }
                return Err(err("E_HTTP", format!("http_serve: accept: {e}"), node));
            }
        }
    }
    for jh in handles { let _ = jh.join(); }
    let served = counter.load(Ordering::SeqCst);
    Ok(map_of(vec![
        ("port", Value::Int(actual_port as i64)),
        ("served", Value::Int(served)),
        ("host", Value::str(host.as_str())),
        ("tls", Value::Bool(tls_enabled)),
    ]))
}

#[cfg(test)]
mod pure_deflate_tests {
    use super::*;

    fn unhex(s: &str) -> Vec<u8> {
        let b = s.as_bytes();
        let mut out = Vec::with_capacity(b.len() / 2);
        let mut i = 0;
        while i + 1 < b.len() {
            let hv = |c: u8| -> u8 { if c.is_ascii_digit() { c - b'0' } else { c.to_ascii_lowercase() - b'a' + 10 } };
            out.push((hv(b[i]) << 4) | hv(b[i + 1]));
            i += 2;
        }
        out
    }
    fn check_inflate(name: &str, compressed_hex: &str, plain_hex: &str) {
        let comp = unhex(compressed_hex);
        let plain = unhex(plain_hex);
        let (out, consumed) = inflate_raw(&comp, 64 * 1024 * 1024).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(out, plain, "{name}: inflate content");
        assert_eq!(consumed, comp.len(), "{name}: consumed");
    }
    fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{x:02x}")).collect() }

    #[test]
    fn inflate_matches_zlib_fixtures() {
        let fixtures: &[(&str, &str, &str)] = &[
        ("txt_l0", "015802a7fd68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a", "68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a"),
        ("txt_l1", "cb48cdc9c957c8c020cbf38b7252b830c52122a3b2c821331a1a98a10100", "68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a"),
        ("txt_l6", "cb48cdc9c957c8c020cbf38b7252b830c54765476589910500", "68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a"),
        ("txt_l9", "cb48cdc9c957c8c020cbf38b7252b83246654765c9920500", "68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a"),
        ("allbytes_l0", "010008fff7000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff", "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff"),
        ("allbytes_l1", "6360646266616563e7e0e4e2e6e1e5e3171014121611151397909492969195935750545256515553d7d0d4d2d6d1d5d33730343236313533b7b0b4b2b6b1b5b37770747276717573f7f0f4f2f6f1f5f30f080c0a0e090d0b8f888c8a8e898d8b4f484c4a4e494d4bcfc8cccacec9cdcb2f282c2a2e292d2bafa8acaaaea9adab6f686c6a6e696d6befe8eceaeee9edeb9f3071d2e42953a74d9f3173d6ec3973e7cd5fb070d1e2254b972d5fb172d5ea356bd7addfb071d3e62d5bb76ddfb173d7ee3d7bf7ed3f70f0d0e123478f1d3f71f2d4e93367cf9dbf70f1d2e52b57af5dbf71f3d6ed3b77efdd7ff0f0d1e3274f9f3d7ff1f2d5eb376fdfbdfff0f1d3e72f5fbf7dfff1f3d7ef3f7ffffd6718f5ff68fc8fa6ffd1fc3f5afe8d96ff23b0fe0300", "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff"),
        ("allbytes_l6", "6360646266616563e7e0e4e2e6e1e5e3171014121611151397909492969195935750545256515553d7d0d4d2d6d1d5d33730343236313533b7b0b4b2b6b1b5b37770747276717573f7f0f4f2f6f1f5f30f080c0a0e090d0b8f888c8a8e898d8b4f484c4a4e494d4bcfc8cccacec9cdcb2f282c2a2e292d2bafa8acaaaea9adab6f686c6a6e696d6befe8eceaeee9edeb9f3071d2e42953a74d9f3173d6ec3973e7cd5fb070d1e2254b972d5fb172d5ea356bd7addfb071d3e62d5bb76ddfb173d7ee3d7bf7ed3f70f0d0e123478f1d3f71f2d4e93367cf9dbf70f1d2e52b57af5dbf71f3d6ed3b77efdd7ff0f0d1e3274f9f3d7ff1f2d5eb376fdfbdfff0f1d3e72f5fbf7dfff1f3d7ef3f7ffffd6718f5ffa8ff47fd3feaff51ff8ffa7f04fa1f00", "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff"),
        ("allbytes_l9", "6360646266616563e7e0e4e2e6e1e5e3171014121611151397909492969195935750545256515553d7d0d4d2d6d1d5d33730343236313533b7b0b4b2b6b1b5b37770747276717573f7f0f4f2f6f1f5f30f080c0a0e090d0b8f888c8a8e898d8b4f484c4a4e494d4bcfc8cccacec9cdcb2f282c2a2e292d2bafa8acaaaea9adab6f686c6a6e696d6befe8eceaeee9edeb9f3071d2e42953a74d9f3173d6ec3973e7cd5fb070d1e2254b972d5fb172d5ea356bd7addfb071d3e62d5bb76ddfb173d7ee3d7bf7ed3f70f0d0e123478f1d3f71f2d4e93367cf9dbf70f1d2e52b57af5dbf71f3d6ed3b77efdd7ff0f0d1e3274f9f3d7ff1f2d5eb376fdfbdfff0f1d3e72f5fbf7dfff1f3d7ef3f7ffffd6718f5ffa8ff47fd3feaff51ff8ffa7f04fa1f00", "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff"),
        ("rand_l0", "01b80b47f4390c8c7d7247342cd8100f2f6f770d65d670e58e0351d8ae8e4f6eac342fc231b7b08716eb3fc12896b96223177494287733c28ee8ba53bdb56b8824577d53ecc28a70a61c7510a1cd89216ca16cffcaea4987477e86dbccb97046fc2e18384e51d820c5c3ef80053a88ae3996de50e801865b3698654ebf5200a5fa0939b99d7a1d7b282bf8234041f35487d86c669fccbfe0e73d7e7320ad0a757003241e752210a924798ef86d43f27cf2d0613031dcb5d8d2ef1b321fcead377f6261e547d85d8eec7f26e23219072f7955d0f8f66dcd1e54c201c787e892d8f94f61976f1d1fa01d19f4501d295f232278ce3d7e1429d6a18568a07a87ca4399eaa12504ea33256d8743b2237dbd9150e09a04993544873b364f8b906baf6887fa801a2fd88d1601aa428652e2da0439264c12bd4bdc41159dba14b76b7f34b5d04f79535ad30c5baad27f885137c313f07166ebb39c74720c62cca88e238eb3cca90e3b855b871337deb0a0df3bc5618216df0064badc23a9a03f999ed1a7ce974162d7c2599acf009b926bdca4eee2e26df2562b91ab2f789e73654b0c177df325e9d463c4fdcc7c4b0236d9705aed197f3ee944eda2e2dae451f3e6847e8df87a8ce12792788baba329464d76c44e6d20d4d0a9eed41f69d7c70ac2f403b498c7d670f9708bdff80ec7accf54ef410dc90d2adb45ec5d1985c2a76ce8a7acc28ed78129f0091ab37223140f7e660a4e7a40f23a6fee83bc553a539f370d9fc0cb65267c349a3d15b1dbbd23ae06d7fa36ddb9eb4ede5a8af7eedf89a57d2c8ee67cedc2ac0efda65df96cb584ae8f8d05612b7bd0fa7bf3fbe5082f9671cf7c9cbcf2b0d9a9b4e88a9c80763d62a13d5e626ef78d9033639774b85b9a07408c171b9540fb340691f0f5e1ae5e1a81f43a21cdfb251b4d4c9b2b7f3cd573c2e6e298db9c1e326a6c8729507a58265001d1e6f09510769390e824778765d93a734c8848241e549d93e03fef9bce8bfce02914dda5800d2e750a891459f0e28e5cdffb2ef0b2d1aaa43552a8d2fd93cd12e82da181a53bce00ecd31b60b9ffe21a68884393e0f83e0e7a519f07d02f733aec3c4eff958bd4f7f17ce94ac46145238dd4ae88019098fa4ce4f7b0aac1e9a4607ac477d216a2f2c3c54dfd1240a933e133e90749d14f26f087adcb29a8c2a2f912237893742ede3233e355990e17a61c96b7bfdc4a7dd25c575928c37bfe4976ec82eb8204ee935025e2b099d980e99a65c4f73679c3b797970bca8c0419fe9275b47061804631149ee111ba432e97a7d4596643bb8b5483f697ad3aef264873cbbb2eca07873fe8bc86c3be3777f10ca77120ed9ad13b4717139bfc3b317845c6e8bdd64fd432fad08f10bd6fe3e378b932bcb71fcb8d613ee82e6c0a19aa7c4069236a6e77a84b018d4a428059380d4307b779a50859871a40d73a20f3e5b937e771169aea0f1ff5cdda37fbe32529a44b21408ca6c396e8dc323a6edce774d3ade8ccd430a0daa082bf4ef2222e2b2fdd31be421ea83ed2b5d81a939fb4356c4ff67237b3bc3a8e73db0d880e5c8b9eadb3035c49cd23480f2e6ec0d6e8ae50bd9fa62b1a4f5019298be2d9f8e2d48b6e3ab0dc3891f99d1770ca1c03689a6c468294a73d03fedc5942c275b524cb15df09eb27a0dbcfd5943acf0aa657ebb92ddf367cdfcd28ca9ead71aa56273a63b2b34b78344a8365584e265afcede5a5a14de122f0e29b8c1cb4259eece7131dbc92272ec4ec15e660a4f34d1fe634af2b58147ee0e051babe90c6d1ad1aab21a830c591814caa2948b39ec8422b9ec0a8412fd8b909b99e5c6daef86273464f27973313ac43c04e535c54e016d2ba79e391e5777a9ef063bce1ec90c3d6526646801af6be343f912a528be64bdf2e71e6b20dd41bcabf78c529bf720ea332ab4a461392f147f0e5022809836e4cd83893799a3e187ad6ea2038ff087b4995db00b47bd55f2bb8220ac7f016c6bf8108b622b07b35aa4416b4ad59edf55d4520ea129667166615a19ecbf281126192b618a98b3fbcdfcce1c5ad5ffefebc882ad928dc5c96a43428a7979ce4da55e3b3e415b4de8c1d26cfba510f49e011402278bbb9c4104ee6bdbee32746bbcba08e7f3a0d5fffc63c8685e46d92fb663e4525e758e32ca3b12194995059b9723e664779fc0db8bcef422c219ecbf5d2d12540a225e6eeb0415d42dd1c3f4e9b5452a573b1912880648c409b2f564e57ac150e2917876bd50ffe949af77dcf98e8251e50e1d4f7ed68ae49a0a3b0cc42bd36a37bee3e88e67e48311994c4d67f51a7a06151ffefff9dfe0b2ec9ea7b6eb4181990fdf0920437dc4487bbcebb17cd1a63b99325c5e68f3c4131c9bfadbb4965cd14171346aaf2e94c47a7a353c999acfa99f308bca938d59d0df287741af557c24b7c10386109e1a0d64dd368d2f11f466aa6f4c0a058ebafb587f7627e8e987398936afaa2f5b28c933ec2cab04a94159328b1e283f56d678a8b46377a7c1973771a33d3a9f133460250d0f3f46693a4921e2d761359d55a12cbfd5f9413049836ab91e8fc44ef8b6239a953ea835f07ac976259cfdaa72ccd305e47f4a57f0385c478e488a89a0585b8781f3cee9d51cf9f3c97bc717044f44ee8bfd4f16f7e29e4b927391f674c54a7e23b69fa2ee41ce843d4e91dec9d0bca82016f2517d8b0201e23f11092d15c45d7bfc3e5c1c02944b23c5bc94172010b98edd9c2757eebb14f8d603910d6087b69223311e4187d16cde0776f1c479477a3a4799a4971d3998c1f59dafd18b0c3a3d5d14c99c05ef27b739949ed1dd3d544c67c8268a928e6bd2f611a89c11425606ff56aaa9b076c613cf57c68cb7aa490c2eeb79d85b8feee32f0a368bda0d317714a0885d5974e64a875c27dffac83fafbeb56b45647fa5e1e11261803d34676224d046fe9bf1ef7f90803d206088c9208dc5b36314c7b6281b588cb28bfcfeb7c739929102fcfc2c1f31c04572affdea93015756cf38a17268f105ba1086a49cb2799537bc7a9c44728b11b32df7626aecba70f8be6fb74b6c0dd5fc22b977e252a894ec24ec7a2b8362e029de3b88a34432c5fdce5d0340d2db52fa6c50695d3c62b7c56c25647899a89fc4a2055de8dd799f727b8807efd64ea36459b03caaac2a8e1abdc4599a466f5a05acba395fb7ca6c08fc9ba3a665c0dec6be09523d1ff479b7b814ed8c125e5f5cdd612b82b377fb55516cca9dc360532847171e4bfc8ed4db00cf73597d42b3b48b29fafe969f7b2f331e0e7a32299163a0baf37547c5951a9daec76cf5e5fddca0e65e6dbc7026d698e20345fbba664ea3a86faa0c6c83ab2b4ea58982b44a03c7a9c3b5dbf48c6d646c4d85ff95855fa93475fa1e61bb704f84563c4fdd1fbd4e3fa552a0f7095108c739356eafd393a89bb15e16fd9347e9810e686b22ce03c796bb3db544769691eb38f56a59594883045d21e8d40437f4aa47ec9fa4889d4c0e7262fce8ebce8f9a7012feab720cb6fdb6cfd89a591ac42f8af181732eb083f50e1e900db67439a518c2fb8802abe541aca9c77db2e30006df4274373e30404af3dd843f42475c42d3434a0bc9946c34449230454e1b36d4dd2e26f2c33473fc4b3dba1477e8d2b7f910d9a6960c8971b7afdc5397bff2406b8a243c6d7bb58f125082207866e141ecb92d4d8cd2a4e8e2a9e28684fa7c8219edf7a1d7d2cde3be81c9e593d06460553feb18455be40893c0fabdb8b208627fee9b81cff55bc5082343b740116067d17f1bac44c5b12d672a47fd5a38a27be3d1a5b7217cd23ee909fa72ce904bc66959b7cedbcfc647d4d03d10c77b104ab00c09d356979d6fb1e488f2f1676d3beea2b3044c9261fde42799585a1c9a7a2e78b77266745374f3654e6eea0d03db76ae79ded873d2e509b146ea74b2e7fb6ca199985590fcfe77f30ec34473e061f714265cdbe2b84260b2165e3412fa93e15ec1956ddcafe0fc3da58b56d5f8c8fe44c117d97ffd2f51f2c8fc446d6667f09c3b7f5f8b0a4c68a5c0da3700f8f1df1b77751337e7b881c70c6b5585a79a2b70eb44860fc9e59fb132e1c77700af400a96742ae5aa51e0b4b4838ba25bfca33ac9aa54550dff9a259b67259c19d96415a00c8105da27135fe48a92779b1a3552dabe405876b7f22b383370018c5e0d655d3fcc1b3c033f57353e72511960aa3853525af57", "390c8c7d7247342cd8100f2f6f770d65d670e58e0351d8ae8e4f6eac342fc231b7b08716eb3fc12896b96223177494287733c28ee8ba53bdb56b8824577d53ecc28a70a61c7510a1cd89216ca16cffcaea4987477e86dbccb97046fc2e18384e51d820c5c3ef80053a88ae3996de50e801865b3698654ebf5200a5fa0939b99d7a1d7b282bf8234041f35487d86c669fccbfe0e73d7e7320ad0a757003241e752210a924798ef86d43f27cf2d0613031dcb5d8d2ef1b321fcead377f6261e547d85d8eec7f26e23219072f7955d0f8f66dcd1e54c201c787e892d8f94f61976f1d1fa01d19f4501d295f232278ce3d7e1429d6a18568a07a87ca4399eaa12504ea33256d8743b2237dbd9150e09a04993544873b364f8b906baf6887fa801a2fd88d1601aa428652e2da0439264c12bd4bdc41159dba14b76b7f34b5d04f79535ad30c5baad27f885137c313f07166ebb39c74720c62cca88e238eb3cca90e3b855b871337deb0a0df3bc5618216df0064badc23a9a03f999ed1a7ce974162d7c2599acf009b926bdca4eee2e26df2562b91ab2f789e73654b0c177df325e9d463c4fdcc7c4b0236d9705aed197f3ee944eda2e2dae451f3e6847e8df87a8ce12792788baba329464d76c44e6d20d4d0a9eed41f69d7c70ac2f403b498c7d670f9708bdff80ec7accf54ef410dc90d2adb45ec5d1985c2a76ce8a7acc28ed78129f0091ab37223140f7e660a4e7a40f23a6fee83bc553a539f370d9fc0cb65267c349a3d15b1dbbd23ae06d7fa36ddb9eb4ede5a8af7eedf89a57d2c8ee67cedc2ac0efda65df96cb584ae8f8d05612b7bd0fa7bf3fbe5082f9671cf7c9cbcf2b0d9a9b4e88a9c80763d62a13d5e626ef78d9033639774b85b9a07408c171b9540fb340691f0f5e1ae5e1a81f43a21cdfb251b4d4c9b2b7f3cd573c2e6e298db9c1e326a6c8729507a58265001d1e6f09510769390e824778765d93a734c8848241e549d93e03fef9bce8bfce02914dda5800d2e750a891459f0e28e5cdffb2ef0b2d1aaa43552a8d2fd93cd12e82da181a53bce00ecd31b60b9ffe21a68884393e0f83e0e7a519f07d02f733aec3c4eff958bd4f7f17ce94ac46145238dd4ae88019098fa4ce4f7b0aac1e9a4607ac477d216a2f2c3c54dfd1240a933e133e90749d14f26f087adcb29a8c2a2f912237893742ede3233e355990e17a61c96b7bfdc4a7dd25c575928c37bfe4976ec82eb8204ee935025e2b099d980e99a65c4f73679c3b797970bca8c0419fe9275b47061804631149ee111ba432e97a7d4596643bb8b5483f697ad3aef264873cbbb2eca07873fe8bc86c3be3777f10ca77120ed9ad13b4717139bfc3b317845c6e8bdd64fd432fad08f10bd6fe3e378b932bcb71fcb8d613ee82e6c0a19aa7c4069236a6e77a84b018d4a428059380d4307b779a50859871a40d73a20f3e5b937e771169aea0f1ff5cdda37fbe32529a44b21408ca6c396e8dc323a6edce774d3ade8ccd430a0daa082bf4ef2222e2b2fdd31be421ea83ed2b5d81a939fb4356c4ff67237b3bc3a8e73db0d880e5c8b9eadb3035c49cd23480f2e6ec0d6e8ae50bd9fa62b1a4f5019298be2d9f8e2d48b6e3ab0dc3891f99d1770ca1c03689a6c468294a73d03fedc5942c275b524cb15df09eb27a0dbcfd5943acf0aa657ebb92ddf367cdfcd28ca9ead71aa56273a63b2b34b78344a8365584e265afcede5a5a14de122f0e29b8c1cb4259eece7131dbc92272ec4ec15e660a4f34d1fe634af2b58147ee0e051babe90c6d1ad1aab21a830c591814caa2948b39ec8422b9ec0a8412fd8b909b99e5c6daef86273464f27973313ac43c04e535c54e016d2ba79e391e5777a9ef063bce1ec90c3d6526646801af6be343f912a528be64bdf2e71e6b20dd41bcabf78c529bf720ea332ab4a461392f147f0e5022809836e4cd83893799a3e187ad6ea2038ff087b4995db00b47bd55f2bb8220ac7f016c6bf8108b622b07b35aa4416b4ad59edf55d4520ea129667166615a19ecbf281126192b618a98b3fbcdfcce1c5ad5ffefebc882ad928dc5c96a43428a7979ce4da55e3b3e415b4de8c1d26cfba510f49e011402278bbb9c4104ee6bdbee32746bbcba08e7f3a0d5fffc63c8685e46d92fb663e4525e758e32ca3b12194995059b9723e664779fc0db8bcef422c219ecbf5d2d12540a225e6eeb0415d42dd1c3f4e9b5452a573b1912880648c409b2f564e57ac150e2917876bd50ffe949af77dcf98e8251e50e1d4f7ed68ae49a0a3b0cc42bd36a37bee3e88e67e48311994c4d67f51a7a06151ffefff9dfe0b2ec9ea7b6eb4181990fdf0920437dc4487bbcebb17cd1a63b99325c5e68f3c4131c9bfadbb4965cd14171346aaf2e94c47a7a353c999acfa99f308bca938d59d0df287741af557c24b7c10386109e1a0d64dd368d2f11f466aa6f4c0a058ebafb587f7627e8e987398936afaa2f5b28c933ec2cab04a94159328b1e283f56d678a8b46377a7c1973771a33d3a9f133460250d0f3f46693a4921e2d761359d55a12cbfd5f9413049836ab91e8fc44ef8b6239a953ea835f07ac976259cfdaa72ccd305e47f4a57f0385c478e488a89a0585b8781f3cee9d51cf9f3c97bc717044f44ee8bfd4f16f7e29e4b927391f674c54a7e23b69fa2ee41ce843d4e91dec9d0bca82016f2517d8b0201e23f11092d15c45d7bfc3e5c1c02944b23c5bc94172010b98edd9c2757eebb14f8d603910d6087b69223311e4187d16cde0776f1c479477a3a4799a4971d3998c1f59dafd18b0c3a3d5d14c99c05ef27b739949ed1dd3d544c67c8268a928e6bd2f611a89c11425606ff56aaa9b076c613cf57c68cb7aa490c2eeb79d85b8feee32f0a368bda0d317714a0885d5974e64a875c27dffac83fafbeb56b45647fa5e1e11261803d34676224d046fe9bf1ef7f90803d206088c9208dc5b36314c7b6281b588cb28bfcfeb7c739929102fcfc2c1f31c04572affdea93015756cf38a17268f105ba1086a49cb2799537bc7a9c44728b11b32df7626aecba70f8be6fb74b6c0dd5fc22b977e252a894ec24ec7a2b8362e029de3b88a34432c5fdce5d0340d2db52fa6c50695d3c62b7c56c25647899a89fc4a2055de8dd799f727b8807efd64ea36459b03caaac2a8e1abdc4599a466f5a05acba395fb7ca6c08fc9ba3a665c0dec6be09523d1ff479b7b814ed8c125e5f5cdd612b82b377fb55516cca9dc360532847171e4bfc8ed4db00cf73597d42b3b48b29fafe969f7b2f331e0e7a32299163a0baf37547c5951a9daec76cf5e5fddca0e65e6dbc7026d698e20345fbba664ea3a86faa0c6c83ab2b4ea58982b44a03c7a9c3b5dbf48c6d646c4d85ff95855fa93475fa1e61bb704f84563c4fdd1fbd4e3fa552a0f7095108c739356eafd393a89bb15e16fd9347e9810e686b22ce03c796bb3db544769691eb38f56a59594883045d21e8d40437f4aa47ec9fa4889d4c0e7262fce8ebce8f9a7012feab720cb6fdb6cfd89a591ac42f8af181732eb083f50e1e900db67439a518c2fb8802abe541aca9c77db2e30006df4274373e30404af3dd843f42475c42d3434a0bc9946c34449230454e1b36d4dd2e26f2c33473fc4b3dba1477e8d2b7f910d9a6960c8971b7afdc5397bff2406b8a243c6d7bb58f125082207866e141ecb92d4d8cd2a4e8e2a9e28684fa7c8219edf7a1d7d2cde3be81c9e593d06460553feb18455be40893c0fabdb8b208627fee9b81cff55bc5082343b740116067d17f1bac44c5b12d672a47fd5a38a27be3d1a5b7217cd23ee909fa72ce904bc66959b7cedbcfc647d4d03d10c77b104ab00c09d356979d6fb1e488f2f1676d3beea2b3044c9261fde42799585a1c9a7a2e78b77266745374f3654e6eea0d03db76ae79ded873d2e509b146ea74b2e7fb6ca199985590fcfe77f30ec34473e061f714265cdbe2b84260b2165e3412fa93e15ec1956ddcafe0fc3da58b56d5f8c8fe44c117d97ffd2f51f2c8fc446d6667f09c3b7f5f8b0a4c68a5c0da3700f8f1df1b77751337e7b881c70c6b5585a79a2b70eb44860fc9e59fb132e1c77700af400a96742ae5aa51e0b4b4838ba25bfca33ac9aa54550dff9a259b67259c19d96415a00c8105da27135fe48a92779b1a3552dabe405876b7f22b383370018c5e0d655d3fcc1b3c033f57353e72511960aa3853525af57"),
        ("rand_l1", "01b80b47f4390c8c7d7247342cd8100f2f6f770d65d670e58e0351d8ae8e4f6eac342fc231b7b08716eb3fc12896b96223177494287733c28ee8ba53bdb56b8824577d53ecc28a70a61c7510a1cd89216ca16cffcaea4987477e86dbccb97046fc2e18384e51d820c5c3ef80053a88ae3996de50e801865b3698654ebf5200a5fa0939b99d7a1d7b282bf8234041f35487d86c669fccbfe0e73d7e7320ad0a757003241e752210a924798ef86d43f27cf2d0613031dcb5d8d2ef1b321fcead377f6261e547d85d8eec7f26e23219072f7955d0f8f66dcd1e54c201c787e892d8f94f61976f1d1fa01d19f4501d295f232278ce3d7e1429d6a18568a07a87ca4399eaa12504ea33256d8743b2237dbd9150e09a04993544873b364f8b906baf6887fa801a2fd88d1601aa428652e2da0439264c12bd4bdc41159dba14b76b7f34b5d04f79535ad30c5baad27f885137c313f07166ebb39c74720c62cca88e238eb3cca90e3b855b871337deb0a0df3bc5618216df0064badc23a9a03f999ed1a7ce974162d7c2599acf009b926bdca4eee2e26df2562b91ab2f789e73654b0c177df325e9d463c4fdcc7c4b0236d9705aed197f3ee944eda2e2dae451f3e6847e8df87a8ce12792788baba329464d76c44e6d20d4d0a9eed41f69d7c70ac2f403b498c7d670f9708bdff80ec7accf54ef410dc90d2adb45ec5d1985c2a76ce8a7acc28ed78129f0091ab37223140f7e660a4e7a40f23a6fee83bc553a539f370d9fc0cb65267c349a3d15b1dbbd23ae06d7fa36ddb9eb4ede5a8af7eedf89a57d2c8ee67cedc2ac0efda65df96cb584ae8f8d05612b7bd0fa7bf3fbe5082f9671cf7c9cbcf2b0d9a9b4e88a9c80763d62a13d5e626ef78d9033639774b85b9a07408c171b9540fb340691f0f5e1ae5e1a81f43a21cdfb251b4d4c9b2b7f3cd573c2e6e298db9c1e326a6c8729507a58265001d1e6f09510769390e824778765d93a734c8848241e549d93e03fef9bce8bfce02914dda5800d2e750a891459f0e28e5cdffb2ef0b2d1aaa43552a8d2fd93cd12e82da181a53bce00ecd31b60b9ffe21a68884393e0f83e0e7a519f07d02f733aec3c4eff958bd4f7f17ce94ac46145238dd4ae88019098fa4ce4f7b0aac1e9a4607ac477d216a2f2c3c54dfd1240a933e133e90749d14f26f087adcb29a8c2a2f912237893742ede3233e355990e17a61c96b7bfdc4a7dd25c575928c37bfe4976ec82eb8204ee935025e2b099d980e99a65c4f73679c3b797970bca8c0419fe9275b47061804631149ee111ba432e97a7d4596643bb8b5483f697ad3aef264873cbbb2eca07873fe8bc86c3be3777f10ca77120ed9ad13b4717139bfc3b317845c6e8bdd64fd432fad08f10bd6fe3e378b932bcb71fcb8d613ee82e6c0a19aa7c4069236a6e77a84b018d4a428059380d4307b779a50859871a40d73a20f3e5b937e771169aea0f1ff5cdda37fbe32529a44b21408ca6c396e8dc323a6edce774d3ade8ccd430a0daa082bf4ef2222e2b2fdd31be421ea83ed2b5d81a939fb4356c4ff67237b3bc3a8e73db0d880e5c8b9eadb3035c49cd23480f2e6ec0d6e8ae50bd9fa62b1a4f5019298be2d9f8e2d48b6e3ab0dc3891f99d1770ca1c03689a6c468294a73d03fedc5942c275b524cb15df09eb27a0dbcfd5943acf0aa657ebb92ddf367cdfcd28ca9ead71aa56273a63b2b34b78344a8365584e265afcede5a5a14de122f0e29b8c1cb4259eece7131dbc92272ec4ec15e660a4f34d1fe634af2b58147ee0e051babe90c6d1ad1aab21a830c591814caa2948b39ec8422b9ec0a8412fd8b909b99e5c6daef86273464f27973313ac43c04e535c54e016d2ba79e391e5777a9ef063bce1ec90c3d6526646801af6be343f912a528be64bdf2e71e6b20dd41bcabf78c529bf720ea332ab4a461392f147f0e5022809836e4cd83893799a3e187ad6ea2038ff087b4995db00b47bd55f2bb8220ac7f016c6bf8108b622b07b35aa4416b4ad59edf55d4520ea129667166615a19ecbf281126192b618a98b3fbcdfcce1c5ad5ffefebc882ad928dc5c96a43428a7979ce4da55e3b3e415b4de8c1d26cfba510f49e011402278bbb9c4104ee6bdbee32746bbcba08e7f3a0d5fffc63c8685e46d92fb663e4525e758e32ca3b12194995059b9723e664779fc0db8bcef422c219ecbf5d2d12540a225e6eeb0415d42dd1c3f4e9b5452a573b1912880648c409b2f564e57ac150e2917876bd50ffe949af77dcf98e8251e50e1d4f7ed68ae49a0a3b0cc42bd36a37bee3e88e67e48311994c4d67f51a7a06151ffefff9dfe0b2ec9ea7b6eb4181990fdf0920437dc4487bbcebb17cd1a63b99325c5e68f3c4131c9bfadbb4965cd14171346aaf2e94c47a7a353c999acfa99f308bca938d59d0df287741af557c24b7c10386109e1a0d64dd368d2f11f466aa6f4c0a058ebafb587f7627e8e987398936afaa2f5b28c933ec2cab04a94159328b1e283f56d678a8b46377a7c1973771a33d3a9f133460250d0f3f46693a4921e2d761359d55a12cbfd5f9413049836ab91e8fc44ef8b6239a953ea835f07ac976259cfdaa72ccd305e47f4a57f0385c478e488a89a0585b8781f3cee9d51cf9f3c97bc717044f44ee8bfd4f16f7e29e4b927391f674c54a7e23b69fa2ee41ce843d4e91dec9d0bca82016f2517d8b0201e23f11092d15c45d7bfc3e5c1c02944b23c5bc94172010b98edd9c2757eebb14f8d603910d6087b69223311e4187d16cde0776f1c479477a3a4799a4971d3998c1f59dafd18b0c3a3d5d14c99c05ef27b739949ed1dd3d544c67c8268a928e6bd2f611a89c11425606ff56aaa9b076c613cf57c68cb7aa490c2eeb79d85b8feee32f0a368bda0d317714a0885d5974e64a875c27dffac83fafbeb56b45647fa5e1e11261803d34676224d046fe9bf1ef7f90803d206088c9208dc5b36314c7b6281b588cb28bfcfeb7c739929102fcfc2c1f31c04572affdea93015756cf38a17268f105ba1086a49cb2799537bc7a9c44728b11b32df7626aecba70f8be6fb74b6c0dd5fc22b977e252a894ec24ec7a2b8362e029de3b88a34432c5fdce5d0340d2db52fa6c50695d3c62b7c56c25647899a89fc4a2055de8dd799f727b8807efd64ea36459b03caaac2a8e1abdc4599a466f5a05acba395fb7ca6c08fc9ba3a665c0dec6be09523d1ff479b7b814ed8c125e5f5cdd612b82b377fb55516cca9dc360532847171e4bfc8ed4db00cf73597d42b3b48b29fafe969f7b2f331e0e7a32299163a0baf37547c5951a9daec76cf5e5fddca0e65e6dbc7026d698e20345fbba664ea3a86faa0c6c83ab2b4ea58982b44a03c7a9c3b5dbf48c6d646c4d85ff95855fa93475fa1e61bb704f84563c4fdd1fbd4e3fa552a0f7095108c739356eafd393a89bb15e16fd9347e9810e686b22ce03c796bb3db544769691eb38f56a59594883045d21e8d40437f4aa47ec9fa4889d4c0e7262fce8ebce8f9a7012feab720cb6fdb6cfd89a591ac42f8af181732eb083f50e1e900db67439a518c2fb8802abe541aca9c77db2e30006df4274373e30404af3dd843f42475c42d3434a0bc9946c34449230454e1b36d4dd2e26f2c33473fc4b3dba1477e8d2b7f910d9a6960c8971b7afdc5397bff2406b8a243c6d7bb58f125082207866e141ecb92d4d8cd2a4e8e2a9e28684fa7c8219edf7a1d7d2cde3be81c9e593d06460553feb18455be40893c0fabdb8b208627fee9b81cff55bc5082343b740116067d17f1bac44c5b12d672a47fd5a38a27be3d1a5b7217cd23ee909fa72ce904bc66959b7cedbcfc647d4d03d10c77b104ab00c09d356979d6fb1e488f2f1676d3beea2b3044c9261fde42799585a1c9a7a2e78b77266745374f3654e6eea0d03db76ae79ded873d2e509b146ea74b2e7fb6ca199985590fcfe77f30ec34473e061f714265cdbe2b84260b2165e3412fa93e15ec1956ddcafe0fc3da58b56d5f8c8fe44c117d97ffd2f51f2c8fc446d6667f09c3b7f5f8b0a4c68a5c0da3700f8f1df1b77751337e7b881c70c6b5585a79a2b70eb44860fc9e59fb132e1c77700af400a96742ae5aa51e0b4b4838ba25bfca33ac9aa54550dff9a259b67259c19d96415a00c8105da27135fe48a92779b1a3552dabe405876b7f22b383370018c5e0d655d3fcc1b3c033f57353e72511960aa3853525af57", "390c8c7d7247342cd8100f2f6f770d65d670e58e0351d8ae8e4f6eac342fc231b7b08716eb3fc12896b96223177494287733c28ee8ba53bdb56b8824577d53ecc28a70a61c7510a1cd89216ca16cffcaea4987477e86dbccb97046fc2e18384e51d820c5c3ef80053a88ae3996de50e801865b3698654ebf5200a5fa0939b99d7a1d7b282bf8234041f35487d86c669fccbfe0e73d7e7320ad0a757003241e752210a924798ef86d43f27cf2d0613031dcb5d8d2ef1b321fcead377f6261e547d85d8eec7f26e23219072f7955d0f8f66dcd1e54c201c787e892d8f94f61976f1d1fa01d19f4501d295f232278ce3d7e1429d6a18568a07a87ca4399eaa12504ea33256d8743b2237dbd9150e09a04993544873b364f8b906baf6887fa801a2fd88d1601aa428652e2da0439264c12bd4bdc41159dba14b76b7f34b5d04f79535ad30c5baad27f885137c313f07166ebb39c74720c62cca88e238eb3cca90e3b855b871337deb0a0df3bc5618216df0064badc23a9a03f999ed1a7ce974162d7c2599acf009b926bdca4eee2e26df2562b91ab2f789e73654b0c177df325e9d463c4fdcc7c4b0236d9705aed197f3ee944eda2e2dae451f3e6847e8df87a8ce12792788baba329464d76c44e6d20d4d0a9eed41f69d7c70ac2f403b498c7d670f9708bdff80ec7accf54ef410dc90d2adb45ec5d1985c2a76ce8a7acc28ed78129f0091ab37223140f7e660a4e7a40f23a6fee83bc553a539f370d9fc0cb65267c349a3d15b1dbbd23ae06d7fa36ddb9eb4ede5a8af7eedf89a57d2c8ee67cedc2ac0efda65df96cb584ae8f8d05612b7bd0fa7bf3fbe5082f9671cf7c9cbcf2b0d9a9b4e88a9c80763d62a13d5e626ef78d9033639774b85b9a07408c171b9540fb340691f0f5e1ae5e1a81f43a21cdfb251b4d4c9b2b7f3cd573c2e6e298db9c1e326a6c8729507a58265001d1e6f09510769390e824778765d93a734c8848241e549d93e03fef9bce8bfce02914dda5800d2e750a891459f0e28e5cdffb2ef0b2d1aaa43552a8d2fd93cd12e82da181a53bce00ecd31b60b9ffe21a68884393e0f83e0e7a519f07d02f733aec3c4eff958bd4f7f17ce94ac46145238dd4ae88019098fa4ce4f7b0aac1e9a4607ac477d216a2f2c3c54dfd1240a933e133e90749d14f26f087adcb29a8c2a2f912237893742ede3233e355990e17a61c96b7bfdc4a7dd25c575928c37bfe4976ec82eb8204ee935025e2b099d980e99a65c4f73679c3b797970bca8c0419fe9275b47061804631149ee111ba432e97a7d4596643bb8b5483f697ad3aef264873cbbb2eca07873fe8bc86c3be3777f10ca77120ed9ad13b4717139bfc3b317845c6e8bdd64fd432fad08f10bd6fe3e378b932bcb71fcb8d613ee82e6c0a19aa7c4069236a6e77a84b018d4a428059380d4307b779a50859871a40d73a20f3e5b937e771169aea0f1ff5cdda37fbe32529a44b21408ca6c396e8dc323a6edce774d3ade8ccd430a0daa082bf4ef2222e2b2fdd31be421ea83ed2b5d81a939fb4356c4ff67237b3bc3a8e73db0d880e5c8b9eadb3035c49cd23480f2e6ec0d6e8ae50bd9fa62b1a4f5019298be2d9f8e2d48b6e3ab0dc3891f99d1770ca1c03689a6c468294a73d03fedc5942c275b524cb15df09eb27a0dbcfd5943acf0aa657ebb92ddf367cdfcd28ca9ead71aa56273a63b2b34b78344a8365584e265afcede5a5a14de122f0e29b8c1cb4259eece7131dbc92272ec4ec15e660a4f34d1fe634af2b58147ee0e051babe90c6d1ad1aab21a830c591814caa2948b39ec8422b9ec0a8412fd8b909b99e5c6daef86273464f27973313ac43c04e535c54e016d2ba79e391e5777a9ef063bce1ec90c3d6526646801af6be343f912a528be64bdf2e71e6b20dd41bcabf78c529bf720ea332ab4a461392f147f0e5022809836e4cd83893799a3e187ad6ea2038ff087b4995db00b47bd55f2bb8220ac7f016c6bf8108b622b07b35aa4416b4ad59edf55d4520ea129667166615a19ecbf281126192b618a98b3fbcdfcce1c5ad5ffefebc882ad928dc5c96a43428a7979ce4da55e3b3e415b4de8c1d26cfba510f49e011402278bbb9c4104ee6bdbee32746bbcba08e7f3a0d5fffc63c8685e46d92fb663e4525e758e32ca3b12194995059b9723e664779fc0db8bcef422c219ecbf5d2d12540a225e6eeb0415d42dd1c3f4e9b5452a573b1912880648c409b2f564e57ac150e2917876bd50ffe949af77dcf98e8251e50e1d4f7ed68ae49a0a3b0cc42bd36a37bee3e88e67e48311994c4d67f51a7a06151ffefff9dfe0b2ec9ea7b6eb4181990fdf0920437dc4487bbcebb17cd1a63b99325c5e68f3c4131c9bfadbb4965cd14171346aaf2e94c47a7a353c999acfa99f308bca938d59d0df287741af557c24b7c10386109e1a0d64dd368d2f11f466aa6f4c0a058ebafb587f7627e8e987398936afaa2f5b28c933ec2cab04a94159328b1e283f56d678a8b46377a7c1973771a33d3a9f133460250d0f3f46693a4921e2d761359d55a12cbfd5f9413049836ab91e8fc44ef8b6239a953ea835f07ac976259cfdaa72ccd305e47f4a57f0385c478e488a89a0585b8781f3cee9d51cf9f3c97bc717044f44ee8bfd4f16f7e29e4b927391f674c54a7e23b69fa2ee41ce843d4e91dec9d0bca82016f2517d8b0201e23f11092d15c45d7bfc3e5c1c02944b23c5bc94172010b98edd9c2757eebb14f8d603910d6087b69223311e4187d16cde0776f1c479477a3a4799a4971d3998c1f59dafd18b0c3a3d5d14c99c05ef27b739949ed1dd3d544c67c8268a928e6bd2f611a89c11425606ff56aaa9b076c613cf57c68cb7aa490c2eeb79d85b8feee32f0a368bda0d317714a0885d5974e64a875c27dffac83fafbeb56b45647fa5e1e11261803d34676224d046fe9bf1ef7f90803d206088c9208dc5b36314c7b6281b588cb28bfcfeb7c739929102fcfc2c1f31c04572affdea93015756cf38a17268f105ba1086a49cb2799537bc7a9c44728b11b32df7626aecba70f8be6fb74b6c0dd5fc22b977e252a894ec24ec7a2b8362e029de3b88a34432c5fdce5d0340d2db52fa6c50695d3c62b7c56c25647899a89fc4a2055de8dd799f727b8807efd64ea36459b03caaac2a8e1abdc4599a466f5a05acba395fb7ca6c08fc9ba3a665c0dec6be09523d1ff479b7b814ed8c125e5f5cdd612b82b377fb55516cca9dc360532847171e4bfc8ed4db00cf73597d42b3b48b29fafe969f7b2f331e0e7a32299163a0baf37547c5951a9daec76cf5e5fddca0e65e6dbc7026d698e20345fbba664ea3a86faa0c6c83ab2b4ea58982b44a03c7a9c3b5dbf48c6d646c4d85ff95855fa93475fa1e61bb704f84563c4fdd1fbd4e3fa552a0f7095108c739356eafd393a89bb15e16fd9347e9810e686b22ce03c796bb3db544769691eb38f56a59594883045d21e8d40437f4aa47ec9fa4889d4c0e7262fce8ebce8f9a7012feab720cb6fdb6cfd89a591ac42f8af181732eb083f50e1e900db67439a518c2fb8802abe541aca9c77db2e30006df4274373e30404af3dd843f42475c42d3434a0bc9946c34449230454e1b36d4dd2e26f2c33473fc4b3dba1477e8d2b7f910d9a6960c8971b7afdc5397bff2406b8a243c6d7bb58f125082207866e141ecb92d4d8cd2a4e8e2a9e28684fa7c8219edf7a1d7d2cde3be81c9e593d06460553feb18455be40893c0fabdb8b208627fee9b81cff55bc5082343b740116067d17f1bac44c5b12d672a47fd5a38a27be3d1a5b7217cd23ee909fa72ce904bc66959b7cedbcfc647d4d03d10c77b104ab00c09d356979d6fb1e488f2f1676d3beea2b3044c9261fde42799585a1c9a7a2e78b77266745374f3654e6eea0d03db76ae79ded873d2e509b146ea74b2e7fb6ca199985590fcfe77f30ec34473e061f714265cdbe2b84260b2165e3412fa93e15ec1956ddcafe0fc3da58b56d5f8c8fe44c117d97ffd2f51f2c8fc446d6667f09c3b7f5f8b0a4c68a5c0da3700f8f1df1b77751337e7b881c70c6b5585a79a2b70eb44860fc9e59fb132e1c77700af400a96742ae5aa51e0b4b4838ba25bfca33ac9aa54550dff9a259b67259c19d96415a00c8105da27135fe48a92779b1a3552dabe405876b7f22b383370018c5e0d655d3fcc1b3c033f57353e72511960aa3853525af57"),
        ("rand_l6", "01b80b47f4390c8c7d7247342cd8100f2f6f770d65d670e58e0351d8ae8e4f6eac342fc231b7b08716eb3fc12896b96223177494287733c28ee8ba53bdb56b8824577d53ecc28a70a61c7510a1cd89216ca16cffcaea4987477e86dbccb97046fc2e18384e51d820c5c3ef80053a88ae3996de50e801865b3698654ebf5200a5fa0939b99d7a1d7b282bf8234041f35487d86c669fccbfe0e73d7e7320ad0a757003241e752210a924798ef86d43f27cf2d0613031dcb5d8d2ef1b321fcead377f6261e547d85d8eec7f26e23219072f7955d0f8f66dcd1e54c201c787e892d8f94f61976f1d1fa01d19f4501d295f232278ce3d7e1429d6a18568a07a87ca4399eaa12504ea33256d8743b2237dbd9150e09a04993544873b364f8b906baf6887fa801a2fd88d1601aa428652e2da0439264c12bd4bdc41159dba14b76b7f34b5d04f79535ad30c5baad27f885137c313f07166ebb39c74720c62cca88e238eb3cca90e3b855b871337deb0a0df3bc5618216df0064badc23a9a03f999ed1a7ce974162d7c2599acf009b926bdca4eee2e26df2562b91ab2f789e73654b0c177df325e9d463c4fdcc7c4b0236d9705aed197f3ee944eda2e2dae451f3e6847e8df87a8ce12792788baba329464d76c44e6d20d4d0a9eed41f69d7c70ac2f403b498c7d670f9708bdff80ec7accf54ef410dc90d2adb45ec5d1985c2a76ce8a7acc28ed78129f0091ab37223140f7e660a4e7a40f23a6fee83bc553a539f370d9fc0cb65267c349a3d15b1dbbd23ae06d7fa36ddb9eb4ede5a8af7eedf89a57d2c8ee67cedc2ac0efda65df96cb584ae8f8d05612b7bd0fa7bf3fbe5082f9671cf7c9cbcf2b0d9a9b4e88a9c80763d62a13d5e626ef78d9033639774b85b9a07408c171b9540fb340691f0f5e1ae5e1a81f43a21cdfb251b4d4c9b2b7f3cd573c2e6e298db9c1e326a6c8729507a58265001d1e6f09510769390e824778765d93a734c8848241e549d93e03fef9bce8bfce02914dda5800d2e750a891459f0e28e5cdffb2ef0b2d1aaa43552a8d2fd93cd12e82da181a53bce00ecd31b60b9ffe21a68884393e0f83e0e7a519f07d02f733aec3c4eff958bd4f7f17ce94ac46145238dd4ae88019098fa4ce4f7b0aac1e9a4607ac477d216a2f2c3c54dfd1240a933e133e90749d14f26f087adcb29a8c2a2f912237893742ede3233e355990e17a61c96b7bfdc4a7dd25c575928c37bfe4976ec82eb8204ee935025e2b099d980e99a65c4f73679c3b797970bca8c0419fe9275b47061804631149ee111ba432e97a7d4596643bb8b5483f697ad3aef264873cbbb2eca07873fe8bc86c3be3777f10ca77120ed9ad13b4717139bfc3b317845c6e8bdd64fd432fad08f10bd6fe3e378b932bcb71fcb8d613ee82e6c0a19aa7c4069236a6e77a84b018d4a428059380d4307b779a50859871a40d73a20f3e5b937e771169aea0f1ff5cdda37fbe32529a44b21408ca6c396e8dc323a6edce774d3ade8ccd430a0daa082bf4ef2222e2b2fdd31be421ea83ed2b5d81a939fb4356c4ff67237b3bc3a8e73db0d880e5c8b9eadb3035c49cd23480f2e6ec0d6e8ae50bd9fa62b1a4f5019298be2d9f8e2d48b6e3ab0dc3891f99d1770ca1c03689a6c468294a73d03fedc5942c275b524cb15df09eb27a0dbcfd5943acf0aa657ebb92ddf367cdfcd28ca9ead71aa56273a63b2b34b78344a8365584e265afcede5a5a14de122f0e29b8c1cb4259eece7131dbc92272ec4ec15e660a4f34d1fe634af2b58147ee0e051babe90c6d1ad1aab21a830c591814caa2948b39ec8422b9ec0a8412fd8b909b99e5c6daef86273464f27973313ac43c04e535c54e016d2ba79e391e5777a9ef063bce1ec90c3d6526646801af6be343f912a528be64bdf2e71e6b20dd41bcabf78c529bf720ea332ab4a461392f147f0e5022809836e4cd83893799a3e187ad6ea2038ff087b4995db00b47bd55f2bb8220ac7f016c6bf8108b622b07b35aa4416b4ad59edf55d4520ea129667166615a19ecbf281126192b618a98b3fbcdfcce1c5ad5ffefebc882ad928dc5c96a43428a7979ce4da55e3b3e415b4de8c1d26cfba510f49e011402278bbb9c4104ee6bdbee32746bbcba08e7f3a0d5fffc63c8685e46d92fb663e4525e758e32ca3b12194995059b9723e664779fc0db8bcef422c219ecbf5d2d12540a225e6eeb0415d42dd1c3f4e9b5452a573b1912880648c409b2f564e57ac150e2917876bd50ffe949af77dcf98e8251e50e1d4f7ed68ae49a0a3b0cc42bd36a37bee3e88e67e48311994c4d67f51a7a06151ffefff9dfe0b2ec9ea7b6eb4181990fdf0920437dc4487bbcebb17cd1a63b99325c5e68f3c4131c9bfadbb4965cd14171346aaf2e94c47a7a353c999acfa99f308bca938d59d0df287741af557c24b7c10386109e1a0d64dd368d2f11f466aa6f4c0a058ebafb587f7627e8e987398936afaa2f5b28c933ec2cab04a94159328b1e283f56d678a8b46377a7c1973771a33d3a9f133460250d0f3f46693a4921e2d761359d55a12cbfd5f9413049836ab91e8fc44ef8b6239a953ea835f07ac976259cfdaa72ccd305e47f4a57f0385c478e488a89a0585b8781f3cee9d51cf9f3c97bc717044f44ee8bfd4f16f7e29e4b927391f674c54a7e23b69fa2ee41ce843d4e91dec9d0bca82016f2517d8b0201e23f11092d15c45d7bfc3e5c1c02944b23c5bc94172010b98edd9c2757eebb14f8d603910d6087b69223311e4187d16cde0776f1c479477a3a4799a4971d3998c1f59dafd18b0c3a3d5d14c99c05ef27b739949ed1dd3d544c67c8268a928e6bd2f611a89c11425606ff56aaa9b076c613cf57c68cb7aa490c2eeb79d85b8feee32f0a368bda0d317714a0885d5974e64a875c27dffac83fafbeb56b45647fa5e1e11261803d34676224d046fe9bf1ef7f90803d206088c9208dc5b36314c7b6281b588cb28bfcfeb7c739929102fcfc2c1f31c04572affdea93015756cf38a17268f105ba1086a49cb2799537bc7a9c44728b11b32df7626aecba70f8be6fb74b6c0dd5fc22b977e252a894ec24ec7a2b8362e029de3b88a34432c5fdce5d0340d2db52fa6c50695d3c62b7c56c25647899a89fc4a2055de8dd799f727b8807efd64ea36459b03caaac2a8e1abdc4599a466f5a05acba395fb7ca6c08fc9ba3a665c0dec6be09523d1ff479b7b814ed8c125e5f5cdd612b82b377fb55516cca9dc360532847171e4bfc8ed4db00cf73597d42b3b48b29fafe969f7b2f331e0e7a32299163a0baf37547c5951a9daec76cf5e5fddca0e65e6dbc7026d698e20345fbba664ea3a86faa0c6c83ab2b4ea58982b44a03c7a9c3b5dbf48c6d646c4d85ff95855fa93475fa1e61bb704f84563c4fdd1fbd4e3fa552a0f7095108c739356eafd393a89bb15e16fd9347e9810e686b22ce03c796bb3db544769691eb38f56a59594883045d21e8d40437f4aa47ec9fa4889d4c0e7262fce8ebce8f9a7012feab720cb6fdb6cfd89a591ac42f8af181732eb083f50e1e900db67439a518c2fb8802abe541aca9c77db2e30006df4274373e30404af3dd843f42475c42d3434a0bc9946c34449230454e1b36d4dd2e26f2c33473fc4b3dba1477e8d2b7f910d9a6960c8971b7afdc5397bff2406b8a243c6d7bb58f125082207866e141ecb92d4d8cd2a4e8e2a9e28684fa7c8219edf7a1d7d2cde3be81c9e593d06460553feb18455be40893c0fabdb8b208627fee9b81cff55bc5082343b740116067d17f1bac44c5b12d672a47fd5a38a27be3d1a5b7217cd23ee909fa72ce904bc66959b7cedbcfc647d4d03d10c77b104ab00c09d356979d6fb1e488f2f1676d3beea2b3044c9261fde42799585a1c9a7a2e78b77266745374f3654e6eea0d03db76ae79ded873d2e509b146ea74b2e7fb6ca199985590fcfe77f30ec34473e061f714265cdbe2b84260b2165e3412fa93e15ec1956ddcafe0fc3da58b56d5f8c8fe44c117d97ffd2f51f2c8fc446d6667f09c3b7f5f8b0a4c68a5c0da3700f8f1df1b77751337e7b881c70c6b5585a79a2b70eb44860fc9e59fb132e1c77700af400a96742ae5aa51e0b4b4838ba25bfca33ac9aa54550dff9a259b67259c19d96415a00c8105da27135fe48a92779b1a3552dabe405876b7f22b383370018c5e0d655d3fcc1b3c033f57353e72511960aa3853525af57", "390c8c7d7247342cd8100f2f6f770d65d670e58e0351d8ae8e4f6eac342fc231b7b08716eb3fc12896b96223177494287733c28ee8ba53bdb56b8824577d53ecc28a70a61c7510a1cd89216ca16cffcaea4987477e86dbccb97046fc2e18384e51d820c5c3ef80053a88ae3996de50e801865b3698654ebf5200a5fa0939b99d7a1d7b282bf8234041f35487d86c669fccbfe0e73d7e7320ad0a757003241e752210a924798ef86d43f27cf2d0613031dcb5d8d2ef1b321fcead377f6261e547d85d8eec7f26e23219072f7955d0f8f66dcd1e54c201c787e892d8f94f61976f1d1fa01d19f4501d295f232278ce3d7e1429d6a18568a07a87ca4399eaa12504ea33256d8743b2237dbd9150e09a04993544873b364f8b906baf6887fa801a2fd88d1601aa428652e2da0439264c12bd4bdc41159dba14b76b7f34b5d04f79535ad30c5baad27f885137c313f07166ebb39c74720c62cca88e238eb3cca90e3b855b871337deb0a0df3bc5618216df0064badc23a9a03f999ed1a7ce974162d7c2599acf009b926bdca4eee2e26df2562b91ab2f789e73654b0c177df325e9d463c4fdcc7c4b0236d9705aed197f3ee944eda2e2dae451f3e6847e8df87a8ce12792788baba329464d76c44e6d20d4d0a9eed41f69d7c70ac2f403b498c7d670f9708bdff80ec7accf54ef410dc90d2adb45ec5d1985c2a76ce8a7acc28ed78129f0091ab37223140f7e660a4e7a40f23a6fee83bc553a539f370d9fc0cb65267c349a3d15b1dbbd23ae06d7fa36ddb9eb4ede5a8af7eedf89a57d2c8ee67cedc2ac0efda65df96cb584ae8f8d05612b7bd0fa7bf3fbe5082f9671cf7c9cbcf2b0d9a9b4e88a9c80763d62a13d5e626ef78d9033639774b85b9a07408c171b9540fb340691f0f5e1ae5e1a81f43a21cdfb251b4d4c9b2b7f3cd573c2e6e298db9c1e326a6c8729507a58265001d1e6f09510769390e824778765d93a734c8848241e549d93e03fef9bce8bfce02914dda5800d2e750a891459f0e28e5cdffb2ef0b2d1aaa43552a8d2fd93cd12e82da181a53bce00ecd31b60b9ffe21a68884393e0f83e0e7a519f07d02f733aec3c4eff958bd4f7f17ce94ac46145238dd4ae88019098fa4ce4f7b0aac1e9a4607ac477d216a2f2c3c54dfd1240a933e133e90749d14f26f087adcb29a8c2a2f912237893742ede3233e355990e17a61c96b7bfdc4a7dd25c575928c37bfe4976ec82eb8204ee935025e2b099d980e99a65c4f73679c3b797970bca8c0419fe9275b47061804631149ee111ba432e97a7d4596643bb8b5483f697ad3aef264873cbbb2eca07873fe8bc86c3be3777f10ca77120ed9ad13b4717139bfc3b317845c6e8bdd64fd432fad08f10bd6fe3e378b932bcb71fcb8d613ee82e6c0a19aa7c4069236a6e77a84b018d4a428059380d4307b779a50859871a40d73a20f3e5b937e771169aea0f1ff5cdda37fbe32529a44b21408ca6c396e8dc323a6edce774d3ade8ccd430a0daa082bf4ef2222e2b2fdd31be421ea83ed2b5d81a939fb4356c4ff67237b3bc3a8e73db0d880e5c8b9eadb3035c49cd23480f2e6ec0d6e8ae50bd9fa62b1a4f5019298be2d9f8e2d48b6e3ab0dc3891f99d1770ca1c03689a6c468294a73d03fedc5942c275b524cb15df09eb27a0dbcfd5943acf0aa657ebb92ddf367cdfcd28ca9ead71aa56273a63b2b34b78344a8365584e265afcede5a5a14de122f0e29b8c1cb4259eece7131dbc92272ec4ec15e660a4f34d1fe634af2b58147ee0e051babe90c6d1ad1aab21a830c591814caa2948b39ec8422b9ec0a8412fd8b909b99e5c6daef86273464f27973313ac43c04e535c54e016d2ba79e391e5777a9ef063bce1ec90c3d6526646801af6be343f912a528be64bdf2e71e6b20dd41bcabf78c529bf720ea332ab4a461392f147f0e5022809836e4cd83893799a3e187ad6ea2038ff087b4995db00b47bd55f2bb8220ac7f016c6bf8108b622b07b35aa4416b4ad59edf55d4520ea129667166615a19ecbf281126192b618a98b3fbcdfcce1c5ad5ffefebc882ad928dc5c96a43428a7979ce4da55e3b3e415b4de8c1d26cfba510f49e011402278bbb9c4104ee6bdbee32746bbcba08e7f3a0d5fffc63c8685e46d92fb663e4525e758e32ca3b12194995059b9723e664779fc0db8bcef422c219ecbf5d2d12540a225e6eeb0415d42dd1c3f4e9b5452a573b1912880648c409b2f564e57ac150e2917876bd50ffe949af77dcf98e8251e50e1d4f7ed68ae49a0a3b0cc42bd36a37bee3e88e67e48311994c4d67f51a7a06151ffefff9dfe0b2ec9ea7b6eb4181990fdf0920437dc4487bbcebb17cd1a63b99325c5e68f3c4131c9bfadbb4965cd14171346aaf2e94c47a7a353c999acfa99f308bca938d59d0df287741af557c24b7c10386109e1a0d64dd368d2f11f466aa6f4c0a058ebafb587f7627e8e987398936afaa2f5b28c933ec2cab04a94159328b1e283f56d678a8b46377a7c1973771a33d3a9f133460250d0f3f46693a4921e2d761359d55a12cbfd5f9413049836ab91e8fc44ef8b6239a953ea835f07ac976259cfdaa72ccd305e47f4a57f0385c478e488a89a0585b8781f3cee9d51cf9f3c97bc717044f44ee8bfd4f16f7e29e4b927391f674c54a7e23b69fa2ee41ce843d4e91dec9d0bca82016f2517d8b0201e23f11092d15c45d7bfc3e5c1c02944b23c5bc94172010b98edd9c2757eebb14f8d603910d6087b69223311e4187d16cde0776f1c479477a3a4799a4971d3998c1f59dafd18b0c3a3d5d14c99c05ef27b739949ed1dd3d544c67c8268a928e6bd2f611a89c11425606ff56aaa9b076c613cf57c68cb7aa490c2eeb79d85b8feee32f0a368bda0d317714a0885d5974e64a875c27dffac83fafbeb56b45647fa5e1e11261803d34676224d046fe9bf1ef7f90803d206088c9208dc5b36314c7b6281b588cb28bfcfeb7c739929102fcfc2c1f31c04572affdea93015756cf38a17268f105ba1086a49cb2799537bc7a9c44728b11b32df7626aecba70f8be6fb74b6c0dd5fc22b977e252a894ec24ec7a2b8362e029de3b88a34432c5fdce5d0340d2db52fa6c50695d3c62b7c56c25647899a89fc4a2055de8dd799f727b8807efd64ea36459b03caaac2a8e1abdc4599a466f5a05acba395fb7ca6c08fc9ba3a665c0dec6be09523d1ff479b7b814ed8c125e5f5cdd612b82b377fb55516cca9dc360532847171e4bfc8ed4db00cf73597d42b3b48b29fafe969f7b2f331e0e7a32299163a0baf37547c5951a9daec76cf5e5fddca0e65e6dbc7026d698e20345fbba664ea3a86faa0c6c83ab2b4ea58982b44a03c7a9c3b5dbf48c6d646c4d85ff95855fa93475fa1e61bb704f84563c4fdd1fbd4e3fa552a0f7095108c739356eafd393a89bb15e16fd9347e9810e686b22ce03c796bb3db544769691eb38f56a59594883045d21e8d40437f4aa47ec9fa4889d4c0e7262fce8ebce8f9a7012feab720cb6fdb6cfd89a591ac42f8af181732eb083f50e1e900db67439a518c2fb8802abe541aca9c77db2e30006df4274373e30404af3dd843f42475c42d3434a0bc9946c34449230454e1b36d4dd2e26f2c33473fc4b3dba1477e8d2b7f910d9a6960c8971b7afdc5397bff2406b8a243c6d7bb58f125082207866e141ecb92d4d8cd2a4e8e2a9e28684fa7c8219edf7a1d7d2cde3be81c9e593d06460553feb18455be40893c0fabdb8b208627fee9b81cff55bc5082343b740116067d17f1bac44c5b12d672a47fd5a38a27be3d1a5b7217cd23ee909fa72ce904bc66959b7cedbcfc647d4d03d10c77b104ab00c09d356979d6fb1e488f2f1676d3beea2b3044c9261fde42799585a1c9a7a2e78b77266745374f3654e6eea0d03db76ae79ded873d2e509b146ea74b2e7fb6ca199985590fcfe77f30ec34473e061f714265cdbe2b84260b2165e3412fa93e15ec1956ddcafe0fc3da58b56d5f8c8fe44c117d97ffd2f51f2c8fc446d6667f09c3b7f5f8b0a4c68a5c0da3700f8f1df1b77751337e7b881c70c6b5585a79a2b70eb44860fc9e59fb132e1c77700af400a96742ae5aa51e0b4b4838ba25bfca33ac9aa54550dff9a259b67259c19d96415a00c8105da27135fe48a92779b1a3552dabe405876b7f22b383370018c5e0d655d3fcc1b3c033f57353e72511960aa3853525af57"),
        ("rand_l9", "01b80b47f4390c8c7d7247342cd8100f2f6f770d65d670e58e0351d8ae8e4f6eac342fc231b7b08716eb3fc12896b96223177494287733c28ee8ba53bdb56b8824577d53ecc28a70a61c7510a1cd89216ca16cffcaea4987477e86dbccb97046fc2e18384e51d820c5c3ef80053a88ae3996de50e801865b3698654ebf5200a5fa0939b99d7a1d7b282bf8234041f35487d86c669fccbfe0e73d7e7320ad0a757003241e752210a924798ef86d43f27cf2d0613031dcb5d8d2ef1b321fcead377f6261e547d85d8eec7f26e23219072f7955d0f8f66dcd1e54c201c787e892d8f94f61976f1d1fa01d19f4501d295f232278ce3d7e1429d6a18568a07a87ca4399eaa12504ea33256d8743b2237dbd9150e09a04993544873b364f8b906baf6887fa801a2fd88d1601aa428652e2da0439264c12bd4bdc41159dba14b76b7f34b5d04f79535ad30c5baad27f885137c313f07166ebb39c74720c62cca88e238eb3cca90e3b855b871337deb0a0df3bc5618216df0064badc23a9a03f999ed1a7ce974162d7c2599acf009b926bdca4eee2e26df2562b91ab2f789e73654b0c177df325e9d463c4fdcc7c4b0236d9705aed197f3ee944eda2e2dae451f3e6847e8df87a8ce12792788baba329464d76c44e6d20d4d0a9eed41f69d7c70ac2f403b498c7d670f9708bdff80ec7accf54ef410dc90d2adb45ec5d1985c2a76ce8a7acc28ed78129f0091ab37223140f7e660a4e7a40f23a6fee83bc553a539f370d9fc0cb65267c349a3d15b1dbbd23ae06d7fa36ddb9eb4ede5a8af7eedf89a57d2c8ee67cedc2ac0efda65df96cb584ae8f8d05612b7bd0fa7bf3fbe5082f9671cf7c9cbcf2b0d9a9b4e88a9c80763d62a13d5e626ef78d9033639774b85b9a07408c171b9540fb340691f0f5e1ae5e1a81f43a21cdfb251b4d4c9b2b7f3cd573c2e6e298db9c1e326a6c8729507a58265001d1e6f09510769390e824778765d93a734c8848241e549d93e03fef9bce8bfce02914dda5800d2e750a891459f0e28e5cdffb2ef0b2d1aaa43552a8d2fd93cd12e82da181a53bce00ecd31b60b9ffe21a68884393e0f83e0e7a519f07d02f733aec3c4eff958bd4f7f17ce94ac46145238dd4ae88019098fa4ce4f7b0aac1e9a4607ac477d216a2f2c3c54dfd1240a933e133e90749d14f26f087adcb29a8c2a2f912237893742ede3233e355990e17a61c96b7bfdc4a7dd25c575928c37bfe4976ec82eb8204ee935025e2b099d980e99a65c4f73679c3b797970bca8c0419fe9275b47061804631149ee111ba432e97a7d4596643bb8b5483f697ad3aef264873cbbb2eca07873fe8bc86c3be3777f10ca77120ed9ad13b4717139bfc3b317845c6e8bdd64fd432fad08f10bd6fe3e378b932bcb71fcb8d613ee82e6c0a19aa7c4069236a6e77a84b018d4a428059380d4307b779a50859871a40d73a20f3e5b937e771169aea0f1ff5cdda37fbe32529a44b21408ca6c396e8dc323a6edce774d3ade8ccd430a0daa082bf4ef2222e2b2fdd31be421ea83ed2b5d81a939fb4356c4ff67237b3bc3a8e73db0d880e5c8b9eadb3035c49cd23480f2e6ec0d6e8ae50bd9fa62b1a4f5019298be2d9f8e2d48b6e3ab0dc3891f99d1770ca1c03689a6c468294a73d03fedc5942c275b524cb15df09eb27a0dbcfd5943acf0aa657ebb92ddf367cdfcd28ca9ead71aa56273a63b2b34b78344a8365584e265afcede5a5a14de122f0e29b8c1cb4259eece7131dbc92272ec4ec15e660a4f34d1fe634af2b58147ee0e051babe90c6d1ad1aab21a830c591814caa2948b39ec8422b9ec0a8412fd8b909b99e5c6daef86273464f27973313ac43c04e535c54e016d2ba79e391e5777a9ef063bce1ec90c3d6526646801af6be343f912a528be64bdf2e71e6b20dd41bcabf78c529bf720ea332ab4a461392f147f0e5022809836e4cd83893799a3e187ad6ea2038ff087b4995db00b47bd55f2bb8220ac7f016c6bf8108b622b07b35aa4416b4ad59edf55d4520ea129667166615a19ecbf281126192b618a98b3fbcdfcce1c5ad5ffefebc882ad928dc5c96a43428a7979ce4da55e3b3e415b4de8c1d26cfba510f49e011402278bbb9c4104ee6bdbee32746bbcba08e7f3a0d5fffc63c8685e46d92fb663e4525e758e32ca3b12194995059b9723e664779fc0db8bcef422c219ecbf5d2d12540a225e6eeb0415d42dd1c3f4e9b5452a573b1912880648c409b2f564e57ac150e2917876bd50ffe949af77dcf98e8251e50e1d4f7ed68ae49a0a3b0cc42bd36a37bee3e88e67e48311994c4d67f51a7a06151ffefff9dfe0b2ec9ea7b6eb4181990fdf0920437dc4487bbcebb17cd1a63b99325c5e68f3c4131c9bfadbb4965cd14171346aaf2e94c47a7a353c999acfa99f308bca938d59d0df287741af557c24b7c10386109e1a0d64dd368d2f11f466aa6f4c0a058ebafb587f7627e8e987398936afaa2f5b28c933ec2cab04a94159328b1e283f56d678a8b46377a7c1973771a33d3a9f133460250d0f3f46693a4921e2d761359d55a12cbfd5f9413049836ab91e8fc44ef8b6239a953ea835f07ac976259cfdaa72ccd305e47f4a57f0385c478e488a89a0585b8781f3cee9d51cf9f3c97bc717044f44ee8bfd4f16f7e29e4b927391f674c54a7e23b69fa2ee41ce843d4e91dec9d0bca82016f2517d8b0201e23f11092d15c45d7bfc3e5c1c02944b23c5bc94172010b98edd9c2757eebb14f8d603910d6087b69223311e4187d16cde0776f1c479477a3a4799a4971d3998c1f59dafd18b0c3a3d5d14c99c05ef27b739949ed1dd3d544c67c8268a928e6bd2f611a89c11425606ff56aaa9b076c613cf57c68cb7aa490c2eeb79d85b8feee32f0a368bda0d317714a0885d5974e64a875c27dffac83fafbeb56b45647fa5e1e11261803d34676224d046fe9bf1ef7f90803d206088c9208dc5b36314c7b6281b588cb28bfcfeb7c739929102fcfc2c1f31c04572affdea93015756cf38a17268f105ba1086a49cb2799537bc7a9c44728b11b32df7626aecba70f8be6fb74b6c0dd5fc22b977e252a894ec24ec7a2b8362e029de3b88a34432c5fdce5d0340d2db52fa6c50695d3c62b7c56c25647899a89fc4a2055de8dd799f727b8807efd64ea36459b03caaac2a8e1abdc4599a466f5a05acba395fb7ca6c08fc9ba3a665c0dec6be09523d1ff479b7b814ed8c125e5f5cdd612b82b377fb55516cca9dc360532847171e4bfc8ed4db00cf73597d42b3b48b29fafe969f7b2f331e0e7a32299163a0baf37547c5951a9daec76cf5e5fddca0e65e6dbc7026d698e20345fbba664ea3a86faa0c6c83ab2b4ea58982b44a03c7a9c3b5dbf48c6d646c4d85ff95855fa93475fa1e61bb704f84563c4fdd1fbd4e3fa552a0f7095108c739356eafd393a89bb15e16fd9347e9810e686b22ce03c796bb3db544769691eb38f56a59594883045d21e8d40437f4aa47ec9fa4889d4c0e7262fce8ebce8f9a7012feab720cb6fdb6cfd89a591ac42f8af181732eb083f50e1e900db67439a518c2fb8802abe541aca9c77db2e30006df4274373e30404af3dd843f42475c42d3434a0bc9946c34449230454e1b36d4dd2e26f2c33473fc4b3dba1477e8d2b7f910d9a6960c8971b7afdc5397bff2406b8a243c6d7bb58f125082207866e141ecb92d4d8cd2a4e8e2a9e28684fa7c8219edf7a1d7d2cde3be81c9e593d06460553feb18455be40893c0fabdb8b208627fee9b81cff55bc5082343b740116067d17f1bac44c5b12d672a47fd5a38a27be3d1a5b7217cd23ee909fa72ce904bc66959b7cedbcfc647d4d03d10c77b104ab00c09d356979d6fb1e488f2f1676d3beea2b3044c9261fde42799585a1c9a7a2e78b77266745374f3654e6eea0d03db76ae79ded873d2e509b146ea74b2e7fb6ca199985590fcfe77f30ec34473e061f714265cdbe2b84260b2165e3412fa93e15ec1956ddcafe0fc3da58b56d5f8c8fe44c117d97ffd2f51f2c8fc446d6667f09c3b7f5f8b0a4c68a5c0da3700f8f1df1b77751337e7b881c70c6b5585a79a2b70eb44860fc9e59fb132e1c77700af400a96742ae5aa51e0b4b4838ba25bfca33ac9aa54550dff9a259b67259c19d96415a00c8105da27135fe48a92779b1a3552dabe405876b7f22b383370018c5e0d655d3fcc1b3c033f57353e72511960aa3853525af57", "390c8c7d7247342cd8100f2f6f770d65d670e58e0351d8ae8e4f6eac342fc231b7b08716eb3fc12896b96223177494287733c28ee8ba53bdb56b8824577d53ecc28a70a61c7510a1cd89216ca16cffcaea4987477e86dbccb97046fc2e18384e51d820c5c3ef80053a88ae3996de50e801865b3698654ebf5200a5fa0939b99d7a1d7b282bf8234041f35487d86c669fccbfe0e73d7e7320ad0a757003241e752210a924798ef86d43f27cf2d0613031dcb5d8d2ef1b321fcead377f6261e547d85d8eec7f26e23219072f7955d0f8f66dcd1e54c201c787e892d8f94f61976f1d1fa01d19f4501d295f232278ce3d7e1429d6a18568a07a87ca4399eaa12504ea33256d8743b2237dbd9150e09a04993544873b364f8b906baf6887fa801a2fd88d1601aa428652e2da0439264c12bd4bdc41159dba14b76b7f34b5d04f79535ad30c5baad27f885137c313f07166ebb39c74720c62cca88e238eb3cca90e3b855b871337deb0a0df3bc5618216df0064badc23a9a03f999ed1a7ce974162d7c2599acf009b926bdca4eee2e26df2562b91ab2f789e73654b0c177df325e9d463c4fdcc7c4b0236d9705aed197f3ee944eda2e2dae451f3e6847e8df87a8ce12792788baba329464d76c44e6d20d4d0a9eed41f69d7c70ac2f403b498c7d670f9708bdff80ec7accf54ef410dc90d2adb45ec5d1985c2a76ce8a7acc28ed78129f0091ab37223140f7e660a4e7a40f23a6fee83bc553a539f370d9fc0cb65267c349a3d15b1dbbd23ae06d7fa36ddb9eb4ede5a8af7eedf89a57d2c8ee67cedc2ac0efda65df96cb584ae8f8d05612b7bd0fa7bf3fbe5082f9671cf7c9cbcf2b0d9a9b4e88a9c80763d62a13d5e626ef78d9033639774b85b9a07408c171b9540fb340691f0f5e1ae5e1a81f43a21cdfb251b4d4c9b2b7f3cd573c2e6e298db9c1e326a6c8729507a58265001d1e6f09510769390e824778765d93a734c8848241e549d93e03fef9bce8bfce02914dda5800d2e750a891459f0e28e5cdffb2ef0b2d1aaa43552a8d2fd93cd12e82da181a53bce00ecd31b60b9ffe21a68884393e0f83e0e7a519f07d02f733aec3c4eff958bd4f7f17ce94ac46145238dd4ae88019098fa4ce4f7b0aac1e9a4607ac477d216a2f2c3c54dfd1240a933e133e90749d14f26f087adcb29a8c2a2f912237893742ede3233e355990e17a61c96b7bfdc4a7dd25c575928c37bfe4976ec82eb8204ee935025e2b099d980e99a65c4f73679c3b797970bca8c0419fe9275b47061804631149ee111ba432e97a7d4596643bb8b5483f697ad3aef264873cbbb2eca07873fe8bc86c3be3777f10ca77120ed9ad13b4717139bfc3b317845c6e8bdd64fd432fad08f10bd6fe3e378b932bcb71fcb8d613ee82e6c0a19aa7c4069236a6e77a84b018d4a428059380d4307b779a50859871a40d73a20f3e5b937e771169aea0f1ff5cdda37fbe32529a44b21408ca6c396e8dc323a6edce774d3ade8ccd430a0daa082bf4ef2222e2b2fdd31be421ea83ed2b5d81a939fb4356c4ff67237b3bc3a8e73db0d880e5c8b9eadb3035c49cd23480f2e6ec0d6e8ae50bd9fa62b1a4f5019298be2d9f8e2d48b6e3ab0dc3891f99d1770ca1c03689a6c468294a73d03fedc5942c275b524cb15df09eb27a0dbcfd5943acf0aa657ebb92ddf367cdfcd28ca9ead71aa56273a63b2b34b78344a8365584e265afcede5a5a14de122f0e29b8c1cb4259eece7131dbc92272ec4ec15e660a4f34d1fe634af2b58147ee0e051babe90c6d1ad1aab21a830c591814caa2948b39ec8422b9ec0a8412fd8b909b99e5c6daef86273464f27973313ac43c04e535c54e016d2ba79e391e5777a9ef063bce1ec90c3d6526646801af6be343f912a528be64bdf2e71e6b20dd41bcabf78c529bf720ea332ab4a461392f147f0e5022809836e4cd83893799a3e187ad6ea2038ff087b4995db00b47bd55f2bb8220ac7f016c6bf8108b622b07b35aa4416b4ad59edf55d4520ea129667166615a19ecbf281126192b618a98b3fbcdfcce1c5ad5ffefebc882ad928dc5c96a43428a7979ce4da55e3b3e415b4de8c1d26cfba510f49e011402278bbb9c4104ee6bdbee32746bbcba08e7f3a0d5fffc63c8685e46d92fb663e4525e758e32ca3b12194995059b9723e664779fc0db8bcef422c219ecbf5d2d12540a225e6eeb0415d42dd1c3f4e9b5452a573b1912880648c409b2f564e57ac150e2917876bd50ffe949af77dcf98e8251e50e1d4f7ed68ae49a0a3b0cc42bd36a37bee3e88e67e48311994c4d67f51a7a06151ffefff9dfe0b2ec9ea7b6eb4181990fdf0920437dc4487bbcebb17cd1a63b99325c5e68f3c4131c9bfadbb4965cd14171346aaf2e94c47a7a353c999acfa99f308bca938d59d0df287741af557c24b7c10386109e1a0d64dd368d2f11f466aa6f4c0a058ebafb587f7627e8e987398936afaa2f5b28c933ec2cab04a94159328b1e283f56d678a8b46377a7c1973771a33d3a9f133460250d0f3f46693a4921e2d761359d55a12cbfd5f9413049836ab91e8fc44ef8b6239a953ea835f07ac976259cfdaa72ccd305e47f4a57f0385c478e488a89a0585b8781f3cee9d51cf9f3c97bc717044f44ee8bfd4f16f7e29e4b927391f674c54a7e23b69fa2ee41ce843d4e91dec9d0bca82016f2517d8b0201e23f11092d15c45d7bfc3e5c1c02944b23c5bc94172010b98edd9c2757eebb14f8d603910d6087b69223311e4187d16cde0776f1c479477a3a4799a4971d3998c1f59dafd18b0c3a3d5d14c99c05ef27b739949ed1dd3d544c67c8268a928e6bd2f611a89c11425606ff56aaa9b076c613cf57c68cb7aa490c2eeb79d85b8feee32f0a368bda0d317714a0885d5974e64a875c27dffac83fafbeb56b45647fa5e1e11261803d34676224d046fe9bf1ef7f90803d206088c9208dc5b36314c7b6281b588cb28bfcfeb7c739929102fcfc2c1f31c04572affdea93015756cf38a17268f105ba1086a49cb2799537bc7a9c44728b11b32df7626aecba70f8be6fb74b6c0dd5fc22b977e252a894ec24ec7a2b8362e029de3b88a34432c5fdce5d0340d2db52fa6c50695d3c62b7c56c25647899a89fc4a2055de8dd799f727b8807efd64ea36459b03caaac2a8e1abdc4599a466f5a05acba395fb7ca6c08fc9ba3a665c0dec6be09523d1ff479b7b814ed8c125e5f5cdd612b82b377fb55516cca9dc360532847171e4bfc8ed4db00cf73597d42b3b48b29fafe969f7b2f331e0e7a32299163a0baf37547c5951a9daec76cf5e5fddca0e65e6dbc7026d698e20345fbba664ea3a86faa0c6c83ab2b4ea58982b44a03c7a9c3b5dbf48c6d646c4d85ff95855fa93475fa1e61bb704f84563c4fdd1fbd4e3fa552a0f7095108c739356eafd393a89bb15e16fd9347e9810e686b22ce03c796bb3db544769691eb38f56a59594883045d21e8d40437f4aa47ec9fa4889d4c0e7262fce8ebce8f9a7012feab720cb6fdb6cfd89a591ac42f8af181732eb083f50e1e900db67439a518c2fb8802abe541aca9c77db2e30006df4274373e30404af3dd843f42475c42d3434a0bc9946c34449230454e1b36d4dd2e26f2c33473fc4b3dba1477e8d2b7f910d9a6960c8971b7afdc5397bff2406b8a243c6d7bb58f125082207866e141ecb92d4d8cd2a4e8e2a9e28684fa7c8219edf7a1d7d2cde3be81c9e593d06460553feb18455be40893c0fabdb8b208627fee9b81cff55bc5082343b740116067d17f1bac44c5b12d672a47fd5a38a27be3d1a5b7217cd23ee909fa72ce904bc66959b7cedbcfc647d4d03d10c77b104ab00c09d356979d6fb1e488f2f1676d3beea2b3044c9261fde42799585a1c9a7a2e78b77266745374f3654e6eea0d03db76ae79ded873d2e509b146ea74b2e7fb6ca199985590fcfe77f30ec34473e061f714265cdbe2b84260b2165e3412fa93e15ec1956ddcafe0fc3da58b56d5f8c8fe44c117d97ffd2f51f2c8fc446d6667f09c3b7f5f8b0a4c68a5c0da3700f8f1df1b77751337e7b881c70c6b5585a79a2b70eb44860fc9e59fb132e1c77700af400a96742ae5aa51e0b4b4838ba25bfca33ac9aa54550dff9a259b67259c19d96415a00c8105da27135fe48a92779b1a3552dabe405876b7f22b383370018c5e0d655d3fcc1b3c033f57353e72511960aa3853525af57"),
        ("utf8_l0", "01800c7ff3e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982", "e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982"),
        ("utf8_l1", "7bb263edb369edcfb676bf583ff5c3fc994d4f46f9a3e1319a1e46f3c36879305a1e8ed607a3f5e1687b60b43d30da1e186d0fd0a83d0000", "e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982"),
        ("utf8_l6", "7bb263edb369edcfb676bf583ff5c3fc994d4f46f9a3fc51fe287f943fca1fe58ff247f9a3fc51fe289f467c00", "e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982"),
        ("utf8_l9", "7bb263edb369edcfb676bf583ff5c3fc994d4f46f9a3fc51fe287f943fca1fe58ff247f9a3fc51fe289f467c00", "e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982"),
        ("empty_l0", "010000ffff", ""),
        ("empty_l1", "0300", ""),
        ("empty_l6", "0300", ""),
        ("empty_l9", "0300", ""),
    ];
        for (name, ch, ph) in fixtures { check_inflate(name, ch, ph); }
        let zlib_fixtures: &[(&str, &str, &str)] = &[
        ("txt", "789ccb48cdc9c957c8c020cbf38b7252b830c54765476589910500caaadc29", "68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a"),
        ("allbytes", "789c6360646266616563e7e0e4e2e6e1e5e3171014121611151397909492969195935750545256515553d7d0d4d2d6d1d5d33730343236313533b7b0b4b2b6b1b5b37770747276717573f7f0f4f2f6f1f5f30f080c0a0e090d0b8f888c8a8e898d8b4f484c4a4e494d4bcfc8cccacec9cdcb2f282c2a2e292d2bafa8acaaaea9adab6f686c6a6e696d6befe8eceaeee9edeb9f3071d2e42953a74d9f3173d6ec3973e7cd5fb070d1e2254b972d5fb172d5ea356bd7addfb071d3e62d5bb76ddfb173d7ee3d7bf7ed3f70f0d0e123478f1d3f71f2d4e93367cf9dbf70f1d2e52b57af5dbf71f3d6ed3b77efdd7ff0f0d1e3274f9f3d7ff1f2d5eb376fdfbdfff0f1d3e72f5fbf7dfff1f3d7ef3f7ffffd6718f5ffa8ff47fd3feaff51ff8ffa7f04fa1f004138fc2e", "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff"),
        ("rand", "789c01b80b47f4390c8c7d7247342cd8100f2f6f770d65d670e58e0351d8ae8e4f6eac342fc231b7b08716eb3fc12896b96223177494287733c28ee8ba53bdb56b8824577d53ecc28a70a61c7510a1cd89216ca16cffcaea4987477e86dbccb97046fc2e18384e51d820c5c3ef80053a88ae3996de50e801865b3698654ebf5200a5fa0939b99d7a1d7b282bf8234041f35487d86c669fccbfe0e73d7e7320ad0a757003241e752210a924798ef86d43f27cf2d0613031dcb5d8d2ef1b321fcead377f6261e547d85d8eec7f26e23219072f7955d0f8f66dcd1e54c201c787e892d8f94f61976f1d1fa01d19f4501d295f232278ce3d7e1429d6a18568a07a87ca4399eaa12504ea33256d8743b2237dbd9150e09a04993544873b364f8b906baf6887fa801a2fd88d1601aa428652e2da0439264c12bd4bdc41159dba14b76b7f34b5d04f79535ad30c5baad27f885137c313f07166ebb39c74720c62cca88e238eb3cca90e3b855b871337deb0a0df3bc5618216df0064badc23a9a03f999ed1a7ce974162d7c2599acf009b926bdca4eee2e26df2562b91ab2f789e73654b0c177df325e9d463c4fdcc7c4b0236d9705aed197f3ee944eda2e2dae451f3e6847e8df87a8ce12792788baba329464d76c44e6d20d4d0a9eed41f69d7c70ac2f403b498c7d670f9708bdff80ec7accf54ef410dc90d2adb45ec5d1985c2a76ce8a7acc28ed78129f0091ab37223140f7e660a4e7a40f23a6fee83bc553a539f370d9fc0cb65267c349a3d15b1dbbd23ae06d7fa36ddb9eb4ede5a8af7eedf89a57d2c8ee67cedc2ac0efda65df96cb584ae8f8d05612b7bd0fa7bf3fbe5082f9671cf7c9cbcf2b0d9a9b4e88a9c80763d62a13d5e626ef78d9033639774b85b9a07408c171b9540fb340691f0f5e1ae5e1a81f43a21cdfb251b4d4c9b2b7f3cd573c2e6e298db9c1e326a6c8729507a58265001d1e6f09510769390e824778765d93a734c8848241e549d93e03fef9bce8bfce02914dda5800d2e750a891459f0e28e5cdffb2ef0b2d1aaa43552a8d2fd93cd12e82da181a53bce00ecd31b60b9ffe21a68884393e0f83e0e7a519f07d02f733aec3c4eff958bd4f7f17ce94ac46145238dd4ae88019098fa4ce4f7b0aac1e9a4607ac477d216a2f2c3c54dfd1240a933e133e90749d14f26f087adcb29a8c2a2f912237893742ede3233e355990e17a61c96b7bfdc4a7dd25c575928c37bfe4976ec82eb8204ee935025e2b099d980e99a65c4f73679c3b797970bca8c0419fe9275b47061804631149ee111ba432e97a7d4596643bb8b5483f697ad3aef264873cbbb2eca07873fe8bc86c3be3777f10ca77120ed9ad13b4717139bfc3b317845c6e8bdd64fd432fad08f10bd6fe3e378b932bcb71fcb8d613ee82e6c0a19aa7c4069236a6e77a84b018d4a428059380d4307b779a50859871a40d73a20f3e5b937e771169aea0f1ff5cdda37fbe32529a44b21408ca6c396e8dc323a6edce774d3ade8ccd430a0daa082bf4ef2222e2b2fdd31be421ea83ed2b5d81a939fb4356c4ff67237b3bc3a8e73db0d880e5c8b9eadb3035c49cd23480f2e6ec0d6e8ae50bd9fa62b1a4f5019298be2d9f8e2d48b6e3ab0dc3891f99d1770ca1c03689a6c468294a73d03fedc5942c275b524cb15df09eb27a0dbcfd5943acf0aa657ebb92ddf367cdfcd28ca9ead71aa56273a63b2b34b78344a8365584e265afcede5a5a14de122f0e29b8c1cb4259eece7131dbc92272ec4ec15e660a4f34d1fe634af2b58147ee0e051babe90c6d1ad1aab21a830c591814caa2948b39ec8422b9ec0a8412fd8b909b99e5c6daef86273464f27973313ac43c04e535c54e016d2ba79e391e5777a9ef063bce1ec90c3d6526646801af6be343f912a528be64bdf2e71e6b20dd41bcabf78c529bf720ea332ab4a461392f147f0e5022809836e4cd83893799a3e187ad6ea2038ff087b4995db00b47bd55f2bb8220ac7f016c6bf8108b622b07b35aa4416b4ad59edf55d4520ea129667166615a19ecbf281126192b618a98b3fbcdfcce1c5ad5ffefebc882ad928dc5c96a43428a7979ce4da55e3b3e415b4de8c1d26cfba510f49e011402278bbb9c4104ee6bdbee32746bbcba08e7f3a0d5fffc63c8685e46d92fb663e4525e758e32ca3b12194995059b9723e664779fc0db8bcef422c219ecbf5d2d12540a225e6eeb0415d42dd1c3f4e9b5452a573b1912880648c409b2f564e57ac150e2917876bd50ffe949af77dcf98e8251e50e1d4f7ed68ae49a0a3b0cc42bd36a37bee3e88e67e48311994c4d67f51a7a06151ffefff9dfe0b2ec9ea7b6eb4181990fdf0920437dc4487bbcebb17cd1a63b99325c5e68f3c4131c9bfadbb4965cd14171346aaf2e94c47a7a353c999acfa99f308bca938d59d0df287741af557c24b7c10386109e1a0d64dd368d2f11f466aa6f4c0a058ebafb587f7627e8e987398936afaa2f5b28c933ec2cab04a94159328b1e283f56d678a8b46377a7c1973771a33d3a9f133460250d0f3f46693a4921e2d761359d55a12cbfd5f9413049836ab91e8fc44ef8b6239a953ea835f07ac976259cfdaa72ccd305e47f4a57f0385c478e488a89a0585b8781f3cee9d51cf9f3c97bc717044f44ee8bfd4f16f7e29e4b927391f674c54a7e23b69fa2ee41ce843d4e91dec9d0bca82016f2517d8b0201e23f11092d15c45d7bfc3e5c1c02944b23c5bc94172010b98edd9c2757eebb14f8d603910d6087b69223311e4187d16cde0776f1c479477a3a4799a4971d3998c1f59dafd18b0c3a3d5d14c99c05ef27b739949ed1dd3d544c67c8268a928e6bd2f611a89c11425606ff56aaa9b076c613cf57c68cb7aa490c2eeb79d85b8feee32f0a368bda0d317714a0885d5974e64a875c27dffac83fafbeb56b45647fa5e1e11261803d34676224d046fe9bf1ef7f90803d206088c9208dc5b36314c7b6281b588cb28bfcfeb7c739929102fcfc2c1f31c04572affdea93015756cf38a17268f105ba1086a49cb2799537bc7a9c44728b11b32df7626aecba70f8be6fb74b6c0dd5fc22b977e252a894ec24ec7a2b8362e029de3b88a34432c5fdce5d0340d2db52fa6c50695d3c62b7c56c25647899a89fc4a2055de8dd799f727b8807efd64ea36459b03caaac2a8e1abdc4599a466f5a05acba395fb7ca6c08fc9ba3a665c0dec6be09523d1ff479b7b814ed8c125e5f5cdd612b82b377fb55516cca9dc360532847171e4bfc8ed4db00cf73597d42b3b48b29fafe969f7b2f331e0e7a32299163a0baf37547c5951a9daec76cf5e5fddca0e65e6dbc7026d698e20345fbba664ea3a86faa0c6c83ab2b4ea58982b44a03c7a9c3b5dbf48c6d646c4d85ff95855fa93475fa1e61bb704f84563c4fdd1fbd4e3fa552a0f7095108c739356eafd393a89bb15e16fd9347e9810e686b22ce03c796bb3db544769691eb38f56a59594883045d21e8d40437f4aa47ec9fa4889d4c0e7262fce8ebce8f9a7012feab720cb6fdb6cfd89a591ac42f8af181732eb083f50e1e900db67439a518c2fb8802abe541aca9c77db2e30006df4274373e30404af3dd843f42475c42d3434a0bc9946c34449230454e1b36d4dd2e26f2c33473fc4b3dba1477e8d2b7f910d9a6960c8971b7afdc5397bff2406b8a243c6d7bb58f125082207866e141ecb92d4d8cd2a4e8e2a9e28684fa7c8219edf7a1d7d2cde3be81c9e593d06460553feb18455be40893c0fabdb8b208627fee9b81cff55bc5082343b740116067d17f1bac44c5b12d672a47fd5a38a27be3d1a5b7217cd23ee909fa72ce904bc66959b7cedbcfc647d4d03d10c77b104ab00c09d356979d6fb1e488f2f1676d3beea2b3044c9261fde42799585a1c9a7a2e78b77266745374f3654e6eea0d03db76ae79ded873d2e509b146ea74b2e7fb6ca199985590fcfe77f30ec34473e061f714265cdbe2b84260b2165e3412fa93e15ec1956ddcafe0fc3da58b56d5f8c8fe44c117d97ffd2f51f2c8fc446d6667f09c3b7f5f8b0a4c68a5c0da3700f8f1df1b77751337e7b881c70c6b5585a79a2b70eb44860fc9e59fb132e1c77700af400a96742ae5aa51e0b4b4838ba25bfca33ac9aa54550dff9a259b67259c19d96415a00c8105da27135fe48a92779b1a3552dabe405876b7f22b383370018c5e0d655d3fcc1b3c033f57353e72511960aa3853525af57e116e9c7", "390c8c7d7247342cd8100f2f6f770d65d670e58e0351d8ae8e4f6eac342fc231b7b08716eb3fc12896b96223177494287733c28ee8ba53bdb56b8824577d53ecc28a70a61c7510a1cd89216ca16cffcaea4987477e86dbccb97046fc2e18384e51d820c5c3ef80053a88ae3996de50e801865b3698654ebf5200a5fa0939b99d7a1d7b282bf8234041f35487d86c669fccbfe0e73d7e7320ad0a757003241e752210a924798ef86d43f27cf2d0613031dcb5d8d2ef1b321fcead377f6261e547d85d8eec7f26e23219072f7955d0f8f66dcd1e54c201c787e892d8f94f61976f1d1fa01d19f4501d295f232278ce3d7e1429d6a18568a07a87ca4399eaa12504ea33256d8743b2237dbd9150e09a04993544873b364f8b906baf6887fa801a2fd88d1601aa428652e2da0439264c12bd4bdc41159dba14b76b7f34b5d04f79535ad30c5baad27f885137c313f07166ebb39c74720c62cca88e238eb3cca90e3b855b871337deb0a0df3bc5618216df0064badc23a9a03f999ed1a7ce974162d7c2599acf009b926bdca4eee2e26df2562b91ab2f789e73654b0c177df325e9d463c4fdcc7c4b0236d9705aed197f3ee944eda2e2dae451f3e6847e8df87a8ce12792788baba329464d76c44e6d20d4d0a9eed41f69d7c70ac2f403b498c7d670f9708bdff80ec7accf54ef410dc90d2adb45ec5d1985c2a76ce8a7acc28ed78129f0091ab37223140f7e660a4e7a40f23a6fee83bc553a539f370d9fc0cb65267c349a3d15b1dbbd23ae06d7fa36ddb9eb4ede5a8af7eedf89a57d2c8ee67cedc2ac0efda65df96cb584ae8f8d05612b7bd0fa7bf3fbe5082f9671cf7c9cbcf2b0d9a9b4e88a9c80763d62a13d5e626ef78d9033639774b85b9a07408c171b9540fb340691f0f5e1ae5e1a81f43a21cdfb251b4d4c9b2b7f3cd573c2e6e298db9c1e326a6c8729507a58265001d1e6f09510769390e824778765d93a734c8848241e549d93e03fef9bce8bfce02914dda5800d2e750a891459f0e28e5cdffb2ef0b2d1aaa43552a8d2fd93cd12e82da181a53bce00ecd31b60b9ffe21a68884393e0f83e0e7a519f07d02f733aec3c4eff958bd4f7f17ce94ac46145238dd4ae88019098fa4ce4f7b0aac1e9a4607ac477d216a2f2c3c54dfd1240a933e133e90749d14f26f087adcb29a8c2a2f912237893742ede3233e355990e17a61c96b7bfdc4a7dd25c575928c37bfe4976ec82eb8204ee935025e2b099d980e99a65c4f73679c3b797970bca8c0419fe9275b47061804631149ee111ba432e97a7d4596643bb8b5483f697ad3aef264873cbbb2eca07873fe8bc86c3be3777f10ca77120ed9ad13b4717139bfc3b317845c6e8bdd64fd432fad08f10bd6fe3e378b932bcb71fcb8d613ee82e6c0a19aa7c4069236a6e77a84b018d4a428059380d4307b779a50859871a40d73a20f3e5b937e771169aea0f1ff5cdda37fbe32529a44b21408ca6c396e8dc323a6edce774d3ade8ccd430a0daa082bf4ef2222e2b2fdd31be421ea83ed2b5d81a939fb4356c4ff67237b3bc3a8e73db0d880e5c8b9eadb3035c49cd23480f2e6ec0d6e8ae50bd9fa62b1a4f5019298be2d9f8e2d48b6e3ab0dc3891f99d1770ca1c03689a6c468294a73d03fedc5942c275b524cb15df09eb27a0dbcfd5943acf0aa657ebb92ddf367cdfcd28ca9ead71aa56273a63b2b34b78344a8365584e265afcede5a5a14de122f0e29b8c1cb4259eece7131dbc92272ec4ec15e660a4f34d1fe634af2b58147ee0e051babe90c6d1ad1aab21a830c591814caa2948b39ec8422b9ec0a8412fd8b909b99e5c6daef86273464f27973313ac43c04e535c54e016d2ba79e391e5777a9ef063bce1ec90c3d6526646801af6be343f912a528be64bdf2e71e6b20dd41bcabf78c529bf720ea332ab4a461392f147f0e5022809836e4cd83893799a3e187ad6ea2038ff087b4995db00b47bd55f2bb8220ac7f016c6bf8108b622b07b35aa4416b4ad59edf55d4520ea129667166615a19ecbf281126192b618a98b3fbcdfcce1c5ad5ffefebc882ad928dc5c96a43428a7979ce4da55e3b3e415b4de8c1d26cfba510f49e011402278bbb9c4104ee6bdbee32746bbcba08e7f3a0d5fffc63c8685e46d92fb663e4525e758e32ca3b12194995059b9723e664779fc0db8bcef422c219ecbf5d2d12540a225e6eeb0415d42dd1c3f4e9b5452a573b1912880648c409b2f564e57ac150e2917876bd50ffe949af77dcf98e8251e50e1d4f7ed68ae49a0a3b0cc42bd36a37bee3e88e67e48311994c4d67f51a7a06151ffefff9dfe0b2ec9ea7b6eb4181990fdf0920437dc4487bbcebb17cd1a63b99325c5e68f3c4131c9bfadbb4965cd14171346aaf2e94c47a7a353c999acfa99f308bca938d59d0df287741af557c24b7c10386109e1a0d64dd368d2f11f466aa6f4c0a058ebafb587f7627e8e987398936afaa2f5b28c933ec2cab04a94159328b1e283f56d678a8b46377a7c1973771a33d3a9f133460250d0f3f46693a4921e2d761359d55a12cbfd5f9413049836ab91e8fc44ef8b6239a953ea835f07ac976259cfdaa72ccd305e47f4a57f0385c478e488a89a0585b8781f3cee9d51cf9f3c97bc717044f44ee8bfd4f16f7e29e4b927391f674c54a7e23b69fa2ee41ce843d4e91dec9d0bca82016f2517d8b0201e23f11092d15c45d7bfc3e5c1c02944b23c5bc94172010b98edd9c2757eebb14f8d603910d6087b69223311e4187d16cde0776f1c479477a3a4799a4971d3998c1f59dafd18b0c3a3d5d14c99c05ef27b739949ed1dd3d544c67c8268a928e6bd2f611a89c11425606ff56aaa9b076c613cf57c68cb7aa490c2eeb79d85b8feee32f0a368bda0d317714a0885d5974e64a875c27dffac83fafbeb56b45647fa5e1e11261803d34676224d046fe9bf1ef7f90803d206088c9208dc5b36314c7b6281b588cb28bfcfeb7c739929102fcfc2c1f31c04572affdea93015756cf38a17268f105ba1086a49cb2799537bc7a9c44728b11b32df7626aecba70f8be6fb74b6c0dd5fc22b977e252a894ec24ec7a2b8362e029de3b88a34432c5fdce5d0340d2db52fa6c50695d3c62b7c56c25647899a89fc4a2055de8dd799f727b8807efd64ea36459b03caaac2a8e1abdc4599a466f5a05acba395fb7ca6c08fc9ba3a665c0dec6be09523d1ff479b7b814ed8c125e5f5cdd612b82b377fb55516cca9dc360532847171e4bfc8ed4db00cf73597d42b3b48b29fafe969f7b2f331e0e7a32299163a0baf37547c5951a9daec76cf5e5fddca0e65e6dbc7026d698e20345fbba664ea3a86faa0c6c83ab2b4ea58982b44a03c7a9c3b5dbf48c6d646c4d85ff95855fa93475fa1e61bb704f84563c4fdd1fbd4e3fa552a0f7095108c739356eafd393a89bb15e16fd9347e9810e686b22ce03c796bb3db544769691eb38f56a59594883045d21e8d40437f4aa47ec9fa4889d4c0e7262fce8ebce8f9a7012feab720cb6fdb6cfd89a591ac42f8af181732eb083f50e1e900db67439a518c2fb8802abe541aca9c77db2e30006df4274373e30404af3dd843f42475c42d3434a0bc9946c34449230454e1b36d4dd2e26f2c33473fc4b3dba1477e8d2b7f910d9a6960c8971b7afdc5397bff2406b8a243c6d7bb58f125082207866e141ecb92d4d8cd2a4e8e2a9e28684fa7c8219edf7a1d7d2cde3be81c9e593d06460553feb18455be40893c0fabdb8b208627fee9b81cff55bc5082343b740116067d17f1bac44c5b12d672a47fd5a38a27be3d1a5b7217cd23ee909fa72ce904bc66959b7cedbcfc647d4d03d10c77b104ab00c09d356979d6fb1e488f2f1676d3beea2b3044c9261fde42799585a1c9a7a2e78b77266745374f3654e6eea0d03db76ae79ded873d2e509b146ea74b2e7fb6ca199985590fcfe77f30ec34473e061f714265cdbe2b84260b2165e3412fa93e15ec1956ddcafe0fc3da58b56d5f8c8fe44c117d97ffd2f51f2c8fc446d6667f09c3b7f5f8b0a4c68a5c0da3700f8f1df1b77751337e7b881c70c6b5585a79a2b70eb44860fc9e59fb132e1c77700af400a96742ae5aa51e0b4b4838ba25bfca33ac9aa54550dff9a259b67259c19d96415a00c8105da27135fe48a92779b1a3552dabe405876b7f22b383370018c5e0d655d3fcc1b3c033f57353e72511960aa3853525af57"),
        ("utf8", "789c7bb263edb369edcfb676bf583ff5c3fc994d4f46f9a3fc51fe287f943fca1fe58ff247f9a3fc51fe289f467c00f6c1d0b9", "e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982"),
        ("empty", "789c030000000001", ""),
    ];
        for (name, zh, ph) in zlib_fixtures {
            let out = pure_zlib_decompress(&unhex(zh), 64 * 1024 * 1024).unwrap();
            assert_eq!(out, unhex(ph), "zlib fixture {name}");
        }
        let gzip_fixtures: &[(&str, &str, &str)] = &[
        ("txt", "1f8b08080000000002ff6e616d652e74787400cb48cdc9c957c8c020cbf38b7252b83246654765c9920500f24f465358020000", "68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a68656c6c6f2068656c6c6f2068656c6c6f2068656c6c6f20776f726c640a"),
        ("allbytes", "1f8b08080000000002ff6e616d652e747874006360646266616563e7e0e4e2e6e1e5e3171014121611151397909492969195935750545256515553d7d0d4d2d6d1d5d33730343236313533b7b0b4b2b6b1b5b37770747276717573f7f0f4f2f6f1f5f30f080c0a0e090d0b8f888c8a8e898d8b4f484c4a4e494d4bcfc8cccacec9cdcb2f282c2a2e292d2bafa8acaaaea9adab6f686c6a6e696d6befe8eceaeee9edeb9f3071d2e42953a74d9f3173d6ec3973e7cd5fb070d1e2254b972d5fb172d5ea356bd7addfb071d3e62d5bb76ddfb173d7ee3d7bf7ed3f70f0d0e123478f1d3f71f2d4e93367cf9dbf70f1d2e52b57af5dbf71f3d6ed3b77efdd7ff0f0d1e3274f9f3d7ff1f2d5eb376fdfbdfff0f1d3e72f5fbf7dfff1f3d7ef3f7ffffd6718f5ffa8ff47fd3feaff51ff8ffa7f04fa1f0058dd5e9f00080000", "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff"),
        ("rand", "1f8b08080000000002ff6e616d652e7478740001b80b47f4390c8c7d7247342cd8100f2f6f770d65d670e58e0351d8ae8e4f6eac342fc231b7b08716eb3fc12896b96223177494287733c28ee8ba53bdb56b8824577d53ecc28a70a61c7510a1cd89216ca16cffcaea4987477e86dbccb97046fc2e18384e51d820c5c3ef80053a88ae3996de50e801865b3698654ebf5200a5fa0939b99d7a1d7b282bf8234041f35487d86c669fccbfe0e73d7e7320ad0a757003241e752210a924798ef86d43f27cf2d0613031dcb5d8d2ef1b321fcead377f6261e547d85d8eec7f26e23219072f7955d0f8f66dcd1e54c201c787e892d8f94f61976f1d1fa01d19f4501d295f232278ce3d7e1429d6a18568a07a87ca4399eaa12504ea33256d8743b2237dbd9150e09a04993544873b364f8b906baf6887fa801a2fd88d1601aa428652e2da0439264c12bd4bdc41159dba14b76b7f34b5d04f79535ad30c5baad27f885137c313f07166ebb39c74720c62cca88e238eb3cca90e3b855b871337deb0a0df3bc5618216df0064badc23a9a03f999ed1a7ce974162d7c2599acf009b926bdca4eee2e26df2562b91ab2f789e73654b0c177df325e9d463c4fdcc7c4b0236d9705aed197f3ee944eda2e2dae451f3e6847e8df87a8ce12792788baba329464d76c44e6d20d4d0a9eed41f69d7c70ac2f403b498c7d670f9708bdff80ec7accf54ef410dc90d2adb45ec5d1985c2a76ce8a7acc28ed78129f0091ab37223140f7e660a4e7a40f23a6fee83bc553a539f370d9fc0cb65267c349a3d15b1dbbd23ae06d7fa36ddb9eb4ede5a8af7eedf89a57d2c8ee67cedc2ac0efda65df96cb584ae8f8d05612b7bd0fa7bf3fbe5082f9671cf7c9cbcf2b0d9a9b4e88a9c80763d62a13d5e626ef78d9033639774b85b9a07408c171b9540fb340691f0f5e1ae5e1a81f43a21cdfb251b4d4c9b2b7f3cd573c2e6e298db9c1e326a6c8729507a58265001d1e6f09510769390e824778765d93a734c8848241e549d93e03fef9bce8bfce02914dda5800d2e750a891459f0e28e5cdffb2ef0b2d1aaa43552a8d2fd93cd12e82da181a53bce00ecd31b60b9ffe21a68884393e0f83e0e7a519f07d02f733aec3c4eff958bd4f7f17ce94ac46145238dd4ae88019098fa4ce4f7b0aac1e9a4607ac477d216a2f2c3c54dfd1240a933e133e90749d14f26f087adcb29a8c2a2f912237893742ede3233e355990e17a61c96b7bfdc4a7dd25c575928c37bfe4976ec82eb8204ee935025e2b099d980e99a65c4f73679c3b797970bca8c0419fe9275b47061804631149ee111ba432e97a7d4596643bb8b5483f697ad3aef264873cbbb2eca07873fe8bc86c3be3777f10ca77120ed9ad13b4717139bfc3b317845c6e8bdd64fd432fad08f10bd6fe3e378b932bcb71fcb8d613ee82e6c0a19aa7c4069236a6e77a84b018d4a428059380d4307b779a50859871a40d73a20f3e5b937e771169aea0f1ff5cdda37fbe32529a44b21408ca6c396e8dc323a6edce774d3ade8ccd430a0daa082bf4ef2222e2b2fdd31be421ea83ed2b5d81a939fb4356c4ff67237b3bc3a8e73db0d880e5c8b9eadb3035c49cd23480f2e6ec0d6e8ae50bd9fa62b1a4f5019298be2d9f8e2d48b6e3ab0dc3891f99d1770ca1c03689a6c468294a73d03fedc5942c275b524cb15df09eb27a0dbcfd5943acf0aa657ebb92ddf367cdfcd28ca9ead71aa56273a63b2b34b78344a8365584e265afcede5a5a14de122f0e29b8c1cb4259eece7131dbc92272ec4ec15e660a4f34d1fe634af2b58147ee0e051babe90c6d1ad1aab21a830c591814caa2948b39ec8422b9ec0a8412fd8b909b99e5c6daef86273464f27973313ac43c04e535c54e016d2ba79e391e5777a9ef063bce1ec90c3d6526646801af6be343f912a528be64bdf2e71e6b20dd41bcabf78c529bf720ea332ab4a461392f147f0e5022809836e4cd83893799a3e187ad6ea2038ff087b4995db00b47bd55f2bb8220ac7f016c6bf8108b622b07b35aa4416b4ad59edf55d4520ea129667166615a19ecbf281126192b618a98b3fbcdfcce1c5ad5ffefebc882ad928dc5c96a43428a7979ce4da55e3b3e415b4de8c1d26cfba510f49e011402278bbb9c4104ee6bdbee32746bbcba08e7f3a0d5fffc63c8685e46d92fb663e4525e758e32ca3b12194995059b9723e664779fc0db8bcef422c219ecbf5d2d12540a225e6eeb0415d42dd1c3f4e9b5452a573b1912880648c409b2f564e57ac150e2917876bd50ffe949af77dcf98e8251e50e1d4f7ed68ae49a0a3b0cc42bd36a37bee3e88e67e48311994c4d67f51a7a06151ffefff9dfe0b2ec9ea7b6eb4181990fdf0920437dc4487bbcebb17cd1a63b99325c5e68f3c4131c9bfadbb4965cd14171346aaf2e94c47a7a353c999acfa99f308bca938d59d0df287741af557c24b7c10386109e1a0d64dd368d2f11f466aa6f4c0a058ebafb587f7627e8e987398936afaa2f5b28c933ec2cab04a94159328b1e283f56d678a8b46377a7c1973771a33d3a9f133460250d0f3f46693a4921e2d761359d55a12cbfd5f9413049836ab91e8fc44ef8b6239a953ea835f07ac976259cfdaa72ccd305e47f4a57f0385c478e488a89a0585b8781f3cee9d51cf9f3c97bc717044f44ee8bfd4f16f7e29e4b927391f674c54a7e23b69fa2ee41ce843d4e91dec9d0bca82016f2517d8b0201e23f11092d15c45d7bfc3e5c1c02944b23c5bc94172010b98edd9c2757eebb14f8d603910d6087b69223311e4187d16cde0776f1c479477a3a4799a4971d3998c1f59dafd18b0c3a3d5d14c99c05ef27b739949ed1dd3d544c67c8268a928e6bd2f611a89c11425606ff56aaa9b076c613cf57c68cb7aa490c2eeb79d85b8feee32f0a368bda0d317714a0885d5974e64a875c27dffac83fafbeb56b45647fa5e1e11261803d34676224d046fe9bf1ef7f90803d206088c9208dc5b36314c7b6281b588cb28bfcfeb7c739929102fcfc2c1f31c04572affdea93015756cf38a17268f105ba1086a49cb2799537bc7a9c44728b11b32df7626aecba70f8be6fb74b6c0dd5fc22b977e252a894ec24ec7a2b8362e029de3b88a34432c5fdce5d0340d2db52fa6c50695d3c62b7c56c25647899a89fc4a2055de8dd799f727b8807efd64ea36459b03caaac2a8e1abdc4599a466f5a05acba395fb7ca6c08fc9ba3a665c0dec6be09523d1ff479b7b814ed8c125e5f5cdd612b82b377fb55516cca9dc360532847171e4bfc8ed4db00cf73597d42b3b48b29fafe969f7b2f331e0e7a32299163a0baf37547c5951a9daec76cf5e5fddca0e65e6dbc7026d698e20345fbba664ea3a86faa0c6c83ab2b4ea58982b44a03c7a9c3b5dbf48c6d646c4d85ff95855fa93475fa1e61bb704f84563c4fdd1fbd4e3fa552a0f7095108c739356eafd393a89bb15e16fd9347e9810e686b22ce03c796bb3db544769691eb38f56a59594883045d21e8d40437f4aa47ec9fa4889d4c0e7262fce8ebce8f9a7012feab720cb6fdb6cfd89a591ac42f8af181732eb083f50e1e900db67439a518c2fb8802abe541aca9c77db2e30006df4274373e30404af3dd843f42475c42d3434a0bc9946c34449230454e1b36d4dd2e26f2c33473fc4b3dba1477e8d2b7f910d9a6960c8971b7afdc5397bff2406b8a243c6d7bb58f125082207866e141ecb92d4d8cd2a4e8e2a9e28684fa7c8219edf7a1d7d2cde3be81c9e593d06460553feb18455be40893c0fabdb8b208627fee9b81cff55bc5082343b740116067d17f1bac44c5b12d672a47fd5a38a27be3d1a5b7217cd23ee909fa72ce904bc66959b7cedbcfc647d4d03d10c77b104ab00c09d356979d6fb1e488f2f1676d3beea2b3044c9261fde42799585a1c9a7a2e78b77266745374f3654e6eea0d03db76ae79ded873d2e509b146ea74b2e7fb6ca199985590fcfe77f30ec34473e061f714265cdbe2b84260b2165e3412fa93e15ec1956ddcafe0fc3da58b56d5f8c8fe44c117d97ffd2f51f2c8fc446d6667f09c3b7f5f8b0a4c68a5c0da3700f8f1df1b77751337e7b881c70c6b5585a79a2b70eb44860fc9e59fb132e1c77700af400a96742ae5aa51e0b4b4838ba25bfca33ac9aa54550dff9a259b67259c19d96415a00c8105da27135fe48a92779b1a3552dabe405876b7f22b383370018c5e0d655d3fcc1b3c033f57353e72511960aa3853525af5763bb1026b80b0000", "390c8c7d7247342cd8100f2f6f770d65d670e58e0351d8ae8e4f6eac342fc231b7b08716eb3fc12896b96223177494287733c28ee8ba53bdb56b8824577d53ecc28a70a61c7510a1cd89216ca16cffcaea4987477e86dbccb97046fc2e18384e51d820c5c3ef80053a88ae3996de50e801865b3698654ebf5200a5fa0939b99d7a1d7b282bf8234041f35487d86c669fccbfe0e73d7e7320ad0a757003241e752210a924798ef86d43f27cf2d0613031dcb5d8d2ef1b321fcead377f6261e547d85d8eec7f26e23219072f7955d0f8f66dcd1e54c201c787e892d8f94f61976f1d1fa01d19f4501d295f232278ce3d7e1429d6a18568a07a87ca4399eaa12504ea33256d8743b2237dbd9150e09a04993544873b364f8b906baf6887fa801a2fd88d1601aa428652e2da0439264c12bd4bdc41159dba14b76b7f34b5d04f79535ad30c5baad27f885137c313f07166ebb39c74720c62cca88e238eb3cca90e3b855b871337deb0a0df3bc5618216df0064badc23a9a03f999ed1a7ce974162d7c2599acf009b926bdca4eee2e26df2562b91ab2f789e73654b0c177df325e9d463c4fdcc7c4b0236d9705aed197f3ee944eda2e2dae451f3e6847e8df87a8ce12792788baba329464d76c44e6d20d4d0a9eed41f69d7c70ac2f403b498c7d670f9708bdff80ec7accf54ef410dc90d2adb45ec5d1985c2a76ce8a7acc28ed78129f0091ab37223140f7e660a4e7a40f23a6fee83bc553a539f370d9fc0cb65267c349a3d15b1dbbd23ae06d7fa36ddb9eb4ede5a8af7eedf89a57d2c8ee67cedc2ac0efda65df96cb584ae8f8d05612b7bd0fa7bf3fbe5082f9671cf7c9cbcf2b0d9a9b4e88a9c80763d62a13d5e626ef78d9033639774b85b9a07408c171b9540fb340691f0f5e1ae5e1a81f43a21cdfb251b4d4c9b2b7f3cd573c2e6e298db9c1e326a6c8729507a58265001d1e6f09510769390e824778765d93a734c8848241e549d93e03fef9bce8bfce02914dda5800d2e750a891459f0e28e5cdffb2ef0b2d1aaa43552a8d2fd93cd12e82da181a53bce00ecd31b60b9ffe21a68884393e0f83e0e7a519f07d02f733aec3c4eff958bd4f7f17ce94ac46145238dd4ae88019098fa4ce4f7b0aac1e9a4607ac477d216a2f2c3c54dfd1240a933e133e90749d14f26f087adcb29a8c2a2f912237893742ede3233e355990e17a61c96b7bfdc4a7dd25c575928c37bfe4976ec82eb8204ee935025e2b099d980e99a65c4f73679c3b797970bca8c0419fe9275b47061804631149ee111ba432e97a7d4596643bb8b5483f697ad3aef264873cbbb2eca07873fe8bc86c3be3777f10ca77120ed9ad13b4717139bfc3b317845c6e8bdd64fd432fad08f10bd6fe3e378b932bcb71fcb8d613ee82e6c0a19aa7c4069236a6e77a84b018d4a428059380d4307b779a50859871a40d73a20f3e5b937e771169aea0f1ff5cdda37fbe32529a44b21408ca6c396e8dc323a6edce774d3ade8ccd430a0daa082bf4ef2222e2b2fdd31be421ea83ed2b5d81a939fb4356c4ff67237b3bc3a8e73db0d880e5c8b9eadb3035c49cd23480f2e6ec0d6e8ae50bd9fa62b1a4f5019298be2d9f8e2d48b6e3ab0dc3891f99d1770ca1c03689a6c468294a73d03fedc5942c275b524cb15df09eb27a0dbcfd5943acf0aa657ebb92ddf367cdfcd28ca9ead71aa56273a63b2b34b78344a8365584e265afcede5a5a14de122f0e29b8c1cb4259eece7131dbc92272ec4ec15e660a4f34d1fe634af2b58147ee0e051babe90c6d1ad1aab21a830c591814caa2948b39ec8422b9ec0a8412fd8b909b99e5c6daef86273464f27973313ac43c04e535c54e016d2ba79e391e5777a9ef063bce1ec90c3d6526646801af6be343f912a528be64bdf2e71e6b20dd41bcabf78c529bf720ea332ab4a461392f147f0e5022809836e4cd83893799a3e187ad6ea2038ff087b4995db00b47bd55f2bb8220ac7f016c6bf8108b622b07b35aa4416b4ad59edf55d4520ea129667166615a19ecbf281126192b618a98b3fbcdfcce1c5ad5ffefebc882ad928dc5c96a43428a7979ce4da55e3b3e415b4de8c1d26cfba510f49e011402278bbb9c4104ee6bdbee32746bbcba08e7f3a0d5fffc63c8685e46d92fb663e4525e758e32ca3b12194995059b9723e664779fc0db8bcef422c219ecbf5d2d12540a225e6eeb0415d42dd1c3f4e9b5452a573b1912880648c409b2f564e57ac150e2917876bd50ffe949af77dcf98e8251e50e1d4f7ed68ae49a0a3b0cc42bd36a37bee3e88e67e48311994c4d67f51a7a06151ffefff9dfe0b2ec9ea7b6eb4181990fdf0920437dc4487bbcebb17cd1a63b99325c5e68f3c4131c9bfadbb4965cd14171346aaf2e94c47a7a353c999acfa99f308bca938d59d0df287741af557c24b7c10386109e1a0d64dd368d2f11f466aa6f4c0a058ebafb587f7627e8e987398936afaa2f5b28c933ec2cab04a94159328b1e283f56d678a8b46377a7c1973771a33d3a9f133460250d0f3f46693a4921e2d761359d55a12cbfd5f9413049836ab91e8fc44ef8b6239a953ea835f07ac976259cfdaa72ccd305e47f4a57f0385c478e488a89a0585b8781f3cee9d51cf9f3c97bc717044f44ee8bfd4f16f7e29e4b927391f674c54a7e23b69fa2ee41ce843d4e91dec9d0bca82016f2517d8b0201e23f11092d15c45d7bfc3e5c1c02944b23c5bc94172010b98edd9c2757eebb14f8d603910d6087b69223311e4187d16cde0776f1c479477a3a4799a4971d3998c1f59dafd18b0c3a3d5d14c99c05ef27b739949ed1dd3d544c67c8268a928e6bd2f611a89c11425606ff56aaa9b076c613cf57c68cb7aa490c2eeb79d85b8feee32f0a368bda0d317714a0885d5974e64a875c27dffac83fafbeb56b45647fa5e1e11261803d34676224d046fe9bf1ef7f90803d206088c9208dc5b36314c7b6281b588cb28bfcfeb7c739929102fcfc2c1f31c04572affdea93015756cf38a17268f105ba1086a49cb2799537bc7a9c44728b11b32df7626aecba70f8be6fb74b6c0dd5fc22b977e252a894ec24ec7a2b8362e029de3b88a34432c5fdce5d0340d2db52fa6c50695d3c62b7c56c25647899a89fc4a2055de8dd799f727b8807efd64ea36459b03caaac2a8e1abdc4599a466f5a05acba395fb7ca6c08fc9ba3a665c0dec6be09523d1ff479b7b814ed8c125e5f5cdd612b82b377fb55516cca9dc360532847171e4bfc8ed4db00cf73597d42b3b48b29fafe969f7b2f331e0e7a32299163a0baf37547c5951a9daec76cf5e5fddca0e65e6dbc7026d698e20345fbba664ea3a86faa0c6c83ab2b4ea58982b44a03c7a9c3b5dbf48c6d646c4d85ff95855fa93475fa1e61bb704f84563c4fdd1fbd4e3fa552a0f7095108c739356eafd393a89bb15e16fd9347e9810e686b22ce03c796bb3db544769691eb38f56a59594883045d21e8d40437f4aa47ec9fa4889d4c0e7262fce8ebce8f9a7012feab720cb6fdb6cfd89a591ac42f8af181732eb083f50e1e900db67439a518c2fb8802abe541aca9c77db2e30006df4274373e30404af3dd843f42475c42d3434a0bc9946c34449230454e1b36d4dd2e26f2c33473fc4b3dba1477e8d2b7f910d9a6960c8971b7afdc5397bff2406b8a243c6d7bb58f125082207866e141ecb92d4d8cd2a4e8e2a9e28684fa7c8219edf7a1d7d2cde3be81c9e593d06460553feb18455be40893c0fabdb8b208627fee9b81cff55bc5082343b740116067d17f1bac44c5b12d672a47fd5a38a27be3d1a5b7217cd23ee909fa72ce904bc66959b7cedbcfc647d4d03d10c77b104ab00c09d356979d6fb1e488f2f1676d3beea2b3044c9261fde42799585a1c9a7a2e78b77266745374f3654e6eea0d03db76ae79ded873d2e509b146ea74b2e7fb6ca199985590fcfe77f30ec34473e061f714265cdbe2b84260b2165e3412fa93e15ec1956ddcafe0fc3da58b56d5f8c8fe44c117d97ffd2f51f2c8fc446d6667f09c3b7f5f8b0a4c68a5c0da3700f8f1df1b77751337e7b881c70c6b5585a79a2b70eb44860fc9e59fb132e1c77700af400a96742ae5aa51e0b4b4838ba25bfca33ac9aa54550dff9a259b67259c19d96415a00c8105da27135fe48a92779b1a3552dabe405876b7f22b383370018c5e0d655d3fcc1b3c033f57353e72511960aa3853525af57"),
        ("utf8", "1f8b08080000000002ff6e616d652e747874007bb263edb369edcfb676bf583ff5c3fc994d4f46f9a3fc51fe287f943fca1fe58ff247f9a3fc51fe289f467c00783b3507800c0000", "e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982e4b8ade69687e6b58be8af95f09f9982"),
        ("empty", "1f8b08080000000002ff6e616d652e7478740003000000000000000000", ""),
        ("multi", "1f8b08080000000002ff612e747874002b482c2a31d40500c301fe0f060000001f8b08080000000002ff622e747874002b482c2a310200f8d69b6805000000", "70617274312d7061727432"),
    ];
        for (name, gh, ph) in gzip_fixtures {
            let out = pure_gzip_decompress(&unhex(gh), 64 * 1024 * 1024).unwrap();
            assert_eq!(out, unhex(ph), "gzip fixture {name}");
        }
    }

    #[test]
    fn pure_wrappers_roundtrip_and_interoperate() {
        let mut data = Vec::new();
        for i in 0..100_000usize { data.push(((i * 37 + i / 251) % 256) as u8); }
        let datasets: Vec<Vec<u8>> = vec![vec![], b"hello".to_vec(), b"abcabcabc".to_vec(), vec![0u8; 70000], data];
        for d in &datasets {
            let z = pure_zlib_compress(d);
            assert_eq!(pure_zlib_decompress(&z, 10_000_000).unwrap(), *d);
            let g = pure_gzip_compress(d);
            assert_eq!(pure_gzip_decompress(&g, 10_000_000).unwrap(), *d);
            if d.len() <= 2000 {
                let script = "import sys,zlib,gzip\nz=bytes.fromhex(sys.argv[1]); g=bytes.fromhex(sys.argv[2]); d=bytes.fromhex(sys.argv[3])\nprint(zlib.decompress(z)==d and gzip.decompress(g)==d)\n";
                if let Ok(o) = std::process::Command::new("python3").args(["-c", script, &hex(&z), &hex(&g), &hex(d)]).output() {
                    if o.status.success() {
                        assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "True", "python rejects pure zlib/gzip output");
                    }
                }
            }
        }
    }
}
