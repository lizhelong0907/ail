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
        "yaml_parse_all" => Some(b_yaml_parse_all(args, node)),
        "yaml_write" => Some(b_yaml_write(args, node)),
        "yaml_write_all" => Some(b_yaml_write_all(args, node)),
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
        "ffi_open" => Some(b_ffi_open(args, node)),
        "ffi_call" => Some(b_ffi_call(args, node)),
        "ffi_close" => Some(b_ffi_close(args, node)),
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
    inflate_raw_mode(data, cap, false)
}

/// Raw DEFLATE inflate tolerant of a stream terminated at a block boundary
/// without BFINAL (RFC 7692 permessage-deflate sync flush).
fn inflate_raw_mode(data: &[u8], cap: usize, allow_eof_boundary: bool) -> Result<(Vec<u8>, usize), String> {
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
        if allow_eof_boundary && br.nbits as usize + (br.data.len() - br.pos) * 8 == 0 { break; }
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

// ---------------- ZIP archives (store/deflate, zip64, ZipCrypto encryption) ----------------

const ZIP_ENTRY_CAP: usize = 256 * 1024 * 1024;

#[derive(Clone)]
struct ZipAesInfo {
    version: u16,
    strength: u8,
    actual_method: u16,
}

#[derive(Clone)]
struct ZipEntry {
    name: String,
    method: u16,
    flags: u16,
    crc: u32,
    comp_size: usize,
    uncomp_size: usize,
    local_off: usize,
    data_off: usize,
    encrypted: bool,
    aes: Option<ZipAesInfo>,
}

fn zip_le16(b: &[u8], o: usize) -> Result<u16, String> {
    if o + 2 > b.len() { return Err("truncated zip data".into()); }
    Ok(u16::from_le_bytes([b[o], b[o + 1]]))
}
fn zip_le32(b: &[u8], o: usize) -> Result<u32, String> {
    if o + 4 > b.len() { return Err("truncated zip data".into()); }
    Ok(u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]))
}
fn zip_le64(b: &[u8], o: usize) -> Result<u64, String> {
    if o + 8 > b.len() { return Err("truncated zip data".into()); }
    Ok(u64::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3], b[o + 4], b[o + 5], b[o + 6], b[o + 7]]))
}

fn zip_find_extra(extra: &[u8], want: u16) -> Option<&[u8]> {
    let mut p = 0usize;
    while p + 4 <= extra.len() {
        let id = u16::from_le_bytes([extra[p], extra[p + 1]]);
        let len = u16::from_le_bytes([extra[p + 2], extra[p + 3]]) as usize;
        p += 4;
        if p + len > extra.len() { return None; }
        if id == want { return Some(&extra[p..p + len]); }
        p += len;
    }
    None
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
    let mut disk = zip_le16(data, e + 4)?;
    let mut cd_disk = zip_le16(data, e + 6)?;
    let mut count_disk = zip_le16(data, e + 8)? as u64;
    let mut count_total = zip_le16(data, e + 10)? as u64;
    let mut cd_size = zip_le32(data, e + 12)? as u64;
    let mut cd_off = zip_le32(data, e + 16)? as u64;
    let needs_zip64 = count_disk == 0xffff || count_total == 0xffff || cd_size == 0xffffffff || cd_off == 0xffffffff;
    if needs_zip64 {
        if e < 20 { return Err("zip64 locator missing".into()); }
        let loc = e - 20;
        if data[loc..loc + 4] != [0x50, 0x4b, 0x06, 0x07] { return Err("zip64 locator missing".into()); }
        let z_off = zip_le64(data, loc + 8)? as usize;
        let total_disks = zip_le32(data, loc + 16)?;
        if total_disks > 1 { return Err("multi-disk zip64 archives are not supported".into()); }
        if z_off + 56 > data.len() { return Err("zip64 EOCD out of bounds".into()); }
        if data[z_off..z_off + 4] != [0x50, 0x4b, 0x06, 0x06] { return Err("bad zip64 EOCD signature".into()); }
        disk = zip_le32(data, z_off + 16)? as u16;
        cd_disk = zip_le32(data, z_off + 20)? as u16;
        count_disk = zip_le64(data, z_off + 24)?;
        count_total = zip_le64(data, z_off + 32)?;
        cd_size = zip_le64(data, z_off + 40)?;
        cd_off = zip_le64(data, z_off + 48)?;
    }
    if disk != 0 || cd_disk != 0 || count_disk != count_total { return Err("multi-disk zip archives are not supported".into()); }
    let count_total = usize::try_from(count_total).map_err(|_| "zip entry count overflow".to_string())?;
    let cd_off = usize::try_from(cd_off).map_err(|_| "zip central directory offset overflow".to_string())?;
    let cd_size = usize::try_from(cd_size).map_err(|_| "zip central directory size overflow".to_string())?;
    if cd_off.checked_add(cd_size).map(|x| x > data.len()).unwrap_or(true) { return Err("zip central directory out of bounds".into()); }
    if count_total > 10_000_000 { return Err("zip entry count too large".into()); }
    let mut entries = Vec::with_capacity(count_total.min(65536));
    let mut pos = cd_off;
    let cd_end = cd_off + cd_size;
    for _ in 0..count_total {
        if pos + 46 > cd_end { return Err("truncated zip central directory".into()); }
        if data[pos..pos + 4] != [0x50, 0x4b, 0x01, 0x02] { return Err("bad zip central directory signature".into()); }
        let flags = zip_le16(data, pos + 8)?;
        let method = zip_le16(data, pos + 10)?;
        let crc = zip_le32(data, pos + 16)?;
        let mut comp_size = zip_le32(data, pos + 20)? as u64;
        let mut uncomp_size = zip_le32(data, pos + 24)? as u64;
        let name_len = zip_le16(data, pos + 28)? as usize;
        let extra_len = zip_le16(data, pos + 30)? as usize;
        let comment_len = zip_le16(data, pos + 32)? as usize;
        let mut disk_start = zip_le16(data, pos + 34)?;
        let mut local_off = zip_le32(data, pos + 42)? as u64;
        if pos + 46 + name_len + extra_len + comment_len > cd_end { return Err("truncated zip central directory entry".into()); }
        let name_bytes = &data[pos + 46..pos + 46 + name_len];
        let extra = &data[pos + 46 + name_len..pos + 46 + name_len + extra_len];
        let name = String::from_utf8_lossy(name_bytes).to_string();
        pos += 46 + name_len + extra_len + comment_len;
        if comp_size == 0xffffffff || uncomp_size == 0xffffffff || local_off == 0xffffffff || disk_start == 0xffff {
            let zx = zip_find_extra(extra, 0x0001).ok_or_else(|| format!("zip64 extra field missing for {name}"))?;
            let mut zp = 0usize;
            if uncomp_size == 0xffffffff {
                if zp + 8 > zx.len() { return Err(format!("truncated zip64 extra field for {name}")); }
                uncomp_size = zip_le64(zx, zp)?; zp += 8;
            }
            if comp_size == 0xffffffff {
                if zp + 8 > zx.len() { return Err(format!("truncated zip64 extra field for {name}")); }
                comp_size = zip_le64(zx, zp)?; zp += 8;
            }
            if local_off == 0xffffffff {
                if zp + 8 > zx.len() { return Err(format!("truncated zip64 extra field for {name}")); }
                local_off = zip_le64(zx, zp)?; zp += 8;
            }
            if disk_start == 0xffff {
                if zp + 4 > zx.len() { return Err(format!("truncated zip64 extra field for {name}")); }
                disk_start = zip_le32(zx, zp)? as u16;
            }
        }
        if disk_start != 0 { return Err(format!("multi-disk zip entry not supported: {name}")); }
        let mut method = method;
        let mut aes_info: Option<ZipAesInfo> = None;
        if method == 99 {
            let ax = zip_find_extra(extra, 0x9901).ok_or_else(|| format!("AES extra field missing for {name}"))?;
            if ax.len() < 7 { return Err(format!("truncated AES extra field for {name}")); }
            let ver = zip_le16(ax, 0)?;
            if &ax[2..4] != b"AE" { return Err(format!("unsupported AES vendor for {name}")); }
            let strength = ax[4];
            if !(1..=3).contains(&strength) { return Err(format!("invalid AES strength for {name}")); }
            let actual = zip_le16(ax, 5)?;
            method = actual;
            aes_info = Some(ZipAesInfo { version: ver, strength, actual_method: actual });
        }
        if method != 0 && method != 8 { return Err(format!("unsupported zip compression method {method} for {name}")); }
        let local_off = usize::try_from(local_off).map_err(|_| format!("zip offset overflow for {name}"))?;
        let comp_size = usize::try_from(comp_size).map_err(|_| format!("zip compressed size overflow for {name}"))?;
        let uncomp_size = usize::try_from(uncomp_size).map_err(|_| format!("zip uncompressed size overflow for {name}"))?;
        if uncomp_size > ZIP_ENTRY_CAP { return Err(format!("zip entry {name} exceeds 256 MiB cap")); }
        if local_off + 30 > data.len() || data[local_off..local_off + 4] != [0x50, 0x4b, 0x03, 0x04] {
            return Err(format!("bad local header for zip entry {name}"));
        }
        let lname = zip_le16(data, local_off + 26)? as usize;
        let lextra = zip_le16(data, local_off + 28)? as usize;
        let data_off = local_off.checked_add(30 + lname + lextra).ok_or_else(|| "zip offset overflow".to_string())?;
        if data_off.checked_add(comp_size).map(|x| x > data.len()).unwrap_or(true) {
            return Err(format!("zip entry data out of bounds: {name}"));
        }
        entries.push(ZipEntry { name, method, flags, crc, comp_size, uncomp_size, local_off, data_off, encrypted: flags & 1 != 0, aes: aes_info });
    }
    Ok(entries)
}

fn zip_crypto_crc(crc: u32, b: u8) -> u32 {
    let t = crc32_table();
    (crc >> 8) ^ t[((crc ^ b as u32) & 0xff) as usize]
}

struct ZipCrypto { k0: u32, k1: u32, k2: u32 }
impl ZipCrypto {
    fn new(pw: &[u8]) -> Self {
        let mut z = ZipCrypto { k0: 0x12345678, k1: 0x23456789, k2: 0x34567890 };
        for &b in pw { z.update(b); }
        z
    }
    fn update(&mut self, b: u8) {
        self.k0 = zip_crypto_crc(self.k0, b);
        self.k1 = self.k1.wrapping_add(self.k0 & 0xff);
        self.k1 = self.k1.wrapping_mul(134775813).wrapping_add(1);
        self.k2 = zip_crypto_crc(self.k2, (self.k1 >> 24) as u8);
    }
    fn key_byte(&self) -> u8 {
        let k = self.k2 | 2;
        (((k.wrapping_mul(k ^ 1)) >> 8) & 0xff) as u8
    }
    fn decrypt(&mut self, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(data.len());
        for &c in data {
            let p = c ^ self.key_byte();
            self.update(p);
            out.push(p);
        }
        out
    }
    fn encrypt(&mut self, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(data.len());
        for &p in data {
            let c = p ^ self.key_byte();
            self.update(p);
            out.push(c);
        }
        out
    }
}

fn zip_pbkdf2_sha1(pw: &[u8], salt: &[u8], iters: u32, dklen: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(dklen);
    let mut block = 1u32;
    while out.len() < dklen {
        let mut msg = Vec::with_capacity(salt.len() + 4);
        msg.extend_from_slice(salt);
        msg.extend_from_slice(&block.to_be_bytes());
        let mut u = hmac_sha1_raw(pw, &msg);
        let mut t = u;
        for _ in 1..iters {
            u = hmac_sha1_raw(pw, &u);
            for i in 0..20 { t[i] ^= u[i]; }
        }
        out.extend_from_slice(&t);
        block += 1;
    }
    out.truncate(dklen);
    out
}

fn zip_aes_ctr(key: &[u8], data: &[u8]) -> Result<Vec<u8>, String> {
    let (w, nr) = aes_key_expand(key)?;
    let mut out = Vec::with_capacity(data.len());
    let mut counter: u128 = 1;
    for chunk in data.chunks(16) {
        let ks = aes_encrypt_block(counter.to_le_bytes(), &w, nr);
        for (i, &b) in chunk.iter().enumerate() { out.push(b ^ ks[i]); }
        counter = counter.wrapping_add(1);
    }
    Ok(out)
}

fn zip_entry_bytes(data: &[u8], e: &ZipEntry, password: Option<&str>) -> Result<Vec<u8>, String> {
    let start = e.data_off;
    let comp_raw = &data[start..start + e.comp_size];
    let plain_comp: Vec<u8>;
    let comp: &[u8] = if let Some(aes) = &e.aes {
        let pw = password.ok_or_else(|| format!("zip entry {} is AES encrypted; password required", e.name))?;
        let key_len = match aes.strength { 1 => 16usize, 2 => 24, 3 => 32, _ => return Err("bad AES strength".into()) };
        let salt_len = match aes.strength { 1 => 8usize, 2 => 12, 3 => 16, _ => return Err("bad AES strength".into()) };
        let hdr_len = salt_len + 2;
        if comp_raw.len() < hdr_len + 10 { return Err(format!("zip entry {} AES data truncated", e.name)); }
        let salt = &comp_raw[..salt_len];
        let pwd_verify = &comp_raw[salt_len..hdr_len];
        let ct_end = comp_raw.len() - 10;
        let ct = &comp_raw[hdr_len..ct_end];
        let mac = &comp_raw[ct_end..];
        let km = zip_pbkdf2_sha1(pw.as_bytes(), salt, 1000, 2 * key_len + 2);
        if &km[2 * key_len..2 * key_len + 2] != pwd_verify {
            return Err(format!("zip entry {}: wrong password", e.name));
        }
        let enckey = &km[..key_len];
        let mackey = &km[key_len..2 * key_len];
        let calc = hmac_sha1_raw(mackey, ct);
        if &calc[..10] != mac { return Err(format!("zip entry {} HMAC mismatch (wrong password or corrupt data)", e.name)); }
        plain_comp = zip_aes_ctr(enckey, ct)?;
        &plain_comp
    } else if e.encrypted {
        let pw = password.ok_or_else(|| format!("zip entry {} is encrypted; password required", e.name))?;
        if comp_raw.len() < 12 { return Err(format!("zip entry {} encrypted data truncated", e.name)); }
        let lflags = zip_le16(data, e.local_off + 6)?;
        let ltime = zip_le16(data, e.local_off + 10)?;
        let mut zc = ZipCrypto::new(pw.as_bytes());
        let mut plain = zc.decrypt(comp_raw);
        let check = if lflags & 8 != 0 { (ltime >> 8) as u8 } else { (e.crc >> 24) as u8 };
        if plain[11] != check { return Err(format!("zip entry {}: wrong password", e.name)); }
        plain_comp = plain.split_off(12);
        &plain_comp
    } else { comp_raw };
    let out = if e.method == 0 {
        comp.to_vec()
    } else {
        let (out, _consumed) = inflate_raw(comp, ZIP_ENTRY_CAP)?;
        out
    };
    if out.len() != e.uncomp_size {
        return Err(format!("zip entry {} size mismatch (declared {}, actual {})", e.name, e.uncomp_size, out.len()));
    }
    let skip_crc = e.aes.as_ref().map(|a| (a.version == 2 || a.version == 1) && e.crc == 0).unwrap_or(false);
    if !skip_crc && crc32_bytes(&out) != e.crc {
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

fn zip_password_arg(args: &[Value], idx: usize, node: &str) -> Result<Option<String>, AilError> {
    let Some(v) = args.get(idx) else { return Ok(None); };
    if v.is_nil() { return Ok(None); }
    if let Some(s) = v.as_str_ref() { return Ok(Some(s.to_string())); }
    if let Some(m) = v.as_map_ref() {
        match m.get("password") {
            None => Ok(None),
            Some(p) if p.is_nil() => Ok(None),
            Some(p) => p.as_str_ref().map(|s| Some(s.to_string())).ok_or_else(|| err("E_TYPE", "zip options: password must be a string", node)),
        }
    } else { Err(err("E_TYPE", "zip options must be a map or password string", node)) }
}

fn b_zip_list(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("zip_list", args, 1, 1, node)?;
    let data = zip_input_bytes(&args[0], node)?;
    let entries = zip_parse(&data).map_err(|e| err("E_ZIP", format!("zip_list: {e}"), node))?;
    let out: Vec<Value> = entries.iter().map(|e| {
        let enc = if e.encrypted {
            if let Some(a) = &e.aes {
                Value::str(match a.strength { 1 => "aes-128", 2 => "aes-192", _ => "aes-256" })
            } else { Value::str("zipcrypto") }
        } else { Value::Nil };
        map_of(vec![
            ("name", Value::str(&e.name)),
            ("size", Value::Int(e.uncomp_size as i64)),
            ("compressed_size", Value::Int(e.comp_size as i64)),
            ("method", Value::str(if e.method == 0 { "store" } else { "deflate" })),
            ("crc32", Value::Int(e.crc as i64)),
            ("is_dir", Value::Bool(e.name.ends_with('/'))),
            ("encrypted", Value::Bool(e.encrypted)),
            ("encryption", enc),
        ])
    }).collect();
    Ok(Value::list(out))
}

fn b_zip_read(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("zip_read", args, 2, 3, node)?;
    let name = sarg("zip_read", args, 1, node)?;
    let pw = zip_password_arg(args, 2, node)?;
    let data = zip_input_bytes(&args[0], node)?;
    let entries = zip_parse(&data).map_err(|e| err("E_ZIP", format!("zip_read: {e}"), node))?;
    let e = entries.iter().find(|e| e.name == name)
        .ok_or_else(|| err("E_ZIP", format!("zip_read: entry not found: {name}"), node))?;
    if e.name.ends_with('/') { return Err(err("E_ZIP", format!("zip_read: {name} is a directory"), node)); }
    let bytes = zip_entry_bytes(&data, e, pw.as_deref()).map_err(|e| err("E_ZIP", format!("zip_read: {e}"), node))?;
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
    need("zip_extract", args, 2, 3, node)?;
    let dest = sarg("zip_extract", args, 1, node)?;
    let pw = zip_password_arg(args, 2, node)?;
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
            let bytes = zip_entry_bytes(&data, e, pw.as_deref()).map_err(|e| err("E_ZIP", format!("zip_extract: {e}"), node))?;
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| err("E_IO", format!("zip_extract: mkdir {}: {e}", parent.display()), node))?;
            }
            std::fs::write(&path, &bytes).map_err(|e| err("E_IO", format!("zip_extract: write {}: {e}", path.display()), node))?;
            written.push(Value::str(path.to_string_lossy().as_ref()));
        }
    }
    Ok(Value::list(written))
}

fn zip_make_extra(id: u16, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + payload.len());
    out.extend_from_slice(&id.to_le_bytes());
    out.extend_from_slice(&(payload.len() as u16).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

fn b_zip_create(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("zip_create", args, 2, 3, node)?;
    let path = sarg("zip_create", args, 0, node)?;
    let entries = &args[1];
    let mut password: Option<String> = None;
    let mut aes_strength: Option<u8> = None;
    if let Some(opts) = args.get(2) {
        if let Some(m) = opts.as_map_ref() {
            if let Some(p) = m.get("password") {
                if !p.is_nil() {
                    password = Some(p.as_str_ref().ok_or_else(|| err("E_TYPE", "zip_create: password must be a string", node))?.to_string());
                }
            }
            if let Some(ev) = m.get("encryption") {
                if !ev.is_nil() {
                    let en = ev.as_str_ref().ok_or_else(|| err("E_TYPE", "zip_create: encryption must be a string", node))?.to_ascii_lowercase();
                    aes_strength = match en.as_str() {
                        "zipcrypto" | "zip" | "pkware" => None,
                        "aes" | "aes256" | "aes-256" => Some(3),
                        "aes192" | "aes-192" => Some(2),
                        "aes128" | "aes-128" => Some(1),
                        other => return Err(err("E_ARGS", format!("zip_create: unsupported encryption {other:?} (use zipcrypto, aes, aes128, aes192, aes256)"), node)),
                    };
                }
            }
        } else if !opts.is_nil() {
            return Err(err("E_TYPE", "zip_create: options must be a map {password, encryption}", node));
        }
    }
    if aes_strength.is_some() && password.is_none() {
        return Err(err("E_ARGS", "zip_create: AES encryption requires a password", node));
    }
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
    let mut out: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    for (name, data) in &prepared {
        let nb = name.as_bytes();
        if nb.is_empty() || nb.len() > 65535 { return Err(err("E_ZIP", format!("zip_create: invalid entry name length: {name:?}"), node)); }
        zip_safe_parts(name).map_err(|m| err("E_ZIP", format!("zip_create: {m}"), node))?;
        if data.len() > ZIP_ENTRY_CAP { return Err(err("E_ZIP", format!("zip_create: entry {name} exceeds 256 MiB cap"), node)); }
        let raw_size = data.len() as u64;
        let deflated: Option<Vec<u8>> = zlib_compress_bytes_raw(data, node).ok().and_then(|z| {
            if z.len() >= 6 { Some(z[2..z.len() - 4].to_vec()) } else { None }
        });
        let (method, mut comp): (u16, Vec<u8>) = match deflated {
            Some(d) if d.len() < data.len() => (8, d),
            _ => (0, data.clone()),
        };
        let crc = crc32_bytes(data);
        let mut flags: u16 = 0x0800; // UTF-8 names
        let mut header_method = method;
        let mut crc_field = crc;
        let mut aes_extra_bytes: Option<Vec<u8>> = None;
        if let Some(pw) = &password {
            flags |= 1;
            if let Some(strength) = aes_strength {
                let key_len = match strength { 1 => 16usize, 2 => 24, _ => 32 };
                let salt_len = match strength { 1 => 8usize, 2 => 12, _ => 16 };
                let salt = random_bytes_raw(salt_len).map_err(|e| err("E_CRYPTO", format!("zip_create: random: {e}"), node))?;
                let km = zip_pbkdf2_sha1(pw.as_bytes(), &salt, 1000, 2 * key_len + 2);
                let enckey = &km[..key_len];
                let mackey = &km[key_len..2 * key_len];
                let verify = &km[2 * key_len..2 * key_len + 2];
                let ct = zip_aes_ctr(enckey, &comp).map_err(|e| err("E_CRYPTO", format!("zip_create: AES: {e}"), node))?;
                let mac = hmac_sha1_raw(mackey, &ct);
                let mut payload = Vec::with_capacity(salt.len() + 2 + ct.len() + 10);
                payload.extend_from_slice(&salt);
                payload.extend_from_slice(verify);
                payload.extend_from_slice(&ct);
                payload.extend_from_slice(&mac[..10]);
                comp = payload;
                header_method = 99;
                crc_field = 0; // AE-2
                let mut p = Vec::with_capacity(7);
                p.extend_from_slice(&2u16.to_le_bytes());
                p.extend_from_slice(b"AE");
                p.push(strength);
                p.extend_from_slice(&method.to_le_bytes());
                aes_extra_bytes = Some(zip_make_extra(0x9901, &p));
            } else {
                let mut zc = ZipCrypto::new(pw.as_bytes());
                let mut header = vec![0u8; 12];
                let rnd = random_bytes_raw(11).map_err(|e| err("E_CRYPTO", format!("zip_create: random: {e}"), node))?;
                header[..11].copy_from_slice(&rnd[..11]);
                header[11] = (crc >> 24) as u8;
                let enc_h = zc.encrypt(&header);
                let enc_d = zc.encrypt(&comp);
                let mut payload = Vec::with_capacity(enc_h.len() + enc_d.len());
                payload.extend_from_slice(&enc_h);
                payload.extend_from_slice(&enc_d);
                comp = payload;
            }
        }
        let csize = comp.len() as u64;
        let local_off = out.len() as u64;
        let need_u = raw_size > u32::MAX as u64;
        let need_c = csize > u32::MAX as u64;
        let need_o = local_off > u32::MAX as u64;
        let mut local_extra: Vec<u8> = Vec::new();
        if need_u || need_c {
            let mut p = Vec::with_capacity(16);
            p.extend_from_slice(&raw_size.to_le_bytes());
            p.extend_from_slice(&csize.to_le_bytes());
            local_extra.extend_from_slice(&zip_make_extra(0x0001, &p));
        }
        if let Some(ax) = &aes_extra_bytes { local_extra.extend_from_slice(ax); }
        let version: u16 = if aes_extra_bytes.is_some() { 51 } else if need_u || need_c || need_o { 45 } else { 20 };
        out.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04]);
        out.extend_from_slice(&version.to_le_bytes());
        out.extend_from_slice(&flags.to_le_bytes());
        out.extend_from_slice(&header_method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc_field.to_le_bytes());
        out.extend_from_slice(&(if need_c { 0xffffffffu32 } else { csize as u32 }).to_le_bytes());
        out.extend_from_slice(&(if need_u { 0xffffffffu32 } else { raw_size as u32 }).to_le_bytes());
        out.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        out.extend_from_slice(&(local_extra.len() as u16).to_le_bytes());
        out.extend_from_slice(nb);
        out.extend_from_slice(&local_extra);
        out.extend_from_slice(&comp);
        let mut cent_extra: Vec<u8> = Vec::new();
        if need_u || need_c || need_o {
            let mut p = Vec::new();
            if need_u { p.extend_from_slice(&raw_size.to_le_bytes()); }
            if need_c { p.extend_from_slice(&csize.to_le_bytes()); }
            if need_o { p.extend_from_slice(&local_off.to_le_bytes()); }
            cent_extra.extend_from_slice(&zip_make_extra(0x0001, &p));
        }
        if let Some(ax) = &aes_extra_bytes { cent_extra.extend_from_slice(ax); }
        central.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02]);
        central.extend_from_slice(&version.to_le_bytes());
        central.extend_from_slice(&version.to_le_bytes());
        central.extend_from_slice(&flags.to_le_bytes());
        central.extend_from_slice(&header_method.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc_field.to_le_bytes());
        central.extend_from_slice(&(if need_c { 0xffffffffu32 } else { csize as u32 }).to_le_bytes());
        central.extend_from_slice(&(if need_u { 0xffffffffu32 } else { raw_size as u32 }).to_le_bytes());
        central.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        central.extend_from_slice(&(cent_extra.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&(if need_o { 0xffffffffu32 } else { local_off as u32 }).to_le_bytes());
        central.extend_from_slice(nb);
        central.extend_from_slice(&cent_extra);
    }
    let cd_off = out.len() as u64;
    let cd_size = central.len() as u64;
    out.extend_from_slice(&central);
    let count = prepared.len() as u64;
    let need_z64 = count > 0xffff || cd_off > u32::MAX as u64 || cd_size > u32::MAX as u64;
    if need_z64 {
        let z_off = out.len() as u64;
        out.extend_from_slice(&[0x50, 0x4b, 0x06, 0x06]);
        out.extend_from_slice(&44u64.to_le_bytes());
        out.extend_from_slice(&45u16.to_le_bytes());
        out.extend_from_slice(&45u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_off.to_le_bytes());
        out.extend_from_slice(&[0x50, 0x4b, 0x06, 0x07]);
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&z_off.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
    }
    out.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06]);
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(if count > 0xffff { 0xffffu16 } else { count as u16 }).to_le_bytes());
    out.extend_from_slice(&(if count > 0xffff { 0xffffu16 } else { count as u16 }).to_le_bytes());
    out.extend_from_slice(&(if cd_size > u32::MAX as u64 { 0xffffffffu32 } else { cd_size as u32 }).to_le_bytes());
    out.extend_from_slice(&(if cd_off > u32::MAX as u64 { 0xffffffffu32 } else { cd_off as u32 }).to_le_bytes());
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
    set_alpn_protos: Option<unsafe extern "C" fn(*mut std::ffi::c_void, *const u8, u32) -> std::ffi::c_int>,
    get0_alpn_selected: Option<unsafe extern "C" fn(*mut std::ffi::c_void, *mut *const u8, *mut u32)>,
    ctx_set_alpn_select_cb: Option<unsafe extern "C" fn(*mut std::ffi::c_void, Option<unsafe extern "C" fn(*mut std::ffi::c_void, *mut *const u8, *mut u8, *const u8, u32, *mut std::ffi::c_void) -> std::ffi::c_int>, *mut std::ffi::c_void)>,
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
            set_alpn_protos: sym(ssl_h, "SSL_set_alpn_protos"),
            get0_alpn_selected: sym(ssl_h, "SSL_get0_alpn_selected"),
            ctx_set_alpn_select_cb: sym(ssl_h, "SSL_CTX_set_alpn_select_cb"),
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
    alpn: Option<String>,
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

fn tls_query_alpn(api: &OpenSslApi, ssl: *mut std::ffi::c_void) -> Option<String> {
    let f = api.get0_alpn_selected?;
    let mut ptr: *const u8 = std::ptr::null();
    let mut len: u32 = 0;
    unsafe { f(ssl, &mut ptr, &mut len); }
    if ptr.is_null() || len == 0 { return None; }
    let bytes = unsafe { std::slice::from_raw_parts(ptr, len as usize) };
    Some(String::from_utf8_lossy(bytes).into_owned())
}

unsafe extern "C" fn openssl_alpn_select_cb(_ssl: *mut std::ffi::c_void, out: *mut *const u8, outlen: *mut u8, input: *const u8, inlen: u32, _arg: *mut std::ffi::c_void) -> std::ffi::c_int {
    if input.is_null() { return 3; }
    let protos = std::slice::from_raw_parts(input, inlen as usize);
    let mut p = 0usize;
    let mut has_h2 = false;
    let mut has_http11 = false;
    while p < protos.len() {
        let l = protos[p] as usize;
        p += 1;
        if p + l > protos.len() { break; }
        let name = &protos[p..p + l];
        if name == b"h2" { has_h2 = true; }
        else if name == b"http/1.1" { has_http11 = true; }
        p += l;
    }
    if has_h2 {
        *out = b"h2".as_ptr();
        *outlen = 2;
        return 0; // SSL_TLSEXT_ERR_OK
    }
    if has_http11 {
        *out = b"http/1.1".as_ptr();
        *outlen = 8;
        return 0;
    }
    3 // SSL_TLSEXT_ERR_NOACK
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
    tls_connect_alpn(tcp, host, tls, timeout_s, None)
}

fn tls_connect_alpn(tcp: std::net::TcpStream, host: &str, tls: &TlsOptions, timeout_s: i64, alpn: Option<&[u8]>) -> Result<TlsStream, String> {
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
    if let (Some(protos), Some(set_alpn)) = (alpn, api.set_alpn_protos) {
        if unsafe { set_alpn(ssl, protos.as_ptr(), protos.len() as u32) } != 0 {
            cleanup_ssl(ssl, ctx);
            return Err("tls: SSL_set_alpn_protos failed".into());
        }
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
    let alpn_sel = tls_query_alpn(api, ssl);
    Ok(TlsStream { ssl, ctx, owns_ctx: true, _tcp: tcp, api, timeout: std::time::Duration::from_secs(timeout_s.max(1) as u64), alpn: alpn_sel })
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
    tls_server_ctx_create_mode(cert_file, key_file, client_ca, false)
}

fn tls_server_ctx_create_mode(cert_file: &str, key_file: &str, client_ca: Option<&str>, http2_alpn: bool) -> Result<TlsServerCtx, String> {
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
    if http2_alpn {
        if let Some(cb) = api.ctx_set_alpn_select_cb {
            unsafe { cb(ctx, Some(openssl_alpn_select_cb), std::ptr::null_mut()); }
        }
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
    let alpn_sel = tls_query_alpn(api, ssl);
    Ok(TlsStream { ssl, ctx: std::ptr::null_mut(), owns_ctx: false, _tcp: tcp, api, timeout: std::time::Duration::from_millis(timeout_ms.max(1) as u64), alpn: alpn_sel })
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

fn ws_deflate_message(data: &[u8]) -> Vec<u8> {
    // Raw DEFLATE with stored blocks and no final block, then the sync-flush
    // marker with its last 4 bytes stripped (RFC 7692). Valid permessage-deflate
    // payload; stateless (no context takeover).
    let mut out = Vec::with_capacity(data.len() + (data.len() / 65535 + 1) * 5 + 1);
    let mut off = 0usize;
    while off < data.len() {
        let chunk = (data.len() - off).min(65535);
        out.push(0x00u8);
        let len = chunk as u16;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(&data[off..off + chunk]);
        off += chunk;
    }
    out.push(0x00u8);
    out
}

fn ws_decompress_message(data: &[u8], cap: usize) -> Result<Vec<u8>, String> {
    let mut buf = Vec::with_capacity(data.len() + 4);
    buf.extend_from_slice(data);
    buf.extend_from_slice(&[0x00u8, 0x00u8, 0xffu8, 0xffu8]);
    let (out, _) = inflate_raw_mode(&buf, cap, true)?;
    Ok(out)
}

fn ws_write_frame<W: std::io::Write + ?Sized>(w: &mut W, opcode: u8, payload: &[u8], mask: bool) -> Result<(), String> {
    ws_write_frame_ex(w, opcode, payload, mask, false)
}

fn ws_write_frame_ex<W: std::io::Write + ?Sized>(w: &mut W, opcode: u8, payload: &[u8], mask: bool, rsv1: bool) -> Result<(), String> {
    let mut hdr = Vec::with_capacity(14);
    hdr.push(0x80u8 | if rsv1 { 0x40u8 } else { 0u8 } | (opcode & 0x0f));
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

fn ws_write_data_frame<W: std::io::Write + ?Sized>(w: &mut W, opcode: u8, payload: &[u8], mask: bool, deflate: bool) -> Result<(), String> {
    if deflate {
        let comp = ws_deflate_message(payload);
        ws_write_frame_ex(w, opcode, &comp, mask, true)
    } else {
        ws_write_frame(w, opcode, payload, mask)
    }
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
    frag_compressed: bool,
}
impl WsFrameState { fn new() -> Self { WsFrameState { frag_opcode: None, frag_data: Vec::new(), frag_compressed: false } } }

fn ws_read_event<R: std::io::Read + ?Sized>(r: &mut R, st: &mut WsFrameState, expect_masked: bool, deflate: bool) -> Result<WsEvent, String> {
    loop {
        let h = ws_read_exact(r, 2)?;
        let fin = h[0] & 0x80 != 0;
        let rsv1 = h[0] & 0x40 != 0;
        let opcode = h[0] & 0x0f;
        if h[0] & 0x30 != 0 { return Err("websocket: reserved bits set".into()); }
        if rsv1 && (!deflate || opcode >= 8 || opcode == 0) {
            if opcode < 8 && opcode != 0 && deflate {
                // allowed on first data frame
            } else {
                return Err("websocket: reserved bits set".into());
            }
        }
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
                    let comp = st.frag_compressed;
                    st.frag_compressed = false;
                    let mut data = std::mem::take(&mut st.frag_data);
                    if comp {
                        data = ws_decompress_message(&data, WS_MAX_MSG).map_err(|e| format!("websocket: permessage-deflate: {e}"))?;
                    }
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
                    st.frag_compressed = rsv1;
                } else {
                    let mut data = payload;
                    if rsv1 {
                        data = ws_decompress_message(&data, WS_MAX_MSG).map_err(|e| format!("websocket: permessage-deflate: {e}"))?;
                    }
                    if opcode == 1 {
                        let s = String::from_utf8(data).map_err(|_| "websocket: invalid UTF-8 text message".to_string())?;
                        return Ok(WsEvent::Text(s));
                    }
                    return Ok(WsEvent::Binary(data));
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
    let want_deflate = opts.and_then(|m| m.get("permessage_deflate")).and_then(|v| v.as_bool()).unwrap_or(false);
    let mut subprotocols: Vec<String> = Vec::new();
    if let Some(opts_m) = opts {
        if let Some(sv) = opts_m.get("subprotocols") {
            let list = sv.as_list_ref().ok_or_else(|| err("E_TYPE", "ws_exchange: subprotocols must be a list of strings", node))?;
            for item in list.as_slice().iter() {
                let sp = item.as_str_ref().ok_or_else(|| err("E_TYPE", "ws_exchange: subprotocols must be strings", node))?;
                if sp.is_empty() || sp.contains(|c: char| c.is_whitespace() || c == ',' || c == '\r' || c == '\n') {
                    return Err(err("E_WS", format!("ws_exchange: invalid subprotocol {sp:?}"), node));
                }
                subprotocols.push(sp.to_string());
            }
        } else if let Some(sp) = opts_m.get("subprotocol").and_then(|v| v.as_str_ref()) {
            if sp.is_empty() || sp.contains(|c: char| c.is_whitespace() || c == ',' || c == '\r' || c == '\n') {
                return Err(err("E_WS", format!("ws_exchange: invalid subprotocol {sp:?}"), node));
            }
            subprotocols.push(sp.to_string());
        }
    }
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
        if matches!(lk.as_str(), "host" | "upgrade" | "connection" | "sec-websocket-key" | "sec-websocket-version" | "sec-websocket-extensions" | "sec-websocket-protocol") { continue; }
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    if !subprotocols.is_empty() {
        req.push_str(&format!("Sec-WebSocket-Protocol: {}\r\n", subprotocols.join(", ")));
    }
    if want_deflate {
        req.push_str("Sec-WebSocket-Extensions: permessage-deflate; client_no_context_takeover; server_no_context_takeover\r\n");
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
    let protocol: Option<String> = match rh.get("sec-websocket-protocol") {
        Some(p) if !p.trim().is_empty() => {
            let chosen = p.trim().to_string();
            if !subprotocols.iter().any(|x| x == &chosen) {
                return Err(err("E_WS", format!("ws_exchange: server selected unrequested subprotocol {chosen:?}"), node));
            }
            Some(chosen)
        }
        _ => None,
    };
    let mut use_deflate = false;
    if let Some(ext) = rh.get("sec-websocket-extensions") {
        let ext_l = ext.to_ascii_lowercase();
        if ext_l.trim().is_empty() {
            // none
        } else if !want_deflate {
            return Err(err("E_WS", format!("ws_exchange: server selected unsupported extension {ext:?}"), node));
        } else {
            let mut any_deflate = false;
            for part in ext.split(',') {
                let p = part.trim();
                let mut it = p.split(';');
                let name = it.next().unwrap_or("").trim();
                if name.eq_ignore_ascii_case("permessage-deflate") {
                    any_deflate = true;
                    let mut server_no_ctx = false;
                    for param in it {
                        let pr = param.trim().to_ascii_lowercase();
                        if pr == "server_no_context_takeover" { server_no_ctx = true; }
                        else if pr == "client_no_context_takeover" { /* compatible with stateless encoder */ }
                        else if pr.starts_with("client_max_window_bits") || pr.starts_with("server_max_window_bits") {
                            if let Some((_, val)) = pr.split_once('=') {
                                let v = val.trim_matches('"');
                                if let Ok(bits) = v.parse::<u32>() {
                                    if bits < 9 || bits > 15 { return Err(err("E_WS", format!("ws_exchange: unsupported permessage-deflate window bits {bits}"), node)); }
                                }
                            }
                        } else if !pr.is_empty() {
                            return Err(err("E_WS", format!("ws_exchange: unsupported permessage-deflate parameter {pr:?}"), node));
                        }
                    }
                    if !server_no_ctx {
                        return Err(err("E_WS", "ws_exchange: server permessage-deflate requires context takeover (unsupported)", node));
                    }
                } else if !p.is_empty() {
                    return Err(err("E_WS", format!("ws_exchange: server selected unsupported extension {name:?}"), node));
                }
            }
            if !any_deflate { return Err(err("E_WS", format!("ws_exchange: server selected unsupported extension {ext:?}"), node)); }
            use_deflate = true;
        }
    }
    let mut text_bin_sent = 0usize;
    for m in &sends {
        match m {
            OutMsg::Text(s) => { ws_write_data_frame(&mut stream, 1, s.as_bytes(), true, use_deflate).map_err(|e| ws_err_from(e, node))?; text_bin_sent += 1; }
            OutMsg::Binary(b) => { ws_write_data_frame(&mut stream, 2, b, true, use_deflate).map_err(|e| ws_err_from(e, node))?; text_bin_sent += 1; }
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
        match ws_read_event(&mut stream, &mut st, false, use_deflate) {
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
        ("protocol", match protocol { Some(p) => Value::str(p), None => Value::Nil }),
        ("permessage_deflate", Value::Bool(use_deflate)),
        ("url", Value::str(url)),
    ]))
}

fn ws_send_reply<W: std::io::Write + ?Sized>(w: &mut W, reply: &Value, deflate: bool) -> Result<bool, String> {
    if reply.is_nil() { return Ok(false); }
    if let Some(s) = reply.as_str_ref() { ws_write_data_frame(w, 1, s.as_bytes(), false, deflate)?; return Ok(false); }
    if let Some(b) = reply.as_bytes_ref() { ws_write_data_frame(w, 2, b, false, deflate)?; return Ok(false); }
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
                ws_write_data_frame(w, 1, s.as_bytes(), false, deflate)?;
            }
            "binary" => {
                let b = data.and_then(|v| v.as_bytes_ref()).map(|b| b.to_vec())
                    .or_else(|| data.and_then(|v| v.as_str_ref()).map(|s| s.as_bytes().to_vec()))
                    .ok_or_else(|| "handler binary reply requires bytes data".to_string())?;
                ws_write_data_frame(w, 2, &b, false, deflate)?;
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

fn ws_serve_conn(mut raw_stream: std::net::TcpStream, handler: Value, node: String, holes: Arc<HashMap<String, Value>>, timeout_ms: i64, max_messages: i64, counter: Arc<std::sync::atomic::AtomicI64>, tls_ctx: Option<Arc<TlsServerCtx>>, allow_deflate: bool, allowed_subprotocols: Vec<String>) {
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
    let mut selected_protocol: Option<String> = None;
    if !allowed_subprotocols.is_empty() {
        if let Some(reqp) = headers.get("sec-websocket-protocol") {
            for cand in reqp.split(',') {
                let c = cand.trim();
                if allowed_subprotocols.iter().any(|x| x == c) { selected_protocol = Some(c.to_string()); break; }
            }
            if selected_protocol.is_none() {
                let body = b"{\"code\":\"E_WS\",\"msg\":\"no acceptable websocket subprotocol\"}";
                let hdr = format!("HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = stream.write_all(hdr.as_bytes());
                let _ = stream.write_all(body);
                return;
            }
        }
    }
    let mut use_deflate = false;
    if allow_deflate {
        if let Some(ext) = headers.get("sec-websocket-extensions") {
            for part in ext.split(',') {
                let name = part.split(';').next().unwrap_or("").trim();
                if name.eq_ignore_ascii_case("permessage-deflate") { use_deflate = true; break; }
            }
        }
    }
    let mut resp = format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n");
    if let Some(sp) = &selected_protocol { resp.push_str(&format!("Sec-WebSocket-Protocol: {sp}\r\n")); }
    if use_deflate { resp.push_str("Sec-WebSocket-Extensions: permessage-deflate; server_no_context_takeover; client_no_context_takeover\r\n"); }
    resp.push_str("\r\n");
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
        let ev = match ws_read_event(&mut stream, &mut st, true, use_deflate) { Ok(e) => e, Err(_) => break };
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
                let msg = map_of(vec![("type", Value::str("text")), ("data", Value::str(s)), ("protocol", match &selected_protocol { Some(p) => Value::str(p.as_str()), None => Value::Nil })]);
                match crate::eval::rt::apply_holes(&handler, &[msg], &node, holes.as_ref()) {
                    Ok(reply) => match ws_send_reply(&mut stream, &reply, use_deflate) {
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
                let msg = map_of(vec![("type", Value::str("binary")), ("data", Value::bytes(b)), ("protocol", match &selected_protocol { Some(p) => Value::str(p.as_str()), None => Value::Nil })]);
                match crate::eval::rt::apply_holes(&handler, &[msg], &node, holes.as_ref()) {
                    Ok(reply) => match ws_send_reply(&mut stream, &reply, use_deflate) {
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
    let allow_deflate = opts_map.and_then(|m| m.get("permessage_deflate")).and_then(|v| v.as_bool()).unwrap_or(false);
    let mut allowed_subprotocols: Vec<String> = Vec::new();
    if let Some(sv) = opts_map.and_then(|m| m.get("subprotocols")) {
        let list = sv.as_list_ref().ok_or_else(|| err("E_TYPE", "ws_serve: subprotocols must be a list of strings", node))?;
        for item in list.as_slice().iter() {
            allowed_subprotocols.push(item.as_str_ref().ok_or_else(|| err("E_TYPE", "ws_serve: subprotocols must be strings", node))?.to_string());
        }
    } else if let Some(sp) = opts_map.and_then(|m| m.get("subprotocol")).and_then(|v| v.as_str_ref()) {
        allowed_subprotocols.push(sp.to_string());
    }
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
                let ad = allow_deflate;
                let aps = allowed_subprotocols.clone();
                match std::thread::Builder::new().name("ail2-ws".to_string()).spawn(move || {
                    ws_serve_conn(stream, h, n, hs, timeout_ms, max_messages, mc, tc, ad, aps);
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


// ---------------- HTTP/2 (HPACK + frames; client and server) ----------------
const H2_PREFACE: &[u8; 24] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";
const H2_DATA: u8 = 0;
const H2_HEADERS: u8 = 1;
const H2_PRIORITY: u8 = 2;
const H2_RST_STREAM: u8 = 3;
const H2_SETTINGS: u8 = 4;
const H2_PUSH_PROMISE: u8 = 5;
const H2_PING: u8 = 6;
const H2_GOAWAY: u8 = 7;
const H2_WINDOW_UPDATE: u8 = 8;
const H2_CONTINUATION: u8 = 9;
const H2_END_STREAM: u8 = 0x1;
const H2_ACK: u8 = 0x1;
const H2_END_HEADERS: u8 = 0x4;
const H2_PADDED: u8 = 0x8;
const H2_PRIORITY_FLAG: u8 = 0x20;
const H2_MAX_FRAME_LIMIT: usize = 16 * 1024 * 1024;

const HPACK_STATIC: [(&str, &str); 61] = [
    (":authority", ""), (":method", "GET"), (":method", "POST"), (":path", "/"),
    (":path", "/index.html"), (":scheme", "http"), (":scheme", "https"),
    (":status", "200"), (":status", "204"), (":status", "206"), (":status", "304"),
    (":status", "400"), (":status", "404"), (":status", "500"), ("accept-charset", ""),
    ("accept-encoding", "gzip, deflate"), ("accept-language", ""), ("accept-ranges", ""),
    ("accept", ""), ("access-control-allow-origin", ""), ("age", ""), ("allow", ""),
    ("authorization", ""), ("cache-control", ""), ("content-disposition", ""),
    ("content-encoding", ""), ("content-language", ""), ("content-length", ""),
    ("content-location", ""), ("content-range", ""), ("content-type", ""),
    ("cookie", ""), ("date", ""), ("etag", ""), ("expect", ""), ("expires", ""),
    ("from", ""), ("host", ""), ("if-match", ""), ("if-modified-since", ""),
    ("if-none-match", ""), ("if-range", ""), ("if-unmodified-since", ""),
    ("last-modified", ""), ("link", ""), ("location", ""), ("max-forwards", ""),
    ("proxy-authenticate", ""), ("proxy-authorization", ""), ("range", ""),
    ("referer", ""), ("refresh", ""), ("retry-after", ""), ("server", ""),
    ("set-cookie", ""), ("strict-transport-security", ""), ("transfer-encoding", ""),
    ("user-agent", ""), ("vary", ""), ("via", ""), ("www-authenticate", ""),
];

const HPACK_HUFF: [(u32, u8); 257] = [
    (8184, 13), (8388568, 23), (268435426, 28), (268435427, 28), (268435428, 28), (268435429, 28),
    (268435430, 28), (268435431, 28), (268435432, 28), (16777194, 24), (1073741820, 30), (268435433, 28),
    (268435434, 28), (1073741821, 30), (268435435, 28), (268435436, 28), (268435437, 28), (268435438, 28),
    (268435439, 28), (268435440, 28), (268435441, 28), (268435442, 28), (1073741822, 30), (268435443, 28),
    (268435444, 28), (268435445, 28), (268435446, 28), (268435447, 28), (268435448, 28), (268435449, 28),
    (268435450, 28), (268435451, 28), (20, 6), (1016, 10), (1017, 10), (4090, 12),
    (8185, 13), (21, 6), (248, 8), (2042, 11), (1018, 10), (1019, 10),
    (249, 8), (2043, 11), (250, 8), (22, 6), (23, 6), (24, 6),
    (0, 5), (1, 5), (2, 5), (25, 6), (26, 6), (27, 6),
    (28, 6), (29, 6), (30, 6), (31, 6), (92, 7), (251, 8),
    (32764, 15), (32, 6), (4091, 12), (1020, 10), (8186, 13), (33, 6),
    (93, 7), (94, 7), (95, 7), (96, 7), (97, 7), (98, 7),
    (99, 7), (100, 7), (101, 7), (102, 7), (103, 7), (104, 7),
    (105, 7), (106, 7), (107, 7), (108, 7), (109, 7), (110, 7),
    (111, 7), (112, 7), (113, 7), (114, 7), (252, 8), (115, 7),
    (253, 8), (8187, 13), (524272, 19), (8188, 13), (16380, 14), (34, 6),
    (32765, 15), (3, 5), (35, 6), (4, 5), (36, 6), (5, 5),
    (37, 6), (38, 6), (39, 6), (6, 5), (116, 7), (117, 7),
    (40, 6), (41, 6), (42, 6), (7, 5), (43, 6), (118, 7),
    (44, 6), (8, 5), (9, 5), (45, 6), (119, 7), (120, 7),
    (121, 7), (122, 7), (123, 7), (32766, 15), (2044, 11), (16381, 14),
    (8189, 13), (268435452, 28), (1048550, 20), (4194258, 22), (1048551, 20), (1048552, 20),
    (4194259, 22), (4194260, 22), (4194261, 22), (8388569, 23), (4194262, 22), (8388570, 23),
    (8388571, 23), (8388572, 23), (8388573, 23), (8388574, 23), (16777195, 24), (8388575, 23),
    (16777196, 24), (16777197, 24), (4194263, 22), (8388576, 23), (16777198, 24), (8388577, 23),
    (8388578, 23), (8388579, 23), (8388580, 23), (2097116, 21), (4194264, 22), (8388581, 23),
    (4194265, 22), (8388582, 23), (8388583, 23), (16777199, 24), (4194266, 22), (2097117, 21),
    (1048553, 20), (4194267, 22), (4194268, 22), (8388584, 23), (8388585, 23), (2097118, 21),
    (8388586, 23), (4194269, 22), (4194270, 22), (16777200, 24), (2097119, 21), (4194271, 22),
    (8388587, 23), (8388588, 23), (2097120, 21), (2097121, 21), (4194272, 22), (2097122, 21),
    (8388589, 23), (4194273, 22), (8388590, 23), (8388591, 23), (1048554, 20), (4194274, 22),
    (4194275, 22), (4194276, 22), (8388592, 23), (4194277, 22), (4194278, 22), (8388593, 23),
    (67108832, 26), (67108833, 26), (1048555, 20), (524273, 19), (4194279, 22), (8388594, 23),
    (4194280, 22), (33554412, 25), (67108834, 26), (67108835, 26), (67108836, 26), (134217694, 27),
    (134217695, 27), (67108837, 26), (16777201, 24), (33554413, 25), (524274, 19), (2097123, 21),
    (67108838, 26), (134217696, 27), (134217697, 27), (67108839, 26), (134217698, 27), (16777202, 24),
    (2097124, 21), (2097125, 21), (67108840, 26), (67108841, 26), (268435453, 28), (134217699, 27),
    (134217700, 27), (134217701, 27), (1048556, 20), (16777203, 24), (1048557, 20), (2097126, 21),
    (4194281, 22), (2097127, 21), (2097128, 21), (8388595, 23), (4194282, 22), (4194283, 22),
    (33554414, 25), (33554415, 25), (16777204, 24), (16777205, 24), (67108842, 26), (8388596, 23),
    (67108843, 26), (134217702, 27), (67108844, 26), (67108845, 26), (134217703, 27), (134217704, 27),
    (134217705, 27), (134217706, 27), (134217707, 27), (268435454, 28), (134217708, 27), (134217709, 27),
    (134217710, 27), (134217711, 27), (134217712, 27), (67108846, 26), (1073741823, 30),
];

struct HpackHuffNode { left: i32, right: i32, sym: i32 }
struct HpackHuff { nodes: Vec<HpackHuffNode> }

fn hpack_huff() -> &'static HpackHuff {
    static H: OnceLock<HpackHuff> = OnceLock::new();
    H.get_or_init(|| {
        let mut nodes = vec![HpackHuffNode { left: -1, right: -1, sym: -1 }];
        for (sym, &(code, bits)) in HPACK_HUFF.iter().enumerate() {
            let mut cur = 0usize;
            for i in (0..bits as u32).rev() {
                let bit = (code >> i) & 1;
                let child = if bit == 0 { nodes[cur].left } else { nodes[cur].right };
                let next = if child >= 0 { child as usize } else {
                    let idx = nodes.len();
                    nodes.push(HpackHuffNode { left: -1, right: -1, sym: -1 });
                    if bit == 0 { nodes[cur].left = idx as i32; } else { nodes[cur].right = idx as i32; }
                    idx
                };
                cur = next;
            }
            nodes[cur].sym = sym as i32;
        }
        HpackHuff { nodes }
    })
}

fn hpack_huff_decode(data: &[u8]) -> Result<Vec<u8>, String> {
    let h = hpack_huff();
    let mut out = Vec::new();
    let mut cur = 0usize;
    let mut depth = 0usize;
    let mut ones = true;
    for &byte in data {
        for i in (0..8u32).rev() {
            let bit = (byte >> i) & 1;
            if bit == 0 { ones = false; }
            let next = if bit == 0 { h.nodes[cur].left } else { h.nodes[cur].right };
            if next < 0 { return Err("invalid HPACK huffman code".into()); }
            cur = next as usize;
            depth += 1;
            let sym = h.nodes[cur].sym;
            if sym >= 0 {
                if sym == 256 { return Err("invalid HPACK huffman EOS in string".into()); }
                out.push(sym as u8);
                if out.len() > 16 * 1024 * 1024 { return Err("HPACK huffman string too large".into()); }
                cur = 0; depth = 0; ones = true;
            }
            if depth > 30 { return Err("invalid HPACK huffman code".into()); }
        }
    }
    if depth > 7 || (depth > 0 && !ones) { return Err("invalid HPACK huffman padding".into()); }
    Ok(out)
}

fn hpack_put_int(out: &mut Vec<u8>, first_mask: u8, prefix: u8, mut val: usize) {
    let max = (1usize << prefix) - 1;
    if val < max { out.push(first_mask | val as u8); return; }
    out.push(first_mask | max as u8);
    val -= max;
    while val >= 128 { out.push(((val & 0x7f) as u8) | 0x80); val >>= 7; }
    out.push(val as u8);
}

fn hpack_get_int_rest(data: &[u8], pos: &mut usize, first: u8, prefix: u8) -> Result<usize, String> {
    let max = (1usize << prefix) - 1;
    let mut val = (first as usize) & max;
    if val < max { return Ok(val); }
    let mut m = 0u32;
    loop {
        if *pos >= data.len() { return Err("truncated HPACK integer".into()); }
        let b = data[*pos];
        *pos += 1;
        val = val.checked_add(((b & 0x7f) as usize).checked_shl(m).ok_or_else(|| "HPACK integer overflow".to_string())?)
            .ok_or_else(|| "HPACK integer overflow".to_string())?;
        m += 7;
        if b & 0x80 == 0 { break; }
        if m > 56 { return Err("HPACK integer overflow".into()); }
    }
    Ok(val)
}

fn hpack_put_str(out: &mut Vec<u8>, s: &str) {
    let b = s.as_bytes();
    hpack_put_int(out, 0x00, 7, b.len());
    out.extend_from_slice(b);
}

fn hpack_get_str(data: &[u8], pos: &mut usize) -> Result<String, String> {
    if *pos >= data.len() { return Err("truncated HPACK string".into()); }
    let first = data[*pos];
    *pos += 1;
    let huff = first & 0x80 != 0;
    let len = hpack_get_int_rest(data, pos, first, 7)?;
    if pos.checked_add(len).map(|x| x > data.len()).unwrap_or(true) { return Err("truncated HPACK string".into()); }
    let raw = &data[*pos..*pos + len];
    *pos += len;
    let bytes = if huff { hpack_huff_decode(raw)? } else { raw.to_vec() };
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn hpack_static_lookup(idx: usize) -> Option<(String, String)> {
    if idx >= 1 && idx <= 61 {
        let (n, v) = HPACK_STATIC[idx - 1];
        Some((n.to_string(), v.to_string()))
    } else { None }
}
fn hpack_static_exact(name: &str, value: &str) -> Option<usize> {
    for (i, (n, v)) in HPACK_STATIC.iter().enumerate() {
        if *n == name && *v == value { return Some(i + 1); }
    }
    None
}
fn hpack_static_name(name: &str) -> Option<usize> {
    for (i, (n, _)) in HPACK_STATIC.iter().enumerate() {
        if *n == name { return Some(i + 1); }
    }
    None
}

struct HpackDecoder {
    dyn_tab: std::collections::VecDeque<(String, String)>,
    dyn_size: usize,
    dyn_max: usize,
}
impl HpackDecoder {
    fn new() -> Self { HpackDecoder { dyn_tab: std::collections::VecDeque::new(), dyn_size: 0, dyn_max: 4096 } }
    fn lookup(&self, idx: usize) -> Result<(String, String), String> {
        if idx == 0 { return Err("HPACK index 0".into()); }
        if let Some(e) = hpack_static_lookup(idx) { return Ok(e); }
        let di = idx - 62;
        self.dyn_tab.get(di).cloned().ok_or_else(|| format!("HPACK index {idx} out of range"))
    }
    fn insert(&mut self, name: String, value: String) {
        let sz = name.len() + value.len() + 32;
        if sz > self.dyn_max { return; }
        self.dyn_tab.push_front((name, value));
        self.dyn_size += sz;
        while self.dyn_size > self.dyn_max {
            if let Some((n, v)) = self.dyn_tab.pop_back() { self.dyn_size -= n.len() + v.len() + 32; } else { break; }
        }
    }
    fn set_max(&mut self, m: usize) {
        self.dyn_max = m;
        while self.dyn_size > self.dyn_max {
            if let Some((n, v)) = self.dyn_tab.pop_back() { self.dyn_size -= n.len() + v.len() + 32; } else { break; }
        }
    }
    fn decode(&mut self, block: &[u8]) -> Result<Vec<(String, String)>, String> {
        let mut out = Vec::new();
        let mut pos = 0usize;
        while pos < block.len() {
            let b = block[pos];
            if b & 0x80 != 0 {
                pos += 1;
                let idx = hpack_get_int_rest(block, &mut pos, b, 7)?;
                let (n, v) = self.lookup(idx)?;
                out.push((n, v));
            } else if b & 0x40 != 0 {
                pos += 1;
                let idx = hpack_get_int_rest(block, &mut pos, b, 6)?;
                let name = if idx == 0 { hpack_get_str(block, &mut pos)? } else { self.lookup(idx)?.0 };
                let value = hpack_get_str(block, &mut pos)?;
                self.insert(name.clone(), value.clone());
                out.push((name, value));
            } else if b & 0x20 != 0 {
                pos += 1;
                let m = hpack_get_int_rest(block, &mut pos, b, 5)?;
                if m > 4096 { return Err(format!("HPACK dynamic table size update {m} exceeds 4096")); }
                self.set_max(m);
            } else {
                pos += 1;
                let idx = hpack_get_int_rest(block, &mut pos, b, 4)?;
                let name = if idx == 0 { hpack_get_str(block, &mut pos)? } else { self.lookup(idx)?.0 };
                let value = hpack_get_str(block, &mut pos)?;
                out.push((name, value));
            }
            if out.len() > 10000 { return Err("too many HTTP/2 headers".into()); }
        }
        Ok(out)
    }
}

fn hpack_encode_headers(headers: &[(String, String)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, value) in headers {
        let lname = name.to_ascii_lowercase();
        if let Some(idx) = hpack_static_exact(&lname, value) {
            if idx < 127 { out.push(0x80 | idx as u8); continue; }
        }
        if let Some(nidx) = hpack_static_name(&lname) {
            hpack_put_int(&mut out, 0x00, 4, nidx);
        } else {
            hpack_put_int(&mut out, 0x00, 4, 0);
            hpack_put_str(&mut out, &lname);
        }
        hpack_put_str(&mut out, value);
    }
    out
}

fn h2_write_frame<W: std::io::Write + ?Sized>(w: &mut W, typ: u8, flags: u8, stream_id: u32, payload: &[u8]) -> Result<(), String> {
    use std::io::Write;
    if payload.len() > 0xffffff { return Err("HTTP/2 frame too large".into()); }
    let mut hdr = [0u8; 9];
    let len = payload.len();
    hdr[0] = (len >> 16) as u8;
    hdr[1] = (len >> 8) as u8;
    hdr[2] = len as u8;
    hdr[3] = typ;
    hdr[4] = flags;
    hdr[5..9].copy_from_slice(&(stream_id & 0x7fff_ffff).to_be_bytes());
    w.write_all(&hdr).map_err(|e| format!("HTTP/2 write: {e}"))?;
    if !payload.is_empty() { w.write_all(payload).map_err(|e| format!("HTTP/2 write: {e}"))?; }
    w.flush().map_err(|e| format!("HTTP/2 flush: {e}"))?;
    Ok(())
}

fn h2_read_exact_opt<R: std::io::Read + ?Sized>(r: &mut R, buf: &mut [u8]) -> Result<bool, String> {
    let mut off = 0usize;
    while off < buf.len() {
        match r.read(&mut buf[off..]) {
            Ok(0) => {
                if off == 0 { return Ok(false); }
                return Err("HTTP/2: unexpected EOF".into());
            }
            Ok(n) => off += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(format!("HTTP/2 read: {e}")),
        }
    }
    Ok(true)
}

struct H2Frame { typ: u8, flags: u8, stream_id: u32, payload: Vec<u8> }

fn h2_read_frame<R: std::io::Read + ?Sized>(r: &mut R) -> Result<Option<H2Frame>, String> {
    let mut hdr = [0u8; 9];
    if !h2_read_exact_opt(r, &mut hdr)? { return Ok(None); }
    let len = ((hdr[0] as usize) << 16) | ((hdr[1] as usize) << 8) | hdr[2] as usize;
    if len > H2_MAX_FRAME_LIMIT { return Err(format!("HTTP/2 frame too large ({len})")); }
    let typ = hdr[3];
    let flags = hdr[4];
    let stream_id = u32::from_be_bytes([hdr[5], hdr[6], hdr[7], hdr[8]]) & 0x7fff_ffff;
    let mut payload = vec![0u8; len];
    if len > 0 && !h2_read_exact_opt(r, &mut payload)? { return Err("HTTP/2: unexpected EOF in frame".into()); }
    Ok(Some(H2Frame { typ, flags, stream_id, payload }))
}

#[derive(Clone)]
struct H2PeerSettings {
    header_table_size: usize,
    enable_push: bool,
    max_concurrent: u32,
    initial_window: i64,
    max_frame_size: usize,
    max_header_list: usize,
}
impl Default for H2PeerSettings {
    fn default() -> Self {
        H2PeerSettings { header_table_size: 4096, enable_push: true, max_concurrent: u32::MAX, initial_window: 65535, max_frame_size: 16384, max_header_list: usize::MAX }
    }
}

fn h2_apply_settings(peer: &mut H2PeerSettings, payload: &[u8]) -> Result<(), String> {
    if payload.len() % 6 != 0 { return Err("invalid HTTP/2 SETTINGS length".into()); }
    let mut p = 0usize;
    while p + 6 <= payload.len() {
        let id = u16::from_be_bytes([payload[p], payload[p + 1]]);
        let val = u32::from_be_bytes([payload[p + 2], payload[p + 3], payload[p + 4], payload[p + 5]]);
        p += 6;
        match id {
            1 => peer.header_table_size = val as usize,
            2 => { if val > 1 { return Err("invalid SETTINGS_ENABLE_PUSH".into()); } peer.enable_push = val == 1; }
            3 => peer.max_concurrent = val,
            4 => { if val > 0x7fff_ffff { return Err("invalid SETTINGS_INITIAL_WINDOW_SIZE".into()); } peer.initial_window = val as i64; }
            5 => { if !(16384..=0xffffff).contains(&val) { return Err("invalid SETTINGS_MAX_FRAME_SIZE".into()); } peer.max_frame_size = val as usize; }
            6 => peer.max_header_list = val as usize,
            _ => {}
        }
    }
    Ok(())
}

fn h2_headers_fragment(payload: &[u8], flags: u8) -> Result<Vec<u8>, String> {
    let mut off = 0usize;
    let mut end = payload.len();
    if flags & H2_PADDED != 0 {
        if payload.is_empty() { return Err("bad padded HEADERS".into()); }
        let pad = payload[0] as usize;
        off = 1;
        if pad > end.saturating_sub(off) { return Err("bad HEADERS padding".into()); }
        end -= pad;
    }
    if flags & H2_PRIORITY_FLAG != 0 {
        if off + 5 > end { return Err("bad HEADERS priority".into()); }
        off += 5;
    }
    if off > end { return Err("bad HEADERS payload".into()); }
    Ok(payload[off..end].to_vec())
}

fn h2_data_fragment(payload: &[u8], flags: u8) -> Result<Vec<u8>, String> {
    let mut off = 0usize;
    let mut end = payload.len();
    if flags & H2_PADDED != 0 {
        if payload.is_empty() { return Err("bad padded DATA".into()); }
        let pad = payload[0] as usize;
        off = 1;
        if pad > end.saturating_sub(off) { return Err("bad DATA padding".into()); }
        end -= pad;
    }
    Ok(payload[off..end].to_vec())
}

fn h2_window_update<W: std::io::Write + ?Sized>(w: &mut W, stream_id: u32, inc: u32) -> Result<(), String> {
    if inc == 0 { return Ok(()); }
    let inc = inc.min(0x7fff_ffff);
    let p = inc.to_be_bytes();
    h2_write_frame(w, H2_WINDOW_UPDATE, 0, stream_id, &p)
}

fn h2_goaway_code(payload: &[u8]) -> (u32, u32) {
    if payload.len() < 8 { return (0, 0); }
    let last = u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]) & 0x7fff_ffff;
    let code = u32::from_be_bytes([payload[4], payload[5], payload[6], payload[7]]);
    (last, code)
}

fn h2_request_headers(host: &str, port: u16, path: &str, scheme: &str, method: &str, headers: &[(String, String)], body_len: Option<usize>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    out.push((":method".to_string(), method.to_string()));
    out.push((":scheme".to_string(), scheme.to_string()));
    out.push((":authority".to_string(), http_host_header(host, port, scheme)));
    out.push((":path".to_string(), path.to_string()));
    let mut has_ua = false;
    let mut has_accept = false;
    for (k, v) in headers {
        let lk = k.to_ascii_lowercase();
        if matches!(lk.as_str(), "host" | "connection" | "proxy-connection" | "keep-alive" | "transfer-encoding" | "upgrade" | "content-length" | "te" | "trailer") { continue; }
        if lk == "user-agent" { has_ua = true; }
        if lk == "accept" { has_accept = true; }
        out.push((lk, v.clone()));
    }
    if !has_ua { out.push(("user-agent".to_string(), "ail2".to_string())); }
    if !has_accept { out.push(("accept".to_string(), "*/*".to_string())); }
    if let Some(n) = body_len { out.push(("content-length".to_string(), n.to_string())); }
    out
}

fn h2_client_request<S: std::io::Read + std::io::Write + ?Sized>(stream: &mut S, host: &str, port: u16, path: &str, scheme: &str, method: &str, headers: &[(String, String)], body: Option<&[u8]>, _timeout_s: i64) -> Result<(u16, BTreeMap<String, String>, Vec<u8>), String> {
    use std::io::Write;
    let cap = 128 * 1024 * 1024;
    stream.write_all(H2_PREFACE).map_err(|e| format!("HTTP/2 write preface: {e}"))?;
    h2_write_frame(stream, H2_SETTINGS, 0, 0, &[])?;
    let mut peer = H2PeerSettings::default();
    let mut deferred: std::collections::VecDeque<H2Frame> = std::collections::VecDeque::new();
    loop {
        let f = h2_read_frame(stream)?.ok_or_else(|| "HTTP/2: connection closed before server SETTINGS".to_string())?;
        match f.typ {
            H2_SETTINGS => {
                if f.flags & H2_ACK != 0 { continue; }
                h2_apply_settings(&mut peer, &f.payload)?;
                h2_write_frame(stream, H2_SETTINGS, H2_ACK, 0, &[])?;
                break;
            }
            H2_PING => { if f.flags & H2_ACK == 0 { h2_write_frame(stream, H2_PING, H2_ACK, 0, &f.payload)?; } }
            H2_GOAWAY => return Err("HTTP/2: server sent GOAWAY before response".into()),
            _ => deferred.push_back(f),
        }
    }
    let body_bytes: &[u8] = body.unwrap_or(&[]);
    let req_headers = h2_request_headers(host, port, path, scheme, method, headers, if body.is_some() || matches!(method, "POST" | "PUT" | "PATCH") { Some(body_bytes.len()) } else { None });
    let block = hpack_encode_headers(&req_headers);
    let mut hf = H2_END_HEADERS;
    if body_bytes.is_empty() { hf |= H2_END_STREAM; }
    h2_write_frame(stream, H2_HEADERS, hf, 1, &block)?;
    let mut send_window = peer.initial_window;
    let mut conn_window: i64 = 65535;
    let mut off = 0usize;
    while off < body_bytes.len() {
        let avail = send_window.min(conn_window).min(peer.max_frame_size as i64);
        if avail <= 0 {
            let f = h2_read_frame(stream)?.ok_or_else(|| "HTTP/2: connection closed while sending body".to_string())?;
            match f.typ {
                H2_SETTINGS => {
                    if f.flags & H2_ACK == 0 {
                        let old = peer.initial_window;
                        h2_apply_settings(&mut peer, &f.payload)?;
                        send_window += peer.initial_window - old;
                        h2_write_frame(stream, H2_SETTINGS, H2_ACK, 0, &[])?;
                    }
                }
                H2_PING => { if f.flags & H2_ACK == 0 { h2_write_frame(stream, H2_PING, H2_ACK, 0, &f.payload)?; } }
                H2_WINDOW_UPDATE => {
                    if f.payload.len() >= 4 {
                        let inc = (u32::from_be_bytes([f.payload[0], f.payload[1], f.payload[2], f.payload[3]]) & 0x7fff_ffff) as i64;
                        if f.stream_id == 0 { conn_window += inc; } else if f.stream_id == 1 { send_window += inc; }
                    }
                }
                H2_GOAWAY => { let (_, code) = h2_goaway_code(&f.payload); return Err(format!("HTTP/2: GOAWAY code {code} while sending body")); }
                H2_RST_STREAM if f.stream_id == 1 => return Err("HTTP/2: request stream reset".into()),
                _ => deferred.push_back(f),
            }
            continue;
        }
        let chunk = (body_bytes.len() - off).min(avail as usize).min(peer.max_frame_size);
        let last = off + chunk == body_bytes.len();
        h2_write_frame(stream, H2_DATA, if last { H2_END_STREAM } else { 0 }, 1, &body_bytes[off..off + chunk])?;
        off += chunk; send_window -= chunk as i64; conn_window -= chunk as i64;
    }
    let mut decoder = HpackDecoder::new();
    let mut hdr_frag: Vec<u8> = Vec::new();
    let mut got_headers = false;
    let mut status: u16 = 0;
    let mut resp_headers: BTreeMap<String, String> = BTreeMap::new();
    let mut body_out: Vec<u8> = Vec::new();
    let mut end_stream = false;
    while !(got_headers && end_stream) {
        let f = if let Some(f) = deferred.pop_front() { f } else {
            match h2_read_frame(stream)? {
                Some(f) => f,
                None => {
                    if got_headers && end_stream { break; }
                    return Err("HTTP/2: connection closed before response complete".into());
                }
            }
        };
        match f.typ {
            H2_DATA => {
                if f.stream_id == 1 {
                    let data = h2_data_fragment(&f.payload, f.flags)?;
                    if body_out.len() + data.len() > cap { return Err("HTTP/2: response body exceeds limit".into()); }
                    body_out.extend_from_slice(&data);
                    if f.flags & H2_END_STREAM != 0 {
                        end_stream = true;
                    } else if !f.payload.is_empty() {
                        h2_window_update(stream, 0, f.payload.len() as u32)?;
                        h2_window_update(stream, 1, f.payload.len() as u32)?;
                    }
                }
            }
            H2_HEADERS => {
                if f.stream_id == 1 {
                    let frag = h2_headers_fragment(&f.payload, f.flags)?;
                    hdr_frag.extend_from_slice(&frag);
                    if f.flags & H2_END_STREAM != 0 { end_stream = true; }
                    if f.flags & H2_END_HEADERS != 0 {
                        let hdrs = decoder.decode(&hdr_frag)?;
                        hdr_frag.clear();
                        let mut st: Option<u16> = None;
                        let mut hs: BTreeMap<String, String> = BTreeMap::new();
                        for (k, v) in hdrs {
                            if k == ":status" { st = v.parse::<u16>().ok(); }
                            else if !k.starts_with(':') {
                                hs.entry(k).and_modify(|old: &mut String| { old.push_str(", "); old.push_str(&v); }).or_insert(v);
                            }
                        }
                        let st = st.ok_or_else(|| "HTTP/2: response missing :status".to_string())?;
                        if (100..200).contains(&st) && st != 101 {
                        } else {
                            status = st; resp_headers = hs; got_headers = true;
                        }
                    }
                }
            }
            H2_CONTINUATION => {
                if f.stream_id == 1 {
                    hdr_frag.extend_from_slice(&f.payload);
                    if f.flags & H2_END_HEADERS != 0 {
                        let hdrs = decoder.decode(&hdr_frag)?;
                        hdr_frag.clear();
                        let mut st: Option<u16> = None;
                        let mut hs: BTreeMap<String, String> = BTreeMap::new();
                        for (k, v) in hdrs {
                            if k == ":status" { st = v.parse::<u16>().ok(); }
                            else if !k.starts_with(':') {
                                hs.entry(k).and_modify(|old: &mut String| { old.push_str(", "); old.push_str(&v); }).or_insert(v);
                            }
                        }
                        let st = st.ok_or_else(|| "HTTP/2: response missing :status".to_string())?;
                        if (100..200).contains(&st) && st != 101 {
                        } else {
                            status = st; resp_headers = hs; got_headers = true;
                        }
                    }
                }
            }
            H2_SETTINGS => {
                if f.flags & H2_ACK == 0 {
                    let old = peer.initial_window;
                    h2_apply_settings(&mut peer, &f.payload)?;
                    send_window += peer.initial_window - old;
                    h2_write_frame(stream, H2_SETTINGS, H2_ACK, 0, &[])?;
                }
            }
            H2_PING => { if f.flags & H2_ACK == 0 { h2_write_frame(stream, H2_PING, H2_ACK, 0, &f.payload)?; } }
            H2_WINDOW_UPDATE => {
                if f.payload.len() >= 4 {
                    let inc = (u32::from_be_bytes([f.payload[0], f.payload[1], f.payload[2], f.payload[3]]) & 0x7fff_ffff) as i64;
                    if f.stream_id == 0 { conn_window += inc; } else if f.stream_id == 1 { send_window += inc; }
                }
            }
            H2_RST_STREAM => {
                if f.stream_id == 1 {
                    let code = if f.payload.len() >= 4 { u32::from_be_bytes([f.payload[0], f.payload[1], f.payload[2], f.payload[3]]) } else { 0 };
                    return Err(format!("HTTP/2: stream reset by server (error code {code})"));
                }
            }
            H2_GOAWAY => {
                let (last, code) = h2_goaway_code(&f.payload);
                if !(got_headers && end_stream) {
                    return Err(format!("HTTP/2: GOAWAY (last stream {last}, error code {code})"));
                }
            }
            _ => {}
        }
    }
    Ok((status, resp_headers, body_out))
}

fn http2_client_request<S: std::io::Read + std::io::Write + ?Sized>(stream: &mut S, host: &str, port: u16, path: &str, scheme: &str, method: &str, headers: &[(String, String)], body: Option<&[u8]>, timeout_s: i64) -> Result<(u16, BTreeMap<String, String>, Vec<u8>), String> {
    h2_client_request(stream, host, port, path, scheme, method, headers, body, timeout_s)
}

struct H2ServerStream {
    method: String,
    path: String,
    raw_path: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
    end_stream: bool,
    done_headers: bool,
}

impl H2ServerStream {
    fn new() -> Self {
        H2ServerStream { method: String::new(), path: String::new(), raw_path: String::new(), headers: BTreeMap::new(), body: Vec::new(), end_stream: false, done_headers: false }
    }
}

fn h2_server_handle_headers(st: &mut H2ServerStream, hdrs: Vec<(String, String)>) {
    for (k, v) in hdrs {
        match k.as_str() {
            ":method" => st.method = v,
            ":path" => {
                st.raw_path = v.clone();
                let (p, _q) = match v.find('?') { Some(i) => (v[..i].to_string(), v[i + 1..].to_string()), None => (v.clone(), String::new()) };
                st.path = p;
            }
            _ if k.starts_with(':') => {}
            _ => { st.headers.entry(k).and_modify(|old: &mut String| { old.push_str(", "); old.push_str(&v); }).or_insert(v); }
        }
    }
    st.done_headers = true;
}

fn h2_server_build_req(st: &H2ServerStream, tls_on: bool) -> Value {
    let raw_path = st.raw_path.clone();
    let (path, query) = match raw_path.find('?') {
        Some(i) => (raw_path[..i].to_string(), raw_path[i + 1..].to_string()),
        None => (raw_path.clone(), String::new()),
    };
    let mut req = BTreeMap::new();
    req.insert("method".to_string(), Value::str(st.method.as_str()));
    req.insert("path".to_string(), Value::str(path));
    req.insert("raw_path".to_string(), Value::str(raw_path));
    req.insert("query".to_string(), Value::str(query));
    req.insert("version".to_string(), Value::str("HTTP/2.0"));
    req.insert("tls".to_string(), Value::Bool(tls_on));
    let hv: BTreeMap<String, Value> = st.headers.iter().map(|(k, v)| (k.clone(), Value::str(v.as_str()))).collect();
    req.insert("headers".to_string(), Value::map(hv));
    req.insert("body".to_string(), Value::str(String::from_utf8_lossy(&st.body).into_owned()));
    req.insert("body_bytes".to_string(), Value::bytes(st.body.clone()));
    Value::map(req)
}

fn h2_send_server_response<S: std::io::Read + std::io::Write + ?Sized>(
    stream: &mut S, stream_id: u32, status: u16, headers: &[(String, String)], body: &[u8],
    peer: &H2PeerSettings, conn_window: &mut i64,
    deferred: &mut std::collections::VecDeque<H2Frame>, aborted: &mut bool,
) -> Result<(), String> {
    let mut hlist: Vec<(String, String)> = Vec::new();
    hlist.push((":status".to_string(), status.to_string()));
    let no_body_status = status == 204 || status == 304 || (100..200).contains(&status);
    let mut has_cl = false;
    for (k, v) in headers {
        let lk = k.to_ascii_lowercase();
        if matches!(lk.as_str(), "connection" | "keep-alive" | "proxy-connection" | "transfer-encoding" | "upgrade") { continue; }
        if lk == "content-length" { has_cl = true; }
        hlist.push((lk, v.clone()));
    }
    if !has_cl && !no_body_status {
        hlist.push(("content-length".to_string(), body.len().to_string()));
    }
    let block = hpack_encode_headers(&hlist);
    let mut hf = H2_END_HEADERS;
    if body.is_empty() || no_body_status { hf |= H2_END_STREAM; }
    h2_write_frame(stream, H2_HEADERS, hf, stream_id, &block)?;
    if body.is_empty() || no_body_status { return Ok(()); }
    let mut stream_window = peer.initial_window;
    let mut off = 0usize;
    while off < body.len() {
        let avail = stream_window.min(*conn_window).min(peer.max_frame_size as i64);
        if avail <= 0 {
            let f = match h2_read_frame(stream)? { Some(f) => f, None => return Err("HTTP/2: connection closed while sending response".into()) };
            match f.typ {
                H2_SETTINGS => {
                    if f.flags & H2_ACK == 0 {
                        let old = peer.initial_window;
                        let mut p2 = peer.clone();
                        h2_apply_settings(&mut p2, &f.payload)?;
                        stream_window += p2.initial_window - old;
                        h2_write_frame(stream, H2_SETTINGS, H2_ACK, 0, &[])?;
                    }
                }
                H2_PING => { if f.flags & H2_ACK == 0 { h2_write_frame(stream, H2_PING, H2_ACK, 0, &f.payload)?; } }
                H2_WINDOW_UPDATE => {
                    if f.payload.len() >= 4 {
                        let inc = (u32::from_be_bytes([f.payload[0], f.payload[1], f.payload[2], f.payload[3]]) & 0x7fff_ffff) as i64;
                        if f.stream_id == 0 { *conn_window += inc; } else if f.stream_id == stream_id { stream_window += inc; }
                    }
                }
                H2_RST_STREAM => { if f.stream_id == stream_id { *aborted = true; return Ok(()); } }
                H2_GOAWAY => { return Err("HTTP/2: GOAWAY while sending response".into()); }
                _ => deferred.push_back(f),
            }
            continue;
        }
        let chunk = (body.len() - off).min(avail as usize).min(peer.max_frame_size);
        let last = off + chunk == body.len();
        h2_write_frame(stream, H2_DATA, if last { H2_END_STREAM } else { 0 }, stream_id, &body[off..off + chunk])?;
        off += chunk; stream_window -= chunk as i64; *conn_window -= chunk as i64;
    }
    Ok(())
}

fn http2_serve_stream<S: std::io::Read + std::io::Write + ?Sized>(
    stream: &mut S, handler: &Value, node: &str, holes: &HashMap<String, Value>,
    timeout_ms: i64, counter: &std::sync::atomic::AtomicI64, max_requests: i64, tls_on: bool,
) -> Result<(), String> {
    use std::io::Write;
    use std::sync::atomic::Ordering;
    let _ = timeout_ms;
    let mut preface = [0u8; 24];
    if !h2_read_exact_opt(stream, &mut preface)? { return Ok(()); }
    if &preface != H2_PREFACE { return Err("not an HTTP/2 connection preface".into()); }
    h2_write_frame(stream, H2_SETTINGS, 0, 0, &[])?;
    let mut peer = H2PeerSettings::default();
    let mut decoder = HpackDecoder::new();
    let mut streams: BTreeMap<u32, H2ServerStream> = BTreeMap::new();
    let mut pending_headers: Option<(u32, Vec<u8>, bool)> = None;
    let mut deferred: std::collections::VecDeque<H2Frame> = std::collections::VecDeque::new();
    let mut conn_window: i64 = 65535;
    let body_cap = 16 * 1024 * 1024;
    loop {
        if max_requests > 0 && counter.load(Ordering::SeqCst) >= max_requests { break; }
        let f = if let Some(f) = deferred.pop_front() { f } else {
            match h2_read_frame(stream)? { Some(f) => f, None => break }
        };
        match f.typ {
            H2_SETTINGS => {
                if f.flags & H2_ACK == 0 {
                    h2_apply_settings(&mut peer, &f.payload)?;
                    h2_write_frame(stream, H2_SETTINGS, H2_ACK, 0, &[])?;
                }
            }
            H2_PING => { if f.flags & H2_ACK == 0 { h2_write_frame(stream, H2_PING, H2_ACK, 0, &f.payload)?; } }
            H2_WINDOW_UPDATE => {
                if f.payload.len() >= 4 && f.stream_id == 0 {
                    let inc = (u32::from_be_bytes([f.payload[0], f.payload[1], f.payload[2], f.payload[3]]) & 0x7fff_ffff) as i64;
                    conn_window += inc;
                }
            }
            H2_GOAWAY => break,
            H2_RST_STREAM => { if f.stream_id != 0 { streams.remove(&f.stream_id); } }
            H2_HEADERS => {
                if f.stream_id == 0 { return Err("HTTP/2: HEADERS on stream 0".into()); }
                let frag = h2_headers_fragment(&f.payload, f.flags)?;
                let end_stream = f.flags & H2_END_STREAM != 0;
                if pending_headers.is_some() { return Err("HTTP/2: HEADERS while CONTINUATION pending".into()); }
                if f.flags & H2_END_HEADERS != 0 {
                    let hdrs = decoder.decode(&frag)?;
                    let st = streams.entry(f.stream_id).or_insert_with(H2ServerStream::new);
                    h2_server_handle_headers(st, hdrs);
                    if end_stream { st.end_stream = true; }
                } else {
                    pending_headers = Some((f.stream_id, frag, end_stream));
                }
            }
            H2_CONTINUATION => {
                let Some((pid, mut buf, pend_end)) = pending_headers.take() else { return Err("HTTP/2: unexpected CONTINUATION".into()); };
                if pid != f.stream_id { return Err("HTTP/2: CONTINUATION on wrong stream".into()); }
                buf.extend_from_slice(&f.payload);
                if f.flags & H2_END_HEADERS != 0 {
                    let hdrs = decoder.decode(&buf)?;
                    let st = streams.entry(pid).or_insert_with(H2ServerStream::new);
                    h2_server_handle_headers(st, hdrs);
                    if pend_end { st.end_stream = true; }
                } else {
                    pending_headers = Some((pid, buf, pend_end));
                }
            }
            H2_DATA => {
                if f.stream_id != 0 {
                    let data = h2_data_fragment(&f.payload, f.flags)?;
                    if let Some(st) = streams.get_mut(&f.stream_id) {
                        if st.body.len() + data.len() > body_cap { return Err("HTTP/2: request body exceeds 16 MiB".into()); }
                        st.body.extend_from_slice(&data);
                        if f.flags & H2_END_STREAM != 0 { st.end_stream = true; }
                    }
                    if f.flags & H2_END_STREAM == 0 && !f.payload.is_empty() {
                        let inc = f.payload.len() as u32;
                        h2_window_update(stream, 0, inc)?;
                        h2_window_update(stream, f.stream_id, inc)?;
                    }
                }
            }
            _ => {}
        }
        let ready: Vec<u32> = streams.iter().filter(|(_, st)| st.done_headers && st.end_stream).map(|(id, _)| *id).collect();
        for sid in ready {
            let Some(st) = streams.remove(&sid) else { continue };
            let slot = counter.fetch_add(1, Ordering::SeqCst) + 1;
            if max_requests > 0 && slot > max_requests {
                let body = b"too many requests";
                let hs = vec![("Content-Type".to_string(), "text/plain".to_string())];
                let mut aborted = false;
                let _ = h2_send_server_response(stream, sid, 503, &hs, body, &peer, &mut conn_window, &mut deferred, &mut aborted);
                break;
            }
            let req_val = h2_server_build_req(&st, tls_on);
            let result = crate::eval::rt::apply_holes(handler, &[req_val], node, holes);
            let (status, headers, body, body_file) = match result {
                Ok(v) => {
                    let bf = v.as_map_ref().and_then(|m| m.get("body_file")).and_then(|x| x.as_str_ref()).map(|s| s.to_string());
                    let (stt, hs, b) = http_build_response(&v);
                    (stt, hs, b, bf)
                }
                Err(e) => {
                    let body = e.to_json().into_bytes();
                    (500u16, vec![("Content-Type".to_string(), "application/json; charset=utf-8".to_string())], body, None)
                }
            };
            let final_body: Vec<u8>;
            let body_slice: &[u8] = if let Some(fp) = body_file {
                match std::fs::read(&fp) {
                    Ok(b) => { final_body = b; &final_body }
                    Err(e) => {
                        let msg = format!("{{\"code\":\"E_IO\",\"msg\":{}}}", crate::value::json_quote(&format!("body_file {fp}: {e}")));
                        final_body = msg.into_bytes();
                        let hs = vec![("Content-Type".to_string(), "application/json; charset=utf-8".to_string())];
                        let mut aborted = false;
                        h2_send_server_response(stream, sid, 500, &hs, &final_body, &peer, &mut conn_window, &mut deferred, &mut aborted)?;
                        continue;
                    }
                }
            } else { &body };
            let mut aborted = false;
            h2_send_server_response(stream, sid, status, &headers, body_slice, &peer, &mut conn_window, &mut deferred, &mut aborted)?;
            if max_requests > 0 && counter.load(Ordering::SeqCst) >= max_requests { break; }
        }
    }
    let _ = stream.flush();
    Ok(())
}

fn http_native_once(host: &str, port: u16, path: &str, scheme: &str, method: &str, headers: &[(String, String)], body: Option<&[u8]>, timeout_s: i64, tls: &TlsOptions, http2_opt: Option<bool>) -> Result<(u16, BTreeMap<String, String>, Vec<u8>), String> {
    use std::io::Write;
    let tcp = http_connect_tcp(host, port, timeout_s)?;
    let mut stream = if scheme.eq_ignore_ascii_case("https") {
        let alpn: &[u8] = match http2_opt {
            Some(false) => b"\x08http/1.1",
            Some(true) => b"\x02h2",
            None => b"\x02h2\x08http/1.1",
        };
        let ts = tls_connect_alpn(tcp, host, tls, timeout_s, Some(alpn))?;
        if http2_opt == Some(true) && ts.alpn.as_deref() != Some("h2") {
            return Err("HTTP/2: server did not negotiate h2".into());
        }
        HttpStream::Tls(ts)
    } else {
        HttpStream::Plain(tcp)
    };
    let use_h2 = match &stream {
        HttpStream::Tls(t) => t.alpn.as_deref() == Some("h2"),
        HttpStream::Plain(_) => http2_opt == Some(true),
    };
    if use_h2 {
        return http2_client_request(&mut stream, host, port, path, scheme, method, headers, body, timeout_s);
    }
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
    let http2_opt: Option<bool> = opts.and_then(|m| m.get("http2")).and_then(|v| v.as_bool());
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
        let (status, resp_headers, resp_body) = http_native_once(&host, port, &path, &scheme, &cur_method, &headers, cur_body.as_deref(), timeout, &tls, http2_opt)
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

// Embedded IANA tzdata fallback (all TZif zones from the system tzdata, gzip+base64).
// Used when no TZDIR/system zoneinfo file is found (notably on Windows).
const TZ_BUNDLE_B64: &str = concat!(
    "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",
    "YBlnVO9InFH1M3FGtcPgjGq0zhnVIoMzqj46Z1QvGZxRteCdfYB3nFGV5x18gHucUQk6Z1Q1OZMCDOSMqgNnUoCFnFEFSZxRneMdeYCLnFHtMnFGdVnijOod3okHOMkZ1WRm7gNecka1iHfiAW5yRvUS78AD/OSMKk7njGo6Z1KApZxRpXAmBZjKGVVPgzMqX50zqmSJ",
    "M6ogE2dUPSTOqHxMnFE1ljijumzijKq0xBlVOh0j/nJGtdrEGVVJzqQAi0kCHnNGxTsMEZc5o5quc0a11eCMKkXnjGq+wRlVT50zqucNzqgIs/9pGVUWaI9+gtD9oMQK/9IU/82vMyuR6+k5mVVcavzwvO3SntG4ocktM/MjO97SHhuXEPNIzKJq+kM/yBtegr39uVtB",
    "zpWmxMel5qV7vM+Mxg0cp9qcMmNTgd0inmSjgQqAU9HSPa7au3jduWrp+Ln8vI0//my+lcJCirvTrUAqm2qNd4l1E5x94jfeT5E2+IfbN9yV9Y1Xg6VNZ1JMJ5qskE58f0s6VfqccWpjb9Pp28WlM3POmM6efkuyRzUw/TQr0/g5f3/TdVuMdMNfMd3sVku6ueeIdMv7",
    "sHFryU399g+e0p3/PKeX++RVqfzoL/QKekPD1OCgXvH5eKlSob165WjRqHxeMVVtfM2o+vkek6SOkeqVi9Dr9zIZDTyHmoKbREnBN3eYGpkqSI0ODtEbX99tNNnwkqnp2S+lZtNq6c33ZhotEv30lh+9JrXq4tDNL8ZK3UxN9Qf2/3Kp19fhdBzqL+1uMNRH07N7Q9SH",
    "nwZCXkaTyesplJDgqJKEkaXHv8Do8m7XFHoMCo4ySRhpUjuMNkkYcSr3wqhTuRdGnh63AqNPj1sBDRBfFbRAPWJBE9QjFrRBvWFBIyhRKyRBM5QggXZIgoaoKxJoiXrEgqYoUQBtUaIAGqNEAbRGiQJojhOFePo7apASBdAiyfMc8FGbJEGjFNhBqxTYQbMU2EG7FNhB",
    "wzRooGWSoGkK7KBtkqBxCvCgdQrsoHkK7KB9CuxgARTYwQoosIMlUGAHa6DADhZBgRSsggIpWEb2lu/Hbx3eLeC1VQPv8kKwh7MrxsUCsCRgf/PYhMTkASHxSbGubMBolVVZpfa2C6dPk9Y9211eX+YTY0P5afKGzxVpU8nnbJs+XGRsvrlK3vLGF9LW41/Zto32NrZv",
    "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",
    "kb/Spn/Oa/HHN9YKP15YZrtdoZv99idHpJ9vTTTfOdLadnePr/3ejv7S/Q/6mbOW+ErZr7Qyu77Tw1byqXi9irTD5llisN3zUJit6oXOdq8NfrZqX0aYq8/zstVY38lcU7lnqzXXZDZNKyrVji9irtP2rlS3zznzU1VPSvX8BHu9n3dJ9b+/bfc+sVxq8NNee8PdO22N",
    "jr9nb7xima3Jttl2nxnTbU0Xj7I3GzbcJqmzzM27BthayLHmlh2PS63MPc2+pf2l1u7J5jYljtr8BA+z3+clpbaXGtvbvX9Zav+pu73DSwekjquv2zuNWid1nn3Ibu7/ma3LyE32ri0/sHULet3uX+E1W0DzjeaAm4otsNxCc+D1IlLQjSRz8I54qcchq7lnsmDrtaGd",
    "ufd+V6mPZYY9ZMk6m6XrCXvfKZqtX+Mfzf0jEmyhpdPNT7e5ID29/ord2u1FG/fM8p5vMe5D//eVWMVyDBdaJmmHV8ns7LMGj+MfTePhPvxN7r/CD/SRWrHfLdnvHCHIjfm5FGiw8wPRoAArEw86mYhQmxoTEzqZqFAROBMXKv5mIkMRCSY2FJFgokMRCSY+FJHgIsR/",
    "MTGiiAITJfrBTJyI4TORIiPIxIrOQyge4eJFxpCJGBlDJmZkDJmokTFk4kbGkIkcGUMmdmQMmeiRMWTiR8awLYpHuBiSMWSiSMaQiSOdTCTJKDKxJGPIRJOMIRNPGEMUj3AxJWO4AsUjXFzJGM5A8QgXWzKGTHTJGDLxJWPIRJiMIRNjMPzjKHZi4kzGsDSKvrhYkxFk",
    "ok1GkIk3nUzEyRgyMSdjyESdjCETdzKGTOTJGDKxJ2PIRJ+MIRN/MoZMBcgYMjUgY8hUgYwhUwcyhkwlyAgytUDuT6Frrh50MhUhY8jUhIwhUxUyhkxdyBgylSFjyNSGjCFTHTKGTH3IGC5BMRVXIzKGTJXIGDJ1IqFjKkXGkKkVGT2mWnQy9SLjx1QslwD9P1Aztw7s",
    "Xzq1ZAxspTO/7BefODI6oaDrrSmm717EB7zPJfddsndQDO+gpfA434m8WPbdHjDJh37H3PcuCu86v/f+k+MnPtY7/3aD1ennMPWRcvMrj/fOKY+xwfof79z5O3Li27KTD3/rLxVzeuuhCfFjxhQgyeSfm2Tq6h4odO1eXOsWVU30r/etFtDtvti9+KdaYN1TYuC1C2Jw",
    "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",
    "s3cMP+3/2fDzpxcMV1ccNlx7f5vh+hspBm3UQsONAdMNN/t+nvJL+9Upv4YvSPmtpiXlf+VfT/m9cGJKmnvflLRfOqTcuhyRUtznNviPFMX38kKlxPHpit+O8Yr/ljXgK6zgJ6aBjxgnuNjeMxyEeSpZc146T354+zyVB3CoShiihCOFajBEeUOzJ8jZz9OfgRmayAtF",
    "dO6bfsx4BkGvGdUhGSisWeWB+LA9TU5wSJLLgnY+Et44Cb9wFw7EzuPk+5a8FSLCHSfhe1o4CX+awkn4TB8R/jgJX6b/RxikJHyAQk7Cf1XhJPxAkZPw19LPIzRyEv5ggZPwNwqchB8scBJ+T4WT8IsInIQ/SuAkfN51AKGTk/ALKZyE303hJPxTLAFKOQmft1RESOUk",
    "/E8ETsIfpHAS/nt0jRDLSfijBU7CTxA4Cb+nwEn4hRVOwm8kcBL+EoGT8D9VOAn/Ku+lDTDMSfjVFU7C5y0bEZI5CX+txkn43Eka4ZmT8MNZAkxzEn6Kxkn4hxROaarAuzQAbHMS/nSWAN+c4uTBuzYAjHMSfhLLiTxeCOmchL9T4CT8rwychG8zcBL+dgMn4X/MEqCe",
    "k/BnGjgJf6KBk/CHGzgJv5+Bk/Cnp3AS/vgUTsJPSuEk/LgUTsLvlMJJ+JEpnIQfksJJ+IEpnITvl8JJ+N4pnIRf18BJ+JVYgrvgJHwvkug2OAn/ZwMn4V8wcBL+YQMn4W8zcBJ+ioGT8BcaOAl/uoGT8D9P4ST81SmchL8ghZPwLSmchP96CifhJ6ZwEn5fluByOAk/",
    "gipL0fXw9CWFeyxf5q0x0Q3x9GW8vVfqGoGnL1RPT26Jpy/jBNf0xTV9cU1fHiOu6qIN/xRtyDIk/EZuh2lUu7iRAwfEDI/PqrNYXofu9XguvimNt86bVlr44KjZMj+xrbLgpLtobT9RWLixjmVxgwBl8eYkcXe0n7CnYYB+z9niKfsqhlv37aioP5C3gvXAyibWg+cP",
    "6Q9Nfcl6eMsa/ZGEvFbbvGn6oy1/sB6buMp6vMp+64m4d6wn6x3Vn4oYav2yxDr96QrtradvzdKfzS/rz54ZoT/3bXHr+c1d9RcO19JfXJRs/Wp1Mb06rrP10ltp+q/71LNeHnRW/00Tf+u30Vv035X90/p9ndPWH7z99FeKfWq98uMf+h//N8/60/6L+p9PjbVeXZGq",
    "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",
    "rT5LjggfYWqWp4EWWb6rKfL3GVrz799Mi/oyWWuxZ1Bay086a62WtUmLnl1Paz05KK3NCH/NKLc2tZVC5HZGg6l9mJ/cwVDI1LHMH3KnAr+aOt27KHe+fsrU5atUueuRTaZu2xbJ3TedSOuxfKvWc87GtF5mq9bbNCdN6j9Oi+kyKq1P81itb0iPtNhKzbQ439C0Vwr2",
    "lfu5dTf1uxEh97/U0BR/NEAesL2MaeBaTzlhoZtpkOUnebBy2TREPiTL8ffShna9oiVGXUobVu+AlhS4Iy25xCptuOeStOG33tFGXJmcZjozVBu5Lz5t1Ob22uiPJ5nGLJLlV6f3N40d105+LbGFybm27Kkl14C+znopI7lm4SY3Sq7B3ZBBm4veT6upEhRU0wBHAx2D",
    "hJyoKccqRpwX7OrKxCosjatM3ujPxKqniZfKE/ozsWpkYmLVuj8Tq7ImJlaG/kys3E28VP62zMRqRRoTK1lmYrXHxMRqqsbE6nIaE6vBGmPCrjTGhHMaY8KyNMaEzzXGhClpjAkLNMaEgWmMCVtkxgSziTFhvsxL5QNMvFSuyLxU3srExKqVzEvl1U1MrKrLvFQumphY",
    "iTIvld+kazQfXirPn8bE6oTMxOprExOrjTIvlR9LY2J1TOOl8vVpTKzWa7xU/m4aE6t3NV4qX2diYmXSeKl8lomJ1SyZl8pHmJhYNdA4oNDVxMRqhsbE6s00JlbJGhOrQWlMrDprTKzapDGxqqcxsQpKY2LlrzGxam1iYhUiM7EymJhY+clMrArRNZovE6tfTUysLspM",
    "rE6ZmFilykysNpmYWC2SmVidSGNitVVjYrUxjYmVVWNiNSeNidU4jYnVqDQmVrEaE6seaUysmmlMrELTmFj1lZlYdTcxsYqQmVg1NDGxCpCZWJUxMbHylJlYuZmYWP0kM7G6bGJidYiuETKYWF3RmFhdSmNidUBjYrUjjYnVKo2J1ZI0JlbvaEysJqcxsRqqMbGKT2Ni",
    "1V5jYjXJxMSK7QGhholVO5mJVQvTwyWtzzzseDWg81BwofVrGuAiCE6DHmBU4Fydc/qi4xL6DElOHBz3PCT1Fft+QfaT+kbMFDINN/1VUh+Gm1xJfS98Ut/kH/6ppL6Jvv+lpD60y38kqW8ERfBzHgL6u0l96SEgV1KfKwTkCgH9I5iaddingLDVKexjjEtM6p8NGC7s",
    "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"
);

struct TzBundle { data: Vec<u8>, index: BTreeMap<String, (usize, usize)> }
static TZ_BUNDLE: OnceLock<Option<TzBundle>> = OnceLock::new();

fn tz_builtin_bundle() -> Option<&'static TzBundle> {
    TZ_BUNDLE.get_or_init(|| {
        let raw = b64_decode_bytes(TZ_BUNDLE_B64).ok()?;
        let data = pure_gzip_decompress(&raw, 16 * 1024 * 1024).ok()?;
        let mut index: BTreeMap<String, (usize, usize)> = BTreeMap::new();
        let mut p = 0usize;
        while p + 6 <= data.len() {
            let nl = u16::from_le_bytes([data[p], data[p + 1]]) as usize;
            let dl = u32::from_le_bytes([data[p + 2], data[p + 3], data[p + 4], data[p + 5]]) as usize;
            p += 6;
            if p.checked_add(nl).and_then(|x| x.checked_add(dl)).map(|x| x > data.len()).unwrap_or(true) { return None; }
            let name = String::from_utf8_lossy(&data[p..p + nl]).to_string();
            p += nl;
            index.insert(name, (p, dl));
            p += dl;
        }
        Some(TzBundle { data, index })
    }).as_ref()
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
    let force_builtin = std::env::var_os("AIL2_TZ_BUILTIN").is_some();
    if !force_builtin {
        if let Some(p) = tz_find_file(name) {
            let bytes = std::fs::read(&p).map_err(|e| format!("cannot read time zone {name:?}: {e}"))?;
            return parse_tzif(&bytes).map_err(|e| format!("bad time zone {name:?}: {e}"));
        }
    }
    if let Some(b) = tz_builtin_bundle() {
        if let Some(&(off, len)) = b.index.get(name) {
            return parse_tzif(&b.data[off..off + len]).map_err(|e| format!("bad time zone {name:?}: {e}"));
        }
    }
    Err(format!("unknown time zone {name:?}"))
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

fn yaml_parse_tagged_scalar(tag: Option<&str>, tok: &str) -> Result<Value, String> {
    let base = yaml_scalar_value(tok)?;
    yaml_apply_tag(tag, tok, base)
}

fn yaml_take_props(s: &str) -> Result<(Option<String>, Option<String>, String), String> {
    let mut t = s.trim_start();
    let mut anchor: Option<String> = None;
    let mut tag: Option<String> = None;
    loop {
        if t.starts_with('&') {
            let end = t[1..].find(|c: char| c.is_whitespace()).map(|i| i + 1).unwrap_or(t.len());
            let name = t[1..end].to_string();
            if name.is_empty() { return Err("empty YAML anchor name".into()); }
            if anchor.is_some() { return Err("multiple YAML anchors on one node".into()); }
            anchor = Some(name);
            t = t[end..].trim_start();
        } else if t.starts_with('!') {
            let end = t.find(|c: char| c.is_whitespace()).unwrap_or(t.len());
            let name = t[..end].to_string();
            if tag.is_some() { return Err("multiple YAML tags on one node".into()); }
            tag = Some(name);
            t = t[end..].trim_start();
        } else {
            break;
        }
    }
    Ok((anchor, tag, t.to_string()))
}

fn yaml_apply_tag(tag: Option<&str>, tok: &str, default_val: Value) -> Result<Value, String> {
    let Some(tag) = tag else { return Ok(default_val); };
    match tag {
        "!!str" | "!str" => {
            if tok.starts_with('"') { return Ok(Value::str(yaml_parse_double_quoted(tok)?)); }
            if tok.starts_with('\'') { return Ok(Value::str(yaml_parse_single_quoted(tok)?)); }
            Ok(Value::str(tok.trim().to_string()))
        }
        "!!int" | "!int" => {
            let raw = if tok.starts_with('"') { yaml_parse_double_quoted(tok)? }
                else if tok.starts_with('\'') { yaml_parse_single_quoted(tok)? }
                else { tok.trim().to_string() };
            yaml_scalar_value(&raw).ok().filter(|v| v.as_int().is_some())
                .ok_or_else(|| format!("invalid !!int value {tok:?}"))
        }
        "!!float" | "!float" => {
            let raw = if tok.starts_with('"') { yaml_parse_double_quoted(tok)? }
                else if tok.starts_with('\'') { yaml_parse_single_quoted(tok)? }
                else { tok.trim().to_string() };
            raw.parse::<f64>().map(Value::Num).map_err(|_| format!("invalid !!float value {tok:?}"))
        }
        "!!bool" | "!bool" => {
            let raw = if tok.starts_with('"') { yaml_parse_double_quoted(tok)? }
                else if tok.starts_with('\'') { yaml_parse_single_quoted(tok)? }
                else { tok.trim().to_string() };
            match raw.to_ascii_lowercase().as_str() {
                "true" | "yes" | "on" => Ok(Value::Bool(true)),
                "false" | "no" | "off" => Ok(Value::Bool(false)),
                _ => Err(format!("invalid !!bool value {tok:?}")),
            }
        }
        "!!null" | "!null" => Ok(Value::Nil),
        "!!binary" | "!binary" => {
            let raw = if tok.starts_with('"') { yaml_parse_double_quoted(tok)? }
                else if tok.starts_with('\'') { yaml_parse_single_quoted(tok)? }
                else { tok.trim().to_string() };
            let cleaned: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
            let bytes = b64_decode_bytes(&cleaned).map_err(|e| format!("invalid !!binary value: {e}"))?;
            Ok(Value::bytes(bytes))
        }
        _ => Ok(default_val),
    }
}

fn yaml_merge_into(map: &mut BTreeMap<String, Value>, v: &Value) -> Result<(), String> {
    if let Some(m) = v.as_map_ref() {
        for (k, val) in m.iter() {
            if !map.contains_key(k.as_str()) { map.insert(k.as_str().to_string(), val.clone()); }
        }
        return Ok(());
    }
    if let Some(list) = v.as_list_ref() {
        for item in list.iter() {
            let m = item.as_map_ref().ok_or_else(|| "YAML merge key '<<' list items must be mappings".to_string())?;
            for (k, val) in m.iter() {
                if !map.contains_key(k.as_str()) { map.insert(k.as_str().to_string(), val.clone()); }
            }
        }
        return Ok(());
    }
    Err("YAML merge key '<<' requires a mapping or list of mappings".into())
}

struct YamlFlow<'a> { cs: Vec<char>, pos: usize, anchors: &'a mut BTreeMap<String, Value> }
impl<'a> YamlFlow<'a> {
    fn new(s: &str, anchors: &'a mut BTreeMap<String, Value>) -> Self { YamlFlow { cs: s.chars().collect(), pos: 0, anchors } }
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
            Some('*') => {
                self.pos += 1;
                let start = self.pos;
                while let Some(c) = self.peek() {
                    if c.is_whitespace() || matches!(c, ',' | ']' | '}' | ':') { break; }
                    self.pos += 1;
                }
                let name: String = self.cs[start..self.pos].iter().collect();
                if name.is_empty() { return Err("empty YAML alias name".into()); }
                self.anchors.get(&name).cloned().ok_or_else(|| format!("unknown YAML alias *{name}"))
            }
            Some('&') => {
                self.pos += 1;
                let start = self.pos;
                while let Some(c) = self.peek() {
                    if c.is_whitespace() || matches!(c, ',' | ']' | '}') { break; }
                    self.pos += 1;
                }
                let name: String = self.cs[start..self.pos].iter().collect();
                if name.is_empty() { return Err("empty YAML anchor name".into()); }
                self.skip_ws();
                let v = self.parse_value()?;
                self.anchors.insert(name, v.clone());
                Ok(v)
            }
            Some('!') => {
                let start = self.pos;
                while let Some(c) = self.peek() {
                    if c.is_whitespace() || matches!(c, ',' | ']' | '}') { break; }
                    self.pos += 1;
                }
                let tag: String = self.cs[start..self.pos].iter().collect();
                self.skip_ws();
                let inner_start = self.pos;
                let v = self.parse_value()?;
                let raw: String = self.cs[inner_start..self.pos].iter().collect();
                yaml_apply_tag(Some(&tag), raw.trim(), v)
            }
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
        let mut anchors = BTreeMap::new();
        return YamlFlow::new(t, &mut anchors).parse_all();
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

struct YamlParser { lines: Vec<String>, idx: usize, anchors: BTreeMap<String, Value> }

impl YamlParser {
    fn new(src: &str) -> Self {
        YamlParser { lines: src.lines().map(|l| l.trim_end_matches('\r').to_string()).collect(), idx: 0, anchors: BTreeMap::new() }
    }
    fn parse_inline_tagged(&mut self, rest: &str, tag: Option<&str>) -> Result<Value, String> {
        let t = rest.trim();
        if let Some(alias) = t.strip_prefix('*') {
            if alias.is_empty() || alias.contains(char::is_whitespace) {
                return Err(format!("invalid YAML alias {t:?}"));
            }
            let v = self.anchors.get(alias).cloned().ok_or_else(|| format!("unknown YAML alias *{alias}"))?;
            return yaml_apply_tag(tag, t, v);
        }
        if t.starts_with('[') || t.starts_with('{') {
            let mut f = YamlFlow { cs: t.chars().collect(), pos: 0, anchors: &mut self.anchors };
            let v = f.parse_all()?;
            return yaml_apply_tag(tag, t, v);
        }
        let v = yaml_parse_tagged_scalar(tag, t)?;
        Ok(v)
    }
    fn parse_inline_value(&mut self, s: &str) -> Result<Value, String> {
        let t = s.trim();
        let (anchor, tag, rest) = yaml_take_props(t)?;
        if rest.is_empty() { return Err(format!("YAML node properties without a value: {t:?}")); }
        let v = self.parse_inline_tagged(&rest, tag.as_deref())?;
        if let Some(a) = anchor { self.anchors.insert(a, v.clone()); }
        Ok(v)
    }
    fn parse_value_after_props(&mut self, anchor: Option<String>, tag: Option<String>, rest: &str, indent: usize) -> Result<Value, String> {
        let val = if rest.is_empty() {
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
        } else if let Some(marker) = yaml_block_scalar_marker(rest) {
            self.parse_block_scalar(indent, marker)?
        } else {
            self.parse_inline_tagged(rest, tag.as_deref())?
        };
        if let Some(a) = anchor { self.anchors.insert(a, val.clone()); }
        Ok(val)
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
                if !rest.is_empty() { return self.parse_inline_value(rest); }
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
            let (anchor, tag, rest) = yaml_take_props(&content)?;
            let v = if let Some(marker) = yaml_block_scalar_marker(&rest) {
                self.parse_block_scalar(ind, marker)?
            } else {
                self.parse_inline_tagged(&rest, tag.as_deref())?
            };
            if let Some(a) = anchor { self.anchors.insert(a, v.clone()); }
            Ok(v)
        }
    }
    fn parse_mapping(&mut self, indent: usize, first: Option<String>) -> Result<Value, String> {
        let mut map: BTreeMap<String, Value> = BTreeMap::new();
        let mut explicit: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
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
            let (anchor, tag, rest) = yaml_take_props(&val_raw)?;
            let val = self.parse_value_after_props(anchor, tag, &rest, indent)?;
            if key == "<<" { yaml_merge_into(&mut map, &val)?; continue; }
            if !explicit.insert(key.clone()) { return Err(format!("duplicate YAML key {key:?}")); }
            map.insert(key.clone(), val);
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
            let item_raw = content[1..].trim_start().to_string();
            self.idx = li + 1;
            let (anchor, tag, rest) = yaml_take_props(&item_raw)?;
            let v = if rest.is_empty() {
                match self.next_content(self.idx)? {
                    None => Value::Nil,
                    Some(nli) => {
                        let (ni, _) = self.content_at(nli)?.unwrap();
                        if ni > indent {
                            self.idx = nli;
                            self.parse_block(ni)?
                        } else {
                            Value::Nil
                        }
                    }
                }
            } else if anchor.is_none() && tag.is_none() && yaml_split_key(&rest).is_some() {
                let spaces_after_dash = content[1..].chars().take_while(|c| *c == ' ' || *c == '\t').count();
                let virtual_indent = indent + 1 + spaces_after_dash;
                let _ = raw_line;
                self.parse_mapping(virtual_indent, Some(rest))?
            } else if tag.is_none() && yaml_split_key(&rest).is_some() && !rest.starts_with('[') && !rest.starts_with('{') {
                let spaces_after_dash = content[1..].chars().take_while(|c| *c == ' ' || *c == '\t').count();
                let virtual_indent = indent + 1 + spaces_after_dash;
                self.parse_mapping(virtual_indent, Some(rest))?
            } else if let Some(marker) = yaml_block_scalar_marker(&rest) {
                self.parse_block_scalar(indent, marker)?
            } else {
                self.parse_inline_tagged(&rest, tag.as_deref())?
            };
            if let Some(a) = anchor { self.anchors.insert(a, v.clone()); }
            out.push(v);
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

fn yaml_chunk_has_content(lines: &[String]) -> bool {
    lines.iter().any(|l| { let t = l.trim(); !t.is_empty() && !t.starts_with('#') })
}

fn parse_yaml_all(src: &str) -> Result<Vec<Value>, String> {
    let mut chunks: Vec<Vec<String>> = Vec::new();
    let mut cur: Vec<String> = Vec::new();
    let mut cur_marker = false;
    let mut pushed = false;
    let mut flush = |chunks: &mut Vec<Vec<String>>, cur: &mut Vec<String>, cur_marker: &mut bool, force: bool| {
        let has = yaml_chunk_has_content(cur);
        if has || (force && *cur_marker) || (*cur_marker && !cur.is_empty()) {
            chunks.push(std::mem::take(cur));
        } else {
            cur.clear();
        }
        *cur_marker = false;
    };
    for raw in src.lines() {
        let line = raw.trim_end_matches('\r');
        let is_doc_start = line.starts_with("---") && (line.len() == 3 || line[3..].starts_with(|c: char| c.is_whitespace() || c == '#'));
        let is_doc_end = line.starts_with("...") && (line.len() == 3 || line[3..].starts_with(|c: char| c.is_whitespace() || c == '#'));
        if is_doc_end {
            flush(&mut chunks, &mut cur, &mut cur_marker, false);
            continue;
        }
        if is_doc_start {
            flush(&mut chunks, &mut cur, &mut cur_marker, true);
            cur.push(line.to_string());
            cur_marker = true;
            continue;
        }
        cur.push(line.to_string());
    }
    flush(&mut chunks, &mut cur, &mut cur_marker, false);
    let _ = pushed;
    let mut out = Vec::new();
    for c in chunks {
        if !yaml_chunk_has_content(&c) {
            // explicit marker-only document => null
            if c.iter().any(|l| { let t = l.trim(); t == "---" || t.starts_with("--- ") || t.starts_with("---#") }) { out.push(Value::Nil); }
            continue;
        }
        let text = c.join("\n");
        out.push(parse_yaml(&text).map_err(|e| format!("document {}: {e}", out.len() + 1))?);
    }
    Ok(out)
}

fn b_yaml_parse(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("yaml_parse", args, 1, 1, node)?;
    let text = sarg("yaml_parse", args, 0, node)?;
    match parse_yaml_all(text).map_err(|e| err("E_YAML", format!("yaml_parse: {e}"), node))? {
        v if v.is_empty() => Ok(Value::Nil),
        mut v => Ok(v.remove(0)),
    }
}

fn b_yaml_parse_all(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("yaml_parse_all", args, 1, 1, node)?;
    let text = sarg("yaml_parse_all", args, 0, node)?;
    let docs = parse_yaml_all(text).map_err(|e| err("E_YAML", format!("yaml_parse_all: {e}"), node))?;
    Ok(Value::list(docs))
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

fn b_yaml_write_all(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("yaml_write_all", args, 1, 1, node)?;
    let docs = list_of(&args[0]).ok_or_else(|| err("E_TYPE", "yaml_write_all: expects a list of documents", node))?;
    let mut out = String::new();
    for (i, d) in docs.iter().enumerate() {
        if i > 0 || docs.len() > 1 { out.push_str("---\n"); }
        yaml_write_block(d, 0, &mut out, node)?;
    }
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
    fn LoadLibraryExA(name: *const std::ffi::c_char, hfile: *mut std::ffi::c_void, flags: u32) -> *mut std::ffi::c_void;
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
            // OpenSSL / zlib DLLs are not part of Windows; look in common install
            // locations (Git for Windows, MSYS2, OpenSSL, Python, PATH, exe dir).
            let mut dirs: Vec<std::path::PathBuf> = Vec::new();
            for var in ["AIL2_DLL_DIR", "AIL2_BUNDLED_DLL_DIR"] {
                if let Ok(v) = std::env::var(var) {
                    for part in v.split(';') { if !part.trim().is_empty() { dirs.push(std::path::PathBuf::from(part.trim())); } }
                }
            }
            if let Ok(exe) = std::env::current_exe() { if let Some(p) = exe.parent() { dirs.push(p.to_path_buf()); } }
            if let Ok(cwd) = std::env::current_dir() { dirs.push(cwd); }
            if let Ok(path) = std::env::var("PATH") {
                for part in path.split(';') { if !part.trim().is_empty() { dirs.push(std::path::PathBuf::from(part.trim())); } }
            }
            let mut roots: Vec<std::path::PathBuf> = Vec::new();
            for var in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "LocalAppData", "UserProfile", "SystemRoot"] {
                if let Ok(v) = std::env::var(var) { if !v.is_empty() { roots.push(std::path::PathBuf::from(v)); } }
            }
            for root in &roots {
                for sub in ["Git\\mingw64\\bin", "Git\\usr\\bin", "msys64\\mingw64\\bin", "msys64\\ucrt64\\bin", "msys64\\clang64\\bin", "OpenSSL-Win64\\bin", "OpenSSL-Win32\\bin", "OpenSSL\\bin", "Programs\\Git\\mingw64\\bin", "Programs\\Git\\usr\\bin"] {
                    dirs.push(root.join(sub));
                }
            }
            for d in dirs {
                for n in names {
                    let ns = n.split(|&b| b == 0).next().unwrap_or(&[]);
                    if ns.is_empty() { continue; }
                    let Ok(name_str) = std::str::from_utf8(ns) else { continue; };
                    let cand = d.join(name_str);
                    if !cand.is_file() { continue; }
                    let Ok(cpath) = std::ffi::CString::new(cand.to_string_lossy().as_bytes()) else { continue; };
                    let h = LoadLibraryExA(cpath.as_ptr(), std::ptr::null_mut(), 0x00000008);
                    if !h.is_null() { return Some(h as usize); }
                }
            }
            None
        }
        #[cfg(not(any(unix, windows)))]
        { let _ = names; None }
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
// ---------------- Pure-Rust embedded SQLite-compatible database engine ----------------
// No C compiler, no external sqlite library: reads/writes the SQLite 3 file
// format for ordinary rowid tables and executes a practical SQL subset.

#[derive(Clone, Debug)]
enum SqVal { Null, Int(i64), Real(f64), Text(String), Blob(Vec<u8>) }

impl SqVal {
    fn is_null(&self) -> bool { matches!(self, SqVal::Null) }
    fn to_value(&self) -> Value {
        match self {
            SqVal::Null => Value::Nil,
            SqVal::Int(i) => Value::Int(*i),
            SqVal::Real(n) => Value::Num(*n),
            SqVal::Text(s) => Value::str(s.as_str()),
            SqVal::Blob(b) => Value::bytes(b.clone()),
        }
    }
    fn from_value(v: &Value, node: &str) -> Result<SqVal, AilError> {
        if let Some(b) = v.as_bytes_ref() { return Ok(SqVal::Blob(b.to_vec())); }
        if let Some(m) = v.as_map_ref() {
            if let Some(s) = m.get("blob_base64").and_then(|x| x.as_str_ref()) {
                let bytes = b64_decode_bytes(s).map_err(|e| err("E_DB", format!("sqlite: invalid blob_base64: {e}"), node))?;
                return Ok(SqVal::Blob(bytes));
            }
        }
        if let Some(i) = v.as_int() { return Ok(SqVal::Int(i)); }
        if let Some(n) = v.as_num() { return Ok(SqVal::Real(n)); }
        if let Some(b) = v.as_bool() { return Ok(SqVal::Int(if b { 1 } else { 0 })); }
        if v.is_nil() { return Ok(SqVal::Null); }
        if let Some(s) = v.as_str_ref() { return Ok(SqVal::Text(s.to_string())); }
        let js = v.to_json().unwrap_or_else(|_| v.display());
        Ok(SqVal::Text(js))
    }
    fn as_num_f64(&self) -> Option<f64> {
        match self {
            SqVal::Int(i) => Some(*i as f64),
            SqVal::Real(n) => Some(*n),
            SqVal::Text(s) => {
                let t = s.trim();
                if let Ok(i) = t.parse::<i64>() { return Some(i as f64); }
                t.parse::<f64>().ok()
            }
            SqVal::Blob(b) => {
                let s = String::from_utf8_lossy(b);
                s.trim().parse::<f64>().ok()
            }
            SqVal::Null => None,
        }
    }
    fn as_int_lossy(&self) -> i64 {
        match self {
            SqVal::Int(i) => *i,
            SqVal::Real(n) => *n as i64,
            SqVal::Text(s) => s.trim().parse::<i64>().unwrap_or_else(|_| s.trim().parse::<f64>().unwrap_or(0.0) as i64),
            _ => 0,
        }
    }
    fn as_text_lossy(&self) -> String {
        match self {
            SqVal::Null => String::new(),
            SqVal::Int(i) => i.to_string(),
            SqVal::Real(n) => format_sql_real(*n),
            SqVal::Text(s) => s.clone(),
            SqVal::Blob(b) => String::from_utf8_lossy(b).into_owned(),
        }
    }
}

fn format_sql_real(n: f64) -> String {
    if n.is_nan() { return String::new(); }
    if n.is_infinite() { return if n > 0.0 { "Inf".into() } else { "-Inf".into() }; }
    let s = format!("{n}");
    if s.contains('.') || s.contains('e') || s.contains('E') { s } else { format!("{s}.0") }
}

fn sq_type_rank(v: &SqVal) -> u8 {
    match v { SqVal::Null => 0, SqVal::Int(_) | SqVal::Real(_) => 1, SqVal::Text(_) => 2, SqVal::Blob(_) => 3 }
}

fn sql_cmp(a: &SqVal, b: &SqVal) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let ra = sq_type_rank(a);
    let rb = sq_type_rank(b);
    if ra != rb { return ra.cmp(&rb); }
    match (a, b) {
        (SqVal::Null, SqVal::Null) => Ordering::Equal,
        (SqVal::Int(x), SqVal::Int(y)) => x.cmp(y),
        (SqVal::Real(x), SqVal::Real(y)) => x.partial_cmp(y).unwrap_or(Ordering::Equal),
        (SqVal::Int(x), SqVal::Real(y)) => (*x as f64).partial_cmp(y).unwrap_or(Ordering::Equal),
        (SqVal::Real(x), SqVal::Int(y)) => x.partial_cmp(&(*y as f64)).unwrap_or(Ordering::Equal),
        (SqVal::Text(x), SqVal::Text(y)) => x.as_bytes().cmp(y.as_bytes()),
        (SqVal::Blob(x), SqVal::Blob(y)) => x.cmp(y),
        _ => Ordering::Equal,
    }
}
impl PartialEq for SqVal { fn eq(&self, other: &Self) -> bool { sql_cmp(self, other) == std::cmp::Ordering::Equal } }
impl Eq for SqVal {}
impl PartialOrd for SqVal { fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> { Some(sql_cmp(self, other)) } }
impl Ord for SqVal { fn cmp(&self, other: &Self) -> std::cmp::Ordering { sql_cmp(self, other) } }

fn sql_truthy(v: &SqVal) -> bool {
    match v {
        SqVal::Null => false,
        SqVal::Int(i) => *i != 0,
        SqVal::Real(n) => *n != 0.0 && !n.is_nan(),
        SqVal::Text(s) => s.trim().parse::<f64>().map(|x| x != 0.0).unwrap_or(false),
        SqVal::Blob(_) => false,
    }
}

fn sql_num_bin(a: &SqVal, b: &SqVal, op: &str) -> SqVal {
    if a.is_null() || b.is_null() { return SqVal::Null; }
    let both_int = matches!(a, SqVal::Int(_)) && matches!(b, SqVal::Int(_));
    if both_int {
        if let (SqVal::Int(x), SqVal::Int(y)) = (a, b) {
            match op {
                "+" => if let Some(r) = x.checked_add(*y) { return SqVal::Int(r); } else { return SqVal::Real(*x as f64 + *y as f64); },
                "-" => if let Some(r) = x.checked_sub(*y) { return SqVal::Int(r); } else { return SqVal::Real(*x as f64 - *y as f64); },
                "*" => if let Some(r) = x.checked_mul(*y) { return SqVal::Int(r); } else { return SqVal::Real(*x as f64 * *y as f64); },
                "/" => {
                    if *y == 0 { return SqVal::Null; }
                    if *x % *y == 0 || (*x < 0) != (*y < 0) { return SqVal::Int(*x / *y); }
                    return SqVal::Real(*x as f64 / *y as f64);
                }
                "%" => { if *y == 0 { return SqVal::Null; } return SqVal::Int(x % y); }
                _ => {}
            }
        }
    }
    let x = a.as_num_f64().unwrap_or(0.0);
    let y = b.as_num_f64().unwrap_or(0.0);
    let r = match op {
        "+" => x + y, "-" => x - y, "*" => x * y,
        "/" => { if y == 0.0 { return SqVal::Null; } x / y }
        "%" => { if y == 0.0 { return SqVal::Null; } x % y }
        _ => 0.0,
    };
    SqVal::Real(r)
}

fn sql_like_impl(text: &str, pat: &str) -> bool {
    let t: Vec<char> = text.chars().flat_map(|c| c.to_lowercase()).collect();
    let p: Vec<char> = pat.chars().flat_map(|c| c.to_lowercase()).collect();
    fn go(t: &[char], p: &[char]) -> bool {
        if p.is_empty() { return t.is_empty(); }
        match p[0] {
            '%' => {
                if go(t, &p[1..]) { return true; }
                if t.is_empty() { return false; }
                go(&t[1..], p)
            }
            '_' => !t.is_empty() && go(&t[1..], &p[1..]),
            c => !t.is_empty() && t[0] == c && go(&t[1..], &p[1..]),
        }
    }
    go(&t, &p)
}

// --- SQLite file format (record encoding, B-tree read/write) ---

fn sq_put_varint(out: &mut Vec<u8>, v: u64) {
    if v <= 0x7f { out.push(v as u8); return; }
    let mut buf = [0u8; 9];
    if v > 0x00ff_ffff_ffff_ffff {
        buf[8] = (v & 0xff) as u8;
        let mut x = v >> 8;
        for i in (0..8).rev() {
            buf[i] = ((x & 0x7f) as u8) | 0x80;
            x >>= 7;
        }
        out.extend_from_slice(&buf);
        return;
    }
    let mut n = 0usize;
    let mut x = v;
    while x > 0 { buf[n] = (x & 0x7f) as u8; n += 1; x >>= 7; }
    for i in (0..n).rev() {
        let mut b = buf[i];
        if i > 0 { b |= 0x80; }
        out.push(b);
    }
}

fn sq_varint_len(v: u64) -> usize {
    let mut out = Vec::new();
    sq_put_varint(&mut out, v);
    out.len()
}

fn sq_get_varint(data: &[u8], pos: &mut usize) -> Result<i64, String> {
    let mut v: u64 = 0;
    for i in 0..9 {
        if *pos >= data.len() { return Err("truncated varint in database".into()); }
        let b = data[*pos];
        *pos += 1;
        if i == 8 {
            v = (v << 8) | (b as u64);
            return Ok(v as i64);
        }
        v = (v << 7) | ((b & 0x7f) as u64);
        if b & 0x80 == 0 { return Ok(v as i64); }
    }
    Ok(v as i64)
}

fn sq_serial_type(v: &SqVal) -> u64 {
    match v {
        SqVal::Null => 0,
        SqVal::Int(i) => {
            let x = *i;
            if x == 0 { 8 } else if x == 1 { 9 }
            else if (-128..=127).contains(&x) { 1 }
            else if (-32768..=32767).contains(&x) { 2 }
            else if (-8388608..=8388607).contains(&x) { 3 }
            else if (-2147483648..=2147483647).contains(&x) { 4 }
            else if (-140737488355328..=140737488355327).contains(&x) { 5 }
            else { 6 }
        }
        SqVal::Real(_) => 7,
        SqVal::Text(s) => 13 + 2 * s.as_bytes().len() as u64,
        SqVal::Blob(b) => 12 + 2 * b.len() as u64,
    }
}

fn sq_encode_record(vals: &[SqVal]) -> Vec<u8> {
    let mut serials = Vec::new();
    for v in vals { sq_put_varint(&mut serials, sq_serial_type(v)); }
    let mut hdr_len = serials.len() + 1;
    loop {
        let vl = sq_varint_len(hdr_len as u64);
        let new_len = vl + serials.len();
        if new_len == hdr_len { break; }
        hdr_len = new_len;
    }
    let mut out = Vec::new();
    sq_put_varint(&mut out, hdr_len as u64);
    out.extend_from_slice(&serials);
    for v in vals {
        match v {
            SqVal::Null => {}
            SqVal::Int(i) => {
                let st = sq_serial_type(v);
                let x = *i;
                match st {
                    8 | 9 => {}
                    1 => out.push(x as i8 as u8),
                    2 => out.extend_from_slice(&(x as i16).to_be_bytes()),
                    3 => out.extend_from_slice(&(x as i32).to_be_bytes()[1..4]),
                    4 => out.extend_from_slice(&(x as i32).to_be_bytes()),
                    5 => out.extend_from_slice(&x.to_be_bytes()[2..8]),
                    _ => out.extend_from_slice(&x.to_be_bytes()),
                }
            }
            SqVal::Real(n) => out.extend_from_slice(&n.to_be_bytes()),
            SqVal::Text(s) => out.extend_from_slice(s.as_bytes()),
            SqVal::Blob(b) => out.extend_from_slice(b),
        }
    }
    out
}

fn sq_decode_record(payload: &[u8]) -> Result<Vec<SqVal>, String> {
    let mut pos = 0usize;
    let hdr_size = sq_get_varint(payload, &mut pos)? as usize;
    if hdr_size < pos || hdr_size > payload.len() { return Err("invalid record header size".into()); }
    let mut serials = Vec::new();
    while pos < hdr_size {
        serials.push(sq_get_varint(payload, &mut pos)?);
    }
    let mut dpos = hdr_size;
    let mut out = Vec::with_capacity(serials.len());
    for st in serials {
        let v = match st {
            0 => SqVal::Null,
            1 => { if dpos + 1 > payload.len() { return Err("truncated int8".into()); } let x = payload[dpos] as i8 as i64; dpos += 1; SqVal::Int(x) }
            2 => { if dpos + 2 > payload.len() { return Err("truncated int16".into()); } let x = i16::from_be_bytes([payload[dpos], payload[dpos + 1]]) as i64; dpos += 2; SqVal::Int(x) }
            3 => { if dpos + 3 > payload.len() { return Err("truncated int24".into()); } let x = ((payload[dpos] as i8 as i32) << 16 | (payload[dpos + 1] as i32) << 8 | payload[dpos + 2] as i32) as i64; dpos += 3; SqVal::Int(x) }
            4 => { if dpos + 4 > payload.len() { return Err("truncated int32".into()); } let x = i32::from_be_bytes([payload[dpos], payload[dpos + 1], payload[dpos + 2], payload[dpos + 3]]) as i64; dpos += 4; SqVal::Int(x) }
            5 => { if dpos + 6 > payload.len() { return Err("truncated int48".into()); } let mut b = [0u8; 8]; b[2..8].copy_from_slice(&payload[dpos..dpos + 6]); let mut x = i64::from_be_bytes(b); if x & (1i64 << 47) != 0 { x |= !0i64 << 48; } dpos += 6; SqVal::Int(x) }
            6 => { if dpos + 8 > payload.len() { return Err("truncated int64".into()); } let mut b = [0u8; 8]; b.copy_from_slice(&payload[dpos..dpos + 8]); dpos += 8; SqVal::Int(i64::from_be_bytes(b)) }
            7 => { if dpos + 8 > payload.len() { return Err("truncated float".into()); } let mut b = [0u8; 8]; b.copy_from_slice(&payload[dpos..dpos + 8]); dpos += 8; SqVal::Real(f64::from_be_bytes(b)) }
            8 => SqVal::Int(0),
            9 => SqVal::Int(1),
            10 | 11 => return Err("reserved serial type".into()),
            n if n >= 12 => {
                let len = (if n % 2 == 0 { (n - 12) / 2 } else { (n - 13) / 2 }) as usize;
                if dpos + len > payload.len() { return Err("truncated blob/text".into()); }
                let bytes = &payload[dpos..dpos + len];
                dpos += len;
                if n % 2 == 0 { SqVal::Blob(bytes.to_vec()) } else { SqVal::Text(String::from_utf8_lossy(bytes).into_owned()) }
            }
            _ => return Err("invalid serial type".into()),
        };
        out.push(v);
    }
    Ok(out)
}

fn sq_page_size(data: &[u8]) -> Result<usize, String> {
    if data.len() < 100 || &data[0..16] != b"SQLite format 3\0" { return Err("file is not a SQLite database".into()); }
    let raw = u16::from_be_bytes([data[16], data[17]]);
    let ps = if raw == 1 { 65536usize } else { raw as usize };
    if ps < 512 || ps > 65536 || !ps.is_power_of_two() { return Err(format!("invalid SQLite page size {ps}")); }
    Ok(ps)
}

fn sq_read_page<'a>(data: &'a [u8], page_size: usize, pg: u32) -> Result<&'a [u8], String> {
    if pg == 0 { return Err("invalid page number 0".into()); }
    let off = (pg as usize - 1).checked_mul(page_size).ok_or_else(|| "page offset overflow".to_string())?;
    data.get(off..off + page_size).ok_or_else(|| format!("page {pg} out of bounds"))
}

fn sq_local_payload_len(payload_len: usize, usable: usize) -> usize {
    let max_local = usable - 35;
    if payload_len <= max_local { return payload_len; }
    let min_local = ((usable - 12) * 32 / 255) - 23;
    let mut local = min_local + ((payload_len - min_local) % (usable - 4));
    if local > max_local { local = min_local; }
    local
}

fn sq_read_btree_rows(data: &[u8], page_size: usize, usable: usize, root: u32) -> Result<Vec<(i64, Vec<SqVal>)>, String> {
    fn walk(data: &[u8], page_size: usize, usable: usize, pg: u32, depth: usize, out: &mut Vec<(i64, Vec<SqVal>)>) -> Result<(), String> {
        if depth > 64 { return Err("B-tree too deep".into()); }
        let page = sq_read_page(data, page_size, pg)?;
        let base = if pg == 1 { 100usize } else { 0usize };
        if base + 8 > page.len() { return Err("truncated B-tree page header".into()); }
        let typ = page[base];
        let ncell = u16::from_be_bytes([page[base + 3], page[base + 4]]) as usize;
        match typ {
            0x0d => {
                for i in 0..ncell {
                    let ptr_off = base + 8 + i * 2;
                    if ptr_off + 2 > page.len() { return Err("truncated cell pointer array".into()); }
                    let cell_off = u16::from_be_bytes([page[ptr_off], page[ptr_off + 1]]) as usize;
                    if cell_off >= page.len() { return Err("cell pointer out of bounds".into()); }
                    let cell = &page[cell_off..];
                    let mut p = 0usize;
                    let payload_len = sq_get_varint(cell, &mut p)? as usize;
                    let rowid = sq_get_varint(cell, &mut p)?;
                    let local = sq_local_payload_len(payload_len, usable);
                    if p + local > cell.len() { return Err("truncated local payload".into()); }
                    let mut payload = cell[p..p + local].to_vec();
                    if local < payload_len {
                        if p + local + 4 > cell.len() { return Err("missing overflow pointer".into()); }
                        let mut ov = u32::from_be_bytes([cell[p + local], cell[p + local + 1], cell[p + local + 2], cell[p + local + 3]]);
                        let mut guard = 0usize;
                        while payload.len() < payload_len {
                            guard += 1;
                            if guard > 1_000_000 || ov == 0 { return Err("broken overflow chain".into()); }
                            let op = sq_read_page(data, page_size, ov)?;
                            let next = u32::from_be_bytes([op[0], op[1], op[2], op[3]]);
                            let take = (usable - 4).min(payload_len - payload.len());
                            payload.extend_from_slice(&op[4..4 + take]);
                            ov = next;
                        }
                    }
                    let vals = sq_decode_record(&payload)?;
                    out.push((rowid, vals));
                }
            }
            0x05 => {
                let mut children: Vec<u32> = Vec::new();
                for i in 0..ncell {
                    let ptr_off = base + 12 + i * 2;
                    if ptr_off + 2 > page.len() { return Err("truncated interior cell pointer".into()); }
                    let cell_off = u16::from_be_bytes([page[ptr_off], page[ptr_off + 1]]) as usize;
                    if cell_off + 4 > page.len() { return Err("interior cell out of bounds".into()); }
                    let child = u32::from_be_bytes([page[cell_off], page[cell_off + 1], page[cell_off + 2], page[cell_off + 3]]);
                    children.push(child);
                }
                if base + 12 > page.len() { return Err("truncated interior header".into()); }
                let right = u32::from_be_bytes([page[base + 8], page[base + 9], page[base + 10], page[base + 11]]);
                children.push(right);
                for ch in children { walk(data, page_size, usable, ch, depth + 1, out)?; }
            }
            _ => return Err(format!("unsupported B-tree page type 0x{typ:02x}")),
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(data, page_size, usable, root, 0, &mut out)?;
    out.sort_by_key(|(rowid, _)| *rowid);
    Ok(out)
}

struct SqPageWriter { page_size: usize, pages: Vec<Vec<u8>> }
impl SqPageWriter {
    fn new(page_size: usize) -> Self { SqPageWriter { page_size, pages: vec![vec![0u8; page_size]] } }
    fn alloc(&mut self) -> u32 {
        self.pages.push(vec![0u8; self.page_size]);
        self.pages.len() as u32
    }
    fn make_leaf_cell(&mut self, rowid: i64, record: &[u8]) -> Vec<u8> {
        let usable = self.page_size;
        let local = sq_local_payload_len(record.len(), usable);
        let mut cell = Vec::new();
        sq_put_varint(&mut cell, record.len() as u64);
        sq_put_varint(&mut cell, rowid as u64);
        cell.extend_from_slice(&record[..local]);
        if local < record.len() {
            let mut prev: Option<u32> = None;
            let mut first = 0u32;
            for ch in record[local..].chunks(usable - 4) {
                let pg = self.alloc();
                if first == 0 { first = pg; }
                if let Some(pp) = prev {
                    let poff = (pp as usize - 1) * usable;
                    self.pages[pp as usize - 1][poff - poff..poff - poff + 4].copy_from_slice(&pg.to_be_bytes());
                }
                let off = (pg as usize - 1) * usable;
                self.pages[pg as usize - 1][off - off + 4..off - off + 4 + ch.len()].copy_from_slice(ch);
                prev = Some(pg);
            }
            cell.extend_from_slice(&first.to_be_bytes());
        }
        cell
    }
}

fn sq_build_table_btree(pw: &mut SqPageWriter, rows: &[(i64, Vec<SqVal>)]) -> Result<u32, String> {
    let ps = pw.page_size;
    let mut cells: Vec<(i64, Vec<u8>)> = Vec::with_capacity(rows.len());
    for (rowid, vals) in rows {
        let rec = sq_encode_record(vals);
        let cell = pw.make_leaf_cell(*rowid, &rec);
        if cell.len() + 10 > ps { return Err("row too large for page".into()); }
        cells.push((*rowid, cell));
    }
    // pack leaf pages
    let mut children: Vec<(u32, i64)> = Vec::new();
    let mut idx = 0usize;
    if cells.is_empty() {
        let pg = pw.alloc();
        let mut page = vec![0u8; ps];
        page[0] = 0x0d;
        let cs = if ps == 65536 { 0u16 } else { ps as u16 };
        page[5..7].copy_from_slice(&cs.to_be_bytes());
        pw.pages[pg as usize - 1] = page;
        return Ok(pg);
    }
    while idx < cells.len() {
        let mut group: Vec<&(i64, Vec<u8>)> = Vec::new();
        let mut total = 0usize;
        while idx < cells.len() {
            let cell_len = cells[idx].1.len();
            let new_n = group.len() + 1;
            if 8 + 2 * new_n + total + cell_len <= ps {
                total += cell_len;
                group.push(&cells[idx]);
                idx += 1;
            } else { break; }
        }
        let pg = pw.alloc();
        let mut page = vec![0u8; ps];
        let content_start = ps - total;
        let mut cursor = content_start;
        for (ci, (rowid, cell)) in group.iter().enumerate() {
            page[cursor..cursor + cell.len()].copy_from_slice(cell);
            let poff = 8 + ci * 2;
            page[poff..poff + 2].copy_from_slice(&(cursor as u16).to_be_bytes());
            cursor += cell.len();
            let _ = rowid;
        }
        page[0] = 0x0d;
        page[3..5].copy_from_slice(&(group.len() as u16).to_be_bytes());
        let cs = if ps == 65536 { 0u16 } else { content_start as u16 };
        page[5..7].copy_from_slice(&cs.to_be_bytes());
        pw.pages[pg as usize - 1] = page;
        let max_rowid = group.last().unwrap().0;
        children.push((pg, max_rowid));
    }
    while children.len() > 1 {
        let mut next: Vec<(u32, i64)> = Vec::new();
        let mut i = 0usize;
        while i < children.len() {
            let mut group: Vec<(u32, i64)> = Vec::new();
            let mut used = 12usize;
            while i < children.len() {
                if group.is_empty() { group.push(children[i]); i += 1; continue; }
                let prev_key = group.last().unwrap().1 as u64;
                let cell_len = 4 + sq_varint_len(prev_key);
                if used + cell_len + 2 <= ps {
                    group.push(children[i]); i += 1; used += cell_len + 2;
                } else { break; }
            }
            if group.len() == 1 {
                next.push(group[0]);
                continue;
            }
            let pg = pw.alloc();
            let mut page = vec![0u8; ps];
            let ncell = group.len() - 1;
            let mut cells_bytes: Vec<Vec<u8>> = Vec::new();
            for j in 0..ncell {
                let mut c = Vec::new();
                c.extend_from_slice(&group[j].0.to_be_bytes());
                sq_put_varint(&mut c, group[j].1 as u64);
                cells_bytes.push(c);
            }
            let total: usize = cells_bytes.iter().map(|c| c.len()).sum();
            let content_start = ps - total;
            let mut cursor = content_start;
            for (ci, c) in cells_bytes.iter().enumerate() {
                page[cursor..cursor + c.len()].copy_from_slice(c);
                let poff = 12 + ci * 2;
                page[poff..poff + 2].copy_from_slice(&(cursor as u16).to_be_bytes());
                cursor += c.len();
            }
            page[0] = 0x05;
            page[3..5].copy_from_slice(&(ncell as u16).to_be_bytes());
            let cs = if ps == 65536 { 0u16 } else { content_start as u16 };
            page[5..7].copy_from_slice(&cs.to_be_bytes());
            let right = group.last().unwrap().0;
            page[8..12].copy_from_slice(&right.to_be_bytes());
            pw.pages[pg as usize - 1] = page;
            let max_key = group.last().unwrap().1;
            next.push((pg, max_key));
        }
        children = next;
    }
    Ok(children[0].0)
}

fn sq_build_master_page1(pw: &mut SqPageWriter, rows: &[(i64, Vec<SqVal>)]) -> Result<(), String> {
    let ps = pw.page_size;
    let mut cells: Vec<(i64, Vec<u8>)> = Vec::new();
    for (rowid, vals) in rows {
        let rec = sq_encode_record(vals);
        let cell = pw.make_leaf_cell(*rowid, &rec);
        cells.push((*rowid, cell));
    }
    let total_cells: usize = cells.iter().map(|(_, c)| c.len()).sum();
    let header_size = 100 + 8;
    if rows.is_empty() {
        // empty master leaf on page 1
    } else if header_size + 2 * cells.len() + total_cells > ps {
        return Err("too many tables for the built-in SQLite schema page (split not supported)".into());
    }
    let mut page = vec![0u8; ps];
    let content_start = if rows.is_empty() { ps } else { ps - total_cells };
    let mut cursor = content_start;
    for (ci, (_, cell)) in cells.iter().enumerate() {
        page[cursor..cursor + cell.len()].copy_from_slice(cell);
        let poff = 100 + 8 + ci * 2;
        page[poff..poff + 2].copy_from_slice(&(cursor as u16).to_be_bytes());
        cursor += cell.len();
    }
    page[100] = 0x0d;
    page[103..105].copy_from_slice(&(cells.len() as u16).to_be_bytes());
    let cs = if ps == 65536 { 0u16 } else { content_start as u16 };
    page[105..107].copy_from_slice(&cs.to_be_bytes());
    pw.pages[0] = page;
    Ok(())
}


fn sq_make_index_cell(pw: &mut SqPageWriter, payload: &[u8]) -> Vec<u8> {
    let usable = pw.page_size;
    let max_local = ((usable - 12) * 64 / 255) - 23;
    let min_local = ((usable - 12) * 32 / 255) - 23;
    let local = if payload.len() <= max_local { payload.len() } else {
        let mut l = min_local + ((payload.len() - min_local) % (usable - 4));
        if l > max_local { l = min_local; }
        l
    };
    let mut cell = Vec::new();
    sq_put_varint(&mut cell, payload.len() as u64);
    cell.extend_from_slice(&payload[..local]);
    if local < payload.len() {
        let mut prev: Option<u32> = None;
        let mut first = 0u32;
        for ch in payload[local..].chunks(usable - 4) {
            let pg = pw.alloc();
            if first == 0 { first = pg; }
            if let Some(pp) = prev {
                let pbuf = &mut pw.pages[pp as usize - 1];
                pbuf[0..4].copy_from_slice(&pg.to_be_bytes());
            }
            let buf = &mut pw.pages[pg as usize - 1];
            buf[4..4 + ch.len()].copy_from_slice(ch);
            prev = Some(pg);
        }
        cell.extend_from_slice(&first.to_be_bytes());
    }
    cell
}

fn sq_ix_local_len(payload_len: usize, ps: usize) -> usize {
    let max_local = ((ps - 12) * 64 / 255) - 23;
    if payload_len <= max_local { return payload_len; }
    let min_local = ((ps - 12) * 32 / 255) - 23;
    let mut l = min_local + ((payload_len - min_local) % (ps - 4));
    if l > max_local { l = min_local; }
    l
}

fn sq_ix_cell_len(payload_len: usize, ps: usize) -> usize {
    let local = sq_ix_local_len(payload_len, ps);
    let mut n = sq_varint_len(payload_len as u64) + local;
    if local < payload_len { n += 4; }
    n
}

fn sq_ix_leaf_weight(keys: &[Vec<u8>], ps: usize) -> usize {
    let mut w = 8 + 2 * keys.len();
    for k in keys { w += sq_ix_cell_len(k.len(), ps); }
    w
}

fn sq_ix_interior_weight(keys: &[Vec<u8>], ps: usize) -> usize {
    let mut w = 12 + 2 * keys.len();
    for k in keys { w += 4 + sq_ix_cell_len(k.len(), ps); }
    w
}

struct SqIxNode {
    leaf: bool,
    keys: Vec<Vec<u8>>,
    children: Vec<usize>,
}

fn sq_ix_split_point_leaf(keys: &[Vec<u8>], ps: usize) -> usize {
    let n = keys.len();
    let mut best = n / 2;
    let mut best_score = usize::MAX;
    for mid in 0..n {
        let lw = sq_ix_leaf_weight(&keys[..mid], ps);
        let rw = sq_ix_leaf_weight(&keys[mid + 1..], ps);
        if lw <= ps && rw <= ps {
            let score = lw.max(rw);
            if score < best_score { best_score = score; best = mid; }
        }
    }
    best
}

fn sq_ix_split_point_interior(keys: &[Vec<u8>], ps: usize) -> usize {
    let n = keys.len();
    let mut best = n / 2;
    let mut best_score = usize::MAX;
    for mid in 0..n {
        let lw = sq_ix_interior_weight(&keys[..mid], ps);
        let rw = sq_ix_interior_weight(&keys[mid + 1..], ps);
        if lw <= ps && rw <= ps {
            let score = lw.max(rw);
            if score < best_score { best_score = score; best = mid; }
        }
    }
    best
}

fn sq_ix_insert(nodes: &mut Vec<SqIxNode>, idx: usize, key: Vec<u8>, ps: usize) -> Option<(Vec<u8>, usize)> {
    if nodes[idx].leaf {
        nodes[idx].keys.push(key);
        if sq_ix_leaf_weight(&nodes[idx].keys, ps) <= ps { return None; }
        let keys = std::mem::take(&mut nodes[idx].keys);
        let mid = sq_ix_split_point_leaf(&keys, ps);
        let sep = keys[mid].clone();
        let left: Vec<Vec<u8>> = keys[..mid].to_vec();
        let right: Vec<Vec<u8>> = keys[mid + 1..].to_vec();
        nodes[idx].keys = left;
        let ni = nodes.len();
        nodes.push(SqIxNode { leaf: true, keys: right, children: Vec::new() });
        Some((sep, ni))
    } else {
        let last_child = *nodes[idx].children.last().unwrap();
        let promoted = sq_ix_insert(nodes, last_child, key, ps);
        if let Some((sep, new_child)) = promoted {
            nodes[idx].keys.push(sep);
            nodes[idx].children.push(new_child);
            if sq_ix_interior_weight(&nodes[idx].keys, ps) <= ps { return None; }
            let keys = std::mem::take(&mut nodes[idx].keys);
            let children = std::mem::take(&mut nodes[idx].children);
            let mid = sq_ix_split_point_interior(&keys, ps);
            let sep2 = keys[mid].clone();
            let left_keys: Vec<Vec<u8>> = keys[..mid].to_vec();
            let left_children: Vec<usize> = children[..=mid].to_vec();
            let right_keys: Vec<Vec<u8>> = keys[mid + 1..].to_vec();
            let right_children: Vec<usize> = children[mid + 1..].to_vec();
            nodes[idx].keys = left_keys;
            nodes[idx].children = left_children;
            let ni = nodes.len();
            nodes.push(SqIxNode { leaf: false, keys: right_keys, children: right_children });
            Some((sep2, ni))
        } else { None }
    }
}

fn sq_build_index_btree(pw: &mut SqPageWriter, entries: &[(Vec<SqVal>, i64)]) -> Result<u32, String> {
    let ps = pw.page_size;
    if entries.is_empty() {
        let pg = pw.alloc();
        let mut page = vec![0u8; ps];
        page[0] = 0x0a;
        let cs = if ps == 65536 { 0u16 } else { ps as u16 };
        page[5..7].copy_from_slice(&cs.to_be_bytes());
        pw.pages[pg as usize - 1] = page;
        return Ok(pg);
    }
    let mut keyed: Vec<(Vec<SqVal>, i64)> = entries.to_vec();
    keyed.sort_by(|a, b| {
        for (x, y) in a.0.iter().zip(b.0.iter()) {
            let c = sql_cmp(x, y);
            if c != std::cmp::Ordering::Equal { return c; }
        }
        a.1.cmp(&b.1)
    });
    let mut nodes: Vec<SqIxNode> = vec![SqIxNode { leaf: true, keys: Vec::new(), children: Vec::new() }];
    let mut root = 0usize;
    for (vals, _rid) in keyed {
        let rec = sq_encode_record(&vals);
        let leaf_cell = sq_ix_cell_len(rec.len(), ps);
        if leaf_cell + 10 > ps { return Err("index entry too large for page".into()); }
        if let Some((sep, new_child)) = sq_ix_insert(&mut nodes, root, rec, ps) {
            let old_root = root;
            let ni = nodes.len();
            nodes.push(SqIxNode { leaf: false, keys: vec![sep], children: vec![old_root, new_child] });
            root = ni;
        }
    }
    let node_pages: Vec<u32> = (0..nodes.len()).map(|_| pw.alloc()).collect();
    for (ni, node) in nodes.iter().enumerate() {
        let pg = node_pages[ni];
        let mut page = vec![0u8; ps];
        if node.leaf {
            let mut cell_bytes: Vec<Vec<u8>> = Vec::new();
            for key in &node.keys {
                cell_bytes.push(sq_make_index_cell(pw, key));
            }
            let total: usize = cell_bytes.iter().map(|c| c.len()).sum();
            let content_start = ps - total;
            let mut cursor = content_start;
            for (ci, c) in cell_bytes.iter().enumerate() {
                page[cursor..cursor + c.len()].copy_from_slice(c);
                let poff = 8 + ci * 2;
                page[poff..poff + 2].copy_from_slice(&(cursor as u16).to_be_bytes());
                cursor += c.len();
            }
            page[0] = 0x0a;
            page[3..5].copy_from_slice(&(cell_bytes.len() as u16).to_be_bytes());
            let cs = if ps == 65536 { 0u16 } else { content_start as u16 };
            page[5..7].copy_from_slice(&cs.to_be_bytes());
        } else {
            let mut cell_bytes: Vec<Vec<u8>> = Vec::new();
            for (ki, key) in node.keys.iter().enumerate() {
                let body = sq_make_index_cell(pw, key);
                let mut c = Vec::new();
                let child = node_pages[node.children[ki]];
                c.extend_from_slice(&child.to_be_bytes());
                c.extend_from_slice(&body);
                cell_bytes.push(c);
            }
            let total: usize = cell_bytes.iter().map(|c| c.len()).sum();
            let content_start = ps - total;
            let mut cursor = content_start;
            for (ci, c) in cell_bytes.iter().enumerate() {
                page[cursor..cursor + c.len()].copy_from_slice(c);
                let poff = 12 + ci * 2;
                page[poff..poff + 2].copy_from_slice(&(cursor as u16).to_be_bytes());
                cursor += c.len();
            }
            page[0] = 0x02;
            page[3..5].copy_from_slice(&(cell_bytes.len() as u16).to_be_bytes());
            let cs = if ps == 65536 { 0u16 } else { content_start as u16 };
            page[5..7].copy_from_slice(&cs.to_be_bytes());
            let right = node_pages[*node.children.last().unwrap()];
            page[8..12].copy_from_slice(&right.to_be_bytes());
        }
        pw.pages[pg as usize - 1] = page;
    }
    Ok(node_pages[root])
}

fn sq_parse_unique_sets(sql: &str, cols: &[SqCol]) -> Vec<Vec<usize>> {
    let toks = match sq_tokenize(sql) { Ok(t) => t, Err(_) => return Vec::new() };
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < toks.len() {
        if matches!(&toks[i], SqTok::Ident(s) if s.eq_ignore_ascii_case("UNIQUE")) {
            let mut j = i + 1;
            while matches!(&toks[j], SqTok::Ident(s) if s.eq_ignore_ascii_case("ON") || s.eq_ignore_ascii_case("CONFLICT") || s.eq_ignore_ascii_case("ROLLBACK") || s.eq_ignore_ascii_case("ABORT") || s.eq_ignore_ascii_case("FAIL") || s.eq_ignore_ascii_case("IGNORE") || s.eq_ignore_ascii_case("REPLACE")) {
                j += 1;
            }
            if matches!(toks.get(j), Some(SqTok::Punct(p)) if p == "(") {
                j += 1;
                let mut set = Vec::new();
                while j < toks.len() {
                    match &toks[j] {
                        SqTok::Ident(name) => {
                            if let Some(ix) = cols.iter().position(|c| c.name.eq_ignore_ascii_case(name)) { set.push(ix); }
                            j += 1;
                            // skip optional COLLATE name / ASC / DESC
                            while j < toks.len() {
                                match &toks[j] {
                                    SqTok::Punct(p) if p == "," || p == ")" => break,
                                    SqTok::Ident(s) if s.eq_ignore_ascii_case("COLLATE") => { j += 2; }
                                    SqTok::Ident(s) if s.eq_ignore_ascii_case("ASC") || s.eq_ignore_ascii_case("DESC") => { j += 1; }
                                    _ => { j += 1; }
                                }
                            }
                        }
                        SqTok::Punct(p) if p == ")" => break,
                        SqTok::Punct(p) if p == "," => { j += 1; }
                        _ => { j += 1; }
                    }
                    if matches!(toks.get(j), Some(SqTok::Punct(p)) if p == ")") { break; }
                }
                if !set.is_empty() { out.push(set); }
            }
        }
        i += 1;
    }
    out
}

fn sq_table_index_columns(tbl: &SqTable) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = Vec::new();
    let pk_cols: Vec<usize> = tbl.cols.iter().enumerate()
        .filter(|(i, c)| c.pk && tbl.ipk != Some(*i))
        .map(|(i, _)| i).collect();
    if !pk_cols.is_empty() { out.push(pk_cols); }
    for set in sq_parse_unique_sets(&tbl.sql, &tbl.cols) {
        if !set.is_empty() && !out.iter().any(|x| x == &set) { out.push(set); }
    }
    for (i, c) in tbl.cols.iter().enumerate() {
        if c.unique && !c.pk {
            let set = vec![i];
            if !out.iter().any(|x| x == &set) { out.push(set); }
        }
    }
    out
}

fn sq_table_needs_sequence(tbl: &SqTable) -> bool {
    let sql_u = tbl.sql.to_ascii_uppercase();
    sql_u.contains("AUTOINCREMENT") && tbl.ipk.is_some()
}

fn sq_db_write_file(db: &SqDb) -> Result<Vec<u8>, String> {
    let page_size = 4096usize;
    let mut pw = SqPageWriter::new(page_size);
    let mut roots: Vec<u32> = Vec::new();
    let mut index_roots: Vec<Vec<(String, u32)>> = Vec::new();
    for tbl in &db.tables {
        let rows: Vec<(i64, Vec<SqVal>)> = tbl.rows.iter().map(|(rid, vals)| {
            let mut v = vals.clone();
            if let Some(ix) = tbl.ipk {
                if ix < v.len() { v[ix] = SqVal::Null; }
            }
            (*rid, v)
        }).collect();
        let root = sq_build_table_btree(&mut pw, &rows)?;
        roots.push(root);
        let idx_sets = sq_table_index_columns(tbl);
        let mut idx_roots = Vec::new();
        for (n, set) in idx_sets.iter().enumerate() {
            let mut entries: Vec<(Vec<SqVal>, i64)> = Vec::new();
            for (rid, vals) in &tbl.rows {
                let mut key: Vec<SqVal> = set.iter().map(|i| vals.get(*i).cloned().unwrap_or(SqVal::Null)).collect();
                key.push(SqVal::Int(*rid));
                entries.push((key, *rid));
            }
            let iroot = sq_build_index_btree(&mut pw, &entries)?;
            idx_roots.push((format!("sqlite_autoindex_{}_{}", tbl.name, n + 1), iroot));
        }
        index_roots.push(idx_roots);
    }
    let mut seq_rows: Vec<(i64, Vec<SqVal>)> = Vec::new();
    let mut seq_rowid = 1i64;
    for tbl in &db.tables {
        if sq_table_needs_sequence(tbl) && tbl.auto_next > 1 {
            let seq = tbl.auto_next.saturating_sub(1).max(tbl.rows.keys().next_back().copied().unwrap_or(0));
            seq_rows.push((seq_rowid, vec![SqVal::Text(tbl.name.clone()), SqVal::Int(seq)]));
            seq_rowid += 1;
        }
    }
    let seq_root = if db.tables.iter().any(sq_table_needs_sequence) {
        Some(sq_build_table_btree(&mut pw, &seq_rows)?)
    } else { None };
    let mut master: Vec<(i64, Vec<SqVal>)> = Vec::new();
    let mut mrow = 1i64;
    for (i, tbl) in db.tables.iter().enumerate() {
        master.push((mrow, vec![
            SqVal::Text("table".into()),
            SqVal::Text(tbl.name.clone()),
            SqVal::Text(tbl.name.clone()),
            SqVal::Int(roots[i] as i64),
            SqVal::Text(tbl.sql.clone()),
        ]));
        mrow += 1;
        for (iname, iroot) in &index_roots[i] {
            master.push((mrow, vec![
                SqVal::Text("index".into()),
                SqVal::Text(iname.clone()),
                SqVal::Text(tbl.name.clone()),
                SqVal::Int(*iroot as i64),
                SqVal::Null,
            ]));
            mrow += 1;
        }
    }
    if let Some(sroot) = seq_root {
        master.push((mrow, vec![
            SqVal::Text("table".into()),
            SqVal::Text("sqlite_sequence".into()),
            SqVal::Text("sqlite_sequence".into()),
            SqVal::Int(sroot as i64),
            SqVal::Text("CREATE TABLE sqlite_sequence(name,seq)".into()),
        ]));
    }
    sq_build_master_page1(&mut pw, &master)?;
    let npages = pw.pages.len();
    let mut file: Vec<u8> = Vec::with_capacity(npages * page_size);
    for p in &pw.pages { file.extend_from_slice(p); }
    {
        let h = &mut file[0..100];
        h[0..16].copy_from_slice(b"SQLite format 3\0");
        h[16..18].copy_from_slice(&(page_size as u16).to_be_bytes());
        h[18] = 1; h[19] = 1;
        h[20] = 0;
        h[21] = 64; h[22] = 32; h[23] = 32;
        h[24..28].copy_from_slice(&1u32.to_be_bytes());
        h[28..32].copy_from_slice(&(npages as u32).to_be_bytes());
        h[32..36].copy_from_slice(&0u32.to_be_bytes());
        h[36..40].copy_from_slice(&0u32.to_be_bytes());
        h[40..44].copy_from_slice(&1u32.to_be_bytes());
        h[44..48].copy_from_slice(&4u32.to_be_bytes());
        h[48..52].copy_from_slice(&0u32.to_be_bytes());
        h[52..56].copy_from_slice(&0u32.to_be_bytes());
        h[56..60].copy_from_slice(&1u32.to_be_bytes());
        h[60..64].copy_from_slice(&0u32.to_be_bytes());
        h[64..68].copy_from_slice(&0u32.to_be_bytes());
        h[68..72].copy_from_slice(&0u32.to_be_bytes());
        for b in h[72..92].iter_mut() { *b = 0; }
        h[92..96].copy_from_slice(&1u32.to_be_bytes());
        h[96..100].copy_from_slice(&3046000u32.to_be_bytes());
    }
    Ok(file)
}

#[derive(Clone, Debug)]
struct SqCol {
    name: String,
    decl: String,
    pk: bool,
    not_null: bool,
    unique: bool,
    default: Option<SqVal>,
}

#[derive(Clone, Debug)]
struct SqTable {
    name: String,
    cols: Vec<SqCol>,
    rows: std::collections::BTreeMap<i64, Vec<SqVal>>,
    sql: String,
    ipk: Option<usize>,
    auto_next: i64,
}

#[derive(Clone, Debug, Default)]
struct SqDb {
    tables: Vec<SqTable>,
    last_id: i64,
}

impl SqDb {
    fn table_index(&self, name: &str) -> Option<usize> {
        self.tables.iter().position(|t| t.name.eq_ignore_ascii_case(name))
    }
    fn is_memory_path(path: &str) -> bool {
        path == ":memory:" || path.starts_with("file::memory:") || path.starts_with("file:memory:")
    }
    fn load(path: &str) -> Result<SqDb, String> {
        if Self::is_memory_path(path) { return Ok(SqDb::default()); }
        let data = match std::fs::read(path) {
            Ok(d) => d,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(SqDb::default()),
            Err(e) => return Err(format!("unable to open database file: {e}")),
        };
        if data.is_empty() { return Ok(SqDb::default()); }
        let ps = sq_page_size(&data)?;
        if data.len() < ps { return Err("truncated database file".into()); }
        let reserved = data[20] as usize;
        let usable = ps.saturating_sub(reserved);
        if usable < 480 { return Err("invalid reserved space in database".into()); }
        let master_rows = sq_read_btree_rows(&data, ps, usable, 1)?;
        let mut db = SqDb::default();
        let mut seq_root: Option<u32> = None;
        for (_, vals) in master_rows {
            if vals.len() < 5 { continue; }
            let typ = vals[0].as_text_lossy();
            if !typ.eq_ignore_ascii_case("table") { continue; }
            let name = vals[1].as_text_lossy();
            if name.eq_ignore_ascii_case("sqlite_sequence") {
                if let SqVal::Int(i) = vals[3] { if i > 0 { seq_root = Some(i as u32); } }
                continue;
            }
            if name.to_ascii_lowercase().starts_with("sqlite_") { continue; }
            let root = match vals[3] { SqVal::Int(i) => i as u32, SqVal::Real(n) => n as u32, _ => 0 };
            if root == 0 { continue; }
            let sql = vals[4].as_text_lossy();
            let cols = sq_parse_create_schema(&sql)?;
            let ipk = if cols.iter().filter(|c| c.pk).count() == 1 {
                cols.iter().position(|c| c.pk && c.decl.trim().eq_ignore_ascii_case("INTEGER"))
            } else { None };
            let raw_rows = sq_read_btree_rows(&data, ps, usable, root)?;
            let mut rows = std::collections::BTreeMap::new();
            for (rowid, rvals) in raw_rows {
                let mut vals = vec![SqVal::Null; cols.len()];
                for (i, v) in rvals.into_iter().enumerate() {
                    if i < vals.len() { vals[i] = v; }
                }
                if let Some(ix) = ipk {
                    if ix < vals.len() { vals[ix] = SqVal::Int(rowid); }
                }
                rows.insert(rowid, vals);
            }
            let auto_next = rows.keys().next_back().map(|r| r + 1).unwrap_or(1)
                .max(ipk.and_then(|ix| rows.values().filter_map(|v| match v.get(ix) { Some(SqVal::Int(i)) => Some(*i + 1), _ => None }).max()).unwrap_or(1));
            db.tables.push(SqTable { name, cols, rows, sql, ipk, auto_next });
        }
        if let Some(root) = seq_root {
            if let Ok(seq_rows) = sq_read_btree_rows(&data, ps, usable, root) {
                for (_, vals) in seq_rows {
                    if vals.len() < 2 { continue; }
                    let tname = vals[0].as_text_lossy();
                    let seq = match &vals[1] { SqVal::Int(i) => *i, SqVal::Real(n) => *n as i64, _ => continue };
                    for tbl in db.tables.iter_mut() {
                        if tbl.name.eq_ignore_ascii_case(&tname) && sq_table_needs_sequence(tbl) {
                            let min_next = seq.saturating_add(1).max(1);
                            if tbl.auto_next < min_next { tbl.auto_next = min_next; }
                        }
                    }
                }
            }
        }
        Ok(db)
    }
    fn store(&self, path: &str) -> Result<(), String> {
        if Self::is_memory_path(path) { return Ok(()); }
        let file = sq_db_write_file(self)?;
        std::fs::write(path, file).map_err(|e| format!("unable to write database file: {e}"))
    }
}

#[derive(Clone, Debug, PartialEq)]
enum SqTok { Ident(String), Str(String), Num(String), Param(String), Punct(String), Eof }

fn sq_tokenize(sql: &str) -> Result<Vec<SqTok>, String> {
    let cs: Vec<char> = sql.chars().collect();
    let mut i = 0usize;
    let mut out = Vec::new();
    while i < cs.len() {
        let c = cs[i];
        if c.is_whitespace() { i += 1; continue; }
        if c == '-' && i + 1 < cs.len() && cs[i + 1] == '-' {
            while i < cs.len() && cs[i] != '\n' { i += 1; }
            continue;
        }
        if c == '/' && i + 1 < cs.len() && cs[i + 1] == '*' {
            i += 2;
            while i + 1 < cs.len() && !(cs[i] == '*' && cs[i + 1] == '/') { i += 1; }
            if i + 1 < cs.len() { i += 2; }
            continue;
        }
        if c == '\'' {
            i += 1;
            let mut s = String::new();
            let mut closed = false;
            while i < cs.len() {
                if cs[i] == '\'' {
                    if i + 1 < cs.len() && cs[i + 1] == '\'' { s.push('\''); i += 2; continue; }
                    i += 1; closed = true; break;
                }
                s.push(cs[i]); i += 1;
            }
            if !closed { return Err("unterminated string literal".into()); }
            out.push(SqTok::Str(s));
            continue;
        }
        if c == '"' || c == '`' {
            let q = c; i += 1;
            let mut s = String::new();
            let mut closed = false;
            while i < cs.len() {
                if cs[i] == q {
                    if i + 1 < cs.len() && cs[i + 1] == q { s.push(q); i += 2; continue; }
                    i += 1; closed = true; break;
                }
                s.push(cs[i]); i += 1;
            }
            if !closed { return Err("unterminated quoted identifier".into()); }
            out.push(SqTok::Ident(s));
            continue;
        }
        if c == '[' {
            i += 1;
            let mut s = String::new();
            let mut closed = false;
            while i < cs.len() {
                if cs[i] == ']' { i += 1; closed = true; break; }
                s.push(cs[i]); i += 1;
            }
            if !closed { return Err("unterminated bracketed identifier".into()); }
            out.push(SqTok::Ident(s));
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && i + 1 < cs.len() && cs[i + 1].is_ascii_digit()) {
            let start = i;
            if c == '0' && i + 1 < cs.len() && (cs[i + 1] == 'x' || cs[i + 1] == 'X') {
                i += 2;
                while i < cs.len() && cs[i].is_ascii_hexdigit() { i += 1; }
            } else {
                while i < cs.len() && (cs[i].is_ascii_digit() || cs[i] == '.') { i += 1; }
                if i < cs.len() && (cs[i] == 'e' || cs[i] == 'E') {
                    let save = i;
                    i += 1;
                    if i < cs.len() && (cs[i] == '+' || cs[i] == '-') { i += 1; }
                    let ds = i;
                    while i < cs.len() && cs[i].is_ascii_digit() { i += 1; }
                    if i == ds { i = save; }
                }
            }
            out.push(SqTok::Num(cs[start..i].iter().collect()));
            continue;
        }
        if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < cs.len() && (cs[i].is_alphanumeric() || cs[i] == '_' || cs[i] == '$') { i += 1; }
            out.push(SqTok::Ident(cs[start..i].iter().collect()));
            continue;
        }
        if c == '?' || c == ':' || c == '@' || c == '$' {
            let start = i;
            i += 1;
            if c == '?' {
                while i < cs.len() && cs[i].is_ascii_digit() { i += 1; }
            } else {
                while i < cs.len() && (cs[i].is_alphanumeric() || cs[i] == '_') { i += 1; }
                if i == start + 1 { return Err(format!("invalid parameter near '{c}'")); }
            }
            out.push(SqTok::Param(cs[start..i].iter().collect()));
            continue;
        }
        let two: String = if i + 1 < cs.len() { cs[i..i + 2].iter().collect() } else { String::new() };
        if matches!(two.as_str(), "||" | "<=" | ">=" | "<>" | "!=" | "==") {
            out.push(SqTok::Punct(two));
            i += 2;
            continue;
        }
        if "(),.*+-/%=<>;~".contains(c) {
            out.push(SqTok::Punct(c.to_string()));
            i += 1;
            continue;
        }
        return Err(format!("unexpected character '{c}' in SQL"));
    }
    out.push(SqTok::Eof);
    Ok(out)
}

#[derive(Clone, Debug)]
enum SqExpr {
    Lit(SqVal),
    Param(String),
    Column(Option<String>, String),
    Unary(String, Box<SqExpr>),
    Binary(String, Box<SqExpr>, Box<SqExpr>),
    Func(String, Vec<SqExpr>, bool, bool), // name, args, distinct, star
    IsNull(Box<SqExpr>, bool),
    InList(Box<SqExpr>, Vec<SqExpr>, bool),
    Between(Box<SqExpr>, Box<SqExpr>, Box<SqExpr>, bool),
    Like(Box<SqExpr>, Box<SqExpr>, bool),
}

#[derive(Clone, Debug)]
enum SqSelectItem { Star, TableStar(String), Expr(SqExpr, Option<String>) }

#[derive(Clone, Copy, Debug, PartialEq)]
enum SqJoinKind { First, Inner, Left, Cross }

#[derive(Clone, Debug)]
struct SqFromTable { name: String, alias: Option<String>, join: SqJoinKind, on: Option<SqExpr> }

#[derive(Clone, Debug)]
struct SqOrderItem { expr: SqExpr, desc: bool }

#[derive(Clone, Debug)]
enum SqStmt {
    CreateTable { name: String, if_not_exists: bool, cols: Vec<SqCol>, sql: String },
    DropTable { name: String, if_exists: bool },
    Insert { table: String, columns: Option<Vec<String>>, rows: Vec<Vec<SqExpr>> },
    Select { distinct: bool, items: Vec<SqSelectItem>, from: Vec<SqFromTable>, where_expr: Option<SqExpr>, group_by: Vec<SqExpr>, having: Option<SqExpr>, order_by: Vec<SqOrderItem>, limit: Option<SqExpr>, offset: Option<SqExpr> },
    Update { table: String, sets: Vec<(String, SqExpr)>, where_expr: Option<SqExpr> },
    Delete { table: String, where_expr: Option<SqExpr> },
    Begin, Commit, Rollback,
}

struct SqParser {
    toks: Vec<SqTok>,
    pos: usize,
    raw: String,
    param_count: usize,
    param_names: std::collections::BTreeMap<String, usize>,
}

const SQ_CLAUSE_KWS: &[&str] = &["FROM", "WHERE", "GROUP", "HAVING", "ORDER", "LIMIT", "OFFSET", "JOIN", "INNER", "LEFT", "RIGHT", "FULL", "CROSS", "OUTER", "NATURAL", "ON", "SET", "VALUES", "INTO", "UNION", "EXCEPT", "INTERSECT", "AS", "AND", "OR"];

impl SqParser {
    fn new(sql: &str) -> Result<Self, String> {
        let toks = sq_tokenize(sql)?;
        Ok(SqParser { toks, pos: 0, raw: sql.trim().trim_end_matches(';').trim().to_string(), param_count: 0, param_names: std::collections::BTreeMap::new() })
    }
    fn peek(&self) -> &SqTok { self.toks.get(self.pos).unwrap_or(&SqTok::Eof) }
    fn peek_at(&self, n: usize) -> &SqTok { self.toks.get(self.pos + n).unwrap_or(&SqTok::Eof) }
    fn next_tok(&mut self) -> SqTok { let t = self.peek().clone(); if self.pos < self.toks.len() { self.pos += 1; } t }
    fn is_kw(t: &SqTok, kw: &str) -> bool { matches!(t, SqTok::Ident(s) if s.eq_ignore_ascii_case(kw)) }
    fn peek_kw(&self, kw: &str) -> bool { Self::is_kw(self.peek(), kw) }
    fn peek_kw_at(&self, n: usize, kw: &str) -> bool { Self::is_kw(self.peek_at(n), kw) }
    fn eat_kw(&mut self, kw: &str) -> bool {
        if self.peek_kw(kw) { self.pos += 1; true } else { false }
    }
    fn expect_kw(&mut self, kw: &str) -> Result<(), String> {
        if self.eat_kw(kw) { Ok(()) } else { Err(format!("expected {kw}, found {}", self.tok_desc())) }
    }
    fn tok_desc(&self) -> String {
        match self.peek() {
            SqTok::Ident(s) => s.clone(), SqTok::Str(s) => format!("'{s}'"), SqTok::Num(s) => s.clone(),
            SqTok::Param(s) => s.clone(), SqTok::Punct(s) => s.clone(), SqTok::Eof => "end of SQL".into(),
        }
    }
    fn eat_punct(&mut self, p: &str) -> bool {
        if matches!(self.peek(), SqTok::Punct(x) if x == p) { self.pos += 1; true } else { false }
    }
    fn expect_punct(&mut self, p: &str) -> Result<(), String> {
        if self.eat_punct(p) { Ok(()) } else { Err(format!("expected '{p}', found {}", self.tok_desc())) }
    }
    fn parse_ident(&mut self) -> Result<String, String> {
        match self.next_tok() {
            SqTok::Ident(s) => Ok(s),
            SqTok::Str(s) => Ok(s),
            t => Err(format!("expected identifier, found {}", match t { SqTok::Eof => "end of SQL".into(), x => format!("{x:?}") })),
        }
    }
    fn parse_name_or_alias(&mut self) -> Result<Option<String>, String> {
        if self.eat_kw("AS") { return Ok(Some(self.parse_ident()?)); }
        if let SqTok::Ident(s) = self.peek() {
            if !SQ_CLAUSE_KWS.iter().any(|k| s.eq_ignore_ascii_case(k)) {
                let al = s.clone(); self.pos += 1; return Ok(Some(al));
            }
        }
        Ok(None)
    }
}

impl SqParser {
    fn skip_balanced_parens(&mut self) -> Result<(), String> {
        self.expect_punct("(")?;
        let mut depth = 1usize;
        while depth > 0 {
            match self.next_tok() {
                SqTok::Punct(p) if p == "(" => depth += 1,
                SqTok::Punct(p) if p == ")" => depth -= 1,
                SqTok::Eof => return Err("unbalanced parentheses in SQL".into()),
                _ => {}
            }
        }
        Ok(())
    }
    fn parse_default_literal(&mut self) -> Option<SqVal> {
        let mut neg = false;
        if self.eat_punct("-") { neg = true; } else { self.eat_punct("+"); }
        let v = match self.next_tok() {
            SqTok::Num(s) => {
                let val = if s.starts_with("0x") || s.starts_with("0X") {
                    i64::from_str_radix(&s[2..], 16).ok().map(|x| if neg { SqVal::Int(-x) } else { SqVal::Int(x) })
                } else if s.contains('.') || s.contains('e') || s.contains('E') {
                    s.parse::<f64>().ok().map(|x| SqVal::Real(if neg { -x } else { x }))
                } else {
                    s.parse::<i64>().ok().map(|x| SqVal::Int(if neg { -x } else { x }))
                        .or_else(|| s.parse::<f64>().ok().map(|x| SqVal::Real(if neg { -x } else { x })))
                };
                val
            }
            SqTok::Str(s) => Some(SqVal::Text(s)),
            SqTok::Ident(s) => {
                if s.eq_ignore_ascii_case("NULL") { Some(SqVal::Null) }
                else if s.eq_ignore_ascii_case("TRUE") { Some(SqVal::Int(1)) }
                else if s.eq_ignore_ascii_case("FALSE") { Some(SqVal::Int(0)) }
                else { None }
            }
            SqTok::Punct(p) if p == "(" => {
                let inner = self.parse_default_literal();
                let _ = self.skip_balanced_parens_after_open();
                inner
            }
            _ => None,
        };
        v
    }
    fn skip_balanced_parens_after_open(&mut self) -> Result<(), String> {
        let mut depth = 1usize;
        while depth > 0 {
            match self.next_tok() {
                SqTok::Punct(p) if p == "(" => depth += 1,
                SqTok::Punct(p) if p == ")" => depth -= 1,
                SqTok::Eof => return Err("unbalanced parentheses in SQL".into()),
                _ => {}
            }
        }
        Ok(())
    }
    fn parse_column_def(&mut self) -> Result<SqCol, String> {
        let name = self.parse_ident()?;
        let mut decl = String::new();
        while !matches!(self.peek(), SqTok::Punct(p) if p == "," || p == ")") && !matches!(self.peek(), SqTok::Eof) {
            if self.peek_kw("PRIMARY") || self.peek_kw("NOT") || self.peek_kw("UNIQUE") || self.peek_kw("DEFAULT")
                || self.peek_kw("CHECK") || self.peek_kw("COLLATE") || self.peek_kw("REFERENCES")
                || self.peek_kw("CONSTRAINT") || self.peek_kw("GENERATED") || self.peek_kw("NULL") || self.peek_kw("AUTOINCREMENT") {
                break;
            }
            if self.eat_punct("(") {
                let mut d = 0usize;
                while d > 0 || !self.eat_punct(")") {
                    match self.next_tok() {
                        SqTok::Punct(p) if p == "(" => d += 1,
                        SqTok::Punct(p) if p == ")" => { if d == 0 { break; } d -= 1; }
                        SqTok::Eof => return Err("unterminated column type".into()),
                        _ => {}
                    }
                }
                continue;
            }
            match self.next_tok() {
                SqTok::Ident(s) => { if !decl.is_empty() { decl.push(' '); } decl.push_str(&s); }
                SqTok::Num(s) => { if !decl.is_empty() { decl.push(' '); } decl.push_str(&s); }
                _ => break,
            }
        }
        let mut col = SqCol { name, decl, pk: false, not_null: false, unique: false, default: None };
        loop {
            if matches!(self.peek(), SqTok::Punct(p) if p == "," || p == ")") || matches!(self.peek(), SqTok::Eof) { break; }
            if self.eat_kw("PRIMARY") {
                self.expect_kw("KEY")?;
                col.pk = true;
                let _ = self.eat_kw("ASC") || self.eat_kw("DESC");
                let _ = self.eat_kw("AUTOINCREMENT");
            } else if self.eat_kw("NOT") {
                self.expect_kw("NULL")?;
                col.not_null = true;
            } else if self.eat_kw("NULL") {
            } else if self.eat_kw("UNIQUE") {
                col.unique = true;
            } else if self.eat_kw("DEFAULT") {
                col.default = self.parse_default_literal();
            } else if self.eat_kw("CHECK") {
                self.skip_balanced_parens()?;
            } else if self.eat_kw("COLLATE") {
                let _ = self.parse_ident();
            } else if self.eat_kw("REFERENCES") {
                let _ = self.parse_ident();
                if matches!(self.peek(), SqTok::Punct(p) if p == "(") { self.skip_balanced_parens()?; }
                while self.peek_kw("ON") {
                    self.pos += 1;
                    let _ = self.next_tok();
                    if self.peek_kw("SET") || self.peek_kw("CASCADE") || self.peek_kw("RESTRICT") || self.peek_kw("NO") {
                        let _ = self.next_tok();
                        if self.peek_kw("NULL") || self.peek_kw("DEFAULT") || self.peek_kw("ACTION") { let _ = self.next_tok(); }
                    }
                }
            } else if self.eat_kw("CONSTRAINT") {
                let _ = self.parse_ident();
            } else if self.eat_kw("GENERATED") {
                let _ = self.eat_kw("ALWAYS");
                if self.eat_kw("AS") { if matches!(self.peek(), SqTok::Punct(p) if p == "(") { self.skip_balanced_parens()?; } }
                let _ = self.eat_kw("STORED") || self.eat_kw("VIRTUAL");
            } else {
                // consume unknown constraint token(s)
                self.next_tok();
            }
        }
        Ok(col)
    }
    fn parse_create_table(&mut self) -> Result<SqStmt, String> {
        self.expect_kw("CREATE")?;
        let _ = self.eat_kw("TEMP") || self.eat_kw("TEMPORARY");
        self.expect_kw("TABLE")?;
        let mut if_not_exists = false;
        if self.eat_kw("IF") {
            self.expect_kw("NOT")?;
            self.expect_kw("EXISTS")?;
            if_not_exists = true;
        }
        let name = self.parse_ident()?;
        if self.eat_kw("AS") { return Err("CREATE TABLE AS SELECT is not supported".into()); }
        self.expect_punct("(")?;
        let mut cols: Vec<SqCol> = Vec::new();
        let mut table_pk: Vec<String> = Vec::new();
        loop {
            if matches!(self.peek(), SqTok::Punct(p) if p == ")") { break; }
            if self.eat_punct(",") { continue; }
            let mut is_table_constraint = false;
            if self.eat_kw("CONSTRAINT") {
                let _ = self.parse_ident();
                is_table_constraint = true;
            }
            if self.peek_kw("PRIMARY") || self.peek_kw("UNIQUE") || self.peek_kw("FOREIGN") || self.peek_kw("CHECK") {
                is_table_constraint = true;
            }
            if is_table_constraint {
                if self.eat_kw("PRIMARY") {
                    self.expect_kw("KEY")?;
                    if self.eat_punct("(") {
                        loop {
                            let cname = self.parse_ident()?;
                            table_pk.push(cname);
                            let _ = self.eat_kw("ASC") || self.eat_kw("DESC");
                            let _ = self.eat_kw("COLLATE");
                            if matches!(self.peek(), SqTok::Ident(_)) && !matches!(self.peek(), SqTok::Punct(_)) {
                                // optional collation name; heuristics only
                            }
                            if self.eat_punct(")") { break; }
                            if !self.eat_punct(",") { return Err(format!("expected ',' or ')' in PRIMARY KEY, found {}", self.tok_desc())); }
                        }
                    }
                    while !matches!(self.peek(), SqTok::Punct(p) if p == "," || p == ")") && !matches!(self.peek(), SqTok::Eof) { self.next_tok(); }
                } else if self.eat_kw("UNIQUE") {
                    if matches!(self.peek(), SqTok::Punct(p) if p == "(") { self.skip_balanced_parens()?; }
                } else if self.eat_kw("FOREIGN") {
                    self.expect_kw("KEY")?;
                    if matches!(self.peek(), SqTok::Punct(p) if p == "(") { self.skip_balanced_parens()?; }
                    if self.eat_kw("REFERENCES") { let _ = self.parse_ident(); if matches!(self.peek(), SqTok::Punct(p) if p == "(") { self.skip_balanced_parens()?; } }
                } else if self.eat_kw("CHECK") {
                    if matches!(self.peek(), SqTok::Punct(p) if p == "(") { self.skip_balanced_parens()?; }
                }
                while !matches!(self.peek(), SqTok::Punct(p) if p == "," || p == ")") && !matches!(self.peek(), SqTok::Eof) {
                    if matches!(self.peek(), SqTok::Punct(p) if p == "(") { self.skip_balanced_parens()?; } else { self.next_tok(); }
                }
            } else {
                let col = self.parse_column_def()?;
                cols.push(col);
            }
            if self.eat_punct(",") { continue; }
            if matches!(self.peek(), SqTok::Punct(p) if p == ")") { break; }
            if matches!(self.peek(), SqTok::Eof) { return Err("unterminated CREATE TABLE".into()); }
        }
        self.expect_punct(")")?;
        for pk_name in &table_pk {
            if let Some(c) = cols.iter_mut().find(|c| c.name.eq_ignore_ascii_case(pk_name)) { c.pk = true; }
        }
        while !matches!(self.peek(), SqTok::Eof) && !matches!(self.peek(), SqTok::Punct(p) if p == ";") { self.next_tok(); }
        Ok(SqStmt::CreateTable { name, if_not_exists, cols, sql: self.raw.clone() })
    }
    fn parse_insert(&mut self) -> Result<SqStmt, String> {
        self.expect_kw("INSERT")?;
        if self.eat_kw("OR") { let _ = self.next_tok(); }
        self.expect_kw("INTO")?;
        let table = self.parse_ident()?;
        let mut columns = None;
        if self.eat_punct("(") {
            let mut cols = Vec::new();
            loop {
                cols.push(self.parse_ident()?);
                if !self.eat_punct(",") { break; }
            }
            self.expect_punct(")")?;
            columns = Some(cols);
        }
        if self.eat_kw("DEFAULT") {
            self.expect_kw("VALUES")?;
            return Ok(SqStmt::Insert { table, columns, rows: vec![Vec::new()] });
        }
        self.expect_kw("VALUES")?;
        let mut rows = Vec::new();
        loop {
            self.expect_punct("(")?;
            let mut row = Vec::new();
            if !self.eat_punct(")") {
                loop {
                    if self.eat_kw("DEFAULT") { row.push(SqExpr::Lit(SqVal::Null)); }
                    else { row.push(self.parse_expr()?); }
                    if !self.eat_punct(",") { break; }
                }
                self.expect_punct(")")?;
            }
            rows.push(row);
            if !self.eat_punct(",") { break; }
        }
        Ok(SqStmt::Insert { table, columns, rows })
    }
    fn parse_from_table_list(&mut self) -> Result<Vec<SqFromTable>, String> {
        let mut from = Vec::new();
        let mut first = true;
        loop {
            let join = if first {
                first = false;
                SqJoinKind::First
            } else if self.eat_punct(",") {
                SqJoinKind::Cross
            } else if self.eat_kw("JOIN") {
                SqJoinKind::Inner
            } else if self.eat_kw("INNER") {
                self.expect_kw("JOIN")?;
                SqJoinKind::Inner
            } else if self.eat_kw("LEFT") {
                let _ = self.eat_kw("OUTER");
                self.expect_kw("JOIN")?;
                SqJoinKind::Left
            } else if self.eat_kw("CROSS") {
                self.expect_kw("JOIN")?;
                SqJoinKind::Cross
            } else {
                break;
            };
            let name = self.parse_ident()?;
            let alias = if self.eat_kw("AS") {
                Some(self.parse_ident()?)
            } else if let SqTok::Ident(s) = self.peek() {
                if !SQ_CLAUSE_KWS.iter().any(|k| s.eq_ignore_ascii_case(k)) && !s.eq_ignore_ascii_case("ON") {
                    let a = s.clone(); self.pos += 1; Some(a)
                } else { None }
            } else { None };
            let on = if self.eat_kw("ON") { Some(self.parse_expr()?) } else { None };
            from.push(SqFromTable { name, alias, join, on });
        }
        Ok(from)
    }
    fn parse_select(&mut self) -> Result<SqStmt, String> {
        self.expect_kw("SELECT")?;
        let mut distinct = false;
        if self.eat_kw("DISTINCT") { distinct = true; } else { let _ = self.eat_kw("ALL"); }
        let mut items = Vec::new();
        loop {
            if self.eat_punct("*") {
                items.push(SqSelectItem::Star);
            } else if let SqTok::Ident(t) = self.peek().clone() {
                if matches!(self.peek_at(1), SqTok::Punct(p) if p == ".") && matches!(self.peek_at(2), SqTok::Punct(p) if p == "*") {
                    self.pos += 3;
                    items.push(SqSelectItem::TableStar(t));
                } else {
                    let e = self.parse_expr()?;
                    let alias = self.parse_select_alias()?;
                    items.push(SqSelectItem::Expr(e, alias));
                }
            } else {
                let e = self.parse_expr()?;
                let alias = self.parse_select_alias()?;
                items.push(SqSelectItem::Expr(e, alias));
            }
            if !self.eat_punct(",") { break; }
        }
        let mut from = Vec::new();
        if self.eat_kw("FROM") { from = self.parse_from_table_list()?; }
        let mut where_expr = None;
        let mut group_by = Vec::new();
        let mut having = None;
        let mut order_by = Vec::new();
        let mut limit = None;
        let mut offset = None;
        loop {
            if self.eat_kw("WHERE") {
                if where_expr.is_some() { return Err("duplicate WHERE clause".into()); }
                where_expr = Some(self.parse_expr()?);
            } else if self.eat_kw("GROUP") {
                self.expect_kw("BY")?;
                loop {
                    group_by.push(self.parse_expr()?);
                    if !self.eat_punct(",") { break; }
                }
            } else if self.eat_kw("HAVING") {
                having = Some(self.parse_expr()?);
            } else if self.eat_kw("ORDER") {
                self.expect_kw("BY")?;
                loop {
                    let e = self.parse_expr()?;
                    let desc = if self.eat_kw("DESC") { true } else { let _ = self.eat_kw("ASC"); false };
                    order_by.push(SqOrderItem { expr: e, desc });
                    if !self.eat_punct(",") { break; }
                }
            } else if self.eat_kw("LIMIT") {
                let first = self.parse_expr()?;
                if self.eat_kw("OFFSET") {
                    offset = Some(self.parse_expr()?);
                    limit = Some(first);
                } else if self.eat_punct(",") {
                    offset = Some(first);
                    limit = Some(self.parse_expr()?);
                } else {
                    limit = Some(first);
                }
            } else if self.eat_kw("OFFSET") {
                offset = Some(self.parse_expr()?);
            } else { break; }
        }
        Ok(SqStmt::Select { distinct, items, from, where_expr, group_by, having, order_by, limit, offset })
    }
    fn parse_select_alias(&mut self) -> Result<Option<String>, String> {
        if self.eat_kw("AS") { return Ok(Some(self.parse_ident()?)); }
        if let SqTok::Ident(s) = self.peek() {
            if !SQ_CLAUSE_KWS.iter().any(|k| s.eq_ignore_ascii_case(k))
                && !s.eq_ignore_ascii_case("ASC") && !s.eq_ignore_ascii_case("DESC")
                && !s.eq_ignore_ascii_case("IS") && !s.eq_ignore_ascii_case("IN")
                && !s.eq_ignore_ascii_case("LIKE") && !s.eq_ignore_ascii_case("BETWEEN") {
                let a = s.clone(); self.pos += 1; return Ok(Some(a));
            }
        }
        Ok(None)
    }
    fn parse_update(&mut self) -> Result<SqStmt, String> {
        self.expect_kw("UPDATE")?;
        let table = self.parse_ident()?;
        if self.eat_kw("AS") { let _ = self.parse_ident()?; }
        self.expect_kw("SET")?;
        let mut sets = Vec::new();
        loop {
            let col = self.parse_ident()?;
            self.expect_punct("=")?;
            let e = self.parse_expr()?;
            sets.push((col, e));
            if !self.eat_punct(",") { break; }
        }
        let where_expr = if self.eat_kw("WHERE") { Some(self.parse_expr()?) } else { None };
        Ok(SqStmt::Update { table, sets, where_expr })
    }
    fn parse_delete(&mut self) -> Result<SqStmt, String> {
        self.expect_kw("DELETE")?;
        self.expect_kw("FROM")?;
        let table = self.parse_ident()?;
        let where_expr = if self.eat_kw("WHERE") { Some(self.parse_expr()?) } else { None };
        Ok(SqStmt::Delete { table, where_expr })
    }
    fn parse_stmt(&mut self) -> Result<SqStmt, String> {
        if self.peek_kw("CREATE") { return self.parse_create_table(); }
        if self.peek_kw("DROP") {
            self.pos += 1;
            self.expect_kw("TABLE")?;
            let if_exists = if self.eat_kw("IF") { self.expect_kw("EXISTS")?; true } else { false };
            let name = self.parse_ident()?;
            return Ok(SqStmt::DropTable { name, if_exists });
        }
        if self.peek_kw("INSERT") { return self.parse_insert(); }
        if self.peek_kw("SELECT") { return self.parse_select(); }
        if self.peek_kw("UPDATE") { return self.parse_update(); }
        if self.peek_kw("DELETE") { return self.parse_delete(); }
        if self.peek_kw("BEGIN") { self.pos += 1; if self.peek_kw("TRANSACTION") || self.peek_kw("DEFERRED") || self.peek_kw("IMMEDIATE") || self.peek_kw("EXCLUSIVE") { self.pos += 1; } return Ok(SqStmt::Begin); }
        if self.peek_kw("COMMIT") || self.peek_kw("END") { self.pos += 1; if self.peek_kw("TRANSACTION") { self.pos += 1; } return Ok(SqStmt::Commit); }
        if self.peek_kw("ROLLBACK") { self.pos += 1; if self.peek_kw("TRANSACTION") { self.pos += 1; } return Ok(SqStmt::Rollback); }
        if self.peek_kw("PRAGMA") { return Err("PRAGMA is not supported by the built-in SQLite engine".into()); }
        Err(format!("unsupported or invalid SQL near {}", self.tok_desc()))
    }
    fn parse_expr(&mut self) -> Result<SqExpr, String> { self.parse_or() }
    fn parse_or(&mut self) -> Result<SqExpr, String> {
        let mut left = self.parse_and()?;
        while self.eat_kw("OR") {
            let right = self.parse_and()?;
            left = SqExpr::Binary("OR".into(), Box::new(left), Box::new(right));
        }
        Ok(left)
    }
    fn parse_and(&mut self) -> Result<SqExpr, String> {
        let mut left = self.parse_not()?;
        while self.eat_kw("AND") {
            let right = self.parse_not()?;
            left = SqExpr::Binary("AND".into(), Box::new(left), Box::new(right));
        }
        Ok(left)
    }
    fn parse_not(&mut self) -> Result<SqExpr, String> {
        if self.eat_kw("NOT") { return Ok(SqExpr::Unary("NOT".into(), Box::new(self.parse_not()?))); }
        self.parse_comparison()
    }
    fn parse_comparison(&mut self) -> Result<SqExpr, String> {
        let mut left = self.parse_additive()?;
        loop {
            let mut neg = false;
            if self.peek_kw("NOT") && (self.peek_kw_at(1, "IN") || self.peek_kw_at(1, "LIKE") || self.peek_kw_at(1, "BETWEEN")) {
                self.pos += 1; neg = true;
            }
            if self.eat_kw("IS") {
                let is_not = self.eat_kw("NOT");
                if self.eat_kw("NULL") {
                    left = SqExpr::IsNull(Box::new(left), is_not);
                } else {
                    let right = self.parse_additive()?;
                    left = SqExpr::Binary(if is_not { "IS NOT".into() } else { "IS".into() }, Box::new(left), Box::new(right));
                }
                continue;
            }
            if self.eat_kw("IN") {
                self.expect_punct("(")?;
                let mut list = Vec::new();
                if !self.eat_punct(")") {
                    loop {
                        list.push(self.parse_expr()?);
                        if !self.eat_punct(",") { break; }
                    }
                    self.expect_punct(")")?;
                }
                left = SqExpr::InList(Box::new(left), list, neg);
                continue;
            }
            if self.eat_kw("LIKE") {
                let right = self.parse_additive()?;
                left = SqExpr::Like(Box::new(left), Box::new(right), neg);
                continue;
            }
            if self.eat_kw("BETWEEN") {
                let low = self.parse_additive()?;
                self.expect_kw("AND")?;
                let high = self.parse_additive()?;
                left = SqExpr::Between(Box::new(left), Box::new(low), Box::new(high), neg);
                continue;
            }
            if neg { return Err("expected IN, LIKE, or BETWEEN after NOT".into()); }
            let op = match self.peek() {
                SqTok::Punct(p) if matches!(p.as_str(), "=" | "==" | "!=" | "<>" | "<" | "<=" | ">" | ">=") => {
                    let mut op = p.clone(); self.pos += 1;
                    if op == "==" { op = "=".into(); }
                    if op == "!=" { op = "<>".into(); }
                    op
                }
                _ => break,
            };
            let right = self.parse_additive()?;
            left = SqExpr::Binary(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }
    fn parse_additive(&mut self) -> Result<SqExpr, String> {
        let mut left = self.parse_mul()?;
        loop {
            let op = match self.peek() { SqTok::Punct(p) if p == "+" || p == "-" => p.clone(), _ => break };
            self.pos += 1;
            let right = self.parse_mul()?;
            left = SqExpr::Binary(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }
    fn parse_mul(&mut self) -> Result<SqExpr, String> {
        let mut left = self.parse_concat()?;
        loop {
            let op = match self.peek() { SqTok::Punct(p) if p == "*" || p == "/" || p == "%" => p.clone(), _ => break };
            self.pos += 1;
            let right = self.parse_concat()?;
            left = SqExpr::Binary(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }
    fn parse_concat(&mut self) -> Result<SqExpr, String> {
        let mut left = self.parse_unary()?;
        while self.eat_punct("||") {
            let right = self.parse_unary()?;
            left = SqExpr::Binary("||".into(), Box::new(left), Box::new(right));
        }
        Ok(left)
    }
    fn parse_unary(&mut self) -> Result<SqExpr, String> {
        if self.eat_punct("-") { return Ok(SqExpr::Unary("-".into(), Box::new(self.parse_unary()?))); }
        if self.eat_punct("+") { return Ok(SqExpr::Unary("+".into(), Box::new(self.parse_unary()?))); }
        if self.eat_punct("~") { return Ok(SqExpr::Unary("~".into(), Box::new(self.parse_unary()?))); }
        if self.eat_kw("NOT") { return Ok(SqExpr::Unary("NOT".into(), Box::new(self.parse_unary()?))); }
        self.parse_primary()
    }
    fn parse_primary(&mut self) -> Result<SqExpr, String> {
        if self.eat_punct("(") {
            let e = self.parse_expr()?;
            self.expect_punct(")")?;
            return Ok(e);
        }
        match self.next_tok() {
            SqTok::Num(s) => {
                if s.starts_with("0x") || s.starts_with("0X") {
                    let x = i64::from_str_radix(&s[2..], 16).map_err(|_| format!("invalid hex literal {s}"))?;
                    return Ok(SqExpr::Lit(SqVal::Int(x)));
                }
                if s.contains('.') || s.contains('e') || s.contains('E') {
                    let n = s.parse::<f64>().map_err(|_| format!("invalid number {s}"))?;
                    Ok(SqExpr::Lit(SqVal::Real(n)))
                } else if let Ok(i) = s.parse::<i64>() {
                    Ok(SqExpr::Lit(SqVal::Int(i)))
                } else {
                    let n = s.parse::<f64>().map_err(|_| format!("invalid number {s}"))?;
                    Ok(SqExpr::Lit(SqVal::Real(n)))
                }
            }
            SqTok::Str(s) => Ok(SqExpr::Lit(SqVal::Text(s))),
            SqTok::Param(p) => {
                if p == "?" {
                    let idx = self.param_count;
                    self.param_count += 1;
                    Ok(SqExpr::Param(format!("#{idx}")))
                } else if p.starts_with('?') {
                    let n: usize = p[1..].parse().map_err(|_| format!("invalid parameter {p}"))?;
                    if n == 0 { return Err("parameter index must be >= 1".into()); }
                    if n > self.param_count { self.param_count = n; }
                    if !self.param_names.contains_key(&p) { self.param_names.insert(p.clone(), n - 1); }
                    Ok(SqExpr::Param(format!("#{}", n - 1)))
                } else {
                    let pname = p.clone();
                    let idx = if let Some(ix) = self.param_names.get(&pname) { *ix } else {
                        let ix = self.param_count;
                        self.param_count += 1;
                        self.param_names.insert(pname.clone(), ix);
                        ix
                    };
                    Ok(SqExpr::Param(format!("#{idx}")))
                }
            }
            SqTok::Ident(s) => {
                if s.eq_ignore_ascii_case("NULL") { return Ok(SqExpr::Lit(SqVal::Null)); }
                if s.eq_ignore_ascii_case("TRUE") { return Ok(SqExpr::Lit(SqVal::Int(1))); }
                if s.eq_ignore_ascii_case("FALSE") { return Ok(SqExpr::Lit(SqVal::Int(0))); }
                if self.eat_punct("(") {
                    let name = s;
                    let mut star = false;
                    let mut distinct = false;
                    let mut args = Vec::new();
                    if self.eat_punct("*") {
                        star = true;
                        self.expect_punct(")")?;
                    } else if self.eat_punct(")") {
                    } else {
                        if self.eat_kw("DISTINCT") { distinct = true; }
                        loop {
                            args.push(self.parse_expr()?);
                            if !self.eat_punct(",") { break; }
                        }
                        self.expect_punct(")")?;
                    }
                    return Ok(SqExpr::Func(name, args, distinct, star));
                }
                if self.eat_punct(".") {
                    let col = self.parse_ident()?;
                    return Ok(SqExpr::Column(Some(s), col));
                }
                Ok(SqExpr::Column(None, s))
            }
            t => Err(format!("unexpected token in expression: {t:?}")),
        }
    }
}

fn sq_parse_create_schema(sql: &str) -> Result<Vec<SqCol>, String> {
    let mut p = SqParser::new(sql)?;
    match p.parse_stmt()? {
        SqStmt::CreateTable { cols, .. } => Ok(cols),
        _ => Err("schema entry is not a CREATE TABLE statement".into()),
    }
}

#[derive(Clone, Debug)]
struct SqParams { vals: Vec<SqVal> }

#[derive(Clone, Debug)]
struct SqCell { table: String, name: String, val: SqVal }

#[derive(Clone, Debug)]
struct SqCtx { cols: Vec<SqCell>, rowids: Vec<(String, Option<i64>)> }

#[derive(Clone, Debug)]
struct SqUnit { ctx: Option<SqCtx>, group: Option<Vec<SqCtx>> }

fn sq_table_rows(tbl: &SqTable, alias: &str) -> Vec<SqCtx> {
    tbl.rows.iter().map(|(rid, vals)| {
        let cols = tbl.cols.iter().enumerate().map(|(i, c)| SqCell {
            table: alias.to_string(),
            name: c.name.clone(),
            val: vals.get(i).cloned().unwrap_or(SqVal::Null),
        }).collect();
        SqCtx { cols, rowids: vec![(alias.to_string(), Some(*rid))] }
    }).collect()
}

fn sq_ctx_for_row(tbl: &SqTable, alias: &str, rid: i64, vals: &[SqVal]) -> SqCtx {
    let cols = tbl.cols.iter().enumerate().map(|(i, c)| SqCell {
        table: alias.to_string(),
        name: c.name.clone(),
        val: vals.get(i).cloned().unwrap_or(SqVal::Null),
    }).collect();
    SqCtx { cols, rowids: vec![(alias.to_string(), Some(rid))] }
}

fn sq_is_rowid_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("rowid") || name.eq_ignore_ascii_case("_rowid_") || name.eq_ignore_ascii_case("oid")
}

fn sq_lookup(ctx: &SqCtx, qual: Option<&str>, col: &str) -> Result<SqVal, String> {
    let mut found: Option<&SqVal> = None;
    let mut count = 0usize;
    for cell in &ctx.cols {
        let qok = match qual { Some(q) => cell.table.eq_ignore_ascii_case(q), None => true };
        if qok && cell.name.eq_ignore_ascii_case(col) {
            count += 1;
            found = Some(&cell.val);
        }
    }
    if count == 1 { return Ok(found.unwrap().clone()); }
    if count > 1 { return Err(format!("ambiguous column name: {col}")); }
    if sq_is_rowid_name(col) {
        let mut rfound: Option<Option<i64>> = None;
        let mut rcount = 0usize;
        for (t, rid) in &ctx.rowids {
            let qok = match qual { Some(q) => t.eq_ignore_ascii_case(q), None => true };
            if qok { rcount += 1; rfound = Some(*rid); }
        }
        if rcount == 1 {
            return Ok(match rfound.unwrap() { Some(r) => SqVal::Int(r), None => SqVal::Null });
        }
        if rcount > 1 { return Err(format!("ambiguous column name: {col}")); }
    }
    match qual {
        Some(q) => Err(format!("no such column: {q}.{col}")),
        None => Err(format!("no such column: {col}")),
    }
}

fn sq_truth_opt(v: &SqVal) -> Option<bool> {
    if v.is_null() { None } else { Some(sql_truthy(v)) }
}

fn sq_is_agg_call(name: &str, args: &[SqExpr], star: bool) -> bool {
    let n = name.to_ascii_uppercase();
    match n.as_str() {
        "COUNT" | "SUM" | "AVG" | "TOTAL" | "GROUP_CONCAT" => true,
        "MIN" | "MAX" => args.len() == 1 && !star,
        _ => false,
    }
}

fn sq_expr_has_agg(e: &SqExpr) -> bool {
    match e {
        SqExpr::Func(name, args, _, star) => sq_is_agg_call(name, args, *star) || args.iter().any(sq_expr_has_agg),
        SqExpr::Unary(_, x) => sq_expr_has_agg(x),
        SqExpr::Binary(_, a, b) => sq_expr_has_agg(a) || sq_expr_has_agg(b),
        SqExpr::IsNull(x, _) => sq_expr_has_agg(x),
        SqExpr::InList(x, list, _) => sq_expr_has_agg(x) || list.iter().any(sq_expr_has_agg),
        SqExpr::Between(x, a, b, _) => sq_expr_has_agg(x) || sq_expr_has_agg(a) || sq_expr_has_agg(b),
        SqExpr::Like(a, b, _) => sq_expr_has_agg(a) || sq_expr_has_agg(b),
        _ => false,
    }
}

fn sq_eval(e: &SqExpr, ctx: Option<&SqCtx>, group: Option<&[SqCtx]>, params: &mut SqParams) -> Result<SqVal, String> {
    match e {
        SqExpr::Lit(v) => Ok(v.clone()),
        SqExpr::Param(tag) => {
            let idx: usize = tag.trim_start_matches('#').parse().map_err(|_| "invalid parameter binding".to_string())?;
            Ok(params.vals.get(idx).cloned().unwrap_or(SqVal::Null))
        }
        SqExpr::Column(qual, col) => {
            match ctx {
                Some(c) => sq_lookup(c, qual.as_deref(), col),
                None => Ok(SqVal::Null),
            }
        }
        SqExpr::Unary(op, x) => {
            let v = sq_eval(x, ctx, group, params)?;
            match op.as_str() {
                "-" => match v {
                    SqVal::Null => Ok(SqVal::Null),
                    SqVal::Int(i) => match i.checked_neg() { Some(n) => Ok(SqVal::Int(n)), None => Ok(SqVal::Real(-(i as f64))) },
                    SqVal::Real(n) => Ok(SqVal::Real(-n)),
                    SqVal::Text(s) => {
                        let t = s.trim();
                        if let Ok(i) = t.parse::<i64>() { Ok(SqVal::Int(-i)) }
                        else { Ok(SqVal::Real(-t.parse::<f64>().unwrap_or(0.0))) }
                    }
                    SqVal::Blob(_) => Ok(SqVal::Int(0)),
                },
                "+" => match v {
                    SqVal::Null => Ok(SqVal::Null),
                    SqVal::Int(_) | SqVal::Real(_) => Ok(v),
                    SqVal::Text(s) => {
                        let t = s.trim();
                        if let Ok(i) = t.parse::<i64>() { Ok(SqVal::Int(i)) }
                        else { Ok(SqVal::Real(t.parse::<f64>().unwrap_or(0.0))) }
                    }
                    SqVal::Blob(_) => Ok(SqVal::Int(0)),
                },
                "~" => match v {
                    SqVal::Null => Ok(SqVal::Null),
                    _ => Ok(SqVal::Int(!v.as_int_lossy())),
                },
                "NOT" => match sq_truth_opt(&v) {
                    None => Ok(SqVal::Null),
                    Some(b) => Ok(SqVal::Int(if b { 0 } else { 1 })),
                },
                _ => Err(format!("unsupported unary operator {op}")),
            }
        }
        SqExpr::Binary(op, l, r) => {
            match op.as_str() {
                "AND" | "OR" => {
                    let lv = sq_eval(l, ctx, group, params)?;
                    let rv = sq_eval(r, ctx, group, params)?;
                    let lt = sq_truth_opt(&lv);
                    let rt = sq_truth_opt(&rv);
                    if op == "AND" {
                        if lt == Some(false) || rt == Some(false) { Ok(SqVal::Int(0)) }
                        else if lt == Some(true) && rt == Some(true) { Ok(SqVal::Int(1)) }
                        else { Ok(SqVal::Null) }
                    } else {
                        if lt == Some(true) || rt == Some(true) { Ok(SqVal::Int(1)) }
                        else if lt == Some(false) && rt == Some(false) { Ok(SqVal::Int(0)) }
                        else { Ok(SqVal::Null) }
                    }
                }
                "||" => {
                    let lv = sq_eval(l, ctx, group, params)?;
                    let rv = sq_eval(r, ctx, group, params)?;
                    if lv.is_null() || rv.is_null() { Ok(SqVal::Null) }
                    else { Ok(SqVal::Text(format!("{}{}", lv.as_text_lossy(), rv.as_text_lossy()))) }
                }
                "+" | "-" | "*" | "/" | "%" => {
                    let lv = sq_eval(l, ctx, group, params)?;
                    let rv = sq_eval(r, ctx, group, params)?;
                    Ok(sql_num_bin(&lv, &rv, op))
                }
                "=" | "<>" | "<" | "<=" | ">" | ">=" => {
                    let lv = sq_eval(l, ctx, group, params)?;
                    let rv = sq_eval(r, ctx, group, params)?;
                    if lv.is_null() || rv.is_null() { return Ok(SqVal::Null); }
                    let c = sql_cmp(&lv, &rv);
                    let b = match op.as_str() {
                        "=" => c == std::cmp::Ordering::Equal,
                        "<>" => c != std::cmp::Ordering::Equal,
                        "<" => c == std::cmp::Ordering::Less,
                        "<=" => c != std::cmp::Ordering::Greater,
                        ">" => c == std::cmp::Ordering::Greater,
                        ">=" => c != std::cmp::Ordering::Less,
                        _ => false,
                    };
                    Ok(SqVal::Int(if b { 1 } else { 0 }))
                }
                "IS" | "IS NOT" => {
                    let lv = sq_eval(l, ctx, group, params)?;
                    let rv = sq_eval(r, ctx, group, params)?;
                    let eq = if lv.is_null() && rv.is_null() { true }
                        else if lv.is_null() || rv.is_null() { false }
                        else { sql_cmp(&lv, &rv) == std::cmp::Ordering::Equal };
                    let b = if op == "IS" { eq } else { !eq };
                    Ok(SqVal::Int(if b { 1 } else { 0 }))
                }
                _ => Err(format!("unsupported binary operator {op}")),
            }
        }
        SqExpr::IsNull(x, not) => {
            let v = sq_eval(x, ctx, group, params)?;
            let b = if *not { !v.is_null() } else { v.is_null() };
            Ok(SqVal::Int(if b { 1 } else { 0 }))
        }
        SqExpr::InList(x, list, not) => {
            let lv = sq_eval(x, ctx, group, params)?;
            if lv.is_null() { return Ok(SqVal::Null); }
            let mut saw_null = false;
            let mut matched = false;
            for it in list {
                let rv = sq_eval(it, ctx, group, params)?;
                if rv.is_null() { saw_null = true; continue; }
                if sql_cmp(&lv, &rv) == std::cmp::Ordering::Equal { matched = true; break; }
            }
            let result = if matched { Some(true) } else if saw_null { None } else { Some(false) };
            match result {
                None => Ok(SqVal::Null),
                Some(b) => Ok(SqVal::Int(if if *not { !b } else { b } { 1 } else { 0 })),
            }
        }
        SqExpr::Between(x, lo, hi, not) => {
            let xv = sq_eval(x, ctx, group, params)?;
            let lv = sq_eval(lo, ctx, group, params)?;
            let hv = sq_eval(hi, ctx, group, params)?;
            if xv.is_null() || lv.is_null() || hv.is_null() { return Ok(SqVal::Null); }
            let mut b = sql_cmp(&xv, &lv) != std::cmp::Ordering::Less && sql_cmp(&xv, &hv) != std::cmp::Ordering::Greater;
            if *not { b = !b; }
            Ok(SqVal::Int(if b { 1 } else { 0 }))
        }
        SqExpr::Like(a, b, not) => {
            let av = sq_eval(a, ctx, group, params)?;
            let bv = sq_eval(b, ctx, group, params)?;
            if av.is_null() || bv.is_null() { return Ok(SqVal::Null); }
            let mut b = sql_like_impl(&av.as_text_lossy(), &bv.as_text_lossy());
            if *not { b = !b; }
            Ok(SqVal::Int(if b { 1 } else { 0 }))
        }
        SqExpr::Func(name, args, distinct, star) => {
            let uname = name.to_ascii_uppercase();
            if sq_is_agg_call(name, args, *star) {
                let rows = match group { Some(g) => g, None => return Err(format!("misuse of aggregate function {}()", name.to_ascii_lowercase())) };
                return sq_eval_agg(&uname, args, *distinct, *star, rows, params);
            }
            let mut av = Vec::with_capacity(args.len());
            for a in args { av.push(sq_eval(a, ctx, group, params)?); }
            sq_scalar_func(&uname, &av)
        }
    }
}

fn sq_eval_agg(name: &str, args: &[SqExpr], distinct: bool, star: bool, rows: &[SqCtx], params: &mut SqParams) -> Result<SqVal, String> {
    if name == "COUNT" && star {
        return Ok(SqVal::Int(rows.len() as i64));
    }
    if args.is_empty() { return Err(format!("wrong number of arguments to function {name}()")); }
    let mut vals: Vec<SqVal> = Vec::new();
    for row in rows {
        let v = sq_eval(&args[0], Some(row), None, params)?;
        vals.push(v);
    }
    if distinct {
        let mut seen = std::collections::BTreeSet::new();
        vals.retain(|v| seen.insert(v.clone()));
    }
    match name {
        "COUNT" => Ok(SqVal::Int(vals.iter().filter(|v| !v.is_null()).count() as i64)),
        "SUM" | "AVG" | "TOTAL" => {
            let nonnull: Vec<&SqVal> = vals.iter().filter(|v| !v.is_null()).collect();
            if nonnull.is_empty() {
                return Ok(if name == "TOTAL" { SqVal::Real(0.0) } else { SqVal::Null });
            }
            let all_int = nonnull.iter().all(|v| matches!(v, SqVal::Int(_)));
            if all_int && name != "AVG" {
                let mut sum: i128 = 0;
                for v in &nonnull { if let SqVal::Int(i) = v { sum += *i as i128; } }
                if name == "TOTAL" { return Ok(SqVal::Real(sum as f64)); }
                if sum >= i64::MIN as i128 && sum <= i64::MAX as i128 { return Ok(SqVal::Int(sum as i64)); }
                return Ok(SqVal::Real(sum as f64));
            }
            let mut sum = 0.0f64;
            for v in &nonnull { sum += v.as_num_f64().unwrap_or(0.0); }
            if name == "AVG" { Ok(SqVal::Real(sum / nonnull.len() as f64)) } else if name == "TOTAL" { Ok(SqVal::Real(sum)) } else { Ok(SqVal::Real(sum)) }
        }
        "MIN" | "MAX" => {
            let mut best: Option<SqVal> = None;
            for v in vals.into_iter().filter(|v| !v.is_null()) {
                let replace = match &best {
                    None => true,
                    Some(b) => if name == "MIN" { sql_cmp(&v, b) == std::cmp::Ordering::Less } else { sql_cmp(&v, b) == std::cmp::Ordering::Greater },
                };
                if replace { best = Some(v); }
            }
            Ok(best.unwrap_or(SqVal::Null))
        }
        "GROUP_CONCAT" => {
            let sep = if args.len() >= 2 {
                if let Some(first) = rows.first() {
                    sq_eval(&args[1], Some(first), None, params)?.as_text_lossy()
                } else { ",".to_string() }
            } else { ",".to_string() };
            let parts: Vec<String> = vals.iter().filter(|v| !v.is_null()).map(|v| v.as_text_lossy()).collect();
            if parts.is_empty() { Ok(SqVal::Null) } else { Ok(SqVal::Text(parts.join(&sep))) }
        }
        _ => Err(format!("unknown aggregate function {name}")),
    }
}

fn sq_need_args(name: &str, av: &[SqVal], min: usize, max: usize) -> Result<(), String> {
    if av.len() < min || av.len() > max {
        return Err(format!("wrong number of arguments to function {}()", name.to_ascii_lowercase()));
    }
    Ok(())
}

fn sq_scalar_func(name: &str, av: &[SqVal]) -> Result<SqVal, String> {
    let uname = name.to_ascii_uppercase();
    match uname.as_str() {
        "LOWER" | "UPPER" => {
            sq_need_args(&uname, av, 1, 1)?;
            if av[0].is_null() { return Ok(SqVal::Null); }
            let s = av[0].as_text_lossy();
            Ok(SqVal::Text(if uname == "LOWER" { s.to_lowercase() } else { s.to_uppercase() }))
        }
        "LENGTH" => {
            sq_need_args(&uname, av, 1, 1)?;
            match &av[0] {
                SqVal::Null => Ok(SqVal::Null),
                SqVal::Blob(b) => Ok(SqVal::Int(b.len() as i64)),
                SqVal::Text(s) => Ok(SqVal::Int(s.chars().count() as i64)),
                v => Ok(SqVal::Int(v.as_text_lossy().chars().count() as i64)),
            }
        }
        "ABS" => {
            sq_need_args(&uname, av, 1, 1)?;
            match &av[0] {
                SqVal::Null => Ok(SqVal::Null),
                SqVal::Int(i) => match i.checked_abs() { Some(n) => Ok(SqVal::Int(n)), None => Ok(SqVal::Real((*i as f64).abs())) },
                SqVal::Real(n) => Ok(SqVal::Real(n.abs())),
                v => Ok(SqVal::Real(v.as_num_f64().unwrap_or(0.0).abs())),
            }
        }
        "ROUND" => {
            sq_need_args(&uname, av, 1, 2)?;
            if av[0].is_null() { return Ok(SqVal::Null); }
            let x = av[0].as_num_f64().unwrap_or(0.0);
            let digits = if av.len() == 2 { av[1].as_int_lossy() } else { 0 };
            let factor = 10f64.powi(digits.clamp(-308, 308) as i32);
            let r = if digits >= 0 { (x * factor).round() / factor } else { x.round() };
            Ok(SqVal::Real(r))
        }
        "COALESCE" => {
            if av.is_empty() { return Err("wrong number of arguments to function coalesce()".into()); }
            for v in av { if !v.is_null() { return Ok(v.clone()); } }
            Ok(SqVal::Null)
        }
        "IFNULL" => {
            sq_need_args(&uname, av, 2, 2)?;
            if !av[0].is_null() { Ok(av[0].clone()) } else { Ok(av[1].clone()) }
        }
        "NULLIF" => {
            sq_need_args(&uname, av, 2, 2)?;
            if av[0].is_null() { return Ok(SqVal::Null); }
            if !av[1].is_null() && sql_cmp(&av[0], &av[1]) == std::cmp::Ordering::Equal { Ok(SqVal::Null) } else { Ok(av[0].clone()) }
        }
        "SUBSTR" | "SUBSTRING" => {
            sq_need_args(&uname, av, 2, 3)?;
            if av[0].is_null() || av[1].is_null() { return Ok(SqVal::Null); }
            let chars: Vec<char> = av[0].as_text_lossy().chars().collect();
            let n = chars.len() as i64;
            let mut start = av[1].as_int_lossy();
            if start < 0 { start = n + start + 1; }
            if start == 0 { start = 1; }
            let mut begin = (start - 1).max(0) as usize;
            let mut end = chars.len();
            if av.len() == 3 {
                if av[2].is_null() { return Ok(SqVal::Null); }
                let len = av[2].as_int_lossy();
                if len < 0 { begin = begin.saturating_sub((-len) as usize); }
                else { end = (begin + len as usize).min(chars.len()); }
            }
            if begin >= chars.len() { return Ok(SqVal::Text(String::new())); }
            Ok(SqVal::Text(chars[begin..end].iter().collect()))
        }
        "TRIM" | "LTRIM" | "RTRIM" => {
            sq_need_args(&uname, av, 1, 2)?;
            if av[0].is_null() { return Ok(SqVal::Null); }
            let s = av[0].as_text_lossy();
            let cut: Vec<char> = if av.len() == 2 { if av[1].is_null() { return Ok(SqVal::Null); } av[1].as_text_lossy().chars().collect() } else { vec![' '] };
            let mut out = s.as_str();
            if uname != "RTRIM" { out = out.trim_start_matches(|c| cut.contains(&c)); }
            if uname != "LTRIM" { out = out.trim_end_matches(|c| cut.contains(&c)); }
            Ok(SqVal::Text(out.to_string()))
        }
        "TYPEOF" => {
            sq_need_args(&uname, av, 1, 1)?;
            Ok(SqVal::Text(match &av[0] {
                SqVal::Null => "null".into(), SqVal::Int(_) => "integer".into(), SqVal::Real(_) => "real".into(),
                SqVal::Text(_) => "text".into(), SqVal::Blob(_) => "blob".into(),
            }))
        }
        "HEX" => {
            sq_need_args(&uname, av, 1, 1)?;
            let bytes: Vec<u8> = match &av[0] {
                SqVal::Blob(b) => b.clone(),
                SqVal::Null => return Ok(SqVal::Text(String::new())),
                v => v.as_text_lossy().into_bytes(),
            };
            let mut s = String::with_capacity(bytes.len() * 2);
            for b in bytes { use std::fmt::Write; let _ = write!(s, "{b:02X}"); }
            Ok(SqVal::Text(s))
        }
        "INSTR" => {
            sq_need_args(&uname, av, 2, 2)?;
            if av[0].is_null() || av[1].is_null() { return Ok(SqVal::Null); }
            let s = av[0].as_text_lossy(); let p = av[1].as_text_lossy();
            Ok(SqVal::Int(match s.find(&p) { Some(ix) => s[..ix].chars().count() as i64 + 1, None => 0 }))
        }
        "REPLACE" => {
            sq_need_args(&uname, av, 3, 3)?;
            if av[0].is_null() || av[1].is_null() || av[2].is_null() { return Ok(SqVal::Null); }
            Ok(SqVal::Text(av[0].as_text_lossy().replace(&av[1].as_text_lossy(), &av[2].as_text_lossy())))
        }
        "MIN" | "MAX" => {
            sq_need_args(&uname, av, 2, 1000)?;
            if av.iter().any(|v| v.is_null()) { return Ok(SqVal::Null); }
            let mut best = av[0].clone();
            for v in &av[1..] {
                let replace = if uname == "MIN" { sql_cmp(v, &best) == std::cmp::Ordering::Less } else { sql_cmp(v, &best) == std::cmp::Ordering::Greater };
                if replace { best = v.clone(); }
            }
            Ok(best)
        }
        "LIKE" => {
            sq_need_args(&uname, av, 2, 2)?;
            if av[0].is_null() || av[1].is_null() { return Ok(SqVal::Null); }
            Ok(SqVal::Int(if sql_like_impl(&av[0].as_text_lossy(), &av[1].as_text_lossy()) { 1 } else { 0 }))
        }
        "UNICODE" => {
            sq_need_args(&uname, av, 1, 1)?;
            if av[0].is_null() { return Ok(SqVal::Null); }
            Ok(SqVal::Int(av[0].as_text_lossy().chars().next().map(|c| c as i64).unwrap_or(0)))
        }
        "CHAR" => {
            let mut s = String::new();
            for v in av { if !v.is_null() { if let Some(c) = char::from_u32(v.as_int_lossy() as u32) { s.push(c); } } }
            Ok(SqVal::Text(s))
        }
        "RANDOM" => {
            let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0x9e3779b97f4a7c15);
            let mut x = nanos ^ (nanos << 13) ^ 0x2545F4914F6CDD1D;
            x ^= x >> 7; x = x.wrapping_mul(0x9E3779B97F4A7C15); x ^= x >> 17;
            Ok(SqVal::Int(x as i64))
        }
        _ => Err(format!("no such function: {}", name.to_ascii_lowercase())),
    }
}

fn sq_expr_name(e: &SqExpr) -> String {
    match e {
        SqExpr::Column(_, c) => c.clone(),
        SqExpr::Func(name, args, _, star) => {
            if *star { format!("{name}(*)") }
            else { format!("{name}({})", args.iter().map(sq_expr_name).collect::<Vec<_>>().join(", ")) }
        }
        SqExpr::Lit(v) => match v { SqVal::Null => "NULL".into(), SqVal::Int(i) => i.to_string(), SqVal::Real(n) => format_sql_real(*n), SqVal::Text(s) => format!("'{s}'"), SqVal::Blob(_) => "BLOB".into() },
        _ => "expr".into(),
    }
}

fn sq_apply_affinity(col: &SqCol, v: SqVal) -> SqVal {
    if matches!(v, SqVal::Null | SqVal::Blob(_)) { return v; }
    let d = col.decl.to_ascii_uppercase();
    let has = |s: &str| d.contains(s);
    if has("INT") {
        match v {
            SqVal::Real(n) => { if n.fract() == 0.0 && n >= i64::MIN as f64 && n <= i64::MAX as f64 { SqVal::Int(n as i64) } else { SqVal::Real(n) } }
            SqVal::Text(s) => {
                let t = s.trim();
                if let Ok(i) = t.parse::<i64>() { SqVal::Int(i) }
                else if let Ok(n) = t.parse::<f64>() { if n.fract() == 0.0 && n >= i64::MIN as f64 && n <= i64::MAX as f64 { SqVal::Int(n as i64) } else { SqVal::Real(n) } }
                else { SqVal::Text(s) }
            }
            other => other,
        }
    } else if has("REAL") || has("FLOA") || has("DOUB") {
        match v {
            SqVal::Int(i) => SqVal::Real(i as f64),
            SqVal::Text(s) => { if let Ok(n) = s.trim().parse::<f64>() { SqVal::Real(n) } else { SqVal::Text(s) } }
            other => other,
        }
    } else if has("TEXT") || has("CHAR") || has("CLOB") {
        match v {
            SqVal::Int(i) => SqVal::Text(i.to_string()),
            SqVal::Real(n) => SqVal::Text(format_sql_real(n)),
            other => other,
        }
    } else if has("BLOB") || d.trim().is_empty() {
        v
    } else {
        // NUMERIC affinity
        match v {
            SqVal::Text(s) => {
                let t = s.trim();
                if let Ok(i) = t.parse::<i64>() { SqVal::Int(i) }
                else if let Ok(n) = t.parse::<f64>() { if n.fract() == 0.0 && n >= i64::MIN as f64 && n <= i64::MAX as f64 { SqVal::Int(n as i64) } else { SqVal::Real(n) } }
                else { SqVal::Text(s) }
            }
            SqVal::Real(n) => { if n.fract() == 0.0 && n >= i64::MIN as f64 && n <= i64::MAX as f64 { SqVal::Int(n as i64) } else { SqVal::Real(n) } }
            other => other,
        }
    }
}

fn sq_master_table_is_virtual(name: &str) -> bool {
    name.eq_ignore_ascii_case("sqlite_master") || name.eq_ignore_ascii_case("sqlite_schema")
}

fn sq_master_rows(db: &SqDb, alias: &str) -> Vec<SqCtx> {
    let mut out = Vec::new();
    let mut rid = 0i64;
    for tbl in &db.tables {
        rid += 1;
        let vals = vec![
            SqVal::Text("table".into()),
            SqVal::Text(tbl.name.clone()),
            SqVal::Text(tbl.name.clone()),
            SqVal::Int(0),
            SqVal::Text(tbl.sql.clone()),
        ];
        let names = ["type", "name", "tbl_name", "rootpage", "sql"];
        out.push(SqCtx {
            cols: names.iter().zip(vals.iter()).map(|(n, v)| SqCell { table: alias.to_string(), name: n.to_string(), val: v.clone() }).collect(),
            rowids: vec![(alias.to_string(), Some(rid))],
        });
        for (n, _) in sq_table_index_columns(tbl).iter().enumerate() {
            rid += 1;
            let iname = format!("sqlite_autoindex_{}_{}", tbl.name, n + 1);
            let vals = vec![
                SqVal::Text("index".into()),
                SqVal::Text(iname),
                SqVal::Text(tbl.name.clone()),
                SqVal::Int(0),
                SqVal::Null,
            ];
            out.push(SqCtx {
                cols: names.iter().zip(vals.iter()).map(|(n, v)| SqCell { table: alias.to_string(), name: n.to_string(), val: v.clone() }).collect(),
                rowids: vec![(alias.to_string(), Some(rid))],
            });
        }
    }
    if db.tables.iter().any(sq_table_needs_sequence) {
        rid += 1;
        let vals = vec![
            SqVal::Text("table".into()),
            SqVal::Text("sqlite_sequence".into()),
            SqVal::Text("sqlite_sequence".into()),
            SqVal::Int(0),
            SqVal::Text("CREATE TABLE sqlite_sequence(name,seq)".into()),
        ];
        let names = ["type", "name", "tbl_name", "rootpage", "sql"];
        out.push(SqCtx {
            cols: names.iter().zip(vals.iter()).map(|(n, v)| SqCell { table: alias.to_string(), name: n.to_string(), val: v.clone() }).collect(),
            rowids: vec![(alias.to_string(), Some(rid))],
        });
    }
    out
}

fn sq_sequence_rows(db: &SqDb, alias: &str) -> Vec<SqCtx> {
    let mut out = Vec::new();
    let mut rid = 0i64;
    for tbl in &db.tables {
        if sq_table_needs_sequence(tbl) && tbl.auto_next > 1 {
            rid += 1;
            let seq = tbl.auto_next.saturating_sub(1).max(tbl.rows.keys().next_back().copied().unwrap_or(0));
            let vals = vec![SqVal::Text(tbl.name.clone()), SqVal::Int(seq)];
            let names = ["name", "seq"];
            out.push(SqCtx {
                cols: names.iter().zip(vals.iter()).map(|(n, v)| SqCell { table: alias.to_string(), name: n.to_string(), val: v.clone() }).collect(),
                rowids: vec![(alias.to_string(), Some(rid))],
            });
        }
    }
    out
}

fn sq_build_from(db: &SqDb, from: &[SqFromTable], params: &mut SqParams) -> Result<Vec<SqCtx>, String> {
    let mut ctxs: Vec<SqCtx> = vec![SqCtx { cols: Vec::new(), rowids: Vec::new() }];
    for (fi, ft) in from.iter().enumerate() {
        let alias = ft.alias.clone().unwrap_or_else(|| ft.name.clone());
        let (right, null_cols): (Vec<SqCtx>, Vec<String>) = if sq_master_table_is_virtual(&ft.name) {
            (sq_master_rows(db, &alias), vec!["type".into(), "name".into(), "tbl_name".into(), "rootpage".into(), "sql".into()])
        } else if ft.name.eq_ignore_ascii_case("sqlite_sequence") {
            (sq_sequence_rows(db, &alias), vec!["name".into(), "seq".into()])
        } else {
            let ti = db.table_index(&ft.name).ok_or_else(|| format!("no such table: {}", ft.name))?;
            let tbl = &db.tables[ti];
            let al = ft.alias.clone().unwrap_or_else(|| tbl.name.clone());
            (sq_table_rows(tbl, &al), tbl.cols.iter().map(|c| c.name.clone()).collect())
        };
        let alias = ft.alias.clone().unwrap_or_else(|| ft.name.clone());
        if fi == 0 {
            ctxs = right;
            continue;
        }
        let mut next: Vec<SqCtx> = Vec::new();
        for left in &ctxs {
            let mut matched = false;
            for r in &right {
                let mut combined = left.clone();
                combined.cols.extend(r.cols.iter().cloned());
                combined.rowids.extend(r.rowids.iter().cloned());
                let ok = match &ft.on {
                    Some(e) => sql_truthy(&sq_eval(e, Some(&combined), None, params)?),
                    None => true,
                };
                if ok { matched = true; next.push(combined); }
            }
            if ft.join == SqJoinKind::Left && !matched {
                let mut combined = left.clone();
                for cname in &null_cols {
                    combined.cols.push(SqCell { table: alias.clone(), name: cname.clone(), val: SqVal::Null });
                }
                combined.rowids.push((alias.clone(), None));
                next.push(combined);
            }
        }
        ctxs = next;
    }
    Ok(ctxs)
}

struct SqProjRow {
    map: std::collections::BTreeMap<String, Value>,
    vals: Vec<SqVal>,
    names: Vec<String>,
    ctx: Option<SqCtx>,
    group: Option<Vec<SqCtx>>,
}

fn sq_exec_select(db: &SqDb, stmt: &SqStmt, params: &mut SqParams) -> Result<Vec<Value>, String> {
    let (distinct, items, from, where_expr, group_by, having, order_by, limit, offset) = match stmt {
        SqStmt::Select { distinct, items, from, where_expr, group_by, having, order_by, limit, offset } =>
            (*distinct, items, from, where_expr, group_by, having, order_by, limit, offset),
        _ => unreachable!(),
    };
    let mut rows = if from.is_empty() {
        vec![SqCtx { cols: Vec::new(), rowids: Vec::new() }]
    } else {
        sq_build_from(db, from, params)?
    };
    if let Some(w) = where_expr {
        let mut filtered = Vec::new();
        for r in rows {
            let v = sq_eval(w, Some(&r), None, params)?;
            if sql_truthy(&v) { filtered.push(r); }
        }
        rows = filtered;
    }
    let mut has_agg = !group_by.is_empty();
    if !has_agg {
        for it in items {
            if let SqSelectItem::Expr(e, _) = it { if sq_expr_has_agg(e) { has_agg = true; break; } }
        }
    }
    if !has_agg {
        if let Some(h) = having { if sq_expr_has_agg(h) { has_agg = true; } }
    }
    if !has_agg {
        for o in order_by { if sq_expr_has_agg(&o.expr) { has_agg = true; break; } }
    }
    let mut units: Vec<SqUnit> = Vec::new();
    if !group_by.is_empty() {
        let mut groups: std::collections::BTreeMap<Vec<SqVal>, Vec<SqCtx>> = std::collections::BTreeMap::new();
        for r in rows {
            let mut key = Vec::with_capacity(group_by.len());
            for g in group_by { key.push(sq_eval(g, Some(&r), None, params)?); }
            groups.entry(key).or_default().push(r);
        }
        for (_, g) in groups {
            let first = g.first().cloned();
            units.push(SqUnit { ctx: first, group: Some(g) });
        }
    } else if has_agg {
        let first = rows.first().cloned();
        units.push(SqUnit { ctx: first, group: Some(rows) });
    } else {
        for r in rows { units.push(SqUnit { ctx: Some(r), group: None }); }
    }
    let mut proj: Vec<SqProjRow> = Vec::new();
    for u in units {
        if let Some(h) = having {
            let hv = sq_eval(h, u.ctx.as_ref(), u.group.as_deref(), params)?;
            if !sql_truthy(&hv) { continue; }
        }
        let mut map = std::collections::BTreeMap::new();
        let mut vals = Vec::new();
        let mut names = Vec::new();
        for it in items {
            match it {
                SqSelectItem::Star => {
                    if let Some(cx) = &u.ctx {
                        for cell in &cx.cols {
                            map.insert(cell.name.clone(), cell.val.to_value());
                            vals.push(cell.val.clone());
                            names.push(cell.name.clone());
                        }
                    }
                }
                SqSelectItem::TableStar(q) => {
                    if let Some(cx) = &u.ctx {
                        for cell in &cx.cols {
                            if cell.table.eq_ignore_ascii_case(q) {
                                map.insert(cell.name.clone(), cell.val.to_value());
                                vals.push(cell.val.clone());
                                names.push(cell.name.clone());
                            }
                        }
                    }
                }
                SqSelectItem::Expr(e, alias) => {
                    let v = sq_eval(e, u.ctx.as_ref(), u.group.as_deref(), params)?;
                    let name = alias.clone().unwrap_or_else(|| sq_expr_name(e));
                    map.insert(name.clone(), v.to_value());
                    vals.push(v);
                    names.push(name);
                }
            }
        }
        proj.push(SqProjRow { map, vals, names, ctx: u.ctx, group: u.group });
    }
    if distinct {
        let mut seen = std::collections::BTreeSet::new();
        proj.retain(|p| seen.insert(p.vals.clone()));
    }
    if !order_by.is_empty() {
        let mut keyed: Vec<(Vec<SqVal>, SqProjRow)> = Vec::with_capacity(proj.len());
        for p in proj {
            let mut keys = Vec::with_capacity(order_by.len());
            for o in order_by {
                let k = match &o.expr {
                    SqExpr::Lit(SqVal::Int(n)) => {
                        if *n < 1 || *n as usize > p.vals.len() {
                            return Err(format!("ORDER BY term out of range - should be between 1 and {}", p.vals.len()));
                        }
                        p.vals[*n as usize - 1].clone()
                    }
                    SqExpr::Column(None, cname) => {
                        if let Some(pos) = p.names.iter().position(|x| x.eq_ignore_ascii_case(cname)) {
                            p.vals[pos].clone()
                        } else {
                            sq_eval(&o.expr, p.ctx.as_ref(), p.group.as_deref(), params)?
                        }
                    }
                    _ => sq_eval(&o.expr, p.ctx.as_ref(), p.group.as_deref(), params)?,
                };
                keys.push(k);
            }
            keyed.push((keys, p));
        }
        keyed.sort_by(|a, b| {
            for (i, o) in order_by.iter().enumerate() {
                let mut c = sql_cmp(&a.0[i], &b.0[i]);
                if o.desc { c = c.reverse(); }
                if c != std::cmp::Ordering::Equal { return c; }
            }
            std::cmp::Ordering::Equal
        });
        proj = keyed.into_iter().map(|(_, p)| p).collect();
    }
    let mut skip: usize = 0;
    let mut take: Option<usize> = None;
    if let Some(off_e) = offset {
        let v = sq_eval(off_e, None, None, params)?;
        let n = v.as_int_lossy();
        if n < 0 {
            return Err(format!("OFFSET must be non-negative"));
        }
        skip = n as usize;
    }
    if let Some(lim_e) = limit {
        let v = sq_eval(lim_e, None, None, params)?;
        let n = v.as_int_lossy();
        if n >= 0 { take = Some(n as usize); }
    }
    let mut out = Vec::new();
    for (i, p) in proj.into_iter().enumerate() {
        if i < skip { continue; }
        if let Some(t) = take { if out.len() >= t { break; } }
        out.push(Value::map(p.map));
    }
    Ok(out)
}

fn sq_parse_with_params(sql: &str, params: Option<&Value>, node: &str) -> Result<(SqStmt, SqParams), AilError> {
    let mut parser = SqParser::new(sql).map_err(|e| err("E_DB", format!("sqlite: {e}"), node))?;
    let stmt = parser.parse_stmt().map_err(|e| err("E_DB", format!("sqlite: {e}"), node))?;
    let mut vals = vec![SqVal::Null; parser.param_count];
    match params {
        None => {}
        Some(v) if v.is_nil() => {}
        Some(v) => {
            if let Some(xs) = list_of(v) {
                if xs.len() > parser.param_count {
                    return Err(err("E_DB", format!("sqlite: {} parameters supplied but statement has {} placeholders", xs.len(), parser.param_count), node));
                }
                for (i, x) in xs.iter().enumerate() {
                    vals[i] = SqVal::from_value(x, node)?;
                }
            } else if let Some(m) = v.as_map_ref() {
                for (k, x) in m.iter() {
                    let key: String = if k.starts_with(':') || k.starts_with('@') || k.starts_with('$') { k.as_str().to_string() } else { format!(":{}", k.as_str()) };
                    match parser.param_names.get(&key) {
                        Some(ix) => { vals[*ix] = SqVal::from_value(x, node)?; }
                        None => return Err(err("E_DB", format!("sqlite: unknown named parameter {key}"), node)),
                    }
                }
            } else {
                return Err(err("E_TYPE", "sqlite: params must be a list, a map, or nil", node));
            }
        }
    }
    Ok((stmt, SqParams { vals }))
}

fn sq_check_unique(tbl: &SqTable, candidate: &[SqVal], skip: Option<i64>, extra: &[(i64, Vec<SqVal>)]) -> Result<(), String> {
    let pk_cols: Vec<usize> = tbl.cols.iter().enumerate()
        .filter(|(i, c)| c.pk && tbl.ipk != Some(*i))
        .map(|(i, _)| i).collect();
    let all_rows = || tbl.rows.iter().map(|(r, v)| (*r, v)).chain(extra.iter().map(|(r, v)| (*r, v)));
    for (i, c) in tbl.cols.iter().enumerate() {
        if tbl.ipk == Some(i) { continue; }
        if (c.unique || (c.pk && pk_cols.len() == 1 && tbl.ipk != Some(i))) && !(c.pk && pk_cols.len() > 1) {
            let cv = match candidate.get(i) { Some(v) => v, None => continue };
            if cv.is_null() { continue; }
            for (rid, vals) in all_rows() {
                if Some(rid) == skip { continue; }
                if let Some(v) = vals.get(i) {
                    if !v.is_null() && sql_cmp(v, cv) == std::cmp::Ordering::Equal {
                        return Err(format!("UNIQUE constraint failed: {}.{}", tbl.name, c.name));
                    }
                }
            }
        }
    }
    let mut sets: Vec<Vec<usize>> = Vec::new();
    if pk_cols.len() > 1 { sets.push(pk_cols.clone()); }
    for set in sq_parse_unique_sets(&tbl.sql, &tbl.cols) {
        if !set.is_empty() && !sets.iter().any(|x| x == &set) { sets.push(set); }
    }
    for set in sets {
        if !set.iter().all(|i| candidate.get(*i).map(|v| !v.is_null()).unwrap_or(false)) { continue; }
        for (rid, vals) in all_rows() {
            if Some(rid) == skip { continue; }
            let mut same = true;
            for i in &set {
                match (vals.get(*i), candidate.get(*i)) {
                    (Some(a), Some(b)) if sql_cmp(a, b) == std::cmp::Ordering::Equal => {}
                    _ => { same = false; break; }
                }
            }
            if same {
                let names: Vec<&str> = set.iter().map(|i| tbl.cols[*i].name.as_str()).collect();
                return Err(format!("UNIQUE constraint failed: {}.{}", tbl.name, names.join(", ")));
            }
        }
    }
    Ok(())
}

enum SqExecResult { Rows(Vec<Value>), Done { changes: i64, last_id: i64 } }

fn sq_exec_stmt(db: &mut SqDb, stmt: SqStmt, params: &mut SqParams) -> Result<SqExecResult, String> {
    match stmt {
        SqStmt::Select { .. } => {
            let rows = sq_exec_select(db, &stmt, params)?;
            Ok(SqExecResult::Rows(rows))
        }
        SqStmt::Begin | SqStmt::Commit | SqStmt::Rollback => {
            Ok(SqExecResult::Done { changes: 0, last_id: db.last_id })
        }
        SqStmt::CreateTable { name, if_not_exists, cols, sql } => {
            if db.table_index(&name).is_some() {
                if if_not_exists { return Ok(SqExecResult::Done { changes: 0, last_id: db.last_id }); }
                return Err(format!("table {name} already exists"));
            }
            let ipk = if cols.iter().filter(|c| c.pk).count() == 1 {
                cols.iter().position(|c| c.pk && c.decl.trim().eq_ignore_ascii_case("INTEGER"))
            } else { None };
            db.tables.push(SqTable { name, cols, rows: std::collections::BTreeMap::new(), sql, ipk, auto_next: 1 });
            Ok(SqExecResult::Done { changes: 0, last_id: db.last_id })
        }
        SqStmt::DropTable { name, if_exists } => {
            match db.table_index(&name) {
                Some(ix) => { db.tables.remove(ix); }
                None => { if !if_exists { return Err(format!("no such table: {name}")); } }
            }
            Ok(SqExecResult::Done { changes: 0, last_id: db.last_id })
        }
        SqStmt::Insert { table, columns, rows } => {
            let ti = db.table_index(&table).ok_or_else(|| format!("no such table: {table}"))?;
            let cols_def = db.tables[ti].cols.clone();
            let ipk = db.tables[ti].ipk;
            let col_map: Option<Vec<usize>> = match &columns {
                None => None,
                Some(names) => {
                    let mut m = Vec::new();
                    for n in names {
                        match cols_def.iter().position(|c| c.name.eq_ignore_ascii_case(n)) {
                            Some(ix) => m.push(ix),
                            None => return Err(format!("table {table} has no column named {n}")),
                        }
                    }
                    Some(m)
                }
            };
            let mut inserted = 0i64;
            let mut last_id = db.last_id;
            let mut pending: Vec<(i64, Vec<SqVal>)> = Vec::new();
            for row_exprs in &rows {
                let mut vals: Vec<SqVal> = cols_def.iter().map(|c| c.default.clone().unwrap_or(SqVal::Null)).collect();
                if let Some(cm) = &col_map {
                    if row_exprs.len() != cm.len() {
                        return Err(format!("{} values for {} columns", row_exprs.len(), cm.len()));
                    }
                    for (j, ix) in cm.iter().enumerate() {
                        let v = sq_eval(&row_exprs[j], None, None, params)?;
                        vals[*ix] = v;
                    }
                } else if !row_exprs.is_empty() {
                    if row_exprs.len() != cols_def.len() {
                        return Err(format!("table {table} has {} columns but {} values were supplied", cols_def.len(), row_exprs.len()));
                    }
                    for i in 0..cols_def.len() {
                        vals[i] = sq_eval(&row_exprs[i], None, None, params)?;
                    }
                }
                for i in 0..cols_def.len() {
                    if Some(i) == ipk { continue; }
                    vals[i] = sq_apply_affinity(&cols_def[i], vals[i].clone());
                }
                let tbl = &db.tables[ti];
                let pending_max = pending.iter().map(|(r, _)| *r).max().unwrap_or(0);
                let max_rid = tbl.rows.keys().next_back().copied().unwrap_or(0).max(pending_max);
                let rid = if let Some(ix) = ipk {
                    match vals[ix].clone() {
                        SqVal::Null => {
                            let mut r = tbl.auto_next.max(max_rid + 1);
                            if r < 1 { r = 1; }
                            r
                        }
                        SqVal::Int(i) => {
                            if tbl.rows.contains_key(&i) {
                                return Err(format!("UNIQUE constraint failed: {}.{}", tbl.name, cols_def[ix].name));
                            }
                            i
                        }
                        _ => return Err("datatype mismatch: INTEGER PRIMARY KEY must be an integer".into()),
                    }
                } else {
                    let mut r = tbl.auto_next.max(max_rid + 1);
                    if r < 1 { r = 1; }
                    r
                };
                if let Some(ix) = ipk { vals[ix] = SqVal::Int(rid); }
                for (i, c) in cols_def.iter().enumerate() {
                    if c.not_null && vals[i].is_null() {
                        return Err(format!("NOT NULL constraint failed: {}.{}", table, c.name));
                    }
                }
                sq_check_unique(tbl, &vals, None, &pending)?;
                if pending.iter().any(|(r, _)| *r == rid) {
                    return Err(format!("UNIQUE constraint failed: {}.{}", table, cols_def[ipk.unwrap_or(0)].name));
                }
                pending.push((rid, vals));
                inserted += 1;
                last_id = rid;
            }
            let tbl = &mut db.tables[ti];
            for (rid, vals) in pending { tbl.rows.insert(rid, vals); }
            tbl.auto_next = tbl.rows.keys().next_back().copied().unwrap_or(0).max(tbl.auto_next).saturating_add(1);
            db.last_id = last_id;
            Ok(SqExecResult::Done { changes: inserted, last_id })
        }
        SqStmt::Update { table, sets, where_expr } => {
            let ti = db.table_index(&table).ok_or_else(|| format!("no such table: {table}"))?;
            let cols_def = db.tables[ti].cols.clone();
            let ipk = db.tables[ti].ipk;
            let rowids: Vec<i64> = db.tables[ti].rows.keys().copied().collect();
            let mut changes = 0i64;
            for rid in rowids {
                let old_vals = match db.tables[ti].rows.get(&rid) { Some(v) => v.clone(), None => continue };
                let ctx = sq_ctx_for_row(&db.tables[ti], &table, rid, &old_vals);
                if let Some(w) = &where_expr {
                    if !sql_truthy(&sq_eval(w, Some(&ctx), None, params)?) { continue; }
                }
                let mut new_vals = old_vals.clone();
                let mut set_indices: Vec<usize> = Vec::new();
                for (colname, expr) in &sets {
                    let ix = match cols_def.iter().position(|c| c.name.eq_ignore_ascii_case(colname)) {
                        Some(i) => i,
                        None => return Err(format!("no such column: {colname}")),
                    };
                    let v = sq_eval(expr, Some(&ctx), None, params)?;
                    new_vals[ix] = sq_apply_affinity(&cols_def[ix], v);
                    set_indices.push(ix);
                }
                for i in &set_indices {
                    if cols_def[*i].not_null && new_vals[*i].is_null() && Some(*i) != ipk {
                        return Err(format!("NOT NULL constraint failed: {}.{}", table, cols_def[*i].name));
                    }
                }
                let mut new_rid = rid;
                if let Some(ix) = ipk {
                    match new_vals[ix].clone() {
                        SqVal::Int(i) => {
                            if i != rid {
                                if db.tables[ti].rows.contains_key(&i) {
                                    return Err(format!("UNIQUE constraint failed: {}.{}", table, cols_def[ix].name));
                                }
                                new_rid = i;
                            }
                            new_vals[ix] = SqVal::Int(i);
                        }
                        SqVal::Null => return Err(format!("NOT NULL constraint failed: {}.{}", table, cols_def[ix].name)),
                        _ => return Err("datatype mismatch: INTEGER PRIMARY KEY must be an integer".into()),
                    }
                }
                sq_check_unique(&db.tables[ti], &new_vals, Some(rid), &[])?;
                if new_rid != rid {
                    db.tables[ti].rows.remove(&rid);
                    db.tables[ti].rows.insert(new_rid, new_vals);
                    if new_rid >= db.tables[ti].auto_next { db.tables[ti].auto_next = new_rid + 1; }
                } else {
                    db.tables[ti].rows.insert(rid, new_vals);
                }
                changes += 1;
            }
            Ok(SqExecResult::Done { changes, last_id: db.last_id })
        }
        SqStmt::Delete { table, where_expr } => {
            let ti = db.table_index(&table).ok_or_else(|| format!("no such table: {table}"))?;
            let rowids: Vec<i64> = db.tables[ti].rows.keys().copied().collect();
            let mut remove: Vec<i64> = Vec::new();
            for rid in rowids {
                let vals = match db.tables[ti].rows.get(&rid) { Some(v) => v.clone(), None => continue };
                let ctx = sq_ctx_for_row(&db.tables[ti], &table, rid, &vals);
                let ok = match &where_expr {
                    Some(w) => sql_truthy(&sq_eval(w, Some(&ctx), None, params)?),
                    None => true,
                };
                if ok { remove.push(rid); }
            }
            for rid in &remove { db.tables[ti].rows.remove(rid); }
            Ok(SqExecResult::Done { changes: remove.len() as i64, last_id: db.last_id })
        }
    }
}

fn sq_load_db(path: &str, node: &str) -> Result<SqDb, AilError> {
    SqDb::load(path).map_err(|e| err("E_DB", format!("sqlite: {e}"), node))
}

fn sq_store_db(db: &SqDb, path: &str, node: &str) -> Result<(), AilError> {
    db.store(path).map_err(|e| err("E_DB", format!("sqlite: {e}"), node))
}

fn b_sqlite_query(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("sqlite_query", args, 2, 3, node)?;
    let path = sarg("sqlite_query", args, 0, node)?;
    let sql = sarg("sqlite_query", args, 1, node)?;
    let db = sq_load_db(path, node)?;
    let (stmt, mut params) = sq_parse_with_params(sql, args.get(2), node)?;
    if !matches!(stmt, SqStmt::Select { .. }) {
        return Err(err("E_DB", "sqlite_query: statement returns no columns (use sqlite_exec for DDL/DML)", node));
    }
    let rows = sq_exec_select(&db, &stmt, &mut params).map_err(|e| err("E_DB", format!("sqlite: {e}"), node))?;
    Ok(Value::list(rows))
}

fn b_sqlite_exec(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("sqlite_exec", args, 2, 3, node)?;
    let path = sarg("sqlite_exec", args, 0, node)?;
    let sql = sarg("sqlite_exec", args, 1, node)?;
    let mut db = sq_load_db(path, node)?;
    let (stmt, mut params) = sq_parse_with_params(sql, args.get(2), node)?;
    if matches!(stmt, SqStmt::Select { .. }) {
        return Err(err("E_DB", "sqlite_exec: statement returns rows (use sqlite_query instead)", node));
    }
    let res = sq_exec_stmt(&mut db, stmt, &mut params).map_err(|e| err("E_DB", format!("sqlite: {e}"), node))?;
    sq_store_db(&db, path, node)?;
    match res {
        SqExecResult::Done { changes, last_id } => Ok(map_of(vec![("changes", Value::Int(changes)), ("last_id", Value::Int(last_id))])),
        SqExecResult::Rows(rows) => Ok(Value::list(rows)),
    }
}

fn b_sqlite_batch(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("sqlite_batch", args, 2, 3, node)?;
    let path = sarg("sqlite_batch", args, 0, node)?;
    let ops = list_of(&args[1]).ok_or_else(|| err("E_TYPE", "sqlite_batch: ops must be a list of SQL strings or {sql, params}", node))?;
    let tx = opt_bool(args, 2, "transaction", true);
    let mut db = sq_load_db(path, node)?;
    let snapshot = db.clone();
    let mut results = Vec::with_capacity(ops.len());
    for (i, op) in ops.iter().enumerate() {
        let (sql, params): (String, Option<Value>) = if let Some(s) = op.as_str_ref() {
            (s.to_string(), None)
        } else if let Some(m) = op.as_map_ref() {
            let sql = match m.get("sql").and_then(|v| v.as_str_ref()) {
                Some(s) => s.to_string(),
                None => {
                    if tx { let _ = sq_store_db(&snapshot, path, node); }
                    return Err(err("E_DB", format!("sqlite_batch: op {i} is missing string field `sql`"), node));
                }
            };
            let params = m.get("params").cloned();
            (sql, params)
        } else {
            if tx { let _ = sq_store_db(&snapshot, path, node); }
            return Err(err("E_TYPE", format!("sqlite_batch: op {i} must be a string or a map {{sql, params}}"), node));
        };
        let res = (|| -> Result<Value, AilError> {
            let (stmt, mut p) = sq_parse_with_params(&sql, params.as_ref(), node)?;
            let is_select = matches!(stmt, SqStmt::Select { .. });
            let is_rollback = matches!(stmt, SqStmt::Rollback);
            let out = sq_exec_stmt(&mut db, stmt, &mut p).map_err(|e| err("E_DB", format!("sqlite: {e}"), node))?;
            if is_select {
                match out { SqExecResult::Rows(rows) => Ok(map_of(vec![("rows", Value::list(rows))])), _ => unreachable!() }
            } else {
                if is_rollback { db = snapshot.clone(); }
                match out {
                    SqExecResult::Done { changes, last_id } => Ok(map_of(vec![("changes", Value::Int(changes)), ("last_id", Value::Int(last_id))])),
                    SqExecResult::Rows(rows) => Ok(map_of(vec![("rows", Value::list(rows))])),
                }
            }
        })();
        match res {
            Ok(v) => results.push(v),
            Err(e) => {
                if tx { let _ = sq_store_db(&snapshot, path, node); }
                return Err(err("E_DB", format!("sqlite_batch: op {i}: {}", e.msg), node));
            }
        }
        if !tx {
            sq_store_db(&db, path, node)?;
        }
    }
    if tx {
        sq_store_db(&db, path, node)?;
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

fn server_stream_drain_close(s: &mut ServerStream) {
    use std::io::Read;
    match s {
        ServerStream::Plain(t) => {
            let _ = t.shutdown(std::net::Shutdown::Write);
            let _ = t.set_read_timeout(Some(std::time::Duration::from_millis(50)));
            let mut b = [0u8; 1024];
            for _ in 0..20 {
                match t.read(&mut b) {
                    Ok(0) => break,
                    Ok(_) => continue,
                    Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => break,
                    Err(_) => break,
                }
            }
        }
        ServerStream::Tls(ts) => {
            if let Some(sd) = ts.api.shutdown { unsafe { let _ = sd(ts.ssl); } }
            let _ = ts._tcp.shutdown(std::net::Shutdown::Write);
            let _ = ts._tcp.set_read_timeout(Some(std::time::Duration::from_millis(50)));
            let mut b = [0u8; 1024];
            for _ in 0..20 {
                match ts._tcp.read(&mut b) {
                    Ok(0) => break,
                    Ok(_) => continue,
                    Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => break,
                    Err(_) => break,
                }
            }
        }
    }
}

fn http_serve_conn(mut raw_stream: std::net::TcpStream, handler: Value, node: String, holes: Arc<HashMap<String, Value>>, timeout_ms: i64, counter: Arc<std::sync::atomic::AtomicI64>, max_requests: i64, tls_ctx: Option<Arc<TlsServerCtx>>) {
    use std::sync::atomic::Ordering;
    // Windows accept() from a nonblocking listener can leave the accepted socket nonblocking.
    let _ = raw_stream.set_nonblocking(false);
    let tmo = timeout_ms.max(1);
    let tls_on = tls_ctx.is_some();
    let mut conn = if let Some(ctx) = tls_ctx {
        let _ = raw_stream.set_read_timeout(Some(std::time::Duration::from_millis(tmo as u64)));
        let _ = raw_stream.set_write_timeout(Some(std::time::Duration::from_millis(tmo as u64)));
        match tls_accept(&ctx, raw_stream, tmo) {
            Ok(mut t) => {
                if t.alpn.as_deref() == Some("h2") {
                    t.set_poll_timeout(std::time::Duration::from_millis(tmo as u64));
                    let mut s = ServerStream::Tls(t);
                    let _ = http2_serve_stream(&mut s, &handler, &node, holes.as_ref(), timeout_ms, &counter, max_requests, true);
                    server_stream_drain_close(&mut s);
                    return;
                }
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
    if !tls_on {
        let mut pb = [0u8; 24];
        let mut got = 0usize;
        let mut is_h2c = false;
        loop {
            let r = match &conn.stream { ServerStream::Plain(t) => t.peek(&mut pb[got..]), _ => Ok(0) };
            match r {
                Ok(0) => break,
                Ok(k) => {
                    got += k;
                    if got >= 24 {
                        if &pb == H2_PREFACE { is_h2c = true; }
                        break;
                    }
                    if !H2_PREFACE.starts_with(&pb[..got]) { break; }
                }
                Err(ref e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => break,
                Err(_) => break,
            }
        }
        if is_h2c {
            if let ServerStream::Plain(t) = &conn.stream {
                let _ = t.set_read_timeout(Some(std::time::Duration::from_millis(tmo as u64)));
                let _ = t.set_write_timeout(Some(std::time::Duration::from_millis(tmo as u64)));
            }
            let _ = http2_serve_stream(&mut conn.stream, &handler, &node, holes.as_ref(), timeout_ms, &counter, max_requests, false);
            server_stream_drain_close(&mut conn.stream);
            return;
        }
    }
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
        Some(Arc::new(tls_server_ctx_create_mode(cert_path, tls_key.as_deref().unwrap_or(""), tls_client_ca.as_deref(), true).map_err(|e| err("E_TLS", e, node))?))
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
        ("http2", Value::Bool(true)),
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

// ---------------- FFI (C ABI) ----------------
//
// The escape hatch that lets AIL call anything already compiled for the platform:
// libc, system APIs, third-party shared libraries. Pointers are carried as Int
// (x86_64 user-space addresses fit in 48 bits). ABI: up to 6 integer/pointer/
// string args in integer registers, or up to 8 doubles in vector registers (v1;
// mixed int+double signatures are rejected). Strings are copied to NUL-terminated
// buffers for the call; a returned `char*` is copied back as a string (NULL -> nil).
//
//   h = ffi_open("")                       # nil/"" = current process (libc)
//   pid = ffi_call(h, "getpid", "int()", [])
//   n = ffi_call(h, "strlen", "long(char*)", ["hello"])
//   ffi_close(h)

static FFI_HANDLES: OnceLock<std::sync::Mutex<Vec<Option<usize>>>> = OnceLock::new();

fn ffi_registry() -> &'static std::sync::Mutex<Vec<Option<usize>>> {
    FFI_HANDLES.get_or_init(|| std::sync::Mutex::new(Vec::new()))
}

#[cfg(unix)]
mod ffi_sys {
    use core::ffi::{c_char, c_int, c_void};
    #[cfg(target_os = "linux")]
    #[link(name = "dl")]
    extern "C" {
        pub fn dlopen(filename: *const c_char, flag: c_int) -> *mut c_void;
        pub fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
        pub fn dlclose(handle: *mut c_void) -> c_int;
        pub fn dlerror() -> *const c_char;
    }
    #[cfg(not(target_os = "linux"))]
    extern "C" {
        pub fn dlopen(filename: *const c_char, flag: c_int) -> *mut c_void;
        pub fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
        pub fn dlclose(handle: *mut c_void) -> c_int;
        pub fn dlerror() -> *const c_char;
    }
    #[cfg(target_os = "macos")]
    pub const RTLD_FLAGS: c_int = 2 | 0x8; // RTLD_NOW | RTLD_GLOBAL
    #[cfg(not(target_os = "macos"))]
    pub const RTLD_FLAGS: c_int = 2 | 0x100; // RTLD_NOW | RTLD_GLOBAL

    pub fn dl_error() -> String {
        unsafe {
            let p = dlerror();
            if p.is_null() { "unknown dynamic-loader error".into() }
            else { std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned() }
        }
    }
}

#[cfg(windows)]
mod ffi_sys {
    use core::ffi::{c_char, c_int, c_void};
    extern "system" {
        pub fn LoadLibraryA(name: *const c_char) -> *mut c_void;
        pub fn GetProcAddress(h: *mut c_void, name: *const c_char) -> *mut c_void;
        pub fn FreeLibrary(h: *mut c_void) -> c_int;
        pub fn GetLastError() -> u32;
    }
    pub const RTLD_FLAGS: c_int = 0;
    pub fn dl_error() -> String { format!("Windows loader error {}", unsafe { GetLastError() }) }
}

#[cfg(unix)]
fn ffi_open_raw(path: &str) -> Result<usize, String> {
    use std::ffi::CString;
    unsafe {
        let _ = ffi_sys::dlerror(); // clear any stale error
        let c = if path.is_empty() { None } else {
            Some(CString::new(path).map_err(|_| "ffi_open: library path contains NUL".to_string())?)
        };
        let p = match &c {
            Some(cs) => cs.as_ptr(),
            None => std::ptr::null(),
        };
        let h = ffi_sys::dlopen(p, ffi_sys::RTLD_FLAGS);
        if h.is_null() {
            return Err(format!("ffi_open: cannot open {:?}: {}", path, ffi_sys::dl_error()));
        }
        Ok(h as usize)
    }
}

#[cfg(windows)]
fn ffi_open_raw(path: &str) -> Result<usize, String> {
    use std::ffi::CString;
    unsafe {
        let c = if path.is_empty() { CString::new("ucrtbase.dll").unwrap() } else {
            CString::new(path).map_err(|_| "ffi_open: library path contains NUL".to_string())?
        };
        let h = ffi_sys::LoadLibraryA(c.as_ptr());
        if h.is_null() { return Err(format!("ffi_open: cannot open {:?}: {}", path, ffi_sys::dl_error())); }
        Ok(h as usize)
    }
}

#[cfg(not(any(unix, windows)))]
fn ffi_open_raw(_path: &str) -> Result<usize, String> { Err("ffi_open: unsupported platform".into()) }

#[cfg(unix)]
fn ffi_sym_raw(handle: usize, name: &str) -> Result<usize, String> {
    use std::ffi::CString;
    use core::ffi::c_void;
    unsafe {
        let c = CString::new(name).map_err(|_| "ffi_call: symbol name contains NUL".to_string())?;
        let _ = ffi_sys::dlerror();
        let p = ffi_sys::dlsym(handle as *mut c_void, c.as_ptr());
        if p.is_null() {
            return Err(format!("ffi_call: symbol {:?} not found: {}", name, ffi_sys::dl_error()));
        }
        let _ = c;
        Ok(p as usize)
    }
}

#[cfg(windows)]
fn ffi_sym_raw(handle: usize, name: &str) -> Result<usize, String> {
    use std::ffi::CString;
    use core::ffi::c_void;
    unsafe {
        let c = CString::new(name).map_err(|_| "ffi_call: symbol name contains NUL".to_string())?;
        let p = ffi_sys::GetProcAddress(handle as *mut c_void, c.as_ptr());
        if p.is_null() {
            return Err(format!("ffi_call: symbol {:?} not found: {}", name, ffi_sys::dl_error()));
        }
        Ok(p as usize)
    }
}

#[cfg(not(any(unix, windows)))]
fn ffi_sym_raw(_handle: usize, _name: &str) -> Result<usize, String> { Err("ffi_call: unsupported platform".into()) }

#[cfg(unix)]
fn ffi_close_raw(handle: usize) {
    unsafe { let _ = ffi_sys::dlclose(handle as *mut core::ffi::c_void); }
}
#[cfg(windows)]
fn ffi_close_raw(handle: usize) {
    unsafe { let _ = ffi_sys::FreeLibrary(handle as *mut core::ffi::c_void); }
}
#[cfg(not(any(unix, windows)))]
fn ffi_close_raw(_handle: usize) {}

fn ffi_handle_of(v: &Value, name: &str, node: &str) -> Result<usize, AilError> {
    let id = match v.as_int() { Some(i) => i, None => return Err(err("E_TYPE", format!("{name}: handle must be an integer from ffi_open"), node)) };
    let reg = ffi_registry().lock().unwrap();
    if id < 0 || id as usize >= reg.len() {
        return Err(err("E_FFI", format!("{name}: unknown ffi handle {id}"), node));
    }
    reg[id as usize].ok_or_else(|| err("E_FFI", format!("{name}: ffi handle {id} was closed"), node))
}

fn b_ffi_open(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("ffi_open", args, 0, 1, node)?;
    let path = match args.get(0) {
        None => String::new(),
        Some(v) if v.is_nil() => String::new(),
        Some(v) => v.as_str_ref().ok_or_else(|| err("E_TYPE", "ffi_open: library path must be a string or nil", node))?.to_string(),
    };
    let raw = ffi_open_raw(&path).map_err(|e| err("E_FFI", e, node))?;
    let mut reg = ffi_registry().lock().unwrap();
    reg.push(Some(raw));
    Ok(Value::Int((reg.len() - 1) as i64))
}

fn b_ffi_close(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("ffi_close", args, 1, 1, node)?;
    let raw = ffi_handle_of(&args[0], "ffi_close", node)?;
    {
        let mut reg = ffi_registry().lock().unwrap();
        if let Some(slot) = reg.get_mut(args[0].as_int().unwrap() as usize) { *slot = None; }
    }
    ffi_close_raw(raw);
    Ok(Value::Nil)
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum FfiTy { Void, Int, UInt, Long, ULong, Double, Str, Ptr }

fn parse_ffi_ty(raw: &str, is_return: bool, node: &str) -> Result<FfiTy, AilError> {
    let scrubbed = raw.trim().trim_start_matches("const ").trim();
    let small = scrubbed.replace(' ', "").to_lowercase();
    let ty = match small.as_str() {
        "void" => FfiTy::Void,
        "int" | "i32" | "c_int" | "int32" => FfiTy::Int,
        "uint" | "u32" | "c_uint" | "uint32" => FfiTy::UInt,
        "long" | "i64" | "longlong" | "int64" | "isize" => FfiTy::Long,
        "ulong" | "u64" | "unsignedlong" | "unsignedlonglong" | "uint64" | "size_t" | "usize" => FfiTy::ULong,
        "double" | "f64" => FfiTy::Double,
        "string" | "str" | "char*" | "cstr" => FfiTy::Str,
        "ptr" | "pointer" | "void*" | "handle" => FfiTy::Ptr,
        _ => return Err(err("E_FFI", format!("ffi_call: unknown C type {scrubbed:?} in signature (v1 supports: void, int, uint, long, ulong, double, string/char*, ptr/void*)"), node)),
    };
    if ty == FfiTy::Void && !is_return {
        return Err(err("E_FFI", "ffi_call: void is only allowed as the return type", node));
    }
    Ok(ty)
}

fn parse_ffi_sig(sig: &str, node: &str) -> Result<(FfiTy, Vec<FfiTy>), AilError> {
    let s = sig.trim();
    let lp = s.find('(').ok_or_else(|| err("E_FFI", format!("ffi_call: bad signature {sig:?}; expected e.g. \"long(char*)\""), node))?;
    let rp = s.rfind(')').ok_or_else(|| err("E_FFI", format!("ffi_call: bad signature {sig:?}; missing ')'"), node))?;
    if rp < lp || !s[rp + 1..].trim().is_empty() {
        return Err(err("E_FFI", format!("ffi_call: bad signature {sig:?}; expected e.g. \"long(char*)\""), node));
    }
    let ret = parse_ffi_ty(&s[..lp], true, node)?;
    let inner = s[lp + 1..rp].trim();
    let mut arg_tys = Vec::new();
    if !inner.is_empty() && inner != "void" {
        for part in inner.split(',') {
            arg_tys.push(parse_ffi_ty(part, false, node)?);
            if arg_tys.len() > 8 {
                return Err(err("E_FFI", "ffi_call: at most 8 arguments supported", node));
            }
        }
    }
    Ok((ret, arg_tys))
}

fn as_ffi_int(v: &Value, name: &str, idx: usize, node: &str) -> Result<i64, AilError> {
    match v.as_int().or_else(|| v.as_num().map(|n| n as i64)) {
        Some(i) => Ok(i),
        None => Err(err("E_TYPE", format!("{name}: argument {} must be an integer", idx + 1), node)),
    }
}

fn ffi_result_word(ret: FfiTy, raw: u64) -> Value {
    match ret {
        FfiTy::Void => Value::Nil,
        FfiTy::Int => Value::Int(((raw as u32) as i32) as i64),
        FfiTy::UInt => Value::Int((raw as u32) as i64),
        FfiTy::Long | FfiTy::ULong | FfiTy::Ptr => Value::Int(raw as i64),
        FfiTy::Str => {
            if raw == 0 { Value::Nil }
            else { unsafe { Value::str(std::ffi::CStr::from_ptr(raw as *const core::ffi::c_char).to_string_lossy().into_owned()) } }
        }
        FfiTy::Double => Value::Num(f64::from_bits(raw)),
    }
}

fn b_ffi_call(args: &[Value], node: &str) -> Result<Value, AilError> {
    need("ffi_call", args, 3, 4, node)?;
    let handle = ffi_handle_of(&args[0], "ffi_call", node)?;
    let sym_name = sarg("ffi_call", args, 1, node)?;
    let sig = sarg("ffi_call", args, 2, node)?;
    let (ret, arg_tys) = parse_ffi_sig(sig, node)?;
    let call_args: Vec<Value> = match args.get(3) {
        None => Vec::new(),
        Some(v) if v.is_nil() => Vec::new(),
        Some(v) => list_of(v).ok_or_else(|| err("E_TYPE", "ffi_call: argument 4 must be a list of arguments", node))?,
    };
    if call_args.len() != arg_tys.len() {
        return Err(err("E_ARGS", format!("ffi_call: signature {sig:?} expects {} argument(s), got {}", arg_tys.len(), call_args.len()), node));
    }
    let addr = ffi_sym_raw(handle, sym_name).map_err(|e| err("E_FFI", e, node))?;
    let uses_double = arg_tys.iter().any(|t| *t == FfiTy::Double);
    if uses_double {
        // v1: all arguments must be double (mixed int/double ABI not supported).
        if arg_tys.iter().any(|t| *t != FfiTy::Double) || !matches!(ret, FfiTy::Double | FfiTy::Void) {
            return Err(err("E_FFI", "ffi_call: v1 supports either all-integer/pointer arguments or all-double arguments (and double/void return for the double case)", node));
        }
        let mut d = [0f64; 8];
        for (i, v) in call_args.iter().enumerate() {
            d[i] = match v.as_int().map(|x| x as f64).or_else(|| v.as_num()) { Some(x) => x, None => return Err(err("E_TYPE", format!("ffi_call: argument {} must be a number", i + 1), node)) };
        }
        let f: extern "C" fn(f64, f64, f64, f64, f64, f64, f64, f64) -> f64 = unsafe { std::mem::transmute(addr) };
        let r = f(d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]);
        return Ok(if ret == FfiTy::Void { Value::Nil } else { Value::Num(r) });
    }
    // integer/pointer/string family: up to 6 register args
    if arg_tys.len() > 6 {
        return Err(err("E_FFI", "ffi_call: at most 6 integer/pointer/string arguments supported", node));
    }
    let mut c_strings: Vec<std::ffi::CString> = Vec::new();
    let mut words = [0u64; 6];
    for (i, ty) in arg_tys.iter().enumerate() {
        let v = &call_args[i];
        words[i] = match ty {
            FfiTy::Int | FfiTy::UInt | FfiTy::Long | FfiTy::ULong => as_ffi_int(v, "ffi_call", i, node)? as u64,
            FfiTy::Ptr => match v { x if x.is_nil() => 0, x => as_ffi_int(x, "ffi_call", i, node)? as u64 },
            FfiTy::Str => {
                let s = v.as_str_ref().ok_or_else(|| err("E_TYPE", format!("ffi_call: argument {} must be a string for char*", i + 1), node))?;
                let c = std::ffi::CString::new(s).map_err(|_| err("E_ARGS", "ffi_call: string argument contains NUL", node))?;
                let p = c.as_ptr() as u64;
                c_strings.push(c);
                p
            }
            FfiTy::Double | FfiTy::Void => unreachable!(),
        };
    }
    let f: extern "C" fn(u64, u64, u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(addr) };
    let raw = f(words[0], words[1], words[2], words[3], words[4], words[5]);
    let _keep = &c_strings; // keep CStrings alive across the call
    Ok(ffi_result_word(ret, raw))
}
